//! PS2 visual parity scoring and gate (card PARITY: cargo xtask parity ...).

pub mod png_io;

#[cfg(test)]
mod tests;

use crate::util;
use anyhow::{bail, Context, Result};
use png_io::{decode_png_rgb, encode_png_rgb, resize_lanczos, RgbImage};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const W: usize = 640;
pub const H: usize = 480;
pub const B: usize = 16;
pub const THRESHOLD: f64 = 0.5;
pub const COLS: &[&str] = &[
    "map",
    "spot",
    "bearing",
    "block",
    "dluma",
    "p99_ps2",
    "p99_port",
    "dp99",
    "eye_error_m",
];

pub const HELP: &str = "\
parity run [--maps a,b] [--tree T] [--target D] [--out DIR] [--bake DIR] [--publish] [--keep-renders]
                                                  render poses and score against stored PS2 frames
parity main                                       ensure and print main branch parity scores CSV
parity gate --tree T [--target D] --out DIR [--allow a,b] [--base CSV] [--threshold L]
                                                  run the parity gate (tree vs main)
parity compare <base.csv> <new.csv> [--maps a,b] [--allow a,b] [--threshold L]
                                                  compare two parity scores CSVs
parity scoreboard                                 print one-line parity summary from loop/parity/";

/// (x0, y0, x1, y1), exclusive ends, on the 640x480 PS2 frame.
const MASKS_BF1: &[(usize, usize, usize, usize)] = &[
    (185, 10, 455, 55),
    (0, 25, 175, 90),
    (465, 25, 640, 90),
    (270, 130, 370, 220),
    (20, 300, 190, 470),
    (200, 140, 440, 480),
];

const MASKS_BF2: &[(usize, usize, usize, usize)] = &[
    (130, 35, 215, 70),
    (400, 35, 500, 70),
    (50, 195, 120, 265),
    (480, 10, 625, 145),
    (260, 100, 380, 210),
    (0, 280, 270, 480),
    (0, 430, 520, 480),
    (230, 250, 420, 480),
];

#[derive(Clone, Debug)]
pub struct ParityPaths {
    pub repo: PathBuf,
    pub main_root: PathBuf,
    pub art: PathBuf,
    pub ref_dir: PathBuf,
    pub pub_dir: PathBuf,
    pub lock: PathBuf,
    pub gpu_lock: PathBuf,
    pub baked: PathBuf,
}

impl ParityPaths {
    pub fn default_from_repo() -> Self {
        let repo = util::repo_root();
        let main = git_main_root(&repo).unwrap_or_else(|| repo.clone());
        let art = main.join("engine/artifacts");
        Self {
            ref_dir: art.join("pcsx2/ref"),
            pub_dir: art.join("loop/parity"),
            lock: art.join("loop/ci.lock"),
            gpu_lock: art.join("loop/gpu.lock"),
            baked: main.join("engine/assets_baked"),
            art,
            main_root: main,
            repo,
        }
    }

    pub fn cache_path(&self, head: &str, bake: &str) -> PathBuf {
        self.pub_dir.join("main").join(format!("{head}_{bake}.csv"))
    }
}

/// The same directory, after resolving links.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

pub fn git_main_root(repo: &Path) -> Option<PathBuf> {
    let out = util::git(
        repo,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    )
    .ok()?;
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed).parent().map(|p| p.to_path_buf())
}

pub fn git_rev(tree: &Path, reference: &str) -> String {
    Command::new("git")
        .arg("-C")
        .arg(tree)
        .args([
            "rev-parse",
            "--verify",
            "-q",
            &format!("{reference}^{{commit}}"),
        ])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub fn git_head(tree: &Path) -> String {
    git_rev(tree, "HEAD")
}

pub struct LockGuard {
    _file: File,
}

pub fn acquire_exclusive_lock(path: &Path) -> Result<LockGuard> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("opening lock {}", path.display()))?;
    f.lock()
        .with_context(|| format!("locking {}", path.display()))?;
    Ok(LockGuard { _file: f })
}

/// Content identity of the whole shared bake: every file's relative path and bytes.
pub fn bake_fingerprint(baked: &Path) -> Result<String> {
    let mut has_manifest = false;
    let mut files: Vec<(String, PathBuf)> = Vec::new();

    fn walk(
        base: &Path,
        dir: &Path,
        has_manifest: &mut bool,
        files: &mut Vec<(String, PathBuf)>,
    ) -> Result<()> {
        let mut dirs = Vec::new();
        let mut cur_files = Vec::new();
        for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
            let entry = entry?;
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                dirs.push(path);
            } else {
                cur_files.push(path);
            }
        }
        dirs.sort();
        cur_files.sort();
        for path in cur_files {
            if path.file_name().and_then(|s| s.to_str()) == Some("manifest.ron") {
                *has_manifest = true;
            }
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            files.push((rel, path));
        }
        for sub in dirs {
            walk(base, &sub, has_manifest, files)?;
        }
        Ok(())
    }

    if baked.is_dir() {
        walk(baked, baked, &mut has_manifest, &mut files)?;
    }
    if !has_manifest {
        bail!("parity: no bake manifests under {}", baked.display());
    }

    let mut digest = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    for (rel, path) in files {
        let name = rel.as_bytes();
        digest.update((name.len() as u64).to_be_bytes());
        digest.update(name);
        let mut fh = File::open(&path).with_context(|| format!("opening {}", path.display()))?;
        let size = fh.metadata()?.len();
        digest.update(size.to_be_bytes());
        loop {
            let n = fh.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
    }
    let res = digest.finalize();
    let mut hex = String::with_capacity(64);
    for b in res {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

#[derive(Clone)]
pub struct GameMask {
    pub pix: Vec<bool>, // H * W
    pub blk: Vec<bool>, // (H / B) * (W / B)
}

impl GameMask {
    pub fn for_game(game: &str) -> Result<Self> {
        let rects = match game {
            "bf1" => MASKS_BF1,
            "bf2" => MASKS_BF2,
            _ => bail!("unknown game mask: {game}"),
        };
        let mut pix = vec![false; H * W];
        for &(x0, y0, x1, y1) in rects {
            for y in y0..y1.min(H) {
                for x in x0..x1.min(W) {
                    pix[y * W + x] = true;
                }
            }
        }
        let bw = W / B;
        let bh = H / B;
        let mut blk = vec![false; bh * bw];
        for by in 0..bh {
            for bx in 0..bw {
                let mut any = false;
                'outer: for dy in 0..B {
                    for dx in 0..B {
                        if pix[(by * B + dy) * W + (bx * B + dx)] {
                            any = true;
                            break 'outer;
                        }
                    }
                }
                blk[by * bw + bx] = any;
            }
        }
        Ok(Self { pix, blk })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PoseMetrics {
    pub block: f64,
    pub dluma: f64,
    pub p99_ps2: f64,
    pub p99_port: f64,
    pub dp99: f64,
}

fn percentile_linear(vals: &mut [f64], q: f64) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    if n == 0 {
        return f64::NAN;
    }
    let pos = (q / 100.0) * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    vals[lo] + frac * (vals[hi] - vals[lo])
}

pub fn score_images(ps2: &RgbImage, port: &RgbImage, mask: &GameMask) -> PoseMetrics {
    let a_owned;
    let a = if ps2.width == W && ps2.height == H {
        ps2
    } else {
        a_owned = resize_lanczos(ps2, W, H);
        &a_owned
    };
    let b_owned;
    let b = if port.width == W && port.height == H {
        port
    } else {
        b_owned = resize_lanczos(port, W, H);
        &b_owned
    };

    let bw = W / B;
    let bh = H / B;
    let inv_blk = 1.0 / (B * B) as f64;
    let mut block_sum = 0.0f64;
    let mut block_cnt = 0usize;

    for by in 0..bh {
        for bx in 0..bw {
            if mask.blk[by * bw + bx] {
                continue;
            }
            let mut ar = 0.0f64;
            let mut ag = 0.0f64;
            let mut ab = 0.0f64;
            let mut br = 0.0f64;
            let mut bg = 0.0f64;
            let mut bb = 0.0f64;
            for dy in 0..B {
                let row_off = (by * B + dy) * W + bx * B;
                for dx in 0..B {
                    let i = (row_off + dx) * 3;
                    ar += a.data[i] as f64;
                    ag += a.data[i + 1] as f64;
                    ab += a.data[i + 2] as f64;
                    br += b.data[i] as f64;
                    bg += b.data[i + 1] as f64;
                    bb += b.data[i + 2] as f64;
                }
            }
            let dr = (ar * inv_blk - br * inv_blk).abs();
            let dg = (ag * inv_blk - bg * inv_blk).abs();
            let db = (ab * inv_blk - bb * inv_blk).abs();
            block_sum += (dr + dg + db) / 3.0;
            block_cnt += 1;
        }
    }
    let block = block_sum / block_cnt as f64;

    let mut la = Vec::with_capacity(W * H);
    let mut lb = Vec::with_capacity(W * H);
    let mut la_sum = 0.0f64;
    let mut lb_sum = 0.0f64;
    for (i, &masked) in mask.pix.iter().enumerate().take(W * H) {
        if masked {
            continue;
        }
        let p = i * 3;
        let ya =
            a.data[p] as f64 * 0.299 + a.data[p + 1] as f64 * 0.587 + a.data[p + 2] as f64 * 0.114;
        let yb =
            b.data[p] as f64 * 0.299 + b.data[p + 1] as f64 * 0.587 + b.data[p + 2] as f64 * 0.114;
        la.push(ya);
        lb.push(yb);
        la_sum += ya;
        lb_sum += yb;
    }
    let dluma = (lb_sum / lb.len() as f64) - (la_sum / la.len() as f64);
    let p99_ps2 = percentile_linear(&mut la, 99.0);
    let p99_port = percentile_linear(&mut lb, 99.0);
    PoseMetrics {
        block,
        dluma,
        p99_ps2,
        p99_port,
        dp99: p99_port - p99_ps2,
    }
}

pub fn score_files(ps2_png: &Path, port_png: &Path, game: &str) -> Result<PoseMetrics> {
    let a = decode_png_rgb(ps2_png)?;
    let b = decode_png_rgb(port_png)?;
    let mask = GameMask::for_game(game)?;
    Ok(score_images(&a, &b, &mask))
}

#[derive(Clone, Debug)]
pub struct PoseEntry {
    pub map: String,
    pub spot: String,
    pub json_path: PathBuf,
    pub ps2_png: PathBuf,
}

pub fn poses(
    paths: &ParityPaths,
    maps: Option<&HashSet<String>>,
) -> Result<(Vec<PoseEntry>, Vec<String>)> {
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    let mut dirs: Vec<String> = fs::read_dir(&paths.ref_dir)
        .with_context(|| format!("reading {}", paths.ref_dir.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    dirs.sort();
    for d in dirs {
        let dir_path = paths.ref_dir.join(&d);
        if !dir_path.is_dir() || d == "states" || maps.is_some_and(|ms| !ms.contains(&d)) {
            continue;
        }
        if !paths.baked.join(&d).is_dir() {
            skipped.push(d);
            continue;
        }
        let mut jsons = Vec::new();
        for sub in [dir_path.clone(), dir_path.join("walk")] {
            if let Ok(rd) = fs::read_dir(&sub) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("json") {
                        jsons.push(p);
                    }
                }
            }
        }
        jsons.sort();
        for j in jsons {
            let png = j.with_extension("png");
            if png.exists() {
                let stem_path = j.with_extension("");
                let spot = stem_path
                    .strip_prefix(&dir_path)
                    .unwrap_or(&stem_path)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                rows.push(PoseEntry {
                    map: d.clone(),
                    spot,
                    json_path: j,
                    ps2_png: png,
                });
            }
        }
    }
    Ok((rows, skipped))
}

fn shell_quote(a: &str) -> String {
    format!("'{}'", a.replace('\'', "'\\''"))
}

pub fn render(
    paths: &ParityPaths,
    tree: &Path,
    target: &Path,
    out: &Path,
    rows: &[PoseEntry],
    bake_root: &Path,
) -> Result<f64> {
    let engine = tree.join("engine");
    let build = Command::new("cargo")
        .args([
            "build",
            "--release",
            "-p",
            "game",
            "--example",
            "pose_render",
        ])
        .current_dir(&engine)
        .env("CARGO_TARGET_DIR", target)
        .output()
        .context("building pose_render")?;
    if !build.status.success() {
        let stderr = String::from_utf8_lossy(&build.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(3000)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        bail!("pose_render build failed:\n{tail}");
    }
    let exe = target.join("release/examples/pose_render");
    let mut by_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in rows {
        let p: Value = serde_json::from_str(&fs::read_to_string(&entry.json_path)?)?;
        let dst = out
            .join("render")
            .join(&entry.map)
            .join(format!("{}.png", entry.spot));
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let eye = p["eye"].as_array().context("pose missing eye")?;
        let spec = format!(
            "{}={},{},{},{},{},{}",
            dst.display(),
            eye[0],
            eye[1],
            eye[2],
            p["yaw_deg"],
            p["pitch_deg"],
            p["fov_v_deg"]
        );
        by_map.entry(entry.map.clone()).or_default().push(spec);
    }
    let mut script_lines = vec!["set -e".to_string()];
    for (m, specs) in &by_map {
        let mut argv = vec![
            exe.to_string_lossy().into_owned(),
            bake_root.join(m).to_string_lossy().into_owned(),
        ];
        argv.extend(specs.iter().cloned());
        let line = argv
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        script_lines.push(format!("{line} > /dev/null"));
    }
    fs::create_dir_all(out)?;
    let sh = out.join("render.sh");
    fs::write(&sh, script_lines.join("\n") + "\n")?;
    let t0 = Instant::now();
    let status = Command::new("flock")
        .arg("-s")
        .arg(&paths.gpu_lock)
        .arg("bash")
        .arg(&sh)
        .current_dir(&engine)
        .env("OPENBF_TEXTURE_TIER", "1")
        .status()
        .context("running flock pose_render")?;
    if !status.success() {
        bail!("pose_render failed (exit {})", status.code().unwrap_or(1));
    }
    Ok(t0.elapsed().as_secs_f64())
}

#[derive(Clone, Debug)]
pub struct ScoreRow {
    pub map: String,
    pub spot: String,
    pub bearing: String,
    pub block: f64,
    pub dluma: f64,
    pub p99_ps2: f64,
    pub p99_port: f64,
    pub dp99: f64,
    pub eye_error_m: f64,
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round_ties_even() / 1000.0
}

fn py_round3_str(v: f64) -> String {
    let r = round3(v);
    let r = if r == 0.0 { 0.0 } else { r };
    let s = format!("{r}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

pub fn score_all(out: &Path, rows: &[PoseEntry]) -> Result<Vec<ScoreRow>> {
    let mask_bf1 = GameMask::for_game("bf1")?;
    let mask_bf2 = GameMask::for_game("bf2")?;
    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get().min(16))
        .unwrap_or(1);
    let next_idx = Arc::new(Mutex::new(0usize));
    let results: Arc<Mutex<Vec<Option<ScoreRow>>>> = Arc::new(Mutex::new(vec![None; rows.len()]));
    let err: Arc<Mutex<Option<anyhow::Error>>> = Arc::new(Mutex::new(None));

    std::thread::scope(|s| {
        for _ in 0..n_threads {
            let next_idx = Arc::clone(&next_idx);
            let results = Arc::clone(&results);
            let err = Arc::clone(&err);
            let mask_bf1 = &mask_bf1;
            let mask_bf2 = &mask_bf2;
            s.spawn(move || loop {
                if err.lock().unwrap().is_some() {
                    break;
                }
                let idx = {
                    let mut g = next_idx.lock().unwrap();
                    let cur = *g;
                    if cur >= rows.len() {
                        break;
                    }
                    *g += 1;
                    cur
                };
                let entry = &rows[idx];
                let port = out
                    .join("render")
                    .join(&entry.map)
                    .join(format!("{}.png", entry.spot));
                if !port.exists() {
                    continue;
                }
                let res: Result<ScoreRow> = (|| {
                    let p: Value = serde_json::from_str(&fs::read_to_string(&entry.json_path)?)?;
                    let bearing = entry
                        .spot
                        .rsplit_once("_b")
                        .filter(|(_, b)| !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()))
                        .map(|(_, b)| b.to_string())
                        .unwrap_or_default();
                    let game = p
                        .get("game")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| entry.map.split('_').next().unwrap_or("bf1"));
                    let mask = if game == "bf2" { mask_bf2 } else { mask_bf1 };
                    let a = decode_png_rgb(&entry.ps2_png)?;
                    let b = decode_png_rgb(&port)?;
                    let sc = score_images(&a, &b, mask);
                    let eye_err = p.get("eye_error_m").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    Ok(ScoreRow {
                        map: entry.map.clone(),
                        spot: entry.spot.clone(),
                        bearing,
                        block: round3(sc.block),
                        dluma: round3(sc.dluma),
                        p99_ps2: round3(sc.p99_ps2),
                        p99_port: round3(sc.p99_port),
                        dp99: round3(sc.dp99),
                        eye_error_m: round3(eye_err),
                    })
                })();
                match res {
                    Ok(r) => results.lock().unwrap()[idx] = Some(r),
                    Err(e) => {
                        let mut slot = err.lock().unwrap();
                        if slot.is_none() {
                            *slot = Some(e);
                        }
                        break;
                    }
                }
            });
        }
    });

    if let Some(e) = err.lock().unwrap().take() {
        return Err(e);
    }
    let res: Vec<ScoreRow> = results
        .lock()
        .unwrap()
        .iter()
        .filter_map(|x| x.clone())
        .collect();
    write_scores_csv(&out.join("scores.csv"), &res)?;
    Ok(res)
}

pub fn write_scores_csv(path: &Path, rows: &[ScoreRow]) -> Result<()> {
    let mut csv = COLS.join(",");
    csv.push_str("\r\n");
    for r in rows {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\r\n",
            r.map,
            r.spot,
            r.bearing,
            py_round3_str(r.block),
            py_round3_str(r.dluma),
            py_round3_str(r.p99_ps2),
            py_round3_str(r.p99_port),
            py_round3_str(r.dp99),
            py_round3_str(r.eye_error_m),
        ));
    }
    fs::write(path, csv)?;
    Ok(())
}

pub fn read_csv(path: &Path) -> Result<Vec<ScoreRow>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut lines = util::py_splitlines(&text).into_iter();
    let Some(hdr) = lines.next() else {
        return Ok(Vec::new());
    };
    let cols: HashMap<&str, usize> = hdr
        .split(',')
        .enumerate()
        .map(|(i, s)| (s.trim(), i))
        .collect();
    let mut out = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').collect();
        let get = |k: &str| cols.get(k).and_then(|&i| f.get(i)).copied().unwrap_or("");
        out.push(ScoreRow {
            map: get("map").to_string(),
            spot: get("spot").to_string(),
            bearing: get("bearing").to_string(),
            block: get("block").parse().unwrap_or(0.0),
            dluma: get("dluma").parse().unwrap_or(0.0),
            p99_ps2: get("p99_ps2").parse().unwrap_or(0.0),
            p99_port: get("p99_port").parse().unwrap_or(0.0),
            dp99: get("dp99").parse().unwrap_or(0.0),
            eye_error_m: get("eye_error_m").parse().unwrap_or(0.0),
        });
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct MapSummary {
    pub n: usize,
    pub block: f64,
    pub dluma: f64,
    pub dp99: f64,
}

pub fn per_map(res: &[ScoreRow]) -> BTreeMap<String, MapSummary> {
    let mut d: BTreeMap<String, Vec<&ScoreRow>> = BTreeMap::new();
    for r in res {
        d.entry(r.map.clone()).or_default().push(r);
    }
    d.into_iter()
        .map(|(m, v)| {
            let n = v.len();
            let nf = n as f64;
            (
                m,
                MapSummary {
                    n,
                    block: util::py_sum(v.iter().map(|r| r.block)) / nf,
                    dluma: util::py_sum(v.iter().map(|r| r.dluma)) / nf,
                    dp99: util::py_sum(v.iter().map(|r| r.dp99)) / nf,
                },
            )
        })
        .collect()
}

pub fn post_of(spot: &str) -> String {
    let tail = spot.rsplit('/').next().unwrap_or(spot);
    let tokens: Vec<&str> = tail.split('_').collect();
    let re = Regex::new(r"^post[A-Z]$").unwrap();
    if tokens.first().is_some_and(|t| re.is_match(t)) {
        tokens[0].to_string()
    } else {
        tokens.into_iter().take(2).collect::<Vec<_>>().join("_")
    }
}

fn median(mut vals: Vec<f64>) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

pub fn worst_posts(res: &[ScoreRow], n: usize) -> Vec<(f64, String, String)> {
    let mut d: HashMap<(String, String), Vec<f64>> = HashMap::new();
    for r in res {
        d.entry((r.map.clone(), post_of(&r.spot)))
            .or_default()
            .push(r.block);
    }
    let mut out: Vec<(f64, String, String)> =
        d.into_iter().map(|((m, p), v)| (median(v), m, p)).collect();
    out.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    out.truncate(n);
    out
}

fn local_now(fmt: &str) -> String {
    Command::new("date")
        .arg(format!("+{fmt}"))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

pub fn summary(
    res: &[ScoreRow],
    skipped: &[String],
    head: &str,
    secs: f64,
    out: &Path,
) -> Result<(BTreeMap<String, MapSummary>, f64)> {
    let pm = per_map(res);
    let allm = util::py_sum(res.iter().map(|r| r.block)) / res.len().max(1) as f64;
    let skip_note = if skipped.is_empty() {
        String::new()
    } else {
        format!(" No bake, skipped: {}.", skipped.join(", "))
    };
    let head10: String = head.chars().take(10).collect();
    let mut lines = vec![
        format!(
            "# Parity {} \u{2014} tree HEAD {head10}",
            local_now("%Y-%m-%d %H:%M")
        ),
        String::new(),
        format!(
            "{} pairs over {} maps; mean block error **{allm:.2}** (0..255, lower is closer to the PS2); render {secs:.0} s.{skip_note}",
            res.len(),
            pm.len()
        ),
        String::new(),
        "| map | pairs | block | dluma (port-PS2) | dp99 |".into(),
        "|---|---|---|---|---|".into(),
    ];
    for (m, v) in &pm {
        lines.push(format!(
            "| {m} | {} | {:.2} | {:+.1} | {:+.1} |",
            v.n, v.block, v.dluma, v.dp99
        ));
    }
    lines.push(String::new());
    lines.push("Worst posts (median block error over their frames; worst.png shows the worst single pairs \u{2014} a pair's score also holds what the PS2 draws and the pose render cannot: soldiers, effects, flares):".into());
    lines.push(String::new());
    for (e, m, p) in worst_posts(res, 10) {
        lines.push(format!("- {m} {p}: {e:.2}"));
    }
    fs::write(out.join("summary.md"), lines.join("\n") + "\n")?;
    Ok((pm, allm))
}

pub fn worst_sheet(paths: &ParityPaths, out: &Path, res: &[ScoreRow], n: usize) -> Result<()> {
    let mut rows = res.to_vec();
    rows.sort_by(|a, b| b.block.total_cmp(&a.block));
    rows.truncate(n);
    let cw = W / 2;
    let ch = H / 2;
    let lh = 14usize;
    let mut sh = RgbImage::new(2 * cw + 4, (rows.len() * (ch + lh)).max(1), [0, 0, 0]);
    for (i, r) in rows.iter().enumerate() {
        let y = i * (ch + lh);
        let ps2_p = paths.ref_dir.join(&r.map).join(format!("{}.png", r.spot));
        let port_p = out
            .join("render")
            .join(&r.map)
            .join(format!("{}.png", r.spot));
        for (k, p) in [ps2_p, port_p].iter().enumerate() {
            if p.exists() {
                if let Ok(img) = decode_png_rgb(p) {
                    let thumb = resize_lanczos(&img, cw, ch);
                    sh.paste(&thumb, k * (cw + 4), y + lh);
                }
            }
        }
    }
    encode_png_rgb(&out.join("worst.png"), &sh)?;
    Ok(())
}

pub fn drop_renders(out: &Path) -> Result<()> {
    let top = out.join("render");
    if !top.exists() {
        return Ok(());
    }
    fn walk_drop(dir: &Path) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let p = entry?.path();
            if p.is_dir() {
                walk_drop(&p)?;
            } else if p.extension().and_then(|s| s.to_str()) == Some("png") {
                let _ = fs::remove_file(&p);
            }
        }
        if fs::read_dir(dir)?.next().is_none() {
            let _ = fs::remove_dir(dir);
        }
        Ok(())
    }
    walk_drop(&top)
}

pub fn publish(
    paths: &ParityPaths,
    out: &Path,
    pm: &BTreeMap<String, MapSummary>,
    allm: f64,
    head: &str,
    bake: &str,
) -> Result<()> {
    fs::create_dir_all(paths.pub_dir.join("main"))?;
    for (src, dst) in [
        ("scores.csv", "latest.csv"),
        ("summary.md", "summary.md"),
        ("worst.png", "worst.png"),
    ] {
        let sp = out.join(src);
        if sp.exists() {
            fs::copy(&sp, paths.pub_dir.join(dst))?;
        }
    }
    fs::copy(out.join("scores.csv"), paths.cache_path(head, bake))?;
    let hp = paths.pub_dir.join("history.csv");
    let is_new = !hp.exists();
    let mut f = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&hp)?;
    use std::io::Write;
    if is_new {
        write!(f, "date,sha,pairs,all_maps,per_map\r\n")?;
    }
    let head10: String = head.chars().take(10).collect();
    let pairs: usize = pm.values().map(|v| v.n).sum();
    let per_map_str: String = pm
        .iter()
        .map(|(m, v)| format!("{m}={:.2}", v.block))
        .collect::<Vec<_>>()
        .join(" ");
    write!(
        f,
        "{},{head10},{pairs},{allm:.3},{per_map_str}\r\n",
        local_now("%Y-%m-%dT%H:%M")
    )?;
    fs::write(paths.pub_dir.join("latest.sha"), format!("{head}\n"))?;
    Ok(())
}

pub fn validate_inventory(rows: &[PoseEntry], res: &[ScoreRow]) -> Result<()> {
    let expected: BTreeSet<(&str, &str)> = rows
        .iter()
        .map(|e| (e.map.as_str(), e.spot.as_str()))
        .collect();
    let got: BTreeSet<(&str, &str)> = res
        .iter()
        .map(|r| (r.map.as_str(), r.spot.as_str()))
        .collect();
    let missing: Vec<String> = expected
        .difference(&got)
        .map(|(m, s)| format!("{m}/{s}"))
        .collect();
    if !missing.is_empty() {
        bail!("parity: missing selected scores: {}", missing.join(", "));
    }
    Ok(())
}

pub struct RunTreeResult {
    pub pm: BTreeMap<String, MapSummary>,
    pub allm: f64,
    pub head: String,
}

#[allow(clippy::too_many_arguments)]
pub fn run_tree(
    paths: &ParityPaths,
    tree: &Path,
    target: Option<&Path>,
    out: &Path,
    maps: Option<&HashSet<String>>,
    bake: Option<&Path>,
    keep: bool,
    locked: bool,
) -> Result<RunTreeResult> {
    let _guard = if !locked {
        Some(acquire_exclusive_lock(&paths.lock)?)
    } else {
        None
    };
    let tree_abs = fs::canonicalize(tree).unwrap_or_else(|_| tree.to_path_buf());
    let target_abs = match target {
        Some(t) => fs::canonicalize(t).unwrap_or_else(|_| t.to_path_buf()),
        None => tree_abs.join("engine/target"),
    };
    let head = git_head(&tree_abs);
    let (rows, skipped) = poses(paths, maps)?;
    if rows.is_empty() {
        bail!("no poses for {maps:?}");
    }
    let bake_abs = match bake {
        Some(b) => fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf()),
        None => paths.baked.clone(),
    };
    let secs = render(paths, &tree_abs, &target_abs, out, &rows, &bake_abs)?;
    let res = score_all(out, &rows)?;
    validate_inventory(&rows, &res)?;
    let (pm, allm) = summary(&res, &skipped, &head, secs, out)?;
    worst_sheet(paths, out, &res, 12)?;
    if !keep {
        drop_renders(out)?;
    }
    println!(
        "parity: {} pairs, mean block error {allm:.3}, render {secs:.0} s -> {}/scores.csv, summary.md, worst.png",
        res.len(),
        out.display()
    );
    Ok(RunTreeResult { pm, allm, head })
}

fn main_tree(root: &Path, sha: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    if git_head(root) == sha {
        return Ok((root.to_path_buf(), None));
    }
    let parent = root.parent().context("main root has no parent")?;
    let wt = parent.join("openbf-wt/parity-main");
    let target = root.join("engine/artifacts/lead_tmp/parity_main_target");
    let out = if wt.is_dir() {
        Command::new("git")
            .arg("-C")
            .arg(&wt)
            .args(["checkout", "-q", "--detach", sha])
            .output()?
    } else {
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["worktree", "add", "-q", "--detach"])
            .arg(&wt)
            .arg(sha)
            .output()?
    };
    if !out.status.success() || git_head(&wt) != sha {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let head10: String = sha.chars().take(10).collect();
        bail!(
            "parity: cannot put {} at main {head10}:\n{stderr}",
            wt.display()
        );
    }
    Ok((wt, Some(target)))
}

pub fn main_scores_with<F>(
    paths: &ParityPaths,
    locked: bool,
    mut run_fn: F,
) -> Result<Option<PathBuf>>
where
    F: FnMut(&Path, Option<&Path>, &Path) -> Result<RunTreeResult>,
{
    let _ci = if !locked {
        Some(acquire_exclusive_lock(&paths.lock)?)
    } else {
        None
    };
    fs::create_dir_all(paths.pub_dir.join("main"))?;
    let _mlock = acquire_exclusive_lock(&paths.pub_dir.join("main.lock"))?;
    let root = &paths.main_root;
    let head = git_rev(root, "main");
    if head.is_empty() {
        bail!("parity: no `main` branch in the main checkout");
    }
    let has_pr = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "cat-file",
            "-e",
            &format!("{head}:engine/crates/game/examples/pose_render.rs"),
        ])
        .status()?
        .success();
    if !has_pr {
        return Ok(None);
    }
    let bake = bake_fingerprint(&paths.baked)?;
    let cache = paths.cache_path(&head, &bake);
    if cache.exists() {
        return Ok(Some(cache));
    }
    let (tree, target) = main_tree(root, &head)?;
    let head10: String = head.chars().take(10).collect();
    let out = paths
        .art
        .join("lead_tmp/parity_runs")
        .join(format!("main_{head10}"));
    let r = run_fn(&tree, target.as_deref(), &out)?;
    if r.head != head || git_rev(root, "main") != head {
        let h2_10: String = r.head.chars().take(10).collect();
        bail!("main moved during the parity run ({head10} -> {h2_10}) \u{2014} rerun");
    }
    // From a worktree, keep only the ignored cache: writing main's tracked
    // latest.csv, summary.md and history.csv there dirties the main checkout
    // and stops a landing. A run in the main checkout publishes as before.
    if same_dir(&paths.repo, &paths.main_root) {
        publish(paths, &out, &r.pm, r.allm, &head, &bake)?;
    } else {
        fs::copy(out.join("scores.csv"), &cache)?;
    }
    Ok(Some(cache))
}

#[derive(Clone, Debug)]
pub struct CompareRow {
    pub map: String,
    pub pairs: usize,
    pub base: f64,
    pub new: f64,
    pub delta: f64,
    pub verdict: &'static str,
}

pub fn compare(
    base: &Path,
    new_csv: &Path,
    maps: Option<&HashSet<String>>,
    allow: &HashSet<String>,
    threshold: f64,
) -> Result<Vec<CompareRow>> {
    let b: HashMap<(String, String), ScoreRow> = read_csv(base)?
        .into_iter()
        .map(|r| ((r.map.clone(), r.spot.clone()), r))
        .collect();
    let n: HashMap<(String, String), ScoreRow> = read_csv(new_csv)?
        .into_iter()
        .map(|r| ((r.map.clone(), r.spot.clone()), r))
        .collect();
    let mut keys: Vec<(String, String)> = b
        .keys()
        .filter(|k| n.contains_key(*k) && maps.is_none_or(|ms| ms.contains(&k.0)))
        .cloned()
        .collect();
    keys.sort();
    let unique_maps: BTreeSet<String> = keys.iter().map(|k| k.0.clone()).collect();
    let mut out = Vec::new();
    for m in unique_maps {
        let ks: Vec<&(String, String)> = keys.iter().filter(|k| k.0 == m).collect();
        let nf = ks.len() as f64;
        let mb = util::py_sum(ks.iter().map(|k| b[*k].block)) / nf;
        let mn = util::py_sum(ks.iter().map(|k| n[*k].block)) / nf;
        let d = mn - mb;
        let verdict = if d <= threshold {
            "PASS"
        } else if allow.contains(&m) || allow.contains("all") {
            "ALLOWED"
        } else {
            "FAIL"
        };
        out.push(CompareRow {
            map: m,
            pairs: ks.len(),
            base: mb,
            new: mn,
            delta: d,
            verdict,
        });
    }
    Ok(out)
}

pub fn gate_with<F, M>(
    paths: &ParityPaths,
    out: &Path,
    allow: &HashSet<String>,
    threshold: f64,
    base_override: Option<&Path>,
    mut run_tree_fn: F,
    mut main_scores_fn: M,
) -> Result<i32>
where
    F: FnMut(&Path) -> Result<RunTreeResult>,
    M: FnMut() -> Result<Option<PathBuf>>,
{
    let _ci = acquire_exclusive_lock(&paths.lock)?;
    fs::create_dir_all(out)?;
    let tree_out = out.join("tree");
    let r = run_tree_fn(&tree_out)?;
    let base = match base_override {
        Some(p) => Some(p.to_path_buf()),
        None => main_scores_fn()?,
    };
    let Some(base_path) = base else {
        fs::write(
            out.join("parity.json"),
            serde_json::to_string(&json!({"status": "no-baseline", "tree": r.allm}))?,
        )?;
        fs::write(
            out.join("parity.md"),
            format!(
                "tree mean block error {:.3}; main has no pose_render \u{2014} no baseline\n",
                r.allm
            ),
        )?;
        println!("parity gate: no main baseline (main predates pose_render)");
        return Ok(3);
    };
    let rows = compare(
        &base_path,
        &tree_out.join("scores.csv"),
        None,
        allow,
        threshold,
    )?;
    if rows.is_empty() {
        fs::write(
            out.join("parity.json"),
            serde_json::to_string(&json!({"status": "error", "error": "no common pairs"}))?,
        )?;
        fs::write(
            out.join("parity.md"),
            "Parity gate failed: no common pairs\n",
        )?;
        eprintln!("parity gate: no common pairs");
        return Ok(2);
    }
    let baseline = read_csv(&base_path)?;
    let bm = util::py_sum(baseline.iter().map(|x| x.block)) / baseline.len().max(1) as f64;
    let head10: String = r.head.chars().take(10).collect();
    let base10: String = base_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .chars()
        .take(10)
        .collect();
    let mut lines = vec![
        format!(
            "Parity gate: tree {head10} vs main {base10} \u{2014} all-maps mean block error {:.3} (main {bm:.3}); a map FAILS when it rises by more than {threshold} unless declared (parity=<maps>).",
            r.allm,
            threshold = util::py_float_str(threshold)
        ),
        String::new(),
        "| map | pairs | main | tree | delta | verdict |".into(),
        "|---|---|---|---|---|---|".into(),
    ];
    let mut jrows = Vec::new();
    for row in &rows {
        lines.push(format!(
            "| {} | {} | {:.3} | {:.3} | {:+.3} | {} |",
            row.map, row.pairs, row.base, row.new, row.delta, row.verdict
        ));
        jrows.push(json!({
            "map": row.map,
            "pairs": row.pairs,
            "main": row.base,
            "tree": row.new,
            "delta": row.delta,
            "verdict": row.verdict,
        }));
    }
    let md = lines.join("\n");
    fs::write(out.join("parity.md"), format!("{md}\n"))?;
    let payload = json!({
        "status": "compared",
        "tree": r.allm,
        "main": bm,
        "base": base_path.to_string_lossy(),
        "rows": jrows,
    });
    fs::write(
        out.join("parity.json"),
        serde_json::to_string_pretty(&payload)?,
    )?;
    println!("{md}");
    Ok(if rows.iter().any(|x| x.verdict == "FAIL") {
        1
    } else {
        0
    })
}

pub fn scoreboard_line(paths: &ParityPaths) -> Result<String> {
    let hp = paths.pub_dir.join("history.csv");
    let lp = paths.pub_dir.join("latest.csv");
    if !hp.exists() || !lp.exists() {
        return Ok("parity: no published run yet (`cargo xtask parity main`)".into());
    }
    let text = fs::read_to_string(&hp)?;
    let mut lines = util::py_splitlines(&text).into_iter();
    let Some(hdr) = lines.next() else {
        return Ok("parity: no published run yet (`cargo xtask parity main`)".into());
    };
    let cols: HashMap<&str, usize> = hdr
        .split(',')
        .enumerate()
        .map(|(i, s)| (s.trim(), i))
        .collect();
    let hist: Vec<Vec<&str>> = lines
        .filter(|l| !l.is_empty())
        .map(|l| l.split(',').collect())
        .collect();
    if hist.is_empty() {
        return Ok("parity: no published run yet (`cargo xtask parity main`)".into());
    }
    let get = |row: &[&str], k: &str| -> String {
        cols.get(k)
            .and_then(|&i| row.get(i))
            .copied()
            .unwrap_or("")
            .to_string()
    };
    let now = &hist[hist.len() - 1];
    let was = if hist.len() > 1 {
        let prev = &hist[hist.len() - 2];
        let prev_all: f64 = get(prev, "all_maps").parse().unwrap_or(0.0);
        let prev_sha: String = get(prev, "sha").chars().take(8).collect();
        format!(" (was {prev_all:.2} at {prev_sha})")
    } else {
        String::new()
    };
    let latest = read_csv(&lp)?;
    let worst: String = worst_posts(&latest, 5)
        .into_iter()
        .map(|(e, m, p)| format!("{m} {p} {e:.1}"))
        .collect::<Vec<_>>()
        .join(", ");
    let now_all: f64 = get(now, "all_maps").parse().unwrap_or(0.0);
    let now_sha: String = get(now, "sha").chars().take(8).collect();
    let pairs = get(now, "pairs");
    Ok(format!(
        "parity: mean block error {now_all:.2} at {now_sha}{was}, {pairs} pairs; worst posts: {worst}"
    ))
}

fn parse_csv_set(s: Option<String>) -> Option<HashSet<String>> {
    s.filter(|x| !x.is_empty())
        .map(|x| x.split(',').map(|p| p.to_string()).collect())
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{HELP}");
        return Ok(0);
    }
    let sub = args.remove(0);
    let paths = ParityPaths::default_from_repo();
    match sub.as_str() {
        "run" => {
            let mut a = util::Args::new(args);
            let maps = parse_csv_set(a.value("--maps")?);
            let tree = a
                .value("--tree")?
                .map(PathBuf::from)
                .unwrap_or_else(|| paths.repo.clone());
            let target = a.value("--target")?.map(PathBuf::from);
            let out_arg = a.value("--out")?;
            let bake = a.value("--bake")?.map(PathBuf::from);
            let do_publish = a.flag("--publish");
            let keep = a.flag("--keep-renders");
            a.positional(0, "")?;

            let _ci = acquire_exclusive_lock(&paths.lock)?;
            let tree_abs = fs::canonicalize(&tree).unwrap_or(tree);
            let head = git_head(&tree_abs);
            let head8: String = head.chars().take(8).collect();
            let out = match out_arg {
                Some(o) => {
                    let p = PathBuf::from(&o);
                    if p.is_absolute() {
                        p
                    } else {
                        std::env::current_dir()?.join(p)
                    }
                }
                None => paths
                    .art
                    .join("lead_tmp/parity_runs")
                    .join(format!("{}_{head8}", local_now("%Y%m%d_%H%M%S"))),
            };
            let r = run_tree(
                &paths,
                &tree_abs,
                target.as_deref(),
                &out,
                maps.as_ref(),
                bake.as_deref(),
                keep,
                true,
            )?;
            if do_publish {
                if tree_abs != paths.main_root || maps.is_some() || bake.is_some() {
                    bail!(
                        "--publish: only a full run of main's checkout over the shared bake is published"
                    );
                }
                let fp = bake_fingerprint(&paths.baked)?;
                publish(&paths, &out, &r.pm, r.allm, &r.head, &fp)?;
                println!("published to {}", paths.pub_dir.display());
            }
            Ok(0)
        }
        "main" => {
            let p = main_scores_with(&paths, false, |tree, target, out| {
                run_tree(&paths, tree, target, out, None, None, false, true)
            })?;
            match p {
                None => {
                    println!(
                        "main has no engine/crates/game/examples/pose_render.rs yet \u{2014} no baseline"
                    );
                    Ok(3)
                }
                Some(path) => {
                    println!("{}", path.display());
                    Ok(0)
                }
            }
        }
        "gate" => {
            let mut a = util::Args::new(args);
            let Some(tree) = a.value("--tree")? else {
                return util::usage("--tree is required");
            };
            let target = a.value("--target")?.map(PathBuf::from);
            let Some(out) = a.value("--out")? else {
                return util::usage("--out is required");
            };
            let allow = parse_csv_set(a.value("--allow")?).unwrap_or_default();
            let threshold = match a.value("--threshold")? {
                Some(v) => v.parse::<f64>()?,
                None => THRESHOLD,
            };
            let base = a.value("--base")?.map(PathBuf::from);
            a.positional(0, "")?;
            let out_abs = if Path::new(&out).is_absolute() {
                PathBuf::from(&out)
            } else {
                std::env::current_dir()?.join(&out)
            };
            gate_with(
                &paths,
                &out_abs,
                &allow,
                threshold,
                base.as_deref(),
                |tree_out| {
                    run_tree(
                        &paths,
                        Path::new(&tree),
                        target.as_deref(),
                        tree_out,
                        None,
                        None,
                        false,
                        true,
                    )
                },
                || {
                    main_scores_with(&paths, true, |mtree, mtarget, mout| {
                        run_tree(&paths, mtree, mtarget, mout, None, None, false, true)
                    })
                },
            )
        }
        "compare" => {
            let mut a = util::Args::new(args);
            let maps = parse_csv_set(a.value("--maps")?);
            let allow = parse_csv_set(a.value("--allow")?).unwrap_or_default();
            let threshold = match a.value("--threshold")? {
                Some(v) => v.parse::<f64>()?,
                None => THRESHOLD,
            };
            let pos = a.positional(2, "BASE NEW")?;
            let rows = compare(
                Path::new(&pos[0]),
                Path::new(&pos[1]),
                maps.as_ref(),
                &allow,
                threshold,
            )?;
            println!(
                "| map | pairs | base | new | delta | verdict (FAIL above +{}) |\n|---|---|---|---|---|---|",
                util::py_float_str(threshold)
            );
            for r in &rows {
                println!(
                    "| {} | {} | {:.3} | {:.3} | {:+.3} | {} |",
                    r.map, r.pairs, r.base, r.new, r.delta, r.verdict
                );
            }
            if rows.is_empty() {
                println!("no common pairs");
                return Ok(2);
            }
            Ok(if rows.iter().any(|r| r.verdict == "FAIL") {
                1
            } else {
                0
            })
        }
        "scoreboard" => {
            println!("{}", scoreboard_line(&paths)?);
            Ok(0)
        }
        "score-pair" => {
            // Helper for direct pair scoring checks.
            let a = util::Args::new(args);
            let pos = a.positional(3, "PS2_PNG PORT_PNG GAME")?;
            let sc = score_files(Path::new(&pos[0]), Path::new(&pos[1]), &pos[2])?;
            println!(
                "{:.9} {:.9} {:.9} {:.9} {:.9}",
                sc.block, sc.dluma, sc.p99_ps2, sc.p99_port, sc.dp99
            );
            Ok(0)
        }
        _ => util::usage(format!("unknown parity subcommand: {sub}")),
    }
}
