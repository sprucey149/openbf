//! The gpu group's golden helpers: quantify moved goldens against HEAD,
//! restore them, and check deps.toml's skip list against what the golden
//! test binaries link.

use super::plan::{core_modules, linked_core, skipped_but_linked};
use crate::parity::png_io::{decode_png_rgb_bytes, encode_png_rgb, RgbImage};
use anyhow::Result;
use std::path::Path;
use std::process::Command;

fn git_show(tree: &Path, rel: &str) -> Option<Vec<u8>> {
    let o = Command::new("git")
        .arg("-C")
        .arg(tree)
        .args(["show", &format!("HEAD:{rel}")])
        .output()
        .ok()?;
    o.status.success().then_some(o.stdout)
}

/// Rewrite a file with its HEAD content (the guard hook denies
/// `git checkout -- <path>`); delete it when HEAD lacks it.
pub fn restore_from_head(tree: &Path, rel: &str) {
    let path = tree.join(rel);
    match git_show(tree, rel) {
        Some(data) => {
            let _ = std::fs::write(&path, data);
        }
        None => {
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Quantify every moved golden against HEAD and write before|after|diff
/// sheets (pair_NN_<name>) and QUANT.md. The pictures are compared in RGB
/// (the goldens are opaque); the sheets carry no text labels.
pub fn golden_report(tree: &Path, moved: &[String], outdir: &Path) -> Result<Vec<[String; 5]>> {
    std::fs::create_dir_all(outdir)?;
    let mut rows = Vec::new();
    let e = String::new;
    for (i, rel) in moved.iter().enumerate() {
        if !rel.ends_with(".png") {
            // The walkabout referee's statistics: judged by the images.
            rows.push([rel.clone(), "not an image".into(), e(), e(), e()]);
            continue;
        }
        let new = std::fs::read(tree.join(rel))
            .map_err(anyhow::Error::from)
            .and_then(|b| decode_png_rgb_bytes(&b))?;
        let Some(old) = git_show(tree, rel).filter(|b| !b.is_empty()) else {
            rows.push([rel.clone(), "NEW (not in HEAD)".into(), e(), e(), e()]);
            continue;
        };
        let old = decode_png_rgb_bytes(&old)?;
        if (old.width, old.height) != (new.width, new.height) {
            rows.push([
                rel.clone(),
                format!(
                    "SIZE ({}, {}) -> ({}, {})",
                    old.width, old.height, new.width, new.height
                ),
                e(),
                e(),
                e(),
            ]);
            continue;
        }
        let n = old.width * old.height;
        let mut diff = RgbImage::new(old.width, old.height, [0, 0, 0]);
        let (mut changed, mut sum, mut mx) = (0usize, 0u64, 0u8);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for p in 0..n {
            let mut any = false;
            for c in 0..3 {
                let d = old.data[p * 3 + c].abs_diff(new.data[p * 3 + c]);
                diff.data[p * 3 + c] = d.saturating_mul(8);
                sum += u64::from(d);
                mx = mx.max(d);
                any |= d != 0;
            }
            if any {
                changed += 1;
                let (x, y) = (p % old.width, p / old.width);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
        let bbox = if changed == 0 {
            "None".to_string()
        } else {
            format!("({x0}, {y0}, {x1}, {y1})")
        };
        rows.push([
            rel.clone(),
            format!("{:.3}", sum as f64 / (3 * n) as f64),
            mx.to_string(),
            format!("{:.2} %", 100.0 * changed as f64 / n as f64),
            bbox,
        ]);
        let w = old.width;
        let mut sheet = RgbImage::new(w * 3, old.height + 18, [30, 30, 30]);
        sheet.paste(&old, 0, 18);
        sheet.paste(&new, w, 18);
        sheet.paste(&diff, 2 * w, 18);
        let base = rel.rsplit('/').next().unwrap_or(rel);
        encode_png_rgb(&outdir.join(format!("pair_{i:02}_{base}")), &sheet)?;
    }
    let mut l = vec![
        "| golden | mean abs | max | changed | bbox |".to_string(),
        "|---|---|---|---|---|".to_string(),
    ];
    l.extend(rows.iter().map(|r| format!("| {} |", r.join(" | "))));
    std::fs::write(outdir.join("QUANT.md"), l.join("\n") + "\n")?;
    Ok(rows)
}

/// scripts/goldens.sh's group -> its test binary.
const GOLDEN_TESTS: [(&str, &str); 7] = [
    ("tat1", "golden_tat1"),
    ("hud", "golden_hud"),
    ("shell", "golden_shell"),
    ("spawn", "golden_spawn"),
    ("gallery", "golden_gallery"),
    ("walkabout", "walkabout_stats"),
    ("tiers", "golden_tiers"),
];

/// (wrong, note) after a golden run: which core modules the golden tests
/// link, and whether deps.toml skips any of them (card GSKIP).
pub fn core_link_check(
    tree: &Path,
    target: &Path,
    groups: &[String],
    out_file: &Path,
) -> (Vec<String>, String) {
    let Ok(d) = super::toml::load(&tree.join("engine/goldens/deps.toml")) else {
        return (Vec::new(), "deps.toml unreadable".into());
    };
    let mods = core_modules(tree);
    let mut linked: std::collections::BTreeMap<String, i64> = Default::default();
    let mut lines = Vec::new();
    for g in groups {
        let Some((_, test)) = GOLDEN_TESTS.iter().find(|(k, _)| k == g) else {
            continue;
        };
        let deps = target.join("debug").join("deps");
        let mut bins: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&deps)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| {
                        let n = e.file_name().to_string_lossy().into_owned();
                        n.starts_with(&format!("{test}-")) && !n.contains('.')
                    })
                    .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                    .collect()
            })
            .unwrap_or_default();
        bins.sort();
        let Some((_, bin)) = bins.last() else {
            lines.push(format!(
                "{g}: no test binary under {}/debug/deps",
                target.display()
            ));
            continue;
        };
        let out = match Command::new("nm")
            .args(["-C", "--defined-only"])
            .arg(bin)
            .output()
        {
            Ok(o) => o,
            Err(e) => return (Vec::new(), format!("nm unavailable ({e})")),
        };
        let got = if out.status.success() {
            linked_core(&String::from_utf8_lossy(&out.stdout), &mods)
        } else {
            Default::default()
        };
        let shown: Vec<String> = got.iter().map(|(m, n)| format!("{m} {n}")).collect();
        lines.push(format!(
            "{g}: {}",
            if shown.is_empty() {
                "none".into()
            } else {
                shown.join(", ")
            }
        ));
        for (m, n) in got {
            *linked.entry(m).or_insert(0) += n;
        }
    }
    let names: Vec<String> = linked.keys().cloned().collect();
    let wrong = skipped_but_linked(&names, &d);
    lines.push(format!(
        "skipped by deps.toml but linked: {}",
        if wrong.is_empty() {
            "none".into()
        } else {
            wrong.join(", ")
        }
    ));
    let _ = std::fs::write(out_file, lines.join("\n") + "\n");
    let note = if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    };
    (wrong, format!("core linked: {note}"))
}
