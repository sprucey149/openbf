//! PS2 ELF PT_LOAD reader (elfrd.py) and ELF call/data reference scanner (refs.py).

use crate::util;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub fn main_checkout_root() -> PathBuf {
    let root = util::repo_root();
    if root.join("extracted/bf1/SWBFRONT.ELF").exists()
        || root.join("analysis/SWBFRONT.ELF-decomp.c").exists()
    {
        return root;
    }
    if let Ok(common) = util::git(
        &root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    ) {
        let trimmed = common.trim();
        if !trimmed.is_empty() {
            if let Some(p) = Path::new(trimmed).parent() {
                return p.to_path_buf();
            }
        }
    }
    root
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub va: u32,
    pub off: usize,
    pub fsz: usize,
    pub msz: usize,
}

#[derive(Clone, Debug)]
pub struct Elf {
    pub data: Vec<u8>,
    pub segs: Vec<Segment>,
}

impl Elf {
    pub fn from_file(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Self> {
        if data.len() < 0x34 || &data[..4] != b"\x7fELF" {
            bail!("not an ELF file");
        }
        let phoff = u32::from_le_bytes(data[0x1c..0x20].try_into().unwrap()) as usize;
        let phentsize = u16::from_le_bytes(data[0x2a..0x2c].try_into().unwrap()) as usize;
        let phnum = u16::from_le_bytes(data[0x2c..0x2e].try_into().unwrap()) as usize;
        let mut segs = Vec::new();
        for i in 0..phnum {
            let base = phoff + i * phentsize;
            if base + 32 > data.len() {
                bail!("truncated ELF program headers");
            }
            let r = |o: usize| u32::from_le_bytes(data[base + o..base + o + 4].try_into().unwrap());
            let typ = r(0);
            if typ == 1 {
                segs.push(Segment {
                    off: r(4) as usize,
                    va: r(8),
                    fsz: r(16) as usize,
                    msz: r(20) as usize,
                });
            }
        }
        Ok(Self { data, segs })
    }

    pub fn rd(&self, va: u32, n: usize) -> Option<Vec<u8>> {
        for s in &self.segs {
            let sva = s.va as u64;
            let v = va as u64;
            if v >= sva && v < sva + s.msz as u64 {
                let o = (v - sva) as usize;
                if o + n <= s.fsz && s.off + o + n <= self.data.len() {
                    return Some(self.data[s.off + o..s.off + o + n].to_vec());
                }
                return Some(vec![0u8; n]);
            }
        }
        None
    }

    pub fn u32(&self, va: u32) -> Result<u32> {
        let b = self
            .rd(va, 4)
            .with_context(|| format!("VA {va:#x} unmapped"))?;
        Ok(u32::from_le_bytes(b.try_into().unwrap()))
    }

    #[allow(dead_code)]
    pub fn f32(&self, va: u32) -> Result<f32> {
        Ok(f32::from_bits(self.u32(va)?))
    }

    /// Instruction word backed by real file bytes (refuses BSS and unmapped addresses).
    pub fn file_word(&self, va: u32) -> Result<u32> {
        let v = va as u64;
        if self
            .segs
            .iter()
            .any(|s| v >= s.va as u64 && v + 4 <= s.va as u64 + s.fsz as u64)
        {
            return self.u32(va);
        }
        bail!("{va:#x} has no file bytes in this ELF");
    }
}

pub fn fmt_py_g(v: f32) -> String {
    let f = v as f64;
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f.is_sign_positive() { "inf" } else { "-inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let af = f.abs();
    let exp = af.log10().floor() as i32;
    if (-4..6).contains(&exp) {
        let dec = (5 - exp).max(0) as usize;
        let s = format!("{f:.*}", dec);
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    } else {
        let s = format!("{f:.5e}");
        let (mant, ex) = s.split_once('e').unwrap();
        let mant = mant.trim_end_matches('0').trim_end_matches('.');
        let ex_i: i32 = ex.parse().unwrap();
        format!("{mant}e{ex_i:+03}")
    }
}

pub fn run_elfrd(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 || matches!(args[0].as_str(), "-h" | "--help") {
        return util::usage("elfrd <elf> <va_hex> [n=16]");
    }
    let elf = Elf::from_file(Path::new(&args[0]))?;
    let va = u32::from_str_radix(
        args[1].trim_start_matches("0x").trim_start_matches("0X"),
        16,
    )?;
    let n: usize = if args.len() > 2 { args[2].parse()? } else { 16 };
    for i in 0..n {
        let a = va.wrapping_add((4 * i) as u32);
        let v = elf.u32(a)?;
        println!("{a:08x}: {v:08x}  {}", fmt_py_g(f32::from_bits(v)));
    }
    Ok(0)
}

pub fn format_refs(game: &str, elf_bytes: &[u8], vas: &[u32]) -> String {
    let n = elf_bytes.len() / 4;
    let mut ws = Vec::with_capacity(n);
    for chunk in elf_bytes[..n * 4].as_chunks::<4>().0 {
        ws.push(u32::from_le_bytes(*chunk));
    }
    let mut out = String::new();
    for &va in vas {
        let jal = 0x0c00_0000u32 | (va >> 2);
        let j = 0x0800_0000u32 | (va >> 2);
        let mut jals = Vec::new();
        let mut js = Vec::new();
        let mut datas = Vec::new();
        for (i, &w) in ws.iter().enumerate() {
            let addr = (i as i64) * 4 - 0x1000 + 0x160000;
            if w == jal {
                jals.push(fmt_py_hex_i64(addr));
            } else if w == j {
                js.push(fmt_py_hex_i64(addr));
            } else if w == va {
                datas.push(fmt_py_hex_i64(addr));
            }
        }
        let fmt_list = |xs: &[String]| {
            let items: Vec<String> = xs.iter().map(|s| format!("'{s}'")).collect();
            format!("[{}]", items.join(", "))
        };
        out.push_str(&format!(
            "{game} {va:#x}: jal {} | j {} | data {}\n",
            fmt_list(&jals),
            fmt_list(&js),
            fmt_list(&datas)
        ));
    }
    Ok::<_, anyhow::Error>(()).ok();
    out
}

fn fmt_py_hex_i64(x: i64) -> String {
    if x < 0 {
        format!("-{:#x}", -x)
    } else {
        format!("{x:#x}")
    }
}

pub fn run_refs(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 || matches!(args[0].as_str(), "-h" | "--help") {
        return util::usage("refs <b1|b2> <va_hex>...");
    }
    let game = &args[0];
    let rel = match game.as_str() {
        "b1" => "extracted/bf1/SWBFRONT.ELF",
        "b2" => "extracted/bf2/SWBFRNT2.ELF",
        _ => return util::usage(format!("expected b1 or b2, got {game}")),
    };
    let path = main_checkout_root().join(rel);
    let data = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut vas = Vec::new();
    for a in &args[1..] {
        let s = a.trim_start_matches("0x").trim_start_matches("0X");
        vas.push(u32::from_str_radix(s, 16)?);
    }
    print!("{}", format_refs(game, &data, &vas));
    Ok(0)
}
