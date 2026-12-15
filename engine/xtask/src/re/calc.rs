//! Deterministic RE arithmetic and struct layout checker (re_calc.py).

use super::elfrd::main_checkout_root;
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const ELF_VA_BASE: i128 = 0x160000;
pub const ELF_FILE_BASE: i128 = 0x1000;

pub const OPS: &[(u32, &str, u32)] = &[
    (0x09, "addiu", 0),
    (0x0d, "ori", 0),
    (0x20, "lb", 1),
    (0x21, "lh", 2),
    (0x23, "lw", 4),
    (0x28, "sb", 1),
    (0x29, "sh", 2),
    (0x2b, "sw", 4),
    (0x37, "ld", 8),
    (0x3f, "sd", 8),
    (0x31, "lwc1", 4),
    (0x39, "swc1", 4),
    (0x1e, "lq", 16),
    (0x1f, "sq", 16),
];

fn op_info(opcode: u32) -> Option<(&'static str, u32)> {
    OPS.iter()
        .find(|&&(code, _, _)| code == opcode)
        .map(|&(_, name, w)| (name, w))
}

fn op_width(name: &str) -> Option<u32> {
    OPS.iter().find(|&&(_, n, _)| n == name).map(|&(_, _, w)| w)
}

fn clobbers(m: u32, reg: u32) -> bool {
    let op = m >> 26;
    let rs = (m >> 21) & 31;
    let rt = (m >> 16) & 31;
    let rd = (m >> 11) & 31;
    if matches!(op, 1..=7 | 0x14..=0x17) {
        return true;
    }
    if op == 0 {
        return matches!(m & 63, 8 | 9) || rd == reg;
    }
    if op == 0x1c {
        return rd == reg;
    }
    if matches!(op, 0x10..=0x13) {
        return rs == 8 || (matches!(rs, 0..=2) && rt == reg);
    }
    let writes_rt = matches!(op, 0x08..=0x0f | 0x18..=0x1b | 0x1e | 0x20..=0x27 | 0x37);
    let no_gpr_write = matches!(
        op,
        0x28..=0x2f | 0x1f | 0x31 | 0x33 | 0x36 | 0x39 | 0x3e | 0x3f
    );
    if writes_rt {
        rt == reg
    } else {
        !no_gpr_write
    }
}

fn parse_number(s: &str) -> Result<i128> {
    if let Some(rest) = s.strip_prefix("f32:") {
        let f: f32 = rest.parse().with_context(|| format!("invalid f32: {s}"))?;
        return Ok(f.to_bits() as i128);
    }
    let s = s.strip_prefix("bits:").unwrap_or(s);
    let (neg, body) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let lower = body.to_ascii_lowercase();
    let mag: i128 = if let Some(hex) = lower.strip_prefix("0x") {
        i128::from_str_radix(hex, 16)
    } else if let Some(bin) = lower.strip_prefix("0b") {
        i128::from_str_radix(bin, 2)
    } else if let Some(oct) = lower.strip_prefix("0o") {
        i128::from_str_radix(oct, 8)
    } else {
        body.parse::<i128>()
    }
    .with_context(|| format!("invalid integer: {s}"))?;
    Ok(if neg { -mag } else { mag })
}

fn signed(n: u64, bits: u32) -> i64 {
    let mask = (1u64 << bits) - 1;
    let v = n & mask;
    if v & (1u64 << (bits - 1)) != 0 {
        (v as i64) - (1i64 << bits)
    } else {
        v as i64
    }
}

fn fmt_py_float(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v.is_sign_positive() { "inf" } else { "-inf" }.into();
    }
    let s = format!("{v}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

fn fmt_py_f32(v: f32) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v.is_sign_positive() { "inf" } else { "-inf" }.into();
    }
    fmt_py_float(v as f64)
}

fn fmt_hex_i128(n: i128) -> String {
    if n < 0 {
        format!("-0x{:x}", -n)
    } else {
        format!("0x{n:x}")
    }
}

pub fn pair(hi: i128, lo: i128, op: Option<&str>, out: &mut String) -> Result<()> {
    if !(0..=65535).contains(&hi) || !(-32768..=65535).contains(&lo) {
        bail!("lui must fit u16; low half must fit s16 or u16");
    }
    let hi_u = hi as u32;
    let low = (lo & 0xffff) as u32;
    let s16 = signed(low as u64, 16);
    let top = hi_u << 16;
    let add = (top as i64 + s16) as u32;
    let ori = top | low;
    out.push_str(&format!(
        "addiu/address: ((0x{hi_u:04x} << 16) + s16(0x{low:04x}) [{s16}]) & 0xffffffff = 0x{add:08x}\n"
    ));
    out.push_str(&format!(
        "ori: (0x{hi_u:04x} << 16) | u16(0x{low:04x}) = 0x{ori:08x}\n"
    ));
    if let Some(op_name) = op {
        let Some(width) = op_width(op_name) else {
            bail!("unsupported low opcode: {op_name}");
        };
        let picked = if op_name == "ori" { ori } else { add };
        out.push_str(&format!(
            "{op_name} picks 0x{picked:08x}; access width {width} bytes\n"
        ));
    } else {
        out.push_str(
            "opcode unspecified: addiu and memory offsets pick signed add; ori picks unsigned OR\n",
        );
    }
    Ok(())
}

fn fileoff(va: i128) -> i128 {
    va - ELF_VA_BASE + ELF_FILE_BASE
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn decode_bytes(
    c: &str,
    path_label: &str,
    data: &[u8],
    va: i128,
    lo_va: Option<i128>,
    out: &mut String,
) -> Result<()> {
    let lo_va = lo_va.unwrap_or(va + 4);
    if !matches!(c, "b1" | "b2")
        || va % 4 != 0
        || lo_va % 4 != 0
        || fileoff(va) < ELF_FILE_BASE
        || lo_va <= va
        || lo_va > va + 32
    {
        bail!("expected b1|b2, a mapped word-aligned lui VA and a low VA 1..8 words after it");
    }
    let off = fileoff(va) as usize;
    let n = ((lo_va - va) / 4 + 1) as usize;
    if off + 4 * n > data.len() {
        bail!("ELF pair truncated/out of range");
    }
    let mut words = Vec::with_capacity(n);
    for k in 0..n {
        let i = off + 4 * k;
        words.push(u32::from_le_bytes(data[i..i + 4].try_into().unwrap()));
    }
    let a = words[0];
    let b = words[n - 1];
    let rt = (a >> 16) & 31;
    let rs = (b >> 21) & 31;
    if (a >> 26) != 15 || ((a >> 21) & 31) != 0 || rt == 0 || rs != rt {
        bail!("expected lui to a nonzero register and low instruction using that base");
    }
    let Some((op_name, _)) = op_info(b >> 26) else {
        bail!("unsupported low instruction");
    };
    for (idx, &m) in words[1..n - 1].iter().enumerate() {
        let i = idx + 1;
        if clobbers(m, rt) {
            let mva = va + 4 * i as i128;
            bail!("0x{mva:x}: 0x{m:08x} may branch or redefine r{rt}; pair not proven");
        }
    }
    out.push_str(&format!(
        "{path_label}: off = 0x{va:x} - 0x{ELF_VA_BASE:x} + 0x{ELF_FILE_BASE:x} = 0x{:x}\n",
        fileoff(va)
    ));
    out.push_str(&format!(
        "0x{va:x}: 0x{a:08x} lui r{rt}; 0x{lo_va:x}: 0x{b:08x} {op_name} r{}, base r{rs}\n",
        (b >> 16) & 31
    ));
    for (idx, &m) in words[1..n - 1].iter().enumerate() {
        let i = idx + 1;
        let mva = va + 4 * i as i128;
        out.push_str(&format!(
            "  between: 0x{mva:x}: 0x{m:08x} (no branch, does not write r{rt})\n"
        ));
    }
    pair(
        (a & 0xffff) as i128,
        (b & 0xffff) as i128,
        Some(op_name),
        out,
    )
}

fn decode_file(c: &str, va: i128, lo_va: Option<i128>, out: &mut String) -> Result<()> {
    let lo_va_val = lo_va.unwrap_or(va + 4);
    if !matches!(c, "b1" | "b2")
        || va % 4 != 0
        || lo_va_val % 4 != 0
        || fileoff(va) < ELF_FILE_BASE
        || lo_va_val <= va
        || lo_va_val > va + 32
    {
        bail!("expected b1|b2, a mapped word-aligned lui VA and a low VA 1..8 words after it");
    }
    let rel = if c == "b1" {
        "extracted/bf1/SWBFRONT.ELF"
    } else {
        "extracted/bf2/SWBFRNT2.ELF"
    };
    let path = main_checkout_root().join(rel);
    let off = fileoff(va) as u64;
    let n = ((lo_va_val - va) / 4 + 1) as usize;
    let mut f = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
    f.seek(SeekFrom::Start(off))?;
    let mut slice = vec![0u8; 4 * n];
    if f.read_exact(&mut slice).is_err() {
        bail!("ELF pair truncated/out of range");
    }
    // Reuse decode_bytes with a minimal prefix of length off? Even better, pass sliced directly.
    let mut words = Vec::with_capacity(n);
    for chunk in slice.as_chunks::<4>().0 {
        words.push(u32::from_le_bytes(*chunk));
    }
    let a = words[0];
    let b = words[n - 1];
    let rt = (a >> 16) & 31;
    let rs = (b >> 21) & 31;
    if (a >> 26) != 15 || ((a >> 21) & 31) != 0 || rt == 0 || rs != rt {
        bail!("expected lui to a nonzero register and low instruction using that base");
    }
    let Some((op_name, _)) = op_info(b >> 26) else {
        bail!("unsupported low instruction");
    };
    for (idx, &m) in words[1..n - 1].iter().enumerate() {
        let i = idx + 1;
        if clobbers(m, rt) {
            let mva = va + 4 * i as i128;
            bail!("0x{mva:x}: 0x{m:08x} may branch or redefine r{rt}; pair not proven");
        }
    }
    out.push_str(&format!(
        "{}: off = 0x{va:x} - 0x{ELF_VA_BASE:x} + 0x{ELF_FILE_BASE:x} = 0x{:x}\n",
        path.display(),
        fileoff(va)
    ));
    out.push_str(&format!(
        "0x{va:x}: 0x{a:08x} lui r{rt}; 0x{lo_va_val:x}: 0x{b:08x} {op_name} r{}, base r{rs}\n",
        (b >> 16) & 31
    ));
    for (idx, &m) in words[1..n - 1].iter().enumerate() {
        let i = idx + 1;
        let mva = va + 4 * i as i128;
        out.push_str(&format!(
            "  between: 0x{mva:x}: 0x{m:08x} (no branch, does not write r{rt})\n"
        ));
    }
    pair(
        (a & 0xffff) as i128,
        (b & 0xffff) as i128,
        Some(op_name),
        out,
    )
}

fn layout(args: &[String], out: &mut String) -> Result<()> {
    let size = if args[0] == "-" {
        None
    } else {
        Some(parse_number(&args[0])?)
    };
    let typ_re =
        Regex::new(r"^(ptr|[us](?:8|16|32|64)|f(?:32|64))(?:\[([1-9][0-9]*)\])?$").unwrap();
    let mut fields: Vec<(i128, i128, i128, String)> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for arg in &args[1..] {
        let parts: Vec<&str> = arg.split(':').collect();
        if parts.len() != 3 {
            bail!("invalid field spec: {arg}");
        }
        let (name, off_s, typ) = (parts[0], parts[1], parts[2]);
        let Some(m) = typ_re.captures(typ) else {
            bail!("invalid type or duplicate/empty field name: {arg}");
        };
        if name.is_empty() || !names.insert(name.to_string()) {
            bail!("invalid type or duplicate/empty field name: {arg}");
        }
        let width: i128 = if &m[1] == "ptr" {
            4
        } else {
            m[1][1..].parse::<i128>()? / 8
        };
        let count: i128 = m
            .get(2)
            .map(|g| g.as_str().parse())
            .transpose()?
            .unwrap_or(1);
        let start = parse_number(off_s)?;
        if start < 0 {
            bail!("negative field offset");
        }
        fields.push((start, start + width * count, width, name.to_string()));
    }
    fields.sort();
    let mut end = 0i128;
    let mut align = 1i128;
    let mut errors = Vec::new();
    for (start, stop, width, name) in fields {
        if start < end {
            errors.push(format!(
                "overlap at {name}: 0x{start:x} < previous end 0x{end:x}"
            ));
        }
        if start > end {
            out.push_str(&format!(
                "gap: [0x{end:x}, 0x{start:x}), {} bytes\n",
                start - end
            ));
        }
        if start % width != 0 {
            errors.push(format!("alignment: {name} offset {start} % {width} != 0"));
        }
        out.push_str(&format!(
            "{name}: 0x{start:x} + {} bytes = 0x{stop:x} (exclusive end)\n",
            stop - start
        ));
        end = end.max(stop);
        align = align.max(width);
    }
    let implied = (end + align - 1) / align * align;
    out.push_str(&format!(
        "implied size = align_up({end}, {align}) = {implied} (0x{implied:x})\n"
    ));
    if let Some(sz) = size {
        if sz < implied || sz % align != 0 {
            errors.push(format!(
                "declared size {sz} must be >= {implied} and aligned to {align}"
            ));
        }
        if sz > end {
            out.push_str(&format!(
                "trailing gap: {sz} - {end} = {} bytes\n",
                sz - end
            ));
        }
    }
    if !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    Ok(())
}

pub fn eval(args: &[String]) -> Result<String> {
    let mut out = String::new();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        out.push_str(
            "Deterministic RE arithmetic: int | off | ptrchain | hilo | va2off | off2va | struct\n",
        );
        return Ok(out);
    }
    let cmd = args[0].as_str();
    let a = &args[1..];
    match cmd {
        "int" if !a.is_empty() => {
            let mut words = Vec::with_capacity(a.len());
            for raw in a {
                let u = (parse_number(raw)? as u128 & 0xffff_ffff) as u32;
                words.push(u);
                let s32 = signed(u as u64, 32);
                let f32_v = f32::from_bits(u);
                out.push_str(&format!(
                    "{raw} & 0xffffffff = 0x{u:08x}; u32={u}; s32={s32}; f32=bits_to_f32(0x{u:08x})={}\n",
                    fmt_py_f32(f32_v)
                ));
                out.push_str(&format!(
                    "  low u16={} s16={}; high u16={} s16={} (n & 0xffff; n >> 16)\n",
                    u & 0xffff,
                    signed((u & 0xffff) as u64, 16),
                    u >> 16,
                    signed((u >> 16) as u64, 16)
                ));
            }
            if words.len() == 2 {
                let bits = ((words[1] as u64) << 32) | (words[0] as u64);
                let f64_v = f64::from_bits(bits);
                out.push_str(&format!(
                    "f64 = bits_to_f64((0x{:08x} << 32) | 0x{:08x}) = {} (low word first)\n",
                    words[1],
                    words[0],
                    fmt_py_float(f64_v)
                ));
            }
        }
        "off" | "ptrchain" if !a.is_empty() => {
            let nums: Vec<i128> = a.iter().map(|x| parse_number(x)).collect::<Result<_>>()?;
            let mut expr = fmt_hex_i128(nums[0]);
            for &n in &nums[1..] {
                if cmd == "ptrchain" {
                    expr = format!("load32({expr})");
                }
                let sign = if n >= 0 { "+" } else { "-" };
                expr.push_str(&format!(" {sign} 0x{:x}", n.abs()));
            }
            if cmd == "off" {
                let sum: i128 = nums.iter().sum();
                out.push_str(&format!("{expr} = {} ({sum})\n", fmt_hex_i128(sum)));
            } else {
                out.push_str(&format!("{expr} (expression only; no memory read)\n"));
            }
        }
        "hilo" => {
            if matches!(a.len(), 3 | 4) && a[0] == "--elf" {
                let va = parse_number(&a[2])?;
                let lo_va = if a.len() == 4 {
                    Some(parse_number(&a[3])?)
                } else {
                    None
                };
                decode_file(&a[1], va, lo_va, &mut out)?;
            } else if a.len() == 2 || (a.len() == 4 && a[2] == "--op") {
                let op = if a.len() == 4 {
                    Some(a[3].as_str())
                } else {
                    None
                };
                pair(parse_number(&a[0])?, parse_number(&a[1])?, op, &mut out)?;
            } else {
                bail!("hilo HI LO [--op OPCODE] or hilo --elf b1|b2 VA [LO_VA]");
            }
        }
        "va2off" | "off2va" if matches!(a.len(), 2 | 3) && matches!(a[0].as_str(), "b1" | "b2") => {
            if a.len() == 3 && a[2] != "--reverse" {
                bail!("expected --reverse");
            }
            let n = parse_number(&a[1])?;
            let reverse = cmd == "off2va" || a.len() == 3;
            let (x, y) = if reverse {
                (ELF_FILE_BASE, ELF_VA_BASE)
            } else {
                (ELF_VA_BASE, ELF_FILE_BASE)
            };
            if n < x {
                bail!("address/offset below mapped segment");
            }
            out.push_str(&format!(
                "{} {cmd}: 0x{n:x} - 0x{x:x} + 0x{y:x} = 0x{:x}\n",
                a[0],
                n - x + y
            ));
        }
        "struct" if !a.is_empty() => layout(a, &mut out)?,
        _ => bail!("invalid command/arguments; use --help"),
    }
    Ok(out)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    match eval(&args) {
        Ok(out) => {
            print!("{out}");
            Ok(0)
        }
        Err(exc) => {
            eprintln!("re_calc: {exc}");
            Ok(2)
        }
    }
}

#[allow(dead_code)]
pub fn elf_exists(c: &str) -> bool {
    let rel = match c {
        "b1" => "extracted/bf1/SWBFRONT.ELF",
        "b2" => "extracted/bf2/SWBFRNT2.ELF",
        _ => return false,
    };
    Path::new(&main_checkout_root().join(rel)).exists()
}
