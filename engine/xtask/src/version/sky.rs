//! Read authored fog and scene ranges directly from munged sky configs
//! (ported from scripts/version_sky.py).
//!
//! Only selected named numeric fields are returned. Values use the same DATA
//! slot layout as mungefs::config; absent fields stay absent rather than zero.

use super::geometry::{self, GeometryError};
use super::py_json::PyJson;
use mungefs::fnv1a_lowercase;
use std::collections::BTreeMap;

const SKY_FIELDS: &[(&str, &str)] = &[
    ("fog_color", "FogColor"),
    ("fog_range", "FogRange"),
    ("near_scene_range", "NearSceneRange"),
    ("far_scene_range", "FarSceneRange"),
    ("ambient_color", "AmbientColor"),
    ("character_ambient_color", "CharacterAmbientColor"),
    ("vehicle_ambient_color", "VehicleAmbientColor"),
];

const LOWRES_FIELDS: &[(&str, &str)] = &[
    ("fog_near", "FogNear"),
    ("fog_far", "FogFar"),
    ("fog_color", "FogColor"),
    ("max_distance", "MaxDistance"),
];

#[derive(Debug, Clone)]
pub struct SkyNode {
    pub hash: u32,
    pub values: Vec<Option<f32>>,
    pub children: Vec<SkyNode>,
}

pub fn config_tree(payload: &[u8], depth: usize) -> Result<Vec<SkyNode>, GeometryError> {
    if depth > 64 {
        return Err(GeometryError("sky config nesting limit".into()));
    }
    let mut nodes: Vec<SkyNode> = Vec::new();
    for (tag, body) in geometry::chunks(payload, false)? {
        if tag == *b"DATA" {
            if body.len() < 5 {
                return Err(GeometryError("short sky DATA".into()));
            }
            let key = u32::from_le_bytes(body[0..4].try_into().unwrap());
            let argc = usize::from(body[4]);
            let end = 5 + 4 * argc;
            if body.len() < end {
                return Err(GeometryError("truncated sky arguments".into()));
            }
            let mut slots = Vec::with_capacity(argc);
            let mut values = Vec::with_capacity(argc);
            for i in 0..argc {
                let b: [u8; 4] = body[5 + i * 4..5 + (i + 1) * 4].try_into().unwrap();
                slots.push(u32::from_le_bytes(b));
                values.push(Some(f32::from_le_bytes(b)));
            }
            let mut blob: &[u8] = &[];
            if body.len() >= end + 4 {
                let length = u32::from_le_bytes(body[end..end + 4].try_into().unwrap()) as usize;
                if end + 4 + length > body.len() {
                    return Err(GeometryError("truncated sky string blob".into()));
                }
                blob = &body[end + 4..end + 4 + length];
            }
            // The string offset is relative to the argument slots, as in the
            // production reader; string slots must never look like fog values.
            let arg_bytes = (4 * argc) as i64;
            let blob_len = blob.len() as i64;
            for (i, &slot) in slots.iter().enumerate() {
                let rel = i64::from(slot) - arg_bytes;
                if 0 <= rel && rel < blob_len {
                    values[i] = None;
                }
            }
            nodes.push(SkyNode {
                hash: key,
                values,
                children: Vec::new(),
            });
        } else if tag == *b"SCOP" {
            let Some(last) = nodes.last_mut() else {
                return Err(GeometryError("sky SCOP without DATA".into()));
            };
            last.children = config_tree(body, depth + 1)?;
        }
    }
    Ok(nodes)
}

fn selected(
    nodes: &[SkyNode],
    fields: &[(&str, &str)],
) -> Result<BTreeMap<String, PyJson>, GeometryError> {
    let mut wanted: BTreeMap<u32, &str> = BTreeMap::new();
    for &(name, label) in fields {
        wanted.insert(fnv1a_lowercase(label), name);
    }
    let mut out = BTreeMap::new();
    for node in nodes {
        let Some(&field) = wanted.get(&node.hash) else {
            continue;
        };
        let values = &node.values;
        if values.is_empty()
            || values.len() > 16
            || values.iter().any(|v| !v.is_some_and(|x| x.is_finite()))
        {
            return Err(GeometryError(format!("invalid numeric sky field {field}")));
        }
        let val = if values.len() == 1 {
            PyJson::Float(f64::from(values[0].unwrap()))
        } else {
            PyJson::Arr(
                values
                    .iter()
                    .map(|v| PyJson::Float(f64::from(v.unwrap())))
                    .collect(),
            )
        };
        out.insert(field.to_string(), val);
    }
    Ok(out)
}

pub fn parse(payload: &[u8]) -> Result<BTreeMap<String, PyJson>, GeometryError> {
    let raw_name = geometry::child(payload, b"NAME")?.unwrap_or(&[]);
    let name = if raw_name.len() == 4 {
        format!(
            "hash_{:08x}",
            u32::from_le_bytes(raw_name.try_into().unwrap())
        )
    } else {
        geometry::name(Some(raw_name))?
    };
    let mut sky_info = BTreeMap::new();
    let mut low_res_terrain = BTreeMap::new();
    let sky_hash = fnv1a_lowercase("SkyInfo");
    let dome_hash = fnv1a_lowercase("DomeInfo");
    let lowres_hash = fnv1a_lowercase("LowResTerrain");
    for node in config_tree(payload, 0)? {
        if node.hash == sky_hash {
            sky_info = selected(&node.children, SKY_FIELDS)?;
        } else if node.hash == dome_hash {
            for child in &node.children {
                if child.hash == lowres_hash {
                    low_res_terrain = selected(&child.children, LOWRES_FIELDS)?;
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    out.insert("name".into(), PyJson::Str(name));
    out.insert("sky_info".into(), PyJson::Obj(sky_info));
    out.insert("low_res_terrain".into(), PyJson::Obj(low_res_terrain));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + data.len() + 3);
        out.extend_from_slice(tag);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        let pad = (4 - (data.len() % 4)) % 4;
        out.resize(out.len() + pad, 0);
        out
    }

    fn record(name: &str, values: &[f32]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&fnv1a_lowercase(name).to_le_bytes());
        body.push(values.len() as u8);
        for &v in values {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(&0u32.to_le_bytes());
        chunk(b"DATA", &body)
    }

    #[test]
    fn preserves_pc_four_argument_ranges_instead_of_truncating_to_ps2() {
        let mut payload = chunk(b"NAME", &0xa097_5b56u32.to_le_bytes());
        payload.extend(record("SkyInfo", &[]));
        let mut scop_body = record("NearSceneRange", &[20.0, 30.0, 60.0, 80.0]);
        scop_body.extend(record("FarSceneRange", &[300.0, 1000.0]));
        scop_body.extend(record("FogColor", &[95.0, 111.0, 126.0]));
        payload.extend(chunk(b"SCOP", &scop_body));

        let row = parse(&payload).unwrap();
        assert_eq!(row["name"], PyJson::Str("hash_a0975b56".into()));
        let info = row["sky_info"].as_obj().unwrap();
        assert_eq!(
            info["near_scene_range"],
            PyJson::Arr(vec![
                PyJson::Float(20.0),
                PyJson::Float(30.0),
                PyJson::Float(60.0),
                PyJson::Float(80.0),
            ])
        );
        assert_eq!(
            info["far_scene_range"],
            PyJson::Arr(vec![PyJson::Float(300.0), PyJson::Float(1000.0)])
        );
        assert!(!info.contains_key("fog_range"));
    }

    #[test]
    fn absent_values_are_not_zero_and_nonfinite_values_refuse() {
        let mut payload = chunk(b"NAME", b"sky\0");
        payload.extend(record("SkyInfo", &[]));
        let row = parse(&payload).unwrap();
        assert!(row["sky_info"].as_obj().unwrap().is_empty());

        let mut bad = payload;
        bad.extend(chunk(b"SCOP", &record("FogRange", &[0.0, f32::NAN])));
        assert!(parse(&bad).is_err());
    }

    #[test]
    fn truncated_scopes_and_argument_arrays_refuse() {
        let orphan_scop = chunk(b"SCOP", &record("FogRange", &[0.0, 100.0]));
        assert!(config_tree(&orphan_scop, 0).is_err());

        let mut short_data = Vec::new();
        short_data.extend_from_slice(&1u32.to_le_bytes());
        short_data.push(2u8);
        short_data.extend_from_slice(&1.0f32.to_le_bytes());
        assert!(config_tree(&chunk(b"DATA", &short_data), 0).is_err());
    }
}
