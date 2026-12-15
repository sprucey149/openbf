//! Content/stat receipts for alignment inputs and the measuring program
//! (port of scripts/render_input_stability.py).

use crate::alignment::fingerprint::{digest, obj_entries};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const ASSET_SUFFIXES: &[&str] = &[".glb", ".ron", ".ktx2", ".json"];
const SOURCE_SUFFIXES: &[&str] = &[".py", ".rs", ".wgsl", ".toml", ".lock", ".json"];

#[cfg(unix)]
pub fn stat_record(meta: &Metadata) -> Vec<i64> {
    use std::os::unix::fs::MetadataExt;
    vec![
        meta.dev() as i64,
        meta.ino() as i64,
        meta.mode() as i64,
        meta.size() as i64,
        meta.mtime() * 1_000_000_000 + meta.mtime_nsec(),
        meta.ctime() * 1_000_000_000 + meta.ctime_nsec(),
    ]
}

#[cfg(not(unix))]
pub fn stat_record(meta: &Metadata) -> Vec<i64> {
    let m = crate::alignment::pynum::mtime_ns(meta);
    vec![0, 0, 0, meta.len() as i64, m, 0]
}

fn stat_json(v: &[i64]) -> PyJson {
    PyJson::Arr(v.iter().copied().map(PyJson::Int).collect())
}

pub fn file_record(path: &Path, relative: &str) -> Result<PyJson> {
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
    let link_val = if link_after_meta.file_type().is_symlink() {
        PyJson::Str(fs::read_link(path)?.to_string_lossy().into_owned())
    } else {
        PyJson::Null
    };
    Ok(PyJson::obj_ord([
        ("path", PyJson::Str(relative.to_string())),
        ("sha256", PyJson::Str(format!("{:x}", sha.finalize()))),
        ("stat", stat_json(&after)),
        ("link_stat", stat_json(&link_after)),
        ("link", link_val),
    ]))
}

fn has_suffix(path: &Path, suffixes: &[&str]) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let dot_ext = format!(".{}", ext.to_ascii_lowercase());
    suffixes.contains(&dot_ext.as_str())
}

pub fn scan(root: &Path, suffixes: &[&str]) -> Result<PyJson> {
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
        files: &mut Vec<PyJson>,
        links: &mut Vec<PyJson>,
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
                    links.push(PyJson::obj_ord([
                        ("path", PyJson::Str(key)),
                        (
                            "target",
                            PyJson::Str(fs::read_link(&path)?.to_string_lossy().into_owned()),
                        ),
                        ("stat", stat_json(&before)),
                    ]));
                }
                walk(&path, &rel_child, &next_anc, suffixes, files, links)?;
                if is_link && before != stat_record(&fs::symlink_metadata(&path)?) {
                    bail!("alignment input directory link changed: {}", path.display());
                }
            } else if has_suffix(&path, suffixes) {
                files.push(file_record(&path, &key)?);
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
    let files_j = PyJson::Arr(files);
    let links_j = PyJson::Arr(links);
    let sha = digest(&PyJson::Arr(vec![files_j.clone(), links_j.clone()]))?;
    Ok(PyJson::obj_ord([
        ("files", files_j),
        ("directory_links", links_j),
        ("sha256", PyJson::Str(sha)),
    ]))
}

pub fn source_snapshot_at(repo_root: &Path) -> Result<PyJson> {
    let mut parts: Vec<(String, PyJson)> = Vec::new();
    parts.push((
        "scripts".into(),
        scan(&repo_root.join("scripts"), SOURCE_SUFFIXES)?,
    ));
    let engine = repo_root.join("engine");
    if engine.join("crates").is_dir() {
        parts.push((
            "engine/crates".into(),
            scan(&engine.join("crates"), SOURCE_SUFFIXES)?,
        ));
        if engine.join("xtask/src").is_dir() {
            parts.push((
                "engine/xtask".into(),
                scan(&engine.join("xtask"), SOURCE_SUFFIXES)?,
            ));
        }
        for name in ["Cargo.toml", "Cargo.lock"] {
            if engine.join(name).is_file() {
                let key = format!("engine/{name}");
                parts.push((key.clone(), file_record(&engine.join(name), &key)?));
            }
        }
    }
    let mut content = Vec::new();
    for (prefix, part) in &parts {
        let rows: Vec<&PyJson> = match part.get("files").and_then(|v| v.as_arr()) {
            Some(arr) => arr.iter().collect(),
            None => vec![part],
        };
        for row in rows {
            content.push(PyJson::Arr(vec![
                PyJson::Str(prefix.clone()),
                row.get("path").cloned().unwrap_or(PyJson::Null),
                row.get("sha256").cloned().unwrap_or(PyJson::Null),
            ]));
        }
    }
    let parts_j = PyJson::ObjOrd(parts);
    let content_sha = digest(&PyJson::Arr(content))?;
    let sha = digest(&parts_j)?;
    Ok(PyJson::obj_ord([
        ("parts", parts_j),
        ("content_sha256", PyJson::Str(content_sha)),
        ("sha256", PyJson::Str(sha)),
    ]))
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
    let ref_s = crate::alignment::pynum::py_resolve(reference)
        .to_string_lossy()
        .into_owned();
    roots_insert(&mut out, "reference".to_string(), ref_s);
    for (name, path) in cases {
        let s = crate::alignment::pynum::py_resolve(path)
            .to_string_lossy()
            .into_owned();
        roots_insert(&mut out, format!("case:{name}"), s);
    }
    out
}

pub fn capture_with<F>(reference: &Path, cases: &[(String, PathBuf)], mut source_fn: F) -> PyJson
where
    F: FnMut() -> Result<PyJson>,
{
    let roots = expected_roots(reference, cases);
    let mut records: Vec<(String, PyJson)> = Vec::new();
    let mut errors: Vec<PyJson> = Vec::new();
    let mut cache: HashMap<String, PyJson> = HashMap::new();
    for (name, path) in &roots {
        let res = (|| -> Result<PyJson> {
            let rec = if let Some(c) = cache.get(path) {
                c.clone()
            } else {
                let r = scan(Path::new(path), ASSET_SUFFIXES)?;
                cache.insert(path.clone(), r.clone());
                r
            };
            if rec
                .get("files")
                .and_then(|v| v.as_arr())
                .is_none_or(|a| a.is_empty())
            {
                bail!("no alignment input files: {path}");
            }
            Ok(rec)
        })();
        match res {
            Ok(rec) => {
                records.push((name.clone(), rec));
            }
            Err(e) => errors.push(PyJson::Str(e.to_string())),
        }
    }
    let source = match source_fn() {
        Ok(s) => s,
        Err(e) => {
            errors.push(PyJson::Str(e.to_string()));
            PyJson::Null
        }
    };
    let roots_j = PyJson::ObjOrd(
        roots
            .into_iter()
            .map(|(k, v)| (k, PyJson::Str(v)))
            .collect(),
    );
    PyJson::obj_ord([
        ("roots", roots_j),
        ("records", PyJson::ObjOrd(records)),
        ("source", source),
        ("errors", PyJson::Arr(errors)),
    ])
}

pub fn capture(reference: &Path, cases: &[(String, PathBuf)]) -> PyJson {
    let repo = crate::util::repo_root();
    capture_with(reference, cases, || source_snapshot_at(&repo))
}

pub fn finish_with<F>(
    before: &PyJson,
    reference: &Path,
    cases: &[(String, PathBuf)],
    source_fn: F,
) -> PyJson
where
    F: FnMut() -> Result<PyJson>,
{
    let after = capture_with(reference, cases, source_fn);
    let before_errs = before
        .get("errors")
        .and_then(|v| v.as_arr())
        .is_none_or(|a| !a.is_empty());
    let after_errs = after
        .get("errors")
        .and_then(|v| v.as_arr())
        .is_none_or(|a| !a.is_empty());
    let same = *before == after && !before_errs && !after_errs;
    PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        (
            "status",
            PyJson::Str(if same { "pass" } else { "unmeasured" }.into()),
        ),
        ("complete", PyJson::Bool(same)),
        (
            "method",
            PyJson::Str("full_content_and_stat_catalog_v1".into()),
        ),
        ("before", before.clone()),
        ("after", after),
        (
            "reason",
            if same {
                PyJson::Null
            } else {
                PyJson::Str(
                    "alignment artifact or measuring source changed, or could not be inventoried"
                        .into(),
                )
            },
        ),
    ])
}

pub fn finish(before: &PyJson, reference: &Path, cases: &[(String, PathBuf)]) -> PyJson {
    let repo = crate::util::repo_root();
    finish_with(before, reference, cases, || source_snapshot_at(&repo))
}

fn is_valid_stat_list(val: Option<&PyJson>) -> bool {
    let Some(arr) = val.and_then(|v| v.as_arr()) else {
        return false;
    };
    arr.len() == 6 && arr.iter().all(|v| matches!(v, PyJson::Int(n) if *n >= 0))
}

pub fn snapshot_problems(snapshot: &PyJson, roots: &Roots) -> Vec<String> {
    let roots_j = PyJson::ObjOrd(
        roots
            .iter()
            .map(|(k, v)| (k.clone(), PyJson::Str(v.clone())))
            .collect(),
    );
    let Some(records_entries) = snapshot.get("records").and_then(obj_entries) else {
        return vec!["missing complete alignment input catalog".into()];
    };
    let rec_keys: HashSet<&str> = records_entries.iter().map(|(k, _)| *k).collect();
    let root_keys: HashSet<&str> = roots.iter().map(|(k, _)| k.as_str()).collect();
    if snapshot.get("roots") != Some(&roots_j)
        || snapshot.get("errors") != Some(&PyJson::Arr(Vec::new()))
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
    let Some(parts_entries) = obj_entries(parts) else {
        return vec!["invalid measuring source catalog".into()];
    };
    let parts_sha = digest(parts).ok();
    if !parts_entries.iter().any(|(k, _)| *k == "scripts")
        || source
            .get("sha256")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            != parts_sha
    {
        return vec!["invalid measuring source catalog".into()];
    }
    let mut catalogs: Vec<PyJson> = records_entries.iter().map(|(_, v)| (*v).clone()).collect();
    let mut content: Vec<PyJson> = Vec::new();
    for (prefix, part) in parts_entries {
        if obj_entries(part).is_none() {
            return vec!["invalid source path catalog".into()];
        }
        let rows: Vec<PyJson> = if let Some(f) = part.get("files") {
            catalogs.push(part.clone());
            let Some(arr) = f.as_arr() else {
                return vec!["invalid source content catalog".into()];
            };
            arr.to_vec()
        } else {
            let rows_arr = vec![part.clone()];
            let sha = digest(&PyJson::Arr(vec![
                PyJson::Arr(rows_arr.clone()),
                PyJson::Arr(Vec::new()),
            ]))
            .unwrap_or_default();
            catalogs.push(PyJson::obj_ord([
                ("files", PyJson::Arr(rows_arr.clone())),
                ("directory_links", PyJson::Arr(Vec::new())),
                ("sha256", PyJson::Str(sha)),
            ]));
            rows_arr
        };
        for row in &rows {
            if obj_entries(row).is_none()
                || row.get("path").is_none()
                || row.get("sha256").is_none()
            {
                return vec!["invalid source content catalog".into()];
            }
            content.push(PyJson::Arr(vec![
                PyJson::Str(prefix.to_string()),
                row.get("path").cloned().unwrap(),
                row.get("sha256").cloned().unwrap(),
            ]));
        }
    }
    if source
        .get("content_sha256")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        != digest(&PyJson::Arr(content)).ok()
    {
        return vec!["source content hash does not cover its catalog".into()];
    }
    for record in &catalogs {
        let Some(files) = record.get("files").and_then(|v| v.as_arr()) else {
            return vec!["invalid artifact file catalog".into()];
        };
        let Some(links) = record.get("directory_links").and_then(|v| v.as_arr()) else {
            return vec!["invalid artifact file catalog".into()];
        };
        let expected_sha = digest(&PyJson::Arr(vec![
            PyJson::Arr(files.to_vec()),
            PyJson::Arr(links.to_vec()),
        ]))
        .ok();
        if files.is_empty()
            || record
                .get("sha256")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                != expected_sha
        {
            return vec!["invalid artifact file catalog".into()];
        }
        let mut names = HashSet::new();
        for row in files {
            let Some(p_str) = row.get("path").and_then(|v| v.as_str()) else {
                return vec!["invalid artifact content/stat record".into()];
            };
            let p = Path::new(p_str);
            let sha_ok = row
                .get("sha256")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.len() == 64);
            let link_ok = matches!(
                row.get("link"),
                None | Some(PyJson::Null) | Some(PyJson::Str(_))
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

pub fn problems_with<F>(
    receipt: &PyJson,
    reference: &Path,
    cases: &[(String, PathBuf)],
    source_fn: F,
) -> Vec<String>
where
    F: FnMut() -> Result<PyJson>,
{
    if receipt.get("schema") != Some(&PyJson::Int(1))
        || receipt.get("status").and_then(|v| v.as_str()) != Some("pass")
        || receipt.get("complete") != Some(&PyJson::Bool(true))
        || receipt.get("method").and_then(|v| v.as_str())
            != Some("full_content_and_stat_catalog_v1")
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
    let mut errors = snapshot_problems(before, &roots);
    errors.extend(snapshot_problems(after, &roots));
    if !errors.is_empty() {
        return errors;
    }
    if before != after {
        return vec!["alignment inputs/source changed during measurement".into()];
    }
    let current = capture_with(reference, cases, source_fn);
    for key in ["roots", "records", "errors"] {
        if current.get(key) != after.get(key) {
            return vec!["current alignment inputs differ from the measured catalog".into()];
        }
    }
    let cur_src = current.get("source");
    let aft_src = after.get("source");
    if cur_src.is_none_or(|v| matches!(v, PyJson::Null))
        || cur_src.and_then(|s| s.get("content_sha256"))
            != aft_src.and_then(|s| s.get("content_sha256"))
    {
        return vec!["current measuring program differs from the receipt".into()];
    }
    Vec::new()
}

pub fn problems(receipt: &PyJson, reference: &Path, cases: &[(String, PathBuf)]) -> Vec<String> {
    let repo = crate::util::repo_root();
    problems_with(receipt, reference, cases, || source_snapshot_at(&repo))
}
