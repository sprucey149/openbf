use super::*;
use crate::ai::tests::l_sim;
use crate::collision::{Body, CollisionWorld, Shape};
use crate::sim::PadState;
use crate::unit::UnitHandle;

fn block(c: Vec3, half: Vec3) -> Body {
    Body::new(glam::Mat4::from_translation(c), Shape::Box { half })
}

/// What one walk of `l_sim`'s bot down its first leg (the origin to hub
/// 1 at z -40, the bodies across it) looked like.
#[derive(Debug, Default)]
struct Walked {
    /// The tick the bot was past z -25, if it got there.
    past: Option<u32>,
    /// Ticks on a blocked pick (a slide, the fan, back, a stand).
    blocked: u32,
    /// Changes of the side gone round on.
    flips: u32,
    /// The furthest it went back from the line's start (m, +z).
    back: f32,
}

fn walk(sim: &mut Sim, h: UnitHandle, ticks: u32) -> Walked {
    let mut w = Walked::default();
    let mut side = 0i8;
    for t in 0..ticks {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).expect("alive");
        let blocked = !matches!(
            u.ai.steer,
            SteerPick::Fwd | SteerPick::Round | SteerPick::Idle
        );
        w.blocked += u32::from(blocked);
        if u.ai.slide != 0 && u.ai.slide != side {
            w.flips += u32::from(side != 0);
            side = u.ai.slide;
        }
        w.back = w.back.max(u.soldier.pos.z);
        if u.soldier.pos.z < -25.0 {
            w.past = Some(t);
            break;
        }
    }
    w
}

/// The bot walks its leg with nothing on it in this many ticks (25 m).
fn free_walk() -> u32 {
    let (mut sim, h) = l_sim();
    walk(&mut sim, h, 400).past.expect("an open leg is walked")
}

/// Card OBST's acceptance: a bot sent past a round block, a crate and a
/// placed turret's base on its line walks BY each — no blocked pick at
/// all, it is seen before it is touched — and loses under a second on
/// the way. A parked vehicle's width of box (2.4 m, over the early
/// turn's size) is met and gone round in under a second of sliding.
#[test]
fn a_bot_walks_by_a_block_a_crate_and_a_turret_and_round_a_hull() {
    let free = free_walk();
    let at = |x: f32| Vec3::new(x, 1.0, -12.0);
    let scenes: [(&str, Shape, f32, bool); 4] = [
        (
            "a round block",
            Shape::Cylinder {
                radius: 1.0,
                half_height: 1.0,
            },
            0.2,
            true,
        ),
        (
            "a crate",
            Shape::Box {
                half: Vec3::new(0.6, 1.0, 0.6),
            },
            -0.2,
            true,
        ),
        (
            "a turret",
            Shape::Box {
                half: Vec3::new(0.9, 1.0, 0.9),
            },
            0.0,
            true,
        ),
        (
            "a parked hull",
            Shape::Box {
                half: Vec3::new(1.2, 1.0, 2.4),
            },
            0.3,
            false,
        ),
    ];
    for (name, shape, x, small) in scenes {
        let (mut sim, h) = l_sim();
        sim.collision = CollisionWorld::new(
            vec![Body::new(glam::Mat4::from_translation(at(x)), shape)],
            Vec::new(),
        );
        let w = walk(&mut sim, h, 400);
        let t = w
            .past
            .unwrap_or_else(|| panic!("{name}: never past it ({w:?})"));
        assert!(t <= free + 30, "{name}: {t} ticks against {free} free");
        assert_eq!(w.flips, 0, "{name}: one side ({w:?})");
        if small {
            assert_eq!(w.blocked, 0, "{name}: touched ({w:?})");
        } else {
            assert!(w.blocked < 30, "{name}: slid for over a second ({w:?})");
        }
    }
}

/// Card OBST's acceptance: a 20 m wall across the line, its near end 6 m
/// to one side and its far end 14 m to the other. The bot goes round it
/// on ONE side — the progress window, which the way round outlasts, does
/// not hand it the other — and reaches the far side.
#[test]
fn a_wall_across_the_line_is_rounded_on_one_side() {
    for centre_x in [-4.0f32, 4.0] {
        let (mut sim, h) = l_sim();
        // Head-on: the leg's point is the hub's centre (card HUBP).
        if let Some(g) = sim.nav.as_mut() {
            g.hubs[1].radius = 0.0;
        }
        sim.collision = CollisionWorld::new(
            vec![block(
                Vec3::new(centre_x, 2.0, -10.0),
                Vec3::new(10.0, 2.0, 0.25),
            )],
            Vec::new(),
        );
        let w = walk(&mut sim, h, 900);
        assert!(w.past.is_some(), "{centre_x}: not round the wall ({w:?})");
        assert_eq!(w.flips, 0, "{centre_x}: changed side ({w:?})");
    }
}

/// AUDIT OBST: the 20 m wall above is passed by the steering before card
/// OBST tick for tick; twice as wide it is not — the way round outlasts
/// the progress window many times over, and each failed window handed
/// that steering the other side (1,277 ticks and 19 changes of side on
/// 9cd9b52).
#[test]
fn a_long_wall_is_rounded_on_one_side_in_good_time() {
    for centre_x in [-8.0f32, 8.0] {
        let (mut sim, h) = l_sim();
        if let Some(g) = sim.nav.as_mut() {
            g.hubs[1].radius = 0.0;
        }
        sim.collision = CollisionWorld::new(
            vec![block(
                Vec3::new(centre_x, 2.0, -10.0),
                Vec3::new(20.0, 2.0, 0.25),
            )],
            Vec::new(),
        );
        let w = walk(&mut sim, h, 1500);
        let t = w
            .past
            .unwrap_or_else(|| panic!("{centre_x}: not round the wall ({w:?})"));
        assert!(t <= 500, "{centre_x}: {t} ticks ({w:?})");
        assert_eq!(w.flips, 0, "{centre_x}: changed side ({w:?})");
    }
}

/// AUDIT OBST: the "parked hull" of the acceptance above is ONE
/// placement. Here the same 2.4 x 4.8 m box stands at every yaw (5 degree
/// steps) and seven offsets across the line: how many of the 252
/// placements change the side gone round on, how many cost over a second
/// of blocked picks, and none is never passed. (The steering before card
/// OBST: 104 with a change of side.) Card OBSV: this box is a MAP body,
/// which rules 1-3 go round (67 and 42 on main 17ae28e); as a vehicle's
/// hull it is rule 5's, the next test but one.
#[test]
fn a_box_at_any_yaw_and_offset_is_rounded() {
    let (mut flipped, mut over1, mut never) = (0u32, 0u32, 0u32);
    for k in 0..36 {
        let yaw = (k as f32 * 5.0).to_radians();
        for x in [-1.5f32, -1.0, -0.5, 0.0, 0.3, 0.5, 1.0] {
            let (mut sim, h) = l_sim();
            sim.collision = CollisionWorld::new(
                vec![Body::new(
                    glam::Mat4::from_translation(Vec3::new(x, 1.0, -12.0))
                        * glam::Mat4::from_rotation_y(yaw),
                    Shape::Box {
                        half: Vec3::new(1.2, 1.0, 2.4),
                    },
                )],
                Vec::new(),
            );
            let w = walk(&mut sim, h, 1200);
            flipped += u32::from(w.flips > 0);
            over1 += u32::from(w.blocked >= 30);
            never += u32::from(w.past.is_none());
        }
    }
    assert_eq!(never, 0, "a placement never passed");
    assert!(flipped <= 70, "{flipped} of 252 placements changed side");
    assert!(over1 <= 50, "{over1} of 252 placements cost over a second");
}

/// `l_sim` with a vehicle on the bot's first leg: a hull of one box,
/// `half` its half extents, its middle at `at` on the ground, turned
/// `yaw` about +Y. (A turret's kind: it has no drive to move it.)
fn hull_sim(at: Vec3, half: Vec3, yaw: f32) -> (Sim, UnitHandle) {
    use crate::collision::{HullPart, Layers};
    use crate::vehicle::{SeatKind, VehicleKind, VehicleSpec};
    use crate::weapon::HealthType;
    let (mut sim, h) = l_sim();
    sim.hull_parts = vec![Some(std::sync::Arc::from(vec![HullPart::new(
        glam::Mat4::from_translation(Vec3::Y * half.y),
        Shape::Box { half },
        Layers::ALL,
    )]))];
    sim.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Turret,
        class: 0,
        home_team: None,
        neutral_when_empty: true,
        spawn_pad: None,
        pos: at,
        yaw,
        max_health: 1000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Gunner(0)],
    });
    (sim, h)
}

/// The parked hull of the scenes below: 2.4 x 4.8 m, 2 m high.
const HULL: Vec3 = Vec3::new(1.2, 1.0, 2.4);

/// Card OBSV's acceptance (rule 5): the 2.4 x 4.8 m box of the test
/// above as what it stands for — a parked vehicle's HULL — at every yaw
/// (5 degree steps) and seven offsets across the line. The bot passes
/// every one of the 252 placements by a corner without ever being on a
/// blocked pick (it does not touch the hull), on one side, and loses
/// under half a second on the way. (MEASURED on main 17ae28e, the hull
/// met and gone round by rules 1-3: 251 placements touched, 41 for over a
/// second, 67 with a change of side, the slowest 143 ticks for 84 free.)
#[test]
fn a_parked_hull_at_any_yaw_and_offset_is_passed_by_its_corner() {
    let free = free_walk();
    for k in 0..36 {
        let yaw = (k as f32 * 5.0).to_radians();
        for x in [-1.5f32, -1.0, -0.5, 0.0, 0.3, 0.5, 1.0] {
            let (mut sim, h) = hull_sim(Vec3::new(x, 0.0, -12.0), HULL, yaw);
            let w = walk(&mut sim, h, 400);
            let at = format!("yaw {} x {x}: {w:?}", k * 5);
            let t = w.past.unwrap_or_else(|| panic!("never past it, {at}"));
            assert_eq!(w.blocked, 0, "touched, {at}");
            assert_eq!(w.flips, 0, "changed side, {at}");
            assert!(t <= free + 15, "{t} ticks for {free} free, {at}");
        }
    }
}

/// One pick for `l_sim`'s bot standing at `pos` with its aim point
/// straight ahead (-Z) at `aim_z`: the pick and the commitment after it.
fn pick_at(
    sim: &mut Sim,
    h: UnitHandle,
    pos: Vec3,
    aim_z: f32,
    rd: &mut Round,
) -> (Vec3, SteerPick) {
    sim.unit_mut(h).expect("alive").soldier.pos = pos;
    let u = sim.unit(h).expect("alive");
    let aim = Vec3::new(pos.x, 0.0, aim_z);
    let (mut slide, mut nt) = (0, NavTick::default());
    pick(sim, u, Vec3::NEG_Z, -1.0, aim, &mut slide, 1, rd, &mut nt)
}

/// Rule 5's side: the shorter way round is chosen ONCE per footprint and
/// kept — a bot that has begun on the left of a hull goes on by its left
/// corner from where the right one has become the nearer — and a hull
/// dead ahead (a tie) is passed on the side handed in. With the
/// footprint behind, the commitment is over.
#[test]
fn the_side_round_a_footprint_is_chosen_once_and_kept() {
    let (mut sim, h) = hull_sim(Vec3::new(0.0, 0.0, -8.0), HULL, 0.0);
    // 0.6 m left of the hull's middle line: the left corner (-X) is the
    // shorter way.
    let mut rd = Round::default();
    let (dir, p) = pick_at(&mut sim, h, Vec3::new(-0.6, 0.0, -2.0), -30.0, &mut rd);
    assert_eq!(p, SteerPick::Round);
    assert!(dir.x < -0.1 && dir.z < 0.0, "by the left corner: {dir}");
    assert_eq!((rd.foot, rd.live()), (1, false), "committed, no contact");
    let side = rd.foot_side;
    // Shoved 1.2 m to the right, where a first look would go right...
    let mut fresh = Round::default();
    let (right, _) = pick_at(&mut sim, h, Vec3::new(0.6, 0.0, -2.5), -30.0, &mut fresh);
    assert!(right.x > 0.1, "a first look from there: {right}");
    assert_eq!(fresh.foot_side, -side);
    // ...the commitment still goes left.
    let (dir, p) = pick_at(&mut sim, h, Vec3::new(0.6, 0.0, -2.5), -30.0, &mut rd);
    assert_eq!((p, rd.foot_side), (SteerPick::Round, side));
    assert!(dir.x < -0.1, "kept: {dir}");
    // Dead ahead: the side handed in (+1 here), the other with -1.
    let tie = |side: i8| {
        let (sim, h) = hull_sim(Vec3::new(0.0, 0.0, -8.0), HULL, 0.0);
        let u = sim.unit(h).expect("alive");
        let (mut slide, mut nt, mut rd) = (0, NavTick::default(), Round::default());
        let aim = Vec3::new(0.0, 0.0, -30.0);
        let d = pick(
            &sim,
            u,
            Vec3::NEG_Z,
            -1.0,
            aim,
            &mut slide,
            side,
            &mut rd,
            &mut nt,
        )
        .0;
        (d.x.signum(), rd.foot_side)
    };
    assert_eq!(tie(1), (-tie(-1).0, 1));
    assert_eq!(tie(-1).1, -1);
    // Past its far end the footprint is behind: straight on, no side.
    let (dir, p) = pick_at(&mut sim, h, Vec3::new(-2.3, 0.0, -11.5), -30.0, &mut rd);
    assert_eq!((p, rd.foot), (SteerPick::Fwd, 0), "{dir}");
}

/// Rule 5 for a bot already nearer the hull than the room it keeps (it
/// cut the corner, it was shoved): the footprint is on its way only when
/// the way takes it NEARER — along the hull's side it walks straight on,
/// and turned in toward the hull it is sent to the corner. And an aim
/// point in the footprint is not gone round to (it is reached at the
/// vehicle's side).
#[test]
fn beside_a_hull_only_a_way_nearer_it_is_turned() {
    // The hull's left side is at x -1.2, the room's edge at x -2.0.
    let look = |x: f32, want: Vec3, aim: Vec3| {
        let (mut sim, h) = hull_sim(Vec3::new(0.0, 0.0, -8.0), HULL, 0.0);
        sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(x, 0.0, -7.0);
        let u = sim.unit(h).expect("alive");
        let (mut slide, mut nt, mut rd) = (0, NavTick::default(), Round::default());
        pick(&sim, u, want, -1.0, aim, &mut slide, 1, &mut rd, &mut nt).1
    };
    let ahead = Vec3::new(-1.8, 0.0, -30.0);
    // 0.2 m inside the room, walking along the side: on.
    assert_eq!(look(-1.8, Vec3::NEG_Z, ahead), SteerPick::Fwd, "along it");
    // ...and away from it.
    let away = Vec3::new(-0.6, 0.0, -0.8).normalize();
    assert_eq!(
        look(-1.8, away, Vec3::new(-15.0, 0.0, -25.0)),
        SteerPick::Fwd
    );
    // Turned in toward the hull: round by the corner.
    let inward = Vec3::new(0.6, 0.0, -0.8);
    assert_eq!(
        look(-1.8, inward, Vec3::new(10.0, 0.0, -23.0)),
        SteerPick::Round,
        "into it"
    );
    // From outside the room the same way in is turned too...
    assert_eq!(
        look(-2.6, inward, Vec3::new(10.0, 0.0, -23.0)),
        SteerPick::Round
    );
    // ...but not one that ends IN the footprint.
    assert_eq!(
        look(-2.6, inward, Vec3::new(-0.5, 0.0, -9.8)),
        SteerPick::Fwd,
        "an aim point under the vehicle"
    );
}

/// Rule 5's other half on a corner walk: a detour corner a vehicle is
/// parked on is passed from the vehicle's side — the route goes on to
/// its next corner — and from further off it is still ahead.
#[test]
fn a_detour_corner_under_a_parked_vehicle_is_passed_at_its_side() {
    let (mut sim, h) = hull_sim(Vec3::new(0.0, 0.0, -8.0), HULL, 0.0);
    let at = |sim: &mut Sim, pos: Vec3| {
        let mut st = sim.unit(h).expect("alive").ai;
        let mut r = st.route().expect("a route");
        r.detour[0] = glam::Vec2::new(0.3, -8.5);
        r.detour[1] = glam::Vec2::new(5.0, -20.0);
        (r.detour_len, r.detour_at) = (2, 0);
        st.install_route_for_fixture(Some(r));
        sim.unit_mut(h).expect("alive").soldier.pos = pos;
        let mut nt = NavTick::default();
        crate::ai::route::advance_route(sim, h, &mut st, pos, 0.0, &mut nt);
        st.route().expect("a route").detour_at
    };
    // (A tick, so the bot has its route.)
    sim.step(&[PadState::default()]);
    assert_eq!(at(&mut sim, Vec3::new(-2.6, 0.0, -8.0)), 1, "at its side");
    assert_eq!(at(&mut sim, Vec3::new(-4.5, 0.0, -8.0)), 0, "2.5 m off");
}

/// Rule 5 is for a vehicle that STANDS, that the bot does not board, and
/// for the parts of its hull a soldier meets: one that moves, the one it
/// walks to a seat of, and a hull over its head are walked straight at.
#[test]
fn a_moving_a_boarded_and_an_overhead_hull_are_no_footprint() {
    use crate::ai::RideState;
    let at = Vec3::new(0.0, 0.0, -6.0);
    let look = |sim: &mut Sim, h: UnitHandle| {
        let mut rd = Round::default();
        let p = pick_at(sim, h, Vec3::ZERO, -30.0, &mut rd).1;
        (p, rd.foot)
    };
    let (mut sim, h) = hull_sim(at, HULL, 0.3);
    assert_eq!(look(&mut sim, h), (SteerPick::Round, 1), "it stands");
    // It moves.
    sim.vehicles[0].vel = Vec3::new(0.0, 0.0, FOOT_STILL + 0.1);
    assert_eq!(look(&mut sim, h), (SteerPick::Fwd, 0), "it moves");
    sim.vehicles[0].vel = Vec3::new(0.0, 0.0, FOOT_STILL - 0.1);
    assert_eq!(look(&mut sim, h).0, SteerPick::Round, "it bobs");
    // The bot boards it.
    let vh = crate::vehicle::VehicleHandle {
        index: 0,
        gen: sim.vehicles[0].gen,
    };
    sim.unit_mut(h).expect("alive").ai.ride = Some(RideState {
        board: Some(vh),
        ..RideState::default()
    });
    assert_eq!(look(&mut sim, h), (SteerPick::Fwd, 0), "it is boarded");
    sim.unit_mut(h).expect("alive").ai.ride = None;
    // A hull 3 m up (a walker's body): no footprint, and one that
    // reaches down to the knee is one.
    let (mut sim, h) = hull_sim(at + Vec3::Y * 3.0, HULL, 0.3);
    assert!(footprint(&sim, 0, 0.0).is_none(), "over his head");
    assert_eq!(look(&mut sim, h), (SteerPick::Fwd, 0));
    let (sim, _) = hull_sim(at + Vec3::Y * 0.6, HULL, 0.3);
    let f = footprint(&sim, 0, 0.0).expect("at his knee");
    // The rectangle is the hull's own, turned with it.
    assert!(
        (f.half - glam::Vec2::new(1.2, 2.4)).length() < 1e-3,
        "{}",
        f.half
    );
    assert!((f.centre - glam::Vec2::new(0.0, -6.0)).length() < 1e-3);
    let fwd = sim.vehicles[0].rot * Vec3::Z;
    assert!((f.axes[1] - glam::Vec2::new(fwd.x, fwd.z)).length() < 1e-4);
    assert!(f.axes[0].dot(f.axes[1]).abs() < 1e-6);
}

/// Rule 5's other half: a leg's waypoint a vehicle is parked on is
/// reached at the vehicle's side — the bot goes on down its next leg
/// without a blocked pick. (Without it: it presses on the hull until its
/// progress window fails.) A vehicle parked 6 m beside the waypoint
/// changes nothing.
#[test]
fn a_waypoint_under_a_parked_vehicle_is_reached_at_its_side() {
    let run = |at: Vec3| {
        let (mut sim, h) = hull_sim(at, HULL, 0.4);
        // Head-on: the leg's point is the hub's centre.
        if let Some(g) = sim.nav.as_mut() {
            g.hubs[1].radius = 0.0;
        }
        let (mut blocked, mut hop) = (0u32, None);
        for t in 0..400 {
            sim.step(&[PadState::default()]);
            let u = sim.unit(h).expect("alive");
            blocked += u32::from(!matches!(
                u.ai.steer,
                SteerPick::Fwd | SteerPick::Round | SteerPick::Idle
            ));
            if hop.is_none() && u.ai.route().is_some_and(|r| r.next_hub == 2) {
                hop = Some((t, nav::xz_dist(u.soldier.pos, Vec3::new(0.0, 0.0, -40.0))));
            }
        }
        (blocked, hop)
    };
    // The open leg: the hop at the node radius.
    let (blocked, hop) = run(Vec3::new(6.0, 0.0, -30.0));
    let (free, d) = hop.expect("the open leg is walked");
    assert!(
        blocked == 0 && d <= crate::ai::ARRIVE_MIN_RADIUS + 0.3,
        "{blocked} {d}"
    );
    // The vehicle on hub 1's centre: the hop comes sooner, from beside
    // the hull, and nothing was touched.
    let (blocked, hop) = run(Vec3::new(0.0, 0.0, -40.0));
    let (t, d) = hop.expect("the waypoint under the hull is reached");
    assert_eq!(blocked, 0, "touched the hull");
    assert!(
        t <= free && d > 2.4,
        "tick {t} for {free}, {d} m from the point"
    );
    // A point is under a vehicle only inside its footprint's room.
    let (sim, _) = hull_sim(Vec3::new(0.0, 0.0, -40.0), HULL, 0.0);
    let by = Vec3::new(2.5, 0.0, -40.0);
    let under = |x: f32| at_foot_of(&sim, glam::Vec2::new(x, -40.0), by, 1.0);
    assert!(under(0.0) && under(1.9) && !under(2.1));
    // ...and its side is `reach` from that room, no further.
    let far = Vec3::new(3.1, 0.0, -40.0);
    assert!(!at_foot_of(&sim, glam::Vec2::new(0.0, -40.0), far, 1.0));
}

/// Sixteen friends in a corridor `width` wide between two 40 m walls,
/// two abreast: eight walk 22 m north to a point each, eight 22 m south
/// through them. The tick each stood within a metre of its point, and
/// the ticks any of them spent on a blocked pick.
fn corridor(width: f32, ticks: u32) -> ([Option<u32>; 16], u32) {
    use crate::ai::HoldState;
    use crate::unit::{Controller, UnitSpec};
    let (mut sim, h0) = l_sim();
    // (The fixture's own bot stands out of the way.)
    sim.unit_mut(h0).expect("alive").soldier.pos = Vec3::new(100.0, 0.0, 100.0);
    let x = 0.5 * width + 0.25;
    sim.collision = CollisionWorld::new(
        vec![
            block(Vec3::new(-x, 2.0, -20.0), Vec3::new(0.25, 2.0, 20.0)),
            block(Vec3::new(x, 2.0, -20.0), Vec3::new(0.25, 2.0, 20.0)),
        ],
        Vec::new(),
    );
    let mut bots = Vec::new();
    for k in 0..16u8 {
        let (row, north) = (f32::from((k % 8) / 2), k < 8);
        let x = if k % 2 == 0 { -0.6 } else { 0.6 };
        let (z, to) = if north {
            (-6.0 - 1.5 * row, -22.0)
        } else {
            (-34.0 + 1.5 * row, 22.0)
        };
        let h = sim
            .spawn(&UnitSpec {
                controller: Controller::Ai,
                ..UnitSpec::trooper(0, Vec3::new(x, 0.0, z))
            })
            .expect("spawned");
        let goal = Vec3::new(x, 0.0, z + to);
        sim.unit_mut(h).expect("alive").ai.hold = Some(HoldState {
            spot: goal,
            goal,
            until: u64::MAX,
            shuffle_at: u64::MAX,
            commit_until: u64::MAX,
            last_contact: u64::MAX,
            ..HoldState::default()
        });
        bots.push((h, goal));
    }
    let (mut there, mut blocked) = ([None; 16], 0u32);
    for t in 0..ticks {
        sim.step(&[PadState::default()]);
        for (k, (h, goal)) in bots.iter().enumerate() {
            let u = sim.unit(*h).expect("alive");
            if there[k].is_none() && nav::xz_dist(u.soldier.pos, *goal) < 1.0 {
                there[k] = Some(t);
            }
            blocked += u32::from(!matches!(
                u.ai.steer,
                SteerPick::Fwd | SteerPick::Round | SteerPick::Idle
            ));
        }
    }
    (there, blocked)
}

/// Card OBST2 (the bot design's 4.7, its scene for soldiers): eight
/// bots each way through a 3 m corridor pass one another without a
/// stall — every one is at its point within a second of the time the
/// same walk takes with the walls 30 m apart, and none is ever on a
/// blocked pick. (MEASURED on main 7dfb448: the last one there at tick
/// 106 against 104 in the open — the separation pass shoulders them by.
/// At 2 m none arrives: shoved onto the walls, they give the walk to a
/// held point up, `HOLD_BLOCKED`.)
#[test]
fn eight_bots_each_way_pass_in_a_three_metre_corridor() {
    let last = |there: [Option<u32>; 16]| {
        there
            .iter()
            .map(|t| t.unwrap_or(u32::MAX))
            .max()
            .unwrap_or(u32::MAX)
    };
    let (open, _) = corridor(30.0, 400);
    let free = last(open);
    assert!(free < 150, "the open walk: {open:?}");
    let (there, blocked) = corridor(3.0, 400);
    assert!(
        last(there) <= free + 30,
        "a stall: {there:?} against {free} in the open"
    );
    assert_eq!(blocked, 0, "blocked picks");
}

/// Card OBSR: a commitment met at a rim barrier is marked so
/// ([`Round::rim`]) — the progress window gives it no allowance
/// (`route::progress`) — and one met at a wall is not.
#[test]
fn a_commitment_at_a_rim_barrier_is_marked() {
    let rim_of = |sim: &Sim, h: UnitHandle, want: Vec3| {
        let u = sim.unit(h).expect("alive");
        let aim = u.soldier.pos + want * 30.0;
        let (mut slide, mut nt, mut rd) = (0, NavTick::default(), Round::default());
        let low = u.soldier.pos.y - 0.5;
        let pick = pick(sim, u, want, low, aim, &mut slide, 1, &mut rd, &mut nt).1;
        (pick, rd.live(), rd.rim)
    };
    // The deck's rim rail, the hull falling away beyond it.
    let (mut sim, h) = crate::ai::tests::rim_sim(true);
    sim.unit_mut(h).expect("alive").soldier.pos = Vec3::new(-8.6, 10.0, 0.0);
    assert_eq!(
        rim_of(&sim, h, Vec3::NEG_X),
        (SteerPick::Slide, true, true),
        "at the rim"
    );
    // A wall across the line.
    let (mut sim, h) = l_sim();
    sim.collision = CollisionWorld::new(
        vec![block(Vec3::new(0.0, 2.0, -1.5), Vec3::new(30.0, 2.0, 0.5))],
        Vec::new(),
    );
    assert_eq!(
        rim_of(&sim, h, Vec3::NEG_Z),
        (SteerPick::Slide, true, false),
        "at a wall"
    );
}

/// Rule 3's level: a bot that met an obstacle 1.5 m lower, with its aim
/// point down there too, is not taken further along the obstacle up
/// here; with the aim point on this level it is.
#[test]
fn a_way_along_an_obstacle_does_not_climb_off_its_level() {
    let (mut sim, h) = l_sim();
    sim.collision = CollisionWorld::new(
        vec![block(Vec3::new(0.0, 2.0, -1.5), Vec3::new(30.0, 2.0, 0.5))],
        Vec::new(),
    );
    let u = sim.unit(h).expect("alive");
    let pick_at = |aim_y: f32| {
        let aim = Vec3::new(0.0, aim_y, -30.0);
        let mut rd = Round {
            meet: 30.0,
            aim,
            y0: -1.5,
            ..Round::default()
        };
        let (mut slide, mut nt) = (1, NavTick::default());
        pick(
            &sim,
            u,
            Vec3::NEG_Z,
            -5.0,
            aim,
            &mut slide,
            1,
            &mut rd,
            &mut nt,
        )
        .1
    };
    assert_eq!(pick_at(0.0), SteerPick::Slide, "the aim is on this level");
    assert_ne!(pick_at(-1.5), SteerPick::Slide, "1.5 m over its level");
}

/// Rules 2 and 3: a bot in a three-walled yard — a wall across its line
/// and one down each side, open behind it — follows the walls round an
/// inside corner, out round a side wall's end, and on to its hub. Leaving
/// for the straight way where that opens (the old rule) walks it back
/// into the yard; taking the inside corner for a dead end paces it along
/// the front wall.
#[test]
fn a_bot_in_a_yard_follows_the_walls_out() {
    let (mut sim, h) = l_sim();
    if let Some(g) = sim.nav.as_mut() {
        g.hubs[1].radius = 0.0;
    }
    sim.collision = CollisionWorld::new(
        vec![
            block(Vec3::new(0.0, 2.0, -6.0), Vec3::new(6.25, 2.0, 0.25)),
            block(Vec3::new(-6.0, 2.0, -1.0), Vec3::new(0.25, 2.0, 5.0)),
            block(Vec3::new(6.0, 2.0, -1.0), Vec3::new(0.25, 2.0, 5.0)),
        ],
        Vec::new(),
    );
    let w = walk(&mut sim, h, 900);
    assert!(w.past.is_some(), "not out of the yard ({w:?})");
    assert!(w.flips <= 1, "the side changed more than once ({w:?})");
    assert!(w.back > 3.5, "it went out by the open end ({w:?})");
}
