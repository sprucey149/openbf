//! Bot-quality reporting, heatmap PNG writer, selftest, and CLI dispatch.

use super::bot_quality::{
    load_events, load_port, load_ps2_bf1, load_ps2_bf2, m_get, measure, resample, window_stats,
    HeatData, Measures, Sample, PIN_PATH, PIN_REV, STAY_NET, WIN,
};
use crate::util;
use anyhow::{Context, Result};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde_json::{Map, Number, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const ROWS: &[(&str, &str, usize)] = &[
    ("rev_mean", "reversals per bot per 10 s (mean)", 2),
    ("rev_p90", "reversals per 10 s, 90th percentile", 0),
    ("rev_max", "reversals per 10 s, worst window", 0),
    ("rev6_pct", "windows with over 6 reversals (%)", 1),
    ("path_net", "path / net (m walked per m gained)", 2),
    ("stay_pct", "staying windows, net under 4 m (%)", 1),
    ("stay_path", "path in a staying window (m)", 1),
    ("stay_rev", "reversals in a staying window", 2),
    ("pinball_pct", "pinball windows (%)", 2),
    ("still_pct", "standing still (%)", 1),
    ("walk_pct", "walking 0.5-3.5 m/s (%)", 1),
    ("run_pct", "running over 3.5 m/s (%)", 1),
    ("mate_1p5_pct", "a teammate within 1.5 m (%)", 1),
    ("mate_3_pct", "a teammate within 3 m (%)", 1),
    ("contact20_pct", "an enemy within 20 m (%)", 1),
    ("contact60_pct", "an enemy within 60 m (%)", 1),
    ("retarget_per_min", "target-post changes per bot-minute", 3),
    ("seated_pct", "in a vehicle or turret seat (%)", 1),
    ("idle20_pct", "inside a 20 s spell within 2 m (%)", 1),
    (
        "idle20_nofight_pct",
        "...and not fighting the whole spell (%)",
        1,
    ),
    (
        "stand20_pct",
        "B9 unexplained standing: such a spell, no target, no reason to stand (%)",
        2,
    ),
    ("cells_used", "10 m cells walked", 0),
    ("cells_half_time", "cells holding half the unit-time", 0),
    ("top3_time_pct", "top-3 cells' share of unit-time (%)", 1),
    ("top3_death_pct", "top-3 cells' share of deaths (%)", 1),
    ("deaths_per_min", "deaths per minute", 1),
    ("teamkill_pct", "team kills, share of kills (%)", 1),
    ("friend_hit_pct", "hits on a teammate, share of hits (%)", 1),
    ("hit_rate_pct", "hits per shot (%)", 1),
    (
        "shots_moving_pct",
        "shots fired while moving over 1 m/s (%)",
        1,
    ),
    ("shots_per_bot_min", "shots per bot-minute", 1),
    ("steer_slide_pct", "steering: wall slide (%)", 1),
    ("steer_fan_pct", "steering: fan (%)", 1),
    ("steer_back_pct", "steering: back (%)", 1),
    ("flips_per_w", "slide-side flips per 10 s", 2),
    ("windows", "10 s windows measured", 0),
    ("unit_s", "unit-seconds", 0),
];

fn median_low(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[(v.len() - 1) / 2]
}

fn fmt_digits(x: f64, digits: usize) -> String {
    format!("{x:.*}", digits)
}

pub fn table(
    name: &str,
    ps2: Option<&HashMap<String, f64>>,
    ports: &[Measures],
    ps2_note: &str,
) -> String {
    let mut rows: Vec<(&str, &str, String, String, Option<f64>)> = Vec::new();
    for &(key, label, digits) in ROWS {
        let pv: Vec<f64> = ports
            .iter()
            .filter_map(|p| m_get(p, key))
            .filter(|v| !v.is_nan())
            .collect();
        let a = ps2
            .and_then(|m| m.get(key).copied())
            .filter(|v| !v.is_nan());
        if pv.is_empty() && a.is_none() {
            continue;
        }
        let med = if !pv.is_empty() {
            Some(median_low(pv.clone()))
        } else {
            None
        };
        let ratio = match (a, med) {
            (Some(av), Some(mv)) if key != "windows" && key != "unit_s" => {
                if av != 0.0 {
                    Some(mv / av)
                } else if mv != 0.0 {
                    Some(f64::INFINITY)
                } else {
                    Some(1.0)
                }
            }
            _ => None,
        };
        let port_str = match med {
            None => "-".to_string(),
            Some(mv) => {
                let mut s = fmt_digits(mv, digits);
                if pv.len() > 1 {
                    let lo = pv.iter().copied().reduce(f64::min).unwrap();
                    let hi = pv.iter().copied().reduce(f64::max).unwrap();
                    s.push_str(&format!(
                        " ({} .. {})",
                        fmt_digits(lo, digits),
                        fmt_digits(hi, digits)
                    ));
                }
                s
            }
        };
        let a_str = match a {
            None => "-".to_string(),
            Some(av) => fmt_digits(av, digits),
        };
        rows.push((key, label, a_str, port_str, ratio));
    }
    let off = |r: Option<f64>| -> f64 {
        match r {
            None => -1.0,
            Some(v) if v == 0.0 || v.is_infinite() => 99.0,
            Some(v) => v.ln().abs(),
        }
    };
    rows.sort_by(|a, b| off(b.4).total_cmp(&off(a.4)));

    let subhead = if ps2.is_some() {
        format!("PS2: {ps2_note}  port: {} seed(s).", ports.len())
    } else {
        format!("port: {} seed(s).", ports.len())
    };
    let mut out = vec![
        format!("### {name}"),
        String::new(),
        subhead,
        String::new(),
        "| measure | PS2 | port | port / PS2 |".into(),
        "|---|---:|---:|---:|".into(),
    ];
    for (_, label, a, p, r) in rows {
        let rs = match r {
            None => "-".to_string(),
            Some(v) if v.is_infinite() => "inf".to_string(),
            Some(v) => format!("{v:.2}"),
        };
        out.push(format!("| {label} | {a} | {p} | {rs} |"));
    }
    out.join("\n") + "\n"
}

pub fn seeds_section(sample_dir: &Path, t_to: f64) -> Result<Vec<String>> {
    let ps2_path = util::repo_root().join("scripts/bot_quality_ps2.json");
    let ps2: HashMap<String, Value> = fs::read_to_string(&ps2_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();

    let mut entries: Vec<String> = fs::read_dir(sample_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    entries.sort();

    let mut by: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for f in entries {
        if f.ends_with(".csv") && !f.ends_with(".ev.csv") && f.contains("_s") {
            if let Some((key, _)) = f.rsplit_once("_s") {
                by.entry(key.to_string())
                    .or_default()
                    .push(sample_dir.join(&f));
            }
        }
    }
    let mut keys: Vec<String> = by.keys().cloned().collect();
    keys.sort_by(|a, b| {
        (!ps2.contains_key(a))
            .cmp(&(!ps2.contains_key(b)))
            .then_with(|| a.cmp(b))
    });

    let mut out = Vec::new();
    for key in keys {
        let mut ports = Vec::new();
        for p in &by[&key] {
            let ev_path = PathBuf::from(format!(
                "{}.ev.csv",
                p.to_string_lossy().trim_end_matches(".csv")
            ));
            let lives = load_port(p)?;
            let evs = load_events(Some(&ev_path))?;
            ports.push(measure(&lives, Some(&evs), 40.0, t_to, None));
        }
        let ref_entry = ps2.get(&key);
        let ref_measures: Option<HashMap<String, f64>> = ref_entry
            .and_then(|r| r.get("measures"))
            .and_then(|v| v.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_f64().map(|f| (k.clone(), f)))
                    .collect()
            });
        let note = ref_entry
            .and_then(|r| r.get("note"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let tbl = table(&key, ref_measures.as_ref(), &ports, note);
        for line in util::split_lines_all(&tbl) {
            out.push(line.to_string());
        }
        out.push(String::new());
    }
    if out.is_empty() {
        Ok(vec!["(no bot samples)".to_string()])
    } else {
        Ok(out)
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn write_rgb_png(path: &Path, width: usize, height: usize, rgb: &[u8]) -> Result<()> {
    let mut raw = Vec::with_capacity(height * (1 + width * 3));
    for y in 0..height {
        raw.push(0);
        let row_start = y * width * 3;
        raw.extend_from_slice(&rgb[row_start..row_start + width * 3]);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw)?;
    let idat = enc.finish()?;

    let mut png = Vec::new();
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &idat);
    png_chunk(&mut png, b"IEND", &[]);
    fs::write(path, png)?;
    Ok(())
}

pub fn write_heat(path: &Path, ps2h: Option<&HeatData>, porth: Option<&HeatData>) -> Result<bool> {
    let mut sides: Vec<&HeatData> = Vec::new();
    if let Some(h) = ps2h {
        if !h.time.is_empty() {
            sides.push(h);
        }
    }
    if let Some(h) = porth {
        if !h.time.is_empty() {
            sides.push(h);
        }
    }
    if sides.is_empty() {
        return Ok(false);
    }
    let x0 = sides
        .iter()
        .flat_map(|h| h.time.keys().map(|c| c.0))
        .min()
        .unwrap();
    let x1 = sides
        .iter()
        .flat_map(|h| h.time.keys().map(|c| c.0))
        .max()
        .unwrap();
    let z0 = sides
        .iter()
        .flat_map(|h| h.time.keys().map(|c| c.1))
        .min()
        .unwrap();
    let z1 = sides
        .iter()
        .flat_map(|h| h.time.keys().map(|c| c.1))
        .max()
        .unwrap();
    let span = (x1 - x0 + 1).max(z1 - z0 + 1) as usize;
    let px = (640 / span).clamp(4, 16);
    let w = (x1 - x0 + 1) as usize * px;
    let h_px = (z1 - z0 + 1) as usize * px;
    let pad = 12usize;
    let top = 18usize;
    let img_w = sides.len() * (w + pad) + pad;
    let img_h = h_px + top + pad;
    let mut rgb = vec![0u8; img_w * img_h * 3];
    for p in rgb.as_chunks_mut::<3>().0 {
        p[0] = 24;
        p[1] = 24;
        p[2] = 28;
    }
    let fill_rect = |buf: &mut [u8], rx: usize, ry: usize, rw: usize, rh: usize, c: [u8; 3]| {
        for y in ry..(ry + rh).min(img_h) {
            for x in rx..(rx + rw).min(img_w) {
                let idx = (y * img_w + x) * 3;
                buf[idx..idx + 3].copy_from_slice(&c);
            }
        }
    };
    let ramp = |v: f64| -> [u8; 3] {
        let s = v.sqrt();
        [
            (40.0 + 215.0 * (1.6 * s).min(1.0)) as u8,
            (255.0 * (1.5 * s - 0.4).max(0.0)) as u8,
            (30.0 * (1.0 - s)) as u8,
        ]
    };
    for (k, hm) in sides.iter().enumerate() {
        let ox = pad + k * (w + pad);
        fill_rect(&mut rgb, ox, top, w, h_px, [0, 0, 0]);
        let peak = *hm.time.values().max().unwrap_or(&1) as f64;
        for (&(cx, cz), &n) in &hm.time {
            let x = ox + (cx - x0) as usize * px;
            let y = top + (z1 - cz) as usize * px;
            fill_rect(&mut rgb, x, y, px, px, ramp(n as f64 / peak));
        }
        let dpeak = *hm.deaths.values().max().unwrap_or(&1) as f64;
        for (&(cx, cz), &n) in &hm.deaths {
            if cx < x0 || cx > x1 || cz < z0 || cz > z1 {
                continue;
            }
            let r = 1.0 + ((px / 2).saturating_sub(1) as f64) * (n as f64 / dpeak).sqrt();
            let cx_px = ox as f64 + (cx - x0) as f64 * px as f64 + px as f64 / 2.0;
            let cy_px = top as f64 + (z1 - cz) as f64 * px as f64 + px as f64 / 2.0;
            let steps = ((r * 8.0) as usize).max(16);
            for s in 0..steps {
                let ang = std::f64::consts::TAU * s as f64 / steps as f64;
                let px_i = (cx_px + r * ang.cos()).round() as isize;
                let py_i = (cy_px + r * ang.sin()).round() as isize;
                if px_i >= 0 && py_i >= 0 && (px_i as usize) < img_w && (py_i as usize) < img_h {
                    let idx = (py_i as usize * img_w + px_i as usize) * 3;
                    rgb[idx..idx + 3].copy_from_slice(&[0, 230, 255]);
                }
            }
        }
    }
    write_rgb_png(path, img_w, img_h, &rgb)?;
    Ok(true)
}

pub fn selftest() -> (String, bool) {
    let mut ok = true;
    let mut out = String::new();

    let make_life =
        |f: &dyn Fn(f64) -> (f64, f64), hz: f64, secs: f64, jitter: f64| -> Vec<Sample> {
            let mut res = Vec::new();
            let mut t = 0.0f64;
            let mut i = 0i64;
            while t <= secs + 1e-9 {
                let (x, z) = f(t);
                res.push(Sample {
                    t,
                    p: [x, 0.0, z],
                    team: 0,
                    seated: false,
                    fight: None,
                    post: None,
                    steer: String::new(),
                    slide: 0,
                    beh: None,
                });
                i += 1;
                let jit = if i > 0 {
                    jitter * (((i * 7919) % 5 - 2) as f64) / 5.0
                } else {
                    0.0
                };
                t = i as f64 / hz + jit;
            }
            res
        };

    let tri = |period: f64, amp: f64| -> Box<dyn Fn(f64) -> (f64, f64)> {
        Box::new(move |t: f64| {
            let ph = (t / period).rem_euclid(1.0);
            let v = if ph < 0.5 { 2.0 * ph } else { 2.0 - 2.0 * ph };
            (amp * v, 0.0)
        })
    };

    let f_tri1 = tri(1.0, 1.5);
    let f_tri2 = tri(2.0, 3.0);
    let f_run = |t: f64| (6.0 * t, 0.0);
    let f_still = |t: f64| (0.01 * (((((t * 4.0) as i64) * 31) % 3 - 1) as f64), 0.0);

    let cases: Vec<(&str, Vec<Sample>, usize)> = vec![
        (
            "oscillator, a turn every 0.5 s (19 in 9.75 s)",
            make_life(f_tri1.as_ref(), 4.0, 10.0, 0.0),
            19,
        ),
        (
            "oscillator, a turn every 1 s (9)",
            make_life(f_tri2.as_ref(), 4.0, 10.0, 0.0),
            9,
        ),
        (
            "straight runner at 6 m/s (0)",
            make_life(&f_run, 4.0, 10.0, 0.0),
            0,
        ),
        (
            "standing still with 1 cm of noise (0)",
            make_life(&f_still, 4.0, 10.0, 0.0),
            0,
        ),
        (
            "oscillator a turn every 1 s, sampled at an uneven 5.4 Hz (9)",
            make_life(f_tri2.as_ref(), 5.4, 10.0, 0.04),
            9,
        ),
    ];

    for (label, lf, want) in &cases {
        let runs = resample(lf, 0.0, 1e9);
        let pts: Vec<(f64, f64)> = runs[0]
            .iter()
            .take(WIN)
            .map(|(_, s)| (s.p[0], s.p[2]))
            .collect();
        let (path, net, rev) = window_stats(&pts);
        let good = rev == *want && pts.len() == WIN;
        ok &= good;
        out.push_str(&format!(
            "{} {label}: {} points, path {path:.1} m, net {net:.1} m, reversals {rev}\n",
            if good { "ok " } else { "BAD" },
            pts.len()
        ));
    }

    let m = measure(&[cases[2].1.clone()], None, 0.0, 1e9, None);
    let pn = m_get(&m, "path_net").unwrap_or(f64::NAN);
    let rp = m_get(&m, "run_pct").unwrap_or(f64::NAN);
    let good = (pn - 1.0).abs() < 1e-6 && rp == 100.0;
    ok &= good;
    out.push_str(&format!(
        "{} runner: path / net {pn:.3}, running {rp:.0} %\n",
        if good { "ok " } else { "BAD" }
    ));

    let a = make_life(&|_| (0.0, 0.0), 4.0, 10.0, 0.0);
    let b = make_life(&|_| (1.0, 0.0), 4.0, 10.0, 0.0);
    let mut c = make_life(&|_| (30.0, 0.0), 4.0, 10.0, 0.0);
    for s in &mut c {
        s.team = 1;
    }
    let m = measure(&[a, b, c], None, 0.0, 1e9, None);
    let m15 = m_get(&m, "mate_1p5_pct").unwrap_or(f64::NAN);
    let c20 = m_get(&m, "contact20_pct").unwrap_or(f64::NAN);
    let c60 = m_get(&m, "contact60_pct").unwrap_or(f64::NAN);
    let i20 = m_get(&m, "idle20_pct").unwrap_or(f64::NAN);
    let stp = m_get(&m, "still_pct").unwrap_or(f64::NAN);
    let good = (m15 - 200.0 / 3.0).abs() < 0.01
        && c20 == 0.0
        && c60 == 100.0
        && i20 == 0.0
        && stp == 100.0;
    ok &= good;
    out.push_str(&format!(
        "{} three standers: mate<1.5 {m15:.1} % (want 66.7), enemy<20 {c20:.0} %, <60 {c60:.0} %\n",
        if good { "ok " } else { "BAD" }
    ));

    let b9 = |beh: &str, fight: bool, f: &dyn Fn(f64) -> (f64, f64)| -> f64 {
        let mut lf = make_life(f, 4.0, 30.0, 0.0);
        for s in &mut lf {
            s.beh = Some(beh.to_string());
            s.fight = Some(fight);
        }
        m_get(&measure(&[lf], None, 0.0, 1e9, None), "stand20_pct").unwrap_or(f64::NAN)
    };
    let g0 = b9("travel", false, &|_| (0.0, 0.0));
    let g1 = b9("guard", false, &|_| (0.0, 0.0));
    let g2 = b9("travel", true, &|_| (0.0, 0.0));
    let g3 = b9("travel", false, &f_run);
    let good = (g0, g1, g2, g3) == (100.0, 0.0, 0.0, 0.0);
    ok &= good;
    out.push_str(&format!(
        "{} B9 unexplained standing: idle traveller {g0:.0} %, guard {g1:.0} %, fighter {g2:.0} %, runner {g3:.0} % (want 100, 0, 0, 0)\n",
        if good { "ok " } else { "BAD" }
    ));

    (out, ok)
}

pub fn snapshot(path: &Path, unit: Option<i64>) -> Result<String> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let d: Value = serde_json::from_str(&text)?;
    let hdr = d.get("header").and_then(|v| v.as_object());
    let fmt_opt = |k: &str| -> String {
        match hdr.and_then(|h| h.get(k)) {
            None | Some(Value::Null) => "None".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
        }
    };
    let mut out = format!(
        "snapshot {}: commit {} seed {} tick {}\n",
        path.display(),
        fmt_opt("commit"),
        fmt_opt("seed"),
        fmt_opt("tick")
    );
    let mut rows: Vec<(usize, i64, usize, f64, f64)> = Vec::new();
    if let Some(trails) = d.get("trails").and_then(|v| v.as_array()) {
        for t in trails {
            let Some(pts_arr) = t.get("pts").and_then(|v| v.as_array()) else {
                continue;
            };
            let pts: Vec<(f64, f64)> = pts_arr
                .iter()
                .filter_map(|p| {
                    let a = p.as_array()?;
                    Some((a.first()?.as_f64()?, a.last()?.as_f64()?))
                })
                .collect();
            if pts.len() < 2 {
                continue;
            }
            let (path_m, net, rev) = window_stats(&pts);
            let uid = t.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            rows.push((rev, uid, pts.len(), path_m, net));
        }
    }
    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.total_cmp(&a.3))
            .then_with(|| b.4.total_cmp(&a.4))
    });
    for (rev, uid, n, path_m, net) in rows {
        if unit.is_none() || unit == Some(uid) {
            let pin = net < STAY_NET && (rev > PIN_REV || path_m > PIN_PATH);
            out.push_str(&format!(
                "  unit {uid:3}: {n} points, path {path_m:5.1} m, net {net:5.1} m, reversals {rev:2}{}\n",
                if pin { "  PINBALL" } else { "" }
            ));
        }
    }
    Ok(out)
}

fn measures_to_json(m: &Measures) -> Value {
    let mut obj = Map::new();
    for (k, v) in m {
        let jv = if v.is_finite() {
            Number::from_f64(*v)
                .map(Value::Number)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        obj.insert(k.clone(), jv);
    }
    Value::Object(obj)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut port: Vec<String> = Vec::new();
    let mut ps2_path: Option<String> = None;
    let mut ps2_format = "bf2".to_string();
    let mut ps2_note = String::new();
    let mut name_arg = String::new();
    let mut t_from = 0.0f64;
    let mut t_to = 1e9f64;
    let mut ps2_from: Option<f64> = None;
    let mut ps2_json: Option<String> = None;
    let mut md_out: Option<String> = None;
    let mut json_out: Option<String> = None;
    let mut heat_out: Option<String> = None;
    let mut snapshot_path: Option<String> = None;
    let mut unit_arg: Option<i64> = None;
    let mut do_selftest = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask fidelity bot-quality [--port CSV...] [--ps2 FILE] [--ps2-format bf2|bf1] [--name MAP] [--from S] [--to S] [--md FILE] [--json FILE] [--heat PNG] [--snapshot JSON] [--unit N] [--selftest]"
                );
                return Ok(0);
            }
            "--selftest" => {
                do_selftest = true;
                i += 1;
            }
            "--port" => {
                i += 1;
                while i < args.len() && !args[i].starts_with("--") {
                    port.push(args[i].clone());
                    i += 1;
                }
            }
            "--ps2" => {
                ps2_path = Some(args.get(i + 1).context("--ps2 needs value")?.clone());
                i += 2;
            }
            "--ps2-format" => {
                ps2_format = args.get(i + 1).context("--ps2-format needs value")?.clone();
                i += 2;
            }
            "--ps2-note" => {
                ps2_note = args.get(i + 1).context("--ps2-note needs value")?.clone();
                i += 2;
            }
            "--name" => {
                name_arg = args.get(i + 1).context("--name needs value")?.clone();
                i += 2;
            }
            "--from" => {
                t_from = args.get(i + 1).context("--from needs value")?.parse()?;
                i += 2;
            }
            "--to" => {
                t_to = args.get(i + 1).context("--to needs value")?.parse()?;
                i += 2;
            }
            "--ps2-from" => {
                ps2_from = Some(args.get(i + 1).context("--ps2-from needs value")?.parse()?);
                i += 2;
            }
            "--ps2-json" => {
                ps2_json = Some(args.get(i + 1).context("--ps2-json needs value")?.clone());
                i += 2;
            }
            "--md" => {
                md_out = Some(args.get(i + 1).context("--md needs value")?.clone());
                i += 2;
            }
            "--json" => {
                json_out = Some(args.get(i + 1).context("--json needs value")?.clone());
                i += 2;
            }
            "--heat" => {
                heat_out = Some(args.get(i + 1).context("--heat needs value")?.clone());
                i += 2;
            }
            "--snapshot" => {
                snapshot_path = Some(args.get(i + 1).context("--snapshot needs value")?.clone());
                i += 2;
            }
            "--unit" => {
                unit_arg = Some(args.get(i + 1).context("--unit needs value")?.parse()?);
                i += 2;
            }
            other => {
                return util::usage(format!("unrecognized argument: {other}"));
            }
        }
    }

    if do_selftest {
        let (out, ok) = selftest();
        print!("{out}");
        return Ok(if ok { 0 } else { 1 });
    }
    if let Some(sp) = snapshot_path {
        print!("{}", snapshot(Path::new(&sp), unit_arg)?);
        return Ok(0);
    }

    let mut ps2_measures: Option<Measures> = None;
    let mut ps2_map: Option<HashMap<String, f64>> = None;
    let mut ps2h = HeatData::default();
    if let Some(ref p) = ps2_path {
        let lives = if ps2_format == "bf2" {
            load_ps2_bf2(Path::new(p))?
        } else {
            load_ps2_bf1(Path::new(p))?
        };
        let m = measure(
            &lives,
            None,
            ps2_from.unwrap_or(t_from),
            t_to,
            Some(&mut ps2h),
        );
        let map: HashMap<String, f64> = m.iter().cloned().collect();
        ps2_measures = Some(m);
        ps2_map = Some(map);
    }

    let mut ports: Vec<Measures> = Vec::new();
    let mut porth = HeatData::default();
    for (idx, p) in port.iter().enumerate() {
        let ev_path = PathBuf::from(format!("{}.ev.csv", p.trim_end_matches(".csv")));
        let lives = load_port(Path::new(p))?;
        let evs = load_events(Some(&ev_path))?;
        let h = if idx == 0 { Some(&mut porth) } else { None };
        ports.push(measure(&lives, Some(&evs), t_from, t_to, h));
    }

    let name = if !name_arg.is_empty() {
        name_arg
    } else if let Some(first) = port.first() {
        Path::new(first)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .rsplit_once("_s")
            .map(|(a, _)| a)
            .unwrap_or("")
            .to_string()
    } else {
        ps2_path
            .as_deref()
            .and_then(|p| Path::new(p).file_name().and_then(|s| s.to_str()))
            .unwrap_or("")
            .to_string()
    };
    let note = if !ps2_note.is_empty() {
        ps2_note
    } else if let Some(ref m) = ps2_measures {
        format!(
            "{:.0} s, {:.0} lives.",
            m_get(m, "span_s").unwrap_or(0.0),
            m_get(m, "lives").unwrap_or(0.0)
        )
    } else {
        String::new()
    };

    let text = table(&name, ps2_map.as_ref(), &ports, &note);
    if let Some(ref md) = md_out {
        fs::write(md, &text)?;
    } else {
        println!("{text}");
    }

    if let (Some(pj), Some(pm)) = (ps2_json, ps2_measures.as_ref()) {
        let mut base: Map<String, Value> = fs::read_to_string(&pj)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let mut mobj = Map::new();
        for (k, v) in pm {
            if !v.is_nan() {
                if let Some(n) = Number::from_f64(*v) {
                    mobj.insert(k.clone(), Value::Number(n));
                }
            }
        }
        let mut entry = Map::new();
        entry.insert("measures".into(), Value::Object(mobj));
        entry.insert("note".into(), Value::String(note.clone()));
        entry.insert(
            "source".into(),
            Value::String(ps2_path.clone().unwrap_or_default()),
        );
        base.insert(name.clone(), Value::Object(entry));
        fs::write(&pj, format!("{}\n", serde_json::to_string_pretty(&base)?))?;
    }

    if let Some(ref jo) = json_out {
        let mut root = Map::new();
        root.insert("name".into(), Value::String(name.clone()));
        root.insert(
            "ps2".into(),
            ps2_measures
                .as_ref()
                .map(measures_to_json)
                .unwrap_or(Value::Null),
        );
        root.insert(
            "port".into(),
            Value::Array(ports.iter().map(measures_to_json).collect()),
        );
        fs::write(jo, serde_json::to_string_pretty(&root)?)?;
    }

    if let Some(ref ho) = heat_out {
        let ps2_ref = if ps2_path.is_some() {
            Some(&ps2h)
        } else {
            None
        };
        let port_ref = if !port.is_empty() { Some(&porth) } else { None };
        write_heat(Path::new(ho), ps2_ref, port_ref)?;
    }
    Ok(0)
}
