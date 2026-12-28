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
        if context == ControlContext::General {
            for (trigger, bit) in [
                (Trigger::Key(KeyCode::F1), b::HERO_ACCEPT),
                (Trigger::Key(KeyCode::F2), b::HERO_DECLINE),
                (crate::kbm::SCOREBOARD_KEY, b::SPAWN_CLASS_PREV),
            ] {
                assert!(keys
                    .table
                    .iter()
                    .any(|&(k, bind)| k == trigger && bind.bits & bit != 0));
            }
            for (button, bit) in [
                (Button::DPadLeft, b::HERO_ACCEPT),
                (Button::DPadRight, b::HERO_DECLINE),
                (Button::Select, b::SPAWN_CLASS_PREV),
            ] {
                assert!(pad
                    .table
                    .iter()
                    .any(|&(k, bits)| k == button && bits & bit != 0));
            }
            continue;
        }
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
    let general = [
        ("Accept hero", "F1"),
        ("Decline hero", "F2"),
        ("Scoreboard", "Tab"),
    ];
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
        ("Squad at ease", "Left"),
        ("Squad follow", "Right"),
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
        (ControlContext::General, &general[..]),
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
    let base = keyboard(ControlContext::Infantry, &layout).unwrap();
    assert_eq!(&on_foot.table[..base.table.len()], &base.table[..]);
    assert!(on_foot
        .table
        .iter()
        .any(|&(t, bind)| t == Trigger::Key(KeyCode::F1) && bind.bits & b::HERO_ACCEPT != 0));
    assert!(on_foot
        .table
        .iter()
        .any(|&(t, bind)| t == Trigger::Key(KeyCode::F2) && bind.bits & b::HERO_DECLINE != 0));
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
fn a_remapped_hero_key_keeps_its_action_across_contexts() {
    let mut settings = crate::profile::Settings::default();
    let mut keys: Vec<_> = keyboard_defaults(ControlContext::General, &settings.keyboard_bindings)
        .into_iter()
        .flatten()
        .collect();
    let row = actions(ControlContext::General, true)
        .iter()
        .position(|a| a.bind.bits & b::HERO_ACCEPT != 0)
        .unwrap();
    keys[row] = Trigger::Key(KeyCode::KeyY);
    settings
        .keyboard_layouts
        .set(ControlContext::General, keys.clone());
    assert!(settings
        .keyboard_layouts
        .get(ControlContext::Vehicle)
        .is_empty());
    let mapped = keyboard(ControlContext::General, &keys).unwrap();
    assert!(mapped.table.iter().any(|&(key, bind)| {
        key == Trigger::Key(KeyCode::KeyY) && bind.bits & b::HERO_ACCEPT != 0
    }));
    assert!(mapped
        .table
        .iter()
        .all(|(_, bind)| bind.bits & b::SPAWN_ACCEPT == 0));
    for ctx in [
        ControlContext::Infantry,
        ControlContext::Jedi,
        ControlContext::Vehicle,
        ControlContext::Starfighter,
        ControlContext::Turret,
    ] {
        let active = context_bindings(Some(ctx), &settings);
        assert!(active.table.iter().any(|&(key, bind)| {
            key == Trigger::Key(KeyCode::KeyY) && bind.bits & b::HERO_ACCEPT != 0
        }));
    }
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
            !label.starts_with("Key") && !label.starts_with("Digit") && !label.starts_with("Arrow"),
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
    let base = keyboard(Jedi, &layout).unwrap();
    assert_eq!(&played.table[..base.table.len()], &base.table[..]);
    let right = Trigger::Mouse(winit::event::MouseButton::Right);
    assert!(played
        .table
        .iter()
        .any(|&(t, bind)| t == right && bind.bits == b::SECONDARY_FIRE));
    assert!(played
        .table
        .iter()
        .any(|&(t, bind)| t == Trigger::Key(KeyCode::F1) && bind.bits & b::HERO_ACCEPT != 0));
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

/// Issue #225: saving a custom layout in any of the five gameplay contexts
/// keeps the shared General hero answers (F1/F2 on keyboard, D-pad L/R and
/// Select on gamepad) working, while Infantry and Jedi keep only squad
/// orders on their own squad rows.
#[test]
fn saved_layout_in_each_context_can_answer_a_hero_offer() {
    use crate::kbm::Kbm;
    use crate::profile::Settings;
    use core::sim::PadState;
    use ControlContext::{Infantry, Jedi, Starfighter, Turret, Vehicle};

    let press = |bindings: &Bindings, key: KeyCode| {
        let mut k = Kbm::default();
        k.set_bindings(bindings);
        k.press(Trigger::Key(key), true);
        k.pad(PadState::default()).buttons
    };

    for ctx in [Infantry, Jedi, Vehicle, Starfighter, Turret] {
        let mut settings = Settings::default();
        let mut kb: Vec<Trigger> = keyboard_layout(ctx, &settings)
            .into_iter()
            .flatten()
            .collect();
        // Customize one key so this is a real saved layout.
        let last = kb.len() - 1;
        kb[last] = Trigger::Key(KeyCode::KeyH);
        settings.keyboard_layouts.set(ctx, kb);

        let active = context_bindings(Some(ctx), &settings);
        assert_eq!(
            press(&active, KeyCode::F1) & b::HERO_ACCEPT,
            b::HERO_ACCEPT,
            "{ctx:?}: F1 accepts hero"
        );
        assert_eq!(
            press(&active, KeyCode::F2) & b::HERO_DECLINE,
            b::HERO_DECLINE,
            "{ctx:?}: F2 declines hero"
        );
        if matches!(ctx, Infantry | Jedi) {
            assert_eq!(
                press(&active, KeyCode::ArrowLeft),
                b::SQUAD_AT_EASE,
                "{ctx:?}: ArrowLeft keeps squad order only"
            );
            assert_eq!(
                press(&active, KeyCode::ArrowRight),
                b::SQUAD_FOLLOW,
                "{ctx:?}: ArrowRight keeps squad order only"
            );
        }

        let mut pad: Vec<Button> = gamepad_layout(ctx, &settings)
            .into_iter()
            .flatten()
            .collect();
        pad.swap(0, 1);
        settings.gamepad_layouts.set(ctx, pad);
        let mapped = context_gamepad(ctx, &settings).expect("saved pad layout");
        let pad_bits = |button: Button| {
            mapped
                .table
                .iter()
                .filter(|(b, _)| *b == button)
                .fold(0, |a, (_, bits)| a | bits)
        };
        assert_ne!(
            pad_bits(Button::DPadLeft) & b::HERO_ACCEPT,
            0,
            "{ctx:?}: DPadLeft accepts hero"
        );
        assert_ne!(
            pad_bits(Button::DPadRight) & b::HERO_DECLINE,
            0,
            "{ctx:?}: DPadRight declines hero"
        );
        assert_ne!(
            pad_bits(Button::Select) & b::SPAWN_CLASS_PREV,
            0,
            "{ctx:?}: Select shows scoreboard"
        );
        if matches!(ctx, Infantry | Jedi) {
            assert_ne!(pad_bits(Button::DPadLeft) & b::SQUAD_AT_EASE, 0);
            assert_ne!(pad_bits(Button::DPadRight) & b::SQUAD_FOLLOW, 0);
        }
    }
}

/// Issue #225: remapping the General page applies to every gameplay context
/// whether that context has a saved layout or uses the stock fallback, and
/// old profiles without a `general` field load cleanly and keep their keys.
#[test]
fn remapped_general_controls_and_old_layouts_work_across_contexts() {
    use crate::profile::Settings;
    use ControlContext::{General, Infantry, Jedi, Starfighter, Turret, Vehicle};

    let mut settings = Settings::default();
    settings.keyboard_layouts.set(
        General,
        vec![
            Trigger::Key(KeyCode::KeyY),
            Trigger::Key(KeyCode::KeyN),
            Trigger::Key(KeyCode::KeyB),
        ],
    );
    assert_eq!(scoreboard_key(&settings), Trigger::Key(KeyCode::KeyB));
    for ctx in [Infantry, Jedi, Vehicle, Starfighter, Turret] {
        let active = context_bindings(Some(ctx), &settings);
        let bits = |k: KeyCode| {
            active
                .table
                .iter()
                .filter(|(t, _)| *t == Trigger::Key(k))
                .fold(0, |a, (_, bind)| a | bind.bits)
        };
        assert_ne!(bits(KeyCode::KeyY) & b::HERO_ACCEPT, 0, "{ctx:?}");
        assert_ne!(bits(KeyCode::KeyN) & b::HERO_DECLINE, 0, "{ctx:?}");
        assert_eq!(bits(KeyCode::F1) & b::HERO_ACCEPT, 0, "{ctx:?}");
        assert_eq!(bits(KeyCode::F2) & b::HERO_DECLINE, 0, "{ctx:?}");
        assert_eq!(bits(KeyCode::ArrowLeft) & b::HERO_ACCEPT, 0, "{ctx:?}");
        assert_eq!(bits(KeyCode::Tab) & b::SPAWN_CLASS_PREV, 0, "{ctx:?}");
    }

    // Remapping Accept hero onto ArrowLeft still shares it with Squad at ease.
    let mut shared = Settings::default();
    let inf: Vec<Trigger> = keyboard_defaults(Infantry, &Bindings::default())
        .into_iter()
        .flatten()
        .collect();
    shared.keyboard_layouts.set(Infantry, inf);
    shared.keyboard_layouts.set(
        General,
        vec![
            Trigger::Key(KeyCode::ArrowLeft),
            Trigger::Key(KeyCode::ArrowRight),
            Trigger::Key(KeyCode::Tab),
        ],
    );
    let active = context_bindings(Some(Infantry), &shared);
    let left_bits = active
        .table
        .iter()
        .filter(|(t, _)| *t == Trigger::Key(KeyCode::ArrowLeft))
        .fold(0, |a, (_, bind)| a | bind.bits);
    assert_eq!(left_bits, b::SQUAD_AT_EASE | b::HERO_ACCEPT);

    // Gamepad General remap works across all five contexts on stock tables,
    // without double-firing Scoreboard on active combat buttons.
    let mut pad_only = Settings::default();
    pad_only.gamepad_layouts.set(
        General,
        vec![Button::DPadUp, Button::DPadDown, Button::West],
    );
    for ctx in [Infantry, Jedi, Vehicle, Starfighter, Turret] {
        let mapped = context_gamepad(ctx, &pad_only).expect("general pad remap");
        let bits = |btn: Button| {
            mapped
                .table
                .iter()
                .filter(|(b, _)| *b == btn)
                .fold(0, |a, (_, bits)| a | bits)
        };
        assert_ne!(bits(Button::DPadUp) & b::HERO_ACCEPT, 0, "{ctx:?}");
        assert_ne!(bits(Button::DPadDown) & b::HERO_DECLINE, 0, "{ctx:?}");
        assert_eq!(bits(Button::DPadLeft) & b::HERO_ACCEPT, 0, "{ctx:?}");
        assert_eq!(bits(Button::Select) & b::SPAWN_CLASS_PREV, 0, "{ctx:?}");
        if matches!(ctx, Vehicle | Starfighter | Turret) {
            // West (Reload on foot) is unused in vehicles/flyers/turrets, so it
            // cleanly becomes Scoreboard there.
            assert_eq!(bits(Button::West), b::SPAWN_CLASS_PREV, "{ctx:?}");
        } else {
            // On Infantry/Jedi, West stays bound to Reload/stock without double-firing Scoreboard.
            assert_eq!(
                bits(Button::West) & b::SPAWN_CLASS_PREV,
                0,
                "{ctx:?}: West stays combat-only on foot"
            );
        }
    }

    // Editing only Accept hero on General must not hijack a saved Vehicle
    // layout's Select = Exit vehicle or a saved Infantry layout's F1 = Reload.
    let mut isolated = Settings::default();
    let mut veh_pad: Vec<Button> = gamepad_defaults(Vehicle, &input::Mapping::default())
        .into_iter()
        .flatten()
        .collect();
    let exit_row = actions(Vehicle, false)
        .iter()
        .position(|a| a.bind.bits == b::ACTION)
        .unwrap();
    veh_pad[exit_row] = Button::Select;
    isolated.gamepad_layouts.set(Vehicle, veh_pad);
    isolated.gamepad_layouts.set(
        General,
        vec![Button::DPadUp, Button::DPadRight, Button::Select],
    );
    let mapped = context_gamepad(Vehicle, &isolated).unwrap();
    let select_bits = mapped
        .table
        .iter()
        .filter(|(b, _)| *b == Button::Select)
        .fold(0, |a, (_, bits)| a | bits);
    assert_eq!(
        select_bits,
        b::ACTION,
        "Select keeps Exit vehicle alone when only Accept hero changed"
    );

    let mut inf_kb: Vec<Trigger> = keyboard_defaults(Infantry, &Bindings::default())
        .into_iter()
        .flatten()
        .collect();
    let reload_row = actions(Infantry, true)
        .iter()
        .position(|a| a.bind.bits == b::RELOAD)
        .unwrap();
    inf_kb[reload_row] = Trigger::Key(KeyCode::F1);
    isolated.keyboard_layouts.set(Infantry, inf_kb);
    isolated.keyboard_layouts.set(
        General,
        vec![
            Trigger::Key(KeyCode::F1),
            Trigger::Key(KeyCode::F2),
            Trigger::Key(KeyCode::KeyB),
        ],
    );
    let active = context_bindings(Some(Infantry), &isolated);
    let f1_bits = active
        .table
        .iter()
        .filter(|(t, _)| *t == Trigger::Key(KeyCode::F1))
        .fold(0, |a, (_, bind)| a | bind.bits);
    assert_eq!(
        f1_bits,
        b::RELOAD,
        "F1 keeps Reload alone when only Scoreboard changed on General"
    );

    // Old RON without `general` deserializes and omits `general` when empty.
    let old: Layouts<Trigger> =
        ron::from_str("(infantry: [], vehicle: [], starfighter: [])").unwrap();
    assert!(old.general.is_empty());
    assert!(!ron::to_string(&old).unwrap().contains("general"));
    assert!(ron::to_string(&settings.keyboard_layouts)
        .unwrap()
        .contains("general"));
}
