use super::*;
use crate::walk::WalkSim;
use core::sim::InputLog;
use glam::Vec3;

#[test]
fn tutorial_followup_modal_discards_mouse_preview_and_resume_turn() {
    let mut k = grabbed();
    k.motion(300.0, -100.0);
    assert!(k.look().has_look());
    k.clear_look();
    assert!(!k.look().has_look());
    assert_eq!(menu_key(KeyCode::Tab), MENU_MAP);
    assert_ne!(menu_bits(MENU_MAP, false) & MENU_MAP, 0);
    assert_ne!(menu_bits(menu_key(KeyCode::KeyE), false) & MENU_DETAILS, 0);
}

#[test]
fn wasd_and_q_e_drive_the_shell_menus() {
    let bits = |code| letter_menu_bits(menu_key(code));
    for (code, bit) in [
        (KeyCode::KeyW, 1),
        (KeyCode::KeyS, 2),
        (KeyCode::KeyA, 4),
        (KeyCode::KeyD, 8),
        (KeyCode::KeyQ, MENU_L1),
        (KeyCode::KeyE, MENU_R1),
    ] {
        assert_eq!(bits(code), bit, "{code:?}");
        // Without the letters (a battle, a text box) none is an arrow or a tab.
        let plain = menu_bits(menu_key(code), false);
        assert_eq!(plain & (15 | MENU_L1 | MENU_R1), 0, "{code:?}");
    }
    assert_eq!(bits(KeyCode::KeyP), 0);
    // The pause menu reads W's and S's fresh presses.
    let held = menu_bits(menu_key(KeyCode::KeyW), false);
    assert_eq!(nav_edges(menu_edges(held, 0, 0, false)), 1);
    assert_eq!(nav_edges(menu_edges(held, held, 0, false)), 0);
    assert_eq!(nav_edges(MENU_NAV_DOWN), 2);
}

#[test]
fn p_is_the_galactic_conquest_shop_key() {
    assert_eq!(menu_key(KeyCode::KeyP), MENU_SHOP);
    let held = menu_bits(menu_key(KeyCode::KeyP), true);
    assert_eq!(held, MENU_SHOP);
    // A fresh press is an edge; holding it is not.
    assert_eq!(menu_edges(held, 0, 0, false), MENU_SHOP);
    assert_eq!(menu_edges(held, held, 0, false), 0);
}

#[test]
fn saved_wheel_movement_is_repaired_before_sampling() {
    let mut settings = crate::profile::Settings::default();
    let table = &mut settings.keyboard_bindings.table;
    let wheel = table
        .iter()
        .position(|(t, _)| *t == Trigger::WheelDown)
        .unwrap();
    let old = table[0].0;
    table[0].0 = Trigger::WheelDown;
    table[wheel].0 = old;
    let saved = ron::to_string(&settings).unwrap();
    let loaded: crate::profile::Settings = ron::from_str(&saved).unwrap();
    assert_eq!(loaded.keyboard_bindings, Bindings::default());
    let mut k = Kbm::default();
    k.follow(&loaded);
    k.wheel(-1.0);
    assert_eq!(k.pad(PadState::default()).ly, 0);
    k.press(Trigger::Key(KeyCode::KeyW), true);
    assert_eq!(k.pad(PadState::default()).ly, i16::MAX);
}

#[test]
fn invalid_saved_keyboard_actions_and_conflicts_restore_defaults() {
    let valid = Bindings::default();
    let mut duplicate = valid.clone();
    duplicate.table[1].0 = duplicate.table[0].0;
    let mut unknown_action = valid.clone();
    unknown_action.table[0].1.bits |= buttons::RESPAWN;
    let mut missing = valid.clone();
    missing.table.pop();
    let mut repeated_action = valid.clone();
    repeated_action.table[1].1 = repeated_action.table[0].1;
    let mut invalid_walk = valid.clone();
    invalid_walk.table[0].1.walk = (0, 127);
    let mut reserved = valid.clone();
    reserved.table[0].0 = Trigger::Key(KeyCode::Escape);
    for bindings in [
        duplicate,
        unknown_action,
        missing,
        repeated_action,
        invalid_walk,
        reserved,
    ] {
        let settings = crate::profile::Settings {
            keyboard_bindings: bindings,
            ..Default::default()
        };
        let loaded: crate::profile::Settings =
            ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
        assert_eq!(loaded.keyboard_bindings, valid);
    }
}

#[test]
fn escape_stays_available_for_menu_recovery() {
    let mut bindings = Bindings::default();
    let before = bindings.clone();
    assert!(!bindings.remap(0, Trigger::Key(KeyCode::Escape)));
    assert_eq!(bindings, before);
}

#[test]
fn a_valid_reordered_saved_keyboard_layout_drives_the_remapped_action() {
    let mut settings = crate::profile::Settings::default();
    assert!(settings
        .keyboard_bindings
        .remap(0, Trigger::Key(KeyCode::KeyP)));
    settings.keyboard_bindings.table.reverse();
    let loaded: crate::profile::Settings =
        ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
    assert_eq!(loaded, settings);
    let mut k = Kbm::default();
    k.follow(&loaded);
    k.set_bindings(&loaded.keyboard_bindings);
    k.press(Trigger::Key(KeyCode::KeyW), true);
    assert_eq!(k.pad(PadState::default()).ly, 0);
    k.press(Trigger::Key(KeyCode::KeyP), true);
    assert_eq!(k.pad(PadState::default()).ly, i16::MAX);
    k.press(Trigger::Key(KeyCode::KeyP), false);
    assert_eq!(k.pad(PadState::default()).ly, 0);
}

#[test]
fn remapping_swaps_conflicts_and_releases_old_held_keys() {
    let mut k = Kbm::default();
    let mut settings = crate::profile::Settings::default();
    k.press(Trigger::Key(KeyCode::KeyW), true);
    assert!(k.pad(PadState::default()).ly > 0);
    settings
        .keyboard_bindings
        .remap(0, Trigger::Key(KeyCode::KeyS));
    k.follow(&settings);
    k.set_bindings(&settings.keyboard_bindings);
    assert_eq!(k.pad(PadState::default()).ly, 0);
    k.press(Trigger::Key(KeyCode::KeyS), true);
    assert!(k.pad(PadState::default()).ly > 0);
    k.press(Trigger::Key(KeyCode::KeyS), false);
    k.press(Trigger::Key(KeyCode::KeyW), true);
    assert!(k.pad(PadState::default()).ly < 0);
}

#[test]
fn wheel_cannot_be_assigned_to_held_movement_directly_or_by_swap() {
    let mut bindings = Bindings::default();
    let original = bindings.clone();
    let wheel = bindings
        .table
        .iter()
        .position(|(t, _)| *t == Trigger::WheelDown)
        .unwrap();
    assert!(!bindings.remap(0, Trigger::WheelDown));
    assert!(!bindings.remap(wheel, Trigger::Key(KeyCode::KeyW)));
    assert_eq!(bindings, original);
}

fn grabbed() -> Kbm {
    Kbm {
        grabbed: true,
        ..Kbm::default()
    }
}

#[test]
fn every_bit_the_pad_presses_has_a_key_or_button() {
    let pad = input::Mapping::ps2_default()
        .table
        .iter()
        .fold(0, |a, (_, b)| a | b);
    let pad = pad
        | buttons::SPAWN_POST_UP
        | buttons::SPAWN_POST_DOWN
        | buttons::SPAWN_POST_LEFT
        | buttons::SPAWN_POST_RIGHT;
    let kbm = Bindings::pc_default()
        .table
        .iter()
        .fold(0, |a, (_, b)| a | b.bits);
    assert_eq!(pad & !kbm, 0, "unbound: {:#x}", pad & !kbm);
}

#[test]
fn a_saved_layout_from_before_the_viewpoint_key_keeps_its_remaps() {
    let mut saved = Bindings::pc_default();
    saved.table.retain(|(_, b)| b.bits != buttons::VIEW_TOGGLE);
    assert!(saved.remap(0, Trigger::Key(KeyCode::KeyI)));
    assert!(!saved.is_valid());
    let upgraded = saved.clone().with_new_actions();
    assert!(upgraded.is_valid());
    assert_eq!(upgraded.table[0].0, Trigger::Key(KeyCode::KeyI));
    assert!(upgraded.table.contains(&(
        Trigger::Key(KeyCode::KeyV),
        Bind::bits(buttons::VIEW_TOGGLE)
    )));
}

#[test]
fn existing_layouts_pick_up_both_starfighter_maneuver_keys() {
    let mut saved = Bindings::pc_default();
    saved
        .table
        .retain(|(_, bind)| bind.bits & (buttons::FLYER_TRICK | buttons::FLYER_REVERSE) == 0);
    assert!(saved.remap(0, Trigger::Key(KeyCode::AltLeft)));
    let upgraded = saved.with_new_actions();
    assert!(upgraded.is_valid());
    assert_eq!(upgraded.table[0].0, Trigger::Key(KeyCode::AltLeft));
    for button in [buttons::FLYER_TRICK, buttons::FLYER_REVERSE] {
        assert!(upgraded.table.iter().any(|(_, bind)| bind.bits == button));
    }
}

#[test]
fn a_controller_alone_passes_through_untouched() {
    let mut k = Kbm::default();
    let pad = PadState {
        lx: -1200,
        ly: 30000,
        rx: 500,
        ry: -9000,
        buttons: buttons::FIRE | buttons::ZOOM,
        ..PadState::default()
    };
    assert_eq!(k.pad(pad), pad);
    assert_eq!(k.pad(PadState::default()), PadState::default());
}

#[test]
fn wasd_walks_at_full_stick_and_a_diagonal_is_unit_length() {
    let mut k = Kbm::default();
    k.press(Trigger::Key(KeyCode::KeyW), true);
    let p = k.pad(PadState::default());
    assert_eq!((p.lx, p.ly), (0, i16::MAX));
    assert!(p.pressed(buttons::SPAWN_POST_UP));
    k.press(Trigger::Key(KeyCode::KeyA), true);
    let p = k.pad(PadState::default());
    let (x, y) = (PadState::axis(p.lx), PadState::axis(p.ly));
    assert!((x * x + y * y - 1.0).abs() < 1e-3 && x < 0.0 && y > 0.0);
    k.press(Trigger::Key(KeyCode::KeyD), true);
    let p = k.pad(PadState::default());
    assert_eq!(p.lx, 0, "left and right cancel");
    k.press(Trigger::Key(KeyCode::KeyA), false);
    k.press(Trigger::Key(KeyCode::KeyD), false);
    let stick = PadState {
        lx: -20000,
        ly: -5000,
        ..PadState::default()
    };
    let p = k.pad(stick);
    assert_eq!((p.lx, p.ly), (-20000, i16::MAX), "the stronger push wins");
}

#[test]
fn a_tap_shorter_than_a_tick_reaches_the_next_tick() {
    let mut k = Kbm::default();
    k.tap(Trigger::Key(KeyCode::KeyE));
    k.wheel(-1.0);
    let p = k.pad(PadState::default());
    assert!(p.pressed(buttons::ACTION) && p.pressed(buttons::SWITCH_WEAPON));
    k.consumed(&p, 0);
    assert!(k.pad(PadState::default()).pressed(buttons::ACTION));
    k.consumed(&p, 1);
    assert_eq!(k.pad(PadState::default()).buttons, 0);
    k.press(Trigger::Mouse(MouseButton::Left), true);
    k.consumed(&p, 2);
    assert!(k.pad(PadState::default()).pressed(buttons::FIRE), "held");
}

#[test]
fn motion_counts_only_while_grabbed_and_follows_sensitivity_and_invert() {
    let mut k = Kbm::default();
    k.motion(100.0, 100.0);
    assert!(!k.pad(PadState::default()).has_look());
    let mut k = grabbed();
    k.sensitivity = 2.0;
    k.motion(100.0, -50.0);
    let p = k.pad(PadState::default());
    let (yaw, pitch) = p.look();
    assert!((f64::from(yaw) - 100.0 * 2.0 * RAD_PER_COUNT).abs() < 1e-4);
    assert!(pitch > 0.0, "the mouse pushed away looks up");
    assert!(p.mouse_aim());
    k.consumed(&p, 1);
    assert!(!k.pad(PadState::default()).has_look());
    k.invert_y = true;
    k.motion(0.0, -50.0);
    assert!(k.pad(PadState::default()).look().1 < 0.0);
}

#[test]
fn a_deflected_right_stick_takes_the_aim_back_from_the_mouse() {
    let mut k = grabbed();
    k.motion(3.0, 0.0);
    assert!(k.pad(PadState::default()).mouse_aim());
    let stick = PadState {
        rx: 8000,
        ..PadState::default()
    };
    let p = k.pad(stick);
    assert!(!p.mouse_aim());
    k.consumed(&p, 1);
    assert!(!k.pad(PadState::default()).mouse_aim());
}

#[test]
fn a_frames_motion_reaches_one_tick_and_the_record_replays() {
    let mut k = grabbed();
    let mut walk = WalkSim::new(5, Vec3::ZERO, None);
    let mut replay = WalkSim::new(5, Vec3::ZERO, None);
    let start = walk.sim.units[walk.player.index as usize].soldier.yaw;
    let mut log = InputLog::default();
    let mut moved = 0.0f64;
    let dt = 1.0 / 144.0;
    for f in 0..432 {
        let dx = f64::from((f * 37) % 23) - 6.0;
        k.motion(dx, 0.0);
        moved += dx * RAD_PER_COUNT;
        if f % 50 < 20 {
            k.press(Trigger::Key(KeyCode::KeyW), true);
        } else {
            k.press(Trigger::Key(KeyCode::KeyW), false);
        }
        let pad = k.pad(PadState::default());
        let mut first = Some(pad);
        let ticks = walk.advance_with(dt, &[pad], |_| {
            let p = first.take().unwrap_or(PadState {
                mx: 0,
                my: 0,
                ..pad
            });
            log.ticks.push(p);
        });
        k.consumed(&pad, ticks);
    }
    let yaw = walk.sim.units[walk.player.index as usize].soldier.yaw;
    let left = k.pad(PadState::default()).look().0;
    let drawn = f64::from(start - yaw) + f64::from(left);
    assert!(
        (drawn - moved).abs() < 1e-3,
        "turned {drawn}, moved {moved}"
    );
    for pads in log.frames() {
        replay.step_tick(pads);
    }
    assert_eq!(replay.sim.hash(), walk.sim.hash());
}

#[test]
fn a_steady_mouse_turns_the_blended_view_evenly_through_the_ticks() {
    let mut k = grabbed();
    let mut walk = WalkSim::new(5, Vec3::ZERO, None);
    walk.blend.on = true;
    for _ in 0..60 {
        walk.step_tick(&[PadState::default()]);
    }
    k.press(Trigger::Key(KeyCode::KeyW), true);
    let step = 10.0 * RAD_PER_COUNT as f32;
    let mut last: Option<f32> = None;
    let mut ticked = 0;
    for _ in 0..60 {
        k.motion(10.0, 0.0);
        let pad = k.pad(PadState::default());
        let ticks = walk.advance_with(1.0 / 144.0, &[pad], |_| {});
        k.consumed(&pad, ticks);
        ticked += ticks;
        crate::render_blend::blend_in_looking(&mut walk, &k.look());
        let yaw = walk.camera().yaw;
        walk.blend_out();
        if let Some(l) = last {
            assert!(
                (l - yaw - step).abs() < 1e-4,
                "turned {} after {ticks} ticks",
                l - yaw
            );
        }
        last = Some(yaw);
    }
    assert!(ticked >= 10);
}

#[test]
fn grab_tries_locked_then_confined_and_only_marks_success() {
    for locked_works in [true, false] {
        let mut k = Kbm::default();
        k.click_in();
        let mut tried = Vec::new();
        k.sync_grab_with(true, |mode| {
            tried.push(mode);
            if mode == CursorGrabMode::Locked && !locked_works {
                Err(())
            } else {
                Ok(())
            }
        })
        .unwrap();
        let expected = if locked_works {
            vec![CursorGrabMode::Locked]
        } else {
            vec![CursorGrabMode::Locked, CursorGrabMode::Confined]
        };
        assert_eq!(tried, expected);
        assert!(k.grabbed());
    }
}

#[test]
fn failed_grabs_stay_visible_and_do_not_accept_look_or_retry_without_click() {
    let mut k = Kbm::default();
    k.click_in();
    let mut tried = Vec::new();
    assert!(k
        .sync_grab_with(true, |mode| {
            tried.push(mode);
            Err(())
        })
        .is_err());
    assert_eq!(tried, [CursorGrabMode::Locked, CursorGrabMode::Confined]);
    assert!(!k.grabbed());
    k.motion(100.0, 100.0);
    assert!(!k.look().has_look());
    k.sync_grab_with(true, |_| -> Result<(), ()> {
        panic!("retried without a click")
    })
    .unwrap();
    k.click_in();
    k.sync_grab_with(true, |_| Ok::<_, ()>(())).unwrap();
    assert!(k.grabbed());
}

#[test]
fn pause_menus_and_focus_loss_release_motion_and_require_a_new_click() {
    let mut k = Kbm::default();
    k.click_in();
    k.sync_grab_with(true, |_| Ok::<_, ()>(())).unwrap();
    k.motion(100.0, 100.0);
    let mut tried = Vec::new();
    k.sync_grab_with(false, |mode| {
        tried.push(mode);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(tried, [CursorGrabMode::None]);
    assert!(!k.grabbed());
    assert!(!k.look().has_look());
    k.sync_grab_with(true, |_| -> Result<(), ()> {
        panic!("regrabbed without click")
    })
    .unwrap();
    k.click_in();
    k.sync_grab_with(false, |_| -> Result<(), ()> { panic!("grabbed in a menu") })
        .unwrap();
    k.sync_grab_with(true, |_| -> Result<(), ()> { panic!("kept a menu click") })
        .unwrap();
}

/// Issue #172: after a display mode change the cached grab is not trusted:
/// the next sync locks again in play, and in a menu releases a lock the
/// system may still hold instead of taking "not grabbed" as already true.
#[test]
fn a_forgotten_grab_always_sends_its_next_request() {
    let mut k = Kbm::default();
    k.click_in();
    k.sync_grab_with(true, |_| Ok::<_, ()>(())).unwrap();
    assert!(k.grabbed());
    k.forget_grab();
    assert!(!k.grabbed());
    let mut tried = Vec::new();
    k.sync_grab_with(true, |mode| {
        tried.push(mode);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(tried, [CursorGrabMode::Locked], "play locks again");
    k.forget_grab();
    tried.clear();
    k.sync_grab_with(false, |mode| {
        tried.push(mode);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(tried, [CursorGrabMode::None], "a pause menu releases");
    k.sync_grab_with(false, |_| -> Result<(), ()> { panic!("released twice") })
        .unwrap();
}

#[test]
fn legacy_viewpoint_migration_keeps_a_remap_onto_v_when_loading_a_profile() {
    let mut settings = crate::profile::Settings::default();
    settings
        .keyboard_bindings
        .table
        .retain(|(_, bind)| bind.bits != buttons::VIEW_TOGGLE);
    assert!(settings
        .keyboard_bindings
        .remap(0, Trigger::Key(KeyCode::KeyV)));
    let previous = settings.keyboard_bindings.table.clone();
    let loaded: crate::profile::Settings =
        ron::from_str(&ron::to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        &loaded.keyboard_bindings.table[..previous.len()],
        previous.as_slice()
    );
    assert!(loaded.keyboard_bindings.is_valid());
    let (view_key, _) = loaded
        .keyboard_bindings
        .table
        .iter()
        .find(|(_, bind)| bind.bits == buttons::VIEW_TOGGLE)
        .unwrap();
    assert_ne!(*view_key, Trigger::Key(KeyCode::KeyV));
    let mut input = Kbm::default();
    input.follow(&loaded);
    input.set_bindings(&loaded.keyboard_bindings);
    input.press(Trigger::Key(KeyCode::KeyV), true);
    let moving = input.pad(PadState::default());
    assert_eq!(moving.ly, i16::MAX);
    assert!(!moving.pressed(buttons::VIEW_TOGGLE));
    input.press(*view_key, true);
    assert!(input.pad(PadState::default()).pressed(buttons::VIEW_TOGGLE));
}

/// A and D are value steps in every screen's bits, and nothing else's edge.
#[test]
fn a_and_d_are_the_menu_value_steps() {
    let bits = |code| menu_bits(menu_key(code), false);
    assert_eq!(bits(KeyCode::KeyA), MENU_ADJUST_LEFT);
    assert_eq!(bits(KeyCode::KeyD), MENU_ADJUST_RIGHT);
    // The arrows stay the arms the Morse matcher reads.
    assert_eq!(
        bits(KeyCode::ArrowLeft) & (MENU_ADJUST_LEFT | MENU_ADJUST_RIGHT),
        0
    );
}

/// A held D-pad or arrow does not latch a half-tilted stick into a value step,
/// while a stick that is already stepping keeps its latch down to the release point.
#[test]
fn a_held_morse_key_never_latches_the_stick() {
    let half_left = -(input::STICK_ARM_ON + input::STICK_ARM_OFF) / 2.0;
    let arm = |prev| input::stick_arms(half_left, 0.0, stick_latch(prev));
    assert_eq!(arm(4), 0, "the D-pad's Left alone");
    assert_eq!(arm(4 | MENU_ADJUST_LEFT), 4, "the stick's own Left");
    assert_eq!(input::stick_arms(0.0, half_left, stick_latch(2)), 2);
}

/// A spawn-screen pick waits like a tap: kept through a frame that steps
/// no tick, taken by the first tick that does, and dropped while paused.
#[test]
fn a_screen_pick_waits_for_a_tick_like_a_tap() {
    use core::sim::ScreenPick;
    let mut k = Kbm::default();
    k.set_pick(ScreenPick::Side(2));
    let pad = k.pad(PadState::default());
    assert_eq!(pad.pick, Some(ScreenPick::Side(2)));
    k.consumed(&pad, 0);
    let pad = k.pad(PadState::default());
    assert_eq!(pad.pick, Some(ScreenPick::Side(2)), "no tick: kept");
    k.consumed(&pad, 1);
    assert_eq!(k.pad(PadState::default()).pick, None, "taken");
    k.set_pick(ScreenPick::Post(3));
    k.drop_taps();
    assert_eq!(k.pad(PadState::default()).pick, None, "paused: dropped");
}

fn flying() -> Kbm {
    let mut k = Kbm::default();
    k.click_in();
    let _ = k.sync_grab_with(true, |_| Ok::<(), ()>(()));
    assert!(k.grabbed());
    k
}

fn flown_tick(k: &mut Kbm, dx: f64, dy: f64) -> PadState {
    k.motion(dx, dy);
    let pad = k.flyer_pad(PadState::default());
    k.consumed(&pad, 1);
    pad
}

#[test]
fn a_flyer_keeps_steering_after_a_held_mouse_move_stops() {
    let mut k = flying();
    let mut pad = PadState::default();
    for _ in 0..6 {
        pad = flown_tick(&mut k, 34.0, 0.0);
    }
    let moving = PadState::axis(pad.rx);
    assert!((moving - 0.498).abs() < 0.001, "{moving}");
    assert_eq!((pad.mx, pad.my), (0, 0), "no look delta in flight");
    for _ in 0..300 {
        pad = flown_tick(&mut k, 0.0, 0.0);
    }
    assert_eq!(PadState::axis(pad.rx), moving, "still steering 10 s later");
    assert_eq!(pad.ry, 0);
}

#[test]
fn a_short_flick_does_not_hold() {
    let mut k = flying();
    let first = flown_tick(&mut k, 34.0, 0.0);
    assert!(first.rx > 0);
    let echo = flown_tick(&mut k, 0.0, 0.0);
    assert_eq!(echo.rx, first.rx, "a quiet read repeats the last move once");
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, 0);
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, 0);
}

#[test]
fn moving_back_cancels_the_held_steering() {
    let mut k = flying();
    for _ in 0..6 {
        flown_tick(&mut k, 34.0, 0.0);
    }
    flown_tick(&mut k, 0.0, 0.0);
    let eased = flown_tick(&mut k, -4.0, 0.0);
    let held = PadState::axis(flown_tick(&mut k, 0.0, 0.0).rx);
    assert!(held > 0.0 && held < 0.498, "{held} after {}", eased.rx);
    for _ in 0..3 {
        flown_tick(&mut k, -4.0, 0.0);
    }
    flown_tick(&mut k, 0.0, 0.0);
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, 0, "back at rest");
    for _ in 0..6 {
        flown_tick(&mut k, -4.0, 0.0);
    }
    let reversed = flown_tick(&mut k, 0.0, 0.0).rx;
    assert!(reversed < 0, "going on past rest steers the other way");
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, reversed);
}

#[test]
fn steering_tops_out_and_follows_sensitivity_and_invert() {
    let mut k = flying();
    let mut pad = PadState::default();
    for _ in 0..6 {
        pad = flown_tick(&mut k, 200.0, -20.0);
    }
    assert_eq!(PadState::axis(pad.rx), 1.0);
    assert!(pad.ry > 0, "the mouse pushed away raises the stick");
    let mut k = flying();
    k.invert_y = true;
    assert!(flown_tick(&mut k, 0.0, -20.0).ry < 0);
    let mut k = flying();
    k.sensitivity = 2.0;
    let pad = flown_tick(&mut k, 34.0, 0.0);
    assert!((PadState::axis(pad.rx) - 0.996).abs() < 0.002);
}

#[test]
fn leaving_the_seat_or_losing_the_pointer_or_a_firm_stick_lets_go() {
    let mut k = flying();
    for _ in 0..6 {
        flown_tick(&mut k, 34.0, 0.0);
    }
    assert_eq!(k.pad(PadState::default()).rx, 0);
    assert_eq!(
        flown_tick(&mut k, 0.0, 0.0).rx,
        0,
        "on foot resets the hold"
    );
    for _ in 0..6 {
        flown_tick(&mut k, 34.0, 0.0);
    }
    let stick = PadState {
        rx: PadState::quantize(-0.5),
        ..PadState::default()
    };
    let pad = k.flyer_pad(stick);
    k.consumed(&pad, 1);
    assert_eq!(pad.rx, stick.rx);
    k.motion(0.0, 0.0);
    flown_tick(&mut k, 0.0, 0.0);
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, 0, "the stick cancels it");
    for _ in 0..6 {
        flown_tick(&mut k, 34.0, 0.0);
    }
    k.clear_grab();
    assert_eq!(flown_tick(&mut k, 0.0, 0.0).rx, 0, "pointer released");
}

#[test]
fn a_frame_without_a_tick_does_not_spend_the_mouse_move() {
    let mut k = flying();
    k.motion(34.0, 0.0);
    let preview = k.flyer_pad(PadState::default());
    k.consumed(&preview, 0);
    k.motion(34.0, 0.0);
    let pad = k.flyer_pad(PadState::default());
    assert_eq!(pad.rx, PadState::quantize((68.0 * 30.0 / 2048.0) as f32));
}

/// Triangle / Y backs out of the ground pause menu on its own fresh press: one
/// already held when the menu opens is no Back, and space keeps it inert.
#[test]
fn north_backs_the_pause_menu_only_on_a_fresh_press() {
    // The Start frame: not yet paused, Triangle (ACTION) held.
    let open = MENU_NORTH | 64;
    assert_eq!(menu_edges(open, 0, 0, false), 64);
    // Paused next frame, Triangle still held: no Back.
    assert_eq!(menu_edges(MENU_NORTH, open, 0, true), 0);
    // Released, then pressed again: Back.
    assert_eq!(menu_edges(0, MENU_NORTH, 0, true), 0);
    assert_eq!(menu_edges(MENU_NORTH, 0, 0, true), 32);
    // Space battles: Triangle does nothing in the pause menu.
    assert_eq!(menu_edges(MENU_NORTH, 0, 0, false), 0);
    // Other edges and taps pass as before.
    assert_eq!(menu_edges(16 | 32, 32, 2, true), 16 | 2);
}

/// 2026-11-14 defaults: each on-foot action's shown trigger (it works on a
/// three-button mouse) and its extra press the same action.
#[test]
fn the_stock_fallbacks_press_the_same_action() {
    use winit::event::MouseButton as M;
    use KeyCode as K;
    let pressed = |t: Trigger| {
        let mut k = Kbm::default();
        k.press(t, true);
        k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM
    };
    for (first, fallback, bit) in [
        (
            Trigger::Mouse(M::Middle),
            Trigger::Mouse(M::Back),
            buttons::SECONDARY_FIRE,
        ),
        (
            Trigger::Mouse(M::Right),
            Trigger::Key(K::KeyZ),
            buttons::ZOOM,
        ),
        (
            Trigger::Key(K::ControlLeft),
            Trigger::Key(K::KeyC),
            buttons::ROLL_STANCE,
        ),
        (
            Trigger::WheelDown,
            Trigger::Key(K::KeyQ),
            buttons::SWITCH_WEAPON,
        ),
        (
            Trigger::Key(K::KeyG),
            Trigger::Mouse(M::Forward),
            buttons::SWITCH_SECONDARY,
        ),
    ] {
        assert_ne!(pressed(first) & bit, 0, "{first:?}");
        assert_eq!(
            pressed(first),
            pressed(fallback),
            "{first:?} / {fallback:?}"
        );
    }
    assert_eq!(pressed(Trigger::Mouse(M::Left)), buttons::FIRE);
    assert_ne!(pressed(Trigger::WheelUp) & buttons::SWITCH_WEAPON, 0);
}

/// Getting into or out of a vehicle swaps the table: a held key or button
/// stays held through it (it reads through the new table), and only latched
/// taps are dropped.
#[test]
fn held_keys_survive_getting_in_and_out_of_a_vehicle() {
    use winit::event::MouseButton as M;
    let mut k = Kbm::default();
    k.press(Trigger::Key(KeyCode::KeyW), true);
    k.press(Trigger::Mouse(M::Left), true);
    let first = k.pad(PadState::default());
    k.consumed(&first, 1);
    for (table, scale) in [
        (Bindings::vehicle_default(), 1.0),
        (Bindings::pc_default(), ON_FOOT_LOOK_SCALE),
    ] {
        k.swap_context(&table, scale);
        let p = k.pad(PadState::default());
        assert_ne!(p.buttons & buttons::FIRE, 0, "fire held");
        assert!(p.ly > 0, "W still walks forward");
        k.consumed(&p, 1);
    }
    k.press(Trigger::Key(KeyCode::KeyW), false);
    k.press(Trigger::Mouse(M::Left), false);
    let p = k.pad(PadState::default());
    assert_eq!(p.buttons & buttons::FIRE, 0);
    assert_eq!(p.ly, 0);
}

/// Issue #182: with a saved on-foot keyboard layout, E is only "use" on
/// foot, while the spawn screens' table (which a post's class screen plays)
/// makes it use and back. The E that opened the class screen, still held as
/// the table changed, used to rise as back on the next tick and close the
/// screen it had just opened. A context change never presses a button: the
/// back waits for the next press of E.
#[test]
fn a_held_use_key_does_not_back_out_of_the_class_screen_it_opened() {
    use crate::control_layout::{context_bindings, keyboard_defaults, look_scale};
    use ui::menu::ControlContext;
    let mut settings = crate::profile::Settings::default();
    let layout = keyboard_defaults(ControlContext::Infantry, &settings.keyboard_bindings)
        .into_iter()
        .flatten()
        .collect();
    settings
        .keyboard_layouts
        .set(ControlContext::Infantry, layout);
    let on_foot = Some(ControlContext::Infantry);
    assert_ne!(
        context_bindings(on_foot, &settings),
        context_bindings(None, &settings),
        "the saved layout plays on foot"
    );
    let mut k = Kbm::default();
    k.follow(&settings);
    k.swap_context(&context_bindings(on_foot, &settings), look_scale(on_foot));
    let e = Trigger::Key(KeyCode::KeyE);
    // The sim's edge for the class screen's back: a rise of `SPAWN_BACK`
    // from one tick's pad to the next.
    let mut prev = 0;
    let mut tick = |k: &mut Kbm| {
        let p = k.pad(PadState::default());
        k.consumed(&p, 1);
        let rose = p.buttons & !prev;
        prev = p.buttons;
        (p.buttons, rose & buttons::SPAWN_BACK != 0)
    };
    k.press(e, true);
    let (opened, _) = tick(&mut k);
    assert_ne!(opened & buttons::ACTION, 0, "E uses on foot");
    assert_eq!(opened & buttons::SPAWN_BACK, 0);
    // The class screen is up: the spawn screens' table, E still held.
    k.swap_context(&context_bindings(None, &settings), look_scale(None));
    assert!(
        context_bindings(None, &settings)
            .of(e)
            .any(|b| b.bits & buttons::SPAWN_BACK != 0),
        "E backs on the class screen"
    );
    for held in 0..5 {
        let (_, backed) = tick(&mut k);
        assert!(!backed, "tick {held}: the held E does not back out");
    }
    // Let go and pressed again: back closes the screen.
    k.press(e, false);
    tick(&mut k);
    k.press(e, true);
    let (_, backed) = tick(&mut k);
    assert!(backed, "a fresh press of E backs");
    // On foot again with E held: it keeps the use it already gave.
    k.swap_context(&context_bindings(on_foot, &settings), look_scale(on_foot));
    let (held, _) = tick(&mut k);
    assert_eq!(
        held & (buttons::ACTION | buttons::SPAWN_BACK),
        buttons::ACTION
    );
}

/// Issue #182: a key held through a table change keeps the bits both tables
/// give and gains the new table's others only from its next press.
#[test]
fn a_table_change_never_presses_a_held_key() {
    use winit::event::MouseButton as M;
    let mut k = Kbm::default();
    let right = Trigger::Mouse(M::Right);
    k.press(right, true);
    let zoomed = k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM;
    assert_eq!(zoomed, buttons::ZOOM);
    // The vehicle table makes the right button secondary fire.
    k.swap_context(&Bindings::vehicle_default(), 1.0);
    assert_eq!(
        k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM,
        0,
        "no secondary fire from the held zoom"
    );
    k.press(right, false);
    k.press(right, true);
    assert_eq!(
        k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM,
        buttons::SECONDARY_FIRE,
        "the next press fires"
    );
    // Back on foot while still held: the right button gave no zoom in the
    // vehicle, so it waits again.
    k.swap_context(&Bindings::pc_default(), ON_FOOT_LOOK_SCALE);
    assert_eq!(k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM, 0);
    k.release_keys();
    k.press(right, true);
    assert_eq!(
        k.pad(PadState::default()).buttons & !buttons::MOUSE_AIM,
        buttons::ZOOM
    );
}

/// Sensitivity 1.0 on foot turns as the old 2.8 did; in a vehicle 1.0 turns
/// as the old 1.0 did.
#[test]
fn the_on_foot_look_factor_scales_the_mouse() {
    let turned = |scale: f64, sensitivity: f32| {
        let mut k = grabbed();
        k.sensitivity = sensitivity;
        k.look_scale = scale;
        k.motion(100.0, 0.0);
        f64::from(k.pad(PadState::default()).look().0)
    };
    let old_on_foot = 100.0 * 2.8 * RAD_PER_COUNT;
    assert!((turned(ON_FOOT_LOOK_SCALE, 1.0) - old_on_foot).abs() < 1e-4);
    assert!((turned(1.0, 1.0) - 100.0 * RAD_PER_COUNT).abs() < 1e-4);
}

/// Issue #172, one fullscreen key per OS: on macOS Control+Command+F must
/// never roll the soldier, in either key order, while a lone Control still
/// rolls. Off macOS Control rolls at once.
#[test]
fn macos_control_command_f_never_rolls_and_a_lone_control_still_does() {
    use std::time::{Duration, Instant};
    let roll = |k: &mut Kbm| k.pad(PadState::default()).buttons & buttons::ROLL_STANCE != 0;
    let ctrl = KeyCode::ControlLeft;
    let cmd = KeyCode::SuperLeft;

    // Control first, Command inside the wait, then F (the toggle key itself
    // never reaches the bindings): no roll, now or after the wait.
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    let t0 = Instant::now();
    k.key(ctrl, true, t0);
    k.key(cmd, true, t0 + Duration::from_millis(30));
    assert!(!roll(&mut k));
    k.chord_due(t0 + MAC_CHORD_WAIT * 3);
    assert!(!roll(&mut k));
    k.key(cmd, false, t0 + Duration::from_millis(200));
    k.key(ctrl, false, t0 + Duration::from_millis(210));
    assert!(
        !roll(&mut k),
        "the swallowed Control's release taps nothing"
    );

    // Command first: every key pressed with it belongs to the system.
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    let t0 = Instant::now();
    k.key(cmd, true, t0);
    k.key(ctrl, true, t0);
    k.key(KeyCode::KeyW, true, t0);
    let pad = k.pad(PadState::default());
    assert_eq!(pad.buttons & buttons::ROLL_STANCE, 0);
    assert_eq!(pad.ly, 0, "W pressed with Command does not walk");
    k.key(cmd, false, t0);
    assert_eq!(
        k.pad(PadState::default()).ly,
        0,
        "still swallowed until released"
    );
    k.key(KeyCode::KeyW, false, t0);
    k.key(KeyCode::KeyW, true, t0);
    assert_eq!(k.pad(PadState::default()).ly, i16::MAX);

    // A lone Control held past the wait rolls (pad() runs the wait on the
    // real clock, so press it in the past).
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    k.key(ctrl, true, Instant::now() - MAC_CHORD_WAIT * 2);
    assert!(roll(&mut k));

    // A quick Control tap rolls at its release.
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    let t0 = Instant::now();
    k.key(ctrl, true, t0);
    k.key(ctrl, false, t0 + Duration::from_millis(40));
    assert!(roll(&mut k));

    // Off macOS: Control rolls at once and Command changes nothing.
    let mut k = Kbm::default();
    k.set_mac_chords(false);
    let t0 = Instant::now();
    k.key(cmd, true, t0);
    k.key(ctrl, true, t0);
    assert!(roll(&mut k));
}

#[test]
fn macos_a_second_control_inside_the_wait_does_not_lose_the_first() {
    use std::time::{Duration, Instant};
    let roll = |k: &mut Kbm| k.pad(PadState::default()).buttons & buttons::ROLL_STANCE != 0;
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    let t0 = Instant::now();
    k.key(KeyCode::ControlLeft, true, t0);
    k.key(KeyCode::ControlRight, true, t0 + Duration::from_millis(50));
    assert!(
        roll(&mut k),
        "Left Control, which no Command joined, rolls when Right Control replaces it"
    );
    // Right Control (unbound) now waits; Left Control's release lets go of
    // a held key, not a waiting one.
    k.key(KeyCode::ControlLeft, false, t0 + Duration::from_millis(500));
    k.key(
        KeyCode::ControlRight,
        false,
        t0 + Duration::from_millis(510),
    );
    assert!(k.held.is_empty() && k.mac.waiting.is_none());
}

#[test]
fn macos_command_let_go_during_a_binding_capture_frees_the_battle_keys() {
    use std::time::Instant;
    let mut k = Kbm::default();
    k.set_mac_chords(true);
    let t0 = Instant::now();
    k.key(KeyCode::SuperLeft, true, t0);
    // The Controls page captures the release (events.rs routes it here).
    k.key_released(KeyCode::SuperLeft, t0);
    k.key(KeyCode::KeyW, true, t0);
    assert_eq!(
        k.pad(PadState::default()).ly,
        i16::MAX,
        "W walks once Command is up"
    );
}

#[test]
fn reserved_keys_are_f11_everywhere_and_command_on_macos() {
    use KeyCode::{SuperLeft, SuperRight};
    for mac in [false, true] {
        assert!(reserved_key(FULLSCREEN_KEY, mac).is_some());
        assert!(reserved_key(Trigger::Key(KeyCode::KeyG), mac).is_none());
        for k in [SuperLeft, SuperRight] {
            assert_eq!(reserved_key(Trigger::Key(k), mac).is_some(), mac);
        }
    }
    assert_eq!(f11_note(false), "F11 switches fullscreen");
    assert_eq!(
        f11_note(true),
        "F11 is reserved (Control+Command+F switches fullscreen)"
    );
}

/// Issue #182: Tab shows the scoreboard in every control context. A saved
/// layout binds only its context's actions, so Tab gave no pad bit there and
/// the board never showed; and a wheel weapon switch while Tab was held hid it
/// as if it were the controller's seat chord.
#[test]
fn tab_shows_the_scoreboard_with_a_saved_layout_and_through_a_weapon_switch() {
    use crate::control_layout::{context_bindings, keyboard_defaults};
    use ui::menu::ControlContext;
    const DT: f32 = 1.0 / 60.0;
    let mut settings = crate::profile::Settings::default();
    let layout: Vec<Trigger> = keyboard_defaults(ControlContext::Infantry, &Bindings::default())
        .into_iter()
        .flatten()
        .collect();
    settings
        .keyboard_layouts
        .set(ControlContext::Infantry, layout.clone());
    let mut k = grabbed();
    k.swap_context(
        &context_bindings(Some(ControlContext::Infantry), &settings),
        1.0,
    );
    let mut hold = ui::scoreboard::Hold::default();
    k.key(KeyCode::Tab, true, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(
        !pad.pressed(buttons::SPAWN_CLASS_PREV),
        "the saved layout gives Tab no pad bit (the drop)"
    );
    assert!(step_scoreboard(&mut hold, &k, &pad, DT), "Tab shows it");
    k.consumed(&pad, 1);

    // A layout that puts Reload on Tab plays Reload alone: no board.
    let mut layout = layout;
    let reload = crate::control_layout::actions(ControlContext::Infantry, true)
        .iter()
        .position(|a| a.name == "Reload")
        .unwrap();
    layout[reload] = Trigger::Key(KeyCode::Tab);
    settings
        .keyboard_layouts
        .set(ControlContext::Infantry, layout);
    let bindings = context_bindings(Some(ControlContext::Infantry), &settings);
    assert!(
        bindings
            .table
            .iter()
            .any(|(t, b)| *t == SCOREBOARD_KEY && b.bits & buttons::RELOAD != 0),
        "the saved layout took Tab for Reload"
    );
    let mut k = grabbed();
    k.swap_context(&bindings, 1.0);
    let mut hold = ui::scoreboard::Hold::default();
    k.key(KeyCode::Tab, true, std::time::Instant::now());
    for _ in 0..3 {
        let pad = k.pad(PadState::default());
        assert!(pad.pressed(buttons::RELOAD), "Tab reloads");
        assert!(
            !step_scoreboard(&mut hold, &k, &pad, DT),
            "Tab bound to Reload never shows the board"
        );
        k.consumed(&pad, 1);
    }

    // The stock table: a wheel switch mid-hold keeps it up.
    let mut k = grabbed();
    let mut hold = ui::scoreboard::Hold::default();
    k.key(KeyCode::Tab, true, std::time::Instant::now());
    for _ in 0..3 {
        let pad = k.pad(PadState::default());
        assert!(step_scoreboard(&mut hold, &k, &pad, DT));
        k.consumed(&pad, 1);
    }
    k.wheel(1.0);
    let pad = k.pad(PadState::default());
    assert!(pad.pressed(buttons::SWITCH_WEAPON));
    assert!(step_scoreboard(&mut hold, &k, &pad, DT), "wheel mid-hold");
    k.consumed(&pad, 1);
    k.key(KeyCode::KeyQ, true, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(step_scoreboard(&mut hold, &k, &pad, DT), "Q mid-hold");
    k.consumed(&pad, 1);
    k.key(KeyCode::Tab, false, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(
        !step_scoreboard(&mut hold, &k, &pad, DT),
        "release hides it"
    );
}

/// Issue #225: remapping Scoreboard on the General Controls page moves the
/// scoreboard key across contexts, stops Tab from opening it, and still yields
/// to a context layout that binds another action to that key.
#[test]
fn remapped_general_scoreboard_key_shows_the_board_in_every_context() {
    use crate::control_layout::{context_bindings, keyboard_defaults};
    use ui::menu::ControlContext;
    const DT: f32 = 1.0 / 60.0;

    let mut settings = crate::profile::Settings::default();
    settings.keyboard_layouts.set(
        ControlContext::General,
        vec![
            Trigger::Key(KeyCode::F1),
            Trigger::Key(KeyCode::F2),
            Trigger::Key(KeyCode::KeyB),
        ],
    );
    let veh: Vec<Trigger> = keyboard_defaults(ControlContext::Vehicle, &Bindings::default())
        .into_iter()
        .flatten()
        .collect();
    settings.keyboard_layouts.set(ControlContext::Vehicle, veh);

    for ctx in [
        ControlContext::Infantry,
        ControlContext::Jedi,
        ControlContext::Vehicle,
        ControlContext::Starfighter,
        ControlContext::Turret,
    ] {
        let mut k = grabbed();
        k.follow(&settings);
        k.swap_context(&context_bindings(Some(ctx), &settings), 1.0);
        let mut hold = ui::scoreboard::Hold::default();

        // Tab no longer opens the scoreboard even if held past SHOW_AFTER.
        k.key(KeyCode::Tab, true, std::time::Instant::now());
        for _ in 0..15 {
            let pad = k.pad(PadState::default());
            assert!(
                !step_scoreboard(&mut hold, &k, &pad, DT),
                "{ctx:?}: Tab no longer shows board"
            );
            k.consumed(&pad, 1);
        }
        k.key(KeyCode::Tab, false, std::time::Instant::now());

        // B shows the scoreboard immediately and survives a weapon switch.
        k.key(KeyCode::KeyB, true, std::time::Instant::now());
        let pad = k.pad(PadState::default());
        assert!(
            step_scoreboard(&mut hold, &k, &pad, DT),
            "{ctx:?}: B shows board"
        );
        k.consumed(&pad, 1);
        k.wheel(1.0);
        let pad = k.pad(PadState::default());
        assert!(
            step_scoreboard(&mut hold, &k, &pad, DT),
            "{ctx:?}: B stays up through wheel"
        );
        k.consumed(&pad, 1);
        k.key(KeyCode::KeyB, false, std::time::Instant::now());
        let pad = k.pad(PadState::default());
        assert!(!step_scoreboard(&mut hold, &k, &pad, DT));
    }

    // Spawn-only and other-context stock keys (CapsLock, Backspace, Enter) work
    // as remapped Scoreboard keys on stock contexts where they are unused, while
    // CapsLock still yields to Reverse direction in Starfighter.
    for key in [KeyCode::CapsLock, KeyCode::Backspace, KeyCode::Enter] {
        let mut stock = crate::profile::Settings::default();
        stock.keyboard_layouts.set(
            ControlContext::General,
            vec![
                Trigger::Key(KeyCode::F1),
                Trigger::Key(KeyCode::F2),
                Trigger::Key(key),
            ],
        );
        for ctx in [
            ControlContext::Infantry,
            ControlContext::Jedi,
            ControlContext::Vehicle,
            ControlContext::Starfighter,
            ControlContext::Turret,
        ] {
            let mut k = grabbed();
            k.follow(&stock);
            k.swap_context(&context_bindings(Some(ctx), &stock), 1.0);
            let mut hold = ui::scoreboard::Hold::default();
            k.key(key, true, std::time::Instant::now());
            let pad = k.pad(PadState::default());
            if key == KeyCode::CapsLock && ctx == ControlContext::Starfighter {
                assert!(
                    pad.pressed(buttons::FLYER_REVERSE),
                    "CapsLock still reverses in Starfighter"
                );
                assert!(!step_scoreboard(&mut hold, &k, &pad, DT));
            } else {
                assert!(
                    step_scoreboard(&mut hold, &k, &pad, DT),
                    "{key:?} opens scoreboard in stock {ctx:?}"
                );
            }
        }
    }

    // A context layout that puts Reload on B plays Reload alone: no board.
    let mut inf: Vec<Trigger> = keyboard_defaults(ControlContext::Infantry, &Bindings::default())
        .into_iter()
        .flatten()
        .collect();
    let reload = crate::control_layout::actions(ControlContext::Infantry, true)
        .iter()
        .position(|a| a.name == "Reload")
        .unwrap();
    inf[reload] = Trigger::Key(KeyCode::KeyB);
    settings.keyboard_layouts.set(ControlContext::Infantry, inf);
    let mut k = grabbed();
    k.follow(&settings);
    k.swap_context(
        &context_bindings(Some(ControlContext::Infantry), &settings),
        1.0,
    );
    let mut hold = ui::scoreboard::Hold::default();
    k.key(KeyCode::KeyB, true, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(pad.pressed(buttons::RELOAD));
    assert!(!step_scoreboard(&mut hold, &k, &pad, DT));

    // Swapping Tab and F1 on General works on the stock infantry fallback too.
    let mut swapped = crate::profile::Settings::default();
    swapped.keyboard_layouts.set(
        ControlContext::General,
        vec![
            Trigger::Key(KeyCode::Tab),
            Trigger::Key(KeyCode::F2),
            Trigger::Key(KeyCode::F1),
        ],
    );
    let mut k = grabbed();
    k.follow(&swapped);
    k.swap_context(
        &context_bindings(Some(ControlContext::Infantry), &swapped),
        1.0,
    );
    let mut hold = ui::scoreboard::Hold::default();
    k.key(KeyCode::F1, true, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(step_scoreboard(&mut hold, &k, &pad, DT), "F1 shows board");
    k.key(KeyCode::F1, false, std::time::Instant::now());
    k.key(KeyCode::Tab, true, std::time::Instant::now());
    let pad = k.pad(PadState::default());
    assert!(pad.pressed(buttons::HERO_ACCEPT), "Tab accepts hero");
    assert!(!step_scoreboard(&mut hold, &k, &pad, DT));
}

/// The menu cursor follows the last device used: pad input past the deadzone
/// hides it; a key, a click, the wheel or a real mouse move shows it. Zero
/// deltas, the first position after an entry and the game's own warp do not.
#[test]
fn the_last_device_used_decides_the_menu_cursor() {
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, ElementState, TouchPhase};
    let moved = |x: f64, y: f64| WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    };
    let mut l = LastInput::default();
    l.pad_inputs(0);
    assert!(!l.pad_last(), "shown before any input");

    // Deadzone: resting noise never reaches the count.
    let mut pad = input::ActivePad::<u8>::default();
    pad.input(0, input::DEADZONE * 0.5, std::time::Instant::now());
    l.pad_inputs(pad.used);
    assert!(!l.pad_last(), "stick noise inside the deadzone");
    pad.input(0, 0.3, std::time::Instant::now());
    l.pad_inputs(pad.used);
    assert!(l.pad_last(), "a stick past the deadzone hides it");

    // Nothing the player did with the mouse.
    l.raw_motion(0.0, 0.0);
    l.window_event(&WindowEvent::CursorEntered {
        device_id: DeviceId::dummy(),
    });
    l.window_event(&moved(100.0, 100.0));
    l.warped();
    l.window_event(&moved(320.0, 240.0));
    l.window_event(&moved(320.0, 240.0));
    l.window_event(&WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        state: ElementState::Released,
        button: MouseButton::Left,
    });
    l.pad_inputs(pad.used);
    assert!(
        l.pad_last(),
        "zero deltas, entry, warp and releases keep it hidden"
    );

    // A real move shows it, as a raw delta or a window position.
    l.window_event(&moved(330.0, 240.0));
    assert!(!l.pad_last(), "the pointer moved");
    pad.input(0, 1.0, std::time::Instant::now());
    l.pad_inputs(pad.used);
    l.raw_motion(2.0, -1.0);
    assert!(!l.pad_last(), "a raw mouse delta");

    // A click, the wheel.
    for e in [
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        },
        WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: TouchPhase::Moved,
        },
    ] {
        pad.input(0, 1.0, std::time::Instant::now());
        l.pad_inputs(pad.used);
        assert!(l.pad_last());
        l.window_event(&e);
        assert!(!l.pad_last(), "{e:?}");
    }
    // A steady pad count does not hide it again.
    l.pad_inputs(pad.used);
    assert!(!l.pad_last());
}
