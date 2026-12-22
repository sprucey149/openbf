use super::*;
use crate::windowed::front::galaxy::tests::sample_state;
use galactic::GcState;
use ui::shell_ps2::galactic::{GcScreen, GcUiState};

#[test]
fn the_galaxy_stays_loaded_until_its_page_is_left() {
    let gc = Page::GalacticConquest;
    let mut ui = GcUiState::default();
    let mut at = |screen, page, covered| {
        ui.set_screen(screen);
        galaxy_use(page, ui.uses_galaxy_scene(), covered)
    };
    // The pause menu, its save list and back.
    assert_eq!(at(GcScreen::GcPause, gc, false), GalaxyUse::Show);
    assert_eq!(at(GcScreen::Saves, gc, false), GalaxyUse::Hide);
    assert_eq!(at(GcScreen::GcPause, gc, false), GalaxyUse::Show);
    // Options or the name keyboard over a galaxy screen, or a battle's launch.
    assert_eq!(at(GcScreen::GcPause, gc, true), GalaxyUse::Hide);
    assert_eq!(at(GcScreen::GalaxyOverview, gc, true), GalaxyUse::Hide);
    // The page left, whatever its last screen.
    for page in [Page::Singleplayer, Page::SplitModes, Page::Multiplayer] {
        assert_eq!(at(GcScreen::GcPause, page, false), GalaxyUse::Drop);
        assert_eq!(at(GcScreen::Saves, page, true), GalaxyUse::Drop);
    }
}

const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// One shell frame of the overview, `dt` on, as `redraw_shell` draws it.
fn frame(view: &mut GalaxyView, r: &mut Renderer, state: &GcState, dt: f32) {
    view.show(r);
    view.preload_player_units(state, r);
    let f = view.advance_and_build(state, dt);
    r.set_point_lights(f.lights);
    r.set_particles(f.particles);
    r.render(&f.camera, &f.draws, BLACK).expect("render");
}

fn pixels(r: &Renderer) -> Vec<u8> {
    r.capture_rgba().expect("capture").0
}

/// The names of the looks to check: no look applied (the shell before any
/// battle), then each tier's, which a battle leaves behind.
fn looks() -> Vec<(String, Option<render::Look>)> {
    use game::graphics_tier::{table, GraphicsTier, Overrides};
    let mut out = vec![("none".to_owned(), None)];
    for tier in [
        GraphicsTier::Low,
        GraphicsTier::Medium,
        GraphicsTier::High,
        GraphicsTier::Ultra,
    ] {
        let look = table().look(tier, Overrides::of(tier), 0);
        out.push((format!("{tier:?}"), Some(look)));
    }
    out
}

/// Hidden, the galaxy leaves a black frame; shown again, the same picture
/// as before, with nothing uploaded.
#[test]
#[ignore = "requires GPU adapter and baked bf2_gal1"]
fn a_hidden_galaxy_comes_back_the_same() {
    let root = game::assets::baked_root();
    let (state, _, _) = sample_state();
    let mut r = Renderer::new_headless(640, 480).expect("headless GPU");
    for (name, look) in looks() {
        if let Some(look) = &look {
            r.set_look(look);
        }
        r.clear_scene();
        if let Some(look) = &look {
            r.set_sun_shadows(look.sun_shadows);
        }
        let mut view = GalaxyView::load(&root, &mut r).expect("bf2_gal1 loads");
        // A tier with a frame history settles first.
        for _ in 0..8 {
            frame(&mut view, &mut r, &state, 0.0);
        }
        let first = pixels(&r);
        assert!(first.chunks(4).any(|p| p[0] > 100), "{name}: drawn");
        let loaded = r.uploaded_counts();
        let (lighting, sky) = (format!("{:?}", r.lighting), r.sky().len());

        view.hide(&mut r);
        view.hide(&mut r);
        assert!(r.sky().is_empty(), "{name}");
        r.render(&render::Camera::default(), &[], BLACK)
            .expect("render");
        let black = pixels(&r);
        assert!(
            black.chunks(4).all(|p| p[..3] == [0, 0, 0]),
            "{name}: a hidden galaxy draws nothing"
        );
        // Drawing it without putting the scene back is not enough.
        let f = view.advance_and_build(&state, 0.0);
        r.render(&f.camera, &f.draws, BLACK).expect("render");
        assert!(pixels(&r) != first, "{name}: the sky and light matter");

        for _ in 0..8 {
            frame(&mut view, &mut r, &state, 0.0);
        }
        assert_eq!(r.uploaded_counts(), loaded, "{name}: nothing uploaded");
        assert_eq!(format!("{:?}", r.lighting), lighting, "{name}");
        assert_eq!(r.sky().len(), sky, "{name}");
        let again = pixels(&r);
        let off = first
            .iter()
            .zip(&again)
            .filter(|(a, b)| a != b)
            .map(|(a, b)| a.abs_diff(*b))
            .collect::<Vec<_>>();
        println!(
            "{name}: {} of {} bytes differ, by at most {}",
            off.len(),
            first.len(),
            off.iter().copied().max().unwrap_or(0)
        );
        assert!(off.is_empty(), "{name}: the same picture");
    }
}

/// What coming back from the Saves screen costs, in ms: the galaxy loaded
/// again, as it was before it was kept, against the kept one shown.
#[test]
#[ignore = "requires GPU adapter and baked bf2_gal1; prints timings"]
fn time_coming_back_from_saves() {
    let root = game::assets::baked_root();
    let (state, _, _) = sample_state();
    let mut r = Renderer::new_headless(1920, 1080).expect("headless GPU");
    println!("{}", r.adapter_info().name);
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut kept = None;
    for i in 0..6 {
        r.clear_scene();
        let t = std::time::Instant::now();
        let mut view = GalaxyView::load(&root, &mut r).expect("bf2_gal1 loads");
        let load = ms(t);
        view.preload_player_units(&state, &mut r);
        let units = ms(t) - load;
        frame(&mut view, &mut r, &state, 1.0 / 60.0);
        let total = ms(t);
        println!(
            "load {i}: galaxy {load:.1} ms, soldiers {units:.1} ms, whole frame {total:.1} ms, \
             uploaded {:?}",
            r.uploaded_counts()
        );
        kept = Some(view);
    }
    let mut view = kept.expect("loaded");
    for i in 0..6 {
        let t = std::time::Instant::now();
        view.hide(&mut r);
        let hide = ms(t);
        r.render(&render::Camera::default(), &[], BLACK)
            .expect("render");
        let t = std::time::Instant::now();
        view.show(&mut r);
        let show = ms(t);
        frame(&mut view, &mut r, &state, 1.0 / 60.0);
        println!(
            "kept {i}: hide {hide:.3} ms, show {show:.3} ms, whole frame {:.1} ms, uploaded {:?}",
            ms(t),
            r.uploaded_counts()
        );
    }
}
