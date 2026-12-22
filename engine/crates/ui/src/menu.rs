//! Pause menu state and actions. Ground and space battles use the
//! BF2-style Game Menu, with the same settings pages in the shell and in
//! battle. The native presentation is in [`crate::pause_draw`]. Egui draws
//! the fallback when the baked menu art is unavailable.
//!
//! Navigation: D-pad up/down moves the cursor, Cross activates/toggles,
//! left/right adjusts sliders, Circle or Start resumes; on a keyboard the
//! arrows, Enter and Esc do the same. The pointer clicks rows, and a
//! value row's ◀ and ▶ step it as Left and Right do ([`step`]).

use egui::{Align2, Color32, RichText, Vec2};

#[derive(Debug, Clone, Default)]
pub struct ClassPickerModel {
    pub tabs: Vec<String>,
    pub tab: usize,
    pub choices: Vec<(usize, String)>,
}

/// A page of the ground Game Menu (`ifs_pausemenu` and the stack it opens,
/// analysis/re-bf2-menus.md "ifs_pausemenu").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PausePage {
    #[default]
    Main,
    Options,
    Settings(SettingsPage),
    /// `[ours]` The session cheat registry (PLAN §Cheats).
    Cheats,
}

mod fov;
mod settings;
pub use fov::{
    clamp_fov, clamp_fov_scale, FovKind, FovScales, FOV_SCALE_RANGE, MAX_FOV_DEG, VEHICLE_FOV_RANGE,
};
pub use settings::{
    draw_fps_counter, draw_fps_counter_note, rumble_level, ControlContext, FpsCounter,
    SettingsPage, WindowMode, RUMBLE_LEVELS,
};

/// A Yes/No popup over the menu; it opens on No (both games' pause menus).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Popup {
    Respawn,
    Quit,
    Restart,
}

/// The Game Menu's words: the disc's text where the game has a table, else
/// these English defaults (the BF2 disc's own English).
#[derive(Debug, Clone)]
pub struct PauseTexts {
    pub title: String,
    pub resume: String,
    pub options: String,
    pub cheats: String,
    pub restart: String,
    pub quit: String,
    pub respawn_prompt: String,
    pub quit_prompt: String,
    pub restart_prompt: String,
}

/// Disc text key and English fallback for quitting a Galactic Conquest battle
/// (`GALACTIC_CONQUEST.md` §2.5, §4.6).
pub const WARN_QUIT_META_KEY: &str = "ifs.pause.warn_quit_meta";
pub const WARN_QUIT_META_FALLBACK: &str =
    "Quitting this battle counts as a defeat in Galactic Conquest. Quit anyway?";

impl PauseTexts {
    /// Override the Quit confirmation prompt with the Galactic Conquest metagame
    /// warning (`ifs.pause.warn_quit_meta`, or [`WARN_QUIT_META_FALLBACK`]).
    pub fn with_metagame_quit(mut self, quit_meta_prompt: Option<String>) -> Self {
        self.quit_prompt = quit_meta_prompt.unwrap_or_else(|| WARN_QUIT_META_FALLBACK.to_owned());
        self
    }
}

impl Default for PauseTexts {
    fn default() -> Self {
        Self {
            title: "Game Menu".into(),
            resume: "Resume Game".into(),
            options: "Options".into(),
            cheats: "Cheats".into(),
            restart: "Restart Mission".into(),
            quit: "Quit".into(),
            respawn_prompt: "Do you really wish to kill your current player?".into(),
            quit_prompt:
                "Leaving the game now will end this session. Are you sure you want to leave?".into(),
            restart_prompt: "Do you really want to restart this battle?".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BindingRows {
    pub title: &'static str,
    pub labels: Vec<(String, String)>,
    pub capture: bool,
    pub message: Option<String>,
}

/// The Graphics Quality tiers' names, lowest first (`game::graphics_tier`).
pub const GRAPHICS_TIERS: [&str; 4] = ["Low", "Medium", "High", "Ultra"];

/// The Graphics Quality row's state: the chosen tier (an index into
/// [`GRAPHICS_TIERS`]) and whether Hard Shadows, Scene Softness or Distant
/// Terrain differ from it (the row then reads Custom, D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsQuality {
    pub tier: u8,
    pub custom: bool,
}

impl Default for GraphicsQuality {
    /// Medium, the default tier.
    fn default() -> Self {
        Self {
            tier: 1,
            custom: false,
        }
    }
}

impl GraphicsQuality {
    /// The tier `dir` steps on, wrapping.
    pub fn cycled(self, dir: i8) -> u8 {
        let n = GRAPHICS_TIERS.len() as i8;
        (self.tier as i8 + dir).rem_euclid(n) as u8
    }

    fn name(self) -> &'static str {
        GRAPHICS_TIERS[(self.tier as usize).min(GRAPHICS_TIERS.len() - 1)]
    }
}

#[derive(Debug, Clone, Default)]
pub struct MenuModel {
    pub class_picker_available: bool,
    pub bindings: Option<BindingRows>,
    pub class_choices: Option<ClassPickerModel>,
    /// Cheat registry rows: (id, label, enabled).
    pub cheats: Vec<(&'static str, &'static str, bool)>,
    pub assist_intensity: f32,
    /// Instant Action's 1-based Easy / Normal / Hard / Elite selector.
    pub difficulty: i32,
    pub effects_volume: f32,
    pub dialogue_volume: f32,
    pub fps_counter: FpsCounter,
    /// Issue #168: the LAN net meter overlay (F7).
    pub network_meter: bool,
    /// Issue #168: the name other players see (Game Options' Player name).
    pub player_name: String,
    /// The main menu's Options, with a saved profile: the name row renames it.
    pub player_name_editable: bool,

    /// Team size percentage (the historical action name is SetAiCap).
    pub team_size_pct: u32,
    pub reinforcements_pct: u32,
    /// The Team size / Reinforcements help (all-map averages), in that order.
    pub population_note: [String; 2],
    /// A battle without map team sizes (not a conquest from a mission): the
    /// Team size row would do nothing there, so it is shown greyed with the
    /// reason ([`row_locked`]).
    pub team_size_off: bool,
    /// The Field of View multipliers and the unzoomed chase camera angle in degrees.
    pub fov: FovScales,
    pub base_fov_deg: f32,
    /// The music volume, 0..1 (1 = the disc record's own gain, 0 = off).
    pub music_volume: f32,
    pub rumble_strength: f32,
    pub rumble_on_fire: bool,
    pub career_awards_disabled: bool,
    pub mouse_sensitivity: f32,
    /// The right stick's look sensitivity ([`PAD_LOOK_SENSITIVITY_RANGE`]).
    pub pad_look_sensitivity: f32,
    pub rc_flight_controls: bool,
    pub invert_y: bool,
    /// Graphics Quality (issue #198): the tier and whether its overrides
    /// were changed ([`GraphicsQuality`]).
    pub graphics_quality: GraphicsQuality,
    /// The chosen tier's features this GPU cannot draw, by name; they draw
    /// their lower setting. Empty on most GPUs (OpenGL leaves several out).
    pub graphics_left_out: Vec<&'static str>,
    pub terrain_lod: bool,
    pub hard_shadows: bool,
    pub scene_softness: bool,
    /// Automatic quality (LAN §8b.2): the render scale follows the frame
    /// times, from the tier's world cap down.
    pub auto_quality: bool,
    /// Issue #172: the Display mode row's value, and whether this display
    /// can take Exclusive (not on Wayland; the row steps past it).
    pub window_mode: WindowMode,
    pub exclusive_fullscreen: bool,
    /// The Button prompts row's value and the footer's names.
    pub input_icons_label: &'static str,
    pub icons: crate::input_icons::Icons,
    pub first_person: bool,
    pub cursor: usize,
    /// The Game Menu page shown. The shell's settings use a flat list.
    pub page: Option<PausePage>,
    /// The Yes/No popup open over the menu (Respawn: re-spawn-flow §7).
    pub popup: Option<Popup>,
    /// Restart Mission is offered (a battle launched from the shell).
    pub restart_available: bool,
    pub texts: PauseTexts,
    /// None outside a live battle; caller may supply a localized label.
    pub respawn_label: Option<String>,
    /// Round result line, if the round is over.
    pub outcome_line: Option<String>,
    /// `[ours]` Splitscreen: who opened the Game Menu ("Paused by Leia"), a line over the title.
    pub paused_by: Option<String>,
    /// The shell's settings page (card BSHLA: Options → Game / Audio
    /// Options): titled by `title`, its first row "Back", no Quit row.
    pub in_shell: Option<String>,
    /// Issue #194: a split match (or the Splitscreen mode list): Options
    /// gains the Splitscreen page, with these values.
    pub split: Option<SplitMenu>,
    /// Issue #194 B22: each seat's profile name, by seat (0 is P1), for the Splitscreen page's
    /// screen rows; `None` labels the row by its seat number ("P3").
    pub split_names: [Option<String>; 4],
    /// Issue #194 (B10): the Game Menu's opener is not P1, so its rows
    /// show the opener's own settings and the host's rows say they are
    /// shared ([`row_scope`], [`SHARED_HELP`]).
    pub shared_rows: bool,
    /// A LAN round: cheats are per player (one slot each), so the Cheats
    /// page is the opener's own, not a host row ([`row_help`],
    /// [`OWN_CHEATS_HELP`]).
    pub own_cheats: bool,
}

impl MenuModel {
    /// Apply Galactic Conquest metagame pause rules (`GALACTIC_CONQUEST.md` §2.5, §4.6):
    /// hide [`Row::Restart`] and replace the Quit confirmation prompt with the metagame
    /// defeat warning (`ifs.pause.warn_quit_meta`, falling back to [`WARN_QUIT_META_FALLBACK`]).
    pub fn with_metagame_rules(mut self, quit_meta_prompt: Option<String>) -> Self {
        self.restart_available = false;
        self.texts = self.texts.with_metagame_quit(quit_meta_prompt);
        self
    }
}

/// The Splitscreen options page's values (issue #194, `SPLITSCREEN.md`
/// 18.1 item 4): the host profile's settings and who sits in the match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SplitMenu {
    /// Two players one over the other (else side by side).
    pub top_and_bottom: bool,
    /// Which Players-screen seats (P1..P4) are in the match.
    pub seated: [bool; 4],
    /// Each seat's 2x2 grid position, 0 top-left to 3 bottom-right (a
    /// permutation).
    pub cells: [u8; 4],
    pub name_tags: bool,
    /// The split HUD's size: 0 Full, 1 Smaller, 2 Smallest.
    pub hud_size: u8,
}

/// The HUD size row's choices, by [`SplitMenu::hud_size`].
pub const HUD_SIZES: [&str; 3] = ["Full", "Smaller", "Smallest"];

impl SplitMenu {
    /// How many seats are in the match.
    pub fn seated_count(&self) -> usize {
        self.seated.iter().filter(|s| **s).count()
    }

    /// Where seat `seat`'s screen is, as its row shows it: with two seated
    /// the side it has of the two (by the seats' grid values), else its grid
    /// place.
    pub fn screen_label(&self, seat: usize) -> &'static str {
        let Some(&mine) = self.cells.get(seat) else {
            return "";
        };
        if self.seated_count() == 2 {
            let first = (0..4)
                .filter(|&j| j != seat && self.seated[j])
                .all(|j| (mine, seat) < (self.cells[j], j));
            return match (self.top_and_bottom, first) {
                (false, true) => "Left",
                (false, false) => "Right",
                (true, true) => "Top",
                (true, false) => "Bottom",
            };
        }
        ["Top Left", "Top Right", "Bottom Left", "Bottom Right"][usize::from(mine % 4)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuAction {
    OpenClassPicker,
    CloseClassPicker,
    SelectClass(usize),
    SetClassTab(usize),
    Resume,
    RequestRespawn,
    /// No on a popup.
    CancelPopup,
    Respawn,
    OpenPage(PausePage),
    /// A sub-page's Back row: to the Game Menu, on the row that opened it.
    ClosePage,
    /// The Game Menu's Quit and Restart rows: they ask first.
    RequestQuit,
    RequestRestart,
    /// Restart confirmed: the same battle again from its loading screen.
    Restart,
    ToggleCheat(usize),
    SetAssist(f32),
    SetDifficulty(i32),
    SetEffectsVolume(f32),
    SetDialogueVolume(f32),
    SetFpsCounter(FpsCounter),
    /// Issue #168: the net meter overlay on or off.
    SetNetworkMeter(bool),
    /// The main menu's Rename Profile row opens the name keyboard.
    EditPlayerName,
    EditBindings(SettingsPage, ControlContext),
    /// Issue #194, the Splitscreen options: two players top and bottom (else
    /// side by side).
    SetSplitTwoPlayer(bool),
    /// A screen row's step on seat `seat` (0 is P1; the row is labelled by the seat's player,
    /// [`MenuModel::split_names`]); the caller moves it
    /// (`game::split_layout::move_seat`).
    MoveSplitScreen {
        seat: u8,
        right: bool,
    },
    SetSplitNameTags(bool),
    /// The HUD size row, an index into [`HUD_SIZES`].
    SetSplitHudSize(u8),
    /// Map-relative team size percentage, 10..=[`crate::population::MAX_TEAM_PCT`].
    SetAiCap(u32),
    SetReinforcements(u32),
    SetFov(FovKind, f32),
    ResetGraphics,
    Denied,
    SetMusic(f32),
    SetRumble(f32),
    ToggleRumbleOnFire,
    SetCareerAwards(bool),
    SetMouseSensitivity(f32),
    SetPadLookSensitivity(f32),
    ToggleFlightControls,
    ToggleInvertY,
    /// Graphics Quality: choose the tier at this index of [`GRAPHICS_TIERS`].
    SetGraphicsTier(u8),
    ToggleTerrainLod,
    ToggleHardShadows,
    ToggleSceneSoftness,
    /// Automatic quality on or off (LAN §8b.2).
    SetAutoQuality(bool),
    /// Issue #172: the Display mode row's choice.
    SetWindowMode(WindowMode),
    /// The Button prompts row, a step on (+1) or back (-1) through its choices.
    CycleInputIcons(i32),
    ToggleViewpoint,
    Quit,
}

/// OURS: mouse sensitivity, shown as a percentage in 5 % steps. 1.0 (100 %) is
/// the default; on foot it turns as 2.8 did before 2026-11-14 (the game's
/// on-foot look factor), so this range is the old 0.1 to 5.0 over 2.8,
/// rounded out to 5 % to 200 %.
/// measure: whether playtesters reach either end of the range in play.
pub const MOUSE_SENSITIVITY_RANGE: (f32, f32) = (0.05, 2.0);

/// One step of the mouse sensitivity row.
pub const MOUSE_SENSITIVITY_STEP: f32 = 0.05;

/// OURS: the controller look sensitivity, a factor on the right stick before
/// the sim reads it. 1.0 is the stick as it was (`core::sim::LOOK_SCALE`); from
/// 1.25 up a full push already turns at the class's top rate, so higher values
/// only reach it earlier in the stick's travel. measure: the maintainer's pad
/// feel check at both ends, BF2 rifleman on foot and a hover tank's turret.
pub const PAD_LOOK_SENSITIVITY_RANGE: (f32, f32) = (0.5, 1.5);

/// Issue #172: this OS's one fullscreen key (`mac`: macOS). Every
/// player-facing line that names the key reads it here.
pub fn fullscreen_key_name(mac: bool) -> &'static str {
    if mac {
        "Control+Command+F"
    } else {
        "F11"
    }
}

/// The Display mode row's help: what each mode does and this OS's one
/// fullscreen key ([`fullscreen_key_name`]).
pub fn window_mode_hint(exclusive_available: bool, mac: bool) -> String {
    let modes = if exclusive_available {
        "Fullscreen covers the screen at the desktop's resolution. Exclusive switches the \
         monitor to its own video mode."
    } else {
        "Fullscreen covers the screen at the desktop's resolution. Exclusive is not available \
         on this display."
    };
    let key = fullscreen_key_name(mac);
    format!("{modes} {key} switches between fullscreen and a maximized window at any time.")
}

#[cfg(test)]
mod class_picker_tests;

/// Draw editable bindings and capture/conflict feedback. Navigation is owned by the caller.
pub fn draw_controls(
    ctx: &egui::Context,
    labels: &[(String, String)],
    cursor: usize,
    capture: bool,
    message: Option<&str>,
) -> Option<usize> {
    let mut selected = None;
    egui::Area::new(egui::Id::new("controls_menu"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(220))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.label(crate::typography::egui_text(
                        ctx,
                        &crate::typography::TITLE,
                        crate::typography::tint::TITLE,
                        "Controls",
                    ));
                    ui.label(if capture {
                        "Press and release a control · Hold to cancel"
                    } else {
                        "Select a row to change it · Back returns"
                    });
                    if let Some(message) = message {
                        ui.label(message);
                    }
                    let room = ctx.content_rect().height() - PANEL_MARGINS - ui.min_rect().height();
                    let gap = ui.spacing().item_spacing.y;
                    let list = RowList::for_frame(ctx, (None, 0), cursor, labels.len(), room, gap);
                    let shown = list.area(None, gap).show(ui, |ui| {
                        for (i, (name, value)) in labels.iter().enumerate() {
                            if row_label(
                                ui,
                                // The list cursor box is solid (menuref §9.1.9).
                                (i == cursor).then_some(1.0),
                                name.clone(),
                                Some(value.clone()),
                            )
                            .clicked_by(egui::PointerButton::Primary)
                            {
                                selected = Some(i);
                            }
                        }
                    });
                    list.remember(ctx, &shown, gap);
                });
        });
    selected
}

/// Controller edges for one frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuInput {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub confirm: bool,
    pub back: bool,
}

/// Rows in cursor order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    ClassPicker,
    Binding(usize),
    ClassBack,
    ClassChoice(usize),
    Resume,
    Respawn,
    No,
    Yes,
    Cheat(usize),
    Settings(SettingsPage),
    EditBindings(ControlContext),
    Difficulty,
    EffectsVolume,
    DialogueVolume,
    GraphicsQuality,
    /// Automatic quality (LAN §8b.2).
    AutoQuality,
    /// Issue #172: Windowed / Fullscreen / Exclusive.
    WindowMode,
    ResetGraphics,
    FpsCounter,
    NetworkMeter,
    /// The profile's name, which LAN players see. Rename Profile in the main
    /// menu ([`MenuModel::player_name_editable`]), read-only elsewhere.
    PlayerName,
    Assist,
    AiCap,
    Reinforcements,
    Viewpoint,
    Fov(FovKind),
    Music,
    Rumble,
    RumbleOnFire,
    CareerAwards,
    MouseSensitivity,
    PadLookSensitivity,
    FlightControls,
    InvertY,
    TerrainLod,
    HardShadows,
    SceneSoftness,
    InputIcons,
    Quit,
    /// The Game Menu's Options and Cheats rows.
    Options,
    Cheats,
    Restart,
    /// A sub-page's first row: back to the Game Menu.
    PageBack,
    /// Issue #194, the Splitscreen options: Two players, one screen row per
    /// seated seat (0 is P1, labelled by its player's name or "P#"), Name tags,
    /// HUD size.
    SplitTwoPlayers,
    SplitScreen(u8),
    SplitNameTags,
    SplitHudSize,
}

/// The Splitscreen page's rows after Back: one screen row per seated seat.
fn split_rows(m: &MenuModel) -> Vec<Row> {
    let Some(split) = m.split else {
        return Vec::new();
    };
    std::iter::once(Row::SplitTwoPlayers)
        .chain(
            (0..4u8)
                .filter(|&s| split.seated[usize::from(s)])
                .map(Row::SplitScreen),
        )
        .chain([Row::SplitNameTags, Row::SplitHudSize])
        .collect()
}

/// The settings rows, in order: the shell's settings page and the Game
/// Menu's Options page alike.
pub fn settings_rows() -> [Row; 16] {
    [
        Row::Assist,
        Row::AiCap,
        Row::Reinforcements,
        Row::Fov(FovKind::OnFoot),
        Row::Fov(FovKind::Vehicle),
        Row::Fov(FovKind::Starfighter),
        Row::Music,
        Row::MouseSensitivity,
        Row::PadLookSensitivity,
        Row::FlightControls,
        Row::Rumble,
        Row::InvertY,
        Row::GraphicsQuality,
        Row::InputIcons,
        Row::Viewpoint,
        Row::CareerAwards,
    ]
}

pub fn rows(m: &MenuModel) -> Vec<Row> {
    if let Some(bindings) = &m.bindings {
        return (0..bindings.labels.len()).map(Row::Binding).collect();
    }
    if let Some(choices) = &m.class_choices {
        return std::iter::once(Row::ClassBack)
            .chain(choices.choices.iter().map(|(id, _)| Row::ClassChoice(*id)))
            .collect();
    }
    if m.popup.is_some() {
        return vec![Row::No, Row::Yes];
    }
    let cheats = (0..m.cheats.len()).map(Row::Cheat);
    match m.page {
        // Both games' row order (resume, opts, suicide, restart, quit);
        // `[ours]` Cheats and Change class follow Options.
        Some(PausePage::Main) => {
            let mut v = vec![Row::Resume, Row::Options];
            if m.class_picker_available {
                v.push(Row::ClassPicker);
            }
            if m.respawn_label.is_some() {
                v.push(Row::Respawn);
            }
            if m.restart_available {
                v.push(Row::Restart);
            }
            v.push(Row::Quit);
            v
        }
        // Issue #194: a split match has its Splitscreen page last.
        Some(PausePage::Options) => std::iter::once(Row::PageBack)
            .chain(SettingsPage::CATEGORIES.map(Row::Settings))
            .chain(
                m.split
                    .is_some()
                    .then_some(Row::Settings(SettingsPage::Splitscreen)),
            )
            .collect(),
        Some(PausePage::Settings(SettingsPage::Splitscreen)) => std::iter::once(Row::PageBack)
            .chain(split_rows(m))
            .collect(),
        Some(PausePage::Settings(page)) => std::iter::once(Row::PageBack)
            .chain(page.rows().iter().copied())
            .collect(),
        Some(PausePage::Cheats) => std::iter::once(Row::PageBack).chain(cheats).collect(),
        None => {
            let mut v = vec![Row::Resume];
            if m.class_picker_available && m.in_shell.is_none() {
                v.push(Row::ClassPicker);
            }
            v.extend(cheats);
            v.extend(settings_rows());
            if m.in_shell.is_none() {
                if m.respawn_label.is_some() {
                    v.push(Row::Respawn);
                }
                v.push(Row::Quit);
            }
            v
        }
    }
}

/// What Cross (or a click) does directly on a row.
pub fn press(m: &MenuModel, row: Row) -> Option<MenuAction> {
    Some(match row {
        Row::ClassPicker => MenuAction::OpenClassPicker,
        Row::ClassBack => MenuAction::CloseClassPicker,
        Row::ClassChoice(i) => MenuAction::SelectClass(i),
        Row::Respawn => MenuAction::RequestRespawn,
        Row::No => MenuAction::CancelPopup,
        Row::Yes => match m.popup {
            Some(Popup::Quit) => MenuAction::Quit,
            Some(Popup::Restart) => MenuAction::Restart,
            _ => MenuAction::Respawn,
        },
        Row::Resume => MenuAction::Resume,
        Row::Cheat(i) => MenuAction::ToggleCheat(i),
        Row::Options => MenuAction::OpenPage(PausePage::Options),
        Row::Cheats if row_locked(m, row).is_none() => MenuAction::OpenPage(PausePage::Cheats),
        Row::Settings(page) => MenuAction::OpenPage(PausePage::Settings(page)),
        Row::EditBindings(context) => match m.page {
            Some(PausePage::Settings(page)) => MenuAction::EditBindings(page, context),
            _ => return None,
        },
        Row::PageBack => MenuAction::ClosePage,
        Row::Restart => MenuAction::RequestRestart,
        Row::FlightControls => MenuAction::ToggleFlightControls,
        Row::FpsCounter => MenuAction::SetFpsCounter(m.fps_counter.toggled()),
        Row::NetworkMeter => MenuAction::SetNetworkMeter(!m.network_meter),
        Row::AutoQuality => MenuAction::SetAutoQuality(!m.auto_quality),
        Row::HardShadows => MenuAction::ToggleHardShadows,
        Row::PlayerName if row_locked(m, row).is_none() => MenuAction::EditPlayerName,
        Row::ResetGraphics => MenuAction::ResetGraphics,
        Row::CareerAwards => MenuAction::SetCareerAwards(m.career_awards_disabled),
        Row::Rumble => {
            let next = (rumble_level(m.rumble_strength) + 1) % RUMBLE_LEVELS.len();
            MenuAction::SetRumble(RUMBLE_LEVELS[next].0)
        }
        Row::RumbleOnFire => MenuAction::ToggleRumbleOnFire,
        // The flat list (space battles) quits at once, as it always has.
        Row::Quit if m.page.is_some() => MenuAction::RequestQuit,
        Row::Quit => MenuAction::Quit,
        _ => return None,
    })
}

/// The Team size / Reinforcements rows as drawn: label and value, nothing
/// after the percentage.
pub fn population_row(m: &MenuModel, row: Row) -> Option<(&'static str, String)> {
    match row {
        Row::AiCap => Some(("Team Size", format!("{}%", m.team_size_pct))),
        Row::Reinforcements => Some(("Reinforcements", format!("{}%", m.reinforcements_pct))),
        _ => None,
    }
}

/// The help under the rows for the hovered or focused row: Team size and
/// Reinforcements say what an average match looks like at their values. In a
/// battle a Reinforcements change applies from the next round. Button prompts
/// says what it is for.
/// In a split match whose Game Menu someone other than P1 opened
/// ([`MenuModel::shared_rows`]), a host row's help ends with
/// [`SHARED_HELP`].
/// A LAN round's Cheats page ([`MenuModel::own_cheats`]) is the opener's own:
/// [`OWN_CHEATS_HELP`] instead.
pub fn row_help(m: &MenuModel, row: Row) -> Option<String> {
    let own = own_row_help(m, row);
    if !m.shared_rows || row_scope(row) != Some(RowScope::Host) {
        return own;
    }
    let shared = match row {
        Row::Cheats | Row::Cheat(_) if m.own_cheats => OWN_CHEATS_HELP,
        Row::ResetGraphics => RESET_SHARED_HELP,
        _ => SHARED_HELP,
    };
    Some(match own {
        Some(help) => format!("{help}\n{shared}"),
        None => shared.to_owned(),
    })
}

/// The Graphics Quality row's help: what the tier draws, and Custom's base.
fn graphics_quality_help(q: GraphicsQuality, left_out: &[&str]) -> String {
    let what = match q.tier {
        0 => {
            "Low: lighter on the GPU, for shared screens and small PCs. No sun shadows, \
             shorter draw distance, sparser foliage, a softer 3D view."
        }
        1 => "Medium: the standard look.",
        _ => {
            "High and Ultra are being built up: so far they keep distant textures \
             sharper, smooth edges with 4x MSAA, soften smoke where it meets \
             walls and the ground, light floors and walls smoothly around \
             blaster bolts, explosions and lamps, and cast sun shadows much \
             farther out with softer edges. Water shows sharper reflections, \
             a soft shoreline and deeper water fading into its colour. \
             Light brighter than white glows with a soft halo, and soldiers \
             and vehicles darken softly in corners and close to walls. More \
             modern lighting and effects are coming."
        }
    };
    let help = match q.custom {
        true => format!(
            "Custom: {} with your own Hard Shadows, Scene Softness or Distant Terrain. \
             Choose a tier to reset them.\n{what}",
            q.name()
        ),
        false => what.to_owned(),
    };
    match left_out {
        [] => help,
        [one] => format!("{help}\nThis GPU cannot draw {one}: it is off."),
        _ => format!(
            "{help}\nThis GPU cannot draw {}: they are off.",
            left_out.join(", ")
        ),
    }
}

fn own_row_help(m: &MenuModel, row: Row) -> Option<String> {
    if let Some(why) = row_locked(m, row) {
        return Some(why.to_owned());
    }
    match row {
        // Over, the round keeps its teams; the value is the next round's.
        Row::AiCap if m.in_shell.is_none() && m.outcome_line.is_some() => Some(format!(
            "{}\nChanges apply from the next round.",
            m.population_note[0]
        )),
        Row::AiCap => Some(m.population_note[0].clone()),
        Row::Reinforcements if m.in_shell.is_none() => Some(format!(
            "{}\nChanges apply from the next round.",
            m.population_note[1]
        )),
        Row::Reinforcements => Some(m.population_note[1].clone()),
        Row::Binding(_) => m.bindings.as_ref().and_then(|b| {
            if b.capture {
                Some("Press and release a control to assign it. Hold a control to cancel.".into())
            } else {
                b.message.clone()
            }
        }),
        Row::Difficulty if m.in_shell.is_none() => Some("Changes apply from the next round.".into()),
        Row::SplitScreen(_) if m.split.is_some_and(|s| s.seated_count() == 2) => {
            Some("Swaps the two players' screens.".into())
        }
        Row::SplitScreen(_) => Some(SPLIT_SCREEN_HELP.into()),
        Row::SplitNameTags => Some("Names over the other players' heads.".into()),
        Row::SplitHudSize => Some("The size of each player's HUD in their part of the screen.".into()),
        Row::Cheat(k) => m
            .cheats
            .get(k)
            .and_then(|(id, _, _)| cheat_text(id))
            .map(|(_, help)| help.to_owned()),
        Row::Rumble => Some(
            "Vibrates when you take a hit, your vehicle takes damage, or your ship collides."
                .into(),
        ),
        Row::WindowMode => Some(window_mode_hint(
            m.exclusive_fullscreen,
            cfg!(target_os = "macos"),
        )),
        Row::AutoQuality => Some(
            "When frames run long, the 3D view draws at a lower resolution so the game keeps \
             up; it sharpens again when there is time. Menus and the HUD stay sharp."
                .to_owned(),
        ),
        Row::GraphicsQuality => Some(graphics_quality_help(
            m.graphics_quality,
            &m.graphics_left_out,
        )),
        Row::Fov(kind) => fov::help(kind),
        Row::PlayerName => {
            Some("Rename this profile. Its saves, career and settings stay with it.".into())
        }
        Row::CareerAwards => Some(
            "Use earned weapons and stat bonuses. Medals and career stats still count when off."
                .to_owned(),
        ),
        Row::InputIcons => Some(
            "Which button icons the game shows. Auto follows the controller you are using."
                .to_owned(),
        ),
        Row::PadLookSensitivity => Some(
            "How fast the controller's right stick turns the view. From 1.3 up it reaches \
             full turning speed before the stick's end. Flying a ship and space battles are not affected."
                .to_owned(),
        ),
        Row::FlightControls => Some(
            if m.rc_flight_controls {
                "Left stick controls yaw and throttle. Right stick controls roll and pitch."
            } else {
                "Left stick moves or steers. Right stick aims in hovercraft; rolls and throttles in fighters."
            }
            .to_owned(),
        ),
        _ => None,
    }
}

/// Issue #194 (`SPLITSCREEN.md` 18.1 item 6): whose profile a Game Menu
/// settings row edits in a split match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowScope {
    /// The player who opened the menu: their own profile.
    Player,
    /// Shared by the match: the host's (P1's) profile.
    Host,
}

/// The help line a [`RowScope::Host`] row adds when the Game Menu's opener
/// is not P1 ([`MenuModel::shared_rows`]).
/// The help of a screen row on the Splitscreen page with three or four seated: two lines at
/// most at 16:9 (`pause_draw`'s `split_screen_help_fits_two_lines`).
pub const SPLIT_SCREEN_HELP: &str =
    "Left/Right moves this player's screen; whoever was there swaps with them.";

pub const SHARED_HELP: &str = "Shared: this changes P1's profile for every player.";

/// [`SHARED_HELP`] for the Cheats rows in a LAN round ([`MenuModel::own_cheats`]): each player's
/// cheats are their own slot's there.
pub const OWN_CHEATS_HELP: &str = "Yours: this changes only your own soldier's cheats.";

/// [`SHARED_HELP`] for Reset to Defaults on the Graphics page: the opener's own FOV and view
/// reset, the rest of the page is the host's.
pub const RESET_SHARED_HELP: &str =
    "Shared: resets P1's graphics for every player; your FOV and view reset for you only.";

/// Whose profile `row` edits; `None` for a row that edits no setting
/// (Resume, Respawn, Quit, a popup's Yes / No, a page's Back, the class
/// picker). The pages that only open other pages are the scope of what
/// they hold: Controls and its two device pages are the player's, the
/// Splitscreen page and Cheats the host's.
pub fn row_scope(row: Row) -> Option<RowScope> {
    use RowScope::{Host, Player};
    Some(match row {
        Row::Assist
        | Row::Viewpoint
        | Row::Fov(_)
        | Row::Rumble
        | Row::RumbleOnFire
        | Row::CareerAwards
        | Row::MouseSensitivity
        | Row::PadLookSensitivity
        | Row::FlightControls
        | Row::InvertY
        | Row::InputIcons
        | Row::PlayerName
        | Row::EditBindings(_)
        | Row::Binding(_)
        | Row::Settings(SettingsPage::Controls)
        | Row::Settings(SettingsPage::KeyboardMouse)
        | Row::Settings(SettingsPage::Gamepad) => Player,
        Row::Difficulty
        | Row::AiCap
        | Row::Reinforcements
        | Row::Music
        | Row::EffectsVolume
        | Row::DialogueVolume
        | Row::GraphicsQuality
        | Row::AutoQuality
        | Row::WindowMode
        | Row::ResetGraphics
        | Row::FpsCounter
        | Row::NetworkMeter
        | Row::TerrainLod
        | Row::HardShadows
        | Row::SceneSoftness
        | Row::Cheats
        | Row::Cheat(_)
        | Row::Settings(SettingsPage::Splitscreen)
        | Row::SplitTwoPlayers
        | Row::SplitScreen(_)
        | Row::SplitNameTags
        | Row::SplitHudSize => Host,
        Row::Settings(SettingsPage::Game)
        | Row::Settings(SettingsPage::Audio)
        | Row::Settings(SettingsPage::Graphics)
        | Row::ClassPicker
        | Row::ClassBack
        | Row::ClassChoice(_)
        | Row::Resume
        | Row::Respawn
        | Row::No
        | Row::Yes
        | Row::Quit
        | Row::Options
        | Row::Restart
        | Row::PageBack => return None,
    })
}

/// Whose profile action `a` changes, as [`row_scope`] says of the row that
/// makes it; `None` for an action that changes no setting.
pub fn action_scope(a: MenuAction) -> Option<RowScope> {
    use RowScope::{Host, Player};
    Some(match a {
        MenuAction::SetAssist(_)
        | MenuAction::SetFov(..)
        | MenuAction::SetRumble(_)
        | MenuAction::ToggleRumbleOnFire
        | MenuAction::SetCareerAwards(_)
        | MenuAction::SetMouseSensitivity(_)
        | MenuAction::SetPadLookSensitivity(_)
        | MenuAction::ToggleFlightControls
        | MenuAction::ToggleInvertY
        | MenuAction::CycleInputIcons(_)
        | MenuAction::ToggleViewpoint
        | MenuAction::EditPlayerName
        | MenuAction::EditBindings(..) => Player,
        MenuAction::ToggleCheat(_)
        | MenuAction::SetDifficulty(_)
        | MenuAction::SetEffectsVolume(_)
        | MenuAction::SetDialogueVolume(_)
        | MenuAction::SetFpsCounter(_)
        | MenuAction::SetNetworkMeter(_)
        | MenuAction::SetSplitTwoPlayer(_)
        | MenuAction::MoveSplitScreen { .. }
        | MenuAction::SetSplitNameTags(_)
        | MenuAction::SetSplitHudSize(_)
        | MenuAction::SetAiCap(_)
        | MenuAction::SetReinforcements(_)
        | MenuAction::ResetGraphics
        | MenuAction::SetMusic(_)
        | MenuAction::SetGraphicsTier(_)
        | MenuAction::ToggleTerrainLod
        | MenuAction::ToggleHardShadows
        | MenuAction::ToggleSceneSoftness
        | MenuAction::SetAutoQuality(_)
        | MenuAction::SetWindowMode(_) => Host,
        MenuAction::OpenClassPicker
        | MenuAction::CloseClassPicker
        | MenuAction::SelectClass(_)
        | MenuAction::SetClassTab(_)
        | MenuAction::Resume
        | MenuAction::RequestRespawn
        | MenuAction::CancelPopup
        | MenuAction::Respawn
        | MenuAction::OpenPage(_)
        | MenuAction::ClosePage
        | MenuAction::RequestQuit
        | MenuAction::RequestRestart
        | MenuAction::Restart
        | MenuAction::Denied
        | MenuAction::Quit => return None,
    })
}

/// Why a row cannot change here, if it cannot: such a row is drawn greyed
/// with this reason as its help, and takes no step.
pub fn row_locked(m: &MenuModel, row: Row) -> Option<&'static str> {
    match row {
        Row::Cheats if m.cheats.is_empty() => {
            Some("Cheats are available while a battle is paused.")
        }
        // The name is the selected profile's (issue #170): the profile store
        // keeps every name on this computer unique.
        Row::PlayerName if !m.player_name_editable => {
            Some("Your profile's name. Change it in the main menu: Options, Game Options.")
        }
        Row::AiCap if m.team_size_off && m.in_shell.is_none() => {
            Some("Team Size is fixed in this battle: it has no map team sizes to scale.")
        }
        Row::SplitTwoPlayers if m.split.is_some_and(|s| s.seated_count() > 2) => {
            Some("Three or four players share the screen in a 2x2 grid.")
        }
        _ => None,
    }
}

/// The rows a step changes (Left / Right, ◀ / ▶); Button prompts too.
pub(crate) fn is_value_row(row: Row) -> bool {
    matches!(
        row,
        Row::Assist
            | Row::AiCap
            | Row::Reinforcements
            | Row::Fov(_)
            | Row::Music
            | Row::Difficulty
            | Row::EffectsVolume
            | Row::DialogueVolume
            | Row::FpsCounter
            | Row::NetworkMeter
            | Row::AutoQuality
            | Row::TerrainLod
            | Row::HardShadows
            | Row::SceneSoftness
            | Row::WindowMode
            | Row::Viewpoint
            | Row::GraphicsQuality
            | Row::Rumble
            | Row::RumbleOnFire
            | Row::InvertY
            | Row::MouseSensitivity
            | Row::PadLookSensitivity
            | Row::FlightControls
            | Row::CareerAwards
            | Row::InputIcons
            | Row::SplitTwoPlayers
            | Row::SplitScreen(_)
            | Row::SplitNameTags
            | Row::SplitHudSize
    )
}

/// A step on row `index` (◀ when `right` is false, ▶ when true): the actions
/// Left or Right give with the cursor there.
pub fn step(m: &MenuModel, index: usize, right: bool) -> Vec<MenuAction> {
    let at = MenuModel {
        cursor: index,
        ..m.clone()
    };
    navigate(
        &at,
        MenuInput {
            left: !right,
            right,
            ..Default::default()
        },
    )
    .1
}

/// A shoulder button takes ten ordinary steps on a numeric setting.
pub fn page_step(m: &MenuModel, right: bool) -> Vec<MenuAction> {
    navigate_steps(
        m,
        MenuInput {
            left: !right,
            right,
            ..Default::default()
        },
        StepSize::Page,
    )
    .1
}

/// The egui id of row `index`'s ◀ (`right` false) or ▶ widget.
pub fn step_id(index: usize, right: bool) -> egui::Id {
    egui::Id::new(("menu_step", index, right))
}

/// Apply controller input to the cursor/values; returns actions to perform
/// and the new cursor.
pub fn navigate(m: &MenuModel, input: MenuInput) -> (usize, Vec<MenuAction>) {
    navigate_steps(m, input, StepSize::Single)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepSize {
    Single,
    Page,
}

fn navigate_steps(m: &MenuModel, input: MenuInput, step: StepSize) -> (usize, Vec<MenuAction>) {
    let rows = rows(m);
    let n = rows.len();
    let mut cursor = m.cursor.min(n - 1);
    let mut actions = Vec::new();
    // Back resumes from anywhere, the class picker and the Respawn popup
    // included (playtest A3).
    if input.back {
        let back = if matches!(
            m.page,
            Some(PausePage::Options | PausePage::Settings(_) | PausePage::Cheats)
        ) && m.popup.is_none()
        {
            MenuAction::ClosePage
        } else {
            MenuAction::Resume
        };
        return (cursor, vec![back]);
    }
    if let Some(picker) = &m.class_choices {
        let n = picker.tabs.len();
        if step == StepSize::Single && n > 0 && (input.left || input.right) {
            let tab = if input.right {
                (picker.tab + 1) % n
            } else {
                (picker.tab + n - 1) % n
            };
            return (0, vec![MenuAction::SetClassTab(tab)]);
        }
    }
    if input.up {
        cursor = (cursor + n - 1) % n;
    }
    if input.down {
        cursor = (cursor + 1) % n;
    }
    if step == StepSize::Single && m.popup.is_some() && (input.left || input.right) {
        cursor = 1 - cursor;
    }
    if input.confirm {
        if row_locked(m, rows[cursor]).is_some() {
            return (cursor, vec![MenuAction::Denied]);
        }
        if let Some(a) = press(m, rows[cursor]) {
            return (cursor, vec![a]);
        }
    }
    let steps = if step == StepSize::Page { 10 } else { 1 };
    let delta = if input.right {
        steps as f32
    } else {
        -(steps as f32)
    };
    let single = step == StepSize::Single;
    let adjust = input.left || input.right;
    match rows[cursor] {
        row if row_locked(m, row).is_some() => {
            if !single && is_value_row(row) {
                actions.push(MenuAction::Denied);
            }
        }
        Row::Assist if adjust => {
            actions.push(MenuAction::SetAssist(
                ((m.assist_intensity + delta / 10.0) * 10.0)
                    .round()
                    .clamp(0.0, 10.0)
                    / 10.0,
            ));
        }
        Row::AiCap if adjust => {
            let pct = if input.right {
                m.team_size_pct
                    .saturating_add(steps * 10)
                    .min(crate::population::MAX_TEAM_PCT)
            } else {
                m.team_size_pct.saturating_sub(steps * 10).max(10)
            };
            actions.push(MenuAction::SetAiCap(pct));
        }
        Row::Reinforcements if adjust => {
            let pct = if input.right {
                m.reinforcements_pct.saturating_add(steps * 10).min(500)
            } else {
                m.reinforcements_pct.saturating_sub(steps * 10).max(10)
            };
            actions.push(MenuAction::SetReinforcements(pct));
        }
        Row::Fov(kind) if adjust => actions.push(fov::step(m, kind, input.right, delta)),
        Row::Difficulty if single && adjust => {
            let d = if input.right { 1 } else { -1 };
            actions.push(MenuAction::SetDifficulty((m.difficulty + d).clamp(1, 4)));
        }
        Row::EffectsVolume | Row::DialogueVolume if adjust => {
            let effects = rows[cursor] == Row::EffectsVolume;
            let level = if effects {
                m.effects_volume
            } else {
                m.dialogue_volume
            };
            let level = ((level * 10.0).round() + delta).clamp(0.0, 10.0) / 10.0;
            actions.push(if effects {
                MenuAction::SetEffectsVolume(level)
            } else {
                MenuAction::SetDialogueVolume(level)
            });
        }
        Row::FpsCounter if single && adjust => {
            actions.push(MenuAction::SetFpsCounter(m.fps_counter.toggled()));
        }
        Row::AutoQuality if single && adjust => {
            actions.push(MenuAction::SetAutoQuality(!m.auto_quality));
        }
        // Cross steps on too, as Button prompts.
        Row::WindowMode if single && (input.confirm || adjust) => {
            let dir = if input.left { -1 } else { 1 };
            let next = m.window_mode.cycled(dir, m.exclusive_fullscreen);
            if next != m.window_mode {
                actions.push(MenuAction::SetWindowMode(next));
            }
        }
        Row::NetworkMeter if single && adjust => {
            actions.push(MenuAction::SetNetworkMeter(!m.network_meter));
        }
        Row::Rumble if single && adjust => {
            let i = rumble_level(m.rumble_strength);
            let next = if input.right {
                (i + 1).min(RUMBLE_LEVELS.len() - 1)
            } else {
                i.saturating_sub(1)
            };
            if next != i {
                actions.push(MenuAction::SetRumble(RUMBLE_LEVELS[next].0));
            }
        }
        Row::Music if adjust => {
            actions.push(MenuAction::SetMusic(
                ((m.music_volume + delta / 10.0) * 10.0)
                    .round()
                    .clamp(0.0, 10.0)
                    / 10.0,
            ));
        }
        Row::MouseSensitivity if adjust => {
            let (lo, hi) = MOUSE_SENSITIVITY_RANGE;
            // Steps a sensitivity holds: 20 a unit for 5 %.
            let per = (1.0 / MOUSE_SENSITIVITY_STEP).round();
            actions.push(MenuAction::SetMouseSensitivity(
                (((m.mouse_sensitivity + delta / per) * per).round() / per).clamp(lo, hi),
            ));
        }
        Row::PadLookSensitivity if adjust => {
            let (lo, hi) = PAD_LOOK_SENSITIVITY_RANGE;
            actions.push(MenuAction::SetPadLookSensitivity(
                (((m.pad_look_sensitivity + delta / 10.0) * 10.0).round() / 10.0).clamp(lo, hi),
            ));
        }
        Row::FlightControls if single && adjust => actions.push(MenuAction::ToggleFlightControls),
        Row::CareerAwards if single && adjust => {
            actions.push(MenuAction::SetCareerAwards(input.right));
        }
        Row::InvertY if single && (input.confirm || adjust) => {
            actions.push(MenuAction::ToggleInvertY)
        }
        Row::TerrainLod if single && (input.confirm || adjust) => {
            actions.push(MenuAction::ToggleTerrainLod)
        }
        Row::HardShadows if single && adjust => actions.push(MenuAction::ToggleHardShadows),
        Row::RumbleOnFire if single && adjust => actions.push(MenuAction::ToggleRumbleOnFire),
        Row::SceneSoftness if single && (input.confirm || adjust) => {
            actions.push(MenuAction::ToggleSceneSoftness)
        }
        // Cross steps on too, as Display mode.
        Row::GraphicsQuality if single && (input.confirm || adjust) => {
            let dir = if input.left { -1 } else { 1 };
            actions.push(MenuAction::SetGraphicsTier(m.graphics_quality.cycled(dir)));
        }
        // Cross steps on too, beside the left stick and A / D: a paused D-pad's
        // Left / Right are the Morse keys (`game::pause::rows_input`).
        Row::InputIcons if single && (input.confirm || adjust) => {
            actions.push(MenuAction::CycleInputIcons(if input.left { -1 } else { 1 }))
        }
        Row::Viewpoint if single && (input.confirm || adjust) => {
            actions.push(MenuAction::ToggleViewpoint)
        }
        // Issue #194: Cross steps on too, as Button prompts.
        Row::SplitTwoPlayers if single && (input.confirm || adjust) => {
            if let Some(s) = m.split {
                actions.push(MenuAction::SetSplitTwoPlayer(!s.top_and_bottom));
            }
        }
        Row::SplitScreen(seat) if single && (input.confirm || adjust) => {
            actions.push(MenuAction::MoveSplitScreen {
                seat,
                right: !input.left,
            });
        }
        Row::SplitNameTags if single && (input.confirm || adjust) => {
            if let Some(s) = m.split {
                actions.push(MenuAction::SetSplitNameTags(!s.name_tags));
            }
        }
        Row::SplitHudSize if single && (input.confirm || adjust) => {
            if let Some(s) = m.split {
                let n = HUD_SIZES.len() as u8;
                let i = s.hud_size.min(n - 1);
                let next = if input.left {
                    (i + n - 1) % n
                } else {
                    (i + 1) % n
                };
                actions.push(MenuAction::SetSplitHudSize(next));
            }
        }
        _ => {}
    }
    (cursor, actions)
}

/// One row; `focus` is the focused row's cursor box alpha (0..1).
fn row_label(
    ui: &mut egui::Ui,
    focus: Option<f32>,
    text: String,
    value: Option<String>,
) -> egui::Response {
    menu_row(ui, focus, text, value, RowKind::Plain).0
}

/// What a row draws beside its label and value.
#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Plain,
    /// A value row: ◀ and ▶ around the value, with ids from [`step_id`] for
    /// this row index.
    Steps(usize),
    /// A row that cannot change here ([`row_locked`]): greyed, no arrows.
    Locked,
}

/// The value's width between a value row's arrows, so the arrows line up
/// (shell units: it follows the text's size, `crate::typography`).
const STEP_VALUE_WIDTH: f32 = 100.0;
/// A pause-menu row's least width: the longest label, the arrows and the
/// value (shell units).
const MENU_ROW_WIDTH: f32 = 480.0;
/// A plain row's least width and a step arrow's (shell units).
const PLAIN_ROW_WIDTH: f32 = 300.0;
const STEP_ARROW_WIDTH: f32 = 20.0;

/// The height of a row's text ([`crate::typography::ITEM`]): a value row's arrows and value keep
/// to it, so every row has the same pitch ([`RowList`]).
fn text_height(ui: &egui::Ui) -> f32 {
    let font = crate::typography::egui_font(ui.ctx(), &crate::typography::ITEM);
    ui.fonts_mut(|f| f.row_height(&font))
}

/// One ◀ or ▶ of a value row: a click steps the row.
fn step_arrow(ui: &mut egui::Ui, id: egui::Id, glyph: &str) -> egui::Response {
    let w = crate::typography::egui_units(ui.ctx(), STEP_ARROW_WIDTH);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, text_height(ui)), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click());
    let color = if r.hovered() {
        Color32::from_rgb(255, 214, 102)
    } else {
        Color32::WHITE
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        crate::typography::egui_font(ui.ctx(), &crate::typography::ITEM),
        color,
    );
    r
}

/// A row, on a value row the arrow clicked this frame (`Some(true)` ▶), and
/// whether the pointer is over the row.
fn menu_row(
    ui: &mut egui::Ui,
    focus: Option<f32>,
    text: String,
    value: Option<String>,
    kind: RowKind,
) -> (egui::Response, Option<bool>, bool) {
    let selected = focus.is_some();
    let bg = match focus {
        Some(a) => Color32::from_rgba_unmultiplied(76, 115, 178, (200.0 * a.clamp(0.0, 1.0)) as u8),
        None => Color32::TRANSPARENT,
    };
    let (text_color, value_color) = match (kind, selected) {
        (RowKind::Locked, _) => (Color32::GRAY, Color32::GRAY),
        (_, true) => (Color32::WHITE, Color32::WHITE),
        (_, false) => (Color32::LIGHT_GRAY, Color32::WHITE),
    };
    let mut label = None;
    let mut stepped = None;
    let row = egui::Frame::new()
        .fill(bg)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .corner_radius(3.0)
        .show(ui, |ui| {
            ui.set_min_width(crate::typography::egui_units(
                ui.ctx(),
                if kind == RowKind::Plain {
                    PLAIN_ROW_WIDTH
                } else {
                    MENU_ROW_WIDTH
                },
            ));
            ui.horizontal(|ui| {
                label = Some(
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(crate::typography::egui_font(
                                    ui.ctx(),
                                    &crate::typography::ITEM,
                                ))
                                .color(text_color),
                        )
                        .sense(egui::Sense::click()),
                    ),
                );
                if let Some(v) = value {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let v = RichText::new(v)
                            .font(crate::typography::egui_font(
                                ui.ctx(),
                                &crate::typography::ITEM,
                            ))
                            .color(value_color);
                        let RowKind::Steps(index) = kind else {
                            ui.label(v);
                            return;
                        };
                        if step_arrow(ui, step_id(index, true), "▶")
                            .clicked_by(egui::PointerButton::Primary)
                        {
                            stepped = Some(true);
                        }
                        let w = crate::typography::egui_units(ui.ctx(), STEP_VALUE_WIDTH);
                        ui.add_sized([w, text_height(ui)], egui::Label::new(v));
                        if step_arrow(ui, step_id(index, false), "◀")
                            .clicked_by(egui::PointerButton::Primary)
                        {
                            stepped = Some(false);
                        }
                    });
                }
            });
        });
    let label = label.unwrap();
    let hovered = row.response.contains_pointer();
    // The whole row takes a click, but over a value row's arrows it would
    // take theirs: there only the label does.
    let response = match kind {
        RowKind::Plain => label.union(row.response.interact(egui::Sense::click())),
        _ => label,
    };
    (response, stepped, hovered)
}

/// The height the panel's frame and the window's edge take from the row list.
const PANEL_MARGINS: f32 = 60.0;
/// The space under the rows for the footer line, in body lines.
const FOOTER_LINES: f32 = 3.0;
/// The space under the rows kept for the help ([`row_help`]), in body lines.
const HELP_LINES: f32 = 4.5;

/// The pause menu's scrolling rows, in whole rows: a list too long for the
/// window shows only rows that fit, so none is ever cut at its edge. The cursor
/// sits as near the middle as the list allows, and a mouse wheel's or the bar's
/// scroll settles on a row when it stops.
struct RowList {
    /// A row's height and the gap under it, measured from the last frame.
    pitch: f32,
    rows: usize,
    shown: usize,
    /// Set when the list moves this frame.
    offset: Option<f32>,
}

impl RowList {
    /// A first guess at [`Self::pitch`], for the first frame: 18-point text,
    /// a row's margins and the gap.
    const FIRST_PITCH: f32 = 36.0;
    fn pitch_id() -> egui::Id {
        egui::Id::new("pause_rows_pitch")
    }

    fn state_id() -> egui::Id {
        egui::Id::new("pause_rows_state")
    }

    fn offset_id() -> egui::Id {
        egui::Id::new("pause_rows_offset")
    }

    /// `room` is the height free for the list; at least one row shows.
    fn for_frame(
        ctx: &egui::Context,
        page: (Option<usize>, u8),
        cursor: usize,
        rows: usize,
        room: f32,
        gap: f32,
    ) -> Self {
        let pitch = ctx
            .data(|d| d.get_temp::<f32>(Self::pitch_id()))
            .unwrap_or(Self::FIRST_PITCH);
        let shown = (((room + gap) / pitch).floor() as usize).clamp(1, rows.max(1));
        let state = (page.0, page.1, cursor, shown);
        let before = ctx.data_mut(|d| {
            let before = d.get_temp::<(Option<usize>, u8, usize, usize)>(Self::state_id());
            d.insert_temp(Self::state_id(), state);
            before
        });
        // The shared rule (`crate::scroll`): a new page shows its selection,
        // a key-moved selection keeps a row of margin, a clicked one leaves
        // the list where it is; the wheel scrolls smoothly and is never
        // undone.
        let offset = match before {
            Some(b) if b == state => None,
            Some((p0, p1, _, _)) if (p0, p1) == (page.0, page.1) => {
                let now = ctx
                    .data(|d| d.get_temp::<f32>(Self::offset_id()))
                    .unwrap_or(0.0)
                    / pitch;
                let mut v = crate::scroll::ScrollView::at(now);
                let pointer = ctx.input(|i| i.pointer.any_down() || i.pointer.any_released());
                let margin = if pointer { 0 } else { crate::scroll::MARGIN };
                v.reveal(cursor, rows, shown, margin);
                (v.target() != now).then(|| v.target() * pitch)
            }
            _ => {
                let mut v = crate::scroll::ScrollView::default();
                v.reveal(cursor, rows, shown, crate::scroll::MARGIN);
                Some(v.target() * pitch)
            }
        };
        Self {
            pitch,
            rows,
            shown,
            offset,
        }
    }

    fn area(&self, tab: Option<usize>, gap: f32) -> egui::ScrollArea {
        // At least the whole rows too: a panel's first size is egui's default
        // area (400 points), and a list asked only for "at most" stays inside it.
        let height = self.shown as f32 * self.pitch - gap;
        let area = egui::ScrollArea::vertical()
            .id_salt(("pause_rows", tab))
            .max_height(height)
            .min_scrolled_height(height);
        match self.offset {
            Some(at) => area.vertical_scroll_offset(at),
            None => area,
        }
    }

    /// What the next frame needs from this one's list.
    fn remember<R>(
        &self,
        ctx: &egui::Context,
        out: &egui::scroll_area::ScrollAreaOutput<R>,
        gap: f32,
    ) {
        ctx.data_mut(|d| {
            d.insert_temp(Self::offset_id(), out.state.offset.y);
            if self.rows > 0 {
                d.insert_temp(
                    Self::pitch_id(),
                    (out.content_size.y + gap) / self.rows as f32,
                );
            }
        });
    }
}

/// A toggle's value, spelled one way everywhere.
pub fn on_off(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
}

/// A faction key's name on our screens: the roster keys (`rep`, `cis`,
/// `all`, `imp`) as the players know them, any other key in Title Case.
pub fn faction_name(key: &str) -> String {
    match key.to_ascii_lowercase().as_str() {
        "rep" => "Republic".into(),
        "cis" => "CIS".into(),
        "all" => "Rebels".into(),
        "imp" => "Empire".into(),
        "hero" => "Heroes".into(),
        "villain" => "Villains".into(),
        other => {
            let mut c = other.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect()) // typography: a key's first letter, not a role's case
                .unwrap_or_default()
        }
    }
}

/// A cheat's row label and its help line, by its id
/// (`core::sim::Cheats::entries`): Title Case like every other row, the
/// code word and the detail in the help line.
pub fn cheat_text(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "invincible" => ("Invincibility", "You take no damage. Cheat code: sos."),
        "ammo" => ("Infinite Ammo", "Weapons never run out. Cheat code: ammo."),
        "clip" => ("No Reloading", "Weapons never reload. Cheat code: clip."),
        "stamina" => (
            "Infinite Stamina",
            "Sprint and roll without tiring. Cheat code: run.",
        ),
        "classes" => (
            "Unlock All Classes",
            "Every class can be picked. Cheat code: all.",
        ),
        "awards" => (
            "Award Weapons",
            "Every award weapon replaces its standard weapon.",
        ),
        "damage" => ("War Hero", "The War Hero medal: your damage is 1.5 times."),
        "guardian" => ("Guardian", "The Guardian medal: damage to you is halved."),
        "endurance" => (
            "Endurance",
            "The Endurance medal: energy refills 1.5 times as fast.",
        ),
        "technician" => (
            "Technician",
            "The Technician medal: your vehicle repairs itself.",
        ),
        _ => return None,
    })
}

/// A row's label and value as drawn.
pub(crate) fn row_text(m: &MenuModel, row: Row) -> (String, Option<String>) {
    let volume = |level: f32| Some(format!("{:.0}%", level * 100.0));
    let on_off = |on: bool| Some(on_off(on).to_owned());
    match row {
        Row::Binding(i) => {
            let (name, value) = &m.bindings.as_ref().unwrap().labels[i];
            (name.clone(), (!value.is_empty()).then(|| value.clone()))
        }
        Row::ClassPicker => ("Change Class / Hero (Testing)".into(), None),
        Row::ClassBack => ("Back".into(), None),
        Row::ClassChoice(k) => (
            m.class_choices
                .as_ref()
                .and_then(|p| p.choices.iter().find(|(id, _)| *id == k))
                .map_or_else(String::new, |c| c.1.clone()),
            None,
        ),
        Row::Respawn => (
            m.respawn_label.clone().unwrap_or_else(|| "Respawn".into()),
            None,
        ),
        Row::No => ("No".into(), None),
        Row::Yes => ("Yes".into(), None),
        Row::Resume => (
            if m.in_shell.is_some() {
                "Back".into()
            } else if m.page.is_some() {
                m.texts.resume.clone()
            } else {
                "Resume".into()
            },
            None,
        ),
        // The Cheats page is titled: its rows need no prefix.
        Row::Cheat(k) => {
            let (id, label, on) = m.cheats[k];
            let label = cheat_text(id).map_or(label, |(l, _)| l);
            match m.page {
                Some(_) => (label.into(), on_off(on)),
                None => (format!("Cheat: {label}"), on_off(on)),
            }
        }
        Row::Options => (m.texts.options.clone(), None),
        Row::Settings(page) => (page.title().into(), None),
        Row::EditBindings(context) => (context.title().into(), None),
        Row::Difficulty => (
            "Difficulty".into(),
            Some(
                ["Easy", "Normal", "Hard", "Elite"][(m.difficulty.clamp(1, 4) - 1) as usize].into(),
            ),
        ),
        Row::EffectsVolume => ("Sound Effects Volume".into(), volume(m.effects_volume)),
        Row::DialogueVolume => ("Dialogue Volume".into(), volume(m.dialogue_volume)),
        Row::GraphicsQuality => (
            "Graphics Quality".into(),
            Some(match m.graphics_quality.custom {
                true => "Custom".into(),
                false => m.graphics_quality.name().into(),
            }),
        ),
        Row::FpsCounter => ("FPS Counter".into(), Some(m.fps_counter.label().into())),
        Row::PlayerName => (
            match m.player_name_editable {
                true => "Rename Profile".into(),
                false => "Player Name".into(),
            },
            Some(m.player_name.clone()),
        ),
        Row::AutoQuality => ("Automatic Quality".into(), on_off(m.auto_quality)),
        Row::WindowMode => ("Display Mode".into(), Some(m.window_mode.label().into())),
        Row::NetworkMeter => ("Network Meter".into(), on_off(m.network_meter)),
        Row::Cheats => (m.texts.cheats.clone(), None),
        Row::Restart => (m.texts.restart.clone(), None),
        Row::PageBack => ("Back".into(), None),
        Row::Assist => (
            "Aim Assist Intensity".into(),
            Some(format!("{:.1}", m.assist_intensity)),
        ),
        Row::AiCap | Row::Reinforcements => {
            let (label, value) = population_row(m, row).unwrap();
            (label.into(), Some(value))
        }
        Row::InputIcons => (
            "Button Prompts".into(),
            Some(m.input_icons_label.to_owned()),
        ),
        Row::Viewpoint => (
            "Viewpoint".into(),
            Some(
                if m.first_person {
                    "1st Person"
                } else {
                    "3rd Person"
                }
                .into(),
            ),
        ),
        Row::Fov(kind) => (kind.label().into(), Some(fov::value_text(m, kind))),
        Row::ResetGraphics => ("Reset to Defaults".into(), None),
        Row::Music => (
            "Music Volume".into(),
            Some(if m.music_volume <= 0.0 {
                "Off".into()
            } else {
                format!("{:.0}%", m.music_volume * 100.0)
            }),
        ),
        Row::CareerAwards => (
            "Career Award Bonuses".into(),
            on_off(!m.career_awards_disabled),
        ),
        Row::Rumble => (
            "Controller Rumble".into(),
            Some(RUMBLE_LEVELS[rumble_level(m.rumble_strength)].1.into()),
        ),
        Row::RumbleOnFire => ("Rumble on Fire".into(), on_off(m.rumble_on_fire)),
        Row::MouseSensitivity => (
            "Mouse Sensitivity".into(),
            Some(format!("{:.0}%", m.mouse_sensitivity * 100.0)),
        ),
        Row::PadLookSensitivity => (
            "Controller Look Sensitivity".into(),
            Some(format!("{:.1}", m.pad_look_sensitivity)),
        ),
        Row::FlightControls => (
            "Flight Controls".into(),
            Some(
                if m.rc_flight_controls {
                    "RC Mode 2"
                } else {
                    "Classic"
                }
                .into(),
            ),
        ),
        Row::TerrainLod => ("Distant Terrain".into(), on_off(m.terrain_lod)),
        Row::HardShadows => ("Hard Shadows".into(), on_off(m.hard_shadows)),
        Row::SceneSoftness => ("Scene Softness".into(), on_off(m.scene_softness)),
        Row::InvertY => ("Invert Mouse Y".into(), on_off(m.invert_y)),
        Row::Quit if m.page.is_some() => (m.texts.quit.clone(), None),
        Row::Quit => ("Quit to Desktop".into(), None),
        Row::SplitTwoPlayers => (
            "Two Players".into(),
            Some(
                if m.split.is_some_and(|s| s.top_and_bottom) {
                    "Top and Bottom"
                } else {
                    "Side by Side"
                }
                .into(),
            ),
        ),
        // The seat's player by name, their screen's place beside it (issue #194 B22); the
        // native panel ends a name too long for its row in an ellipsis (`text_in`).
        Row::SplitScreen(seat) => (
            m.split_names
                .get(usize::from(seat))
                .cloned()
                .flatten()
                .unwrap_or_else(|| format!("P{}", seat + 1)),
            m.split.map(|s| s.screen_label(usize::from(seat)).into()),
        ),
        Row::SplitNameTags => (
            "Name Tags".into(),
            on_off(m.split.is_some_and(|s| s.name_tags)),
        ),
        Row::SplitHudSize => (
            "HUD Size".into(),
            m.split
                .map(|s| HUD_SIZES[usize::from(s.hud_size).min(HUD_SIZES.len() - 1)].into()),
        ),
    }
}

/// The panel's title: the Game Menu's page, the class picker's, the shell
/// page's own, or the flat list's.
pub(crate) fn menu_title(m: &MenuModel) -> &str {
    if m.class_choices.is_some() {
        return "Change Class / Hero";
    }
    if let Some(bindings) = &m.bindings {
        return bindings.title;
    }
    match m.page {
        Some(PausePage::Main) => &m.texts.title,
        Some(PausePage::Options) => &m.texts.options,
        Some(PausePage::Cheats) => &m.texts.cheats,
        Some(PausePage::Settings(page)) => page.title(),
        None => m.in_shell.as_deref().unwrap_or("Paused"),
    }
}

/// The open popup's question.
pub(crate) fn popup_prompt(m: &MenuModel) -> Option<&str> {
    Some(match m.popup? {
        Popup::Respawn => &m.texts.respawn_prompt,
        Popup::Quit => &m.texts.quit_prompt,
        Popup::Restart => &m.texts.restart_prompt,
    })
}

/// Which list the rows are (a page or a popup), so a new one starts at its
/// cursor's place.
pub(crate) fn list_key(m: &MenuModel) -> u8 {
    match (m.popup, m.page) {
        (Some(p), _) => 1 + p as u8,
        (None, None | Some(PausePage::Main)) => 0,
        (None, Some(PausePage::Options)) => 4,
        (None, Some(PausePage::Cheats)) => 5,
        (None, Some(PausePage::Settings(page))) => 6 + page as u8,
    }
}

/// Which list `m` shows, for [`crate::pause_draw::StackView::id`]: its
/// page or popup, its title and the class picker's tab.
fn stack_id(m: &MenuModel) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    list_key(m).hash(&mut h);
    menu_title(m).hash(&mut h);
    m.class_choices.as_ref().map(|p| p.tab).hash(&mut h);
    h.finish()
}

/// The page as the shared value stack draws and hit-tests it: its rows'
/// names, values, locks and help, the title, the lines over it, the class
/// picker's tabs and the popup's question.
pub fn stack_view(m: &MenuModel) -> crate::pause_draw::StackView {
    use crate::pause_draw::{StackView, ViewRow};
    let main = m.page == Some(PausePage::Main) && m.popup.is_none() && m.class_choices.is_none();
    StackView {
        id: stack_id(m),
        title: menu_title(m).to_owned(),
        over_title: [&m.paused_by, &m.outcome_line]
            .into_iter()
            .flatten()
            .cloned()
            .collect(),
        rows: rows(m)
            .into_iter()
            .map(|row| {
                let (name, value) = row_text(m, row);
                ViewRow {
                    name,
                    value,
                    steps: is_value_row(row),
                    locked: row_locked(m, row).is_some(),
                    help: row_help(m, row),
                }
            })
            .collect(),
        cursor: m.cursor,
        flashy: main,
        detail_room: !main && m.popup.is_none(),
        tabs: m
            .class_choices
            .as_ref()
            .map_or_else(Vec::new, |p| p.tabs.clone()),
        tab: m.class_choices.as_ref().map_or(0, |p| p.tab),
        prompt: popup_prompt(m).map(str::to_owned),
        empty_note: m
            .class_choices
            .as_ref()
            .filter(|p| p.choices.is_empty())
            .map(|_| "No supported characters in this tab.".into()),
        ..Default::default()
    }
}

/// Draw the menu; pointer clicks produce actions too.
pub fn draw_menu(ctx: &egui::Context, m: &MenuModel) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    egui::Area::new(egui::Id::new("pause_menu"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(200))
                .inner_margin(egui::Margin::same(18))
                .corner_radius(6.0)
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            crate::typography::egui_text(
                                ctx,
                                &crate::typography::TITLE,
                                crate::typography::tint::TITLE,
                                menu_title(m),
                            ),
                        );
                        if let Some(o) = &m.outcome_line {
                            ui.label(crate::typography::egui_text(ctx, &crate::typography::BODY, crate::typography::tint::HELP, o));
                        }
                    });
                    ui.add_space(8.0);
                    if let Some(prompt) = popup_prompt(m) {
                        // The flat list (space battles) keeps its own line.
                        match m.page {
                            Some(_) => ui.label(crate::typography::egui_text(ctx, &crate::typography::BODY, crate::typography::tint::BODY, prompt)),
                            None if matches!(m.popup, Some(Popup::Respawn)) => {
                                ui.label("Do you really wish to kill your current player?")
                            }
                            None => ui.label(prompt),
                        };
                    }
                    if m.class_choices.is_some() {
                        ui.label("Testing: switch in place with full health and equipment. Team stays the same.");
                        ui.label("Your next normal spawn returns to the battle roster.");
                    }
                    if let Some(picker) = &m.class_choices {
                        ui.set_max_width(760.0);
                        ui.horizontal_wrapped(|ui| {
                            for (tab, label) in picker.tabs.iter().enumerate() {
                                if ui.selectable_label(tab == picker.tab, label).clicked_by(egui::PointerButton::Primary) {
                                    actions.push(MenuAction::SetClassTab(tab));
                                }
                            }
                        });
                        if picker.choices.is_empty() { ui.label("No supported characters are available in this tab."); }
                    }
                    let rows = rows(m);
                    let has_help = rows.iter().any(|r| {
                        matches!(r, Row::Reinforcements | Row::InputIcons | Row::PadLookSensitivity | Row::FlightControls | Row::Rumble | Row::AutoQuality | Row::WindowMode | Row::GraphicsQuality)
                            || row_locked(m, *r).is_some()
                    });
                    let mut hovered_help = None;
                    let room = ctx.content_rect().height()
                        - PANEL_MARGINS
                        - ui.min_rect().height()
                        - crate::typography::egui_units(
                            ctx,
                            crate::typography::BODY.line
                                * (FOOTER_LINES + if has_help { HELP_LINES } else { 0.0 }),
                        );
                    let gap = ui.spacing().item_spacing.y;
                    let list = RowList::for_frame(
                        ctx,
                        (m.class_choices.as_ref().map(|p| p.tab), list_key(m)),
                        m.cursor,
                        rows.len(),
                        room,
                        gap,
                    );
                    let shown = list
                        .area(m.class_choices.as_ref().map(|p| p.tab), gap)
                        .show(ui, |ui| {
                            for (i, row) in rows.iter().enumerate() {
                                let sel = (i == m.cursor).then_some(1.0);
                                let (text, value) = row_text(m, *row);
                                let kind = if row_locked(m, *row).is_some() {
                                    RowKind::Locked
                                } else if is_value_row(*row) {
                                    RowKind::Steps(i)
                                } else {
                                    RowKind::Plain
                                };
                                let (clicked, stepped, hovered) = menu_row(ui, sel, text, value, kind);
                                if hovered {
                                    hovered_help = row_help(m, *row);
                                }
                                if let Some(right) = stepped {
                                    actions.extend(step(m, i, right));
                                } else if clicked.clicked_by(egui::PointerButton::Primary) {
                                    if let Some(a) = press(m, *row) {
                                        actions.push(a);
                                    }
                                    match row {
                                        Row::TerrainLod => actions.push(MenuAction::ToggleTerrainLod),
                                        Row::SceneSoftness => actions.push(MenuAction::ToggleSceneSoftness),
                                        Row::InvertY => actions.push(MenuAction::ToggleInvertY),
                                        Row::GraphicsQuality => actions.extend(step(m, i, true)),
                                        Row::InputIcons => {
                                            actions.push(MenuAction::CycleInputIcons(1))
                                        }
                                        Row::WindowMode => actions.extend(step(m, i, true)),
                                        Row::Viewpoint => actions.push(MenuAction::ToggleViewpoint),
                                        _ => {}
                                    }
                                }
                            }
                        });
                    list.remember(ctx, &shown, gap);
                    // Room is kept for the help so the centered menu does not
                    // jump as the cursor reaches those rows. The row under the
                    // pointer gives its help first, so a mouse player reads a
                    // greyed row's reason too.
                    if has_help {
                        ui.add_space(6.0);
                        ui.scope(|ui| {
                            ui.set_min_height(crate::typography::egui_units(
                                ctx,
                                crate::typography::BODY.line * HELP_LINES,
                            ));
                            let help = hovered_help
                                .or_else(|| rows.get(m.cursor).and_then(|r| row_help(m, *r)));
                            if let Some(help) = help {
                                ui.label(crate::typography::egui_text(ctx, &crate::typography::BODY, crate::typography::tint::HELP, &help));
                            }
                        });
                    }
                    ui.add_space(8.0);
                    let footer = if m.class_choices.is_some() {
                        "Up/Down choose · Left/Right tabs · Enter select · Esc back".to_owned()
                    } else {
                        m.icons.menu_footer()
                    };
                    ui.label(crate::typography::egui_text(
                        ctx,
                        &crate::typography::BODY,
                        crate::typography::tint::NOTE,
                        &footer,
                    ));
                });
        });
    actions
}

/// PS2 BF2 pause-menu cheat codes: Morse code typed on the D-pad while paused
/// (engine `FUN_0038c1d8`; tables at 0x5ff100/0x5ff220 — lead-verified against
/// the raw ELF 2026-08-30, see `analysis/re-cheat-codes.md`). Up = dot,
/// Down = dash, Left = end of letter, Right = submit word. Rising edges only,
/// one symbol per frame, priority Up > Down > Left > Right. The letter buffer
/// wraps at 6 symbols (`% 6`), the word at 32 chars (`& 0x1f`); nothing times
/// out and nothing resets on resume or level change — a half-typed word
/// survives until the next submit. Unrecognised letters are dropped,
/// unrecognised words reset silently. BF1 has no such system.
#[derive(Debug, Clone)]
pub struct MorseCheats {
    letter: [u8; 8],
    mlen: usize,
    word: [u8; 33],
    wlen: usize,
}

impl Default for MorseCheats {
    fn default() -> Self {
        Self::new()
    }
}

/// ITU Morse for a–z, 0–9 in the engine's table order (0x5ff100).
pub const MORSE: [(u8, &str); 36] = [
    (b'a', ".-"),
    (b'b', "-..."),
    (b'c', "-.-."),
    (b'd', "-.."),
    (b'e', "."),
    (b'f', "..-."),
    (b'g', "--."),
    (b'h', "...."),
    (b'i', ".."),
    (b'j', ".---"),
    (b'k', "-.-"),
    (b'l', ".-.."),
    (b'm', "--"),
    (b'n', "-."),
    (b'o', "---"),
    (b'p', ".--."),
    (b'q', "--.-"),
    (b'r', ".-."),
    (b's', "..."),
    (b't', "-"),
    (b'u', "..-"),
    (b'v', "...-"),
    (b'w', ".--"),
    (b'x', "-..-"),
    (b'y', "-.--"),
    (b'z', "--.."),
    (b'0', "-----"),
    (b'1', ".----"),
    (b'2', "..---"),
    (b'3', "...--"),
    (b'4', "....-"),
    (b'5', "....."),
    (b'6', "-...."),
    (b'7', "--..."),
    (b'8', "---.."),
    (b'9', "----."),
];

/// The engine's 7-entry `{handler, hash}` table (0x5ff220) with the words
/// recovered by hashing: FNV-1a-32 over `byte | 0x20`.
pub const CHEAT_WORDS: [(&str, u32); 7] = [
    ("alias", 0x7d26_8157),
    ("sos", 0xcb36_196c),
    ("ammo", 0x5b9b_0daf),
    ("80s", 0xfe9e_d9d2),
    ("at", 0x5725_1588),
    ("hud", 0xe28d_61c6),
    ("slow", 0x6d95_42b8),
];

/// `[ours]` (card CHEAT2): openbf's extra words, matched the same way:
/// `clip` no reloading, `run` infinite stamina, `all` unlock all classes,
/// `cheat` all five at once.
pub const OUR_WORDS: [&str; 4] = ["clip", "run", "all", "cheat"];

/// FNV-1a-32 with the engine's `| 0x20` fold (`FUN_00539308`).
pub use manifest::name_hash::fnv1a_lowercase_bytes as fnv1a_lower;

fn cstr(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..end]
}

impl MorseCheats {
    pub fn new() -> Self {
        Self {
            letter: [0; 8],
            mlen: 0,
            word: [0; 33],
            wlen: 0,
        }
    }

    /// Feed one frame of D-pad rising edges; returns the recognised word when
    /// Right submits a known one.
    pub fn feed(&mut self, input: MenuInput) -> Option<&'static str> {
        let mut hit = None;
        if input.up {
            self.push(b'.');
        } else if input.down {
            self.push(b'-');
        } else if input.left {
            // FUN_0038c1c0: terminate + reset, then strncmp(code, morse, 6)
            // over the 36 entries; the first match appends its letter.
            self.letter[self.mlen] = 0;
            self.mlen = 0;
            let code = cstr(&self.letter);
            if let Some((ch, _)) = MORSE.iter().find(|(_, m)| m.as_bytes() == code) {
                self.word[self.wlen] = *ch;
                self.wlen += 1;
            }
        } else if input.right {
            self.word[self.wlen] = 0;
            self.wlen = 0;
            let h = fnv1a_lower(cstr(&self.word));
            hit = CHEAT_WORDS
                .iter()
                .find(|(_, wh)| *wh == h)
                .map(|(w, _)| *w)
                .or_else(|| {
                    OUR_WORDS
                        .into_iter()
                        .find(|w| fnv1a_lower(w.as_bytes()) == h)
                });
            self.letter[self.mlen] = 0;
            self.mlen = 0;
        }
        self.wlen &= 0x1f;
        self.mlen %= 6;
        hit
    }

    fn push(&mut self, sym: u8) {
        self.letter[self.mlen] = sym;
        self.mlen += 1;
    }

    /// (letter symbols so far, word so far) — for tests and debug overlays.
    pub fn pending(&self) -> (String, String) {
        let l = String::from_utf8_lossy(&self.letter[..self.mlen]).into_owned();
        let w = String::from_utf8_lossy(&self.word[..self.wlen]).into_owned();
        (l, w)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod morse_tests;

#[cfg(test)]
mod pointer_navigation_tests;

#[cfg(test)]
mod game_menu_tests;

#[cfg(test)]
mod split_menu_tests;
