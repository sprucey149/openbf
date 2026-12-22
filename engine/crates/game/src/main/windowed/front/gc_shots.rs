//! Headless captures of every Galactic Conquest screen as the shared shell
//! renderer draws it, beside the ordinary Singleplayer and Options pages.
//! GC_SHOTS_ASSETS (a bake with bf2_gal1 and galactic/) and GC_SHOTS_OUT are
//! mandatory; GC_SHOTS_SIZE is WxH (default 1920x1080). Never writes the bake.
//!
//!   scripts/heavy.sh --gpu cargo test --release -p game --bin game \
//!     windowed::front::gc_shots -- --ignored --test-threads=1 --nocapture

use std::path::{Path, PathBuf};

use ui::shell_ps2::galactic::{GcAnimations, GcScreen, GcSeatAssignment, GcUiCommand};
use ui::shell_ps2::{Page, ShellMenus};

use super::galactic::{GcCommandResult, GcSession};
use super::galaxy::GalaxyView;

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is required")))
}

fn shot_size() -> [u32; 2] {
    std::env::var("GC_SHOTS_SIZE")
        .ok()
        .and_then(|s| {
            s.split_once('x')
                .map(|(w, h)| [w.parse().unwrap(), h.parse().unwrap()])
        })
        .unwrap_or([1920, 1080])
}

fn save(out: &Path, name: &str, r: &render::Renderer) {
    let (rgba, w, h) = r.capture_rgba().unwrap();
    let path = out.join(format!("{name}.png"));
    std::fs::write(&path, render::encode_png(&rgba, w, h).unwrap()).unwrap();
    println!("wrote {}", path.display());
}

/// Everything one capture needs: the renderer, the HUD view, the galaxy and the movie.
struct Shots {
    out: PathBuf,
    size: [u32; 2],
    r: render::Renderer,
    view: game::hud_feed::HudView,
    galaxy: GalaxyView,
    movie: Option<game::shell_movie::ShellMovie>,
}

impl Shots {
    /// A plain shell page (no GC screen) over its movie frame.
    fn shell(&mut self, name: &str, menus: &ShellMenus) {
        let movie = self.movie_frame(menus);
        self.view.update_shell(menus, movie, self.size);
        self.paint(&render::Camera::default(), &[]);
        save(&self.out, name, &self.r);
    }

    /// The shell's Options page with the settings page `model` open, as the game draws it.
    fn options(&mut self, name: &str, menus: &ShellMenus, model: &ui::menu::MenuModel) {
        let movie = self.movie_frame(menus);
        let mut animation = ui::pause_draw::Animation::default();
        animation.advance(2.0);
        self.view
            .update_shell_options(menus, movie, model, &animation, self.size);
        self.paint(&render::Camera::default(), &[]);
        save(&self.out, name, &self.r);
    }

    /// The GC screen `menus` shows, settled, over the galaxy or the movie as the game picks.
    fn gc(&mut self, name: &str, menus: &mut ShellMenus, session: &GcSession) {
        let mut anims = GcAnimations::default();
        anims.advance(&menus.galactic, 2.0);
        menus.on_page = 5.0;
        let size = self.size.map(|v| v as f32);
        let (cam, draws, skinned) = match session.shown_state() {
            Some(state) if menus.galactic.uses_galaxy_scene() => {
                let mode = GalaxyView::mode_for_ui(&menus.galactic);
                self.galaxy.set_camera_mode(mode);
                self.galaxy.preload_player_units(state, &mut self.r);
                self.galaxy.set_showcase(
                    GalaxyView::showcase_for_ui(&menus.galactic, state),
                    &mut self.r,
                );
                self.galaxy.settle_showcase();
                self.galaxy.set_viewport(size);
                self.galaxy.snap_camera(state);
                let mut frame = self.galaxy.advance_and_build(state, 1.0 / 60.0);
                for _ in 0..30 {
                    (self.r.time, self.r.water_time) =
                        render::advance_clocks(self.r.time, self.r.water_time, 1.0 / 60.0);
                    frame = self.galaxy.advance_and_build(state, 1.0 / 60.0);
                }
                // The lanes with the zoom fade settled.
                frame
                    .particles
                    .extend(self.galaxy.lane_beams(state, &menus.galactic, 0.0));
                self.r.set_point_lights(frame.lights);
                self.r.set_particles(frame.particles);
                menus.galactic.overlay = self.galaxy.build_ui_overlay(state, &menus.galactic, size);
                (frame.camera, frame.draws, frame.skinned)
            }
            _ => {
                self.r.set_particles(Vec::new());
                menus.galactic.overlay = Default::default();
                (render::Camera::default(), Vec::new(), Vec::new())
            }
        };
        let movie = !menus.galactic.uses_galaxy_scene() && self.movie_frame(menus);
        self.view
            .update_shell_galactic(menus, movie, &anims, self.size);
        self.paint_with(&cam, &draws, &skinned);
        save(&self.out, name, &self.r);
    }

    /// The Bonus arc easing from the selection it shows (settled) to
    /// `selected`: one capture every `every` frames of 1/60 s for `frames`.
    fn gc_card_ease(
        &mut self,
        prefix: &str,
        menus: &mut ShellMenus,
        session: &GcSession,
        selected: usize,
        frames: usize,
        every: usize,
    ) {
        let Some(state) = session.shown_state() else {
            return;
        };
        let dt = 1.0 / 60.0;
        let mut anims = GcAnimations::default();
        anims.advance(&menus.galactic, 2.0);
        menus.on_page = 5.0;
        let size = self.size.map(|v| v as f32);
        self.galaxy.set_showcase(
            GalaxyView::showcase_for_ui(&menus.galactic, state),
            &mut self.r,
        );
        self.galaxy.settle_showcase();
        menus.galactic.cursor = selected;
        self.galaxy.set_showcase(
            GalaxyView::showcase_for_ui(&menus.galactic, state),
            &mut self.r,
        );
        self.galaxy.snap_camera(state);
        for k in 0..=frames {
            (self.r.time, self.r.water_time) =
                render::advance_clocks(self.r.time, self.r.water_time, dt);
            let frame = self.galaxy.advance_and_build(state, dt);
            if k % every != 0 && k != frames {
                continue;
            }
            self.r.set_point_lights(frame.lights);
            self.r.set_particles(frame.particles);
            menus.galactic.overlay = self.galaxy.build_ui_overlay(state, &menus.galactic, size);
            self.view
                .update_shell_galactic(menus, false, &anims, self.size);
            self.paint(&frame.camera, &frame.draws);
            save(&self.out, &format!("{prefix}_{k:02}"), &self.r);
        }
    }

    /// The end screen over frame `k` of the victory movie `name` (its last
    /// frame for `usize::MAX`); false when the bake lacks the movie.
    fn gc_end_over_movie(&mut self, shot: &str, menus: &ShellMenus, name: &str, k: usize) -> bool {
        let Some(movie) = self.movie.as_ref().filter(|m| m.has(name)) else {
            return false;
        };
        let k = if k == usize::MAX {
            // The last frame: halve the gap between one that decodes and one that does not.
            let (mut lo, mut hi) = (0usize, 1 << 14);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if movie.frame_now(name, 0, mid).is_some() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            lo
        } else {
            k
        };
        let Some((rgba, w, h)) = movie.frame_now(name, 0, k) else {
            return false;
        };
        println!(
            "{shot}: {name} frame {k}, end clock {}",
            menus.galactic.end_clock
        );
        self.view.set_movie_frame(rgba, w, h);
        let mut anims = GcAnimations::default();
        anims.advance(&menus.galactic, 2.0);
        self.r.set_particles(Vec::new());
        self.view
            .update_shell_galactic(menus, true, &anims, self.size);
        self.paint(&render::Camera::default(), &[]);
        save(&self.out, shot, &self.r);
        true
    }

    fn movie_frame(&mut self, menus: &ShellMenus) -> bool {
        let name = menus.movie();
        let Some(movie) = self.movie.as_ref().filter(|_| !name.is_empty()) else {
            return false;
        };
        match movie.frame_now(name, 0, 150) {
            Some((rgba, w, h)) => {
                self.view.set_movie_frame(rgba, w, h);
                true
            }
            None => false,
        }
    }

    fn paint(&mut self, cam: &render::Camera, draws: &[render::DrawCmd]) {
        self.paint_with(cam, draws, &[]);
    }

    fn paint_with(
        &mut self,
        cam: &render::Camera,
        draws: &[render::DrawCmd],
        skinned: &[render::SkinnedDrawCmd],
    ) {
        let view = &mut self.view;
        self.r
            .render_frame(
                cam,
                draws,
                skinned,
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, target, size| view.paint(dev, q, enc, target, size)),
            )
            .unwrap();
    }
}

fn gc_menus(text: &dyn Fn(&str, &str) -> String, seats: &[(u8, &str)]) -> ShellMenus {
    let mut m = ShellMenus::new(text);
    m.open_page(Page::GalacticConquest);
    m.galactic.from_split = seats.len() > 1;
    m.galactic.seats = seats
        .iter()
        .map(|&(seat, name)| GcSeatAssignment {
            seat,
            name: name.into(),
            side: 0,
            editable: true,
            ready: false,
        })
        .collect();
    m.on_page = 5.0;
    m
}

fn command(
    session: &mut GcSession,
    menus: &mut ShellMenus,
    save_dir: &Path,
    cmd: GcUiCommand,
) -> GcCommandResult {
    session.handle_command(cmd, &mut menus.galactic, save_dir, "Pilot")
}

#[test]
#[ignore = "GPU, GC_SHOTS_ASSETS bake with bf2_gal1 and GC_SHOTS_OUT"]
fn gc_shared_renderer_shots() {
    let assets = env_path("GC_SHOTS_ASSETS");
    let out = env_path("GC_SHOTS_OUT");
    std::fs::create_dir_all(&out).unwrap();
    let size = shot_size();
    let tmp = std::env::temp_dir().join(format!("openbf_gc_shots_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let save_dir = super::galactic::saves_dir(&data_dir, "Pilot");

    let texts = game::event_feed::Texts::load(&assets, "bf2");
    let text = |key: &str, english: &str| {
        texts
            .bf2_text(key)
            .map_or_else(|| english.to_owned(), |t| t.trim_end().to_owned())
    };
    let mut r = render::Renderer::new_headless(size[0], size[1]).unwrap();
    let view = game::hud_feed::HudView::for_renderer(&assets, &r).unwrap();
    let galaxy = GalaxyView::load(&assets, &mut r).expect("bf2_gal1 loads");
    let movie = game::shell_movie::ShellMovie::load(&assets);
    if movie.is_none() {
        println!("no shell movie in the bake: shell pages over black");
    }
    let mut s = Shots {
        out,
        size,
        r,
        view,
        galaxy,
        movie,
    };
    let mut missing: Vec<String> = Vec::new();

    // The ordinary shell pages, for comparison.
    for (name, page) in [
        ("00_shell_singleplayer", Page::Singleplayer),
        ("01_shell_options", Page::Options),
    ] {
        let mut m = ShellMenus::new(&text);
        m.page = page;
        m.step(ui::menu::MenuInput::default(), false, 0.0);
        m.on_page = 5.0;
        m.clock = 0.0;
        s.shell(name, &m);
    }
    {
        let mut m = ShellMenus::new(&text);
        m.page = Page::Options;
        m.on_page = 5.0;
        let model = ui::menu::MenuModel {
            page: Some(ui::menu::PausePage::Settings(ui::menu::SettingsPage::Game)),
            in_shell: Some(String::new()),
            music_volume: 0.6,
            effects_volume: 0.8,
            dialogue_volume: 0.8,
            difficulty: 2,
            fov: Default::default(),
            base_fov_deg: 60.0,
            mouse_sensitivity: 1.0,
            pad_look_sensitivity: 1.0,
            rumble_strength: 1.0,
            input_icons_label: "Auto",
            player_name: "Pilot".into(),
            player_name_editable: true,
            ..Default::default()
        };
        s.options("02_shell_options_game", &m, &model);
    }

    // Single player: scenario list, custom setup, then a stock campaign.
    let mut session =
        GcSession::load_from_assets_with_data_dir(&assets, &data_dir, false).expect("galaxy.ron");
    let mut m = gc_menus(&text, &[(0, "Pilot")]);
    session.refresh_saves(&save_dir);
    m.galactic.set_screen(GcScreen::ScenarioSelect);
    session.sync_ui(&mut m.galactic);
    s.gc("10_gc_scenario_select", &mut m, &session);
    m.galactic.set_screen(GcScreen::CustomSetup);
    s.gc("11_gc_custom_setup", &mut m, &session);

    let scenario = m.galactic.scenarios[0].id.clone();
    command(
        &mut session,
        &mut m,
        &save_dir,
        GcUiCommand::StartScenario {
            scenario_id: scenario,
            difficulty: 2,
        },
    );
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    m.galactic.galaxy_zoom_out = false;
    s.gc("13_gc_galaxy_overview", &mut m, &session);
    m.galactic.galaxy_zoom_out = true;
    s.gc("13b_gc_galaxy_zoom0", &mut m, &session);
    m.galactic.galaxy_zoom_out = false;
    // Help over the Move screen: page 2 (its page marks and buttons), then
    // with keyboard prompts.
    {
        use ui::input_icons::{IconSet, Icons};
        use ui::shell_ps2::galactic::GcHelpOpen;
        let help = m.galactic.help_topic();
        m.galactic.help = help.map(|topic| GcHelpOpen { topic, page: 1 });
        s.gc("13d_gc_help_page", &mut m, &session);
        s.view.set_icons(Icons::of(IconSet::KeyboardMouse));
        s.gc("13e_gc_help_keyboard", &mut m, &session);
        s.view.set_icons(Icons::of(IconSet::Ds2));
    }
    m.galactic.help = None;
    // The camera close on Bespin, then on a star node: the map's labels
    // beside the strip and the info window (issue 214).
    let was = m.galactic.current_body().map(|b| b.id.clone());
    let star = session.shown_state().and_then(|st| {
        st.galaxy
            .bodies
            .iter()
            .find(|(_, b)| b.kind == manifest::galactic::BodyKind::Star)
            .map(|(id, _)| id.clone())
    });
    for (name, body) in [
        ("13f_gc_galaxy_bespin", Some("bes".to_owned())),
        ("13g_gc_galaxy_star", star),
    ] {
        let Some(body) = body else {
            missing.push(format!("{name} (no such body)"));
            continue;
        };
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::SelectBody(body),
        );
        s.gc(name, &mut m, &session);
    }
    if let Some(body) = was {
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::SelectBody(body),
        );
    }
    // Skip on the map: the turn summary over the Zoom 0 galaxy (frame 10).
    let skip = ui::shell_ps2::galactic::GcExtraInput {
        end_turn: true,
        ..Default::default()
    };
    m.step_galactic_with_extra(ui::menu::MenuInput::default(), false, skip);
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    s.gc("13c_gc_turn_summary", &mut m, &session);
    let back = ui::menu::MenuInput {
        back: true,
        ..Default::default()
    };
    m.step_galactic_with_extra(back, false, Default::default());
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    // An own planet with no fleet: "Fleet over <name>", the price, Build and
    // its ghost; then the home fleet picked up, a reachable planet: Move and
    // Deselect.
    let home = m.galactic.selected_body;
    let build = (0..m.galactic.bodies.len()).find(|&i| {
        m.galactic.selected_body = i;
        matches!(
            m.galactic.map_accept(),
            ui::shell_ps2::galactic::MapAccept::Build { .. }
        )
    });
    match build {
        Some(i) => {
            let id = m.galactic.bodies[i].id.clone();
            command(&mut session, &mut m, &save_dir, GcUiCommand::SelectBody(id));
            s.gc("13h_gc_galaxy_build", &mut m, &session);
        }
        None => missing.push("13h_gc_galaxy_build (no own planet offers Build)".into()),
    }
    m.galactic.selected_body = home;
    if let Some(fleet) = m.galactic.current_body().filter(|b| b.has_own_fleet) {
        let body_id = Some(fleet.id.clone());
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::PickFleet { body_id },
        );
        match m
            .galactic
            .bodies
            .iter()
            .position(|b| b.can_move_here && b.kind != "Star")
        {
            Some(i) => {
                let id = m.galactic.bodies[i].id.clone();
                command(&mut session, &mut m, &save_dir, GcUiCommand::SelectBody(id));
                s.gc("13i_gc_galaxy_move", &mut m, &session);
                // The lanes (frames 02, 04, 11): the move at Zoom 0, then
                // both without the lane sheet, the HUD lines fallback.
                m.galactic.galaxy_zoom_out = true;
                s.gc("13j_gc_galaxy_move_zoom0", &mut m, &session);
                let sheet = s.galaxy.swap_lane_sheet(None);
                s.gc("13k_gc_galaxy_move_zoom0_lines", &mut m, &session);
                m.galactic.galaxy_zoom_out = false;
                s.gc("13l_gc_galaxy_move_lines", &mut m, &session);
                s.galaxy.swap_lane_sheet(sheet);
            }
            None => missing.push("13i_gc_galaxy_move (no reachable planet)".into()),
        }
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::PickFleet { body_id: None },
        );
    }
    m.galactic.selected_body = home;

    // The body view on the selected fleet's body (its sites beside the globe).
    let fleet_body = m
        .galactic
        .selected_fleet_body
        .clone()
        .or_else(|| m.galactic.current_body().map(|b| b.id.clone()))
        .unwrap();
    command(
        &mut session,
        &mut m,
        &save_dir,
        GcUiCommand::OpenBody(fleet_body.clone()),
    );
    if m.galactic.screen == GcScreen::BodyView {
        s.gc("14_gc_body_view", &mut m, &session);
    } else {
        missing.push(format!(
            "BodyView (OpenBody went to {:?})",
            m.galactic.screen
        ));
    }
    command(&mut session, &mut m, &save_dir, GcUiCommand::CloseBody);
    // A body with one site and the body with the most.
    let one = m
        .galactic
        .bodies
        .iter()
        .find(|b| b.sites.len() == 1 && b.id != fleet_body)
        .map(|b| b.id.clone());
    let most = m
        .galactic
        .bodies
        .iter()
        .max_by_key(|b| b.sites.len())
        .map(|b| b.id.clone());
    let yavin = m
        .galactic
        .bodies
        .iter()
        .find(|b| b.name == "Yavin 4")
        .map(|b| b.id.clone());
    for (name, body) in [
        ("14b_gc_body_one_site", one),
        ("14c_gc_body_most_sites", most),
        ("14d_gc_body_yavin4", yavin),
        // Hoth matches the original frame of this screen; Bespin has no
        // description in any table.
        ("14e_gc_body_hoth", Some("hot".to_owned())),
        ("14f_gc_body_bespin", Some("bes".to_owned())),
        // Lit as Card Pick lights it (18b): the cards' lights stay on them.
        ("14g_gc_body_death_star", Some("dea".to_owned())),
    ] {
        let Some(body) = body else {
            missing.push(format!("{name} (no such body)"));
            continue;
        };
        command(&mut session, &mut m, &save_dir, GcUiCommand::OpenBody(body));
        if m.galactic.screen == GcScreen::BodyView {
            s.gc(name, &mut m, &session);
        } else {
            missing.push(format!("{name} (OpenBody went to {:?})", m.galactic.screen));
        }
        command(&mut session, &mut m, &save_dir, GcUiCommand::CloseBody);
    }

    // Purchases, with a card bought so the card pick has a choice.
    command(&mut session, &mut m, &save_dir, GcUiCommand::OpenPurchase);
    if let Some(card) = m
        .galactic
        .shop_cards
        .iter()
        .find(|c| c.affordable && !c.owned)
        .map(|c| c.id.clone())
    {
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::BuyCard { card_id: card },
        );
    }
    m.galactic.set_screen(GcScreen::Purchase);
    m.galactic.purchase_tab = ui::shell_ps2::galactic::GcPurchaseTab::Units;
    session.sync_ui(&mut m.galactic);
    s.gc("15_gc_purchase", &mut m, &session);
    // The same screen 31 frames (0.52 s) on: the soldiers' idles move.
    s.gc("15f_gc_purchase_later", &mut m, &session);
    m.galactic.purchase_tab = ui::shell_ps2::galactic::GcPurchaseTab::Cards;
    m.galactic.cursor = 0;
    s.gc("15b_gc_purchase_cards", &mut m, &session);
    // Every card at the arc's centre, to check each model's look.
    let ids: Vec<String> = m.galactic.shop_cards.iter().map(|c| c.id.clone()).collect();
    for (i, id) in ids.iter().enumerate() {
        m.galactic.cursor = i;
        s.gc(&format!("15e_gc_card_{i}_{id}"), &mut m, &session);
    }
    // The arc easing from card 0 to card 1 (0.6 s), then at rest: its last
    // frame matches 15e_gc_card_1.
    m.galactic.cursor = 0;
    s.gc_card_ease(
        "15f_gc_card_ease",
        &mut m,
        &session,
        1.min(ids.len().saturating_sub(1)),
        48,
        6,
    );
    m.galactic.purchase_tab = ui::shell_ps2::galactic::GcPurchaseTab::Fleet;
    m.galactic.cursor = 0;
    s.gc("15c_gc_purchase_fleet", &mut m, &session);
    // The Units tab with keyboard prompts: the PgUp / PgDn key caps.
    use ui::input_icons::{IconSet, Icons};
    s.view.set_icons(Icons::of(IconSet::KeyboardMouse));
    m.galactic.purchase_tab = ui::shell_ps2::galactic::GcPurchaseTab::Units;
    s.gc("15d_gc_purchase_keyboard", &mut m, &session);
    s.view.set_icons(Icons::of(IconSet::Ds2));

    // The GC menu (with its Options row) over the galaxy.
    m.galactic.set_screen(GcScreen::GcPause);
    s.gc("16_gc_pause_menu", &mut m, &session);

    // Saves (the GC menu's Load Game), asking about deleting the autosave.
    m.galactic.saves_mode_save = false;
    m.galactic.set_screen(GcScreen::Saves);
    command(
        &mut session,
        &mut m,
        &save_dir,
        GcUiCommand::OpenSaves { save_mode: false },
    );
    match m.galactic.saves.first().map(|s| s.id.clone()) {
        Some(id) => {
            use ui::shell_ps2::galactic::SaveAskKind;
            m.galactic.ask_save(SaveAskKind::Options, &id);
            s.gc("17_gc_saves_options", &mut m, &session);
            m.galactic.ask_save(SaveAskKind::Delete, &id);
            s.gc("17_gc_saves_delete_question", &mut m, &session);
            m.galactic.ask_save(SaveAskKind::Load, &id);
            s.gc("17_gc_saves_load_question", &mut m, &session);
            m.galactic.save_ask = None;
        }
        None => missing.push("Saves delete question (no save listed)".into()),
    }

    // Move the fleet onto an enemy body: the card pick, then a won battle's result.
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    session.sync_ui(&mut m.galactic);
    let targets: Vec<(String, Option<String>)> = m
        .galactic
        .bodies
        .iter()
        .filter(|b| b.can_move_here && (b.owner_side == Some(1) || b.has_enemy_fleet))
        .map(|b| {
            let site = b
                .sites
                .iter()
                .find(|s| s.role == "Ground" && s.can_land)
                .or_else(|| b.sites.iter().find(|s| s.role == "Ground"))
                .map(|s| s.id.clone());
            (b.id.clone(), site)
        })
        .collect();
    let mut picked = false;
    for (to_body, land_site) in targets {
        command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::MoveFleet { to_body, land_site },
        );
        if m.galactic.screen == GcScreen::CardPick {
            picked = true;
            break;
        }
    }
    if picked {
        s.gc("18_gc_card_pick", &mut m, &session);
        // The same pick framed on the Death Star: its globe sits centred,
        // right behind the card, which must still draw over it.
        let keep = m.galactic.selected_body;
        if let Some(i) = m.galactic.bodies.iter().position(|b| b.id == "dea") {
            m.galactic.selected_body = i;
            s.gc("18b_gc_card_pick_death_star", &mut m, &session);
            m.galactic.selected_body = keep;
        } else {
            missing.push("18b: no Death Star in the galaxy".into());
        }
        let side = m.galactic.card_pick_side;
        let card = m.galactic.card_pick_choices.first().map(|c| c.id.clone());
        let res = command(
            &mut session,
            &mut m,
            &save_dir,
            GcUiCommand::PickCard {
                side,
                card_id: card,
            },
        );
        if res == GcCommandResult::LaunchBattle {
            let _ = session.next_battle();
            session
                .apply_battle_outcome(0, &mut m.galactic, &save_dir)
                .unwrap();
            if m.galactic.screen == GcScreen::BattleResult {
                s.gc("19_gc_battle_result", &mut m, &session);
            } else {
                missing.push(format!("BattleResult (went to {:?})", m.galactic.screen));
            }
            // Campaign Victory / End screen (`ifs_freeform_end`).
            m.galactic.campaign_end = Some(ui::shell_ps2::galactic::GcEndSummary {
                winner_label: "Rebels".into(),
                winner_side: 0,
                human_won: true,
                victory_reason: "Total Conquest achieved across the galaxy.".into(),
                turns_played: 12,
                battles_fought: 8,
                battles_won: 7,
                battle_log: vec![
                    "Turn 1: Rebels captured Yavin 4 (Temple)".into(),
                    "Turn 6: Rebels destroyed Imperial fleet at Mustafar".into(),
                    "Turn 12: Rebels secured Coruscant".into(),
                ],
            });
            m.galactic.set_screen(GcScreen::CampaignEnd);
            m.galactic.end_clock = 3.0;
            s.gc("19b_gc_campaign_end", &mut m, &session);
            // Over the victory movie: its first second (banner fading in), 20 s
            // in and its last frame (banner gone after 8 s).
            let name = super::galactic::victory_movie_name(&m.galactic.side_codes[0]);
            m.galactic.end_movie = true;
            m.on_page = 5.0;
            for (shot, clock, k) in [
                ("19c_gc_campaign_end_movie_start", 1.0, 30),
                ("19c2_gc_campaign_end_movie_middle", 20.0, 600),
                ("19d_gc_campaign_end_movie_end", 30.0, usize::MAX),
            ] {
                m.galactic.end_clock = clock;
                if !s.gc_end_over_movie(shot, &m, &name, k) {
                    missing.push(format!("{shot}: no {name} in the bake"));
                }
            }
        } else {
            missing.push(format!("BattleResult (PickCard gave {res:?})"));
        }
    } else {
        missing.push("CardPick and BattleResult (no fleet move reached a card pick)".into());
    }

    // Splitscreen: the sides screen, then P2's view-only menu in its quarter.
    let mut split =
        GcSession::load_from_assets_with_data_dir(&assets, &data_dir, true).expect("galaxy.ron");
    let seats = [(0u8, "P1"), (1, "P2"), (2, "P3"), (3, "P4")];
    let mut sm = gc_menus(&text, &seats);
    sm.galactic.set_screen(GcScreen::Sides);
    split.sync_ui(&mut sm.galactic);
    // Four seats, P1 and P4 ready (their team colour), P2 and P3 not (grey).
    for (i, seat) in sm.galactic.seats.iter_mut().enumerate() {
        seat.side = (i % 2) as u8;
        seat.ready = i % 3 == 0;
    }
    s.gc("12_gc_sides", &mut sm, &split);
    // Two seats on one side, P2 ready.
    let mut two = gc_menus(&text, &seats[..2]);
    two.galactic.set_screen(GcScreen::Sides);
    split.sync_ui(&mut two.galactic);
    two.galactic.seats[1].ready = true;
    s.gc("12b_gc_sides_two_seats", &mut two, &split);
    let pairs: Vec<(u8, u8)> = sm.galactic.seats.iter().map(|s| (s.seat, s.side)).collect();
    command(
        &mut split,
        &mut sm,
        &save_dir,
        GcUiCommand::ConfirmSides(pairs),
    );
    if sm.galactic.screen == GcScreen::GalaxyOverview {
        // P2's Start, through the seats' own step: its view-only menu in its quarter.
        let press = super::galactic::GcSeatPress {
            seat: 1,
            pane: 1,
            start: true,
            ..Default::default()
        };
        super::galactic::step_gc_seats(&mut sm, Some(&split), &[press]);
        assert_eq!(sm.galactic.view_menus.len(), 1, "P2's view-only menu opens");
        s.gc("20_gc_split_view_menu_quarter", &mut sm, &split);
    } else {
        missing.push(format!(
            "split view-only menu (ConfirmSides went to {:?})",
            sm.galactic.screen
        ));
    }

    // The AI's turn on the map (gc_replay.rs): a fresh campaign, the turn
    // ended, each held step captured.
    let mut ai =
        GcSession::load_from_assets_with_data_dir(&assets, &data_dir, false).expect("galaxy.ron");
    ai.show_ai_turns = true;
    let mut am = gc_menus(&text, &[(0, "Pilot")]);
    ai.sync_ui(&mut am.galactic);
    let scenario = am.galactic.scenarios[0].id.clone();
    let start = GcUiCommand::StartScenario {
        scenario_id: scenario,
        difficulty: 2,
    };
    command(&mut ai, &mut am, &save_dir, start);
    command(&mut ai, &mut am, &save_dir, GcUiCommand::SkipTurn);
    let mut step = 0;
    while am.galactic.replaying && step < 12 {
        ai.tick_replay(&mut am.galactic, 0.0, &save_dir);
        if am.galactic.replaying {
            s.gc(&format!("21_gc_ai_turn_{step:02}"), &mut am, &ai);
        }
        command(&mut ai, &mut am, &save_dir, GcUiCommand::HurryReplay);
        step += 1;
    }
    if step == 0 {
        missing.push("AI turn (no replay after the turn ended)".into());
    }

    let _ = std::fs::remove_dir_all(&tmp);
    for m in &missing {
        println!("not captured: {m}");
    }
}
