//! Action bindings for the shared General controls and five gameplay
//! contexts. The legacy layouts remain the fallback for older profiles and for
//! the separate spawn screen controls.

use crate::kbm::{Bind, Bindings, Trigger};
use core::sim::buttons as b;
use gilrs::Button;
use serde::{Deserialize, Serialize};
use ui::input_icons::IconSet;
use ui::menu::ControlContext;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layouts<T> {
    /// Issue #225: controls shared across all five gameplay contexts. Empty (a
    /// profile from before it, or never edited) applies the default general
    /// bindings.
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub general: Vec<T>,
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
            general: Vec::new(),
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
            ControlContext::General => &self.general,
            ControlContext::Infantry => &self.infantry,
            ControlContext::Jedi => &self.jedi,
            ControlContext::Vehicle => &self.vehicle,
            ControlContext::Starfighter => &self.starfighter,
            ControlContext::Turret => &self.turret,
        }
    }

    pub fn set(&mut self, context: ControlContext, layout: Vec<T>) {
        *match context {
            ControlContext::General => &mut self.general,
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

/// Issue #225: controls shared across all five gameplay contexts.
const GENERAL: &[Action] = &[
    action("Accept hero", b::HERO_ACCEPT),
    action("Decline hero", b::HERO_DECLINE),
    action("Scoreboard", b::SPAWN_CLASS_PREV),
];

/// Non-combat prompt/squad bits that may share a physical button with a
/// default general hero answer (e.g. D-pad Left/Right on a gamepad).
const SQUAD_OR_SPAWN: u32 = b::SQUAD_MOVE_OUT
    | b::SQUAD_HOLD
    | b::SQUAD_AT_EASE
    | b::SQUAD_FOLLOW
    | b::SPAWN_POST_UP
    | b::SPAWN_POST_DOWN
    | b::SPAWN_POST_LEFT
    | b::SPAWN_POST_RIGHT;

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
    action("Squad at ease", b::SQUAD_AT_EASE),
    action("Squad follow", b::SQUAD_FOLLOW),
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
    action("Squad at ease", b::SQUAD_AT_EASE),
    action("Squad follow", b::SQUAD_FOLLOW),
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
    if context == ControlContext::General {
        return GENERAL.to_vec();
    }
    let contextual = match context {
        ControlContext::General => unreachable!(),
        ControlContext::Infantry => INFANTRY,
        ControlContext::Jedi => JEDI,
        ControlContext::Vehicle => VEHICLE,
        ControlContext::Starfighter => STARFIGHTER,
        ControlContext::Turret => TURRET,
    };
    let mut out = Vec::new();
    if keyboard {
        let movement: &[&'static str] = match context {
            ControlContext::General => unreachable!(),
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
        && (!wheel(trigger)
            || (action.bind.walk == (0, 0) && action.bind.bits != b::SPAWN_CLASS_PREV))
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
    if context == ControlContext::General {
        return general_keyboard_defaults(legacy);
    }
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

/// Issue #225: the General page's keyboard defaults (F1 Accept hero, F2
/// Decline hero, Tab Scoreboard), reading the dedicated F1/F2/Tab rows of
/// `legacy` rather than the arrow/wheel rows that share bits with them.
fn general_keyboard_defaults(legacy: &Bindings) -> Vec<Option<Trigger>> {
    use winit::keyboard::KeyCode as K;
    let mut used = Vec::new();
    GENERAL
        .iter()
        .copied()
        .map(|a| {
            let ok = |t: Trigger| !used.contains(&t) && accepts_trigger(a, t);
            let trigger = match a.bind.bits {
                b::HERO_ACCEPT => legacy
                    .table
                    .iter()
                    .find_map(|&(t, b)| {
                        (b.bits & b::HERO_ACCEPT != 0 && b.bits & b::SPAWN_POST_LEFT == 0 && ok(t))
                            .then_some(t)
                    })
                    .or_else(|| {
                        legacy.table.iter().find_map(|&(t, b)| {
                            (b.bits & b::HERO_ACCEPT != 0 && ok(t)).then_some(t)
                        })
                    })
                    .or_else(|| {
                        let f1 = Trigger::Key(K::F1);
                        ok(f1).then_some(f1)
                    }),
                b::HERO_DECLINE => legacy
                    .table
                    .iter()
                    .find_map(|&(t, b)| {
                        (b.bits & b::HERO_DECLINE != 0
                            && b.bits & b::SPAWN_POST_RIGHT == 0
                            && ok(t))
                        .then_some(t)
                    })
                    .or_else(|| {
                        legacy.table.iter().find_map(|&(t, b)| {
                            (b.bits & b::HERO_DECLINE != 0 && ok(t)).then_some(t)
                        })
                    })
                    .or_else(|| {
                        let f2 = Trigger::Key(K::F2);
                        ok(f2).then_some(f2)
                    }),
                b::SPAWN_CLASS_PREV => legacy
                    .table
                    .iter()
                    .find_map(|&(t, b)| {
                        (b.walk == (0, 0) && b.bits == b::SPAWN_CLASS_PREV && ok(t)).then_some(t)
                    })
                    .or_else(|| {
                        ok(crate::kbm::SCOREBOARD_KEY).then_some(crate::kbm::SCOREBOARD_KEY)
                    }),
                _ => None,
            };
            used.extend(trigger);
            trigger
        })
        .collect()
}

/// Issue #225: the active keyboard scoreboard trigger (Tab by default, or the
/// key saved on the General Controls page).
pub fn scoreboard_key(settings: &crate::profile::Settings) -> Trigger {
    let Some(row) = GENERAL
        .iter()
        .position(|a| a.bind.bits == b::SPAWN_CLASS_PREV)
    else {
        return crate::kbm::SCOREBOARD_KEY;
    };
    let saved = settings.keyboard_layouts.get(ControlContext::General);
    if keyboard(ControlContext::General, saved).is_some() {
        return saved[row];
    }
    keyboard_defaults(ControlContext::General, &settings.keyboard_bindings)
        .get(row)
        .copied()
        .flatten()
        .unwrap_or(crate::kbm::SCOREBOARD_KEY)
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

fn saved_context_keyboard(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Option<Bindings> {
    if context == ControlContext::General {
        return None;
    }
    if let Some(b) = keyboard(context, settings.keyboard_layouts.get(context)) {
        return Some(b);
    }
    // Issue #225: a Jedi with no layout of his own plays the infantry table,
    // a turret the vehicle one.
    parent(context).and_then(|p| saved_context_keyboard(p, settings))
}

fn context_live_bits(context: ControlContext, keyboard: bool) -> u32 {
    let mut bits = actions(context, keyboard)
        .into_iter()
        .fold(0, |acc, a| acc | a.bind.bits);
    // Vehicle and Turret seats keep Switch Weapon for cycling seats even though
    // it is not an editable row on those pages; a stock Jedi also blocks on
    // Reload and Switch Weapon in the sim.
    match context {
        ControlContext::Vehicle | ControlContext::Turret => bits |= b::SWITCH_WEAPON,
        ControlContext::Jedi => bits |= b::RELOAD | b::SWITCH_WEAPON,
        _ => {}
    }
    bits
}

fn general_keyboard_state(
    settings: &crate::profile::Settings,
) -> (bool, Vec<(Trigger, u32, bool)>, Trigger, bool) {
    let defaults = keyboard_defaults(ControlContext::General, &settings.keyboard_bindings);
    let saved = settings.keyboard_layouts.get(ControlContext::General);
    let has_saved = keyboard(ControlContext::General, saved).is_some();
    let mut any_custom = false;
    let mut hero_triggers = Vec::new();
    let mut board_key = crate::kbm::SCOREBOARD_KEY;
    let mut board_custom = false;
    for (i, a) in GENERAL.iter().enumerate() {
        let default = defaults.get(i).copied().flatten();
        let trigger = if has_saved { Some(saved[i]) } else { default };
        let custom = has_saved && trigger != default;
        any_custom |= custom;
        if a.bind.bits & (b::HERO_ACCEPT | b::HERO_DECLINE) != 0 {
            if let Some(t) = trigger {
                hero_triggers.push((t, a.bind.bits, custom));
            }
        } else if a.bind.bits == b::SPAWN_CLASS_PREV {
            if let Some(t) = trigger {
                board_key = t;
            }
            board_custom = custom;
        }
    }
    (any_custom, hero_triggers, board_key, board_custom)
}

fn apply_general_keyboard(
    ctx: ControlContext,
    bindings: &mut Bindings,
    hero_triggers: &[(Trigger, u32, bool)],
    strip_existing: bool,
    board_key: Trigger,
    board_custom: bool,
) {
    if strip_existing {
        const SQUAD_ONLY: u32 =
            b::SQUAD_MOVE_OUT | b::SQUAD_HOLD | b::SQUAD_AT_EASE | b::SQUAD_FOLLOW;
        let strip_hero = hero_triggers
            .iter()
            .filter(|&&(_, _, custom)| custom)
            .fold(0, |acc, &(_, bit, _)| acc | bit);
        let live_bits = context_live_bits(ctx, true);
        for (trigger, bind) in &mut bindings.table {
            bind.bits &= !strip_hero;
            if board_custom {
                if bind.walk == (0, 0) && bind.bits == b::SPAWN_CLASS_PREV && *trigger != board_key
                {
                    bind.bits = 0;
                }
                if *trigger == board_key
                    && bind.walk == (0, 0)
                    && ((bind.bits & live_bits == 0) || (bind.bits & !SQUAD_ONLY == 0))
                {
                    bind.bits = 0;
                }
            }
        }
        bindings
            .table
            .retain(|(_, bind)| bind.bits != 0 || bind.walk != (0, 0));
    }
    for &(trigger, bit, custom) in hero_triggers {
        if let Some((_, existing)) = bindings.table.iter_mut().find(|(t, _)| *t == trigger) {
            if custom || (existing.walk == (0, 0) && existing.bits & !SQUAD_OR_SPAWN == 0) {
                existing.bits |= bit;
            }
        } else {
            bindings.table.push((
                trigger,
                Bind {
                    bits: bit,
                    walk: (0, 0),
                },
            ));
        }
    }
}

/// The keyboard table context `context` plays: its own valid layout, else
/// [`fallback`] of the profile's legacy table, with the shared General hero
/// answers layered in across all five gameplay contexts (issue #225).
/// `App::refresh_context_bindings` installs it on every context change.
pub fn context_bindings(
    context: Option<ControlContext>,
    settings: &crate::profile::Settings,
) -> Bindings {
    let Some(ctx) = context else {
        return fallback(None, &settings.keyboard_bindings);
    };
    if ctx == ControlContext::General {
        return fallback(None, &settings.keyboard_bindings);
    }
    let (any_custom, hero_triggers, board_key, board_custom) = general_keyboard_state(settings);
    if let Some(mut b) = saved_context_keyboard(ctx, settings) {
        apply_general_keyboard(ctx, &mut b, &hero_triggers, false, board_key, board_custom);
        return b;
    }
    if any_custom {
        let mut b = fallback(Some(ctx), &settings.keyboard_bindings);
        apply_general_keyboard(ctx, &mut b, &hero_triggers, true, board_key, board_custom);
        return b;
    }
    fallback(Some(ctx), &settings.keyboard_bindings)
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

fn saved_context_gamepad(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Option<input::Mapping> {
    if context == ControlContext::General {
        return None;
    }
    gamepad(context, settings.gamepad_layouts.get(context))
        .or_else(|| parent(context).and_then(|p| saved_context_gamepad(p, settings)))
}

fn general_gamepad_bindings(
    settings: &crate::profile::Settings,
) -> (bool, Vec<(Button, u32, bool)>) {
    let defaults = gamepad_defaults(ControlContext::General, &settings.controller_bindings);
    let saved = settings.gamepad_layouts.get(ControlContext::General);
    let has_saved = gamepad(ControlContext::General, saved).is_some();
    let mut any_custom = false;
    let mut items = Vec::new();
    for (i, a) in GENERAL.iter().enumerate() {
        let default = defaults.get(i).copied().flatten();
        let button = if has_saved { Some(saved[i]) } else { default };
        let custom = has_saved && button != default;
        any_custom |= custom;
        if let Some(btn) = button {
            items.push((btn, a.bind.bits, custom));
        }
    }
    (any_custom, items)
}

fn apply_general_gamepad(
    ctx: ControlContext,
    mapping: &mut input::Mapping,
    items: &[(Button, u32, bool)],
    strip_existing: bool,
) {
    if strip_existing {
        let strip_hero = items
            .iter()
            .filter(|&&(_, bit, custom)| custom && bit & (b::HERO_ACCEPT | b::HERO_DECLINE) != 0)
            .fold(0, |acc, &(_, bit, _)| acc | bit);
        let board_custom = items
            .iter()
            .find_map(|&(btn, bit, custom)| (custom && bit == b::SPAWN_CLASS_PREV).then_some(btn));
        let live_bits = context_live_bits(ctx, false);
        for (button, bits) in &mut mapping.table {
            *bits &= !strip_hero;
            if let Some(board_btn) = board_custom {
                if *bits == b::SPAWN_CLASS_PREV && *button != board_btn {
                    *bits = 0;
                }
                if *button == board_btn && (*bits & live_bits == 0) {
                    *bits = 0;
                }
            }
        }
        mapping.table.retain(|(_, bits)| *bits != 0);
    }
    for &(button, bit, custom) in items {
        if let Some((_, existing)) = mapping.table.iter_mut().find(|(b, _)| *b == button) {
            // Hero answers may share squad/spawn buttons (e.g. D-pad L/R) or an
            // explicitly customized button; Scoreboard never double-fires on a
            // button already bound to a live context action (matches keyboard).
            if bit & (b::HERO_ACCEPT | b::HERO_DECLINE) != 0
                && (custom || *existing & !SQUAD_OR_SPAWN == 0)
            {
                *existing |= bit;
            }
        } else {
            mapping.table.push((button, bit));
        }
    }
}

/// The pad table context `context` plays: its own valid layout with shared
/// General controls layered in; a Jedi with none plays the infantry one
/// (issue #225). `None`: the profile's own table untouched.
pub fn context_gamepad(
    context: ControlContext,
    settings: &crate::profile::Settings,
) -> Option<input::Mapping> {
    if context == ControlContext::General {
        return None;
    }
    let (any_custom, items) = general_gamepad_bindings(settings);
    if let Some(mut m) = saved_context_gamepad(context, settings) {
        apply_general_gamepad(context, &mut m, &items, false);
        return Some(m);
    }
    if any_custom {
        let mut m = settings.controller_bindings.clone();
        apply_general_gamepad(context, &mut m, &items, true);
        return Some(m);
    }
    None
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
mod tests;
