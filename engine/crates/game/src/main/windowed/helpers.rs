//! Windowed battle audio, telemetry, weather, HUD title, and spawn-pointer helpers.

use super::BattleSetup;
use core::fmath::FloatExt;
use game::walk::WalkSim;

/// Start take `take` of Music `music` from the disc, silent-safe: a take
/// the indexes do not hold, or an LVL that is not there, plays nothing.
pub(super) fn start_take(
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
pub(super) fn play_event_sounds(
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
pub(super) fn play_ambience(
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
pub(super) fn single_player_name(lockstep: bool, profile_name: &str) -> Option<String> {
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
pub(super) fn start_blackbox(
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
pub(super) fn start_matchlog(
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
pub(super) fn start_session_stats(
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
pub(super) fn note_sounds(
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
pub(super) fn window_size_env() -> Option<(u32, u32)> {
    let s = std::env::var("OPENBF_WINDOW_SIZE").ok()?;
    let (w, h) = s.split_once('x')?;
    Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
}

/// The window opens maximized (playtest A5), restoring to 1280x720
/// logical, in the saved fullscreen mode if any (issue #172); a forced size
/// opens at exactly that size, windowed and not maximized.
pub(super) fn window_attributes(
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
pub(super) const WEATHER_SEED: u32 = 0x7ea7_4e12;

/// Restart Mission's playlist: `row` plays next, then the rest in order.
pub(super) fn requeue_front(
    playlist: &mut std::collections::VecDeque<ui::shell::Launch>,
    row: ui::shell::Launch,
) {
    playlist.push_front(row);
}

/// The velocity of what the player's camera tracks — the soldier, or the
/// vehicle ridden: what tilts a rain streak (re-weather.md §3.1).
pub(super) fn tracked_velocity(walk: &WalkSim) -> glam::Vec3 {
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
pub(super) fn rain_splashes(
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
pub(super) fn hud_title(walk: &WalkSim) -> String {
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

/// What a pointer is over on a spawn screen (or what the screen has picked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpawnTarget {
    Side(usize),
    Post(core::unit::SpawnPost),
    /// Issue #128: a line-up soldier, by raw class index.
    Class(u8),
}

impl SpawnTarget {
    pub(super) fn pick(self) -> core::sim::ScreenPick {
        match self {
            SpawnTarget::Side(row) => core::sim::ScreenPick::Side(row.min(2) as u8),
            SpawnTarget::Post(post) => core::sim::ScreenPick::post(post),
            SpawnTarget::Class(class) => core::sim::ScreenPick::Class(class),
        }
    }

    /// The target a waiting pick stands for.
    pub(super) fn of_pick(pick: core::sim::ScreenPick) -> Self {
        match pick {
            core::sim::ScreenPick::Side(row) => SpawnTarget::Side(usize::from(row)),
            core::sim::ScreenPick::Class(class) => SpawnTarget::Class(class),
            post => SpawnTarget::Post(post.spawn_post().expect("a post pick")),
        }
    }
}

/// Issue #128: what one pointer frame does on a spawn screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpawnPointerAct {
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
pub(super) const SPAWN_SCREEN_SETTLE: f32 = 0.45;

/// Window point `pos` in `cell`'s own pixels, `None` outside the cell.
pub(super) fn in_cell(pos: [f32; 2], cell: game::split_layout::Cell) -> Option<[f32; 2]> {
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
pub(super) fn spawn_pointer_act(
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
pub(super) struct SpawnClickTracker {
    /// Seconds since [`Self::prev_stage`] opened.
    open: f32,
    pub(super) prev_stage: Option<core::sim::SpawnStage>,
    /// The last click's pick, where it was, and the seconds since.
    last: Option<(SpawnTarget, [f32; 2], f32)>,
    /// The last pick sent in a pad and the seconds since, until the sim
    /// shows it ([`Self::sent`]).
    sent: Option<(SpawnTarget, f32)>,
}

/// `[ours]` How long a sent pick the sim does not show yet stays the
/// selection a click accepts: longer than a LAN round trip, short enough
/// that a pick the sim refused is soon forgotten. measure: VPN playtests.
pub(super) const SENT_PICK_WAIT: f32 = 1.0;

impl SpawnClickTracker {
    pub(super) fn step(&mut self, dt: f32) {
        self.open += dt;
        if let Some((_, _, t)) = &mut self.last {
            *t += dt;
        }
        if let Some((_, t)) = &mut self.sent {
            *t += dt;
        }
    }

    /// A pick went out in the next pad.
    pub(super) fn send(&mut self, target: SpawnTarget) {
        self.sent = Some((target, 0.0));
    }

    /// The last pick sent while the sim, which shows `shown`, has not taken
    /// it yet. On a LAN the pad's pick is gone from the window
    /// (`Kbm::consumed`) a round trip before the host's ticks show it, and
    /// a click on the row just picked must still accept it. Forgotten once
    /// the sim shows it, after [`SENT_PICK_WAIT`], and on a new screen.
    pub(super) fn sent(&mut self, shown: Option<SpawnTarget>) -> Option<SpawnTarget> {
        let (target, t) = self.sent?;
        if Some(target) == shown || t > SENT_PICK_WAIT {
            self.sent = None;
            return None;
        }
        Some(target)
    }

    pub(super) fn settled(&self) -> bool {
        self.open >= SPAWN_SCREEN_SETTLE
    }

    /// A click at `pos` that is a double click's second: the first click's
    /// pick, even where the line-up has slid another soldier under it.
    pub(super) fn double(&self, pos: [f32; 2]) -> Option<SpawnTarget> {
        const DOUBLE_CLICK_TIME: f32 = 0.45;
        const DOUBLE_CLICK_DIST: f32 = 25.0;
        let (target, at, t) = self.last?;
        let (dx, dy) = (pos[0] - at[0], pos[1] - at[1]);
        (t <= DOUBLE_CLICK_TIME && dx * dx + dy * dy <= DOUBLE_CLICK_DIST * DOUBLE_CLICK_DIST)
            .then_some(target)
    }

    pub(super) fn clicked(&mut self, target: Option<SpawnTarget>, pos: [f32; 2]) {
        self.last = target.map(|t| (t, pos, 0.0));
    }

    pub(super) fn clear(&mut self) {
        self.open = 0.0;
        self.last = None;
        self.sent = None;
    }
}
