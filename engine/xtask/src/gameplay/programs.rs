//! Instructions that turn a player's own donor resource into the PS2's gameplay resource
//! (ported from scripts/gameplay_programs.py).

use crate::version::geometry;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::collections::{BTreeMap, HashMap};

pub fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let pad = (4 - (payload.len() % 4)) % 4;
    let mut out = Vec::with_capacity(8 + payload.len() + pad);
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out.resize(out.len() + pad, 0);
    out
}

pub fn digest(value: &[u8]) -> String {
    geometry::fingerprint(value)
}

/// Format an f64 matching Python float(format(value, f".{digits}g")).
pub fn py_sigfigs(value: f64, digits: usize) -> f64 {
    if value == 0.0 {
        return value;
    }
    let prec = digits.saturating_sub(1);
    let s = format!("{:.prec$e}", value.abs());
    let mut short: f64 = s.parse().unwrap_or(value.abs());
    if value.is_sign_negative() {
        short = -short;
    }
    short
}

/// The shortest decimal that reads back as these exact f32 bits.
pub fn number(raw: [u8; 4]) -> Result<PyJson> {
    let value = f32::from_le_bytes(raw);
    if !value.is_finite() {
        bail!("nonfinite gameplay number");
    }
    if raw == [0, 0, 0, 0x80] {
        return Ok(PyJson::Float(-0.0));
    }
    let val_f64 = f64::from(value);
    for digits in 1..=9 {
        let short = py_sigfigs(val_f64, digits);
        if (short as f32).to_le_bytes() == raw {
            if short.fract() == 0.0 && short.abs() < ((1u32 << 24) as f64) {
                return Ok(PyJson::Int(short as i64));
            }
            return Ok(PyJson::Float(short));
        }
    }
    bail!("f32 needs more than nine digits")
}

pub fn bits(value: f64) -> [u8; 4] {
    (value as f32).to_le_bytes()
}

/// f32 + f32: a written delta is a decimal, so it becomes its f32 first, as the bake reads it.
pub fn f32_add(a: f64, b: f64) -> f64 {
    let b32 = f64::from(b as f32);
    f64::from((a + b32) as f32)
}

pub fn text(raw: &[u8]) -> Result<String> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let slice = &raw[..end];
    if !slice.is_ascii() {
        bail!("non-ASCII text in gameplay program");
    }
    Ok(std::str::from_utf8(slice)?.to_owned())
}

// ---------- collision ----------

#[derive(Clone, Debug)]
pub struct CollisionMesh {
    pub name: Vec<u8>,
    pub node: Vec<u8>,
    pub mask: Option<Vec<u8>>,
    pub bounds: [u8; 24],
    pub vertices: Vec<[u8; 12]>,
    pub polygons: Vec<Vec<u16>>,
}

pub fn parse_collision(payload: &[u8]) -> Result<CollisionMesh> {
    let children = geometry::chunks(payload, false)?;
    let tags: Vec<[u8; 4]> = children.iter().map(|(t, _)| *t).collect();
    let ok = tags == [*b"NAME", *b"NODE", *b"INFO", *b"POSI", *b"TREE"]
        || tags == [*b"NAME", *b"MASK", *b"NODE", *b"INFO", *b"POSI", *b"TREE"];
    if !ok {
        bail!("unexpected collision layout");
    }
    let mut parts: HashMap<[u8; 4], &[u8]> = HashMap::new();
    for (t, p) in children {
        parts.insert(t, p);
    }
    let posi = parts[b"POSI"];
    let mut vertices = Vec::with_capacity(posi.len() / 12);
    let mut off = 0usize;
    while off + 12 <= posi.len() {
        vertices.push(posi[off..off + 12].try_into().unwrap());
        off += 12;
    }
    let mut polygons = Vec::new();
    for (tag, leaf) in geometry::chunks(parts[b"TREE"], false)? {
        if &tag == b"LEAF" {
            let count = leaf[0] as usize;
            let mut poly = Vec::with_capacity(count);
            for i in 0..count {
                let p_off = 7 + i * 2;
                poly.push(u16::from_le_bytes([leaf[p_off], leaf[p_off + 1]]));
            }
            polygons.push(poly);
        }
    }
    let mut name = text(parts[b"NAME"])?.into_bytes();
    name.push(0);
    let mut node = text(parts[b"NODE"])?.into_bytes();
    node.push(0);
    let bounds: [u8; 24] = parts[b"INFO"][16..40].try_into()?;
    Ok(CollisionMesh {
        name,
        node,
        mask: parts.get(b"MASK").map(|s| s.to_vec()),
        bounds,
        vertices,
        polygons,
    })
}

pub fn collision_chunk(mesh: &CollisionMesh) -> Vec<u8> {
    let mut leaves = Vec::new();
    let mut total_indices = 0u32;
    for p in &mesh.polygons {
        total_indices += p.len() as u32;
        let mut leaf = Vec::with_capacity(7 + p.len() * 2);
        leaf.push(p.len() as u8);
        leaf.extend_from_slice(&[0u8; 6]);
        for &idx in p {
            leaf.extend_from_slice(&idx.to_le_bytes());
        }
        leaves.extend_from_slice(&chunk(b"LEAF", &leaf));
    }
    let mut info = Vec::with_capacity(40);
    info.extend_from_slice(&(mesh.vertices.len() as u32).to_le_bytes());
    info.extend_from_slice(&0u32.to_le_bytes());
    info.extend_from_slice(&(mesh.polygons.len() as u32).to_le_bytes());
    info.extend_from_slice(&total_indices.to_le_bytes());
    info.extend_from_slice(&mesh.bounds);

    let mut body = chunk(b"NAME", &mesh.name);
    if let Some(ref mask) = mesh.mask {
        body.extend_from_slice(&chunk(b"MASK", mask));
    }
    body.extend_from_slice(&chunk(b"NODE", &mesh.node));
    body.extend_from_slice(&chunk(b"INFO", &info));
    let mut posi = Vec::with_capacity(mesh.vertices.len() * 12);
    for v in &mesh.vertices {
        posi.extend_from_slice(v);
    }
    body.extend_from_slice(&chunk(b"POSI", &posi));
    body.extend_from_slice(&chunk(b"TREE", &leaves));
    chunk(b"coll", &body)
}

fn unpack_vec3(raw: [u8; 12]) -> [f64; 3] {
    [
        f64::from(f32::from_le_bytes(raw[0..4].try_into().unwrap())),
        f64::from(f32::from_le_bytes(raw[4..8].try_into().unwrap())),
        f64::from(f32::from_le_bytes(raw[8..12].try_into().unwrap())),
    ]
}

fn pack_vec3(v: [f64; 3]) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..4].copy_from_slice(&bits(v[0]));
    out[4..8].copy_from_slice(&bits(v[1]));
    out[8..12].copy_from_slice(&bits(v[2]));
    out
}

fn canonical_f64_key(x: f64) -> u64 {
    if x == 0.0 {
        0.0f64.to_bits()
    } else {
        x.to_bits()
    }
}

fn best_translation(
    literal: &[[u8; 12]],
    donor: &[[u8; 12]],
) -> (Option<[f64; 3]>, HashMap<[u8; 12], usize>) {
    if literal.is_empty() || donor.is_empty() {
        return (None, HashMap::new());
    }
    let wanted: std::collections::HashSet<[u8; 12]> = literal.iter().copied().collect();
    // Preserve insertion order for ties, matching Python Counter.most_common(6).
    let mut votes: HashMap<[u64; 3], (usize, usize, [f64; 3])> = HashMap::new();
    let step = (literal.len() / 24).max(1);
    let sample: Vec<[u8; 12]> = literal.iter().step_by(step).take(24).copied().collect();
    let points: Vec<[f64; 3]> = donor.iter().take(2000).map(|&v| unpack_vec3(v)).collect();
    let mut seq = 0usize;
    for raw in sample {
        let p = unpack_vec3(raw);
        for &q in &points {
            let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
            let key = [
                canonical_f64_key(d[0]),
                canonical_f64_key(d[1]),
                canonical_f64_key(d[2]),
            ];
            match votes.get_mut(&key) {
                Some(entry) => entry.0 += 1,
                None => {
                    votes.insert(key, (1, seq, d));
                    seq += 1;
                }
            }
        }
    }
    let mut ranked: Vec<(usize, usize, [f64; 3])> = votes.into_values().collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(6);

    let mut best: Option<[f64; 3]> = None;
    let mut best_hits: HashMap<[u8; 12], usize> = HashMap::new();
    for (_, _, raw_delta) in ranked {
        let delta = [
            f64::from(raw_delta[0] as f32),
            f64::from(raw_delta[1] as f32),
            f64::from(raw_delta[2] as f32),
        ];
        let mut hits: HashMap<[u8; 12], usize> = HashMap::new();
        for (index, &raw) in donor.iter().enumerate() {
            let [x, y, z] = unpack_vec3(raw);
            let moved = pack_vec3([
                f32_add(x, delta[0]),
                f32_add(y, delta[1]),
                f32_add(z, delta[2]),
            ]);
            if wanted.contains(&moved) {
                hits.entry(moved).or_insert(index);
            }
        }
        if hits.len() > best_hits.len() {
            best = Some(delta);
            best_hits = hits;
        }
    }
    if best_hits.len() >= 8 {
        (best, best_hits)
    } else {
        (None, HashMap::new())
    }
}

fn midpoints(donor_mesh: Option<&CollisionMesh>) -> HashMap<[u8; 12], (usize, usize)> {
    let mut out = HashMap::new();
    let Some(donor) = donor_mesh else {
        return out;
    };
    let vertices = &donor.vertices;
    for polygon in &donor.polygons {
        let len = polygon.len();
        for i in 0..len {
            let a = polygon[i] as usize;
            let b = polygon[(i + 1) % len] as usize;
            let pa = unpack_vec3(vertices[a]);
            let pb = unpack_vec3(vertices[b]);
            let mid = pack_vec3([
                (pa[0] + pb[0]) / 2.0,
                (pa[1] + pb[1]) / 2.0,
                (pa[2] + pb[2]) / 2.0,
            ]);
            out.entry(mid).or_insert((a, b));
        }
    }
    out
}

fn encode_vertices(
    target: &[[u8; 12]],
    donor: Option<&CollisionMesh>,
    stats: &mut BTreeMap<String, i64>,
) -> Result<Vec<PyJson>> {
    let empty: &[[u8; 12]] = &[];
    let donor_verts = donor.map_or(empty, |d| d.vertices.as_slice());
    let mut from_donor: HashMap<[u8; 12], usize> = HashMap::new();
    for (index, &raw) in donor_verts.iter().enumerate() {
        from_donor.entry(raw).or_insert(index);
    }
    let missing: Vec<[u8; 12]> = target
        .iter()
        .copied()
        .filter(|raw| !from_donor.contains_key(raw))
        .collect();
    let (delta, moved) = best_translation(&missing, donor_verts);
    let splits = midpoints(donor);
    let mut pairs: HashMap<(usize, [u8; 8]), usize> = HashMap::new();
    for (index, &raw) in donor_verts.iter().enumerate() {
        for axis in 0..3 {
            let mut kept = [0u8; 8];
            let a = axis * 4;
            kept[..a].copy_from_slice(&raw[..a]);
            kept[a..].copy_from_slice(&raw[a + 4..]);
            pairs.entry((axis, kept)).or_insert(index);
        }
    }

    let mut ops: Vec<PyJson> = Vec::new();
    let mut i = 0usize;
    while i < target.len() {
        let raw = target[i];
        if let Some(&start) = from_donor.get(&raw) {
            let mut count = 1usize;
            while i + count < target.len()
                && start + count < donor_verts.len()
                && donor_verts[start + count] == target[i + count]
            {
                count += 1;
            }
            ops.push(PyJson::Int(0));
            ops.push(PyJson::Int(start as i64));
            ops.push(PyJson::Int(count as i64));
            *stats.entry("vertices_copied".into()).or_insert(0) += count as i64;
            i += count;
        } else if let Some(&start) = moved.get(&raw) {
            let mut count = 1usize;
            while i + count < target.len()
                && moved.get(&target[i + count]) == Some(&(start + count))
            {
                count += 1;
            }
            let d = delta.unwrap();
            ops.push(PyJson::Int(1));
            ops.push(PyJson::Int(start as i64));
            ops.push(PyJson::Int(count as i64));
            ops.push(number(bits(d[0]))?);
            ops.push(number(bits(d[1]))?);
            ops.push(number(bits(d[2]))?);
            *stats.entry("vertices_translated".into()).or_insert(0) += count as i64;
            i += count;
        } else {
            let mut kept_match = None;
            for axis in 0..3 {
                let mut kept = [0u8; 8];
                let a = axis * 4;
                kept[..a].copy_from_slice(&raw[..a]);
                kept[a..].copy_from_slice(&raw[a + 4..]);
                if let Some(&idx) = pairs.get(&(axis, kept)) {
                    kept_match = Some((axis, idx));
                    break;
                }
            }
            if let Some((axis, idx)) = kept_match {
                let a = axis * 4;
                ops.push(PyJson::Int(2));
                ops.push(PyJson::Int(idx as i64));
                ops.push(PyJson::Int(axis as i64));
                ops.push(number(raw[a..a + 4].try_into().unwrap())?);
                *stats.entry("vertices_moved".into()).or_insert(0) += 1;
            } else if let Some(&(a, b)) = splits.get(&raw) {
                ops.push(PyJson::Int(3));
                ops.push(PyJson::Int(a as i64));
                ops.push(PyJson::Int(b as i64));
                *stats.entry("vertices_derived".into()).or_insert(0) += 1;
            } else {
                ops.push(PyJson::Int(4));
                ops.push(number(raw[0..4].try_into().unwrap())?);
                ops.push(number(raw[4..8].try_into().unwrap())?);
                ops.push(number(raw[8..12].try_into().unwrap())?);
                *stats.entry("vertices_absolute".into()).or_insert(0) += 1;
            }
            i += 1;
        }
    }
    Ok(ops)
}

fn apply_vertices(ops: &[PyJson], donor: Option<&CollisionMesh>) -> Result<Vec<[u8; 12]>> {
    let empty: &[[u8; 12]] = &[];
    let vertices = donor.map_or(empty, |d| d.vertices.as_slice());
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < ops.len() {
        let code = ops[at]
            .as_i64()
            .ok_or_else(|| anyhow::anyhow!("non-integer vertex op"))?;
        match code {
            0 => {
                let start = ops[at + 1].as_i64().unwrap() as usize;
                let count = ops[at + 2].as_i64().unwrap() as usize;
                if start + count > vertices.len() {
                    bail!("vertex copy outside the donor");
                }
                out.extend_from_slice(&vertices[start..start + count]);
                at += 3;
            }
            1 => {
                let start = ops[at + 1].as_i64().unwrap() as usize;
                let count = ops[at + 2].as_i64().unwrap() as usize;
                let dx = ops[at + 3].as_f64().unwrap();
                let dy = ops[at + 4].as_f64().unwrap();
                let dz = ops[at + 5].as_f64().unwrap();
                for &raw in &vertices[start..start + count] {
                    let [x, y, z] = unpack_vec3(raw);
                    out.push(pack_vec3([f32_add(x, dx), f32_add(y, dy), f32_add(z, dz)]));
                }
                at += 6;
            }
            2 => {
                let index = ops[at + 1].as_i64().unwrap() as usize;
                let axis = ops[at + 2].as_i64().unwrap() as usize;
                let value = ops[at + 3].as_f64().unwrap();
                let mut raw = vertices[index];
                raw[axis * 4..axis * 4 + 4].copy_from_slice(&bits(value));
                out.push(raw);
                at += 4;
            }
            3 => {
                let a = unpack_vec3(vertices[ops[at + 1].as_i64().unwrap() as usize]);
                let b = unpack_vec3(vertices[ops[at + 2].as_i64().unwrap() as usize]);
                out.push(pack_vec3([
                    (a[0] + b[0]) / 2.0,
                    (a[1] + b[1]) / 2.0,
                    (a[2] + b[2]) / 2.0,
                ]));
                at += 3;
            }
            4 => {
                out.push(pack_vec3([
                    ops[at + 1].as_f64().unwrap(),
                    ops[at + 2].as_f64().unwrap(),
                    ops[at + 3].as_f64().unwrap(),
                ]));
                at += 4;
            }
            _ => bail!("unknown vertex op"),
        }
    }
    Ok(out)
}

fn first_index(vertices: &[[u8; 12]]) -> HashMap<[u8; 12], u16> {
    let mut out = HashMap::new();
    for (index, &raw) in vertices.iter().enumerate() {
        out.entry(raw).or_insert(index as u16);
    }
    out
}

fn encode_polygons(
    target: &[Vec<u16>],
    vertices: &[[u8; 12]],
    donor: Option<&CollisionMesh>,
    stats: &mut BTreeMap<String, i64>,
) -> Vec<PyJson> {
    let index = first_index(vertices);
    let mut donor_polys: HashMap<Vec<u16>, usize> = HashMap::new();
    let mut remapped: Vec<Option<Vec<u16>>> = Vec::new();
    if let Some(d) = donor {
        for (num, polygon) in d.polygons.iter().enumerate() {
            let mapped: Option<Vec<u16>> = polygon
                .iter()
                .map(|&v| index.get(&d.vertices[v as usize]).copied())
                .collect();
            if let Some(ref m) = mapped {
                donor_polys.entry(m.clone()).or_insert(num);
            }
            remapped.push(mapped);
        }
    }
    let mut ops = Vec::new();
    let mut i = 0usize;
    while i < target.len() {
        let Some(&start) = donor_polys.get(&target[i]) else {
            ops.push(PyJson::Int(target[i].len() as i64));
            for &v in &target[i] {
                ops.push(PyJson::Int(i64::from(v)));
            }
            *stats.entry("polygons_written".into()).or_insert(0) += 1;
            i += 1;
            continue;
        };
        let mut count = 1usize;
        while i + count < target.len()
            && start + count < remapped.len()
            && remapped[start + count].as_deref() == Some(target[i + count].as_slice())
        {
            count += 1;
        }
        ops.push(PyJson::Int(0));
        ops.push(PyJson::Int(start as i64));
        ops.push(PyJson::Int(count as i64));
        *stats.entry("polygons_copied".into()).or_insert(0) += count as i64;
        i += count;
    }
    ops
}

fn apply_polygons(
    ops: &[PyJson],
    vertices: &[[u8; 12]],
    donor: Option<&CollisionMesh>,
) -> Result<Vec<Vec<u16>>> {
    let index = first_index(vertices);
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < ops.len() {
        let code = ops[at].as_i64().unwrap() as usize;
        if code == 0 {
            let start = ops[at + 1].as_i64().unwrap() as usize;
            let count = ops[at + 2].as_i64().unwrap() as usize;
            let d = donor.ok_or_else(|| anyhow::anyhow!("polygon copy without donor"))?;
            for polygon in &d.polygons[start..start + count] {
                let mut mapped = Vec::with_capacity(polygon.len());
                for &v in polygon {
                    mapped.push(*index.get(&d.vertices[v as usize]).ok_or_else(|| {
                        anyhow::anyhow!("missing vertex while applying polygon copy")
                    })?);
                }
                out.push(mapped);
            }
            at += 3;
        } else {
            let mut poly = Vec::with_capacity(code);
            for k in 0..code {
                poly.push(ops[at + 1 + k].as_i64().unwrap() as u16);
            }
            out.push(poly);
            at += 1 + code;
        }
    }
    Ok(out)
}

pub fn collision(
    reference: &[u8],
    donor_payload: Option<&[u8]>,
    stats: &mut BTreeMap<String, i64>,
) -> Result<(PyJson, Vec<u8>)> {
    let target = parse_collision(reference)?;
    let donor = match donor_payload {
        Some(p) => Some(parse_collision(p)?),
        None => None,
    };
    let mut bounds = Vec::with_capacity(6);
    for i in (0..24).step_by(4) {
        bounds.push(number(target.bounds[i..i + 4].try_into().unwrap())?);
    }
    let v_ops = encode_vertices(&target.vertices, donor.as_ref(), stats)?;
    let p_ops = encode_polygons(&target.polygons, &target.vertices, donor.as_ref(), stats);
    let vertices = apply_vertices(&v_ops, donor.as_ref())?;
    let polygons = apply_polygons(&p_ops, &vertices, donor.as_ref())?;
    if vertices != target.vertices || polygons != target.polygons {
        bail!("collision program does not reproduce the reference");
    }
    let mut entries = vec![
        ("n".to_owned(), PyJson::Str(text(&target.node)?)),
        ("b".to_owned(), PyJson::Arr(bounds)),
        ("v".to_owned(), PyJson::Arr(v_ops)),
    ];
    if let Some(ref mask) = target.mask {
        entries.push((
            "m".to_owned(),
            PyJson::Arr(mask.iter().map(|&b| PyJson::Int(i64::from(b))).collect()),
        ));
    }
    entries.push(("p".to_owned(), PyJson::Arr(p_ops)));
    Ok((PyJson::ObjOrd(entries), collision_chunk(&target)))
}

// ---------- skeleton ----------

#[derive(Clone, Debug)]
struct Skeleton {
    name: Vec<u8>,
    bones: Vec<(Vec<u8>, Vec<u8>, [u8; 48])>,
}

fn parse_skeleton(payload: &[u8]) -> Result<Skeleton> {
    let mut parts: HashMap<[u8; 4], &[u8]> = HashMap::new();
    for (t, p) in geometry::chunks(payload, false)? {
        parts.insert(t, p);
    }
    let info = parts[b"INFO"];
    let end = info
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| anyhow::anyhow!("unterminated skeleton INFO name"))?;
    let count = u32::from_le_bytes(info[end + 1..end + 5].try_into()?) as usize;
    let names: Vec<&[u8]> = parts[b"NAME"].split(|&b| b == 0).take(count).collect();
    let parents: Vec<&[u8]> = parts[b"PRNT"].split(|&b| b == 0).take(count).collect();
    let xfrm = parts[b"XFRM"];
    let mut bones = Vec::with_capacity(count);
    for i in 0..count {
        let m: [u8; 48] = xfrm[i * 48..i * 48 + 48].try_into()?;
        bones.push((names[i].to_vec(), parents[i].to_vec(), m));
    }
    Ok(Skeleton {
        name: info[..end].to_vec(),
        bones,
    })
}

fn skeleton_chunk(skel: &Skeleton) -> Vec<u8> {
    let mut info = skel.name.clone();
    info.push(0);
    info.extend_from_slice(&(skel.bones.len() as u32).to_le_bytes());
    let mut names = Vec::new();
    let mut parents = Vec::new();
    let mut xfrm = Vec::with_capacity(skel.bones.len() * 48);
    for (n, p, x) in &skel.bones {
        names.extend_from_slice(n);
        names.push(0);
        parents.extend_from_slice(p);
        parents.push(0);
        xfrm.extend_from_slice(x);
    }
    let mut body = chunk(b"INFO", &info);
    body.extend_from_slice(&chunk(b"NAME", &names));
    body.extend_from_slice(&chunk(b"PRNT", &parents));
    body.extend_from_slice(&chunk(b"XFRM", &xfrm));
    chunk(b"skel", &body)
}

pub fn skeleton(
    reference: &[u8],
    donor_payload: Option<&[u8]>,
    stats: &mut BTreeMap<String, i64>,
) -> Result<(PyJson, Vec<u8>)> {
    let target = parse_skeleton(reference)?;
    let donor_bones = match donor_payload {
        Some(p) => parse_skeleton(p)?.bones,
        None => Vec::new(),
    };
    type BoneTuple = (Vec<u8>, Vec<u8>, [u8; 48]);
    let mut whole: HashMap<BoneTuple, usize> = HashMap::new();
    let mut named: HashMap<(Vec<u8>, Vec<u8>), usize> = HashMap::new();
    for (i, bone) in donor_bones.iter().enumerate().rev() {
        whole.insert(bone.clone(), i);
        named.insert((bone.0.clone(), bone.1.clone()), i);
    }
    let mut bones = Vec::with_capacity(target.bones.len());
    for bone in &target.bones {
        let mut numbers = Vec::with_capacity(12);
        for i in (0..48).step_by(4) {
            numbers.push(number(bone.2[i..i + 4].try_into().unwrap())?);
        }
        if let Some(&idx) = whole.get(bone) {
            bones.push(PyJson::Int(idx as i64));
            *stats.entry("bones_copied".into()).or_insert(0) += 1;
        } else if let Some(&idx) = named.get(&(bone.0.clone(), bone.1.clone())) {
            bones.push(PyJson::Arr(vec![
                PyJson::Int(idx as i64),
                PyJson::Arr(numbers),
            ]));
            *stats.entry("bones_moved".into()).or_insert(0) += 1;
        } else {
            let mut n = bone.0.clone();
            n.push(0);
            let mut p = bone.1.clone();
            p.push(0);
            bones.push(PyJson::Arr(vec![
                PyJson::Str(text(&n)?),
                PyJson::Str(text(&p)?),
                PyJson::Arr(numbers),
            ]));
            *stats.entry("bones_written".into()).or_insert(0) += 1;
        }
    }
    let mut name_nul = target.name.clone();
    name_nul.push(0);
    Ok((
        PyJson::obj_ord([
            ("name", PyJson::Str(text(&name_nul)?)),
            ("bones", PyJson::Arr(bones)),
        ]),
        skeleton_chunk(&target),
    ))
}

// ---------- routes: exact CPython difflib.SequenceMatcher(autojunk=False) ----------

fn words(raw: &[u8]) -> Vec<u32> {
    let n = raw.len() / 4;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(u32::from_le_bytes(
            raw[i * 4..i * 4 + 4].try_into().unwrap(),
        ));
    }
    out
}

fn find_longest_match(
    a: &[u32],
    b2j: &HashMap<u32, Vec<usize>>,
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0usize);
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for (i, word) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut newj2len: HashMap<usize, usize> = HashMap::new();
        if let Some(js) = b2j.get(word) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = if j > 0 {
                    j2len.get(&(j - 1)).copied().unwrap_or(0)
                } else {
                    0
                } + 1;
                newj2len.insert(j, k);
                if k > bestsize {
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
        }
        j2len = newj2len;
    }
    (besti, bestj, bestsize)
}

fn sequence_matcher_opcodes(a: &[u32], b: &[u32]) -> Vec<(bool, usize, usize, usize, usize)> {
    let mut b2j: HashMap<u32, Vec<usize>> = HashMap::new();
    for (j, &val) in b.iter().enumerate() {
        b2j.entry(val).or_default().push(j);
    }
    let mut queue = vec![(0usize, a.len(), 0usize, b.len())];
    let mut matching_blocks: Vec<(usize, usize, usize)> = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = find_longest_match(a, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matching_blocks.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    matching_blocks.sort();
    let mut non_adjacent: Vec<(usize, usize, usize)> = Vec::new();
    let (mut i1, mut j1, mut k1) = (0usize, 0usize, 0usize);
    for (i2, j2, k2) in matching_blocks {
        if i1 + k1 == i2 && j1 + k1 == j2 {
            k1 += k2;
        } else {
            if k1 > 0 {
                non_adjacent.push((i1, j1, k1));
            }
            i1 = i2;
            j1 = j2;
            k1 = k2;
        }
    }
    if k1 > 0 {
        non_adjacent.push((i1, j1, k1));
    }
    non_adjacent.push((a.len(), b.len(), 0));

    let mut ops = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    for (ai, bj, size) in non_adjacent {
        if i < ai || j < bj {
            ops.push((false, i, ai, j, bj));
        }
        i = ai + size;
        j = bj + size;
        if size > 0 {
            ops.push((true, ai, i, bj, j));
        }
    }
    ops
}

pub fn route(
    reference: &[u8],
    donor_payload: Option<&[u8]>,
    stats: &mut BTreeMap<String, i64>,
) -> Result<PyJson> {
    let target = words(reference);
    let donor = donor_payload.map(words).unwrap_or_default();
    let mut ops: Vec<PyJson> = Vec::new();
    let mut rebuilt = Vec::with_capacity(reference.len());

    for (is_equal, a0, a1, b0, b1) in sequence_matcher_opcodes(&donor, &target) {
        if is_equal {
            let len = a1 - a0;
            ops.push(PyJson::Arr(vec![
                PyJson::Int(0),
                PyJson::Int(a0 as i64),
                PyJson::Int(len as i64),
            ]));
            *stats.entry("route_words_copied".into()).or_insert(0) += len as i64;
            for &w in &donor[a0..a1] {
                rebuilt.extend_from_slice(&w.to_le_bytes());
            }
        } else if b1 > b0 {
            let mut op = Vec::with_capacity(1 + (b1 - b0));
            op.push(PyJson::Int(1));
            for &w in &target[b0..b1] {
                op.push(PyJson::Int(i64::from(w)));
                rebuilt.extend_from_slice(&w.to_le_bytes());
            }
            ops.push(PyJson::Arr(op));
            *stats.entry("route_words_written".into()).or_insert(0) += (b1 - b0) as i64;
        }
    }
    let tail = &reference[target.len() * 4..];
    if !tail.is_empty() {
        let mut op = Vec::with_capacity(1 + tail.len());
        op.push(PyJson::Int(2));
        for &b in tail {
            op.push(PyJson::Int(i64::from(b)));
            rebuilt.push(b);
        }
        ops.push(PyJson::Arr(op));
    }
    if rebuilt != reference {
        bail!("route program does not reproduce the reference");
    }
    Ok(PyJson::Arr(ops))
}

// ---------- animation banks ----------

#[derive(Clone, Debug)]
struct BankTrack {
    bone: u32,
    offsets: [u32; 7],
    base: [u8; 12],
    scale: [u8; 4],
}

#[derive(Clone, Debug)]
struct BankClip {
    mask: u64,
    crc: u32,
    ordinal: usize,
    frames: u16,
    tracks: Vec<BankTrack>,
}

#[derive(Clone, Debug)]
struct Bank {
    name: Vec<u8>,
    size: u32,
    version: u32,
    spare: u16,
    tada: Vec<u8>,
    clips: Vec<BankClip>,
}

fn parse_bank(payload: &[u8]) -> Result<Bank> {
    let children = geometry::chunks(payload, true)?;
    if children.len() != 2 || &children[0].0 != b"NAME" || &children[1].0 != b"BIN_" {
        bail!("unexpected animation bank layout");
    }
    let name = children[0].1.to_vec();
    let data = children[1].1;
    if data.len() < 24 {
        bail!("short animation bank header");
    }
    let size = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let version = u32::from_le_bytes(data[8..12].try_into().unwrap());
    let tada_size = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(data[20..22].try_into().unwrap()) as usize;
    let spare = u16::from_le_bytes(data[22..24].try_into().unwrap());
    let mut sections: HashMap<[u8; 4], &[u8]> = HashMap::new();
    for (t, p) in geometry::chunks(&data[24..], true)? {
        sections.insert(t, p);
    }
    let mina = sections[b"MINA"];
    let tnja = sections[b"TNJA"];
    let tada = sections[b"TADA"][..tada_size].to_vec();

    let mut clips = Vec::with_capacity(count);
    let mut first = 0usize;
    let mut seen: HashMap<u32, usize> = HashMap::new();
    for k in 0..count {
        let off = k * 16;
        let mask = u64::from_le_bytes(mina[off..off + 8].try_into().unwrap());
        let crc = u32::from_le_bytes(mina[off + 8..off + 12].try_into().unwrap());
        let frames = u16::from_le_bytes(mina[off + 12..off + 14].try_into().unwrap());
        let bones = u16::from_le_bytes(mina[off + 14..off + 16].try_into().unwrap()) as usize;
        let mut rows = Vec::with_capacity(bones);
        for j in 0..bones {
            let rec = &tnja[(first + j) * 48..(first + j + 1) * 48];
            let bone = u32::from_le_bytes(rec[0..4].try_into().unwrap());
            let mut offsets = [0u32; 7];
            for s in 0..7 {
                offsets[s] = u32::from_le_bytes(rec[4 + s * 4..8 + s * 4].try_into().unwrap());
            }
            let base: [u8; 12] = rec[32..44].try_into().unwrap();
            let scale: [u8; 4] = rec[44..48].try_into().unwrap();
            rows.push(BankTrack {
                bone,
                offsets,
                base,
                scale,
            });
        }
        let ord = *seen.get(&crc).unwrap_or(&0);
        seen.insert(crc, ord + 1);
        clips.push(BankClip {
            mask,
            crc,
            ordinal: ord,
            frames,
            tracks: rows,
        });
        first += bones;
    }
    Ok(Bank {
        name,
        size,
        version,
        spare,
        tada,
        clips,
    })
}

fn channels(bank: &Bank, clip: &BankClip, index: usize) -> Result<Vec<Option<Vec<i16>>>> {
    let track = &clip.tracks[index];
    let mut out = Vec::with_capacity(7);
    for (slot, &offset) in track.offsets.iter().enumerate() {
        if slot >= 4 && !(index < 64 && ((clip.mask >> index) & 1) != 0) {
            out.push(None);
        } else {
            out.push(Some(geometry::stream(
                &bank.tada,
                offset as usize,
                clip.frames as usize,
            )?));
        }
    }
    Ok(out)
}

fn pack_stream(values: &[i16]) -> Vec<u8> {
    if values.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    out.extend_from_slice(&values[0].to_le_bytes());
    let mut current = values[0];
    let mut at = 1usize;
    while at < values.len() {
        let mut run = 0usize;
        while at + run < values.len() && values[at + run] == current && run < 255 {
            run += 1;
        }
        if run >= 2 {
            out.push(0x80);
            out.push(run as u8);
            at += run;
            continue;
        }
        let step = i32::from(values[at]) - i32::from(current);
        if (-126..=127).contains(&step) {
            out.push((step as i8) as u8);
        } else {
            out.push(0x81);
            out.extend_from_slice(&values[at].to_le_bytes());
        }
        current = values[at];
        at += 1;
    }
    out
}

fn run_lengths(values: Option<&[i16]>) -> Vec<PyJson> {
    let Some(values) = values else {
        return Vec::new();
    };
    let mut out: Vec<i64> = Vec::new();
    for &v in values {
        let vi = i64::from(v);
        if out.len() >= 2 && out[out.len() - 2] == vi {
            let last = out.len() - 1;
            out[last] += 1;
        } else {
            out.push(vi);
            out.push(1);
        }
    }
    out.into_iter().map(PyJson::Int).collect()
}

fn from_runs(runs: &[PyJson]) -> Vec<i16> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < runs.len() {
        let val = runs[i].as_i64().unwrap() as i16;
        let count = runs[i + 1].as_i64().unwrap() as usize;
        out.extend(std::iter::repeat_n(val, count));
        i += 2;
    }
    out
}

fn track_numbers(track: &BankTrack, streams: &[Option<Vec<i16>>]) -> Result<Vec<PyJson>> {
    Ok(vec![
        PyJson::Int(i64::from(track.bone)),
        number(track.base[0..4].try_into().unwrap())?,
        number(track.base[4..8].try_into().unwrap())?,
        number(track.base[8..12].try_into().unwrap())?,
        number(track.scale)?,
        PyJson::Arr(
            streams
                .iter()
                .map(|s| PyJson::Arr(run_lengths(s.as_deref())))
                .collect(),
        ),
    ])
}

pub fn bank(
    reference: &[u8],
    donor_payload: Option<&[u8]>,
    stats: &mut BTreeMap<String, i64>,
) -> Result<(PyJson, Vec<u8>)> {
    let target = parse_bank(reference)?;
    let donor = match donor_payload {
        Some(p) => Some(parse_bank(p)?),
        None => None,
    };
    let mut by_identity: HashMap<(u32, usize), usize> = HashMap::new();
    if let Some(ref d) = donor {
        for (i, c) in d.clips.iter().enumerate() {
            by_identity.insert((c.crc, c.ordinal), i);
        }
    }
    let mut clips = Vec::with_capacity(target.clips.len());
    for clip in &target.clips {
        let slot = by_identity.get(&(clip.crc, clip.ordinal)).copied();
        let other = slot.and_then(|s| donor.as_ref().map(|d| &d.clips[s]));
        let shape_matches = other.is_some_and(|o| {
            o.frames == clip.frames
                && o.tracks.len() == clip.tracks.len()
                && o.tracks
                    .iter()
                    .zip(clip.tracks.iter())
                    .all(|(a, b)| a.bone == b.bone)
        });
        if !shape_matches {
            let mut trs = Vec::with_capacity(clip.tracks.len());
            for (idx, t) in clip.tracks.iter().enumerate() {
                let ch = channels(&target, clip, idx)?;
                trs.push(PyJson::Arr(track_numbers(t, &ch)?));
            }
            clips.push(PyJson::obj_ord([
                (
                    "mask",
                    PyJson::Arr(vec![
                        PyJson::Int((clip.mask & 0xFFFF_FFFF) as i64),
                        PyJson::Int((clip.mask >> 32) as i64),
                    ]),
                ),
                ("crc", PyJson::Int(i64::from(clip.crc))),
                ("frames", PyJson::Int(i64::from(clip.frames))),
                ("tracks", PyJson::Arr(trs)),
            ]));
            *stats.entry("clips_written".into()).or_insert(0) += 1;
            continue;
        }
        let other = other.unwrap();
        let donor_ref = donor.as_ref().unwrap();
        let mut patches = Vec::new();
        let mut mask = other.mask;
        for (index, track) in clip.tracks.iter().enumerate() {
            if geometry::root_name(track.bone).is_none() {
                continue;
            }
            let bit = if index < 64 { 1u64 << index } else { 0 };
            mask = (mask & !bit) | (clip.mask & bit);
            let theirs = &other.tracks[index];
            let streams = channels(&target, clip, index)?;
            let their_streams = channels(donor_ref, other, index)?;
            if track.base != theirs.base || track.scale != theirs.scale || streams != their_streams
            {
                let tn = track_numbers(track, &streams)?;
                let mut patch = Vec::with_capacity(6);
                patch.push(PyJson::Int(index as i64));
                patch.extend_from_slice(&tn[1..]);
                patches.push(PyJson::Arr(patch));
                *stats.entry("root_tracks_written".into()).or_insert(0) += 1;
            }
        }
        let mut row = vec![("from".to_owned(), PyJson::Int(slot.unwrap() as i64))];
        if mask != other.mask {
            row.push((
                "mask".to_owned(),
                PyJson::Arr(vec![
                    PyJson::Int((mask & 0xFFFF_FFFF) as i64),
                    PyJson::Int((mask >> 32) as i64),
                ]),
            ));
        }
        if !patches.is_empty() {
            row.push(("roots".to_owned(), PyJson::Arr(patches)));
        }
        clips.push(PyJson::ObjOrd(row));
        *stats.entry("clips_copied".into()).or_insert(0) += 1;
    }
    let program = PyJson::obj_ord([
        ("name", PyJson::Str(text(&target.name)?)),
        ("size", PyJson::Int(i64::from(target.size))),
        ("version", PyJson::Int(i64::from(target.version))),
        ("spare", PyJson::Int(i64::from(target.spare))),
        ("clips", PyJson::Arr(clips)),
    ]);
    let built = bank_chunk(&program, donor.as_ref())?;
    Ok((program, built))
}

fn bank_chunk(program: &PyJson, donor: Option<&Bank>) -> Result<Vec<u8>> {
    let mut tada: Vec<u8> = donor.map_or_else(Vec::new, |d| d.tada.clone());
    let mut mina: Vec<u8> = Vec::new();
    let mut tnja: Vec<u8> = Vec::new();

    let put = |tada: &mut Vec<u8>, streams: &[PyJson], frames: usize| -> Result<[u32; 7]> {
        let mut offsets = [0u32; 7];
        for (slot, runs_val) in streams.iter().enumerate() {
            let runs = runs_val.as_arr().unwrap();
            let values = from_runs(runs);
            if values.is_empty() {
                offsets[slot] = 0;
                continue;
            }
            if values.len() != frames {
                bail!("stream length differs from the clip's frames");
            }
            offsets[slot] = tada.len() as u32;
            tada.extend_from_slice(&pack_stream(&values));
        }
        Ok(offsets)
    };

    let record =
        |tnja: &mut Vec<u8>, bone: u32, offsets: [u32; 7], base: [u8; 12], scale: [u8; 4]| {
            tnja.extend_from_slice(&bone.to_le_bytes());
            for off in offsets {
                tnja.extend_from_slice(&off.to_le_bytes());
            }
            tnja.extend_from_slice(&base);
            tnja.extend_from_slice(&scale);
        };

    let clips = program.get("clips").and_then(PyJson::as_arr).unwrap();
    for clip in clips {
        if let Some(from_idx) = clip.get("from").and_then(PyJson::as_i64) {
            let source = &donor.unwrap().clips[from_idx as usize];
            let mask = match clip.get("mask").and_then(PyJson::as_arr) {
                None => source.mask,
                Some(m) => {
                    (m[0].as_i64().unwrap() as u64) | ((m[1].as_i64().unwrap() as u64) << 32)
                }
            };
            let mut roots: HashMap<usize, &[PyJson]> = HashMap::new();
            if let Some(rs) = clip.get("roots").and_then(PyJson::as_arr) {
                for r in rs {
                    let arr = r.as_arr().unwrap();
                    roots.insert(arr[0].as_i64().unwrap() as usize, arr);
                }
            }
            for (index, track) in source.tracks.iter().enumerate() {
                if let Some(row) = roots.get(&index) {
                    let offsets = put(&mut tada, row[5].as_arr().unwrap(), source.frames as usize)?;
                    let mut base = [0u8; 12];
                    base[0..4].copy_from_slice(&bits(row[1].as_f64().unwrap()));
                    base[4..8].copy_from_slice(&bits(row[2].as_f64().unwrap()));
                    base[8..12].copy_from_slice(&bits(row[3].as_f64().unwrap()));
                    let scale = bits(row[4].as_f64().unwrap());
                    record(&mut tnja, track.bone, offsets, base, scale);
                } else {
                    record(
                        &mut tnja,
                        track.bone,
                        track.offsets,
                        track.base,
                        track.scale,
                    );
                }
            }
            mina.extend_from_slice(&mask.to_le_bytes());
            mina.extend_from_slice(&source.crc.to_le_bytes());
            mina.extend_from_slice(&source.frames.to_le_bytes());
            mina.extend_from_slice(&(source.tracks.len() as u16).to_le_bytes());
        } else {
            let m = clip.get("mask").and_then(PyJson::as_arr).unwrap();
            let mask = (m[0].as_i64().unwrap() as u64) | ((m[1].as_i64().unwrap() as u64) << 32);
            let crc = clip.get("crc").and_then(PyJson::as_i64).unwrap() as u32;
            let frames = clip.get("frames").and_then(PyJson::as_i64).unwrap() as u16;
            let tracks = clip.get("tracks").and_then(PyJson::as_arr).unwrap();
            for row_val in tracks {
                let row = row_val.as_arr().unwrap();
                let bone = row[0].as_i64().unwrap() as u32;
                let offsets = put(&mut tada, row[5].as_arr().unwrap(), frames as usize)?;
                let mut base = [0u8; 12];
                base[0..4].copy_from_slice(&bits(row[1].as_f64().unwrap()));
                base[4..8].copy_from_slice(&bits(row[2].as_f64().unwrap()));
                base[8..12].copy_from_slice(&bits(row[3].as_f64().unwrap()));
                let scale = bits(row[4].as_f64().unwrap());
                record(&mut tnja, bone, offsets, base, scale);
            }
            mina.extend_from_slice(&mask.to_le_bytes());
            mina.extend_from_slice(&crc.to_le_bytes());
            mina.extend_from_slice(&frames.to_le_bytes());
            mina.extend_from_slice(&(tracks.len() as u16).to_le_bytes());
        }
    }

    let tracks = (tnja.len() / 48) as u32;
    let mut header = Vec::with_capacity(24);
    header.extend_from_slice(b"SMNA");
    header
        .extend_from_slice(&(program.get("size").unwrap().as_i64().unwrap() as u32).to_le_bytes());
    header.extend_from_slice(
        &(program.get("version").unwrap().as_i64().unwrap() as u32).to_le_bytes(),
    );
    header.extend_from_slice(&tracks.to_le_bytes());
    header.extend_from_slice(&(tada.len() as u32).to_le_bytes());
    header.extend_from_slice(&(clips.len() as u16).to_le_bytes());
    header
        .extend_from_slice(&(program.get("spare").unwrap().as_i64().unwrap() as u16).to_le_bytes());

    let mut data = header;
    data.extend_from_slice(&chunk(b"MINA", &mina));
    data.extend_from_slice(&chunk(b"TNJA", &tnja));
    data.extend_from_slice(&chunk(b"TADA", &tada));

    let mut name_bytes = program
        .get("name")
        .unwrap()
        .as_str()
        .unwrap()
        .as_bytes()
        .to_vec();
    name_bytes.push(0);
    let mut inner = chunk(b"NAME", &name_bytes);
    inner.extend_from_slice(&chunk(b"BIN_", &data));
    Ok(chunk(b"zaa_", &inner))
}
