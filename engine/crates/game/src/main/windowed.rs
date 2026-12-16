//! The windowed game (winit + gilrs): one `App` state machine for the
//! BF2-style shell, the BF1 loading screen and the battle's per-frame loop —
//! [`run_windowed`] for `--map`, [`run_shell`] for the shell — and the glue
//! only a window uses: event sounds, the pause menu's actions and cheat words,
//! the profile autosave and the title-bar line.

#[path = "windowed/display.rs"]
mod display;
#[path = "windowed/events.rs"]
mod events;
#[path = "windowed/split.rs"]
// `pub(crate)`: the detailed bench draws its split frames with `render_views`.
pub(crate) mod split;
#[path = "windowed/xr.rs"]
mod xr;

pub(crate) use split::set_config as set_split_config;

use super::extensions_host::ResolvedStartup;

#[cfg(test)]
use super::battle::load_and_upload;
use super::battle::{
    hud_model, hud_model_for_view, load_hud_view, make_walk, spawn_model, spawn_screen_up,
    squad_icons, stats_pages, upload_world_marker_assets, walk_draws, world_objective_draws,
    WorldMarkerAssets,
};
use super::{BattleSetup, ViewerArgs};
use anyhow::Result;
use core::fmath::FloatExt;
use core::sim::PadState;
use game::viewer::{camera_from, upload_unit_cube, SceneGpu, CLEAR, GOLDEN_CAM};
use game::walk::WalkSim;
use render::{Camera, DrawCmd, MeshHandle, Renderer};
use std::path::PathBuf;
use std::sync::Arc;

/// Start take `take` of Music `music` from the disc, silent-safe: a take
/// the indexes do not hold, or an LVL that is not there, plays nothing.
fn start_take(
    audio: &mut audio::Audio,
    m: &game::music::BattleMusic,
    music: usize,
    take: usize,
    volume_db: f32,
) -> Option<audio::MusicVoice> {
    let track = m.track(music)?;
    let t = track.takes.get(take)?.clone();
    audio
        .play_stream(t, volume_db, track.def.looping)
        .map_err(|e| eprintln!("music: {e:#}"))
        .ok()
}
/// Start the sounds of the tick the sim just stepped (`game::event_sounds`).
/// `muted`: a LAN peer's own units (every local player's, issue #194 B20)
/// whose fire sound this tick the prediction already played (issue #168). `listener` and `view` are every awake local
/// player's ears and views (`TickHook::ears_and_views`).
#[allow(clippy::too_many_arguments)]
fn play_event_sounds(
    audio: &mut audio::Audio,
    sl: &mut game::sounds::SoundLib,
    foley: Option<&mut game::foley::Foley>,
    engines: &mut game::engine_sound::EngineSounds,
    effects: &[(String, glam::Vec3)],
    listener: &game::sounds::Listener,
    view: &game::foley::View,
    walk: &WalkSim,
    muted: &[u32],
) {
    game::event_sounds::each_off_handle(walk, listener.pos, |name, pos| {
        sl.play(audio, name, pos, listener);
    });
    // A human's shots and empty clicks, which share a weapon's handle.
    let mut asks = Vec::new();
    game::event_sounds::weapon_asks(walk, |a| {
        if a.click || !muted.contains(&a.unit) {
            asks.push(a);
        }
    });
    sl.play_weapon_voices(audio, &asks, listener);
    // The hurt and death cries, one voice per unit (card UCRY).
    let mut asks = Vec::new();
    game::event_sounds::cries(walk, |c| {
        let hash = c.name.map_or(0, game::classdb::fnv1a_lowercase);
        asks.push((c.unit, hash, c.pos));
    });
    // The damage regions' chokes share that voice (finding 24).
    game::event_sounds::region_cry_asks(walk, &mut asks, |u| sl.crying(u), |n| sl.has(n));
    sl.play_cries(audio, &asks, listener);
    // The stations' ambient chatter, one handle per station (card PWST).
    sl.play_station_ambient(audio, &game::event_sounds::station_asks(walk), listener);
    // The sounds of the explosions' effects (`Fx::take_sounds`).
    for (name, pos) in effects {
        sl.play(audio, name, *pos, listener);
    }
    // The layers whose delay ends this tick (card WSND).
    sl.update(audio, core::TICK_DT, listener);
    // The vehicles' engine layers (card VSND).
    let mut voices = Vec::new();
    engines.tick(walk, |h, l| sl.engine(h, l), &mut voices);
    sl.loop_voices(audio, &voices, listener);
    // The jets' turn-on and turn-off (card JETP2), at the soldier.
    for s in engines.take_jet_shots() {
        match s.kind {
            game::engine_sound::JetShotKind::Boost { rising } => {
                sl.play_boost(audio, s.unit, &s.name, rising, s.pos, listener);
            }
            _ => {
                sl.play(audio, &s.name, s.pos, listener);
            }
        }
    }
    sl.play_repair_loops(audio, &walk.sim, listener);
    sl.play_shield_loops(audio, &walk.sim, listener);
    sl.play_choke_loops(audio, &game::event_sounds::choke_loops(walk), listener);
    sl.walker_fire_loops(audio, walk, listener);
    sl.play_overheat_loops(audio, &walk.sim, listener);
    sl.play_turret_sounds(audio, walk, listener);
    sl.guided_loops(audio, &walk.sim, listener);
    sl.play_hero_blades(audio, walk, listener);
    sl.play_hero_samples(audio, &game::event_sounds::hero_sample_asks(walk), listener);
    // The soldiers' steps and stance sounds (card FOLY).
    if let Some(foley) = foley {
        foley.tick(walk, view, |s| {
            sl.play_by_hash(audio, s.hash, s.pos, listener);
        });
    }
}

/// The world's ambience streams and loops for the tick the sim just
/// stepped (card AMBS); the battle's end stops every sound
/// (re-ambience-music 0.4).
fn play_ambience(
    audio: &mut audio::Audio,
    sl: &mut game::sounds::SoundLib,
    ambience: &game::ambience::Ambience,
    walk: &WalkSim,
    listener: &game::sounds::Listener,
) {
    if walk.sim.outcome.is_some() {
        sl.stop_ambient();
    } else {
        sl.ambient_voices(audio, ambience, listener);
        if game::dev::on() && walk.sim.tick.is_multiple_of(10 * core::TICK_HZ as u64) {
            eprintln!(
                "ambience: {} of {} emitters sounding",
                sl.ambient_playing(),
                ambience.emitters.len()
            );
        }
    }
}

/// `[ours]` The name the kill feed, the scoreboard and the stats pages give
/// the single player's soldier (slot 0): his profile's name, where the
/// original shows "Player %d". It passes the same filter as a LAN name
/// (trimmed, at most `net::msg::MAX_NAME_CHARS`, `net::msg::valid_name`).
/// `None` in a LAN round, whose humans are named from the session, or for a
/// name the filter refuses, which keeps the "Player 1" fallback.
/// Presentation only.
fn single_player_name(lockstep: bool, profile_name: &str) -> Option<String> {
    if lockstep {
        return None;
    }
    let name: String = profile_name
        .trim()
        .chars()
        .take(net::msg::MAX_NAME_CHARS)
        .collect();
    net::msg::valid_name(&name).then_some(name)
}

/// The playtest black box for the battle about to start — dev mode only
/// (`game::blackbox`, card BLKB); `None` in normal play.
fn start_blackbox(
    scene: &game::assets::Scene,
    walk: &WalkSim,
    mode: &str,
    setup: &BattleSetup,
    sounds: Option<&mut game::sounds::SoundLib>,
) -> Option<game::blackbox::BlackBox> {
    use game::blackbox::{BlackBox, Meta};
    if !game::blackbox::on() {
        return None;
    }
    // The baked directory's name (`bf2_kam1`): what the sweep calls the map.
    let map = scene.dir.file_name().map_or_else(
        || scene.manifest.map.clone(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut meta = Meta::for_run(
        &map,
        mode,
        &scene.manifest.source_game,
        setup.seed,
        setup.difficulty.label(),
    );
    meta.mission = setup.mission_file.clone().unwrap_or_default();
    meta.player_team = setup.player_team;
    let dir = game::blackbox::default_dir();
    println!("blackbox: on, F9 writes {}/last.json", dir.display());
    let mut bb = BlackBox::start(true, meta, walk, scene.collision_body_labels(), dir)?;
    bb.install_panic_hook();
    // Its sound rows (card SNDB): the mixer's starts, by property name.
    if let Some(sl) = sounds {
        sl.handed = Some(Vec::new());
        let root = scene.dir.parent().unwrap_or(&scene.dir).to_path_buf();
        bb.sound_names(game::event_sounds::sound_names(&scene.dir, walk), root);
    }
    Some(bb)
}

/// The match log for the battle about to start (card DPRX,
/// `game::matchlog`): dev mode, unless `OPENBF_MATCHLOG=0`. Follows the
/// player's slot for the whole round.
fn start_matchlog(
    scene: &game::assets::Scene,
    walk: &WalkSim,
    mode: &str,
    setup: &BattleSetup,
) -> Option<game::matchlog::MatchLog> {
    if !game::matchlog::on() {
        return None;
    }
    let map = scene.dir.file_name().map_or_else(
        || scene.manifest.map.clone(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut meta = game::blackbox::Meta::for_run(
        &map,
        mode,
        &scene.manifest.source_game,
        setup.seed,
        setup.difficulty.label(),
    );
    meta.mission = setup.mission_file.clone().unwrap_or_default();
    meta.player_team = setup.player_team;
    let cw = walk
        .teams
        .iter()
        .any(|t| t.faction == "rep" || t.faction == "cis");
    let dir = game::blackbox::default_dir().join("matches");
    let log = game::matchlog::MatchLog::start(
        &meta,
        walk,
        walk.player.index,
        "human",
        if cw { "cw" } else { "gcw" },
        &dir,
    );
    println!("matchlog: on, the round writes {}", log.path().display());
    Some(log)
}

/// The round's session stats (`game::session_stats`): on in every build
/// while dev mode is (`game::dev::DEFAULT_ON`, the V1 switch), off with
/// `OPENBF_SESSION_STATS=0`. `host`: a LAN round's role (`None`: single
/// player).
fn start_session_stats(
    scene: &game::assets::Scene,
    walk: &WalkSim,
    mode: &str,
    setup: &BattleSetup,
    host: Option<bool>,
) -> Option<game::session_stats::SessionStats> {
    if !game::session_stats::on_for_play() {
        return None;
    }
    let map = scene.dir.file_name().map_or_else(
        || scene.manifest.map.clone(),
        |n| n.to_string_lossy().into_owned(),
    );
    let info = game::session_stats::RoundInfo {
        map,
        mode: mode.to_owned(),
        mission: setup.mission_file.clone().unwrap_or_default(),
        source_game: scene.manifest.source_game.clone(),
        seed: setup.seed,
        xl: setup.xl,
        team_size_pct: setup.team_size_pct,
        role: match host {
            None => "single",
            Some(true) => "host",
            Some(false) => "guest",
        }
        .to_owned(),
        local_slot: walk.local_slot,
    };
    Some(game::session_stats::SessionStats::start(
        info,
        walk,
        game::session_stats::dir(),
    ))
}

/// Hand the black box the one-shots the mixer was given since the last call.
fn note_sounds(
    bb: &mut game::blackbox::BlackBox,
    sounds: Option<&mut game::sounds::SoundLib>,
    tick: u64,
) {
    if let Some(sl) = sounds {
        let loops = sl.loops_playing();
        if let Some(handed) = sl.handed.as_mut() {
            bb.sounds(tick, handed, loops);
        }
    }
}

/// `OPENBF_WINDOW_SIZE=WxH` in physical pixels (a measurement knob, card
/// ISPD: the same frame at a laptop panel's resolution).
fn window_size_env() -> Option<(u32, u32)> {
    let s = std::env::var("OPENBF_WINDOW_SIZE").ok()?;
    let (w, h) = s.split_once('x')?;
    Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
}

/// The window opens maximized (playtest A5), restoring to 1280x720
/// logical, in the saved fullscreen mode if any (issue #172); a forced size
/// opens at exactly that size, windowed and not maximized.
fn window_attributes(
    want: Option<(u32, u32)>,
    fullscreen: Option<winit::window::Fullscreen>,
) -> winit::window::WindowAttributes {
    let base = winit::window::Window::default_attributes().with_title("openbf");
    match want {
        Some((w, h)) if w > 0 && h > 0 => base.with_inner_size(winit::dpi::PhysicalSize::new(w, h)),
        _ => base
            .with_inner_size(winit::dpi::LogicalSize::new(1280, 720))
            .with_maximized(true)
            .with_fullscreen(fullscreen),
    }
}

/// The weather's own random stream starts here (never the sim's).
const WEATHER_SEED: u32 = 0x7ea7_4e12;

/// Restart Mission's playlist: `row` plays next, then the rest in order.
fn requeue_front(
    playlist: &mut std::collections::VecDeque<ui::shell::Launch>,
    row: ui::shell::Launch,
) {
    playlist.push_front(row);
}

/// The velocity of what the player's camera tracks — the soldier, or the
/// vehicle ridden: what tilts a rain streak (re-weather.md §3.1).
fn tracked_velocity(walk: &WalkSim) -> glam::Vec3 {
    let Some(me) = walk.sim.unit(walk.player) else {
        return glam::Vec3::ZERO;
    };
    match me.mount.and_then(|m| walk.sim.vehicle(m.vehicle)) {
        Some(v) => v.vel,
        None => me.soldier.vel,
    }
}

/// This frame's rain splashes (re-weather.md §5): each point dropped by a
/// ray from 50 m over the camera, 100 m down, onto terrain or buildings —
/// the ordnance ray's mask — and the map's `GroundEffect` started there.
///
/// Split (issue #194 B13, `cells` set): once per awake local player's camera, P1's first, each
/// at its cell's aspect and drawn (`fit_fov_y`) field with the splash rate divided among them,
/// each view on its own splash clock with its look right before its splashes
/// (`Weather::view_splashes`). Not split: the first player's camera alone, as
/// before.
fn rain_splashes(
    w: &mut game::weather::Weather,
    fx: &mut game::fx::Fx,
    walk: &mut WalkSim,
    aspect: f32,
    cells: Option<&[game::split_layout::Cell]>,
    dt: f32,
) {
    let Some(name) = w.precip.ground_effect.clone() else {
        return;
    };
    let views: Option<Vec<(usize, game::weather::View)>> = cells.map(|cells| {
        let awake: Vec<usize> = (0..walk.local_count().min(cells.len()))
            .filter(|&i| !walk.is_suspended(i))
            .collect();
        awake
            .into_iter()
            .map(|i| {
                let c = cells[i];
                let aspect = c[2] as f32 / c[3].max(1) as f32;
                // The field the cell draws: a cell narrower than 4:3 is widened.
                let mut cam = walk.camera_of(i);
                cam.fov_y = game::split_layout::fit_fov_y(cam.fov_y, aspect);
                (i, game::weather::View::from_camera(&cam, aspect))
            })
            .collect()
    });
    let sim = &walk.sim;
    let down = glam::Vec3::NEG_Y;
    let mut ground = |top: glam::Vec3| {
        let body = sim
            .collision
            .ray(top, down, 100.0, core::collision::Layers::ORDNANCE)
            .map(|(t, _)| t);
        let ground = sim.terrain_ray(top, down, 100.0, 0.5);
        let t = match (body, ground) {
            (Some(a), Some(b)) => a.fmin(b),
            (a, b) => a.or(b)?,
        };
        Some(top + down * t)
    };
    let hits = match views {
        Some(views) => w.view_splashes(dt, &views, &mut ground),
        None => {
            let view = game::weather::View::from_camera(&walk.camera(), aspect);
            w.splashes(dt, &view, 1, &mut ground)
        }
    };
    for hit in hits {
        fx.spawn(&name, game::fx::emitter::Frame::at(hit));
    }
}

/// Battle state as one line — the window title and the round-over stdout line
/// (the on-screen HUD is `ui::hud::draw_hud`).
fn hud_title(walk: &WalkSim) -> String {
    let b = &walk.sim.battle;
    let posts = |t: u8| walk.sim.cps.iter().filter(|c| c.owner == Some(t)).count();
    let me = &walk.sim.units[walk.player.index as usize];
    let status = match walk.sim.outcome {
        Some(core::sim::OUTCOME_DRAW) => "TIME UP — both teams win".to_string(),
        Some(w) => format!("ROUND OVER — team {} wins", w + 1),
        None if !me.alive => "respawning...".to_string(),
        None => format!(
            "HP {:.0} | ammo {}/{}",
            me.health.cur, me.weapon.clip, me.weapon.spare
        ),
    };
    format!(
        "openbf — tickets {}/{} | posts {}/{} | {}",
        b.teams[0].tickets(),
        b.teams[1].tickets(),
        posts(0),
        posts(1),
        status
    )
}

// ── Windowed viewer (winit 0.30 ApplicationHandler + gilrs) ──────────────────

#[path = "windowed/career.rs"]
mod career;
use career::record_round;
/// The BF2 PS2 shell's front screens (card BSHLA).
#[path = "windowed/front.rs"]
mod front;
use front::FrontShell;
#[path = "windowed/menu_actions.rs"]
mod menu_actions;
use menu_actions::{apply_pause_action, resolve_direct_settings};
#[path = "windowed/idle.rs"]
mod idle;
/// The LAN session (issue #168).
#[path = "windowed/lan.rs"]
mod lan;
#[path = "windowed/load_notice.rs"]
mod load_notice;
/// The multiplayer pages and the lobby (issue #168).
#[path = "windowed/lobby.rs"]
mod lobby;
/// LAN Galactic Conquest on the galaxy pages (issue #168).
#[path = "windowed/lan_gc.rs"]
mod lan_gc;
#[path = "windowed/mouse.rs"]
mod mouse;
#[path = "windowed/spawn_feedback.rs"]
mod spawn_feedback;
#[path = "windowed/tick_hook.rs"]
mod tick_hook;
pub(super) use lan::run_lan;
#[path = "windowed/close.rs"]
mod close;
use close::CloseReason;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Shell,
    Loading,
    Battle,
    /// Issue #168: a LAN session without a round yet (connecting, or the
    /// host waiting for players).
    NetWait,
    /// Issue #168: a LAN session between rounds (the lobby, the results'
    /// ready check), or a guest connecting from Join Game.
    Lobby,
}

#[path = "windowed/boot.rs"]
mod boot;
#[path = "windowed/loading.rs"]
mod loading;
use loading::Loading;

/// A LAN round start's battle, installed while its loading screen holds the
/// last image (issue #168, `lan.rs` module rules): shown at the host's start.
struct Held {
    setup: BattleSetup,
    walk: WalkSim,
    cube: MeshHandle,
    gpu: SceneGpu,
    /// When the install finished.
    at: std::time::Instant,
}

/// The round's CPU side on the loading worker (LAN §10.5).
#[path = "windowed/round_prep.rs"]
mod round_prep;

/// What a pointer is over on a spawn screen (or what the screen has picked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpawnTarget {
    Side(usize),
    Post(core::unit::SpawnPost),
    /// Issue #128: a line-up soldier, by raw class index.
    Class(u8),
}

impl SpawnTarget {
    fn pick(self) -> core::sim::ScreenPick {
        match self {
            SpawnTarget::Side(row) => core::sim::ScreenPick::Side(row.min(2) as u8),
            SpawnTarget::Post(post) => core::sim::ScreenPick::post(post),
            SpawnTarget::Class(class) => core::sim::ScreenPick::Class(class),
        }
    }

    /// The target a waiting pick stands for.
    fn of_pick(pick: core::sim::ScreenPick) -> Self {
        match pick {
            core::sim::ScreenPick::Side(row) => SpawnTarget::Side(usize::from(row)),
            core::sim::ScreenPick::Class(class) => SpawnTarget::Class(class),
            post => SpawnTarget::Post(post.spawn_post().expect("a post pick")),
        }
    }
}

/// Issue #128: what one pointer frame does on a spawn screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpawnPointerAct {
    /// Select the target (the next pad's pick).
    Pick(SpawnTarget),
    /// The screen's accept, with the target's pick when a row was clicked.
    Accept(Option<SpawnTarget>),
    /// The screen's back.
    Back,
}

/// `[ours]` A screen takes no accept or back by pointer this soon after it
/// opened: the second click of a double click that left the last screen
/// only selects on this one. measure: live mouse play on the spawn screens.
const SPAWN_SCREEN_SETTLE: f32 = 0.45;

/// Window point `pos` in `cell`'s own pixels, `None` outside the cell.
fn in_cell(pos: [f32; 2], cell: game::split_layout::Cell) -> Option<[f32; 2]> {
    let p = [pos[0] - cell[0] as f32, pos[1] - cell[1] as f32];
    (p[0] >= 0.0 && p[1] >= 0.0 && p[0] < cell[2] as f32 && p[1] < cell[3] as f32).then_some(p)
}

/// Issue #128, the shell's pointer model on the spawn screens: fresh motion
/// over a row selects it where `hover_picks` (the side rows and the map's
/// posts; not the class line-up, whose ring turns under the pointer); a
/// click selects the row under it, and a click on the row already selected
/// (a single click after hovering, or a double click's second) accepts it.
/// A click on a help line accepts or backs. `settled`: the screen has been
/// up [`SPAWN_SCREEN_SETTLE`].
fn spawn_pointer_act(
    hover_picks: bool,
    over: Option<SpawnTarget>,
    selected: Option<SpawnTarget>,
    help: Option<ui::spawn_draw::Help>,
    click: bool,
    settled: bool,
) -> Option<SpawnPointerAct> {
    if click && settled {
        match help {
            Some(ui::spawn_draw::Help::Accept) => return Some(SpawnPointerAct::Accept(None)),
            Some(ui::spawn_draw::Help::Back) => return Some(SpawnPointerAct::Back),
            None => {}
        }
    }
    let over = over?;
    match (click, Some(over) == selected) {
        (true, true) if settled => Some(SpawnPointerAct::Accept(Some(over))),
        (true, _) => Some(SpawnPointerAct::Pick(over)),
        (false, false) if hover_picks => Some(SpawnPointerAct::Pick(over)),
        (false, _) => None,
    }
}

/// How long the spawn screen in front has been up, and its last click.
#[derive(Debug, Default, Clone)]
struct SpawnClickTracker {
    /// Seconds since [`Self::prev_stage`] opened.
    open: f32,
    prev_stage: Option<core::sim::SpawnStage>,
    /// The last click's pick, where it was, and the seconds since.
    last: Option<(SpawnTarget, [f32; 2], f32)>,
    /// The last pick sent in a pad and the seconds since, until the sim
    /// shows it ([`Self::sent`]).
    sent: Option<(SpawnTarget, f32)>,
}

/// `[ours]` How long a sent pick the sim does not show yet stays the
/// selection a click accepts: longer than a LAN round trip, short enough
/// that a pick the sim refused is soon forgotten. measure: VPN playtests.
const SENT_PICK_WAIT: f32 = 1.0;

impl SpawnClickTracker {
    fn step(&mut self, dt: f32) {
        self.open += dt;
        if let Some((_, _, t)) = &mut self.last {
            *t += dt;
        }
        if let Some((_, t)) = &mut self.sent {
            *t += dt;
        }
    }

    /// A pick went out in the next pad.
    fn send(&mut self, target: SpawnTarget) {
        self.sent = Some((target, 0.0));
    }

    /// The last pick sent while the sim, which shows `shown`, has not taken
    /// it yet. On a LAN the pad's pick is gone from the window
    /// (`Kbm::consumed`) a round trip before the host's ticks show it, and
    /// a click on the row just picked must still accept it. Forgotten once
    /// the sim shows it, after [`SENT_PICK_WAIT`], and on a new screen.
    fn sent(&mut self, shown: Option<SpawnTarget>) -> Option<SpawnTarget> {
        let (target, t) = self.sent?;
        if Some(target) == shown || t > SENT_PICK_WAIT {
            self.sent = None;
            return None;
        }
        Some(target)
    }

    fn settled(&self) -> bool {
        self.open >= SPAWN_SCREEN_SETTLE
    }

    /// A click at `pos` that is a double click's second: the first click's
    /// pick, even where the line-up has slid another soldier under it.
    fn double(&self, pos: [f32; 2]) -> Option<SpawnTarget> {
        const DOUBLE_CLICK_TIME: f32 = 0.45;
        const DOUBLE_CLICK_DIST: f32 = 25.0;
        let (target, at, t) = self.last?;
        let (dx, dy) = (pos[0] - at[0], pos[1] - at[1]);
        (t <= DOUBLE_CLICK_TIME && dx * dx + dy * dy <= DOUBLE_CLICK_DIST * DOUBLE_CLICK_DIST)
            .then_some(target)
    }

    fn clicked(&mut self, target: Option<SpawnTarget>, pos: [f32; 2]) {
        self.last = target.map(|t| (t, pos, 0.0));
    }

    fn clear(&mut self) {
        self.open = 0.0;
        self.last = None;
        self.sent = None;
    }
}

struct App {
    /// The mods the shell still has to mount (`boot`).
    mod_boot: Option<boot::ModBoot>,
    /// Direct launch target (--map); None = started in the shell.
    map: Option<PathBuf>,
    screen: Screen,
    /// The Instant Action playlist still to play after the battle in play
    /// (`analysis/re-bf2-menus.md` §7: the PS2 plays the whole list in
    /// order), the row in play and the session options it launched with.
    playlist: std::collections::VecDeque<ui::shell::Launch>,
    current: Option<ui::shell::Launch>,
    /// Active mission index in `ui::campaign::RISE_OF_THE_EMPIRE`.
    active_campaign: Option<usize>,
    /// Active Galactic Conquest session (persists across GC battles).
    active_gc: Option<front::galactic::GcSession>,
    /// Active Galactic Conquest battle bridge (present while a GC battle is running).
    active_gc_round: Option<game::gc_battle::GcRound>,
    session: ui::shell::SessionOptions,
    /// The round ended and its end screens were left (the next playlist
    /// row loads); a pause-menu Quit leaves it false and ends the list.
    round_over: bool,
    assets_dir: PathBuf,
    missions_dir: PathBuf,
    loading: Option<Loading>,
    /// A single-player load that failed, on screen (`load_notice`).
    load_notice: load_notice::LoadNotice,
    loading_edges: loading::Edges<loading::Button>,
    loading_pad_blocked: bool,
    audio: Option<audio::Audio>,
    sounds: Option<game::sounds::SoundLib>,
    /// The playing take of the battle's music (card AMBM); dropping it
    /// stops it.
    music_voice: Option<audio::MusicVoice>,
    /// The round's end movie's sound track, keyed by clip
    /// (`game::round_end::step_one_shot_movie`).
    end_movie_voice: Option<(String, audio::MusicVoice)>,
    /// The battle's soldier foley (card FOLY), when the map has a table.
    foley: Option<game::foley::Foley>,
    /// The battle's vehicle engines (card VSND).
    engines: game::engine_sound::EngineSounds,
    /// The world's fixed sound emitters (card AMBS).
    ambience: game::ambience::Ambience,
    cam: Camera,
    walk_requested: bool,
    setup: BattleSetup,
    mode: String,
    frames: u64,
    outcome_reported: bool,
    overlay: Option<ui::overlay::EguiOverlay>,
    /// The message box's lines (kills, posts, the player's orders).
    feed: game::event_feed::EventFeed,
    paused: bool,
    pause_menu: game::pause::PauseMenu,
    controls: Option<front::Controls>,
    /// The keyboard and mouse's context: the keyboard player's own unit's.
    binding_context: Option<ui::menu::ControlContext>,
    /// The first player's context, whose pad `context_gamepad` maps.
    gamepad_context: Option<ui::menu::ControlContext>,
    context_gamepad: Option<input::Mapping>,
    /// Placeholder muzzle/impact effects (visual only — `game::fx`).
    fx: game::fx::Fx,
    /// The map's precipitation and wind (visual only — `game::weather`).
    weather: Option<game::weather::Weather>,
    /// The posts' holograms (visual only — `game::holo`).
    holos: game::holo::Holos,
    /// The laser bolts' ribbons (card FXB — `game::bolt_vis`).
    bolts: game::bolt_vis::BoltVis,
    fx_quad: Option<MeshHandle>,
    fx_sprite: Option<render::TextureHandle>,
    world_markers: Option<WorldMarkerAssets>,
    /// D11's two icons: `squad_cmd_highlight` over a commanded bot,
    /// `squad_cmd_cross` on a Hold's anchor.
    squad_icons: (Option<render::TextureHandle>, Option<render::TextureHandle>),
    /// BF2's HUD for the battle in play (a fresh one per battle: its fades
    /// start over).
    hud_view: Option<game::hud_feed::HudView>,
    /// The playtest black box (dev mode; `None` in normal play) and an F9
    /// press waiting for the frame to write it.
    blackbox: Option<game::blackbox::BlackBox>,
    /// Card DPRX: the whole round's record of the player (dev mode).
    matchlog: Option<game::matchlog::MatchLog>,
    /// The session stats of the round (`game::session_stats`): `None` when
    /// they are off (`OPENBF_SESSION_STATS=0`, or dev mode off).
    session_stats: Option<game::session_stats::SessionStats>,
    snapshot_requested: bool,
    snapshot_notice: Option<(bool, std::time::Instant)>,
    /// Quit chosen in the pause menu; handled after the frame.
    quit_clicked: bool,
    /// Restart Mission confirmed in the pause menu; handled after the frame.
    restart_clicked: bool,
    /// The frame record (dev mode, card HITCH) and `OPENBF_FRAME_PROFILE=<csv>`'s
    /// row of CPU / GPU ms per battle frame (`game::frame_profile`).
    frame_profile: Option<game::frame_profile::FrameProfile>,
    frame_seconds: f32,
    /// Automatic quality's governor (LAN §8b.2, `game::quality_governor`)
    /// and the graphics tier's ladder it steps (issue #198).
    governor: game::quality_governor::Governor,
    tiers: game::graphics_tier::TierLadder,
    /// The governor's note for the fps counter and the net meter, while it
    /// drives a battle.
    quality_note: Option<String>,
    /// This platform waits for the window's image in the acquire (where
    /// there is no thread CPU clock, the governor's CPU-bound rule can then
    /// trust the frame's time less that wait).
    acquire_seen: bool,
    /// The main thread's CPU ms at the governor's last frame (its busy
    /// time is the difference), `None` when it did not run then.
    governor_cpu: Option<f64>,
    /// The battle's map for the governor's session-log lines (`bf2_kas2 xl`).
    quality_map: String,
    /// What it holds this battle's frames to, read from the display once
    /// (again after a display mode change, issue #172).
    dyn_res_budget_ms: Option<f32>,
    /// Issue #172: the display mode's keys and requests.
    display: display::Display,
    profile: game::profile::Profile,
    profile_store: Option<game::profile::Store>,
    round_recorded: bool,
    /// Previous frame's menu-relevant buttons (edge detection).
    prev_menu_buttons: u32,
    /// The in-battle scoreboard's hold (Select / View, Tab; LAN §5b).
    score_hold: ui::scoreboard::Hold,
    campaign_map: Option<usize>,
    /// The other players' names over their heads (LAN §5b).
    /// One per local view (issue #194 B8; the single view's is the first).
    name_tags: Vec<game::name_tags::NameTags>,
    /// The window's inner size, display scale and frame size last logged
    /// (`events.rs`, `note_window_size`).
    window_note: Option<(u32, u32, f64, (u32, u32))>,
    /// Separate from menu/D-pad state; reset when the sampled controller changes.
    gameplay_stick: GameplayStick<gilrs::GamepadId>,
    /// The left stick's learned travel (#142); reset with `gameplay_stick`.
    stick_range: input::StickRange,
    /// The last sampled raw left stick and its full-push travel, for the
    /// black box's human row.
    stick_sample: ([f32; 2], [f32; 2]),
    /// The pad that last sent input; read instead of the first (issue #56).
    active_pad: input::ActivePad<gilrs::GamepadId>,
    /// Which device the Auto input icons follow.
    icon_device: game::input_icons::DeviceTracker,
    /// Pad or keyboard and mouse, whichever was used last: a pad hides the
    /// menu cursor until the keyboard or the mouse is used again.
    last_input: game::kbm::LastInput,
    /// The menu bits the keyboard holds (the shell only: arrows, Enter as
    /// Cross + Start, Escape / Backspace as Back; card BSHLA).
    keys_held: u32,
    /// The bits pressed since the last frame read them: a tap that is let
    /// go inside one frame still counts.
    keys_tapped: u32,
    /// A held value step repeats on the pause menu, as a held arrow in the shell.
    pause_repeat: ui::shell_feel::HoldRepeat,
    /// The shell pointer: position, fresh motion and a waiting click.
    shell_pointer: ui::cursor::Pointer,
    spawn_clicks: SpawnClickTracker,
    kbm: game::kbm::Kbm,
    focused: bool,
    /// Issue #128: the focused player is behind the spawn screens as a
    /// mouse player (mouse look had the pointer as he went behind them, or
    /// the pointer accepted); the spawn takes the pointer back.
    spawn_regrab: bool,
    /// The last grab sync found the focused player behind the spawn screens.
    behind_spawn_screens: bool,
    /// The PS2 shell's front screens (`None` until the shell first draws).
    front: Option<FrontShell>,
    /// One click of L3 sprints (`input::SprintLatch`).
    sprint_latch: input::SprintLatch,
    /// The buttons held through a resume, kept from play until released
    /// (`game::pause::resume_pad`).
    resume_gate: core::sim::HeldEat,
    view_toggle: game::viewpoint::ViewToggle,
    /// Debug splitscreen (`--local-players`, issue #194): the per-player input and seats while
    /// several people share this walk; `None` otherwise, and then none of its code runs.
    split: Option<split::SplitState>,
    /// Split: the extra players' own message feeds (presentation only: they never score; the
    /// round's one scoring feed is `feed`).
    split_feeds: Vec<game::event_feed::EventFeed>,
    /// The round's source game, for a further player's feed made mid-round (issue #194 B20: a
    /// LAN round's line-up changed).
    split_source_game: String,
    /// Split: each extra player's spawn-screen soldiers (view `i` uses `[i - 1]`).
    split_previews: Vec<game::spawn_preview::Preview>,
    /// Split: the extra players' rumble state, one per player after the first.
    split_rumble: Vec<split::ExtraRumble>,
    /// Split: the render call's time in milliseconds, smoothed, for the fps counter's note.
    split_render_ms: f32,
    /// Split: the local player who opened the Game Menu; only their device drives it
    /// (`SPLITSCREEN.md` sections 4 and 15).
    pause_owner: Option<usize>,
    /// Split: the local player who opened the Game Menu, kept when the menu passes to another
    /// driver (`split::menu_driver`): the per-player rows, Respawn and the Controls editor stay
    /// the opener's (issue #194 B10); `pause_owner` only picks whose pad drives it. The bool: the
    /// keyboard opened it with nobody playing on it (the menu says so, not "Paused by" a name).
    pause_opened_by: Option<(usize, bool)>,
    /// Split: last frame's Start on each seated player's own pad (by local index), so any of
    /// them opens the Game Menu, not only the active pad.
    split_start_prev: Vec<bool>,
    /// Split: the seat whose own pad pressed Start this frame (unpaused only).
    split_start_seat: Option<usize>,
    /// The pad the Game Menu's owner drives it with, last frame (`pause_owner_pad`): when it
    /// changes the menu reads another pad, whose held buttons are no fresh press.
    prev_menu_owner: Option<Option<gilrs::GamepadId>>,
    /// Issue #194: the Players screen's seats for the playlist launched from the Splitscreen mode
    /// list, kept through every round of it (and written back from the match, so a pad that came
    /// back under a new id keeps its seat). `None` for every other launch.
    split_party: Option<split::Party>,
    /// Issue #194 (`SPLITSCREEN.md` 18.1 item 1): P2-P4's profiles while a split battle plays,
    /// by Players screen seat number, moved out of the Players screen's seats at launch and
    /// back in `leave_battle`; the one live copy (seat 0 is `profile`).
    split_profiles: [Option<game::profile::Profile>; 4],
    /// Issue #194 (`SPLITSCREEN.md` 18.1 item 3): the battle's one table of human names by
    /// slot (the single player's profile, the split seats' profiles, the LAN session names);
    /// every feed copies it when its generation moves ([`App::feed_names`]).
    names: game::player_names::PlayerNames,
    /// The `names` generation the feeds last copied; `None` once the feeds are new.
    names_fed: Option<u64>,
    /// The keyboard's own menu edges this frame (no pad merged in), for the Players screen, which
    /// must tell Enter from a pad's A.
    key_menu_edges: u32,
    prev_key_menu: u32,
    /// `OPENBF_AUTOPILOT=1` in dev mode: [`autopilot_pad`] drives the player.
    autopilot: bool,
    /// `OPENBF_QUIT_AT=<s>` in dev mode: the game quits (as the window's
    /// close does) when the battle's clock reaches it - an unattended run's
    /// end with its exit snapshot and frame summary.
    quit_at: Option<u64>,
    /// The session's cheats and the pause menu's Morse recogniser (card
    /// CHEAT2): copied into every battle, all off back at the main menu.
    cheats: game::cheats::Session,
    /// Keeps the display awake while a round is played (playtest A1);
    /// declared before `window` so it goes first.
    idle: Option<idle::IdleInhibit>,
    window: Option<Arc<winit::window::Window>>,
    data_dir: PathBuf,
    display_ext_meta: Option<(String, String)>,
    early_display: Option<Box<dyn extensions::runtime::EarlyDisplayContext>>,
    display_ext: Option<Box<dyn extensions::runtime::ActiveDisplayExtension>>,
    renderer: Option<Renderer>,
    failure: Option<anyhow::Error>,
    gpu: Option<SceneGpu>,
    walk: Option<(WalkSim, MeshHandle)>,
    /// Animated soldier models (per team) — `None` before a battle starts.
    soldier_vis: Option<game::soldier_vis::SoldierVisuals>,
    /// The spawn screens' 3-D soldiers (card SSELB).
    spawn_preview: game::spawn_preview::Preview,
    /// The battle's vehicle models (card VDRAW) — empty before a battle.
    vehicle_vis: game::viewer::VehicleVisuals,
    deka_vis: game::viewer::DroidekaVisuals,
    gilrs: Option<gilrs::Gilrs>,
    rumble_effect: Option<gilrs::ff::Effect>,
    rumble_tick: game::rumble::TickFeedback,
    /// A connected pad's dead camera stick / FIRE (`input::log_pads`), shown
    /// on every screen until a pad that resolves replaces it (card PADM).
    pad_warning: Option<String>,
    /// Issue #168: the LAN session; `None` in single player.
    netplay: Option<lan::NetplaySession>,
    /// This computer's recent LAN games, read at the first Join Game
    /// (`game::netplay::recent`).
    recent_games: Option<game::netplay::recent::RecentGames>,
    /// The host name on the Join Game row last pressed (its recent game's
    /// name until the roster names the host).
    join_name_hint: String,
    /// Issue #168: a LAN round's end screens were left (the lobby next).
    net_round_over: bool,
    last: std::time::Instant,
    /// A close asked for inside a frame, run by `about_to_wait` (`close.rs`).
    close_pending: Option<CloseReason>,
    /// The close ran (`App::close_now`): every later event is ignored.
    closing: bool,
}

/// `OPENBF_AUTOPILOT=1` (dev, card HITCH): the player's pad walks forward,
/// wanders left and right, fires in bursts and presses the spawn screens'
/// accept and the use button now and then, so an unattended windowed run
/// moves the view over the map (the frame recorder's replays). A function of
/// the sim tick only.
fn autopilot_pad(tick: u64) -> PadState {
    use core::sim::buttons as b;
    let t = tick as f32 * core::TICK_DT;
    let mut buttons = 0;
    if t % 5.0 < 1.5 {
        buttons |= b::FIRE;
    }
    if t % 0.5 < 0.25 {
        buttons |= b::SPAWN_ACCEPT;
    }
    if t % 7.0 < 0.2 {
        buttons |= b::ACTION;
    }
    PadState {
        lx: 0,
        ly: PadState::quantize(1.0),
        rx: PadState::quantize(
            0.35 * core::fmath::sin_cos(t * 0.4).0 + 0.1 * core::fmath::sin_cos(t * 1.7).0,
        ),
        ry: 0,
        buttons,
        ..PadState::default()
    }
}

/// Decode every take the battle can play, behind the loading (card HITCH:
/// a take decoded at its first play cost its frame up to 5 ms).
fn preload_sounds(sl: &mut game::sounds::SoundLib) {
    let (n, bytes, ms) = sl.preload();
    println!(
        "sounds: {n} takes decoded at load ({:.1} MB, {ms:.0} ms)",
        bytes as f64 / (1024.0 * 1024.0)
    );
}

/// `OPENBF_QUIT_AT=<seconds>` (dev mode): the battle tick the game quits at.
fn quit_at() -> Option<u64> {
    let s: f32 = std::env::var("OPENBF_QUIT_AT").ok()?.parse().ok()?;
    game::dev::on().then_some((s * core::TICK_HZ as f32) as u64)
}

/// Open gilrs through `input::open_gilrs` and log how each pad resolved.
fn open_pads(mapping: &input::Mapping) -> (Option<gilrs::Gilrs>, Option<String>) {
    match input::open_gilrs() {
        Ok(g) => {
            let w = input::log_pads_with(&g, mapping, &input::ActivePad::default());
            (Some(g), w)
        }
        Err(e) => {
            eprintln!("gilrs unavailable ({e}); no controller input");
            (None, None)
        }
    }
}

struct GameplayStick<Id> {
    controller: Option<Id>,
    arms: u32,
}

impl<Id> Default for GameplayStick<Id> {
    fn default() -> Self {
        Self {
            controller: None,
            arms: 0,
        }
    }
}

impl<Id: PartialEq> GameplayStick<Id> {
    fn select(&mut self, controller: Option<Id>) {
        if self.controller != controller || controller.is_none() {
            self.arms = 0;
        }
        self.controller = controller;
    }
}

/// The left-stick travel a sample reads as a full push, per axis: the pad's
/// learned range for a soldier on foot in a ground mode (#142),
/// [`input::STICK_FULL`] in every seat and anywhere in a space mode, so
/// ground vehicle, walker, flyer and all space input never change with the
/// range.
fn stick_full(range: &input::StickRange, learned: bool) -> [f32; 2] {
    if learned {
        range.full()
    } else {
        [input::STICK_FULL; 2]
    }
}

/// Run the event loop. A loop that ends in an error has already dropped the
/// display connection the idle inhibit borrows, so that is let go without
/// its teardown requests (the display drops the inhibit with the client).
fn run_app(event_loop: winit::event_loop::EventLoop<()>, app: &mut App) -> Result<()> {
    close::install_console_handler();
    if let Err(e) = event_loop.run_app(app) {
        if let Some(idle) = app.idle.take() {
            std::mem::forget(idle);
        }
        return Err(e.into());
    }
    if let Some(error) = app.failure.take() {
        if let Some((ext_id, ext_name)) = &app.display_ext_meta {
            super::extensions_host::report_startup_error(&app.data_dir, ext_id, ext_name, &error);
        }
        return Err(error);
    }
    Ok(())
}

pub(super) fn run_windowed(v: ViewerArgs, resolved: ResolvedStartup) -> Result<()> {
    let event_loop = winit::event_loop::EventLoop::new()?;
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
    let profile = if std::env::var_os("OPENBF_PROFILE").is_some() {
        game::profile::Profile::load_or_default()
    } else {
        game::profile::Store::new(game::profile::data_dir()).for_direct_launch()?
    };
    let (gilrs, pad_warning) = open_pads(&profile.settings.controller_bindings);
    let setup = BattleSetup::from_args(&v, v.seed)?;
    let audio = audio::Audio::new();
    let frame_profile = game::frame_profile::FrameProfile::from_env();
    let autopilot = game::dev::on() && std::env::var("OPENBF_AUTOPILOT").is_ok_and(|v| v == "1");
    let quit_at = quit_at();
    let mut setup = setup;
    resolve_direct_settings(&mut setup, v.difficulty, &profile.settings);
    let assets_dir = v
        .map
        .parent()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let mut app = App::new(
        assets_dir,
        PathBuf::from("missions"),
        setup,
        gilrs,
        pad_warning,
        audio,
        profile,
    );
    app.frame_profile = frame_profile;
    app.autopilot = autopilot;
    app.quit_at = quit_at;
    app.map = Some(v.map);
    app.screen = Screen::Battle;
    app.cam = camera_from(v.cam);
    app.walk_requested = v.walk;
    app.mode = v.mode;
    app.data_dir = resolved.data_dir;
    app.display_ext_meta = resolved.display_ext_meta;
    app.early_display = resolved.early_display;
    run_app(event_loop, &mut app)
}

impl App {
    fn new(
        assets_dir: PathBuf,
        missions_dir: PathBuf,
        setup: BattleSetup,
        gilrs: Option<gilrs::Gilrs>,
        pad_warning: Option<String>,
        audio: Option<audio::Audio>,
        profile: game::profile::Profile,
    ) -> Self {
        let mut kbm = game::kbm::Kbm::default();
        kbm.follow(&profile.settings);
        kbm.swap_context(
            &game::control_layout::context_bindings(None, &profile.settings),
            game::control_layout::look_scale(None),
        );
        // `--cheat` starts the session with its flags.
        let cheats = game::cheats::Session::new(setup.cheats);
        Self {
            map: None,
            screen: Screen::Shell,
            playlist: std::collections::VecDeque::new(),
            current: None,
            active_campaign: None,
            active_gc: None,
            active_gc_round: None,
            session: ui::shell::SessionOptions::default(),
            round_over: false,
            loading: None,
            load_notice: Default::default(),
            loading_edges: Default::default(),
            loading_pad_blocked: false,
            audio,
            sounds: None,
            music_voice: None,
            end_movie_voice: None,
            foley: None,
            engines: Default::default(),
            ambience: Default::default(),
            assets_dir,
            missions_dir,
            cam: camera_from(GOLDEN_CAM),
            walk_requested: true,
            setup,
            mode: "con".to_string(),
            frames: 0,
            outcome_reported: false,
            overlay: None,
            feed: game::event_feed::EventFeed::default(),
            paused: false,
            pause_menu: game::pause::PauseMenu::default(),
            controls: None,
            binding_context: None,
            gamepad_context: None,
            context_gamepad: None,
            quit_clicked: false,
            restart_clicked: false,
            frame_profile: None,
            frame_seconds: 0.0,
            governor: Default::default(),
            tiers: Default::default(),
            quality_note: None,
            acquire_seen: false,
            governor_cpu: None,
            quality_map: String::new(),
            dyn_res_budget_ms: None,
            display: Default::default(),
            profile,
            profile_store: None,
            round_recorded: false,
            fx: game::fx::Fx::default(),
            weather: None,
            holos: game::holo::Holos::default(),
            bolts: game::bolt_vis::BoltVis::default(),
            fx_quad: None,
            fx_sprite: None,
            world_markers: None,
            squad_icons: (None, None),
            hud_view: None,
            blackbox: None,
            matchlog: None,
            session_stats: None,
            snapshot_requested: false,
            snapshot_notice: None,
            prev_menu_buttons: 0,
            score_hold: Default::default(),
            campaign_map: None,
            name_tags: vec![Default::default()],
            window_note: None,
            gameplay_stick: GameplayStick::default(),
            stick_range: input::StickRange::default(),
            stick_sample: ([0.0; 2], [0.0; 2]),
            active_pad: input::ActivePad::default(),
            rumble_effect: None,
            rumble_tick: Default::default(),
            icon_device: game::input_icons::DeviceTracker::default(),
            last_input: game::kbm::LastInput::default(),
            keys_held: 0,
            keys_tapped: 0,
            pause_repeat: Default::default(),
            shell_pointer: ui::cursor::Pointer::default(),
            spawn_clicks: SpawnClickTracker::default(),
            focused: true,
            spawn_regrab: false,
            behind_spawn_screens: false,
            kbm,
            front: None,
            sprint_latch: input::SprintLatch::default(),
            resume_gate: core::sim::HeldEat::default(),
            view_toggle: game::viewpoint::ViewToggle::default(),
            split: None,
            split_feeds: Vec::new(),
            split_source_game: String::new(),
            split_previews: Vec::new(),
            split_rumble: Vec::new(),
            split_render_ms: 0.0,
            pause_owner: None,
            pause_opened_by: None,
            split_start_prev: Vec::new(),
            split_start_seat: None,
            prev_menu_owner: None,
            split_party: None,
            split_profiles: Default::default(),
            names: Default::default(),
            names_fed: None,
            key_menu_edges: 0,
            prev_key_menu: 0,
            autopilot: false,
            quit_at: None,
            cheats,
            idle: None,
            window: None,
            data_dir: extensions::profile::discover_data_dir(),
            display_ext_meta: None,
            early_display: None,
            display_ext: None,
            renderer: None,
            failure: None,
            gpu: None,
            walk: None,
            soldier_vis: None,
            spawn_preview: Default::default(),
            vehicle_vis: Default::default(),
            deka_vis: Default::default(),
            gilrs,
            pad_warning,
            netplay: None,
            recent_games: None,
            join_name_hint: String::new(),
            net_round_over: false,
            last: std::time::Instant::now(),
            close_pending: None,
            closing: false,
            mod_boot: None,
        }
    }

    /// The pointer on the spawn screens ([`spawn_pointer_act`]): a pick goes
    /// into the next tick's pad (`Kbm::set_pick`, the sim applies it,
    /// `PadState::pick`), an accept or back as the screens' own bits. The
    /// window writes no sim state.
    fn step_spawn_pointer(&mut self, dt: f32) {
        let scale = self
            .hud_view
            .as_ref()
            .and_then(game::hud_feed::HudView::spawn_map_scale);
        self.step_spawn_pointer_at(dt, scale);
    }

    /// [`App::step_spawn_pointer`] with the spawn map drawn at the Map
    /// element's `map_scale` (`None`: no HUD pass draws the map, so the
    /// pointer finds no post there).
    fn step_spawn_pointer_at(&mut self, dt: f32, map_scale: Option<glam::Vec3>) {
        let view = self.split_cells().and_then(|cells| {
            let k = self.keyboard_seat();
            cells.get(k).map(|cell| (k, *cell))
        });
        self.step_spawn_pointer_in(dt, map_scale, view);
    }

    /// [`App::step_spawn_pointer_at`] for the keyboard player's view: `None` the single view
    /// (the window), `Some((k, cell))` split, local player `k`'s spawn pages laid out in `cell`
    /// (`game::split_ui::cell_frame`). The step runs with player `k`'s view swapped in as the
    /// walk's own (`WalkSim::swap_local_view`), so it reads their spawn stage and posts; their
    /// picks and taps go into the keyboard's pad, which is theirs (`split.rs`). A pointer outside
    /// the cell, or a player who is away, does nothing.
    pub(super) fn step_spawn_pointer_in(
        &mut self,
        dt: f32,
        map_scale: Option<glam::Vec3>,
        view: Option<(usize, game::split_layout::Cell)>,
    ) {
        let k = view.map_or(0, |v| v.0);
        if k == 0 {
            if self.step_spawn_pointer_view(dt, map_scale, view) {
                self.note_pointer_spawn();
            }
            return;
        }
        let seated = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| k < w.local_count() && !w.is_suspended(k));
        if !seated {
            self.spawn_clicks.step(dt);
            let _ = self.shell_pointer.take_frame();
            return;
        }
        let swap = |a: &mut App| {
            if let Some((w, _)) = a.walk.as_mut() {
                w.swap_local_view(k);
            }
        };
        swap(self);
        let accepted = self.step_spawn_pointer_view(dt, map_scale, view);
        swap(self);
        // Issue #128's hand-back reads the keyboard player with the walk unswapped.
        if accepted {
            self.note_pointer_spawn();
        }
    }

    /// One pointer step on the spawn pages of the walk's own player (swapped in when split);
    /// `true` when the pointer accepted a spawn screen (the caller notes it for issue #128).
    fn step_spawn_pointer_view(
        &mut self,
        dt: f32,
        map_scale: Option<glam::Vec3>,
        view: Option<(usize, game::split_layout::Cell)>,
    ) -> bool {
        use core::sim::{buttons, SideChoice, SpawnStage};
        self.spawn_clicks.step(dt);
        if self.paused {
            return false;
        }
        // Issue #182: behind the teammate view the spawn screens are hidden;
        // a click steps to the next teammate (presentation only). Split: only a click in
        // the keyboard player's own cell.
        if let Some((walk, _)) = self.walk.as_mut().filter(|(w, _)| w.spectating()) {
            if let Some((pos, true)) = self.shell_pointer.take_frame() {
                if view.is_none_or(|(_, cell)| in_cell(pos, cell).is_some()) {
                    walk.spectate_cycle(1);
                }
            }
            self.spawn_clicks.clear();
            return false;
        }
        let Some((walk, _)) = self.walk.as_ref() else {
            return false;
        };
        // The player's unit even while dead behind the screens, as the
        // spawn page reads it (`Sim::unit` sees only a live one, which put
        // every click on team 1's posts).
        let me = walk.sim.units.get(walk.player.index as usize);
        let slot = me.map_or(0, |u| u.spec.player_slot.map_or(0, usize::from));
        let team = me.map_or(0, |u| u.team);
        let stage = walk.sim.spawn_stage.get(slot).copied().unwrap_or_default();
        if self.spawn_clicks.prev_stage != Some(stage) {
            self.spawn_clicks.prev_stage = Some(stage);
            self.spawn_clicks.clear();
        }
        if stage == SpawnStage::Accepted {
            return false;
        }
        let Some((pos, click)) = self.shell_pointer.take_frame() else {
            return false;
        };
        let size = self.renderer.as_ref().map_or([640.0, 480.0], |r| {
            let (w, h) = r.size();
            [w as f32, h as f32]
        });
        // Split: the keyboard player's spawn pages are laid out in their own cell
        // (`game::split_ui::cell_frame`), not the window; `pos` goes into the cell's pixels.
        let (pos, frame) = match view {
            Some((_, cell)) => {
                let Some(p) = in_cell(pos, cell) else {
                    return false;
                };
                let hud_k = self.profile.settings.splitscreen.hud_size.k();
                (p, game::split_ui::cell_frame(cell, hud_k))
            }
            None => (pos, ui::hud_draw::Frame::window(size)),
        };
        // The class line-up stands on the 4:3 band (the window itself when not split).
        let band = frame.proj;
        let preview = match view {
            Some((k, _)) if k > 0 => self.split_previews.get(k - 1),
            _ => Some(&self.spawn_preview),
        };
        let (over, selected) = match stage {
            SpawnStage::Side => (
                ui::spawn_draw::side_row_at_in(pos, &frame, 3).map(SpawnTarget::Side),
                walk.sim.side_choice.get(slot).map(|c| {
                    SpawnTarget::Side(match c {
                        SideChoice::Team1 => 0,
                        SideChoice::Team2 => 1,
                        SideChoice::Auto => 2,
                    })
                }),
            ),
            SpawnStage::Map => {
                let over = match (&walk.minimap, map_scale) {
                    (Some(minimap), Some(scale)) => {
                        let map = minimap.spawn_model(walk, slot);
                        let posts = walk.sim.player_spawn_posts(team);
                        ui::hud_map::hit_spawn_post_in(&map, scale, &posts, pos, &frame, 28.0)
                    }
                    _ => None,
                };
                (
                    over.map(SpawnTarget::Post),
                    walk.sim.spawn_post_selected(slot).map(SpawnTarget::Post),
                )
            }
            SpawnStage::Class | SpawnStage::Alive => (
                preview
                    .and_then(|p| {
                        p.class_at([pos[0] - band[0], pos[1] - band[1]], [band[2], band[3]])
                    })
                    .map(SpawnTarget::Class),
                walk.sim
                    .spawn_class_choice(slot, team)
                    .map(|c| SpawnTarget::Class(c as u8)),
            ),
            SpawnStage::Accepted => return false,
        };
        let over = match click {
            true => self.spawn_clicks.double(pos).or(over),
            false => over,
        };
        // A pick still waiting for its tick, or sent and not yet shown by
        // the sim, is the selection the player sees next.
        let sent = self.spawn_clicks.sent(selected);
        let selected = self
            .kbm
            .pending_pick()
            .map(SpawnTarget::of_pick)
            .or(sent)
            .or(selected);
        let help = self
            .hud_view
            .as_ref()
            .filter(|_| click && !self.cheats.hud_hidden)
            .and_then(|v| match view {
                Some((k, _)) => v.spawn_help_at_in(k, pos, &frame),
                None => v.spawn_help_at(pos, size),
            });
        let hover_picks = matches!(stage, SpawnStage::Side | SpawnStage::Map);
        let settled = self.spawn_clicks.settled();
        let act = spawn_pointer_act(hover_picks, over, selected, help, click, settled);
        if click {
            let picked = match act {
                Some(SpawnPointerAct::Pick(target)) => Some(target),
                _ => None,
            };
            self.spawn_clicks.clicked(picked, pos);
        }
        let Some(act) = act else {
            return false;
        };
        let accepted = matches!(act, SpawnPointerAct::Accept(_));
        let sound = match act {
            SpawnPointerAct::Pick(target) => {
                self.kbm.set_pick(target.pick());
                self.spawn_clicks.send(target);
                click.then_some(ui::shell_feel::MenuSound::Select)
            }
            SpawnPointerAct::Accept(target) => {
                if let Some(target) = target {
                    self.kbm.set_pick(target.pick());
                    self.spawn_clicks.send(target);
                }
                self.kbm.tap_bits(buttons::SPAWN_ACCEPT);
                Some(ui::shell_feel::MenuSound::Accept)
            }
            SpawnPointerAct::Back => {
                self.kbm.tap_bits(buttons::SPAWN_BACK);
                Some(ui::shell_feel::MenuSound::Exit)
            }
        };
        if let (Some(sound), Some(sl)) = (sound, self.sounds.as_mut()) {
            sl.play_2d(self.audio.as_mut(), sound.name());
        }
        accepted
    }

    /// Fly-cam: left stick moves (yaw-relative), right stick looks, triggers
    /// fly down/up, south button = speed boost.
    fn drive_fly_camera(&mut self, dt: f32) {
        let Some(g) = &mut self.gilrs else { return };
        let was = self.active_pad.id;
        let map = &self.profile.settings.controller_bindings;
        if input::pump_tracking(g, &mut self.active_pad) {
            self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
            self.gameplay_stick.select(None);
            self.stick_range.reset();
        } else if self.active_pad.id != was {
            self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
        }
        let Some((_, pad)) = input::active_gamepad(g, &self.active_pad) else {
            return;
        };
        let dead = |v: f32| if v.abs() < 0.15 { 0.0 } else { v };
        let lx = dead(pad.value(gilrs::Axis::LeftStickX));
        let ly = dead(pad.value(gilrs::Axis::LeftStickY));
        let rx = dead(pad.value(gilrs::Axis::RightStickX));
        let ry = dead(pad.value(gilrs::Axis::RightStickY));
        let up = input::trigger_value(&pad, gilrs::Button::RightTrigger2);
        let down = input::trigger_value(&pad, gilrs::Button::LeftTrigger2);
        let boost = if pad.is_pressed(gilrs::Button::South) {
            4.0
        } else {
            1.0
        };

        const LOOK_SPEED: f32 = 2.2;
        const MOVE_SPEED: f32 = 60.0;
        self.cam.yaw -= rx * LOOK_SPEED * dt;
        self.cam.pitch = (self.cam.pitch + ry * LOOK_SPEED * dt).clamp(-1.55, 1.55);
        let fwd = self.cam.forward();
        let right = self.cam.right();
        self.cam.position +=
            (fwd * ly + right * lx + glam::Vec3::Y * (up - down)) * (MOVE_SPEED * boost * dt);
    }

    /// Back to the shell's screens (the Instant Action screen keeps its
    /// playlist and options in `FrontShell`).
    fn init_shell(&mut self) {
        // Issue #194: back on the shell, by any way (a left battle, a load that failed), the
        // seats' profiles return to their seats, moved, as the battle left them.
        if let Some(front) = self.front.as_mut() {
            front.give_back_seat_profiles(&mut self.split_profiles);
        }
        self.screen = Screen::Shell;
        self.sync_grab();
    }

    /// LAUNCH: the playlist in order, the first row now (§1.4, §7).
    fn start_playlist(&mut self, rows: Vec<ui::shell::Launch>, session: ui::shell::SessionOptions) {
        self.active_campaign = None;
        self.session = session;
        self.playlist = rows.into();
        self.next_round();
    }

    /// Launch the pending Galactic Conquest battle from `self.active_gc`.
    pub(super) fn start_gc_battle(&mut self) {
        // LAN: the host launches it as a LAN round; a guest waits for it.
        if self.netplay.is_some() {
            if self.netplay.as_ref().is_some_and(|n| n.is_host()) {
                self.host_launch_gc_battle();
            }
            return;
        }
        let Some((battle, splitscreen)) = self
            .active_gc
            .as_ref()
            .and_then(|gc| Some((gc.next_battle()?, gc.splitscreen)))
        else {
            return;
        };
        let (map_key, setup) = match super::round_setup::gc_setup(
            &self.missions_dir,
            &self.assets_dir,
            &battle,
            false,
        ) {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("galactic battle setup failed: {e:#}");
                if let Some(f) = self.front.as_mut() {
                    f.menus.galactic.status_message =
                        Some(format!("Battle could not start: {e}"));
                }
                return;
            }
        };
        let mode = match battle.kind {
            galactic::BattleKind::Space => "ass".to_owned(),
            galactic::BattleKind::Ground => "con".to_owned(),
        };
        self.playlist.clear();
        self.current = None;
        self.active_campaign = None;
        if !splitscreen {
            self.split_party = None;
        }
        self.active_gc_round = setup.gc.clone();
        if self.begin_loading_key(&map_key, mode, None) {
            if splitscreen {
                self.lend_split_profiles();
            }
        } else {
            self.active_gc_round = None;
            if let Some(f) = self.front.as_mut() {
                f.menus.galactic.status_message =
                    Some("This Galactic Conquest map could not load.".to_owned());
            }
            self.init_shell();
        }
    }

    /// Launch Rise of the Empire campaign mission `index` after its opening movies.
    pub(super) fn start_campaign(&mut self, index: usize) {
        if self.netplay.is_some() {
            return;
        }
        let Some(entry) = ui::campaign::RISE_OF_THE_EMPIRE.get(index) else {
            return;
        };
        self.playlist.clear();
        self.current = None;
        self.split_party = None;
        self.active_campaign = Some(index);
        if !self.begin_loading_key(entry.map, "campaign".to_owned(), None) {
            self.active_campaign = None;
            if let Some(f) = self.front.as_mut() {
                f.menus.campaign_notice =
                    Some("This mission could not load. The log says why.".to_owned());
            }
            self.init_shell();
        }
    }

    /// The playlist's next row to the loading screen; `false` when none is
    /// left.
    fn next_round(&mut self) -> bool {
        while let Some(row) = self.playlist.pop_front() {
            if self.begin_loading(row) {
                self.lend_split_profiles();
                return true;
            }
        }
        false
    }

    /// Issue #194: every split round that starts loading takes P2-P4's Ready profiles from
    /// their seats (`SPLITSCREEN.md` 18.1 item 1: the next match or map takes them again);
    /// [`App::init_shell`] gives them back whichever way the round ends.
    fn lend_split_profiles(&mut self) {
        if self.split_party.is_none() {
            return;
        }
        if let Some(front) = self.front.as_mut() {
            front.lend_seat_profiles(&mut self.split_profiles);
        }
    }

    /// Shell → loading screen (BF1 sequence + beep), then the battle of
    /// `row`; `false` when its map is not baked.
    fn begin_loading(&mut self, row: ui::shell::Launch) -> bool {
        let mode = row.mode.subst().to_owned();
        let key = game::mods_runtime::select_world_variant(
            &row.key,
            &mode,
            &row.armies,
            row.era.as_deref(),
            42u32.wrapping_add(self.profile.career.rounds),
            false,
        );
        self.begin_loading_key(&key, mode, Some(row))
    }

    /// What the round build reads, taken now (`round_prep::RoundJob`): the
    /// row's armies, the Session Options, the profile's seed and tier, and a
    /// LAN round's setup with this peer's slot.
    fn round_job(
        &self,
        key: &str,
        mode: &str,
        row: Option<&ui::shell::Launch>,
    ) -> round_prep::RoundJob {
        round_prep::RoundJob {
            missions_dir: self.missions_dir.clone(),
            assets_dir: self.assets_dir.clone(),
            name: key.to_owned(),
            mode: mode.to_owned(),
            row_armies: row.map_or_else(
                || ["all".to_owned(), "imp".to_owned()],
                |r| r.armies.clone(),
            ),
            era: row.and_then(|r| r.era.clone()),
            session: self.session,
            seed: 42u32.wrapping_add(self.profile.career.rounds),
            difficulty: self.profile.settings.difficulty,
            net: self
                .netplay
                .as_ref()
                .and_then(|n| Some((n.loading.clone()?, n.peer.local_slot))),
            campaign_index: (mode == "campaign")
                .then_some(self.active_campaign)
                .flatten(),
            gc_battle: self
                .active_gc_round
                .as_ref()
                .and_then(|_| self.active_gc.as_ref().and_then(|gc| gc.next_battle())),
        }
    }

    /// [`App::begin_loading`] by map key and mode (`row`: the playlist row,
    /// none for a LAN round, issue #168).
    fn begin_loading_key(
        &mut self,
        key: &str,
        mode: String,
        row: Option<ui::shell::Launch>,
    ) -> bool {
        if self.netplay.is_some() && mode.eq_ignore_ascii_case("campaign") {
            return false;
        }
        // The shell music and planet backdrop stop with the shell.
        if let Some(f) = self.front.as_mut() {
            f.stop_music();
            f.clear_gal();
        }
        let maps = game::assets::discover_maps(&self.assets_dir);
        let Some((name, _, dir)) = maps.into_iter().find(|(k, ..)| *k == key) else {
            eprintln!("playlist: {key} is not baked; skipped");
            self.note_load_failure(
                row.as_ref().map_or(key, |r| r.label.as_str()),
                "this map is not baked",
            );
            return false;
        };
        // The CPU parse and the round's CPU side (the walk, the sounds and
        // the CPU-only resources) overlap playback on the worker; the GPU
        // upload and the single-player installs stay here (LAN §10.5).
        let job = self.round_job(key, &mode, row.as_ref());
        let worker = match loading::prepare_round(dir, mode.clone(), Some(job)) {
            Ok(worker) => worker,
            Err(e) => {
                eprintln!("loading worker: {e:#}");
                self.note_load_failure(
                    row.as_ref().map_or(key, |r| r.label.as_str()),
                    &format!("the loading worker did not start: {e:#}"),
                );
                return false;
            }
        };
        let art_started = std::time::Instant::now();
        let display = self
            .overlay
            .as_ref()
            .map_or_else(loading::Display::default, |overlay| {
                loading::Display::load(&self.assets_dir, key, overlay.ctx())
            });
        println!(
            "loading: presentation_assets_ms={:.3}",
            art_started.elapsed().as_secs_f64() * 1000.0
        );
        self.mode = mode;
        self.current = row;
        // The launch edge was already drained by the shell. Seed held raw pad
        // codes too: a held accept (including an unbound button) is not new.
        self.seed_loading_pads();
        self.clear_loading_input();
        let cues = (self.audio.is_some() && display.sample(std::time::Duration::ZERO).is_some())
            .then(|| loading::Cues::load(&self.assets_dir));
        // Only the LAN host skips, for everyone (issue #168); a guest's
        // presses do nothing.
        let playback = if self.netplay.as_ref().is_some_and(|n| !n.is_host()) {
            loading::Playback::no_skip()
        } else {
            loading::Playback::default()
        };
        let started = std::time::Instant::now();
        println!("loading: begin map={name} mode={}", self.mode);
        let beat = loading::Heartbeat::start(&name, started, worker.done_flag());
        self.loading = Some(Loading {
            map_name: name,
            started,
            beat,
            playback,
            display,
            worker,
            ready: None,
            shown: false,
            cues,
            held: None,
        });
        self.screen = Screen::Loading;
        self.sync_grab();
        true
    }

    /// Poll CPU work and paint independently of the presentation clock. A skip
    /// keeps drawing until CPU data is ready. GPU upload and setup still block
    /// the event thread at the explicitly timed final boundary.
    ///
    /// A LAN round start (issue #168, `lan.rs` module rules) has the same
    /// minimum; only the host skips it, for every peer. At its end the
    /// battle is installed behind the last image (`Loaded` goes out) and
    /// shown at the host's start. A join or a rejoin enters as soon as it
    /// is built.
    fn redraw_loading(&mut self) -> Result<()> {
        self.step_loading(true)
    }

    /// The event loop's own step of a loading that gets no redraws (a
    /// hidden or minimised window): after [`loading::STALL`] without a
    /// frame, the worker is polled and the loading advances unpainted, so a
    /// result (or a failure) is never left waiting for a redraw.
    fn loading_unpainted(&mut self) -> Result<()> {
        let now = std::time::Instant::now();
        let due = matches!(self.screen, Screen::Loading)
            && self.loading.as_mut().is_some_and(|l| {
                let due = loading::unpainted_due(
                    l.started,
                    l.beat.last_paint,
                    l.beat.last_unpainted,
                    now,
                );
                if due {
                    l.beat.last_unpainted = Some(now);
                }
                due
            });
        if due {
            self.step_loading(false)?;
        }
        Ok(())
    }

    /// [`App::redraw_loading`]; `paint`: draw the frame (false: the
    /// unpainted step of [`App::loading_unpainted`], which still counts as
    /// the presentation's first frame).
    fn step_loading(&mut self, paint: bool) -> Result<()> {
        self.pump_loading_pads();
        // The host's `Start` (and every other session event) first.
        self.net_idle();
        // The session's events may have ended this loading (the lobby, a
        // newer round's loading, the waiting screen): that screen is drawn
        // next, with the session still polled there.
        if !matches!(self.screen, Screen::Loading) {
            return Ok(());
        }
        // A session that ended has no start to wait for: its battle shows
        // the banner and leaves, as a running one does.
        let net = self.netplay.as_ref().map(|n| {
            let start = match n.ended {
                Some(_) => Some(std::time::Instant::now()),
                None => n.start_at(),
            };
            (n.peer.joining(), start)
        });
        let Some(l) = self.loading.as_mut() else {
            if self.netplay.is_some() {
                self.net_to_lobby(None);
            } else {
                self.init_shell();
            }
            return Ok(());
        };
        if let Some(result) = l.worker.poll() {
            match result {
                Ok(prepared) => l.ready = Some(prepared),
                Err(e) => {
                    eprintln!("failed to prepare {}: {e:#}", l.map_name);
                    let map = self.loading_label();
                    self.finish_loading();
                    self.note_load_failure(&map, &format!("{e:#}"));
                    self.loading_failed();
                    return Ok(());
                }
            }
        }
        let elapsed = l.started.elapsed();
        // The host's skip goes to every guest; a guest's ends with it.
        if let Some(n) = self.netplay.as_mut() {
            if n.peer.is_host() {
                if l.playback.skipped() && n.peer.skip_loading(&mut n.link) {
                    println!(
                        "loading: host skipped for everyone round={}",
                        n.peer.round_id()
                    );
                }
            } else if n.peer.loading_skipped() && !l.playback.skipped() {
                l.playback.host_skipped(elapsed);
                println!("loading: the host skipped round={}", n.peer.round_id());
            }
        }
        let time = l.playback.time(elapsed);
        let frame = l.display.sample(time);
        let presented =
            l.playback
                .can_enter(elapsed, l.display.duration(), l.shown, l.ready.is_some());
        let next = loading::next(
            net,
            presented,
            l.shown && l.ready.is_some(),
            l.held.is_some(),
            std::time::Instant::now(),
        );
        let prompt = l.playback.prompt(elapsed);
        if let (Some(audio), Some(cues)) = (&mut self.audio, &mut l.cues) {
            cues.update(
                audio,
                if l.playback.skipped() {
                    None
                } else {
                    frame.as_ref()
                },
            );
        }
        let notice = &mut self.load_notice;
        if let (true, Some(r), Some(overlay), Some(window)) =
            (paint, &mut self.renderer, &mut self.overlay, &self.window)
        {
            let now = std::time::Instant::now();
            let paint = overlay.begin(window, |ctx| {
                l.display
                    .draw(ctx, &l.map_name, time, frame.as_ref(), prompt);
                notice.draw(ctx, now, game::session_log::path());
            });
            if let Err(e) = r.render_with_overlay(
                &Camera::default(),
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, view, size| overlay.paint(&paint, dev, q, enc, view, size)),
            ) {
                self.finish_loading();
                return Err(e.into());
            }
            l.beat.painted(std::time::Instant::now());
        }
        if next == loading::Next::Enter {
            let map = self.loading_label();
            let mut l = self.finish_loading().expect("loading round");
            let prepared = l.ready.take().expect("ready CPU scene");
            println!(
                "loading: cpu_parse_ms={:.3} presentation_wall_ms={:.3}",
                prepared.cpu_ms,
                l.started.elapsed().as_secs_f64() * 1000.0
            );
            // The heartbeat keeps going through the upload (`l` lives on).
            l.beat.set_phase(loading::Phase::Upload);
            if let Err(e) = self.start_battle(l.map_name.clone(), prepared) {
                eprintln!("failed to start {}: {e:#}", l.map_name);
                self.note_load_failure(&map, &format!("{e:#}"));
                self.loading_failed();
            }
        } else if next == loading::Next::Hold {
            self.hold_battle();
        } else if next == loading::Next::Show {
            self.show_held();
        } else if let Some(l) = self.loading.as_mut() {
            l.shown = true;
        }
        Ok(())
    }

    /// A LAN round start's presentation is over: the battle is installed
    /// (`Loaded` goes out) and held behind the last image.
    fn hold_battle(&mut self) {
        let Some(l) = self.loading.as_mut() else {
            return;
        };
        let prepared = l.ready.take().expect("ready CPU scene");
        let name = l.map_name.clone();
        l.beat.set_phase(loading::Phase::Upload);
        println!(
            "loading: cpu_parse_ms={:.3} presentation_wall_ms={:.3}",
            prepared.cpu_ms,
            l.started.elapsed().as_secs_f64() * 1000.0
        );
        match self.install_battle(name.clone(), prepared) {
            Ok((setup, walk, cube, gpu)) => {
                if let Some(l) = self.loading.as_mut() {
                    l.beat.set_phase(loading::Phase::Held);
                    l.held = Some(Held {
                        setup,
                        walk,
                        cube,
                        gpu,
                        at: std::time::Instant::now(),
                    });
                }
            }
            Err(e) => {
                eprintln!("failed to start {name}: {e:#}");
                self.finish_loading();
                self.loading_failed();
            }
        }
    }

    /// The host's start: the held battle is shown and its first frame steps
    /// tick 0's bundle. A press made during the hold stays quarantined.
    fn show_held(&mut self) {
        let Some(held) = self.loading.as_mut().and_then(|l| l.held.take()) else {
            return;
        };
        let l = self.finish_loading().expect("loading round");
        let now = std::time::Instant::now();
        if let Some(n) = self.netplay.as_mut() {
            n.peer.begin_play();
            let late = n.start_at().map_or(0.0, |t| {
                now.saturating_duration_since(t).as_secs_f64() * 1000.0
            });
            let lead = n.start.map_or(0.0, |(_, w)| w * 1000.0);
            println!(
                "loading: net hold_ms={:.3} presentation_wall_ms={:.3} start_lead_ms={lead:.3} \
                 start_late_ms={late:.3}",
                now.saturating_duration_since(held.at).as_secs_f64() * 1000.0,
                now.saturating_duration_since(l.started).as_secs_f64() * 1000.0,
            );
        }
        self.enter_battle(held.setup, held.walk, held.cube, held.gpu);
        self.net_names_to_feed();
    }

    fn finish_loading(&mut self) -> Option<Loading> {
        let mut l = self.loading.take()?;
        l.cues = None;
        // A held battle that is not shown (the lobby, a newer round) goes
        // with its scene.
        if l.held.take().is_some() {
            if let Some(r) = self.renderer.as_mut() {
                r.clear_scene();
            }
        }
        self.loading_edges.quarantine();
        self.loading_pad_blocked = self.any_pad_button_down();
        self.clear_loading_input();
        Some(l)
    }

    /// The loading's map for a notice: its playlist row's label, or the
    /// map's name.
    fn loading_label(&self) -> String {
        self.current.as_ref().map_or_else(
            || {
                self.loading
                    .as_ref()
                    .map_or_else(String::new, |l| l.map_name.clone())
            },
            |r| r.label.clone(),
        )
    }

    /// A single-player load of `map` failed for `reason`: say so on screen
    /// (`load_notice`). A LAN round has its own refusal texts.
    fn note_load_failure(&mut self, map: &str, reason: &str) {
        if self.netplay.is_none() {
            self.load_notice.push(map, reason);
        }
    }

    fn loading_failed(&mut self) {
        pak::set_overlay_scope(None);
        if let Some(r) = self.renderer.as_mut() {
            r.clear_scene();
        }
        // A LAN round that cannot be built here: the host is told (so its
        // barrier does not wait) and the lobby waits for the next.
        if self.netplay.is_some() {
            self.net_round_failed("This round could not be built here".into());
            return;
        }
        self.current = None;
        if !self.next_round() {
            self.init_shell();
        }
    }

    /// Build resources in launch order. Shell supplies its newly resolved setup;
    /// direct launch uses the setup already stored on the App.
    fn battle_resources(
        &mut self,
        renderer: &mut Renderer,
        scene: &game::assets::Scene,
        setup: Option<&BattleSetup>,
    ) -> Result<(WalkSim, MeshHandle)> {
        self.battle_resources_for(renderer, scene, setup, None, None)
    }

    /// [`App::battle_resources`]; `net`: a LAN round's setup and the local
    /// slot (issue #168): the walk is every peer's build
    /// (`round_setup::build_round`) and nothing local is written into its
    /// sim (cheats, career, assist, look and handicap come from the setup).
    fn battle_resources_for(
        &mut self,
        renderer: &mut Renderer,
        scene: &game::assets::Scene,
        setup: Option<&BattleSetup>,
        net: Option<(&game::netplay::RoundSetup, u8)>,
        built: Option<(WalkSim, round_prep::Extras)>,
    ) -> Result<(WalkSim, MeshHandle)> {
        let laps = std::time::Instant::now();
        let setup = setup.unwrap_or(&self.setup);
        let (mut walk, extras) = match (built, net) {
            (Some((walk, extras)), _) => (walk, Some(extras)),
            (None, Some((round, local))) => (
                super::round_setup::build_round(
                    scene,
                    round,
                    &self.missions_dir,
                    &self.assets_dir,
                    local,
                )?,
                None,
            ),
            (None, None) => (make_walk(scene, setup)?, None),
        };
        let walk_ms = laps.elapsed().as_secs_f64() * 1000.0;
        let lockstep = net.is_some();
        let cube = upload_unit_cube(renderer)?;
        self.fx_quad = game::viewer::upload_billboard_quad(renderer).ok();
        self.fx_sprite = game::viewer::upload_fx_sprite(renderer).ok();
        let dir = self.assets_dir.clone();
        self.squad_icons = squad_icons(renderer, &dir);
        self.hud_view = load_hud_view(&dir, renderer);
        self.world_markers = Some(upload_world_marker_assets(renderer, self.hud_view.as_ref()));
        self.bolts = game::bolt_vis::BoltVis::new(&self.assets_dir, &scene.manifest.source_game);
        renderer.set_sky_seed(
            game::classdb::fnv1a_lowercase(&scene.manifest.map) ^ setup.seed.rotate_left(11),
        );
        if let Some(mission) = setup.mission.as_ref() {
            if let Err(error) = game::forest::configure(renderer, scene, Some(mission)) {
                eprintln!("forest: {error:#}");
            }
        }
        // `[ours]` The session's cheats, whatever the setup says (CHEAT2).
        if !lockstep {
            self.cheats.install(&mut walk.sim);
            walk.sim
                .install_medal_career(walk.player, self.profile.career.medals);
            walk.sim
                .set_career_award_bonuses(self.profile.settings.career_awards);
        }
        walk.blend = game::render_blend::Blend::from_env();
        let cpu = std::time::Instant::now();
        match extras {
            // Loaded and decoded on the loading worker (`round_prep`).
            Some(x) => {
                // Its levels are set in `start_battle`.
                self.sounds = x.sounds;
                self.foley = x.foley;
                self.engines = x.engines;
                self.ambience = x.ambience;
                self.feed = x.feed;
                // The worker built the feed before the single-player
                // career above: its opening medals are read again.
                self.feed.set_opening_medals(&walk);
                self.fx = x.fx;
                self.weather = x.weather;
            }
            None => {
                self.engines = game::engine_sound::EngineSounds::new(&scene.dir, &walk);
                self.ambience =
                    game::ambience::Ambience::load(&scene.manifest, &scene.dir, &setup.classes_dir);
                let foley_table = self.sounds.as_mut().and_then(|sl| {
                    let table = sl.for_walk(&scene.dir, &walk);
                    preload_sounds(sl);
                    table
                });
                self.foley = game::foley::Foley::load(&scene.dir, &walk, foley_table);
                self.feed = game::event_feed::EventFeed::for_walk(
                    &self.assets_dir,
                    &scene.manifest.source_game,
                    &walk,
                );
                self.fx = game::fx::Fx::for_walk(
                    &self.assets_dir,
                    &scene.dir,
                    &scene.manifest.source_game,
                    &walk,
                );
                self.fx.set_water(&scene.manifest);
                self.fx.set_scene_effects(scene);
                self.weather = game::weather::Weather::load(
                    &scene.manifest,
                    &self.assets_dir,
                    &scene.dir,
                    WEATHER_SEED,
                );
            }
        }
        // Each further local player's own message feed, whichever way the round loaded (the
        // loading worker's extras carry the round's one feed only): a split player without
        // one has no HUD model, so no HUD and no spawn screen.
        self.split_previews.clear();
        // A new round's sim starts again at tick 0: the further players' rumble (its fire gate is an
        // absolute tick, its last mount a unit of the old round) starts fresh with it.
        self.split_rumble.clear();
        // A LAN round's locals are the session's (issue #194 B20): one feed each.
        let players = match self.netplay.as_ref() {
            Some(n) if self.split_party.is_some() => n.peer.local_count(),
            _ => split::wanted_players(self.split_party.as_ref()),
        };
        self.split_source_game
            .clone_from(&scene.manifest.source_game);
        self.split_feeds = split::extra_feeds(
            &self.assets_dir,
            &scene.manifest.source_game,
            &walk,
            players,
        );
        // A single-player round names its human by the profile, as a LAN
        // round does by the session names (`lan::net_names_to_feed`); the
        // new battle's feeds start from a new table.
        self.names.clear();
        self.names_fed = None;
        // Each round's views start with fresh sight answers, one set for the single view.
        self.name_tags = vec![Default::default()];
        if let Some(name) = single_player_name(lockstep, &self.profile.name) {
            self.names.set([(0, name.as_str())]);
        }
        // `App::feed_names`, by field (`setup` still borrows `self`).
        self.feed.set_player_names(self.names.iter());
        for feed in &mut self.split_feeds {
            feed.set_player_names(self.names.iter());
        }
        self.names_fed = Some(self.names.generation());
        if let Some(sl) = self.sounds.as_mut() {
            sl.rate_mul = self.cheats.sfx_rate();
        }
        let cpu_ms = cpu.elapsed().as_secs_f64() * 1000.0;
        self.blackbox = start_blackbox(scene, &walk, &self.mode, setup, self.sounds.as_mut());
        self.matchlog = start_matchlog(scene, &walk, &self.mode, setup);
        self.session_stats = start_session_stats(
            scene,
            &walk,
            &self.mode,
            setup,
            self.netplay.as_ref().map(|n| n.is_host()),
        );
        let gpu = std::time::Instant::now();
        renderer.set_look(&game::graphics_tier::look_for(
            &self.profile.settings,
            self.tiers.down,
        ));
        self.fx.preload(renderer);
        self.soldier_vis = Some(game::soldier_vis::SoldierVisuals::for_walk(
            renderer,
            &self.assets_dir,
            scene,
            &walk,
        ));
        if let Some(vis) = self
            .soldier_vis
            .as_mut()
            .filter(|_| self.display_ext.is_some())
        {
            vis.load_tracked_arms(renderer);
        }
        self.vehicle_vis = game::viewer::VehicleVisuals::load(
            renderer,
            scene,
            &self.assets_dir,
            &walk.vehicle_geometry,
        );
        if let Some(specs) = super::battle::ctf_flag_specs(setup.mission.as_ref(), &walk, scene) {
            self.vehicle_vis
                .configure_ctf_flags(renderer, scene, &specs);
        }
        self.vehicle_vis
            .set_ctf_flag_classes(super::battle::ctf_flag_classes(
                setup.mission.as_ref(),
                &walk,
                scene,
            ));
        self.vehicle_vis.set_treads(walk.hover_treads.clone());
        let lit_chunks = self.vehicle_vis.load_chunks(
            renderer,
            scene,
            &self.assets_dir,
            &self.fx.chunk_models(),
        );
        self.fx.set_lit_chunks(lit_chunks);
        self.deka_vis =
            game::viewer::DroidekaVisuals::load(renderer, scene, &self.assets_dir, &walk);
        // What the battle can show later, behind the loading (card HITCH).
        self.vehicle_vis.preload(renderer, &walk.sim);
        self.bolts.preload(renderer, &walk);
        if !lockstep {
            walk.sim.assist_intensity = self.profile.settings.assist_intensity;
            walk.sim.pad_look_sensitivity =
                walk.pad_look_for_battle(self.profile.settings.pad_look_sensitivity);
        }
        walk.fov = self.profile.settings.fov_scales();
        if let Some(m) = walk.music.as_mut() {
            m.volume = game::music::volume_from_env(self.profile.settings.music_volume);
        }
        // THE MAINTAINER'S RULE: the aim assist is the PLAYER'S switch — no difficulty
        // tier reads it (the PS2 BF2's Elite clears it, RE §9.3; not ours).
        if !lockstep {
            walk.sim.assist_armed = self.profile.settings.aim_assist;
            walk.sim.team_handicap_on = self.profile.settings.team_handicap_on;
        }
        println!(
            "loading: event_thread walk_ms={walk_ms:.3} cpu_resources_ms={cpu_ms:.3} \
             visuals_ms={:.3}",
            gpu.elapsed().as_secs_f64() * 1000.0
        );
        Ok((walk, cube))
    }

    /// Load the map + build the battle with the shell's settings.
    fn start_battle(&mut self, name: String, prepared: loading::Prepared) -> Result<()> {
        let (setup, walk, cube, gpu) = self.install_battle(name, prepared)?;
        self.enter_battle(setup, walk, cube, gpu);
        // The new round's feed names its humans from the first tick.
        self.net_names_to_feed();
        Ok(())
    }

    /// [`App::start_battle`] up to the battle's first frame: the upload, the
    /// resources and a LAN round's `round_built` (its `Loaded`).
    fn install_battle(
        &mut self,
        name: String,
        prepared: loading::Prepared,
    ) -> Result<(BattleSetup, WalkSim, MeshHandle, SceneGpu)> {
        let renderer = self
            .renderer
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no renderer"))?;
        let upload_started = std::time::Instant::now();
        let scene = prepared.scene;
        let _preload = game::assets::prefetch::record(&game::assets::prefetch::load_key(
            &scene.dir, &self.mode,
        ));
        // Both sides of the upload are printed as they happen, so a log
        // that stops between them points at the GPU (the heartbeat goes on
        // with `phase=gpu-upload`).
        println!("loading: gpu upload begins map={name}");
        let gpu = super::battle::upload_battle_scene(renderer, &scene, &prepared.load)?;
        let upload_ms = upload_started.elapsed().as_secs_f64() * 1000.0;
        println!("loading: gpu upload done map={name} upload_ms={upload_ms:.3}");
        let setup_started = std::time::Instant::now();
        let round = prepared.round;
        if round.is_none() {
            self.sounds = game::sounds::SoundLib::load(&scene.dir);
            self.sync_audio_levels();
        }
        self.music_voice = None;
        // A LAN round (issue #168) is the host's setup, built alike on every peer.
        let net_round = self.netplay.as_mut().and_then(|n| n.loading.take());
        let local_slot = self.netplay.as_ref().map_or(0, |n| n.peer.local_slot);
        let (setup, built) = match round {
            Some(r) => {
                println!("loading: worker {}", r.laps);
                (r.setup, Some((r.walk, r.extras)))
            }
            None => {
                let setup = self.serial_setup(&name, net_round.as_ref())?;
                (setup, None)
            }
        };
        // Release the renderer field borrow while installing the other App resources.
        let mut renderer = self.renderer.take().expect("loaded renderer");
        let resources = self.battle_resources_for(
            &mut renderer,
            &scene,
            Some(&setup),
            net_round.as_ref().map(|r| (r, local_slot)),
            built,
        );
        self.renderer = Some(renderer);
        let (mut walk, cube) = resources?;
        self.sync_audio_levels();
        match self.netplay.as_mut() {
            // `build_round` opened the screens and seated the humans.
            Some(n) => n.round_built(&mut walk),
            None => super::battle::open_spawn_screens(&mut walk, setup.mission.as_ref()),
        }
        println!(
            "loading: upload_ms={upload_ms:.3} setup_ms={:.3}",
            setup_started.elapsed().as_secs_f64() * 1000.0
        );
        self.quality_map =
            game::quality_governor::map_label(&scene.dir, &scene.manifest.map, setup.xl);
        Ok((setup, walk, cube, gpu))
    }

    /// The shell's or a LAN round's setup, built on the event thread (a
    /// loading without a round job).
    fn serial_setup(
        &self,
        name: &str,
        net_round: Option<&game::netplay::RoundSetup>,
    ) -> Result<BattleSetup> {
        // The mission whose pair was picked (Republic against CIS runs the
        // map's Clone Wars script), the player's army on its own team there;
        // a cross-era pair runs the map's default mission (card ERAM).
        // The playlist row's armies (its era, or `[ours]` a cross-era pair).
        let row_armies = self.current.as_ref().map_or_else(
            || ["all".to_owned(), "imp".to_owned()],
            |r| r.armies.clone(),
        );
        if net_round.is_none() && self.netplay.is_none() && self.mode == "campaign" {
            if let Some(entry) = self
                .active_campaign
                .and_then(|i| ui::campaign::RISE_OF_THE_EMPIRE.get(i))
            {
                return super::round_setup::campaign_setup(
                    &self.missions_dir,
                    &self.assets_dir,
                    entry,
                    42u32.wrapping_add(self.profile.career.rounds),
                    self.profile.settings.difficulty,
                );
            }
        }
        match net_round {
            Some(round) => {
                super::round_setup::battle_setup(round, &self.missions_dir, &self.assets_dir)
            }
            None => super::round_setup::shell_setup(
                &self.missions_dir,
                &self.assets_dir,
                name,
                &self.mode,
                &row_armies,
                self.current.as_ref().and_then(|r| r.era.as_deref()),
                &self.session,
                42u32.wrapping_add(self.profile.career.rounds),
                self.profile.settings.difficulty,
            ),
        }
    }

    /// The built battle in play: the profile autosave, the App's
    /// battle state, the first frame next.
    fn enter_battle(&mut self, setup: BattleSetup, walk: WalkSim, cube: MeshHandle, gpu: SceneGpu) {
        if let Err(e) = self.profile.save() {
            eprintln!("profile autosave failed: {e:#}");
        }
        let mut walk = walk;
        let lan_seats = self.lan_split_seats(&walk);
        self.split = split::seat(
            &mut walk,
            setup.mission.as_ref(),
            lan_seats.as_deref(),
            self.profile.settings.viewpoint,
            self.split_party.as_ref(),
        );
        // LAN: each human's team is its seat's (`HumanSeat::team`), and the
        // battle keeps single player's metagame rules and bonus announcements.
        if self.netplay.is_some() {
            self.active_gc_round = setup.gc.clone();
        } else if let (Some(gc_round), Some(gc_state)) = (
            setup.gc.as_ref(),
            self.active_gc.as_ref().and_then(|g| g.state.as_ref()),
        ) {
            let forced = gc_round.forced_seat_teams(gc_state);
            for local_idx in 0..walk.local_count() {
                let seat = self
                    .split
                    .as_ref()
                    .map_or(local_idx, |s| s.seats.seat_number(local_idx));
                if let Some(team) = forced.get(seat).copied().flatten() {
                    let slot = usize::from(walk.local_slot_of(local_idx));
                    game::gc_battle::assign_gc_player_team(&mut walk.sim, slot, team);
                }
            }
        }
        self.say_split_seat_failed(&walk);
        self.install_seat_profiles(&mut walk);
        self.name_split_players(&walk);
        self.walk = Some((walk, cube));
        self.gpu = Some(gpu);
        self.setup = setup;
        self.paused = false;
        self.pause_menu.reset();
        self.round_over = false;
        self.quit_clicked = false;
        self.restart_clicked = false;
        if let Some(r) = self.renderer.as_mut() {
            r.atmosphere_time = Some(0.0);
        }
        self.kbm.release_keys();
        self.resume_gate = core::sim::HeldEat::default();
        self.outcome_reported = false;
        self.round_recorded = false;
        self.screen = Screen::Battle;
        self.sync_grab();
        self.start_frame_record();
    }

    /// A battle's first frame is next: the frame record starts over and the
    /// black box writes it into its snapshots (card HITCH).
    fn start_frame_record(&mut self) {
        // The governor keeps the level it learned and warms up again.
        self.governor.restart();
        if let Some(p) = self.frame_profile.as_mut() {
            p.reset();
            if let Some(bb) = self.blackbox.as_mut() {
                bb.frame_record(p.record());
            }
        }
    }

    /// The black box's `exit` snapshot, written before the battle goes, and
    /// the frame record's summary line.
    fn blackbox_exit(&mut self) {
        if let Some(h) = self.frame_profile.as_ref().and_then(|p| p.hitches()) {
            println!("frame record: {}", h.summary());
        }
        if let (Some(bb), Some((walk, _))) = (self.blackbox.as_mut(), self.walk.as_ref()) {
            bb.write("exit", Some(walk), true);
        }
        self.blackbox = None;
        self.snapshot_requested = false;
        self.snapshot_notice = None;
        // Card DPRX: a battle left before its outcome still writes its log.
        if let (Some(m), Some((walk, _))) = (self.matchlog.as_mut(), self.walk.as_ref()) {
            if let Some(p) = m.write(&walk.sim, "quit") {
                println!("matchlog: wrote {}", p.display());
            }
        }
        self.matchlog = None;
        // A battle left before its outcome still writes its session stats.
        if let (Some(s), Some((walk, _))) = (self.session_stats.as_mut(), self.walk.as_ref()) {
            if let Some(p) = s.write(walk, self.feed.round(), Some(&self.feed), "quit") {
                println!("{}", s.wrote_line(&p));
            }
        }
        self.session_stats = None;
    }

    fn game_audio_paused(&self) -> bool {
        // Tutorial narration continues while an objective popup is shown.
        // From the round's end movie on the battle is silent (`RoundEnd::silenced`).
        let ended = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.silenced()));
        self.in_battle()
            && (self.paused && self.netplay.is_none() || ended || self.battle_movie_pending())
    }

    /// The battle's clock is stopped: paused in single player. A LAN round
    /// never stops (issue #168): its pause menu overlays a running battle.
    fn frozen(&self) -> bool {
        self.in_battle()
            && self.netplay.is_none()
            && (self.paused
                || self.campaign_map.is_some()
                || self.battle_movie_pending()
                || self.round_end_held()
                || self
                    .walk
                    .as_ref()
                    .is_some_and(|(w, _)| w.campaign.as_ref().is_some_and(|c| c.popup().is_some())))
    }

    /// A decided single-player round holds the world still from the banner
    /// on: BF2's frame driver `FUN_00425840` takes its pause branch (the one
    /// `DAT_00600b44` takes) once the game-over flag `DAT_00600b3c` is up and
    /// the game is not networked, skipping the world step and leaving only
    /// the banner, the stats screens and the audio running (B2 470204-470214;
    /// the flag is raised after the step that decided the round, 470297-470300).
    /// A LAN round steps on, as the PS2's networked branch does.
    fn round_end_held(&self) -> bool {
        self.netplay.is_none()
            && self
                .walk
                .as_ref()
                .is_some_and(|(w, _)| w.sim.outcome.is_some())
    }

    /// Pause or resume the game's mixer bus to match [`App::game_audio_paused`].
    /// Run every frame, so every way out of the pause (Resume, a respawn,
    /// leaving the battle) brings the sound back.
    fn sync_pause_audio(&mut self) {
        let paused = self.game_audio_paused();
        if let Some(a) = self.audio.as_mut() {
            a.set_game_paused(paused);
        }
        if !paused {
            if let (Some(gc_round), Some((walk, _))) =
                (self.active_gc_round.as_mut(), self.walk.as_mut())
            {
                gc_round.maybe_announce_bonuses(walk);
            }
        }
    }

    /// Restart Mission: the battle in play again from its loading screen, the
    /// rest of the playlist after it and the session's cheats kept. The left
    /// round is recorded as a Quit's is.
    fn restart_round(&mut self) {
        if self.active_gc_round.is_some() {
            return;
        }
        if let Some(idx) = self.active_campaign.take() {
            self.leave_battle();
            self.start_campaign(idx);
            return;
        }
        let Some(row) = self.current.clone() else {
            return;
        };
        self.leave_battle();
        requeue_front(&mut self.playlist, row);
        if !self.next_round() {
            self.playlist.clear();
            self.cheats.end();
        }
    }

    /// Back on the shell after campaign mission `idx`. Training (`idx` 0)
    /// never touches the saves. After a story battle that ended in a result
    /// (`finished`) the planet screen asks to save first: `ifs_campaign_main`
    /// ApplyBattleResult sets `requestSave` for a win and a loss alike
    /// (main.f8 pc 36-37; a result is the winning team, 1 or 2:
    /// `ifs_freeform_main` soak mode draws `math.random(2)`), and
    /// `ifs_campaign_battle` Enter shows it (main.f0 pc 97-99). The last
    /// turn's win ends the campaign instead (`ifs_campaign_main` NextTurn
    /// main.f10 pc 15-17 pushes `ifs_campaign_end`).
    fn finish_campaign_round(&mut self, idx: usize, won: bool, finished: bool, outro_played: bool) {
        self.profile.campaign.training_prompted = true;
        if won {
            self.profile.campaign.record_victory(idx);
        }
        if let Err(e) = self.profile.save() {
            eprintln!("campaign profile save failed: {e:#}");
        }
        let assets_dir = self.assets_dir.clone();
        let unlocked = self.profile.campaign.unlocked;
        let front = self
            .front
            .get_or_insert_with(|| front::FrontShell::new(&assets_dir));
        front.menus.set_training_prompted(true);
        front.menus.set_campaign_unlocked(unlocked);
        if idx == 0 {
            if won {
                front.stop_music();
                if !outro_played {
                    front
                        .cutscenes
                        .push_back(ui::campaign::RISE_OF_THE_EMPIRE[0].outro_movie.to_owned());
                }
                front.menus.open_page(ui::shell_ps2::Page::RiseNewLoad);
            } else {
                front.menus.open_page(ui::shell_ps2::Page::Singleplayer);
            }
            return;
        }
        let last_idx = ui::campaign::RISE_OF_THE_EMPIRE.len() - 1;
        let next = if won { (idx + 1).min(last_idx) } else { idx };
        front.menus.select_campaign_mission(next);
        if won {
            front.stop_music();
            if !outro_played {
                front
                    .cutscenes
                    .push_back(ui::campaign::RISE_OF_THE_EMPIRE[idx].outro_movie.to_owned());
            }
            if idx < last_idx {
                if let Some(crawl) = ui::campaign::RISE_OF_THE_EMPIRE[next].crawl_movie {
                    front.cutscenes.push_back(crawl.to_owned());
                }
                front.menus.open_page(ui::shell_ps2::Page::CampaignBattle);
            } else {
                front.queue_credits(&assets_dir);
                // The page owns skip / exit navigation; the game draws the
                // crawl it invokes (`front::credits::Crawl`).
                front.menus.open_page(ui::shell_ps2::Page::Credits);
                return;
            }
        } else {
            front.menus.open_page(ui::shell_ps2::Page::CampaignBattle);
        }
        if finished {
            front.menus.open_campaign_saves(
                ui::shell_ps2::campaign_saves::SaveMode::Save,
                ui::shell_ps2::campaign_saves::SaveReturn::Battle,
                true,
            );
        }
    }

    /// Back on the shell after a Galactic Conquest battle: apply outcome, autosave,
    /// and reopen `Page::GalacticConquest` on `BattleResult` or `CampaignEnd`.
    fn finish_gc_round(
        &mut self,
        gc_round: game::gc_battle::GcRound,
        winning_team: Option<u8>,
        quit_seat: Option<u8>,
    ) {
        let Some(gc) = self.active_gc.as_mut() else {
            return;
        };
        let winner_side = match winning_team {
            Some(t) => gc_round.gc_winner_for_team(t),
            None => {
                // Early quit before round completion counts as defeat for the quitter's side.
                let human_side = gc.human_side_for_quit(quit_seat, gc_round.gc_winner_for_team(0));
                1 - human_side
            }
        };
        let assets_dir = self.assets_dir.clone();
        let save_dir = front::galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        let front = self
            .front
            .get_or_insert_with(|| front::FrontShell::new(&assets_dir));
        front
            .menus
            .open_page(ui::shell_ps2::Page::GalacticConquest);
        if let Err(e) = gc.apply_battle_outcome(winner_side, &mut front.menus.galactic, &save_dir) {
            eprintln!("galactic outcome apply failed: {e}");
            front.menus.galactic.status_message = Some(format!("Outcome error: {e}"));
        }
    }

    /// Battle → shell (records the round). A LAN session ends with it
    /// (issue #168).
    fn leave_battle(&mut self) {
        self.campaign_map = None;
        // Issue #194: each further local player's round goes to their own seat's profile, by the
        // seats as the match had them (snapshotted before the split state ends below).
        let seats = self
            .walk
            .as_ref()
            .map(|(w, _)| {
                split::round_seat_numbers(
                    self.split.as_ref(),
                    self.netplay.as_ref(),
                    self.split_party.as_ref(),
                    w,
                )
            })
            .unwrap_or_default();
        // GC splitscreen: the seat that opened the Game Menu and chose Quit; a battle left early
        // counts as lost for its side (GALACTIC_CONQUEST.md 4.9).
        let gc_quit_seat = self
            .pause_opened_by
            .and_then(|(o, _)| self.split.as_ref().map(|s| s.seats.seat_number(o) as u8));
        // Issue #194: the seats as the match left them go back to the Players screen and to the
        // playlist's next round; the split state itself ends with the walk.
        if let Some(split) = self.split.take() {
            // The keyboard's mouse settings and keys are the host's again.
            self.kbm.follow(&self.profile.settings);
            self.refresh_context_bindings();
            if let Some(party) = self.split_party.as_mut() {
                *party = split.party_back(party);
                if let Some(front) = self.front.as_mut() {
                    front.set_party(party.clone());
                }
            }
        }
        let finished_campaign = self.active_campaign.take();
        // A LAN battle's outcome is the host's to apply (`lobby::net_round_finished`).
        let finished_gc = self
            .active_gc_round
            .take()
            .filter(|_| !self.active_gc.as_ref().is_some_and(|g| g.is_lan()));
        let gc_winning_team = if finished_gc.is_some() && self.round_over {
            self.walk.as_ref().and_then(|(w, _)| w.sim.outcome)
        } else {
            None
        };
        let finished_round = finished_campaign.is_some() && self.round_over;
        let won_campaign = finished_round
            && self
                .walk
                .as_ref()
                .is_some_and(|(w, _)| w.sim.outcome == Some(0));
        // The battle played the mission's end movie before its stats.
        let outro_played = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.movie_played()));
        self.end_movie_voice = None;
        if let Some(front) = self.front.as_mut() {
            front.cutscenes.clear();
            front.movie_audio = None;
            if let Some(m) = front.movie.as_mut() {
                m.stop();
            }
        }
        if let Some(n) = self.netplay.take() {
            n.shutdown();
        }
        self.rumble_effect = None;
        self.rumble_tick = Default::default();
        // The further players' rumble too: its fire gate is a tick of the round just left.
        self.split_rumble.clear();
        self.blackbox_exit();
        if let Some((walk, _)) = self.walk.as_mut() {
            if !self.round_recorded {
                self.round_recorded = true;
                record_round(&mut self.profile, walk, self.feed.battle_stats());
                career::record_split_rounds(
                    &mut self.split_profiles,
                    walk,
                    &self.split_feeds,
                    &seats,
                );
            }
        }
        self.walk = None;
        pak::set_overlay_scope(None);
        self.music_voice = None;
        self.gpu = None;
        // The map's sky and look stay in the renderer otherwise, and the
        // shell's frames draw them behind the movie.
        if let Some(r) = self.renderer.as_mut() {
            r.clear_scene();
        }
        self.hud_view = None;
        self.world_markers = None;
        // Drop every held or playing battle sound so nothing leaks over the shell.
        if let Some(a) = self.audio.as_mut() {
            a.clear_game_bus();
        }
        self.paused = false;
        self.pause_menu.reset();
        self.kbm.release_keys();
        self.clear_loading_input();
        self.loading_edges.quarantine();
        self.loading_pad_blocked = self.any_pad_button_down();
        self.resume_gate = core::sim::HeldEat::default();
        self.release_mouse();
        if let Some(sl) = self.sounds.as_mut() {
            sl.stop_loops();
        }
        self.sounds = None;
        self.foley = None;
        self.engines = Default::default();
        self.ambience = Default::default();
        self.weather = None;
        if let Some(f) = self.front.as_mut() {
            f.clear_gal();
        }
        self.sync_pause_audio();
        self.init_shell();
        if let Some(idx) = finished_campaign {
            self.finish_campaign_round(idx, won_campaign, finished_round, outro_played);
        }
        if let Some(gc_round) = finished_gc {
            self.finish_gc_round(gc_round, gc_winning_team, gc_quit_seat);
        }
    }

    /// The control prompts' icons this frame.
    fn sync_audio_levels(&mut self) {
        let s = &self.profile.settings;
        if let Some(lib) = self.sounds.as_mut() {
            lib.set_user_volumes(s.effects_volume, s.dialogue_volume);
        }
    }

    fn current_icons(&mut self) -> ui::input_icons::Icons {
        self.icon_device.sync(self.gilrs.as_ref(), &self.active_pad);
        let settings = &self.profile.settings;
        game::input_icons::with_keyboard(
            game::input_icons::icons(
                self.icon_device.set(settings.input_icons),
                self.context_gamepad
                    .as_ref()
                    .unwrap_or(&settings.controller_bindings),
            ),
            &self.kbm.bindings,
        )
    }

    /// Raw menu buttons this frame as edge bits: 1 up, 2 down, 4 left,
    /// 8 right, 16 confirm (Cross), 32 back (Circle), 64 Start, 128 L1,
    /// 256 R1, 512 Square, 1024 / 2048 a value step left / right.
    fn menu_edges(&mut self) -> u32 {
        let mut now = 0u32;
        // Split: every seated player's own pad (by local index) and the keyboard's player.
        let split_live = self.split_on();
        let (seat_pads, keyboard_player): (Vec<Option<gilrs::GamepadId>>, Option<usize>) =
            match self.split.as_ref().filter(|_| split_live) {
                Some(s) => (
                    (0..s.inputs.len()).map(|i| s.seats.pad_of(i)).collect(),
                    s.seats.keyboard_player(),
                ),
                None => (Vec::new(), None),
            };
        self.split_start_seat = None;
        if !split_live {
            self.split_start_prev.clear();
        }
        let mut seat_live: Vec<bool> = Vec::new();
        if let Some(g) = &mut self.gilrs {
            let was = self.active_pad.id;
            let map = &self.profile.settings.controller_bindings;
            if input::pump_tracking(g, &mut self.active_pad) {
                self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
                self.gameplay_stick.select(None);
                self.stick_range.reset();
            } else if self.active_pad.id != was {
                self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
            }
            if self.loading_pad_blocked {
                loading::suppress_pad_until_release(
                    &mut self.loading_pad_blocked,
                    loading::pad_buttons_down(g),
                );
            }
            // Each seated player's own pad is connected now (after this frame's pump).
            seat_live = seat_pads
                .iter()
                .map(|id| id.is_some_and(|id| g.connected_gamepad(id).is_some()))
                .collect();
            // Split: Start on any seated player's own pad (the active pad is only one of them).
            if split_live {
                let pressed: Vec<bool> = seat_pads
                    .iter()
                    .map(|id| {
                        id.and_then(|id| g.connected_gamepad(id))
                            .is_some_and(|p| p.is_pressed(gilrs::Button::Start))
                    })
                    .collect();
                let edge = split::seat_start_edge(&mut self.split_start_prev, &pressed);
                self.split_start_seat = edge.filter(|_| !self.paused && !self.loading_pad_blocked);
            }
        }
        if split_live && self.paused && self.gilrs.is_some() {
            self.settle_split_menu(keyboard_player, &seat_live);
        }
        let gc_shop = matches!(self.screen, Screen::Shell)
            && self.front.as_ref().is_some_and(|f| {
                f.menus.page == ui::shell_ps2::Page::GalacticConquest
                    && f.menus.galactic.opens_shop()
            });
        let (owner_pad, keyboard_drives) = (self.pause_owner_pad(), self.pause_keyboard_drives());
        // The menu's source pad changed (its owner set, passed on or cleared): this frame's
        // held buttons on the new source are not fresh presses.
        let source_changed = owner_pad != self.prev_menu_owner;
        self.prev_menu_owner = owner_pad;
        if let Some(g) = &mut self.gilrs {
            // Split with the Game Menu open: only its opener's pad drives it.
            let pad = match owner_pad {
                Some(Some(id)) => g.connected_gamepad(id).map(|p| (id, p)),
                Some(None) => None,
                None => input::active_gamepad(g, &self.active_pad),
            };
            if let Some((_, pad)) = pad.filter(|_| !self.loading_pad_blocked) {
                use gilrs::Button;
                let bits = [
                    (Button::DPadUp, 1),
                    (Button::DPadDown, 2),
                    (Button::DPadLeft, 4),
                    (Button::DPadRight, 8),
                    (Button::South, 16),
                    (Button::East, 32),
                    (Button::Start, 64),
                    (Button::Select, game::kbm::MENU_MAP),
                    (Button::LeftTrigger, game::kbm::MENU_L1),
                    (Button::RightTrigger, game::kbm::MENU_R1),
                    (Button::LeftTrigger2, game::kbm::MENU_ZOOM_OUT),
                    (Button::RightTrigger2, game::kbm::MENU_ZOOM_IN),
                    (Button::West, game::kbm::MENU_SQUARE),
                ];
                for (b, bit) in bits {
                    if pad.is_pressed(b) {
                        now |= bit;
                    }
                }
                // Split, unpaused: Start comes from the seats' own pads (above), not this one.
                if split_live && !self.paused {
                    now &= !64;
                }
                if matches!(self.screen, Screen::Shell) && pad.is_pressed(Button::East) {
                    now |= game::kbm::MENU_EAST;
                }
                // The shell's Back is Triangle, as its help line shows
                // (re-bf2-shell §3.4), and the stats pages' (issue #50);
                // Circle too, as everywhere else.
                let stats = self
                    .walk
                    .as_ref()
                    .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.stats.is_some()));
                if pad.is_pressed(Button::North) {
                    if self.campaign_map.is_some()
                        && self.walk.as_ref().is_some_and(|(w, _)| {
                            w.campaign.as_ref().is_some_and(|c| c.popup().is_none())
                        })
                    {
                        now |= game::kbm::MENU_DETAILS;
                    }
                    // Held North is remembered everywhere; it backs out of
                    // the ground pause menu only on its own fresh press
                    // (`kbm::menu_edges`).
                    now |= game::kbm::MENU_NORTH;
                    // On the galaxy screens North opens the purchase menu (section 4.13);
                    // Circle stays their Back.
                    if gc_shop {
                        now |= game::kbm::MENU_SHOP;
                    } else if matches!(self.screen, Screen::Shell) || stats {
                        now |= 32;
                    }
                }
                // The left stick presses the same arms as the D-pad.
                let stick = input::stick_arms(
                    pad.value(gilrs::Axis::LeftStickX),
                    pad.value(gilrs::Axis::LeftStickY),
                    game::kbm::stick_latch(self.prev_menu_buttons),
                );
                now |= stick;
                // The stick's Left / Right are the pause menu's value steps.
                if stick & 4 != 0 {
                    now |= game::kbm::MENU_ADJUST_LEFT;
                }
                if stick & 8 != 0 {
                    now |= game::kbm::MENU_ADJUST_RIGHT;
                }
            }
        }
        if self.active_pad.id.is_none() {
            self.reset_control_device();
        }
        let shell = matches!(self.screen, Screen::Shell);
        if let Some(ext) = &self.display_ext {
            let btns = ext.menu_buttons();
            if btns.pause {
                now |= 64;
            }
            if btns.back {
                now |= 32;
            }
            if btns.east {
                now |= game::kbm::MENU_EAST;
            }
            if btns.confirm {
                now |= 16;
            }
        }
        let held = if keyboard_drives { self.keys_held } else { 0 };
        now |= game::kbm::menu_bits(held, shell);
        let tapped = std::mem::take(&mut self.keys_tapped);
        let tapped = game::kbm::menu_bits(if keyboard_drives { tapped } else { 0 }, shell);
        let keys_now = game::kbm::menu_bits(held, shell);
        self.key_menu_edges = game::kbm::menu_edges(keys_now, self.prev_key_menu, tapped, false);
        self.prev_key_menu = keys_now;
        let north_backs = self.paused;
        let prev = if source_changed {
            now
        } else {
            self.prev_menu_buttons
        };
        let mut edges = game::kbm::menu_edges(now, prev, tapped, north_backs);
        self.prev_menu_buttons = now;
        if self.split_start_seat.is_some() {
            edges |= 64;
        }
        edges
    }

    /// The keyboard's table follows the player who holds the keyboard (split: any seat the
    /// Players screen gave it), the first player's pad table follows the first player.
    fn sync_binding_context(&mut self) {
        let seat = self.keyboard_seat();
        let (keyboard, gamepad) = match self.walk.as_mut() {
            Some((walk, _)) => {
                let first = game::control_layout::current_of(walk, 0);
                let keyboard = match seat {
                    0 => first,
                    k => game::control_layout::current_of(walk, k),
                };
                (keyboard, first)
            }
            None => (None, None),
        };
        if keyboard != self.binding_context || gamepad != self.gamepad_context {
            self.binding_context = keyboard;
            self.gamepad_context = gamepad;
            self.refresh_context_bindings();
        }
    }

    fn refresh_context_bindings(&mut self) {
        // The keys are the keyboard player's own (split: their seat's profile), the first
        // player's pad table the host's.
        let keyboard =
            game::control_layout::context_bindings(self.binding_context, self.keyboard_settings());
        let settings = &self.profile.settings;
        self.kbm.swap_context(
            &keyboard,
            game::control_layout::look_scale(self.binding_context),
        );
        self.context_gamepad = self.gamepad_context.and_then(|context| {
            game::control_layout::gamepad(context, settings.gamepad_layouts.get(context))
        });
    }

    /// Sample the active gamepad into a sim PadState (walk mode); `look` is
    /// the right stick's look sensitivity. `learned`: the soldier's stick is
    /// scaled by the pad's learned range (on foot in a ground mode);
    /// otherwise the fixed [`input::STICK_FULL`] keeps vehicle, flyer and
    /// space input as it was.
    fn sample_pad(&mut self, look: f32, learned: bool) -> PadState {
        let Some(g) = &mut self.gilrs else {
            self.gameplay_stick.select(None);
            self.stick_range.reset();
            return PadState::default();
        };
        let was = self.active_pad.id;
        let map = &self.profile.settings.controller_bindings;
        if input::pump_tracking(g, &mut self.active_pad) {
            self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
            // A disconnect/reconnect can reuse the same gilrs ID between frames.
            self.gameplay_stick.select(None);
            self.stick_range.reset();
        } else if self.active_pad.id != was {
            self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
        }
        if self.loading_pad_blocked
            && loading::suppress_pad_until_release(
                &mut self.loading_pad_blocked,
                loading::pad_buttons_down(g),
            )
        {
            return PadState::default();
        }
        match input::active_gamepad(g, &self.active_pad) {
            Some((id, pad)) => {
                if self.gameplay_stick.controller != Some(id) {
                    self.stick_range.reset();
                }
                self.gameplay_stick.select(Some(id));
                let raw = [
                    pad.value(gilrs::Axis::LeftStickX),
                    pad.value(gilrs::Axis::LeftStickY),
                ];
                self.stick_range.feed(raw[0], raw[1]);
                let full = stick_full(&self.stick_range, learned);
                self.stick_sample = (raw, full);
                let (state, arms) = input::pad_from_gamepad_with_arms(
                    &pad,
                    self.context_gamepad
                        .as_ref()
                        .unwrap_or(&self.profile.settings.controller_bindings),
                    self.gameplay_stick.arms,
                    look,
                    full,
                );
                self.gameplay_stick.arms = arms;
                state
            }
            None => {
                self.gameplay_stick.select(None);
                self.stick_range.reset();
                self.stick_sample = ([0.0; 2], [0.0; 2]);
                PadState::default()
            }
        }
    }
}

/// Shell entry: window + shell screen; battles start from the menu.
pub(super) fn run_shell(
    assets_dir: PathBuf,
    missions_dir: PathBuf,
    resolved: ResolvedStartup,
    no_mods: bool,
) -> Result<()> {
    let hud_file = assets_dir.join("common_bf2/hud/1playerhud.ron");
    if !pak::is_file(&hud_file) {
        let msg = "OpenBF has not been set up yet (no baked game assets were found).\n\n\
                   Run openbf-launcher (or cargo xtask pack) with your copy of Battlefront II first.";
        show_startup_warning(msg);
        anyhow::bail!("{msg}");
    }
    let (event_loop, mut app) = shell_app(assets_dir, missions_dir)?;
    app.mod_boot = Some(boot::ModBoot::Pending { no_mods });
    app.data_dir = resolved.data_dir;
    app.display_ext_meta = resolved.display_ext_meta;
    app.early_display = resolved.early_display;
    run_app(event_loop, &mut app)?;
    end_after_close(&app)
}

/// Show a native OS warning dialog before exiting when the game is opened
/// directly without baked assets.
fn show_startup_warning(message: &str) {
    eprintln!("openbf: {message}");
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                utype: u32,
            ) -> i32;
        }
        let text: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
        let title: Vec<u16> = "OpenBF".encode_utf16().chain(std::iter::once(0)).collect();
        // MB_OK (0x0) | MB_ICONWARNING (0x30)
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x30);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("osascript")
            .args([
                "-e",
                &format!("display alert \"OpenBF\" message {:?} as warning", message),
            ])
            .status();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("zenity")
            .args(["--warning", "--title=OpenBF", &format!("--text={message}")])
            .status()
            .or_else(|_| {
                std::process::Command::new("kdialog")
                    .args(["--sorry", message, "--title", "OpenBF"])
                    .status()
            });
    }
}

/// A player entry point's end (the shell, a LAN session): after a finished
/// close the process ends at once (`close::end_process`), so the App's
/// remaining drops, which join threads with no bound, never run. Nothing
/// runs after these entry points return.
fn end_after_close(app: &App) -> Result<()> {
    if app.closing {
        close::end_process();
    }
    Ok(())
}

/// The shell's profile before one is picked: the defaults, opening in the
/// display mode of the profile the picker will offer first (a first launch,
/// with no profile yet, opens fullscreen like a new profile).
pub(super) fn shell_profile(store: &game::profile::Store) -> game::profile::Profile {
    let mut profile = game::profile::Profile::default();
    match store.last_window_mode() {
        Ok(Some((mode, last))) => {
            profile.settings.window_mode = mode;
            profile.settings.last_fullscreen = last;
        }
        Ok(None) => {}
        Err(e) => eprintln!("profiles: {e:#}"),
    }
    profile
}

/// The shell's event loop and App, not yet running (the shell's and a LAN
/// launch's start).
fn shell_app(
    assets_dir: PathBuf,
    missions_dir: PathBuf,
) -> Result<(winit::event_loop::EventLoop<()>, App)> {
    let event_loop = winit::event_loop::EventLoop::new()?;
    event_loop.set_control_flow(winit::event_loop::ControlFlow::Poll);
    let profile_store = std::env::var_os("OPENBF_PROFILE")
        .is_none()
        .then(|| game::profile::Store::new(game::profile::data_dir()));
    let profile = match &profile_store {
        Some(store) => shell_profile(store),
        None => game::profile::Profile::load_or_default(),
    };
    let (gilrs, pad_warning) = open_pads(&profile.settings.controller_bindings);
    let audio = audio::Audio::new();
    let setup = BattleSetup {
        seed: 42,
        difficulty: core::skill::Difficulty::default(),
        spawn: (0.0, 0.0),
        spawn_set: false,
        targets: false,
        ai: None,
        ai_cap: None,
        team_size_pct: None,
        xl: false,
        tickets: 250,
        tickets_set: false,
        ticket_pct: 100,
        time_limit: 0,
        space_score_limit: core::sim::DEFAULT_SCORE_LIMIT,
        cheats: core::sim::Cheats::default(),
        teams: None,
        classes_dir: assets_dir.join("classes"),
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
    };
    let autopilot = game::dev::on() && std::env::var("OPENBF_AUTOPILOT").is_ok_and(|v| v == "1");
    let quit_at = quit_at();
    let frame_profile = game::frame_profile::FrameProfile::from_env();
    let mut app = App::new(
        assets_dir,
        missions_dir,
        setup,
        gilrs,
        pad_warning,
        audio,
        profile,
    );
    app.profile_store = profile_store;
    app.frame_profile = frame_profile;
    app.autopilot = autopilot;
    app.quit_at = quit_at;
    Ok((event_loop, app))
}

#[path = "windowed/tests.rs"]
#[cfg(test)]
mod tests;
