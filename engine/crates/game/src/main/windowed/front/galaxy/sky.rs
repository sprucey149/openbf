//! The galaxy's sky: the `gal1_sky_dome` shell and its star field, which
//! `game::viewer::upload_scene` sets like any map's sky. The renderer draws
//! them first, behind the scene: the dome, then the stars, then the galaxy.
//!
//! Checked against the original game: the dome's texture is a 32x32 solid
//! black sheet on the PS2 and Xbox discs, so the visible sky is the star
//! field (10000 stars, `DomeInfo.Stars`). No GC script hides either at any
//! zoom: the freeform zoom fade sets only the galaxy disc, the planets and
//! their system rings.

use render::Renderer;

/// Drop the sky shells whose texture did not resolve, and say how many.
///
/// A battle map draws such a shell untextured (white) so the miss shows. On
/// the galaxy that would paint the whole background white, so a copy whose
/// dome texture is missing draws no dome; the stars still draw.
pub(super) fn drop_untextured(r: &mut Renderer) -> usize {
    let shells = r.sky();
    let keep: Vec<_> = shells
        .iter()
        .copied()
        .filter(|s| s.texture.is_some())
        .collect();
    let dropped = shells.len() - keep.len();
    if dropped > 0 {
        eprintln!("galactic conquest: {dropped} sky shell(s) have no texture, not drawn");
        r.set_sky(keep);
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::super::tests::sample_state;
    use super::super::{project_world_to_screen, GalaxyCameraMode, GalaxyView};
    use render::{Placement, Renderer};

    const SIZE: [u32; 2] = [640, 480];

    fn load() -> (Renderer, GalaxyView) {
        let mut r = Renderer::new_headless(SIZE[0], SIZE[1]).expect("headless GPU");
        let view = GalaxyView::load(&game::assets::baked_root(), &mut r).expect("bf2_gal1 loads");
        (r, view)
    }

    /// The body view of `tat` at 640x480, and the screen pixel of its globe.
    fn body_frame(r: &mut Renderer, view: &mut GalaxyView) -> (Vec<u8>, [usize; 2]) {
        let (state, _, _) = sample_state();
        view.set_viewport(SIZE.map(|v| v as f32));
        view.set_camera_mode(GalaxyCameraMode::Body("tat".into()));
        view.snap_camera(&state);
        let f = view.advance_and_build(&state, 0.0);
        r.set_point_lights(f.lights);
        r.render(&f.camera, &f.draws, [0.0, 0.0, 0.0, 1.0])
            .expect("render");
        let body = &state.galaxy.bodies["tat"];
        let p =
            project_world_to_screen(&f.camera, view.body_world_pos(body), SIZE.map(|v| v as f32))
                .expect("globe in view");
        let (rgba, _, _) = r.capture_rgba().expect("capture");
        (rgba, [p[0] as usize, p[1] as usize])
    }

    fn px(rgba: &[u8], [x, y]: [usize; 2]) -> [u8; 3] {
        let i = (y * SIZE[0] as usize + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    }

    /// The galaxy loads gal1's dome as its only sky shell, held on the eye,
    /// and draws it first: whitened, it fills the background while the globe
    /// in front keeps its own pixels.
    #[test]
    #[ignore = "requires GPU adapter and baked bf2_gal1"]
    fn the_galaxy_draws_its_sky_dome_first() {
        let (mut r, mut view) = load();
        assert_eq!(r.sky().len(), 1, "one sky shell: gal1_sky_dome");
        let dome = r.sky()[0];
        assert!(dome.texture.is_some(), "the dome's texture resolves");
        assert!(
            !dome.depth,
            "the dome writes no depth, so it never hides the scene"
        );
        assert!(
            matches!(dome.placement, Placement::Dome { movement_scale, .. } if movement_scale == 1.0),
            "the dome is held on the eye: {:?}",
            dome.placement
        );

        let (black, globe) = body_frame(&mut r, &mut view);
        // The disc's dome is black: the corner shows only stars, if any.
        let corner = [8, 8];
        assert!(
            px(&black, corner).iter().all(|&c| c < 200),
            "{:?}",
            px(&black, corner)
        );

        r.sky_mut()[0].texture = None;
        let (white, globe2) = body_frame(&mut r, &mut view);
        assert_eq!(globe, globe2);
        assert!(
            px(&white, corner).iter().all(|&c| c > 240),
            "the dome covers the corner"
        );
        assert_eq!(
            px(&white, globe),
            px(&black, globe),
            "the globe draws over the dome"
        );
        let changed = black
            .chunks(4)
            .zip(white.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        let total = (SIZE[0] * SIZE[1]) as usize;
        assert!(
            changed > total / 2,
            "the dome is the background: {changed} of {total}"
        );
        assert!(changed < total, "something draws in front of it");
    }

    /// A dome whose texture is missing draws nothing rather than white.
    #[test]
    #[ignore = "requires GPU adapter and baked bf2_gal1"]
    fn a_dome_without_its_texture_draws_nothing() {
        let (mut r, mut view) = load();
        let (with, _) = body_frame(&mut r, &mut view);
        r.sky_mut()[0].texture = None;
        assert_eq!(super::drop_untextured(&mut r), 1);
        assert!(r.sky().is_empty());
        assert_eq!(super::drop_untextured(&mut r), 0);
        let (without, _) = body_frame(&mut r, &mut view);
        // A black dome adds nothing, so the frame is the same without it.
        assert!(
            with == without,
            "the frame without the dome matches the black dome's"
        );
    }

    /// Link every entry of `src` into `dst`, skipping `skip`.
    #[cfg(unix)]
    fn link_all(src: &std::path::Path, dst: &std::path::Path, skip: &str) {
        std::fs::create_dir_all(dst).expect("temp dir");
        for e in std::fs::read_dir(src).expect("read bake dir").flatten() {
            if e.file_name() != skip {
                std::os::unix::fs::symlink(e.path(), dst.join(e.file_name())).expect("link");
            }
        }
    }

    /// A bake whose manifest lists no dome texture (a copy where it did not
    /// extract) loads with no sky shell, so GalaxyView::load itself keeps the
    /// background from going white.
    #[cfg(unix)]
    #[test]
    #[ignore = "requires GPU adapter and baked bf2_gal1"]
    fn load_drops_a_dome_whose_texture_is_missing() {
        let src = game::assets::baked_root()
            .canonicalize()
            .expect("baked root");
        let tmp = std::env::temp_dir().join(format!("openbf_gc_sky_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        link_all(&src, &tmp, "bf2_gal1");
        let gal = src.join("bf2_gal1");
        link_all(&gal, &tmp.join("bf2_gal1"), "manifest.ron");
        // Drop the dome from the manifest's texture list only.
        let text = std::fs::read_to_string(gal.join("manifest.ron")).expect("manifest");
        let list = text.find("\n    textures: [").expect("texture list");
        let entry = "\n        \"gal1_sky_dome\",";
        let at = list + text[list..].find(entry).expect("dome texture listed");
        let edited = format!("{}{}", &text[..at], &text[at + entry.len()..]);
        std::fs::write(tmp.join("bf2_gal1/manifest.ron"), edited).expect("write manifest");

        let mut r = Renderer::new_headless(SIZE[0], SIZE[1]).expect("headless GPU");
        let view = GalaxyView::load(&tmp, &mut r);
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(view.is_some(), "bf2_gal1 loads without its dome texture");
        assert!(r.sky().is_empty(), "no untextured (white) dome is kept");
    }
}
