//! Small PS2 R5900 + COP1 + COP2/VU0 disassembler (eedis.py).

use super::elfrd::{main_checkout_root, Elf};
use super::vu1dis;
use crate::util;
use anyhow::Result;

const R: [&str; 32] = [
    "zero", "at", "v0", "v1", "a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3", "t4", "t5", "t6",
    "t7", "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "t8", "t9", "k0", "k1", "gp", "sp", "fp",
    "ra",
];

pub fn word(elf: &Elf, va: u32) -> Result<u32> {
    elf.file_word(va)
}

pub fn dis(w: u32, va: u32) -> String {
    let op = w >> 26;
    let rs = ((w >> 21) & 31) as usize;
    let rt = ((w >> 16) & 31) as usize;
    let rd = ((w >> 11) & 31) as usize;
    let sa = (w >> 6) & 31;
    let fn_ = w & 63;
    let imm = w & 0xffff;
    let simm = if imm & 0x8000 != 0 {
        imm as i32 - 0x10000
    } else {
        imm as i32
    };
    let branch_t = (va as i64 + 4 + (simm as i64) * 4) as u32;

    if let Some(name) = match op {
        0x22 => Some("lwl"),
        0x26 => Some("lwr"),
        0x2a => Some("swl"),
        0x2e => Some("swr"),
        0x1a => Some("ldl"),
        0x1b => Some("ldr"),
        0x2c => Some("sdl"),
        0x2d => Some("sdr"),
        0x27 => Some("lwu"),
        0x37 => Some("ld"),
        0x3f => Some("sd"),
        _ => None,
    } {
        return format!("{name} {}, {simm}({})", R[rt], R[rs]);
    }
    if op == 0x16 || op == 0x17 {
        let name = if op == 0x16 { "blezl" } else { "bgtzl" };
        return format!("{name} {}, {branch_t:#x}", R[rs]);
    }
    if op == 0x11 && rs == 8 {
        const BC1: [&str; 4] = ["bc1f", "bc1t", "bc1fl", "bc1tl"];
        return format!("{} {branch_t:#x}", BC1[rt & 3]);
    }
    if op == 0x11 && (rs == 2 || rs == 6) {
        let name = if rs == 2 { "cfc1" } else { "ctc1" };
        return format!("{name} {}, $fcr{rd}", R[rt]);
    }
    if op == 0x12 && ((w >> 25) & 1) == 0 && rs == 8 {
        const BC2: [&str; 4] = ["f", "t", "fl", "tl"];
        return format!("bc2{} {branch_t:#x}", BC2[rt & 3]);
    }
    if op == 0x12 && ((w >> 25) & 1) != 0 && matches!(w & 0x3f, 0x38 | 0x39) {
        let suf = if (w & 0x3f) == 0x39 { "R" } else { "" };
        let addr = ((w >> 6) & 0x7fff) * 8;
        return format!("VCALLMS{suf} {addr:#x}");
    }
    if op == 0 && matches!(fn_, 0x0c | 0x0d | 0x0f) {
        return match fn_ {
            0x0c => "syscall",
            0x0d => "break",
            _ => "sync",
        }
        .into();
    }
    if op == 0
        && matches!(
            fn_,
            0x14 | 0x16
                | 0x17
                | 0x1a
                | 0x1b
                | 0x19
                | 0x11
                | 0x13
                | 0x2c
                | 0x2e
                | 0x01
                | 0x07
                | 0x3b
                | 0x3f
                | 0x28
                | 0x29
        )
    {
        let n = match fn_ {
            0x14 => "dsllv",
            0x16 => "dsrlv",
            0x17 => "dsrav",
            0x1a => "div",
            0x1b => "divu",
            0x19 => "multu",
            0x11 => "mthi",
            0x13 => "mtlo",
            0x2c => "dadd",
            0x2e => "dsub",
            0x07 => "srav",
            0x3b => "dsra",
            0x3f => "dsra32",
            0x28 => "mfsa",
            0x29 => "mtsa",
            _ => {
                return format!("special?{fn_:#x} {}, {}, {}", R[rd], R[rs], R[rt]);
            }
        };
        return if matches!(fn_, 0x3b | 0x3f) {
            format!("{n} {}, {}, {sa}", R[rd], R[rt])
        } else {
            format!("{n} {}, {}, {}", R[rd], R[rs], R[rt])
        };
    }
    if w == 0 {
        return "nop".into();
    }
    if op == 0 {
        let n_opt = match fn_ {
            0x00 => Some("sll"),
            0x02 => Some("srl"),
            0x03 => Some("sra"),
            0x08 => Some("jr"),
            0x09 => Some("jalr"),
            0x21 => Some("addu"),
            0x23 => Some("subu"),
            0x24 => Some("and"),
            0x25 => Some("or"),
            0x2d => Some("daddu"),
            0x2b => Some("sltu"),
            0x2a => Some("slt"),
            0x0a => Some("movz"),
            0x0b => Some("movn"),
            0x38 => Some("dsll"),
            0x3c => Some("dsll32"),
            0x3e => Some("dsrl32"),
            0x3a => Some("dsrl"),
            0x27 => Some("nor"),
            0x26 => Some("xor"),
            0x18 => Some("mult"),
            0x10 => Some("mfhi"),
            0x12 => Some("mflo"),
            0x04 => Some("sllv"),
            0x06 => Some("srlv"),
            0x2f => Some("dsubu"),
            _ => None,
        };
        let n = match n_opt {
            Some(s) => s.to_string(),
            None => format!("special?{fn_:#x}"),
        };
        if matches!(
            n.as_str(),
            "sll" | "srl" | "sra" | "dsll" | "dsll32" | "dsrl32" | "dsrl"
        ) {
            return format!("{n} {}, {}, {sa}", R[rd], R[rt]);
        }
        if n == "jr" {
            return format!("jr {}", R[rs]);
        }
        if n == "jalr" {
            return format!("jalr {}, {}", R[rd], R[rs]);
        }
        return format!("{n} {}, {}, {}", R[rd], R[rs], R[rt]);
    }
    if op == 2 || op == 3 {
        let t = (va & 0xf000_0000) | ((w & 0x03ff_ffff) << 2);
        return format!("{} {t:#x}", if op == 2 { "j" } else { "jal" });
    }
    if matches!(op, 4 | 5 | 0x14 | 0x15) {
        let n = match op {
            4 => "beq",
            5 => "bne",
            0x14 => "beql",
            _ => "bnel",
        };
        return format!("{n} {}, {}, {branch_t:#x}", R[rs], R[rt]);
    }
    if op == 6 || op == 7 {
        let n = if op == 6 { "blez" } else { "bgtz" };
        return format!("{n} {}, {branch_t:#x}", R[rs]);
    }
    if op == 1 {
        let n = match rt {
            0 => "bltz".to_string(),
            1 => "bgez".to_string(),
            2 => "bltzl".to_string(),
            3 => "bgezl".to_string(),
            _ => format!("regimm?{rt}"),
        };
        return format!("{n} {}, {branch_t:#x}", R[rs]);
    }
    if let Some(n) = match op {
        8 => Some("addi"),
        9 => Some("addiu"),
        0xa => Some("slti"),
        0xb => Some("sltiu"),
        0xc => Some("andi"),
        0xd => Some("ori"),
        0xe => Some("xori"),
        0x19 => Some("daddiu"),
        _ => None,
    } {
        return if matches!(op, 0xc..=0xe) {
            format!("{n} {}, {}, {imm:#x}", R[rt], R[rs])
        } else {
            format!("{n} {}, {}, {simm}", R[rt], R[rs])
        };
    }
    if op == 0xf {
        return format!("lui {}, {imm:#x}", R[rt]);
    }
    if let Some(n) = match op {
        0x20 => Some("lb"),
        0x21 => Some("lh"),
        0x23 => Some("lw"),
        0x24 => Some("lbu"),
        0x25 => Some("lhu"),
        0x28 => Some("sb"),
        0x29 => Some("sh"),
        0x2b => Some("sw"),
        0x1e => Some("lq"),
        0x1f => Some("sq"),
        0x31 => Some("lwc1"),
        0x39 => Some("swc1"),
        0x36 => Some("lqc2"),
        0x3e => Some("sqc2"),
        _ => None,
    } {
        let reg = match n {
            "lwc1" | "swc1" => format!("$f{rt}"),
            "lqc2" | "sqc2" => format!("vf{rt}"),
            _ => R[rt].to_string(),
        };
        return format!("{n} {reg}, {simm}({})", R[rs]);
    }
    if op == 0x11 {
        return match rs {
            0x10 => {
                let (ft, fs_, fd) = (rt, rd, sa);
                let n = match fn_ {
                    0 => "add.s".to_string(),
                    1 => "sub.s".to_string(),
                    2 => "mul.s".to_string(),
                    3 => "div.s".to_string(),
                    6 => "mov.s".to_string(),
                    7 => "neg.s".to_string(),
                    0x24 => "cvt.w.s".to_string(),
                    0x18 => "adda.s".to_string(),
                    0x1a => "mula.s".to_string(),
                    0x1c => "madd.s".to_string(),
                    0x1d => "msub.s".to_string(),
                    0x04 => "sqrt.s".to_string(),
                    0x16 => "rsqrt.s".to_string(),
                    0x28 => "max.s".to_string(),
                    0x29 => "min.s".to_string(),
                    0x32 => "c.eq.s".to_string(),
                    0x34 => "c.lt.s".to_string(),
                    0x36 => "c.le.s".to_string(),
                    _ => format!("cop1s?{fn_:#x}"),
                };
                format!("{n} $f{fd}, $f{fs_}, $f{ft}")
            }
            0x14 => format!("cvt.s.w $f{sa}, $f{rd}"),
            0 => format!("mfc1 {}, $f{rd}", R[rt]),
            4 => format!("mtc1 {}, $f{rd}", R[rt]),
            _ => format!("cop1?{w:08x}"),
        };
    }
    if op == 0x12 {
        if (w >> 25) & 1 != 0 {
            let f11 = w & 0x7ff;
            if (f11 & 0x3c) == 0x3c && vu1dis::up11_name(f11).is_none() {
                return format!("V{}", vu1dis::lower(0, (0x40 << 25) | (w & 0x01ff_ffff)));
            }
            return format!("V{}", vu1dis::upper(w & 0x01ff_ffff));
        }
        let n = match rs {
            1 => "qmfc2".to_string(),
            2 => "cfc2".to_string(),
            5 => "qmtc2".to_string(),
            6 => "ctc2".to_string(),
            _ => format!("cop2?{rs}"),
        };
        return if n.starts_with('q') {
            format!("{n} {}, vf{rd}", R[rt])
        } else {
            format!("{n} {}, vi{rd}", R[rt])
        };
    }
    if op == 0x1c {
        return format!("mmi {w:08x}");
    }
    format!("op{op:#x}? {w:08x}")
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.len() != 3 || matches!(args[0].as_str(), "-h" | "--help") {
        return util::usage("eedis <bf1|bf2> <va_start> <va_end>");
    }
    let rel = match args[0].as_str() {
        "bf1" => "extracted/bf1/SWBFRONT.ELF",
        "bf2" => "extracted/bf2/SWBFRNT2.ELF",
        other => return util::usage(format!("expected bf1 or bf2, got {other}")),
    };
    let a = u32::from_str_radix(
        args[1].trim_start_matches("0x").trim_start_matches("0X"),
        16,
    )?;
    let b = u32::from_str_radix(
        args[2].trim_start_matches("0x").trim_start_matches("0X"),
        16,
    )?;
    let elf = Elf::from_file(&main_checkout_root().join(rel))?;
    let mut va = a;
    while va < b {
        let w = word(&elf, va)?;
        println!("{va:08x}: {w:08x}  {}", dis(w, va));
        va = va.wrapping_add(4);
    }
    Ok(0)
}
