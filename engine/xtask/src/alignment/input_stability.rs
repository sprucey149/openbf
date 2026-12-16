//! Content/stat receipts for alignment inputs and the measuring program
//! (port of scripts/render_input_stability.py).

use crate::alignment::fingerprint::{digest_any, digest_val};
use crate::json::{self, Style, Value};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const ASSET_SUFFIXES: &[&str] = &[".glb", ".ron", ".ktx2", ".json"];
const SOURCE_SUFFIXES: &[&str] = &[".py", ".rs", ".wgsl", ".toml", ".lock", ".json"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRecord {
    pub path: String,
    pub sha256: String,
    pub stat: [i64; 6],
    pub link_stat: [i64; 6],
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DirLinkRecord {
    pub path: String,
    pub target: String,
    pub stat: [i64; 6],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DirScan {
    pub files: Vec<FileRecord>,
    pub directory_links: Vec<DirLinkRecord>,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SourcePart {
    Dir(DirScan),
    File(FileRecord),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceSnapshot {
    #[serde(with = "json::ordered_map")]
    pub parts: Vec<(String, SourcePart)>,
    pub content_sha256: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputSnapshot {
    #[serde(with = "json::ordered_map")]
    pub roots: Vec<(String, String)>,
    #[serde(with = "json::ordered_map")]
    pub records: Vec<(String, DirScan)>,
    pub source: Option<SourceSnapshot>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StabilityReceipt {
    pub schema: i64,
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub before: InputSnapshot,
    pub after: InputSnapshot,
    pub reason: Option<String>,
}

#[cfg(unix)]
pub fn stat_record(meta: &Metadata) -> [i64; 6] {
    use std::os::unix::fs::MetadataExt;
    [
        meta.dev() as i64,
        meta.ino() as i64,
        meta.mode() as i64,
        meta.size() as i64,
        meta.mtime() * 1_000_000_000 + meta.mtime_nsec(),
        meta.ctime() * 1_000_000_000 + meta.ctime_nsec(),
    ]
}

#[cfg(not(unix))]
pub fn stat_record(meta: &Metadata) -> [i64; 6] {
    let m = crate::alignment::fmath_exact::mtime_ns(meta);
    [0, 0, 0, meta.len() as i64, m, 0]
}

pub fn file_record_typed(path: &Path, relative: &str) -> Result<FileRecord> {
    let link_before = stat_record(&fs::symlink_metadata(path)?);
    let mut stream = File::open(path)?;
    let before = stat_record(&stream.metadata()?);
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    let after = stat_record(&stream.metadata()?);
    drop(stream);
    let path_stat = stat_record(&fs::metadata(path)?);
    let link_after_meta = fs::symlink_metadata(path)?;
    let link_after = stat_record(&link_after_meta);
    if before != after || after != path_stat || link_before != link_after {
        bail!("alignment input changed during read: {}", path.display());
    }
    let link = if link_after_meta.file_type().is_symlink() {
        Some(fs::read_link(path)?.to_string_lossy().into_owned())
    } else {
        None
    };
    Ok(FileRecord {
        path: relative.to_string(),
        sha256: format!("{:x}", sha.finalize()),
        stat: after,
        link_stat: link_after,
        link,
    })
}

fn has_suffix(path: &Path, suffixes: &[&str]) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let dot_ext = format!(".{}", ext.to_ascii_lowercase());
    suffixes.contains(&dot_ext.as_str())
}

pub fn scan_typed(root: &Path, suffixes: &[&str]) -> Result<DirScan> {
    if !root.is_dir() {
        bail!("alignment input directory absent: {}", root.display());
    }
    let mut files = Vec::new();
    let mut links = Vec::new();
    fn walk(
        folder: &Path,
        relative: &Path,
        ancestors: &HashSet<PathBuf>,
        suffixes: &[&str],
        files: &mut Vec<FileRecord>,
        links: &mut Vec<DirLinkRecord>,
    ) -> Result<()> {
        let resolved = fs::canonicalize(folder)?;
        if ancestors.contains(&resolved) {
            bail!("cyclic alignment input directory: {}", folder.display());
        }
        let mut next_anc = ancestors.clone();
        next_anc.insert(resolved);
        let mut entries: Vec<PathBuf> = fs::read_dir(folder)?
            .map(|e| Ok(e?.path()))
            .collect::<Result<Vec<_>>>()?;
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap();
            let rel_child = relative.join(name);
            let key = rel_child.to_string_lossy().into_owned();
            if path.is_dir() {
                let lmeta = fs::symlink_metadata(&path)?;
                let before = stat_record(&lmeta);
                let is_link = lmeta.file_type().is_symlink();
                if is_link {
                    links.push(DirLinkRecord {
                        path: key,
                        target: fs::read_link(&path)?.to_string_lossy().into_owned(),
                        stat: before,
                    });
                }
                walk(&path, &rel_child, &next_anc, suffixes, files, links)?;
                if is_link && before != stat_record(&fs::symlink_metadata(&path)?) {
                    bail!("alignment input directory link changed: {}", path.display());
                }
            } else if has_suffix(&path, suffixes) {
                files.push(file_record_typed(&path, &key)?);
            }
        }
        Ok(())
    }
    walk(
        root,
        Path::new(""),
        &HashSet::new(),
        suffixes,
        &mut files,
        &mut links,
    )?;
    let sha256 = digest_any(&(&files, &links))?;
    Ok(DirScan {
        files,
        directory_links: links,
        sha256,
    })
}

pub fn source_snapshot_typed(repo_root: &Path) -> Result<SourceSnapshot> {
    let mut parts: Vec<(String, SourcePart)> = Vec::new();
    parts.push((
        "scripts".into(),
        SourcePart::Dir(scan_typed(&repo_root.join("scripts"), SOURCE_SUFFIXES)?),
    ));
    let engine = repo_root.join("engine");
    if engine.join("crates").is_dir() {
        parts.push((
            "engine/crates".into(),
            SourcePart::Dir(scan_typed(&engine.join("crates"), SOURCE_SUFFIXES)?),
        ));
        if engine.join("xtask/src").is_dir() {
            parts.push((
                "engine/xtask".into(),
                SourcePart::Dir(scan_typed(&engine.join("xtask"), SOURCE_SUFFIXES)?),
            ));
        }
        for name in ["Cargo.toml", "Cargo.lock"] {
            if engine.join(name).is_file() {
                let key = format!("engine/{name}");
                parts.push((
                    key.clone(),
                    SourcePart::File(file_record_typed(&engine.join(name), &key)?),
                ));
            }
        }
    }
    let mut content: Vec<(&str, &str, &str)> = Vec::new();
    for (prefix, part) in &parts {
        match part {
            SourcePart::Dir(dir) => {
                for row in &dir.files {
                    content.push((prefix.as_str(), row.path.as_str(), row.sha256.as_str()));
                }
            }
            SourcePart::File(row) => {
                content.push((prefix.as_str(), row.path.as_str(), row.sha256.as_str()));
            }
        }
    }
    #[derive(Serialize)]
    struct PartsMap<'a>(#[serde(with = "json::ordered_map")] &'a [(String, SourcePart)]);
    let content_sha256 = digest_any(&content)?;
    let sha256 = digest_any(&PartsMap(&parts))?;
    Ok(SourceSnapshot {
        parts,
        content_sha256,
        sha256,
    })
}

/// Python dict of roots: reference first, then each case in order.
pub type Roots = Vec<(String, String)>;

fn roots_insert(out: &mut Roots, key: String, value: String) {
    if let Some((_, slot)) = out.iter_mut().find(|(k, _)| *k == key) {
        *slot = value;
    } else {
        out.push((key, value));
    }
}

pub fn expected_roots(reference: &Path, cases: &[(String, PathBuf)]) -> Roots {
    let mut out = Roots::new();
    let ref_s = crate::alignment::fmath_exact::resolve_path(reference)
        .to_string_lossy()
        .into_owned();
    roots_insert(&mut out, "reference".to_string(), ref_s);
    for (name, path) in cases {
        let s = crate::alignment::fmath_exact::resolve_path(path)
            .to_string_lossy()
            .into_owned();
        roots_insert(&mut out, format!("case:{name}"), s);
    }
    out
}

pub fn capture_with_typed<F>(
    reference: &Path,
    cases: &[(String, PathBuf)],
    mut source_fn: F,
) -> InputSnapshot
where
    F: FnMut() -> Result<SourceSnapshot>,
{
    let roots = expected_roots(reference, cases);
    let mut records: Vec<(String, DirScan)> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut cache: HashMap<String, DirScan> = HashMap::new();
    for (name, path) in &roots {
        let res = (|| -> Result<DirScan> {
            let rec = if let Some(c) = cache.get(path) {
                c.clone()
            } else {
                let r = scan_typed(Path::new(path), ASSET_SUFFIXES)?;
                cache.insert(path.clone(), r.clone());
                r
            };
            if rec.files.is_empty() {
                bail!("no alignment input files: {path}");
            }
            Ok(rec)
        })();
        match res {
            Ok(rec) => records.push((name.clone(), rec)),
            Err(e) => errors.push(e.to_string()),
        }
    }
    let source = match source_fn() {
        Ok(s) => Some(s),
        Err(e) => {
            errors.push(e.to_string());
            None
        }
    };
    InputSnapshot {
        roots,
        records,
        source,
        errors,
    }
}

pub fn capture_typed(reference: &Path, cases: &[(String, PathBuf)]) -> InputSnapshot {
    let repo = crate::util::repo_root();
    capture_with_typed(reference, cases, || source_snapshot_typed(&repo))
}

pub fn finish_with_typed<F>(
    before: &InputSnapshot,
    reference: &Path,
    cases: &[(String, PathBuf)],
    source_fn: F,
) -> StabilityReceipt
where
    F: FnMut() -> Result<SourceSnapshot>,
{
    let after = capture_with_typed(reference, cases, source_fn);
    let same = *before == after && before.errors.is_empty() && after.errors.is_empty();
    StabilityReceipt {
        schema: 1,
        status: if same { "pass" } else { "unmeasured" }.into(),
        complete: same,
        method: "full_content_and_stat_catalog_v1".into(),
        before: before.clone(),
        after,
        reason: (!same).then(|| {
            "alignment artifact or measuring source changed, or could not be inventoried".into()
        }),
    }
}

pub fn finish_typed(
    before: &InputSnapshot,
    reference: &Path,
    cases: &[(String, PathBuf)],
) -> StabilityReceipt {
    let repo = crate::util::repo_root();
    finish_with_typed(before, reference, cases, || source_snapshot_typed(&repo))
}

fn is_valid_stat_list(val: Option<&Value>) -> bool {
    let Some(arr) = val.and_then(Value::as_arr) else {
        return false;
    };
    arr.len() == 6 && arr.iter().all(|v| matches!(v, Value::Int(n) if *n >= 0))
}

pub fn snapshot_problems_val(snapshot: &Value, roots: &Roots) -> Vec<String> {
    let roots_val = Value::Obj(
        roots
            .iter()
            .map(|(k, v)| (k.clone(), Value::Str(v.clone())))
            .collect(),
    );
    let Some(records_entries) = snapshot.get("records").and_then(Value::as_obj) else {
        return vec!["missing complete alignment input catalog".into()];
    };
    let rec_keys: HashSet<&str> = records_entries.iter().map(|(k, _)| k.as_str()).collect();
    let root_keys: HashSet<&str> = roots.iter().map(|(k, _)| k.as_str()).collect();
    if snapshot.get("roots") != Some(&roots_val)
        || snapshot.get("errors") != Some(&Value::Arr(Vec::new()))
        || rec_keys != root_keys
    {
        return vec!["missing complete alignment input catalog".into()];
    }
    let Some(source) = snapshot.get("source") else {
        return vec!["invalid measuring source catalog".into()];
    };
    let Some(parts) = source.get("parts") else {
        return vec!["invalid measuring source catalog".into()];
    };
    let Some(parts_entries) = parts.as_obj() else {
        return vec!["invalid measuring source catalog".into()];
    };
    let parts_sha = digest_val(parts).ok();
    if !parts_entries.iter().any(|(k, _)| k == "scripts")
        || source
            .get("sha256")
            .and_then(Value::as_str)
            .map(str::to_owned)
            != parts_sha
    {
        return vec!["invalid measuring source catalog".into()];
    }
    let mut catalogs: Vec<Value> = records_entries.iter().map(|(_, v)| v.clone()).collect();
    let mut content: Vec<Value> = Vec::new();
    for (prefix, part) in parts_entries {
        if part.as_obj().is_none() {
            return vec!["invalid source path catalog".into()];
        }
        let rows: Vec<Value> = if let Some(f) = part.get("files") {
            catalogs.push(part.clone());
            let Some(arr) = f.as_arr() else {
                return vec!["invalid source content catalog".into()];
            };
            arr.to_vec()
        } else {
            let rows_arr = vec![part.clone()];
            let sha = digest_val(&Value::Arr(vec![
                Value::Arr(rows_arr.clone()),
                Value::Arr(Vec::new()),
            ]))
            .unwrap_or_default();
            catalogs.push(Value::obj([
                ("files", Value::Arr(rows_arr.clone())),
                ("directory_links", Value::Arr(Vec::new())),
                ("sha256", Value::Str(sha)),
            ]));
            rows_arr
        };
        for row in &rows {
            if row.as_obj().is_none() || row.get("path").is_none() || row.get("sha256").is_none() {
                return vec!["invalid source content catalog".into()];
            }
            content.push(Value::Arr(vec![
                Value::Str(prefix.clone()),
                row.get("path").cloned().unwrap(),
                row.get("sha256").cloned().unwrap(),
            ]));
        }
    }
    if source
        .get("content_sha256")
        .and_then(Value::as_str)
        .map(str::to_owned)
        != digest_val(&Value::Arr(content)).ok()
    {
        return vec!["source content hash does not cover its catalog".into()];
    }
    for record in &catalogs {
        let Some(files) = record.get("files").and_then(Value::as_arr) else {
            return vec!["invalid artifact file catalog".into()];
        };
        let Some(links) = record.get("directory_links").and_then(Value::as_arr) else {
            return vec!["invalid artifact file catalog".into()];
        };
        let expected_sha = digest_val(&Value::Arr(vec![
            Value::Arr(files.to_vec()),
            Value::Arr(links.to_vec()),
        ]))
        .ok();
        if files.is_empty()
            || record
                .get("sha256")
                .and_then(Value::as_str)
                .map(str::to_owned)
                != expected_sha
        {
            return vec!["invalid artifact file catalog".into()];
        }
        let mut names = HashSet::new();
        for row in files {
            let Some(p_str) = row.get("path").and_then(Value::as_str) else {
                return vec!["invalid artifact content/stat record".into()];
            };
            let p = Path::new(p_str);
            let sha_ok = row
                .get("sha256")
                .and_then(Value::as_str)
                .is_some_and(|s| s.len() == 64);
            let link_ok = matches!(
                row.get("link"),
                None | Some(Value::Null) | Some(Value::Str(_))
            );
            if p.is_absolute()
                || p.components().any(|c| matches!(c, Component::ParentDir))
                || !sha_ok
                || !is_valid_stat_list(row.get("stat"))
                || !is_valid_stat_list(row.get("link_stat"))
                || !link_ok
            {
                return vec!["invalid artifact content/stat record".into()];
            }
            if !names.insert(p_str) {
                return vec!["duplicate artifact input path".into()];
            }
        }
    }
    Vec::new()
}

pub fn problems_with_val<F>(
    receipt: &Value,
    reference: &Path,
    cases: &[(String, PathBuf)],
    source_fn: F,
) -> Vec<String>
where
    F: FnMut() -> Result<SourceSnapshot>,
{
    if receipt.get("schema") != Some(&Value::Int(1))
        || receipt.get("status").and_then(Value::as_str) != Some("pass")
        || receipt.get("complete") != Some(&Value::Bool(true))
        || receipt.get("method").and_then(Value::as_str) != Some("full_content_and_stat_catalog_v1")
    {
        return vec!["missing complete unchanged input receipt".into()];
    }
    let roots = expected_roots(reference, cases);
    let Some(before) = receipt.get("before") else {
        return vec!["missing complete unchanged input receipt".into()];
    };
    let Some(after) = receipt.get("after") else {
        return vec!["missing complete unchanged input receipt".into()];
    };
    let mut errors = snapshot_problems_val(before, &roots);
    errors.extend(snapshot_problems_val(after, &roots));
    if !errors.is_empty() {
        return errors;
    }
    if before != after {
        return vec!["alignment inputs/source changed during measurement".into()];
    }
    let current = to_value(&capture_with_typed(reference, cases, source_fn));
    for key in ["roots", "records", "errors"] {
        if current.get(key) != after.get(key) {
            return vec!["current alignment inputs differ from the measured catalog".into()];
        }
    }
    let cur_src = current.get("source");
    let aft_src = after.get("source");
    if cur_src.is_none_or(|v| matches!(v, Value::Null))
        || cur_src.and_then(|s| s.get("content_sha256"))
            != aft_src.and_then(|s| s.get("content_sha256"))
    {
        return vec!["current measuring program differs from the receipt".into()];
    }
    Vec::new()
}

pub fn to_value<T: Serialize>(v: &T) -> Value {
    Value::parse(&json::to_string(v, Style::compact()).expect("stability struct serializes"))
        .expect("stability struct parses")
}

pub fn problems_val(receipt: &Value, reference: &Path, cases: &[(String, PathBuf)]) -> Vec<String> {
    let repo = crate::util::repo_root();
    problems_with_val(receipt, reference, cases, || source_snapshot_typed(&repo))
}
