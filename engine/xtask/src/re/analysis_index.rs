//! Generate analysis/INDEX.md from the front of every analysis/re-*.md
//! (port of scripts/analysis_index.py).

use anyhow::Result;
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const AREAS: &[(&str, &[&str])] = &[
    (
        "Soldier",
        &[
            "soldier",
            "stance",
            "aim-assist",
            "knockback",
            "anim",
            "softskin",
            "zoom",
            "droideka-unit",
            "jetpack",
        ],
    ),
    (
        "AI / bots",
        &[
            "-ai",
            "ai-",
            "squad",
            "kill-floor",
            "round-stalls",
            "droideka",
        ],
    ),
    (
        "Vehicles",
        &["vehicle", "hover", "walker", "turret", "command-walker"],
    ),
    (
        "Weapons",
        &[
            "weapon", "blaster", "bolt", "grenade", "ordnance", "powerup", "muzzle",
        ],
    ),
    ("HUD / UI", &["hud", "event-messages", "cheat"]),
    (
        "Audio",
        &["sound", "ambience", "announcer", "foley", "music"],
    ),
    (
        "Rendering / fx",
        &[
            "fog",
            "sky",
            "water",
            "terrain",
            "light",
            "glow",
            "fx",
            "foliage",
            "leafpatch",
            "spec",
            "alpha",
            "texture",
            "material",
            "vertex",
            "vu1",
            "far-lowd",
            "lowr",
            "weather",
            "sun",
            "model",
        ],
    ),
    (
        "World / maps",
        &["kamino", "collision", "doors", "build-zones", "cp-", "pads"],
    ),
    (
        "Modes / rules",
        &["conquest", "tickets", "time-limit", "spawn"],
    ),
    ("Assets / formats", &["bank", "format", "lvl", "bake"]),
];

const STATUS: &[&str] = &[
    "PROVISIONAL",
    "UNAUDITED",
    "AUDITED",
    "SUPERSEDED",
    "STALE",
    "OPEN",
    "HYPOTHESIS",
];

fn area_of(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    for &(area, keys) in AREAS {
        if keys.iter().any(|k| n.contains(k)) {
            return area;
        }
    }
    "Other"
}

fn summarize(text: &str) -> (String, String) {
    let opus_re = Regex::new(r"(?i)^opus re\b").unwrap();
    let mut title: Option<String> = None;
    let mut summ: Option<String> = None;
    for line in text.lines().take(80) {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if s.starts_with('#') {
            let t = s.trim_start_matches(['#', ' ']).trim();
            if title.is_none() && !opus_re.is_match(t) {
                title = Some(t.to_string());
            }
            continue;
        }
        if title.is_some()
            && summ.is_none()
            && !s.starts_with('|')
            && !s.starts_with("```")
            && !s.starts_with("<!--")
            && !s.starts_with("---")
        {
            summ = Some(s.to_string());
            break;
        }
    }
    let t = title.unwrap_or_else(|| "(untitled)".to_string());
    let s = summ.unwrap_or_default();
    let s_trunc: String = s.chars().take(220).collect();
    (t, s_trunc)
}

fn has_status_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let wlen = word.len();
    let mut pos = 0usize;
    while let Some(rel) = text[pos..].find(word) {
        let start = pos + rel;
        let end = start + wlen;
        let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphabetic();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphabetic();
        if before_ok && after_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

fn strip_private_blocks(text: &str) -> String {
    let start_tag = concat!("<!-- ", "private -->");
    let end_tag = concat!("<!-- /", "private -->");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(s) = rest.find(start_tag) {
        out.push_str(&rest[..s]);
        let after_start = &rest[s + start_tag.len()..];
        if let Some(e) = after_start.find(end_tag) {
            rest = &after_start[e + end_tag.len()..];
        } else {
            out.push_str(&rest[s..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

struct Row {
    name: String,
    title: String,
    summ: String,
    funcs: Vec<String>,
    stat: Vec<&'static str>,
    sup: Vec<String>,
    lines: usize,
}

fn md_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(p);
        }
    }
    out.sort();
    out
}

pub fn build_index(an_dir: &Path) -> Result<(String, usize)> {
    let fun_re = Regex::new(r"FUN_([0-9a-fA-F]{6,8})").unwrap();
    let sup_re = Regex::new(r"[^\n.]*[Ss]upersed(?:es|ed by)[^\n.]*").unwrap();

    let mut rows: HashMap<&'static str, Vec<Row>> = HashMap::new();
    let mut re_files: Vec<PathBuf> = md_files_in(an_dir)
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("re-"))
        })
        .collect();
    re_files.sort();

    let mut total_re = 0usize;
    for p in re_files {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let raw = fs::read(&p)?;
        let text = String::from_utf8_lossy(&raw);
        let (title, summ) = summarize(&text);
        let funcs_set: BTreeSet<String> = fun_re
            .captures_iter(&text)
            .map(|c| c[1].to_string())
            .collect();
        let funcs: Vec<String> = funcs_set.into_iter().collect();
        let stat: Vec<&'static str> = STATUS
            .iter()
            .copied()
            .filter(|&k| has_status_word(&text, k))
            .collect();
        let sup: Vec<String> = sup_re
            .find_iter(&text)
            .take(2)
            .map(|m| m.as_str().trim().chars().take(140).collect())
            .collect();
        let line_count = text.bytes().filter(|&b| b == b'\n').count() + 1;
        rows.entry(area_of(&name)).or_default().push(Row {
            name,
            title,
            summ,
            funcs,
            stat,
            sup,
            lines: line_count,
        });
        total_re += 1;
    }

    let mut out: Vec<String> = vec![
        "# analysis/ RE index".to_string(),
        String::new(),
        "GENERATED by `cargo xtask re analysis-index` - do not edit by hand. grep this file before starting any RE.".to_string(),
        String::new(),
    ];
    #[cfg(xtask_private)]
    {
        for line in crate::private::ANALYSIS_INDEX_PRIVATE {
            out.push((*line).to_string());
        }
        out.push(String::new());
    }

    let mut order: Vec<&str> = AREAS.iter().map(|&(a, _)| a).collect();
    order.push("Other");
    for area in order {
        let Some(list) = rows.get(area) else {
            continue;
        };
        out.push(format!("## {area}"));
        out.push(String::new());
        for r in list {
            out.push(format!(
                "- **[{}]({})** ({} lines) - {}",
                r.name, r.name, r.lines, r.title
            ));
            if !r.summ.is_empty() {
                out.push(format!("  - {}", r.summ));
            }
            if !r.funcs.is_empty() {
                let mut shown = r
                    .funcs
                    .iter()
                    .take(8)
                    .map(|f| format!("FUN_{f}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                if r.funcs.len() > 8 {
                    shown.push_str(&format!(" (+{} more)", r.funcs.len() - 8));
                }
                out.push(format!("  - functions: {shown}"));
            }
            if !r.stat.is_empty() {
                out.push(format!("  - status: {}", r.stat.join(", ")));
            }
            for s in &r.sup {
                out.push(format!("  - supersedes: {s}"));
            }
        }
        out.push(String::new());
    }

    let mut others: Vec<PathBuf> = md_files_in(an_dir);
    others.extend(md_files_in(&an_dir.join("plan")));
    others.sort();
    let others: Vec<PathBuf> = others
        .into_iter()
        .filter(|p| {
            let bn = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            !bn.starts_with("re-") && bn != "INDEX.md"
        })
        .collect();
    if !others.is_empty() {
        out.push("## Other notes".to_string());
        out.push(String::new());
        for p in others {
            let raw = fs::read(&p)?;
            let text = String::from_utf8_lossy(&raw);
            let public = strip_private_blocks(&text);
            if public.trim().is_empty() {
                continue;
            }
            let rel = p
                .strip_prefix(an_dir)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let line_count = text.bytes().filter(|&b| b == b'\n').count() + 1;
            let (title, _) = summarize(&public);
            out.push(format!(
                "- **[{rel}]({rel})** ({line_count} lines) - {title}"
            ));
        }
        out.push(String::new());
    }

    Ok((out.join("\n"), total_re))
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("Usage: cargo xtask re analysis-index [--check] [--root DIR]");
        return Ok(0);
    }
    let mut root = crate::util::repo_root();
    let mut check = false;
    let mut i = 0usize;
    let mut unknown = Vec::new();
    while i < args.len() {
        if args[i] == "--root" {
            if i + 1 >= args.len() {
                eprintln!("analysis-index: --root needs a directory");
                return Ok(2);
            }
            root = PathBuf::from(&args[i + 1]);
            i += 2;
        } else if args[i] == "--check" {
            check = true;
            i += 1;
        } else {
            unknown.push(args[i].clone());
            i += 1;
        }
    }
    if !unknown.is_empty() {
        eprintln!(
            "analysis-index: unknown argument(s) {} (see --help)",
            unknown.join(" ")
        );
        return Ok(2);
    }
    let an = root.join("analysis");
    let (text, count) = build_index(&an)?;
    if check {
        print!("{text}");
    } else {
        fs::write(an.join("INDEX.md"), &text)?;
        let line_cnt = text.lines().count();
        println!("wrote analysis/INDEX.md: {count} files, {line_cnt} lines");
    }
    Ok(0)
}

#[cfg(test)]
#[path = "analysis_index_tests.rs"]
mod tests;
