//! Issue #227 on the real bake (data-gated: skipped when the bake is
//! absent): Mos Eisley's cantina droid platform is a hollow shell over the
//! terrain, and walks into its edge used to leave the soldier standing on
//! that terrain inside it, the top at his waist. Each walk below ended so
//! before `collision_fixes` filled the platform (from a 19,008-walk sweep
//! per map); now each must end on the cantina floor or the platform top.
//! Each walk: planted on the floor, 1 s standing, 2.5 s of full stick at a
//! fixed heading, 1 s at rest.

use core::sim::{buttons, PadState, Sim};
use core::unit::UnitSpec;
use glam::Vec3;

/// The cantina's placement on each map (it is turned half round).
fn placement(map: &str) -> Vec3 {
    if map == "bf1_tat2" {
        Vec3::new(-164.858, 15.0, 56.574)
    } else {
        Vec3::new(57.157, 0.0, 56.51)
    }
}

/// The feet at the end, in the cantina's model space, or None with no bake.
fn walk(map: &str, local: (f32, f32), heading: u32, sprint: bool) -> Option<Vec3> {
    let root = game::assets::baked_root();
    let dir = root.join(map);
    if !dir.join("manifest.ron").exists() || !root.join("classes").exists() {
        eprintln!("skipped: no {map} bake");
        return None;
    }
    let game_id = if map.starts_with("bf1") { "bf1" } else { "bf2" };
    let mut s = game::assets::load_scene(&dir).expect("scene");
    s.apply_mode_layer("con");
    if let Ok(c) = game::assets::load_common(&root.join(format!("common_{game_id}"))) {
        s.merge_common(c);
    }
    let db = game::roster::load_classdb(&root.join("classes"), game_id, &["rep", "cis"])
        .expect("classes");
    let class = if game_id == "bf1" {
        "rep_inf_clone_trooper"
    } else {
        "rep_inf_ep3_rifleman"
    };
    let consts = game::roster::ClassRoster::build(&db, class, 0, None)
        .expect("the trooper")
        .consts;
    let mut sim = Sim::empty(42);
    sim.heightfield = s.heightfield();
    s.install_collision(&mut sim);
    sim.ground_rules = core::soldier::GroundRules::for_game(game_id);
    let at = placement(map);
    let p0 = Vec3::new(at.x - local.0, at.y + 1.6, at.z - local.1);
    let h = sim
        .spawn(&UnitSpec {
            consts,
            ..UnitSpec::player_in_slot(0, 0, p0)
        })
        .expect("spawn");
    let i = h.index as usize;
    sim.units[i].soldier.pos = p0;
    let yaw = heading as f32 * std::f32::consts::TAU / 12.0;
    for k in 0..30 + 75 + 30 {
        sim.units[i].soldier.yaw = yaw;
        let walking = (30..105).contains(&k);
        sim.step(&[PadState {
            ly: if walking { 32767 } else { 0 },
            buttons: if walking && sprint {
                buttons::SPRINT
            } else {
                0
            },
            ..PadState::default()
        }]);
    }
    let p = sim.units[i].soldier.pos;
    Some(Vec3::new(at.x - p.x, p.y - at.y, at.z - p.z))
}

fn assert_not_under(map: &str, local: (f32, f32), heading: u32, sprint: bool) {
    let Some(end) = walk(map, local, heading, sprint) else {
        return;
    };
    // The cantina floor is at 0.505, the platform top at 0.997.
    assert!(
        end.y > 0.45,
        "{map} from {local:?} heading {heading} sprint {sprint}: \
         feet at {end} (under the floor, inside the platform)"
    );
}

#[test]
fn walks_into_the_cantina_platform_edge_end_on_a_floor() {
    for (local, heading, sprint) in [
        ((15.0, -10.0), 1, false),
        ((15.5, -9.5), 8, true),
        ((16.5, -8.5), 8, false),
    ] {
        assert_not_under("tat2", local, heading, sprint);
    }
    for (local, heading, sprint) in [((12.5, -12.5), 1, false), ((13.5, -12.5), 1, false)] {
        assert_not_under("bf1_tat2", local, heading, sprint);
    }
}
