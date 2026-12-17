use super::*;
use crate::ai::tests::l_sim;
use crate::ai::think;
use crate::sim::Sim;
use crate::unit::UnitHandle;
use glam::Vec2;

#[test]
fn a_travelling_bot_uses_its_own_teams_endgame_watch() {
    use crate::ai::{StallState, RECYCLE_AFTER, RECYCLE_ROAM};

    let (mut sim, h) = l_sim();
    sim.battle.teams[1].reinforcements = 1.0;
    for (own_tickets, travelled, stalled) in [(12.0, true, 0), (1.0, true, 1), (12.0, false, 1)] {
        sim.battle.teams[0].reinforcements = own_tickets;
        let mut state = AiState {
            stall: Some(StallState {
                at: if travelled {
                    Vec3::NEG_X * RECYCLE_ROAM
                } else {
                    Vec3::ZERO
                },
                lo: Vec3::splat(-50.0),
                hi: Vec3::splat(50.0),
                ticks: RECYCLE_AFTER - 1,
                ..StallState::default()
            }),
            ..AiState::default()
        };
        let u = sim.unit(h).unwrap();
        let tick = Tick {
            rules: crate::ai::UnitRules::for_unit(&sim, u),
            me: h,
            u,
            eye: u.ai_eye(),
            wc: &sim.weapon_classes[u.weapon_class],
            tier: sim.unit_tier(u),
            skill: sim.skill_of(u),
        };
        let move_request = MoveRequest {
            kind: WalkAsk::LEG,
            goal: Some(Vec3::NEG_Z * 40.0),
            arrive: None,
            post: None,
            defending: false,
            in_range: false,
            ret: None,
            hold: None,
            flee: false,
            boarding: false,
            serving: false,
            excused: false,
            acts: Acts::default(),
        };
        let mut pad = PadState::default();
        let mut nav = NavTick::default();
        run(&sim, &tick, &mut state, &move_request, &mut pad, &mut nav);
        assert_ne!((pad.lx, pad.ly), (0, 0), "the bot has a route to walk");
        assert_eq!(
            nav.stalled, stalled,
            "own tickets {own_tickets}, travelled {travelled}"
        );
    }
}

/// Card PARR's scenes: `l_sim`'s post (hub 2, a 6 m capture sphere) with
/// a body on it and the bot 12 m short of it. `plinth`: BF1's post, a
/// solid cylinder of radius 1.3 m on the centre. Else BF2 Kamino's cp0:
/// the centre 3 m up on a 4 x 3 x 4 m block, the capture sphere (8 m)
/// reaching the floor.
fn post_scene(plinth: bool) -> (Sim, UnitHandle) {
    use crate::collision::{Body, Shape};
    let (mut sim, h) = l_sim();
    let c = Vec3::new(40.0, 0.0, -40.0);
    let shape = if plinth {
        Shape::Cylinder {
            radius: 1.3,
            half_height: 1.5,
        }
    } else {
        sim.cps[0].def.pos = c + Vec3::Y * 3.0;
        sim.cps[0].def.capture = crate::region::Region::sphere(c + Vec3::Y * 3.0, 8.0);
        Shape::Box {
            half: Vec3::new(2.0, 1.5, 2.0),
        }
    };
    sim.collision.push_body(Body::new(
        glam::Mat4::from_translation(c + Vec3::Y * 1.5),
        shape,
    ));
    sim.unit_mut(h).expect("bot").soldier.pos = Vec3::new(40.0, 0.0, -28.0);
    (sim, h)
}

/// Steps `post_scene` for 10 s and answers the bot's position when it
/// has arrived and stands: the stick released, inside the capture region.
fn stands_at_post(sim: &mut Sim, h: UnitHandle) -> Option<Vec3> {
    use crate::sim::PadState;
    for _ in 0..300 {
        sim.step(&[PadState::default()]);
    }
    let u = sim.unit(h).expect("alive");
    let (pad, _) = think(sim, h, &mut u.ai.clone());
    let pos = u.soldier.pos;
    (pad.lx == 0 && pad.ly == 0 && sim.cps[0].def.capture.contains(pos)).then_some(pos)
}

/// Card PARR: a bot sent to capture a post with a solid plinth on its
/// centre arrives and stands within 10 s, beside the plinth.
#[test]
fn a_bot_arrives_at_a_post_with_a_solid_plinth() {
    let (mut sim, h) = post_scene(true);
    let pos = stands_at_post(&mut sim, h).expect("arrived and stands");
    assert!(
        nav::xz_dist(pos, sim.cps[0].def.pos) >= 1.3 + crate::unit::SOLDIER_RADIUS - 0.05,
        "beside the plinth: {pos}"
    );
}

/// Card PARR: a post whose centre is 3 m up on a block, its capture
/// region reaching the floor: the bot arrives on the floor.
#[test]
fn a_bot_arrives_on_the_floor_under_a_raised_post() {
    let (mut sim, h) = post_scene(false);
    let pos = stands_at_post(&mut sim, h).expect("arrived and stands");
    assert!(pos.y.abs() < 0.05, "on the floor: {pos}");
}

/// Card PARR: the drawn point is in the capture region, on the floor
/// and never inside a body, whatever the tick it is drawn at.
#[test]
fn a_post_point_is_never_inside_a_body() {
    for plinth in [true, false] {
        let (mut sim, h) = post_scene(plinth);
        let c = Vec3::new(40.0, 0.0, -40.0);
        let mut seen = Vec::new();
        for t in 0..200 {
            sim.tick = t;
            let u = sim.unit(h).expect("bot");
            let p = super::super::route::post_point(&sim, h, u, &sim.cps[0]);
            assert!(sim.cps[0].def.capture.contains(p), "{plinth} {t}: {p}");
            assert!(p.y.abs() < 1e-3, "{plinth} {t}: on the floor {p}");
            let d = (p - c).abs();
            let clear = if plinth {
                nav::xz_dist(p, c) >= 1.3 + crate::unit::SOLDIER_RADIUS
            } else {
                d.x.max(d.z) >= 2.0 + crate::unit::SOLDIER_RADIUS
            };
            assert!(clear, "{plinth} {t}: in the body {p}");
            seen.push(p);
        }
        // A draw per arrival: not one point for everybody.
        seen.dedup();
        assert!(seen.len() > 100, "{plinth}: {} points", seen.len());
    }
}

/// Card TEAM: two bots of one team set out in file 0.8 m apart on the
/// L graph's two 40 m legs to the post: the one behind has fallen back
/// to a stride (`team::FOLLOW_GAP`) after 1.5 s and keeps it while both
/// walk, and both get there.
#[test]
fn a_file_of_two_walks_a_stride_apart() {
    use crate::sim::PadState;
    use crate::unit::{Controller, UnitSpec};
    let (mut sim, a) = l_sim();
    let b = sim
        .spawn(&UnitSpec {
            controller: Controller::Ai,
            ..UnitSpec::trooper(0, Vec3::new(0.0, 0.0, 0.8))
        })
        .expect("spawned");
    sim.unit_mut(b).expect("b").soldier.pos = Vec3::new(0.0, 0.0, 0.8);
    let (mut walked, mut close) = (0, 0);
    for t in 0..900 {
        sim.step(&[PadState::default()]);
        let (ua, ub) = (sim.unit(a).expect("a"), sim.unit(b).expect("b"));
        let both = ua.soldier.vel.length() > 1.0 && ub.soldier.vel.length() > 1.0;
        if t >= 45 && both {
            walked += 1;
            close += usize::from(nav::xz_dist(ua.soldier.pos, ub.soldier.pos) < 1.5);
        }
    }
    assert!(walked > 150, "{walked} ticks of both walking");
    assert_eq!(close, 0, "{close} of {walked} ticks within 1.5 m");
    for h in [a, b] {
        let p = sim.unit(h).expect("alive").soldier.pos;
        assert!(
            nav::xz_dist(p, sim.cps[0].def.pos) < 6.0,
            "at the post: {p}"
        );
    }
}

/// A position `d` from where the bot stands, held for good: the mover's
/// request is to walk there and stand (kind HOLD).
fn hold_at(sim: &mut Sim, h: UnitHandle, d: Vec3) -> Vec3 {
    let u = sim.unit_mut(h).expect("alive");
    let goal = u.soldier.pos + d;
    u.ai.hold = Some(HoldState {
        spot: goal,
        goal,
        until: u64::MAX,
        shuffle_at: u64::MAX,
        commit_until: u64::MAX,
        last_contact: u64::MAX,
        ..HoldState::default()
    });
    goal
}

/// The stick `think` would give the bot on this tick.
fn stick(sim: &Sim, h: UnitHandle) -> (i16, i16) {
    let (pad, _) = think(sim, h, &mut sim.unit(h).expect("alive").ai.clone());
    (pad.lx, pad.ly)
}

/// Card MOVR (a): a bot sent to a point 6 m away arrives, and its move
/// stick reads zero on each of the next 300 ticks — also after a shove
/// that leaves it 0.9 m from the point, outside the arrive radius.
#[test]
fn a_bot_that_arrives_stands() {
    use crate::ai::{ARRIVED_SLACK, HOLD_ARRIVE};
    let (mut sim, h) = l_sim();
    let goal = hold_at(&mut sim, h, Vec3::new(6.0, 0.0, 0.0));
    let mut arrived = None;
    for t in 0..150 {
        sim.step(&[PadState::default()]);
        if sim.unit(h).expect("alive").ai.mv.arrived {
            arrived = Some(t);
            break;
        }
    }
    assert!(arrived.is_some(), "it arrives");
    let at = sim.unit(h).expect("alive").soldier.pos;
    assert!(nav::xz_dist(at, goal) <= HOLD_ARRIVE, "on the point: {at}");
    for t in 0..300 {
        if t == 100 {
            // A friend's shove: 0.9 m off the point.
            let shove = Vec3::new(0.0, 0.0, 0.9);
            assert!(shove.z > HOLD_ARRIVE && shove.z < HOLD_ARRIVE + ARRIVED_SLACK);
            sim.unit_mut(h).expect("alive").soldier.pos = goal + shove;
        }
        assert_eq!(stick(&sim, h), (0, 0), "tick {t} after the arrival");
        sim.step(&[PadState::default()]);
    }
    let u = sim.unit(h).expect("alive");
    assert!(u.ai.mv.arrived);
    assert_eq!(u.ai.behaviour, crate::ai::Behaviour::Fight);
    // Shoved right off it, it walks back.
    sim.unit_mut(h).expect("alive").soldier.pos = goal + Vec3::new(0.0, 0.0, 4.0);
    assert_ne!(stick(&sim, h), (0, 0), "4 m off its point it walks");
}

/// Card OBSF: a hold point the bot cannot walk straight at — here inside
/// a crate, so the way to it is the early turn ROUND the crate for ever —
/// is given up for where the bot stands within 2 s (`HOLD_BLOCKED` of
/// picks that are not straight), and the bot stands there. Before, the
/// early turn was no blocked pick: the maintainer's Kamino scene had a holder
/// circle a crate's rim, 17 reversals in 10 s.
#[test]
fn a_hold_point_behind_a_crate_is_given_up_not_circled() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let (mut sim, h) = l_sim();
    sim.collision = CollisionWorld::new(
        vec![Body::new(
            glam::Mat4::from_translation(Vec3::new(2.2, 1.0, 0.1)),
            Shape::Box {
                half: Vec3::new(0.6, 1.0, 0.6),
            },
        )],
        Vec::new(),
    );
    let goal = hold_at(&mut sim, h, Vec3::new(2.2, 0.0, 0.1));
    let mut round = 0;
    for _ in 0..60 {
        sim.step(&[PadState::default()]);
        round += u32::from(sim.unit(h).expect("alive").ai.steer == SteerPick::Round);
    }
    assert!(round > 0, "the crate was seen and walked round");
    let at = sim.unit(h).expect("alive").soldier.pos;
    for t in 0..90 {
        assert_eq!(stick(&sim, h), (0, 0), "tick {t}: it stands");
        sim.step(&[PadState::default()]);
    }
    let u = sim.unit(h).expect("alive");
    assert!(nav::xz_dist(u.soldier.pos, at) < 0.1, "and stays");
    let hold = u.ai.hold.expect("holding");
    assert!(
        nav::xz_dist(hold.goal, goal) > 0.5,
        "the point was given up"
    );
}

#[test]
fn a_hold_point_below_a_shelf_does_not_send_the_bot_over_the_edge() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let (mut sim, h) = l_sim();
    sim.collision = CollisionWorld::new(
        vec![Body::new(
            glam::Mat4::from_translation(Vec3::new(-5.0, 4.0, 0.0)),
            Shape::Box {
                half: Vec3::new(7.0, 0.5, 8.0),
            },
        )],
        Vec::new(),
    );
    sim.unit_mut(h).unwrap().soldier.pos = Vec3::Y * 4.5;
    hold_at(&mut sim, h, Vec3::new(28.0, -4.5, 0.0));

    for _ in 0..150 {
        sim.step(&[PadState::default()]);
        let feet = sim.unit(h).unwrap().soldier.pos;
        assert!(feet.y >= 4.4, "fell from the shelf at {feet}");
    }
}

/// Card MOVR (b): a request that alternates between two points 0.4 m
/// apart moves nothing — the bot stands on the first, 0.5 m short of it,
/// and the second is 0.9 m away, outside the arrive radius.
#[test]
fn a_request_that_barely_moves_is_ignored() {
    use crate::ai::HOLD_ARRIVE;
    let (mut sim, h) = l_sim();
    let a = hold_at(&mut sim, h, Vec3::new(0.5, 0.0, 0.0));
    let b = a + Vec3::new(0.4, 0.0, 0.0);
    let from = sim.unit(h).expect("alive").soldier.pos;
    assert!(nav::xz_dist(from, a) <= HOLD_ARRIVE && nav::xz_dist(from, b) > HOLD_ARRIVE);
    sim.step(&[PadState::default()]);
    for t in 0..120 {
        let u = sim.unit_mut(h).expect("alive");
        if let Some(hs) = u.ai.hold.as_mut() {
            hs.goal = if t % 2 == 0 { b } else { a };
        }
        assert_eq!(stick(&sim, h), (0, 0), "tick {t}");
        sim.step(&[PadState::default()]);
    }
    let at = sim.unit(h).expect("alive").soldier.pos;
    assert!(nav::xz_dist(at, from) < 0.01, "it has not moved: {at}");
    // A request that really moves (2 m) is followed.
    let u = sim.unit_mut(h).expect("alive");
    if let Some(hs) = u.ai.hold.as_mut() {
        hs.goal = a + Vec3::new(2.0, 0.0, 0.0);
    }
    assert_ne!(stick(&sim, h), (0, 0), "a new destination is walked to");
}

/// A pen round the origin: four walls a metre high, 2 m from the centre.
fn pen(sim: &mut Sim) {
    use crate::collision::{Body, CollisionWorld, Shape};
    let wall = |x: f32, z: f32, hx: f32, hz: f32| {
        Body::new(
            glam::Mat4::from_translation(Vec3::new(x, 0.5, z)),
            Shape::Box {
                half: Vec3::new(hx, 0.5, hz),
            },
        )
    };
    sim.collision = CollisionWorld::new(
        vec![
            wall(2.5, 0.0, 0.5, 3.0),
            wall(-2.5, 0.0, 0.5, 3.0),
            wall(0.0, 2.5, 3.0, 0.5),
            wall(0.0, -2.5, 3.0, 0.5),
        ],
        Vec::new(),
    );
}

/// Card MOVR (c): a penned bot's walk FAILS at its first progress window
/// with no progress — card OBST: once the allowance of a bot going round
/// is spent, `avoid::ROUND_MAX` after it met the pen's wall (it goes
/// round the pen meanwhile) — and it is in Recover; at the
/// [`GIVE_UP_AFTER`]-th failure it gives its post up, and the
/// commander's next plan draws it another.
#[test]
fn a_blocked_walk_fails_recovers_and_gives_its_post_up() {
    use crate::ai::{Behaviour, GIVE_UP_AFTER, THINK_PERIOD};
    use crate::commander::{Objective, PLAN_PERIOD};
    use crate::cp::CpDef;
    use crate::region::Region;
    let (mut sim, h) = l_sim();
    // A second enemy post, at hub 1.
    let other = Vec3::new(0.0, 0.0, -40.0);
    sim.add_cp(
        CpDef {
            name: "cp2".into(),
            pos: other,
            capture: Region::sphere(other, 6.0),
            control: None,
            value_bleed: 100,
            value_atk: [100, 100],
            value_def: [100, 100],
            spawn_nodes: vec![],
            capture_time: 10.0,
            neutralize_time: 12.0,
        },
        Some(1),
    );
    pen(&mut sim);
    let window = u64::from(STUCK_WINDOW);
    // The first window still has the run up to the pen's wall in it.
    let round = u64::from(avoid::ROUND_MAX);
    // (Going round its pen the bot gets nearer its waypoint in some
    // windows: they are not failures, and with the allowance spent they
    // do not end the recovery either.)
    let limit =
        round + 2 * (u64::from(GIVE_UP_AFTER) + 2) * window + PLAN_PERIOD + 2 * THINK_PERIOD;
    let (mut first, mut failed_at, mut changed_at) = (None, None, None);
    for t in 0..limit + 30 {
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).expect("alive: no recycle this soon");
        assert!(nav::xz_dist(u.soldier.pos, Vec3::ZERO) < 2.5, "penned");
        let now = sim.commander[0].of(h.index).and_then(Objective::cp);
        first = first.or(now);
        if failed_at.is_none() && u.ai.mv.recover > 0 {
            assert_eq!(u.ai.behaviour, Behaviour::Recover);
            failed_at = Some(t);
        }
        if changed_at.is_none() && first.is_some() && now != first {
            changed_at = Some(t);
        }
    }
    let failed_at = failed_at.expect("the walk failed");
    assert!(
        failed_at <= round + 3 * window + THINK_PERIOD,
        "at its first window with no progress: tick {failed_at}"
    );
    let changed_at = changed_at.expect("a new objective");
    assert!(
        changed_at > failed_at && changed_at <= limit,
        "after {GIVE_UP_AFTER} failures and a plan: tick {changed_at} (limit {limit})"
    );
}

/// Card OBSR: the progress window's allowance for a bot going round
/// ([`avoid::ROUND_MAX`]) is for a BODY. A commitment whose last contact
/// was a rim barrier — an edge of the level, which is not gone round —
/// fails its window like any walk that gets no nearer, however far the
/// bot moved along the rim meanwhile.
#[test]
fn a_bot_going_along_a_rim_barrier_is_not_excused_by_moving_on() {
    let window_fails = |rim: bool| {
        let (mut sim, h) = l_sim();
        sim.step(&[PadState::default()]);
        let u = sim.unit(h).expect("alive");
        let pos = u.soldier.pos;
        let mut st = u.ai;
        let mut r = st.route().expect("a route");
        // No nearer its waypoint than at the last window...
        r.ref_dist = nav::xz_dist(pos, sub_point(&r, pos));
        r.stuck_ticks = STUCK_WINDOW - 1;
        r.stuck_run = 0;
        st.install_route_for_fixture(Some(r));
        // ...3 m along what it is going round.
        st.slide = 1;
        st.mv.round = crate::ai::Round {
            meet: 10.0,
            anchor: pos + Vec3::X * 3.0,
            rim,
            ..crate::ai::Round::default()
        };
        let mut nt = NavTick::default();
        progress(&sim, h, &mut st, pos, true, false, &mut nt);
        (
            st.route().expect("a route").stuck_run > 0,
            st.mv.round.live(),
        )
    };
    assert_eq!(window_fails(false), (false, true), "round a body");
    assert_eq!(window_fails(true), (true, false), "along a rim");
}

/// Card MOVR (d): a post no route can be planned to (no arc for a
/// soldier anywhere) leaves no bot without a behaviour: after two thinks
/// it is travelling — straight at its post — and its stick is down.
#[test]
fn a_post_with_no_route_leaves_no_bot_without_a_behaviour() {
    use crate::ai::{Behaviour, THINK_PERIOD};
    let (mut sim, h) = l_sim();
    if let Some(g) = sim.nav.as_mut() {
        for a in g.arcs.iter_mut() {
            a.type_mask = 0;
        }
    }
    for _ in 0..=2 * THINK_PERIOD {
        sim.step(&[PadState::default()]);
    }
    let u = sim.unit(h).expect("alive");
    assert!(
        u.ai.route()
            .is_none_or(|r| r.source == crate::ai::RouteSource::Straight),
        "no route on the graph: {:?}",
        u.ai.route()
    );
    assert_eq!(u.ai.behaviour, Behaviour::Travel);
    assert_ne!(stick(&sim, h), (0, 0), "it walks at its post");
}

/// Card MOVR: the think's phase is the unit's index — two bots spawned
/// on one tick do not think on the same tick after their first.
#[test]
fn two_bots_spawned_together_think_on_different_ticks() {
    use crate::ai::THINK_PERIOD;
    use crate::unit::{Controller, UnitSpec};
    let (mut sim, a) = l_sim();
    let b = sim
        .spawn(&UnitSpec {
            controller: Controller::Ai,
            ..UnitSpec::trooper(0, Vec3::new(3.0, 0.0, 0.0))
        })
        .expect("spawned");
    for _ in 0..3 {
        sim.step(&[PadState::default()]);
    }
    let next = |h: UnitHandle| sim.unit(h).expect("alive").ai.next_think;
    assert_ne!(next(a), next(b));
    for h in [a, b] {
        assert_eq!((next(h) + u64::from(h.index)) % THINK_PERIOD, 0);
        assert!(next(h) > sim.tick && next(h) <= sim.tick + THINK_PERIOD);
    }
}

/// Card MOVR: the steering PICKS its heading on every third tick and the
/// mover holds it between — a bot sliding along a slab across its way
/// is blocked on every tick and probes on a third of them.
#[test]
fn the_heading_is_picked_every_third_tick_and_held() {
    use crate::collision::{Body, CollisionWorld, Shape};
    let (mut sim, _) = l_sim();
    sim.collision = CollisionWorld::new(
        vec![Body::new(
            glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0)),
            Shape::Box {
                half: Vec3::new(30.0, 6.0, 0.5),
            },
        )],
        Vec::new(),
    );
    for _ in 0..240 {
        sim.step(&[PadState::default()]);
    }
    let (blocked, probed) = (sim.nav_stats.blocked_ticks, sim.nav_stats.sweep_hits);
    assert!(blocked > 90, "it slides along the slab: {blocked} ticks");
    assert!(probed > 0, "it probes");
    assert!(
        probed * 5 <= blocked * 2,
        "a probe on a third of the blocked ticks: {probed} of {blocked}"
    );
}

/// Card JITR: a step of under [`HOLD_WALK_DIST`] is walked, at
/// [`HOLD_WALK_STICK`] of the stick, and it still gets there; a longer
/// walk to the position runs until its last metres.
#[test]
fn a_short_step_on_a_position_is_walked() {
    // Card FGHT: a shooter that keeps its place.
    let _style = crate::ai::tests::all_stand();
    use crate::ai::{HOLD_ARRIVE, HOLD_WALK_DIST, HOLD_WALK_STICK};
    use crate::sim::PadState;
    use crate::unit::UnitSpec;
    let top = |d: f32| {
        let (mut sim, h) = l_sim();
        let e = sim
            .spawn(&UnitSpec::trooper(1, Vec3::new(0.0, 0.0, -32.0)))
            .expect("enemy");
        let u = sim.unit_mut(h).expect("alive");
        let goal = u.soldier.pos + Vec3::new(d, 0.0, 0.0);
        u.ai.hold = Some(HoldState {
            spot: goal,
            goal,
            until: u64::MAX,
            shuffle_at: u64::MAX,
            commit_until: u64::MAX,
            ..HoldState::default()
        });
        let (mut top, mut arrived) = (0.0f32, None);
        for _ in 0..150 {
            sim.step(&[PadState::default()]);
            sim.unit_mut(e).expect("enemy").health.cur = 300.0;
            let u = sim.unit(h).expect("alive");
            top = top.max(Vec2::new(u.soldier.vel.x, u.soldier.vel.z).length());
            if arrived.is_none() && nav::xz_dist(u.soldier.pos, goal) <= HOLD_ARRIVE {
                arrived = Some(sim.tick);
            }
        }
        (top, arrived, sim.unit(h).expect("alive").consts.max_speed)
    };
    // The step is sideways to the enemy it faces: the strafe cap, not
    // MaxSpeed, is the full speed here — the long walk measures it.
    let (long, _, max) = top(4.0 * HOLD_WALK_DIST);
    assert!(
        long > 0.7 * max,
        "a long one runs: {long:.2} m/s of {max:.2}"
    );
    let (short, got_there, _) = top(HOLD_WALK_DIST - 0.5);
    assert!(got_there.is_some(), "the short step arrives");
    assert!(
        short <= HOLD_WALK_STICK * long + 0.05,
        "a short step is walked: {short:.2} m/s, the run {long:.2}"
    );
}

/// Card FGHT (it was "holds only inside HOLD_RANGE"): an engaged unit
/// KEEPS WALKING its route while it aims and fires at a target beyond its
/// weapon's reach (`MaxRange` + 10 m), and fights from a position of its
/// own inside it — here a stander's, where it is.
#[test]
fn an_engaged_unit_walks_on_until_its_weapons_reach() {
    use crate::ai::think;
    use crate::unit::UnitSpec;
    let _style = crate::ai::tests::all_stand();
    // An enemy 40 m away, inside the view distance (49 m at Easy and Normal).
    let scene_of = |max_range: f32, rider: bool| {
        let (mut sim, h) = l_sim();
        let e = sim
            .spawn(&UnitSpec::trooper(1, Vec3::new(0.0, 0.0, -40.0)))
            .unwrap();
        if rider {
            sim.unit_mut(e).expect("enemy").mount = Some(crate::vehicle::Mount {
                vehicle: crate::vehicle::VehicleHandle { index: 0, gen: 0 },
                seat: 1,
            });
        }
        let wc = sim.unit(h).expect("alive").weapon_class;
        sim.weapon_classes[wc].ai_range = [0.0, max_range * 0.5, max_range];
        let mut st = AiState::default();
        let (pad, _) = think(&sim, h, &mut st);
        assert!(st.target.is_some(), "engaged");
        (pad, st)
    };
    let scene = |max_range: f32| scene_of(max_range, false);
    // A 16 m weapon: 40 m is beyond 16 + 10.
    let (pad, st) = scene(16.0);
    assert_ne!(pad.ly, 0, "still walking the route: {pad:?}");
    assert_eq!(st.steer, SteerPick::Fwd);
    assert!(st.hold.is_none(), "no position beyond the reach");
    // A 60 m weapon: in reach — it stands on a position where it is.
    let (pad, st) = scene(60.0);
    assert_eq!((pad.lx, pad.ly), (0, 0), "fights from its place: {pad:?}");
    assert_eq!(st.steer, SteerPick::Idle);
    assert_eq!(st.behaviour, crate::ai::Behaviour::Fight);
    assert_eq!(st.fight.mode, crate::ai::FightState::STAND);
    assert!(st.hold.is_some(), "on a position");
    // ...but not against a RIDER (a gunner in his seat, whom a rifle
    // cannot hurt): it fires and walks on.
    let (pad, st) = scene_of(60.0, true);
    assert_ne!(pad.ly, 0, "walks on past a rider: {pad:?}");
    assert!(st.hold.is_none(), "no position against a rider");
}

/// Card UTALK, the trooper's own talk (re-squad-orders.md 5): a BF1 bot
/// says "follow me" (chance 0.3) only on a tick it set out for its post
/// and "move out" on the tick its walk reached it; over 60 bots setting
/// out together about 0.3 of them say it. A BF2-rule sim says neither.
#[test]
fn a_trooper_says_follow_as_it_sets_out_and_move_out_as_it_arrives() {
    use crate::ai::Behaviour;
    use crate::sim::{Call, Event};
    use crate::soldier::GroundRules;
    use crate::unit::{Controller, UnitSpec};
    let run = |rules: GroundRules| {
        let (mut sim, h) = post_scene(true);
        sim.ground_rules = rules;
        let mut rows = Vec::new();
        for _ in 0..300 {
            let was = sim.unit(h).expect("bot").ai.behaviour;
            sim.step(&[PadState::default()]);
            let now = sim.unit(h).expect("bot").ai.behaviour;
            for e in &sim.events {
                if let Event::Call { unit, call } = *e {
                    if unit == h && matches!(call, Call::Follow | Call::MoveOut) {
                        rows.push((was, now, call));
                    }
                }
            }
        }
        rows
    };
    let rows = run(GroundRules::Bf1);
    let moveouts: Vec<_> = rows.iter().filter(|r| r.2 == Call::MoveOut).collect();
    assert_eq!(moveouts.len(), 1, "one arrival: {rows:?}");
    assert_eq!(moveouts[0].0, Behaviour::Travel, "{rows:?}");
    assert!(
        matches!(moveouts[0].1, Behaviour::Capture | Behaviour::Guard),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .filter(|r| r.2 == Call::Follow)
            .all(|r| r.0 != Behaviour::Travel && r.1 == Behaviour::Travel),
        "follow only as it sets out: {rows:?}"
    );
    assert!(run(GroundRules::Bf2).is_empty(), "BF2");
    // The chance, over 60 bots setting out on their first think.
    let (mut sim, _) = l_sim();
    sim.ground_rules = GroundRules::Bf1;
    for k in 0..60u8 {
        let at = Vec3::new(f32::from(k % 10) * 1.5, 0.0, f32::from(k / 10) * 1.5);
        sim.spawn(&UnitSpec {
            controller: Controller::Ai,
            ..UnitSpec::trooper(0, at)
        })
        .expect("spawned");
    }
    let (mut set_out, mut follow) = (0, 0);
    for _ in 0..40 {
        let was: Vec<_> = sim.units.iter().map(|u| u.ai.behaviour).collect();
        sim.step(&[PadState::default()]);
        set_out += sim
            .units
            .iter()
            .zip(&was)
            .filter(|(u, w)| u.ai.behaviour == Behaviour::Travel && **w != Behaviour::Travel)
            .count();
        follow += sim
            .events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::Call {
                        call: Call::Follow,
                        ..
                    }
                )
            })
            .count();
    }
    assert!(set_out >= 60, "every bot set out: {set_out}");
    let share = follow as f32 / set_out as f32;
    assert!((0.18..=0.42).contains(&share), "{follow} of {set_out}");
}

/// Card BSTK: a bot flying its remote droid stands still on purpose (the
/// droid takes its pad). Its walk's progress window does not run, so the
/// stand is no stuck run and nothing the sweep's `stuck_max` counts; the
/// same bot on foot walks off.
#[test]
fn a_bot_flying_its_droid_is_not_stuck() {
    use crate::remote::tests::{Props, BF1_DROID};
    use crate::remote::{Droid, DroidClass, RemoteWeapon};
    use crate::weapon::WeaponClass;
    let scene = |fly: bool| {
        let (mut sim, h) = l_sim();
        if fly {
            let mut w = WeaponClass::bf1_rifle();
            w.remote = Some(Box::new(RemoteWeapon::new(
                &Props(&[("0xc43b77dd", "1")]),
                DroidClass::from_props(&Props(BF1_DROID), false),
                WeaponClass::bf1_rifle(),
            )));
            let wc = sim.add_weapon_class(w);
            let r = sim.weapon_classes[wc].remote.as_deref().expect("remote");
            let d = Droid::new(
                0,
                h,
                0,
                wc,
                r,
                Vec3::new(0.0, 2.0, 0.0),
                Vec3::ZERO,
                0.0,
                false,
            );
            sim.droids.push(d);
        }
        // Under the bot's recall (10 s with no enemy near the droid).
        for _ in 0..240 {
            sim.step(&[PadState::default()]);
        }
        (sim, h)
    };
    let (sim, h) = scene(false);
    let walked = sim.unit(h).expect("alive").soldier.pos.length();
    assert!(walked > 5.0, "on foot it walks: {walked} m");
    let (sim, h) = scene(true);
    assert!(sim.controlled_droid(h).is_some(), "still flying");
    let u = sim.unit(h).expect("alive");
    assert!(u.soldier.pos.length() < 0.5, "the body stood");
    assert_eq!(u.ai.route().map_or(0, |r| r.stuck_run), 0);
    assert_eq!(sim.nav_stats.stuck_max, 0);
    assert_eq!(u.ai.stall.map_or((0, 0), |s| (s.ticks, s.fails)), (0, 0));
}
