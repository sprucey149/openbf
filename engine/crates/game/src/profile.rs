//! Player profile: settings + career stats, autosaved everywhere (PLAN §Saves,
//! sessions & host authority: "each user profile autosaves continuously").
//! The profile catalog stores each player separately. Cheats remain session-scoped.
//!
//! Location: `$OPENBF_PROFILE` (single-file tests/dev override) else `profiles.ron` in
//! [`data_dir`]: the launcher's `openbf_data/`, or `openbf_data/` beside the game file
//! (the maintainer, 2026-10-21: on every OS, nothing in %APPDATA% or ~/.config).
//! Saves are atomic (write `.tmp`, rename).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[cfg(test)]
mod bounds_tests;
mod fov;
mod splitscreen;
mod store;
pub use splitscreen::{
    setting_scope, HudSize, SettingScope, SplitscreenSettings, TwoPlayerSplit, IDENTITY_CELLS,
    SETTING_SCOPES,
};
pub use store::{valid_name_char, List, Store, NAME_LIMIT};

// The UI's save-name text box owns its own limit (ui cannot depend on game);
// keep the two in step at compile time rather than reading the UI's value here.
const _: () = assert!(NAME_LIMIT == ui::shell_ps2::campaign_saves::NAME_LIMIT);

fn yes() -> bool {
    true
}

fn one() -> f32 {
    1.0
}

/// The settings version this build writes. A profile without the field is
/// version 0. 1 (2026-11-14): the keyboard and mouse defaults the maintainer
/// chose after the first LAN playtest ([`Settings::migrate`]).
pub const SETTINGS_VERSION: u32 = 1;

/// The mouse sensitivity a new profile starts at: 1.0, shown as 100 %. On
/// foot it turns as 2.8 did before 2026-11-14 (the playtester's own setting,
/// `kbm::ON_FOOT_LOOK_SCALE`). The look reads raw mouse counts
/// (`DeviceEvent::MouseMotion`, `kbm::Kbm::motion`), so the display scale and
/// the system pointer speed do not change it on Windows or Linux.
pub const MOUSE_SENSITIVITY_DEFAULT: f32 = 1.0;

// Keep a syntactically valid RON field intact until its typed parse completes:
// one malformed custom layout must not discard the rest of the profile.
fn bindings_or_default<'de, D, T>(
    deserializer: D,
    upgrade: fn(T) -> T,
    valid: fn(&T) -> bool,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let raw = Box::<ron::value::RawValue>::deserialize(deserializer)?;
    match ron::from_str::<T>(raw.get_ron()).map(upgrade) {
        Ok(bindings) if valid(&bindings) => Ok(bindings),
        _ => {
            eprintln!("profile: invalid control bindings; restoring their defaults");
            Ok(T::default())
        }
    }
}

// An icon choice from a newer build falls back to Auto; the rest of the profile stands.
fn input_icons_or_auto<'de, D>(deserializer: D) -> Result<crate::input_icons::IconChoice, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Box::<ron::value::RawValue>::deserialize(deserializer)?;
    Ok(ron::from_str(raw.get_ron()).unwrap_or_default())
}

/// Issue #172: the display mode as its variant name. A profile without one, or
/// with a mode this build does not know, opens fullscreen (Borderless); the rest
/// of the profile stands.
mod window_mode {
    use serde::{Deserialize, Deserializer, Serializer};
    use ui::menu::WindowMode;

    pub fn serialize<S: Serializer>(mode: &WindowMode, s: S) -> Result<S::Ok, S::Error> {
        let i = WindowMode::ALL.iter().position(|m| m == mode).unwrap_or(0);
        s.serialize_unit_variant("WindowMode", i as u32, name(*mode))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WindowMode, D::Error> {
        let raw = Box::<ron::value::RawValue>::deserialize(d)?;
        let text = raw.get_ron().trim();
        Ok(WindowMode::ALL
            .into_iter()
            .find(|m| name(*m) == text)
            .unwrap_or(WindowMode::Borderless))
    }

    fn name(mode: WindowMode) -> &'static str {
        match mode {
            WindowMode::Windowed => "Windowed",
            WindowMode::Borderless => "Borderless",
            WindowMode::Exclusive => "Exclusive",
        }
    }
}

fn borderless() -> ui::menu::WindowMode {
    ui::menu::WindowMode::Borderless
}

fn keyboard_bindings<'de, D>(deserializer: D) -> Result<crate::kbm::Bindings, D::Error>
where
    D: serde::Deserializer<'de>,
{
    bindings_or_default(
        deserializer,
        crate::kbm::Bindings::with_new_actions,
        crate::kbm::Bindings::is_valid,
    )
}

fn controller_bindings<'de, D>(deserializer: D) -> Result<input::Mapping, D::Error>
where
    D: serde::Deserializer<'de>,
{
    bindings_or_default(
        deserializer,
        std::convert::identity,
        input::Mapping::is_valid,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    /// [`SETTINGS_VERSION`] when saved; 0 for a profile from before it.
    #[serde(default)]
    pub settings_version: u32,
    /// BF1 aim-assist intensity slider (1.0 = PS2-authentic).
    #[serde(default = "one", deserialize_with = "assist_intensity_setting")]
    pub assist_intensity: f32,
    /// Difficulty tier for the next round (PLAN §Saves: host authority). The
    /// `--difficulty` CLI flag WINS over this for the session it is given in.
    #[serde(default)]
    pub difficulty: core::skill::Difficulty,
    /// Aim assist on/off. **THE MAINTAINER'S RULE (2026-09-03): no difficulty tier ever
    /// turns this off.** The PS2 BF2's difficulty screen clears `bAutoAim`,
    /// `bAimAssist` and `bStickyReticule` when Elite is picked
    /// (`analysis/re-ai-difficulty.md` §9.3) — that is HISTORY here, not
    /// behaviour: the port's assist is the player's own switch at every tier.
    #[serde(default = "yes")]
    pub aim_assist: bool,
    /// Host option: the Elite team handicap (D12).
    #[serde(default = "yes")]
    pub team_handicap_on: bool,
    /// Use earned weapons and stat bonuses in ground battles.
    #[serde(default = "yes")]
    pub career_awards: bool,
    /// FOV option: a multiplier on the PS2 chase camera's vertical FOV (1.0 =
    /// the PS2's framing; `game::walk::FOV_SCALE_RANGE`). Hor+ either way.
    #[serde(default = "one")]
    pub fov_scale: f32,
    /// The vehicle and starfighter options, as `fov_scale` (`profile::fov`).
    #[serde(default = "one")]
    pub vehicle_fov_scale: f32,
    #[serde(default = "one")]
    pub starfighter_fov_scale: f32,
    /// The music volume (card MUSV): a factor on the disc record's own gain,
    /// `game::music::VOLUME_RANGE`; 0 = no music.
    #[serde(default = "one")]
    pub music_volume: f32,
    #[serde(default = "one")]
    pub effects_volume: f32,
    #[serde(default = "one")]
    pub dialogue_volume: f32,
    /// 0 = off, 1 = on.
    #[serde(default)]
    pub fps_counter: u8,
    /// Issue #168: the LAN net meter overlay (F7 toggles it too).
    #[serde(default)]
    pub network_meter: bool,
    /// Controller feedback strength. Zero turns it off.
    #[serde(default = "one", deserialize_with = "rumble_setting")]
    pub rumble_strength: f32,
    #[serde(default)]
    pub rumble_on_fire: bool,
    /// 1.0 (100 %) is the default ([`MOUSE_SENSITIVITY_DEFAULT`]); the range is
    /// `ui::menu::MOUSE_SENSITIVITY_RANGE`.
    #[serde(default = "one")]
    pub mouse_sensitivity: f32,
    /// The controller's look sensitivity on the right stick
    /// (`ui::menu::PAD_LOOK_SENSITIVITY_RANGE`; 1 = the stick as it was).
    #[serde(default = "one", deserialize_with = "pad_look_setting")]
    pub pad_look_sensitivity: f32,
    #[serde(default)]
    pub invert_y: bool,
    /// Graphics Quality (issue #198, `game::graphics_tier`): Low, Medium,
    /// High or Ultra, saved by name. New profiles start on Medium (D11).
    #[serde(default)]
    pub graphics_tier: crate::graphics_tier::GraphicsTier,
    /// The colour style (D2); `None` is the tier's own
    /// (`graphics_tier::ColourStyle::for_tier`). No row yet: the HDR world is in, but its
    /// grade LUT holds the identity until the Sci-fi grade is made.
    #[serde(default)]
    pub colour_style: Option<crate::graphics_tier::ColourStyle>,
    /// Automatic quality (LAN §8b.2, `game::quality_governor`): the world's
    /// render scale follows the frame times, from the tier's world cap down,
    /// then the tier's own steps. On by default; off draws at the tier's
    /// world cap. (Low Power Resolution folded into the tiers, D5.)
    #[serde(default = "yes")]
    pub auto_quality: bool,
    /// Distant terrain, Hard shadows and Scene softness are overrides on
    /// the tier (D7): choosing a tier sets them to its values
    /// ([`Settings::set_graphics_tier`]).
    #[serde(default)]
    pub terrain_lod: bool,
    /// Hard directional shadows from nearby soldiers, vehicles and scenery.
    #[serde(default = "yes")]
    pub hard_shadows: bool,
    #[serde(default)]
    pub scene_softness: bool,
    #[serde(default)]
    pub viewpoint: crate::viewpoint::Viewpoint,
    /// Issue #172: Windowed (maximized), Borderless or Exclusive fullscreen.
    /// The game launches fullscreen: a new profile starts Borderless, and so
    /// does a saved profile without the field (older than #172). Only a mode the
    /// player chose and saved (Windowed or Exclusive) is kept.
    /// Not part of Reset graphics: that never switches the display.
    #[serde(default = "borderless", with = "window_mode")]
    pub window_mode: ui::menu::WindowMode,
    /// The fullscreen kind the fullscreen key returns to from a window.
    #[serde(default = "borderless", with = "window_mode")]
    pub last_fullscreen: ui::menu::WindowMode,
    #[serde(default, deserialize_with = "keyboard_bindings")]
    pub keyboard_bindings: crate::kbm::Bindings,
    #[serde(default, deserialize_with = "controller_bindings")]
    pub controller_bindings: input::Mapping,
    #[serde(default)]
    pub keyboard_layouts: crate::control_layout::Layouts<crate::kbm::Trigger>,
    #[serde(default)]
    pub gamepad_layouts: crate::control_layout::Layouts<gilrs::Button>,
    #[serde(default)]
    pub flight_controls: input::FlightControls,
    /// Which icons the control prompts draw; Auto follows the device in use.
    #[serde(default, deserialize_with = "input_icons_or_auto")]
    pub input_icons: crate::input_icons::IconChoice,
    /// Map-relative population and reinforcement settings.
    #[serde(default = "hundred", deserialize_with = "bounded_team_pct")]
    pub team_size_pct: u32,
    #[serde(default = "hundred", deserialize_with = "percent_setting")]
    pub reinforcement_pct: u32,
    /// Issue #168: the LAN hosts last joined, newest first. DEV-PHASE,
    /// slated for removal at v1: no longer written; it only seeds this
    /// computer's `recent_games.ron` once (`netplay::recent`).
    #[serde(default)]
    pub recent_hosts: Vec<String>,
    /// Issue #194: the Splitscreen options, read from the host (P1) profile.
    /// A profile without the field, or with part of it, takes the defaults.
    #[serde(default)]
    pub splitscreen: SplitscreenSettings,
}

impl Settings {
    /// Bring a profile saved by an older build up to [`SETTINGS_VERSION`],
    /// once.
    pub fn migrate(&mut self) {
        if self.settings_version < 1 {
            self.migrate_dev_v0();
        }
        self.settings_version = self.settings_version.max(SETTINGS_VERSION);
    }

    /// DEV-PHASE MIGRATION, slated for removal before v1 (the maintainer
    /// drops every backward-compatibility path at v1). Settings version 0 to
    /// 1 (2026-11-14):
    /// - a keyboard table that is exactly the old stock one, with no infantry
    ///   layout of its own, takes the new stock table (vehicles and
    ///   starfighters keep their controls, `control_layout::fallback`);
    /// - mouse sensitivity moves to the new scale, where on foot it is
    ///   multiplied by `kbm::ON_FOOT_LOOK_SCALE`: the old default 1.0 stays
    ///   1.0 (and takes the new, faster on-foot default), and any value the
    ///   player chose, v, becomes v / 2.8 so it turns on foot as before. In a
    ///   vehicle or starfighter (factor 1.0) a chosen value turns 2.8 times
    ///   slower than it did.
    fn migrate_dev_v0(&mut self) {
        if self.keyboard_bindings == crate::kbm::Bindings::pc_default_v0()
            && self.keyboard_layouts.infantry.is_empty()
        {
            self.keyboard_bindings = crate::kbm::Bindings::pc_default();
        }
        if self.mouse_sensitivity != 1.0 {
            let (lo, hi) = crate::kbm::SENSITIVITY_RANGE;
            self.mouse_sensitivity =
                (self.mouse_sensitivity / crate::kbm::ON_FOOT_LOOK_SCALE as f32).clamp(lo, hi);
        }
    }

    /// Issue #172: F11 switches fullscreen before any binding sees it, so a
    /// profile that bound it would lose that action without a word. The
    /// legacy keyboard layout moves the action to a free default key
    /// ([`crate::kbm::Bindings::free_fullscreen_key`]); a context layout
    /// keeps F11 on disk, its editor shows the action unassigned and asks
    /// for a key before it saves. Both are reported here. Returns the
    /// contexts whose layout binds F11.
    pub fn free_fullscreen_key(&mut self) -> Vec<ui::menu::ControlContext> {
        use crate::kbm::FULLSCREEN_KEY;
        use ui::menu::ControlContext;
        if let Some(to) = self.keyboard_bindings.free_fullscreen_key() {
            eprintln!(
                "profile: {}; its keyboard action moved to {}",
                crate::kbm::f11_note(crate::kbm::MAC),
                crate::control_layout::keyboard_name(to)
            );
        }
        let bound: Vec<_> = ControlContext::ALL
            .into_iter()
            .filter(|&c| self.keyboard_layouts.get(c).contains(&FULLSCREEN_KEY))
            .collect();
        for c in &bound {
            eprintln!(
                "profile: {}; the {c:?} keyboard layout's F11 action is unassigned \
                 until it gets another key in Controls",
                crate::kbm::f11_note(crate::kbm::MAC)
            );
        }
        bound
    }

    pub fn reset_graphics(&mut self) {
        let defaults = Self::default();
        self.set_fov_scales(ui::menu::FovScales::default());
        self.viewpoint = defaults.viewpoint;
        self.fps_counter = defaults.fps_counter;
        self.network_meter = defaults.network_meter;
        self.auto_quality = defaults.auto_quality;
        self.colour_style = defaults.colour_style;
        self.set_graphics_tier(defaults.graphics_tier);
    }

    /// Choose a tier: its overrides (Hard shadows, Scene softness, Distant
    /// terrain) take its own values, so the row no longer reads Custom.
    pub fn set_graphics_tier(&mut self, tier: crate::graphics_tier::GraphicsTier) {
        let o = crate::graphics_tier::Overrides::of(tier);
        self.graphics_tier = tier;
        self.hard_shadows = o.hard_shadows;
        self.scene_softness = o.scene_softness;
        self.terrain_lod = o.terrain_lod;
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            assist_intensity: 1.0,
            difficulty: core::skill::Difficulty::default(),
            aim_assist: true,
            team_handicap_on: true,
            career_awards: true,
            fov_scale: 1.0,
            vehicle_fov_scale: 1.0,
            starfighter_fov_scale: 1.0,
            music_volume: 1.0,
            effects_volume: 1.0,
            dialogue_volume: 1.0,
            fps_counter: 0,
            network_meter: false,
            rumble_strength: 1.0,
            rumble_on_fire: false,
            mouse_sensitivity: MOUSE_SENSITIVITY_DEFAULT,
            pad_look_sensitivity: 1.0,
            invert_y: false,
            graphics_tier: Default::default(),
            colour_style: None,
            terrain_lod: false,
            hard_shadows: true,
            scene_softness: false,
            auto_quality: true,
            viewpoint: crate::viewpoint::Viewpoint::default(),
            // The maintainer, 2026-11-14: a new profile, and a first launch,
            // play fullscreen; the fullscreen key leaves it maximized.
            window_mode: ui::menu::WindowMode::Borderless,
            last_fullscreen: ui::menu::WindowMode::Borderless,
            keyboard_bindings: crate::kbm::Bindings::default(),
            controller_bindings: input::Mapping::default(),
            keyboard_layouts: Default::default(),
            gamepad_layouts: Default::default(),
            flight_controls: input::FlightControls::default(),
            input_icons: crate::input_icons::IconChoice::default(),
            team_size_pct: 100,
            reinforcement_pct: 100,
            recent_hosts: Vec::new(),
            splitscreen: SplitscreenSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Career {
    pub rounds: u32,
    pub wins: u32,
    pub kills: u32,
    pub deaths: u32,
    pub shots: u64,
    pub hits: u64,
    pub captures: u32,
    #[serde(default)]
    pub class_kills: std::collections::BTreeMap<String, u32>,
    /// BF2's points over every round (the Career Stats page, issue #50); a
    /// profile from before it starts at 0.
    #[serde(default)]
    pub points: i64,
    #[serde(default)]
    pub medals: core::sim::MedalCounts,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BattleStats {
    pub shots: u64,
    pub hits: u64,
    pub captures: u32,
    /// The round's points (`EventFeed::stats`).
    pub points: i32,
}

/// Where the game keeps what it writes (the profile, saves, logs, the playtest
/// snapshots of a packed build): `OPENBF_DATA_DIR` (the launcher sets it), else
/// the launcher's `openbf_data/` when the game runs from `openbf_data/game/`,
/// else `openbf_data/` beside the running game file, on every OS
/// (`extensions::profile::resolve_game_data_dir`). The first call also moves
/// what older builds wrote to `openbf_data/game/openbf_data/` into it.
pub fn data_dir() -> PathBuf {
    let exe = std::env::current_exe().ok();
    let env = std::env::var_os(extensions::profile::DATA_DIR_ENV);
    let dir = extensions::profile::resolve_game_data_dir(exe.as_deref(), env.as_deref());
    static MIGRATE: std::sync::Once = std::sync::Once::new();
    MIGRATE.call_once(|| {
        let report = extensions::profile::migrate_nested_data(&dir);
        if !report.is_empty() {
            let _ = extensions::profile::log_migration(&dir, &report);
            eprintln!(
                "profile: moved {} item(s) from the old game data folder into {} ({} kept aside, {} left)",
                report.moved,
                dir.display(),
                report.kept_aside.len(),
                report.failed.len()
            );
        }
    });
    dir
}

/// One Rise of the Empire save: the PS2 card's campaign file
/// (`ScriptCB_StartSaveCampaign`, `ifs_campaign_load` main.f15) holds the
/// campaign map's state, whose turn is the port's whole campaign
/// (`ifs_campaign_main` SaveState main.f6 pc 3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CampaignSave {
    pub name: String,
    /// The story turn it resumes (`1..=17`).
    pub turn: u8,
    /// Seconds since 1970 when written: the list's newest-first order
    /// (FUN_00189ec8 compares the files' dates).
    #[serde(default)]
    pub saved: u64,
}

/// OURS: the saves live with the profile that wrote them; the PS2 lists
/// every campaign file on the memory card (FUN_0018a300 reads all files of
/// type 3). trace: whether one card's saves are shared by its profiles.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CampaignProgress {
    /// Number of Rise of the Empire missions unlocked (`1..=18`).
    pub unlocked: u8,
    /// Bitmask of completed mission indices (`0..18`).
    pub completed_mask: u32,
    /// Whether the player has already been prompted for the Geonosis training mission.
    #[serde(default)]
    pub training_prompted: bool,
    #[serde(default)]
    pub saves: Vec<CampaignSave>,
}

impl Default for CampaignProgress {
    fn default() -> Self {
        Self {
            unlocked: 1,
            completed_mask: 0,
            training_prompted: false,
            saves: Vec::new(),
        }
    }
}

impl CampaignProgress {
    pub const MISSIONS: usize = ui::campaign::RISE_OF_THE_EMPIRE.len();

    pub fn unlocked_count(&self) -> usize {
        (self.unlocked as usize).clamp(1, Self::MISSIONS)
    }

    pub fn is_completed(&self, idx: usize) -> bool {
        idx < Self::MISSIONS && (self.completed_mask & (1u32 << idx)) != 0
    }

    pub fn record_victory(&mut self, idx: usize) {
        if idx >= Self::MISSIONS {
            return;
        }
        self.completed_mask |= 1u32 << idx;
        let next = (idx + 2).min(Self::MISSIONS) as u8;
        self.unlocked = self.unlocked.max(next).clamp(1, Self::MISSIONS as u8);
    }

    /// The saves in the list's order: `current` first, then the newest.
    pub fn save_list(&self, current: Option<&str>) -> Vec<&CampaignSave> {
        let mut order: Vec<&CampaignSave> = self.saves.iter().collect();
        order.sort_by_key(|s| (Some(s.name.as_str()) != current, std::cmp::Reverse(s.saved)));
        order
    }

    pub fn save_turn(&self, name: &str) -> Option<u8> {
        self.saves.iter().find(|s| s.name == name).map(|s| s.turn)
    }

    /// Write `turn` as `name`, replacing the save `replace` and any of the
    /// same name (`ScriptCB_StartSaveCampaign(filename1, filename2)`).
    pub fn write_save(&mut self, replace: Option<&str>, name: &str, turn: u8, saved: u64) {
        self.saves
            .retain(|s| Some(s.name.as_str()) != replace && !s.name.eq_ignore_ascii_case(name));
        self.saves.push(CampaignSave {
            name: name.to_owned(),
            turn: turn.clamp(1, Self::MISSIONS as u8 - 1),
            saved,
        });
        self.unlocked = self
            .unlocked
            .max(turn.saturating_add(1))
            .clamp(1, Self::MISSIONS as u8);
    }

    pub fn delete_save(&mut self, name: &str) -> bool {
        let before = self.saves.len();
        self.saves.retain(|s| s.name != name);
        self.saves.len() != before
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub settings: Settings,
    pub career: Career,
    #[serde(default)]
    pub campaign: CampaignProgress,
    /// The profile's folder under `galactic/`, when it is not the one its
    /// name gives: a rename keeps the old folder, and a new profile whose
    /// name's folder is taken gets a free one. Read it by
    /// [`Profile::gc_folder`]. The catalog keeps it in a file of its own
    /// (`store.rs`).
    #[serde(skip)]
    gc_folder: Option<String>,
    #[serde(skip)]
    slot: Option<store::Slot>,
    /// Issue #194: a splitscreen seat's profile ([`Store::bind`],
    /// [`Store::create_quiet`], [`Profile::into_seat`]). Without a catalog
    /// slot it saves nowhere: never to the `$OPENBF_PROFILE` dev file, which
    /// belongs to the host.
    #[serde(skip)]
    seat: bool,
}

/// The Galactic Conquest save folder a profile name gives: every character a
/// folder name might not hold becomes `_`.
pub fn gc_folder_key(name: &str) -> String {
    if name.is_empty() {
        return "default".into();
    }
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A loaded mouse sensitivity, kept on the menu's row: an out-of-range or
/// non-finite value (a hand edit, or a value saved before the 100 % scale)
/// can never turn the view many times too fast.
fn clamp_mouse_sensitivity(value: f32) -> f32 {
    let (lo, hi) = crate::kbm::SENSITIVITY_RANGE;
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        MOUSE_SENSITIVITY_DEFAULT
    }
}

impl Profile {
    /// The single-file dev override (`$OPENBF_PROFILE`), when set. Players'
    /// profiles live in the catalog ([`Store`]); there is no other single
    /// file.
    pub fn path() -> Option<PathBuf> {
        std::env::var_os("OPENBF_PROFILE").map(PathBuf::from)
    }

    /// Load the `$OPENBF_PROFILE` profile, or a fresh default one (also when
    /// the file is unreadable — a corrupt profile must never block play; it
    /// is backed up).
    pub fn load_or_default() -> Profile {
        Self::path().map_or_else(Profile::fresh, |p| Self::load_from(&p))
    }

    /// Load from an explicit file, with the same recovery as the default path.
    pub fn load_from(path: &Path) -> Profile {
        match std::fs::read_to_string(path) {
            Ok(txt) => match ron::from_str::<Profile>(&txt) {
                Ok(mut p) => {
                    p.normalize();
                    p
                }
                Err(e) => {
                    eprintln!(
                        "profile {} unreadable ({e}); starting fresh",
                        path.display()
                    );
                    let _ = std::fs::rename(path, path.with_extension("ron.bad"));
                    Profile::fresh()
                }
            },
            Err(_) => Profile::fresh(),
        }
    }

    fn normalize(&mut self) {
        self.settings.migrate();
        self.settings.mouse_sensitivity = clamp_mouse_sensitivity(self.settings.mouse_sensitivity);
        self.settings.set_fov_scales(self.settings.fov_scales());
        self.settings.free_fullscreen_key();
        self.settings.splitscreen.normalize();
        self.campaign.unlocked = self
            .campaign
            .unlocked
            .clamp(1, CampaignProgress::MISSIONS as u8);
    }

    fn fresh() -> Profile {
        Profile {
            name: std::env::var("USER").unwrap_or_else(|_| "player".into()),
            ..Default::default()
        }
    }

    /// Atomic save: to the profile's catalog slot, else to the
    /// `$OPENBF_PROFILE` dev file. A profile with neither (the shell's
    /// default before a profile is picked) has nowhere to go, so nothing is
    /// written.
    pub fn save(&self) -> Result<()> {
        self.save_with(Self::path().as_deref())
    }

    /// [`Profile::save`] with the dev override passed in.
    fn save_with(&self, dev: Option<&Path>) -> Result<()> {
        match (&self.slot, dev) {
            (Some(slot), _) => slot.save(self),
            (None, Some(path)) if !self.seat => self.save_to(path),
            (None, _) => Ok(()),
        }
    }

    /// The profile saves somewhere ([`Profile::save`] writes a file).
    pub fn persists(&self) -> bool {
        self.slot.is_some() || (!self.seat && Self::path().is_some())
    }

    /// The catalog id this profile saves to; `None` for one with no slot.
    /// Seats use it to refuse a profile another seat holds.
    pub fn id(&self) -> Option<u64> {
        self.slot.as_ref().map(|s| s.id())
    }

    /// The folder under `galactic/` holding this profile's Galactic Conquest
    /// saves. A rename does not change it.
    pub fn gc_folder(&self) -> String {
        self.gc_folder
            .clone()
            .unwrap_or_else(|| gc_folder_key(&self.name))
    }

    /// Rename this profile in the catalog and here. Everything else it holds
    /// stays. An error (a bad or taken name) changes nothing.
    pub fn rename(&mut self, name: &str) -> Result<()> {
        let slot = self.slot.as_ref().context("This profile is not saved")?;
        let (name, gc_folder) = slot.rename(name)?;
        self.name = name;
        self.gc_folder = gc_folder;
        Ok(())
    }

    /// Mark this profile as a splitscreen seat's: with no catalog slot it
    /// then saves nowhere, never to the `$OPENBF_PROFILE` dev file.
    pub fn into_seat(mut self) -> Self {
        self.seat = true;
        self
    }

    /// A splitscreen seat's profile ([`Profile::into_seat`]).
    pub fn is_seat(&self) -> bool {
        self.seat
    }

    /// Atomically save to an explicit file.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        write_ron(self, path)
    }

    /// Fold a finished (or abandoned) round's player stats into the career.
    pub fn record_round(
        &mut self,
        won: Option<bool>,
        kills: u32,
        deaths: u32,
        shots: u64,
        hits: u64,
        captures: u32,
    ) {
        self.career.rounds += 1;
        if won == Some(true) {
            self.career.wins += 1;
        }
        self.career.kills += kills;
        self.career.deaths += deaths;
        self.career.shots += shots;
        self.career.hits += hits;
        self.career.captures += captures;
    }
}

pub(crate) fn write_ron(value: &impl Serialize, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    }
    let txt = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())?;
    let tmp = path.with_extension("ron.tmp");
    std::fs::write(&tmp, txt).with_context(|| tmp.display().to_string())?;
    std::fs::rename(&tmp, path).with_context(|| path.display().to_string())?;
    Ok(())
}

fn bounded_team_pct<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    use serde::Deserialize;
    u32::deserialize(d).map(|n| n.clamp(10, ui::population::MAX_TEAM_PCT))
}

fn percent_setting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    u32::deserialize(d).map(|n| n.clamp(10, 500))
}

fn hundred() -> u32 {
    100
}

fn assist_intensity_setting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    f32::deserialize(d).map(clamp_assist_intensity)
}

pub fn clamp_assist_intensity(value: f32) -> f32 {
    if value.is_nan() {
        return 1.0;
    }
    value.clamp(0.0, 1.0)
}

fn pad_look_setting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    f32::deserialize(d).map(clamp_pad_look)
}

fn rumble_setting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    f32::deserialize(d).map(|v| ui::menu::RUMBLE_LEVELS[ui::menu::rumble_level(v)].0)
}

/// A look sensitivity held to its range; a broken value reads as 1.
pub fn clamp_pad_look(v: f32) -> f32 {
    let (lo, hi) = ui::menu::PAD_LOOK_SENSITIVITY_RANGE;
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A2: a profile with no catalog slot (the shell's default before a
    /// profile is picked, where F11 on the title screen used to save) writes
    /// no single-file `profile.ron` beside the game, and leaves one that is
    /// already there untouched.
    #[test]
    fn an_unslotted_profile_saves_nowhere_and_leaves_profile_ron_alone() {
        // `save_with(None)` is `save()` without the `OPENBF_PROFILE` dev
        // override, so the test holds in a shell that exports it.
        let legacy = data_dir().join("profile.ron");
        let blank = Profile::default();
        assert!(blank.slot.is_none());
        let _ = std::fs::remove_file(&legacy);
        blank.save_with(None).unwrap();
        assert!(
            !legacy.exists(),
            "a blank profile was written to {}",
            legacy.display()
        );
        std::fs::create_dir_all(data_dir()).unwrap();
        std::fs::write(&legacy, "(name: \"Tester\")").unwrap();
        blank.save_with(None).unwrap();
        let kept = std::fs::read_to_string(&legacy).unwrap();
        let _ = std::fs::remove_file(&legacy);
        assert_eq!(kept, "(name: \"Tester\")");
    }

    /// Issue #194 (B1): a seat's profile with no catalog slot never writes
    /// the `$OPENBF_PROFILE` dev file (the host's), and does not persist.
    #[test]
    fn a_slotless_seat_profile_never_writes_the_dev_file() {
        let dir = std::env::temp_dir().join(format!("openbf-seat-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dev.ron");
        let seat = Profile {
            name: "P2".into(),
            ..Default::default()
        }
        .into_seat();
        assert!(seat.id().is_none());
        seat.save_with(Some(&path)).unwrap();
        assert!(!path.exists(), "a seat profile wrote the dev file");
        std::fs::write(&path, "(name: \"Host\")").unwrap();
        seat.save_with(Some(&path)).unwrap();
        let kept = std::fs::read_to_string(&path).unwrap();
        assert!(!seat.persists());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept, "(name: \"Host\")");
    }

    /// Issue #194 (B1): `SETTING_SCOPES` names every `Settings` field
    /// exactly once, and nothing else.
    #[test]
    fn every_setting_has_one_scope() {
        let text = ron::to_string(&Settings::default()).unwrap();
        let ron::Value::Map(map) = ron::from_str::<ron::Value>(&text).unwrap() else {
            panic!("Settings did not serialize as a map");
        };
        let mut fields: Vec<String> = map
            .keys()
            .map(|k| match k {
                ron::Value::String(s) => s.clone(),
                other => panic!("unexpected key {other:?}"),
            })
            .collect();
        fields.sort();
        let mut listed: Vec<String> = SETTING_SCOPES.iter().map(|(n, _)| n.to_string()).collect();
        listed.sort();
        assert_eq!(listed, fields);
        assert_eq!(setting_scope("invert_y"), Some(SettingScope::Player));
        assert_eq!(setting_scope("difficulty"), Some(SettingScope::Host));
        assert_eq!(setting_scope("splitscreen"), Some(SettingScope::Host));
        assert_eq!(setting_scope("nope"), None);
    }

    /// Issue #194 (B1): `normalize` keeps any permutation and resets the
    /// rest to the identity; the default is written by hand.
    #[test]
    fn splitscreen_cells_normalise_to_a_permutation() {
        let d = SplitscreenSettings::default();
        assert!(d.name_tags);
        assert_eq!(d.cells, IDENTITY_CELLS);
        assert_eq!(
            d.two_player.layout(),
            crate::split_layout::TwoPlayer::SideBySide
        );
        assert_eq!(HudSize::Smaller.k(), 0.85);
        for bad in [[0, 0, 1, 2], [0, 1, 2, 4], [255; 4], [3, 3, 3, 3]] {
            let mut s = SplitscreenSettings { cells: bad, ..d };
            s.normalize();
            assert_eq!(s.cells, IDENTITY_CELLS, "{bad:?}");
        }
        let mut s = SplitscreenSettings {
            cells: [1, 3, 0, 2],
            ..d
        };
        s.normalize();
        assert_eq!(s.cells, [1, 3, 0, 2]);
        let mut s = SplitscreenSettings {
            two_player: TwoPlayerSplit::Unknown,
            hud_size: HudSize::Unknown,
            ..d
        };
        s.normalize();
        assert_eq!(s, d);
        // The dev single file normalises on load too.
        let p: Profile = ron::from_str("(name: \"X\", settings: (splitscreen: (cells: (1, 1, 1, 1))), career: (rounds: 0, wins: 0, kills: 0, deaths: 0, shots: 0, hits: 0, captures: 0))").unwrap();
        assert_eq!(p.settings.splitscreen.cells, [1, 1, 1, 1]);
        let dir = std::env::temp_dir().join(format!("openbf-split-norm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.ron");
        p.save_to(&path).unwrap();
        let back = Profile::load_from(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.settings.splitscreen.cells, IDENTITY_CELLS);
    }

    /// The dev override still saves the single file it names.
    #[test]
    fn the_dev_override_still_saves_its_own_file() {
        let dir = std::env::temp_dir().join(format!("openbf-dev-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dev.ron");
        let p = Profile {
            name: "dev".into(),
            ..Default::default()
        };
        p.save_with(Some(&path)).unwrap();
        let back = Profile::load_from(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.name, "dev");
    }

    #[test]
    fn render_options_use_legacy_defaults_and_survive_profile_roundtrips() {
        let old: Settings = ron::from_str("(assist_intensity: 0.7)").unwrap();
        assert!(!old.terrain_lod && !old.scene_softness);
        assert!(!Settings::default().terrain_lod && !Settings::default().scene_softness);
        assert!(old.hard_shadows && Settings::default().hard_shadows);
        for terrain_lod in [false, true] {
            for scene_softness in [false, true] {
                let settings = Settings {
                    terrain_lod,
                    scene_softness,
                    ..Default::default()
                };
                let back: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
                assert_eq!(
                    (back.terrain_lod, back.scene_softness),
                    (terrain_lod, scene_softness)
                );
            }
        }
        let mut settings = Settings {
            hard_shadows: false,
            ..Default::default()
        };
        let back: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
        assert!(!back.hard_shadows);
        settings.reset_graphics();
        assert!(settings.hard_shadows);
    }

    /// Issue #198: the tier saves by name, choosing one sets its overrides,
    /// a changed override reads Custom, and Reset restores Medium.
    #[test]
    fn graphics_tier_saves_sets_its_overrides_and_resets_to_medium() {
        use crate::graphics_tier::{is_custom, GraphicsTier};
        let old: Settings = ron::from_str("(assist_intensity: 0.7)").unwrap();
        assert_eq!(old.graphics_tier, GraphicsTier::Medium);
        assert_eq!(old.colour_style, None);
        let mut s = Settings::default();
        s.set_graphics_tier(GraphicsTier::Low);
        assert!(!s.hard_shadows && !is_custom(&s));
        let text = ron::to_string(&s).unwrap();
        assert!(text.contains("graphics_tier:Low"), "{text}");
        let back: Settings = ron::from_str(&text).unwrap();
        assert_eq!(back.graphics_tier, GraphicsTier::Low);
        s.hard_shadows = true;
        assert!(is_custom(&s));
        s.terrain_lod = true;
        s.scene_softness = true;
        s.reset_graphics();
        assert_eq!(s.graphics_tier, GraphicsTier::Medium);
        assert!(s.hard_shadows && !s.terrain_lod && !s.scene_softness && !is_custom(&s));
        // A profile from before the row lost Low Power Resolution still loads.
        let older: Settings = ron::from_str("(low_power_resolution: true)").unwrap();
        assert_eq!(older.graphics_tier, GraphicsTier::Medium);
    }

    #[test]
    fn an_older_profile_keeps_aggregate_stats_and_starts_with_no_class_kills() {
        let profile: Profile = ron::from_str(
            r#"(name:"legacy", settings:(assist_intensity:0.7),
                career:(rounds:3,wins:2,kills:12,deaths:5,shots:200,hits:80,captures:4))"#,
        )
        .unwrap();
        assert_eq!(
            profile.career,
            Career {
                rounds: 3,
                wins: 2,
                kills: 12,
                deaths: 5,
                shots: 200,
                hits: 80,
                captures: 4,
                class_kills: Default::default(),
                points: 0,
                medals: Default::default(),
            }
        );
        assert_eq!(profile.settings.assist_intensity, 0.7);
    }

    /// The input icon choice round-trips; a profile from before it, or one
    /// holding a choice this build does not know, loads as Auto and keeps
    /// its other settings.
    #[test]
    fn the_input_icon_choice_is_kept_and_never_costs_the_profile() {
        use crate::input_icons::IconChoice;
        let s = Settings {
            input_icons: IconChoice::XboxOriginal,
            ..Default::default()
        };
        let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.input_icons, IconChoice::XboxOriginal);
        let old: Settings = ron::from_str("(assist_intensity: 0.7)").unwrap();
        assert_eq!(old.input_icons, IconChoice::Auto);
        let newer: Settings =
            ron::from_str("(assist_intensity: 0.7, input_icons: SteamDeck)").unwrap();
        assert_eq!(newer.input_icons, IconChoice::Auto);
        assert_eq!(newer.assist_intensity, 0.7);
        // The removed dots set's names, should any profile or tool have saved them: Auto.
        for gone in ["GenericPad", "Generic"] {
            let old: Settings =
                ron::from_str(&format!("(assist_intensity: 0.7, input_icons: {gone})")).unwrap();
            assert_eq!(old.input_icons, IconChoice::Auto, "{gone}");
            assert_eq!(old.assist_intensity, 0.7, "{gone}");
        }
        // Any shape of value, and inside a whole profile as the game loads it.
        for value in ["Pad(1, \"x\")", "3", "[Ds4]", "\"Ds4\""] {
            let whole: Profile = ron::from_str(&format!(
                "(name: \"p\", settings: (assist_intensity: 0.7, input_icons: {value}),
                  career: (rounds: 0, wins: 0, kills: 0, deaths: 0, shots: 0, hits: 0, captures: 0))"
            ))
            .unwrap_or_else(|e| panic!("{value}: {e}"));
            assert_eq!(whole.settings.input_icons, IconChoice::Auto, "{value}");
            assert_eq!(whole.settings.assist_intensity, 0.7, "{value}");
        }
    }

    /// Issue #172: a legacy keyboard layout that bound F11 moves that action
    /// to a free default key on load and stays valid; others are untouched.
    #[test]
    fn a_legacy_f11_binding_moves_to_a_free_key() {
        use crate::kbm::{Bindings, FULLSCREEN_KEY};
        let mut s = Settings::default();
        assert!(s.free_fullscreen_key().is_empty());
        assert_eq!(s.keyboard_bindings, Bindings::default());
        let was = s.keyboard_bindings.table[0].0;
        s.keyboard_bindings.table[0].0 = FULLSCREEN_KEY;
        assert!(s.keyboard_bindings.is_valid());
        assert!(s.free_fullscreen_key().is_empty());
        assert_eq!(
            s.keyboard_bindings.table[0].0, was,
            "its own default was free"
        );
        assert!(s.keyboard_bindings.is_valid());
        assert!(!s
            .keyboard_bindings
            .table
            .iter()
            .any(|(t, _)| *t == FULLSCREEN_KEY));
    }

    /// The maintainer, 2026-11-14: a new profile plays fullscreen
    /// (Borderless), and F11 takes it back to Borderless after a window.
    #[test]
    fn a_new_profile_starts_fullscreen() {
        use ui::menu::WindowMode;
        let s = Settings::default();
        assert_eq!(s.window_mode, WindowMode::Borderless);
        assert_eq!(s.last_fullscreen, WindowMode::Borderless);
        assert_eq!(
            Profile::default().settings.window_mode,
            WindowMode::Borderless
        );
    }

    /// Issue #172: the display mode and the last fullscreen kind round-trip;
    /// a profile from before them launches fullscreen, a saved Windowed stays
    /// windowed, and a mode this build does not know costs nothing else.
    #[test]
    fn the_window_mode_round_trips_and_older_profiles_open_fullscreen() {
        use ui::menu::WindowMode;
        for mode in WindowMode::ALL {
            let s = Settings {
                window_mode: mode,
                last_fullscreen: WindowMode::Exclusive,
                ..Default::default()
            };
            let text = ron::to_string(&s).unwrap();
            let back: Settings = ron::from_str(&text).unwrap();
            assert_eq!(back.window_mode, mode, "{text}");
            assert_eq!(back.last_fullscreen, WindowMode::Exclusive);
        }
        let old: Settings = ron::from_str("(assist_intensity: 0.7)").unwrap();
        assert_eq!(old.window_mode, WindowMode::Borderless);
        assert_eq!(old.last_fullscreen, WindowMode::Borderless);
        assert_eq!(old.assist_intensity, 0.7);
        let named: Settings =
            ron::from_str("(assist_intensity: 0.7, window_mode: Borderless)").unwrap();
        assert_eq!(named.window_mode, WindowMode::Borderless);
        let chosen: Settings =
            ron::from_str("(assist_intensity: 0.7, window_mode: Windowed)").unwrap();
        assert_eq!(chosen.window_mode, WindowMode::Windowed);
        for value in ["Kiosk", "3", "\"Borderless\"", "Exclusive(0)"] {
            let newer: Settings =
                ron::from_str(&format!("(assist_intensity: 0.7, window_mode: {value})"))
                    .unwrap_or_else(|e| panic!("{value}: {e}"));
            assert_eq!(newer.window_mode, WindowMode::Borderless, "{value}");
            assert_eq!(newer.assist_intensity, 0.7, "{value}");
        }
        let mut reset = Settings {
            window_mode: WindowMode::Borderless,
            ..Default::default()
        };
        reset.reset_graphics();
        assert_eq!(reset.window_mode, WindowMode::Borderless);
    }

    /// Every name a profile may hold loads as the row it names today
    /// (the maintainer, 2026-10-28: Easy 14, Normal 17, Hard 20, Elite 20+extras):
    /// "easy" Easy, "normal" Normal, "hard" Hard, "elite" Elite (an "elite"
    /// saved before 2026-10-28 meant the 20+extras row and still does) and
    /// "legendary", that row's name for part of 2026-10-28, Elite too.
    #[test]
    fn every_saved_tier_name_loads_as_its_row() {
        use core::skill::Difficulty;
        let at = |name: &str| {
            ron::from_str::<Settings>(&format!("(assist_intensity: 1.0, difficulty: {name})"))
                .unwrap()
                .difficulty
        };
        assert_eq!(at("easy"), Difficulty::Easy);
        assert_eq!(at("normal"), Difficulty::Normal);
        assert_eq!(at("hard"), Difficulty::Hard);
        assert_eq!(at("elite"), Difficulty::Elite);
        assert_eq!(at("legendary"), Difficulty::Elite);
        assert_eq!(at("normal").base_skill(), 17);
        assert_eq!(at("elite").tier().err_cap, Some(0.9), "20+extras");
        let s = Settings {
            difficulty: Difficulty::Elite,
            ..Default::default()
        };
        let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.difficulty, Difficulty::Elite);
    }

    #[test]
    fn an_older_profile_reads_the_mouse_defaults() {
        let s: Settings = ron::from_str("(assist_intensity: 0.5, fov_scale: 1.1)").unwrap();
        assert_eq!((s.mouse_sensitivity, s.invert_y), (1.0, false));
        assert_eq!(s.assist_intensity, 0.5);
        assert_eq!(s.keyboard_bindings, crate::kbm::Bindings::default());
        assert_eq!(s.controller_bindings, input::Mapping::default());
    }

    /// `settings` as a build from before [`SETTINGS_VERSION`] saved it, read
    /// back as the game loads a profile.
    fn saved_by_an_older_build(settings: Settings) -> Profile {
        let profile = Profile {
            name: "p".into(),
            settings,
            ..Default::default()
        };
        let text = ron::to_string(&profile).unwrap();
        let old = text.replacen("settings_version:1,", "", 1);
        assert_ne!(old, text, "the fixture drops the version");
        let mut loaded: Profile = ron::from_str(&old).unwrap();
        assert_eq!(loaded.settings.settings_version, 0);
        loaded.normalize();
        loaded
    }

    fn old_stock() -> Settings {
        Settings {
            keyboard_bindings: crate::kbm::Bindings::pc_default_v0(),
            mouse_sensitivity: 1.0,
            ..Default::default()
        }
    }

    /// 2026-11-14: a profile that kept the old stock keyboard and the old
    /// 1.0 sensitivity takes the new defaults once (1.0 now reads 100 % and
    /// turns on foot as 2.8 did), and keeps them.
    #[test]
    fn an_untouched_older_profile_takes_the_new_keyboard_and_mouse_defaults() {
        use crate::kbm::Bindings;
        let p = saved_by_an_older_build(old_stock());
        assert_eq!(p.settings.keyboard_bindings, Bindings::pc_default());
        assert_eq!(p.settings.mouse_sensitivity, 1.0);
        assert_eq!(p.settings.settings_version, SETTINGS_VERSION);
        assert_eq!(p.settings, Settings::default());
        // Saved now, it round-trips and never migrates again.
        let text = ron::to_string(&p).unwrap();
        let mut again: Profile = ron::from_str(&text).unwrap();
        again.normalize();
        assert_eq!(again, p);
        // A version-1 player's choice is never rescaled again.
        let mut chosen = p.clone();
        chosen.settings.mouse_sensitivity = 0.5;
        let mut back: Profile = ron::from_str(&ron::to_string(&chosen).unwrap()).unwrap();
        back.normalize();
        assert_eq!(back.settings.mouse_sensitivity, 0.5);
    }

    /// 2026-11-14: a remapped keyboard or a layout of his own stays exactly as
    /// saved, the old table's shape stays valid, and a sensitivity he set
    /// keeps its on-foot feel on the new scale (v / 2.8).
    #[test]
    fn a_customised_older_profile_keeps_its_controls() {
        use crate::kbm::{Bindings, Trigger};
        use winit::keyboard::KeyCode;
        let mut remapped = old_stock();
        assert!(remapped
            .keyboard_bindings
            .remap(0, Trigger::Key(KeyCode::KeyP)));
        assert!(remapped.keyboard_bindings.is_valid());
        remapped.mouse_sensitivity = 1.7;
        let p = saved_by_an_older_build(remapped.clone());
        assert_eq!(p.settings.keyboard_bindings, remapped.keyboard_bindings);
        let feel = |v: f32| f64::from(v) * crate::kbm::ON_FOOT_LOOK_SCALE;
        assert!((feel(p.settings.mouse_sensitivity) - 1.7).abs() < 1e-5);
        // The stock table with a vehicle layout of its own still migrates;
        // the vehicle layout is kept.
        let mut vehicle = old_stock();
        let layout: Vec<_> = crate::control_layout::keyboard_defaults(
            ui::menu::ControlContext::Vehicle,
            &Bindings::pc_default_v0(),
        )
        .into_iter()
        .flatten()
        .collect();
        vehicle
            .keyboard_layouts
            .set(ui::menu::ControlContext::Vehicle, layout.clone());
        let p = saved_by_an_older_build(vehicle);
        assert_eq!(p.settings.keyboard_bindings, Bindings::pc_default());
        assert_eq!(p.settings.keyboard_layouts.vehicle, layout);
    }

    /// 2026-11-14: the playtester's own profile (the old stock table, his
    /// infantry layout with the thumb buttons, 2.8): his layout and table load
    /// as saved, his 2.8 reads 1.0 (100 %) with the same on-foot feel, and his
    /// vehicles keep the old table.
    #[test]
    fn the_playtesters_profile_is_untouched() {
        use crate::control_layout as layout;
        use crate::kbm::{Bindings, Trigger};
        use ui::menu::ControlContext;
        use winit::event::MouseButton as M;
        use winit::keyboard::KeyCode as K;
        use Trigger::{Key, Mouse};
        let infantry = vec![
            Key(K::KeyW),
            Key(K::KeyS),
            Key(K::KeyA),
            Key(K::KeyD),
            Mouse(M::Left),
            Mouse(M::Back),
            Mouse(M::Right),
            Key(K::Space),
            Key(K::ControlLeft),
            Key(K::ShiftLeft),
            Key(K::KeyR),
            Key(K::KeyE),
            Trigger::WheelDown,
            Mouse(M::Forward),
            Key(K::ArrowUp),
            Key(K::ArrowDown),
            Key(K::ArrowLeft),
            Key(K::ArrowRight),
            Key(K::KeyV),
        ];
        let mut his = Settings {
            keyboard_bindings: Bindings::pc_default_v0(),
            mouse_sensitivity: 2.8,
            ..Default::default()
        };
        his.keyboard_layouts
            .set(ControlContext::Infantry, infantry.clone());
        let p = saved_by_an_older_build(his.clone());
        his.settings_version = SETTINGS_VERSION;
        his.mouse_sensitivity = 1.0;
        assert_eq!(p.settings, his);
        let s = &p.settings;
        assert!(layout::keyboard(ControlContext::Infantry, &s.keyboard_layouts.infantry).is_some());
        for context in [ControlContext::Vehicle, ControlContext::Starfighter] {
            assert_eq!(
                layout::fallback(Some(context), &s.keyboard_bindings),
                Bindings::pc_default_v0()
            );
        }
        // The new infantry default is his layout with Middle mouse and G in
        // place of the thumb buttons, so it works on any mouse.
        let stock: Vec<_> =
            layout::keyboard_defaults(ControlContext::Infantry, &Bindings::default())
                .into_iter()
                .flatten()
                .collect();
        let mut want = infantry.clone();
        want[5] = Mouse(M::Middle);
        want[13] = Key(K::KeyG);
        assert_eq!(stock, want);
    }

    /// Issue #225: a profile saved before the General Controls page existed
    /// (both pre-Jedi/Turret and v0.4.1 RON with saved keyboard and gamepad
    /// layouts and no `general` field) still loads, keeps every saved key and
    /// button, and answers hero offers in each saved context.
    #[test]
    fn an_old_saved_profile_without_general_controls_loads_and_keeps_its_keys() {
        use crate::control_layout as layout;
        use crate::kbm::Trigger;
        use core::sim::buttons as b;
        use gilrs::Button;
        use ui::menu::ControlContext::{Infantry, Jedi, Starfighter, Turret, Vehicle};
        use winit::keyboard::KeyCode as K;

        let kb_ctx = |ctx| -> Vec<Trigger> {
            layout::keyboard_defaults(ctx, &crate::kbm::Bindings::default())
                .into_iter()
                .flatten()
                .collect()
        };
        let pad_ctx = |ctx| -> Vec<Button> {
            layout::gamepad_defaults(ctx, &input::Mapping::default())
                .into_iter()
                .flatten()
                .collect()
        };
        let mut inf = kb_ctx(Infantry);
        inf[5] = Trigger::Mouse(winit::event::MouseButton::Back);
        let mut jedi = kb_ctx(Jedi);
        jedi.swap(4, 5);
        let mut veh = kb_ctx(Vehicle);
        veh[4] = Trigger::Key(K::KeyF);
        let mut tur = kb_ctx(Turret);
        tur.swap(2, 3);
        let mut pad_inf = pad_ctx(Infantry);
        pad_inf.swap(0, 1);
        let mut pad_veh = pad_ctx(Vehicle);
        pad_veh.swap(0, 1);

        // Full v0.4.1 Profile RON without `general` in either layout table.
        let mut v041 = Profile {
            name: "Legacy".into(),
            ..Default::default()
        };
        v041.settings.keyboard_layouts.set(Infantry, inf.clone());
        v041.settings.keyboard_layouts.set(Jedi, jedi.clone());
        v041.settings.keyboard_layouts.set(Vehicle, veh.clone());
        v041.settings.keyboard_layouts.set(Turret, tur.clone());
        v041.settings.gamepad_layouts.set(Infantry, pad_inf.clone());
        v041.settings.gamepad_layouts.set(Vehicle, pad_veh.clone());
        let saved = ron::to_string(&v041).unwrap();
        assert!(!saved.contains("general"));
        let mut loaded: Profile = ron::from_str(&saved).expect("v0.4.1 profile RON loads");
        loaded.normalize();
        assert!(loaded.settings.keyboard_layouts.general.is_empty());
        assert!(loaded.settings.gamepad_layouts.general.is_empty());
        assert_eq!(loaded.settings.keyboard_layouts.infantry, inf);
        assert_eq!(loaded.settings.keyboard_layouts.jedi, jedi);
        assert_eq!(loaded.settings.keyboard_layouts.vehicle, veh);
        assert_eq!(loaded.settings.keyboard_layouts.turret, tur);
        assert_eq!(loaded.settings.gamepad_layouts.infantry, pad_inf);
        assert_eq!(loaded.settings.gamepad_layouts.vehicle, pad_veh);
        assert_eq!(
            layout::scoreboard_key(&loaded.settings),
            crate::kbm::SCOREBOARD_KEY
        );
        for ctx in [Infantry, Jedi, Vehicle, Starfighter, Turret] {
            let active = layout::context_bindings(Some(ctx), &loaded.settings);
            assert!(active
                .table
                .iter()
                .any(|&(t, bind)| t == Trigger::Key(K::F1) && bind.bits & b::HERO_ACCEPT != 0));
            assert!(active
                .table
                .iter()
                .any(|&(t, bind)| t == Trigger::Key(K::F2) && bind.bits & b::HERO_DECLINE != 0));
        }
        for ctx in [Infantry, Jedi, Vehicle, Turret] {
            let mapped = layout::context_gamepad(ctx, &loaded.settings).expect("pad layout");
            assert!(mapped
                .table
                .iter()
                .any(|&(btn, bits)| btn == Button::DPadLeft && bits & b::HERO_ACCEPT != 0));
            assert!(mapped
                .table
                .iter()
                .any(|&(btn, bits)| btn == Button::DPadRight && bits & b::HERO_DECLINE != 0));
        }

        // Pre-Jedi/Turret Settings RON (only infantry, vehicle, starfighter).
        let raw_pre_jedi = format!(
            "(\
                settings_version: 1, \
                keyboard_layouts: (infantry: {}, vehicle: {}, starfighter: []), \
                gamepad_layouts: (infantry: {}, vehicle: {}, starfighter: [])\
            )",
            ron::to_string(&inf).unwrap(),
            ron::to_string(&veh).unwrap(),
            ron::to_string(&pad_inf).unwrap(),
            ron::to_string(&pad_veh).unwrap(),
        );
        let mut old: Settings = ron::from_str(&raw_pre_jedi).expect("pre-jedi settings RON loads");
        old.migrate();
        assert!(old.keyboard_layouts.general.is_empty());
        assert!(old.gamepad_layouts.general.is_empty());
        assert_eq!(old.keyboard_layouts.infantry, inf);
        assert_eq!(old.gamepad_layouts.vehicle, pad_veh);
    }

    #[test]
    fn career_awards_default_on_and_an_off_profile_keeps_its_medals() {
        let settings: Settings = ron::from_str("(assist_intensity: 1.0)").unwrap();
        assert!(settings.career_awards);

        let mut profile = Profile::default();
        profile.settings.career_awards = false;
        profile.career.medals[1] = 64;
        let saved = ron::to_string(&profile).unwrap();
        assert_eq!(ron::from_str::<Profile>(&saved).unwrap(), profile);
    }

    #[test]
    fn rc_flight_controls_round_trip_and_old_settings_choose_classic() {
        use input::FlightControls;
        let mut settings: Settings = ron::from_str("(assist_intensity: 0.5)").unwrap();
        assert_eq!(settings.flight_controls, FlightControls::Classic);
        settings.flight_controls = FlightControls::RcMode2;
        let profile = Profile {
            settings,
            ..Default::default()
        };
        let saved = ron::to_string(&profile).unwrap();
        assert_eq!(ron::from_str::<Profile>(&saved).unwrap(), profile);
    }

    #[test]
    fn remapped_controls_survive_serialization() {
        let mut settings = Settings::default();
        settings
            .keyboard_bindings
            .remap(0, crate::kbm::Trigger::Key(winit::keyboard::KeyCode::KeyP));
        settings.controller_bindings.remap(0, gilrs::Button::West);
        let encoded = ron::to_string(&settings).unwrap();
        let decoded: Settings = ron::from_str(&encoded).unwrap();
        assert_eq!(decoded, settings);
        assert_ne!(decoded.keyboard_bindings, crate::kbm::Bindings::default());
        assert_ne!(decoded.controller_bindings, input::Mapping::default());
    }

    #[test]
    fn malformed_binding_fields_preserve_progress_settings_and_the_other_device() {
        let mut original = Profile {
            name: "retained player".into(),
            ..Default::default()
        };
        original.record_round(Some(true), 12, 3, 240, 90, 2);
        original.settings.mouse_sensitivity = 1.7;
        original.settings.invert_y = true;
        original
            .settings
            .keyboard_bindings
            .remap(0, crate::kbm::Trigger::Key(winit::keyboard::KeyCode::KeyP));
        original
            .settings
            .controller_bindings
            .remap(0, gilrs::Button::West);
        let saved = ron::to_string(&original).unwrap();
        for (field, value) in [
            (
                "keyboard_bindings",
                ron::to_string(&original.settings.keyboard_bindings).unwrap(),
            ),
            (
                "controller_bindings",
                ron::to_string(&original.settings.controller_bindings).unwrap(),
            ),
        ] {
            let mut expected = original.clone();
            if field == "keyboard_bindings" {
                expected.settings.keyboard_bindings = Default::default();
            } else {
                expected.settings.controller_bindings = Default::default();
            }
            for bad in [
                "false",
                "(table:false)",
                "(table:[])",
                "(table:[(NoSuchControl,0)])",
            ] {
                let damaged =
                    saved.replacen(&format!("{field}:{value}"), &format!("{field}:{bad}"), 1);
                assert_ne!(damaged, saved, "fixture did not replace {field}");
                let repaired: Profile = ron::from_str(&damaged).unwrap();
                assert_eq!(repaired, expected, "{field}: {bad}");
            }
        }
    }

    #[test]
    fn invalid_saved_controller_actions_and_conflicts_restore_only_that_layout() {
        let valid = input::Mapping::default();
        let mut duplicate = valid.clone();
        duplicate.table[1].0 = duplicate.table[0].0;
        let mut unknown_action = valid.clone();
        unknown_action.table[0].1 |= core::sim::buttons::RESPAWN;
        let mut repeated_action = valid.clone();
        repeated_action.table[1].1 = repeated_action.table[0].1;
        let mut unknown_button = valid.clone();
        unknown_button.table[0].0 = gilrs::Button::Unknown;
        let mut reserved = valid.clone();
        reserved.table[0].0 = gilrs::Button::Start;
        for mapping in [
            duplicate,
            unknown_action,
            repeated_action,
            unknown_button,
            reserved,
        ] {
            let mut settings = Settings::default();
            settings
                .keyboard_bindings
                .remap(0, crate::kbm::Trigger::Key(winit::keyboard::KeyCode::KeyP));
            settings.controller_bindings = mapping;
            let loaded: Settings = ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
            assert_eq!(loaded.controller_bindings, valid);
            assert_eq!(loaded.keyboard_bindings, settings.keyboard_bindings);
        }
    }

    #[test]
    fn reserved_saved_controls_repair_only_their_layout_and_preserve_career() {
        let mut profile = Profile::default();
        profile.record_round(Some(true), 12, 3, 240, 90, 2);
        profile
            .settings
            .keyboard_bindings
            .remap(0, crate::kbm::Trigger::Key(winit::keyboard::KeyCode::KeyP));
        profile
            .settings
            .controller_bindings
            .remap(0, gilrs::Button::West);
        for keyboard in [false, true] {
            let mut bad = profile.clone();
            let mut expected = profile.clone();
            if keyboard {
                bad.settings.keyboard_bindings.table[0].0 =
                    crate::kbm::Trigger::Key(winit::keyboard::KeyCode::Escape);
                expected.settings.keyboard_bindings = Default::default();
            } else {
                bad.settings.controller_bindings.table[0].0 = gilrs::Button::Start;
                expected.settings.controller_bindings = Default::default();
            }
            let repaired: Profile = ron::from_str(&ron::to_string(&bad).unwrap()).unwrap();
            assert_eq!(repaired, expected);
        }
    }

    #[test]
    fn round_trips_and_survives_corruption() {
        let dir = std::env::temp_dir().join(format!("openbf-profile-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("profile.ron");
        let mut p = Profile::load_from(&path);
        assert_eq!(p.career, Career::default());
        p.settings.assist_intensity = 0.7;
        p.record_round(Some(true), 12, 3, 240, 90, 2);
        p.career.class_kills.insert("all_inf_officer".into(), 7);
        p.career.class_kills.insert("all_inf_wookiee".into(), 5);
        p.career.medals[4] = 32;
        p.settings.career_awards = false;
        p.save_to(&path).expect("save");
        let back = Profile::load_from(&path);
        assert_eq!(back, p);
        assert_eq!(back.career.wins, 1);
        // Corrupt file → fresh profile, original kept as .bad.
        std::fs::write(&path, "(not ron").unwrap();
        let fresh = Profile::load_from(&path);
        assert_eq!(fresh.career, Career::default());
        assert!(path.with_extension("ron.bad").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_profile_saved_with_the_removed_last_battle_fields_still_loads() {
        let serialized = ron::to_string(&super::Settings::default()).unwrap();
        assert!(serialized.ends_with(')'));
        let old = format!(
            "{},last_map:Some(\"tat2\"),last_mode:Some(\"con\"),last_teams:Some((\"cis\",\"rep\")))",
            serialized[..serialized.len() - 1].trim_end_matches(',')
        );
        let loaded: super::Settings = ron::from_str(&old).unwrap();
        assert_eq!(loaded, super::Settings::default());
        assert!(!ron::to_string(&loaded).unwrap().contains("last_map"));
    }
    /// Issue #168: the recent LAN hosts and the player name survive a save
    /// and a load; a profile from before them loads with none.
    #[test]
    fn recent_hosts_and_the_player_name_persist() {
        let dir = std::env::temp_dir().join(format!("openbf_recent_{}", std::process::id()));
        let path = dir.join("profile.ron");
        let mut p = Profile {
            name: "Ann".into(),
            ..Default::default()
        };
        p.settings.recent_hosts = vec!["studio-pc:40000".into(), "10.0.0.2".into()];
        p.save_to(&path).unwrap();
        let back = Profile::load_from(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back.name, "Ann");
        assert_eq!(back.settings.recent_hosts, ["studio-pc:40000", "10.0.0.2"]);
        let old: Settings = ron::from_str("(assist_intensity: 0.5)").unwrap();
        assert!(old.recent_hosts.is_empty());
    }

    #[test]
    fn campaign_progress_unlocks_sequentially_and_defaults_for_old_profiles() {
        let mut p = Profile::default();
        assert_eq!(p.campaign.unlocked_count(), 1);
        assert!(!p.campaign.is_completed(0));
        p.campaign.record_victory(0);
        assert_eq!(p.campaign.unlocked_count(), 2);
        assert!(p.campaign.is_completed(0));
        p.campaign.record_victory(17);
        assert_eq!(p.campaign.unlocked_count(), 18);
        assert!(p.campaign.is_completed(17));

        let saved = ron::to_string(&p).unwrap();
        let back: Profile = ron::from_str(&saved).unwrap();
        assert_eq!(back.campaign, p.campaign);

        // Older profiles without `campaign:` default cleanly to mission 1 unlocked.
        let legacy: Profile = ron::from_str("(name:\"Legacy\",settings:(assist_intensity:0.5),career:(rounds:1,wins:1,kills:2,deaths:1,shots:10,hits:4,captures:1))").unwrap();
        assert_eq!(legacy.campaign, CampaignProgress::default());
    }
}
