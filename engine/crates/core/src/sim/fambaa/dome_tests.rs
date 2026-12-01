//! Card FAMB-3 (`analysis/plan/FAMBAA.md`): the dome's one-way test, the
//! shield's loop with the generator's pulse, what the dome stops and what
//! passes, and the foot bots' rule.

use super::*;
use crate::collision::{HullPart, Layers, Shape};
use crate::guided::{GuidedClass, GuidedWeapon};
use crate::missile::MissileClass;
use crate::projectile::{Bolt, Shooter, Target};
use crate::sim::{buttons, Event, PadState};
use crate::sticky::{Sticky, StickyClass};
use crate::unit::{Controller, UnitHandle, UnitSpec};
use crate::vehicle::BlastSetup;
use crate::weapon::{BeamClass, ExplosionClass, OrdKind, OrdnanceClass, PropSource, WeaponClass};
use glam::{Mat4, Vec3};

const TICK: f32 = crate::TICK_DT;

/// A fambaa's spawn at `pos` for team 0.
fn spec_at(pos: Vec3) -> VehicleSpec {
    VehicleSpec {
        kind: VehicleKind::Turret,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: true,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 10_000.0,
        health_type: HealthType::Vehicle,
        seats: Vec::new(),
    }
}

/// Flat ground and one class, a 4 x 12 x 16 m box hull: the shield fambaa at
/// the origin, the generator 30 m down +z with its pulse from (0, 11, 0.68)
/// along -z, both team 0's. Returns (sim, shield, generator).
pub(in crate::sim) fn world() -> (Sim, VehicleHandle, VehicleHandle) {
    let mut s = Sim::empty(11);
    s.heightfield = Some(super::super::tests::flat_ground());
    s.battle = crate::battle::Battle::new([100; 2]);
    s.hover_params = vec![None];
    s.walker_params = vec![None];
    s.seat_setup = vec![None];
    s.blast_setup = vec![Some(BlastSetup {
        explosion: None,
        sphere_centre: Vec3::new(0.0, 6.0, 0.0),
        sphere_radius: 11.0,
    })];
    s.hull_parts = vec![Some(std::sync::Arc::from(vec![HullPart::new(
        Mat4::from_translation(Vec3::new(0.0, 6.0, 0.0)),
        Shape::Box {
            half: Vec3::new(2.0, 6.0, 8.0),
        },
        Layers::ALL,
    )]))];
    let shield = s.add_fambaa(FambaaRole::Shield, spec_at(Vec3::ZERO));
    let generator = s.add_fambaa(FambaaRole::Generator, spec_at(Vec3::new(0.0, 0.0, 30.0)));
    s.set_fambaa_pulse(generator, Vec3::new(0.0, 11.0, 0.68), Vec3::NEG_Z);
    (s, shield, generator)
}

fn idle(s: &mut Sim, n: usize) {
    for _ in 0..n {
        s.step(&[PadState::default()]);
    }
}

fn health(s: &Sim, h: VehicleHandle) -> f32 {
    s.vehicle(h).map_or(0.0, |v| v.health.cur)
}

fn dome_hits(s: &Sim) -> Vec<f32> {
    s.events
        .iter()
        .filter_map(|e| match e {
            Event::DomeHit { damage, .. } => Some(*damage),
            _ => None,
        })
        .collect()
}

/// A rifle: 40 a bolt, BuildingScale 0.5, 150 m/s for 2 s, no falloff.
pub(in crate::sim) fn rifle() -> WeaponClass {
    let mut w = WeaponClass::bf1_rifle();
    let o = &mut w.ordnance;
    o.velocity = 150.0;
    o.life_span = 2.0;
    o.max_damage = 40.0;
    o.min_damage = None;
    o.falloff = None;
    o.scales = [1.0; 7];
    o.scales[HealthType::Building as usize] = 0.5;
    w
}

/// A player of team 1 at `pos`, facing `yaw` with a level aim, holding `wc`.
fn player(s: &mut Sim, pos: Vec3, yaw: f32, wc: usize) -> UnitHandle {
    let p = s
        .spawn(&UnitSpec {
            weapon_class: wc,
            yaw,
            total_clips: 3,
            ..UnitSpec::player(1, pos)
        })
        .unwrap();
    s.units[p.index as usize].soldier.pitch = 0.0;
    p
}

fn who(s: &Sim, owner: UnitHandle, wc: usize) -> Shooter {
    Shooter {
        owner,
        team: s.unit(owner).unwrap().team,
        weapon_class: wc,
        is_player: true,
    }
}

/// A round of class `wc` in flight from `origin` along `dir`, as the
/// trigger leaves it (a missile with no lock, a shell on its arc).
fn round(s: &mut Sim, owner: UnitHandle, wc: usize, origin: Vec3, dir: Vec3) {
    let ord = s.weapon_classes[wc].ordnance.clone();
    let mut b = Bolt::fire(
        origin,
        dir,
        ord.velocity,
        ord.life_span,
        who(s, owner, wc),
        s.heightfield.as_ref(),
        s.water_plane(),
        &s.collision,
        crate::collision::HullFilter::All,
    )
    .shaped(&ord);
    if let Some(mc) = ord.missile {
        b.as_missile(&ord, &mc, None, &mut s.lcg);
    }
    s.bolts.push(b);
}

fn blast() -> ExplosionClass {
    ExplosionClass {
        damage: 200.0,
        damage_inner: 2.0,
        damage_outer: 8.0,
        ..Default::default()
    }
}

/// A rocket: a missile at 40 m/s for 4 s that bursts on impact.
fn rocket() -> WeaponClass {
    let mut w = WeaponClass::bf1_rifle();
    let o = &mut w.ordnance;
    o.kind = OrdKind::Missile;
    o.velocity = 40.0;
    o.life_span = 4.0;
    o.max_damage = 300.0;
    o.min_damage = None;
    o.falloff = None;
    o.scales = [1.0; 7];
    o.explosion = Some(blast());
    o.missile = Some(MissileClass::default());
    w
}

/// Is `p` on the dome's surface (within `tol` of it, in its unit frame)?
fn on_dome(p: Vec3, tol: f32) -> bool {
    ((p / DOME_HALF).length() - 1.0).abs() < tol
}

fn struck_at(s: &Sim) -> Option<Vec3> {
    s.events.iter().find_map(|e| match e {
        Event::BoltExpired { pos, struck: true } => Some(*pos),
        _ => None,
    })
}

#[test]
fn the_dome_test_is_one_way() {
    let (c, h) = (Vec3::ZERO, DOME_HALF);
    let entry = |from: Vec3, dir: Vec3, max: f32| dome_entry(from, dir, max, c, h);
    // Outside in: met at the surface.
    let t = entry(Vec3::new(0.0, 1.0, 100.0), Vec3::NEG_Z, 200.0).expect("outside in");
    let surface = 60.0 * (1.0f32 - (1.0 / 30.0f32).powi(2)).sqrt();
    assert!((t - (100.0 - surface)).abs() < 1e-3, "{t}");
    // Inside out: missed; a segment wholly inside: missed.
    assert_eq!(entry(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Z, 200.0), None);
    assert_eq!(entry(Vec3::new(0.0, 1.0, 10.0), Vec3::NEG_Z, 5.0), None);
    assert_eq!(entry(Vec3::new(0.0, 1.0, 10.0), Vec3::Z, 200.0), None);
    // Short of the surface, or moving away: missed.
    assert_eq!(entry(Vec3::new(0.0, 1.0, 100.0), Vec3::NEG_Z, 30.0), None);
    assert_eq!(entry(Vec3::new(0.0, 1.0, 100.0), Vec3::Z, 200.0), None);
    // A graze: just outside the rim misses, just inside it hits.
    assert_eq!(
        entry(Vec3::new(60.01, 0.0, 100.0), Vec3::NEG_Z, 200.0),
        None
    );
    let t = entry(Vec3::new(59.99, 0.0, 100.0), Vec3::NEG_Z, 200.0).expect("a graze");
    assert!((t - 100.0).abs() < 2.0, "{t}");
    // Over the top: the crown is 30 m up.
    assert!(entry(Vec3::new(0.0, 29.9, 100.0), Vec3::NEG_Z, 200.0).is_some());
    assert_eq!(entry(Vec3::new(0.0, 30.1, 100.0), Vec3::NEG_Z, 200.0), None);
    // A line through it from outside is blocked; one from inside is not.
    let d = Dome {
        fambaa: VehicleHandle { index: 0, gen: 1 },
        centre: c,
        half: h,
    };
    assert!(d.blocks(Vec3::new(0.0, 1.0, 100.0), Vec3::new(0.0, 1.0, -100.0)));
    assert!(!d.blocks(Vec3::new(0.0, 1.0, 10.0), Vec3::new(0.0, 1.0, 100.0)));
    assert!(d.contains(Vec3::new(0.0, 1.0, 59.0)) && !d.contains(Vec3::new(0.0, 1.0, 61.0)));
}

#[test]
fn the_shield_is_on_from_tick_one() {
    let (mut s, shield, _) = world();
    assert_eq!(
        s.fambaa_shield,
        FambaaShield {
            points: 0.0,
            on: false,
            clips: SHIELD_CLIPS,
            shot_wait: 0,
            pulse_wait: 0,
        },
        "tick 0"
    );
    assert_eq!(s.dome(), None);
    idle(&mut s, 1);
    assert!(s.fambaa_shield.on);
    assert_eq!(s.fambaa_shield.points, SHIELD_MAX);
    assert_eq!(s.dome().map(|d| d.fambaa), Some(shield));
}

#[test]
fn the_shield_is_reset_every_tenth_and_never_falls_under_90000() {
    let (mut s, _, _) = world();
    let (mut on, mut full, mut low) = (0, 0, f32::MAX);
    for _ in 0..450 {
        idle(&mut s, 1);
        on += u32::from(s.dome().is_some());
        full += u32::from(s.fambaa_shield.points == SHIELD_MAX);
        // The drain comes before the shot: the tick's low is a drain under
        // what the last tick left.
        low = low.min(s.fambaa_shield.points - SHIELD_MAX * TICK);
    }
    assert_eq!(on, 450);
    assert_eq!(full, 150, "a shot every 0.1 s");
    assert!(low >= 89_990.0, "{low}");
}

#[test]
fn the_shield_drops_about_a_second_after_the_generator_dies() {
    let (mut s, _, generator) = world();
    idle(&mut s, 20);
    s.destroy_vehicle(generator, None);
    let mut off = None;
    for k in 1..=60 {
        idle(&mut s, 1);
        if s.dome().is_none() {
            off = Some(k);
            break;
        }
    }
    let secs = off.expect("the dome drops") as f32 * TICK;
    assert!((0.95..=1.10).contains(&secs), "{secs} s");
    idle(&mut s, 12 * crate::TICK_HZ as usize);
    assert_eq!(s.dome(), None, "still off 12 s later");
}

#[test]
fn the_pulse_ray_runs_from_hp_fire_and_first_hits_the_shield_fambaa() {
    let (s, shield, generator) = world();
    let (gen, from, dir) = s.fambaa_pulse_ray().unwrap();
    assert_eq!(gen, generator);
    assert!(from.distance(Vec3::new(0.0, 11.0, 30.68)) < 1e-4, "{from}");
    assert!(dir.distance(Vec3::NEG_Z) < 1e-6, "{dir}");
    // It runs through the generator's own hull (a ray from behind meets
    // it first), which it passes.
    assert!(s
        .collision
        .ray_with(
            from - dir * 20.0,
            dir,
            25.0,
            Layers::ORDNANCE,
            crate::collision::HullFilter::All
        )
        .is_some_and(|r| r.owner == Some(generator)));
    assert_eq!(s.fambaa_pulse_hit(), Some(Some(shield)));
}

#[test]
fn a_body_on_the_ray_starves_the_shield_and_it_returns_within_a_tenth() {
    let (mut s, _, _) = world();
    idle(&mut s, 10);
    // A body on the ray between the two, its top at 12 m (the ray is 11 m
    // up): a building of no side.
    let mut blocker = spec_at(Vec3::new(0.0, 0.0, 15.0));
    blocker.home_team = None;
    let body = s.spawn_vehicle(&blocker);
    assert_eq!(s.fambaa_pulse_hit(), Some(Some(body)));
    let mut off = None;
    for k in 1..=60 {
        idle(&mut s, 1);
        if s.dome().is_none() {
            off = Some(k);
            break;
        }
    }
    let secs = off.expect("starved") as f32 * TICK;
    assert!((0.95..=1.15).contains(&secs), "{secs} s");
    idle(&mut s, 30);
    assert_eq!(s.dome(), None, "off while the body stays");
    s.destroy_vehicle(body, None);
    let mut back = None;
    for k in 1..=10 {
        idle(&mut s, 1);
        if s.dome().is_some() {
            back = Some(k);
            break;
        }
    }
    assert!(back.is_some_and(|k| k <= 3), "back within 0.1 s: {back:?}");
}

/// The shot test of a player firing `wc` from `pos` (facing `yaw`) for
/// `secs`: the fambaa's health lost, the dome hits.
fn hold_fire(s: &mut Sim, pos: Vec3, yaw: f32, secs: f32) -> (UnitHandle, Vec<f32>) {
    let wc = s.add_weapon_class(rifle());
    let p = player(s, pos, yaw, wc);
    let mut hits = Vec::new();
    for _ in 0..(secs * crate::TICK_HZ as f32) as usize {
        s.step(&[PadState {
            buttons: buttons::FIRE,
            ..Default::default()
        }]);
        s.units[p.index as usize].soldier.pitch = 0.0;
        hits.extend(dome_hits(s));
    }
    (p, hits)
}

#[test]
fn a_bolt_from_75_m_stops_at_the_dome_and_spares_the_fambaa() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let (_, hits) = hold_fire(
        &mut s,
        Vec3::new(0.0, 0.0, -75.0),
        std::f32::consts::PI,
        4.0,
    );
    assert!(hits.len() > 5, "{hits:?}");
    assert!(
        hits.iter().all(|&d| d == 40.0),
        "shield points only: {hits:?}"
    );
    assert_eq!(health(&s, shield), 10_000.0);
    assert!(s.dome().is_some(), "the next shot refills it");
    // The control: with the dome down, the same bolts reach the fambaa.
    let (mut s, shield, _) = world();
    s.fambaas.clear();
    hold_fire(
        &mut s,
        Vec3::new(0.0, 0.0, -75.0),
        std::f32::consts::PI,
        1.0,
    );
    assert!(health(&s, shield) < 10_000.0);
}

#[test]
fn a_bolt_from_inside_hits_the_fambaa() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let (_, hits) = hold_fire(
        &mut s,
        Vec3::new(0.0, 0.0, -30.0),
        std::f32::consts::PI,
        2.0,
    );
    assert!(hits.is_empty(), "{hits:?}");
    let lost = 10_000.0 - health(&s, shield);
    assert!(lost > 0.0);
    assert_eq!(lost % 20.0, 0.0, "40 x BuildingScale 0.5 a hit: {lost}");
}

#[test]
fn a_shot_from_inside_leaves_freely() {
    let (mut s, _, _) = world();
    idle(&mut s, 1);
    let out = s
        .spawn(&UnitSpec::trooper(0, Vec3::new(0.0, 0.0, -66.0)))
        .unwrap();
    // 4 m inside the surface, the trooper 6 m outside it.
    let (_, hits) = hold_fire(&mut s, Vec3::new(0.0, 0.0, -56.0), 0.0, 1.0);
    assert!(hits.is_empty());
    assert!(s.unit(out).is_none_or(|u| u.health.cur < u.health.max));
}

#[test]
fn a_missile_from_outside_stops_and_detonates_at_the_dome() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let wc = s.add_weapon_class(rocket());
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    round(&mut s, p, wc, Vec3::new(0.0, 1.5, -80.0), Vec3::Z);
    let (mut at, mut hits) = (None, Vec::new());
    for _ in 0..90 {
        idle(&mut s, 1);
        at = at.or(struck_at(&s));
        hits.extend(dome_hits(&s));
    }
    let at = at.expect("it struck");
    assert!(on_dome(at, 0.01), "{at}");
    assert_eq!(hits, vec![300.0]);
    assert!(s.bolts.is_empty());
    assert_eq!(health(&s, shield), 10_000.0);
}

#[test]
fn a_rocket_stopped_at_the_dome_hurts_a_soldier_inside_its_blast() {
    let (mut s, _, _) = world();
    idle(&mut s, 1);
    let wc = s.add_weapon_class(rocket());
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    // 3 m inside the surface, on the rocket's line.
    let inside = s
        .spawn(&UnitSpec::trooper(0, Vec3::new(0.0, 0.0, -57.0)))
        .unwrap();
    let hp = s.unit(inside).unwrap().health.cur;
    round(&mut s, p, wc, Vec3::new(0.0, 1.5, -80.0), Vec3::Z);
    let (mut at, mut hits, mut direct) = (None, Vec::new(), false);
    for _ in 0..60 {
        idle(&mut s, 1);
        at = at.or(struck_at(&s));
        hits.extend(dome_hits(&s));
        // The rocket itself never reaches him: only its blast does.
        direct |= s
            .events
            .iter()
            .any(|e| matches!(e, Event::Hit { victim, direct: true, .. } if *victim == inside));
    }
    let at = at.expect("it struck");
    assert!(on_dome(at, 0.01), "stopped at the dome: {at}");
    assert_eq!(hits, vec![300.0], "the dome took the rocket once");
    assert!(!direct, "no direct hit on the soldier");
    let after = s.unit(inside).map_or(0.0, |u| u.health.cur);
    assert!(after < hp, "the blast crosses the dome: {hp} -> {after}");
}

struct NoProps;
impl PropSource for NoProps {
    fn prop(&self, _: &str) -> Option<&str> {
        None
    }
    fn prop_hash(&self, _: u32) -> Option<&str> {
        None
    }
}

#[test]
fn a_guided_rocket_from_outside_stops_at_the_dome() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let mut class = GuidedClass::from_props(&NoProps);
    let f = &mut class.flight;
    (f.acceleration, f.min_speed, f.mid_speed, f.max_speed) = (80.0, 30.0, 30.0, 30.0);
    (f.boost_speed, f.energy_max, f.energy_auto_restore) = (80.0, 200.0, -5.0);
    class.explosion = Some(blast());
    class.noncritical = Some(blast());
    class.contact_damage = [250.0, 250.0];
    let wc = s.add_weapon_class(WeaponClass {
        rounds_per_clip: 1,
        initial_salvo_delay: 0.3,
        trigger_single: true,
        guided: Some(Box::new(GuidedWeapon {
            class,
            spawn_offset: Vec3::new(0.0, 1.0, 5.0),
            requires_award: false,
        })),
        ..Default::default()
    });
    player(
        &mut s,
        Vec3::new(0.0, 0.0, -100.0),
        std::f32::consts::PI,
        wc,
    );
    let press = |s: &mut Sim, b: u32| {
        s.step(&[PadState {
            buttons: b,
            ..Default::default()
        }]);
    };
    press(&mut s, buttons::FIRE);
    let mut hits = Vec::new();
    let mut gone = None;
    for _ in 0..150 {
        press(&mut s, 0);
        hits.extend(dome_hits(&s));
        gone = gone.or(s.events.iter().find_map(|e| match e {
            Event::GuidedGone { pos, .. } => Some(*pos),
            _ => None,
        }));
    }
    assert_eq!(hits.len(), 1, "{hits:?}");
    let at = gone.expect("it went off");
    assert!(on_dome(at, 0.02), "{at}");
    assert_eq!(health(&s, shield), 10_000.0);
}

#[test]
fn an_impact_shell_from_outside_detonates_at_the_dome() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let mut w = rocket();
    w.ordnance.kind = OrdKind::Shell;
    w.ordnance.missile = None;
    w.ordnance.gravity = 1.0;
    w.ordnance.velocity = 60.0;
    let wc = s.add_weapon_class(w);
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    round(&mut s, p, wc, Vec3::new(0.0, 20.0, -100.0), Vec3::Z);
    assert!(s.bolts[0].gravity > 0.0, "a shell on its arc");
    let (mut at, mut hits) = (None, Vec::new());
    for _ in 0..90 {
        idle(&mut s, 1);
        at = at.or(struck_at(&s));
        hits.extend(dome_hits(&s));
    }
    let at = at.expect("it struck");
    assert!(on_dome(at, 0.01), "{at}");
    assert_eq!(hits.len(), 1);
    assert_eq!(health(&s, shield), 10_000.0);
}

#[test]
fn a_grenade_bounces_off_the_outside() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let sc = StickyClass {
        gravity: -12.25,
        stick_mask: 0x7fff_ff80,
        explosion: Some(blast()),
        ..StickyClass::new(false)
    };
    let wc = s.add_weapon_class(WeaponClass {
        ordnance: OrdnanceClass {
            velocity: 25.0,
            life_span: 3.0,
            kind: OrdKind::Lobbed,
            sticky: Some(sc.clone()),
            ..OrdnanceClass::default()
        },
        ..WeaponClass::default()
    });
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    // Thrown at the dome's side from 5 m off it.
    let g = Sticky::new(
        Vec3::new(0.0, 5.0, -64.8),
        Vec3::new(0.0, 0.0, 25.0),
        &sc,
        3.0,
        p,
        1,
        wc,
    );
    s.stickies.push(g);
    let dome = s.dome().unwrap();
    let mut bounced = false;
    for _ in 0..30 {
        idle(&mut s, 1);
        let Some(g) = s.stickies.first() else { break };
        assert!(!dome.contains(g.pos), "never inside: {}", g.pos);
        bounced |= g.vel.z < 0.0;
    }
    assert!(bounced, "it came back off the outside");
    assert!(dome_hits(&s).is_empty());
    assert_eq!(health(&s, shield), 10_000.0);
}

/// A slow grenade dropped on the crown never comes to rest on the dome: it
/// hops down the side and lands on the ground, and nothing is left in the
/// air when the dome then drops.
#[test]
fn a_grenade_on_the_crown_slides_off_to_the_ground() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let sc = StickyClass {
        gravity: -12.25,
        explosion: Some(blast()),
        ..StickyClass::new(false)
    };
    let wc = s.add_weapon_class(WeaponClass {
        ordnance: OrdnanceClass {
            velocity: 10.0,
            life_span: 20.0,
            kind: OrdKind::Lobbed,
            sticky: Some(sc.clone()),
            ..OrdnanceClass::default()
        },
        ..WeaponClass::default()
    });
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    // Dead on the crown, dropped from 1 m: the worst case for a rest.
    let g = Sticky::new(
        DOME_HALF * Vec3::Y + Vec3::Y,
        Vec3::ZERO,
        &sc,
        20.0,
        p,
        1,
        wc,
    );
    s.stickies.push(g);
    let dome = s.dome().unwrap();
    let mut grounded = false;
    for _ in 0..15 * crate::TICK_HZ {
        idle(&mut s, 1);
        let g = s.stickies.first().expect("the long fuse still burns");
        assert!(!dome.contains(g.pos), "never inside: {}", g.pos);
        if !g.moving {
            assert!(g.pos.y < 0.5, "it rests on the ground only: {}", g.pos);
            grounded = true;
            break;
        }
    }
    assert!(grounded, "it came off the dome and settled");
    s.destroy_vehicle(shield, None);
    idle(&mut s, 5);
    let g = s.stickies.first().expect("still lying there");
    assert!(g.pos.y < 0.5, "nothing in the air: {}", g.pos);
}

#[test]
fn splash_crosses_the_dome() {
    let (mut s, _, _) = world();
    idle(&mut s, 1);
    // A blast 2 m outside the surface hurts a soldier 2 m inside it.
    let inside = s
        .spawn(&UnitSpec::trooper(0, Vec3::new(0.0, 0.0, -58.0)))
        .unwrap();
    let hp = s.unit(inside).unwrap().health.cur;
    s.explode(&blast(), Vec3::new(0.0, 1.0, -62.0), None, Some(1));
    let after = s.unit(inside).map_or(0.0, |u| u.health.cur);
    assert!(after < hp, "{hp} -> {after}");
}

#[test]
fn soldiers_and_vehicles_pass_through() {
    let (mut s, _, _) = world();
    idle(&mut s, 1);
    assert!(s.dome().is_some());
    // A soldier walks in.
    let wc = s.add_weapon_class(rifle());
    let p = player(&mut s, Vec3::new(0.0, 0.0, -64.0), std::f32::consts::PI, wc);
    for _ in 0..90 {
        s.step(&[PadState {
            ly: PadState::quantize(1.0),
            ..Default::default()
        }]);
    }
    let z = s.unit(p).unwrap().soldier.pos.z;
    assert!(z > -56.0, "walked in past the surface: {z}");
    // A body inside raises no barrier: the collision world holds no dome.
    let r = s.collision.ray_with(
        Vec3::new(0.0, 1.0, -100.0),
        Vec3::Z,
        80.0,
        Layers::ALL,
        crate::collision::HullFilter::All,
    );
    assert!(r.is_none(), "{r:?}");
    // Aim, sight and the soldiers' push ignore it too.
    assert!(crate::perception::los(
        &s,
        Vec3::new(0.0, 1.5, -100.0),
        Vec3::new(0.0, 1.5, -40.0)
    ));
}

#[test]
fn a_piercing_beam_counts_dome_and_fambaa_once() {
    let (mut s, shield, _) = world();
    idle(&mut s, 1);
    let wc = s.add_weapon_class(WeaponClass {
        ordnance: OrdnanceClass {
            max_damage: 30.0,
            beam: Some(BeamClass {
                range: 500.0,
                life: 0.15,
                pierce: true,
                impact: None,
            }),
            ..OrdnanceClass::default()
        },
        ..WeaponClass::default()
    });
    let p = player(&mut s, Vec3::new(0.0, 0.0, -100.0), 0.0, wc);
    s.events.clear();
    let b = Bolt::fire(
        Vec3::new(0.0, 1.4, -100.0),
        Vec3::Z,
        150.0,
        0.15,
        who(&s, p, wc),
        None,
        None,
        &s.collision,
        crate::collision::HullFilter::All,
    );
    s.launch_round(b, false);
    s.fly_bolts(TICK);
    let hits = dome_hits(&s);
    assert_eq!(hits.len(), 1, "one entity, one share: {hits:?}");
    assert!((hits[0] - 30.0 * TICK / 0.15).abs() < 1e-2, "{hits:?}");
    assert_eq!(health(&s, shield), 10_000.0, "the beam stops at the dome");
    assert!(!s
        .events
        .iter()
        .any(|e| matches!(e, Event::VehicleHit { .. })));
    // The dome and its fambaa are one entity to a piercing beam's pass list.
    use crate::sim::combat::is_passed;
    assert!(is_passed(&[Target::Dome(shield)], Target::Vehicle(shield)));
    assert!(is_passed(&[Target::Vehicle(shield)], Target::Dome(shield)));
    assert!(!is_passed(&[Target::Dome(shield)], Target::Unit(p)));
}

#[test]
fn the_dome_goes_with_the_shield_fambaa() {
    let (mut s, shield, _) = world();
    idle(&mut s, 5);
    assert!(s.dome().is_some());
    s.destroy_vehicle(shield, None);
    assert_eq!(s.dome(), None, "at once");
    idle(&mut s, 1);
    assert!(!s.fambaa_shield.on);
    assert_eq!(s.fambaa_shield.points, 0.0);
    idle(&mut s, 60);
    assert_eq!(s.dome(), None);
}

/// A bot of team 1 at `bot` and an idle trooper of team 0 at `foe`, on the
/// dome world (`dome` false: the fambaas' list cleared, no dome). Runs 8 s
/// and returns the bot's shots and its positions each tick, with the
/// ticks a shot was held for the dome.
fn bot_scene(bot: Vec3, foe: Vec3, dome: bool) -> (u32, u32, Vec<Vec3>, u64, Sim) {
    bot_scene_with(bot, foe, dome, rifle(), |_, _| {})
}

/// [`bot_scene`] with the bot's weapon `w` and `hook(sim, bot)` run before
/// every tick.
fn bot_scene_with(
    bot: Vec3,
    foe: Vec3,
    dome: bool,
    w: WeaponClass,
    mut hook: impl FnMut(&mut Sim, UnitHandle),
) -> (u32, u32, Vec<Vec3>, u64, Sim) {
    let (mut s, _, _) = world();
    if !dome {
        s.fambaas.clear();
    }
    idle(&mut s, 1);
    let wc = s.add_weapon_class(w);
    s.spawn(&UnitSpec::trooper(0, foe)).unwrap();
    let me = s
        .spawn(&UnitSpec {
            controller: Controller::Ai,
            weapon_class: wc,
            yaw: if foe.z > bot.z {
                std::f32::consts::PI
            } else {
                0.0
            },
            ..UnitSpec::trooper(1, bot)
        })
        .unwrap();
    let (mut shots, mut outside) = (0, 0);
    let mut path = Vec::new();
    for _ in 0..8 * crate::TICK_HZ {
        hook(&mut s, me);
        s.step(&[]);
        let d = s.dome();
        for e in &s.events {
            if let Event::Shot { unit, origin, .. } = e {
                if *unit == me {
                    shots += 1;
                    outside += u32::from(d.is_some_and(|d| !d.contains(*origin)));
                }
            }
        }
        path.push(s.unit(me).map_or(Vec3::NAN, |u| u.soldier.pos));
    }
    let held = s.nav_stats.dome_held;
    (shots, outside, path, held, s)
}

#[test]
fn a_foot_bot_outside_does_not_fire_into_an_up_dome_and_does_not_camp() {
    let (bot, foe) = (Vec3::new(0.0, 0.0, -75.0), Vec3::new(0.0, 0.0, -45.0));
    // The control: no dome, and the bot fires on the trooper.
    let (shots, _, _, held, _) = bot_scene(bot, foe, false);
    assert!(shots > 0, "the control fires");
    assert_eq!(held, 0);
    let (shots, outside, path, held, s) = bot_scene(bot, foe, true);
    let dome = s.dome().unwrap();
    let eye = |p: Vec3| p + Vec3::Y * 1.6;
    assert_eq!(outside, 0, "no shot from outside ({shots} in all)");
    assert!(held > 0, "it was on target and held");
    // It walked on toward the target: no 5 s outside the dome within 1 m.
    let window = 5 * crate::TICK_HZ as usize;
    for k in window..path.len() {
        let (a, b) = (path[k - window], path[k]);
        if !dome.contains(eye(a)) && !dome.contains(eye(b)) {
            assert!(
                a.distance(b) >= 1.0,
                "held still outside at tick {k}: {a} -> {b}"
            );
        }
    }
    let first_in = path.iter().position(|&p| dome.contains(eye(p)));
    assert!(
        first_in.is_some(),
        "it walked in: last at {:?}",
        path.last()
    );
}

/// A charge already drawn when the dome comes into the line is held, not
/// released into it (as through a walled line, issue #189).
#[test]
fn a_foot_bot_outside_holds_a_drawn_charge_at_an_up_dome() {
    let (bot, foe) = (Vec3::new(0.0, 0.0, -75.0), Vec3::new(0.0, 0.0, -45.0));
    let charged = || WeaponClass {
        max_pressed_time: 1.0,
        ..rifle()
    };
    // Whenever the bot has a target and no charge, it is half a second into
    // a draw: the state a charge started on a clear line is in when the
    // target steps behind the dome.
    let drawn = |s: &mut Sim, me: UnitHandle| {
        let tick = s.tick;
        let u = &mut s.units[me.index as usize];
        if u.ai.target.is_some() && u.ai.charge_until == 0 {
            u.ai.charge_until = tick + u64::from(crate::TICK_HZ / 2);
        }
    };
    let (shots, _, _, _, _) = bot_scene_with(bot, foe, false, charged(), drawn);
    assert!(shots > 0, "the control releases its charges");
    let (shots, outside, _, held, _) = bot_scene_with(bot, foe, true, charged(), drawn);
    assert!(held > 0, "it was on target and held");
    assert_eq!(outside, 0, "no charged round from outside ({shots} in all)");
}

#[test]
fn a_bot_inside_fires_out() {
    let (shots, _, _, held, _) =
        bot_scene(Vec3::new(0.0, 0.0, -40.0), Vec3::new(0.0, 0.0, -75.0), true);
    assert!(shots > 0);
    assert_eq!(held, 0);
}
