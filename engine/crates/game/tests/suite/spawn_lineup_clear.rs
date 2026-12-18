//! The class screen's real soldiers against its panel: every class of both
//! teams in front, still and through a slide, at each aspect and under both
//! cameras, drawn alone on black; no lit pixel may reach the panel's left edge
//! or the window's. BF1 and BF2 rosters, droidekas and heroes included.
//!
//! `capture_the_class_screen` paints the real page over the mission's first
//! camera shot at each aspect, for a person to look at:
//!   SPAWN_CAPTURE_OUT=<dir> cargo test -p game --test suite capture_the_class_screen -- --ignored

use game::spawn_preview::Preview;
use game::walk::{ClassVisual, TeamTemplate, WalkSim};
use glam::Vec3;
use render::{Camera, Renderer};
use std::path::Path;
use ui::spawn_draw::SpawnPage;

fn fixture(root: &Path, map: &str) -> (WalkSim, game::assets::Scene, game::mission::MissionDef) {
    let space = map.starts_with("bf2_spa");
    let mode = if space { "ass" } else { "con" };
    let (scene, _) = game::assets::load_battle_scene(&root.join(map), mode).unwrap();
    let missions = root.parent().unwrap().join("missions");
    let mission = [format!("{map}_{mode}_cw.ron"), format!("{map}_{mode}.ron")]
        .into_iter()
        .map(|f| missions.join(f))
        .find(|p| p.exists())
        .and_then(|p| game::mission::MissionDef::load(&p).ok())
        .unwrap();
    let (mut rosters, _) = game::roster::FactionRoster::pair(
        &root.join("classes"),
        &map[..3],
        [
            mission.teams[0].faction.as_str(),
            mission.teams[1].faction.as_str(),
        ],
        Some(&mission),
    )
    .unwrap();
    game::droideka::install(&mut rosters, &scene.dir, &map[..3]);
    let mut heroes = [None; 2];
    for (t, roster) in rosters.iter_mut().enumerate() {
        heroes[t] = game::heroes::append(roster, &root.join("classes"), Some(&mission), t);
    }
    let mut sim = core::sim::Sim::empty(42);
    let mut names = Vec::new();
    let mut team = 0;
    let teams = rosters.map(|roster| {
        let classes: Vec<_> = roster
            .classes
            .iter()
            .map(|c| c.register(&mut sim, &mut names))
            .collect();
        let visuals = roster
            .classes
            .iter()
            .map(ClassVisual::from_roster)
            .collect();
        let template = TeamTemplate::from_roster(&roster, &classes[0], visuals);
        sim.classes[team] = classes;
        team += 1;
        template
    });
    game::heroes::install(&mut sim, heroes);
    let walk = WalkSim::with_teams(sim, scene.heightfield(), Vec3::ZERO, teams, None);
    (walk, scene, mission)
}

#[test]
#[ignore = "owned Space Felucia models and headless GPU"]
fn republic_preview_is_stable_at_the_space_felucia_camera() {
    let root = std::env::var_os("SPAWN_PREVIEW_ASSETS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(game::assets::baked_root);
    let (walk, scene, mission) = fixture(&root, "bf2_spa7");
    let mut r = Renderer::new_headless(1920, 1126).unwrap();
    r.cull = true;
    let vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
    assert_eq!(walk.teams[0].faction, "rep");
    assert_eq!(walk.teams[0].classes.len(), 2);
    let camera = mission.camera_shots()[3].camera();
    let centered = Camera {
        position: Vec3::ZERO,
        ..camera
    };
    for class in 0..2 {
        let page = page(0, class, 2);
        let mut render = |camera: &Camera| {
            let (body, weapons) = Preview::default().draws_live(
                &mut r,
                &vis,
                Some(&page),
                camera,
                0.0,
                |_, _, _, _, _| None,
            );
            assert!(!body.is_empty() && !weapons.is_empty());
            r.render_frame(camera, &weapons, &body, [0.0, 0.0, 0.0, 1.0], None)
                .unwrap();
            r.capture_rgba().unwrap().0
        };
        let near = render(&centered);
        let far = render(&camera);
        assert!(
            near.as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3] != [0; 3])
                .count()
                > 1000
        );
        let changed = near
            .as_chunks::<4>()
            .0
            .iter()
            .zip(far.as_chunks::<4>().0)
            .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(a, b)| a.abs_diff(*b) > 8))
            .count();
        println!("Republic class {class}: {changed} changed pixels from camera translation");
        assert_eq!(changed, 0, "the same close model and pose should be stable");
    }
}

fn page(team: usize, class: usize, n: usize) -> SpawnPage {
    SpawnPage::Class {
        title: String::new(),
        lines: Vec::new(),
        back: String::new(),
        accept: String::new(),
        team: team as u8,
        class,
        classes: (0..n as u8).collect(),
        refused: 0,
    }
}

/// A class screen opens on every death: its outlines are measured at load, not
/// on its first frame (27 to 71 ms a team when they were, on the baked maps).
#[test]
#[ignore = "requires a GPU adapter and the baked BF2 maps"]
fn the_class_screen_does_not_measure_on_opening() {
    let root = game::assets::baked_root();
    let (walk, scene, _) = fixture(&root, "bf2_kas2");
    let mut r = Renderer::new_headless(640, 360).unwrap();
    let vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
    for team in 0..2u8 {
        let start = std::time::Instant::now();
        let some = (0..walk.sim.classes[usize::from(team)].len() as u8)
            .filter(|&c| vis.still_outline(team, c).is_some())
            .count();
        assert!(some > 0, "team {team} has soldiers");
        let took = start.elapsed().as_secs_f32() * 1e3;
        assert!(took < 5.0, "team {team}: {took} ms");
    }
}

/// The lit pixels' least and most x.
fn lit_span(rgba: &[u8], w: u32) -> Option<(u32, u32)> {
    let mut out: Option<(u32, u32)> = None;
    for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        if px[0] | px[1] | px[2] > 4 {
            let x = i as u32 % w;
            out = Some(out.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
        }
    }
    out
}

#[test]
#[ignore = "requires a GPU adapter and the baked BF1/BF2 maps"]
fn the_real_line_up_stays_clear_of_the_panel() {
    let root = game::assets::baked_root();
    let shot = 2.0 * core::fmath::atan2(0.34131, 1.0);
    let mut worst = 0.0f32;
    for map in ["bf1_bes1", "bf1_nab1", "bf2_kam1", "bf2_nab2", "bf2_kas2"] {
        let (walk, scene, _) = fixture(&root, map);
        for (w, h) in [(480, 360), (640, 360), (720, 368), (840, 360)] {
            let mut r = Renderer::new_headless(w, h).unwrap();
            let vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
            let mut dekas = game::viewer::DroidekaVisuals::load(&mut r, &scene, &root, &walk);
            let panel = ui::spawn_draw::window_point(
                [ui::spawn_draw::CLASS_BOX[0], 0.0],
                [w as f32, h as f32],
            )[0];
            for fov_y in [shot, walk.fov_y()] {
                let cam = Camera {
                    fov_y,
                    ..Default::default()
                };
                for team in 0..2 {
                    let n = walk.sim.classes[team].len();
                    for pick in 0..n {
                        let mut preview = Preview::default();
                        // Still, then a quarter and a half of the way to the next.
                        for (class, dt) in [
                            (pick, 0.0),
                            ((pick + 1) % n, 0.083),
                            ((pick + 1) % n, 0.083),
                        ] {
                            let p = page(team, class, n);
                            let (body, models) = preview.draws_live(
                                &mut r,
                                &vis,
                                Some(&p),
                                &cam,
                                dt,
                                |r, t, c, model, dt| {
                                    let d = walk
                                        .sim
                                        .classes
                                        .get(usize::from(t))?
                                        .get(usize::from(c))?
                                        .droideka
                                        .as_deref()?;
                                    Some(dekas.preview_draws(r, t, c, d, model, dt))
                                },
                            );
                            r.render_frame(&cam, &models, &body, [0.0, 0.0, 0.0, 1.0], None)
                                .unwrap();
                            let (rgba, _, _) = r.capture_rgba().unwrap();
                            let (lo, hi) = lit_span(&rgba, w).expect("soldiers drawn");
                            let name = &walk.teams[team].classes[pick].name;
                            assert!(
                                (hi as f32) < panel,
                                "{map} {w}x{h} fov {fov_y} {name}: lit to {hi}, panel at {panel}"
                            );
                            assert!(lo > 0, "{map} {w}x{h} fov {fov_y} {name}: off the left");
                            worst = worst.max(hi as f32 / panel);
                        }
                    }
                }
            }
        }
    }
    println!("nearest the panel: {worst:.3} of its left edge");
}

/// The maintainer's playtest: on the Death Star's third camera shot the eye stands an
/// arm's length from a wall, and the class screen showed one foot of the
/// line-up. The PS2 draws its UI models over the level: every shot of the map
/// must show the soldiers it shows on black. Kashyyyk is the control.
/// `SPAWN_CAPTURE_OUT=<dir>` also writes each frame with the class page.
#[test]
#[ignore = "requires a GPU adapter and the baked BF2 maps"]
fn the_line_up_stands_in_front_of_every_camera_shot() {
    let root = game::assets::baked_root();
    let out = std::env::var_os("SPAWN_CAPTURE_OUT").map(std::path::PathBuf::from);
    let size = [1920u32, 1080];
    let mut failures = Vec::new();
    // `SPAWN_SHOT_MAPS=a,b`: other maps.
    let maps = std::env::var("SPAWN_SHOT_MAPS").unwrap_or("bf2_dea1,bf2_kas2".into());
    for map in maps.split(',') {
        let (walk, scene, mission) = fixture(&root, map);
        let mut r = Renderer::new_headless(size[0], size[1]).unwrap();
        r.cull = true;
        let gpu = game::viewer::upload_scene(&mut r, &scene).unwrap();
        let vis = game::soldier_vis::SoldierVisuals::for_walk(&mut r, &root, &scene, &walk);
        let mut tree = out
            .as_ref()
            .map(|_| game::hud_feed::HudView::for_renderer(&root, &r).expect("the BF2 HUD bake"));
        let n = walk.sim.classes[0].len();
        let page = SpawnPage::Class {
            title: "Clone Trooper".into(),
            lines: vec!["Unit Count: 7".into()],
            back: "Back".into(),
            accept: "Select Character".into(),
            team: 0,
            class: 0,
            classes: (0..n as u8).collect(),
            refused: 0,
        };
        // Every tier: High and Ultra read the depth again for ambient occlusion.
        let shots = mission.camera_shots();
        for (tier, (s, shot)) in game::graphics_tier::GraphicsTier::ALL
            .into_iter()
            .flat_map(|t| shots.iter().enumerate().map(move |s| (t, s)))
        {
            let table = game::graphics_tier::table();
            r.set_look(&table.look(tier, game::graphics_tier::Overrides::of(tier), 0));
            let map = format!("{map} {}", tier.name());
            let cam = shot.camera();
            let (body, weapons) = Preview::default().draws_live(
                &mut r,
                &vis,
                Some(&page),
                &cam,
                0.0,
                |_, _, _, _, _| None,
            );
            let frame = |r: &mut Renderer, world: bool, soldiers: bool| {
                let mut draws = if world { gpu.draws.clone() } else { Vec::new() };
                let clear = if world {
                    gpu.clear
                } else {
                    [0.0, 0.0, 0.0, 1.0]
                };
                let skinned = if soldiers { body.clone() } else { Vec::new() };
                if soldiers {
                    draws.extend(weapons.iter().cloned());
                }
                r.render_frame(&cam, &draws, &skinned, clear, None).unwrap();
                r.capture_rgba().unwrap().0
            };
            // The sky is drawn without the level: his pixels are the ones he
            // changes there.
            let sky = frame(&mut r, false, false);
            let alone = frame(&mut r, false, true);
            let level = frame(&mut r, true, false);
            let both = frame(&mut r, true, true);
            let moved = |a: &[u8], b: &[u8], i: usize, by: u8| {
                (0..3).any(|k| a[i * 4 + k].abs_diff(b[i * 4 + k]) > by)
            };
            let lit: Vec<usize> = (0..alone.len() / 4)
                .filter(|&i| moved(&sky, &alone, i, 40))
                .collect();
            let shown = lit.iter().filter(|&&i| moved(&level, &both, i, 8)).count();
            let share = shown as f32 / lit.len().max(1) as f32;
            println!(
                "{map} shot {s}: {shown} of {} soldier pixels shown ({share:.3})",
                lit.len()
            );
            if lit.len() < 20_000 || share < 0.75 {
                failures.push(format!("{map} shot {s}: {shown} of {} shown", lit.len()));
            }
            if let (Some(dir), Some(tree)) = (&out, tree.as_mut()) {
                let model = ui::hud::HudModel {
                    dead: true,
                    spawn: Some(page.clone()),
                    team_names: ["rep".into(), "cis".into()],
                    ..Default::default()
                };
                tree.update(&model, 0.0, size);
                let mut draws = gpu.draws.clone();
                draws.extend(weapons.iter().cloned());
                r.render_frame(
                    &cam,
                    &draws,
                    &body,
                    gpu.clear,
                    Some(&mut |dev, q, enc, view, size| tree.paint(dev, q, enc, view, size)),
                )
                .unwrap();
                let (px, w, h) = r.capture_rgba().unwrap();
                std::fs::create_dir_all(dir).unwrap();
                image::RgbaImage::from_raw(w, h, px)
                    .unwrap()
                    .save(dir.join(format!("{}_shot{s}_class.png", map.replace(' ', "_"))))
                    .unwrap();
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
