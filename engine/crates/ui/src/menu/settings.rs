//! Shared Options page tree and the frame-rate overlay.

use super::{FovKind, PausePage, Row};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlContext {
    /// Controls shared across all five gameplay contexts (issue #225).
    General,
    Infantry,
    /// A soldier with a lightsaber in hand (issue #225; the PC BF2 controls
    /// screen has its own Jedi tab).
    Jedi,
    Vehicle,
    Starfighter,
    /// A building turret or a vehicle's gunner seat (the PC BF2 controls
    /// screen's Turret tab).
    Turret,
}

impl ControlContext {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Infantry,
        Self::Jedi,
        Self::Vehicle,
        Self::Starfighter,
        Self::Turret,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General Controls",
            Self::Infantry => "Infantry Controls",
            Self::Jedi => "Jedi Controls",
            Self::Vehicle => "Vehicle Controls",
            Self::Starfighter => "Starfighter Controls",
            Self::Turret => "Turret Controls",
        }
    }
}

use egui::{Align2, Color32};
use ControlContext::{General, Infantry, Jedi, Starfighter, Turret, Vehicle};

/// The options pages available in the main menu and in a battle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    Game,
    Audio,
    Graphics,
    Controls,
    KeyboardMouse,
    Gamepad,
    /// Issue #194: the Splitscreen options (the host's profile), in a split
    /// match's Options and from the Splitscreen mode list
    /// ([`super::MenuModel::split`]). Its rows follow the seated players
    /// ([`super::rows`]).
    Splitscreen,
}

impl SettingsPage {
    pub const CATEGORIES: [Self; 4] = [Self::Game, Self::Audio, Self::Graphics, Self::Controls];

    pub fn title(self) -> &'static str {
        match self {
            Self::Game => "Game Options",
            Self::Audio => "Audio Options",
            Self::Graphics => "Graphics Options",
            Self::Controls => "Controls",
            Self::KeyboardMouse => "Keyboard / Mouse",
            Self::Gamepad => "Gamepad",
            Self::Splitscreen => "Splitscreen Options",
        }
    }

    pub(super) fn rows(self) -> &'static [Row] {
        use Row::*;
        match self {
            Self::Game => &[
                Difficulty,
                AiCap,
                Reinforcements,
                CareerAwards,
                Cheats,
                PlayerName,
            ],
            Self::Audio => &[Music, EffectsVolume, DialogueVolume],
            Self::Graphics => &[
                WindowMode,
                Viewpoint,
                Fov(FovKind::OnFoot),
                Fov(FovKind::Vehicle),
                Fov(FovKind::Starfighter),
                GraphicsQuality,
                AutoQuality,
                TerrainLod,
                HardShadows,
                SceneSoftness,
                FpsCounter,
                NetworkMeter,
                ResetGraphics,
            ],
            Self::Controls => &[Settings(Self::KeyboardMouse), Settings(Self::Gamepad)],
            Self::KeyboardMouse => &[
                MouseSensitivity,
                Assist,
                InvertY,
                EditBindings(General),
                EditBindings(Infantry),
                EditBindings(Jedi),
                EditBindings(Vehicle),
                EditBindings(Starfighter),
                EditBindings(Turret),
            ],
            Self::Gamepad => &[
                Assist,
                PadLookSensitivity,
                FlightControls,
                Rumble,
                RumbleOnFire,
                InputIcons,
                EditBindings(General),
                EditBindings(Infantry),
                EditBindings(Jedi),
                EditBindings(Vehicle),
                EditBindings(Starfighter),
                EditBindings(Turret),
            ],
            // Built from the model's seats (`super::split_rows`).
            Self::Splitscreen => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FpsCounter {
    #[default]
    Off,
    On,
}

impl FpsCounter {
    pub fn from_index(index: u8) -> Self {
        match index {
            1 => Self::On,
            _ => Self::Off,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::On => "On",
        }
    }

    pub(super) fn toggled(self) -> Self {
        match self {
            Self::Off => Self::On,
            Self::On => Self::Off,
        }
    }
}

/// Issue #172: how the game window fills the display (Graphics Options'
/// Display mode, and the OS's fullscreen key: F11, or Control+Command+F on
/// macOS). The profile stores it; the game applies it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowMode {
    /// A normal window (it opens maximized).
    #[default]
    Windowed,
    /// A borderless window over the whole monitor at the desktop's resolution.
    Borderless,
    /// The monitor's own video mode at its native size (not on Wayland).
    Exclusive,
}

impl WindowMode {
    pub const ALL: [Self; 3] = [Self::Windowed, Self::Borderless, Self::Exclusive];

    pub fn label(self) -> &'static str {
        match self {
            Self::Windowed => "Windowed",
            Self::Borderless => "Fullscreen",
            Self::Exclusive => "Exclusive",
        }
    }

    pub fn is_fullscreen(self) -> bool {
        self != Self::Windowed
    }

    /// The Display mode row's step: on (+1) or back (-1), wrapping, past
    /// Exclusive where the display cannot do it.
    pub fn cycled(self, dir: i32, exclusive_available: bool) -> Self {
        let n = Self::ALL.len() as i32;
        let mut i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as i32;
        let step = if dir < 0 { -1 } else { 1 };
        loop {
            i = (i + step).rem_euclid(n);
            let next = Self::ALL[i as usize];
            if next != Self::Exclusive || exclusive_available {
                return next;
            }
        }
    }

    /// The fullscreen key: a window goes to the last fullscreen kind, any
    /// fullscreen back to a window.
    pub fn toggled(self, last_fullscreen: Self) -> Self {
        match (self, last_fullscreen) {
            (Self::Windowed, Self::Exclusive) => Self::Exclusive,
            (Self::Windowed, _) => Self::Borderless,
            _ => Self::Windowed,
        }
    }
}

/// [ours] Feedback presets, from disabled through the original strength.
pub const RUMBLE_LEVELS: [(f32, &str); 4] =
    [(0.0, "Off"), (0.33, "Low"), (0.67, "Medium"), (1.0, "High")];

pub fn rumble_level(strength: f32) -> usize {
    (strength.clamp(0.0, 1.0) * 3.0).round() as usize
}

/// An optional top-left counter, in display coordinates and outside the sim.
pub fn draw_fps_counter(ctx: &egui::Context, mode: FpsCounter, seconds: f32) {
    draw_fps_counter_note(ctx, mode, seconds, None);
}

/// [`draw_fps_counter`] with a note after the rate, such as the automatic
/// quality's render scale ("60 FPS · res 85%").
pub fn draw_fps_counter_note(
    ctx: &egui::Context,
    mode: FpsCounter,
    seconds: f32,
    note: Option<&str>,
) {
    if mode == FpsCounter::Off || !seconds.is_finite() || seconds <= 0.0 {
        return;
    }
    let rate = format!("{:.0} FPS", seconds.recip());
    let text = crate::typography::egui_text(
        ctx,
        &crate::typography::READOUT,
        crate::typography::tint::HELP,
        &match note {
            Some(n) => format!("{rate} · {n}"),
            None => rate,
        },
    );
    egui::Area::new(egui::Id::new("fps_counter"))
        .interactable(false)
        .anchor(Align2::LEFT_TOP, egui::vec2(8.0, 8.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(180))
                .inner_margin(egui::Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
                });
        });
}

impl PausePage {
    /// Back returns to the containing page and restores its selection.
    pub fn parent(self) -> Option<(Self, Row)> {
        let (page, row) = match self {
            Self::Main => return None,
            Self::Options => (Self::Main, Row::Options),
            Self::Settings(SettingsPage::KeyboardMouse | SettingsPage::Gamepad) => {
                let Self::Settings(device) = self else {
                    unreachable!()
                };
                (
                    Self::Settings(SettingsPage::Controls),
                    Row::Settings(device),
                )
            }
            Self::Settings(category) => (Self::Options, Row::Settings(category)),
            Self::Cheats => (Self::Settings(SettingsPage::Game), Row::Cheats),
        };
        Some((page, row))
    }
}
