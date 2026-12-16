//! Measure Instant Action match length and refit the menu's model
//! (engine/crates/ui/src/match_length.rs).

use crate::util;
use anyhow::{bail, Context, Result};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const DEFAULT_TICKS: u64 = 180_000;
pub const TEAM_AXIS: &[u32] = &[10, 25, 50, 75, 100, 150, 200];
pub const TICKET_AXIS: &[u32] = &[50, 200, 300];
pub const CHECKS: &[(u32, u32)] = &[(50, 200), (200, 50), (200, 200)];

pub fn cells() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for &t in TEAM_AXIS {
        out.push((t, 100));
    }
    for &r in TICKET_AXIS {
        out.push((100, r));
    }
    out.extend_from_slice(CHECKS);
    out
}

#[derive(Clone, Debug)]
pub struct TableEntry {
    pub map: String,
    pub cw: bool,
    pub combatants: [u32; 2],
    pub tickets: [u32; 2],
}

#[derive(Clone, Debug)]
pub struct RoundRow {
    pub map: String,
    pub era: String,
    pub team_pct: u32,
    pub ticket_pct: u32,
    pub seed: u32,
    pub proxy_side: u32,
    pub combatants: String,
    pub tickets: String,
    pub finished: u32,
    pub minutes: String,
    pub winner: String,
}

#[derive(Clone, Debug)]
pub struct CellSummary {
    pub team_pct: u32,
    pub ticket_pct: u32,
    pub rounds: usize,
    pub unfinished: usize,
    pub mean_minutes: f64,
    pub se_minutes: f64,
    pub team: f64,
    pub tickets: f64,
    pub predicted: f64,
    pub error_pct: f64,
    pub role: &'static str,
}

fn heavy_sh(root: &Path) -> Result<PathBuf> {
    let common = util::git(
        root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    )?;
    let parent = Path::new(common.trim())
        .parent()
        .context("git common dir has no parent")?;
    Ok(parent.join("scripts").join("heavy.sh"))
}

pub fn read_table(root: &Path) -> Result<Vec<TableEntry>> {
    let path = root.join("engine/crates/game/src/conquest_defaults.rs");
    let text = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let pat = Regex::new(r#"entry\("(\w+)", (true|false), \[(\d+), (\d+)\], \[(\d+), (\d+)\]\)"#)?;
    let mut rows = Vec::new();
    for caps in pat.captures_iter(&text) {
        rows.push(TableEntry {
            map: caps[1].to_string(),
            cw: &caps[2] == "true",
            combatants: [caps[3].parse()?, caps[4].parse()?],
            tickets: [caps[5].parse()?, caps[6].parse()?],
        });
    }
    if rows.len() < 2 {
        bail!("no TABLE entries found in {}", path.display());
    }
    Ok(rows)
}

pub fn team_counts(defaults: [u32; 2], pct: u32) -> [u32; 2] {
    let largest = defaults[0].max(defaults[1]).max(1);
    let pct = pct.clamp(10, 500);
    let (num, den) = if largest * pct > 3200 {
        (32, largest)
    } else {
        (pct, 100)
    };
    [
        ((defaults[0] * num + den / 2) / den).max(1),
        ((defaults[1] * num + den / 2) / den).max(1),
    ]
}

pub fn tickets(defaults: [u32; 2], pct: u32) -> [u32; 2] {
    let pct = pct.clamp(10, 500);
    [
        ((defaults[0] * pct + 50) / 100).max(1),
        ((defaults[1] * pct + 50) / 100).max(1),
    ]
}

fn build_binary(engine: &Path, heavy: Option<&Path>) -> Result<PathBuf> {
    let mut cmd = if let Some(h) = heavy {
        let mut c = Command::new("bash");
        c.arg(h).arg("cargo");
        c
    } else {
        Command::new("cargo")
    };
    let status = cmd
        .args([
            "build",
            "--release",
            "-p",
            "game",
            "--example",
            "round_to_outcome",
        ])
        .current_dir(engine)
        .status()
        .context("building round_to_outcome")?;
    if !status.success() {
        bail!("cargo build round_to_outcome failed with {status}");
    }
    Ok(engine.join("target/release/examples/round_to_outcome"))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&data);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

pub struct ExecOutput {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn parse_round_output(
    stdout: &str,
    stderr: &str,
    seed: u32,
    side: u32,
    want: [u32; 4],
    ticks_limit: u64,
) -> (bool, Option<[u32; 4]>, Option<(u32, u64)>) {
    let setup_re = Regex::new(r"setup \S+ combatants (\d+)/(\d+) tickets (\d+)/(\d+)").unwrap();
    let proxy_re = Regex::new(r"(?m)^round .* proxy (\d) good").unwrap();
    let seed_re = Regex::new(r"(?m)^round \S+ s(\d+) normal ").unwrap();
    let win_re = Regex::new(r"team (\d) wins at tick (\d+)").unwrap();
    let stop_re = Regex::new(r"NO OUTCOME in (\d+) ticks").unwrap();

    let setup = setup_re.captures(stdout).and_then(|c| {
        Some([
            c[1].parse().ok()?,
            c[2].parse().ok()?,
            c[3].parse().ok()?,
            c[4].parse().ok()?,
        ])
    });
    let proxy = proxy_re
        .captures(stderr)
        .and_then(|c| c[1].parse::<u32>().ok());
    let round_seed = seed_re
        .captures(stderr)
        .and_then(|c| c[1].parse::<u32>().ok());
    let win = win_re
        .captures(stdout)
        .and_then(|c| Some((c[1].parse::<u32>().ok()?, c[2].parse::<u64>().ok()?)));
    let stopped = stop_re
        .captures(stdout)
        .and_then(|c| c[1].parse::<u64>().ok());

    let same_limit =
        win.is_some_and(|(_, t)| t <= ticks_limit) || stopped.is_some_and(|t| t == ticks_limit);
    let ok = setup == Some(want) && proxy == Some(side) && round_seed == Some(seed) && same_limit;
    (ok, setup, win)
}

#[allow(clippy::too_many_arguments)]
pub fn play_once_with<F>(
    heavy: Option<&Path>,
    binary: &Path,
    out: &Path,
    resume: bool,
    entry: &TableEntry,
    index: usize,
    team_pct: u32,
    ticket_pct: u32,
    ticks_limit: u64,
    mut exec: F,
) -> Result<RoundRow>
where
    F: FnMut(&[String], &HashMap<String, String>) -> Result<ExecOutput>,
{
    let seed = 1 + (index % 3) as u32;
    let side = ((index / 3) % 2) as u32;
    let era = if entry.cw { "cw" } else { "gcw" };
    let name = format!("{}_{era}_t{team_pct}_r{ticket_pct}", entry.map);
    let mut env: HashMap<String, String> = std::env::vars()
        .filter(|(k, _)| {
            !k.starts_with("SWEEP_")
                && !k.starts_with("SLOT0")
                && !k.starts_with("BLACKBOX")
                && !k.starts_with("MATCHLOG")
        })
        .collect();
    env.insert("SWEEP_THREADS".into(), "1".into());
    env.insert("SWEEP_DIFFICULTY".into(), "normal".into());
    env.insert("SWEEP_PROXY".into(), format!("{side}:good"));
    env.insert("SWEEP_ERA".into(), era.into());
    env.insert("SWEEP_TEAM_PCT".into(), team_pct.to_string());
    env.insert("SWEEP_TICKET_PCT".into(), ticket_pct.to_string());
    env.insert("OPENBF_BLACKBOX".into(), "0".into());
    env.insert("OPENBF_MATCHLOG".into(), "0".into());
    env.insert("HEAVY_TIMEOUT".into(), "900".into());

    let raw_out = out.join("raw").join(format!("{name}.out"));
    let raw_err = out.join("raw").join(format!("{name}.err"));
    let tc = team_counts(entry.combatants, team_pct);
    let tk = tickets(entry.tickets, ticket_pct);
    let want = [tc[0], tc[1], tk[0], tk[1]];

    let mut ok = false;
    let mut win_match = None;

    if resume && raw_out.exists() && raw_err.exists() {
        let stdout = fs::read_to_string(&raw_out)?;
        let stderr = fs::read_to_string(&raw_err)?;
        let (parsed_ok, _, win) =
            parse_round_output(&stdout, &stderr, seed, side, want, ticks_limit);
        ok = parsed_ok;
        win_match = win;
    }

    if !ok {
        let mut cmd = Vec::new();
        if let Some(h) = heavy {
            cmd.push("bash".to_string());
            cmd.push(h.to_string_lossy().into_owned());
        }
        cmd.push(binary.to_string_lossy().into_owned());
        cmd.push(ticks_limit.to_string());
        cmd.push(seed.to_string());
        cmd.push(entry.map.clone());

        let res = exec(&cmd, &env)?;
        let stdout = res.stdout;
        let stderr = res.stderr;
        fs::write(&raw_out, &stdout)?;
        fs::write(&raw_err, &stderr)?;
        let (parsed_ok, setup, win) =
            parse_round_output(&stdout, &stderr, seed, side, want, ticks_limit);
        if res.returncode != 0 || !parsed_ok {
            bail!(
                "{name}: exit {}, setup {:?} want {:?}; see raw/{name}.*",
                res.returncode,
                setup,
                want
            );
        }
        win_match = win;
    }

    let (finished, minutes, winner) = match win_match {
        Some((w, tick)) => (1, format!("{:.4}", tick as f64 / 1800.0), w.to_string()),
        None => (0, String::new(), String::new()),
    };
    Ok(RoundRow {
        map: entry.map.clone(),
        era: era.to_string(),
        team_pct,
        ticket_pct,
        seed,
        proxy_side: side,
        combatants: format!("{}/{}", want[0], want[1]),
        tickets: format!("{}/{}", want[2], want[3]),
        finished,
        minutes,
        winner,
    })
}

fn exec_process(
    engine: &Path,
    cmd: &[String],
    env: &HashMap<String, String>,
) -> Result<ExecOutput> {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).current_dir(engine).env_clear().envs(env);
    let out = c.output().with_context(|| format!("running {}", cmd[0]))?;
    Ok(ExecOutput {
        returncode: out.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn play_round(
    engine: &Path,
    heavy: Option<&Path>,
    binary: &Path,
    out: &Path,
    resume: bool,
    entry: &TableEntry,
    index: usize,
    team_pct: u32,
    ticket_pct: u32,
    ticks_limit: u64,
) -> Result<RoundRow> {
    match play_once_with(
        heavy,
        binary,
        out,
        resume,
        entry,
        index,
        team_pct,
        ticket_pct,
        ticks_limit,
        |cmd, env| exec_process(engine, cmd, env),
    ) {
        Ok(row) => Ok(row),
        Err(e) => {
            println!("retrying once: {e}");
            play_once_with(
                heavy,
                binary,
                out,
                false,
                entry,
                index,
                team_pct,
                ticket_pct,
                ticks_limit,
                |cmd, env| exec_process(engine, cmd, env),
            )
        }
    }
}

pub fn prepare_binary(
    root: &Path,
    out: &Path,
    resume: bool,
    supplied_binary: Option<&Path>,
    in_scope: bool,
) -> Result<(Option<PathBuf>, PathBuf)> {
    let heavy = if in_scope {
        None
    } else {
        Some(heavy_sh(root)?)
    };
    fs::create_dir_all(out.join("raw"))?;
    let binary = out.join("round_to_outcome");
    let sha_file = out.join("binary_sha256.txt");
    if resume {
        if !binary.exists()
            || !sha_file.exists()
            || sha256_file(&binary)? != fs::read_to_string(&sha_file)?.trim()
        {
            bail!(
                "--resume needs the interrupted run's binary in {}; run without --resume",
                out.display()
            );
        }
    } else {
        let src = match supplied_binary {
            Some(p) => p.to_path_buf(),
            None => build_binary(&root.join("engine"), heavy.as_deref())?,
        };
        fs::copy(&src, &binary).with_context(|| format!("copying {}", src.display()))?;
        fs::write(&sha_file, format!("{}\n", sha256_file(&binary)?))?;
    }
    Ok((heavy, binary))
}

pub fn measure(
    root: &Path,
    out: &Path,
    jobs: usize,
    resume: bool,
    supplied_binary: Option<&Path>,
    in_scope: bool,
    ticks_limit: u64,
) -> Result<()> {
    let (heavy, binary) = prepare_binary(root, out, resume, supplied_binary, in_scope)?;
    let entries = read_table(root)?;
    let cell_list = cells();
    let mut work: Vec<(TableEntry, usize, u32, u32)> = Vec::new();
    for &(t, r) in &cell_list {
        for (i, e) in entries.iter().enumerate() {
            work.push((e.clone(), i, t, r));
        }
    }
    let total = work.len();
    let engine = root.join("engine");
    let queue = Arc::new(Mutex::new(work.into_iter()));
    let rows = Arc::new(Mutex::new(Vec::<RoundRow>::with_capacity(total)));
    let error = Arc::new(Mutex::new(None::<anyhow::Error>));
    let done_count = Arc::new(Mutex::new(0usize));
    let start = Instant::now();

    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            let queue = Arc::clone(&queue);
            let rows = Arc::clone(&rows);
            let error = Arc::clone(&error);
            let done_count = Arc::clone(&done_count);
            let engine = &engine;
            let heavy = heavy.as_deref();
            let binary = &binary;
            s.spawn(move || loop {
                if error.lock().unwrap().is_some() {
                    break;
                }
                let item = { queue.lock().unwrap().next() };
                let Some((e, i, t, r)) = item else {
                    break;
                };
                match play_round(engine, heavy, binary, out, resume, &e, i, t, r, ticks_limit) {
                    Ok(row) => {
                        rows.lock().unwrap().push(row);
                        let mut n = done_count.lock().unwrap();
                        *n += 1;
                        if (*n).is_multiple_of(25) || *n == total {
                            println!(
                                "{}/{total} rounds, {:.0} s",
                                *n,
                                start.elapsed().as_secs_f64()
                            );
                        }
                    }
                    Err(err) => {
                        let mut slot = error.lock().unwrap();
                        if slot.is_none() {
                            *slot = Some(err);
                        }
                        break;
                    }
                }
            });
        }
    });

    if let Some(err) = error.lock().unwrap().take() {
        return Err(err);
    }
    let mut rows = rows.lock().unwrap().clone();
    let cell_idx: HashMap<(u32, u32), usize> =
        cell_list.iter().enumerate().map(|(i, &c)| (c, i)).collect();
    rows.sort_by(|a, b| {
        cell_idx[&(a.team_pct, a.ticket_pct)]
            .cmp(&cell_idx[&(b.team_pct, b.ticket_pct)])
            .then_with(|| a.map.cmp(&b.map))
            .then_with(|| a.era.cmp(&b.era))
    });
    let mut csv = String::from(
        "map,era,team_pct,ticket_pct,seed,proxy_side,combatants,tickets,finished,minutes,winner\r\n",
    );
    for r in &rows {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\r\n",
            r.map,
            r.era,
            r.team_pct,
            r.ticket_pct,
            r.seed,
            r.proxy_side,
            r.combatants,
            r.tickets,
            r.finished,
            r.minutes,
            r.winner
        ));
    }
    fs::write(out.join("rounds.csv"), csv)?;
    fs::write(out.join("max_ticks.txt"), format!("{ticks_limit}\n"))?;
    Ok(())
}

pub fn interp(axis: &[(u32, f64)], x: u32, flat_above: bool) -> f64 {
    if flat_above && x >= axis[axis.len() - 1].0 {
        return axis[axis.len() - 1].1;
    }
    let i = if x >= axis[0].0 {
        (0..axis.len() - 1)
            .filter(|&j| axis[j].0 <= x)
            .max()
            .unwrap_or(0)
    } else {
        0
    };
    let (x0, y0) = axis[i];
    let (x1, y1) = axis[i + 1];
    let s = (y1 / y0).ln() / (x1 as f64 / x0 as f64).ln();
    y0 * (x as f64 / x0 as f64).powf(s)
}

pub fn predict(
    team_axis: &[(u32, f64)],
    ticket_axis: &[(u32, f64)],
    team_pct: u32,
    ticket_pct: u32,
) -> f64 {
    interp(team_axis, team_pct, true) * interp(ticket_axis, ticket_pct, false)
}

pub fn render(
    team_axis: &[(u32, f64)],
    ticket_axis: &[(u32, f64)],
    cells: &[CellSummary],
) -> String {
    let mut s = vec![
        "//! Generated by `cargo xtask fidelity calibrate-match-length`; do not edit by hand, re-run it."
            .to_string(),
        "//! Mean Instant Action conquest match length over every map/era default (Normal bots, one Good proxy)."
            .to_string(),
        "//! minutes = TEAM_MINUTES(team %) x TICKET_SCALE(reinforcements %), both log-log interpolated."
            .to_string(),
        String::new(),
        "/// Measured mean minutes at 100% reinforcements: (team size %, minutes).".to_string(),
        format!("pub const TEAM_MINUTES: [(u32, f32); {}] = [", team_axis.len()),
    ];
    for &(t, m) in team_axis {
        s.push(format!("    ({t}, {m:.3}),"));
    }
    s.push("];".into());
    s.push(String::new());
    s.push("/// Measured ticket means relative to 100% tickets, at 100% team size.".into());
    s.push(format!(
        "pub const TICKET_SCALE: [(u32, f32); {}] = [",
        ticket_axis.len()
    ));
    for &(r, scale) in ticket_axis {
        s.push(format!("    ({r}, {scale:.6}),"));
    }
    s.push("];".into());
    s.push(String::new());
    s.push(
        "/// Every measured cell: (team %, reinforcements %, rounds, unfinished, mean minutes)."
            .into(),
    );
    s.push(format!(
        "pub const MEASURED: [(u32, u32, u32, u32, f32); {}] = [",
        cells.len()
    ));
    for c in cells {
        s.push(format!(
            "    ({}, {}, {}, {}, {:.3}),",
            c.team_pct, c.ticket_pct, c.rounds, c.unfinished, c.mean_minutes
        ));
    }
    s.push("];".into());
    s.push(String::new());
    s.join("\n")
}

fn parse_pair_avg(s: &str) -> Result<f64> {
    let parts: Vec<f64> = s
        .split('/')
        .map(|p| p.parse::<f64>().context("parsing pair"))
        .collect::<Result<_>>()?;
    Ok(parts.iter().sum::<f64>() / 2.0)
}

pub fn fit_to(out: &Path, model_rs: &Path) -> Result<String> {
    let csv_path = out.join("rounds.csv");
    let text =
        fs::read_to_string(&csv_path).with_context(|| format!("reading {}", csv_path.display()))?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines
        .next()
        .context("empty rounds.csv")?
        .trim_end_matches('\r')
        .split(',')
        .collect();
    let col = |name: &str| -> Result<usize> {
        header
            .iter()
            .position(|&h| h == name)
            .with_context(|| format!("missing column {name} in rounds.csv"))
    };
    let i_tp = col("team_pct")?;
    let i_rp = col("ticket_pct")?;
    let i_comb = col("combatants")?;
    let i_tick = col("tickets")?;
    let i_fin = col("finished")?;
    let i_min = col("minutes")?;

    struct CsvRow {
        team_pct: u32,
        ticket_pct: u32,
        combatants: String,
        tickets: String,
        minutes: Option<f64>,
    }
    let mut rows = Vec::new();
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').collect();
        let finished = f[i_fin] == "1";
        let minutes = if finished {
            Some(f[i_min].parse::<f64>()?)
        } else {
            None
        };
        rows.push(CsvRow {
            team_pct: f[i_tp].parse()?,
            ticket_pct: f[i_rp].parse()?,
            combatants: f[i_comb].to_string(),
            tickets: f[i_tick].to_string(),
            minutes,
        });
    }

    let mut cell_rows = Vec::new();
    for (t, r) in cells() {
        let rs: Vec<&CsvRow> = rows
            .iter()
            .filter(|x| x.team_pct == t && x.ticket_pct == r)
            .collect();
        let done: Vec<f64> = rs.iter().filter_map(|x| x.minutes).collect();
        let mean = if !done.is_empty() {
            crate::json::num::fsum(done.iter().copied()) / done.len() as f64
        } else {
            f64::NAN
        };
        let sd = if done.len() > 1 {
            let var =
                crate::json::num::fsum(done.iter().map(|v| (v - mean).powi(2))) / (done.len() - 1) as f64;
            var.sqrt()
        } else {
            f64::NAN
        };
        let team = rs
            .iter()
            .map(|x| parse_pair_avg(&x.combatants))
            .collect::<Result<Vec<_>>>()
            .map(crate::json::num::fsum)?
            / rs.len() as f64;
        let tick = rs
            .iter()
            .map(|x| parse_pair_avg(&x.tickets))
            .collect::<Result<Vec<_>>>()
            .map(crate::json::num::fsum)?
            / rs.len() as f64;
        let se = if !done.is_empty() {
            sd / (done.len() as f64).sqrt()
        } else {
            f64::NAN
        };
        cell_rows.push(CellSummary {
            team_pct: t,
            ticket_pct: r,
            rounds: rs.len(),
            unfinished: rs.len() - done.len(),
            mean_minutes: mean,
            se_minutes: se,
            team,
            tickets: tick,
            predicted: 0.0,
            error_pct: 0.0,
            role: if CHECKS.contains(&(t, r)) {
                "check"
            } else {
                "fit"
            },
        });
    }

    let incomplete: Vec<(u32, u32)> = cell_rows
        .iter()
        .filter(|c| c.unfinished > 0)
        .map(|c| (c.team_pct, c.ticket_pct))
        .collect();
    if !incomplete.is_empty() {
        bail!("incomplete cells {incomplete:?}: extend --ticks and --resume before fitting a mean");
    }

    let by_key: HashMap<(u32, u32), &CellSummary> = cell_rows
        .iter()
        .map(|c| ((c.team_pct, c.ticket_pct), c))
        .collect();
    let usable = |k: (u32, u32)| by_key.get(&k).is_some_and(|c| c.unfinished == 0);
    let team_axis: Vec<(u32, f64)> = TEAM_AXIS
        .iter()
        .copied()
        .filter(|&t| usable((t, 100)))
        .map(|t| (t, by_key[&(t, 100)].mean_minutes))
        .collect();
    let base = by_key[&(100, 100)].mean_minutes;
    let mut ticket_pts = vec![100u32];
    ticket_pts.extend_from_slice(TICKET_AXIS);
    ticket_pts.sort();
    let ticket_axis: Vec<(u32, f64)> = ticket_pts
        .into_iter()
        .filter(|&r| usable((100, r)))
        .map(|r| (r, by_key[&(100, r)].mean_minutes / base))
        .collect();
    if team_axis.len() < 2 || ticket_axis.len() < 2 {
        bail!("not enough complete cells to fit both axes");
    }

    for c in &mut cell_rows {
        c.predicted = predict(&team_axis, &ticket_axis, c.team_pct, c.ticket_pct);
        c.error_pct = 100.0 * (c.predicted / c.mean_minutes - 1.0);
    }

    let mut cells_csv = String::from(
        "team_pct,ticket_pct,rounds,unfinished,mean_minutes,se_minutes,team,tickets,predicted,error_pct,role\r\n",
    );
    for c in &cell_rows {
        cells_csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\r\n",
            c.team_pct,
            c.ticket_pct,
            c.rounds,
            c.unfinished,
            crate::json::num::float_repr(c.mean_minutes),
            crate::json::num::float_repr(c.se_minutes),
            crate::json::num::float_repr(c.team),
            crate::json::num::float_repr(c.tickets),
            crate::json::num::float_repr(c.predicted),
            crate::json::num::float_repr(c.error_pct),
            c.role
        ));
    }
    fs::write(out.join("cells.csv"), cells_csv)?;
    fs::write(model_rs, render(&team_axis, &ticket_axis, &cell_rows))?;

    let sha_text = fs::read_to_string(out.join("binary_sha256.txt"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut lines = vec![
        "# Match length calibration".to_string(),
        String::new(),
        format!(
            "binary sha256 `{sha_text}`; {} rounds; model: minutes = TEAM_MINUTES(team %) x TICKET_SCALE(reinforcements %)",
            rows.len()
        ),
        String::new(),
        "| team % | reinf. % | role | rounds | unfinished | mean team | mean tickets | measured min (se) | predicted | error |"
            .to_string(),
        "|---|---|---|---|---|---|---|---|---|---|".to_string(),
    ];
    for c in &cell_rows {
        lines.push(format!(
            "| {} | {} | {} | {} | {} | {:.1} | {:.0} | {:.2} ({:.2}) | {:.2} | {:+.1}% |",
            c.team_pct,
            c.ticket_pct,
            c.role,
            c.rounds,
            c.unfinished,
            c.team,
            c.tickets,
            c.mean_minutes,
            c.se_minutes,
            c.predicted,
            c.error_pct
        ));
    }
    let report = lines.join("\n") + "\n";
    fs::write(out.join("report.md"), &report)?;
    Ok(report)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = util::Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!(
            "usage: cargo xtask fidelity calibrate-match-length [--jobs 3] [--fit-only] [--resume] [--out DIR] [--binary PATH] [--in-scope] [--ticks 180000]"
        );
        return Ok(0);
    }
    let root = util::repo_root();
    let jobs = a.int("--jobs")?.unwrap_or(3);
    let fit_only = a.flag("--fit-only");
    let resume = a.flag("--resume");
    let out = PathBuf::from(a.value("--out")?.unwrap_or_else(|| {
        root.join("engine/artifacts/match_length")
            .to_string_lossy()
            .into_owned()
    }));
    let binary = a
        .value("--binary")?
        .map(|p| fs::canonicalize(&p).unwrap_or_else(|_| PathBuf::from(p)));
    let in_scope = a.flag("--in-scope");
    let ticks = a.int("--ticks")?.unwrap_or(DEFAULT_TICKS as i64);
    a.positional(0, "")?;

    if in_scope && !(binary.is_some() || resume || fit_only) {
        return util::usage("--in-scope requires --binary (or --resume / --fit-only)");
    }
    if jobs < 1 {
        return util::usage("--jobs must be positive");
    }
    if ticks < 1 {
        return util::usage("--ticks must be positive");
    }

    if !fit_only {
        measure(
            &root,
            &out,
            jobs as usize,
            resume,
            binary.as_deref(),
            in_scope,
            ticks as u64,
        )?;
    }
    let model_rs = root.join("engine/crates/ui/src/match_length.rs");
    let report = fit_to(&out, &model_rs)?;
    print!("{report}");
    println!("wrote {}", model_rs.display());
    Ok(0)
}
