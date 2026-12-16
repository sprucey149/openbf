//! Human-profile calibration loop and CLI dispatch.

use super::human_profile::{
    bins, compare, distance, gap, load, main_class, profile, show, summed, Profile, FIT,
};
use crate::util;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// A grid point in the order its keys were given (Python dict order).
pub type Point = Vec<(String, String)>;

fn point_set(p: &mut Point, k: &str, v: &str) {
    match p.iter_mut().find(|(pk, _)| pk == k) {
        Some(slot) => slot.1 = v.to_string(),
        None => p.push((k.to_string(), v.to_string())),
    }
}

fn proxy_spec(team: i64, strength: &str, point: &Point) -> String {
    if point.is_empty() {
        format!("{team}:{strength}")
    } else {
        let items: Vec<String> = point.iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!("{team}:{strength},{}", items.join(","))
    }
}

pub fn build_round_env(
    head: &Value,
    strength: &str,
    point: &Point,
    out_dir: &Path,
    setup: Option<&Value>,
    base_env: &HashMap<String, String>,
) -> HashMap<String, String> {
    let others: Point = point
        .iter()
        .filter(|(k, _)| k.as_str() != "class")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let team = head.get("team").and_then(|v| v.as_i64()).unwrap_or(0);
    let allies = setup
        .and_then(|s| s.get("allies"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0) as usize;
    let foes = setup
        .and_then(|s| s.get("foes"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0) as usize;
    let mut specs = vec![proxy_spec(team, strength, point)];
    for _ in 0..allies {
        specs.push(proxy_spec(team, strength, &others));
    }
    for _ in 0..foes {
        specs.push(proxy_spec(1 - team, strength, &others));
    }
    let mut env = base_env.clone();
    env.insert("SWEEP_PROXY".into(), specs.join(";"));
    env.insert(
        "SWEEP_DIFFICULTY".into(),
        head.get("difficulty")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("normal")
            .to_string(),
    );
    env.insert("SWEEP_THREADS".into(), "1".into());
    let sim_threads = base_env
        .get("OPENBF_SIM_THREADS")
        .cloned()
        .unwrap_or_else(|| "1".into());
    env.insert("OPENBF_SIM_THREADS".into(), sim_threads);
    let comb = base_env
        .get("SWEEP_COMBATANTS")
        .cloned()
        .unwrap_or_else(|| "16".into());
    env.insert("SWEEP_COMBATANTS".into(), comb);
    let mt = base_env
        .get("SWEEP_MISSION_TICKETS")
        .cloned()
        .unwrap_or_else(|| "1".into());
    env.insert("SWEEP_MISSION_TICKETS".into(), mt);
    let netplay = setup
        .and_then(|s| s.get("netplay"))
        .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0));
    env.insert(
        "SWEEP_NETPLAY".into(),
        if netplay { "1" } else { "0" }.into(),
    );
    env.insert(
        "MATCHLOG_DIR".into(),
        out_dir.to_string_lossy().into_owned(),
    );

    if let Some(pop) = setup.and_then(|s| s.get("combatants")) {
        if pop.as_str() == Some("map") {
            env.remove("SWEEP_COMBATANTS");
            env.remove("SWEEP_MISSION_TICKETS");
        } else if let Some(n) = pop.as_i64().filter(|&x| x != 0) {
            env.insert("SWEEP_COMBATANTS".into(), n.to_string());
        }
    }
    if head
        .get("mission")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .ends_with("_con_cw.ron")
    {
        env.insert("SWEEP_ERA".into(), "cw".into());
    } else {
        env.remove("SWEEP_ERA");
    }
    env
}

#[allow(clippy::too_many_arguments)]
pub fn run_round_with<F>(
    bin_path: &Path,
    head: &Value,
    strength: &str,
    point: &Point,
    seed: i64,
    out_dir: &Path,
    setup: Option<&Value>,
    ticks: i64,
    base_env: &HashMap<String, String>,
    mut exec: F,
) -> Option<PathBuf>
where
    F: FnMut(&[String], &HashMap<String, String>),
{
    let env = build_round_env(head, strength, point, out_dir, setup, base_env);
    let map = head.get("map").and_then(|v| v.as_str()).unwrap_or("");
    let cmd = vec![
        "timeout".to_string(),
        "900".to_string(),
        bin_path.to_string_lossy().into_owned(),
        ticks.to_string(),
        seed.to_string(),
        map.to_string(),
    ];
    exec(&cmd, &env);
    let f = out_dir.join(format!("{map}_s{seed}.jsonl"));
    if f.exists() {
        Some(f)
    } else {
        None
    }
}

fn fmt_sig3(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    let ax = x.abs();
    let exp = ax.log10().floor() as i32;
    if (-4..3).contains(&exp) {
        let dec = (2 - exp).max(0) as usize;
        let s = format!("{x:.*}", dec);
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    } else {
        format!("{x:.2e}")
    }
}

fn fmt_point(pt: &Point) -> String {
    if pt.is_empty() {
        return "profile as is".to_string();
    }
    let items: Vec<String> = pt
        .iter()
        .map(|(k, v)| format!("{}: {}", util::quote_repr(k), util::quote_repr(v)))
        .collect();
    format!("{{{}}}", items.join(", "))
}

struct CalibrateOpts {
    human: Vec<String>,
    seeds: i64,
    first_seed: i64,
    grid: Vec<String>,
    strength: String,
    bin: Option<String>,
    keep: Option<String>,
    tol: f64,
    fit: Option<String>,
    setup: Option<String>,
    mirror_class: bool,
    jobs: usize,
    allow_cheats: bool,
    skip_heroes: bool,
}

fn calibrate(opts: CalibrateOpts) -> Result<()> {
    let engine = util::repo_root().join("engine");
    let setups: Value = match &opts.setup {
        Some(p) => serde_json::from_str(&fs::read_to_string(p)?)?,
        None => Value::Object(serde_json::Map::new()),
    };
    let mut logs = Vec::new();
    for path in &opts.human {
        let (head, rows, end) = load(Path::new(path), opts.allow_cheats)?;
        let mc = if opts.mirror_class {
            main_class(&head, &rows, &end)
        } else {
            None
        };
        let fname = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let setup = setups.get(fname).cloned();
        logs.push((path.clone(), head, mc, setup));
    }
    let ht = summed(&opts.human, opts.allow_cheats, opts.skip_heroes)?;
    let hp = profile(&ht);
    let fit: Vec<String> = match &opts.fit {
        Some(s) => s.split(',').map(|x| x.to_string()).collect(),
        None => FIT.iter().map(|s| s.to_string()).collect(),
    };
    let fit_refs: Vec<&str> = fit.iter().map(|s| s.as_str()).collect();
    let mut grid: Vec<Point> = vec![Vec::new()];
    for g in &opts.grid {
        let Some((k, vs)) = g.split_once('=') else {
            bail!("bad --grid entry (expected k=v1,v2): {g}");
        };
        let mut next = Vec::new();
        for p in &grid {
            for v in vs.split(',') {
                let mut np = p.clone();
                point_set(&mut np, k, v);
                next.push(np);
            }
        }
        grid = next;
    }
    let bin_path = match &opts.bin {
        Some(b) => PathBuf::from(b),
        None => engine.join("target/release/examples/round_to_outcome"),
    };
    if !bin_path.exists() {
        bail!(
            "{}: build it first (cargo build --release -p game --example round_to_outcome)",
            bin_path.display()
        );
    }
    let keep = match &opts.keep {
        Some(k) => PathBuf::from(k),
        None => std::env::temp_dir().join(format!("dprx_cal_{}", std::process::id())),
    };
    fs::create_dir_all(&keep)?;
    let maps: BTreeSet<(String, String)> = logs
        .iter()
        .map(|(_, h, _, _)| {
            (
                h.get("map")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                h.get("difficulty")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    let fit_summary: Vec<String> = fit_refs
        .iter()
        .map(|k| format!("{k} {}", fmt_sig3(hp.get_f64(k))))
        .collect();
    println!(
        "human ({} logs, {:.0} min, {} map/tier pairs): {}",
        logs.len(),
        hp.minutes,
        maps.len(),
        fit_summary.join("  ")
    );
    let base_env: HashMap<String, String> = std::env::vars().collect();
    let mut ranked: Vec<(f64, Point, Profile)> = Vec::new();
    for point in grid {
        let label = if point.is_empty() {
            "default".to_string()
        } else {
            point
                .iter()
                .map(|(k, v)| format!("{k}{v}"))
                .collect::<Vec<_>>()
                .join("_")
        };
        let d = keep.join(&label);
        let mut jobs_list = Vec::new();
        for (n, (path, head, cls, setup)) in logs.iter().enumerate() {
            let mut pt = point.clone();
            if let Some(c) = cls {
                if !pt.iter().any(|(k, _)| k == "class") {
                    pt.push(("class".into(), c.to_string()));
                }
            }
            let stem = Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("log");
            for seed in opts.first_seed..(opts.first_seed + opts.seeds) {
                let out_dir = d.join(format!("{n:02}_{stem}"));
                fs::create_dir_all(&out_dir)?;
                jobs_list.push((head.clone(), pt.clone(), seed, out_dir, setup.clone()));
            }
        }
        let total_jobs = jobs_list.len();
        let queue = Arc::new(Mutex::new(jobs_list.into_iter()));
        let files = Arc::new(Mutex::new(Vec::<String>::new()));
        std::thread::scope(|s| {
            for _ in 0..opts.jobs.max(1) {
                let queue = Arc::clone(&queue);
                let files = Arc::clone(&files);
                let bin_path = &bin_path;
                let engine = &engine;
                let strength = &opts.strength;
                let base_env = &base_env;
                s.spawn(move || loop {
                    let item = { queue.lock().unwrap().next() };
                    let Some((head, pt, seed, out_dir, setup)) = item else {
                        break;
                    };
                    let f = run_round_with(
                        bin_path,
                        &head,
                        strength,
                        &pt,
                        seed,
                        &out_dir,
                        setup.as_ref(),
                        60000,
                        base_env,
                        |cmd, env| {
                            let _ = Command::new(&cmd[0])
                                .args(&cmd[1..])
                                .current_dir(engine)
                                .env_clear()
                                .envs(env)
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                        },
                    );
                    if let Some(p) = f {
                        files.lock().unwrap().push(p.to_string_lossy().into_owned());
                    }
                });
            }
        });
        let files = files.lock().unwrap().clone();
        if files.is_empty() {
            println!("  {}: no log written", fmt_point(&point));
            continue;
        }
        let pt_tally = summed(&files, true, false)?;
        let pp = profile(&pt_tally);
        let dist = distance(&hp, &pp, &fit_refs);
        let psum: Vec<String> = fit_refs
            .iter()
            .map(|k| format!("{k} {}", fmt_sig3(pp.get_f64(k))))
            .collect();
        println!(
            "  {}: {}/{total_jobs} rounds, distance {dist:.3}  {}",
            fmt_point(&point),
            files.len(),
            psum.join("  ")
        );
        ranked.push((dist, point, pp));
    }
    if ranked.is_empty() {
        bail!("no point played");
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (dist, point, pp) = &ranked[0];
    let gaps: Vec<f64> = fit_refs
        .iter()
        .map(|k| gap(hp.get_f64(k), pp.get_f64(k)).abs())
        .filter(|g| !g.is_nan())
        .collect();
    let worst = gaps.into_iter().reduce(f64::max).unwrap_or(f64::NAN);
    println!(
        "best: {}  distance {dist:.3}, largest fit gap {:.0} % ({} the {:.0} % tolerance)",
        fmt_point(point),
        100.0 * worst,
        if worst <= opts.tol {
            "within"
        } else {
            "OUTSIDE"
        },
        100.0 * opts.tol
    );
    for &k in &fit_refs {
        let g = gap(hp.get_f64(k), pp.get_f64(k));
        println!(
            "  {k:<13} human {}  proxy {}  gap {:+.0} %",
            fmt_sig3(hp.get_f64(k)),
            fmt_sig3(pp.get_f64(k)),
            100.0 * g
        );
    }
    println!(
        "set these in Strength::Good's row (engine/crates/core/src/ai/proxy.rs), then drop PROVISIONAL:"
    );
    fn name_map(k: &str) -> &str {
        match k {
            "skill" => "skill",
            "reaction" => "reaction_ticks",
            "view" => "view_mult",
            "circles" => "circles",
            "strafe" => "react[0]",
            "roll" => "react[1]",
            "move" => "react[2]",
            "grenade" => "grenade",
            "hand" => "hand (Some(Hand::DEFAULT) / None)",
            "hfloor" => "hand.floor",
            "hacquire" => "hand.acquire",
            "hsettle" => "hand.settle",
            "hup" => "hand.up",
            "htrack" => "hand.track",
            "hair" => "hand.air",
            "hseat" => "hand.seat",
            "head" => "headshots",
            "hunts" => "hunts",
            "class" => "class",
            "mend" => "mend",
            "picks" => "picks",
            other => other,
        }
    }
    for (k, v) in point {
        println!("  {} = {v}", name_map(k));
    }
    println!("logs kept in {}", keep.display());
    Ok(())
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("usage: cargo xtask fidelity human-profile <show|compare|bins|calibrate> [args]");
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "show" => {
            let mut logs = Vec::new();
            let mut as_json = false;
            let mut allow_cheats = false;
            let mut skip_heroes = false;
            for arg in args {
                match arg.as_str() {
                    "--json" => as_json = true,
                    "--allow-cheats" => allow_cheats = true,
                    "--skip-heroes" => skip_heroes = true,
                    s if s.starts_with("--") => {
                        return util::usage(format!("unrecognized argument: {s}"));
                    }
                    _ => logs.push(arg),
                }
            }
            if logs.is_empty() {
                return util::usage("show requires at least one LOG");
            }
            print!("{}", show(&logs, as_json, allow_cheats, skip_heroes)?);
            Ok(0)
        }
        "compare" => {
            let mut human = Vec::new();
            let mut proxy = Vec::new();
            let mut tol = 0.2f64;
            let mut allow_cheats = false;
            let mut skip_heroes = false;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--proxy" => {
                        i += 1;
                        while i < args.len() && !args[i].starts_with("--") {
                            proxy.push(args[i].clone());
                            i += 1;
                        }
                    }
                    "--tol" => {
                        if i + 1 >= args.len() {
                            return util::usage("--tol needs a value");
                        }
                        tol = args[i + 1].parse()?;
                        i += 2;
                    }
                    s if s.starts_with("--tol=") => {
                        tol = s["--tol=".len()..].parse()?;
                        i += 1;
                    }
                    "--allow-cheats" => {
                        allow_cheats = true;
                        i += 1;
                    }
                    "--skip-heroes" => {
                        skip_heroes = true;
                        i += 1;
                    }
                    s if s.starts_with("--") => {
                        return util::usage(format!("unrecognized argument: {s}"));
                    }
                    _ => {
                        human.push(args[i].clone());
                        i += 1;
                    }
                }
            }
            if human.is_empty() || proxy.is_empty() {
                return util::usage("compare requires HUMAN_LOG... --proxy LOG...");
            }
            let (out, off) = compare(&human, &proxy, tol, allow_cheats, skip_heroes)?;
            print!("{out}");
            Ok(if off > 0 { 1 } else { 0 })
        }
        "bins" => {
            let mut logs = Vec::new();
            let mut proxy = Vec::new();
            let mut i = 0;
            while i < args.len() {
                if args[i] == "--proxy" {
                    i += 1;
                    while i < args.len() && !args[i].starts_with("--") {
                        proxy.push(args[i].clone());
                        i += 1;
                    }
                } else if args[i].starts_with("--") {
                    return util::usage(format!("unrecognized argument: {}", args[i]));
                } else {
                    logs.push(args[i].clone());
                    i += 1;
                }
            }
            if logs.is_empty() {
                return util::usage("bins requires at least one LOG");
            }
            let p_ref = if proxy.is_empty() {
                None
            } else {
                Some(proxy.as_slice())
            };
            print!("{}", bins(&logs, p_ref)?);
            Ok(0)
        }
        "calibrate" => {
            let mut human = Vec::new();
            let mut seeds = 4i64;
            let mut first_seed = 1i64;
            let mut grid: Option<Vec<String>> = None;
            let mut strength = "good".to_string();
            let mut bin = None;
            let mut keep = None;
            let mut tol = 0.2f64;
            let mut fit = None;
            let mut setup = None;
            let mut mirror_class = false;
            let mut jobs = 1usize;
            let mut allow_cheats = false;
            let mut skip_heroes = false;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--seeds" => {
                        seeds = args.get(i + 1).context("--seeds needs value")?.parse()?;
                        i += 2;
                    }
                    "--first-seed" => {
                        first_seed = args
                            .get(i + 1)
                            .context("--first-seed needs value")?
                            .parse()?;
                        i += 2;
                    }
                    "--grid" => {
                        i += 1;
                        let mut items = Vec::new();
                        while i < args.len() && !args[i].starts_with("--") {
                            items.push(args[i].clone());
                            i += 1;
                        }
                        grid = Some(items);
                    }
                    "--strength" => {
                        strength = args.get(i + 1).context("--strength needs value")?.clone();
                        i += 2;
                    }
                    "--bin" => {
                        bin = Some(args.get(i + 1).context("--bin needs value")?.clone());
                        i += 2;
                    }
                    "--keep" => {
                        keep = Some(args.get(i + 1).context("--keep needs value")?.clone());
                        i += 2;
                    }
                    "--tol" => {
                        tol = args.get(i + 1).context("--tol needs value")?.parse()?;
                        i += 2;
                    }
                    "--fit" => {
                        fit = Some(args.get(i + 1).context("--fit needs value")?.clone());
                        i += 2;
                    }
                    "--setup" => {
                        setup = Some(args.get(i + 1).context("--setup needs value")?.clone());
                        i += 2;
                    }
                    "--mirror-class" => {
                        mirror_class = true;
                        i += 1;
                    }
                    "--jobs" => {
                        jobs = args.get(i + 1).context("--jobs needs value")?.parse()?;
                        i += 2;
                    }
                    "--allow-cheats" => {
                        allow_cheats = true;
                        i += 1;
                    }
                    "--skip-heroes" => {
                        skip_heroes = true;
                        i += 1;
                    }
                    s if s.starts_with("--") => {
                        return util::usage(format!("unrecognized argument: {s}"));
                    }
                    _ => {
                        human.push(args[i].clone());
                        i += 1;
                    }
                }
            }
            if human.is_empty() {
                return util::usage("calibrate requires at least one HUMAN_LOG");
            }
            calibrate(CalibrateOpts {
                human,
                seeds,
                first_seed,
                grid: grid.unwrap_or_else(|| vec!["skill=16,18,20".into(), "reaction=6,9".into()]),
                strength,
                bin,
                keep,
                tol,
                fit,
                setup,
                mirror_class,
                jobs,
                allow_cheats,
                skip_heroes,
            })?;
            Ok(0)
        }
        _ => util::usage(format!("unknown human-profile subcommand: {sub}")),
    }
}
