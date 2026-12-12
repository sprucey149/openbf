//! Issue #173 item 2 (playtest): "aiming down sights while prone, then
//! standing up while still zoomed, draws wrongly". `ads_prone_pictures`
//! (ignored: a GPU and the bake; `scripts/gpu_tests.sh --game ads_prone`)
//! drives real classes on BF2 Kamino and BF1 Tatooine through prone, zoom
//! and a stand while zoomed: a scoped rifle, a plain rifle in third person
//! and in first person, and unzoomed controls. It writes the frames across
//! the get-up to `engine/artifacts/lead_tmp/ads_prone/` (the scene, the
//! soldiers, the first-person arms and the HUD as the window draws them),
//! each with a `_side` witness view of the body, and prints each frame's
//! camera, stance and lock. `ADS_PRONE_ONLY=<game>_<tag>` picks cases.
//!
//! The zoom survives the stand (no stance change is among its cancels,
//! `analysis/re-zoom.md` §4), so it is asserted here.

use core::sim::{buttons, PadState};
use glam::Vec3;

struct Case {
    map: &'static str,
    game: &'static str,
    class: &'static str,
    sides: [&'static str; 2],
    first_person: bool,
    tag: &'static str,
}

fn walk_for(c: &Case) -> Option<(game::assets::Scene, game::walk::WalkSim)> {
    let root = game::assets::baked_root();
    let mut scene = game::assets::load_scene(&root.join(c.map)).ok()?;
    scene.apply_mode_layer("con");
    let db = game::roster::load_classdb(&root.join("classes"), c.game, &c.sides).ok()?;
    let roster = game::roster::ClassRoster::build(&db, c.class, 1, None).ok()?;
    let mut sim = core::sim::Sim::empty(42);
    sim.ground_rules = core::soldier::GroundRules::for_game(c.game);
    scene.install_collision(&mut sim);
    let uc = roster.register(&mut sim, &mut Vec::new());
    let mut visual = game::walk::ClassVisual::from_roster(&roster);
    visual.held_hud = roster
        .held
        .iter()
        .map(|h| (h.slot, h.hud.clone()))
        .collect();
    let faction = game::roster::FactionRoster {
        faction: c.sides[0].into(),
        classes: vec![roster.clone()],
    };
    let t = game::walk::TeamTemplate::from_roster(&faction, &uc, vec![visual]);
    let mut enemy_t = t.clone();
    enemy_t.faction = c.sides[1].into();
    let layout = game::layout::MapLayout::from_manifest(&scene.manifest);
    let at = layout.cps.first().map_or(Vec3::ZERO, |p| p.pos) + Vec3::new(8.0, 1.0, 8.0);
    let mut walk =
        game::walk::WalkSim::with_teams(sim, scene.heightfield(), at, [t, enemy_t], None);
    let pi = walk.player.index as usize;
    walk.sim.units[pi].first_person = c.first_person;
    walk.sim.units[pi].soldier.pitch = -0.05;
    Some((scene, walk))
}

/// The HUD model as the battle builds it (`main/battle.rs` `hud_model`).
fn model(
    w: &game::walk::WalkSim,
    feed: &game::event_feed::EventFeed,
    sides: [&str; 2],
) -> ui::hud::HudModel {
    let me = &w.sim.units[w.player.index as usize];
    let [weapon, weapon2] = game::hud_feed::weapon_rows(w);
    ui::hud::HudModel {
        team_names: sides.map(String::from),
        tickets: [150, 150],
        hp: me.health.cur,
        hp_max: me.health.max,
        energy: me.soldier.energy,
        energy_max: me.consts.energy_bar,
        weapon,
        weapon2,
        reticle: Some(game::hud_feed::reticle_relation(&w.sim, 0)),
        target: feed.target(&w.sim, 0),
        reticle_y: w.reticle_y(),
        stats: Some(ui::hud::HudStats::default()),
        player_team: me.team,
        scope: game::hud_feed::scope_view(w),
        ..Default::default()
    }
}

#[test]
#[ignore = "requires a GPU adapter + the baked maps"]
fn ads_prone_pictures() {
    const SIZE: [u32; 2] = [960, 540];
    let root = game::assets::baked_root();
    let out = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../artifacts/lead_tmp/ads_prone"
    ));
    std::fs::create_dir_all(&out).unwrap();
    let only = std::env::var("ADS_PRONE_ONLY").ok();
    let cases = [
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_jettrooper_sniper",
            ["rep", "cis"],
            false,
            "scope",
        ),
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_rifleman",
            ["rep", "cis"],
            false,
            "rifle_tp",
        ),
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_rifleman",
            ["rep", "cis"],
            true,
            "rifle_fp",
        ),
        (
            "bf1_tat2",
            "bf1",
            "all_inf_marksman",
            ["all", "imp"],
            false,
            "scope",
        ),
        (
            "bf1_tat2",
            "bf1",
            "all_inf_soldier",
            ["all", "imp"],
            false,
            "rifle_tp",
        ),
        (
            "bf1_tat2",
            "bf1",
            "all_inf_soldier",
            ["all", "imp"],
            true,
            "rifle_fp",
        ),
        // Controls: the same get-up with no zoom.
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_rifleman",
            ["rep", "cis"],
            false,
            "nozoom_tp",
        ),
        (
            "bf1_tat2",
            "bf1",
            "all_inf_soldier",
            ["all", "imp"],
            false,
            "nozoom_tp",
        ),
        (
            "bf2_kam1",
            "bf2",
            "rep_inf_ep2_rifleman",
            ["rep", "cis"],
            true,
            "nozoom_fp",
        ),
    ]
    .map(|(map, game, class, sides, first_person, tag)| Case {
        map,
        game,
        class,
        sides,
        first_person,
        tag,
    });
    for c in cases.iter().filter(|c| {
        only.as_deref()
            .is_none_or(|o| format!("{}_{}", c.game, c.tag).contains(o))
    }) {
        let (scene, mut walk) = walk_for(c).expect("bake");
        let mut r = render::Renderer::new_headless(SIZE[0], SIZE[1]).expect("headless renderer");
        let gpu = game::viewer::upload_scene(&mut r, &scene).expect("upload");
        let mut hud = game::hud_feed::HudView::for_renderer(&root, &r).expect("the BF2 HUD bake");
        let mut vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
        let mut feed = game::event_feed::EventFeed::for_walk(&root, c.game, &walk);
        let pi = walk.player.index as usize;
        // FIRST_PERSON is a held view bit (`Sim::step`).
        let hold = if c.first_person {
            buttons::FIRST_PERSON
        } else {
            0
        };
        let step = |walk: &mut game::walk::WalkSim,
                    vis: &mut game::soldier_vis::SoldierVisuals,
                    b: u32| {
            walk.step_tick(&[PadState {
                buttons: b | hold,
                ..Default::default()
            }]);
            vis.update(walk, core::TICK_DT);
        };
        let mut picture = |walk: &game::walk::WalkSim,
                           vis: &mut game::soldier_vis::SoldierVisuals,
                           r: &mut render::Renderer,
                           name: &str| {
            feed.tick(&walk.sim, walk.player);
            let m = model(walk, &feed, c.sides);
            hud.update(&m, 0.0, SIZE);
            hud.update(&m, 1.0, SIZE);
            let cam = walk.camera();
            let mut draws = gpu.view_draws(&walk.sim, walk.player);
            vis.prepare_view(walk, &cam, SIZE[0] as f32 / SIZE[1] as f32);
            let mut skinned = vis.draws(walk);
            draws.extend(vis.weapon_draws(walk));
            let (arms, gun) = vis.first_person_draws(walk, &cam);
            let fp = arms.len() + gun.len();
            skinned.extend(arms);
            draws.extend(gun);
            r.render_frame(
                &cam,
                &draws,
                &skinned,
                gpu.clear,
                Some(&mut |dev, q, enc, view, size| hud.paint(dev, q, enc, view, size)),
            )
            .expect("render");
            let (rgba, w, h) = r.capture_rgba().expect("capture");
            let png = render::encode_png_rgb(&rgba, w, h).expect("png");
            let path = out.join(format!("{}_{}_{name}.png", c.game, c.tag));
            std::fs::write(&path, png).unwrap();
            let u = &walk.sim.units[pi];
            let feet = u.soldier.pos;
            // A witness 4 m to the soldier's right, looking at him: where the
            // body is while the view above is drawn.
            let (sy, cy) = u.soldier.yaw.sin_cos();
            let right = Vec3::new(cy, 0.0, -sy);
            let wpos = feet + right * 4.0 + Vec3::Y * 1.1;
            let look = feet + Vec3::Y * 0.9 - wpos;
            let witness = render::Camera {
                position: wpos,
                yaw: (-look.x).atan2(-look.z),
                pitch: look.y.atan2(Vec3::new(look.x, 0.0, look.z).length()),
                fov_y: 60f32.to_radians(),
                ..cam
            };
            let mut wdraws = gpu.view_draws(&walk.sim, walk.player);
            vis.prepare_view(walk, &witness, SIZE[0] as f32 / SIZE[1] as f32);
            let wskinned = vis.draws(walk);
            wdraws.extend(vis.weapon_draws(walk));
            r.render_frame(&witness, &wdraws, &wskinned, gpu.clear, None)
                .expect("render");
            let (rgba, w, h) = r.capture_rgba().expect("capture");
            let png = render::encode_png_rgb(&rgba, w, h).expect("png");
            std::fs::write(
                out.join(format!("{}_{}_{name}_side.png", c.game, c.tag)),
                png,
            )
            .unwrap();
            println!(
                "{} t={} stance={:?} lock={:.2} hard={} zoom={:?} eye_view={} body_hidden={} fp_draws={} cam_y_above_feet={:.3} cam_back={:.3} fov={:.1} zoom_s={:.2}",
                path.display(),
                walk.sim.tick,
                u.soldier.stance,
                u.soldier.lock_timer,
                u.soldier.lock_hard,
                u.zoom.map(|z| (z.value, z.scope)),
                u.eye_view(),
                walk.player_body_hidden(),
                fp,
                cam.position.y - feet.y,
                Vec3::new(cam.position.x - feet.x, 0.0, cam.position.z - feet.z).length(),
                cam.fov_y.to_degrees(),
                walk.zoom_s,
            );
        };
        for _ in 0..40 {
            step(&mut walk, &mut vis, 0);
        }
        picture(&walk, &mut vis, &mut r, "0_stand");
        // Stationary stance taps: stand -> crouch, then the double tap's
        // second press -> prone.
        step(&mut walk, &mut vis, buttons::ROLL_STANCE);
        for _ in 0..3 {
            step(&mut walk, &mut vis, 0);
        }
        step(&mut walk, &mut vis, buttons::ROLL_STANCE);
        for _ in 0..90 {
            step(&mut walk, &mut vis, 0);
        }
        picture(&walk, &mut vis, &mut r, "1_prone");
        let zoom = if c.tag.starts_with("nozoom") {
            0
        } else {
            buttons::ZOOM
        };
        step(&mut walk, &mut vis, zoom);
        for _ in 0..30 {
            step(&mut walk, &mut vis, 0);
        }
        picture(&walk, &mut vis, &mut r, "2_prone_zoom");
        step(&mut walk, &mut vis, buttons::ROLL_STANCE);
        let mut k = 1;
        for shot in [0, 2, 5, 10, 15, 20, 30, 45, 60, 90] {
            while k < shot {
                step(&mut walk, &mut vis, 0);
                k += 1;
            }
            picture(&walk, &mut vis, &mut r, &format!("3_getup_{shot:02}"));
        }
        let me = &walk.sim.units[pi];
        assert_eq!(me.soldier.stance, core::soldier::Stance::Stand);
        assert_eq!(me.zoom.is_some(), zoom != 0, "{}_{}", c.game, c.tag);
    }
}
