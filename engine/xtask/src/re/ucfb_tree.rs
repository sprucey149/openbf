//! Walk a SWBF (PS2/PC) ucfb LVL container and print its chunk tree
//! (port of scripts/ucfb_tree.py).

use anyhow::Result;
use std::collections::HashMap;
use std::fs;
use std::io::Write;

const BUILTIN_NAMES: &[&str] = &[
    "ucfb",
    "lvl_",
    "scr_",
    "mcfg",
    "name",
    "info",
    "body",
    "tex_",
    "pal_",
    "modl",
    "skel",
    "segm",
    "tern",
    "wrld",
    "locl",
    "plan",
    "coll",
    "prim",
    "entc",
    "ordc",
    "wpnc",
    "expc",
    "comb",
    "font_",
    "font",
    "texture",
    "model",
    "animation",
    "sound",
    "streams",
    "stream",
    "config",
    "class",
    "script",
    "level",
    "shadow",
    "light",
    "fx",
    "common",
    "core",
    "mission",
    "load",
    "shell",
    "world",
    "terrain",
    "sky",
    "path",
    "hint",
    "region",
    "barrier",
    "boundary",
];

const FNV_OFFSET: u32 = 2_166_136_261;
const FNV_PRIME: u32 = 16_777_619;

fn fnv1a(name: &str) -> u32 {
    let mut h = FNV_OFFSET;
    for b in name.to_ascii_lowercase().bytes() {
        if b < 128 {
            h ^= u32::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
    }
    h
}

fn ascii_tag(raw: &[u8]) -> bool {
    raw.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b' ' | b'.' | b'-'))
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

fn pad4(size: usize) -> usize {
    (4 - (size % 4)) % 4
}

fn parses_as_chunk_seq(buf: &[u8], off: usize, end: usize, depth: usize) -> bool {
    let mut pos = off;
    let mut children: Vec<usize> = Vec::new();
    while pos < end {
        if end - pos < 8 {
            return false;
        }
        let size = read_u32_le(buf, pos + 4) as usize;
        let Some(body_end) = pos.checked_add(8).and_then(|v| v.checked_add(size)) else {
            return false;
        };
        if body_end > end {
            return false;
        }
        if !ascii_tag(&buf[pos..pos + 4]) && size < 4 {
            return false;
        }
        children.push(pos);
        pos = body_end + pad4(size);
        if children.len() > 1_000_000 {
            return false;
        }
    }
    if children.is_empty() {
        return false;
    }
    if children.len() == 1 && depth < 8 {
        let cpos = children[0];
        let csize = read_u32_le(buf, cpos + 4) as usize;
        if !ascii_tag(&buf[cpos..cpos + 4])
            && (csize < 8 || !parses_as_chunk_seq(buf, cpos + 8, cpos + 8 + csize, depth + 1))
        {
            return false;
        }
    }
    true
}

fn peek_str(buf: &[u8], off: usize, size: usize, n: usize) -> String {
    let data = &buf[off..off + size.min(n)];
    let hexs: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
    let txt: String = data
        .iter()
        .map(|&b| {
            if (32..127).contains(&b) {
                b as char
            } else {
                '.'
            }
        })
        .collect();
    format!("{}  |{txt}|", hexs.join(" "))
}

struct WalkCtx {
    max_depth: usize,
    hashnames: HashMap<u32, String>,
    peek: usize,
    no_tree: bool,
    tag_filter: Option<String>,
    min_size: usize,
    max_lines: usize,
    lines: usize,
    truncated: bool,
    census_order: Vec<String>,
    census: HashMap<String, (usize, u64)>,
}

fn walk<W: Write>(
    buf: &[u8],
    off: usize,
    end: usize,
    depth: usize,
    path: &str,
    ctx: &mut WalkCtx,
    out: &mut W,
) -> Result<()> {
    let mut pos = off;
    while pos < end {
        if end - pos < 8 {
            break;
        }
        let raw = &buf[pos..pos + 4];
        let size = read_u32_le(buf, pos + 4) as usize;
        let body_off = pos + 8;
        let Some(body_end) = body_off.checked_add(size) else {
            break;
        };
        if body_end > end {
            break;
        }
        let tag_s = if ascii_tag(raw) {
            std::str::from_utf8(raw).unwrap().to_string()
        } else {
            let h = read_u32_le(buf, pos);
            ctx.hashnames
                .get(&h)
                .cloned()
                .unwrap_or_else(|| format!("0x{h:08X}"))
        };
        let child_path = format!("{path}/{}", tag_s.trim());
        let recurse =
            depth < ctx.max_depth && size >= 8 && parses_as_chunk_seq(buf, body_off, body_end, 0);
        let leaf = !recurse;

        let entry = ctx.census.entry(tag_s.clone()).or_insert_with(|| {
            ctx.census_order.push(tag_s.clone());
            (0, 0)
        });
        entry.0 += 1;
        entry.1 += size as u64;

        let mut emit = !ctx.no_tree && size >= ctx.min_size;
        if emit {
            if let Some(ref filter) = ctx.tag_filter {
                if !child_path.split('/').any(|part| part == filter) {
                    emit = false;
                }
            }
        }
        if emit {
            if ctx.max_lines > 0 && ctx.lines >= ctx.max_lines {
                ctx.truncated = true;
            } else {
                let indent = "  ".repeat(depth);
                let mark = if leaf { "" } else { "+" };
                let mut line = format!("{indent}{tag_s}{mark}  size={size}  @0x{pos:X}");
                if ctx.peek > 0 && leaf && size > 0 {
                    line.push('\n');
                    line.push_str(&indent);
                    line.push_str("    ");
                    line.push_str(&peek_str(buf, body_off, size, ctx.peek));
                }
                writeln!(out, "{line}")?;
                ctx.lines += 1;
            }
        }
        if recurse {
            walk(buf, body_off, body_end, depth + 1, &child_path, ctx, out)?;
        }
        pos = body_end + pad4(size);
    }
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut file: Option<String> = None;
    let mut peek = 0usize;
    let mut max_depth = 32usize;
    let mut census = false;
    let mut no_tree = false;
    let mut tag_filter: Option<String> = None;
    let mut min_size = 0usize;
    let mut max_lines = 0usize;
    let mut dictfile: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: cargo xtask re ucfb-tree FILE [--peek N] [--max-depth D] [--census] [--no-tree] [--tag TAG] [--min-size N] [--max-lines N] [--dict FILE]"
                );
                return Ok(0);
            }
            "--peek" => {
                i += 1;
                peek = args[i].parse()?;
            }
            "--max-depth" => {
                i += 1;
                max_depth = args[i].parse()?;
            }
            "--census" => census = true,
            "--no-tree" => no_tree = true,
            "--tag" => {
                i += 1;
                tag_filter = Some(args[i].clone());
            }
            "--min-size" => {
                i += 1;
                min_size = args[i].parse()?;
            }
            "--max-lines" => {
                i += 1;
                max_lines = args[i].parse()?;
            }
            "--dict" => {
                i += 1;
                dictfile = Some(args[i].clone());
            }
            other if !other.starts_with('-') && file.is_none() => {
                file = Some(other.to_string());
            }
            other => {
                eprintln!("ucfb-tree: unknown argument: {other}");
                return Ok(2);
            }
        }
        i += 1;
    }
    let Some(file) = file else {
        eprintln!("ucfb-tree: missing FILE argument");
        return Ok(2);
    };

    let mut names: Vec<String> = BUILTIN_NAMES.iter().map(|s| s.to_string()).collect();
    if let Some(df) = dictfile {
        let raw = fs::read(&df)?;
        let text = String::from_utf8_lossy(&raw);
        for ln in text.lines() {
            let trimmed = ln.trim();
            if !trimmed.is_empty() {
                names.push(trimmed.to_string());
            }
        }
    }
    let mut hashnames = HashMap::new();
    for n in &names {
        hashnames.insert(fnv1a(n), format!("#{n}#"));
    }

    let buf = fs::read(&file)?;
    if buf.len() < 4 || &buf[..4] != b"ucfb" {
        let got = &buf[..buf.len().min(4)];
        eprintln!("warning: no ucfb magic (got {:?}); walking anyway", got);
    }

    let mut ctx = WalkCtx {
        max_depth,
        hashnames,
        peek,
        no_tree,
        tag_filter,
        min_size,
        max_lines,
        lines: 0,
        truncated: false,
        census_order: Vec::new(),
        census: HashMap::new(),
    };
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    walk(&buf, 0, buf.len(), 0, "", &mut ctx, &mut out)?;
    if ctx.truncated {
        writeln!(out, "... (tree truncated at {} lines)", ctx.max_lines)?;
    }
    if census {
        writeln!(out, "\n# census (tag, count, total payload bytes)")?;
        let mut rows: Vec<(String, usize, u64)> = ctx
            .census_order
            .iter()
            .map(|t| {
                let (cnt, bytes) = ctx.census[t];
                (t.clone(), cnt, bytes)
            })
            .collect();
        rows.sort_by_key(|a| std::cmp::Reverse(a.2));
        for (tag, cnt, bytes) in rows {
            let repr = format!("'{tag}'");
            writeln!(out, "{repr:14} {cnt:7} {bytes:12}")?;
        }
    }
    out.flush()?;
    Ok(0)
}
