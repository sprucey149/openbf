//! PS2 VU1 main-program disassembler (vu1dis.py).

use super::elfrd::{fmt_py_g, main_checkout_root};
use crate::util;
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::collections::BTreeMap;
use std::fs;

const BC: [char; 4] = ['x', 'y', 'z', 'w'];

fn dest(d: u32) -> String {
    let mut s = String::new();
    for (c, b) in [('x', 8), ('y', 4), ('z', 2), ('w', 1)] {
        if d & b != 0 {
            s.push(c);
        }
    }
    s
}

pub fn up11_name(f11: u32) -> Option<&'static str> {
    Some(match f11 {
        0x13c => "ITOF0",
        0x13d => "ITOF4",
        0x13e => "ITOF12",
        0x13f => "ITOF15",
        0x17c => "FTOI0",
        0x17d => "FTOI4",
        0x17e => "FTOI12",
        0x17f => "FTOI15",
        0x1fc => "MULAq",
        0x1fd => "ABS",
        0x1fe => "MULAi",
        0x1ff => "CLIP",
        0x23c => "ADDAq",
        0x23d => "MADDAq",
        0x23e => "ADDAi",
        0x23f => "MADDAi",
        0x27c => "SUBAq",
        0x27d => "MSUBAq",
        0x27e => "SUBAi",
        0x27f => "MSUBAi",
        0x2bc => "ADDA",
        0x2bd => "MADDA",
        0x2be => "MULA",
        0x2fc => "SUBA",
        0x2fd => "MSUBA",
        0x2fe => "OPMULA",
        0x2ff => "NOP",
        0x03c => "ADDAx",
        0x03d => "ADDAy",
        0x03e => "ADDAz",
        0x03f => "ADDAw",
        0x07c => "SUBAx",
        0x07d => "SUBAy",
        0x07e => "SUBAz",
        0x07f => "SUBAw",
        0x0bc => "MADDAx",
        0x0bd => "MADDAy",
        0x0be => "MADDAz",
        0x0bf => "MADDAw",
        0x0fc => "MSUBAx",
        0x0fd => "MSUBAy",
        0x0fe => "MSUBAz",
        0x0ff => "MSUBAw",
        0x1bc => "MULAx",
        0x1bd => "MULAy",
        0x1be => "MULAz",
        0x1bf => "MULAw",
        _ => return None,
    })
}

fn fmt_branch_tgt(t: i32) -> String {
    if t < 0 {
        format!("-0x{:02x}", (-t) as u32)
    } else {
        format!("0x{:03x}", t as u32)
    }
}

pub fn lower(a: i32, lo: u32) -> String {
    let op = lo >> 25;
    let it = (lo >> 16) & 0x1f;
    let is_ = (lo >> 11) & 0x1f;
    let id_ = (lo >> 6) & 0x1f;
    let d = (lo >> 21) & 0xf;
    let imm11 = (lo & 0x7ff) as i32;
    let s11 = if imm11 & 0x400 != 0 {
        imm11 - 0x800
    } else {
        imm11
    };
    let imm15 = (((lo >> 21) & 0xf) << 11) | (lo & 0x7ff);
    let imm24 = lo & 0x00ff_ffff;
    match op {
        0x00 => format!("LQ.{} vf{it}, {s11}(vi{is_})", dest(d)),
        0x01 => format!("SQ.{} vf{is_}, {s11}(vi{it})", dest(d)),
        0x04 => format!("ILW.{} vi{it}, {s11}(vi{is_})", dest(d)),
        0x05 => format!("ISW.{} vi{it}, {s11}(vi{is_})", dest(d)),
        0x08 => format!("IADDIU vi{it}, vi{is_}, {imm15:#x}"),
        0x09 => format!("ISUBIU vi{it}, vi{is_}, {imm15:#x}"),
        0x10 => format!("FCEQ vi1, {imm24:#x}"),
        0x11 => format!("FCSET {imm24:#x}"),
        0x12 => format!("FCAND vi1, {imm24:#x}"),
        0x13 => format!("FCOR vi1, {imm24:#x}"),
        0x14..=0x17 => {
            let name = match op {
                0x14 => "FSEQ",
                0x15 => "FSSET",
                0x16 => "FSAND",
                _ => "FSOR",
            };
            let imm12 = (((lo >> 21) & 1) << 11) | (lo & 0x7ff);
            format!("{name} vi{it}, {imm12:#x}")
        }
        0x18 => format!("FMEQ vi{it}, vi{is_}"),
        0x1a => format!("FMAND vi{it}, vi{is_}"),
        0x1b => format!("FMOR vi{it}, vi{is_}"),
        0x1c => format!("FCGET vi{it}"),
        0x20 | 0x21 => {
            let t = a + 1 + s11;
            let pre = if op == 0x20 {
                "B".to_string()
            } else {
                format!("BAL vi{it},")
            };
            format!("{pre} -> {}", fmt_branch_tgt(t))
        }
        0x24 => format!("JR vi{is_}"),
        0x25 => format!("JALR vi{it}, vi{is_}"),
        0x28 | 0x29 | 0x2c | 0x2d | 0x2e | 0x2f => {
            let name = match op {
                0x28 => "IBEQ",
                0x29 => "IBNE",
                0x2c => "IBLTZ",
                0x2d => "IBGTZ",
                0x2e => "IBLEZ",
                _ => "IBGEZ",
            };
            let t = a + 1 + s11;
            if op == 0x28 || op == 0x29 {
                format!("{name} vi{it}, vi{is_} -> {}", fmt_branch_tgt(t))
            } else {
                format!("{name} vi{is_} -> {}", fmt_branch_tgt(t))
            }
        }
        0x40 => {
            let f6 = lo & 0x3f;
            match f6 {
                0x30 => return format!("IADD vi{id_}, vi{is_}, vi{it}"),
                0x31 => return format!("ISUB vi{id_}, vi{is_}, vi{it}"),
                0x34 => return format!("IAND vi{id_}, vi{is_}, vi{it}"),
                0x35 => return format!("IOR vi{id_}, vi{is_}, vi{it}"),
                0x32 => {
                    let imm5 = if id_ & 0x10 != 0 {
                        id_ as i32 - 32
                    } else {
                        id_ as i32
                    };
                    return format!("IADDI vi{it}, vi{is_}, {imm5}");
                }
                _ => {}
            }
            let f11 = lo & 0x7ff;
            let fsf = ((lo >> 21) & 3) as usize;
            let ftf = ((lo >> 23) & 3) as usize;
            match f11 {
                0x33c | 0x33d => {
                    let n = if f11 == 0x33c { "MOVE" } else { "MR32" };
                    if d != 0 {
                        format!("{n}.{} vf{it}, vf{is_}", dest(d))
                    } else {
                        "NOP(lower)".into()
                    }
                }
                0x37c => format!("LQI.{} vf{it}, (vi{is_}++)", dest(d)),
                0x37d => format!("SQI.{} vf{is_}, (vi{it}++)", dest(d)),
                0x37e => format!("LQD.{} vf{it}, (--vi{is_})", dest(d)),
                0x37f => format!("SQD.{} vf{is_}, (--vi{it})", dest(d)),
                0x3bc => format!("DIV Q, vf{is_}.{}, vf{it}.{}", BC[fsf], BC[ftf]),
                0x3bd => format!("SQRT Q, vf{it}.{}", BC[ftf]),
                0x3be => format!("RSQRT Q, vf{is_}.{}, vf{it}.{}", BC[fsf], BC[ftf]),
                0x3bf => "WAITQ".into(),
                0x3fc => format!("MTIR vi{it}, vf{is_}.{}", BC[fsf]),
                0x3fd => format!("MFIR.{} vf{it}, vi{is_}", dest(d)),
                0x3fe => format!("ILWR.{} vi{it}, (vi{is_})", dest(d)),
                0x3ff => format!("ISWR.{} vi{it}, (vi{is_})", dest(d)),
                0x43c => format!("RNEXT.{} vf{it}, R", dest(d)),
                0x43d => format!("RGET.{} vf{it}, R", dest(d)),
                0x43e => format!("RINIT R, vf{is_}.{}", BC[fsf]),
                0x43f => format!("RXOR R, vf{is_}.{}", BC[fsf]),
                0x67c => format!("MFP.{} vf{it}, P", dest(d)),
                0x6bc => format!("XTOP vi{it}"),
                0x6bd => format!("XITOP vi{it}"),
                0x6fc => format!("XGKICK vi{is_}"),
                0x73c => format!("ESADD P, vf{is_}"),
                0x73d => format!("ERSADD P, vf{is_}"),
                0x73e => format!("ELENG P, vf{is_}"),
                0x73f => format!("ERLENG P, vf{is_}"),
                0x77c => format!("EATANxy P, vf{is_}"),
                0x77d => format!("EATANxz P, vf{is_}"),
                0x77e => format!("ESUM P, vf{is_}"),
                0x7bc => format!("ERCPR P, vf{is_}.{}", BC[fsf]),
                0x7bd => format!("ESQRT P, vf{is_}.{}", BC[fsf]),
                0x7be => format!("ERSQRT P, vf{is_}.{}", BC[fsf]),
                0x7bf => "WAITP".into(),
                0x7fc => format!("ESIN P, vf{is_}.{}", BC[fsf]),
                0x7fd => format!("EATAN P, vf{is_}.{}", BC[fsf]),
                0x7fe => format!("EEXP P, vf{is_}.{}", BC[fsf]),
                _ => format!("LOWER? {lo:08x}"),
            }
        }
        _ => format!("LOWER? {lo:08x}"),
    }
}

pub fn upper(hi: u32) -> String {
    let mut flags = String::new();
    for (f, b) in [('I', 31), ('E', 30), ('M', 29), ('D', 28), ('T', 27)] {
        if (hi >> b) & 1 != 0 {
            flags.push(f);
        }
    }
    let d = (hi >> 21) & 0xf;
    let ft = (hi >> 16) & 0x1f;
    let fs = (hi >> 11) & 0x1f;
    let fd = (hi >> 6) & 0x1f;
    let op6 = hi & 0x3f;
    let pre = if flags.is_empty() {
        String::new()
    } else {
        format!("[{flags}] ")
    };
    if op6 >= 0x3c {
        let f11 = hi & 0x7ff;
        let Some(n) = up11_name(f11) else {
            return format!("{pre}UP11?{f11:#x}.{} ACC, vf{fs}, vf{ft}", dest(d));
        };
        if n == "NOP" {
            return format!("{pre}NOP");
        }
        if matches!(
            n,
            "ITOF0"
                | "ITOF4"
                | "ITOF12"
                | "ITOF15"
                | "FTOI0"
                | "FTOI4"
                | "FTOI12"
                | "FTOI15"
                | "ABS"
        ) {
            return format!("{pre}{n}.{} vf{ft}, vf{fs}", dest(d));
        }
        if n == "CLIP" {
            return format!("{pre}CLIPw.xyz vf{fs}, vf{ft}.w");
        }
        let last = n.chars().last().unwrap();
        let stem = &n[..n.len() - 1];
        if matches!(last, 'x' | 'y' | 'z' | 'w')
            && matches!(stem, "ADDA" | "SUBA" | "MADDA" | "MSUBA" | "MULA")
        {
            return format!("{pre}{n}.{} ACC, vf{fs}, vf{ft}.{last}", dest(d));
        }
        if last == 'q' || last == 'i' {
            return format!(
                "{pre}{n}.{} ACC, vf{fs}, {}",
                dest(d),
                last.to_ascii_uppercase()
            );
        }
        return format!("{pre}{n}.{} ACC, vf{fs}, vf{ft}", dest(d));
    }
    if op6 < 0x1c {
        const UP_BC: &[&str] = &["ADD", "SUB", "MADD", "MSUB", "MAX", "MINI", "MUL"];
        let n = UP_BC[(op6 >> 2) as usize];
        let c = BC[(op6 & 3) as usize];
        return format!("{pre}{n}{c}.{} vf{fd}, vf{fs}, vf{ft}.{c}", dest(d));
    }
    let n_opt = match op6 {
        0x1c => Some("MULq"),
        0x1d => Some("MAXi"),
        0x1e => Some("MULi"),
        0x1f => Some("MINIi"),
        0x20 => Some("ADDq"),
        0x21 => Some("MADDq"),
        0x22 => Some("ADDi"),
        0x23 => Some("MADDi"),
        0x24 => Some("SUBq"),
        0x25 => Some("MSUBq"),
        0x26 => Some("SUBi"),
        0x27 => Some("MSUBi"),
        0x28 => Some("ADD"),
        0x29 => Some("MADD"),
        0x2a => Some("MUL"),
        0x2b => Some("MAX"),
        0x2c => Some("SUB"),
        0x2d => Some("MSUB"),
        0x2e => Some("OPMSUB"),
        0x2f => Some("MINI"),
        _ => None,
    };
    let n = match n_opt {
        Some(s) => s.to_string(),
        None => format!("UP6?{op6:#x}"),
    };
    if n.ends_with('q') || n.ends_with('i') {
        let last = n.chars().last().unwrap().to_ascii_uppercase();
        return format!("{pre}{n}.{} vf{fd}, vf{fs}, {last}", dest(d));
    }
    format!("{pre}{n}.{} vf{fd}, vf{fs}, vf{ft}", dest(d))
}

pub fn dis_line(a: usize, lo: u32, hi: u32) -> String {
    let hi_s = upper(hi);
    let lo_s = if (hi >> 31) & 1 != 0 {
        format!("LOI {lo:#010x} ({})", fmt_py_g(f32::from_bits(lo)))
    } else {
        lower(a as i32, lo)
    };
    format!("{a:#05x}: {lo_s:<40} | {hi_s}")
}

fn read_slots(game: &str) -> Result<Vec<(u32, u32)>> {
    let (rel, off, size) = match game {
        "bf2" => ("extracted/bf2/SWBFRNT2.ELF", 0x4935c0usize, 0x61c0usize),
        "bf1" => ("extracted/bf1/SWBFRONT.ELF", 0x3b23c0usize, 0x4260usize),
        _ => bail!("expected bf1 or bf2, got {game}"),
    };
    let path = main_checkout_root().join(rel);
    let data = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    if off + size > data.len() {
        bail!("ELF too short for .vutext");
    }
    let slice = &data[off..off + size];
    let mut out = Vec::with_capacity(size / 8);
    for chunk in slice.as_chunks::<8>().0 {
        let lo = u32::from_le_bytes(chunk[0..4].try_into().unwrap());
        let hi = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
        out.push((lo, hi));
    }
    Ok(out)
}

fn main_program(slots: &[(u32, u32)]) -> (BTreeMap<usize, (u32, u32)>, usize) {
    let mut prog = BTreeMap::new();
    let mut i = 1usize;
    let mut expect = 0usize;
    while i < slots.len() {
        let (_lo, hi) = slots[i];
        if (hi >> 24) != 0x4a {
            break;
        }
        let raw_num = ((hi >> 16) & 0xff) as usize;
        let num = if raw_num == 0 { 256 } else { raw_num };
        let addr = (hi & 0xffff) as usize;
        if addr != expect {
            break;
        }
        for k in 0..num {
            if i + 1 + k < slots.len() {
                prog.insert(addr + k, slots[i + 1 + k]);
            }
        }
        expect = addr + num;
        i += 1 + num;
    }
    (prog, i)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        return util::usage("vu1dis <bf1|bf2> [lo hi | tags | find PAT]");
    }
    let game = &args[0];
    let slots = read_slots(game)?;
    let (prog, end) = main_program(&slots);
    if args.len() > 1 && args[1] == "tags" {
        for (i, &(lo, hi)) in slots.iter().enumerate() {
            if (hi >> 24) == 0x4a && (lo == 0 || lo == 0x1100_0000) {
                let raw_num = (hi >> 16) & 0xff;
                let num = if raw_num == 0 { 256 } else { raw_num };
                let addr = hi & 0xffff;
                println!("slot {i}: {lo:08x} {hi:08x}  MPG num {num} addr {addr:#x}");
            }
        }
        let max_a = prog.keys().copied().max().unwrap_or(0);
        println!("main program: A 0..{max_a:#x}, ends before slot {end}");
    } else if args.len() > 2 && args[1] == "find" {
        let pat = Regex::new(&args[2])?;
        for (&a, &(lo, hi)) in &prog {
            let s = dis_line(a, lo, hi);
            if pat.is_match(&s) {
                println!("{s}");
            }
        }
    } else {
        let lo_a = if args.len() > 1 {
            usize::from_str_radix(
                args[1].trim_start_matches("0x").trim_start_matches("0X"),
                16,
            )?
        } else {
            0
        };
        let hi_a = if args.len() > 2 {
            usize::from_str_radix(
                args[2].trim_start_matches("0x").trim_start_matches("0X"),
                16,
            )?
        } else {
            prog.keys().copied().max().unwrap_or(0) + 1
        };
        for a in lo_a..hi_a {
            if let Some(&(lo, hi)) = prog.get(&a) {
                println!("{}", dis_line(a, lo, hi));
            }
        }
    }
    Ok(0)
}
