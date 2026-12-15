//! Generate absolute PS2 gameplay corrections for a fingerprinted donor
//! (ported from scripts/gameplay_corrections.py).
//!
//!     cargo xtask gameplay corrections REF DONOR --out TABLE.json --programs-out PROG.json
//!         [--reference-census C.json] [--donor-census C.json] [--report R.json]

use super::corrections_terrain::{exact, terrain_record, water_mask_record};
use super::programs::{self, digest, py_sigfigs};
use super::table;
use crate::util::{usage, Args};
use crate::version::census;
use crate::version::geometry;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SCHEMA: i64 = 2;

fn region_setting_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^shadow[0-9]* ?[a-z0-9 =,.]*$").unwrap())
}

fn world_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_./\\:;<>+@*?=|() -]*$").unwrap())
}

fn long_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^_./\\:;<>+@*?=|() -]{32,}").unwrap())
}

fn known_property_tokens(key: u32, raw: &str) -> Option<PyJson> {
    if key == 0xC130_68B6 && raw == "turret_whir_end defer" {
        Some(PyJson::Arr(vec![
            PyJson::Str("turret_whir_end".into()),
            PyJson::Str("defer".into()),
        ]))
    } else {
        None
    }
}

/// Nine decimal digits preserve a decoded f32 exactly without f64 padding.
pub fn compact_numbers(value: &PyJson) -> PyJson {
    match value {
        PyJson::Obj(map) => PyJson::Obj(
            map.iter()
                .map(|(k, v)| (k.clone(), compact_numbers(v)))
                .collect(),
        ),
        PyJson::ObjOrd(entries) => PyJson::ObjOrd(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), compact_numbers(v)))
                .collect(),
        ),
        PyJson::Arr(items) => PyJson::Arr(items.iter().map(compact_numbers).collect()),
        PyJson::Float(f) if f.is_finite() => {
            let as_f32 = *f as f32;
            if as_f32.is_finite() && f64::from(as_f32) == *f {
                let shorter = py_sigfigs(*f, 9);
                let shorter_f32 = shorter as f32;
                if shorter_f32.is_finite() && f64::from(shorter_f32) == *f {
                    return PyJson::Float(shorter);
                }
            }
            PyJson::Float(*f)
        }
        other => other.clone(),
    }
}

pub fn encoded(value: &PyJson) -> Result<Vec<u8>> {
    let mut s = compact_numbers(value).dumps_compact()?;
    s.push('\n');
    Ok(s.into_bytes())
}

/// Equal down to the sign of a zero: -0.0 == 0.0 in Python, and the sim's first tick can tell them apart.
pub fn same(a: &PyJson, b: &PyJson) -> Result<bool> {
    Ok(encoded(a)? == encoded(b)?)
}

pub fn props(payload: &[u8]) -> Result<Vec<PyJson>> {
    let pres = table::presentation_hashes();
    let mut out = Vec::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag != b"PROP" {
            continue;
        }
        if value.len() < 5 {
            bail!("truncated PROP");
        }
        let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
        if pres.contains(&key) {
            continue;
        }
        let raw = census::cstr(&value[4..])?;
        let parsed =
            known_property_tokens(key, &raw).unwrap_or_else(|| census::property_value(key, &raw));
        if parsed.as_str() == Some("NM") {
            continue;
        }
        let stored = if matches!(parsed, PyJson::Arr(_)) {
            parsed
        } else {
            PyJson::Str(raw)
        };
        out.push(PyJson::Arr(vec![PyJson::Int(i64::from(key)), stored]));
    }
    Ok(out)
}

pub fn preserve_hashes(payload: &[u8]) -> Result<Vec<PyJson>> {
    let pres = table::presentation_hashes();
    let mut set = BTreeSet::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag != b"PROP" || value.len() < 5 {
            continue;
        }
        let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
        if pres.contains(&key) {
            continue;
        }
        let raw = census::cstr(&value[4..])?;
        if known_property_tokens(key, &raw).is_some() {
            continue;
        }
        if census::property_value(key, &raw).as_str() == Some("NM") {
            set.insert(key);
        }
    }
    Ok(set.into_iter().map(|h| PyJson::Int(i64::from(h))).collect())
}

pub fn config_nodes(payload: &[u8]) -> Result<Vec<PyJson>> {
    let mut out: Vec<(u32, Vec<PyJson>, Vec<PyJson>)> = Vec::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag == b"DATA" {
            if value.len() < 9 {
                bail!("short config DATA");
            }
            let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
            let count = value[4] as usize;
            let end = 5 + count * 4;
            if end + 4 > value.len() {
                bail!("short config arguments");
            }
            let size = u32::from_le_bytes(value[end..end + 4].try_into().unwrap()) as usize;
            if end + 4 + size > value.len() {
                bail!("short config string blob");
            }
            let blob = &value[end + 4..end + 4 + size];
            let mut args = Vec::with_capacity(count);
            for i in 0..count {
                let word = u32::from_le_bytes(value[5 + i * 4..9 + i * 4].try_into().unwrap());
                let offset = i64::from(word) - (count as i64) * 4;
                if offset >= 0 && (offset as usize) < blob.len() {
                    let raw = census::cstr(&blob[offset as usize..])?;
                    table::validate_name(&raw, true)?;
                    args.push(PyJson::Str(raw));
                } else {
                    let number = f32::from_bits(word);
                    if !number.is_finite() {
                        bail!("nonfinite config argument");
                    }
                    args.push(PyJson::Float(f64::from(number)));
                }
            }
            out.push((key, args, Vec::new()));
        } else if &tag == b"SCOP" {
            let Some(last) = out.last_mut() else {
                bail!("config scope without DATA");
            };
            last.2 = config_nodes(value)?;
        }
    }
    Ok(out
        .into_iter()
        .map(|(key, args, children)| {
            PyJson::obj_ord([
                ("hash", PyJson::Int(i64::from(key))),
                ("arguments", PyJson::Arr(args)),
                ("children", PyJson::Arr(children)),
            ])
        })
        .collect())
}

#[derive(Clone, Debug)]
struct ResLoc {
    scope: Vec<u32>,
    name: String,
    ordinal: usize,
}

impl ResLoc {
    fn to_entries(&self) -> Vec<(String, PyJson)> {
        vec![
            (
                "scope".into(),
                PyJson::Arr(
                    self.scope
                        .iter()
                        .map(|&s| PyJson::Int(i64::from(s)))
                        .collect(),
                ),
            ),
            ("name".into(), PyJson::Str(self.name.clone())),
            ("ordinal".into(), PyJson::Int(self.ordinal as i64)),
        ]
    }
}

type ResIdentity = (Vec<u32>, [u8; 4], String, usize);
type ResItem<'a> = (ResLoc, [u8; 4], &'a [u8]);

fn is_tracked_tag(tag: &[u8; 4]) -> bool {
    census::is_class_tag(tag)
        || matches!(
            tag,
            b"wrld"
                | b"prim"
                | b"tern"
                | b"sky_"
                | b"coll"
                | b"PATH"
                | b"path"
                | b"plan"
                | b"plnp"
                | b"skel"
                | b"modl"
                | b"zaa_"
        )
}

fn resources(buf: &[u8]) -> Result<Vec<ResItem<'_>>> {
    let mut out = Vec::new();
    if !buf.starts_with(b"ucfb") {
        return Ok(out);
    }
    let mut counts: HashMap<(Vec<u32>, [u8; 4], String), usize> = HashMap::new();
    for res in census::walk_resources(buf)? {
        if !is_tracked_tag(&res.tag) {
            continue;
        }
        let raw = if &res.tag == b"plnp" {
            b"\0".as_slice()
        } else if matches!(&res.tag, b"prim" | b"skel") {
            geometry::child(res.payload, b"INFO")?.unwrap_or(b"\0")
        } else {
            match geometry::child(res.payload, b"NAME")? {
                Some(n) => n,
                None => geometry::child(res.payload, b"TYPE")?.unwrap_or(b"\0"),
            }
        };
        let title = match census::resource_name(raw) {
            Ok(t) => t,
            Err(_) => {
                if raw.len() == 4 {
                    format!(
                        "hash_{:02x}{:02x}{:02x}{:02x}",
                        raw[0], raw[1], raw[2], raw[3]
                    )
                } else {
                    String::new()
                }
            }
        };
        let key = (res.scope.clone(), res.tag, title.to_ascii_lowercase());
        let ordinal = *counts.get(&key).unwrap_or(&0);
        counts.insert(key, ordinal + 1);
        out.push((
            ResLoc {
                scope: res.scope,
                name: title,
                ordinal,
            },
            res.tag,
            res.payload,
        ));
    }
    Ok(out)
}

fn res_identity(item: &ResItem<'_>) -> ResIdentity {
    (
        item.0.scope.clone(),
        item.1,
        item.0.name.to_ascii_lowercase(),
        item.0.ordinal,
    )
}

fn boundaries(res_list: &[ResItem<'_>], game: &str) -> Result<Vec<Vec<(f64, f64)>>> {
    let h_path = i64::from(fnv1a_lowercase("Path"));
    let h_nodes = i64::from(fnv1a_lowercase("Nodes"));
    let h_pos = i64::from(fnv1a_lowercase("position"));
    let mut polygons = Vec::new();
    for (_, tag, payload) in res_list {
        let records: Vec<&[u8]> = if tag == b"PATH" {
            geometry::chunks(payload, false)?
                .into_iter()
                .filter_map(|(t, p)| (&t == b"path").then_some(p))
                .collect()
        } else if tag == b"path" {
            vec![*payload]
        } else {
            continue;
        };
        for record in records {
            let raw_name = geometry::child(record, b"NAME")?;
            let has_data = geometry::child(record, b"DATA")?.is_some();
            if raw_name.is_some() && !has_data {
                if !geometry::name(raw_name)?.starts_with("boundary") {
                    continue;
                }
                let points = geometry::child(record, b"PNTS")?.unwrap_or(b"");
                if !points.len().is_multiple_of(28) {
                    bail!("boundary PNTS size");
                }
                let mut poly = Vec::with_capacity(points.len() / 28);
                for i in (0..points.len()).step_by(28) {
                    let x = f64::from(f32::from_le_bytes(points[i..i + 4].try_into().unwrap()));
                    let z = f64::from(f32::from_le_bytes(
                        points[i + 8..i + 12].try_into().unwrap(),
                    ));
                    poly.push((x, z));
                }
                if poly.len() >= 3 {
                    polygons.push(poly);
                }
            } else {
                for node in config_nodes(record)? {
                    if node.get("hash").and_then(PyJson::as_i64) != Some(h_path) {
                        continue;
                    }
                    let Some(args) = node.get("arguments").and_then(PyJson::as_arr) else {
                        continue;
                    };
                    let Some(first) = args.first() else {
                        continue;
                    };
                    let name_s = match first {
                        PyJson::Str(s) => s.to_ascii_lowercase(),
                        _ => continue,
                    };
                    if !name_s.starts_with("boundary") {
                        continue;
                    }
                    let mut poly = Vec::new();
                    for group in node.get("children").and_then(PyJson::as_arr).unwrap_or(&[]) {
                        if group.get("hash").and_then(PyJson::as_i64) != Some(h_nodes) {
                            continue;
                        }
                        for point in group
                            .get("children")
                            .and_then(PyJson::as_arr)
                            .unwrap_or(&[])
                        {
                            for field in point
                                .get("children")
                                .and_then(PyJson::as_arr)
                                .unwrap_or(&[])
                            {
                                if field.get("hash").and_then(PyJson::as_i64) == Some(h_pos) {
                                    let pa =
                                        field.get("arguments").and_then(PyJson::as_arr).unwrap();
                                    let x = pa[0].as_f64().unwrap();
                                    let z = pa[2].as_f64().unwrap();
                                    poly.push((x, if game == "bf2" { -z } else { z }));
                                }
                            }
                        }
                    }
                    if poly.len() >= 3 {
                        polygons.push(poly);
                    }
                }
            }
        }
    }
    Ok(polygons)
}

fn class_record(loc: &ResLoc, tag: &[u8; 4], payload: &[u8]) -> Result<PyJson> {
    let mut out = loc.to_entries();
    out.push((
        "kind".into(),
        PyJson::Str(std::str::from_utf8(tag)?.to_owned()),
    ));
    out.push((
        "base".into(),
        PyJson::Str(census::cstr(
            geometry::child(payload, b"BASE")?.unwrap_or(b"\0"),
        )?),
    ));
    out.push(("properties".into(), PyJson::Arr(props(payload)?)));
    out.push((
        "preserve_hashes".into(),
        PyJson::Arr(preserve_hashes(payload)?),
    ));
    Ok(PyJson::ObjOrd(out))
}

fn primitive_records(payload: &[u8]) -> Result<Vec<PyJson>> {
    let base_rows = geometry::primitives(payload)?;
    let model = census::cstr(geometry::child(payload, b"INFO")?.unwrap_or(b"\0"))?;
    // Preserve exact insertion order of version_geometry.primitives in Python:
    // name, model, parent, mask_own, transform, kind, dimensions, mask
    let mut rows: Vec<Vec<(String, PyJson)>> = base_rows
        .into_iter()
        .map(|m| {
            let mut v = Vec::new();
            for k in [
                "name",
                "model",
                "parent",
                "mask_own",
                "transform",
                "kind",
                "dimensions",
                "mask",
            ] {
                if let Some(val) = m.get(k) {
                    v.push((k.to_owned(), val.clone()));
                }
            }
            for (k, val) in m {
                if !v.iter().any(|(ek, _)| ek == &k) {
                    v.push((k, val));
                }
            }
            v
        })
        .collect();
    let set_field = |row: &mut Vec<(String, PyJson)>, key: &str, val: PyJson| {
        if let Some((_, slot)) = row.iter_mut().find(|(k, _)| k == key) {
            *slot = val;
        } else {
            row.push((key.to_owned(), val));
        }
    };
    let mut index: isize = -1;
    for (tag, raw) in geometry::chunks(payload, false)? {
        if &tag == b"NAME" {
            index += 1;
            let row = &mut rows[index as usize];
            set_field(row, "name", PyJson::Str(census::cstr(raw)?));
            set_field(row, "model", PyJson::Str(model.clone()));
        } else if &tag == b"PRNT" && index >= 0 {
            set_field(
                &mut rows[index as usize],
                "parent",
                PyJson::Str(census::cstr(raw)?),
            );
        } else if &tag == b"XFRM" && index >= 0 {
            set_field(
                &mut rows[index as usize],
                "transform",
                PyJson::Arr(exact(raw)),
            );
        } else if &tag == b"DATA" && index >= 0 {
            set_field(
                &mut rows[index as usize],
                "dimensions",
                PyJson::Arr(exact(&raw[4..])),
            );
        }
    }
    Ok(rows.into_iter().map(PyJson::ObjOrd).collect())
}

fn world_record(loc: &ResLoc, payload: &[u8]) -> Result<PyJson> {
    let base_rows = geometry::world(payload)?;
    let raw_rows: Vec<&[u8]> = geometry::chunks(payload, false)?
        .into_iter()
        .filter_map(|(t, p)| matches!(&t, b"inst" | b"regn" | b"Hint" | b"BARR").then_some(p))
        .collect();
    let mut counts: HashMap<(String, String), i64> = HashMap::new();
    let mut rows = Vec::with_capacity(base_rows.len());
    for (row_map, raw) in base_rows.into_iter().zip(raw_rows) {
        let info = geometry::child(raw, b"INFO")?.unwrap_or(b"");
        let kind = row_map
            .get("kind")
            .and_then(PyJson::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = census::cstr(geometry::child(info, b"NAME")?.unwrap_or(b"\0"))?;
        let class = census::cstr(geometry::child(info, b"TYPE")?.unwrap_or(b"\0"))?;
        let key = (kind.clone(), name.clone());
        let ordinal = *counts.get(&key).unwrap_or(&0);
        counts.insert(key, ordinal + 1);

        // Preserve exact Python version_geometry.world + world_record key insertion order:
        // kind, name, class, transform, properties, [size], [flags], ordinal, preserve_hashes
        let mut entries: Vec<(String, PyJson)> = Vec::new();
        entries.push(("kind".into(), PyJson::Str(kind)));
        entries.push(("name".into(), PyJson::Str(name)));
        entries.push(("class".into(), PyJson::Str(class)));
        let xfrm = geometry::child(info, b"XFRM")?
            .ok_or_else(|| anyhow::anyhow!("missing world record XFRM"))?;
        entries.push(("transform".into(), PyJson::Arr(exact(xfrm))));
        entries.push(("properties".into(), PyJson::Arr(props(raw)?)));
        if let Some(size_raw) = geometry::child(info, b"SIZE")? {
            let mut sz = exact(size_raw);
            sz.truncate(3);
            entries.push(("size".into(), PyJson::Arr(sz)));
        }
        // Any remaining fields from geometry::world (like flags on BARR) except world/properties.
        for (k, v) in row_map {
            if matches!(
                k.as_str(),
                "world" | "kind" | "name" | "class" | "transform" | "properties" | "size"
            ) {
                continue;
            }
            entries.push((k, v));
        }
        entries.push(("ordinal".into(), PyJson::Int(ordinal)));
        entries.push(("preserve_hashes".into(), PyJson::Arr(preserve_hashes(raw)?)));
        rows.push(PyJson::ObjOrd(entries));
    }
    let mut out = loc.to_entries();
    out.push((
        "terrain_name".into(),
        PyJson::Str(census::cstr(
            geometry::child(payload, b"TNAM")?.unwrap_or(b"\0"),
        )?),
    ));
    out.push((
        "sky_name".into(),
        PyJson::Str(census::cstr(
            geometry::child(payload, b"SNAM")?.unwrap_or(b"\0"),
        )?),
    ));
    out.push(("records".into(), PyJson::Arr(rows)));
    Ok(PyJson::ObjOrd(out))
}

pub fn world_difference(target: &PyJson, existing: Option<&PyJson>) -> Result<Option<PyJson>> {
    let row_key = |r: &PyJson| -> (String, String, i64) {
        (
            r.get("kind")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned(),
            r.get("name")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned(),
            r.get("ordinal").and_then(PyJson::as_i64).unwrap_or(0),
        )
    };
    let empty: &[PyJson] = &[];
    let existing_records = existing
        .and_then(|e| e.get("records"))
        .and_then(PyJson::as_arr)
        .unwrap_or(empty);
    let mut before: HashMap<(String, String, i64), &PyJson> = HashMap::new();
    let mut donor_indexes: HashMap<(String, String, i64), usize> = HashMap::new();
    for (idx, row) in existing_records.iter().enumerate() {
        let k = row_key(row);
        before.insert(k.clone(), row);
        donor_indexes.insert(k, idx);
    }

    let target_records = target
        .get("records")
        .and_then(PyJson::as_arr)
        .unwrap_or(empty);
    let mut records: Vec<PyJson> = Vec::new();
    let mut order: Vec<PyJson> = Vec::new();
    let mut identity_order = true;

    for (pos, row) in target_records.iter().enumerate() {
        let k = row_key(row);
        if let Some(&prev) = before.get(&k) {
            if same(row, prev)? {
                let di = donor_indexes[&k];
                if di != pos {
                    identity_order = false;
                }
                order.push(PyJson::Arr(vec![
                    PyJson::Str("donor".into()),
                    PyJson::Int(di as i64),
                ]));
                continue;
            }
        }
        identity_order = false;
        order.push(PyJson::Arr(vec![
            PyJson::Str("target".into()),
            PyJson::Int(records.len() as i64),
        ]));
        let mut patch_entries: Vec<(String, PyJson)> = match row {
            PyJson::ObjOrd(v) => v.clone(),
            PyJson::Obj(m) => m.iter().map(|(kk, vv)| (kk.clone(), vv.clone())).collect(),
            _ => bail!("world record must be an object"),
        };
        let title = row
            .get("name")
            .and_then(PyJson::as_str)
            .unwrap_or_default()
            .to_owned();
        if title.len() > 200
            || !world_name_re().is_match(&title)
            || title.split_whitespace().count() > 4
            || long_token_re().is_match(&title)
        {
            if let Some((_, slot)) = patch_entries.iter_mut().find(|(kk, _)| kk == "name") {
                *slot = PyJson::Str(String::new());
            }
            if let Some(&di) = donor_indexes.get(&k) {
                patch_entries.push(("preserve_name_from".into(), PyJson::Int(di as i64)));
            } else if region_setting_re().is_match(&title) {
                patch_entries.push(("region_setting".into(), PyJson::Str(title)));
            } else {
                bail!("unsupported new world name cannot pass public scrub");
            }
        }
        records.push(PyJson::ObjOrd(patch_entries));
    }

    let same_meta = match existing {
        None => true,
        Some(ex) => {
            target.get("terrain_name") == ex.get("terrain_name")
                && target.get("sky_name") == ex.get("sky_name")
        }
    };
    if records.is_empty() && identity_order && order.len() == existing_records.len() && same_meta {
        return Ok(None);
    }

    let mut out = Vec::new();
    match target {
        PyJson::ObjOrd(entries) => {
            for (k, v) in entries {
                if k != "records" {
                    out.push((k.clone(), v.clone()));
                }
            }
        }
        PyJson::Obj(map) => {
            for (k, v) in map {
                if k != "records" {
                    out.push((k.clone(), v.clone()));
                }
            }
        }
        _ => {}
    }
    out.push(("patch_records".into(), PyJson::Bool(true)));
    out.push(("records".into(), PyJson::Arr(records)));
    out.push(("record_order".into(), PyJson::Arr(order)));
    Ok(Some(PyJson::ObjOrd(out)))
}

pub fn root_motion_signature(payload: &[u8], game: &str) -> Result<Vec<(i64, usize, i64, PyJson)>> {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    let mut rows = Vec::new();
    for clip in geometry::animations(payload, game)? {
        let crc = clip.get("name_crc").and_then(PyJson::as_i64).unwrap_or(0);
        let ordinal = *counts.get(&crc).unwrap_or(&0);
        counts.insert(crc, ordinal + 1);
        let roots = clip.get("roots").cloned().unwrap_or(PyJson::Null);
        let non_empty = match &roots {
            PyJson::Arr(a) => !a.is_empty(),
            PyJson::Obj(m) => !m.is_empty(),
            PyJson::ObjOrd(v) => !v.is_empty(),
            _ => false,
        };
        if non_empty {
            let frames = clip.get("frames").and_then(PyJson::as_i64).unwrap_or(0);
            rows.push((crc, ordinal, frames, roots));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(rows)
}

pub fn model_bounds(loc: &[(String, PyJson)], payload: &[u8]) -> Result<PyJson> {
    let Some(info) = geometry::child(payload, b"INFO")? else {
        bail!("short model INFO");
    };
    if info.len() < 68 {
        bail!("short model INFO");
    }
    let base = if info.len() >= 72 { 16 } else { 12 };
    let sphere = geometry::child(payload, b"SPHR")?;
    let sphere_json = match sphere {
        Some(s) if s.len() >= 16 => PyJson::Arr(exact(&s[..16])),
        _ => PyJson::Null,
    };
    let mut out = loc.to_vec();
    out.push(("sphere".into(), sphere_json));
    out.push((
        "vis_box".into(),
        PyJson::Arr(vec![
            PyJson::Arr(exact(&info[base + 24..base + 36])),
            PyJson::Arr(exact(&info[base + 36..base + 48])),
        ]),
    ));
    Ok(PyJson::ObjOrd(out))
}

#[path = "corrections_missions.rs"]
mod missions;
use missions::mission_differences;

struct ProgramBook {
    game: String,
    collision: Vec<PyJson>,
    skeleton: Vec<PyJson>,
    route: Vec<PyJson>,
    bank: Vec<PyJson>,
    seen: HashMap<(String, String), usize>,
    stats: BTreeMap<String, i64>,
}

impl ProgramBook {
    fn new(game: String) -> Self {
        Self {
            game,
            collision: Vec::new(),
            skeleton: Vec::new(),
            route: Vec::new(),
            bank: Vec::new(),
            seen: HashMap::new(),
            stats: BTreeMap::new(),
        }
    }

    fn add(&mut self, kind: &str, program: PyJson) -> Result<usize> {
        let key = (kind.to_owned(), program.dumps_sorted_default()?);
        if let Some(&idx) = self.seen.get(&key) {
            return Ok(idx);
        }
        let list = match kind {
            "collision" => &mut self.collision,
            "skeleton" => &mut self.skeleton,
            "route" => &mut self.route,
            "bank" => &mut self.bank,
            _ => bail!("unknown program kind {kind}"),
        };
        let idx = list.len();
        list.push(program);
        self.seen.insert(key, idx);
        Ok(idx)
    }

    fn resource(
        &mut self,
        kind: &str,
        payload: &[u8],
        donor: Option<&[u8]>,
    ) -> Result<(usize, String)> {
        let tag: [u8; 4] = kind.as_bytes().try_into()?;
        let whole = programs::chunk(&tag, payload);
        match kind {
            "coll" => {
                let (program, built) = programs::collision(payload, donor, &mut self.stats)?;
                let idx = self.add("collision", program)?;
                Ok((idx, digest(&built)))
            }
            "skel" => {
                let (program, built) = programs::skeleton(payload, donor, &mut self.stats)?;
                if built != whole {
                    bail!("skeleton program does not reproduce the reference");
                }
                let idx = self.add("skeleton", program)?;
                Ok((idx, digest(&built)))
            }
            "zaa_" => {
                let (program, built) = programs::bank(payload, donor, &mut self.stats)?;
                let body_len = u32::from_le_bytes(built[4..8].try_into().unwrap()) as usize;
                let body = &built[8..8 + body_len];
                if root_motion_signature(body, &self.game)?
                    != root_motion_signature(payload, &self.game)?
                {
                    bail!("bank program does not reproduce the reference's root motion");
                }
                let idx = self.add("bank", program)?;
                Ok((idx, digest(&built)))
            }
            _ => {
                let prog = programs::route(payload, donor, &mut self.stats)?;
                let idx = self.add("route", prog)?;
                Ok((idx, digest(&whole)))
            }
        }
    }
}

fn collect_donor_lvl_paths(
    dir: &Path,
    root: &Path,
    out: &mut HashMap<String, PathBuf>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_donor_lvl_paths(&path, root, out)?;
        } else if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lvl"))
        {
            let rel = path.strip_prefix(root)?;
            if rel.components().any(|c| {
                c.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("addon")
            }) {
                continue;
            }
            let norm = census::canonical_path(&rel.to_string_lossy().replace('\\', "/"));
            out.insert(norm, path);
        }
    }
    Ok(())
}

fn push_row_field(row: &mut Vec<(String, PyJson)>, key: &str, item: PyJson) {
    if let Some((_, PyJson::Arr(arr))) = row.iter_mut().find(|(k, _)| k == key) {
        arr.push(item);
    } else {
        row.push((key.to_owned(), PyJson::Arr(vec![item])));
    }
}

pub fn generate(
    reference_root: &Path,
    donor_root: &Path,
    out: &Path,
    program_out: &Path,
    reference_census: Option<PyJson>,
    donor_census: Option<PyJson>,
) -> Result<PyJson> {
    let reference = match reference_census {
        Some(c) => c,
        None => census::scan(reference_root, false)?,
    };
    let donor = match donor_census {
        Some(c) => c,
        None => census::scan(donor_root, false)?,
    };
    let ref_src = reference
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing reference source"))?;
    let donor_src = donor
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing donor source"))?;
    let game = ref_src
        .get("game")
        .and_then(PyJson::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing game"))?
        .to_owned();
    let platform = donor_src
        .get("platform")
        .and_then(PyJson::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing platform"))?
        .to_owned();
    if ref_src.get("platform").and_then(PyJson::as_str) != Some("ps2")
        || donor_src.get("game").and_then(PyJson::as_str) != Some(game.as_str())
        || !matches!(platform.as_str(), "pc" | "xbox")
    {
        bail!("need a PS2 reference and a same-game PC/Xbox donor");
    }

    let ref_files: HashMap<String, String> = reference
        .get("files")
        .and_then(PyJson::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            (
                r.get("name").unwrap().as_str().unwrap().to_owned(),
                r.get("sha256").unwrap().as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let mut donor_files_vec: Vec<(String, String)> = donor
        .get("files")
        .and_then(PyJson::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            (
                r.get("name").unwrap().as_str().unwrap().to_owned(),
                r.get("sha256").unwrap().as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let donor_files: HashMap<String, String> = donor_files_vec.iter().cloned().collect();

    for p in [out, program_out] {
        if std::fs::symlink_metadata(p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            bail!("output may not be a symlink");
        }
    }

    let mut book = ProgramBook::new(game.clone());
    let mut files: Vec<(String, Vec<(String, PyJson)>)> = Vec::new();
    let mut report_maps: Vec<(String, PyJson)> = Vec::new();

    let mut donor_paths: HashMap<String, PathBuf> = HashMap::new();
    if donor_root.is_dir() {
        collect_donor_lvl_paths(donor_root, donor_root, &mut donor_paths)?;
    }

    let donor_name_set: BTreeSet<String> = donor_files.keys().cloned().collect();
    for (file, raw_reference) in census::input_files(reference_root, Some(&donor_name_set))? {
        let donor_sha = donor_files[&file].clone();
        let mut row: Vec<(String, PyJson)> = vec![
            ("file".into(), PyJson::Str(file.clone())),
            ("sha256".into(), PyJson::Str(donor_sha.clone())),
        ];
        let raw_donor = if let Some(dp) = donor_paths.get(&file) {
            std::fs::read(dp)?
        } else {
            let one = BTreeSet::from([file.clone()]);
            census::input_files(donor_root, Some(&one))?
                .into_iter()
                .find(|(n, _)| n == &file)
                .map(|(_, b)| b)
                .ok_or_else(|| anyhow::anyhow!("missing donor file {file}"))?
        };
        if digest(&raw_donor) != donor_sha || digest(&raw_reference) != ref_files[&file] {
            bail!("census fingerprint changed for {file}");
        }
        let ar = resources(&raw_reference)?;
        let br = resources(&raw_donor)?;
        let bi: HashMap<ResIdentity, usize> = br
            .iter()
            .enumerate()
            .map(|(i, r)| (res_identity(r), i))
            .collect();
        let ai: HashMap<ResIdentity, usize> = ar
            .iter()
            .enumerate()
            .map(|(i, r)| (res_identity(r), i))
            .collect();
        let polygon = boundaries(&ar, &game)?;

        for item in &ar {
            let (loc, tag, payload) = item;
            let key = res_identity(item);
            let other = bi.get(&key).map(|&idx| &br[idx]);
            if census::is_class_tag(tag) {
                let target = class_record(loc, tag, payload)?;
                let existing = match other {
                    Some((ol, _, op)) => Some(class_record(ol, tag, op)?),
                    None => None,
                };
                if existing.as_ref() != Some(&target) {
                    push_row_field(&mut row, "classes", target);
                }
            } else if tag == b"wrld" {
                let target = world_record(loc, payload)?;
                let existing = match other {
                    Some((ol, _, op)) => Some(world_record(ol, op)?),
                    None => None,
                };
                if let Some(patch) = world_difference(&target, existing.as_ref())? {
                    push_row_field(&mut row, "world", patch);
                }
            } else if tag == b"prim" {
                let mut t_ent = loc.to_entries();
                t_ent.push(("records".into(), PyJson::Arr(primitive_records(payload)?)));
                let target = PyJson::ObjOrd(t_ent);
                let changed = match other {
                    None => true,
                    Some((ol, _, op)) => {
                        let mut e_ent = ol.to_entries();
                        e_ent.push(("records".into(), PyJson::Arr(primitive_records(op)?)));
                        !same(&target, &PyJson::ObjOrd(e_ent))?
                    }
                };
                if changed {
                    push_row_field(&mut row, "primitives", target);
                }
            } else if tag == b"modl" {
                if let Some((ol, _, op)) = other {
                    let target = model_bounds(&loc.to_entries(), payload)?;
                    let ex = model_bounds(&ol.to_entries(), op)?;
                    if !same(&target, &ex)? {
                        push_row_field(&mut row, "models", target);
                    }
                }
            } else if tag == b"sky_" {
                let mut t_ent = loc.to_entries();
                t_ent.push(("nodes".into(), PyJson::Arr(config_nodes(payload)?)));
                let target = PyJson::ObjOrd(t_ent);
                let existing = match other {
                    Some((ol, _, op)) => {
                        let mut e_ent = ol.to_entries();
                        e_ent.push(("nodes".into(), PyJson::Arr(config_nodes(op)?)));
                        Some(PyJson::ObjOrd(e_ent))
                    }
                    None => None,
                };
                if existing.as_ref() != Some(&target) {
                    push_row_field(&mut row, "sky", target);
                }
            } else if tag == b"tern" {
                if let Some((_, _, op)) = other {
                    if geometry::child(payload, b"WATR")?.is_none()
                        && geometry::child(op, b"WATR")?.is_some()
                    {
                        push_row_field(&mut row, "remove_water", PyJson::ObjOrd(loc.to_entries()));
                    }
                    let (target, summary) =
                        terrain_record(&loc.to_entries(), payload, op, &polygon)?;
                    if let Some((_, slot)) = report_maps.iter_mut().find(|(k, _)| k == &file) {
                        *slot = summary;
                    } else {
                        report_maps.push((file.clone(), summary));
                    }
                    if let Some(t) = target {
                        push_row_field(&mut row, "terrain", t);
                    }
                    if game == "bf1" && matches!(file.as_str(), "kas/kas1.lvl" | "nab/nab2.lvl") {
                        if row.iter().any(|(k, _)| k == "water_mask") {
                            bail!("multiple {file} water corrections");
                        }
                        row.push((
                            "water_mask".into(),
                            water_mask_record(payload, op, &polygon)?,
                        ));
                    }
                }
            } else if matches!(
                tag,
                b"PATH" | b"path" | b"plan" | b"plnp" | b"skel" | b"zaa_"
            ) {
                if tag == b"zaa_" {
                    let ref_motion = root_motion_signature(payload, &game)?;
                    let donor_motion = match other {
                        Some((_, _, op)) => root_motion_signature(op, &game)?,
                        None => Vec::new(),
                    };
                    if ref_motion == donor_motion {
                        continue;
                    }
                } else if other.is_some_and(|(_, _, op)| *op == *payload) {
                    continue;
                }
                let kind = std::str::from_utf8(tag)?;
                let (prog_idx, sha) = book.resource(kind, payload, other.map(|(_, _, op)| *op))?;
                let mut ent = loc.to_entries();
                ent.push(("kind".into(), PyJson::Str(kind.to_owned())));
                ent.push(("program".into(), PyJson::Int(prog_idx as i64)));
                ent.push(("sha256".into(), PyJson::Str(sha)));
                push_row_field(&mut row, "resources", PyJson::ObjOrd(ent));
            } else if tag == b"coll" {
                if other.is_some_and(|(_, _, op)| *op == *payload) {
                    continue;
                }
                let (prog_idx, sha) =
                    book.resource("coll", payload, other.map(|(_, _, op)| *op))?;
                let mut ent = loc.to_entries();
                ent.push(("program".into(), PyJson::Int(prog_idx as i64)));
                ent.push(("sha256".into(), PyJson::Str(sha)));
                push_row_field(&mut row, "collision", PyJson::ObjOrd(ent));
            }
        }

        for item in &br {
            let (loc, tag, _) = item;
            if !ai.contains_key(&res_identity(item)) {
                let category = if census::is_class_tag(tag) {
                    Some("remove_classes")
                } else {
                    match tag {
                        b"coll" => Some("remove_collision"),
                        b"prim" => Some("remove_primitives"),
                        b"PATH" | b"path" | b"plan" | b"plnp" | b"skel" => Some("remove_resources"),
                        _ => None,
                    }
                };
                if let Some(cat) = category {
                    let mut ent = loc.to_entries();
                    ent.push((
                        "kind".into(),
                        PyJson::Str(std::str::from_utf8(tag)?.to_owned()),
                    ));
                    push_row_field(&mut row, cat, PyJson::ObjOrd(ent));
                }
            }
        }
        files.push((file, row));
    }

    let indexed: BTreeSet<String> = files.iter().map(|(f, _)| f.clone()).collect();
    for (file, sha) in donor_files_vec.drain(..) {
        if !indexed.contains(&file) {
            files.push((
                file.clone(),
                vec![
                    ("file".into(), PyJson::Str(file)),
                    ("sha256".into(), PyJson::Str(sha)),
                ],
            ));
        }
    }

    let (_, target_files, _, _) = table::convert(&reference)?;
    let mut mission_facts_added: Option<i64> = None;
    for (file, row) in &mut files {
        if let Some(cf) = target_files.get(file) {
            if !cf.missions.is_empty() {
                row.push(("missions".into(), PyJson::Arr(cf.missions.clone())));
            }
        }
    }
    if let Some((_, mission_row)) = files.iter_mut().find(|(f, _)| f == "mission.lvl") {
        if let Some((_, PyJson::Arr(missions))) =
            mission_row.iter_mut().find(|(k, _)| k == "missions")
        {
            if !missions.is_empty() {
                let one = BTreeSet::from(["mission.lvl".to_owned()]);
                let ref_lvl = census::input_files(reference_root, Some(&one))?
                    .into_iter()
                    .find(|(n, _)| n == "mission.lvl")
                    .map(|(_, b)| b)
                    .ok_or_else(|| anyhow::anyhow!("missing reference mission.lvl"))?;
                let donor_lvl = census::input_files(donor_root, Some(&one))?
                    .into_iter()
                    .find(|(n, _)| n == "mission.lvl")
                    .map(|(_, b)| b)
                    .ok_or_else(|| anyhow::anyhow!("missing donor mission.lvl"))?;
                mission_facts_added =
                    Some(mission_differences(missions, &ref_lvl, &donor_lvl, &game)?);
            }
        }
    }

    files.sort_by(|a, b| a.0.cmp(&b.0));
    let pres_sorted: Vec<PyJson> = table::presentation_hashes()
        .iter()
        .map(|&h| PyJson::Int(i64::from(h)))
        .collect();
    let document = PyJson::obj_ord([
        ("schema", PyJson::Int(SCHEMA)),
        ("reference", PyJson::Str("ps2-v1".into())),
        ("game", PyJson::Str(game.clone())),
        ("platform", PyJson::Str(platform.clone())),
        ("presentation_hashes", PyJson::Arr(pres_sorted)),
        (
            "files",
            PyJson::Arr(files.into_iter().map(|(_, r)| PyJson::ObjOrd(r)).collect()),
        ),
    ]);
    let data = encoded(&document)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out, &data)?;

    let prog_doc = PyJson::obj_ord([
        ("schema", PyJson::Int(SCHEMA)),
        ("reference", PyJson::Str("ps2-v1".into())),
        ("game", PyJson::Str(game.clone())),
        ("platform", PyJson::Str(platform.clone())),
        ("collision", PyJson::Arr(book.collision.clone())),
        ("skeleton", PyJson::Arr(book.skeleton.clone())),
        ("route", PyJson::Arr(book.route.clone())),
        ("bank", PyJson::Arr(book.bank.clone())),
    ]);
    let program_data = encoded(&prog_doc)?;
    if let Some(parent) = program_out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(program_out, &program_data)?;

    let mut report = vec![
        ("game".into(), PyJson::Str(game)),
        ("platform".into(), PyJson::Str(platform)),
        ("maps".into(), PyJson::ObjOrd(report_maps)),
    ];
    if let Some(added) = mission_facts_added {
        report.push(("mission_facts_added".into(), PyJson::Int(added)));
    }
    report.push(("table_bytes".into(), PyJson::Int(data.len() as i64)));
    report.push(("table_sha256".into(), PyJson::Str(digest(&data))));
    report.push((
        "program_bytes".into(),
        PyJson::Int(program_data.len() as i64),
    ));
    report.push(("program_sha256".into(), PyJson::Str(digest(&program_data))));
    report.push((
        "programs".into(),
        PyJson::obj_ord([
            ("collision", PyJson::Int(book.collision.len() as i64)),
            ("skeleton", PyJson::Int(book.skeleton.len() as i64)),
            ("route", PyJson::Int(book.route.len() as i64)),
            ("bank", PyJson::Int(book.bank.len() as i64)),
        ]),
    ));
    report.push((
        "program_bytes_by_kind".into(),
        PyJson::obj_ord([
            (
                "collision",
                PyJson::Int(encoded(&PyJson::Arr(book.collision))?.len() as i64),
            ),
            (
                "skeleton",
                PyJson::Int(encoded(&PyJson::Arr(book.skeleton))?.len() as i64),
            ),
            (
                "route",
                PyJson::Int(encoded(&PyJson::Arr(book.route))?.len() as i64),
            ),
            (
                "bank",
                PyJson::Int(encoded(&PyJson::Arr(book.bank))?.len() as i64),
            ),
        ]),
    ));
    report.push((
        "instructions".into(),
        PyJson::Obj(
            book.stats
                .into_iter()
                .map(|(k, v)| (k, PyJson::Int(v)))
                .collect(),
        ),
    ));
    Ok(PyJson::ObjOrd(report))
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!(
            "usage: cargo xtask gameplay corrections REF DONOR --out OUT --programs-out PROG [--reference-census C] [--donor-census C] [--report R]"
        );
        return Ok(0);
    }
    let out = p.value("--out")?.map(PathBuf::from);
    let programs_out = p.value("--programs-out")?.map(PathBuf::from);
    let reference_census = p.value("--reference-census")?.map(PathBuf::from);
    let donor_census = p.value("--donor-census")?.map(PathBuf::from);
    let report_path = p.value("--report")?.map(PathBuf::from);
    let pos = p.positional(2, "REF DONOR")?;
    let reference = PathBuf::from(&pos[0]);
    let donor = PathBuf::from(&pos[1]);
    let (Some(out), Some(programs_out)) = (out, programs_out) else {
        return usage(
            "usage: cargo xtask gameplay corrections REF DONOR --out OUT --programs-out PROG [--reference-census C] [--donor-census C] [--report R]",
        );
    };
    let ref_c = match reference_census {
        Some(p) => Some(PyJson::parse(&std::fs::read_to_string(p)?)?),
        None => None,
    };
    let donor_c = match donor_census {
        Some(p) => Some(PyJson::parse(&std::fs::read_to_string(p)?)?),
        None => None,
    };
    let report = generate(&reference, &donor, &out, &programs_out, ref_c, donor_c)?;
    if let Some(rp) = report_path {
        if let Some(parent) = rp.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(&rp, encoded(&report)?)?;
    }
    println!("{}", report.dumps_sorted_default()?);
    Ok(0)
}
