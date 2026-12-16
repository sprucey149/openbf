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
        let tmp = std::env::temp_dir().join(format!("openbf_gc_keys_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Keys");
        let session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.scenarios.retain(|s| s.id == "cw_rep");
        Self { session, menus, save_dir, tmp }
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
        let cmd = self.menus.step_galactic_with_extra(input, start, gc_extra_input(edges));
        let Some(ShellCommand::Galactic(cmd)) = cmd else {
            return None;
        };
        self.session
            .handle_command(cmd.clone(), &mut self.menus.galactic, &self.save_dir, "Keys");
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
    assert!(matches!(r.key(KeyCode::Enter), Some(GcUiCommand::StartScenario { .. })));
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
        // A star has no planet screen: Enter moves a fleet there or does
        // nothing.
        if r.menus.galactic.bodies[i].kind == "Star" {
            continue;
        }
        assert!(matches!(r.key(KeyCode::Enter), Some(GcUiCommand::OpenBody(_))), "body {i}");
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
        assert_eq!(r.key(KeyCode::Backspace), Some(GcUiCommand::CloseBody), "body {i}");
        assert_eq!(r.screen(), GcScreen::GalaxyOverview, "body {i}");
    }
    assert_eq!(acted, 1, "no planet offered an action");
}

#[test]
fn a_new_fleet_can_move_with_the_keyboard() {
    let mut r = Rig::new("fleet");
    r.key(KeyCode::Enter);
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    // As after a move: the home planet holds no fleet, and the side can pay.
    let state = r.session.state.as_mut().expect("campaign");
    let side = state.active_side;
    let home = state
        .fleets
        .iter()
        .find(|(b, f)| f.has(side) && state.side_owns_any_site_on(b, side))
        .map(|(b, _)| b.clone())
        .expect("a fleet at home");
    state.set_fleet(&home, side, false);
    state.sides[usize::from(side)].credits = 1000;
    r.session.sync_ui(&mut r.menus.galactic);
    let count = |r: &Rig| {
        let s = r.session.state.as_ref().unwrap();
        s.fleets.values().filter(|f| f.has(side)).count()
    };
    let before = count(&r);
    // Build a fleet where the planet offers it, all on Enter and the arrows.
    let mut built = false;
    for i in 0..r.menus.galactic.bodies.len() {
        r.menus.galactic.selected_body = i;
        // A star moves straight from the map.
        if matches!(r.key(KeyCode::Enter), Some(GcUiCommand::MoveFleet { .. })) {
            assert_eq!(r.menus.galactic.bodies[i].kind, "Star");
            return;
        }
        if r.screen() != GcScreen::BodyView {
            continue;
        }
        if let Some(k) =
            r.menus.galactic.body_actions().iter().position(|a| *a == BodyAction::BuildFleet)
        {
            for _ in 0..k {
                r.key(KeyCode::ArrowRight);
            }
            assert!(matches!(r.key(KeyCode::Enter), Some(GcUiCommand::BuildFleet { .. })));
            built = true;
            break;
        }
        r.key(KeyCode::Backspace);
    }
    assert!(built, "no planet offered Build Fleet");
    assert_eq!(count(&r), before + 1);
    assert_ne!(r.screen(), GcScreen::GcPause);
    // Back on the galaxy, some planet offers Move Fleet, and Enter moves.
    if r.screen() == GcScreen::BodyView {
        r.key(KeyCode::Backspace);
    }
    assert_eq!(r.screen(), GcScreen::GalaxyOverview);
    for i in 0..r.menus.galactic.bodies.len() {
        r.menus.galactic.selected_body = i;
        // A star moves straight from the map.
        if matches!(r.key(KeyCode::Enter), Some(GcUiCommand::MoveFleet { .. })) {
            assert_eq!(r.menus.galactic.bodies[i].kind, "Star");
            return;
        }
        if r.screen() != GcScreen::BodyView {
            continue;
        }
        if let Some(k) =
            r.menus.galactic.body_actions().iter().position(|a| *a == BodyAction::MoveFleet)
        {
            for _ in 0..k {
                r.key(KeyCode::ArrowRight);
            }
            assert!(matches!(r.key(KeyCode::Enter), Some(GcUiCommand::MoveFleet { .. })));
            assert_ne!(r.screen(), GcScreen::GcPause);
            return;
        }
        r.key(KeyCode::Backspace);
    }
    panic!("no planet offered Move Fleet after the build");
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
