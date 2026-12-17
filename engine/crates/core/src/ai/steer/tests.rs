use super::floor_ahead;
use super::*;
use crate::ai::tests::l_sim;
use crate::ai::{think, AiState, NavTick, SteerPick, STUCK_WINDOW};
use crate::sim::PadState;

/// One pick of the avoidance for a unit that is going round nothing yet
/// (`slide`, when not 0, is a side only asked for), at a point 30 m along
/// `want`.
fn steer_dir(
    sim: &Sim,
    u: &crate::unit::Unit,
    want: Vec3,
    low: f32,
    slide: &mut i8,
    side: i8,
    nt: &mut NavTick,
) -> (Vec3, SteerPick) {
    let mut rd = crate::ai::Round::default();
    let aim = u.soldier.pos + want * 30.0;
    crate::ai::avoid::pick(sim, u, want, low, aim, slide, side, &mut rd, nt)
}

/// Card MOUTH2's scene: a sliding door across `l_sim`'s first leg (the
/// origin to hub 1 at z -40), 7.5 m wide between two walls, its two
/// leaves sliding 3.75 m apart in 41 frames — BF2 Kamino's pod room door
/// — and its centre 2.4 m to the bot's left, so the bot comes at it on an
/// OUTER lane, where the leaf is still in the way when he gets there.
/// `trigger` is the radius of the door's trigger about its centre.
fn door_scene(trigger: f32) -> (Sim, crate::unit::UnitHandle) {
    door_scene_thick(trigger, 0.2)
}

/// [`door_scene`] with leaves `2 * half_z` thick (the walls beside them
/// too): Kamino's are 0.4 m, BF2 Death Star's blast doors over a metre —
/// thicker than the steering's probe is long (card DOORS).
fn door_scene_thick(trigger: f32, half_z: f32) -> (Sim, crate::unit::UnitHandle) {
    use crate::collision::{Aabb, Body, CollisionWorld, Shape};
    use crate::door::{Door, DoorBody, Trigger};
    use glam::{Mat4, Quat};
    const CX: f32 = -2.4;
    const Z: f32 = -12.0;
    let (mut sim, h) = l_sim();
    let slab = |x: f32, half_x: f32| {
        Body::new(
            Mat4::from_translation(Vec3::new(x, 1.5, Z)),
            Shape::Box {
                half: Vec3::new(half_x, 1.5, half_z),
            },
        )
    };
    let bodies = vec![
        slab(CX - 3.75 - 10.0, 10.0),
        slab(CX + 3.75 + 10.0, 10.0),
        slab(CX - 1.875, 1.875),
        slab(CX + 1.875, 1.875),
    ];
    let mut env = Aabb::empty();
    env.add(Vec3::new(CX - 7.5, 0.0, Z - half_z));
    env.add(Vec3::new(CX + 7.5, 3.0, Z + half_z));
    sim.collision = CollisionWorld::with_movers(bodies, Vec::new(), vec![(2, env), (3, env)]);
    let leaf = |body: usize, side: f32| DoorBody {
        body,
        frames: (0..41)
            .map(|f| {
                let slid = 3.75 * f as f32 / 40.0;
                (
                    Quat::IDENTITY,
                    Vec3::new(CX + side * (1.875 + slid), 1.5, Z),
                )
            })
            .collect(),
    };
    sim.doors = vec![Door {
        triggers: vec![Trigger {
            center: Vec3::new(CX, 0.0, Z),
            radius: trigger,
        }],
        frames: 41,
        bodies: vec![leaf(2, -1.0), leaf(3, 1.0)],
        ..Door::default()
    }];
    (sim, h)
}

/// Card MOUTH2's acceptance: a bot sent through a sliding door on an
/// outer lane is through on the first try. It meets the leaf before the
/// leaf has slid clear (the door takes 1.33 s, the bot is there 0.5 s
/// after it enters the trigger), walks on at its point — no pick of a
/// side, no slide, no step back — and has lost no more than the clip's
/// length against a walk with no door at all. The PS2's bots stand half
/// a second at that leaf and go through (re-bf2-doors.md 11); the port's
/// went round it: 121 stalls in 270 passes of BF2 Kamino's pod room door.
///
/// The control is the same scene with a trigger nobody ever stands in:
/// the leaf is then a wall like any other and the avoidance goes round
/// it, so it is the door's opening that the rule answers to.
#[test]
fn a_bot_walks_on_at_a_door_that_is_opening_and_is_through_first_try() {
    // (ticks to pass z -25, picks that were not straight on, the side
    // committed to at any tick, ticks stood at the leaf, the furthest
    // the door opened)
    let walk = |sim: &mut Sim, h| {
        let (mut past, mut blocked, mut side, mut held) = (None, 0u32, false, 0u32);
        let mut opened = 0.0f32;
        for t in 0..600u32 {
            sim.step(&[PadState::default()]);
            let u = sim.unit(h).expect("alive");
            blocked += u32::from(!matches!(
                u.ai.steer,
                SteerPick::Fwd | SteerPick::Round | SteerPick::Idle
            ));
            side |= u.ai.slide != 0;
            let v = u.soldier.vel;
            held += u32::from(u.soldier.pos.z > -12.0 && v.x.hypot(v.z) < 1.0 && t > 30);
            opened = opened.max(sim.doors.first().map_or(0.0, |d| d.open));
            if u.soldier.pos.z < -25.0 {
                past = Some(t);
                break;
            }
        }
        (past, blocked, side, held, opened)
    };
    let (mut open_field, h) = l_sim();
    let free = walk(&mut open_field, h).0.expect("an open leg is walked");

    let (mut sim, h) = door_scene(4.0);
    let (past, blocked, side, held, opened) = walk(&mut sim, h);
    let past = past.expect("the bot is through the door");
    assert!(held > 0, "the scene: the leaf was still in his lane");
    assert_eq!(blocked, 0, "no pick but straight on at his point");
    assert!(!side, "no side committed to");
    assert!(
        past <= free + 40,
        "through within the clip's length of a free walk: {past} against {free}"
    );
    assert!(opened > 0.9, "and it was his door that opened: {opened}");

    // The control: a door that does not open for him is a wall.
    let (mut shut, h) = door_scene(0.5);
    let (_, blocked, side, _, opened) = walk(&mut shut, h);
    assert!(
        blocked > 0 && side,
        "a leaf that is not opening is gone round: {blocked} picks"
    );
    assert_eq!(opened, 0.0, "it never opened");
}

/// Card MOUTH2: what the probes say of a leaf. While the door is opening
/// the sweep's answer is [`StopKind::Door`] with the leaf as its body, and
/// [`wall_ahead`] — what the avoidance asks of every other heading —
/// says the way is open; once the clip is at its end a leaf still in the
/// way is a wall again.
#[test]
fn an_opening_leaf_is_a_door_to_the_sweep_and_open_to_wall_ahead() {
    let (mut sim, h) = door_scene(4.0);
    let south = Vec3::new(0.0, 0.0, -1.0);
    let met = |sim: &Sim| {
        let u = sim.unit(h).expect("alive");
        let cap = u.capsule().stepped();
        (
            stop_ahead(sim, u, &cap, south).map(|s| (s.kind, s.body.is_some())),
            wall_ahead(sim, u, &cap, south).is_some(),
        )
    };
    let mut seen = false;
    for _ in 0..200 {
        sim.step(&[PadState::default()]);
        if let (Some((kind, body)), wall) = met(&sim) {
            assert_eq!(kind, StopKind::Door, "the leaf of a door that is opening");
            assert!(body, "with the leaf as its body");
            assert!(!wall, "and no wall to the other headings");
            seen = true;
            break;
        }
    }
    assert!(seen, "the bot's sweep met the leaf");
    // The same leaf, the clip at its end: a wall.
    sim.doors[0].open = 1.0;
    assert_eq!(met(&sim), (Some((StopKind::Wall, true)), true));
}

/// Card DOORS's scene: BF2 Death Star's blast door (`dea1_prop_door_blast`)
/// across `l_sim`'s first leg — its six boxes as the bake poses them (the
/// shut pose, relative to the door's origin on the floor; each slides
/// 5 m along x in 151 frames, a 16 m trigger a metre up). The two leaves
/// part on a DIAGONAL: the boxes of a leaf are rolled 43.9 degrees, so
/// the edge that leaves the doorway last is a face at n.y 0.69 rising
/// from the sill. The door's centre is 0.84 m to the bot's left: the
/// lane unit 31 of seed 62 came down at the Empire's spawn (main 4dbb460).
fn blast_door_scene() -> (Sim, crate::unit::UnitHandle) {
    use crate::collision::{Aabb, Body, CollisionWorld, Shape};
    use crate::door::{Door, DoorBody, Trigger};
    use glam::{Mat4, Quat};
    const CX: f32 = -0.84;
    const Z: f32 = -14.0;
    // (roll's quaternion x, x and y of the shut pose, the slide's sign,
    // the box's half extents)
    const LEAVES: [(f32, f32, f32, f32, [f32; 3]); 6] = [
        (0.37345, 0.871, 1.712, 1.0, [1.26, 3.50, 0.74]),
        (-0.37345, 0.945, 3.362, 1.0, [1.32, 3.60, 0.20]),
        (0.0, 2.626, 2.499, 1.0, [1.71, 2.57, 0.74]),
        (0.0, -2.626, 2.499, -1.0, [1.71, 2.57, 0.74]),
        (0.37345, -0.790, 3.410, -1.0, [1.26, 3.50, 0.74]),
        (-0.37345, -0.995, 1.712, -1.0, [1.32, 3.60, 0.20]),
    ];
    let (mut sim, h) = l_sim();
    let quat = |qx: f32| Quat::from_xyzw(qx, (1.0 - qx * qx).sqrt(), 0.0, 0.0);
    let wall = |x: f32| {
        Body::new(
            Mat4::from_translation(Vec3::new(x, 3.0, Z)),
            Shape::Box {
                half: Vec3::new(10.0, 3.0, 0.74),
            },
        )
    };
    let mut bodies = vec![wall(CX - 15.0), wall(CX + 15.0)];
    let mut env = Aabb::empty();
    env.add(Vec3::new(CX - 12.0, -2.0, Z - 0.8));
    env.add(Vec3::new(CX + 12.0, 8.0, Z + 0.8));
    let mut movers = Vec::new();
    let mut leaves = Vec::new();
    for (qx, x, y, side, half) in LEAVES {
        let body = bodies.len();
        bodies.push(Body::new(
            Mat4::from_rotation_translation(quat(qx), Vec3::new(CX + x, y, Z)),
            Shape::Box {
                half: Vec3::from(half),
            },
        ));
        movers.push((body, env));
        leaves.push(DoorBody {
            body,
            frames: (0..151)
                .map(|f| {
                    let slid = 5.0 * f as f32 / 150.0;
                    (quat(qx), Vec3::new(CX + x + side * slid, y, Z))
                })
                .collect(),
        });
    }
    sim.collision = CollisionWorld::with_movers(bodies, Vec::new(), movers);
    sim.doors = vec![Door {
        triggers: vec![Trigger {
            center: Vec3::new(CX, 1.0, Z),
            radius: 16.0,
        }],
        frames: 151,
        bodies: leaves,
        ..Door::default()
    }];
    (sim, h)
}

/// Card DOORS's acceptance: a bot that comes to the Death Star's blast
/// door while it opens (5 s; he is there after 1.5) waits at the leaf and
/// is through on the first try — no side committed, no pick but straight
/// on. Before, the steep-floor probe turned him away: its ray comes down
/// a metre ahead onto the leaf's diagonal edge, a face over his feet
/// that no soldier climbs, and that answer outranked the door's (seed 62
/// unit 31: a side at the third pick, 22 m along the hangar wall).
///
/// The probes are asked along the way to his leg's own point, as the
/// avoidance asks them: the diagonal's level normal is square to the
/// doorway, so it is the crumb of a walk that is not dead square that
/// makes the face "rise along the way" (in the round as here).
#[test]
fn a_bot_waits_at_a_blast_door_whose_diagonal_leaf_reads_as_a_steep_floor() {
    let (mut sim, h) = blast_door_scene();
    let (mut past, mut blocked, mut side, mut held) = (None, 0u32, false, 0u32);
    // (ticks the leaf was the sweep's answer; ticks the probe's own ray
    // called the floor ahead steep, and of them with the sweep clear)
    let (mut met, mut steep, mut toe) = (0u32, 0u32, 0u32);
    for t in 0..600u32 {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).expect("alive");
        blocked += u32::from(!matches!(
            u.ai.steer,
            SteerPick::Fwd | SteerPick::Round | SteerPick::Idle
        ));
        side |= u.ai.slide != 0;
        let v = u.soldier.vel;
        held += u32::from(u.soldier.pos.z > -14.0 && v.x.hypot(v.z) < 1.0 && t > 30);
        let wp = u.ai.route().as_ref().expect("on its leg").waypoint;
        let want = Vec3::new(wp.x - u.soldier.pos.x, 0.0, wp.z - u.soldier.pos.z).normalize();
        let cap = u.capsule().stepped();
        let stop = stop_ahead(&sim, u, &cap, want);
        if let Some(s) = stop {
            assert_eq!(s.kind, StopKind::Door, "tick {t}: a leaf of his own door");
            assert!(wall_ahead(&sim, u, &cap, want).is_none());
            met += 1;
        }
        if steep_ahead(&sim, u, want).is_some() {
            steep += 1;
            toe += u32::from(stop.is_none());
        }
        if u.soldier.pos.z < -25.0 {
            past = Some(t);
            break;
        }
    }
    let past = past.expect("the bot is through the blast door");
    assert!(held > 0 && met > 0, "the scene: the leaf was in his lane");
    assert!(
        steep > 30 && toe > 0,
        "the scene: the probe's ray did call the leaf's edge steep ({steep} ticks), \
         and its toe after the sweep was clear ({toe})"
    );
    assert_eq!(blocked, 0, "no pick but straight on at his point");
    assert!(!side, "no side committed to");
    assert!(past <= 150, "through before the clip is over: tick {past}");

    // The control: the same face is a steep floor when the door is not
    // opening (the clip stopped where he stood at it, nobody's door).
    let (mut sim, h) = blast_door_scene();
    let mut seen = false;
    for _ in 0..200 {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).expect("alive");
        let wp = u.ai.route().as_ref().expect("on its leg").waypoint;
        let want = Vec3::new(wp.x - u.soldier.pos.x, 0.0, wp.z - u.soldier.pos.z).normalize();
        if steep_ahead(&sim, u, want).is_some() {
            let cap = u.capsule().stepped();
            sim.doors[0].triggers.clear();
            let u = sim.unit(h).expect("alive");
            let kind = stop_ahead(&sim, u, &cap, want).map(|s| s.kind);
            assert!(
                matches!(kind, Some(StopKind::Wall | StopKind::Steep)),
                "a leaf nobody opens shuts the way: {kind:?}"
            );
            seen = true;
            break;
        }
    }
    assert!(seen, "the control reached the leaf");
}

/// The fixtures stand on flat ground at y 0: any floor at or above this
/// is one to walk on.
const FLAT_LOW: f32 = -1.0;

/// Card OBST2: the steep-floor probe asks ONE ray, and the foot's ring
/// only of a face that ray calls steep. A kerb — a 53 deg bevel half a
/// metre up to a flat top, BF2 Kamino's rim rail (card RAIL) — is under
/// the point as its bevel and under the foot as its top: no wall. The
/// same bevel going on up with no top is one.
#[test]
fn a_kerbs_bevel_under_the_probe_is_no_wall_when_the_foot_finds_its_top() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let a = (0.5f32 / 0.375).atan();
    // The face rises toward -Z from the floor at z -0.6625: under the
    // probe's point (z -1) it is 0.45 m up.
    let face = |len: f32| {
        Body::new(
            glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -0.6625))
                * glam::Mat4::from_rotation_x(a)
                * glam::Mat4::from_translation(Vec3::new(0.0, -0.5, -0.5 * len)),
            Shape::Box {
                half: Vec3::new(5.0, 0.5, 0.5 * len),
            },
        )
    };
    let top = Body::new(
        glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -3.5188)),
        Shape::Box {
            half: Vec3::new(5.0, 0.5, 2.4812),
        },
    );
    let scene = |bodies: Vec<Body>| {
        let (mut sim, _) = l_sim();
        sim.collision = CollisionWorld::new(bodies, Vec::new());
        sim.ground_rules = crate::soldier::GroundRules::Bf2;
        let u = sim.units.iter_mut().find(|u| u.alive).expect("a unit");
        u.soldier.pos = Vec3::ZERO;
        sim
    };
    let at = Vec3::new(0.0, 1.0, -1.0);
    for (name, bodies, wall) in [
        ("a kerb", vec![face(0.625), top], false),
        ("a steep face", vec![face(10.0)], true),
    ] {
        let sim = scene(bodies);
        let u = sim.units.iter().find(|u| u.alive).expect("a unit");
        // The one ray stands on the bevel either way.
        let (y, n) = sim.ground_point_under_n(at, at.y);
        assert!(
            (y - 0.45).abs() < 0.01 && (n.y - 0.6).abs() < 0.01,
            "{name}: {y} {n}"
        );
        let got = steep_ahead(&sim, u, Vec3::NEG_Z);
        assert_eq!(got.is_some(), wall, "{name}: {got:?}");
        if wall {
            assert!(got.is_some_and(|n| n.z > 0.99), "{name}: it faces back");
        }
    }
}

/// Card STHOP: a 55 deg face (n.y 0.57) is a floor to the ground ray and
/// no wall to the sweep (`WALKABLE_MIN_NY` 0.5), and the soldier's ground
/// rules will not climb it — so the steering has to call it a wall. A
/// 30 deg ramp is not one, nor is the same steep face going DOWN.
#[test]
fn a_floor_too_steep_to_climb_is_a_wall_for_the_steering() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let ramp = |deg: f32| {
        let (mut sim, h) = l_sim();
        // A slab tilted about X whose top face rises toward -Z, its low
        // edge about half a metre ahead of a unit at the origin.
        let a = deg.to_radians();
        let m = glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5))
            * glam::Mat4::from_rotation_x(a)
            * glam::Mat4::from_translation(Vec3::new(0.0, -0.5, -5.0));
        sim.collision = CollisionWorld::new(
            vec![Body::new(
                m,
                Shape::Box {
                    half: Vec3::new(5.0, 0.5, 5.0),
                },
            )],
            Vec::new(),
        );
        let u = sim.units.iter_mut().find(|u| u.alive).expect("a unit");
        u.soldier.pos = Vec3::ZERO;
        let _ = h;
        sim
    };
    for (deg, rules, blocked) in [
        (55.0, crate::soldier::GroundRules::Bf2, true),
        (55.0, crate::soldier::GroundRules::Bf1, true),
        (43.0, crate::soldier::GroundRules::Bf2, false), // n.y 0.731
        (43.0, crate::soldier::GroundRules::Bf1, true),  // BF1's limit is 0.75
        (30.0, crate::soldier::GroundRules::Bf1, false),
    ] {
        let mut sim = ramp(deg);
        sim.ground_rules = rules;
        let u = sim.units.iter().find(|u| u.alive).expect("a unit");
        let (y, n) = sim.ground_under_n(Vec3::new(0.0, 1.0, -1.0), false, 1.0);
        assert!(
            y > 0.0 && (n.y - deg.to_radians().cos()).abs() < 1e-3,
            "{deg}: {y} {n}"
        );
        let up = steep_ahead(&sim, u, Vec3::NEG_Z);
        assert_eq!(up.is_some(), blocked, "{deg} deg, {rules:?}");
        if let Some(w) = up {
            assert!(w.z > 0.99 && w.y == 0.0, "the wall faces back at him: {w}");
        }
        // Away from the face there is nothing to climb.
        assert_eq!(steep_ahead(&sim, u, Vec3::Z), None);
    }
}

/// Card SKIRT: BF2 Kamino's pod skirt - a band of 48 degrees (n.y 0.669,
/// under both games' climb limits, over the 0.6 a soldier stands on) 1.2
/// m high with a floor on top - is no wall: the soldier's run carries him
/// over it (re-soldier-ground.md §7). Head on, and at a slant (a bot
/// walking at a point on the skirt meets it 70 degrees off its slope;
/// along its own way the band never ends). A band 2 m high and one of 55
/// degrees (n.y 0.57: TAT1's ramp) stay walls.
#[test]
fn a_short_band_with_a_floor_on_top_is_no_wall_for_the_steering() {
    use crate::collision::{Body, CollisionWorld, Shape};
    use crate::soldier::GroundRules;
    let band = |deg: f32, rise: f32, rules: GroundRules, from_z: f32| {
        let (mut sim, h) = l_sim();
        sim.ground_rules = rules;
        // A slab tilted about X whose top face rises toward -Z from a low
        // edge half a metre ahead of a unit at the origin, `rise` high.
        let a = deg.to_radians();
        let len = rise / a.sin();
        let edge = -0.5 - len * a.cos();
        let mut bodies = vec![Body::new(
            glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5))
                * glam::Mat4::from_rotation_x(a)
                * glam::Mat4::from_translation(Vec3::new(0.0, -0.5, -len * 0.5)),
            Shape::Box {
                half: Vec3::new(5.0, 0.5, len * 0.5),
            },
        )];
        // The floor on top: level, from the band's top edge on.
        bodies.push(Body::new(
            glam::Mat4::from_translation(Vec3::new(0.0, rise * 0.5, edge - 2.5)),
            Shape::Box {
                half: Vec3::new(5.0, rise * 0.5, 2.5),
            },
        ));
        sim.collision = CollisionWorld::new(bodies, Vec::new());
        sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(0.0, 0.0, from_z);
        (sim, h)
    };
    let slant = Vec3::new(70f32.to_radians().sin(), 0.0, -70f32.to_radians().cos());
    // At the slant the unit stands 0.2 m off the band's foot, so the probe
    // comes down on the band; along its way the band rises 0.38 m a metre.
    for (deg, rise, rules, dir, open) in [
        (48.0, 1.2, GroundRules::Bf2, Vec3::NEG_Z, true),
        (48.0, 1.2, GroundRules::Bf2, slant, true),
        (48.0, 1.2, GroundRules::Bf1, slant, true),
        (48.0, 1.45, GroundRules::Bf2, Vec3::NEG_Z, true),
        (48.0, 1.2, GroundRules::Bf1, Vec3::NEG_Z, true),
        (48.0, 2.0, GroundRules::Bf2, Vec3::NEG_Z, false),
        (55.0, 1.2, GroundRules::Bf2, Vec3::NEG_Z, false),
    ] {
        let from_z = if dir == slant { -0.3 } else { 0.0 };
        let (sim, h) = band(deg, rise, rules, from_z);
        let u = sim.unit(h).expect("alive");
        let (y, n) = sim.ground_point_under_n(Vec3::new(0.0, 3.0, -1.0), 3.0);
        assert!(
            y > 0.3 && (n.y - deg.to_radians().cos()).abs() < 1e-3,
            "the probe's band: {y} {n}"
        );
        let what = format!("{deg} deg {rise} m {rules:?} {dir}");
        assert_eq!(steep_ahead(&sim, u, dir).is_none(), open, "{what}");
    }
}

/// Card OFFG: the level sweep meets a 32 degree ramp (BF2 Kamino's
/// bridge ends) 0.6 m over the feet and called it a wall; the ramp test
/// asks again from where the floor carries the capsule. A crate over the
/// step is still a wall, and so is a wall standing on the ramp.
#[test]
fn a_ramp_is_no_wall_for_the_steering_and_a_crate_or_a_wall_on_it_still_is() {
    use crate::collision::{Body, CollisionWorld, Shape};
    // A slab whose top face rises toward -Z from a low edge at the feet
    // of a unit at the origin: the foot of the ramp, where the level
    // sweep's capsule ends its metre inside the slope.
    let ramp = |deg: f32| {
        Body::new(
            glam::Mat4::from_rotation_x(deg.to_radians())
                * glam::Mat4::from_translation(Vec3::new(0.0, -0.5, -5.0)),
            Shape::Box {
                half: Vec3::new(5.0, 0.5, 5.0),
            },
        )
    };
    let block = |centre: Vec3, half: Vec3| {
        Body::new(glam::Mat4::from_translation(centre), Shape::Box { half })
    };
    let pick = |bodies: Vec<Body>| {
        let (mut sim, h) = l_sim();
        sim.collision = CollisionWorld::new(bodies, Vec::new());
        sim.unit_mut(h).expect("alive").soldier.pos = Vec3::ZERO;
        let u = sim.unit(h).expect("alive");
        let (mut slide, mut nt) = (0, NavTick::default());
        steer_dir(&sim, u, Vec3::NEG_Z, FLAT_LOW, &mut slide, 1, &mut nt).1
    };
    assert_eq!(pick(vec![ramp(32.0)]), SteerPick::Fwd, "up the ramp");
    assert_eq!(pick(vec![ramp(20.0)]), SteerPick::Fwd, "a shallow one");
    // A 0.75 m crate, its face 0.9 m ahead: a step, not a ramp.
    let crate_ = block(Vec3::new(0.0, 0.375, -1.9), Vec3::new(1.0, 0.375, 1.0));
    assert_ne!(pick(vec![crate_]), SteerPick::Fwd, "a crate over the step");
    // A wall on the ramp, its face 1.2 m ahead.
    let wall = block(Vec3::new(0.0, 2.0, -1.45), Vec3::new(5.0, 2.0, 0.25));
    assert_ne!(
        pick(vec![ramp(32.0), wall]),
        SteerPick::Fwd,
        "a wall on the ramp"
    );
    // A 0.9 m rail 0.2 m thick on the ramp, 0.55 m ahead: thinner than
    // the floor samples are apart.
    let rail = block(Vec3::new(0.0, 0.5, -1.15), Vec3::new(5.0, 0.85, 0.1));
    assert_ne!(
        pick(vec![ramp(27.0), rail]),
        SteerPick::Fwd,
        "a rail on the ramp"
    );
    // A face too steep to climb stays one (card STHOP).
    assert_ne!(pick(vec![ramp(55.0)]), SteerPick::Fwd, "55 degrees");
}

/// Card BNDS: a barrier with a hull falling away behind it is a wall for
/// the steering — the unit does not walk out over the rim, it goes along
/// it — and the same rim without the barrier is walked over. From the
/// hull, the way back in is open either way.
#[test]
fn a_rim_barrier_is_a_wall_and_the_way_back_is_open() {
    use crate::ai::tests::rim_sim;
    let west = Vec3::NEG_X;
    for (barrier, blocked) in [(true, true), (false, false)] {
        let (mut sim, h) = rim_sim(barrier);
        sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(-8.6, 10.0, 0.0);
        let u = sim.unit(h).expect("alive");
        let mut slide = 0;
        let mut nt = NavTick::default();
        // Any floor down to the hull's foot is one to walk on here.
        let (m, pick) = steer_dir(&sim, u, west, 0.0, &mut slide, 1, &mut nt);
        assert_eq!(
            pick != SteerPick::Fwd,
            blocked,
            "barrier {barrier}: {pick:?}"
        );
        if blocked {
            assert!(m.x > -0.1, "it does not go on out: {m}");
        }
    }
    // On the hull, 6 m past the rim and 3 m under the deck: back east.
    let (mut sim, h) = rim_sim(true);
    let y = sim.ground_under(Vec3::new(-16.0, 12.0, 0.0), false);
    sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(-16.0, y, 0.0);
    let u = sim.unit(h).expect("alive");
    let (mut slide, mut nt) = (0, NavTick::default());
    let (_, pick) = steer_dir(&sim, u, Vec3::X, y - 0.4, &mut slide, 1, &mut nt);
    assert_eq!(pick, SteerPick::Fwd, "the barrier does not hold it out");
}

/// Card BOWL: the rail is a wall for a walk that meets it obliquely, and
/// the slide along it stays on the deck. At 45 degrees the edge look
/// lands 3 m out on the hull, 1.5 m under the deck — ON the level before
/// the card, so the rail was no wall and the slide went over it.
///
/// NOT covered (measured, `artifacts/lead_tmp/bowl/README.md`): a walk
/// shallower than about 30 degrees looks at the hull's first metre, which
/// is a kerb's drop, and steps over; the level test then calls the bot
/// lost and it walks back (the recovery test). Looking across the barrier as
/// well closed that and cost BF2 GEO1, MUS1 and DEA1 rounds and kills.
#[test]
fn a_rim_rail_holds_an_oblique_walk_and_the_slide_along_it() {
    use crate::ai::tests::rim_sim;
    let (mut sim, h) = rim_sim(true);
    // 45 degrees off the rail's own line, heading out over it.
    let (sin, cos) = 45f32.to_radians().sin_cos();
    let want = Vec3::new(-sin, 0.0, cos);
    sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(-8.0, 10.0, -8.0);
    let (mut slide, mut nt, mut held) = (0, NavTick::default(), false);
    // 10 m of walking where the steering says, at 6 m/s.
    for _ in 0..50 {
        let u = sim.unit(h).expect("alive");
        let (m, pick) = steer_dir(&sim, u, want, 0.0, &mut slide, 1, &mut nt);
        held |= pick != SteerPick::Fwd;
        let p = &mut sim.unit_mut(h).expect("alive").soldier.pos;
        *p += m * (6.0 / 30.0);
        let p = *p;
        assert!(p.x > -9.5, "over the rail at {p}");
        assert_eq!(sim.rim_drop(p), None, "beyond the rim at {p}");
    }
    assert!(held, "the rail turned it");
    let p = sim.unit(h).expect("alive").soldier.pos;
    assert!(p.z > 0.0, "and it went on along the rail: {p}");
}

/// A jammed unit re-routes and side-steps after its progress window.
/// Phase A.4: the stuck window hands its side-step side to the
/// WALL-FOLLOW too. `steer_dir` reads the side-step's `side` only to break
/// a tie on a unit with no remembered slide, so before this the PS2's
/// "side-step to the side we did not use last time" could never change
/// the side of a unit that had been sliding for a whole window.
#[test]
fn no_progress_arms_the_sidestep_and_resets_the_slide_side() {
    let (mut sim, h) = l_sim();
    // A jam: four walls round the unit, the way round them a circle.
    sim.collision = closed_room();
    // (Card OBST: a bot going along the slab is not stuck while it moves
    // on, for `avoid::ROUND_MAX` ticks; then the window fires.)
    let mut armed = false;
    for _ in 0..700 {
        sim.step(&[PadState::default()]);
        if sim
            .unit(h)
            .and_then(|u| u.ai.route())
            .is_some_and(|r| r.sidestep != 0)
        {
            armed = true;
            break;
        }
    }
    assert!(armed, "the stuck window never fired");
    let u = sim.unit(h).expect("alive");
    let r = u.ai.route().expect("route");
    assert_ne!(u.ai.slide, 0, "a side is set for the next pick");
    assert_eq!(
        u.ai.slide,
        r.sidestep.signum(),
        "the side-step's side won outright ({:?})",
        u.ai.steer
    );
    assert!(r.stuck_run >= STUCK_WINDOW, "stuck run {}", r.stuck_run);
    assert!(sim.nav_stats.stuck_max >= STUCK_WINDOW);
}

/// Four 12 m walls round the origin, 5 m out: no way out.
fn closed_room() -> crate::collision::CollisionWorld {
    use crate::collision::{Body, CollisionWorld, Shape};
    let slab =
        |c: Vec3, half: Vec3| Body::new(glam::Mat4::from_translation(c), Shape::Box { half });
    CollisionWorld::new(
        vec![
            slab(Vec3::new(0.0, 0.0, -5.5), Vec3::new(6.0, 6.0, 0.5)),
            slab(Vec3::new(0.0, 0.0, 5.5), Vec3::new(6.0, 6.0, 0.5)),
            slab(Vec3::new(-5.5, 0.0, 0.0), Vec3::new(0.5, 6.0, 6.0)),
            slab(Vec3::new(5.5, 0.0, 0.0), Vec3::new(0.5, 6.0, 6.0)),
        ],
        Vec::new(),
    )
}

/// The soldier frame the pad is built in, spelled out — the AI now turns a
/// WORLD direction into `(ly, lx)` and getting the sign wrong would send
/// every unit the wrong way round every wall. `Soldier::step` is the
/// authority: `fwd_axis = (-sin yaw, -cos yaw)`, `right_axis = (cos yaw,
/// -sin yaw)`, so facing -Z (yaw 0) `ly = +1` walks -Z and `lx = +1`
/// walks +X.
#[test]
fn the_strafe_axis_is_plus_x_for_a_unit_facing_minus_z() {
    use crate::soldier::{Soldier, SoldierConstants};
    let c = SoldierConstants::default();
    let run = |lx: i16, ly: i16| {
        let mut s = Soldier::new(Vec3::ZERO);
        assert_eq!(s.yaw, 0.0, "Soldier::new faces -Z");
        let pad = PadState {
            lx,
            ly,
            ..PadState::default()
        };
        for _ in 0..60 {
            let rules = crate::soldier::GroundRules::Bf2;
            s.step(crate::TICK_DT, &pad, &c, rules);
            s.resolve_ground(crate::TICK_DT, 0.0, Vec3::Y, 0.0, rules);
        }
        s.pos
    };
    let right = run(32767, 0);
    assert!(
        right.x > 1.0 && right.z.abs() < 1e-3,
        "lx +1 is +X: {right}"
    );
    let fwd = run(0, 32767);
    assert!(fwd.z < -1.0 && fwd.x.abs() < 1e-3, "ly +1 is -Z: {fwd}");

    // ... and that is exactly the frame `think` builds its pad in.
    let (sy, cy) = fmath::sin_cos(0.0f32);
    let fwd_axis = Vec3::new(-sy, 0.0, -cy);
    let right_axis = Vec3::new(cy, 0.0, -sy);
    assert_eq!(fwd_axis, Vec3::NEG_Z);
    assert_eq!(right_axis, Vec3::X);
}

/// A unit whose waypoint is 90 degrees off its facing WALKS AT IT on the
/// first tick instead of turning in place: the pad is the world direction
/// resolved in the soldier frame, so it strafes while the yaw catches up.
/// Before Phase A.1 the `ADVANCE_CONE` gate held `ly` at 0 until the turn
/// finished.
#[test]
fn a_unit_walks_sideways_while_its_yaw_catches_up() {
    let (mut sim, h) = l_sim();
    // Face +X (yaw -90 deg): the route's first waypoint is at -Z.
    sim.unit_mut(h).unwrap().soldier.yaw = -std::f32::consts::FRAC_PI_2;
    let mut st = AiState::default();
    let (pad, _) = think(&sim, h, &mut st);
    assert_eq!(st.steer, SteerPick::Fwd, "nothing in the way");
    // Facing +X, walking -Z is a LEFT strafe: lx = -1, ly = 0.
    assert!(pad.lx < -30000, "strafes left: {pad:?}");
    assert!(pad.ly.abs() < 2000, "and barely forward: {pad:?}");
    // It also actually moves that way.
    let before = sim.unit(h).unwrap().soldier.pos;
    for _ in 0..10 {
        sim.step(&[PadState::default()]);
    }
    let after = sim.unit(h).unwrap().soldier.pos;
    assert!(after.z < before.z - 0.5, "moved -Z: {before} -> {after}");
}

/// The wall in front picks the slide, and the slide side is REMEMBERED
/// while the way ahead stays blocked — recomputing it every tick flips it
/// near head-on and the unit runs on the spot.
#[test]
fn a_blocked_probe_slides_and_keeps_its_side() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let (mut sim, h) = l_sim();
    // (Head-on: the leg's point is the next hub's centre, dead ahead —
    // a hub of radius 0 has no other, card HUBP.)
    if let Some(g) = sim.nav.as_mut() {
        g.hubs[1].radius = 0.0;
    }
    // A slab across the first corridor, 3 m ahead of the unit.
    sim.collision = CollisionWorld::new(
        vec![Body::new(
            glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)),
            Shape::Box {
                half: Vec3::new(30.0, 6.0, 0.5),
            },
        )],
        Vec::new(),
    );
    let mut st = AiState::default();
    // 3 m out the probe is still clear.
    let (_, _) = think(&sim, h, &mut st);
    assert_eq!(st.steer, SteerPick::Fwd);
    assert_eq!(st.slide, 0, "nothing to go round yet");
    // Walk up to it; once inside PROBE_DIST the pick is the slide.
    // Count every change of the remembered side along the way (a first
    // pick out of 0 is not a change, and a CLEAR probe's reset to 0 is
    // not either — see the bound below).
    let mut picks = Vec::new();
    let mut flips = 0;
    let mut prev = 0i8;
    let count_flip = |s: i8, flips: &mut i32, prev: &mut i8| {
        if s != 0 && s != *prev {
            if *prev != 0 {
                *flips += 1;
            }
            *prev = s;
        }
    };
    for _ in 0..120 {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).unwrap();
        picks.push(u.ai.steer);
        count_flip(u.ai.slide, &mut flips, &mut prev);
    }
    assert!(picks.contains(&SteerPick::Fwd), "walked in: {picks:?}");
    let u = sim.unit(h).unwrap();
    assert_ne!(u.ai.steer, SteerPick::Fwd, "the slab is in the way");
    let side = u.ai.slide;
    assert_ne!(side, 0, "a side was chosen");
    // Card OBST: the side is a commitment. Sliding along a 60 m slab
    // never closes on the waypoint, and the progress window does not
    // hand over the other side while the bot moves on.
    assert!(
        u.soldier.pos.x.abs() > 2.0,
        "slid along the wall: {}",
        u.soldier.pos.x
    );
    for _ in 0..60 {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).unwrap();
        count_flip(u.ai.slide, &mut flips, &mut prev);
    }
    assert_eq!(flips, 0, "the side changed: alternating, not going round");
}

/// A pocket for the tangent tests: a wall across the front 1.0 m from the
/// unit's capsule, and optionally one closing each side at the same
/// distance. Everything is 12 m tall, so the probe capsule (which skips
/// the bottom `STEP_HEIGHT`) sees a wall and not a kerb.
fn pocket(minus_x: bool, plus_x: bool) -> crate::collision::CollisionWorld {
    use crate::collision::{Body, CollisionWorld, Shape};
    let slab =
        |c: Vec3, half: Vec3| Body::new(glam::Mat4::from_translation(c), Shape::Box { half });
    let mut bodies = vec![slab(Vec3::new(0.0, 0.0, -1.5), Vec3::new(30.0, 6.0, 0.5))];
    if minus_x {
        bodies.push(slab(Vec3::new(-1.5, 0.0, 0.0), Vec3::new(0.5, 6.0, 1.0)));
    }
    if plus_x {
        bodies.push(slab(Vec3::new(1.5, 0.0, 0.0), Vec3::new(0.5, 6.0, 1.0)));
    }
    CollisionWorld::new(bodies, Vec::new())
}

/// Card OBST (rule 2; Phase A.4 flipped here): when the way along the
/// wall is shut by ANOTHER wall, the steering turns along that one on
/// the same hand — the side is kept, with no memory yet and from a
/// remembered side. (A side whose way is a drop IS a dead end and flips:
/// `a_step_off_a_platform_is_refused`.) Before A.4 a closed side fell
/// straight through to the fan and the next tick re-picked the same dead
/// end, the 0.8 m oscillation TAT2 unit 18 and BF2 MUS1 unit 1 were in
/// for 50,000+ ticks.
#[test]
fn a_shut_slide_turns_along_the_wall_that_shuts_it() {
    let (mut sim, h) = l_sim();
    let mut nt = NavTick::default();

    // 1. The front wall alone: which side does the steering choose?
    sim.collision = pocket(false, false);
    let mut st = AiState::default();
    let (m0, pick0) = {
        let u = sim.unit(h).expect("alive");
        steer_dir(&sim, u, Vec3::NEG_Z, FLAT_LOW, &mut st.slide, 1, &mut nt)
    };
    assert_eq!(pick0, SteerPick::Slide, "blocked ahead, open along");
    let s0 = st.slide;
    assert_ne!(s0, 0, "a side was chosen");
    assert!(
        m0.x.abs() > 0.9 && m0.z.abs() < 0.1,
        "the tangent is along the wall: {m0}"
    );

    // 2. Close THAT side at 1 m: along the wall that closes it, away
    //    from the front wall, on the same side.
    sim.collision = pocket(m0.x < 0.0, m0.x > 0.0);
    for slide in [0, s0] {
        let mut st = AiState {
            slide,
            ..AiState::default()
        };
        let (m1, pick1) = {
            let u = sim.unit(h).expect("alive");
            steer_dir(&sim, u, Vec3::NEG_Z, FLAT_LOW, &mut st.slide, s0, &mut nt)
        };
        assert_eq!(pick1, SteerPick::Slide);
        assert_eq!(st.slide, s0, "the side is kept");
        assert!(m1.z > 0.9, "along the side wall: {m0} -> {m1}");
    }
}

/// Card STFAL: a unit on a 5 m platform does not step off it. The floor
/// probe refuses the step over the edge, the slide that would carry it
/// along the wall and over the edge takes the other side, and with every
/// way off the platform shut but the drop it stands.
#[test]
fn a_step_off_a_platform_is_refused() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let (mut sim, h) = l_sim();
    // A platform, top at y 5, x in (-10, 0.8), z in (-10, 10); the
    // ground is the fixture's flat terrain at y 0.
    let platform = Body::new(
        glam::Mat4::from_translation(Vec3::new(-4.6, 2.5, 0.0)),
        Shape::Box {
            half: Vec3::new(5.4, 2.5, 10.0),
        },
    );
    sim.collision = CollisionWorld::new(vec![platform], Vec::new());
    sim.unit_mut(h).unwrap().soldier.pos = Vec3::new(0.0, 5.0, 0.0);
    let low = 5.0 - super::super::LEDGE_DROP;
    let u = sim.unit(h).expect("alive");
    assert!(!floor_ahead(&sim, u, Vec3::X, low), "+X is over the edge");
    assert!(floor_ahead(&sim, u, Vec3::NEG_X, low), "-X is the platform");
    assert!(floor_ahead(&sim, u, Vec3::NEG_Z, low), "-Z runs along it");

    // Straight at the edge: the steering goes round it along the edge.
    let mut nt = NavTick::default();
    let mut slide = 0;
    let (m, pick) = steer_dir(&sim, u, Vec3::X, low, &mut slide, 1, &mut nt);
    assert_ne!(pick, SteerPick::Fwd, "the drop is refused");
    assert!(m.x <= 1e-3, "and nothing it picks leaves the platform: {m}");

    // A wall across -Z whose remembered tangent (+X) runs off the edge:
    // the slide flips to -X.
    let wall = Body::new(
        glam::Mat4::from_translation(Vec3::new(0.0, 6.0, -1.5)),
        Shape::Box {
            half: Vec3::new(30.0, 6.0, 0.5),
        },
    );
    sim.collision.push_body(wall);
    let u = sim.unit(h).expect("alive");
    let mut slide = 1;
    let (m, pick) = steer_dir(&sim, u, Vec3::NEG_Z, low, &mut slide, 1, &mut nt);
    assert_eq!(pick, SteerPick::Slide);
    assert!(m.x < -0.9, "slides the platform's way: {m}");
}

/// Card OBST: in a U-shaped pocket — the front and both sides shut — the
/// way along the front wall meets a side wall, and the bot turns along
/// THAT wall on the same hand: back out of the pocket.
#[test]
fn a_pocket_is_left_along_its_side_wall() {
    let (mut sim, h) = l_sim();
    sim.collision = pocket(true, true);
    let mut nt = NavTick::default();
    let mut st = AiState::default();
    let u = sim.unit(h).expect("alive");
    let (m, pick) = steer_dir(&sim, u, Vec3::NEG_Z, FLAT_LOW, &mut st.slide, 1, &mut nt);
    assert_eq!(pick, SteerPick::Slide);
    assert!(m.z > 0.9, "out of the pocket, along its side: {m}");
}
