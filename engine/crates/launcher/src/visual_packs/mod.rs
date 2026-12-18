//! Optional texture packs the player drops into `openbf_data/visual_packs/`.
//!
//! Discovery, manifest validation and matching follow docs/visual-packs.md and
//! behave like the old scripts/visual_packs.py: the same packs are found, the same
//! targets are installed, missing or mismatched, and the same errors stop a
//! build. `apply` writes the matched payloads into the built game.
//!
//! A pack never edits stock files. Removing or disabling every pack and
//! applying again gives back the stock game.

pub mod apply;
pub mod formats;
pub mod hd;
pub mod look;
#[cfg(test)]
mod look_tests;
#[cfg(test)]
mod tests;

use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// The first audited static draw mesh. No terrain, sides, attachments or skins.
pub const STATIC_MODELS: &[&str] = &["bf1_rhn2/models/rhn_bldg_catacombs_wall.glb"];

/// Draw-only companion targets (`<map>/presentation/models/<name>.glb`) and
/// the stock model each one stands beside.
pub fn presentation_models() -> &'static BTreeMap<String, String> {
    static MODELS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    MODELS.get_or_init(|| {
        let list: Vec<String> = serde_json::from_str(include_str!(
            "../../../game/src/assets/presentation_models.json"
        ))
        .expect("presentation_models.json");
        list.into_iter()
            .map(|stock| {
                (
                    stock.replacen("/models/", "/presentation/models/", 1),
                    stock,
                )
            })
            .collect()
    })
}

/// What a target replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Ktx2,
    Glb,
}

impl Kind {
    fn ext(self) -> &'static str {
        match self {
            Kind::Ktx2 => "ktx2",
            Kind::Glb => "glb",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Target {
    pub path: String,
    pub kind: Kind,
    pub sha256: Vec<String>,
    pub placement_sha256: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Replacement {
    pub file: String,
    pub source: PathBuf,
    pub targets: Vec<Target>,
}

#[derive(Clone, Debug)]
pub struct Pack {
    pub name: String,
    pub root: PathBuf,
    pub replacements: Vec<Replacement>,
    /// The pack.json look section (look.rs), if any.
    pub look: Option<look::PackLook>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Installed,
    Missing,
    HashMismatch,
    /// Only in a survey: a second pack matched an installed target.
    Duplicate,
    /// Only in a survey: the target failed a compatibility check.
    Invalid,
}

#[derive(Clone, Debug, Serialize)]
pub struct Placement {
    pub path: String,
    pub accepted_sha256: Vec<String>,
    pub stock_sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TargetResult {
    pub pack: String,
    pub file: String,
    pub path: String,
    pub accepted_sha256: Vec<String>,
    pub stock_sha256: Option<String>,
    pub replacement_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PackInfo {
    pub name: String,
    pub manifest_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ignored {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub packs: usize,
    pub installed: usize,
    pub missing: usize,
    pub hash_mismatch: usize,
    pub duplicate: usize,
    pub invalid: usize,
    pub originals_hashed: usize,
    pub ignored: usize,
}

/// Everything discovery and matching found, written to `logs/visual_packs.json`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub lookup: String,
    pub packs: Vec<PackInfo>,
    /// Packs the player switched off: listed, not read.
    pub disabled: Vec<String>,
    pub ignored: Vec<Ignored>,
    pub targets: Vec<TargetResult>,
    pub warnings: Vec<String>,
    /// Survey only: errors that would stop an apply, by pack.
    pub errors: Vec<(String, String)>,
    pub counts: Counts,
    /// The merged look data of every pack (look.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<look::LookPlan>,
}

/// The archive name and payload file of every installed target, sorted.
pub type Mapping = Vec<(String, PathBuf)>;

// ---------- paths ----------

/// A manifest path: POSIX, relative, no traversal, drives, streams or device names.
pub fn relative(value: &Value) -> Result<&str> {
    let unsafe_path = || {
        anyhow!(
            "unsafe relative path {}; use forward slashes without drives, links or traversal",
            py_repr(value)
        )
    };
    let s = value.as_str().ok_or_else(unsafe_path)?;
    if !relative_ok(s) {
        return Err(unsafe_path());
    }
    Ok(s)
}

fn relative_ok(s: &str) -> bool {
    if s.is_empty()
        || s.contains('\\')
        || s.contains(':')
        || s.chars().any(|c| (c as u32) < 32 || "<>\"|?*".contains(c))
    {
        return false;
    }
    s.split('/').all(|p| {
        !(p.is_empty()
            || p == "."
            || p == ".."
            || p.ends_with(' ')
            || p.ends_with('.')
            || is_device(p))
    })
}

fn is_device(part: &str) -> bool {
    let head = part.split('.').next().unwrap_or("").to_ascii_uppercase();
    matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (head.len() == 4
            && (head.starts_with("COM") || head.starts_with("LPT"))
            && matches!(head.as_bytes()[3], b'1'..=b'9'))
}

fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{s}'"),
        other => other.to_string(),
    }
}

/// Resolve links like Python's Path.resolve(): the existing part canonical,
/// the rest appended.
fn resolve_path(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(mut out) = std::fs::canonicalize(&cur) {
            for part in rest.iter().rev() {
                if part == ".." {
                    out.pop();
                } else if part != "." {
                    out.push(part);
                }
            }
            return out;
        }
        match (cur.file_name(), cur.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_owned());
                cur = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// `root/name` as a regular file that stays inside `root`; with `missing`,
/// None when it does not exist.
pub fn child(root: &Path, name: &str, missing: bool) -> Result<Option<PathBuf>> {
    if !relative_ok(name) {
        bail!(
            "unsafe relative path '{name}'; use forward slashes without drives, links or traversal"
        );
    }
    let path = root.join(name);
    if !resolve_path(&path).starts_with(resolve_path(root)) {
        bail!("{}: link escapes its root", path.display());
    }
    let is_link = path.symlink_metadata().is_ok_and(|m| m.is_symlink());
    if missing && !path.exists() && !is_link {
        return Ok(None);
    }
    let meta = std::fs::metadata(&path).with_context(|| path.display().to_string())?;
    if !meta.is_file() {
        bail!("{}: expected a regular file", path.display());
    }
    Ok(Some(resolve_path(&path)))
}

/// SHA256 of a file, lowercase hex.
pub fn digest_file(path: &Path) -> Result<String> {
    extensions::digest::sha256_file(path).with_context(|| path.display().to_string())
}

pub use extensions::digest::sha256_hex as digest_bytes;

/// What a baked path may be replaced with.
pub fn target_kind(name: &str) -> Result<Kind> {
    let parts: Vec<&str> = name.split('/').collect();
    let dirs = &parts[..parts.len() - 1];
    if name.ends_with(".ktx2")
        && (dirs.contains(&"textures") || (parts.len() == 3 && parts[1] == "load"))
    {
        return Ok(Kind::Ktx2);
    }
    if STATIC_MODELS.contains(&name) || presentation_models().contains_key(name) {
        return Ok(Kind::Glb);
    }
    bail!("{name}: unsupported presentation target; use native textures or an audited static GLB path (see docs/visual-packs.md)")
}

fn fields(row: &Value, keys: &[&str], at: &str) -> Result<()> {
    let ok = row
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)));
    if !ok {
        bail!("{at}: expected only {}", keys.join(", "));
    }
    Ok(())
}

fn is_hash(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

// ---------- discovery ----------

fn sorted_children(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = std::fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    out.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    Ok(out)
}

fn is_symlink(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_symlink())
}

struct Discovery<'a> {
    root: PathBuf,
    report: Report,
    packs: Vec<Pack>,
    disabled: &'a dyn Fn(&str) -> bool,
    /// Survey: a bad pack goes to report.errors and discovery carries on.
    lenient: bool,
}

impl Discovery<'_> {
    fn label(&self, path: &Path) -> String {
        if path == self.root {
            return self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/")
    }

    fn ignore(&mut self, path: &Path, reason: &str) {
        let path = self.label(path);
        self.report.ignored.push(Ignored {
            path,
            reason: reason.to_owned(),
        });
    }

    fn visit(&mut self, folder: &Path) -> Result<()> {
        let manifest = folder.join("pack.json");
        if folder != self.root && is_symlink(folder) {
            self.ignore(folder, "symlink; not followed or installed");
        } else if !folder.is_dir() {
            self.ignore(
                folder,
                "expected a pack directory with pack.json; archives, previews and tools are not installed",
            );
        } else if manifest.exists() || is_symlink(&manifest) {
            let name = self.label(folder);
            if (self.disabled)(&name) {
                self.report.disabled.push(name);
            } else {
                let ignored = self.report.ignored.len();
                if let Err(e) = self.read_pack(folder) {
                    let msg = format!("{name}/pack.json: {e:#}");
                    if !self.lenient {
                        bail!(msg);
                    }
                    // Drop what the failed pack half reported; keep its name.
                    self.report.ignored.truncate(ignored);
                    self.report.errors.push((name, msg));
                }
            }
        } else {
            let found = |d: &Self| d.packs.len() + d.report.disabled.len() + d.report.errors.len();
            let before = (found(self), self.report.ignored.len());
            let children = sorted_children(folder).map_err(|e| {
                anyhow!("{}: cannot read bundle directory: {e}", self.label(folder))
            })?;
            for path in children {
                self.visit(&path)?;
            }
            if folder != self.root && found(self) == before.0 {
                // Report a nonpack subtree once; never call a containing bundle ignored.
                self.report.ignored.truncate(before.1);
                self.ignore(folder, "no pack.json found; not installed");
            }
        }
        Ok(())
    }

    fn read_pack(&mut self, folder: &Path) -> Result<()> {
        let manifest = child(folder, "pack.json", false)?.unwrap();
        let text = String::from_utf8(std::fs::read(&manifest)?)
            .map_err(|_| anyhow!("pack.json is not UTF-8"))?;
        let doc = formats::json_text(&text)?;
        // version, then replacements, a look section (look.rs) or both.
        let keys_ok = doc.as_object().is_some_and(|o| {
            o.contains_key("version")
                && (o.contains_key("replacements") || o.contains_key("look"))
                && o.keys()
                    .all(|k| ["version", "replacements", "look"].contains(&k.as_str()))
        });
        if !keys_ok {
            bail!("manifest: expected only version, replacements, look");
        }
        let version_ok = formats::strict_int(&doc["version"]) == Some(1);
        let empty = Vec::new();
        let rows = match doc.get("replacements") {
            None => Some(&empty),
            Some(r) => r.as_array().filter(|r| !r.is_empty()),
        };
        let Some(rows) = rows.filter(|_| version_ok) else {
            bail!("expected version 1 and a nonempty replacements array");
        };
        let models = presentation_models();
        let mut pack = Pack {
            name: self.label(folder),
            root: folder.to_path_buf(),
            replacements: Vec::new(),
            look: None,
        };
        let mut used: BTreeSet<String> = BTreeSet::from(["pack.json".to_owned()]);
        if let Some(section) = doc.get("look") {
            let look = look::read_section(folder, section)?;
            if let Some(g) = &look.grade {
                used.insert(g.file.clone());
            }
            pack.look = Some(look);
        }
        for (index, row) in rows.iter().enumerate() {
            let at = format!("replacements[{index}]");
            fields(row, &["file", "targets"], &at)?;
            let file = relative(&row["file"])?.to_owned();
            let source = child(folder, &file, false)?.unwrap();
            let Some(targets) = row["targets"].as_array().filter(|t| !t.is_empty()) else {
                bail!("{at}: targets must be a nonempty array");
            };
            let mut parsed = Vec::new();
            for target in targets {
                let companion = target
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(|p| models.contains_key(p));
                let keys: &[&str] = if companion {
                    &["path", "sha256", "placement_sha256"]
                } else {
                    &["path", "sha256"]
                };
                fields(target, keys, &at)?;
                let name = relative(&target["path"])?.to_owned();
                let kind = target_kind(&name)?;
                if !file.ends_with(&format!(".{}", kind.ext())) {
                    bail!("{at}: replacement file extension must match target {name}");
                }
                let mut lists = Vec::new();
                for key in &keys[1..] {
                    let hashes = target[*key].as_array().filter(|h| !h.is_empty());
                    let Some(hashes) = hashes.filter(|h| h.iter().all(is_hash)) else {
                        bail!("{at}: {key} must list accepted baked original SHA256 hashes (64 hex characters)");
                    };
                    lists.push(
                        hashes
                            .iter()
                            .map(|h| h.as_str().unwrap().to_ascii_lowercase())
                            .collect::<Vec<_>>(),
                    );
                }
                let mut lists = lists.into_iter();
                parsed.push(Target {
                    path: name,
                    kind,
                    sha256: lists.next().unwrap(),
                    placement_sha256: lists.next(),
                });
            }
            pack.replacements.push(Replacement {
                file: file.clone(),
                source,
                targets: parsed,
            });
            used.insert(file);
        }
        // Inventory extras; never discover packs inside a manifest-bearing root.
        self.walk_extras(folder, folder, &used)?;
        self.report.packs.push(PackInfo {
            name: pack.name.clone(),
            manifest_sha256: digest_file(&manifest)?,
        });
        self.packs.push(pack);
        Ok(())
    }

    /// os.walk order: this folder's symlink directories and loose files, then
    /// each real subdirectory, all sorted by name.
    fn walk_extras(&mut self, pack: &Path, dir: &Path, used: &BTreeSet<String>) -> Result<()> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for path in sorted_children(dir)? {
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
        let mut real = Vec::new();
        for d in dirs {
            if is_symlink(&d) {
                self.ignore(&d, "symlink directory; not followed or installed");
            } else {
                real.push(d);
            }
        }
        for f in files {
            let rel = f
                .strip_prefix(pack)
                .unwrap_or(&f)
                .components()
                .filter_map(|c| match c {
                    Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if !used.contains(&rel) {
                self.ignore(&f, "not named by pack.json; not installed");
            }
        }
        for d in real {
            self.walk_extras(pack, &d, used)?;
        }
        Ok(())
    }
}

/// Find pack roots below `lookup`. A folder holding `pack.json` owns its whole
/// subtree. Packs `disabled` names are listed and never read. An absent
/// lookup is no packs unless `explicit`.
pub fn discover(
    lookup: &Path,
    explicit: bool,
    disabled: &dyn Fn(&str) -> bool,
) -> Result<(Vec<Pack>, Report)> {
    discover_with(lookup, explicit, disabled, false)
}

/// [`discover`] for the launcher's pack list: a pack whose manifest or files
/// are bad is left out and named in `report.errors`, so every other pack
/// still shows. Folder-level problems still fail.
pub fn discover_lenient(
    lookup: &Path,
    explicit: bool,
    disabled: &dyn Fn(&str) -> bool,
) -> Result<(Vec<Pack>, Report)> {
    discover_with(lookup, explicit, disabled, true)
}

fn discover_with(
    lookup: &Path,
    explicit: bool,
    disabled: &dyn Fn(&str) -> bool,
    lenient: bool,
) -> Result<(Vec<Pack>, Report)> {
    let root = if lookup.is_absolute() {
        lookup.to_path_buf()
    } else {
        std::env::current_dir()?.join(lookup)
    };
    let mut d = Discovery {
        root: root.clone(),
        report: Report {
            lookup: root.display().to_string(),
            ..Report::default()
        },
        packs: Vec::new(),
        disabled,
        lenient,
    };
    if !root.exists() {
        if explicit {
            bail!(
                "{}: folder is missing; create it or omit the option",
                root.display()
            );
        }
        return Ok((Vec::new(), d.report));
    }
    if !root.is_dir() {
        bail!(
            "{}: visual pack lookup must be a pack or a directory containing pack folders",
            root.display()
        );
    }
    d.visit(&root).map_err(|e| {
        anyhow!("visual packs: {e:#}; fix or remove the pack folder and apply packs again")
    })?;
    Ok((d.packs, d.report))
}

// ---------- matching ----------

/// Where stock originals are read from: a baked folder or the built game.
pub trait StockSource {
    /// The original's SHA256, None when it does not exist.
    fn digest(&self, name: &str) -> Result<Option<String>>;
    /// The original's bytes (only called when it exists).
    fn read(&self, name: &str) -> Result<Vec<u8>>;
}

/// A baked asset folder, read with the same link and file rules as a pack.
pub struct DirStock(pub PathBuf);

impl StockSource for DirStock {
    fn digest(&self, name: &str) -> Result<Option<String>> {
        child(&self.0, name, true)?
            .map(|p| digest_file(&p))
            .transpose()
    }
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        let path = child(&self.0, name, false)?.unwrap();
        Ok(std::fs::read(path)?)
    }
}

/// Python's str.casefold for the paths packs name (ASCII plus German sharp s).
fn casefold(s: &str) -> String {
    s.to_lowercase().replace('\u{df}', "ss")
}

enum Payload {
    Ktx2(formats::Ktx2),
    Glb(formats::Glb),
}

fn parse(kind: Kind, raw: &[u8]) -> Result<Payload> {
    Ok(match kind {
        Kind::Ktx2 => Payload::Ktx2(formats::ktx2(raw)?),
        Kind::Glb => Payload::Glb(formats::glb(raw)?),
    })
}

fn compatible(stock: &Payload, payload: &Payload) -> Result<()> {
    match (stock, payload) {
        (Payload::Ktx2(a), Payload::Ktx2(b)) => formats::compatible_texture(a, b),
        (Payload::Glb(a), Payload::Glb(b)) => formats::compatible_mesh(a, b),
        _ => bail!("replacement file extension must match its target"),
    }
}

/// Validate every payload and match each target against its stock original
/// (hashed once per path). Strict: the first error or duplicate stops, as
/// setup does. A survey (`strict` false) records errors per pack and
/// marks duplicates instead, for the launcher's pack list.
pub fn resolve(
    packs: &[Pack],
    report: &mut Report,
    stock: &dyn StockSource,
    strict: bool,
) -> Result<Mapping> {
    let models = presentation_models();
    let mut mapping = Vec::new();
    let mut installed: HashMap<String, String> = HashMap::new();
    let mut hashes: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut hash = |name: &str| -> Result<Option<String>> {
        if let Some(h) = hashes.get(name) {
            return Ok(h.clone());
        }
        let h = stock.digest(name)?;
        hashes.insert(name.to_owned(), h.clone());
        Ok(h)
    };
    for pack in packs {
        for row in &pack.replacements {
            let result: Result<()> = (|| {
                let raw =
                    std::fs::read(&row.source).with_context(|| row.source.display().to_string())?;
                let replacement_sha256 = digest_bytes(&raw);
                let kind = if row.file.ends_with(".ktx2") {
                    Kind::Ktx2
                } else {
                    Kind::Glb
                };
                // Invalid payloads fail even when no original matches.
                let payload = parse(kind, &raw)?;
                drop(raw);
                for target in &row.targets {
                    let name = &target.path;
                    let stock_name = models.get(name).unwrap_or(name);
                    let actual = hash(stock_name)?;
                    let mut result = TargetResult {
                        pack: pack.name.clone(),
                        file: row.file.clone(),
                        path: name.clone(),
                        accepted_sha256: target.sha256.clone(),
                        stock_sha256: actual.clone(),
                        replacement_sha256: replacement_sha256.clone(),
                        stock_path: None,
                        placement: None,
                        status: Status::Missing,
                        reason: None,
                    };
                    if models.contains_key(name) {
                        result.stock_path = Some(stock_name.clone());
                        let placement = format!(
                            "{}/manifest.ron",
                            name.split('/').next().unwrap_or_default()
                        );
                        let stock_sha256 = hash(&placement)?;
                        result.placement = Some(Placement {
                            path: placement,
                            accepted_sha256: target.placement_sha256.clone().unwrap_or_default(),
                            stock_sha256,
                        });
                    }
                    let placement_ok = result.placement.as_ref().is_none_or(|p| {
                        p.stock_sha256
                            .as_ref()
                            .is_some_and(|h| p.accepted_sha256.contains(h))
                    });
                    match &actual {
                        None => result.status = Status::Missing,
                        Some(h) if !target.sha256.contains(h) => {
                            result.status = Status::HashMismatch
                        }
                        Some(_) if !placement_ok => {
                            result.status = Status::HashMismatch;
                            result.reason =
                                Some("stock placement manifest is missing or unfamiliar".into());
                        }
                        Some(_) => {
                            // Case-fold: installed packs must work on case-insensitive hosts.
                            let key = casefold(name);
                            if let Some(owner) = installed.get(&key) {
                                let msg = format!("duplicate matching target {name}: {owner} and {}; remove one pack or mapping", pack.name);
                                if strict {
                                    bail!(msg);
                                }
                                result.status = Status::Duplicate;
                                result.reason = Some(msg);
                            } else {
                                let original = parse(target.kind, &stock.read(stock_name)?)?;
                                match compatible(&original, &payload) {
                                    Ok(()) => {
                                        installed.insert(key, pack.name.clone());
                                        mapping.push((
                                            format!("assets_baked/{name}"),
                                            row.source.clone(),
                                        ));
                                        result.status = Status::Installed;
                                    }
                                    Err(e) if strict => return Err(e),
                                    Err(e) => {
                                        result.status = Status::Invalid;
                                        result.reason = Some(format!("{name}: {e:#}"));
                                    }
                                }
                            }
                        }
                    }
                    report.targets.push(result);
                }
                Ok(())
            })();
            if let Err(e) = result {
                let msg = format!("{}/{}: {e:#}", pack.name, row.file);
                if strict {
                    bail!("visual packs: {msg}; fix or remove the pack and apply packs again");
                }
                report.errors.push((pack.name.clone(), msg));
            }
        }
    }
    for pack in packs {
        let any = report
            .targets
            .iter()
            .any(|t| t.pack == pack.name && t.status == Status::Installed);
        // A look-only pack replaces no files.
        if !any && !pack.replacements.is_empty() {
            report.warnings.push(format!("visual pack '{}' matched no baked originals; check source profile, paths and accepted hashes", pack.name));
        }
    }
    let count = |s: Status| report.targets.iter().filter(|t| t.status == s).count();
    report.counts = Counts {
        packs: packs.len(),
        installed: count(Status::Installed),
        missing: count(Status::Missing),
        hash_mismatch: count(Status::HashMismatch),
        duplicate: count(Status::Duplicate),
        invalid: count(Status::Invalid),
        originals_hashed: hashes.values().filter(|h| h.is_some()).count(),
        ignored: report.ignored.len(),
    };
    look::merge(packs, report, strict)?;
    mapping.sort();
    Ok(mapping)
}

/// Short console summary of a report.
pub fn summary(report: &Report) -> Vec<String> {
    let c = &report.counts;
    let mut lines = vec![format!(
        "Texture packs: {} found, {} installed, {} missing, {} hash mismatch; {} originals hashed.",
        c.packs, c.installed, c.missing, c.hash_mismatch, c.originals_hashed
    )];
    if !report.disabled.is_empty() {
        lines.push(format!("  {} switched off", report.disabled.len()));
    }
    for row in report.ignored.iter().take(5) {
        lines.push(format!("  ignored {}: {}", row.path, row.reason));
    }
    if report.ignored.len() > 5 {
        lines.push(format!(
            "  {} more ignored files listed in logs/visual_packs.json",
            report.ignored.len() - 5
        ));
    }
    lines.extend(report.warnings.iter().map(|w| format!("WARNING: {w}")));
    lines
}
