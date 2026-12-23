//! The Jawa rule (maintainer, 2026-11-20, `game::jawa`): every Jawa carries
//! the arc caster and the fusion cutter on both games' maps; Hunt keeps the
//! arc caster at full strength. Needs the shared bake and the generated
//! missions; skips without them.

use game::jawa::{ARC_CASTER, NATIVE_ARC_CASTER_SCALE};
use game::mission::MissionDef;
use game::roster::{ClassRoster, FactionRoster};
use std::path::{Path, PathBuf};

const CUTTER: &str = "tat_weap_inf_jawa_fusioncutter";

fn engine_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn classes() -> Option<PathBuf> {
    let dir = game::assets::baked_root().join("classes");
    if !dir.join("bf1_des.ron").is_file() || !dir.join("bf2_des.ron").is_file() {
        eprintln!("SKIP: both games' desert sides must be baked");
        return None;
    }
    Some(dir)
}

fn native_jawa(classes: &Path, game: &str) -> ClassRoster {
    let (_, file) = game::native_teams::native_side(classes, game, game::jawa::CLASS).unwrap();
    let mut db = game::roster::load_classdb(classes, game, &[]).unwrap();
    db.load(&file).unwrap();
    ClassRoster::build(&db, game::jawa::CLASS, 1, None).unwrap()
}

fn weapons(class: &ClassRoster) -> Vec<&core::weapon::WeaponClass> {
    std::iter::once(&class.weapon)
        .chain(class.held.iter().map(|h| &h.weapon))
        .collect()
}

fn arc(class: &ClassRoster) -> &core::weapon::WeaponClass {
    weapons(class)
        .into_iter()
        .find(|w| w.name == ARC_CASTER)
        .unwrap_or_else(|| panic!("{}: no arc caster", class.class))
}

#[test]
fn every_jawa_carries_the_bf2_arc_caster_and_its_fusion_cutter() {
    let Some(classes) = classes() else { return };
    let donor = game::jawa::donor(&classes).unwrap();
    let mut armed = Vec::new();
    for game in ["bf1", "bf2"] {
        let mut jawa = native_jawa(&classes, game);
        assert_eq!(
            game::jawa::needs_arc_caster(&jawa),
            game == "bf1",
            "{game}: BF1's Jawa authors only the repair tool"
        );
        game::jawa::arm(&donor, &mut jawa).unwrap();
        assert!(!game::jawa::needs_arc_caster(&jawa), "{game}");
        assert_eq!(
            jawa.weapon.name, ARC_CASTER,
            "{game}: the arc caster is the primary"
        );
        assert!(
            weapons(&jawa).iter().any(|w| w.name == CUTTER),
            "{game}: the fusion cutter stays"
        );
        assert_eq!(weapons(&jawa).len(), 2, "{game}");
        let before = jawa.clone();
        game::jawa::arm(&donor, &mut jawa).unwrap();
        assert_eq!(
            weapons(&jawa).len(),
            weapons(&before).len(),
            "{game}: idempotent"
        );
        armed.push(jawa);
    }
    assert_eq!(
        arc(&armed[0]).ordnance,
        arc(&armed[1]).ordnance,
        "one arc caster on both games' maps"
    );
    assert_eq!(arc(&armed[0]).emitter, arc(&armed[1]).emitter);
}

#[test]
fn outside_hunt_the_arc_caster_is_scaled_and_the_cutter_untouched() {
    let Some(classes) = classes() else { return };
    let donor = game::jawa::donor(&classes).unwrap();
    let mut jawa = native_jawa(&classes, "bf2");
    game::jawa::arm(&donor, &mut jawa).unwrap();
    let full = arc(&jawa).clone();
    let cutter = weapons(&jawa)
        .into_iter()
        .find(|w| w.name == CUTTER)
        .unwrap()
        .clone();
    game::jawa::tame(&mut jawa);
    let tamed = arc(&jawa);
    assert!(full.ordnance.max_damage > 0.0);
    assert_eq!(
        tamed.ordnance.max_damage,
        full.ordnance.max_damage * NATIVE_ARC_CASTER_SCALE
    );
    let (fe, te) = (
        full.emitter.as_ref().unwrap(),
        tamed.emitter.as_ref().unwrap(),
    );
    assert_eq!(
        te.damage_threshold,
        fe.damage_threshold * NATIVE_ARC_CASTER_SCALE
    );
    assert_eq!(
        te.jump_deduction,
        fe.jump_deduction * NATIVE_ARC_CASTER_SCALE
    );
    assert_eq!(te.cone_length, fe.cone_length);
    // Issue #230: a longer wait between shots, so a knock-down ends first.
    assert!(full.shot_delay[1] < game::jawa::NATIVE_ARC_CASTER_SHOT_DELAY);
    assert_eq!(
        tamed.shot_delay,
        [game::jawa::NATIVE_ARC_CASTER_SHOT_DELAY; 2]
    );
    let after = weapons(&jawa)
        .into_iter()
        .find(|w| w.name == CUTTER)
        .unwrap();
    assert_eq!(after, &cutter);
}

#[test]
fn hunt_jawas_carry_the_arc_caster_at_full_strength_on_both_games_maps() {
    let Some(classes) = classes() else { return };
    let donor = game::jawa::donor(&classes).unwrap();
    let full = game::roster::weapon_from_db(&donor, ARC_CASTER).unwrap();
    for key in ["bf1_tat2_hunt", "tat2_hunt"] {
        let path = engine_dir().join(format!("missions/{key}.ron"));
        if !path.is_file() {
            eprintln!("SKIP: {key} is not generated");
            continue;
        }
        let m = MissionDef::load(&path).unwrap();
        let factions = [m.teams[0].faction.as_str(), m.teams[1].faction.as_str()];
        let (rosters, _) =
            FactionRoster::pair(&classes, &m.source_game, factions, Some(&m)).unwrap();
        let team = rosters.iter().find(|r| r.faction == "jawa").expect(key);
        for class in &team.classes {
            assert_eq!(class.weapon.name, ARC_CASTER, "{key}");
            assert_eq!(arc(class).ordnance, full.ordnance, "{key}: full strength");
            assert!(weapons(class).iter().any(|w| w.name == CUTTER), "{key}");
        }
    }
}

/// The longest spell, seconds, that a standing soldier spends knocked down,
/// getting up or in the get-up lock, with one native Jawa bot `dist` m away
/// for 3 min on BF2 Mos Eisley (three bot spots 1 m apart). `delay`
/// overrides the arc caster's time between shots.
fn longest_helpless(classes: &Path, dist: f32, delay: Option<f32>) -> Option<f32> {
    use core::sim::PadState;
    use core::unit::Controller;
    let donor = game::jawa::donor(classes).unwrap();
    let mut longest = 0u32;
    for k in 0..3 {
        let mut w = super::turret_damage::world("tat2", ["rep", "cis"])?;
        let p = super::auto_turret_damage::open_ground(&w).unwrap();
        let me = super::turret_damage::spawn(
            &mut w,
            "rep_inf_ep3_rifleman",
            0,
            p,
            Controller::Player { slot: 0 },
        );
        let mut jawa = native_jawa(classes, "bf2");
        game::jawa::arm(&donor, &mut jawa).unwrap();
        game::jawa::tame(&mut jawa);
        let c = jawa.register(&mut w.sim, &mut Vec::new());
        let at = p + glam::Vec3::X * dist + glam::Vec3::Z * (k as f32 - 1.0);
        let bot = w
            .sim
            .spawn(&c.spec(1, at, 0.0, Controller::Ai, 0, 0))
            .unwrap();
        if let Some(d) = delay {
            for wc in &mut w.sim.weapon_classes {
                if wc.name == ARC_CASTER {
                    wc.shot_delay = [d, d];
                }
            }
        }
        for h in [me, bot] {
            let u = w.sim.unit_mut(h).unwrap();
            u.health.max = 1e7;
            u.health.cur = 1e7;
        }
        let mut spell = 0u32;
        for _ in 0..180 * core::TICK_HZ {
            w.sim.step(&[PadState::default()]);
            let s = &w.sim.unit(me).unwrap().soldier;
            let helpless = s.stance.knocked() || (s.lock_hard && s.lock_timer > 0.0);
            spell = if helpless { spell + 1 } else { 0 };
            longest = longest.max(spell);
        }
    }
    Some(longest as f32 / core::TICK_HZ as f32)
}

/// Issue #230: a native Jawa used to knock a soldier down again before he
/// was up (the disc's 1 s between shots, the control); now each knock-down
/// ends before the next.
#[test]
fn a_native_jawa_lets_a_knocked_down_soldier_get_up() {
    let Some(classes) = classes() else { return };
    let Some(control) = longest_helpless(&classes, 6.0, Some(1.0)) else {
        return;
    };
    assert!(control > 5.0, "the control re-knocks: longest {control} s");
    for dist in [3.0, 6.0, 9.0] {
        let longest = longest_helpless(&classes, dist, None).unwrap();
        assert!(
            longest < 3.0,
            "{dist} m: helpless for {longest} s at a time"
        );
    }
}
