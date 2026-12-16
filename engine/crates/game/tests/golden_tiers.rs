//! Issue #198: render goldens for the graphics tiers other than Medium.
//!
//! The other golden groups draw Medium, the default tier. This one draws Low,
//! High and Ultra at three vantages (a BF2 day map, a BF1 snow map and a space
//! map), so a later tier step shows exactly which tier pictures it moves:
//! `engine/goldens/tiers/<vantage>_<tier>.png`, one map panel each.
//!
//! Each look is `graphics_tier::table().look(tier, Overrides::of(tier), 0)`,
//! the look the game draws for that tier with no override and no governor
//! step. The scene uploads once per vantage and each tier applies its look
//! on top, as the Graphics page does when the player changes tier.
//!
//! Medium is drawn too but not saved. Before anything is written or
//! compared, the test checks that the tier table gives each tier a
//! different look from the one below it, then checks the frames (Low and
//! Medium, Medium and High, High and Ultra): two tiers whose drawn looks
//! differ must draw different bytes, so a tier that silently drew as its
//! neighbour fails. The drawn look is what this adapter can do: one with no
//! anisotropic filtering draws High as Medium, and that pair is skipped.
//!
//! Compared exactly in RGB (common::compare_golden_exact), not with the
//! shared tolerance: the PNGs stay local to the machine that wrote them, two
//! runs on one adapter draw the same bytes, and the steps between tiers
//! (8x against 16x anisotropy) are far below the shared tolerance. A golden
//! written on another adapter (the NVIDIA card gone, wgpu on the iGPU)
//! fails everywhere; regenerate on the adapter the check runs on.
//!
//! Ignored by default (needs a GPU adapter + baked assets):
//!   cargo test -p game --test golden_tiers -- --ignored
//! Regenerate deliberately, after looking at the PNGs:
//!   UPDATE_GOLDENS=1 cargo test -p game --test golden_tiers -- --ignored
//! `scripts/goldens.sh tiers` does the same.

mod common;
use common::{committed_goldens, compare_golden_exact, force_ps2_tier, goldens_dir, wrote_update};
use game::graphics_tier::{table, GraphicsTier, Overrides};
use glam::Vec3;

/// The tiers saved here; Medium is covered by the other groups.
const SAVED: [GraphicsTier; 3] = [GraphicsTier::Low, GraphicsTier::High, GraphicsTier::Ultra];

/// One vantage: golden stem, baked map key, and a fixed camera or the
/// map's gallery vantage.
struct Vantage {
    name: &'static str,
    map: &'static str,
    camera: Option<render::Camera>,
}

fn vantages() -> [Vantage; 3] {
    [
        // BF2 Kashyyyk by day, at the camera of the viewer's
        // look_medium_is_exact_after_low test: ground and trees at a slant.
        Vantage {
            name: "bf2_kas2",
            map: "bf2_kas2",
            camera: Some(render::Camera {
                position: Vec3::new(-29.95, 3.23, -46.41),
                yaw: -0.287f32.to_radians(),
                pitch: 3.727f32.to_radians(),
                ..Default::default()
            }),
        },
        // BF1 Hoth: snow, no lightning effect.
        Vantage {
            name: "bf1_hot1",
            map: "bf1_hot1",
            camera: None,
        },
        // A space map.
        Vantage {
            name: "bf2_spa1",
            map: "bf2_spa1",
            camera: None,
        },
    ]
}

#[test]
#[ignore = "requires a GPU adapter + baked assets_baked"]
fn every_tier_vantage_matches_its_golden() {
    force_ps2_tier();
    let assets = game::assets::baked_root();
    let dir = goldens_dir().join("tiers");
    let views = vantages();

    // A golden on disk with no vantage to render it fails, as in the gallery.
    let expected: std::collections::BTreeSet<String> = views
        .iter()
        .flat_map(|v| SAVED.iter().map(move |t| stem(v.name, *t)))
        .collect();
    let stray: Vec<String> = committed_goldens(&dir)
        .into_iter()
        .filter(|s| !expected.contains(s))
        .collect();
    assert!(
        stray.is_empty(),
        "tier goldens with no vantage to render them:\n  {}",
        stray.join("\n  ")
    );

    // The table must ask for a different look at each tier, whatever this
    // adapter can draw of it.
    for pair in GraphicsTier::ALL.windows(2) {
        let look = |t: GraphicsTier| table().look(t, Overrides::of(t), 0);
        assert!(
            look(pair[0]) != look(pair[1]),
            "the tier table gives {} the same look as {}",
            pair[1].name(),
            pair[0].name()
        );
    }

    let (w, h) = game::gallery::MAP_PANEL;
    let mut failures = Vec::new();
    let mut checked = 0;
    for v in &views {
        let scene = game::assets::load_scene(&assets.join(v.map))
            .unwrap_or_else(|e| panic!("{}: load: {e:#} (bake the map first)", v.map));
        let camera = v
            .camera
            .unwrap_or_else(|| game::gallery::vantage_camera(&scene));
        let mut r = render::Renderer::new_headless(w, h).expect("renderer");
        let mut gpu = game::viewer::upload_scene(&mut r, &scene).expect("upload");
        // Each tier's frame and the look the adapter drew for it.
        let mut frame = |tier: GraphicsTier| {
            let look = table().look(tier, Overrides::of(tier), 0);
            gpu.apply_look(&mut r, &look);
            r.render_frame(&camera, &gpu.draws, &[], gpu.clear, None)
                .expect("render");
            let drawn = render::Look {
                anisotropy: r.anisotropy(),
                ..r.current_look()
            };
            (tier, drawn, r.capture_rgba().expect("capture").0)
        };
        // Lowest first, Medium in its place: GraphicsTier::ALL's order.
        let shots: Vec<_> = GraphicsTier::ALL.iter().map(|t| frame(*t)).collect();

        // Self-check before saving: a tier must not draw as the one below.
        for pair in shots.windows(2) {
            let ((lo, lo_look, lo_px), (hi, hi_look, hi_px)) = (&pair[0], &pair[1]);
            if lo_look == hi_look {
                println!(
                    "{}: {} and {} draw the same look on this adapter; not compared",
                    v.name,
                    lo.name(),
                    hi.name()
                );
                continue;
            }
            assert!(
                lo_px != hi_px,
                "{}: {} drew the same bytes as {}",
                v.name,
                hi.name(),
                lo.name()
            );
        }

        for (tier, _, rgba) in shots.iter().filter(|(t, _, _)| SAVED.contains(t)) {
            let golden = dir.join(format!("{}.png", stem(v.name, *tier)));
            if !wrote_update(&golden, rgba, w, h) {
                failures.extend(compare_golden_exact(&golden, rgba, w, h));
            }
            checked += 1;
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {checked} tier goldens differ:\n  {}",
        failures.len(),
        failures.join("\n  ")
    );
    println!("{checked} tier goldens match");
}

fn stem(vantage: &str, tier: GraphicsTier) -> String {
    format!("{vantage}_{}", tier.name().to_ascii_lowercase())
}
