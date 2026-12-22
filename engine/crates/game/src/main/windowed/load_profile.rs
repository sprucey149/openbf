//! Load-time profile of the shell's own path, headless: process start to the
//! first menu's data, each battle launch to its first drawn frame, and the
//! same battle again (Restart Mission). Run it from `engine/` with
//! `LOAD_PROFILE=bf2_kam1:con,bf1_nab1:con` (map:mode) and `--ignored`.
//! `LOAD_PROFILE_ROUNDS` (default 2) launches each map that many times;
//! `LOAD_PROFILE_SHOTS=<dir>` keeps each first frame as a PNG.

use super::*;
use std::time::{Duration, Instant};

/// This process's CPU time so far in ms, over all threads (10 ms steps).
fn cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit(')').next().unwrap_or_default();
    let f: Vec<f64> = after
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|v| v.parse().ok())
        .collect();
    f.iter().sum::<f64>() * 10.0
}

/// `VmRSS` and `VmHWM` in MB.
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mb = |key: &str| {
        let line = status.lines().find(|l| l.starts_with(key));
        line.and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    };
    (mb("VmRSS:"), mb("VmHWM:"))
}

/// Starts the peak memory reading over.
fn reset_peak() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

struct Lap(Instant, f64);

impl Lap {
    fn new() -> Self {
        Lap(Instant::now(), cpu_ms())
    }

    fn end(&mut self, what: &str) {
        let (wall, cpu) = (self.0.elapsed().as_secs_f64() * 1e3, cpu_ms() - self.1);
        let (rss, peak) = memory();
        println!("LOAD {what} wall_ms={wall:.0} cpu_ms={cpu:.0} rss_mb={rss} peak_mb={peak}");
        *self = Lap::new();
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// The battle's first view of the world, without the HUD.
fn first_frame(a: &mut App, name: &str) -> u64 {
    let r = a.renderer.as_mut().unwrap();
    let (gpu, (walk, cube)) = (a.gpu.as_mut().unwrap(), a.walk.as_ref().unwrap());
    let cam = walk.camera();
    r.time = 0.0;
    r.water_time = 0.0;
    gpu.animate_water_live(r, cam.position).unwrap();
    let mut draws = gpu.view_draws_with_hidden_instances(&walk.sim, walk.player, None);
    walk_draws(*cube, walk, &mut draws, a.soldier_vis.as_ref());
    draws.extend(a.vehicle_vis.draws(r, &walk.sim, &[]));
    let vis = a.soldier_vis.as_mut().unwrap();
    vis.prepare_view(walk, &cam, 16.0 / 9.0);
    let skinned = vis.draws(walk);
    draws.extend(vis.weapon_draws(walk));
    r.render_frame(&cam, &draws, &skinned, gpu.clear, None)
        .unwrap();
    let (rgba, w, h) = r.capture_rgba().unwrap();
    if let Some(dir) = std::env::var_os("LOAD_PROFILE_SHOTS") {
        let path = PathBuf::from(dir).join(format!("{name}.png"));
        image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).unwrap();
    }
    fnv(&rgba)
}

#[test]
#[ignore = "a measurement: needs the baked maps and a GPU, set LOAD_PROFILE"]
fn load_profile() {
    let Ok(maps) = std::env::var("LOAD_PROFILE") else {
        return;
    };
    let rounds = std::env::var("LOAD_PROFILE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    let assets = PathBuf::from("assets_baked");
    let mut lap = Lap::new();
    // Opened for the device rate the takes convert to, then closed: a null
    // sink has no clock, and its mixer thread would spin through the run.
    drop(audio::Audio::new());
    lap.end("start audio");
    let renderer = Renderer::new_headless(1280, 720).unwrap();
    lap.end("start renderer");
    let front = FrontShell::new(&assets);
    lap.end("start shell");
    let view = game::hud_feed::HudView::for_renderer(&assets, &renderer).unwrap();
    lap.end("start hud_view");
    drop(view);
    let mut a = App::new(
        assets.clone(),
        "missions".into(),
        BattleSetup::base(42, Default::default(), assets.join("classes")),
        None,
        None,
        None,
        Default::default(),
    );
    a.renderer = Some(renderer);
    a.front = Some(front);
    for (i, spec) in maps.split(',').enumerate() {
        let (map, mode) = spec.split_once(':').unwrap_or((spec, "con"));
        for round in 0..rounds {
            // Every round is the first one's: the seed counts the rounds.
            a.profile.career = Default::default();
            let row = ui::shell::Launch {
                key: map.into(),
                game: if game::assets::map_source_game(&assets.join(map)).as_deref() == Some("bf1")
                {
                    ui::shell::Game::Bf1
                } else {
                    ui::shell::Game::Bf2
                },
                mode: ui::shell::Mode::from_subst(mode).unwrap(),
                armies: ["rep".into(), "cis".into()],
                era: Some("cw".into()),
                label: map.into(),
            };
            reset_peak();
            let mut lap = Lap::new();
            let mut whole = Lap::new();
            assert!(a.begin_loading_key(map, mode.into(), Some(row)), "{map}");
            let l = a.loading.as_mut().unwrap();
            l.playback.press(Duration::ZERO);
            l.playback.press(Duration::ZERO);
            while a.loading.as_ref().is_some_and(|l| {
                !l.worker
                    .done_flag()
                    .load(std::sync::atomic::Ordering::Acquire)
            }) {
                std::thread::sleep(Duration::from_millis(1));
            }
            lap.end(&format!("{map} round{round} worker"));
            while matches!(a.screen, Screen::Loading) {
                a.step_loading(false).unwrap();
            }
            assert!(matches!(a.screen, Screen::Battle), "{map} did not start");
            lap.end(&format!("{map} round{round} install"));
            let picture = first_frame(&mut a, &format!("{i}_{map}_{mode}_r{round}"));
            lap.end(&format!("{map} round{round} first_frame"));
            whole.end(&format!("{map} round{round} TOTAL"));
            let sim = &a.walk.as_ref().unwrap().0.sim;
            println!(
                "LOAD {map} round{round} sim={:016x} static={:?} picture={picture:016x}",
                sim.hash(),
                sim.static_digest()
            );
            lap = Lap::new();
            a.leave_battle();
            lap.end(&format!("{map} round{round} leave"));
        }
    }
}
