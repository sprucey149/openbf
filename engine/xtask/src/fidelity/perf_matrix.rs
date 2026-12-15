//! Run the detailed bench over baked maps and table/compare what it measured.

use crate::util;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SIM_FIELDS: &[&str] = &[
    "initial_hash",
    "sim_hash",
    "tick_hashes",
    "camera_samples",
    "nav_floors",
    "nav_unwalkable",
    "nav_trapped",
    "kill_floor",
    "alive_after_sim",
    "initial_alive",
    "final_hash",
];

#[derive(Clone, Debug, Default)]
struct Stats {
    mean: Option<f64>,
    p99: Option<f64>,
    max: Option<f64>,
}

#[derive(Clone, Debug)]
struct RunSummary {
    load_ms: Option<f64>,
    setup_ms: Option<f64>,
    upload_ms: Option<f64>,
    peak_mb: f64,
    alive: Option<Value>,
    gpu_mb: f64,
    tick_cpu_ms: Stats,
    tick_instr: Stats,
    tick_allocs: Stats,
    submit_ms: Option<Stats>,
    submit_instr: Option<Stats>,
    submit_allocs: Option<Stats>,
    update_instr: Option<Stats>,
    gpu_ms: Option<Stats>,
    wall_ms: Option<Stats>,
    draws: Option<f64>,
}

fn maps(assets: &Path, only: &str) -> Result<Vec<String>> {
    if !only.is_empty() {
        return Ok(only.split(',').map(|s| s.to_string()).collect());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(assets).with_context(|| format!("reading {}", assets.display()))? {
        let entry = entry?;
        let p = entry.path();
        if p.join("manifest.ron").exists() || p.join("manifest.json").exists() {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                out.push(name.to_string());
            }
        }
    }
    out.sort();
    Ok(out)
}

struct RunOpts {
    bin: String,
    out: PathBuf,
    assets: PathBuf,
    maps: String,
    adapters: String,
    cams: String,
    per_side: i64,
    seed: i64,
    ticks: i64,
    warm_ticks: i64,
    frames: i64,
    size: String,
    cores: String,
    again: bool,
}

fn bench(
    opts: &RunOpts,
    m: &str,
    name: &str,
    extra: &[String],
    env_extra: &[(&str, &str)],
) -> Result<()> {
    let out = opts.out.join(format!("{m}.{name}.json"));
    if out.exists() && !opts.again {
        return Ok(());
    }
    let mut base_args = vec![
        "-c".to_string(),
        opts.cores.clone(),
        opts.bin.clone(),
        "--map".to_string(),
        opts.assets.join(m).to_string_lossy().into_owned(),
        "--bench".to_string(),
        "--seed".to_string(),
        opts.seed.to_string(),
        "--ai".to_string(),
        opts.per_side.to_string(),
        "--ai-cap".to_string(),
        (opts.per_side * 2).to_string(),
    ];
    base_args.extend(extra.iter().cloned());

    let mut last_stderr = String::new();
    for with_total in [true, false] {
        let mut cmd = Command::new("taskset");
        cmd.args(&base_args);
        cmd.env("OPENBF_BENCH_DETAIL", &out);
        for (k, v) in env_extra {
            cmd.env(k, v);
        }
        if with_total {
            cmd.env("OPENBF_BENCH_TOTAL_PER_SIDE", "1");
        } else {
            cmd.env_remove("OPENBF_BENCH_TOTAL_PER_SIDE");
        }
        let output = cmd.output().context("running taskset bench")?;
        if output.status.success() {
            if with_total {
                println!("{m} {name} ok");
            } else {
                println!("{m} {name} ok (opening population below the request)");
            }
            return Ok(());
        }
        last_stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    }
    let tail: String = last_stderr
        .chars()
        .rev()
        .take(300)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    println!("{m} {name} FAILED {tail}");
    Ok(())
}

fn cmd_run(opts: RunOpts) -> Result<()> {
    fs::create_dir_all(&opts.out)?;
    let cams: Vec<&str> = opts.cams.split(',').collect();
    for m in maps(&opts.assets, &opts.maps)? {
        bench(
            &opts,
            &m,
            "sim",
            &[
                "--bench-ticks".into(),
                opts.ticks.to_string(),
                "--bench-frames".into(),
                "0".into(),
            ],
            &[],
        )?;
        for adapter in opts.adapters.split(',') {
            for (cam, flag) in [("eye", Some("--bench-player-cam")), ("overview", None)] {
                if cams.contains(&cam) {
                    let mut extra = vec![
                        "--bench-ticks".into(),
                        opts.warm_ticks.to_string(),
                        "--bench-frames".into(),
                        opts.frames.to_string(),
                        "--size".into(),
                        opts.size.clone(),
                    ];
                    if let Some(f) = flag {
                        extra.push(f.into());
                    }
                    bench(
                        &opts,
                        &m,
                        &format!("{adapter}.{cam}"),
                        &extra,
                        &[("OPENBF_ADAPTER", adapter), ("OPENBF_GPU_TIMING", "1")],
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn pct(values: &[Option<f64>], q: f64) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().flatten().collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let idx = ((q * v.len() as f64 + 0.999999) as isize - 1).clamp(0, (v.len() - 1) as isize);
    Some(v[idx as usize])
}

fn mean(values: &[Option<f64>]) -> Option<f64> {
    let v: Vec<f64> = values.iter().copied().flatten().collect();
    if v.is_empty() {
        None
    } else {
        Some(v.iter().sum::<f64>() / v.len() as f64)
    }
}

fn calc_stats(values: &[Option<f64>]) -> Stats {
    Stats {
        mean: mean(values),
        p99: pct(values, 0.99),
        max: pct(values, 1.0),
    }
}

fn load_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

fn as_opt_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(|x| x.as_f64())
}

fn summarize(dir: &Path) -> Result<BTreeMap<String, BTreeMap<String, RunSummary>>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();

    let mut out: BTreeMap<String, BTreeMap<String, RunSummary>> = BTreeMap::new();
    for path in paths {
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem = &fname[..fname.len() - 5];
        let Some((m, name)) = stem.split_once('.') else {
            continue;
        };
        let r = load_json(&path)?;
        let peak_kb = r
            .get("memory_end_kb")
            .and_then(|x| x.get("peak"))
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0);
        let gpu_bytes: f64 = r
            .get("load_objects")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|o| o.get("bytes").and_then(|b| b.as_f64()).unwrap_or(0.0))
                    .sum()
            })
            .unwrap_or(0.0);
        let ticks = r
            .get("ticks")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        let tick_col = |k: &str| -> Stats {
            let vals: Vec<Option<f64>> = ticks.iter().map(|t| as_opt_f64(t.get(k))).collect();
            calc_stats(&vals)
        };
        let frames_all = r
            .get("frames")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        let frames = if frames_all.len() > 2 {
            &frames_all[2..]
        } else {
            &[]
        };
        let (submit_ms, submit_instr, submit_allocs, update_instr, gpu_ms, wall_ms, draws) =
            if !frames.is_empty() {
                let nested = |outer: &str, inner: &str| -> Stats {
                    let vals: Vec<Option<f64>> = frames
                        .iter()
                        .map(|f| as_opt_f64(f.get(outer).and_then(|o| o.get(inner))))
                        .collect();
                    calc_stats(&vals)
                };
                let gpu_vals: Vec<Option<f64>> = frames
                    .iter()
                    .map(|f| {
                        let s: f64 = f
                            .get("gpu_ms")
                            .and_then(|g| g.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .map(|x| {
                                        x.as_array()
                                            .and_then(|a| a.get(1))
                                            .and_then(|v| v.as_f64())
                                            .unwrap_or(0.0)
                                    })
                                    .sum()
                            })
                            .unwrap_or(0.0);
                        if s != 0.0 {
                            Some(s)
                        } else {
                            None
                        }
                    })
                    .collect();
                let wall_vals: Vec<Option<f64>> = frames
                    .iter()
                    .map(|f| as_opt_f64(f.get("wall_ms")))
                    .collect();
                let draw_vals: Vec<Option<f64>> = frames
                    .iter()
                    .map(|f| as_opt_f64(f.get("draw_calls")))
                    .collect();
                (
                    Some(nested("submit", "cpu_ms")),
                    Some(nested("submit", "instr")),
                    Some(nested("submit", "allocs")),
                    Some(nested("update", "instr")),
                    Some(calc_stats(&gpu_vals)),
                    Some(calc_stats(&wall_vals)),
                    mean(&draw_vals),
                )
            } else {
                (None, None, None, None, None, None, None)
            };

        let summary = RunSummary {
            load_ms: as_opt_f64(r.get("load_ms")),
            setup_ms: as_opt_f64(r.get("setup_ms")),
            upload_ms: as_opt_f64(r.get("upload_ms")),
            peak_mb: peak_kb / 1024.0,
            alive: r.get("initial_alive").cloned(),
            gpu_mb: gpu_bytes / 1_048_576.0,
            tick_cpu_ms: tick_col("cpu_ms"),
            tick_instr: tick_col("instr"),
            tick_allocs: tick_col("allocs"),
            submit_ms,
            submit_instr,
            submit_allocs,
            update_instr,
            gpu_ms,
            wall_ms,
            draws,
        };
        out.entry(m.to_string())
            .or_default()
            .insert(name.to_string(), summary);
    }
    Ok(out)
}

fn fmt_val(x: Option<f64>, scale: f64, digits: usize) -> String {
    match x {
        None => "-".to_string(),
        Some(v) => format!("{:.*}", digits, v / scale),
    }
}

fn fmt_alive(v: &Option<Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Array(arr)) => {
            let items: Vec<String> = arr.iter().map(|x| x.to_string()).collect();
            format!("[{}]", items.join(", "))
        }
        Some(other) => other.to_string(),
    }
}

fn sim_row(m: &str, s: &RunSummary) -> String {
    let t = &s.tick_cpu_ms;
    let i = &s.tick_instr;
    let a = &s.tick_allocs;
    format!(
        "| {m} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.0} |",
        fmt_alive(&s.alive),
        fmt_val(s.load_ms, 1.0, 0),
        fmt_val(s.setup_ms, 1.0, 0),
        fmt_val(t.mean, 1.0, 2),
        fmt_val(t.p99, 1.0, 2),
        fmt_val(t.max, 1.0, 2),
        fmt_val(i.mean, 1e6, 1),
        fmt_val(i.max, 1e6, 1),
        fmt_val(a.mean, 1.0, 1),
        fmt_val(a.max, 1.0, 0),
        s.peak_mb
    )
}

fn frame_row(m: &str, name: &str, s: &RunSummary) -> String {
    let c = s.submit_ms.as_ref().unwrap();
    let i = s.submit_instr.as_ref().unwrap();
    let g = s.gpu_ms.as_ref().unwrap();
    let w = s.wall_ms.as_ref().unwrap();
    let a = s.submit_allocs.as_ref().unwrap();
    format!(
        "| {m} | {name} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.0} | {:.0} |",
        fmt_val(s.draws, 1.0, 0),
        fmt_val(c.mean, 1.0, 2),
        fmt_val(c.max, 1.0, 2),
        fmt_val(i.mean, 1e6, 1),
        fmt_val(i.max, 1e6, 1),
        fmt_val(a.mean, 1.0, 0),
        fmt_val(g.mean, 1.0, 2),
        fmt_val(g.p99, 1.0, 2),
        fmt_val(g.max, 1.0, 2),
        fmt_val(w.p99, 1.0, 2),
        fmt_val(w.max, 1.0, 2),
        fmt_val(s.upload_ms, 1.0, 0),
        s.gpu_mb,
        s.peak_mb
    )
}

pub fn format_table(dir: &Path) -> Result<String> {
    let data = summarize(dir)?;
    let mut out = String::new();
    out.push_str("| Map | Alive | Load ms | Setup ms | Tick CPU mean | p99 | max | M instr mean | max | Allocs/tick mean | max | Peak MB |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for (m, runs) in &data {
        if let Some(sim) = runs.get("sim") {
            out.push_str(&sim_row(m, sim));
            out.push('\n');
        }
    }
    out.push('\n');
    out.push_str("| Map | Run | Draws | Submit CPU mean | max | M instr mean | max | Allocs/frame | GPU mean | p99 | max | Wall p99 | max | Upload ms | GPU MB made | Peak MB |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for (m, runs) in &data {
        for (name, s) in runs {
            if name != "sim" && s.submit_ms.is_some() {
                out.push_str(&frame_row(m, name, s));
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn change(a: Option<f64>, b: Option<f64>) -> String {
    match (a, b) {
        (Some(av), Some(bv)) if av != 0.0 => format!("{:+.1}%", (bv - av) / av * 100.0),
        _ => "-".to_string(),
    }
}

pub fn format_compare(before_dir: &Path, after_dir: &Path) -> Result<String> {
    let before = summarize(before_dir)?;
    let after = summarize(after_dir)?;
    let mut paths: Vec<PathBuf> = fs::read_dir(before_dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();

    let mut out = String::new();
    let mut moved = 0usize;
    let mut checked = 0usize;
    let mut cache_a: HashMap<PathBuf, Value> = HashMap::new();
    for path in paths {
        let Some(fname) = path.file_name() else {
            continue;
        };
        let other = after_dir.join(fname);
        if !other.exists() {
            continue;
        }
        let a = load_json(&path)?;
        let b = load_json(&other)?;
        checked += 1;
        for &k in SIM_FIELDS {
            if a.get(k) != b.get(k) {
                moved += 1;
                out.push_str(&format!("SIM MOVED {}: {k}\n", fname.to_string_lossy()));
            }
        }
        cache_a.insert(path, a);
    }
    let _ = cache_a;
    out.push_str(&format!(
        "sim fields compared on {checked} runs: {moved} differ\n\n"
    ));
    out.push_str("| Map | Tick instr mean | Tick instr max | Tick CPU max | Allocs/tick mean | Load+setup ms | Peak MB |\n");
    out.push_str("|---|---|---|---|---|---|---|\n");
    for (m, bruns) in &before {
        if let (Some(a), Some(b)) = (bruns.get("sim"), after.get(m).and_then(|r| r.get("sim"))) {
            let a_ls = a.load_ms.unwrap_or(0.0) + a.setup_ms.unwrap_or(0.0);
            let b_ls = b.load_ms.unwrap_or(0.0) + b.setup_ms.unwrap_or(0.0);
            out.push_str(&format!(
                "| {m} | {} -> {} ({}) | {} -> {} | {} -> {} | {} -> {} | {} -> {} | {:.0} -> {:.0} |\n",
                fmt_val(a.tick_instr.mean, 1e6, 1),
                fmt_val(b.tick_instr.mean, 1e6, 1),
                change(a.tick_instr.mean, b.tick_instr.mean),
                fmt_val(a.tick_instr.max, 1e6, 1),
                fmt_val(b.tick_instr.max, 1e6, 1),
                fmt_val(a.tick_cpu_ms.max, 1.0, 2),
                fmt_val(b.tick_cpu_ms.max, 1.0, 2),
                fmt_val(a.tick_allocs.mean, 1.0, 1),
                fmt_val(b.tick_allocs.mean, 1.0, 1),
                fmt_val(Some(a_ls), 1.0, 0),
                fmt_val(Some(b_ls), 1.0, 0),
                a.peak_mb,
                b.peak_mb
            ));
        }
    }
    out.push('\n');
    out.push_str("| Map | Run | Submit M instr mean | max | Update M instr mean | Submit CPU p99 | GPU mean | GPU max | Wall max |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|\n");
    for (m, bruns) in &before {
        for (name, a) in bruns {
            if name == "sim" {
                continue;
            }
            let Some(b) = after.get(m).and_then(|r| r.get(name)) else {
                continue;
            };
            let (Some(asub), Some(bsub)) = (&a.submit_ms, &b.submit_ms) else {
                continue;
            };
            let asi = a.submit_instr.as_ref().unwrap();
            let bsi = b.submit_instr.as_ref().unwrap();
            let aui = a.update_instr.as_ref().unwrap();
            let bui = b.update_instr.as_ref().unwrap();
            let ag = a.gpu_ms.as_ref().unwrap();
            let bg = b.gpu_ms.as_ref().unwrap();
            let aw = a.wall_ms.as_ref().unwrap();
            let bw = b.wall_ms.as_ref().unwrap();
            out.push_str(&format!(
                "| {m} | {name} | {} -> {} ({}) | {} -> {} | {} -> {} ({}) | {} -> {} | {} -> {} | {} -> {} | {} -> {} |\n",
                fmt_val(asi.mean, 1e6, 1),
                fmt_val(bsi.mean, 1e6, 1),
                change(asi.mean, bsi.mean),
                fmt_val(asi.max, 1e6, 1),
                fmt_val(bsi.max, 1e6, 1),
                fmt_val(aui.mean, 1e6, 1),
                fmt_val(bui.mean, 1e6, 1),
                change(aui.mean, bui.mean),
                fmt_val(asub.p99, 1.0, 2),
                fmt_val(bsub.p99, 1.0, 2),
                fmt_val(ag.mean, 1.0, 2),
                fmt_val(bg.mean, 1.0, 2),
                fmt_val(ag.max, 1.0, 2),
                fmt_val(bg.max, 1.0, 2),
                fmt_val(aw.max, 1.0, 2),
                fmt_val(bw.max, 1.0, 2),
            ));
        }
    }
    Ok(out)
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("usage: cargo xtask fidelity perf-matrix <run|table|compare> [args]");
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "run" => {
            let mut a = util::Args::new(args);
            let Some(bin) = a.value("--bin")? else {
                return util::usage("--bin is required");
            };
            let Some(out) = a.value("--out")? else {
                return util::usage("--out is required");
            };
            let assets = PathBuf::from(
                a.value("--assets")?
                    .unwrap_or_else(|| "engine/assets_baked".into()),
            );
            let maps = a.value("--maps")?.unwrap_or_default();
            let adapters = a.value("--adapters")?.unwrap_or_else(|| "igpu,dgpu".into());
            let cams = a.value("--cams")?.unwrap_or_else(|| "eye,overview".into());
            let per_side = a.int("--per-side")?.unwrap_or(32);
            let seed = a.int("--seed")?.unwrap_or(2);
            let ticks = a.int("--ticks")?.unwrap_or(1800);
            let warm_ticks = a.int("--warm-ticks")?.unwrap_or(300);
            let frames = a.int("--frames")?.unwrap_or(240);
            let size = a.value("--size")?.unwrap_or_else(|| "1280x720".into());
            let cores = a.value("--cores")?.unwrap_or_else(|| "0-15".into());
            let _timeout = a.int("--timeout")?.unwrap_or(900);
            let again = a.flag("--again");
            a.positional(0, "")?;
            cmd_run(RunOpts {
                bin,
                out: PathBuf::from(out),
                assets,
                maps,
                adapters,
                cams,
                per_side,
                seed,
                ticks,
                warm_ticks,
                frames,
                size,
                cores,
                again,
            })?;
            Ok(0)
        }
        "table" => {
            let a = util::Args::new(args);
            let pos = a.positional(1, "DIR")?;
            print!("{}", format_table(Path::new(&pos[0]))?);
            Ok(0)
        }
        "compare" => {
            let a = util::Args::new(args);
            let pos = a.positional(2, "BEFORE AFTER")?;
            print!(
                "{}",
                format_compare(Path::new(&pos[0]), Path::new(&pos[1]))?
            );
            Ok(0)
        }
        _ => util::usage(format!("unknown perf-matrix subcommand: {sub}")),
    }
}
