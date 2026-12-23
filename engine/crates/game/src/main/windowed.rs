//! The windowed game (winit + gilrs): one `App` state machine for the
//! BF2-style shell, the BF1 loading screen and the battle's per-frame loop —
//! [`run_windowed`] for `--map`, [`run_shell`] for the shell — and the glue
//! only a window uses: event sounds, the pause menu's actions and cheat words,
//! the profile autosave and the title-bar line.

#[path = "windowed/battle_flow.rs"]
mod battle_flow;
#[path = "windowed/helpers.rs"]
mod helpers;
#[path = "windowed/loading_flow.rs"]
mod loading_flow;
use helpers::{
    hud_title, in_cell, note_sounds, play_ambience, play_event_sounds, rain_splashes,
    single_player_name, spawn_pointer_act, start_blackbox, start_matchlog, start_session_stats,
    start_take, tracked_velocity, window_attributes, window_size_env, SpawnClickTracker,
    SpawnPointerAct, SpawnTarget, WEATHER_SEED,
};
#[cfg(test)]
use helpers::{requeue_front, SENT_PICK_WAIT};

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
    hud_model, hud_model_for_view, make_walk, spawn_model, spawn_screen_up, stats_pages,
    walk_draws, world_objective_draws, WorldMarkerAssets,
};
use super::{battle, round_setup, BattleSetup, ViewerArgs};
use anyhow::Result;
use core::sim::PadState;
use game::viewer::{camera_from, upload_unit_cube, SceneGpu, CLEAR, GOLDEN_CAM};
use game::walk::WalkSim;
use render::{Camera, DrawCmd, MeshHandle, Renderer};
use std::path::PathBuf;
use std::sync::Arc;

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
/// LAN Galactic Conquest on the galaxy pages (issue #168).
#[path = "windowed/lan_gc.rs"]
mod lan_gc;
#[path = "windowed/load_notice.rs"]
mod load_notice;
/// The multiplayer pages and the lobby (issue #168).
#[path = "windowed/lobby.rs"]
mod lobby;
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
    /// How long the last frame took, when it was the shell's and the window
    /// has kept the focus since (`front/stall.rs`).
    last_shell_ms: Option<f64>,
    /// Issue #128: the focused player is behind the spawn screens as a
    /// mouse player (mouse look had the pointer as he went behind them, or
    /// the pointer accepted); the spawn takes the pointer back.
    spawn_regrab: bool,
    /// Issue #229: mouse look had the pointer when the pause menu took it;
    /// leaving the pause hands it back without a click.
    pause_regrab: bool,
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
            last_shell_ms: None,
            spawn_regrab: false,
            pause_regrab: false,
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

    /// LAUNCH: the playlist in order, the first row now (§1.4, §7).
    fn start_playlist(&mut self, rows: Vec<ui::shell::Launch>, session: ui::shell::SessionOptions) {
        self.active_campaign = None;
        self.session = session;
        self.playlist = rows.into();
        self.next_round();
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
        self.close_overlays();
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
        ..BattleSetup::base(
            42,
            core::skill::Difficulty::default(),
            assets_dir.join("classes"),
        )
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

#[path = "windowed/load_profile.rs"]
#[cfg(test)]
mod load_profile;
#[path = "windowed/tests.rs"]
#[cfg(test)]
mod tests;
