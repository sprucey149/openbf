//! Battle frame rendering, splitscreen view passes, HUD/overlay drawing, and post-frame actions.

use super::{
    apply_pause_action, draw_out, draw_snapshot_notice, lan, scoreboard_model,
    world_objective_draws, App, DrawCmd,
};
use crate::windowed::tracked_velocity;
use core::fmath::FloatExt;
use extensions::runtime::StereoView;
use render::Camera;

pub(super) struct BattleRenderArgs<'a> {
    pub event_loop: &'a winit::event_loop::ActiveEventLoop,
    pub elapsed: f32,
    pub dt: f32,
    pub camera: Camera,
    pub clear: [f64; 4],
    pub credits_handoff: bool,
    pub campaign_popup_up: bool,
    pub egui_pointer_ok: bool,
    pub extra: Vec<DrawCmd>,
    pub skinned: Vec<render::SkinnedDrawCmd>,
    pub see: game::camera_collide::SeeThrough,
    pub hud: Option<ui::hud::HudModel>,
    pub spawn: Option<ui::spawn::SpawnModel>,
    pub icons: ui::input_icons::Icons,
    pub split_cells: Option<Vec<game::split_layout::Cell>>,
    pub split_on: bool,
    pub view_away: Vec<bool>,
    pub split_models: Vec<Option<ui::hud::HudModel>>,
    pub split_spawn_up: Vec<bool>,
    pub menu: Option<ui::menu::MenuModel>,
    pub native_pause: bool,
    pub split_icons: Vec<ui::input_icons::Icons>,
    pub menu_owner: Option<usize>,
    pub split_pause_owner: usize,
    pub lan_menu_view: Option<usize>,
    pub lan_menu_cell: Option<game::split_layout::Cell>,
    pub stereo_view: Option<StereoView>,
    pub frozen: bool,
    pub split_waiting: Vec<(game::split_layout::Cell, String)>,
}

impl App {
    pub(super) fn render_battle_frame(&mut self, args: BattleRenderArgs<'_>) {
        let BattleRenderArgs {
            event_loop,
            elapsed,
            dt,
            camera,
            clear,
            credits_handoff,
            campaign_popup_up,
            egui_pointer_ok,
            mut extra,
            mut skinned,
            see,
            mut hud,
            spawn,
            icons,
            split_cells,
            split_on,
            view_away,
            mut split_models,
            split_spawn_up,
            menu,
            native_pause,
            split_icons,
            menu_owner,
            split_pause_owner,
            lan_menu_view,
            lan_menu_cell,
            stereo_view,
            frozen,
            split_waiting,
        } = args;
        if let (false, Some(r), Some(gpu)) = (credits_handoff, &mut self.renderer, &mut self.gpu) {
            // The graphics tier's look (issue #198), with the
            // governor's steps below it.
            let look = game::graphics_tier::look_for(&self.profile.settings, self.tiers.down);
            gpu.apply_look(r, &look);
            self.fx.tier_lod_bias = look.particle_lod_bias;
            if let Some(vis) = &mut self.soldier_vis {
                vis.set_far_bodies(look.far_bodies);
            }
            // The water moves on the renderer's clock (queue OC).
            if let Err(e) = gpu.animate_water_live(r, camera.position) {
                eprintln!("water: {e:#}");
            }
            // The drawn doors ride the sim's (queue DRV), the bolts
            // the sim's bolts (card FXB).
            match &self.walk {
                Some((walk, _)) => {
                    game::forest::submit_actors(r, &walk.sim);
                    gpu.pose_doors(&walk.sim.doors);
                    gpu.hide_animated(&walk.sim.props);
                    if let Some(poses) = walk.world_instance_poses() {
                        gpu.pose_world_anims(poses);
                    }
                    gpu.pose_turrets(&walk.sim, &walk.vehicle_seats);
                    gpu.pose_stations(&walk.sim);
                    gpu.see_through(&see.props);
                    gpu.pose_ctf(&walk.sim, walk.player);
                    self.holos.advance(walk);
                    let items = self.vehicle_vis.campaign_lights(walk);
                    game::point_light::submit(
                        r,
                        gpu,
                        walk,
                        &mut self.bolts,
                        camera.position,
                        &self.holos,
                        &items,
                    );
                    let flashes = self
                        .soldier_vis
                        .as_ref()
                        .map(|v| {
                            let mut points = v.flash_fire_points(walk);
                            self.deka_vis.fire_points(&walk.sim, &mut points);
                            if let Some(view) = stereo_view {
                                super::xr::place_tracked_muzzle(&view, walk, v, &mut points);
                            }
                            v.flash_draws_at(walk, &points)
                        })
                        .unwrap_or_default();
                    let mut particles = flashes;
                    if let Some(vis) = &self.soldier_vis {
                        particles.extend(vis.saber_draws(walk));
                        if let Some(view) = stereo_view {
                            vis.tracked_saber_draws(walk, view.hand_mounts, &mut particles);
                        }
                    }
                    particles.extend(
                        self.deka_vis
                            .bubbles(&walk.sim, &camera, r.lighting.sun_dir),
                    );
                    particles.extend(self.holos.draws(&gpu.holo, walk, &camera));
                    particles.extend(self.vehicle_vis.campaign_glows(walk, &camera));
                    if let Some(w) = self.weather.as_mut() {
                        // Split: view 0's rain at its cell's aspect and height (B13).
                        particles.extend(match split_cells.as_deref() {
                            Some([c, ..]) => w.frame_draws_sized(
                                r,
                                &camera,
                                tracked_velocity(walk),
                                [c[2], c[3]],
                            ),
                            _ => w.frame_draws(r, &camera, tracked_velocity(walk)),
                        });
                    }
                    // Every further view of a split frame reuses this one's effect
                    // particles (`Fx::share_views`).
                    self.fx.share_views = split_cells.as_ref().is_some_and(|c| c.len() > 1);
                    self.fx.submit_walk(r, &camera, walk, particles);
                }
                None => {
                    r.set_leaf_time(None);
                    r.set_leaf_actors(Vec::new());
                    r.set_bolts(Vec::new());
                    r.set_underwater(None);
                    r.set_particles(Vec::new());
                    r.set_terrain_lights(Default::default());
                }
            }
            // The player's own view: a zoomed turret gunner's
            // building is left out of it (card VTURZ).
            let mut draws: Vec<DrawCmd> = match &self.walk {
                Some((walk, _)) => gpu.view_draws_with_hidden_instances(
                    &walk.sim,
                    walk.player,
                    walk.campaign.as_ref().map(|c| c.hidden_instances()),
                ),
                None => gpu.draws.clone(),
            };
            draws.append(&mut extra);
            let mut reticle_at = None;
            let ext_stereo = if let (Some(ext), Some(view), Some((walk, _))) =
                (&self.display_ext, stereo_view, &self.walk)
            {
                let base_draws = draws.len();
                reticle_at = super::xr::reticle_point(&view, walk, self.soldier_vis.as_ref());
                if let Some(vis) = self.soldier_vis.as_ref() {
                    vis.tracked_draws(walk, view.hand_mounts, &mut draws);
                    if let Some((class, at)) = view.grenade {
                        vis.tracked_grenade_draws(walk, class, at, &mut draws);
                    }
                }
                if let (Some(quad), Some(markers)) = (self.fx_quad, self.world_markers.as_ref()) {
                    draws.extend(world_objective_draws(walk, &view.camera, quad, markers));
                }
                let result = ext.draw_stereo_eyes(r, &view, &draws, &skinned, clear);
                draws.truncate(base_draws);
                if let Err(error) = result {
                    self.failure = Some(error);
                    event_loop.exit();
                    return;
                }
                true
            } else {
                false
            };
            r.capture_flat_frame(
                !ext_stereo
                    && !split_on
                    && self.display_ext.as_ref().is_some_and(|ext| ext.has_frame()),
            );
            if !ext_stereo {
                if let (Some(vis), Some((walk, _))) = (self.soldier_vis.as_ref(), &self.walk) {
                    let (arms, gun) = vis.first_person_draws(walk, &camera);
                    skinned.extend(arms);
                    draws.extend(gun);
                }
            }
            // The PS2's spawn screens (the HUD pass's, card SSELB):
            // the soldier standing in the camera shot.
            let page = spawn
                .as_ref()
                .and_then(|s| s.page.as_ref())
                .filter(|_| self.hud_view.is_some() && !self.cheats.hud_hidden);
            if let Some(vis) = self.soldier_vis.as_ref() {
                let step = if frozen { 0.0 } else { dt };
                // Split: the soldiers stand in P1's UI rectangle, not the window.
                let ui_view = split_cells
                    .as_ref()
                    .and_then(|c| c.first())
                    .map(|cell| game::split_layout::ui_view(camera.fov_y, *cell));
                self.spawn_preview.set_view_aspect(ui_view.map(|v| v.1));
                let preview_camera = render::Camera {
                    fov_y: ui_view.map_or(camera.fov_y, |v| v.0),
                    ..camera
                };
                let (body, gun) = self.spawn_preview.draws_live(
                    r,
                    vis,
                    page,
                    &preview_camera,
                    step,
                    |r, team, class, model, dt| {
                        let c = self
                            .walk
                            .as_ref()?
                            .0
                            .sim
                            .classes
                            .get(usize::from(team))?
                            .get(usize::from(class))?
                            .droideka
                            .as_deref()?;
                        Some(self.deka_vis.preview_draws(r, team, class, c, model, dt))
                    },
                );
                skinned.extend(body);
                draws.extend(gun);
            }
            // The tick's own pose back (card RINT): the menu's
            // actions and the next tick read it.
            if let Some((walk, _)) = self.walk.as_mut() {
                draw_out(&mut self.netplay, walk);
            }
            // Issue #194 B8: every view's camera, once per frame and outside any blend
            // (`game::render_blend::view_camera`); each further view's draw lists and every
            // view's name tags read it. View 0 keeps the camera above (its shake
            // included); each further view turns in its own shake (B13,
            // `Fx::shake_of`). One view: that camera alone.
            let view_cameras: Vec<render::Camera> =
                match (split_cells.as_deref(), self.walk.as_mut()) {
                    (Some(cells), Some((walk, _))) => {
                        let looks = self
                            .split
                            .as_ref()
                            .map(|s| s.looks.clone())
                            .unwrap_or_default();
                        let fx = &self.fx;
                        let mut lan_view = self.netplay.as_mut().map(|n| &mut n.view);
                        (0..cells.len())
                            .map(|i| match i {
                                0 => camera,
                                // Nothing of an away player's is read.
                                _ if view_away.get(i).copied().unwrap_or(false) => {
                                    render::Camera::default()
                                }
                                // A LAN round: their look over their pending inputs
                                // and their predicted pose (B20).
                                _ if lan_view.is_some() => game::render_blend::view_camera_with(
                                    walk,
                                    i,
                                    cells[i],
                                    fx.shake_of(i),
                                    lan_view.as_deref_mut().expect("LAN view"),
                                ),
                                _ => game::render_blend::view_camera(
                                    walk,
                                    i,
                                    cells[i],
                                    &looks.get(i).copied().unwrap_or_default(),
                                    // Their own shake (B13).
                                    fx.shake_of(i),
                                ),
                            })
                            .collect()
                    }
                    _ => vec![camera],
                };
            let hud_hidden = self.cheats.hud_hidden;
            let pad_warning = self.pad_warning.clone();
            let snapshot_notice = self
                .snapshot_notice
                .filter(|(_, shown)| shown.elapsed().as_secs_f32() < 3.0)
                .map(|(saved, _)| saved);
            // BF2's own HUD under the egui lines and the spawn
            // screen (dead, it is the counts and the message box:
            // the line that says who killed you); the `hud` cheat
            // hides it. It is fed either way — a model's event
            // lines are handed over once. Paused, its fades hold.
            let (w, h) = r.size();
            let hud_dt = if self.paused && self.netplay.is_none() {
                0.0
            } else {
                dt
            };
            let end_movie = self.walk.as_ref().is_some_and(|(w, _)| {
                w.round_end
                    .as_ref()
                    .is_some_and(|r| r.playing_movie().is_some())
            });
            // The other players' names over their heads (LAN §5b; split, issue #194 B8),
            // each view's seen from its own camera, handed to that view's HUD model: the
            // HUD pass draws them in the event feed's font under its panels (B22). Shown
            // only where the HUD itself shows: not with the `hud` cheat, under a split
            // Game Menu, behind a spawn screen, for an away player or at the round's end.
            // A LAN Game Menu lays out the menu, not the HUD, so they hide under it too.
            match (&self.walk, &self.netplay, hud.as_mut(), &split_cells) {
                (Some((walk, _)), _, Some(_), Some(cells))
                    if self.profile.settings.splitscreen.name_tags =>
                {
                    let names = &self.names;
                    let name = |slot: u8| Some(names.name_or_default(slot));
                    // A LAN round's menu covers its opener's cell only (B20).
                    let covered_at = |i: usize| {
                        hud_hidden
                            || (split_on && native_pause && lan_menu_view.is_none_or(|v| v == i))
                    };
                    // One per view: a round with fewer views keeps no stale answers.
                    self.name_tags.resize_with(cells.len(), Default::default);
                    for (i, cell) in cells.iter().enumerate() {
                        let shown = !covered_at(i)
                            && !view_away.get(i).copied().unwrap_or(true)
                            && !split_spawn_up.get(i).copied().unwrap_or(true);
                        let (Some(tags), Some(cam)) =
                            (self.name_tags.get_mut(i), view_cameras.get(i))
                        else {
                            continue;
                        };
                        // An away view has no model: its tags still start fresh on return.
                        let Some(Some(model)) = split_models.get_mut(i) else {
                            tags.clear();
                            continue;
                        };
                        if !shown || model.round_end.is_some() {
                            tags.clear();
                            continue;
                        }
                        let viewer = walk.local_unit(i);
                        model.name_tags = game::name_tags::cell_tags(
                            tags, &walk.sim, viewer, cam, *cell, dt, &name,
                        );
                    }
                }
                (Some((walk, _)), Some(n), Some(model), None)
                    if spawn.is_none() && model.round_end.is_none() && !hud_hidden =>
                {
                    // Seated players only, named from the one table (`App.names`,
                    // the session names it was given this frame).
                    let roster = n.roster();
                    let names = &self.names;
                    let name = |slot: u8| {
                        roster
                            .iter()
                            .find(|p| p.slot == slot)
                            .map(|p| names.get(slot).unwrap_or(&p.name).to_owned())
                    };
                    let seen = self.name_tags[0].update(
                        &walk.sim,
                        walk.player,
                        camera.position,
                        dt,
                        &name,
                    );
                    let size = [w as f32, h as f32];
                    model.name_tags = game::name_tags::placed(
                        &seen,
                        camera.view_proj(size[0] / size[1].fmax(1.0)),
                        size,
                    );
                }
                _ => self.name_tags.iter_mut().for_each(|t| t.clear()),
            }
            let mut reticle_shown = false;
            let mut hud_view = match (&mut self.hud_view, &hud) {
                // Split: each view's own HUD, or the Game Menu over them all, is laid out
                // and painted in the views' overlays (`game::split_ui`).
                (Some(hv), Some(_)) if split_on => Some(hv),
                (Some(hv), Some(model)) => {
                    hv.set_icons(icons);
                    if end_movie {
                        hv.update_end_movie([w, h]);
                        Some(hv)
                    } else if let Some(m) = menu.as_ref().filter(|_| native_pause) {
                        hv.update_pause(model, m, &self.pause_menu.animation, [w, h]);
                        Some(hv)
                    } else if let (Some(selected), Some(c)) = (
                        self.campaign_map.filter(|_| !campaign_popup_up),
                        self.walk.as_ref().and_then(|(w, _)| w.campaign.as_ref()),
                    ) {
                        let page = ui::hud_draw::campaign::Model {
                            selected,
                            objectives: c
                                .objectives()
                                .iter()
                                .map(|o| ui::hud_draw::campaign::Objective {
                                    text: self.feed.localize_or_raw(&o.text),
                                    active: o.state == 2,
                                })
                                .collect(),
                            footer: [
                                "game.objectives.showdetails",
                                "game.objectives.showhints",
                                "game.mapdisplay.pressToReturn",
                            ]
                            .map(|key| self.feed.localize_or_raw(key)),
                        };
                        hv.update_campaign_map(model, &page, [w, h]);
                        Some(hv)
                    } else {
                        if ext_stereo {
                            reticle_shown = hv.update_detached_reticle(model, hud_dt, [w, h]);
                        } else {
                            hv.update(model, hud_dt, [w, h]);
                        }
                        game::round_end::hud_pass_drawn(model.round_end.is_some(), hud_hidden)
                            .then_some(hv)
                    }
                }
                _ => None,
            };
            if let (true, Some(view), Some(point), Some(hv), Some(ext)) = (
                reticle_shown,
                stereo_view,
                reticle_at,
                hud_view.as_mut(),
                self.display_ext.as_mut(),
            ) {
                let paint: render::OverlayFn<'_> =
                    &mut |dev, q, enc, view, size| hv.paint_reticle(dev, q, enc, view, size);
                if let Err(error) = ext.set_reticle(r, &view, point, paint) {
                    self.failure = Some(error);
                    event_loop.exit();
                    return;
                }
            }
            if let Some(p) = self.frame_profile.as_mut() {
                p.lap("draws_ms");
            }
            // The world's render scale, the HUD at window resolution:
            // automatic quality (LAN §8b.2, `game::quality_governor`)
            // when on, from the graphics tier's world cap down, then
            // the tier's own steps; off, the tier's world cap (Low
            // Power Resolution folded into the tiers, issue #198 D5).
            // Both move only the renderer, never the sim.
            let auto = self.profile.settings.auto_quality;
            let in_battle = self.walk.is_some();
            self.tiers
                .set_tier(game::graphics_tier::active_tier(&self.profile.settings));
            let cap = game::graphics_tier::look_for(&self.profile.settings, 0).world_cap;
            self.governor.set_top(cap);
            let budget = (in_battle && auto).then(|| {
                let window = &self.window;
                *self.dyn_res_budget_ms.get_or_insert_with(|| {
                    game::dyn_res::display_budget_ms(
                        window
                            .as_ref()
                            .and_then(|w| w.current_monitor())
                            .and_then(|m| m.refresh_rate_millihertz()),
                    )
                })
            });
            let scale = match budget {
                Some(budget) => {
                    use game::quality_governor::TierHook;
                    let tiers = self.tiers.steps();
                    // A joiner replaying the round is busy by design:
                    // its frames say nothing about the GPU.
                    let replaying = self.netplay.as_ref().is_some_and(|n| n.catching_up());
                    // The frame's own work is the main thread's time on
                    // a CPU since the last frame, where the platform
                    // reports it. Without that clock it is the frame's
                    // time less the wait for the window's image, and only
                    // once this platform has shown it waits there (a
                    // frame with time to spare under vsync does): a
                    // driver that blocks in the present instead would
                    // show every GPU-bound frame as busy, so there the
                    // governor is told nothing and treats every slow
                    // frame as the GPU's. The wait is the last present's
                    // (its first view's, in split). `quality_governor`,
                    // CPU-bound rule.
                    let wait = r.acquire_ms() as f32;
                    self.acquire_seen |= wait > 2.0;
                    let cpu_now = game::frame_profile::thread_cpu_ms();
                    let on_cpu = cpu_now
                        .zip(self.governor_cpu.take())
                        .map(|(now, then)| (now - then) as f32);
                    self.governor_cpu = cpu_now;
                    let busy = on_cpu.or_else(|| {
                        (cpu_now.is_none() && self.acquire_seen)
                            .then(|| (elapsed * 1000.0 - wait).fmax(0.0))
                    });
                    let q = if replaying || frozen {
                        self.governor.quality(tiers)
                    } else {
                        self.governor
                            .frame(elapsed * 1000.0, busy, Some(wait), budget, tiers)
                    };
                    let views = split_cells.as_ref().map_or(1, |c| c.len());
                    for note in self.governor.take_notes() {
                        eprintln!("{}", note.line(&self.quality_map, views));
                    }
                    self.tiers.apply(q.tier_down);
                    self.quality_note = Some(q.label());
                    q.scale
                }
                None => {
                    if !auto {
                        self.governor = Default::default();
                        self.tiers.down = 0;
                    }
                    self.governor_cpu = None;
                    self.quality_note = None;
                    self.dyn_res_budget_ms = None;
                    if in_battle {
                        cap
                    } else {
                        1.0
                    }
                }
            };
            r.set_world_scale(scale);
            let mut binding_click = None;
            let net_meter = self
                .netplay
                .as_ref()
                .filter(|_| self.profile.settings.network_meter)
                .map(|n| n.meter.clone());
            let net_banner = self
                .netplay
                .as_ref()
                .and_then(|n| n.banner_text().map(str::to_owned));
            // Not on the spawn screens (Select is the previous
            // class there), under the menu or at the round's end.
            // Split: each view's own board, held on its own pad and drawn in its own
            // cell (issue #194 B9), under the same rules as the single view's, and
            // sized with that cell's HUD.
            let board_k = self.profile.settings.splitscreen.hud_size.k();
            let split_boards: Vec<(game::split_layout::Cell, usize, ui::scoreboard::Scoreboard)> =
                match (&split_cells, self.walk.as_mut(), self.split.as_ref()) {
                    (Some(cells), Some((walk, _)), Some(split))
                        if walk.campaign.is_none() && menu.is_none() =>
                    {
                        let mut boards = Vec::new();
                        for (i, cell) in cells.iter().enumerate() {
                            let Some(model) = split_models.get(i).and_then(Option::as_ref) else {
                                continue;
                            };
                            let feed = match i {
                                0 => Some(&self.feed),
                                _ => self.split_feeds.get(i - 1),
                            };
                            let shown = split.score_holds.get(i).is_some_and(|h| h.shown());
                            if let (true, Some(feed), None, None) =
                                (shown, feed, &model.spawn, &model.round_end)
                            {
                                let titles = model.team_names.clone();
                                let net = self.netplay.as_ref();
                                let board =
                                    walk.with_local(i, |w| scoreboard_model(w, feed, titles, net));
                                boards.push((*cell, i, board));
                            }
                        }
                        boards
                    }
                    _ => Vec::new(),
                };
            let scoreboard = match (&self.walk, &hud) {
                (Some((walk, _)), Some(model))
                    if !split_on
                        && walk.campaign.is_none()
                        && self.score_hold.shown()
                        && spawn.is_none()
                        && menu.is_none()
                        && model.round_end.is_none() =>
                {
                    Some(scoreboard_model(
                        walk,
                        &self.feed,
                        model.team_names.clone(),
                        self.netplay.as_ref(),
                    ))
                }
                _ => None,
            };
            let render_t0 = std::time::Instant::now();
            // `native_pause` already implies a menu (`native_pause && menu.is_some()`
            // above), so this hides the split cells' tags, timer and banner exactly when
            // the single view hides `draw_hud`.
            let split_menu_up = split_on && native_pause && lan_menu_view.is_none();
            // A LAN round's Game Menu covers its opener's cell only (issue #194 B20).
            let menu_cell_of = |i: usize| split_on && native_pause && lan_menu_view == Some(i);
            let hud_k = self.profile.settings.splitscreen.hud_size.k();
            // Split: the cells of players who have left their stats pages, with the
            // names the round still waits for (issue #194).
            let waiting = match split_menu_up {
                true => Vec::new(),
                false => split_waiting
                    .into_iter()
                    .filter(|(c, _)| Some(*c) != lan_menu_cell.filter(|_| native_pause))
                    .collect(),
            };
            let result = match (&mut self.overlay, &self.window, hud) {
                (Some(overlay), Some(window), Some(model)) => {
                    let mut clicked: Vec<ui::menu::MenuAction> = Vec::new();
                    // Each away view's lost-controller notice, painted in its cell's
                    // HUD pass (`SplitUi::lost`) with the button glyphs.
                    let notices: Vec<Option<ui::shell_ps2::players::LostCell>> = match &split_cells
                    {
                        // Under the Game Menu the away cells stay dark without the
                        // notice (it would cover the menu).
                        Some(cells) if !split_menu_up => (0..cells.len())
                            .map(|i| {
                                let away = view_away.get(i).copied().unwrap_or(false);
                                if !away || menu_cell_of(i) {
                                    return None;
                                }
                                let mut lines = super::split::lost_notice({
                                    let slot = self
                                        .walk
                                        .as_ref()
                                        .map_or(i as u8, |(w, _)| w.local_slot_of(i));
                                    // Unnamed: the number from the Players
                                    // screen, as `battle_names` would give.
                                    match (self.names.get(slot), &self.split) {
                                        (Some(n), _) => n.to_owned(),
                                        (None, Some(s)) => super::split::local_name(
                                            &s.seats,
                                            i,
                                            &self.profile.name,
                                            &self.split_profiles,
                                        ),
                                        (None, None) => self.names.name_or_default(slot),
                                    }
                                });
                                // A returning pad asking whose it is: say so.
                                if let Some(l) = super::split::pick_line(
                                    self.split.as_ref(),
                                    self.gilrs.as_ref(),
                                    &self.profile,
                                    &self.split_profiles,
                                    self.icon_device.device(),
                                    i,
                                    &lines.name,
                                ) {
                                    (lines.glyph, lines.action) = (Some(l.0), l.1);
                                }
                                Some(lines)
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    // Split: the fps counter follows the FPS Counter option as in single
                    // player; when it is up, it adds the view count and the previous
                    // frames' render time (the CPU time of the views' draw lists, submits
                    // and present, smoothed) to read the real cost.
                    let split_note = split_cells.as_ref().map(|c| {
                        format!(
                            "{} views, render {:.1} ms{}",
                            c.len(),
                            self.split_render_ms,
                            self.quality_note
                                .as_deref()
                                .map_or(String::new(), |n| format!(" · {n}"))
                        )
                    });
                    let paint = overlay.begin(window, |ctx| {
                        for (cell, text) in &waiting {
                            game::split_ui::draw_waiting_line(ctx, *cell, text);
                        }
                        ui::menu::draw_fps_counter_note(
                            ctx,
                            ui::menu::FpsCounter::from_index(self.profile.settings.fps_counter),
                            self.frame_seconds,
                            split_note.as_deref().or(self.quality_note.as_deref()),
                        );
                        // Split (issue #194 B8): each awake view's round timer and banner
                        // in its own cell, under its team counts.
                        if let (Some(cells), false) =
                            (split_cells.as_ref(), hud_hidden || split_menu_up)
                        {
                            for (i, cell) in cells.iter().enumerate() {
                                if menu_cell_of(i) {
                                    continue;
                                }
                                if let Some(Some(m)) = split_models.get(i) {
                                    let t = game::name_tags::cell_text(ctx, *cell, hud_k);
                                    ui::hud::draw_hud_in(
                                        ctx,
                                        m,
                                        t.rect,
                                        i + 1,
                                        t.scale,
                                        t.timer_at,
                                    );
                                }
                            }
                        }
                        if !hud_hidden && !native_pause && !split_on {
                            ui::hud::draw_hud(ctx, &model);
                            if let Some(s) = &spawn {
                                // The PS2's screen is the HUD pass's;
                                // without one the panel stands in.
                                match hud_view.is_some() {
                                    true => ui::spawn::draw_spawn(ctx, s),
                                    false => ui::spawn::draw_spawn(
                                        ctx,
                                        &ui::spawn::SpawnModel {
                                            page: None,
                                            ..s.clone()
                                        },
                                    ),
                                }
                            }
                        }
                        if let Some(m) = menu.as_ref().filter(|_| !native_pause) {
                            if let Some(b) = m.bindings.as_ref() {
                                binding_click = ui::menu::draw_controls(
                                    ctx,
                                    &b.labels,
                                    m.cursor,
                                    b.capture,
                                    b.message.as_deref(),
                                );
                            } else {
                                clicked = ui::menu::draw_menu(ctx, m);
                            }
                            // Split: the mouse is the keyboard player's; on a menu
                            // someone else drives, its clicks do nothing (as the
                            // native pause's, issue #194 B10).
                            if !egui_pointer_ok {
                                clicked.clear();
                                binding_click = None;
                            }
                        }
                        if let Some(w) = &pad_warning {
                            ui::hud::draw_pad_warning(ctx, w);
                        }
                        if let Some(saved) = snapshot_notice {
                            draw_snapshot_notice(ctx, saved);
                        }
                        if let Some(m) = &net_meter {
                            lan::draw_meter(ctx, m, self.quality_note.as_deref());
                        }
                        if let Some(t) = &net_banner {
                            lan::draw_banner(ctx, t);
                        }
                        if let Some(b) = &scoreboard {
                            ui::scoreboard::draw_scoreboard(ctx, b);
                        }
                        let ppp = ctx.pixels_per_point().fmax(0.1);
                        for (cell, i, b) in &split_boards {
                            let [x, y, w, h] = cell.map(|v| v as f32 / ppp);
                            let rect = ui::egui::Rect::from_min_size(
                                ui::egui::pos2(x, y),
                                ui::egui::vec2(w, h),
                            );
                            ui::scoreboard::draw_scoreboard_in(ctx, rect, i + 1, board_k, b);
                        }
                    });
                    let (n, bytes) = paint.texture_uploads();
                    if n > 0 {
                        render::made::note("egui texture", Some("egui"), bytes, 0.0);
                    }
                    if let Some((walk, _)) = self.walk.as_mut() {
                        // A click sounds as the pad's press of it.
                        let none = ui::menu::MenuInput::default();
                        if let (Some(c), Some(sl)) = (
                            game::pause::pause_sound(none, 0, 0, &clicked),
                            self.sounds.as_mut(),
                        ) {
                            sl.play_2d(self.audio.as_mut(), c.name());
                        }
                        for a in clicked {
                            if let ui::menu::MenuAction::EditBindings(device, context) = a {
                                // Split: the opener's own profile's layouts (B10).
                                self.controls = super::split::controls_for(
                                    &self.profile,
                                    &self.split_profiles,
                                    self.split.as_ref(),
                                    menu_owner,
                                    device,
                                    context,
                                );
                                if self.controls.is_none() {
                                    self.feed.say(
                                        super::split::NO_PROFILE_BINDINGS.to_owned(),
                                        ui::hud::message_color::YELLOW,
                                        walk.sim.tick,
                                    );
                                }
                            }
                            self.restart_clicked |= a == ui::menu::MenuAction::Restart;
                            if let ui::menu::MenuAction::SetWindowMode(m) = a {
                                self.display.requested = Some(m);
                            }
                            let opener = super::menu_actions::acting_local(menu_owner, a);
                            // A LAN round's cheats are the opener's own slot's (issue #194).
                            let lan_opener = super::menu_actions::lan_acting_local(menu_owner, a);
                            // A further player's LAN rows are theirs (B20, as above).
                            if self.netplay.as_mut().is_some_and(|n| {
                                n.opener_pause_action(
                                    walk,
                                    a,
                                    lan_opener,
                                    &mut self.paused,
                                    &mut self.pause_menu,
                                    &mut self.profile,
                                    &mut self.split_profiles,
                                    self.split.as_ref().map(|s| &s.seats),
                                    &mut self.session,
                                )
                            }) {
                                continue;
                            }
                            let act = |w: &mut game::walk::WalkSim| {
                                apply_pause_action(
                                    w,
                                    a,
                                    &mut self.paused,
                                    &mut self.pause_menu,
                                    &mut self.cheats,
                                    &mut self.profile,
                                    &mut self.session,
                                    &mut self.kbm,
                                    &mut self.split_profiles,
                                    self.split.as_mut().map(|s| (&s.seats, &mut s.inputs[..])),
                                    opener,
                                    self.music_voice.as_mut(),
                                )
                            };
                            self.quit_clicked |= walk.with_local(opener, act);
                            if matches!(a, ui::menu::MenuAction::SetRumble(_)) {
                                super::menu_actions::preview_rumble(
                                    self.gilrs.as_mut(),
                                    &self.active_pad,
                                    &mut self.rumble_effect,
                                    &self.profile,
                                    &self.split_profiles,
                                    self.split.as_mut(),
                                    opener,
                                );
                            }
                        }
                    }
                    match (split_cells.as_deref(), self.walk.as_mut()) {
                        (Some(cells), Some((walk, cube))) => {
                            // Split: the egui overlay (pause menu, counters) paints
                            // once, over the whole window, after the last view.
                            let window = r.size();
                            let split_ui = game::split_ui::SplitUi {
                                models: &split_models,
                                icons: &split_icons,
                                dt: hud_dt,
                                hidden: hud_hidden,
                                pause: menu.as_ref().filter(|_| native_pause).map(|m| {
                                    game::split_ui::SplitPause {
                                        owner: split_pause_owner,
                                        menu: m,
                                        anim: &self.pause_menu.animation,
                                        in_view: lan_menu_view,
                                    }
                                }),
                                window: [window.0, window.1],
                                views: cells.len(),
                                hud_k: self.profile.settings.splitscreen.hud_size.k(),
                                lost: &notices,
                            };
                            let looks = self
                                .split
                                .as_ref()
                                .map(|s| s.looks.clone())
                                .unwrap_or_default();
                            // Each view's spawn page, for its soldiers (as view 0's).
                            let split_pages: Vec<Option<ui::spawn_draw::SpawnPage>> = split_models
                                .iter()
                                .map(|m| {
                                    m.as_ref()
                                        .and_then(|m| m.spawn.clone())
                                        .filter(|_| !hud_hidden)
                                })
                                .collect();
                            let mut parts = super::split::ViewParts {
                                walk,
                                cube: *cube,
                                gpu,
                                soldier_vis: self.soldier_vis.as_mut(),
                                vehicle_vis: &mut self.vehicle_vis,
                                deka_vis: &mut self.deka_vis,
                                fx: &mut self.fx,
                                holos: &self.holos,
                                weather: self.weather.as_mut(),
                                bolts: &mut self.bolts,
                                fx_quad: self.fx_quad,
                                fx_sprite: self.fx_sprite,
                                squad_icons: self.squad_icons,
                                previews: &mut self.split_previews,
                                pages: &split_pages,
                                preview_dt: if frozen { 0.0 } else { dt },
                                // A LAN round's views draw their predicted poses (B20).
                                lan_view: self.netplay.as_mut().map(|n| &mut n.view),
                            };
                            super::split::render_views(
                                &mut parts,
                                r,
                                cells,
                                (&draws, &skinned),
                                &view_cameras,
                                &looks,
                                &view_away,
                                clear,
                                Some(&mut |dev, q, enc, view, _size| {
                                    overlay.paint(&paint, dev, q, enc, view, [window.0, window.1])
                                }),
                                Some(&mut |i, cell, dev, q, enc, view| {
                                    if let Some(hv) = hud_view.as_mut() {
                                        split_ui.paint(hv, i, cell, dev, q, enc, view);
                                    }
                                }),
                            )
                            .map_err(anyhow::Error::from)
                        }
                        _ => {
                            let draw_overlay: render::OverlayFn<'_> =
                                &mut |dev, q, enc, view, size| {
                                    if let Some(hv) = hud_view.as_mut() {
                                        hv.paint(dev, q, enc, view, size);
                                    }
                                    overlay.paint(&paint, dev, q, enc, view, size)
                                };
                            super::xr::render_battle(
                                r,
                                &camera,
                                &draws,
                                &skinned,
                                clear,
                                Some(draw_overlay),
                                self.display_ext.as_deref_mut().filter(|_| ext_stereo),
                            )
                        }
                    }
                }
                _ => match (split_cells.as_deref(), self.walk.as_mut()) {
                    (Some(cells), Some((walk, cube))) => {
                        let looks = self
                            .split
                            .as_ref()
                            .map(|s| s.looks.clone())
                            .unwrap_or_default();
                        let mut parts = super::split::ViewParts {
                            walk,
                            cube: *cube,
                            gpu,
                            soldier_vis: self.soldier_vis.as_mut(),
                            vehicle_vis: &mut self.vehicle_vis,
                            deka_vis: &mut self.deka_vis,
                            fx: &mut self.fx,
                            holos: &self.holos,
                            weather: self.weather.as_mut(),
                            bolts: &mut self.bolts,
                            fx_quad: self.fx_quad,
                            fx_sprite: self.fx_sprite,
                            squad_icons: self.squad_icons,
                            previews: &mut self.split_previews,
                            pages: &[],
                            preview_dt: 0.0,
                            lan_view: self.netplay.as_mut().map(|n| &mut n.view),
                        };
                        super::split::render_views(
                            &mut parts,
                            r,
                            cells,
                            (&draws, &skinned),
                            &view_cameras,
                            &looks,
                            &view_away,
                            clear,
                            None,
                            None,
                        )
                        .map_err(anyhow::Error::from)
                    }
                    _ => super::xr::render_battle(
                        r,
                        &camera,
                        &draws,
                        &skinned,
                        clear,
                        None,
                        self.display_ext.as_deref_mut().filter(|_| ext_stereo),
                    ),
                },
            };
            if let Some(p) = self.frame_profile.as_mut() {
                p.lap("render_ms");
                let tick = self.walk.as_ref().map_or(0, |w| w.0.sim.tick);
                p.end(f64::from(dt) * 1000.0, tick, r);
            }
            if split_on {
                let ms = render_t0.elapsed().as_secs_f32() * 1000.0;
                self.split_render_ms += (ms - self.split_render_ms) * 0.1;
                if let Some(hv) = hud_view.as_mut() {
                    hv.select_player(0);
                }
            }
            if let Err(error) = result {
                eprintln!("render: {error:#}");
                self.failure = Some(error);
                self.request_close(super::CloseReason::Error);
                return;
            }
            if let Some(sound) = binding_click.and_then(|row| self.activate_control_row(row)) {
                if let Some(lib) = self.sounds.as_mut() {
                    lib.play_2d(self.audio.as_mut(), sound.name());
                }
            }
        }
        // Without a renderer the draw window above is skipped.
        if let Some((walk, _)) = self.walk.as_mut() {
            draw_out(&mut self.netplay, walk);
        }
        if let (Some(at), Some((walk, _))) = (self.quit_at, self.walk.as_ref()) {
            self.quit_clicked |= walk.sim.tick >= at;
        }
        if std::mem::take(&mut self.restart_clicked) {
            self.restart_round();
        }
        if std::mem::take(&mut self.net_round_over) && self.netplay.is_some() {
            self.net_round_finished();
        }
        if self.quit_clicked {
            self.quit_clicked = false;
            if self.map.is_some() {
                self.request_close(super::CloseReason::Quit);
            } else {
                self.leave_battle();
                // The round's end screens were left: the playlist's
                // next row (§7); a Quit from the pause menu ends it.
                if !std::mem::take(&mut self.round_over) || !self.next_round() {
                    self.playlist.clear();
                    // `[ours]` Back at the main menu: the session's
                    // cheats all go off (CHEAT2).
                    self.cheats.end();
                }
            }
        }
        self.finish_redraw(event_loop);
    }
}
