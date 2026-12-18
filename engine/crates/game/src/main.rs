//! Game binary. Capture/replay spine flags (PLAN.md §Determinism) exist from
//! the start; the map viewer, walk mode, the shell, the bench, the orbit
//! capture and the scene report were added phase by phase.
//!
//! Flags marked [dev] need the dev-tools feature. It is on by default;
//! release builds leave it out (--no-default-features) and refuse those
//! flags as unknown.
//!
//!   --aim-replay <out-dir>      [dev] scripted target/cone/friend/range/wall referee (no GPU)
//!   --sim-hash <ticks>            [dev] run N ticks (idle input), print state hash
//!   --sim-trace <out> <ticks> [--input <log.ron>] [--seed S] [--map <baked-dir>] [dev]
//!     [--mode <name>] [--mission <file.ron>] [--state-hashes]
//!     --trace-full               include quantized tuples (64 MiB cap)
//!     --transport-report <csv>   command flyers' landings, unloads and departures
//!   --replay <log.ron>            [dev] run an input log, print final hash
//!   --net-soak [flags]            [dev] LAN lockstep soak: several peers in one
//!                                 process on a real map over a simulated
//!                                 network; JSON summary (main/net_soak.rs)
//!   --static-digest [flags]       [dev] a LAN round's static gameplay digest by
//!                                 group per map and mode, JSON lines
//!                                 (main/static_digest.rs)
//!   --net-host [flags]            [dev] LAN soak across machines, the host side,
//!                                 headless over real UDP (main/net_real.rs)
//!   --net-join <addr[:port]>      [dev] the same soak, a guest
//!   --lan-host [flags]            the windowed game hosting a LAN Instant
//!                                 Action round at once (no menus; flags in
//!                                 main/windowed/lan.rs)
//!   --lan-join <addr[:port]>      the windowed game joining that round
//!   --desync-report FILE [FILE]   [dev] read LAN desync reports: the first tick and
//!                                 group that differ, and a re-simulation
//!                                 (main/desync_report.rs)
//!   --desync-spawns FILE          [dev] re-simulate a desync report and probe every
//!                                 human spawn for walls (main/desync_spawns.rs)
//!   (no args) | --shell           BF2-style instant-action shell (windowed)
//!     --assets <dir>              baked maps root (default assets_baked)
//!     --missions <dir>            mission RONs (default missions)
//!   --map <baked-dir>             open the map viewer (windowed)
//!     --walk                      soldier walk mode instead of fly-cam
//!     --seed <n>                  sim seed (spread RNG; default 42)
//!     --difficulty <tier>         easy|normal|hard|elite (default: the profile's, Normal)
//!     --ai <n>                    conquest: CPs from the layout + n AI per team
//!     --ai-cap <n>                override the mission's alive-AI cap (the
//!                                 only way to run above the PS2 unit cap)
//!     --mode <name>               world layer to merge (BF2 maps; default con)
//!     --teams <a,b>               factions (all|imp|rep|cis); default by source game;
//!                                 the mission's own pair the other way round
//!                                 seats the player on its second team
//!     --mission <file.ron>        mission data (factions, tickets, unit counts, AI cap)
//!     --classes <dir>             class RONs (default <map>/../classes)
//!     --tickets <n>               reinforcements per team (default 250)
//!     --time-limit <minutes>      conquest time limit; at expiry more
//!                                 tickets wins, a tie is a draw (default Off)
//!     --events <file.csv>         [dev] with --walk-replay: dump sim events
//!     --cheat <list>              dev cheats: invincible,ammo,clip,run,all (comma list)
//!     --spawn x,z                 explicit walk spawn (otherwise mission/post start)
//!     --vehicle <name>            start walk seated in a matching vehicle class
//!     --headless                  [dev] no window; render offscreen
//!     --seconds <n>               [dev] with --headless: a timed battle of n seconds
//!     --vr                        enable bundled OpenBF VR extension for this launch
//!     --desktop | --no-vr         force desktop display backend (recovery override)
//!     --enable-ext <id>           enable an engine extension for this launch
//!     --disable-ext <id>          disable an engine extension for this launch
//!     --list-extensions           print discovered bundled extensions and exit
//!     --capture-frame <out.png>   [dev] headless-render one frame to PNG
//!     --hud                       [dev] headless: paint the HUD onto captures (walk mode)
//!     --walk-replay <log.ron>     [dev] headless walk: step an input log
//!     SQUAD_TRACE (env)           with --walk-replay: every 100 ticks, the
//!                                 units under a squad order, their distance
//!                                 from the player and the order (brief D14)
//!     --capture-series <n>,<dir>  [dev] with --walk-replay: PNG every n ticks +
//!                                 motion.csv into <dir>
//!     --capture-orbit <n>,<dir>   [dev] headless: n PNGs of a full orbit of the map
//!                                 (scripts/flythrough.sh drives this)
//!     --scene-report              [dev] headless: the map's framing plus every draw
//!                                 that resolves no texture; prints and exits
//!     --cam x,y,z,yaw,pitch       fly camera pose (degrees for yaw/pitch)
//!     --size WxH                  [dev] headless target size (default 1280x720)
//!     --no-cull                   [dev] submit every draw (frustum culling off)
//!     --cam-overview              [dev] frame the whole map from its baked bounds
//!     --bench                     [dev] measure load/tick/frame cost and exit
//!                                 (OPENBF_ADAPTER below picks the GPU)
//!     --bench-frames <n>          [dev] frames to time (default 240)
//!     --bench-ticks <n>           [dev] sim ticks to time (default 900)
//!     --bench-player-cam          [dev] bench from the player's eye, not the overview
//!     --bench-toggle <what>       [dev] `shadows` or `soldier-lod`: time that feature off
//!                                 and on in alternating blocks of the same frames
//!     --bench-views <n>           [dev] with OPENBF_BENCH_DETAIL: n local players, each
//!                                 frame drawn as the split window draws it, one
//!                                 view per cell; rows per view (GPU sections too)
//!     --bench-scale <f>           [dev] the world's render scale for the bench
//!     --graphics-tier <tier>      low, medium, high or ultra (any entry): draw that
//!                                 graphics tier this run, never saved; headless
//!                                 without it keeps its own defaults. Also
//!                                 OPENBF_GRAPHICS_TIER (env)
//!     --xl                        with --mission: the shell's XL population
//!     --team-size <pct>           the shell's Team Size percentage
//!     --bench-pipelined           [dev] with OPENBF_BENCH_DETAIL: frames as the window runs them,
//!                                 ticks on the wall clock, no wait for the GPU after a
//!                                 view (two frames in flight), the split UI with --hud;
//!                                 frame and main-thread CPU percentiles, clocks and power
//!     --bench-seconds <s>         [dev] --bench-pipelined's length (default 90)
//!     --bench-lockstep <n>        [dev] --bench-pipelined for exactly n frames of one tick each,
//!                                 on a fixed 1/30 s clock: the same frames every run (its
//!                                 last frame's --capture-frame included), for comparing builds
//!     --bench-seats <who>         [dev] who drives the local players' pads: `idle` (default),
//!                                 `script` (a fixed walk-and-fire) or `ai` (the bot brain
//!                                 thinks for each seat, behind the spawn screens)
//!   --render-icon <out.png> [--assets <dir>] [--size <px>]
//!                                 headless: the app icon, a clone trooper's
//!                                 helmet from the bake on a transparent
//!                                 square (default 1024 px; the launcher's setup)
//!   --write-pack <out> [--pak <file>] [--split-at <bytes>] [--replacements <json>] <name>=<dir>...
//!                                 copy this executable to <out> with each
//!                                 <dir> appended as the archive's <name>/;
//!                                 at <bytes> (default about 3.9 GiB) the data
//!                                 goes to <file> (default openbf.pak beside
//!                                 <out>) instead (card PACK; the launcher's setup)
//!
//! Environment — every variable is optional; unset means the default:
//!   OPENBF_TEXTURE_TIER=1|2       1 = the PS2 disc's own pixels, 2 = the PC
//!                                 tier where one was baked (default 2; the
//!                                 golden tests pin 1 themselves)
//!   OPENBF_FAR_CULL=1             clip the world at the map's scene ranges
//!                                 (default off — PLAN Log 2026-09-17, queue L)
//!   OPENBF_LOWRES=1               draw the `LOWR` far-LOD terrain sheet; it
//!                                 needs OPENBF_FAR_CULL=1 (default off)
//!   OPENBF_DEV=0                  turn the hidden dev mode OFF. It is ON by
//!                                 default while the game is unfinished
//!                                 (game::dev::DEFAULT_ON): the in-world squad
//!                                 marker and Hold cross, and the playtest
//!                                 black box (game::blackbox): F9, quitting,
//!                                 a panic and the stuck alarm write the last
//!                                 60 s to artifacts/playtest/last.json
//!   OPENBF_BLACKBOX=0             no black box in dev mode
//!   OPENBF_MUSIC_VOLUME=<0..1>    the music volume for this run, over the
//!                                 profile's (1 = the disc record's own
//!                                 gain, 0 = no music; card MUSV)
//!   OPENBF_BLACKBOX_DIR=<dir>     its folder (default artifacts/playtest)
//!   OPENBF_BLACKBOX_PANIC=<tick>  panic at that sim tick (the check that a
//!                                 panic writes a snapshot)
//!   OPENBF_LOG=0                  the shell and a LAN launch write no session
//!                                 log (default: stdout and stderr are also
//!                                 kept in openbf_data/logs, the newest 5;
//!                                 game::session_log)
//!   OPENBF_SQUAD_MARKER=1|0       that marker alone: 1 shows it without dev
//!                                 mode, 0 hides it in dev mode
//!   OPENBF_DOORS_SOLID=1          BF2 doors never open: shut walls, as baked
//!                                 (default: they open for a soldier — DR2)
//!   OPENBF_PLNP_MISSION=0         skip the mission's start-of-round `plnp`
//!                                 route blocks (default on — queue DR3B)
//!   OPENBF_WATER_TIME=<seconds>   pin the water's clock (captures)
//!   OPENBF_BENCH_DETAIL=<out.json>  with --bench: raw per-tick CPU and
//!                                 per-frame rows to that file instead of the
//!                                 summary (--bench-frames 0 = sim only). Each row
//!                                 has thread CPU, user instructions (pin to the
//!                                 performance cores) and, in a `--features
//!                                 alloc-count` build, allocations;
//!                                 scripts/perf_matrix.py runs it over every map
//!   OPENBF_FRAMEAB=<state,state..>  with OPENBF_BENCH_DETAIL and
//!                                 OPENBF_GPU_TIMING=1: draw each world step once
//!                                 per state and print each state's price
//!                                 against the first (`base`, `no:<section>`,
//!                                 `order:<order>`, `discard:on`, `scale:<f>`,
//!                                 `foliage:unfiltered`, `tier:<name>`, joined
//!                                 by `~`; render::frame_ab)
//!   OPENBF_BENCH_TOTAL_PER_SIDE=<any>  with OPENBF_BENCH_DETAIL: --ai <n>
//!                                 counts the human, n soldiers a side in all
//!   OPENBF_BENCH_TARGET_TICKS=<n,n..>  with OPENBF_BENCH_DETAIL: these one-based
//!                                 ticks run under `targeted_tick`, for callgrind's
//!                                 --toggle-collect (same work, another symbol)
//!   OPENBF_PROFILE=<file>         dev/tests: one single-profile file instead
//!                                 of the catalog (openbf_data/profiles.ron)
//!   OPENBF_ADAPTER=igpu|dgpu|<name>  the GPU (default: high performance)
//!   OPENBF_GPU_TIMING=1           GPU ms per section of the frame (timestamp
//!                                 queries; `--bench` prints them, the
//!                                 frame profile writes them; card ISPD)
//!   OPENBF_FRAME_PROFILE=<csv>    windowed: a row of CPU and GPU ms per
//!                                 battle frame (game::frame_profile)
//!   OPENBF_NO_VSYNC=1             windowed: present without vsync
//!   OPENBF_PRESENT=fifo|relaxed|mailbox|immediate  windowed: this present
//!                                 mode where the display offers it, to
//!                                 diagnose flicker (default fifo)
//!   WGPU_BACKEND=vulkan|dx12|metal  the graphics API (default: the
//!                                 platform's primary ones)
//!   OPENBF_WINDOW_SIZE=WxH        windowed: the first window size in
//!                                 physical pixels, not maximized (default:
//!                                 maximized, restoring to 1280x720 logical)
//!   OPENBF_FLYER_BOTS=0           bots stay out of flyers, for a run measuring a
//!                                 map's ground war alone (default: they fly)
//!   OPENBF_AUTOPILOT=1            dev mode, windowed: a scripted pad drives the
//!                                 player (card HITCH; default off)
//!   OPENBF_QUIT_AT=<seconds>      dev mode, windowed: quit when the battle
//!                                 clock reaches it (default never)
//!   OPENBF_FRAME_RECORD=0         no frame-time record in dev mode (default on;
//!                                 game::frame_profile)
//!   OPENBF_LOD=0|ps2              far-scene LOWD switch: 0 = off, ps2 = the
//!                                 PS2's distance (default classic-plus; card LOD)
//!   OPENBF_RENDER_BLEND=0         windowed: draw ticks, no blend between them
//!                                 (default on; game::render_blend)
//!   OPENBF_MATCHLOG=0             no match log in dev mode (default on;
//!                                 game::matchlog)
//!   OPENBF_SESSION_STATS=0|1      0: no session stats (default on in dev
//!                                 mode for rounds played; game::session_stats);
//!                                 1: on, also for headless --seconds and
//!                                 --net-host / --net-join rounds
//!   MUSIC_LOG=<team>              headless: log the music manager's changes
//!                                 for that team; OPENBF_SOUND_ROOT=<dir> reads
//!                                 a scratch bake's `<map>/sounds`
//!   SQUAD_TRACE=<any>             with --walk-replay: the squad trace above
//!                                 (set at all = on, even "0")
//!   OPENBF_DEV_FAMBAA_DESTROY_AT=<tick>  with --walk-replay on BF1 Naboo Plains:
//!                                 destroy every fambaa after that tick (captures)
//!   OPENBF_WALK_STATE_HASHES=1     with --walk-replay: print the complete sim
//!                                 hash after every tick for capture comparisons
//!   OPENBF_WALK_FEET_Y=<metres>    with --walk-replay: start at an explicit
//!                                 floor height for indoor capture scripts
//!   OPENBF_HARD_SHADOWS=0          use the previous shadow mode in headless walk replays
// Test code may use f32::max/min; the sim may not (clippy.toml, LAN_MULTIPLAYER.md §7).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

// Split by queue SPL2 (2026-09-23, a pure move). This file keeps the CLI:
// `main`, the flag parsers, and `ViewerArgs` and `BattleSetup`, which every
// mode reads. The modes live in `main/`: `battle` (the battle every mode
// builds and shows), `headless` (`--bench` and every `--headless` run) and
// `windowed` (the shell and the windowed battle). A binary's root module owns
// `src/`, where the library's modules live, so each part is loaded by
// `#[path]`.
#[path = "main/battle.rs"]
mod battle;
#[cfg(feature = "dev-tools")]
#[path = "main/desync_report.rs"]
mod desync_report;
#[cfg(feature = "dev-tools")]
#[path = "main/desync_spawns.rs"]
mod desync_spawns;
#[path = "main/extensions_host.rs"]
mod extensions_host;
#[cfg(feature = "dev-tools")]
#[path = "main/headless.rs"]
mod headless;
#[cfg(feature = "dev-tools")]
#[path = "main/hero_census.rs"]
mod hero_census;
#[cfg(feature = "dev-tools")]
#[path = "main/net_real.rs"]
mod net_real;
#[cfg(feature = "dev-tools")]
#[path = "main/net_soak.rs"]
mod net_soak;
#[path = "main/round_setup.rs"]
mod round_setup;
#[cfg(feature = "dev-tools")]
#[path = "main/sim_trace.rs"]
mod sim_trace;
#[cfg(feature = "dev-tools")]
#[path = "main/static_digest.rs"]
mod static_digest;
#[cfg(feature = "dev-tools")]
#[path = "main/timed_battle.rs"]
mod timed_battle;
#[cfg(feature = "dev-tools")]
#[path = "main/timed_voice.rs"]
mod timed_voice;
#[path = "main/windowed.rs"]
mod windowed;

use anyhow::{anyhow, bail, Context, Result};
#[cfg(feature = "dev-tools")]
use core::sim::{InputLog, PadState, Sim};
use game::viewer::GOLDEN_CAM;
#[cfg(feature = "dev-tools")]
use headless::{run_bench, run_headless};
use std::path::PathBuf;
use windowed::{run_shell, run_windowed};

#[derive(Clone)]
struct ViewerArgs {
    map: PathBuf,
    #[cfg(feature = "dev-tools")]
    headless: bool,
    overrides: extensions::profile::StartupOverrides,
    #[cfg(feature = "dev-tools")]
    seconds: Option<u32>,
    #[cfg(feature = "dev-tools")]
    capture_frame: Option<PathBuf>,
    walk: bool,
    seed: u32,
    /// `--difficulty <easy|normal|hard|elite>`: the round's tier. `None` =
    /// take the profile's (PLAN "PHASE C DESIGN" decision 4).
    difficulty: Option<core::skill::Difficulty>,
    cheats: core::sim::Cheats,
    spawn: (f32, f32),
    spawn_set: bool,
    ai: Option<u32>,
    ai_cap: Option<u32>,
    /// `--tickets <n>` for both teams; `None` = the mission's.
    tickets: Option<u32>,
    /// `--time-limit <minutes>`: the conquest time limit; 0 = Off (default).
    time_limit: u32,
    #[cfg(feature = "dev-tools")]
    events: Option<PathBuf>,
    #[cfg(feature = "dev-tools")]
    cam_set: bool,
    #[cfg(feature = "dev-tools")]
    cam_overview: bool,
    #[cfg(feature = "dev-tools")]
    hud: bool,
    mode: String,
    teams: Option<[String; 2]>,
    classes: Option<PathBuf>,
    mission: Option<PathBuf>,
    vehicle: Option<String>,
    #[cfg(feature = "dev-tools")]
    walk_replay: Option<PathBuf>,
    #[cfg(feature = "dev-tools")]
    capture_series: Option<(u64, PathBuf)>,
    /// `--capture-orbit <frames>,<dir>`: headless, one PNG per frame of a
    /// full circle around the map, framed by the same `overview_camera`
    /// logic the gallery uses. The Tier-4 flythrough path.
    #[cfg(feature = "dev-tools")]
    capture_orbit: Option<(u32, PathBuf)>,
    cam: (f32, f32, f32, f32, f32),
    #[cfg(feature = "dev-tools")]
    size: (u32, u32),
    /// `--bench`: measure load/tick/frame cost instead of playing. See
    /// game::bench; `OPENBF_ADAPTER` selects which GPU is measured.
    #[cfg(feature = "dev-tools")]
    bench: bool,
    #[cfg(feature = "dev-tools")]
    bench_frames: u32,
    #[cfg(feature = "dev-tools")]
    bench_ticks: u32,
    /// `--no-cull`: submit every draw, so culling's effect can be measured on
    /// the same scene rather than argued about.
    #[cfg(feature = "dev-tools")]
    no_cull: bool,
    /// `--scene-report`: headless census of what a map actually draws —
    /// framing, orbit occlusion, and every draw that resolves NO texture and
    /// falls back to a flat colour. Prints and exits; renders nothing.
    #[cfg(feature = "dev-tools")]
    scene_report: bool,
    /// `--bench-player-cam`: measure from the player's eye instead of the
    /// auto-framed overview. The overview sees the WHOLE map, so it is the
    /// one camera where frustum culling can never help — measuring culling
    /// from it would be measuring nothing.
    #[cfg(feature = "dev-tools")]
    bench_player_cam: bool,
    /// `--bench-toggle`: compare one feature off and on (`game::bench::Toggle`).
    #[cfg(feature = "dev-tools")]
    bench_toggle: Option<&'static str>,
    /// `--bench-views <1..4>`: with OPENBF_BENCH_DETAIL, seat that many local players and draw
    /// each frame as the splitscreen window does, one view per cell (`render_view`).
    #[cfg(feature = "dev-tools")]
    bench_views: usize,
    /// `--bench-scale <f>`: the world's render scale for the bench (`set_world_scale`).
    #[cfg(feature = "dev-tools")]
    bench_scale: Option<f32>,
    /// `--xl`: the round's population as the shell's XL mode sets it (with `--mission`).
    xl: bool,
    /// `--team-size <pct>`: the shell's Team Size percentage.
    team_size: Option<u32>,
    /// `--bench-pipelined`: with OPENBF_BENCH_DETAIL, frames as the window runs them.
    #[cfg(feature = "dev-tools")]
    bench_pipelined: bool,
    /// `--bench-seconds <s>`: the pipelined run's length.
    #[cfg(feature = "dev-tools")]
    bench_seconds: f32,
    /// `--bench-lockstep <n>`: the pipelined run is n frames of one tick each on a fixed clock.
    #[cfg(feature = "dev-tools")]
    bench_lockstep: Option<u32>,
    /// `--bench-governor`: the pipelined run's scale follows automatic quality
    /// (`game::quality_governor`) as the window's does, from `--bench-scale` or 1.0,
    /// then the graphics tier's ladder (the forced tier's, else Medium's).
    #[cfg(feature = "dev-tools")]
    bench_governor: bool,
    /// `--bench-seats <idle|script|ai>`: who drives the local players' pads.
    #[cfg(feature = "dev-tools")]
    bench_seats: &'static str,
}

/// A player entry point (the shell, a LAN launch) with its session log
/// (`game::session_log`): an error is printed as `main`'s own would be,
/// before the log lets go of the streams.
fn logged(run: impl FnOnce() -> Result<()>) -> Result<()> {
    let log = game::session_log::start();
    let result = run();
    if log.is_some() {
        if let Err(e) = &result {
            eprintln!("Error: {e:?}");
            game::session_log::finish();
            std::process::exit(1);
        }
        game::session_log::finish();
    }
    result
}

/// Debug splitscreen (issue #194): `--local-players <2..=4>` seats that many people on the
/// windowed battle and `--local-keyboard` makes player 0 the keyboard-and-mouse player. Both are
/// taken out of the arguments wherever they stand, so every windowed entry accepts them.
fn split_flags(args: Vec<String>) -> Result<Vec<String>> {
    let mut rest = Vec::with_capacity(args.len());
    let (mut players, mut keyboard) = (None, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--local-players" => {
                let n: usize = it
                    .next()
                    .context("--local-players <2..4>")?
                    .parse()
                    .context("--local-players <2..4>")?;
                if !(2..=4).contains(&n) {
                    bail!("--local-players takes 2, 3 or 4");
                }
                players = Some(n);
            }
            "--local-keyboard" => keyboard = true,
            _ => rest.push(a),
        }
    }
    match players {
        Some(n) => windowed::set_split_config(n, keyboard),
        None if keyboard => bail!("--local-keyboard needs --local-players"),
        None => {}
    }
    Ok(rest)
}

/// `--graphics-tier <low|medium|high|ultra>` (issue #198): draw that tier
/// for this run, whatever the profile says, never saved
/// (`game::graphics_tier::force`). Taken out of the arguments wherever it
/// stands, so every entry accepts it.
fn graphics_tier_flag(args: Vec<String>) -> Result<Vec<String>> {
    let mut rest = Vec::with_capacity(args.len());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--graphics-tier" {
            let name = it
                .next()
                .context("--graphics-tier <low|medium|high|ultra>")?;
            let tier = game::graphics_tier::GraphicsTier::parse(&name)
                .with_context(|| format!("--graphics-tier: unknown tier {name:?}"))?;
            game::graphics_tier::force(tier);
        } else {
            rest.push(a);
        }
    }
    Ok(rest)
}

fn main() -> Result<()> {
    // A packed build (card PACK) serves the default data directories from its
    // own file when they are not directories here; a dev checkout reads them.
    pak::mount(std::path::Path::new("assets_baked"), "assets_baked");
    pak::mount(std::path::Path::new("missions"), "missions");
    // Visual pack look data (game::pack_look), outside the game data.
    pak::mount(std::path::Path::new("visual_stock"), "visual_stock");
    // Session stats (on with dev mode) and a packed build's match logs:
    // files over 7 days old go at launch.
    game::session_stats::prune_at_launch();
    game::matchlog::prune_at_launch();
    game::blackbox::warm_checkout();
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (args, global_overrides, vr_requested, no_mods) = extract_extension_flags(&raw_args)?;
    if vr_requested && args.iter().any(|a| a == "--local-players") {
        bail!("--vr plays one player: it does not combine with --local-players");
    }
    let args = split_flags(args)?;
    let args = graphics_tier_flag(args)?;
    let mut it = args.iter();
    let a = it.next().cloned().unwrap_or_else(|| "--shell".to_string());
    if vr_requested
        && matches!(
            a.as_str(),
            "--write-pack"
                | "--aim-replay"
                | "--sim-trace"
                | "--net-soak"
                | "--static-digest"
                | "--net-host"
                | "--net-join"
                | "--desync-report"
                | "--desync-spawns"
                | "--sim-hash"
                | "--replay"
                | "--headless"
        )
    {
        bail!("--vr requires an interactive windowed session");
    }
    match a.as_str() {
        "--list-extensions" => extensions_host::print_extensions_ron(),
        "--shell" => {
            let mut assets = PathBuf::from("assets_baked");
            let mut missions = PathBuf::from("missions");
            let rest = if args.first().is_some_and(|s| s == "--shell") {
                &args[1..]
            } else {
                args.as_slice()
            };
            let mut shell_it = rest.iter();
            while let Some(f) = shell_it.next() {
                match f.as_str() {
                    "--assets" => {
                        assets = PathBuf::from(shell_it.next().context("--assets <dir>")?)
                    }
                    "--missions" => {
                        missions = PathBuf::from(shell_it.next().context("--missions <dir>")?)
                    }
                    other => bail!("unknown shell flag: {other}"),
                }
            }
            logged(|| {
                let resolved = extensions_host::resolve_startup(&global_overrides, true)?;
                run_shell(assets, missions, resolved, no_mods)
            })
        }
        "--render-icon" => {
            let usage = "--render-icon <out.png> [--assets <dir>] [--size <px>]";
            let out = PathBuf::from(it.next().context(usage)?);
            let mut assets = PathBuf::from("assets_baked");
            let mut size = game::icon::ICON_SIZE;
            while let Some(f) = it.next() {
                match f.as_str() {
                    "--assets" => assets = PathBuf::from(it.next().context(usage)?),
                    "--size" => size = it.next().context(usage)?.parse().context("--size")?,
                    other => bail!("unknown --render-icon flag: {other}"),
                }
            }
            let rgba = game::icon::render_icon(&assets, size)?;
            let png = render::encode_png(&rgba, size, size).map_err(|e| anyhow!("png: {e}"))?;
            if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&out, png).with_context(|| out.display().to_string())?;
            println!("icon: {}", out.display());
            Ok(())
        }
        "--write-pack" => {
            // Card PACK (the launcher's setup runs it): copy this executable to
            // <out> with each <name>=<dir> appended as the archive's <name>/.
            let usage = "--write-pack <out> [--pak <file>] [--split-at <bytes>] [--replacements <json>] <name>=<dir>...";
            let out = PathBuf::from(it.next().context(usage)?);
            let mut pak_file = out.with_file_name(pak::PAK_NAME);
            let mut split_at = pak::SINGLE_FILE_LIMIT;
            let mut replacements = None;
            let mut entries = Vec::new();
            while let Some(spec) = it.next() {
                match spec.as_str() {
                    "--pak" => pak_file = PathBuf::from(it.next().context(usage)?),
                    "--replacements" => {
                        if replacements.is_some() {
                            bail!("--replacements supplied twice");
                        }
                        replacements = Some(PathBuf::from(it.next().context(usage)?));
                    }
                    "--split-at" => {
                        split_at = it.next().context(usage)?.parse().context("--split-at")?
                    }
                    _ => {
                        let (name, dir) = spec.split_once('=').context(usage)?;
                        entries.extend(
                            pak::collect(std::path::Path::new(dir), name)
                                .with_context(|| dir.to_string())?,
                        );
                    }
                }
            }
            if let Some(mapping) = replacements {
                game::assets::presentation::prepare_pack(&mut entries, &mapping)?;
                for index in pak::replace_sources(&mut entries, &mapping)? {
                    let (name, source) = &entries[index];
                    if name.ends_with(".glb") {
                        // Use the real importer before opening any output; Python checks compatibility.
                        game::assets::load_glb(source)
                            .with_context(|| format!("replacement {name}: {}", source.display()))?;
                    }
                }
            }
            let exe = std::env::current_exe()?;
            let layout = pak::write_pack_at(&exe, &out, &pak_file, &entries, split_at)
                .with_context(|| out.display().to_string())?;
            match layout {
                pak::PackLayout::SingleFile => {
                    println!("packed {} files into {}", entries.len(), out.display())
                }
                pak::PackLayout::Beside => println!(
                    "packed {} files into {} beside {}",
                    entries.len(),
                    pak_file.display(),
                    out.display()
                ),
            }
            Ok(())
        }
        #[cfg(feature = "dev-tools")]
        "--aim-replay" => headless::run_aim_replay(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--sim-trace" => sim_trace::run(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--net-soak" => net_soak::run(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--static-digest" => static_digest::run(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--net-host" => net_real::host(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--net-join" => net_real::join(&args[1..]),
        "--lan-host" => logged(|| windowed::run_lan(&args[1..], true, no_mods)),
        "--lan-join" => logged(|| windowed::run_lan(&args[1..], false, no_mods)),
        #[cfg(feature = "dev-tools")]
        "--desync-report" => desync_report::run(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--desync-spawns" => desync_spawns::run(&args[1..]),
        #[cfg(feature = "dev-tools")]
        "--sim-hash" => {
            let n: u64 = it
                .next()
                .context("--sim-hash <ticks>")?
                .parse()
                .context("tick count")?;
            let mut sim = Sim::new(42);
            let idle = [PadState::default()];
            for _ in 0..n {
                sim.step(&idle);
            }
            println!("{:016x}", sim.hash());
            Ok(())
        }
        #[cfg(feature = "dev-tools")]
        "--replay" => {
            let path = it.next().context("--replay <log.ron>")?;
            let log: InputLog =
                ron::from_str(&std::fs::read_to_string(path)?).context("parse input log")?;
            println!("{:016x}", Sim::run_log(&log));
            Ok(())
        }
        "--map" => {
            let mut v = ViewerArgs {
                map: PathBuf::from(it.next().context("--map <baked-dir>")?),
                #[cfg(feature = "dev-tools")]
                headless: false,
                overrides: global_overrides.clone(),
                #[cfg(feature = "dev-tools")]
                seconds: None,
                #[cfg(feature = "dev-tools")]
                capture_frame: None,
                walk: vr_requested,
                seed: 42,
                difficulty: None,
                cheats: core::sim::Cheats::default(),
                spawn: (-140.0, 230.0),
                spawn_set: false,
                #[cfg(feature = "dev-tools")]
                bench: false,
                #[cfg(feature = "dev-tools")]
                bench_frames: 240,
                #[cfg(feature = "dev-tools")]
                bench_ticks: 900,
                #[cfg(feature = "dev-tools")]
                no_cull: false,
                #[cfg(feature = "dev-tools")]
                scene_report: false,
                #[cfg(feature = "dev-tools")]
                bench_player_cam: false,
                #[cfg(feature = "dev-tools")]
                bench_toggle: None,
                #[cfg(feature = "dev-tools")]
                bench_views: 1,
                #[cfg(feature = "dev-tools")]
                bench_scale: None,
                xl: false,
                team_size: None,
                #[cfg(feature = "dev-tools")]
                bench_pipelined: false,
                #[cfg(feature = "dev-tools")]
                bench_seconds: 90.0,
                #[cfg(feature = "dev-tools")]
                bench_lockstep: None,
                #[cfg(feature = "dev-tools")]
                bench_governor: false,
                #[cfg(feature = "dev-tools")]
                bench_seats: "idle",
                ai: None,
                ai_cap: None,
                tickets: None,
                time_limit: 0,
                #[cfg(feature = "dev-tools")]
                events: None,
                #[cfg(feature = "dev-tools")]
                cam_set: false,
                #[cfg(feature = "dev-tools")]
                cam_overview: false,
                #[cfg(feature = "dev-tools")]
                hud: false,
                mode: "con".to_string(),
                teams: None,
                classes: None,
                mission: None,
                vehicle: None,
                #[cfg(feature = "dev-tools")]
                walk_replay: None,
                #[cfg(feature = "dev-tools")]
                capture_series: None,
                #[cfg(feature = "dev-tools")]
                capture_orbit: None,
                cam: GOLDEN_CAM,
                #[cfg(feature = "dev-tools")]
                size: (1280, 720),
            };
            // Flags only the detailed bench reads; any of them without it is refused.
            #[cfg(feature = "dev-tools")]
            let mut detail_only: Vec<&str> = Vec::new();
            while let Some(f) = it.next() {
                match f.as_str() {
                    #[cfg(feature = "dev-tools")]
                    "--headless" => v.headless = true,
                    #[cfg(feature = "dev-tools")]
                    "--seconds" => {
                        v.seconds = Some(it.next().context("--seconds <n>")?.parse()?);
                    }
                    "--walk" => v.walk = true,
                    #[cfg(feature = "dev-tools")]
                    "--hud" => v.hud = true,
                    "--seed" => v.seed = it.next().context("--seed <n>")?.parse()?,
                    "--difficulty" => {
                        let a = it.next().context("--difficulty <easy|normal|hard|elite>")?;
                        v.difficulty = Some(
                            core::skill::Difficulty::parse(a)
                                .with_context(|| format!("--difficulty: unknown tier {a:?}"))?,
                        );
                    }
                    "--ai" => v.ai = Some(it.next().context("--ai <n>")?.parse()?),
                    "--ai-cap" => {
                        let n: u32 = it.next().context("--ai-cap <n>")?.parse()?;
                        if n == 0 {
                            bail!("--ai-cap 0: a round with no live AI is not a workload");
                        }
                        v.ai_cap = Some(n);
                    }
                    "--tickets" => {
                        let n: u32 = it.next().context("--tickets <n>")?.parse()?;
                        if n == 0 {
                            bail!(
                                "--tickets 0: a round with no reinforcements cannot spawn anyone"
                            );
                        }
                        v.tickets = Some(n);
                    }
                    "--time-limit" => {
                        v.time_limit = it.next().context("--time-limit <minutes>")?.parse()?
                    }
                    "--mode" => v.mode = it.next().context("--mode <name>")?.to_string(),
                    "--teams" => {
                        let arg = it.next().context("--teams a,b")?;
                        let (a, b) = arg.split_once(',').context("--teams a,b")?;
                        v.teams = Some([a.trim().to_string(), b.trim().to_string()]);
                    }
                    "--classes" => {
                        v.classes = Some(PathBuf::from(it.next().context("--classes <dir>")?))
                    }
                    "--mission" => {
                        v.mission = Some(PathBuf::from(it.next().context("--mission <file>")?))
                    }
                    "--vehicle" => {
                        v.vehicle = Some(it.next().context("--vehicle <name>")?.to_string());
                        v.walk = true;
                    }
                    #[cfg(feature = "dev-tools")]
                    "--events" => {
                        v.events = Some(PathBuf::from(it.next().context("--events <file>")?))
                    }
                    "--cheat" => v.cheats = parse_cheats(it.next().context("--cheat <list>")?)?,
                    #[cfg(feature = "dev-tools")]
                    "--capture-frame" => {
                        v.capture_frame = Some(PathBuf::from(
                            it.next().context("--capture-frame <out.png>")?,
                        ));
                    }
                    #[cfg(feature = "dev-tools")]
                    "--walk-replay" => {
                        v.walk_replay =
                            Some(PathBuf::from(it.next().context("--walk-replay <log.ron>")?));
                    }
                    #[cfg(feature = "dev-tools")]
                    "--capture-series" => {
                        let arg = it.next().context("--capture-series <n>,<dir>")?;
                        let (n, dir) = arg.split_once(',').context("--capture-series <n>,<dir>")?;
                        v.capture_series =
                            Some((n.parse().context("series interval")?, dir.into()));
                    }
                    "--spawn" => {
                        let arg = it.next().context("--spawn x,z")?;
                        let (x, z) = arg.split_once(',').context("--spawn x,z")?;
                        v.spawn = (x.trim().parse()?, z.trim().parse()?);
                        v.spawn_set = true;
                    }
                    "--cam" => {
                        v.cam = parse_cam(it.next().context("--cam x,y,z,yaw,pitch")?)?;
                        #[cfg(feature = "dev-tools")]
                        {
                            v.cam_set = true;
                        }
                    }
                    // Frame the whole map from its baked bounds (map bring-up).
                    #[cfg(feature = "dev-tools")]
                    "--cam-overview" => v.cam_overview = true,
                    #[cfg(feature = "dev-tools")]
                    "--capture-orbit" => {
                        let a = it.next().context("--capture-orbit <frames>,<dir>")?;
                        let (n, dir) = a
                            .split_once(',')
                            .context("--capture-orbit <frames>,<dir>")?;
                        v.capture_orbit =
                            Some((n.parse().context("orbit frame count")?, PathBuf::from(dir)));
                        v.headless = true;
                    }
                    #[cfg(feature = "dev-tools")]
                    "--scene-report" => {
                        v.scene_report = true;
                        v.headless = true;
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench" => v.bench = true,
                    #[cfg(feature = "dev-tools")]
                    "--no-cull" => v.no_cull = true,
                    #[cfg(feature = "dev-tools")]
                    "--bench-player-cam" => v.bench_player_cam = true,
                    #[cfg(feature = "dev-tools")]
                    "--bench-views" => {
                        detail_only.push("--bench-views");
                        v.bench_views = it.next().context("--bench-views <1..4>")?.parse()?;
                        if !(1..=4).contains(&v.bench_views) {
                            bail!("--bench-views takes 1 to 4");
                        }
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-scale" => {
                        v.bench_scale = Some(it.next().context("--bench-scale <f>")?.parse()?)
                    }
                    "--xl" => v.xl = true,
                    #[cfg(feature = "dev-tools")]
                    "--bench-pipelined" => {
                        detail_only.push("--bench-pipelined");
                        v.bench_pipelined = true
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-governor" => {
                        detail_only.push("--bench-governor");
                        v.bench_governor = true
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-seconds" => {
                        detail_only.push("--bench-seconds");
                        v.bench_seconds = it.next().context("--bench-seconds <s>")?.parse()?
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-lockstep" => {
                        detail_only.push("--bench-lockstep");
                        v.bench_lockstep =
                            Some(it.next().context("--bench-lockstep <frames>")?.parse()?)
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-seats" => {
                        detail_only.push("--bench-seats");
                        v.bench_seats = match it.next().context("--bench-seats <who>")?.as_str() {
                            "idle" => "idle",
                            "script" => "script",
                            "ai" => "ai",
                            other => bail!("--bench-seats takes idle, script or ai, not {other}"),
                        }
                    }
                    "--team-size" => {
                        v.team_size = Some(it.next().context("--team-size <pct>")?.parse()?)
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-toggle" => {
                        v.bench_toggle =
                            Some(match it.next().context("--bench-toggle <what>")?.as_str() {
                                "shadows" => "shadows",
                                "soldier-lod" => "soldier-lod",
                                other => bail!("--bench-toggle: unknown feature {other:?}"),
                            })
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-frames" => {
                        v.bench_frames = it.next().context("--bench-frames <n>")?.parse()?
                    }
                    #[cfg(feature = "dev-tools")]
                    "--bench-ticks" => {
                        v.bench_ticks = it.next().context("--bench-ticks <n>")?.parse()?
                    }
                    #[cfg(feature = "dev-tools")]
                    "--size" => v.size = parse_size(it.next().context("--size WxH")?)?,
                    other => bail!("unknown viewer flag: {other}"),
                }
            }
            #[cfg(feature = "dev-tools")]
            {
                let interactive = v.seconds.is_none() && !v.bench && !v.headless;
                if !interactive
                    && v.overrides
                        .enable
                        .iter()
                        .any(|id| id == extensions::OPENBF_VR_ID)
                {
                    bail!("--vr requires an interactive game");
                }
                // The detailed bench (OPENBF_BENCH_DETAIL) captures its last frame too.
                let detailed = v.bench && std::env::var_os("OPENBF_BENCH_DETAIL").is_some();
                if v.capture_frame.is_some() && !v.headless && v.bench_toggle.is_none() && !detailed
                {
                    bail!(
                        "--capture-frame requires --headless, --bench-toggle or OPENBF_BENCH_DETAIL"
                    );
                }
                if let (false, Some(flag)) = (detailed, detail_only.first()) {
                    bail!("{flag} requires --bench with OPENBF_BENCH_DETAIL");
                }
                // The detailed bench captures only a frame it draws.
                let draws = v.bench_frames > 0 || v.bench_pipelined;
                if v.capture_frame.is_some()
                    && detailed
                    && !v.headless
                    && v.bench_toggle.is_none()
                    && !draws
                {
                    bail!("--capture-frame with OPENBF_BENCH_DETAIL requires --bench-frames or --bench-pipelined");
                }
            }
            let assets_root = v
                .map
                .parent()
                .filter(|p| p.join("common_bf2").is_dir() || p.join("common_bf1").is_dir())
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("assets_baked"));
            let _ = game::mods_runtime::mount_enabled_mods(
                &extensions::profile::discover_data_dir(),
                &assets_root,
                std::path::Path::new("missions"),
                no_mods,
            );
            #[cfg(feature = "dev-tools")]
            if let Some(seconds) = v.seconds {
                if !v.headless {
                    bail!("--seconds requires --headless");
                }
                return timed_battle::run(&v, seconds);
            } else if v.bench {
                return run_bench(&v);
            } else if v.headless {
                return run_headless(&v);
            }
            let resolved = extensions_host::resolve_startup(&v.overrides, true)?;
            run_windowed(v, resolved)
        }
        other => bail!("unknown flag: {other}"),
    }
}

fn extract_extension_flags(
    args: &[String],
) -> Result<(
    Vec<String>,
    extensions::profile::StartupOverrides,
    bool,
    bool,
)> {
    let mut rest = Vec::with_capacity(args.len());
    let mut overrides = extensions::profile::StartupOverrides::default();
    let mut vr_requested = false;
    let mut no_mods = false;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--vr" => {
                overrides.enable.push(extensions::OPENBF_VR_ID.to_string());
                vr_requested = true;
            }
            "--desktop" | "--no-vr" => {
                overrides.force_desktop = true;
            }
            "--no-mods" => {
                no_mods = true;
            }
            "--enable-ext" => {
                let id = it.next().context("--enable-ext <id>")?.clone();
                if id == extensions::OPENBF_VR_ID {
                    vr_requested = true;
                }
                overrides.enable.push(id);
            }
            "--disable-ext" => {
                let id = it.next().context("--disable-ext <id>")?.clone();
                overrides.disable.push(id);
            }
            _ => rest.push(flag.clone()),
        }
    }
    Ok((rest, overrides, vr_requested, no_mods))
}

#[cfg(test)]
mod cli_extension_flag_tests {
    use super::extract_extension_flags;

    #[test]
    fn desktop_flag_strips_cleanly_before_sim_hash() {
        let args: Vec<String> = ["--desktop", "--sim-hash", "100"]
            .into_iter()
            .map(String::from)
            .collect();
        let (rest, overrides, vr, no_mods) = extract_extension_flags(&args).unwrap();
        assert_eq!(rest, ["--sim-hash", "100"]);
        assert!(overrides.force_desktop);
        assert!(!vr);
        assert!(!no_mods);
    }

    #[test]
    fn vr_flag_marks_vr_requested() {
        let args: Vec<String> = ["--vr", "--no-mods", "--headless"]
            .into_iter()
            .map(String::from)
            .collect();
        let (rest, overrides, vr, no_mods) = extract_extension_flags(&args).unwrap();
        assert_eq!(rest, ["--headless"]);
        assert!(overrides
            .enable
            .iter()
            .any(|id| id == extensions::OPENBF_VR_ID));
        assert!(vr);
        assert!(no_mods);
    }
}

fn parse_cam(s: &str) -> Result<(f32, f32, f32, f32, f32)> {
    let p: Vec<f32> = s
        .split(',')
        .map(|t| t.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .map_err(|e| anyhow!("--cam: {e}"))?;
    if p.len() != 5 {
        bail!(
            "--cam wants x,y,z,yaw,pitch (degrees), got {} values",
            p.len()
        );
    }
    Ok((p[0], p[1], p[2], p[3], p[4]))
}

fn parse_cheats(s: &str) -> Result<core::sim::Cheats> {
    let mut c = core::sim::Cheats::default();
    for item in s.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        match item {
            "invincible" | "god" => c.invincible = true,
            "ammo" | "infinite_ammo" => c.infinite_ammo = true,
            "clip" | "no_reload" => c.no_reload = true,
            "run" | "stamina" => c.infinite_stamina = true,
            "all" | "classes" => c.all_classes = true,
            "awards" => c.all_awards = true,
            "damage" | "damage_award" | "war_hero" => c.damage_award = true,
            "guardian" | "defense_award" => c.defense_award = true,
            "endurance" | "energy_award" => c.energy_award = true,
            "technician" | "vehicle_award" => c.vehicle_award = true,
            other => {
                bail!(
                    "unknown cheat: {other} (invincible, ammo, clip, run, all, awards, damage, \
                     guardian, endurance, technician)"
                )
            }
        }
    }
    Ok(c)
}

#[cfg(feature = "dev-tools")]
fn parse_size(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X']).context("--size WxH")?;
    Ok((w.parse()?, h.parse()?))
}

/// Sim setup shared by the windowed and headless walk/battle paths.
#[derive(Clone)]
struct BattleSetup {
    seed: u32,
    /// The round's difficulty tier (D2). `--difficulty` wins over the
    /// profile; `None` at neither is `Difficulty::default()` (Normal).
    difficulty: core::skill::Difficulty,
    /// The player's start (x, z) before the opening wave moves them.
    spawn: (f32, f32),
    /// A `--spawn` pin: the player stays at `spawn`.
    spawn_set: bool,
    ai: Option<u32>,
    /// Explicit CLI alive-AI limit for stress runs. Interactive battles use
    /// the map-relative combatant percentage; other CLI launches use the mission.
    ai_cap: Option<u32>,
    team_size_pct: Option<u32>,
    xl: bool,
    /// Explicit --tickets wins over the mission's (and ignores
    /// `ticket_pct`). `None` = the mission's, or `battle::DEFAULT_TICKETS`
    /// without one.
    tickets: Option<u32>,
    /// The shell's reinforcement % (`con_mult`, 10..500, default 100):
    /// scales each team's calibrated map count (mission count on the legacy CLI),
    /// or the default count without a mission
    /// (queue TLO, `core::sim::scale_reinforcements`).
    ticket_pct: u32,
    /// The conquest time limit in minutes; 0 = Off (queue TLO).
    time_limit: u32,
    space_score_limit: u32,
    cheats: core::sim::Cheats,
    teams: Option<[String; 2]>,
    classes_dir: PathBuf,
    mission: Option<game::mission::MissionDef>,
    vehicle: Option<String>,
    /// The mission's file name, for the black box header (card ERAM).
    mission_file: Option<String>,
    /// The sim team the player's army sits on: 1 when the shell picked a
    /// mission's own pair the other way round (`game::mission::pick`).
    player_team: u8,
    /// The session's hero rules (`game::heroes::rules`); `None` = Heroes
    /// Off, no hero installed. The CLI takes the retail defaults.
    heroes: Option<core::sim::heroes::HeroRules>,
    /// Include installed DLC heroes in Hero Assault.
    dlc_heroes: bool,
    /// A LAN round (`round_setup::battle_setup`): the sim's
    /// `netplay_rows` (issue #171, the LAN marker), set before the opening wave
    /// spawns so its bots take the LAN rows. False for single player.
    netplay_rows: bool,
    /// A LAN round's humans besides slot 0, per team
    /// (`game::netplay::joining_humans`): the opening wave counts them for
    /// its rows (issue #171), as they are seated only after it spawns.
    /// `[0; 2]` for single player.
    opening_humans: [u8; 2],
    score_limit: u32,
    /// Galactic Conquest round configuration (`None` for Instant Action / Campaign).
    gc: Option<game::gc_battle::GcRound>,
}

/// A path's last component as text.
fn file_name(p: &std::path::Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

impl BattleSetup {
    /// Every option at its default: no mission, no pinned spawn, the
    /// retail hero rules. Callers set what differs with `..base`.
    fn base(seed: u32, difficulty: core::skill::Difficulty, classes_dir: PathBuf) -> Self {
        Self {
            seed,
            difficulty,
            spawn: (0.0, 0.0),
            spawn_set: false,
            ai: None,
            ai_cap: None,
            team_size_pct: None,
            xl: false,
            tickets: None,
            ticket_pct: 100,
            time_limit: 0,
            space_score_limit: core::sim::DEFAULT_SCORE_LIMIT,
            cheats: core::sim::Cheats::default(),
            teams: None,
            classes_dir,
            mission: None,
            vehicle: None,
            mission_file: None,
            player_team: 0,
            heroes: Some(core::sim::heroes::HeroRules::default()),
            dlc_heroes: false,
            netplay_rows: false,
            opening_humans: [0; 2],
            score_limit: core::sim::deathmatch::ASSAULT_SCORE_LIMIT,
            gc: None,
        }
    }

    fn from_args(v: &ViewerArgs, seed: u32) -> Result<Self> {
        let mission_file = v.mission.clone().or_else(|| {
            (v.mode == "eli").then(|| {
                let root = v
                    .map
                    .parent()
                    .and_then(std::path::Path::parent)
                    .unwrap_or_else(|| std::path::Path::new(""));
                root.join("missions").join(format!(
                    "{}_{}.ron",
                    file_name(&v.map).unwrap_or_default(),
                    v.mode
                ))
            })
        });
        let mission = mission_file
            .as_deref()
            .map(game::mission::MissionDef::load)
            .transpose()?;
        if let Some(mission) = mission.as_ref().filter(|m| {
            matches!(v.mode.as_str(), "eli" | "hunt") || m.is_hero_assault() || m.is_hunt()
        }) {
            anyhow::ensure!(
                mission.mode == v.mode,
                "mission mode {} differs from --mode {}",
                mission.mode,
                v.mode
            );
        }
        // `--teams` naming the mission's own pair the other way round seats
        // the first army on its own team, as the shell does (card ERAM).
        let own_seat = match (&mission, &v.teams) {
            (Some(m), Some(t)) => {
                game::mission::pick_index(&[m.factions()], [t[0].as_str(), t[1].as_str()])
                    .is_some_and(|(_, seat, _)| seat == 1)
            }
            _ => false,
        };
        let classes_dir = v.classes.clone().unwrap_or_else(|| {
            v.map
                .parent()
                .map(|p| p.join("classes"))
                .unwrap_or_else(|| PathBuf::from("classes"))
        });
        Ok(Self {
            spawn: v.spawn,
            spawn_set: v.spawn_set,
            ai: v.ai,
            ai_cap: v.ai_cap,
            team_size_pct: v.team_size.or(v.xl.then_some(100)),
            xl: v.xl,
            tickets: v.tickets,
            time_limit: v.time_limit,
            cheats: v.cheats,
            teams: v
                .teams
                .clone()
                .filter(|_| !own_seat)
                .or_else(|| mission.as_ref().map(|m| m.factions())),
            mission,
            vehicle: v.vehicle.clone(),
            mission_file: mission_file.as_deref().and_then(file_name),
            player_team: u8::from(own_seat),
            dlc_heroes: v.mode == "eli",
            score_limit: if v.mode == "hunt" {
                0
            } else {
                core::sim::deathmatch::ASSAULT_SCORE_LIMIT
            },
            ..Self::base(seed, v.difficulty.unwrap_or_default(), classes_dir)
        })
    }
}
