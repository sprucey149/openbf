//! The sniper scope (playtest 2026-10-28, BF2 Kamino, the Republic jet
//! trooper's sniper rifle): "the scope just zoomed in, it is supposed to
//! have its own HUD"; "the bullets in scope came from the side or did not
//! show at all, a bot would just die"; "in scope it did not show the
//! health of other bots".
//!
//! 1. Zoomed on a `ZoomFirstPerson` weapon the HUD draws the scope's
//!    `weapon_scope` overlay (`ui::hud_scope`, `analysis/re-zoom.md` §8),
//!    BF2's picture on every map, BF1's too; the weapon panel is off
//!    (`weaponsDisable`), the reticle and the target readout stay; zoomed
//!    out it is all as before.
//! 2. A scoped shot at a bot is a direct hit (its age is not
//!    `core::sim::BLAST_AGE`) and its drawn bolt runs from the scope point,
//!    the shot's own origin on the camera's axis, to the hit on the bot,
//!    whether it strikes in its first update (inside 66 m) or later.
//!
//! Real classes and maps from the bake; each case skips without them.
//! `scope_pictures` (ignored: a GPU) renders the scoped view to
//! `engine/artifacts/lead_tmp/scope/`.

use core::sim::{buttons, Event, PadState};
use core::unit::{Controller, UnitHandle};
use glam::Vec3;

struct Scoped {
    scene: game::assets::Scene,
    walk: game::walk::WalkSim,
    enemy: UnitHandle,
    game: &'static str,
    sides: [&'static str; 2],
    /// Where on the enemy the aim goes, m above his feet (the chest 1.2).
    aim_y: f32,
}

/// `class` (a sniper) on `map`, an idle enemy `dist` m away on open ground
/// level with him: the first lane near a command post with a clear line
/// between their heads. `None` without the bake.
fn scoped(
    map: &str,
    game: &'static str,
    class: &str,
    sides: [&'static str; 2],
    dist: f32,
) -> Option<Scoped> {
    let root = game::assets::baked_root();
    let mut scene = game::assets::load_scene(&root.join(map)).ok()?;
    scene.apply_mode_layer("con");
    let db = game::roster::load_classdb(&root.join("classes"), game, &sides).ok()?;
    let roster = game::roster::ClassRoster::build(&db, class, 1, None).ok()?;
    let mut sim = core::sim::Sim::empty(42);
    sim.ground_rules = core::soldier::GroundRules::for_game(game);
    scene.install_collision(&mut sim);
    let uc = roster.register(&mut sim, &mut Vec::new());
    let mut visual = game::walk::ClassVisual::from_roster(&roster);
    visual.held_hud = roster
        .held
        .iter()
        .map(|h| (h.slot, h.hud.clone()))
        .collect();
    let faction = game::roster::FactionRoster {
        faction: sides[0].into(),
        classes: vec![roster.clone()],
    };
    let t = game::walk::TeamTemplate::from_roster(&faction, &uc, vec![visual]);
    let mut enemy_t = t.clone();
    enemy_t.faction = sides[1].into();
    let layout = game::layout::MapLayout::from_manifest(&scene.manifest);
    let at = layout.cps.first().map_or(Vec3::ZERO, |c| c.pos);
    let mut walk =
        game::walk::WalkSim::with_teams(sim, scene.heightfield(), at, [t, enemy_t.clone()], None);
    // No battlefield edge: the lane search drops the enemy round the posts,
    // some spots outside the map, and the boundary countdown
    // (Sim::tick_boundary) killed him there before a lane was found.
    walk.sim.boundary = core::boundary::Boundary::default();
    let pi = walk.player.index as usize;
    let h = walk
        .sim
        .spawn(&enemy_t.spec(1, at, 0.0, Controller::Idle, 0))
        .unwrap();
    let settle = |walk: &mut game::walk::WalkSim| {
        for _ in 0..40 {
            walk.step_tick(&[PadState::default()]);
        }
    };
    let immune = (
        walk.sim.units[pi].consts.collision_damage_immune,
        walk.sim.unit(h).unwrap().consts.collision_damage_immune,
    );
    let tries = layout.cps.iter().flat_map(|c| {
        [Vec3::new(8.0, 1.0, 8.0), Vec3::new(-8.0, 1.0, -8.0)]
            .into_iter()
            .flat_map(move |off| (0..16).map(move |k| (c.pos + off, k)))
    });
    for (base, k) in tries {
        let a = k as f32 * std::f32::consts::FRAC_PI_8;
        let dir = Vec3::new(a.sin(), 0.0, a.cos());
        // Dropped into place by hand: no landing damage (since the PS2
        // landing rule, each drop of the search hurt and killed the enemy).
        walk.sim.units[pi].consts.collision_damage_immune = true;
        let u = walk.sim.unit_mut(h).unwrap();
        u.consts.collision_damage_immune = true;
        u.soldier.pos = base + dir * dist + Vec3::Y * 0.5;
        u.soldier.vel = Vec3::ZERO;
        settle(&mut walk);
        let e = walk.sim.unit(h).unwrap().soldier.pos;
        let p = &mut walk.sim.units[pi].soldier;
        p.pos = e - dir * dist + Vec3::Y * 0.5;
        p.vel = Vec3::ZERO;
        settle(&mut walk);
        let p = walk.sim.units[pi].soldier.pos;
        let clear = core::perception::los_seat(
            &walk.sim,
            p + Vec3::Y * 1.7,
            e + Vec3::Y * 1.4,
            core::collision::HullFilter::All,
            [None, None],
        );
        if (e.y - p.y).abs() < 1.0 && clear {
            walk.sim.units[pi].consts.collision_damage_immune = immune.0;
            walk.sim.unit_mut(h).unwrap().consts.collision_damage_immune = immune.1;
            let mut s = Scoped {
                scene,
                walk,
                enemy: h,
                game,
                sides,
                aim_y: 1.2,
            };
            aim(&mut s);
            return Some(s);
        }
    }
    panic!("{map}: no open lane of {dist} m near a post");
}

/// Turn the player's aim onto the enemy at `Scoped::aim_y` (his chest).
fn aim(s: &mut Scoped) {
    let w = &mut s.walk;
    let Some(e) = w
        .sim
        .unit(s.enemy)
        .map(|u| u.soldier.pos + Vec3::Y * s.aim_y)
    else {
        return;
    };
    let pi = w.player.index as usize;
    // Twice: the scope point moves with the aim.
    for _ in 0..2 {
        let o = w.sim.units[pi].aim_ray(w.sim.ground_rules, 1).0;
        let d = e - o;
        let me = &mut w.sim.units[pi].soldier;
        me.pitch = d.y.atan2(Vec3::new(d.x, 0.0, d.z).length());
        me.yaw = (-d.x).atan2(-d.z);
    }
}

/// One tick with `buttons` held, aimed at the enemy first.
fn tick(s: &mut Scoped, buttons: u32) {
    aim(s);
    s.walk.step_tick(&[PadState {
        buttons,
        ..Default::default()
    }]);
}

/// Press ZOOM once and let the camera's zoom ease.
fn zoom(s: &mut Scoped) {
    tick(s, buttons::ZOOM);
    for _ in 0..15 {
        tick(s, 0);
    }
}

/// The HUD model as the battle builds it (`main/battle.rs` `hud_model`).
fn model(s: &Scoped, feed: &game::event_feed::EventFeed) -> ui::hud::HudModel {
    let w = &s.walk;
    let me = &w.sim.units[w.player.index as usize];
    let [weapon, weapon2] = game::hud_feed::weapon_rows(w);
    ui::hud::HudModel {
        team_names: s.sides.map(String::from),
        tickets: [150, 150],
        hp: me.health.cur,
        hp_max: me.health.max,
        energy: me.soldier.energy,
        energy_max: me.consts.energy_bar,
        weapon,
        weapon2,
        reticle: Some(
            w.sim
                .reticle_pick
                .first()
                .copied()
                .flatten()
                .map_or(0, |(_, rel)| rel),
        ),
        target: feed.target(&w.sim, 0),
        hit_critical: feed.hit_critical(w.sim.tick),
        hit_body: feed.hit_body(w.sim.tick),
        reticle_y: w.reticle_y(),
        stats: Some(ui::hud::HudStats::default()),
        player_team: me.team,
        scope: game::hud_feed::scope_view(w),
        ..Default::default()
    }
}

fn hud_view() -> Option<game::hud_feed::HudView> {
    let root = game::assets::baked_root();
    if !root.join("common_bf2/hud/1playerhud.ron").is_file() {
        return None;
    }
    game::hud_feed::HudView::load(&root, render::HEADLESS_FORMAT, None).ok()
}

const SIZE: [u32; 2] = [1280, 720];

/// What the HUD draws: the scope's sheet, the weapon panel's ammo count,
/// the reticle, the readout's name and bar.
fn drawn(v: &mut game::hud_feed::HudView, m: &ui::hud::HudModel) -> [bool; 5] {
    for _ in 0..3 {
        v.update(m, 0.5, SIZE);
    }
    [
        v.drawn_sheets().any(|t| t == ui::hud_scope::SHEET),
        v.bounds("player1weapon1ammo").is_some(),
        v.bounds("player1reticule_shape").is_some()
            || v.bounds("player1reticule_outline").is_some(),
        v.bounds("player1targetinfo_classNameNEW").is_some(),
        v.bounds("player1targethealth_fill").is_some(),
    ]
}

/// Case 1, on BF2 and BF1 maps.
#[test]
fn the_scope_overlay_is_up_while_zoomed_and_the_readout_stays() {
    for (map, game, class, sides) in [
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_jettrooper_sniper",
            ["rep", "cis"],
        ),
        ("bf1_tat2", "bf1", "all_inf_marksman", ["all", "imp"]),
    ] {
        let (Some(mut s), Some(mut v)) = (scoped(map, game, class, sides, 40.0), hud_view()) else {
            eprintln!("skip {map}: no bake");
            continue;
        };
        let root = game::assets::baked_root();
        let feed = game::event_feed::EventFeed::for_walk(&root, game, &s.walk);
        for _ in 0..5 {
            tick(&mut s, 0);
        }
        assert_eq!(game::hud_feed::scope_view(&s.walk), None, "{map}: unzoomed");
        let m = model(&s, &feed);
        assert!(m.target.is_some(), "{map}: the reticle picks the enemy");
        assert_eq!(
            drawn(&mut v, &m),
            [false, true, true, true, true],
            "{map} unzoomed: no scope, panel, reticle, readout name and bar"
        );

        // Both zoom steps: the scope, no panel, the reticle and readout.
        for step in [0, 1] {
            zoom(&mut s);
            let me = s.walk.sim.unit(s.walk.player).unwrap();
            assert!(
                me.scoped() && me.zoom.unwrap().step == step,
                "{map}: step {step}"
            );
            let m = model(&s, &feed);
            // BF2's sheet on both games' maps.
            assert_eq!(m.scope, Some(ui::hud_scope::ScopeView), "{map} step {step}");
            assert!(m.target.is_some(), "{map} step {step}: the pick in scope");
            assert_eq!(
                drawn(&mut v, &m),
                [true, false, true, true, true],
                "{map} step {step}: scope, no panel, reticle, readout name and bar"
            );
        }
        // Zoomed out: as before.
        zoom(&mut s);
        assert_eq!(
            game::hud_feed::scope_view(&s.walk),
            None,
            "{map}: zoomed out"
        );
        let m = model(&s, &feed);
        assert_eq!(
            drawn(&mut v, &m),
            [false, true, true, true, true],
            "{map} zoomed out"
        );
    }
}

/// Case 2: fire scoped at the bot; the hit and the drawn line.
fn scoped_shot(map: &str, game: &'static str, class: &str, sides: [&'static str; 2], dist: f32) {
    let Some(mut s) = scoped(map, game, class, sides, dist) else {
        eprintln!("skip {map}: no bake");
        return;
    };
    let root = game::assets::baked_root();
    let mut bolts = game::bolt_vis::BoltVis::new(&root, game);
    zoom(&mut s);
    assert!(s.walk.sim.unit(s.walk.player).unwrap().scoped(), "{map}");
    let mut shot = None;
    let mut hit = None;
    let mut impact = None;
    for k in 0..10 {
        tick(&mut s, if k == 0 { buttons::FIRE } else { 0 });
        bolts.track(&s.walk);
        for e in &s.walk.sim.events {
            match *e {
                Event::Shot { origin, dir, .. } => shot = Some((origin, dir)),
                Event::Hit { victim, age, .. } if victim == s.enemy => hit = Some((age, k)),
                Event::Impact {
                    pos,
                    surface: core::impact::Surface::Soldier,
                    ..
                } => impact = Some(pos),
                _ => {}
            }
        }
        if hit.is_some() {
            break;
        }
    }
    let (origin, dir) = shot.expect("the rifle fired");
    let (age, at) = hit.expect("the shot hit the bot");
    let impact = impact.expect("the impact on the bot");
    let me = s.walk.sim.unit(s.walk.player).unwrap();
    let scope_point = me.scope_point(s.walk.sim.ground_rules);
    assert!(
        origin.distance(scope_point) < 1e-3,
        "{map}: the shot leaves the scope point"
    );
    assert!(
        age >= 0.0 && age != core::sim::BLAST_AGE,
        "{map}: a direct hit, age {age}"
    );
    println!("{map} at {dist} m: struck at age {age:.3} s on tick {at}");
    // The drawn line: from the shot's origin to the impact on the bot.
    let lines = bolts.lines();
    assert!(
        lines
            .iter()
            .any(|&(a, b)| a.distance(origin) < 1e-3 && b.distance(impact) < 1e-3),
        "{map}: a line from {origin} to {impact}, drawn {lines:?}"
    );
    // On the camera's axis: the eye looks down the line.
    let cam = s.walk.camera();
    let off = (origin - cam.position).cross(dir).length();
    assert!(off < 1e-2, "{map}: the line is {off} m off the eye");
}

/// A first-update hit (2000 m/s: inside 66.7 m), on Kamino.
#[test]
fn a_scoped_shot_inside_one_update_is_direct_and_drawn_from_the_scope() {
    scoped_shot(
        "bf2_kam1",
        "bf2",
        "rep_inf_ep2_jettrooper_sniper",
        ["rep", "cis"],
        40.0,
    );
}

/// A hit on the second update, and BF1's marksman.
#[test]
fn a_longer_scoped_shot_is_drawn_to_the_bot_too() {
    scoped_shot(
        "bf2_nab2",
        "bf2",
        "rep_inf_ep2_jettrooper_sniper",
        ["rep", "cis"],
        80.0,
    );
    scoped_shot("bf1_tat2", "bf1", "all_inf_marksman", ["all", "imp"], 40.0);
}

/// The height above the enemy's feet whose ray from the player's aim point
/// meets his head prim, the middle of that span (the prims face him any
/// way he stands).
fn head_y(s: &mut Scoped) -> f32 {
    let w = &s.walk;
    let o = w.sim.units[w.player.index as usize]
        .aim_ray(w.sim.ground_rules, 1)
        .0;
    let e = w.sim.unit(s.enemy).unwrap();
    let prims = e.bolt_prims();
    let head: Vec<f32> = (100..=200)
        .map(|k| k as f32 * 0.01)
        .filter(|&y| {
            let d = (e.soldier.pos + Vec3::Y * y - o).normalize();
            prims
                .hit(o, d, 500.0)
                .is_some_and(|(_, z)| z == core::unit::HitZone::Head)
        })
        .collect();
    assert!(!head.is_empty(), "no ray meets the head");
    (head[0] + head[head.len() - 1]) * 0.5
}

/// The width of the element's drawn box, 0 when it drew nothing.
fn width(v: &game::hud_feed::HudView, name: &str) -> f32 {
    v.bounds(name).map_or(0.0, |b| b[2] - b[0])
}

/// Hitmark (the maintainer 2026-10-28, `analysis/re-target-hud.md` §12): the
/// player's sniper-rifle headshot raises `Event::CriticalHit` and the HUD
/// draws BF2's `hud_main_reticule_criticalhit` over the crosshair, scoped
/// (over the scope picture) and not; a body shot raises none and draws no
/// mark, and the target readout's bar drops with it. BF2 Kamino's jet
/// trooper sniper and BF1 Tatooine's marksman, at 40 m; the enemy has 2000
/// health so neither shot kills him.
#[test]
fn a_sniper_headshot_shows_the_critical_mark_and_a_body_shot_does_not() {
    let dt = 1.0 / 30.0;
    for (map, game, class, sides) in [
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_jettrooper_sniper",
            ["rep", "cis"],
        ),
        ("bf1_tat2", "bf1", "all_inf_marksman", ["all", "imp"]),
    ] {
        for in_scope in [false, true] {
            for head in [false, true] {
                let what = format!(
                    "{map} {} {}",
                    if in_scope { "scoped" } else { "unscoped" },
                    if head { "head" } else { "body" }
                );
                let (Some(mut s), Some(mut v)) =
                    (scoped(map, game, class, sides, 40.0), hud_view())
                else {
                    eprintln!("skip {map}: no bake");
                    return;
                };
                let e = s.walk.sim.unit_mut(s.enemy).unwrap();
                (e.health.max, e.health.cur) = (2000.0, 2000.0);
                let root = game::assets::baked_root();
                let mut feed = game::event_feed::EventFeed::for_walk(&root, game, &s.walk);
                if in_scope {
                    zoom(&mut s);
                }
                if head {
                    s.aim_y = head_y(&mut s);
                }
                for _ in 0..3 {
                    tick(&mut s, 0);
                    feed.tick(&s.walk.sim, s.walk.player);
                }
                let before = model(&s, &feed);
                assert_eq!(before.scope.is_some(), in_scope, "{what}");
                for _ in 0..3 {
                    v.update(&before, dt, SIZE);
                }
                let frac0 = before.target.as_ref().expect("picked").health_fraction;
                let w0 = width(&v, "player1targethealth_fill");
                assert!(w0 > 0.0, "{what}: the bar is drawn");
                assert_eq!(v.bounds("player1reticule_criticalhit"), None, "{what}");

                let (mut hit, mut critical) = (false, false);
                for k in 0..10 {
                    tick(&mut s, if k == 0 { buttons::FIRE } else { 0 });
                    feed.tick(&s.walk.sim, s.walk.player);
                    for e in &s.walk.sim.events {
                        match *e {
                            Event::Hit { victim, .. } if victim == s.enemy => hit = true,
                            Event::CriticalHit { victim, .. }
                                if victim == core::projectile::Target::Unit(s.enemy) =>
                            {
                                critical = true
                            }
                            _ => {}
                        }
                    }
                    if hit {
                        break;
                    }
                }
                assert!(hit, "{what}: the shot hit");
                assert_eq!(critical, head, "{what}: the critical-hit event");
                let m = model(&s, &feed);
                assert_eq!(
                    m.hit_critical,
                    head.then_some(ui::hud::target_color::ENEMY),
                    "{what}: the model's mark"
                );
                for _ in 0..2 {
                    v.update(&m, dt, SIZE);
                }
                assert_eq!(
                    v.bounds("player1reticule_criticalhit").is_some(),
                    head,
                    "{what}: the mark drawn"
                );
                assert_eq!(
                    v.drawn_sheets().any(|t| t == ui::hud_scope::SHEET),
                    in_scope,
                    "{what}"
                );
                // The readout: the name stays, the bar drops at once.
                let frac1 = m.target.as_ref().expect("still picked").health_fraction;
                assert!(frac1 < frac0, "{what}: {frac0} -> {frac1}");
                assert!(
                    v.bounds("player1targetinfo_classNameNEW").is_some(),
                    "{what}"
                );
                let w1 = width(&v, "player1targethealth_fill");
                assert!(w1 < w0, "{what}: the bar {w0} -> {w1} px");
                println!("{what}: health {frac0} -> {frac1}, bar {w0:.1} -> {w1:.1} px");
            }
        }
    }
}

#[test]
#[ignore = "owned maps, award kit and headless GPU"]
fn scoped_beam_rifle_draws_a_visible_shot() {
    let root = game::assets::baked_root();
    let mut s = scoped("bf1_tat2", "bf1", "all_inf_marksman", ["all", "imp"], 40.0)
        .expect("owned BF1 map and lane");
    s.walk.sim.cheats.all_awards = true;
    tick(&mut s, 0);
    let player = s.walk.player;
    let weapon = s.walk.sim.unit(player).unwrap().weapon_class;
    assert_eq!(
        s.walk.sim.weapon_classes[weapon].name,
        "all_weap_award_sniper_rifle"
    );
    zoom(&mut s);
    assert!(s.walk.sim.unit(player).unwrap().scoped());
    tick(&mut s, buttons::FIRE);
    assert!(s.walk.sim.events.iter().any(|e| {
        matches!(e, Event::Hit { shooter, victim, .. } if *shooter == player && *victim == s.enemy)
    }));
    assert!(s.walk.sim.beams.iter().any(|b| b.shooter.owner == player));

    let mut r = render::Renderer::new_headless(SIZE[0], SIZE[1]).expect("headless renderer");
    let gpu = game::viewer::upload_scene(&mut r, &s.scene).expect("upload");
    let mut vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &s.scene, &s.walk);
    vis.update(&s.walk, core::TICK_DT);
    let mut bolts = game::bolt_vis::BoltVis::new(&root, s.game);
    bolts.set_fire_points(vis.fire_points(&s.walk));
    let cam = s.walk.camera();
    let feed = game::event_feed::EventFeed::for_walk(&root, s.game, &s.walk);
    let mut hud = game::hud_feed::HudView::for_renderer(&root, &r).expect("owned scope HUD");
    let model = model(&s, &feed);
    assert!(model.scope.is_some());
    hud.update(&model, 1.0, SIZE);
    let mut render = |r: &mut render::Renderer| {
        r.render_frame(
            &cam,
            &gpu.draws,
            &[],
            gpu.clear,
            Some(&mut |dev, q, enc, view, size| hud.paint(dev, q, enc, view, size)),
        )
        .unwrap();
        r.capture_rgba().unwrap().0
    };
    let before = render(&mut r);
    bolts.submit(&mut r, &s.walk, cam.position, &[]);
    let after = render(&mut r);
    let pixels = before
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.as_chunks::<4>().0)
        .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > 12))
        .count();
    println!("Beam Rifle visibly changed {pixels} pixels");
    assert!(pixels > 100, "scoped beam should occupy a visible streak");
}
