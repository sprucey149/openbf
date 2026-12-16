//! The Move screen's Accept / Back prompts and Accept's build, pick and move
//! (`map_accept.rs`), by pad and by mouse.

use super::view_tests::{menus_on, settled, target};
use super::*;
use crate::shell_ps2::ShellCommand;

fn body(id: &str, kind: &str) -> GcBodySummary {
    GcBodySummary {
        id: id.into(),
        name: id.to_uppercase(),
        kind: kind.into(),
        owner_label: "Neutral".into(),
        owner_side: None,
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        can_build_fleet: false,
        neighbors: Vec::new(),
        sites: Vec::new(),
        description: String::new(),
    }
}

/// kas: own planet with a fleet; tat: own planet, none, buildable; nab:
/// enemy planet a fleet can reach; jun: a star a fleet can reach.
fn map() -> GcUiState {
    let mut kas = body("kas", "Planet");
    kas.owner_side = Some(0);
    kas.has_own_fleet = true;
    let mut tat = body("tat", "Planet");
    tat.owner_side = Some(0);
    tat.can_build_fleet = true;
    let mut nab = body("nab", "Planet");
    nab.owner_side = Some(1);
    nab.can_move_here = true;
    let mut jun = body("jun", "Star");
    jun.can_move_here = true;
    GcUiState {
        screen: GcScreen::GalaxyOverview,
        bodies: vec![kas, tat, nab, jun],
        credits: 500,
        fleet_cost: 100,
        ..Default::default()
    }
}

fn at(id: &str) -> GcUiState {
    let mut gc = map();
    gc.selected_body = gc.bodies.iter().position(|b| b.id == id).unwrap();
    gc
}

fn confirm(gc: &mut GcUiState) -> Option<GcUiCommand> {
    let input = MenuInput {
        confirm: true,
        ..Default::default()
    };
    step_state(gc, input, false, GcExtraInput::default()).0
}

fn back(gc: &mut GcUiState) -> Option<GcUiCommand> {
    let input = MenuInput {
        back: true,
        ..Default::default()
    };
    step_state(gc, input, false, GcExtraInput::default()).0
}

#[test]
fn each_prompt_state_shows_the_original_label() {
    // No fleet picked: Select at an own fleet, Build at an own empty planet,
    // hidden at an enemy planet and a star.
    assert_eq!(at("kas").map_accept(), MapAccept::Pick);
    assert_eq!(at("kas").map_accept().label(), Some("Select"));
    let build = at("tat").map_accept();
    assert_eq!(build, MapAccept::Build { affordable: true });
    assert_eq!((build.label(), build.alpha()), (Some("Build"), 1.0));
    assert_eq!(at("nab").map_accept().label(), None);
    assert_eq!(at("jun").map_accept(), MapAccept::Nothing);
    // Back is the menu while nothing is picked.
    assert_eq!(at("kas").picked_fleet(), None);

    // A fleet picked: Move where it can go, Select at its own, hidden out of
    // its reach; Back is Deselect.
    for (id, want) in [
        ("tat", None),
        ("nab", Some("Move")),
        ("jun", Some("Move")),
        ("kas", Some("Select")),
    ] {
        let mut gc = at(id);
        gc.selected_fleet_body = Some("kas".into());
        assert_eq!(gc.map_accept().label(), want, "{id}");
        assert_eq!(gc.picked_fleet(), Some("kas"));
    }

    // Short of credits: Build still shows, at half alpha.
    let mut gc = at("tat");
    gc.credits = 50;
    let broke = gc.map_accept();
    assert_eq!(broke, MapAccept::Build { affordable: false });
    assert_eq!((broke.label(), broke.alpha()), (Some("Build"), 0.5));

    // A seat that may not act, and the AI's turn: no Select / Build / Move,
    // no Deselect.
    for watch in [false, true] {
        let mut gc = at("tat");
        gc.selected_fleet_body = Some("kas".into());
        if watch {
            gc.can_act = false;
        } else {
            gc.replaying = true;
        }
        assert_eq!(gc.map_accept().label(), None);
        assert_eq!(gc.picked_fleet(), None);
    }
}

#[test]
fn accept_on_an_own_empty_planet_builds_there() {
    let mut gc = at("tat");
    assert_eq!(
        confirm(&mut gc),
        Some(GcUiCommand::BuildFleet {
            body_id: "tat".into()
        })
    );
    assert_eq!(
        gc.screen,
        GcScreen::GalaxyOverview,
        "the build stays on the map"
    );
    // Short of credits Accept still asks, so the advisor says why; the
    // session refuses the build (the game-side test checks the credits).
    let mut gc = at("tat");
    gc.credits = 0;
    assert_eq!(
        confirm(&mut gc),
        Some(GcUiCommand::BuildFleet {
            body_id: "tat".into()
        })
    );
    // A fleet already there, or one picked: no build.
    assert_eq!(
        confirm(&mut at("kas")),
        Some(GcUiCommand::PickFleet {
            body_id: Some("kas".into())
        })
    );
    let mut gc = at("tat");
    gc.selected_fleet_body = Some("kas".into());
    assert_eq!(confirm(&mut gc), Some(GcUiCommand::OpenBody("tat".into())));
    // Not this seat's turn: the planet opens to browse, nothing is built.
    let mut gc = at("tat");
    gc.can_act = false;
    assert_eq!(confirm(&mut gc), Some(GcUiCommand::OpenBody("tat".into())));
}

#[test]
fn pick_move_and_deselect() {
    let mut gc = at("kas");
    assert_eq!(
        confirm(&mut gc),
        Some(GcUiCommand::PickFleet {
            body_id: Some("kas".into())
        })
    );
    assert_eq!(gc.picked_fleet(), Some("kas"));
    // Onto a star: the move goes at once.
    gc.selected_body = 3;
    assert_eq!(
        confirm(&mut gc),
        Some(GcUiCommand::MoveFleet {
            to_body: "jun".into(),
            land_site: None
        })
    );
    // Onto a planet: its site list picks the landing.
    gc.selected_body = 2;
    assert_eq!(confirm(&mut gc), Some(GcUiCommand::OpenBody("nab".into())));
    assert_eq!(gc.screen, GcScreen::BodyView);
    // Back on the map drops the pick; the next Back opens the menu.
    gc.screen = GcScreen::GalaxyOverview;
    assert_eq!(
        back(&mut gc),
        Some(GcUiCommand::PickFleet { body_id: None })
    );
    assert_eq!(
        (gc.picked_fleet(), gc.screen),
        (None, GcScreen::GalaxyOverview)
    );
    assert_eq!(back(&mut gc), None);
    assert_eq!(gc.screen, GcScreen::GcPause);
    // Unpicked, Accept on the star does nothing.
    let mut gc = at("jun");
    assert_eq!(confirm(&mut gc), None);
    // Picked, a star out of the fleet's reach: no Move, no ghost, nothing sent.
    let mut gc = at("jun");
    gc.bodies[3].can_move_here = false;
    gc.selected_fleet_body = Some("kas".into());
    assert_eq!(gc.map_accept(), MapAccept::Nothing);
    assert_eq!(gc.ghost_body(), None);
    assert_eq!(confirm(&mut gc), None);
}

#[test]
fn the_ghost_marks_the_build_or_the_move_target() {
    assert_eq!(at("tat").ghost_body(), Some("tat"));
    assert_eq!(at("kas").ghost_body(), None);
    assert_eq!(at("nab").ghost_body(), None);
    let mut gc = at("nab");
    gc.selected_fleet_body = Some("kas".into());
    assert_eq!(gc.ghost_body(), Some("nab"));
    // Picked, an own empty planet out of reach: no ghost, no build ghost.
    let mut gc = at("tat");
    gc.selected_fleet_body = Some("kas".into());
    assert_eq!(gc.ghost_body(), None);
    // Not this seat's turn: Build is not offered, so no ghost.
    let mut gc = at("tat");
    gc.can_act = false;
    assert_eq!(gc.ghost_body(), None);
}

#[test]
fn a_click_selects_the_planet_and_a_second_click_builds() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::GalaxyOverview);
    let gc = map();
    m.galactic.bodies = gc.bodies;
    m.galactic.credits = gc.credits;
    m.galactic.fleet_cost = gc.fleet_cost;
    let marker = |id: &str, pos: [f32; 2]| GcProjectedBody {
        id: id.into(),
        name: id.into(),
        pos,
        scale_px: 1.0,
        owner_side: Some(0),
        held_by: Some(0),
        has_own_fleet: id == "kas",
        has_enemy_fleet: false,
        can_move_here: false,
        is_star: false,
    };
    let tat = [700.0, 300.0];
    m.galactic.overlay.bodies = vec![marker("kas", [400.0, 300.0]), marker("tat", tat)];
    let a = settled(&m);
    assert_eq!(target(&m, &a, tat, size), Some(GcTarget::Body(1)));
    // First click: select tat.
    let p = press_for(&mut m.galactic, GcTarget::Body(1), true);
    assert_eq!(p.extra.select_body, Some(1));
    let cmd = m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(
        cmd,
        Some(ShellCommand::Galactic(GcUiCommand::SelectBody(
            "tat".into()
        )))
    );
    // Second click: build there.
    let p = press_for(&mut m.galactic, GcTarget::Body(1), true);
    assert!(p.input.confirm);
    let cmd = m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(
        cmd,
        Some(ShellCommand::Galactic(GcUiCommand::BuildFleet {
            body_id: "tat".into()
        }))
    );
}
