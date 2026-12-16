//! size-report: source sizes for engine/crates, and the check that keeps
//! engine/CRATES.md (the crate/module map, with its engine/CRATES_*.md
//! parts) true. Ported from the Python inside scripts/size_report.sh,
//! which now runs this; output and exit codes match.
//!
//! "src" is engine/crates/<crate>/src/**/*.rs; lines are newline counts.
//! "Non-test" drops src files that are test modules of their own (tests.rs,
//! anything under a tests/ dir). 1,500 is the cap a new split aims under;
//! 2,000 is the line --strict holds. A path in CRATES.md is any backticked
//! token of letters, digits, _ . - / with a / in it, resolved against the
//! repo root, engine/ and engine/crates/.

use anyhow::{bail, Context, Result};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const HELP: &str = "\
size-report [--check-map] [--strict]               per-crate line totals and src files over 1,500 lines
                                                  (env ROOT: repo or worktree root, default this checkout)
                                                  --check-map: exit 1 unless every engine/crates/*/src/**/*.rs
                                                  has its own row in engine/CRATES.md (or a CRATES_*.md part) and every path named there
                                                  exists (stale line counts are listed, not a failure)
                                                  --strict: exit 1 for a src file over 2,000 lines that
                                                  scripts/size_waivers.txt does not name
                                                  exit 0 clean, 1 a check failed, 2 bad args or a missing input";

const CAP: u64 = 1500;
const HARD: u64 = 2000;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`\n]+)`").unwrap());
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^- `([^`]+)` (\d+) ").unwrap());
static CRATE_ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\| `(\w+)` \|.*\| ([\d,]+) \|$").unwrap());
static PATHLIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w./-]+$").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w").unwrap());

/// cargo xtask size-report [--check-map] [--strict]
pub fn run(args: Vec<String>) -> Result<i32> {
    let mut check_map = false;
    let mut strict = false;
    for a in &args {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(0);
            }
            "--check-map" => check_map = true,
            "--strict" => strict = true,
            _ => {
                eprintln!("size_report: unknown argument: {a} (try --help)");
                return Ok(2);
            }
        }
    }
    let root = match std::env::var_os("ROOT") {
        Some(r) if !r.is_empty() => PathBuf::from(r),
        _ => crate::util::repo_root(),
    };
    if !root.join("engine").join("crates").is_dir() {
        eprintln!("size_report: no engine/crates under {}", root.display());
        return Ok(2);
    }
    let mut out = std::io::stdout().lock();
    report(&root, check_map, strict, &mut out)
}

/// Newlines in a file, as wc -l counts them.
fn wc_l(path: &Path) -> Result<u64> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(bytes.iter().filter(|&&b| b == b'\n').count() as u64)
}

/// Every .rs file under top, walked in sorted order; symlinked dirs are not
/// entered (os.walk's default). A missing top gives nothing.
fn rs_files(top: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(top) else {
        return;
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_dir = e.path().is_dir();
        if is_dir {
            let link = e.file_type().map(|t| t.is_symlink()).unwrap_or(false);
            if !link {
                dirs.push(name);
            }
        } else if name.ends_with(".rs") {
            files.push(name);
        }
    }
    files.sort();
    dirs.sort();
    out.extend(files.iter().map(|f| top.join(f)));
    for d in dirs {
        rs_files(&top.join(d), out);
    }
}

/// "core/src/x.rs" relative to engine/crates, with / separators.
fn rel(base: &Path, p: &Path) -> String {
    let r = p.strip_prefix(base).unwrap_or(p);
    r.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_test_module(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let last = parts[parts.len() - 1];
    last == "tests.rs" || (parts.len() > 3 && parts[2..parts.len() - 1].contains(&"tests"))
}

/// 1500 -> "1,500".
fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Text as Python's text mode reads it: \r\n and \r become \n.
fn read_text(path: &Path) -> Result<String> {
    let t = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(t.replace("\r\n", "\n").replace('\r', "\n"))
}

struct Row {
    name: String,
    files: usize,
    lines: u64,
    extra_files: usize,
    extra_lines: u64,
}

/// The report for root; returns the exit code (0, 1, or 2 when CRATES.md is
/// missing under --check-map).
pub fn report(root: &Path, check_map: bool, strict: bool, out: &mut dyn Write) -> Result<i32> {
    let crates_dir = root.join("engine").join("crates");
    let map_path = root.join("engine").join("CRATES.md");
    let waiver_path = root.join("scripts").join("size_waivers.txt");

    let mut crates: Vec<String> = std::fs::read_dir(&crates_dir)
        .with_context(|| format!("reading {}", crates_dir.display()))?
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    crates.sort();
    let mut src: BTreeMap<String, u64> = BTreeMap::new();
    let mut rows = Vec::new();
    for c in &crates {
        let mut files = Vec::new();
        rs_files(&crates_dir.join(c).join("src"), &mut files);
        let mut s = BTreeMap::new();
        for p in &files {
            s.insert(rel(&crates_dir, p), wc_l(p)?);
        }
        let mut extra = Vec::new();
        for d in ["tests", "examples", "benches"] {
            let mut fs = Vec::new();
            rs_files(&crates_dir.join(c).join(d), &mut fs);
            for p in &fs {
                extra.push(wc_l(p)?);
            }
        }
        rows.push(Row {
            name: c.clone(),
            files: s.len(),
            lines: s.values().sum(),
            extra_files: extra.len(),
            extra_lines: extra.iter().sum(),
        });
        src.extend(s);
    }

    writeln!(
        out,
        "{:<10} {:>9} {:>9}   {:>20} {:>6}",
        "crate", "src files", "src lines", "tests+examples files", "lines"
    )?;
    for r in &rows {
        writeln!(
            out,
            "{:<10} {:>9} {:>9}   {:>20} {:>6}",
            r.name, r.files, r.lines, r.extra_files, r.extra_lines
        )?;
    }
    let tf: usize = rows.iter().map(|r| r.files).sum();
    let tl: u64 = rows.iter().map(|r| r.lines).sum();
    let tef: usize = rows.iter().map(|r| r.extra_files).sum();
    let tel: u64 = rows.iter().map(|r| r.extra_lines).sum();
    writeln!(
        out,
        "{:<10} {:>9} {:>9}   {:>20} {:>6}",
        "total", tf, tl, tef, tel
    )?;

    let mut waivers: BTreeMap<String, String> = BTreeMap::new();
    let mut bad_waivers = Vec::new();
    if waiver_path.is_file() {
        let text = read_text(&waiver_path)?;
        for (i, raw) in text.split_inclusive('\n').enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (path, reason) = line.split_once(' ').unwrap_or((line, ""));
            let path = path.strip_prefix("engine/crates/").unwrap_or(path);
            let reason = reason.trim();
            if !reason.is_empty() {
                waivers.insert(path.to_string(), reason.to_string());
            } else {
                bad_waivers.push(format!(
                    "scripts/size_waivers.txt:{}: {path} has no reason, so it waives nothing",
                    i + 1
                ));
            }
        }
    }

    // Largest first; equal sizes by path, last first (Python's reverse sort).
    let mut big: Vec<(u64, String)> = src
        .iter()
        .filter(|(p, &n)| n > CAP && !is_test_module(p))
        .map(|(p, &n)| (n, p.clone()))
        .collect();
    big.sort_by(|a, b| b.cmp(a));
    writeln!(
        out,
        "\nnon-test src files over {} lines: {}",
        commas(CAP),
        big.len()
    )?;
    for (n, p) in &big {
        let note = waivers
            .get(p)
            .map(|w| format!("  [waived: {w}]"))
            .unwrap_or_default();
        writeln!(out, "  {n:>5}  {p}{note}")?;
    }
    for w in &bad_waivers {
        writeln!(out, "  WARNING {w}")?;
    }
    for p in waivers.keys() {
        let state = match src.get(p) {
            None => "no longer exists".to_string(),
            Some(&n) if n <= CAP => format!("is {n} lines now"),
            Some(_) => continue,
        };
        writeln!(
            out,
            "  stale waiver: {p} {state} \u{2014} delete its line in scripts/size_waivers.txt"
        )?;
    }

    let mut rc = 0;
    if check_map {
        if !map_path.is_file() {
            writeln!(out, "\n--check-map: engine/CRATES.md is missing")?;
            return Ok(2);
        }
        let text = map_text(root, &map_path)?;
        let tokens: BTreeSet<&str> = TOKEN
            .captures_iter(&text)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        // A file is mapped by its OWN row ('- <path> <lines> ...'), not by a
        // mention anywhere else.
        let map_rows: BTreeSet<&str> = ROW
            .captures_iter(&text)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        let unmapped: Vec<&String> = src
            .keys()
            .filter(|p| !map_rows.contains(p.as_str()))
            .collect();
        let bases = [root.to_path_buf(), root.join("engine"), crates_dir.clone()];
        let local_data = [
            "assets_baked/",
            "engine/assets_baked/",
            "engine/missions/",
            "extracted/",
            "missions/",
        ];
        let mut missing = Vec::new();
        for t in &tokens {
            if !t.contains('/') || !PATHLIKE.is_match(t) || !WORD.is_match(t) {
                continue;
            }
            let r = t.strip_prefix("./").unwrap_or(t);
            if local_data.contains(&r) {
                continue;
            }
            let want_dir = r.ends_with('/');
            let ok = bases.iter().any(|b| {
                let full = b.join(r);
                if want_dir {
                    full.is_dir()
                } else {
                    full.exists()
                }
            });
            if !ok {
                missing.push(*t);
            }
        }
        let mut drift = Vec::new();
        for c in ROW.captures_iter(&text) {
            let p = c.get(1).unwrap().as_str();
            let n = parse_int(c.get(2).unwrap().as_str())?;
            let full = crates_dir.join(p);
            if full.is_file() {
                let now = wc_l(&full)?;
                if now != n {
                    drift.push(format!("{p}: {n} in the map, {now} now"));
                }
            }
        }
        let now: BTreeMap<&str, u64> = rows.iter().map(|r| (r.name.as_str(), r.lines)).collect();
        for c in CRATE_ROW.captures_iter(&text) {
            let name = c.get(1).unwrap().as_str();
            let n = parse_int(&c.get(2).unwrap().as_str().replace(',', ""))?;
            if let Some(&have) = now.get(name) {
                if have != n {
                    drift.push(format!(
                        "crate {name}: {} src lines in the map, {} now",
                        commas(n),
                        commas(have)
                    ));
                }
            }
        }
        writeln!(
            out,
            "\n--check-map: {} src files, {} not in engine/CRATES.md; {} named paths missing; {} stale line counts",
            src.len(),
            unmapped.len(),
            missing.len(),
            drift.len()
        )?;
        for p in &unmapped {
            writeln!(out, "  NOT IN MAP  {p}")?;
        }
        for t in &missing {
            writeln!(out, "  NO SUCH PATH  {t}")?;
        }
        for d in &drift {
            writeln!(out, "  stale count (info)  {d}")?;
        }
        if !unmapped.is_empty() || !missing.is_empty() {
            rc = 1;
        }
    }

    if strict {
        let over: Vec<&(u64, String)> = big
            .iter()
            .filter(|(n, p)| *n > HARD && !waivers.contains_key(p))
            .collect();
        writeln!(
            out,
            "\n--strict: {} src files over {} lines without a waiver",
            over.len(),
            commas(HARD)
        )?;
        for (n, p) in &over {
            writeln!(out, "  UNWAIVED  {n:>5}  {p}")?;
        }
        if !over.is_empty() {
            rc = 1;
        }
    }
    Ok(rc)
}

/// The crate map: engine/CRATES.md, then each engine/CRATES_*.md part in
/// name order, joined so every part is read as one map.
fn map_text(root: &Path, main: &Path) -> Result<String> {
    let mut parts: Vec<PathBuf> = std::fs::read_dir(root.join("engine"))
        .with_context(|| format!("reading {}", root.join("engine").display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            name.starts_with("CRATES_") && name.ends_with(".md") && p.is_file()
        })
        .collect();
    parts.sort();
    let mut text = read_text(main)?;
    for p in &parts {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&read_text(p)?);
    }
    Ok(text)
}

/// A decimal count from the map (Python int(): ASCII or other decimal digits).
fn parse_int(s: &str) -> Result<u64> {
    let mut n: u64 = 0;
    if s.is_empty() {
        bail!("invalid literal for int(): {s:?}");
    }
    for ch in s.chars() {
        let d = ch
            .to_digit(10)
            .or_else(|| unicode_digit(ch))
            .with_context(|| format!("invalid literal for int(): {s:?}"))?;
        n = n
            .checked_mul(10)
            .and_then(|v| v.checked_add(d as u64))
            .context("count too large")?;
    }
    Ok(n)
}

/// The value of a non-ASCII decimal digit (Unicode Nd blocks are runs of ten).
fn unicode_digit(ch: char) -> Option<u32> {
    const ZEROS: &[u32] = &[
        0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xE50,
        0xED0, 0xF20, 0xFF10,
    ];
    let c = ch as u32;
    ZEROS.iter().find(|&&z| c >= z && c < z + 10).map(|z| c - z)
}

#[cfg(test)]
#[path = "size_report_tests.rs"]
mod tests;
