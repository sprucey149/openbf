//! cargo xtask bake-versions: the landing guard for the bake groups' version
//! numbers (engine/crates/bake/src/versions.rs); port of
//! scripts/bake_versions.py, digests byte for byte the same.
//!
//!   bake-versions check [--base REV] [--card ID | --declares 'rebake=maps']
//!   bake-versions bump GROUP... | --card ID [--base REV]
//!   bake-versions neutral GROUP... | all
//!
//! Players' packs rebake a group only when its version changes, so a code
//! change that moves a group's output and keeps its number would leave every
//! player with the old output. engine/crates/bake/bake_versions.lock records,
//! per group, the version and a digest of the code that group's output
//! depends on (its closure). `check` fails when a closure changed and the
//! lock was not brought up to date. The author then bumps the group (its
//! output changes) or records it neutral (byte-identical output, which the
//! bake gate proves). With --base and a card, `check` also refuses a
//! `rebake=` group whose version did not rise.
//!
//! Closures: every group depends on the bake's main.rs and lib.rs, the
//! mungefs, manifest, audio and pak crates, the workspace manifests, the
//! part of Cargo.lock the bake builds from and scripts/rebake.sh. The visual
//! groups depend on all of bake/src; sounds, global-sound, beep and load on
//! the modules their entry modules reach; extract-iso on the shared set plus
//! bake/src/xbox.rs. Test-only files and versions.rs itself are left out.

use crate::json::{self, Style};
use crate::util::{repo_root, usage};
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const BAKE_SRC: &str = "engine/crates/bake/src";
pub const VERSIONS: &str = "engine/crates/bake/src/versions.rs";
pub const LOCK: &str = "engine/crates/bake/bake_versions.lock";
const SCHEMA: i64 = 1;

const SHARED: [&str; 9] = [
    "engine/crates/bake/Cargo.toml",
    "engine/crates/bake/src/main.rs",
    "engine/crates/bake/src/lib.rs",
    "engine/crates/mungefs",
    "engine/crates/manifest",
    "engine/crates/audio",
    "engine/crates/pak",
    "engine/Cargo.toml",
    "scripts/rebake.sh",
];
const VISUAL: [&str; 8] = [
    "tat1", "tat2", "maps", "common", "side", "dlc", "classes", "catalog",
];
/// The modules each small group's subcommands call, from which its closure is found.
const ENTRY: [(&str, &[&str]); 5] = [
    ("sounds", &["sounds", "sound_names"]),
    ("global-sound", &["global_sound"]),
    ("beep", &["beep"]),
    ("load", &["loadscreen"]),
    ("extract-iso", &[]),
];
/// Files a group depends on beyond its module closure.
const EXTRA: [(&str, &[&str]); 3] = [
    (
        "dlc",
        &[
            "engine/xtask/src/rebake/dlc.rs",
            "engine/crates/launcher/src/pipeline/scan.rs",
        ],
    ),
    ("extract-iso", &["engine/crates/bake/src/xbox.rs"]),
    ("common", &["engine/crates/missiongen/src/shell_credits.rs"]),
];

fn hex(d: impl AsRef<[u8]>) -> String {
    d.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn sha(data: &[u8]) -> String {
    hex(Sha256::digest(data))
}

fn test_only(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let name = parts.last().copied().unwrap_or("");
    parts[..parts.len().saturating_sub(1)]
        .iter()
        .any(|p| matches!(*p, "tests" | "examples" | "target"))
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
}

/// Drop a `#[cfg(test)] mod name { ... }` that ends the file: editing a test
/// changes no output. Only when the brace count closes exactly at the end.
pub fn strip_trailing_tests(text: &str) -> &str {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| {
        Regex::new(r"(?m)^#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{").unwrap()
    });
    let Some(m) = rx.find_iter(text).last() else {
        return text;
    };
    let bytes = text.as_bytes();
    let mut depth = 0i64;
    let mut end = None;
    for (i, b) in bytes.iter().enumerate().skip(m.end() - 1) {
        if *b == b'{' {
            depth += 1;
        } else if *b == b'}' {
            depth -= 1;
            if depth == 0 {
                end = Some(i + 1);
                break;
            }
        }
    }
    match end {
        Some(e) if text[e..].trim().is_empty() => &text[..m.start()],
        _ => text,
    }
}

/// os.walk order: each folder's files sorted, then its subfolders sorted
/// (a symlinked folder is listed but not entered).
fn walk(dir: &Path, rows: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            let link = std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
            if !link {
                dirs.push(name);
            }
        } else {
            files.push(name);
        }
    }
    files.sort();
    dirs.sort();
    for f in files {
        rows.push(dir.join(f));
    }
    for d in dirs {
        walk(&dir.join(d), rows);
    }
}

fn rel_posix(base: &Path, p: &Path) -> String {
    p.strip_prefix(base)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn files_under(root: &Path, path: &str) -> Vec<PathBuf> {
    let full = root.join(path);
    if full.is_file() {
        return vec![full];
    }
    if !full.is_dir() {
        return Vec::new();
    }
    let mut all = Vec::new();
    walk(&full, &mut all);
    all.into_iter()
        .filter(|p| !test_only(&rel_posix(&full, p)))
        .collect()
}

fn file_digest(root: &Path, path: &Path) -> Result<(String, String)> {
    let mut data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'\r' && data.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        out.push(data[i]);
        i += 1;
    }
    data = out;
    if path.extension().is_some_and(|e| e == "rs") {
        // Decoded with surrogateescape in Python: only valid UTF-8 can be cut.
        if let Ok(text) = std::str::from_utf8(&data) {
            data = strip_trailing_tests(text).as_bytes().to_vec();
        }
    }
    let rel = path
        .strip_prefix(root)
        .map_err(|_| anyhow::anyhow!("{} is not under {}", path.display(), root.display()))?;
    Ok((rel_posix(Path::new(""), rel), sha(&data)))
}

/// The [[package]] entries of engine/Cargo.lock the bake builds from.
pub fn lock_closure(root: &Path) -> Result<String> {
    // read_text's universal newlines: the digest does not see CRLF.
    let text = std::fs::read_to_string(root.join("engine/Cargo.lock"))?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let name_rx = Regex::new(r#"(?m)^name = "([^"]+)""#).unwrap();
    let ver_rx = Regex::new(r#"(?m)^version = "([^"]+)""#).unwrap();
    let deps_rx = Regex::new(r"(?ms)^dependencies = \[(.*?)\]").unwrap();
    let str_rx = Regex::new(r#""([^"]+)""#).unwrap();
    let mut packages: BTreeMap<String, Vec<(String, String, Vec<String>)>> = BTreeMap::new();
    for block in text.split("[[package]]").skip(1) {
        let name = name_rx
            .captures(block)
            .context("a package without a name")?[1]
            .to_string();
        let version = ver_rx
            .captures(block)
            .context("a package without a version")?[1]
            .to_string();
        let listed = deps_rx
            .captures(block)
            .map(|d| {
                str_rx
                    .captures_iter(&d[1])
                    .map(|c| c[1].to_string())
                    .collect()
            })
            .unwrap_or_default();
        let stripped = block.trim().to_string();
        packages
            .entry(name)
            .or_default()
            .push((version, stripped, listed));
    }
    let mut seen = BTreeSet::new();
    let mut stack = vec!["bake".to_string()];
    let mut rows: Vec<String> = Vec::new();
    while let Some(spec) = stack.pop() {
        let mut it = spec.splitn(2, ' ');
        let name = it.next().unwrap_or("").to_string();
        let ver = it
            .next()
            .map(|v| v.split(' ').next().unwrap_or("").to_string());
        for (version, block, listed) in packages.get(&name).map(Vec::as_slice).unwrap_or(&[]) {
            if ver.as_ref().is_some_and(|v| !v.is_empty() && v != version) {
                continue;
            }
            if !seen.insert((name.clone(), version.clone())) {
                continue;
            }
            rows.push(block.clone());
            stack.extend(listed.iter().cloned());
        }
    }
    rows.sort();
    Ok(sha(rows.join("\n").as_bytes()))
}

fn top_modules(root: &Path) -> BTreeSet<String> {
    let src = root.join(BAKE_SRC);
    let mut out = BTreeSet::new();
    if let Ok(rd) = std::fs::read_dir(&src) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".rs") {
                if !stem.is_empty() {
                    out.insert(stem.to_string());
                }
            }
            if p.is_dir() {
                out.insert(name);
            }
        }
    }
    out.remove("main");
    out.remove("lib");
    out
}

fn module_files(root: &Path, module: &str) -> Vec<PathBuf> {
    let src = root.join(BAKE_SRC);
    let mut rows = Vec::new();
    let f = src.join(format!("{module}.rs"));
    if f.is_file() {
        rows.push(f);
    }
    if src.join(module).is_dir() {
        rows.extend(files_under(root, &format!("{BAKE_SRC}/{module}")));
    }
    rows.into_iter()
        .filter(|p| !test_only(&rel_posix(&src, p)))
        .collect()
}

/// {module: the top-level bake modules it names} from crate::/super:: paths.
fn module_refs(root: &Path) -> BTreeMap<String, BTreeSet<String>> {
    let modules = top_modules(root);
    let crate_rx = Regex::new(r"\bcrate::(\w+)").unwrap();
    let super_rx = Regex::new(r"\b(?:super::)+(\w+)").unwrap();
    let group_rx = Regex::new(r"\bcrate::\{([^}]*)\}").unwrap();
    let word_rx = Regex::new(r"\b(\w+)\b").unwrap();
    let mut refs = BTreeMap::new();
    for module in &modules {
        let mut text = String::new();
        for p in module_files(root, module) {
            text += &String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default());
        }
        let mut names: BTreeSet<String> = crate_rx
            .captures_iter(&text)
            .map(|c| c[1].to_string())
            .collect();
        names.extend(super_rx.captures_iter(&text).map(|c| c[1].to_string()));
        for g in group_rx.captures_iter(&text) {
            names.extend(word_rx.captures_iter(&g[1]).map(|c| c[1].to_string()));
        }
        let set: BTreeSet<String> = names
            .into_iter()
            .filter(|n| modules.contains(n) && n != module)
            .collect();
        refs.insert(module.clone(), set);
    }
    refs
}

/// Files a closure's sources pull in with include_str!/include_bytes!.
fn includes(paths: &[PathBuf]) -> Vec<PathBuf> {
    let rx = Regex::new(r#"include_(?:str|bytes)!\(\s*"([^"]+)"\s*\)"#).unwrap();
    let mut extra = Vec::new();
    for p in paths {
        if p.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned();
        for c in rx.captures_iter(&text) {
            let target = p.parent().unwrap_or(Path::new("")).join(&c[1]);
            if let Ok(t) = target.canonicalize() {
                if t.is_file() {
                    extra.push(t);
                }
            }
        }
    }
    extra
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// {group: sha256 of the code its output depends on}.
pub fn closures(root: &Path) -> Result<BTreeMap<String, String>> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut shared: Vec<PathBuf> = SHARED.iter().flat_map(|p| files_under(&root, p)).collect();
    let inc = includes(&shared);
    shared.extend(inc);
    let lock = lock_closure(&root)?;
    let versions = root.join(VERSIONS);
    let every: Vec<PathBuf> = files_under(&root, BAKE_SRC)
        .into_iter()
        .filter(|p| !same_file(p, &versions))
        .collect();
    let refs = module_refs(&root);
    let mut out = BTreeMap::new();
    let groups: Vec<&str> = VISUAL
        .iter()
        .copied()
        .chain(ENTRY.iter().map(|(g, _)| *g))
        .collect();
    for group in groups {
        let mut files = shared.clone();
        if VISUAL.contains(&group) {
            files.extend(every.iter().cloned());
        } else {
            let entry = ENTRY.iter().find(|(g, _)| *g == group).unwrap().1;
            let mut seen: BTreeSet<String> = entry.iter().map(|s| s.to_string()).collect();
            let mut stack: Vec<String> = entry.iter().map(|s| s.to_string()).collect();
            while let Some(m) = stack.pop() {
                for r in refs.get(&m).into_iter().flatten() {
                    if seen.insert(r.clone()) {
                        stack.push(r.clone());
                    }
                }
            }
            let own: Vec<PathBuf> = seen.iter().flat_map(|m| module_files(&root, m)).collect();
            let inc = includes(&own);
            files.extend(own);
            files.extend(inc);
        }
        if let Some((_, extra)) = EXTRA.iter().find(|(g, _)| *g == group) {
            for p in *extra {
                files.extend(files_under(&root, p));
            }
        }
        let mut rows = BTreeSet::new();
        for p in files.iter().filter(|p| !same_file(p, &versions)) {
            rows.insert(file_digest(&root, p)?);
        }
        // json.dumps([rows, lock]): the text these digests were first taken of.
        let text = crate::json::to_string(&(&rows, &lock), crate::json::Style::line())?;
        out.insert(group.to_string(), sha(text.as_bytes()));
    }
    Ok(out)
}

pub fn parse_versions(text: &str) -> Result<BTreeMap<String, i64>> {
    let body = Regex::new(r"(?s)GROUP_VERSIONS:\s*&\[\(&str,\s*u32\)\]\s*=\s*&\[(.*?)\];").unwrap();
    let Some(b) = body.captures(text) else {
        bail!("{VERSIONS} has no GROUP_VERSIONS table");
    };
    let row = Regex::new(r#"\(\s*"([a-z0-9-]+)"\s*,\s*(\d+)\s*\)"#).unwrap();
    let mut out = BTreeMap::new();
    for c in row.captures_iter(&b[1]) {
        if out.insert(c[1].to_string(), c[2].parse()?).is_some() {
            bail!("{VERSIONS} names {} twice", &c[1]);
        }
    }
    Ok(out)
}

pub fn read_versions(root: &Path) -> Result<BTreeMap<String, i64>> {
    parse_versions(&std::fs::read_to_string(root.join(VERSIONS))?)
}

/// The versions at a revision; empty when the base predates versions.rs.
pub fn versions_at(rev: &str, root: &Path) -> Result<BTreeMap<String, i64>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{rev}:{VERSIONS}")])
        .output()?;
    if !out.status.success() {
        return Ok(BTreeMap::new());
    }
    parse_versions(&String::from_utf8_lossy(&out.stdout))
}

fn write_versions(root: &Path, versions: &BTreeMap<String, i64>) -> Result<()> {
    let path = root.join(VERSIONS);
    let mut text = std::fs::read_to_string(&path)?;
    for (name, number) in versions {
        let rx = Regex::new(&format!(
            r#"(\(\s*"{}"\s*,\s*)\d+(\s*\))"#,
            regex::escape(name)
        ))
        .unwrap();
        if !rx.is_match(&text) {
            bail!("{VERSIONS} has no entry for {name}");
        }
        text = rx
            .replacen(&text, 1, format!("${{1}}{number}${{2}}"))
            .into_owned();
    }
    std::fs::write(&path, text)?;
    Ok(())
}

pub fn rebake_groups(root: &Path) -> Result<Vec<String>> {
    let text = std::fs::read_to_string(root.join("scripts/rebake.sh"))?;
    let rx = Regex::new(r#"(?m)^REBAKE_GROUPS="([^"]*)""#).unwrap();
    let c = rx
        .captures(&text)
        .context("scripts/rebake.sh has no REBAKE_GROUPS line")?;
    Ok(super::policy::split_ws(&c[1]))
}

#[derive(Clone, Debug, PartialEq)]
pub struct LockEntry {
    pub version: Option<i64>,
    pub closure: Option<String>,
}

pub fn read_lock(root: &Path) -> BTreeMap<String, LockEntry> {
    let Ok(text) = std::fs::read_to_string(root.join(LOCK)) else {
        return BTreeMap::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return BTreeMap::new();
    };
    if v.get("schema").and_then(|s| s.as_i64()) != Some(SCHEMA) {
        return BTreeMap::new();
    }
    let Some(groups) = v.get("groups").and_then(|g| g.as_object()) else {
        return BTreeMap::new();
    };
    groups
        .iter()
        .map(|(k, e)| {
            (
                k.clone(),
                LockEntry {
                    version: e.get("version").and_then(|x| x.as_i64()),
                    closure: e.get("closure").and_then(|x| x.as_str()).map(String::from),
                },
            )
        })
        .collect()
}

#[derive(Serialize)]
struct LockEntryOut<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    closure: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<i64>,
}

#[derive(Serialize)]
struct LockDoc<'a> {
    groups: BTreeMap<&'a str, LockEntryOut<'a>>,
    schema: i64,
}

fn write_lock(root: &Path, groups: &BTreeMap<String, LockEntry>) -> Result<()> {
    let g = groups
        .iter()
        .map(|(k, e)| {
            (
                k.as_str(),
                LockEntryOut {
                    closure: e.closure.as_deref(),
                    version: e.version,
                },
            )
        })
        .collect();
    let doc = LockDoc {
        groups: g,
        schema: SCHEMA,
    };
    let text = json::to_string(&doc, Style::indent(1).sorted())?;
    std::fs::write(root.join(LOCK), text + "\n")?;
    Ok(())
}

/// The groups a card's `declares: rebake=` names (maps implies tat1, tat2).
pub fn declared_rebake(
    root: &Path,
    card: Option<&str>,
    declares: Option<&str>,
) -> Result<Vec<String>> {
    let decl = match card {
        Some(c) => {
            let p = root
                .join("engine/artifacts/loop/cards/private")
                .join(format!("{c}.md"));
            let text =
                std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
            let rx = Regex::new(r"(?m)^declares:\s*(.*)$").unwrap();
            rx.captures(&text)
                .map(|c| c[1].to_string())
                .unwrap_or_default()
        }
        None => declares.unwrap_or("").to_string(),
    };
    Ok(super::policy::parse_declares(&decl).rebake)
}

fn sorted_list(items: &BTreeSet<String>) -> String {
    let inner: Vec<String> = items.iter().map(|s| crate::util::quote_repr(s)).collect();
    format!("[{}]", inner.join(", "))
}

/// Everything that stops a landing, as sentences; empty passes.
pub fn problems(
    root: &Path,
    base: Option<&str>,
    declared: Option<&[String]>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let versions = read_versions(root)?;
    let mut want: BTreeSet<String> = rebake_groups(root)?.into_iter().collect();
    want.insert("extract-iso".into());
    let have: BTreeSet<String> = versions.keys().cloned().collect();
    if have != want {
        found.push(format!(
            "{VERSIONS} must name exactly {} (missing {}, extra {})",
            want.iter().cloned().collect::<Vec<_>>().join(", "),
            sorted_list(&want.difference(&have).cloned().collect()),
            sorted_list(&have.difference(&want).cloned().collect()),
        ));
        return Ok(found);
    }
    let lock = read_lock(root);
    let current = closures(root)?;
    let drifted: Vec<String> = want
        .iter()
        .filter(|g| lock.get(*g).and_then(|e| e.closure.as_ref()) != current.get(*g))
        .cloned()
        .collect();
    let unrecorded: Vec<String> = want
        .iter()
        .filter(|g| {
            !drifted.contains(g)
                && lock.get(*g).and_then(|e| e.version) != versions.get(*g).copied()
        })
        .cloned()
        .collect();
    if !drifted.is_empty() {
        let (c, s) = (drifted.join(", "), drifted.join(" "));
        found.push(format!(
            "the code behind {c} changed: if their output changes, `cargo xtask bake-versions bump {s}` (or `bump --card <ID>`); \
             if every byte stays the same, `cargo xtask bake-versions neutral {s}` and let the bake gate prove it"
        ));
    }
    if !unrecorded.is_empty() {
        found.push(format!(
            "{VERSIONS} and {LOCK} disagree on {}: `cargo xtask bake-versions neutral {}` records the new numbers",
            unrecorded.join(", "),
            unrecorded.join(" ")
        ));
    }
    if let (Some(base), Some(declared)) = (base, declared) {
        if !declared.is_empty() {
            let before = versions_at(base, root)?;
            let mut stale: Vec<String> = declared
                .iter()
                .filter(|g| match (versions.get(*g), before.get(*g)) {
                    (Some(v), Some(b)) => v <= b,
                    _ => false,
                })
                .cloned()
                .collect();
            stale.sort();
            stale.dedup();
            if !stale.is_empty() {
                found.push(format!(
                    "the card's rebake= changes {} but their versions did not rise from {base}: players would keep the old output. \
                     `cargo xtask bake-versions bump {}`",
                    stale.join(", "),
                    stale.join(" ")
                ));
            }
        }
    }
    Ok(found)
}

/// Record groups (bumping them first with bump); returns {group: version}.
pub fn refresh(
    root: &Path,
    groups: &[String],
    bump: bool,
    base: Option<&str>,
) -> Result<Vec<(String, i64)>> {
    let mut versions = read_versions(root)?;
    let unknown: BTreeSet<&String> = groups
        .iter()
        .filter(|g| !versions.contains_key(*g))
        .collect();
    if !unknown.is_empty() {
        bail!(
            "unknown group(s) {} (groups: {})",
            unknown.into_iter().cloned().collect::<Vec<_>>().join(", "),
            versions.keys().cloned().collect::<Vec<_>>().join(", ")
        );
    }
    let before = match base {
        Some(b) => versions_at(b, root)?,
        None => BTreeMap::new(),
    };
    if bump {
        let raised: BTreeMap<String, i64> = groups
            .iter()
            .filter(|g| !(before.contains_key(*g) && versions[*g] > before[*g]))
            .map(|g| (g.clone(), versions[g] + 1))
            .collect();
        if !raised.is_empty() {
            write_versions(root, &raised)?;
            versions.extend(raised);
        }
    }
    let mut lock = read_lock(root);
    let current = closures(root)?;
    for g in groups {
        lock.insert(
            g.clone(),
            LockEntry {
                version: Some(versions[g]),
                closure: current.get(g).cloned(),
            },
        );
    }
    write_lock(root, &lock)?;
    let mut seen = BTreeSet::new();
    Ok(groups
        .iter()
        .filter(|g| seen.insert(g.to_string()))
        .map(|g| (g.clone(), versions[g]))
        .collect())
}

pub const HELP: &str = "\
bake-versions check [--base REV] [--card ID | --declares 'rebake=maps']
                                                  fail when bake code changed without a bump or a neutral record
bake-versions bump GROUP... | --card ID [--base REV]
                                                  raise groups' versions (once per branch) and record them
bake-versions neutral GROUP... | all              record groups' changed code with unchanged versions";

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("{HELP}");
        return if args.is_empty() {
            usage("bake-versions needs a command")
        } else {
            Ok(0)
        };
    }
    let cmd = args.remove(0);
    let mut a = crate::util::Args::new(args);
    let root = a
        .value("--root")?
        .map(PathBuf::from)
        .unwrap_or_else(repo_root);
    let result = (|| -> Result<Result<i32>> {
        match cmd.as_str() {
            "check" | "bump" => {
                let base = a.value("--base")?;
                let card = a.value("--card")?;
                let declares = a.value("--declares")?;
                if card.is_some() && declares.is_some() {
                    return Ok(usage(
                        "argument --declares: not allowed with argument --card",
                    ));
                }
                let mut groups: Vec<String> = Vec::new();
                let rest = a.rest()?;
                if cmd == "check" {
                    if !rest.is_empty() {
                        return Ok(usage(format!("unrecognized arguments: {}", rest.join(" "))));
                    }
                    let declared = if card.is_some() || declares.is_some() {
                        Some(declared_rebake(
                            &root,
                            card.as_deref(),
                            declares.as_deref(),
                        )?)
                    } else {
                        None
                    };
                    let base = base.or_else(|| declared.as_ref().map(|_| "main".to_string()));
                    let found = problems(&root, base.as_deref(), declared.as_deref())?;
                    for line in &found {
                        eprintln!("bake_versions: {line}");
                    }
                    if found.is_empty() {
                        println!("bake_versions: every bake group's version matches its code");
                    }
                    return Ok(Ok(i32::from(!found.is_empty())));
                }
                groups.extend(rest);
                let has_card = card.is_some() || declares.is_some();
                if has_card {
                    for g in declared_rebake(&root, card.as_deref(), declares.as_deref())? {
                        if !groups.contains(&g) {
                            groups.push(g);
                        }
                    }
                }
                if groups.is_empty() {
                    return Ok(usage(
                        "bump needs groups or a card whose declares name rebake=",
                    ));
                }
                let base = base.or_else(|| has_card.then(|| "main".to_string()));
                let done = refresh(&root, &groups, true, base.as_deref())?;
                print_done(&done);
                Ok(Ok(0))
            }
            "neutral" => {
                let rest = a.rest()?;
                if rest.is_empty() {
                    return Ok(usage("neutral needs groups (or all)"));
                }
                let groups = if rest == ["all"] {
                    read_versions(&root)?.keys().cloned().collect()
                } else {
                    rest
                };
                let done = refresh(&root, &groups, false, None)?;
                println!(
                    "bake_versions: recorded as neutral; the bake gate must show no difference in {}",
                    groups.join(", ")
                );
                print_done(&done);
                Ok(Ok(0))
            }
            _ => Ok(usage(format!(
                "unknown bake-versions command {cmd}\n{HELP}"
            ))),
        }
    })();
    match result {
        Ok(r) => r,
        Err(e) => {
            eprintln!("bake_versions: {e:#}");
            Ok(2)
        }
    }
}

fn print_done(done: &[(String, i64)]) {
    let parts: Vec<String> = done.iter().map(|(g, v)| format!("{g} {v}")).collect();
    println!("bake_versions: {}", parts.join(", "));
}
