//! The keyboard and pad on the Galactic Conquest screens, through the real
//! key map (kbm::menu_key, menu_bits) and the screens' step: Escape and pad
//! Start open the pause menu, Enter only ever accepts, Backspace goes back.

use super::tests::{test_galaxy_def, test_installed_maps};
use super::*;
use ui::menu::MenuInput;
use ui::shell_ps2::galactic::BodyAction;
use ui::shell_ps2::{Page, ShellCommand, ShellMenus};
use winit::keyboard::KeyCode;

struct Rig {
    session: GcSession,
    menus: ShellMenus,
    save_dir: PathBuf,
    tmp: PathBuf,
}

impl Rig {
    fn new(tag: &str) -> Self {
        Self::with_def(tag, test_galaxy_def())
    }

    fn with_def(tag: &str, def: manifest::galactic::GalaxyDef) -> Self {
        let tmp = std::env::temp_dir().join(format!("openbf_gc_keys_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Keys");
        let session = GcSession::new_with_def(def, test_installed_maps(), BTreeSet::new(), false);
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.scenarios.retain(|s| s.id == "cw_rep");
        Self {
            session,
            menus,
            save_dir,
            tmp,
        }
    }

    /// One frame of menu edges, as the single player's front step reads them.
    fn edges(&mut self, edges: u32) -> Option<GcUiCommand> {
        let input = MenuInput {
            up: edges & 1 != 0,
            down: edges & 2 != 0,
            left: edges & 4 != 0,
            right: edges & 8 != 0,
            confirm: edges & 16 != 0,
            back: edges & 32 != 0,
        };
        let start = edges & 64 != 0;
        let cmd = self
            .menus
            .step_galactic_with_extra(input, start, gc_extra_input(edges));
        let Some(ShellCommand::Galactic(cmd)) = cmd else {
            return None;
        };
        self.session.handle_command(
            cmd.clone(),
            &mut self.menus.galactic,
            &self.save_dir,
            "Keys",
        );
        Some(cmd)
    }

    /// A keyboard key tapped on the shell screen (shell mapping).
    fn key(&mut self, code: KeyCode) -> Option<GcUiCommand> {
        self.edges(game::kbm::menu_bits(game::kbm::menu_key(code), true))
    }

    fn screen(&self) -> GcScreen {
        self.menus.galactic.screen
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

#[test]
fn enter_accepts_and_escape_pauses_on_the_galaxy_screens() {
    let mut r = Rig::new("flow");
    // Enter starts the campaign on the scenario list.
    assert!(matches!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::StartScenario { .. })
    ));
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);

    // Escape pauses on the galaxy; Escape again resumes.
    r.key(KeyCode::Escape);
    assert_eq!(r.screen(), GcScreen::GcPause);
    r.key(KeyCode::Escape);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    // Pad Start pauses too; Enter on Resume resumes.
    r.edges(64);
    assert_eq!(r.screen(), GcScreen::GcPause);
    r.key(KeyCode::Enter);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);

    // Enter opens each planet, never the pause; there every action runs on
    // Enter, Escape pauses and Backspace goes back to the galaxy.
    let mut acted = 0;
    for i in 0..r.menus.galactic.bodies.len() {
        r.menus.galactic.selected_body = i;
        // A star has no planet screen; Enter picks up a fleet or builds
        // one where the prompt says so (map_accept_tests).
        if r.menus.galactic.bodies[i].kind == "Star"
            || r.menus.galactic.map_accept().label().is_some()
        {
            continue;
        }
        assert!(
            matches!(r.key(KeyCode::Enter), Some(GcUiCommand::OpenBody(_))),
            "body {i}"
        );
        assert_eq!(r.screen(), GcScreen::BodyView, "body {i}");
        r.key(KeyCode::Escape);
        assert_eq!(r.screen(), GcScreen::GcPause, "body {i}");
        r.key(KeyCode::Escape);
        assert_eq!(r.screen(), GcScreen::BodyView, "body {i}");
        let actions = r.menus.galactic.body_actions();
        if !actions.is_empty() && acted == 0 {
            let cmd = r.key(KeyCode::Enter);
            assert!(
                !matches!(cmd, None | Some(GcUiCommand::CloseBody)),
                "body {i}: {actions:?} -> {cmd:?}"
            );
            assert_ne!(r.screen(), GcScreen::GcPause, "body {i}");
            acted += 1;
            if r.screen() != GcScreen::BodyView {
                break;
            }
        }
        assert_eq!(
            r.key(KeyCode::Backspace),
            Some(GcUiCommand::CloseBody),
            "body {i}"
        );
        assert_eq!(r.screen(), GcScreen::GalaxyOverview, "body {i}");
    }
    assert_eq!(acted, 1, "no planet offered an action");
}

/// The home planet with no fleet and credits to pay: (side, home).
fn empty_home(r: &mut Rig, credits: u32) -> (u8, String) {
    let state = r.session.state.as_mut().expect("campaign");
    let side = state.active_side;
    let home = state
        .fleets
        .iter()
        .find(|(b, f)| f.has(side) && state.side_owns_any_site_on(b, side))
        .map(|(b, _)| b.clone())
        .expect("a fleet at home");
    state.set_fleet(&home, side, false);
    state.sides[usize::from(side)].credits = credits;
    r.session.sync_ui(&mut r.menus.galactic);
    let i = r
        .menus
        .galactic
        .bodies
        .iter()
        .position(|b| b.id == home)
        .unwrap();
    r.menus.galactic.selected_body = i;
    (side, home)
}

fn fleets(r: &Rig, side: u8) -> usize {
    let s = r.session.state.as_ref().unwrap();
    s.fleets.values().filter(|f| f.has(side)).count()
}

#[test]
fn a_new_fleet_can_move_with_the_keyboard() {
    let mut r = Rig::new("fleet");
    r.key(KeyCode::Enter);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    let (side, home) = empty_home(&mut r, 1000);
    let before = fleets(&r, side);
    // Enter on the empty home planet builds there, from the map.
    assert_eq!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::BuildFleet {
            body_id: home.clone()
        })
    );
    assert_eq!(fleets(&r, side), before + 1);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);

    // The planet screen's Build Fleet still works (R2 opens the planet).
    let (side, home) = empty_home(&mut r, 1000);
    r.edges(game::kbm::MENU_ZOOM_IN);
    assert_eq!(r.screen(), GcScreen::BodyView);
    let k = r
        .menus
        .galactic
        .body_actions()
        .iter()
        .position(|a| *a == BodyAction::BuildFleet)
        .expect("the planet offers Build Fleet");
    for _ in 0..k {
        r.key(KeyCode::ArrowRight);
    }
    assert!(matches!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::BuildFleet { .. })
    ));
    assert_eq!(fleets(&r, side), before + 1);
    r.key(KeyCode::Backspace);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);

    // Enter picks the new fleet up; Enter on a reachable body moves it (a
    // star at once, a planet through its Move Fleet action).
    let i = r
        .menus
        .galactic
        .bodies
        .iter()
        .position(|b| b.id == home)
        .unwrap();
    r.menus.galactic.selected_body = i;
    assert_eq!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::PickFleet {
            body_id: Some(home.clone())
        })
    );
    assert_eq!(
        r.menus.galactic.selected_fleet_body.as_deref(),
        Some(home.as_str())
    );
    for i in 0..r.menus.galactic.bodies.len() {
        let b = &r.menus.galactic.bodies[i];
        if b.id == home || !b.can_move_here {
            continue;
        }
        r.menus.galactic.selected_body = i;
        if matches!(r.key(KeyCode::Enter), Some(GcUiCommand::MoveFleet { .. })) {
            assert_eq!(r.menus.galactic.bodies[i].kind, "Star");
            return;
        }
        assert_eq!(r.screen(), GcScreen::BodyView);
        if let Some(k) = r
            .menus
            .galactic
            .body_actions()
            .iter()
            .position(|a| matches!(a, BodyAction::MoveFleet | BodyAction::Attack))
        {
            let attack = r.menus.galactic.body_actions()[k] == BodyAction::Attack;
            for _ in 0..k {
                r.key(KeyCode::ArrowRight);
            }
            // Against an enemy the fleet moves by attacking, so only that is
            // offered.
            let cmd = r.key(KeyCode::Enter);
            assert!(
                match attack {
                    true => matches!(cmd, Some(GcUiCommand::AttackSite { .. })),
                    false => matches!(cmd, Some(GcUiCommand::MoveFleet { .. })),
                },
                "{cmd:?}"
            );
            assert_ne!(r.screen(), GcScreen::GcPause);
            return;
        }
        r.key(KeyCode::Backspace);
    }
    panic!("no body offered Move Fleet after the build");
}

/// Accept on the map's own empty planet through the session: the fleet is
/// in the campaign and paid for; short of credits, or with a fleet there,
/// nothing is built. Back drops a picked fleet, and a new turn starts with
/// none picked.
#[test]
fn accept_on_the_map_builds_in_the_campaign() {
    let mut r = Rig::new("build");
    r.key(KeyCode::Enter);
    let (side, home) = empty_home(&mut r, 1000);
    let cost = r.menus.galactic.fleet_cost;
    let before = fleets(&r, side);
    r.key(KeyCode::Enter);
    let state = r.session.state.as_ref().unwrap();
    assert!(
        state.has_fleet(&home, side),
        "the built fleet is in the campaign"
    );
    assert_eq!(state.sides[usize::from(side)].credits, 1000 - cost);
    assert_eq!(fleets(&r, side), before + 1);
    // A fleet there now: Enter picks it up, nothing more is built.
    let credits = r.session.state.as_ref().unwrap().sides[usize::from(side)].credits;
    assert_eq!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::PickFleet {
            body_id: Some(home.clone())
        })
    );
    assert_eq!(fleets(&r, side), before + 1);
    assert_eq!(
        r.session.state.as_ref().unwrap().sides[usize::from(side)].credits,
        credits
    );
    assert_eq!(r.menus.galactic.picked_fleet(), Some(home.as_str()));
    // Backspace drops it (Deselect), then pauses.
    assert_eq!(
        r.key(KeyCode::Backspace),
        Some(GcUiCommand::PickFleet { body_id: None })
    );
    assert_eq!(r.menus.galactic.selected_fleet_body, None);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    r.key(KeyCode::Backspace);
    assert_eq!(r.screen(), GcScreen::GcPause);
    r.key(KeyCode::Escape);

    // Short of credits: the prompt dims and Enter builds nothing. A fleet
    // kept elsewhere (the enemy's planet: the test galaxy has two) so the
    // next one has a price.
    let enemy_home = r
        .menus
        .galactic
        .bodies
        .iter()
        .find(|b| b.id != home)
        .unwrap()
        .id
        .clone();
    r.session
        .state
        .as_mut()
        .unwrap()
        .set_fleet(&enemy_home, side, true);
    let (side, home) = empty_home(&mut r, 0);
    assert!(r.menus.galactic.fleet_cost > 0);
    let before = fleets(&r, side);
    assert_eq!(
        r.menus.galactic.map_accept(),
        ui::shell_ps2::galactic::MapAccept::Build { affordable: false }
    );
    r.key(KeyCode::Enter);
    let state = r.session.state.as_ref().unwrap();
    assert!(!state.has_fleet(&home, side));
    assert_eq!(state.sides[usize::from(side)].credits, 0);
    assert_eq!(fleets(&r, side), before);

    // A fleet picked this turn is dropped when the turn ends.
    let state = r.session.state.as_mut().unwrap();
    state.set_fleet(&enemy_home, side, false);
    state.set_fleet(&home, side, true);
    r.session.sync_ui(&mut r.menus.galactic);
    r.key(KeyCode::Enter);
    assert_eq!(r.menus.galactic.picked_fleet(), Some(home.as_str()));
    // Skip opens the summary; its Back returns with the fleet still picked.
    r.edges(game::kbm::MENU_SQUARE);
    assert_eq!(r.screen(), GcScreen::TurnSummary);
    assert_eq!(r.key(KeyCode::Backspace), None);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    assert_eq!(r.menus.galactic.picked_fleet(), Some(home.as_str()));
    // The summary's End Turn ends the turn.
    r.edges(game::kbm::MENU_SQUARE);
    assert_eq!(r.key(KeyCode::Enter), Some(GcUiCommand::SkipTurn));
    assert_eq!(r.session.picked_fleet(), None);
    assert_eq!(r.menus.galactic.selected_fleet_body, None);
}

/// A picked fleet is the only one that moves: Move and the ghost show only
/// where it can go, and a move it cannot make is refused, never sent with
/// another fleet that could.
#[test]
fn only_the_picked_fleet_moves() {
    use manifest::galactic::{Anchor, Body, Lane, LaneEras};
    let mut def = test_galaxy_def();
    for id in ["s1", "s2"] {
        def.bodies.insert(
            id.into(),
            Body {
                kind: manifest::galactic::BodyKind::Star,
                name: id.into(),
                name_key: None,
                anchor: Anchor::Entity(id.into()),
                model: None,
                sky_world: String::new(),
                retired_hold_bonus: Default::default(),
                sites: BTreeMap::new(),
            },
        );
    }
    for (a, b) in [("tat", "s1"), ("s1", "s2")] {
        def.lanes.push(Lane {
            a: a.into(),
            b: b.into(),
            eras: LaneEras::All,
        });
    }
    let mut r = Rig::with_def("picked", def);
    r.key(KeyCode::Enter);
    let state = r.session.state.as_mut().unwrap();
    let side = state.active_side;
    assert!(state.has_fleet("nab", side));
    state.set_fleet("s2", side, true);
    r.session.sync_ui(&mut r.menus.galactic);
    let at = |r: &Rig, id: &str| {
        r.menus
            .galactic
            .bodies
            .iter()
            .position(|b| b.id == id)
            .unwrap()
    };

    // Unpicked, s1 is in reach of the s2 fleet.
    let s1 = at(&r, "s1");
    assert!(r.menus.galactic.bodies[s1].can_move_here);
    // Pick the nab fleet: s1 is out of its reach.
    r.menus.galactic.selected_body = at(&r, "nab");
    assert_eq!(
        r.key(KeyCode::Enter),
        Some(GcUiCommand::PickFleet {
            body_id: Some("nab".into())
        })
    );
    r.menus.galactic.selected_body = s1;
    assert!(!r.menus.galactic.bodies[s1].can_move_here);
    assert_eq!(
        r.menus.galactic.map_accept(),
        ui::shell_ps2::galactic::MapAccept::Nothing
    );
    assert_eq!(r.menus.galactic.ghost_body(), None);
    assert_eq!(r.key(KeyCode::Enter), None);
    // Sent anyway (a stale or remote request): refused, nothing moves.
    r.session.handle_command(
        GcUiCommand::MoveFleet {
            to_body: "s1".into(),
            land_site: None,
        },
        &mut r.menus.galactic,
        &r.save_dir,
        "Keys",
    );
    let state = r.session.state.as_ref().unwrap();
    assert!(state.has_fleet("nab", side) && state.has_fleet("s2", side));
    assert!(!state.has_fleet("s1", side));
}

#[test]
fn tab_and_select_open_help_over_the_galaxy() {
    use ui::shell_ps2::galactic::GcHelpTopic;
    let mut r = Rig::new("help");
    r.key(KeyCode::Enter);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    let pages = (1..=3).map(|n| format!("page {n}")).collect();
    r.menus.galactic.help_pages.set(GcHelpTopic::Move, pages);
    // Tab opens the pages; the arrows turn them; Space ends no turn.
    r.key(KeyCode::Tab);
    let page = |r: &Rig| r.menus.galactic.help.map(|h| h.page);
    assert_eq!(page(&r), Some(0));
    r.key(KeyCode::ArrowRight);
    assert_eq!(page(&r), Some(1));
    let turn = r.session.state.as_ref().unwrap().turn;
    assert_eq!(r.key(KeyCode::Space), None);
    r.session.sync_ui(&mut r.menus.galactic);
    assert_eq!(r.session.state.as_ref().unwrap().turn, turn);
    assert_eq!(page(&r), Some(1));
    // Escape closes the pages, not into the pause menu; Enter closes too.
    r.key(KeyCode::Escape);
    assert_eq!((page(&r), r.screen()), (None, GcScreen::GalaxyOverview));
    r.key(KeyCode::Tab);
    r.key(KeyCode::Enter);
    assert_eq!((page(&r), r.screen()), (None, GcScreen::GalaxyOverview));
    // A seat's pad: Select is its Help press.
    let mut owners = input::owners::PadOwners::<u32>::default();
    owners.join_pad(7);
    let select = game::local_seats::PartyPress {
        select: true,
        ..Default::default()
    };
    let p = gc_seat_presses(&owners, &[(0, 0)], &[(7, select)], 0);
    assert!(p.len() == 1 && p[0].extra.help && !p[0].input.back);
}

#[test]
fn skip_shows_the_summary_and_only_its_end_turn_ends_the_turn() {
    let mut r = Rig::new("summary");
    r.key(KeyCode::Enter);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    let turn = |r: &Rig| r.session.state.as_ref().unwrap().turn;
    let before = turn(&r);
    // Space (the map's Skip) opens the summary; Backspace returns to the map.
    assert_eq!(r.key(KeyCode::Space), None);
    assert_eq!(r.screen(), GcScreen::TurnSummary);
    assert_eq!(r.key(KeyCode::Backspace), None);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    assert_eq!(turn(&r), before);
    // Escape there pauses; Escape again returns to the summary.
    r.key(KeyCode::Space);
    r.key(KeyCode::Escape);
    assert_eq!(r.screen(), GcScreen::GcPause);
    r.key(KeyCode::Escape);
    assert_eq!(r.screen(), GcScreen::TurnSummary);
    assert_eq!(turn(&r), before);
    // Enter is End Turn: the AI plays and the next turn comes back.
    assert_eq!(r.key(KeyCode::Enter), Some(GcUiCommand::SkipTurn));
    assert!(turn(&r) > before);
    assert_ne!(r.screen(), GcScreen::TurnSummary);
}
