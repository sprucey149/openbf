//! The planet screen offers one fleet action: Attack against an enemy, Move
//! Fleet otherwise, never both for the same thing.

use super::tests::sample_bodies;
use super::*;
use crate::shell_ps2::{Page, ShellCommand, ShellMenus};

fn state(f: impl FnOnce(&mut GcBodySummary)) -> GcUiState {
    let mut body = sample_bodies().remove(0);
    body.can_move_here = false;
    body.can_build_fleet = false;
    body.has_enemy_fleet = false;
    body.sites.truncate(1);
    let site = &mut body.sites[0];
    site.can_attack = false;
    site.can_land = false;
    site.can_push_from = None;
    site.dormant = false;
    site.out_of_play = false;
    f(&mut body);
    GcUiState {
        bodies: vec![body],
        can_act: true,
        ..Default::default()
    }
}

#[test]
fn an_enemy_planet_offers_attack_and_no_move() {
    // From this orbit, and by a fleet arriving.
    let here = state(|b| {
        b.sites[0].can_attack = true;
        b.sites[0].can_land = true;
    });
    assert_eq!(here.body_actions(), [BodyAction::Attack]);
    let arriving = state(|b| {
        b.sites[0].can_attack = true;
        b.can_move_here = true;
    });
    assert_eq!(arriving.body_actions(), [BodyAction::Attack]);
}

#[test]
fn a_friendly_planet_offers_only_the_move_and_it_lands_nowhere() {
    let mut gc = state(|b| b.can_move_here = true);
    assert_eq!(gc.body_actions(), [BodyAction::MoveFleet]);
    assert_eq!(BodyAction::MoveFleet.label(), "Move Fleet");
    gc.screen = GcScreen::BodyView;
    let mut m = ShellMenus::new(&|_k, en| en.to_owned());
    m.page = Page::GalacticConquest;
    m.galactic = gc;
    let input = MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert_eq!(
        m.step(input, false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::MoveFleet {
            to_body: "tat".into(),
            land_site: None,
        }))
    );
}

#[test]
fn an_enemy_fleet_with_nothing_to_land_on_is_attacked() {
    let gc = state(|b| {
        b.can_move_here = true;
        b.has_enemy_fleet = true;
    });
    assert_eq!(gc.body_actions(), [BodyAction::AttackFleet]);
    assert_eq!(BodyAction::AttackFleet.label(), "Attack");
}
