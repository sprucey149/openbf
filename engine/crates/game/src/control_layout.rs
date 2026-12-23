//! Action bindings for the five gameplay contexts. The legacy layouts remain
//! the fallback for older profiles and for the separate spawn screen controls.

use crate::kbm::{Bind, Bindings, Trigger};
use core::sim::buttons as b;
use gilrs::Button;
use serde::{Deserialize, Serialize};
use ui::input_icons::IconSet;
use ui::menu::ControlContext;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layouts<T> {
    pub infantry: Vec<T>,
    /// Issue #225: empty (a profile from before it, or never edited) plays
    /// the infantry controls ([`context_bindings`]).
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub jedi: Vec<T>,
    pub vehicle: Vec<T>,
    pub starfighter: Vec<T>,
    /// Empty (a profile from before it, or never edited) plays the vehicle
    /// controls ([`context_bindings`]).
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub turret: Vec<T>,
}

impl<T> Default for Layouts<T> {
    fn default() -> Self {
        Self {
            infantry: Vec::new(),
            jedi: Vec::new(),
            vehicle: Vec::new(),
            starfighter: Vec::new(),
            turret: Vec::new(),
        }
    }
}

impl<T> Layouts<T> {
    pub fn get(&self, context: ControlContext) -> &[T] {
        match context {
            ControlContext::Infantry => &self.infantry,
            ControlContext::Jedi => &self.jedi,
            ControlContext::Vehicle => &self.vehicle,
            ControlContext::Starfighter => &self.starfighter,
            ControlContext::Turret => &self.turret,
        }
    }

    pub fn set(&mut self, context: ControlContext, layout: Vec<T>) {
        *match context {
            ControlContext::Infantry => &mut self.infantry,
            ControlContext::Jedi => &mut self.jedi,
            ControlContext::Vehicle => &mut self.vehicle,
            ControlContext::Starfighter => &mut self.starfighter,
            ControlContext::Turret => &mut self.turret,
        } = layout;
    }
}

#[derive(Clone, Copy)]
pub struct Action {
    pub name: &'static str,
    pub bind: Bind,
}

const fn action(name: &'static str, bits: u32) -> Action {
    Action {
        name,
        bind: Bind { bits, walk: (0, 0) },
    }
}

const fn direction(name: &'static str, x: i8, y: i8) -> Action {
    Action {
        name,
        bind: Bind {
            bits: 0,
            walk: (x, y),
        },
    }
}

const FIRE: Action = action("Fire", b::FIRE);
const SECONDARY: Action = action("Secondary fire", b::SECONDARY_FIRE);
const ZOOM: Action = action("Zoom", b::ZOOM);
const VIEW: Action = action("Viewpoint", b::VIEW_TOGGLE);

const INFANTRY: &[Action] = &[
    FIRE,
    SECONDARY,
    ZOOM,
    action("Jump", b::JUMP),
    action("Roll / Stance", b::ROLL_STANCE),
    action("Sprint", b::SPRINT),
    action("Reload", b::RELOAD),
    action("Use / Enter vehicle", b::ACTION),
    action("Next primary weapon", b::SWITCH_WEAPON),
    action("Next secondary weapon", b::SWITCH_SECONDARY),
    action("Squad move out", b::SQUAD_MOVE_OUT),
    action("Squad hold", b::SQUAD_HOLD),
    action(
        "Squad at ease / Accept hero",
        b::SQUAD_AT_EASE | b::HERO_ACCEPT,
    ),
    action(
        "Squad follow / Decline hero",
        b::SQUAD_FOLLOW | b::HERO_DECLINE,
    ),
];

/// Issue #225: a soldier with a lightsaber in hand, on its own page as on the
/// PC BF2 controls screen's Jedi tab. Block is the zoom bit (`Sim::melee`
/// blocks on it, and a saber has no zoom); Force powers are the secondary
/// slot. Reload and the primary switch also block in the sim, so a Jedi
/// with no layout of his own, who plays the infantry table, blocks on them.
const JEDI: &[Action] = &[
    action("Lightsaber attack", b::FIRE),
    action("Lightsaber block", b::ZOOM),
    action("Use Force power", b::SECONDARY_FIRE),
    action("Next Force power", b::SWITCH_SECONDARY),
    action("Force jump", b::JUMP),
    action("Roll / Stance", b::ROLL_STANCE),
    action("Jedi sprint", b::SPRINT),
    action("Use / Enter vehicle", b::ACTION),
    action("Squad move out", b::SQUAD_MOVE_OUT),
    action("Squad hold", b::SQUAD_HOLD),
    action(
        "Squad at ease / Accept hero",
        b::SQUAD_AT_EASE | b::HERO_ACCEPT,
    ),
    action(
        "Squad follow / Decline hero",
        b::SQUAD_FOLLOW | b::HERO_DECLINE,
    ),
];

/// The infantry action each [`JEDI`] action takes its default from, on the
/// keyboard and on a pad: block from Zoom (right mouse) on the keyboard and
/// from the primary switch on a pad, where it blocks today.
fn jedi_source(name: &str, keyboard: bool) -> &str {
    match name {
        "Lightsaber attack" => "Fire",
        "Lightsaber block" if keyboard => "Zoom",
        "Lightsaber block" => "Next primary weapon",
        "Use Force power" => "Secondary fire",
        "Next Force power" => "Next secondary weapon",
        "Force jump" => "Jump",
        "Jedi sprint" => "Sprint",
        other => other,
    }
}

/// A Jedi layout from the infantry one, action by action ([`jedi_source`]).
fn jedi_from_infantry<T: Copy>(infantry: &[Option<T>], keyboard: bool) -> Vec<Option<T>> {
    let from = actions(ControlContext::Infantry, keyboard);
    actions(ControlContext::Jedi, keyboard)
        .iter()
        .map(|a| {
            let source = jedi_source(a.name, keyboard);
            from.iter()
                .position(|f| f.name == source)
                .and_then(|k| infantry.get(k).copied().flatten())
        })
        .collect()
}

/// A building turret or a vehicle's gunner seat, as on the PC BF2 controls
/// screen's Turret tab (its mode 4: a mounted turret or an armed building).
/// The seat steps its zoom on the zoom press and on the move keys
/// (`Sim::tick_seat_zoom`), so forward and back are zoom in and out there.
const TURRET: &[Action] = &[FIRE, SECONDARY, ZOOM, action("Exit turret", b::ACTION)];

/// The vehicle action each [`TURRET`] action takes its default from.
fn turret_source(name: &str) -> &str {
    match name {
        "Zoom in" => "Drive forward",
        "Zoom out" => "Drive backward",
        "Exit turret" => "Exit vehicle",
        other => other,
    }
}

/// A turret layout from the vehicle one, action by action.
fn turret_from_vehicle<T: Copy>(vehicle: &[Option<T>], keyboard: bool) -> Vec<Option<T>> {
    let from = actions(ControlContext::Vehicle, keyboard);
    actions(ControlContext::Turret, keyboard)
        .iter()
        .map(|a| {
            let source = turret_source(a.name);
            from.iter()
                .position(|f| f.name == source)
                .and_then(|k| vehicle.get(k).copied().flatten())
        })
        .collect()
}

const VEHICLE: &[Action] = &[
    FIRE,
    SECONDARY,
    ZOOM,
    action("Boost", b::SPRINT),
    action("Jump", b::JUMP),
    action("Exit vehicle", b::ACTION),
];

const STARFIGHTER: &[Action] = &[
    FIRE,
    SECONDARY,
    ZOOM,
    action("Boost", b::SPRINT),
    action("Take off / Land", b::JUMP),
    action("Exit starfighter", b::ACTION),
];

pub fn actions(context: ControlContext, keyboard: bool) -> Vec<Action> {
    let contextual = match context {
        ControlContext::Infantry => INFANTRY,
        ControlContext::Jedi => JEDI,
        ControlContext::Vehicle => VEHICLE,
        ControlContext::Starfighter => STARFIGHTER,
        ControlContext::Turret => TURRET,
    };
    let mut out = Vec::new();
    if keyboard {
        let movement: &[&'static str] = match context {
            ControlContext::Infantry | ControlContext::Jedi => {
                &["Move forward", "Move backward", "Move left", "Move right"]
            }
            ControlContext::Vehicle => &[
                "Drive forward",
                "Drive backward",
                "Strafe left",
                "Strafe right",
            ],
            ControlContext::Starfighter => &[
                "Increase throttle",
                "Decrease throttle",
                "Roll left",
                "Roll right",
            ],
            // A seat zooms on the move keys; it has no strafe.
            ControlContext::Turret => &["Zoom in", "Zoom out"],
        };
        out.extend(
            movement
                .iter()
                .copied()
                .zip([(0, 1), (0, -1), (-1, 0), (1, 0)])
                .map(|(name, (x, y))| direction(name, x, y)),
        );
    }
    out.extend_from_slice(contextual);
    if keyboard {
        out.push(VIEW);
    }
    if context == ControlContext::Starfighter {
        if keyboard {
            out.push(action("Stunt", b::FLYER_TRICK));
            out.push(action("Reverse direction", b::FLYER_REVERSE));
        } else {
            out.push(action("Stunt / Reverse direction", b::ROLL_STANCE));
        }
    }
    out
}

pub fn wheel(trigger: Trigger) -> bool {
    matches!(trigger, Trigger::WheelUp | Trigger::WheelDown)
}

pub fn accepts_trigger(action: Action, trigger: Trigger) -> bool {
    !matches!(trigger, Trigger::Key(winit::keyboard::KeyCode::Escape))
        && (!wheel(trigger) || action.bind.walk == (0, 0))
}

fn valid<T: PartialEq>(
    items: &[T],
    actions: &[Action],
    accepts: impl Fn(Action, &T) -> bool,
) -> bool {
    items.len() == actions.len()
        && items
            .iter()
            .zip(actions)
            .enumerate()
            .all(|(i, (trigger, action))| {
                !items[..i].contains(trigger) && accepts(*action, trigger)
            })
}

pub fn keyboard(context: ControlContext, items: &[Trigger]) -> Option<Bindings> {
    let actions = actions(context, true);
    valid(items, &actions, |a, t| accepts_trigger(a, *t)).then(|| Bindings {
        table: items
            .iter()
            .copied()
            .zip(actions.into_iter().map(|a| a.bind))
            .collect(),
    })
}

pub fn gamepad(context: ControlContext, items: &[Button]) -> Option<input::Mapping> {
    let actions = actions(context, false);
    valid(items, &actions, |_, t| {
        !matches!(t, Button::Unknown | Button::Start)
    })
    .then(|| input::Mapping {
        table: items
            .iter()
            .copied()
            .zip(actions.into_iter().map(|a| a.bind.bits))
            .collect(),
    })
}

/// Each action's first trigger in the table `context` plays without a
/// layout ([`fallback`]): the Controls page's defaults.
pub fn keyboard_defaults(context: ControlContext, legacy: &Bindings) -> Vec<Option<Trigger>> {
    if context == ControlContext::Jedi {
        return jedi_from_infantry(&keyboard_defaults(ControlContext::Infantry, legacy), true);
    }
    if context == ControlContext::Turret {
        return turret_from_vehicle(&keyboard_defaults(ControlContext::Vehicle, legacy), true);
    }
    let legacy = &fallback(Some(context), legacy);
    let mut used = Vec::new();
    actions(context, true)
        .into_iter()
        .map(|a| {
            let trigger = legacy.table.iter().find_map(|&(t, b)| {
                let matches = if a.bind.walk == (0, 0) {
                    // Use the action's primary bit to resolve a bundled hero response.
                    b.bits & a.bind.bits & a.bind.bits.wrapping_neg() != 0
                } else {
                    b.walk == a.bind.walk
                };
                (matches && !used.contains(&t) && accepts_trigger(a, t)).then_some(t)
            });
            used.extend(trigger);
            trigger
        })
        .collect()
}

/// The table a context without a valid layout of its own plays, and that its
/// Controls page starts from: the profile's legacy table, except that the
/// stock one gives vehicles and starfighters [`Bindings::vehicle_default`].
/// The 2026-11-14 defaults moved the on-foot mouse buttons; the vehicles'
/// controls are their own contributor's area and stay as they were. A
/// legacy table the player changed plays as saved everywhere.
pub fn fallback(context: Option<ControlContext>, legacy: &Bindings) -> Bindings {
    match context {
        Some(ControlContext::Vehicle | ControlContext::Starfighter | ControlContext::Turret)
            if *legacy == Bindings::pc_default() =>
        {
            Bindings::vehicle_default()
        }
        _ => legacy.clone(),
    }
}

/// The keyboard table context `context` plays: its own valid layout, else
/// [`fallback`] of the profile's legacy table. `App::refresh_context_bindings`
/// installs it on every context change.
pub fn context_bindings(
    context: Option<ControlContext>,
    settings: &crate::profile::Settings,
) -> Bindings {
    if let Some(b) = context.and_then(|c| keyboard(c, settings.keyboard_layouts.get(c))) {
        return b;
    }
    // Issue #225: a Jedi with no layout of his own plays the infantry table,
    // a turret the vehicle one.
    if let Some(parent) = context.and_then(parent) {
        return context_bindings(Some(parent), settings);
    }
    fallback(context, &settings.keyboard_bindings)
}

/// The context a set with no layout of its own plays and starts from: a
/// Jedi the infantry one, a turret the vehicle one.
fn parent(context: ControlContext) -> Option<ControlContext> {
    match context {
        ControlContext::Jedi => Some(ControlContext::Infantry),
        ControlContext::Turret => Some(ControlContext::Vehicle),
        _ => None,
    }
}

/// The pad table context `context` plays: its own valid layout; a Jedi with
/// none plays the infantry one (issue #225). `None`: the profile's own table.
pub fn context_gamepad(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Option<input::Mapping> {
    gamepad(context, settings.gamepad_layouts.get(context))
        .or_else(|| parent(context).and_then(|p| context_gamepad(p, settings)))
}

/// The layout the Controls page opens on: the saved one, else the defaults;
/// a Jedi page without its own starts from the infantry layout in use.
pub fn keyboard_layout(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Vec<Option<Trigger>> {
    let saved = settings.keyboard_layouts.get(context);
    if keyboard(context, saved).is_some() {
        saved.iter().copied().map(Some).collect()
    } else if context == ControlContext::Jedi {
        jedi_from_infantry(&keyboard_layout(ControlContext::Infantry, settings), true)
    } else if context == ControlContext::Turret {
        turret_from_vehicle(&keyboard_layout(ControlContext::Vehicle, settings), true)
    } else {
        keyboard_defaults(context, &settings.keyboard_bindings)
    }
}

/// [`keyboard_layout`] for a pad.
pub fn gamepad_layout(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Vec<Option<Button>> {
    let saved = settings.gamepad_layouts.get(context);
    if gamepad(context, saved).is_some() {
        saved.iter().copied().map(Some).collect()
    } else if context == ControlContext::Jedi {
        jedi_from_infantry(&gamepad_layout(ControlContext::Infantry, settings), false)
    } else if context == ControlContext::Turret {
        turret_from_vehicle(&gamepad_layout(ControlContext::Vehicle, settings), false)
    } else {
        gamepad_defaults(context, &settings.controller_bindings)
    }
}

/// The context's factor on mouse look: [`crate::kbm::ON_FOOT_LOOK_SCALE`] on
/// foot and on the spawn screens, 1.0 in a vehicle (turrets included) or a
/// starfighter, whose look keeps the feel it had before 2026-11-14.
pub fn look_scale(context: Option<ControlContext>) -> f64 {
    match context {
        Some(ControlContext::Vehicle | ControlContext::Starfighter | ControlContext::Turret) => 1.0,
        _ => crate::kbm::ON_FOOT_LOOK_SCALE,
    }
}

pub fn gamepad_defaults(context: ControlContext, legacy: &input::Mapping) -> Vec<Option<Button>> {
    if context == ControlContext::Jedi {
        return jedi_from_infantry(&gamepad_defaults(ControlContext::Infantry, legacy), false);
    }
    if context == ControlContext::Turret {
        return turret_from_vehicle(&gamepad_defaults(ControlContext::Vehicle, legacy), false);
    }
    let mut used = Vec::new();
    actions(context, false)
        .into_iter()
        .map(|a| {
            let button = legacy.table.iter().find_map(|&(t, bits)| {
                (bits & a.bind.bits & a.bind.bits.wrapping_neg() != 0 && !used.contains(&t))
                    .then_some(t)
            });
            used.extend(button);
            button
        })
        .collect()
}

pub fn current(walk: &crate::walk::WalkSim) -> Option<ControlContext> {
    let unit = walk.sim.unit(walk.player)?;
    let slot = usize::from(unit.spec.player_slot?);
    if !unit.alive
        || walk
            .sim
            .spawn_stage
            .get(slot)
            .is_some_and(|stage| *stage != core::sim::SpawnStage::Accepted)
    {
        return None;
    }
    Some(if walk.player_pilots_flyer() {
        ControlContext::Starfighter
    } else if let Some(m) = unit.mount {
        // The PC BF2 Turret mode: a building turret or a gunner seat.
        let turret = walk.sim.vehicle(m.vehicle).is_some_and(|v| {
            v.kind == core::vehicle::VehicleKind::Turret
                || matches!(
                    v.seats.get(usize::from(m.seat)).map(|s| s.kind),
                    Some(core::vehicle::SeatKind::Gunner(_))
                )
        });
        if turret {
            ControlContext::Turret
        } else {
            ControlContext::Vehicle
        }
    } else if walk.sim.weapon_classes[unit.weapon_class].saber.is_some() {
        // Issue #225: a lightsaber in hand, as the PC BF2 Jedi tab.
        ControlContext::Jedi
    } else {
        ControlContext::Infantry
    })
}

/// Local player `i`'s context ([`current`] read through their own unit; 0 is the first
/// player). An away player, or a seat the walk does not have, has none.
pub fn current_of(walk: &mut crate::walk::WalkSim, i: usize) -> Option<ControlContext> {
    if i >= walk.local_count() || walk.is_suspended(i) {
        return None;
    }
    walk.with_local(i, |w| current(w))
}

pub fn keyboard_name(t: Trigger) -> String {
    use winit::event::MouseButton;
    match t {
        Trigger::WheelUp => "Mouse wheel up".into(),
        Trigger::WheelDown => "Mouse wheel down".into(),
        Trigger::Mouse(b) => match b {
            MouseButton::Left => "Left mouse".into(),
            MouseButton::Right => "Right mouse".into(),
            MouseButton::Middle => "Middle mouse".into(),
            MouseButton::Back => "Mouse 4".into(),
            MouseButton::Forward => "Mouse 5".into(),
            MouseButton::Other(i) => format!("Mouse {}", other_mouse_number(i, crate::kbm::MAC)),
        },
        Trigger::Key(k) => key_name(k),
    }
}

// macOS counts mouse buttons from 0 and gives 3 and 4 to Back and Forward, so
// its Other(5) is the sixth button. Add one there so it never reads "Mouse 5"
// like Forward. Linux sends Other only for X11 buttons 10 and up or evdev codes.
fn other_mouse_number(i: u16, mac: bool) -> u32 {
    u32::from(i) + u32::from(mac)
}

// Human-friendly display label for a physical key. Saved bindings still store
// raw winit KeyCode variants unchanged.
fn key_name(k: winit::keyboard::KeyCode) -> String {
    use winit::keyboard::KeyCode as K;
    let label = match k {
        K::KeyA => "A",
        K::KeyB => "B",
        K::KeyC => "C",
        K::KeyD => "D",
        K::KeyE => "E",
        K::KeyF => "F",
        K::KeyG => "G",
        K::KeyH => "H",
        K::KeyI => "I",
        K::KeyJ => "J",
        K::KeyK => "K",
        K::KeyL => "L",
        K::KeyM => "M",
        K::KeyN => "N",
        K::KeyO => "O",
        K::KeyP => "P",
        K::KeyQ => "Q",
        K::KeyR => "R",
        K::KeyS => "S",
        K::KeyT => "T",
        K::KeyU => "U",
        K::KeyV => "V",
        K::KeyW => "W",
        K::KeyX => "X",
        K::KeyY => "Y",
        K::KeyZ => "Z",
        K::Digit0 => "0",
        K::Digit1 => "1",
        K::Digit2 => "2",
        K::Digit3 => "3",
        K::Digit4 => "4",
        K::Digit5 => "5",
        K::Digit6 => "6",
        K::Digit7 => "7",
        K::Digit8 => "8",
        K::Digit9 => "9",
        K::Backquote => "Grave",
        K::Minus => "Minus",
        K::Equal => "Equals",
        K::BracketLeft => "Left Bracket",
        K::BracketRight => "Right Bracket",
        K::Backslash => "Backslash",
        K::Semicolon => "Semicolon",
        K::Quote => "Quote",
        K::Comma => "Comma",
        K::Period => "Period",
        K::Slash => "Slash",
        K::IntlBackslash => "Intl Backslash",
        K::IntlRo => "Intl Ro",
        K::IntlYen => "Intl Yen",
        K::AltLeft => "Left Alt",
        K::AltRight => "Right Alt",
        K::Backspace => "Backspace",
        K::CapsLock => "Caps Lock",
        K::ContextMenu => "Menu",
        K::ControlLeft => "Left Ctrl",
        K::ControlRight => "Right Ctrl",
        K::Enter => "Enter",
        K::SuperLeft => "Left Super",
        K::SuperRight => "Right Super",
        K::ShiftLeft => "Left Shift",
        K::ShiftRight => "Right Shift",
        K::Space => "Space",
        K::Tab => "Tab",
        K::Convert => "Convert",
        K::KanaMode => "Kana Mode",
        K::Lang1 => "Lang 1",
        K::Lang2 => "Lang 2",
        K::Lang3 => "Lang 3",
        K::Lang4 => "Lang 4",
        K::Lang5 => "Lang 5",
        K::NonConvert => "Non-Convert",
        K::Delete => "Delete",
        K::End => "End",
        K::Help => "Help",
        K::Home => "Home",
        K::Insert => "Insert",
        K::PageDown => "Page Down",
        K::PageUp => "Page Up",
        K::ArrowDown => "Down",
        K::ArrowLeft => "Left",
        K::ArrowRight => "Right",
        K::ArrowUp => "Up",
        K::NumLock => "Num Lock",
        K::Numpad0 => "Numpad 0",
        K::Numpad1 => "Numpad 1",
        K::Numpad2 => "Numpad 2",
        K::Numpad3 => "Numpad 3",
        K::Numpad4 => "Numpad 4",
        K::Numpad5 => "Numpad 5",
        K::Numpad6 => "Numpad 6",
        K::Numpad7 => "Numpad 7",
        K::Numpad8 => "Numpad 8",
        K::Numpad9 => "Numpad 9",
        K::NumpadAdd => "Numpad +",
        K::NumpadBackspace => "Numpad Backspace",
        K::NumpadClear => "Numpad Clear",
        K::NumpadClearEntry => "Numpad Clear Entry",
        K::NumpadComma => "Numpad ,",
        K::NumpadDecimal => "Numpad .",
        K::NumpadDivide => "Numpad /",
        K::NumpadEnter => "Numpad Enter",
        K::NumpadEqual => "Numpad =",
        K::NumpadHash => "Numpad #",
        K::NumpadMemoryAdd => "Numpad Mem +",
        K::NumpadMemoryClear => "Numpad Mem Clear",
        K::NumpadMemoryRecall => "Numpad Mem Recall",
        K::NumpadMemoryStore => "Numpad Mem Store",
        K::NumpadMemorySubtract => "Numpad Mem -",
        K::NumpadMultiply => "Numpad *",
        K::NumpadParenLeft => "Numpad (",
        K::NumpadParenRight => "Numpad )",
        K::NumpadStar => "Numpad Star",
        K::NumpadSubtract => "Numpad -",
        K::Escape => "Esc",
        K::Fn => "Fn",
        K::FnLock => "Fn Lock",
        K::PrintScreen => "Print Screen",
        K::ScrollLock => "Scroll Lock",
        K::Pause => "Pause",
        K::BrowserBack => "Browser Back",
        K::BrowserFavorites => "Browser Favorites",
        K::BrowserForward => "Browser Forward",
        K::BrowserHome => "Browser Home",
        K::BrowserRefresh => "Browser Refresh",
        K::BrowserSearch => "Browser Search",
        K::BrowserStop => "Browser Stop",
        K::Eject => "Eject",
        K::LaunchApp1 => "Launch App 1",
        K::LaunchApp2 => "Launch App 2",
        K::LaunchMail => "Launch Mail",
        K::MediaPlayPause => "Play / Pause",
        K::MediaSelect => "Media Select",
        K::MediaStop => "Media Stop",
        K::MediaTrackNext => "Next Track",
        K::MediaTrackPrevious => "Previous Track",
        K::Power => "Power",
        K::Sleep => "Sleep",
        K::AudioVolumeDown => "Volume Down",
        K::AudioVolumeMute => "Mute",
        K::AudioVolumeUp => "Volume Up",
        K::WakeUp => "Wake Up",
        K::Meta => "Meta",
        K::Hyper => "Hyper",
        K::Turbo => "Turbo",
        K::Abort => "Abort",
        K::Resume => "Resume",
        K::Suspend => "Suspend",
        K::Again => "Again",
        K::Copy => "Copy",
        K::Cut => "Cut",
        K::Find => "Find",
        K::Open => "Open",
        K::Paste => "Paste",
        K::Props => "Props",
        K::Select => "Select",
        K::Undo => "Undo",
        K::Hiragana => "Hiragana",
        K::Katakana => "Katakana",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        K::F13 => "F13",
        K::F14 => "F14",
        K::F15 => "F15",
        K::F16 => "F16",
        K::F17 => "F17",
        K::F18 => "F18",
        K::F19 => "F19",
        K::F20 => "F20",
        K::F21 => "F21",
        K::F22 => "F22",
        K::F23 => "F23",
        K::F24 => "F24",
        K::F25 => "F25",
        K::F26 => "F26",
        K::F27 => "F27",
        K::F28 => "F28",
        K::F29 => "F29",
        K::F30 => "F30",
        K::F31 => "F31",
        K::F32 => "F32",
        K::F33 => "F33",
        K::F34 => "F34",
        K::F35 => "F35",
        _ => return split_camel_case(&format!("{k:?}")),
    };
    label.into()
}

fn split_camel_case(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    let mut prev: Option<char> = None;
    for ch in raw.chars() {
        if let Some(p) = prev {
            let new_word = (p.is_ascii_lowercase()
                && (ch.is_ascii_uppercase() || ch.is_ascii_digit()))
                || (p.is_ascii_digit() && ch.is_ascii_uppercase());
            if new_word {
                out.push(' ');
            }
        }
        out.push(ch);
        prev = Some(ch);
    }
    out
}

pub fn gamepad_name(button: Button, set: IconSet) -> String {
    crate::input_icons::pad_button(button).map_or_else(
        || format!("{button:?}"),
        |b| ui::input_icons::pad_name(set, b).to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    /// Each local player's context is read from their own unit: the first player in a
    /// vehicle leaves the second, on foot, on the infantry table.
    #[test]
    fn each_local_player_has_their_own_context() {
        let mut walk = crate::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
        let second = walk.add_local_player(1, Some(1)).expect("slot 1 is free");
        for (u, slot) in [(walk.player, 0usize), (second, 1)] {
            walk.sim.units[u.index as usize].alive = true;
            walk.sim.spawn_stage[slot] = core::sim::SpawnStage::Accepted;
        }
        let v = walk.sim.spawn_vehicle(&core::vehicle::VehicleSpec {
            kind: core::vehicle::VehicleKind::Hover,
            class: 0,
            home_team: Some(0),
            neutral_when_empty: false,
            spawn_pad: None,
            pos: glam::Vec3::ZERO,
            yaw: 0.0,
            max_health: 1000.0,
            health_type: core::weapon::HealthType::Vehicle,
            seats: vec![core::vehicle::SeatKind::Pilot],
        });
        walk.sim.units[walk.player.index as usize].mount = Some(core::vehicle::Mount {
            vehicle: v,
            seat: 0,
        });
        assert_eq!(current_of(&mut walk, 0), Some(ControlContext::Vehicle));
        assert_eq!(current_of(&mut walk, 1), Some(ControlContext::Infantry));
        assert_eq!(current_of(&mut walk, 2), None, "no third seat");
        assert_eq!(
            current(&walk),
            Some(ControlContext::Vehicle),
            "the walk is put back"
        );
    }

    #[test]
    fn the_stock_contexts_fit_each_device_and_keep_their_actions() {
        let key = Bindings::default();
        let pad = input::Mapping::default();
        for context in ControlContext::ALL {
            let keys: Option<Vec<_>> = keyboard_defaults(context, &key).into_iter().collect();
            let buttons: Option<Vec<_>> = gamepad_defaults(context, &pad).into_iter().collect();
            let buttons = buttons.expect("the stock pad can fill every action");
            assert!(buttons.len() <= 15);
            assert!(buttons
                .iter()
                .all(|button| crate::input_icons::pad_button(*button).is_some()));
            let keys = keyboard(context, &keys.expect("stock keyboard complete")).unwrap();
            let pad = gamepad(context, &buttons).unwrap();
            // A turret seat has no jump.
            let jump = if context == ControlContext::Turret {
                0
            } else {
                b::JUMP
            };
            for bit in [b::FIRE, b::SECONDARY_FIRE, b::ACTION, jump]
                .into_iter()
                .filter(|&b| b != 0)
            {
                assert!(keys.table.iter().any(|(_, bind)| bind.bits & bit != 0));
                assert!(pad.table.iter().any(|(_, bits)| bits & bit != 0));
            }
            if context == ControlContext::Infantry {
                for (button, bit) in [
                    (Button::DPadLeft, b::HERO_ACCEPT),
                    (Button::DPadRight, b::HERO_DECLINE),
                ] {
                    assert!(pad
                        .table
                        .iter()
                        .any(|&(key, bits)| key == button && bits & bit != 0));
                }
            }
        }
    }

    fn names(context: ControlContext, legacy: &Bindings) -> Vec<(&'static str, String)> {
        actions(context, true)
            .into_iter()
            .zip(keyboard_defaults(context, legacy))
            .map(|(a, t)| (a.name, t.map_or_else(|| "-".into(), keyboard_name)))
            .collect()
    }

    /// The stock keyboard as the Controls page shows it (the maintainer,
    /// 2026-11-14, after the LAN playtest): on foot Right mouse zooms, the
    /// wheel switches weapons and Left Ctrl rolls, and every shown key works
    /// on a three-button mouse; vehicles and starfighters keep theirs.
    #[test]
    fn the_controls_page_shows_the_stock_keyboard_per_context() {
        let stock = Bindings::default();
        let infantry = [
            ("Move forward", "W"),
            ("Move backward", "S"),
            ("Move left", "A"),
            ("Move right", "D"),
            ("Fire", "Left mouse"),
            ("Secondary fire", "Middle mouse"),
            ("Zoom", "Right mouse"),
            ("Jump", "Space"),
            ("Roll / Stance", "Left Ctrl"),
            ("Sprint", "Left Shift"),
            ("Reload", "R"),
            ("Use / Enter vehicle", "E"),
            ("Next primary weapon", "Mouse wheel down"),
            ("Next secondary weapon", "G"),
            ("Squad move out", "Up"),
            ("Squad hold", "Down"),
            ("Squad at ease / Accept hero", "Left"),
            ("Squad follow / Decline hero", "Right"),
            ("Viewpoint", "V"),
        ];
        let vehicle = [
            ("Drive forward", "W"),
            ("Drive backward", "S"),
            ("Strafe left", "A"),
            ("Strafe right", "D"),
            ("Fire", "Left mouse"),
            ("Secondary fire", "Right mouse"),
            ("Zoom", "Middle mouse"),
            ("Boost", "Left Shift"),
            ("Jump", "Space"),
            ("Exit vehicle", "E"),
            ("Viewpoint", "V"),
        ];
        let starfighter = [
            ("Increase throttle", "W"),
            ("Decrease throttle", "S"),
            ("Roll left", "A"),
            ("Roll right", "D"),
            ("Fire", "Left mouse"),
            ("Secondary fire", "Right mouse"),
            ("Zoom", "Middle mouse"),
            ("Boost", "Left Shift"),
            ("Take off / Land", "Space"),
            ("Exit starfighter", "E"),
            ("Viewpoint", "V"),
            ("Stunt", "Left Alt"),
            ("Reverse direction", "Caps Lock"),
        ];
        for (context, want) in [
            (ControlContext::Infantry, &infantry[..]),
            (ControlContext::Vehicle, &vehicle[..]),
            (ControlContext::Starfighter, &starfighter[..]),
        ] {
            let got = names(context, &fallback(Some(context), &stock));
            let want: Vec<_> = want.iter().map(|&(a, k)| (a, k.to_owned())).collect();
            assert_eq!(got, want, "{context:?}");
        }
    }

    /// 2026-11-14: with the stock table, a vehicle's or a starfighter's
    /// mouse buttons press what they pressed before the new infantry
    /// defaults, and on foot (or on a spawn screen) the new ones play.
    #[test]
    fn the_stock_table_leaves_the_vehicle_mouse_buttons_as_they_were() {
        use crate::kbm::Kbm;
        use core::sim::PadState;
        use winit::event::MouseButton as M;
        let press = |context: Option<ControlContext>, t: Trigger| {
            let mut k = Kbm::default();
            k.set_bindings(&fallback(context, &Bindings::default()));
            k.press(t, true);
            k.pad(PadState::default()).buttons
        };
        for context in [ControlContext::Vehicle, ControlContext::Starfighter] {
            let c = Some(context);
            assert_eq!(press(c, Trigger::Mouse(M::Right)), b::SECONDARY_FIRE);
            assert_eq!(press(c, Trigger::Mouse(M::Middle)), b::ZOOM);
            assert_eq!(press(c, Trigger::Key(KeyCode::KeyZ)), b::ZOOM);
            assert_eq!(press(c, Trigger::Mouse(M::Back)), 0);
            assert_eq!(press(c, Trigger::Mouse(M::Forward)), 0);
            assert_eq!(fallback(c, &Bindings::default()), Bindings::pc_default_v0());
        }
        for c in [Some(ControlContext::Infantry), None] {
            assert_eq!(press(c, Trigger::Mouse(M::Right)), b::ZOOM);
            assert_eq!(press(c, Trigger::Mouse(M::Back)), b::SECONDARY_FIRE);
            assert_eq!(press(c, Trigger::Mouse(M::Middle)), b::SECONDARY_FIRE);
        }
        // A legacy table the player changed plays as saved in every context.
        let mut mine = Bindings::pc_default_v0();
        assert!(mine.remap(0, Trigger::Key(KeyCode::KeyP)));
        assert!(mine.is_valid() && Bindings::pc_default().is_valid());
        assert_eq!(fallback(Some(ControlContext::Vehicle), &mine), mine);
    }

    /// The layout pages' stock triggers (2026-11-14, the maintainer's new
    /// keyboard and mouse defaults after the LAN playtest): on foot the
    /// playtester's remap with Middle mouse and G in place of the thumb
    /// buttons; vehicles and starfighters keep theirs.
    #[test]
    fn the_stock_layouts_show_the_new_infantry_triggers_and_unchanged_vehicle_ones() {
        use winit::event::MouseButton as M;
        use KeyCode as K;
        use Trigger::{Key, Mouse};
        let stock = |context| -> Vec<Trigger> {
            keyboard_defaults(context, &Bindings::default())
                .into_iter()
                .map(|t| t.expect("every action has a stock trigger"))
                .collect()
        };
        let wasd = [Key(K::KeyW), Key(K::KeyS), Key(K::KeyA), Key(K::KeyD)];
        let infantry = [
            Mouse(M::Left),
            Mouse(M::Middle),
            Mouse(M::Right),
            Key(K::Space),
            Key(K::ControlLeft),
            Key(K::ShiftLeft),
            Key(K::KeyR),
            Key(K::KeyE),
            Trigger::WheelDown,
            Key(K::KeyG),
            Key(K::ArrowUp),
            Key(K::ArrowDown),
            Key(K::ArrowLeft),
            Key(K::ArrowRight),
            Key(K::KeyV),
        ];
        assert_eq!(
            stock(ControlContext::Infantry),
            [&wasd[..], &infantry].concat()
        );
        let vehicle = [
            Mouse(M::Left),
            Mouse(M::Right),
            Mouse(M::Middle),
            Key(K::ShiftLeft),
            Key(K::Space),
            Key(K::KeyE),
            Key(K::KeyV),
        ];
        assert_eq!(
            stock(ControlContext::Vehicle),
            [&wasd[..], &vehicle].concat()
        );
        let flight = [Key(K::AltLeft), Key(K::CapsLock)];
        assert_eq!(
            stock(ControlContext::Starfighter),
            [&wasd[..], &vehicle, &flight].concat()
        );
    }

    /// What `App::refresh_context_bindings` installs per context, and the
    /// look factor with it: the stock profile plays the new table on foot and
    /// the old one in vehicles and starfighters; a saved infantry layout plays
    /// on foot only; a settings change (`Kbm::follow`) leaves a vehicle's
    /// table alone.
    #[test]
    fn each_context_plays_its_table_and_look_factor() {
        use crate::kbm::{Kbm, ON_FOOT_LOOK_SCALE};
        use crate::profile::Settings;
        use winit::event::MouseButton as M;
        let stock = Settings::default();
        assert_eq!(
            context_bindings(Some(ControlContext::Infantry), &stock),
            Bindings::pc_default()
        );
        assert_eq!(context_bindings(None, &stock), Bindings::pc_default());
        for c in [ControlContext::Vehicle, ControlContext::Starfighter] {
            assert_eq!(context_bindings(Some(c), &stock), Bindings::pc_default_v0());
            assert_eq!(look_scale(Some(c)), 1.0);
        }
        assert_eq!(
            look_scale(Some(ControlContext::Infantry)),
            ON_FOOT_LOOK_SCALE
        );
        assert_eq!(look_scale(None), ON_FOOT_LOOK_SCALE);

        let mut mine = stock.clone();
        let mut layout: Vec<Trigger> =
            keyboard_defaults(ControlContext::Infantry, &Bindings::default())
                .into_iter()
                .flatten()
                .collect();
        layout[5] = Trigger::Mouse(M::Back);
        mine.keyboard_layouts
            .set(ControlContext::Infantry, layout.clone());
        let on_foot = context_bindings(Some(ControlContext::Infantry), &mine);
        assert_eq!(
            on_foot,
            keyboard(ControlContext::Infantry, &layout).unwrap()
        );
        assert_eq!(
            context_bindings(Some(ControlContext::Vehicle), &mine),
            Bindings::pc_default_v0()
        );

        let mut k = Kbm::default();
        let c = Some(ControlContext::Vehicle);
        k.swap_context(&context_bindings(c, &mine), look_scale(c));
        k.follow(&mine);
        assert_eq!(k.bindings, Bindings::pc_default_v0());
        assert_eq!(k.look_scale, 1.0);
    }

    #[test]
    fn a_remapped_hero_key_keeps_its_action_in_infantry() {
        let key = Bindings::default();
        let mut keys: Vec<_> = keyboard_defaults(ControlContext::Infantry, &key)
            .into_iter()
            .flatten()
            .collect();
        let row = actions(ControlContext::Infantry, true)
            .iter()
            .position(|a| a.bind.bits & b::HERO_ACCEPT != 0)
            .unwrap();
        keys[row] = Trigger::Key(KeyCode::KeyY);
        let mut layouts = Layouts::default();
        layouts.set(ControlContext::Infantry, keys);
        assert!(layouts.get(ControlContext::Vehicle).is_empty());
        let mapped = keyboard(
            ControlContext::Infantry,
            layouts.get(ControlContext::Infantry),
        )
        .unwrap();
        assert!(mapped.table.iter().any(|&(key, bind)| {
            key == Trigger::Key(KeyCode::KeyY) && bind.bits & b::HERO_ACCEPT != 0
        }));
        assert!(mapped
            .table
            .iter()
            .all(|(_, bind)| bind.bits & b::SPAWN_ACCEPT == 0));
    }

    #[test]
    fn every_bindable_key_has_a_friendly_name() {
        use winit::event::MouseButton as M;
        use KeyCode as K;

        let all_keys: &[KeyCode] = &[
            K::Backquote,
            K::Backslash,
            K::BracketLeft,
            K::BracketRight,
            K::Comma,
            K::Digit0,
            K::Digit1,
            K::Digit2,
            K::Digit3,
            K::Digit4,
            K::Digit5,
            K::Digit6,
            K::Digit7,
            K::Digit8,
            K::Digit9,
            K::Equal,
            K::IntlBackslash,
            K::IntlRo,
            K::IntlYen,
            K::KeyA,
            K::KeyB,
            K::KeyC,
            K::KeyD,
            K::KeyE,
            K::KeyF,
            K::KeyG,
            K::KeyH,
            K::KeyI,
            K::KeyJ,
            K::KeyK,
            K::KeyL,
            K::KeyM,
            K::KeyN,
            K::KeyO,
            K::KeyP,
            K::KeyQ,
            K::KeyR,
            K::KeyS,
            K::KeyT,
            K::KeyU,
            K::KeyV,
            K::KeyW,
            K::KeyX,
            K::KeyY,
            K::KeyZ,
            K::Minus,
            K::Period,
            K::Quote,
            K::Semicolon,
            K::Slash,
            K::AltLeft,
            K::AltRight,
            K::Backspace,
            K::CapsLock,
            K::ContextMenu,
            K::ControlLeft,
            K::ControlRight,
            K::Enter,
            K::SuperLeft,
            K::SuperRight,
            K::ShiftLeft,
            K::ShiftRight,
            K::Space,
            K::Tab,
            K::Convert,
            K::KanaMode,
            K::Lang1,
            K::Lang2,
            K::Lang3,
            K::Lang4,
            K::Lang5,
            K::NonConvert,
            K::Delete,
            K::End,
            K::Help,
            K::Home,
            K::Insert,
            K::PageDown,
            K::PageUp,
            K::ArrowDown,
            K::ArrowLeft,
            K::ArrowRight,
            K::ArrowUp,
            K::NumLock,
            K::Numpad0,
            K::Numpad1,
            K::Numpad2,
            K::Numpad3,
            K::Numpad4,
            K::Numpad5,
            K::Numpad6,
            K::Numpad7,
            K::Numpad8,
            K::Numpad9,
            K::NumpadAdd,
            K::NumpadBackspace,
            K::NumpadClear,
            K::NumpadClearEntry,
            K::NumpadComma,
            K::NumpadDecimal,
            K::NumpadDivide,
            K::NumpadEnter,
            K::NumpadEqual,
            K::NumpadHash,
            K::NumpadMemoryAdd,
            K::NumpadMemoryClear,
            K::NumpadMemoryRecall,
            K::NumpadMemoryStore,
            K::NumpadMemorySubtract,
            K::NumpadMultiply,
            K::NumpadParenLeft,
            K::NumpadParenRight,
            K::NumpadStar,
            K::NumpadSubtract,
            K::Escape,
            K::Fn,
            K::FnLock,
            K::PrintScreen,
            K::ScrollLock,
            K::Pause,
            K::BrowserBack,
            K::BrowserFavorites,
            K::BrowserForward,
            K::BrowserHome,
            K::BrowserRefresh,
            K::BrowserSearch,
            K::BrowserStop,
            K::Eject,
            K::LaunchApp1,
            K::LaunchApp2,
            K::LaunchMail,
            K::MediaPlayPause,
            K::MediaSelect,
            K::MediaStop,
            K::MediaTrackNext,
            K::MediaTrackPrevious,
            K::Power,
            K::Sleep,
            K::AudioVolumeDown,
            K::AudioVolumeMute,
            K::AudioVolumeUp,
            K::WakeUp,
            K::Meta,
            K::Hyper,
            K::Turbo,
            K::Abort,
            K::Resume,
            K::Suspend,
            K::Again,
            K::Copy,
            K::Cut,
            K::Find,
            K::Open,
            K::Paste,
            K::Props,
            K::Select,
            K::Undo,
            K::Hiragana,
            K::Katakana,
            K::F1,
            K::F2,
            K::F3,
            K::F4,
            K::F5,
            K::F6,
            K::F7,
            K::F8,
            K::F9,
            K::F10,
            K::F11,
            K::F12,
            K::F13,
            K::F14,
            K::F15,
            K::F16,
            K::F17,
            K::F18,
            K::F19,
            K::F20,
            K::F21,
            K::F22,
            K::F23,
            K::F24,
            K::F25,
            K::F26,
            K::F27,
            K::F28,
            K::F29,
            K::F30,
            K::F31,
            K::F32,
            K::F33,
            K::F34,
            K::F35,
        ];
        assert_eq!(all_keys.len(), 194);

        // No two keys may share a label, or the page could not tell them apart.
        let mut seen = std::collections::HashMap::new();
        for &key in all_keys {
            let label = keyboard_name(Trigger::Key(key));
            if let Some(other) = seen.insert(label.clone(), key) {
                panic!("{other:?} and {key:?} both read {label:?}");
            }
        }
        // Nor may a mouse button read like Back (Mouse 4) or Forward (Mouse 5).
        // macOS sends Other from 5 up, X11 from 10 up, Wayland evdev codes.
        for i in 5..=31 {
            assert!(other_mouse_number(i, true) > 5, "macOS Other({i})");
        }
        for i in (10..=31).chain(0x110..=0x11f) {
            assert!(other_mouse_number(i, false) > 5, "Linux Other({i})");
        }
        assert_eq!(other_mouse_number(5, true), 6);

        for &key in all_keys {
            let label = keyboard_name(Trigger::Key(key));
            assert!(!label.is_empty(), "{key:?} produced an empty label");
            assert!(
                label.bytes().all(|b| b.is_ascii_graphic() || b == b' '),
                "{key:?} -> {label:?} is not printable ASCII"
            );
            // Must fit inside ui::input_icons::KeyLabel (48 bytes including brackets).
            assert!(
                label.len() <= 46,
                "{key:?} -> {label:?} exceeds KeyLabel capacity"
            );
            // Must never expose unspaced camelCase winit variant names.
            let has_internal_camel = label
                .as_bytes()
                .windows(2)
                .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase());
            assert!(
                !has_internal_camel,
                "{key:?} -> {label:?} still looks like a raw winit variant name"
            );
            assert!(
                !label.starts_with("Key")
                    && !label.starts_with("Digit")
                    && !label.starts_with("Arrow"),
                "{key:?} -> {label:?} leaked a winit prefix"
            );
        }

        // Spot-check common keys, mouse buttons, and wheel.
        for (trigger, want) in [
            (Trigger::Key(K::ControlLeft), "Left Ctrl"),
            (Trigger::Key(K::ControlRight), "Right Ctrl"),
            (Trigger::Key(K::ShiftLeft), "Left Shift"),
            (Trigger::Key(K::ShiftRight), "Right Shift"),
            (Trigger::Key(K::AltLeft), "Left Alt"),
            (Trigger::Key(K::AltRight), "Right Alt"),
            (Trigger::Key(K::Space), "Space"),
            (Trigger::Key(K::CapsLock), "Caps Lock"),
            (Trigger::Key(K::ArrowUp), "Up"),
            (Trigger::Key(K::Numpad0), "Numpad 0"),
            (Trigger::Key(K::BracketLeft), "Left Bracket"),
            (Trigger::Mouse(M::Left), "Left mouse"),
            (Trigger::Mouse(M::Right), "Right mouse"),
            (Trigger::Mouse(M::Middle), "Middle mouse"),
            (Trigger::Mouse(M::Back), "Mouse 4"),
            (Trigger::Mouse(M::Forward), "Mouse 5"),
            (
                Trigger::Mouse(M::Other(6)),
                if crate::kbm::MAC {
                    "Mouse 7"
                } else {
                    "Mouse 6"
                },
            ),
            (Trigger::WheelUp, "Mouse wheel up"),
            (Trigger::WheelDown, "Mouse wheel down"),
        ] {
            assert_eq!(keyboard_name(trigger), want, "{trigger:?}");
        }

        // Display only: RON serialization of saved Trigger values stays raw winit names.
        let serialized = ron::to_string(&Trigger::Key(K::ControlLeft)).unwrap();
        assert_eq!(serialized, "Key(ControlLeft)");
        assert_eq!(
            ron::from_str::<Trigger>(&serialized).unwrap(),
            Trigger::Key(K::ControlLeft)
        );
        let mouse4 = ron::to_string(&Trigger::Mouse(M::Back)).unwrap();
        assert_eq!(mouse4, "Mouse(Back)");
        assert_eq!(
            ron::from_str::<Trigger>(&mouse4).unwrap(),
            Trigger::Mouse(M::Back)
        );
    }

    /// Issue #225: the Jedi page. Its stock keys come from the infantry ones,
    /// with block on Right mouse (the infantry zoom); on a pad block is the
    /// button that switches the primary weapon, which blocks today. A Jedi
    /// with no layout of his own plays the infantry tables; a saved one plays
    /// for Jedi alone. Profiles without the field load, and an empty one is
    /// not written.
    #[test]
    fn the_jedi_page_starts_from_infantry_and_plays_on_its_own_once_saved() {
        use crate::profile::Settings;
        use ControlContext::{Infantry, Jedi};
        let stock = Settings::default();
        let jedi = names(Jedi, &Bindings::default());
        let infantry = names(Infantry, &Bindings::default());
        let of = |list: &[(&str, String)], name: &str| {
            list.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        };
        assert_eq!(of(&jedi, "Lightsaber block"), "Right mouse");
        for (j, i) in [
            ("Lightsaber attack", "Fire"),
            ("Use Force power", "Secondary fire"),
            ("Next Force power", "Next secondary weapon"),
            ("Force jump", "Jump"),
            ("Jedi sprint", "Sprint"),
            ("Move forward", "Move forward"),
        ] {
            assert_eq!(of(&jedi, j), of(&infantry, i), "{j}");
        }
        let position = |c, keyboard, name: &str| {
            actions(c, keyboard)
                .iter()
                .position(|a| a.name == name)
                .unwrap()
        };
        let pad = input::Mapping::default();
        let pad_jedi = gamepad_defaults(Jedi, &pad);
        let pad_infantry = gamepad_defaults(Infantry, &pad);
        let block = pad_jedi[position(Jedi, false, "Lightsaber block")];
        assert!(block.is_some());
        assert_eq!(
            block,
            pad_infantry[position(Infantry, false, "Next primary weapon")]
        );

        assert_eq!(
            context_bindings(Some(Jedi), &stock),
            context_bindings(Some(Infantry), &stock)
        );
        assert_eq!(
            context_gamepad(Jedi, &stock),
            context_gamepad(Infantry, &stock)
        );

        // Block and the Force power swapped, on the Jedi page only.
        let mut mine = stock.clone();
        let mut layout: Vec<Trigger> = keyboard_layout(Jedi, &mine).into_iter().flatten().collect();
        assert_eq!(layout.len(), actions(Jedi, true).len());
        let (blk, force) = (
            position(Jedi, true, "Lightsaber block"),
            position(Jedi, true, "Use Force power"),
        );
        layout.swap(blk, force);
        mine.keyboard_layouts.set(Jedi, layout.clone());
        let played = context_bindings(Some(Jedi), &mine);
        assert_eq!(played, keyboard(Jedi, &layout).unwrap());
        let right = Trigger::Mouse(winit::event::MouseButton::Right);
        assert!(played
            .table
            .iter()
            .any(|&(t, bind)| t == right && bind.bits == b::SECONDARY_FIRE));
        assert_eq!(
            context_bindings(Some(Infantry), &mine),
            context_bindings(Some(Infantry), &stock),
            "infantry keeps its keys"
        );
        assert_eq!(
            keyboard_layout(Jedi, &mine),
            layout.iter().copied().map(Some).collect::<Vec<_>>()
        );

        let old: Layouts<Trigger> =
            ron::from_str("(infantry: [], vehicle: [], starfighter: [])").unwrap();
        assert!(old.jedi.is_empty());
        assert!(!ron::to_string(&old).unwrap().contains("jedi"));
        assert!(ron::to_string(&mine.keyboard_layouts)
            .unwrap()
            .contains("jedi"));
    }

    /// The PC BF2 Turret tab: a building turret or a gunner seat plays the
    /// turret controls, a driver the vehicle ones. The page starts from the
    /// vehicle keys (forward and back zoom); a turret with no layout of its
    /// own plays the vehicle tables.
    #[test]
    fn gunner_seats_and_building_turrets_play_the_turret_controls() {
        use crate::profile::Settings;
        use core::vehicle::{Mount, SeatKind, VehicleKind, VehicleSpec};
        use ControlContext::{Turret, Vehicle};
        let mut walk = crate::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
        let me = walk.player;
        walk.sim.units[me.index as usize].alive = true;
        walk.sim.spawn_stage[0] = core::sim::SpawnStage::Accepted;
        let mut spec = |kind, seats| {
            walk.sim.spawn_vehicle(&VehicleSpec {
                kind,
                class: 0,
                home_team: Some(0),
                neutral_when_empty: false,
                spawn_pad: None,
                pos: glam::Vec3::ZERO,
                yaw: 0.0,
                max_health: 1000.0,
                health_type: core::weapon::HealthType::Vehicle,
                seats,
            })
        };
        let tank = spec(
            VehicleKind::Hover,
            vec![SeatKind::Pilot, SeatKind::Gunner(0)],
        );
        let tower = spec(VehicleKind::Turret, vec![SeatKind::Gunner(0)]);
        for (vehicle, seat, want) in [(tank, 0, Vehicle), (tank, 1, Turret), (tower, 0, Turret)] {
            walk.sim.units[me.index as usize].mount = Some(Mount { vehicle, seat });
            assert_eq!(current(&walk), Some(want), "seat {seat}");
        }

        let vehicle = names(Vehicle, &Bindings::default());
        let turret = names(Turret, &Bindings::default());
        let of = |list: &[(&str, String)], name: &str| {
            list.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        };
        for (t, v) in [
            ("Zoom in", "Drive forward"),
            ("Zoom out", "Drive backward"),
            ("Fire", "Fire"),
            ("Secondary fire", "Secondary fire"),
            ("Zoom", "Zoom"),
            ("Exit turret", "Exit vehicle"),
            ("Viewpoint", "Viewpoint"),
        ] {
            assert_eq!(of(&turret, t), of(&vehicle, v), "{t}");
        }
        let stock = Settings::default();
        assert_eq!(
            context_bindings(Some(Turret), &stock),
            context_bindings(Some(Vehicle), &stock)
        );
        assert_eq!(
            context_gamepad(Turret, &stock),
            context_gamepad(Vehicle, &stock)
        );
        assert_eq!(look_scale(Some(Turret)), 1.0);
        let saved: Vec<Trigger> = keyboard_layout(Turret, &stock)
            .into_iter()
            .flatten()
            .collect();
        assert!(
            keyboard(Turret, &saved).is_some(),
            "the stock turret page saves"
        );
    }
}
