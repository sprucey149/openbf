//! Splitscreen view rendering, per-view stats pages, pad presence and menu ownership helpers.

use super::{tracked_velocity, walk_draws};
use core::sim::PadState;
use game::split_layout::Cell;
use render::{Camera, DrawCmd, MeshHandle, Renderer, SkinnedDrawCmd};

/// Everything the extra views build from, borrowed from the `App` for one frame.
pub(crate) struct ViewParts<'a> {
    pub walk: &'a mut game::walk::WalkSim,
    pub cube: MeshHandle,
    pub gpu: &'a mut game::viewer::SceneGpu,
    pub soldier_vis: Option<&'a mut game::soldier_vis::SoldierVisuals>,
    pub vehicle_vis: &'a mut game::viewer::VehicleVisuals,
    pub deka_vis: &'a mut game::viewer::DroidekaVisuals,
    pub fx: &'a mut game::fx::Fx,
    pub holos: &'a game::holo::Holos,
    pub weather: Option<&'a mut game::weather::Weather>,
    pub bolts: &'a mut game::bolt_vis::BoltVis,
    pub fx_quad: Option<MeshHandle>,
    pub fx_sprite: Option<render::TextureHandle>,
    pub squad_icons: (Option<render::TextureHandle>, Option<render::TextureHandle>),
    /// Each extra view's own spawn-screen soldiers (`previews[i - 1]` for view `i`), kept
    /// between frames for their clips and the line-up's slide.
    pub previews: &'a mut Vec<game::spawn_preview::Preview>,
    /// Each view's spawn page this frame (its HUD model's), by local index; empty or `None`
    /// where nothing stands (no HUD, the `hud` cheat, alive).
    pub pages: &'a [Option<ui::spawn_draw::SpawnPage>],
    /// The previews' clip step (0 while the game is frozen).
    pub preview_dt: f32,
    /// A LAN round's drawn view (issue #194 B20): each further view draws its own player's
    /// look over their pending inputs and their predicted pose
    /// (`LocalView::draw_in_local`), as view 0 does with `draw_in`. `None`: the held stick's
    /// look ([`build_view`]'s `look`).
    pub lan_view: Option<&'a mut game::netplay::LocalView>,
}

/// Paints view `i`'s UI (`game::split_ui::SplitUi::paint`) into the window's image: called for
/// every view, a player who is away included.
pub(crate) type ViewHud<'a> = &'a mut dyn FnMut(
    usize,
    Cell,
    &wgpu::Device,
    &wgpu::Queue,
    &mut wgpu::CommandEncoder,
    &wgpu::TextureView,
);

/// The lowest seat whose own pad's Start went down this frame: `pressed[i]` is seat `i`'s Start
/// now, `prev` last frame's (updated here, so a held Start counts once).
pub(in crate::windowed) fn seat_start_edge(
    prev: &mut Vec<bool>,
    pressed: &[bool],
) -> Option<usize> {
    prev.resize(pressed.len(), false);
    let edge = (0..pressed.len()).find(|&i| pressed[i] && !prev[i]);
    prev.copy_from_slice(pressed);
    edge
}

/// The stats pages' presses in a frame's menu edge bits (`App::menu_edges`' layout).
pub(in crate::windowed) fn stats_pad(edges: u32) -> ui::stats::Pad {
    ui::stats::Pad {
        up: edges & 1 != 0,
        down: edges & 2 != 0,
        left: edges & 4 != 0,
        right: edges & 8 != 0,
        cross: edges & 16 != 0,
        triangle: edges & 32 != 0,
        l1: edges & game::kbm::MENU_L1 != 0,
        r1: edges & game::kbm::MENU_R1 != 0,
        square: edges & game::kbm::MENU_SQUARE != 0,
    }
}

/// One pad's held menu buttons for the round-end pages, in `App::menu_edges`' bits: the D-pad
/// and the left stick (with `prev`'s latch), South, East and (once the `stats` pages are up)
/// North as Back, West (Square), the shoulders.
pub(super) fn pad_menu_bits(pad: &gilrs::Gamepad<'_>, prev: u32, stats: bool) -> u32 {
    use gilrs::Button;
    let mut now = 0;
    for (b, bit) in [
        (Button::DPadUp, 1),
        (Button::DPadDown, 2),
        (Button::DPadLeft, 4),
        (Button::DPadRight, 8),
        (Button::South, 16),
        (Button::East, 32),
        (Button::LeftTrigger, game::kbm::MENU_L1),
        (Button::RightTrigger, game::kbm::MENU_R1),
        (Button::West, game::kbm::MENU_SQUARE),
    ] {
        if pad.is_pressed(b) {
            now |= bit;
        }
    }
    let stick = input::stick_arms(
        pad.value(gilrs::Axis::LeftStickX),
        pad.value(gilrs::Axis::LeftStickY),
        game::kbm::stick_latch(prev),
    );
    // North is Back only once the stats pages are up, as in `App::menu_edges`: it does not
    // skip the end movie.
    if stats && pad.is_pressed(Button::North) {
        now |= 32;
    }
    now |= stick;
    if stick & 4 != 0 {
        now |= game::kbm::MENU_ADJUST_LEFT;
    }
    if stick & 8 != 0 {
        now |= game::kbm::MENU_ADJUST_RIGHT;
    }
    now
}

/// Each further local player's own stats pages (issue #194 B9), by local index (index 0 is
/// `None`: the first player's are made as in single player): made under `with_local(i)` from
/// their own view's feed (`feeds[i - 1]`: its names, its round and its opening medals, so "me" is
/// their unit and "medals this match" count from their slot) and their own seat's career
/// (`profiles[seats[i]]`, this round already recorded in it). A player away, or with no seat
/// profile (the developer flag), gets the career of nobody: away gets `None`, a profile-less
/// seat an empty career. Tests only: the frame fills the pages in place
/// ([`fill_split_stats_pages`]).
#[cfg(test)]
pub(in crate::windowed) fn split_stats_pages(
    walk: &mut game::walk::WalkSim,
    feeds: &[game::event_feed::EventFeed],
    profiles: &[Option<game::profile::Profile>; 4],
    seats: &[usize],
) -> Vec<Option<ui::stats::StatsScreens>> {
    let mut out = vec![None; walk.local_count()];
    fill_split_stats_pages(walk, feeds, profiles, seats, &mut out);
    out
}

/// [`split_stats_pages`] for only the further players in `out` with none yet who are here now:
/// run every frame the pages are up, so a player whose pad comes back during the stats gets
/// their own pages then. Pages already made are kept (their cursors with them) while their
/// player stays; a player whose pad goes during the stats loses theirs (`SplitState::stats`:
/// `None` while away), so [`game::round_end::RoundEnd::step_views`] no longer waits for them,
/// and gets fresh ones when back.
pub(in crate::windowed) fn fill_split_stats_pages(
    walk: &mut game::walk::WalkSim,
    feeds: &[game::event_feed::EventFeed],
    profiles: &[Option<game::profile::Profile>; 4],
    seats: &[usize],
    out: &mut Vec<Option<ui::stats::StatsScreens>>,
) {
    let n = walk.local_count();
    out.resize(n.max(1), None);
    for (i, slot) in out.iter_mut().enumerate().take(n).skip(1) {
        if walk.is_suspended(i) {
            *slot = None;
            continue;
        }
        if slot.is_some() {
            continue;
        }
        let Some(feed) = feeds.get(i - 1) else {
            continue;
        };
        let none = game::profile::Career::default();
        let career = seats
            .get(i)
            .and_then(|&seat| profiles.get(seat))
            .and_then(Option::as_ref)
            .filter(|_| seats.get(i).is_some_and(|&seat| seat != 0))
            .map_or(&none, |p| &p.career);
        *slot = Some(walk.with_local(i, |w| super::stats_pages(w, feed, career)));
    }
}

/// Which of the window's per-frame pad branches takes a battle frame's pads (`events.rs`), in
/// their order: a LAN split round's Game Menu (the others play on), the Game Menu, the round's
/// end (results, banner, stats: a neutral pad, and split pads are still seated and dropped so a
/// player whose pad comes back during the stats gets their pages and one whose pad goes is not
/// waited for), a popup that holds the game (a mission popup, the campaign map), and play. The
/// round's end comes ahead of the popups: offline it holds the game as one
/// (`App::round_end_held`), and must not lose its seating to that arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::windowed) enum FramePads {
    LanMenu,
    Paused,
    RoundEnd,
    Popup,
    Play,
}

/// [`FramePads`] for this frame: `paused` (the Game Menu is up), `lan_split` (a LAN split
/// round), `popup_up` (a popup or an offline round's end holds the game) and `round_over` (the
/// round has its result).
pub(in crate::windowed) fn frame_pads(
    paused: bool,
    lan_split: bool,
    popup_up: bool,
    round_over: bool,
) -> FramePads {
    match () {
        _ if paused && lan_split => FramePads::LanMenu,
        _ if paused => FramePads::Paused,
        _ if round_over => FramePads::RoundEnd,
        _ if popup_up => FramePads::Popup,
        _ => FramePads::Play,
    }
}

/// Carry out the seats' pad losses and returns on the walk (`game::local_seats::Presence`): a
/// player whose pad is lost is suspended ([`game::walk::WalkSim::suspend_local_player`]: a bot
/// takes their soldier, a rocket or droid they flew is let go, their held views go) and one whose
/// pad is back rejoins behind their spawn screens with the round's career, assist and cheats
/// (`Sim::restore_slot`); of their seat profile only the award-bonus preference is applied again,
/// never its career (`SPLITSCREEN.md` 18.2 B3). Only that player is touched. Returns the players
/// who came back, whose stick state the caller resets. The window runs it on frames whose pads
/// it samples (and at the round's end), never under the Game Menu: there a lost pad only passes
/// the menu on ([`menu_driver`]) and the player is suspended once the game resumes.
pub(in crate::windowed) fn apply_presence<Id: Copy + PartialEq>(
    seats: &game::local_seats::Seats<Id>,
    presence: &mut game::local_seats::Presence,
    away: &mut [Option<game::walk::Suspended>],
    walk: &mut game::walk::WalkSim,
    profiles: &[Option<game::profile::Profile>; 4],
) -> Vec<usize> {
    let mut back = Vec::new();
    for c in presence.pending(seats) {
        match c {
            game::local_seats::Change::Suspend(i) => {
                away[i] = walk.suspend_local_player(i);
                presence.done(c);
                println!("split: player {i} is away");
            }
            game::local_seats::Change::Resume(i) => {
                let Some(gone) = away[i].clone() else {
                    presence.done(c);
                    continue;
                };
                match walk.resume_local_player(i, gone) {
                    Ok(_) => {
                        let slot = usize::from(walk.local_slot_of(i));
                        let seat = seats.seat_number(i);
                        if let Some(p) = profiles
                            .get(seat)
                            .and_then(Option::as_ref)
                            .filter(|_| i > 0 && seat != 0)
                        {
                            walk.sim.set_slot_career_award_bonuses(
                                slot,
                                p.settings.career_awards && !walk.netplay.awards_off,
                            );
                        }
                        walk.sim.open_spawn_screens(slot, false);
                        away[i] = None;
                        presence.done(c);
                        back.push(i);
                        println!("split: player {i} is back, on the spawn screens");
                    }
                    Err(e) => eprintln!("split: player {i} could not rejoin: {e:?}"),
                }
            }
        }
    }
    back
}

/// Who drives a Game Menu opened by `owner` of `players` seats: the owner while they still have
/// a device (`keyboard` is the keyboard's seat, `connected(i)` says seat `i`'s pad is there),
/// else the lowest seat with a connected pad, else the keyboard's seat (the keyboard counts as
/// the lowest seated player when nobody plays on it). A menu is never left with no one.
pub(in crate::windowed) fn menu_driver(
    owner: usize,
    players: usize,
    keyboard: Option<usize>,
    connected: impl Fn(usize) -> bool,
) -> usize {
    if keyboard == Some(owner) || connected(owner) {
        return owner;
    }
    (0..players)
        .find(|&i| connected(i))
        .unwrap_or(keyboard.unwrap_or(0))
}

/// An offline split round, nobody on the keyboard: the seat Esc opens the Game Menu as, whose
/// profile its rows edit. The lowest of `players` seats whose own pad is connected now
/// (`connected(i)`), else the lowest seat not away (`away[i]`, the walk's suspended players),
/// else the first seat: never a player who has gone while one is still here.
pub(in crate::windowed) fn free_keyboard_opener(
    players: usize,
    connected: impl Fn(usize) -> bool,
    away: &[bool],
) -> usize {
    (0..players)
        .find(|&i| connected(i))
        .or_else(|| (0..players).find(|&i| !away.get(i).copied().unwrap_or(false)))
        .unwrap_or(0)
}

/// A LAN split round, nobody on the keyboard: may Esc open the Game Menu? Only once no seated
/// player has their pad (`connected(i)`, for each of `players`): the round runs on under a LAN
/// menu, so one opened by the free keyboard would cover a player who is still playing and whom
/// no pad could close it for. With every pad gone the keyboard is the only way out.
pub(in crate::windowed) fn lan_free_keyboard_opens(
    players: usize,
    connected: impl Fn(usize) -> bool,
) -> bool {
    !(0..players).any(connected)
}

/// A LAN split round's Game Menu, `owner` its opener: does it close now? The round runs on
/// under it, so it is never passed to another player (whose soldier would stand still in the
/// live round while they steer someone else's menu, [`menu_driver`] is offline's rule): it
/// closes once its opener's pad is gone (their bot stands in, `lan_presence`). One the free
/// keyboard opened ([`lan_free_keyboard_opens`]) closes once any seated pad is back.
pub(in crate::windowed) fn lan_menu_closes(
    owner: usize,
    by_free_keyboard: bool,
    players: usize,
    keyboard: Option<usize>,
    connected: impl Fn(usize) -> bool,
) -> bool {
    if by_free_keyboard {
        return (0..players).any(connected);
    }
    keyboard != Some(owner) && !connected(owner)
}

/// The clear colour (linear) of a cell whose player is away.
const DARK: [f64; 4] = [0.003, 0.003, 0.005, 1.0];

/// One extra view's finished inputs for the renderer.
struct Built {
    camera: Camera,
    draws: Vec<DrawCmd>,
    skinned: Vec<SkinnedDrawCmd>,
}

/// Draw every view of this frame: view 0 from the lists the frame handler already built (its
/// camera, shake and spawn preview included), then each further player's view built here from
/// their own camera, `cameras[i]` (issue #194 B8: `game::render_blend::view_camera`, made once
/// per frame by the caller, which the view's name tags read too; `cameras[0]` is view 0's). One submit per view; the last carries `last_overlay` (the egui overlay, over
/// the whole window). The caller has put the tick's own pose back (`draw_out`): each extra view
/// blends the world in again for its build and out before it renders, so a menu action never
/// sees a blended pose.
///
/// A view in `away` is skipped whole (see above).
///
/// Each extra view stands its own spawn-screen soldiers (`ViewParts::previews`), fitted to its
/// UI rectangle as view 0's are (`split_layout::ui_view`).
///
/// Each extra view's camera carries its own shake (`cameras[i]`, from `Fx::shake_of`) and its rain
/// is sized to its cell (issue #194 B13).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_views(
    p: &mut ViewParts<'_>,
    r: &mut Renderer,
    cells: &[Cell],
    view0: (&[DrawCmd], &[SkinnedDrawCmd]),
    cameras: &[Camera],
    looks: &[PadState],
    away: &[bool],
    clear: [f64; 4],
    mut last_overlay: Option<render::OverlayFn<'_>>,
    mut view_hud: Option<ViewHud<'_>>,
) -> Result<(), render::RenderError> {
    let n = cells.len();
    for (i, cell) in cells.iter().enumerate() {
        let slot = render::ViewSlot {
            rect: *cell,
            first: i == 0,
            last: i + 1 == n,
        };
        let mut last = if slot.last { last_overlay.take() } else { None };
        let cell = *cell;
        // The view's own UI paints into its cell (`game::split_ui`: nothing for a player who is
        // away; the Game Menu over every cell rides the last view); the last view then runs the
        // whole-window overlay (egui) over everything.
        let mut compose = |dev: &wgpu::Device,
                           q: &wgpu::Queue,
                           enc: &mut wgpu::CommandEncoder,
                           view: &wgpu::TextureView,
                           size: [u32; 2]| {
            if let Some(h) = view_hud.as_deref_mut() {
                h(i, cell, dev, q, enc, view);
            }
            if let Some(o) = last.as_deref_mut() {
                o(dev, q, enc, view, size);
            }
        };
        let overlay: Option<render::OverlayFn<'_>> = Some(&mut compose);
        let cell = &cell;
        if away.get(i).copied().unwrap_or(false) {
            // A player whose controller is gone: nothing of theirs is read and their cell is
            // drawn empty on a dark clear; the overlay covers it with the notice. The view is
            // still presented in its slot, so the first and last views of the present hold.
            r.render_view(slot, &Camera::default(), &[], &[], DARK, overlay)?;
            continue;
        }
        if i == 0 {
            let camera = cameras.first().copied().unwrap_or_default();
            r.render_view(slot, &camera, view0.0, view0.1, clear, overlay)?;
            continue;
        }
        let look = looks.get(i).copied().unwrap_or_default();
        let camera = cameras.get(i).copied().unwrap_or_default();
        let built = build_view(p, r, i, *cell, &look, camera);
        r.render_view(
            slot,
            &built.camera,
            &built.draws,
            &built.skinned,
            clear,
            overlay,
        )?;
    }
    Ok(())
}

/// Colours the CTF flags (`viewer::pickups::flag_tint`) for the player `w` views: the first
/// player's, or local player `k`'s inside [`game::walk::WalkSim::with_local`]. Every view sets it
/// before its flags draw, since the one `VehicleVisuals` serves every cell.
pub(in crate::windowed) fn set_ctf_viewer(
    vis: &mut game::viewer::VehicleVisuals,
    w: &game::walk::WalkSim,
) {
    vis.set_ctf_viewer(w.sim.unit(w.player).map(|u| u.team));
}

/// Player `i`'s draw lists and renderer state from `camera` (their `view_camera`), with the world
/// blended in as that camera was made.
fn build_view(
    p: &mut ViewParts<'_>,
    r: &mut Renderer,
    i: usize,
    cell: Cell,
    look: &PadState,
    camera: Camera,
) -> Built {
    let aspect = cell[2] as f32 / cell[3].max(1) as f32;
    if p.previews.len() < i {
        p.previews.resize_with(i, Default::default);
    }
    let page = p.pages.get(i).and_then(Option::as_ref);
    p.walk.blend_in();
    let cube = p.cube;
    // Lent out for the build (the closure holds `p`), given back after it.
    let mut lan_view = p.lan_view.take();
    let built = p.walk.with_local(i, |w| {
        match lan_view.as_deref_mut() {
            Some(v) => v.draw_in_local(w),
            None => game::render_blend::blend_in_looking(w, look),
        }
        let mut extra: Vec<DrawCmd> = Vec::new();
        let mut skinned: Vec<SkinnedDrawCmd> = Vec::new();
        walk_draws(cube, w, &mut extra, p.soldier_vis.as_deref());
        let see = w.camera_see_through();
        p.vehicle_vis.set_tick_share(game::render_blend::share(w));
        // The flags are coloured for this view's own side (two-flag CTF), not the first view's.
        set_ctf_viewer(p.vehicle_vis, w);
        extra.extend(p.vehicle_vis.draws(r, &w.sim, &see.vehicles));
        extra.extend(p.vehicle_vis.campaign_flags(w));
        extra.extend(p.vehicle_vis.chunk_draws(p.fx.lit_chunk_poses()));
        p.deka_vis.eye = Some(camera.position);
        extra.extend(p.deka_vis.draws(r, &w.sim));
        if let Some(vis) = p.soldier_vis.as_deref_mut() {
            vis.prepare_view(w, &camera, aspect);
            skinned = vis.draws(w);
            extra.extend(vis.weapon_draws(w));
            extra.extend(vis.cloth_draws(r, w));
        }
        if let Err(e) = p.gpu.animate_water_live(r, camera.position) {
            eprintln!("water: {e:#}");
        }
        game::forest::submit_actors(r, &w.sim);
        p.gpu.see_through(&see.props);
        p.gpu.pose_ctf(&w.sim, w.player);
        let items = p.vehicle_vis.campaign_lights(w);
        game::point_light::submit(r, p.gpu, w, p.bolts, camera.position, p.holos, &items);
        let flashes = p
            .soldier_vis
            .as_deref()
            .map(|v| {
                // Only the soldiers whose flash is up, as view 0's (`flash_draws_at` reads
                // no other unit's point).
                let mut points = v.flash_fire_points(w);
                p.deka_vis.fire_points(&w.sim, &mut points);
                v.flash_draws_at(w, &points)
            })
            .unwrap_or_default();
        let mut particles = flashes;
        if let Some(vis) = p.soldier_vis.as_deref() {
            particles.extend(vis.saber_draws(w));
        }
        particles.extend(p.deka_vis.bubbles(&w.sim, &camera, r.lighting.sun_dir));
        particles.extend(p.holos.draws(&p.gpu.holo, w, &camera));
        particles.extend(p.vehicle_vis.campaign_glows(w, &camera));
        if let Some(weather) = p.weather.as_deref_mut() {
            // Sized to the cell (B13), not the window.
            particles.extend(weather.frame_draws_sized(
                r,
                &camera,
                tracked_velocity(w),
                [cell[2], cell[3]],
            ));
        }
        p.fx.submit_walk(r, &camera, w, particles);
        let mut draws = p.gpu.view_draws_with_hidden_instances(
            &w.sim,
            w.player,
            w.campaign.as_ref().map(|c| c.hidden_instances()),
        );
        draws.append(&mut extra);
        if let Some(vis) = p.soldier_vis.as_deref() {
            let (arms, gun) = vis.first_person_draws(w, &camera);
            skinned.extend(arms);
            draws.extend(gun);
        }
        // The spawn screens' soldiers, in this view's UI rectangle (as view 0's).
        if let Some(vis) = p.soldier_vis.as_deref() {
            let (fov_y, ui_aspect) = game::split_layout::ui_view(camera.fov_y, cell);
            let preview = &mut p.previews[i - 1];
            preview.set_view_aspect(Some(ui_aspect));
            let deka = &mut *p.deka_vis;
            let (body, gun) = preview.draws_live(
                r,
                vis,
                page,
                &Camera { fov_y, ..camera },
                p.preview_dt,
                |r, team, class, model, dt| {
                    let c = w
                        .sim
                        .classes
                        .get(usize::from(team))?
                        .get(usize::from(class))?
                        .droideka
                        .as_deref()?;
                    Some(deka.preview_draws(r, team, class, c, model, dt))
                },
            );
            skinned.extend(body);
            draws.extend(gun);
        }
        if let Some(quad) = p.fx_quad {
            draws.extend(p.fx.draws(quad, p.fx_sprite, &camera));
            let slot = w.sim.units[w.player.index as usize]
                .spec
                .player_slot
                .unwrap_or(0);
            draws.extend(game::squad_vis::squad_draws(
                &w.sim,
                slot,
                quad,
                p.squad_icons.0,
                p.squad_icons.1,
                &camera,
            ));
        }
        // The look preview of this player's own blend goes back before the world's (in a LAN
        // round with the predicted pose, `LocalView::draw_out`).
        match lan_view.as_deref_mut() {
            Some(v) => v.draw_out(w),
            None => w.blend_out(),
        }
        Built {
            camera,
            draws,
            skinned,
        }
    });
    p.lan_view = lan_view;
    p.walk.blend_out();
    built
}
