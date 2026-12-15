//! Chunk walking, disc/directory MISSION.LVL discovery, and gameplay reference
//! loading ported from scripts/version_census.py and scripts/gameplay_missions.py.

use anyhow::{anyhow, bail, Context, Result};
use mungefs::iso::Iso;
use mungefs::xdvdfs::Xdvdfs;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};

/// Resource chunk tags that are leaf resources rather than nested sublevel containers.
const ALL_RESOURCE_TAGS: &[[u8; 4]] = &[
    *b"entc", *b"wpnc", *b"ordc", *b"expc", *b"modl", *b"skel", *b"coll", *b"gmod", *b"tex_",
    *b"wrld", *b"tern", *b"zaa_", *b"zaf_", *b"scr_", *b"font", *b"plan", *b"path", *b"prim",
    *b"PATH", *b"lght", *b"Locl", *b"mcfg", *b"fx__", *b"snd_", *b"anim", *b"bnd_", *b"shdw",
    *b"CLTH", *b"comb", *b"sky_", *b"plnp",
];

/// Loaded gameplay reference table and fingerprinted donor scripts for one game.
#[derive(Debug, Clone)]
pub struct GameReference {
    pub game: String,
    pub table_path: PathBuf,
    pub mission_lvl_sha256: String,
    pub missions: BTreeMap<String, Value>,
    pub source_scripts: BTreeMap<String, Vec<u8>>,
}

/// Normalize a disc or install path relative to _lvl_ps2 / _lvl_xbox / _lvl_pc.
pub fn canonical_path(path: &str) -> String {
    let norm = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<&str> = norm.split('/').collect();
    for marker in ["_lvl_ps2", "_lvl_xbox", "_lvl_pc"] {
        if let Some(pos) = parts.iter().position(|p| *p == marker) {
            parts = parts[pos + 1..].to_vec();
            break;
        }
    }
    parts.join("/")
}

/// True if a JSON value or any nested array/object entry equals "NM" (not measured).
pub fn is_unknown(value: &Value) -> bool {
    match value {
        Value::String(s) => s == "NM",
        Value::Array(items) => items.iter().any(is_unknown),
        Value::Object(map) => map.values().any(is_unknown),
        _ => false,
    }
}

/// Parse a NUL-terminated strict ASCII string from a chunk payload.
pub fn cstr(bytes: &[u8]) -> Result<String> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..end];
    if !slice.is_ascii() {
        bail!("non-ASCII bytes in chunk string");
    }
    Ok(std::str::from_utf8(slice)?.to_owned())
}

/// Iterate strict ucfb sibling chunks matching version_census.iter_chunks.
#[allow(clippy::type_complexity)]
pub fn iter_chunks(buf: &[u8]) -> Result<Vec<([u8; 4], &[u8], usize)>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let end = buf.len();
    while pos < end {
        if end - pos < 8 {
            if buf[pos..end].iter().any(|&b| b != 0) {
                bail!("trailing chunk bytes at {pos}");
            }
            break;
        }
        let tag: [u8; 4] = buf[pos..pos + 4].try_into().unwrap();
        let size = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let stop = pos
            .checked_add(8)
            .and_then(|v| v.checked_add(size))
            .ok_or_else(|| anyhow!("chunk size overflow at {pos}"))?;
        if stop > end {
            bail!("truncated {:?} chunk at {pos}", tag);
        }
        out.push((tag, &buf[pos + 8..stop], pos));
        let pad = (4 - (size % 4)) % 4;
        pos = stop.saturating_add(pad);
    }
    Ok(out)
}

/// Walk a ucfb container and extract every scr_ (NAME -> BODY) entry,
/// keeping the first occurrence per lowercased script name.
pub fn extract_scr_chunks(buf: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    if buf.len() < 4 || &buf[..4] != b"ucfb" {
        bail!("not a ucfb container");
    }
    let mut scripts = BTreeMap::new();
    walk_scr(buf, &mut scripts)?;
    Ok(scripts)
}

fn walk_scr(data: &[u8], out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    for (tag, payload, _at) in iter_chunks(data)? {
        if &tag == b"ucfb" {
            walk_scr(payload, out)?;
        } else if &tag == b"lvl_" {
            for (subtag, subpayload, _subat) in iter_chunks(payload)? {
                if &subtag == b"scr_" {
                    collect_scr(subpayload, out)?;
                } else if !ALL_RESOURCE_TAGS.contains(&subtag) {
                    walk_scr(subpayload, out)?;
                }
            }
        } else if &tag == b"scr_" {
            collect_scr(payload, out)?;
        }
    }
    Ok(())
}

fn collect_scr(payload: &[u8], out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let mut name: Option<String> = None;
    let mut body: Option<&[u8]> = None;
    for (tag, child, _) in iter_chunks(payload)? {
        if &tag == b"NAME" {
            name = Some(cstr(child)?);
        } else if &tag == b"BODY" {
            body = Some(child);
        }
    }
    if let (Some(n), Some(b)) = (name, body) {
        out.entry(n.to_ascii_lowercase())
            .or_insert_with(|| b.to_vec());
    }
    Ok(())
}

fn has_addon_component(rel: &Path) -> bool {
    rel.components().any(|c| {
        c.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case("addon")
    })
}

fn collect_lvl_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading directory {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_lvl_files(&path, out)?;
        } else if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lvl"))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Read the single base MISSION.LVL bytes from a .lvl file, install directory,
/// XDVDFS disc image, or ISO9660 disc image.
pub fn read_mission_lvl(source: &Path) -> Result<Vec<u8>> {
    if source.is_file()
        && source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lvl"))
    {
        return std::fs::read(source).with_context(|| format!("reading {}", source.display()));
    }

    if source.is_dir() {
        let mut candidates = Vec::new();
        collect_lvl_files(source, &mut candidates)?;
        candidates.sort();

        let mut roots = BTreeSet::new();
        for p in &candidates {
            let rel = p.strip_prefix(source).unwrap_or(p);
            if has_addon_component(rel) {
                continue;
            }
            let is_mission = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("mission.lvl"));
            if !is_mission {
                continue;
            }
            if let Some(parent) = p.parent() {
                let parent_name = parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase);
                if matches!(
                    parent_name.as_deref(),
                    Some("_lvl_pc" | "_lvl_ps2" | "_lvl_xbox")
                ) {
                    roots.insert(parent.to_path_buf());
                }
            }
        }
        if roots.len() > 1 {
            bail!("multiple base LVL trees: choose one install/disc");
        }
        let root = roots
            .into_iter()
            .next()
            .unwrap_or_else(|| source.to_path_buf());

        let mut matched = Vec::new();
        for p in candidates {
            let Ok(rel) = p.strip_prefix(&root) else {
                continue;
            };
            if has_addon_component(rel) {
                continue;
            }
            let rel_str = rel.to_string_lossy();
            if canonical_path(&rel_str) == "mission.lvl" {
                matched.push(p);
            }
        }
        if matched.len() != 1 {
            bail!("expected one base MISSION.LVL for source fingerprint");
        }
        return std::fs::read(&matched[0])
            .with_context(|| format!("reading {}", matched[0].display()));
    }

    if source.is_file() {
        // Try XDVDFS first, then ISO9660, matching version_census.disc_entries.
        let f = File::open(source).with_context(|| format!("opening {}", source.display()))?;
        if let Ok(mut xiso) = Xdvdfs::open(f) {
            let matched: Vec<_> = xiso
                .files
                .iter()
                .filter(|entry| {
                    let lower = entry.path.to_ascii_lowercase();
                    lower.ends_with(".lvl")
                        && !lower.split('/').any(|p| p == "addon")
                        && canonical_path(&entry.path) == "mission.lvl"
                })
                .cloned()
                .collect();
            if matched.len() != 1 {
                bail!("expected one base MISSION.LVL for source fingerprint");
            }
            return xiso
                .read_file(&matched[0])
                .map_err(|e| anyhow!("reading MISSION.LVL from XDVDFS: {e}"));
        }

        let f = File::open(source).with_context(|| format!("opening {}", source.display()))?;
        let mut iso =
            Iso::open(f).map_err(|_| anyhow!("unknown disc format: expected ISO9660 or XDVDFS"))?;
        let matched: Vec<usize> = iso
            .files
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let lower = entry.path.to_ascii_lowercase();
                lower.ends_with(".lvl")
                    && !lower.split('/').any(|p| p == "addon")
                    && canonical_path(&entry.path) == "mission.lvl"
            })
            .map(|(i, _)| i)
            .collect();
        if matched.len() != 1 {
            bail!("expected one base MISSION.LVL for source fingerprint");
        }
        let target = &iso.files[matched[0]];
        let copy = mungefs::iso::IsoFile {
            path: target.path.clone(),
            lba: target.lba,
            size: target.size,
        };
        return iso
            .read_file(&copy)
            .map_err(|e| anyhow!("reading MISSION.LVL from ISO9660: {e}"));
    }

    bail!("input does not exist: {}", source.display());
}

/// Compute lowercase hex SHA-256 of bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Load and fingerprint gameplay correction tables matching gameplay_missions.load.
pub fn load_gameplay_references(
    paths: &[PathBuf],
    sources: &BTreeMap<String, PathBuf>,
    require_source: bool,
) -> Result<BTreeMap<String, GameReference>> {
    let mut result = BTreeMap::new();
    for path in paths {
        let raw_json = std::fs::read(path)
            .with_context(|| format!("reading correction table {}", path.display()))?;
        let doc: Value = serde_json::from_slice(&raw_json)
            .with_context(|| format!("parsing correction table {}", path.display()))?;
        let schema = doc.get("schema").and_then(Value::as_i64);
        let reference = doc.get("reference").and_then(Value::as_str);
        if schema != Some(2) || reference != Some("ps2-v1") {
            bail!(
                "unsupported mission correction revision: {}",
                path.display()
            );
        }
        let game = doc
            .get("game")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if (game != "bf1" && game != "bf2") || result.contains_key(&game) {
            bail!("only one correction source per game is allowed");
        }
        let files = doc
            .get("files")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("correction table missing files array"))?;

        let expected = files
            .iter()
            .find(|row| row.get("file").and_then(Value::as_str) == Some("mission.lvl"))
            .and_then(|row| row.get("sha256").and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned();

        let mut source_scripts = BTreeMap::new();
        if require_source {
            let Some(source) = sources.get(&game) else {
                bail!("{game}: mission corrections require --gameplay-source {game}=SOURCE");
            };
            let raw_lvl = read_mission_lvl(source).with_context(|| {
                format!(
                    "{game}: failed reading MISSION.LVL from {}",
                    source.display()
                )
            })?;
            let actual = sha256_hex(&raw_lvl);
            if actual != expected {
                bail!("{game}: unknown MISSION.LVL fingerprint; no corrections were applied");
            }
            source_scripts = extract_scr_chunks(&raw_lvl)?;
        }

        let mut missions: BTreeMap<String, Value> = BTreeMap::new();
        for file in files {
            if let Some(rows) = file.get("missions").and_then(Value::as_array) {
                for row in rows {
                    let name = row
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow!("mission entry missing name"))?;
                    let title = name.to_ascii_lowercase();
                    let facts = row
                        .get("facts")
                        .cloned()
                        .ok_or_else(|| anyhow!("mission entry {title} missing facts"))?;
                    if let Some(prev) = missions.get(&title) {
                        if prev != &facts {
                            bail!("ambiguous canonical mission {game}/{title}");
                        }
                    } else {
                        missions.insert(title, facts);
                    }
                }
            }
        }

        result.insert(
            game.clone(),
            GameReference {
                game,
                table_path: path.clone(),
                mission_lvl_sha256: expected,
                missions,
                source_scripts,
            },
        );
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        let pad = (4 - (payload.len() % 4)) % 4;
        out.resize(out.len() + pad, 0);
        out
    }

    #[test]
    fn canonical_path_strips_lvl_markers() {
        assert_eq!(
            canonical_path("Data\\_LVL_XBOX\\MISSION.LVL"),
            "mission.lvl"
        );
        assert_eq!(canonical_path("foo/bar/_lvl_ps2/sub/a.lvl"), "sub/a.lvl");
        assert_eq!(canonical_path("plain/path.lvl"), "plain/path.lvl");
    }

    #[test]
    fn is_unknown_detects_nm_recursively() {
        assert!(is_unknown(&serde_json::json!("NM")));
        assert!(is_unknown(&serde_json::json!([1, "NM"])));
        assert!(is_unknown(&serde_json::json!({"1": {"a": "NM"}})));
        assert!(!is_unknown(&serde_json::json!({"1": 20, "2": null})));
    }

    #[test]
    fn extract_scr_chunks_walks_nested_lvl_and_keeps_first() {
        let scr1 = chunk(
            b"scr_",
            &[chunk(b"NAME", b"FooScript\0"), chunk(b"BODY", b"first")].concat(),
        );
        let scr2 = chunk(
            b"scr_",
            &[chunk(b"NAME", b"fooscript\0"), chunk(b"BODY", b"second")].concat(),
        );
        let sublevel = chunk(b"\x12\x34\x56\x78", &[scr1, scr2].concat());
        let lvl = chunk(b"lvl_", &sublevel);
        let ucfb = chunk(b"ucfb", &lvl);

        let scripts = extract_scr_chunks(&ucfb).unwrap();
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts.get("fooscript").unwrap(), b"first");
    }

    #[test]
    fn load_gameplay_references_checks_sha256_and_extracts_scripts() {
        let scr = chunk(
            b"scr_",
            &[
                chunk(b"NAME", b"test_con\0"),
                chunk(b"BODY", b"\x1bLua\x50"),
            ]
            .concat(),
        );
        let ucfb = chunk(b"ucfb", &scr);
        let hash = sha256_hex(&ucfb);

        let tmp =
            std::env::temp_dir().join(format!("missiongen_census_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let lvl_path = tmp.join("mission.lvl");
        std::fs::write(&lvl_path, &ucfb).unwrap();

        let table_path = tmp.join("bf2-test.json");
        let table = serde_json::json!({
            "schema": 2,
            "reference": "ps2-v1",
            "game": "bf2",
            "files": [{
                "file": "mission.lvl",
                "sha256": hash,
                "missions": [{
                    "name": "Test_Con",
                    "facts": {"units": {"1": 20, "2": 20}}
                }]
            }]
        });
        std::fs::write(&table_path, serde_json::to_vec(&table).unwrap()).unwrap();

        let mut sources = BTreeMap::new();
        sources.insert("bf2".to_owned(), lvl_path);
        let loaded = load_gameplay_references(&[table_path], &sources, true).unwrap();
        let bf2 = loaded.get("bf2").unwrap();
        assert!(bf2.missions.contains_key("test_con"));
        assert_eq!(bf2.source_scripts.get("test_con").unwrap(), b"\x1bLua\x50");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
