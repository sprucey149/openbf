//! Annotate FNV name-hash literals without changing decomp line numbers
//! (port of scripts/annotate_hashes.py).

use crate::util::Json;
use anyhow::{bail, Result};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const CORPORA: &[&str] = &["SWBFRONT.ELF", "SWBFRNT2.ELF"];
pub const FORMS: &[&str] = &[
    "hex",
    "negative_hex",
    "unsigned_decimal",
    "signed_decimal",
    "sign_extended",
    "pointer",
];
// Above the 32 MiB EE main RAM: an &DAT_/&UNK_ there is a mistyped constant.
pub const POINTER_MIN: u32 = 0x0200_0000;
// Common sentinels, IEEE float words, FNV arithmetic constants and test patterns.
pub const NON_HASH_WORDS: &[u32] = &[
    0xffff_ffff,
    0x7fff_ffff,
    0x8000_0000,
    0x3f80_0000,
    0xbf80_0000,
    0x4000_0000,
    0x4040_0000,
    0x3f00_0000,
    0x811c_9dc5,
    0x0100_0193,
    0xdead_beef,
    0xcccc_cccc,
];

pub fn non_hash_set() -> HashSet<u32> {
    NON_HASH_WORDS.iter().copied().collect()
}

/// Same byte OR 0x20 operation as mungefs::fnv1a_lowercase.
pub fn fnv(name: &str) -> u32 {
    let mut value: u32 = 2_166_136_261;
    for &byte in name.as_bytes() {
        value = (value ^ u32::from(byte | 0x20)).wrapping_mul(16_777_619);
    }
    value
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollisionStats {
    pub collision_buckets: usize,
    pub colliding_names: usize,
}

fn is_valid_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes[1..].iter().all(|&b| {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'\\' | b':' | b'@' | b'-')
    })
}

pub fn name_table<I, S>(names: I) -> Result<(BTreeMap<u32, Vec<String>>, CollisionStats)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut buckets: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for n in names {
        let s = n.as_ref();
        if !is_valid_name(s) {
            bail!("invalid candidate name: '{s}'");
        }
        buckets.entry(fnv(s)).or_default().insert(s.to_string());
    }
    let mut collision_buckets = 0usize;
    let mut colliding_names = 0usize;
    let mut out: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (h, ns) in buckets {
        // Case aliases have the same input bytes to FNV, and are not collisions.
        let folded: HashSet<Vec<u8>> = ns
            .iter()
            .map(|n| n.bytes().map(|b| b | 0x20).collect())
            .collect();
        if folded.len() > 1 {
            collision_buckets += 1;
            colliding_names += ns.len();
        }
        out.insert(h, ns.into_iter().collect());
    }
    Ok((
        out,
        CollisionStats {
            collision_buckets,
            colliding_names,
        },
    ))
}

pub fn literal(token: &str) -> Option<(u32, &'static str)> {
    let raw = token.trim_end_matches(['u', 'U', 'l', 'L']);
    let negative = raw.starts_with('-');
    let unsigned_part = raw.trim_start_matches('-');
    let (base, digits) = if let Some(rest) = unsigned_part
        .strip_prefix("0x")
        .or_else(|| unsigned_part.strip_prefix("0X"))
    {
        (16u32, rest)
    } else {
        (10u32, unsigned_part)
    };
    if base == 10 && digits.len() > 1 && digits.starts_with('0') {
        return None; // C octal is not decimal.
    }
    let mag = u128::from_str_radix(digits, base).ok()?;
    let value: i128 = if negative {
        -(mag as i128)
    } else {
        mag as i128
    };
    if !(-0x8000_0000_i128..=0xffff_ffff_ffff_ffff_i128).contains(&value) {
        return None;
    }
    let form = if value > 0xffff_ffff_i128 {
        let u = value as u64;
        if base != 16 || (u >> 32) != 0xffff_ffff || (u & 0x8000_0000) == 0 {
            return None;
        }
        "sign_extended"
    } else if base == 16 {
        if negative {
            "negative_hex"
        } else {
            "hex"
        }
    } else if negative {
        "signed_decimal"
    } else {
        "unsigned_decimal"
    };
    Some(((value as i64 as u64 & 0xffff_ffff) as u32, form))
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_hex_byte(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn json_string_array_ascii(items: &[String]) -> String {
    let mut s = String::from("[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            s.push_str(", ");
        }
        s.push('"');
        for ch in item.chars() {
            match ch {
                '"' => s.push_str("\\\""),
                '\\' => s.push_str("\\\\"),
                c if c.is_ascii() && !c.is_ascii_control() => s.push(c),
                c => {
                    for code in c.encode_utf16(&mut [0; 2]) {
                        s.push_str(&format!("\\u{code:04x}"));
                    }
                }
            }
        }
        s.push('"');
    }
    s.push(']');
    s
}

/// Annotate FNV literals in text while keeping line numbers identical.
pub fn annotate(
    text: &str,
    table: &BTreeMap<u32, Vec<String>>,
    excluded: &HashSet<u32>,
) -> (String, HashMap<&'static str, usize>) {
    let mut counts: HashMap<&'static str, usize> = FORMS.iter().map(|&f| (f, 0)).collect();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 16);
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        // 1. Pointer form: &(?:DAT|UNK)_[0-9a-fA-F]{8}(?!\w)
        if b == b'&'
            && i + 13 <= len
            && (&bytes[i + 1..i + 5] == b"DAT_" || &bytes[i + 1..i + 5] == b"UNK_")
            && bytes[i + 5..i + 13].iter().all(|&c| is_hex_byte(c))
            && (i + 13 == len || !is_word_byte(bytes[i + 13]))
        {
            let tok = &text[i..i + 13];
            let addr = u32::from_str_radix(&text[i + 5..i + 13], 16).unwrap();
            out.push_str(tok);
            if addr >= POINTER_MIN && !excluded.contains(&addr) {
                if let Some(names) = table.get(&addr) {
                    *counts.get_mut("pointer").unwrap() += 1;
                    out.push_str("/* FNV: ");
                    out.push_str(&json_string_array_ascii(names));
                    out.push_str(" */");
                }
            }
            i += 13;
            continue;
        }
        // 2. Block comment /* ... */
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < len {
                i += 2;
            } else {
                i = len;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        // 3. Line comment // ...
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        // 4. String or char literal
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push_str(&text[start..i]);
            continue;
        }
        // 5. Identifier [A-Za-z_]\w*
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && is_word_byte(bytes[i]) {
                i += 1;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        // 6. Float starting with '.' followed by digit
        if b == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit() {
            let start = i;
            i += 2;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < len && matches!(bytes[i], b'e' | b'E') {
                let save = i;
                i += 1;
                if i < len && matches!(bytes[i], b'+' | b'-') {
                    i += 1;
                }
                if i < len && bytes[i].is_ascii_digit() {
                    while i < len && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            if i < len && matches!(bytes[i], b'f' | b'F' | b'l' | b'L') {
                i += 1;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        // 7. Float starting with digit: \d+\.\d*(e[+-]?\d+)?[fFlL]? or \d+e[+-]?\d+[fFlL]?
        if b.is_ascii_digit() {
            if let Some(end) = match_float(bytes, i) {
                out.push_str(&text[i..end]);
                i = end;
                continue;
            }
        }
        // 8. Integer literal: -?(?:0[xX][0-9a-fA-F]+|[0-9]+)[uUlL]*(?![\w.])
        if b.is_ascii_digit() || (b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            let mut j = if b == b'-' { i + 1 } else { i };
            let is_hex = j + 2 < len
                && bytes[j] == b'0'
                && matches!(bytes[j + 1], b'x' | b'X')
                && is_hex_byte(bytes[j + 2]);
            if is_hex {
                j += 2;
                while j < len && is_hex_byte(bytes[j]) {
                    j += 1;
                }
            } else {
                while j < len && bytes[j].is_ascii_digit() {
                    j += 1;
                }
            }
            while j < len && matches!(bytes[j], b'u' | b'U' | b'l' | b'L') {
                j += 1;
            }
            if j == len || !(is_word_byte(bytes[j]) || bytes[j] == b'.') {
                let tok = &text[start..j];
                out.push_str(tok);
                if let Some((val, form)) = literal(tok) {
                    if val >= 0x10000 && !excluded.contains(&val) {
                        if let Some(names) = table.get(&val) {
                            *counts.get_mut(form).unwrap() += 1;
                            out.push_str("/* FNV: ");
                            out.push_str(&json_string_array_ascii(names));
                            out.push_str(" */");
                        }
                    }
                }
                i = j;
                continue;
            }
            // Followed by word char or dot: if starts with '-', emit '-' alone so float/word follows cleanly.
            if b == b'-' {
                out.push('-');
                i += 1;
                continue;
            }
            // Otherwise emit through the contiguous word chars (cannot contain a valid standalone literal).
            let mut k = j;
            while k < len && is_word_byte(bytes[k]) {
                k += 1;
            }
            out.push_str(&text[start..k]);
            i = k;
            continue;
        }
        // 9. Any other char (UTF-8 safe)
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, counts)
}

fn match_float(bytes: &[u8], start: usize) -> Option<usize> {
    let len = bytes.len();
    let mut j = start;
    while j < len && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    let mut is_float = false;
    if j < len && bytes[j] == b'.' {
        is_float = true;
        j += 1;
        while j < len && bytes[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < len && matches!(bytes[j], b'e' | b'E') {
        let save = j;
        j += 1;
        if j < len && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        if j < len && bytes[j].is_ascii_digit() {
            is_float = true;
            while j < len && bytes[j].is_ascii_digit() {
                j += 1;
            }
        } else {
            j = save;
        }
    }
    if !is_float {
        return None;
    }
    if j < len && matches!(bytes[j], b'f' | b'F' | b'l' | b'L') {
        j += 1;
    }
    Some(j)
}

pub fn strip_markers(text: &str) -> String {
    let re = Regex::new(r"/\* FNV: (\[[^\n]*?\]) \*/").unwrap();
    re.replace_all(text, "").into_owned()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

pub fn annotated_path(source: &Path) -> PathBuf {
    let name = source.file_name().unwrap().to_string_lossy();
    source.with_file_name(name.replace("-decomp.c", "-decomp.annotated.c"))
}

fn python_compact_table_json(table: &BTreeMap<u32, Vec<String>>) -> String {
    // Python json.dumps(table, sort_keys=True) sorts the int keys numerically
    // before turning them into strings, so keep the BTreeMap order.
    let mut out = String::from("{");
    for (idx, (k, v)) in table.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(&k.to_string());
        out.push_str("\": ");
        out.push_str(&json_string_array_ascii(v));
    }
    out.push('}');
    out
}

pub fn write_corpus(
    source: &Path,
    table: &BTreeMap<u32, Vec<String>>,
    excluded: &HashSet<u32>,
) -> Result<HashMap<&'static str, usize>> {
    let original = fs::read(source)?;
    let text = String::from_utf8(original.clone())
        .map_err(|e| anyhow::anyhow!("non-utf8 source {}: {e}", source.display()))?;
    let (output, counts) = annotate(&text, table, excluded);
    let data = output.as_bytes();
    let target = annotated_path(source);
    fs::write(&target, data)?;
    let mut excluded_sorted: Vec<u32> = excluded.iter().copied().collect();
    excluded_sorted.sort_unstable();
    let names_json = python_compact_table_json(table);
    // Python key order: version, hashes, excluded_words, counts in FORMS order.
    let counts_obj = FORMS
        .iter()
        .map(|&f| (f.to_string(), Json::Int(counts[f] as u64)))
        .collect();
    let meta = Json::Obj(vec![
        ("version".into(), Json::Int(1)),
        ("source_sha256".into(), Json::Str(sha256_hex(&original))),
        ("annotated_sha256".into(), Json::Str(sha256_hex(data))),
        (
            "names_sha256".into(),
            Json::Str(sha256_hex(names_json.as_bytes())),
        ),
        (
            "excluded_words".into(),
            Json::Arr(
                excluded_sorted
                    .iter()
                    .map(|&w| Json::Int(w.into()))
                    .collect(),
            ),
        ),
        ("counts".into(), Json::Obj(counts_obj)),
    ]);
    let mut meta_text = meta.dumps();
    meta_text.push('\n');
    fs::write(target.with_extension("json"), meta_text)?;
    Ok(counts)
}

pub fn read_annotated(source: &Path) -> Result<Vec<String>> {
    let target = annotated_path(source);
    let meta_text = fs::read_to_string(target.with_extension("json"))?;
    let meta: serde_json::Value = serde_json::from_str(&meta_text)?;
    let data = fs::read(&target)?;
    let orig = fs::read(source)?;
    let ver_ok = meta.get("version").and_then(|v| v.as_u64()) == Some(1);
    let src_ok = meta
        .get("source_sha256")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s == sha256_hex(&orig));
    let ann_ok = meta
        .get("annotated_sha256")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s == sha256_hex(&data));
    if !ver_ok || !src_ok || !ann_ok {
        bail!(
            "stale or modified annotation: regenerate {}",
            target.display()
        );
    }
    let decoded = String::from_utf8(data)
        .map_err(|e| anyhow::anyhow!("non-utf8 annotated {}: {e}", target.display()))?;
    Ok(decoded.split('\n').map(|s| s.to_string()).collect())
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_files_recursive(&p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn parse_int_auto(s: &str) -> Result<u32> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        Ok(u32::from_str_radix(hex, 16)?)
    } else {
        Ok(trimmed.parse::<u32>()?)
    }
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut root = crate::re::elfrd::main_checkout_root();
    let mut name_paths: Vec<PathBuf> = Vec::new();
    let mut exclude_words: Vec<u32> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "Usage: cargo xtask re annotate-hashes --names PATH [--names PATH ...] [--root DIR] [--exclude-word INT]"
                );
                return Ok(0);
            }
            "--root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--root requires a path");
                    return Ok(2);
                }
                root = PathBuf::from(&args[i]);
            }
            "--names" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--names requires a path");
                    return Ok(2);
                }
                name_paths.push(PathBuf::from(&args[i]));
            }
            "--exclude-word" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--exclude-word requires an integer");
                    return Ok(2);
                }
                match parse_int_auto(&args[i]) {
                    Ok(v) => exclude_words.push(v),
                    Err(e) => {
                        eprintln!("invalid --exclude-word: {e}");
                        return Ok(2);
                    }
                }
            }
            other => {
                eprintln!("unknown argument: {other}");
                return Ok(2);
            }
        }
        i += 1;
    }
    if name_paths.is_empty() {
        eprintln!("--names is required");
        return Ok(2);
    }
    match run_inner(&root, &name_paths, &exclude_words) {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("{e}");
            Ok(2)
        }
    }
}

fn run_inner(root: &Path, name_paths: &[PathBuf], exclude_words: &[u32]) -> Result<()> {
    let name_re = Regex::new(r"[A-Za-z_][A-Za-z0-9_./\\:@-]*").unwrap();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for path in name_paths {
        if !path.exists() {
            bail!("name source unavailable: {}", path.display());
        }
        let mut files = Vec::new();
        if path.is_dir() {
            collect_files_recursive(path, &mut files)?;
            files.sort();
        } else {
            files.push(path.clone());
        }
        for file in files {
            let data = fs::read(&file)?;
            if data.contains(&0) {
                bail!("binary name source needs a text export: {}", file.display());
            }
            let text = String::from_utf8(data)
                .map_err(|e| anyhow::anyhow!("non-utf8 name file {}: {e}", file.display()))?;
            for m in name_re.find_iter(&text) {
                names.insert(m.as_str().to_string());
            }
        }
    }
    if names.is_empty() {
        bail!("no candidate names found");
    }
    let sources: Vec<PathBuf> = CORPORA
        .iter()
        .map(|elf| root.join("analysis").join(format!("{elf}-decomp.c")))
        .collect();
    for source in &sources {
        if !source.is_file() {
            bail!("corpus unavailable: {}", source.display());
        }
    }
    let (table, collisions) = name_table(&names)?;
    println!(
        "{} candidate names; collisions: {{\"colliding_names\": {}, \"collision_buckets\": {}}}",
        names.len(),
        collisions.colliding_names,
        collisions.collision_buckets
    );
    let mut excluded = non_hash_set();
    excluded.extend(exclude_words.iter().copied());
    for source in &sources {
        let counts = write_corpus(source, &table, &excluded)?;
        let mut sorted_keys: Vec<&str> = counts.keys().copied().collect();
        sorted_keys.sort_unstable();
        let pairs: Vec<String> = sorted_keys
            .iter()
            .map(|k| format!("\"{k}\": {}", counts[k]))
            .collect();
        println!(
            "{}: {{{}}}",
            annotated_path(source).display(),
            pairs.join(", ")
        );
    }
    Ok(())
}
