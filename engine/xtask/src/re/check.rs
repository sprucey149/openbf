//! PS2 RE corpus and ELF self-checks (port of scripts/re_check.py).

use crate::re::annotate::{read_annotated, strip_markers};
use crate::re::elfrd::main_checkout_root;
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const VERSION: u32 = 2;
pub const MAX_SRC_FILES: usize = 200_000;
pub const ELF_VA_BASE: u32 = 0x160000;
pub const ELF_FILE_BASE: u32 = 0x1000;
pub const BUILD_WINDOW: usize = 12;

#[derive(Clone)]
pub struct CheckCtx {
    pub root: PathBuf,
    pub loop_dir: PathBuf,
    pub corp: HashMap<String, String>,
    pub elf: HashMap<String, String>,
    pub max_src_files: usize,
}

impl CheckCtx {
    pub fn default_ctx() -> Self {
        let root = main_checkout_root();
        let loop_dir = std::env::var("OPENBF_LOOP_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("engine/artifacts/loop"));
        let mut corp = HashMap::new();
        corp.insert(
            "b1".to_string(),
            "analysis/SWBFRONT.ELF-decomp.c".to_string(),
        );
        corp.insert(
            "b2".to_string(),
            "analysis/SWBFRNT2.ELF-decomp.c".to_string(),
        );
        let mut elf = HashMap::new();
        elf.insert("b1".to_string(), "extracted/bf1/SWBFRONT.ELF".to_string());
        elf.insert("b2".to_string(), "extracted/bf2/SWBFRNT2.ELF".to_string());
        Self {
            root,
            loop_dir,
            corp,
            elf,
            max_src_files: MAX_SRC_FILES,
        }
    }
}

pub struct CorpusCache {
    lines: HashMap<String, Vec<String>>,
    headers: HashMap<String, Vec<(usize, String, String)>>,
    hdr_re: Regex,
}

impl Default for CorpusCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CorpusCache {
    pub fn new() -> Self {
        Self {
            lines: HashMap::new(),
            headers: HashMap::new(),
            hdr_re: Regex::new(r"^/\* ==== ([0-9a-f]{8}) (\S+) ==== \*/").unwrap(),
        }
    }

    pub fn lines(&mut self, ctx: &CheckCtx, c: &str) -> Result<&[String]> {
        if !self.lines.contains_key(c) {
            let rel = ctx
                .corp
                .get(c)
                .ok_or_else(|| anyhow::anyhow!("unknown corpus {c}"))?;
            let raw = fs::read(ctx.root.join(rel))?;
            let text = String::from_utf8_lossy(&raw);
            let vec: Vec<String> = text.split('\n').map(|s| s.to_string()).collect();
            self.lines.insert(c.to_string(), vec);
        }
        Ok(&self.lines[c])
    }

    pub fn header_index(&mut self, ctx: &CheckCtx, c: &str) -> Result<&[(usize, String, String)]> {
        if !self.headers.contains_key(c) {
            let _ = self.lines(ctx, c)?;
            let mut h = Vec::new();
            for (i, l) in self.lines[c].iter().enumerate() {
                if let Some(cap) = self.hdr_re.captures(l) {
                    h.push((i + 1, cap[2].to_string(), cap[1].to_string()));
                }
            }
            self.headers.insert(c.to_string(), h);
        }
        Ok(&self.headers[c])
    }

    pub fn enclosing(
        &mut self,
        ctx: &CheckCtx,
        c: &str,
        n: usize,
    ) -> Result<(usize, String, String)> {
        let h = self.header_index(ctx, c)?;
        let idx = h.partition_point(|x| x.0 <= n);
        if idx > 0 {
            Ok(h[idx - 1].clone())
        } else {
            Ok((0, "?".to_string(), "?".to_string()))
        }
    }
}

pub fn hash_value(t: &str) -> Option<u32> {
    let rest = t.strip_prefix("0x")?;
    if rest.is_empty() || rest.len() > 8 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(rest, 16).ok()
}

pub fn text_forms(t: &str) -> Vec<String> {
    let Some(u) = hash_value(t) else {
        return vec![t.to_string()];
    };
    let mut forms = vec![t.to_string(), format!("0x{u:x}"), u.to_string()];
    if u >= 0x8000_0000 {
        forms.push(format!("0xffffffff{u:08x}"));
        forms.push(format!("-0x{:x}", 0x1_0000_0000_u64 - u64::from(u)));
        forms.push((i64::from(u) - 0x1_0000_0000_i64).to_string());
    }
    let mut seen = HashSet::new();
    forms.retain(|s| seen.insert(s.clone()));
    forms
}

fn needles_for(t: &str) -> Vec<Vec<u8>> {
    let mut nb = vec![t
        .chars()
        .map(|c| if (c as u32) < 256 { c as u8 } else { b'?' })
        .collect::<Vec<u8>>()];
    if let Some(u) = hash_value(t) {
        nb.push(u.to_le_bytes().to_vec());
    }
    nb
}

fn writes_reg(word: u32) -> Option<u32> {
    let op = word >> 26;
    if op == 0 || op == 0x1c {
        return Some((word >> 11) & 31);
    }
    if op == 3 {
        return Some(31);
    }
    if (op == 0x11 || op == 0x12) && matches!((word >> 21) & 31, 0..=2) {
        return Some((word >> 16) & 31);
    }
    if (8..=15).contains(&op)
        || matches!(op, 0x18 | 0x19 | 0x1a | 0x1b | 0x1e | 0x37)
        || (0x20..=0x27).contains(&op)
    {
        return Some((word >> 16) & 31);
    }
    None
}

fn branch_target(word: u32, va: u32) -> Option<u32> {
    let op = word >> 26;
    if op == 2 || op == 3 {
        return Some(((va.wrapping_add(4)) & 0xf000_0000) | ((word & 0x03ff_ffff) << 2));
    }
    if matches!(op, 4..=7 | 20..=23) || (op == 1 && matches!((word >> 16) & 31, 0..=3 | 16..=19)) {
        let imm = (word & 0xffff) as i16 as i32;
        return Some(va.wrapping_add(4).wrapping_add((imm << 2) as u32));
    }
    None
}

fn ends_path(word: u32) -> bool {
    let op = word >> 26;
    op == 2 || (op == 0 && (word & 0x3f) == 8) || (op == 4 && ((word >> 16) & 0x3ff) == 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBuild {
    pub value: String,
    pub offset: usize,
    pub va: u32,
    pub form: &'static str,
    pub consumer_va: u32,
    pub via: &'static str,
}

fn u32_le(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

fn u16_le(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(data[off..off + 2].try_into().unwrap())
}

pub fn code_builds(data: &[u8], wanted: &HashSet<u32>) -> Result<Vec<CodeBuild>> {
    if data.len() < 52 || &data[..7] != b"\x7fELF\x01\x01\x01" {
        bail!("code scan requires ELF32 little-endian version 1");
    }
    if u16_le(data, 18) != 8 {
        bail!("code scan requires MIPS ELF");
    }
    let phoff = u32_le(data, 28) as usize;
    let size = u16_le(data, 42) as usize;
    let count = u16_le(data, 44) as usize;
    if size < 32 || count == 0 || phoff.saturating_add(size.saturating_mul(count)) > data.len() {
        bail!("incomplete ELF program headers");
    }
    let mut out = Vec::new();
    for index in 0..count {
        let base = phoff + index * size;
        let typ = u32_le(data, base);
        let off = u32_le(data, base + 4) as usize;
        let va = u32_le(data, base + 8);
        let length = u32_le(data, base + 16) as usize;
        let flags = u32_le(data, base + 24);
        if typ != 1 || (flags & 1) == 0 {
            continue;
        }
        if off.saturating_add(length) > data.len()
            || !va.is_multiple_of(4)
            || !off.is_multiple_of(4)
        {
            bail!("incomplete or unaligned executable ELF segment");
        }
        let end = off + length - (length % 4);
        let mut pos = off;
        while pos + 4 < end {
            let hi = u32_le(data, pos);
            let reg = (hi >> 16) & 31;
            if (hi >> 26) == 15 && ((hi >> 21) & 31) == 0 && reg != 0 {
                let mut starts = vec![pos + 4];
                if pos > off {
                    let prev = u32_le(data, pos - 4);
                    let target = if (prev >> 26) == 3 {
                        None
                    } else {
                        branch_target(prev, va + (pos - off - 4) as u32)
                    };
                    if let Some(t) = target {
                        let seg_end_va = va.wrapping_add((end - off) as u32);
                        let fall_va = va.wrapping_add((pos + 4 - off) as u32);
                        if t >= va && t < seg_end_va && t != fall_va {
                            starts.push(off + (t - va) as usize);
                        }
                    }
                }
                let mut seen = HashSet::new();
                for start in starts {
                    let mut stop = end.min(start + 4 * BUILD_WINDOW);
                    let mut q = start;
                    while q < stop {
                        let lo = u32_le(data, q);
                        let op = lo >> 26;
                        if (op == 13 || op == 9)
                            && ((lo >> 21) & 31) == reg
                            && ((lo >> 16) & 31) != 0
                            && !seen.contains(&q)
                        {
                            seen.insert(q);
                            let low = lo & 0xffff;
                            let value = if op == 13 {
                                ((hi & 0xffff) << 16) | low
                            } else {
                                let signed_low = if low < 0x8000 {
                                    i64::from(low)
                                } else {
                                    i64::from(low) - 0x10000
                                };
                                ((((hi & 0xffff) as i64) << 16) + signed_low) as u32
                            };
                            if wanted.contains(&value) {
                                out.push(CodeBuild {
                                    value: format!("0x{value:08x}"),
                                    offset: pos,
                                    va: va + (pos - off) as u32,
                                    form: if op == 13 { "lui/ori" } else { "lui/addiu" },
                                    consumer_va: va + (q - off) as u32,
                                    via: if start != pos + 4 {
                                        "branch target"
                                    } else {
                                        "fall-through"
                                    },
                                });
                            }
                        }
                        if writes_reg(lo) == Some(reg) {
                            break;
                        }
                        if ends_path(lo) {
                            stop = stop.min(q + 8);
                        }
                        q += 4;
                    }
                }
            }
            pos += 4;
        }
    }
    Ok(out)
}

fn find_bytes(haystack: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() {
        return if start <= haystack.len() {
            Some(start)
        } else {
            None
        };
    }
    if start + needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    let mut i = start;
    let last = haystack.len() - needle.len();
    while i <= last {
        if let Some(rel) = haystack[i..=last].iter().position(|&b| b == first) {
            let pos = i + rel;
            if &haystack[pos..pos + needle.len()] == needle {
                return Some(pos);
            }
            i = pos + 1;
        } else {
            break;
        }
    }
    None
}

fn relpath(path: &Path, base: &Path) -> String {
    let p_abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let b_abs = if base.is_absolute() {
        base.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(base)
    };
    let p_comps: Vec<_> = p_abs.components().collect();
    let b_comps: Vec<_> = b_abs.components().collect();
    let mut common = 0;
    while common < p_comps.len() && common < b_comps.len() && p_comps[common] == b_comps[common] {
        common += 1;
    }
    let mut out = PathBuf::new();
    for _ in common..b_comps.len() {
        out.push("..");
    }
    for c in &p_comps[common..] {
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() {
        ".".to_string()
    } else {
        out.to_string_lossy().into_owned()
    }
}

fn scan_bytes(
    root: &Path,
    path: &Path,
    needles: &[(String, Vec<Vec<u8>>)],
    hit_files: &mut Map<String, Value>,
    counts: &mut BTreeMap<String, usize>,
    details: &mut Vec<Value>,
    is_elf: bool,
) -> Result<usize> {
    let data =
        fs::read(path).with_context(|| format!("incomplete source scan: {}", path.display()))?;
    let relative = relpath(path, root);
    let mut matched = HashSet::new();
    for (t, nb) in needles {
        for (index, needle) in nb.iter().enumerate() {
            let mut start = 0usize;
            while let Some(offset) = find_bytes(&data, needle, start) {
                *counts.entry(t.clone()).or_insert(0) += 1;
                matched.insert(t.clone());
                details.push(serde_json::json!({
                    "term": t,
                    "file": relative,
                    "offset": offset,
                    "form": if index == 0 { "ascii" } else { "le_u32" },
                    "aligned": offset.is_multiple_of(4),
                }));
                start = offset + 1;
            }
        }
    }
    if is_elf && needles.iter().any(|(t, _)| hash_value(t).is_some()) {
        let wanted: HashSet<u32> = needles.iter().filter_map(|(t, _)| hash_value(t)).collect();
        let builds = code_builds(&data, &wanted)?;
        for (t, _) in needles {
            let Some(hv) = hash_value(t) else { continue };
            for b in &builds {
                if u32::from_str_radix(b.value.trim_start_matches("0x"), 16).ok() == Some(hv) {
                    *counts.entry(t.clone()).or_insert(0) += 1;
                    matched.insert(t.clone());
                    details.push(serde_json::json!({
                        "term": t,
                        "file": relative,
                        "value": b.value,
                        "offset": b.offset,
                        "va": b.va,
                        "form": b.form,
                        "consumer_va": b.consumer_va,
                        "via": b.via,
                    }));
                }
            }
        }
    }
    for (t, _) in needles {
        if matched.contains(t) {
            let entry = hit_files
                .entry(t.clone())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(arr) = entry {
                arr.push(Value::String(relative.clone()));
            }
        }
    }
    Ok(data.len())
}

fn walk_dir_files(
    dir: &Path,
    full_label: &str,
    max_files: usize,
    out: &mut Vec<PathBuf>,
) -> Result<()> {
    let rd =
        fs::read_dir(dir).with_context(|| format!("incomplete source traversal: {full_label}"))?;
    let mut subdirs = Vec::new();
    for entry in rd {
        let entry = entry.with_context(|| format!("incomplete source traversal: {full_label}"))?;
        let p = entry.path();
        let ft = entry
            .file_type()
            .with_context(|| format!("incomplete source traversal: {full_label}"))?;
        if ft.is_dir() {
            subdirs.push(p);
        } else {
            out.push(p);
        }
    }
    if out.len() > max_files {
        bail!("incomplete source scan: {full_label}: exceeds file budget {max_files}");
    }
    for sub in subdirs {
        walk_dir_files(&sub, full_label, max_files, out)?;
    }
    Ok(())
}

fn build_text_pattern(t: &str, forms: &[String]) -> Regex {
    let parts: Vec<String> = forms
        .iter()
        .map(|f| {
            let lead = f
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            let trail = f
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            format!(
                "{}{}{}",
                if lead { r"\b" } else { "" },
                regex::escape(f),
                if trail { r"\b" } else { "" }
            )
        })
        .collect();
    let prefix = if hash_value(t).is_some() { "(?i)" } else { "" };
    Regex::new(&format!("{prefix}(?:{})", parts.join("|"))).unwrap()
}

#[allow(clippy::too_many_arguments)]
pub fn search<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    terms: &[String],
    srcs: &[String],
    elf: bool,
    quiet: bool,
    pc: bool,
    out: &mut W,
) -> Result<Value> {
    let mut corpora_out = Vec::new();
    let mut sources_out = Vec::new();
    let mut total_hits: usize = 0;

    for t in terms {
        let forms = text_forms(t);
        let pat = build_text_pattern(t, &forms);
        for c in ["b1", "b2"] {
            let line_count;
            let hits: Vec<usize> = {
                let ls = cache.lines(ctx, c)?;
                line_count = ls.len();
                ls.iter()
                    .enumerate()
                    .filter(|(_, l)| pat.is_match(l))
                    .map(|(i, _)| i + 1)
                    .collect()
            };
            let mut fn_order: Vec<String> = Vec::new();
            let mut fns: HashMap<String, Vec<usize>> = HashMap::new();
            for &n in &hits {
                let (_, fname, _) = cache.enclosing(ctx, c, n)?;
                if !fns.contains_key(&fname) {
                    fn_order.push(fname.clone());
                }
                fns.entry(fname).or_default().push(n);
            }
            corpora_out.push(serde_json::json!({
                "term": t,
                "corpus": c,
                "path": ctx.corp[c],
                "lines": line_count,
                "hits": hits.len(),
                "functions": fns.len(),
                "forms": forms,
            }));
            total_hits += hits.len();
            if !quiet {
                let forms_repr: Vec<String> = forms.iter().map(|s| format!("'{s}'")).collect();
                writeln!(out, "text forms: [{}]", forms_repr.join(", "))?;
                writeln!(
                    out,
                    "'{t}' in {}: {} hit(s) in {} function(s)",
                    c.to_uppercase(),
                    hits.len(),
                    fns.len()
                )?;
                for fname in fn_order.iter().take(40) {
                    let ns = &fns[fname];
                    let shown: Vec<String> = ns.iter().take(12).map(|x| x.to_string()).collect();
                    let ell = if ns.len() > 12 { " \u{2026}" } else { "" };
                    writeln!(out, "   {fname}: lines {}{ell}", shown.join(", "))?;
                }
            }
        }
    }

    let mut paths: Vec<(String, bool)> = srcs.iter().map(|p| (p.clone(), false)).collect();
    if elf {
        for c in ["b1", "b2"] {
            paths.push((ctx.elf[c].clone(), true));
        }
    }

    for (p, is_elf) in paths {
        if p.is_empty() {
            bail!("requested source unavailable: ''");
        }
        let full = if Path::new(&p).is_absolute() {
            PathBuf::from(&p)
        } else {
            ctx.root.join(&p)
        };
        if !full.exists() {
            bail!("requested source unavailable: '{p}'");
        }
        let mut files = Vec::new();
        if full.is_file() {
            files.push(full.clone());
        } else if full.is_dir() {
            walk_dir_files(&full, &p, ctx.max_src_files, &mut files)?;
        } else {
            bail!("requested source is not a file or directory: {p}");
        }
        let needles: Vec<(String, Vec<Vec<u8>>)> =
            terms.iter().map(|t| (t.clone(), needles_for(t))).collect();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut hit_files = Map::new();
        let mut nbytes = 0usize;
        let mut details = Vec::new();
        for f in &files {
            nbytes += scan_bytes(
                &ctx.root,
                f,
                &needles,
                &mut hit_files,
                &mut counts,
                &mut details,
                is_elf,
            )?;
        }
        let hits: usize = counts.values().sum();
        let mut per_term = Map::new();
        for t in terms {
            per_term.insert(t.clone(), Value::from(*counts.get(t).unwrap_or(&0)));
        }
        let mut needles_obj = Map::new();
        for (t, nb) in &needles {
            let arr: Vec<Value> = nb
                .iter()
                .enumerate()
                .map(|(idx, bytes)| {
                    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                    serde_json::json!({
                        "form": if idx == 0 { "ascii" } else { "le_u32" },
                        "hex": hex,
                    })
                })
                .collect();
            needles_obj.insert(t.clone(), Value::Array(arr));
        }
        let code_scan_val = if is_elf {
            Value::String(format!(
                "lui then ori/addiu on its register within {BUILD_WINDOW} instructions (fall-through, and branch target for a delay-slot lui) in executable PT_LOAD; builds outside the window, through other registers or other instructions not covered"
            ))
        } else {
            Value::Null
        };
        sources_out.push(serde_json::json!({
            "path": p,
            "kind": if is_elf { "elf" } else { "raw" },
            "files": files.len(),
            "bytes": nbytes,
            "hits": hits,
            "per_term": Value::Object(per_term),
            "needles": Value::Object(needles_obj),
            "code_scan": code_scan_val,
            "hit_files": Value::Object(hit_files),
            "matches": details,
        }));
        total_hits += hits;
        if !quiet {
            let counts_str = if counts.is_empty() {
                String::new()
            } else {
                let items: Vec<String> =
                    counts.iter().map(|(k, v)| format!("'{k}': {v}")).collect();
                format!("{{{}}}", items.join(", "))
            };
            writeln!(
                out,
                "raw {p}: {} file(s), {nbytes} bytes scanned, {hits} hit(s) {counts_str}",
                files.len()
            )?;
            for d in &details {
                let addr = d
                    .get("va")
                    .and_then(|v| v.as_u64())
                    .map(|va| format!(", VA 0x{va:x}"))
                    .unwrap_or_default();
                let form = d["form"].as_str().unwrap_or("");
                let aligned = d.get("aligned").and_then(|v| v.as_bool()).unwrap_or(true);
                let note = if !aligned && form == "le_u32" {
                    " (unaligned: likely a collision)"
                } else {
                    ""
                };
                writeln!(
                    out,
                    "   {} {form}: {} offset 0x{:x}{addr}{note}",
                    d["term"].as_str().unwrap_or(""),
                    d["file"].as_str().unwrap_or(""),
                    d["offset"].as_u64().unwrap_or(0)
                )?;
            }
            writeln!(
                out,
                "   Raw word hits may be float/pointer collisions; use propscan.py for disc property keys."
            )?;
            if is_elf {
                writeln!(
                    out,
                    "   Code candidates: lui + ori/addiu within {BUILD_WINDOW} instructions only; other builds are not covered."
                )?;
            }
        }
    }

    let rec = serde_json::json!({
        "version": VERSION,
        "tool": "re_check.py absent",
        "terms": terms,
        "corpora": corpora_out,
        "sources": sources_out,
        "total_hits": total_hits,
    });

    if pc {
        #[cfg(xtask_private)]
        {
            let mut rec = rec;
            crate::private::pc_search::search_pc(&mut rec, terms, quiet, out)?;
            return Ok(rec);
        }
        #[cfg(not(xtask_private))]
        {
            bail!("PC query unavailable in public build");
        }
    }

    Ok(rec)
}

/// Minimal pure-Rust SHA-1 (RFC 3174) for receipt ID compatibility.
fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word_bytes) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word_bytes);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

fn local_iso_timestamp() -> String {
    Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "1970-01-01T00:00:00".to_string())
}

pub fn write_receipt(ctx: &CheckCtx, rec: &mut Value, card: Option<&str>) -> Result<String> {
    let env_card = std::env::var("OPENBF_CARD").ok().filter(|s| !s.is_empty());
    let card_val = card
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(env_card)
        .unwrap_or_else(|| "nocard".to_string());
    let obj = rec
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("receipt must be a JSON object"))?;
    obj.insert("card".to_string(), Value::String(card_val.clone()));
    obj.insert(
        "timestamp".to_string(),
        Value::String(local_iso_timestamp()),
    );
    let canonical = serde_json::to_string(rec)?;
    let rid = sha1_hex(canonical.as_bytes())[..8].to_string();
    rec.as_object_mut()
        .unwrap()
        .insert("id".to_string(), Value::String(rid.clone()));
    let dir = ctx.loop_dir.join("receipts");
    fs::create_dir_all(&dir)?;
    let clean_card: String = card_val
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    let json_text = serde_json::to_string_pretty(rec)?;
    fs::write(dir.join(format!("{clean_card}_{rid}.json")), json_text)?;
    Ok(rid)
}

pub fn cmd_fn<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    c: &str,
    nums: &[usize],
    out: &mut W,
) -> Result<()> {
    for &n in nums {
        let (hl, name, addr) = cache.enclosing(ctx, c, n)?;
        let line = cache.lines(ctx, c)?[n - 1].trim();
        let trimmed: String = line.chars().take(160).collect();
        writeln!(
            out,
            "{}:{n} is in {name} (0x{addr}, header at line {hl}): {trimmed}",
            c.to_uppercase()
        )?;
    }
    Ok(())
}

pub fn cmd_absent<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    c0: &str,
    terms: &[String],
    out: &mut W,
) -> Result<()> {
    let mut card: Option<String> = None;
    let mut srcs: Vec<String> = Vec::new();
    let mut elf = false;
    let mut ts: Vec<String> = Vec::new();
    let mut pc = c0 == "pc";
    let mut i = 0usize;
    while i < terms.len() {
        match terms[i].as_str() {
            "--card" => {
                i += 1;
                card = terms.get(i).cloned();
            }
            "--src" => {
                i += 1;
                srcs.push(terms.get(i).cloned().unwrap_or_default());
            }
            "--elf" => elf = true,
            "--pc" => pc = true,
            other => ts.push(other.to_string()),
        }
        i += 1;
    }
    let mut rec = search(ctx, cache, &ts, &srcs, elf, false, pc, out)?;
    let rid = write_receipt(ctx, &mut rec, card.as_deref())?;
    let total_hits = rec["total_hits"].as_u64().unwrap_or(0);
    let card_name = rec["card"].as_str().unwrap_or("nocard");
    writeln!(
        out,
        "[receipt:{rid}]  {} term(s), {total_hits} hit(s) in all sources \u{2014} {}/receipts/{card_name}_{rid}.json",
        ts.len(),
        relpath(&ctx.loop_dir, &ctx.root)
    )?;
    Ok(())
}

pub fn cmd_writers<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    c: &str,
    terms: &[String],
    out: &mut W,
) -> Result<()> {
    for t in terms {
        let pat = Regex::new(&format!(
            r"(^|[^=!<>\w]){}(\s*\[[^\]]*\])?\s*(=[^=]|\+=|-=|\|=|&=|\^=)",
            regex::escape(t)
        ))
        .unwrap();
        let hits: Vec<(usize, String)> = cache
            .lines(ctx, c)?
            .iter()
            .enumerate()
            .filter(|(_, l)| pat.is_match(l))
            .map(|(i, l)| (i + 1, l.trim().to_string()))
            .collect();
        writeln!(out, "writes of {t} in {}: {}", c.to_uppercase(), hits.len())?;
        for (n, l) in hits {
            let (_, fname, _) = cache.enclosing(ctx, c, n)?;
            let clip: String = l.chars().take(150).collect();
            writeln!(out, "   {}:{n} in {fname}: {clip}", c.to_uppercase())?;
        }
        writeln!(
            out,
            "   (pointer writes through aliases are not visible to a text search \u{2014} say so if the claim needs them)"
        )?;
    }
    Ok(())
}

fn fmt_py_f64_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".to_string();
    }
    if v.is_infinite() {
        return if v.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let abs = v.abs();
    if !(1e-4..1e16).contains(&abs) {
        let s = format!("{v:e}");
        if let Some((mant, exp_str)) = s.split_once('e') {
            let exp: i32 = exp_str.parse().unwrap_or(0);
            let sign = if exp < 0 { '-' } else { '+' };
            return format!("{mant}e{sign}{:02}", exp.abs());
        }
    }
    let s = format!("{v}");
    if s.contains('.') || s.contains('e') {
        s
    } else {
        format!("{s}.0")
    }
}

/// Python repr() of bytes decoded as latin-1: quote choice as Python, and
/// the non-printable latin-1 chars (C0, DEL, C1, NBSP, soft hyphen) as hex.
fn py_latin1_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut s = String::new();
    s.push(quote);
    for &b in bytes {
        match b {
            b'\\' => s.push_str("\\\\"),
            b'\t' => s.push_str("\\t"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            _ if b as char == quote => {
                s.push('\\');
                s.push(quote);
            }
            0..=0x1f | 0x7f..=0xa0 | 0xad => s.push_str(&format!("\\x{b:02x}")),
            _ => s.push(b as char),
        }
    }
    s.push(quote);
    s
}

pub fn cmd_word<W: Write>(
    ctx: &CheckCtx,
    c: &str,
    va: u32,
    n: usize,
    kind: &str,
    out: &mut W,
) -> Result<()> {
    let off = (va as i64 - i64::from(ELF_VA_BASE) + i64::from(ELF_FILE_BASE)) as usize;
    let rel = &ctx.elf[c];
    let data = fs::read(ctx.root.join(rel))?;
    writeln!(
        out,
        "{rel} va 0x{va:x} -> file offset 0x{off:x} (off = va - 0x160000 + 0x1000)"
    )?;
    if kind == "str" {
        // Python slicing past the end gives an empty string, not an error.
        let start = off.min(data.len());
        let slice = &data[start..data.len().min(off + 256)];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        writeln!(out, "   string: {}", py_latin1_repr(&slice[..end]))?;
        return Ok(());
    }
    for k in 0..n {
        let w = &data[off + 4 * k..off + 4 * k + 4];
        let u = u32::from_le_bytes(w.try_into().unwrap());
        let f = f32::from_le_bytes(w.try_into().unwrap());
        writeln!(
            out,
            "   0x{:x}: u32 0x{u:08x} ({u})   f32 {}",
            va.wrapping_add((4 * k) as u32),
            fmt_py_f64_repr(f64::from(f))
        )?;
    }
    Ok(())
}

pub fn cmd_callers<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    c: &str,
    names: &[String],
    out: &mut W,
) -> Result<()> {
    for nm in names {
        let pat = Regex::new(&format!(r"{}\s*\(", regex::escape(nm))).unwrap();
        let hdr_re = cache.hdr_re.clone();
        let hits: Vec<usize> = cache
            .lines(ctx, c)?
            .iter()
            .enumerate()
            .filter(|(_, l)| pat.is_match(l) && !hdr_re.is_match(l))
            .map(|(i, _)| i + 1)
            .collect();
        let mut own = Vec::new();
        for h in hits {
            if cache.enclosing(ctx, c, h)?.1 != *nm {
                own.push(h);
            }
        }
        writeln!(out, "calls of {nm} in {}: {}", c.to_uppercase(), own.len())?;
        for n in own {
            let (_, fname, _) = cache.enclosing(ctx, c, n)?;
            let clip: String = cache.lines(ctx, c)?[n - 1]
                .trim()
                .chars()
                .take(140)
                .collect();
            writeln!(out, "   {}:{n} in {fname}: {clip}", c.to_uppercase())?;
        }
        writeln!(
            out,
            "   (calls through function pointers / vtables are not visible here \u{2014} search the address as a data word too)"
        )?;
    }
    Ok(())
}

pub fn cmd_hash_name<W: Write>(
    ctx: &CheckCtx,
    cache: &mut CorpusCache,
    name: &str,
    out: &mut W,
) -> Result<()> {
    let marker_re = Regex::new(r"/\* FNV: (\[[^\n]*?\]) \*/").unwrap();
    // Validate BOTH inputs before printing anything that could look complete.
    let mut annotated: Vec<(&str, Vec<String>)> = Vec::new();
    for c in ["b1", "b2"] {
        let rows = read_annotated(&ctx.root.join(&ctx.corp[c]))?;
        annotated.push((c, rows));
    }
    let needle = name.to_lowercase();
    for (c, rows) in annotated {
        let mut hits = Vec::new();
        for (idx, row) in rows.iter().enumerate() {
            for cap in marker_re.captures_iter(row) {
                if let Ok(arr) = serde_json::from_str::<Vec<String>>(&cap[1]) {
                    if arr.iter().any(|s| s.to_lowercase() == needle) {
                        hits.push(idx + 1);
                        break;
                    }
                }
            }
        }
        let mut fn_names = HashSet::new();
        for &n in &hits {
            fn_names.insert(cache.enclosing(ctx, c, n)?.1);
        }
        writeln!(
            out,
            "'{name}' in {}: {} annotated line(s) in {} function(s)",
            c.to_uppercase(),
            hits.len(),
            fn_names.len()
        )?;
        cmd_fn(ctx, cache, c, &hits, out)?;
    }
    let _ = strip_markers("");
    writeln!(
        out,
        "(candidate numeric matches; inspect the function to establish a property read)"
    )?;
    Ok(())
}

fn absence_regexes() -> Vec<Regex> {
    [
        r"(?i)\bno class(es)?\b",
        r"(?i)\bnone of the class",
        r"(?i)\bno (class|file|chunk|record|script|function|code|caller|writer|reader|author)s?\b[^.\n]{0,30}\b(author|write|writes|set|sets|read|reads|call|calls|use|uses|contain|contains|reference|references)",
        r"(?i)\bnone (author|write|set|call|use|contain)",
        r"(?i)\babsent\b",
        r"(?i)\bnever (authored|authors|written|written to|set|called|read|used|referenced)\b",
        r"(?i)\bnot present\b",
        r"(?i)\bnothing (authors|writes|sets|calls|reads|uses|references)\b",
        r"(?i)\bno (callers?|writers?|hits?|users?)\b",
        r"(?i)\bdoes not (exist|appear) (anywhere|in any)\b",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect()
}

fn receipt_exists(ctx: &CheckCtx, rid: &str) -> bool {
    let suffix = format!("{rid}.json");
    let dirs = [
        ctx.loop_dir.join("receipts"),
        ctx.root.join("engine/artifacts/loop/receipts"),
    ];
    for d in dirs {
        if let Ok(rd) = fs::read_dir(&d) {
            for entry in rd.flatten() {
                if entry.file_name().to_string_lossy().ends_with(&suffix) {
                    return true;
                }
            }
        }
    }
    false
}

fn added_lines(doc: &str, base: &str, repo: &Path) -> Option<HashSet<usize>> {
    let rel = relpath(Path::new(doc), repo);
    let check = Command::new("git")
        .args([
            "-C",
            &repo.to_string_lossy(),
            "cat-file",
            "-e",
            &format!("{base}:{rel}"),
        ])
        .output()
        .ok()?;
    if !check.status.success() {
        return None;
    }
    let diff = Command::new("git")
        .args([
            "-C",
            &repo.to_string_lossy(),
            "diff",
            "-U0",
            base,
            "--",
            &rel,
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&diff.stdout);
    let re = Regex::new(r"(?m)^@@ -\S+ \+(\d+)(?:,(\d+))? @@").unwrap();
    let mut nums = HashSet::new();
    for cap in re.captures_iter(&text) {
        let a: usize = cap[1].parse().unwrap_or(0);
        let n: usize = cap
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(1);
        for k in a..a + n {
            nums.insert(k);
        }
    }
    Some(nums)
}

pub fn check_absence(
    ctx: &CheckCtx,
    doc: &str,
    base: Option<&str>,
    repo: Option<&Path>,
) -> Result<(usize, Vec<String>)> {
    let raw = fs::read(doc)?;
    let text = String::from_utf8_lossy(&raw);
    let only = base.and_then(|b| added_lines(doc, b, repo.unwrap_or(&ctx.root)));
    let abs_res = absence_regexes();
    let tag_re = Regex::new(r"\[receipt:([0-9a-f]{6,16})\]").unwrap();

    let lines: Vec<&str> = text.split('\n').collect();
    let mut fence = false;
    let mut bad = 0usize;
    let mut rep = Vec::new();
    for (i, &ln) in lines.iter().enumerate() {
        if ln.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        if let Some(ref set) = only {
            if !set.contains(&(i + 1)) {
                continue;
            }
        }
        if !abs_res.iter().any(|r| r.is_match(ln)) {
            continue;
        }
        let mut ids = Vec::new();
        for (j, &line_j) in lines
            .iter()
            .enumerate()
            .take((i + 4).min(lines.len()))
            .skip(i)
        {
            if j > i && line_j.trim().is_empty() {
                break;
            }
            for cap in tag_re.captures_iter(line_j) {
                ids.push(cap[1].to_string());
            }
        }
        let missing: Vec<String> = ids
            .iter()
            .filter(|rid| !receipt_exists(ctx, rid))
            .cloned()
            .collect();
        if ids.is_empty() {
            bad += 1;
            let clip: String = ln.trim().chars().take(110).collect();
            rep.push(format!(
                "{doc}:{}: absence claim without a [receipt:<id>] \u{2014} run `re_check.py absent \u{2026}` and cite it: {clip}",
                i + 1
            ));
        } else if !missing.is_empty() {
            bad += 1;
            rep.push(format!(
                "{doc}:{}: receipt {} does not exist in {}/",
                i + 1,
                missing.join(", "),
                relpath(&ctx.loop_dir.join("receipts"), &ctx.root)
            ));
        }
    }
    Ok((bad, rep))
}

const USAGE: &str = "\
Usage: cargo xtask re check <cmd> ...
  hash <Name>
  fn <b1|b2> <line>...
  absent <b1|b2|pc> <term>... [--card ID] [--src PATH]... [--elf] [--pc]
  check-absence <doc> [--warn] [--base REF]
  writers <b1|b2> <term>...
  word <b1|b2> <va_hex> [n] [--f32|--u32|--str]
  callers <b1|b2|pc> <name>...";

pub fn run(args: Vec<String>) -> Result<i32> {
    let ctx = CheckCtx::default_ctx();
    let mut cache = CorpusCache::new();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());

    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        writeln!(out, "{USAGE}")?;
        return Ok(0);
    }

    if args.len() >= 3 && args[1] == "pc" && matches!(args[0].as_str(), "absent" | "callers") {
        let res = if args[0] == "absent" {
            cmd_absent(&ctx, &mut cache, "pc", &args[2..], &mut out)
        } else {
            #[cfg(xtask_private)]
            {
                crate::private::pc_search::callers_pc(&args[2..], &mut out).map(|_| ())
            }
            #[cfg(not(xtask_private))]
            {
                Err(anyhow::anyhow!("PC query unavailable in public build"))
            }
        };
        out.flush()?;
        return match res {
            Ok(()) => Ok(0),
            Err(e) => {
                eprintln!("PC query incomplete: {e}");
                Ok(2)
            }
        };
    }

    if args[0] == "check-absence" {
        let mut doc: Option<String> = None;
        let mut warn = false;
        let mut base: Option<String> = None;
        let mut i = 1usize;
        while i < args.len() {
            match args[i].as_str() {
                "--warn" => warn = true,
                "--base" => {
                    i += 1;
                    base = args.get(i).cloned();
                }
                other if doc.is_none() => doc = Some(other.to_string()),
                other => {
                    eprintln!("unknown check-absence arg: {other}");
                    return Ok(2);
                }
            }
            i += 1;
        }
        let Some(doc) = doc else {
            eprintln!("check-absence requires a doc path");
            return Ok(2);
        };
        let (bad, report) = check_absence(&ctx, &doc, base.as_deref(), None)?;
        for line in report {
            writeln!(out, "{line}")?;
        }
        out.flush()?;
        return Ok(if warn || bad == 0 { 0 } else { 1 });
    }

    if args.len() == 2 && args[0] == "hash" {
        let res = cmd_hash_name(&ctx, &mut cache, &args[1], &mut out);
        out.flush()?;
        return match res {
            Ok(()) => Ok(0),
            Err(e) => {
                eprintln!("hash query incomplete: {e}");
                Ok(2)
            }
        };
    }

    if args.len() < 3
        || !matches!(
            args[0].as_str(),
            "fn" | "absent" | "writers" | "word" | "callers"
        )
        || !ctx.corp.contains_key(&args[1])
    {
        writeln!(out, "{USAGE}")?;
        out.flush()?;
        return Ok(1);
    }

    let cmd = args[0].as_str();
    let c = args[1].as_str();
    let rest = &args[2..];
    match cmd {
        "fn" => {
            let nums: Result<Vec<usize>, _> = rest.iter().map(|s| s.parse::<usize>()).collect();
            cmd_fn(&ctx, &mut cache, c, &nums?, &mut out)?;
        }
        "absent" => cmd_absent(&ctx, &mut cache, c, rest, &mut out)?,
        "writers" => cmd_writers(&ctx, &mut cache, c, rest, &mut out)?,
        "callers" => cmd_callers(&ctx, &mut cache, c, rest, &mut out)?,
        "word" => {
            let kind = if rest.iter().any(|x| x == "--str") {
                "str"
            } else {
                "u32"
            };
            let nums: Vec<&String> = rest.iter().filter(|x| !x.starts_with("--")).collect();
            let va_str = nums[0].trim_start_matches("0x").trim_start_matches("0X");
            let va = u32::from_str_radix(va_str, 16)?;
            let count = if nums.len() > 1 {
                nums[1].parse::<usize>()?
            } else {
                1
            };
            cmd_word(&ctx, c, va, count, kind, &mut out)?;
        }
        _ => unreachable!(),
    }
    out.flush()?;
    Ok(0)
}
