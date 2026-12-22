//! Menu overlays left open do not reach the next battle.

use super::galactic::{tests as gc, GcSession};
use super::*;
use std::time::{Duration, Instant};

fn app(assets: std::path::PathBuf, missions: std::path::PathBuf) -> App {
    App::new(
        assets,
        missions,
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    )
}

/// The Controls editor and a GC save's name keyboard, both open.
fn open_all(app: &mut App) {
    app.controls = Some(Controls::new(
        SettingsPage::KeyboardMouse,
        ControlContext::Infantry,
        &app.profile.settings,
    ));
    let mut front = app
        .front
        .take()
        .unwrap_or_else(|| FrontShell::new(&app.assets_dir));
    app.open_gc_save_name(&mut front, gc_save_name::GcNaming::Save { replace: None });
    front.renaming_profile = Some("Ann".into());
    front.settings = Some((PausePage::Settings(SettingsPage::Controls), 0));
    front.name_input.text = "typed".into();
    assert!(front.name_typing());
    app.front = Some(front);
}

fn assert_closed(app: &App) {
    let front = app.front.as_ref().unwrap();
    assert!(app.controls.is_none(), "the Controls editor");
    assert!(front.save_name.is_none(), "the name keyboard");
    assert!(front.gc_naming.is_none());
    assert!(front.renaming_profile.is_none());
    assert!(front.name_input.text.is_empty());
    assert!(!front.name_typing());
    assert!(front.settings.is_none(), "Options");
}

/// The host leaves the galaxy, a round does not load, the session ends: the
/// lobby and the Multiplayer page open without what was over the galaxy.
#[test]
fn the_lobby_opens_and_closes_without_the_overlays() {
    let ways: [fn(&mut App); 3] = [
        |a| a.enter_lobby(),
        |a| a.net_to_lobby(None),
        |a| a.leave_lobby(None),
    ];
    for leave in ways {
        let mut a = app(Default::default(), Default::default());
        open_all(&mut a);
        leave(&mut a);
        assert_closed(&a);
    }
}

#[test]
fn leaving_a_battle_closes_the_overlays() {
    let mut a = app(Default::default(), Default::default());
    open_all(&mut a);
    a.screen = Screen::Battle;
    a.leave_battle();
    assert_closed(&a);
}

#[test]
fn the_lan_galaxy_opens_without_the_overlays() {
    let mut a = app(Default::default(), Default::default());
    open_all(&mut a);
    a.active_gc = Some(GcSession::new_with_def(
        gc::test_galaxy_def(),
        gc::test_installed_maps(),
        Default::default(),
        false,
    ));
    a.screen = Screen::Lobby;
    a.gc_lan_show();
    assert!(matches!(a.screen, Screen::Shell));
    assert_closed(&a);
}

/// The name keyboard has the keys on the shell only.
#[test]
fn the_name_keyboard_takes_no_keys_off_the_shell() {
    let mut a = app(Default::default(), Default::default());
    open_all(&mut a);
    for (screen, up) in [
        (Screen::Shell, true),
        (Screen::Loading, false),
        (Screen::Battle, false),
        (Screen::Lobby, false),
    ] {
        a.screen = screen;
        assert_eq!(a.name_keyboard_up(), up);
    }
}

/// A round that starts over open overlays closes them.
#[test]
#[ignore = "requires a GPU adapter and the owned BF2 Hoth bake"]
fn entering_a_battle_closes_the_overlays() {
    // The unoptimised launch needs the main thread's stack.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(enter_over_open_overlays)
        .unwrap()
        .join()
        .unwrap();
}

fn enter_over_open_overlays() {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    let root = game::assets::baked_root();
    let mut a = app(root.clone(), root.parent().unwrap().join("missions"));
    let renderer = render::Renderer::new_headless(320, 200).unwrap();
    a.overlay = Some(ui::overlay::EguiOverlay::headless(
        renderer.device(),
        renderer.surface_format(),
    ));
    a.renderer = Some(renderer);
    open_all(&mut a);
    assert!(a.begin_loading(ui::shell::Launch {
        key: "bf2_hot1".into(),
        game: ui::shell::Game::Bf2,
        mode: ui::shell::Mode::Con,
        armies: ["all".into(), "imp".into()],
        era: Some("gcw".into()),
        label: "bf2_hot1".into(),
    }));
    for state in [
        ElementState::Pressed,
        ElementState::Released,
        ElementState::Pressed,
    ] {
        a.loading_window_event(&WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Other(31),
        });
    }
    let start = Instant::now();
    while matches!(a.screen, Screen::Loading) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "launch timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
        a.redraw_loading().unwrap();
    }
    assert!(matches!(a.screen, Screen::Battle));
    assert_closed(&a);
}
