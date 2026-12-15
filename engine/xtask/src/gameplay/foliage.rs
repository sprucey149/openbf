//! Generate PS2 foliage lookup numbers, without copying executable bytes
//! (ported from scripts/gameplay_foliage.py).
//!
//!     cargo xtask gameplay foliage --bf1 SWBFRONT.ELF --bf2 SWBFRNT2.ELF --output foliage-v1.json

use crate::util::{usage, Args};
use crate::version::geometry;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub const ADDRESSES_BF1: (u32, u32) = (0x5453C8, 0x518948);
pub const ADDRESSES_BF2: (u32, u32) = (0x636AC8, 0x5FFB20);
pub const CHECKSUM_RNG: u32 = 0xF1FDBA48;
pub const CHECKSUM_ATLAS: u32 = 0x000BE48D;

pub fn addresses(game: &str) -> Result<(u32, u32)> {
    match game {
        "bf1" => Ok(ADDRESSES_BF1),
        "bf2" => Ok(ADDRESSES_BF2),
        _ => bail!("unknown game {game}"),
    }
}

pub fn fnv(data: &[u8]) -> u32 {
    let mut value: u32 = 2166136261;
    for &byte in data {
        value = (value ^ u32::from(byte)).wrapping_mul(16777619);
    }
    value
}

/// Resolve a virtual range through an ELF32 little-endian LOAD segment.
pub fn elf_bytes(data: &[u8], address: u32, size: usize) -> Result<Vec<u8>> {
    if data.len() < 52 || &data[..7] != b"\x7fELF\x01\x01\x01" {
        bail!("expected ELF32 little-endian executable");
    }
    let machine = u16::from_le_bytes([data[18], data[19]]);
    if machine != 8 {
        bail!("expected MIPS executable");
    }
    let phoff = u32::from_le_bytes(data[28..32].try_into().unwrap()) as usize;
    let phsize = u16::from_le_bytes([data[42], data[43]]) as usize;
    let phnum = u16::from_le_bytes([data[44], data[45]]) as usize;
    if phsize < 32 || phoff.saturating_add(phsize.saturating_mul(phnum)) > data.len() {
        bail!("invalid program header table");
    }
    let mut matches = Vec::new();
    let addr_u64 = u64::from(address);
    let end_u64 = addr_u64 + size as u64;
    for i in 0..phnum {
        let off = phoff + i * phsize;
        let kind = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        let offset = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()) as usize;
        let vaddr = u64::from(u32::from_le_bytes(
            data[off + 8..off + 12].try_into().unwrap(),
        ));
        let filesz = u64::from(u32::from_le_bytes(
            data[off + 16..off + 20].try_into().unwrap(),
        ));
        if kind == 1 && vaddr <= addr_u64 && end_u64 <= vaddr + filesz {
            let begin = offset + (addr_u64 - vaddr) as usize;
            if begin.saturating_add(size) > data.len() {
                bail!("LOAD segment points beyond executable");
            }
            matches.push(data[begin..begin + size].to_vec());
        }
    }
    if matches.len() != 1 {
        bail!(
            "expected one LOAD segment for {address:#x}; found {}",
            matches.len()
        );
    }
    Ok(matches.into_iter().next().unwrap())
}

pub fn extract(data: &[u8], game: &str) -> Result<PyJson> {
    let (rng_addr, atlas_addr) = addresses(game)?;
    let rng = elf_bytes(data, rng_addr, 1024)?;
    let atlas = elf_bytes(data, atlas_addr, 0x110)?;
    let rng_sum = fnv(&rng);
    if rng_sum != CHECKSUM_RNG {
        bail!("{game} rng checksum mismatch; unsupported executable");
    }
    let atlas_sum = fnv(&atlas);
    if atlas_sum != CHECKSUM_ATLAS {
        bail!("{game} atlas checksum mismatch; unsupported executable");
    }
    let mut values = Vec::with_capacity(256);
    for i in 0..256 {
        let v = f32::from_le_bytes(rng[i * 4..i * 4 + 4].try_into().unwrap());
        if !v.is_finite() {
            bail!("non-finite placement value");
        }
        values.push(PyJson::Float(f64::from(v)));
    }
    let mut atlases = Vec::new();
    for (name, offset, parts) in [
        ("1", 0xD0usize, 4usize),
        ("3", 0, 3),
        ("4", 0x90, 4),
        ("default", 0x30, 6),
    ] {
        let mut part_arr = Vec::with_capacity(parts);
        for p in 0..parts {
            let mut corner_arr = Vec::with_capacity(4);
            for c in 0..4 {
                let w_off = offset + (p * 8 + c * 2) * 2;
                let u = u16::from_le_bytes([atlas[w_off], atlas[w_off + 1]]);
                let v = u16::from_le_bytes([atlas[w_off + 2], atlas[w_off + 3]]);
                corner_arr.push(PyJson::Arr(vec![
                    PyJson::Float(f64::from(u) / 2048.0),
                    PyJson::Float(f64::from(v) / 2048.0),
                ]));
            }
            part_arr.push(PyJson::Arr(corner_arr));
        }
        atlases.push((name.to_owned(), PyJson::Arr(part_arr)));
    }
    Ok(PyJson::obj_ord([
        ("game", PyJson::Str(game.to_owned())),
        ("source_sha256", PyJson::Str(geometry::fingerprint(data))),
        (
            "placement_virtual_address",
            PyJson::Int(i64::from(rng_addr)),
        ),
        ("placement_fnv1a32", PyJson::Int(i64::from(rng_sum))),
        ("placement_values", PyJson::Arr(values)),
        ("atlas_virtual_address", PyJson::Int(i64::from(atlas_addr))),
        ("atlas_fnv1a32", PyJson::Int(i64::from(atlas_sum))),
        ("atlas_source_uv_divisor", PyJson::Int(2048)),
        ("atlas_uv_by_num_parts", PyJson::ObjOrd(atlases)),
    ]))
}

pub fn generate(bf1: &Path, bf2: &Path) -> Result<PyJson> {
    let row0 = extract(&std::fs::read(bf1)?, "bf1")?;
    let row1 = extract(&std::fs::read(bf2)?, "bf2")?;
    if row0.get("placement_values") != row1.get("placement_values") {
        bail!("BF1/BF2 placement tables differ");
    }
    if row0.get("atlas_uv_by_num_parts") != row1.get("atlas_uv_by_num_parts") {
        bail!("BF1/BF2 atlas tables differ");
    }
    Ok(PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("reference_platform", PyJson::Str("ps2".into())),
        ("tables", PyJson::Arr(vec![row0, row1])),
    ]))
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!(
            "usage: cargo xtask gameplay foliage --bf1 SWBFRONT.ELF --bf2 SWBFRNT2.ELF --output OUT"
        );
        return Ok(0);
    }
    let bf1 = p.value("--bf1")?.map(PathBuf::from);
    let bf2 = p.value("--bf2")?.map(PathBuf::from);
    let output = p.value("--output")?.map(PathBuf::from);
    p.positional(0, "")?;
    let (Some(bf1), Some(bf2), Some(output)) = (bf1, bf2, output) else {
        return usage(
            "usage: cargo xtask gameplay foliage --bf1 SWBFRONT.ELF --bf2 SWBFRNT2.ELF --output OUT",
        );
    };
    let result = generate(&bf1, &bf2)?;
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = result.dumps_indent(2)?;
    text.push('\n');
    std::fs::write(&output, text)?;
    Ok(0)
}
