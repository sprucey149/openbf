//! Galactic Conquest session controller (`GALACTIC_CONQUEST.md` §4.4-§4.10, P6/P7).
//!
//! Owns the active [`galactic::GcState`], installed-map and mod snapshots, save
//! directory persistence (autosave on turn end, pre-battle, and post-battle),
//! AI turn & card-pick automation, read-only handling for saves whose custom era
//! mod is absent, and bidirectional synchronization with `ui::shell_ps2::galactic`.
//!
//! One set of screens serves every way of playing (§4.9): the screens issue
//! the same commands, a mutating command becomes one [`GcAction`], and only
//! its authority differs ([`GcDriver`]): applied here (single player and
//! splitscreen), applied here as the LAN host and sent to every guest in the
//! next lobby state, or sent to the host as a request by a LAN guest and shown
//! when the host's state comes back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use galactic::{
    ai_turn, apply, apply_mod_content, apply_outcome, can_build_fleet, can_buy_card, can_buy_unit,
    choose_battle_card, fleet_cost, list_saves, load_galaxy_def, missing_era_mod, missing_mods,
    move_actions, new_game, next_battle, read_save, scene_positions, write_save, ActionEffect,
    BattleKind, BattleResult, CustomSetup, GcAction, GcBattle, GcDifficulty, GcOutcome, GcSetup,
    GcSetupKind, GcState, LayoutKind, ModEraInput, ModMapInput, ModStamp, SideController,
    SiteOwner, VictoryRule,
};
use manifest::galactic::{BodyKind, GalaxyDef, GalaxyLayer, MapRef, SiteRole};
use game::netplay::gc::{
    commander_seat, GalaxySender, GcEnvelope, GcLanHost, GcLanPeer, GcLanPhase, GcLanSeat,
    GcLogTally, GcRequest,
};
use ui::shell_ps2::galactic::{
    GcBodySummary, GcCardChoice, GcCustomSetup, GcEndSummary, GcExtraInput, GcResultPanel,
    GcResultSummary, GcSaveSummary, GcScreen, GcShopItem, GcSiteSummary,
    GcUiCommand, GcUiState, GcVictoryType,
};

/// Result of handling one [`GcUiCommand`] against [`GcSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GcCommandResult {
    Stay,
    LaunchBattle,
    ReturnToShell,
}

/// One Galactic Conquest advisor request for the shell's voice player (`gc_voice.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum GcVoice {
    /// Play this `mtg_*` line from the galaxy bank, after the others asked with it.
    Say(String),
    /// Stop the line playing and drop the ones waiting.
    Stop,
}

/// Who applies a campaign's actions (module header).
pub(in super::super) enum GcDriver {
    /// This machine alone: single player and splitscreen.
    Local,
    /// This machine is the LAN host: the only authority.
    LanHost(Box<LanHostDriver>),
    /// A LAN guest: actions go to the host, its states come back.
    LanPeer(Box<LanPeerDriver>),
}

/// The LAN host's side of a campaign.
pub(in super::super) struct LanHostDriver {
    pub auth: GcLanHost,
    pub phase: GcLanPhase,
    /// The galaxy delivery, from the sides screen on.
    pub sender: Option<GalaxySender>,
    pub seq: u32,
    /// The last battle's result, numbered, for the guests' result screens.
    pub result: Option<(u32, BattleResult)>,
    /// A battle was asked for and not yet played (no second launch while it loads).
    pub battle_asked: bool,
}

/// A LAN guest's side of a campaign.
pub(in super::super) struct LanPeerDriver {
    /// This machine's slots (its first is its machine).
    pub my_slots: Vec<u8>,
    pub phase: GcLanPhase,
    pub seats: Vec<GcLanSeat>,
    pub tally: GcLogTally,
    /// The last result number this guest has seen (or skipped by joining after it).
    pub result_seen: u32,
    /// Requests for the host, taken by the frame loop.
    pub outbox: Vec<GcRequest>,
    pub host_name: String,
}

/// The seats and phase both LAN drivers share, for the screens.
struct LanView<'a> {
    seats: &'a [GcLanSeat],
    my_slots: Vec<u8>,
    phase: GcLanPhase,
    guest: bool,
}

/// Active Galactic Conquest session living on `App`.
pub(in super::super) struct GcSession {
    pub def: GalaxyDef,
    /// The baked data folder (read through `pak`), for site map keys.
    assets_dir: PathBuf,
    pub installed_maps: BTreeSet<MapRef>,
    pub active_mod_ids: BTreeSet<String>,
    pub active_mod_stamps: Vec<ModStamp>,
    /// Maps custom era id -> supplying mod id (for `GcSetup.era_mod`).
    era_mod_map: BTreeMap<String, String>,
    /// Optional custom era display names from mod `era_overrides`.
    era_display_names: BTreeMap<String, String>,
    /// Scenario id -> its title text (`gc_scenarios.rs`).
    scenario_titles: BTreeMap<String, String>,
    pub state: Option<GcState>,
    /// The manual save last written or loaded. Autosave never writes it: it
    /// has the campaign's own slot ([`autosave_id`]).
    pub save_id: Option<String>,
    pub last_result: Option<BattleResult>,
    pub selected_fleet_body: Option<String>,
    /// The turn and side the fleet was picked up in (`gc_pick.rs`).
    fleet_pick: Option<(u32, u8)>,
    pub splitscreen: bool,
    pub read_only_reason: Option<String>,
    /// Whether the victory cutscene for the current finished campaign has already been checked/queued.
    victory_movie_queued: bool,
    /// Tracks which side `[0, 1]` has already confirmed its card pick for `state.pending`.
    card_picked: [bool; 2],
    /// Cached save summaries for `GcScreen::Saves`.
    cached_saves: Vec<GcSaveSummary>,
    /// Next deterministic-friendly seed offset for new campaigns in this session.
    seed_counter: u64,
    /// Who applies the actions (module header).
    pub driver: GcDriver,
    /// Advisor lines asked for since the shell last took them (`gc_voice.rs`).
    voice: Vec<GcVoice>,
    /// What the voice observer saw last (`gc_voice.rs`).
    voice_seen: voice::VoiceSeen,
    /// Show the AI's turns on the map before carrying on (`gc_replay.rs`);
    /// the windowed game sets it, tests and LAN apply them at once.
    pub show_ai_turns: bool,
    /// The AI turns being shown (`gc_replay.rs`).
    replay: Option<replay::AiReplay>,
}

/// Per-profile Galactic Conquest save directory: `<data_dir>/galactic/<owner_profile>/`.
pub(in super::super) fn saves_dir(data_dir: &Path, owner_profile: &str) -> PathBuf {
    let sanitized: String = owner_profile
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let folder = if sanitized.is_empty() {
        "default"
    } else {
        sanitized.as_str()
    };
    data_dir.join("galactic").join(folder)
}

/// Whether the planet screen lists `site`: every site but a space battle,
/// which only happens when fleets meet. The globe framing counts the same.
pub(super) fn site_is_listed(site: &manifest::galactic::Site) -> bool {
    site.role != SiteRole::Space
}

/// The galaxy screens' extra buttons from a frame's menu edges (§4.13).
/// Square (pad X, keyboard Space) deletes on the save list and ends the
/// turn on the galaxy overview; `step_state` reads the one its screen uses.
pub(in super::super) fn gc_extra_input(edges: u32) -> GcExtraInput {
    let square = edges & game::kbm::MENU_SQUARE != 0;
    GcExtraInput {
        shop: edges & game::kbm::MENU_SHOP != 0,
        prev_fleet: edges & game::kbm::MENU_L1 != 0,
        next_fleet: edges & game::kbm::MENU_R1 != 0,
        zoom_out: edges & game::kbm::MENU_ZOOM_OUT != 0,
        zoom_in: edges & game::kbm::MENU_ZOOM_IN != 0,
        delete: square,
        end_turn: square,
        select_body: None,
        pause: edges & game::kbm::MENU_ESCAPE != 0,
        // [ours] Select / Tab: Help (help.rs in ui).
        help: edges & game::kbm::MENU_MAP != 0,
    }
}

/// Which local seat may drive the Galactic Conquest screen showing now (section 4.9, 4.13), for
/// every way of playing: single player, splitscreen, a LAN host or guest. Seats are the
/// screens' seat ids: the party's seat (0 is P1, the host) as `SideController::Local` keeps
/// them, or on a LAN machine the lobby slot, as `GcLanSeat::slot` keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GcFocus {
    /// Only this seat acts: the host before the campaign starts, the active side's commander
    /// on the galaxy screens, the picking side's commander on the card pick.
    Seat(u8),
    /// LAN: no seat here may act (the acting side's commander is on another machine, or this
    /// machine's side has picked its card). This machine's first seat browses the screens with
    /// their actions off ("Waiting for <name>"), as a one-player machine always has.
    Watch(u8),
    /// Every seat acts for itself: the sides screen, where each seat picks its own side and
    /// the host seat confirms.
    EachSeat,
    /// No local seat acts (an AI side's card pick).
    Nobody,
}

impl GcFocus {
    /// May `seat` drive this screen (act, or browse while watching)?
    pub(in super::super) fn lets(self, seat: u8) -> bool {
        match self {
            GcFocus::Seat(s) | GcFocus::Watch(s) => s == seat,
            GcFocus::EachSeat => true,
            GcFocus::Nobody => false,
        }
    }
}

/// The local seat commanding `side`: its lowest seat (section 4.9). `None` for an AI or LAN
/// side.
pub(in super::super) fn side_commander(state: &GcState, side: u8) -> Option<u8> {
    match &state.sides.get(usize::from(side))?.controller {
        SideController::Local(seats) => seats.iter().copied().min(),
        _ => None,
    }
}

/// The GC side `seat` plays on, if any.
pub(in super::super) fn seat_side(state: &GcState, seat: u8) -> Option<u8> {
    (0..2u8).find(|&side| {
        matches!(&state.sides[usize::from(side)].controller,
            SideController::Local(seats) if seats.contains(&seat))
    })
}

/// This machine's first seat: the host seat (the lowest in `ui.seats`), or on a LAN machine
/// its own slot (the host's 0, a guest's first).
pub(in super::super) fn gc_lead_seat(ui: &GcUiState, gc: Option<&GcSession>) -> u8 {
    match gc.and_then(GcSession::lan_view) {
        Some(lan) => lan.my_slots.first().copied().unwrap_or(0),
        None => ui.seats.iter().map(|s| s.seat).min().unwrap_or(0),
    }
}

/// Who drives the screen `ui` shows, given the session `gc` (`None` or without a campaign
/// before one starts). The one answer for every way of playing:
/// - Before the campaign (scenario list, custom setup, the load list from there): this
///   machine's first seat ([`gc_lead_seat`]).
/// - Sides: each seat for itself ([`GcFocus::EachSeat`]).
/// - Card pick: the commander of the side picking (`ui.card_pick_side`); an AI side picks
///   on its own, so nobody.
/// - Every other screen (overview, body view, shop, GC menu and saves, results): the active
///   side's commander; with an AI active side (a result after its attack), the other side's.
/// - LAN: the acting side's commander (`netplay::gc::commander_seat`) if it is a seat here
///   and this machine may act (`ui.can_act`); otherwise nobody here acts and the first seat
///   watches ([`GcFocus::Watch`]).
pub(in super::super) fn gc_focus(ui: &GcUiState, gc: Option<&GcSession>) -> GcFocus {
    let lead = gc_lead_seat(ui, gc);
    if ui.screen == GcScreen::Sides {
        return GcFocus::EachSeat;
    }
    let state = gc.and_then(|g| g.state.as_ref());
    if let Some(lan) = gc.and_then(GcSession::lan_view) {
        if lan.phase == GcLanPhase::Sides {
            return GcFocus::EachSeat;
        }
        let Some(state) = state.filter(|_| lan.phase == GcLanPhase::Playing) else {
            return GcFocus::Seat(lead);
        };
        let side = if state.pending.is_some() {
            ui.card_pick_side
        } else {
            state.active_side
        };
        let here = commander_seat(lan.seats, side)
            .map(|c| c.slot)
            .filter(|s| lan.my_slots.contains(s));
        return match here {
            Some(slot) if ui.can_act => GcFocus::Seat(slot),
            _ => GcFocus::Watch(lead),
        };
    }
    let Some(state) = state else {
        return GcFocus::Seat(lead);
    };
    let seat = if ui.screen == GcScreen::CardPick {
        side_commander(state, ui.card_pick_side)
    } else {
        let active = state.active_side;
        side_commander(state, active).or_else(|| side_commander(state, 1 - active))
    };
    seat.map_or(GcFocus::Nobody, GcFocus::Seat)
}

/// One local seat's fresh presses this frame, from its own pad or (for the seat holding them)
/// the keyboard.
#[derive(Debug, Clone, Copy, Default)]
pub(in super::super) struct GcSeatPress {
    /// The screens' seat id ([`GcFocus`]).
    pub seat: u8,
    /// The local seat (0-3) the press came from: where its view-only menu is drawn.
    pub pane: u8,
    /// From the keyboard: its Esc (Back) opens the view-only menu as a pad's Start does.
    pub keyboard: bool,
    pub input: ui::menu::MenuInput,
    pub start: bool,
    pub extra: GcExtraInput,
}

/// The local seat the keyboard and mouse act for: the seat holding them, else the host
/// (seat 0), as the free keyboard drives P1 on the Players screen. The same rule in
/// splitscreen and on a LAN machine.
pub(in super::super) fn gc_keyboard_seat<Id: Copy + PartialEq>(
    owners: &input::owners::PadOwners<Id>,
) -> u8 {
    owners.keyboard_player().map_or(0, |i| i as u8)
}

/// The screens' seat id of local seat `local` in `ids` (local seat, screens' seat id); the
/// first seat's when `local` has none.
pub(in super::super) fn gc_seat_id(ids: &[(u8, u8)], local: u8) -> u8 {
    ids.iter()
        .find(|(l, _)| *l == local)
        .or(ids.first())
        .map_or(local, |(_, id)| *id)
}

/// Each local seat's fresh presses this frame. A pad acts for the seat that holds it (an
/// unseated pad for nobody); `keys` (the keyboard's fresh menu edges, held arrows repeating)
/// act for [`gc_keyboard_seat`]. `ids` maps the local seats to the screens' seat ids
/// (splitscreen: themselves; LAN: their slots). Y is the shop, Square ends the turn or
/// deletes a save, L1 and R1 cycle fleets (section 4.13).
pub(in super::super) fn gc_seat_presses<Id: Copy + PartialEq>(
    owners: &input::owners::PadOwners<Id>,
    ids: &[(u8, u8)],
    pads: &[(Id, game::local_seats::PartyPress)],
    keys: u32,
) -> Vec<GcSeatPress> {
    let mut out: Vec<GcSeatPress> = pads
        .iter()
        .filter_map(|(id, p)| {
            let local = owners.player_of(*id)? as u8;
            let seat = ids.iter().find(|(l, _)| *l == local)?.1;
            Some(GcSeatPress {
                seat,
                pane: local,
                keyboard: false,
                input: ui::menu::MenuInput {
                    up: p.up,
                    down: p.down,
                    left: p.left,
                    right: p.right,
                    confirm: p.join,
                    back: p.back,
                },
                start: p.start,
                extra: GcExtraInput {
                    shop: p.north,
                    prev_fleet: p.l1,
                    next_fleet: p.r1,
                    zoom_out: p.l2,
                    zoom_in: p.r2,
                    delete: p.west,
                    end_turn: p.west,
                    select_body: None,
                    pause: false,
                    help: p.select,
                },
            })
        })
        .collect();
    if keys != 0 {
        let local = gc_keyboard_seat(owners);
        out.push(GcSeatPress {
            seat: gc_seat_id(ids, local),
            pane: local,
            keyboard: true,
            input: ui::menu::MenuInput {
                up: keys & 1 != 0,
                down: keys & 2 != 0,
                left: keys & 4 != 0,
                right: keys & 8 != 0,
                confirm: keys & 16 != 0,
                back: keys & 32 != 0,
            },
            start: keys & 64 != 0,
            extra: gc_extra_input(keys),
        });
    }
    out
}

/// The mouse's press on a machine with several seats, acting for `mouse_seat` (the keyboard's,
/// [`gc_keyboard_seat`]; `pane` its local seat) over `target`. Hover writes (the cursor, the
/// site, the highlighted marker) happen only when that seat may drive the screen
/// ([`gc_mouse_drives`]); otherwise the press changes nothing, except on the splitscreen sides
/// screen: a click on the mouse seat's own row flips its side, and the host seat's click on
/// Confirm Sides starts (its Start). The press goes to [`step_gc_seats`] with the pads'.
pub(in super::super) fn gc_pointer_press(
    ui: &mut GcUiState,
    session: Option<&GcSession>,
    mouse_seat: u8,
    pane: u8,
    target: ui::shell_ps2::galactic::GcTarget,
    click: bool,
) -> Option<GcSeatPress> {
    use ui::shell_ps2::galactic::{press_for, GcTarget};
    let mut press = GcSeatPress {
        seat: mouse_seat,
        pane,
        keyboard: true,
        ..Default::default()
    };
    if gc_mouse_drives(ui, session, mouse_seat) {
        let p = press_for(ui, target, click);
        press.input = p.input;
        press.start = p.start;
        press.extra = p.extra;
        return p.any().then_some(press);
    }
    let focus = gc_focus(ui, session);
    if focus != GcFocus::EachSeat || !click {
        return None;
    }
    let row = match target {
        GcTarget::Row(row) | GcTarget::Step { row, .. } => row,
        _ => return None,
    };
    match ui.seats.get(row) {
        // A seat's own row flips its own side.
        Some(seat) if seat.seat == mouse_seat => press.input.confirm = true,
        Some(_) => return None,
        // Confirm Sides: the host seat's Start.
        None if mouse_seat == gc_lead_seat(ui, session) => press.start = true,
        None => return None,
    }
    Some(press)
}

/// Whether the mouse, acting for `mouse_seat`, drives the live screens ([`gc_pointer_press`]).
pub(in super::super) fn gc_mouse_drives(
    ui: &GcUiState,
    session: Option<&GcSession>,
    mouse_seat: u8,
) -> bool {
    match gc_focus(ui, session) {
        GcFocus::EachSeat => {
            session.is_some_and(GcSession::is_lan) && mouse_seat == gc_lead_seat(ui, session)
        }
        f => f.lets(mouse_seat),
    }
}

/// Step the GC screen on a machine with several seats (splitscreen, or a LAN machine with
/// further players) with each seat's own presses:
/// - Sides: each seat flips its own side and the host seat confirms (splitscreen). On a LAN
///   machine the first seat moves the cursor over this machine's rows as a one-player
///   machine does, and each other seat flips its own row.
/// - Elsewhere the presses of the seat [`gc_focus`] lets drive go to the screen as one
///   player's would. Every other seat's Start (the keyboard's Esc) opens its own view-only
///   GC menu (section 4.13); while one is open that seat's presses go to it alone. A seat
///   that gains focus loses its view-only menu, so it starts on the live screens.
pub(in super::super) fn step_gc_seats(
    menus: &mut ui::shell_ps2::ShellMenus,
    session: Option<&GcSession>,
    presses: &[GcSeatPress],
) -> Option<ui::shell_ps2::ShellCommand> {
    let focus = gc_focus(&menus.galactic, session);
    let lead = gc_lead_seat(&menus.galactic, session);
    let campaign = session.is_some_and(|g| g.state.is_some());
    let ui_state = &mut menus.galactic;
    if focus == GcFocus::EachSeat || !campaign {
        ui_state.view_menus.clear();
    } else {
        ui_state.view_menus.retain(|m| !focus.lets(m.seat));
    }
    ui_state.focus_name = match focus {
        GcFocus::Seat(s) => Some(gc_seat_name(ui_state, session, s)),
        GcFocus::Watch(_) => ui_state.waiting_for.clone(),
        _ => None,
    };
    if focus == GcFocus::EachSeat {
        return step_gc_sides(menus, session, lead, presses);
    }
    let mut merged = GcSeatPress::default();
    let mut menu_cmd = None;
    for p in presses {
        if focus.lets(p.seat) {
            merge_press(&mut merged, p);
            continue;
        }
        if !campaign {
            continue;
        }
        if menus.galactic.view_menus.iter().any(|m| m.seat == p.seat) {
            let c = menus.step_galactic_view_menu(p.seat, p.input, p.start);
            menu_cmd = menu_cmd.or(c);
        } else if (p.start && !p.input.confirm) || (p.keyboard && p.input.back) {
            let name = gc_seat_name(&menus.galactic, session, p.seat);
            menus.open_galactic_view_menu(p.seat, p.pane, name);
        }
    }
    let cmd = menus.step_galactic_with_extra(merged.input, merged.start, merged.extra);
    // Leaving (a LAN guest's Leave Game) is this machine's own choice: it comes first.
    menu_cmd.or(cmd)
}

/// The sides screen's presses ([`step_gc_seats`]).
fn step_gc_sides(
    menus: &mut ui::shell_ps2::ShellMenus,
    session: Option<&GcSession>,
    lead: u8,
    presses: &[GcSeatPress],
) -> Option<ui::shell_ps2::ShellCommand> {
    use ui::shell_ps2::ShellCommand;
    let lan = session.is_some_and(GcSession::is_lan);
    let mut cmd = None;
    for p in presses {
        if lan && p.seat == lead {
            cmd = cmd.or(menus.step_galactic_with_extra(p.input, p.start, p.extra));
            continue;
        }
        let side = |m: &ui::shell_ps2::ShellMenus| {
            m.galactic
                .seats
                .iter()
                .find(|s| s.seat == p.seat)
                .map(|s| s.side)
        };
        let before = side(menus);
        let c = menus.step_galactic_sides_for_seat(p.seat, !lan && p.seat == lead, p.input, p.start);
        cmd = cmd.or(c);
        // LAN: the seat's own row goes to the host as the first seat's cursor sends it.
        if let (true, Some(side)) = (lan, side(menus).filter(|s| Some(*s) != before)) {
            cmd = cmd.or(Some(ShellCommand::Galactic(GcUiCommand::SetSeatSide {
                seat: p.seat,
                side,
            })));
        }
    }
    cmd
}

/// Add `p` to the presses of the seat driving the screen.
fn merge_press(merged: &mut GcSeatPress, p: &GcSeatPress) {
    let (a, b) = (&mut merged.input, p.input);
    a.up |= b.up;
    a.down |= b.down;
    a.left |= b.left;
    a.right |= b.right;
    a.confirm |= b.confirm;
    a.back |= b.back;
    merged.start |= p.start;
    let (x, y) = (&mut merged.extra, p.extra);
    x.shop |= y.shop;
    x.prev_fleet |= y.prev_fleet;
    x.next_fleet |= y.next_fleet;
    x.zoom_out |= y.zoom_out;
    x.zoom_in |= y.zoom_in;
    x.delete |= y.delete;
    x.end_turn |= y.end_turn;
    x.help |= y.help;
    x.select_body = x.select_body.or(y.select_body);
}

/// `seat`'s name: its LAN seat's, else its row on the sides screen, else "P<n>".
pub(in super::super) fn gc_seat_name(ui: &GcUiState, gc: Option<&GcSession>, seat: u8) -> String {
    gc.and_then(GcSession::lan_view)
        .and_then(|lan| lan.seats.iter().find(|s| s.slot == seat).map(|s| s.name.clone()))
        .or_else(|| ui.seats.iter().find(|s| s.seat == seat).map(|s| s.name.clone()))
        .unwrap_or_else(|| format!("P{}", u16::from(seat) + 1))
}

/// The campaign's own autosave slot: `<scenario>_auto`, or
/// `custom_<era>_auto` for a custom galaxy, with `lan_` before it for a LAN
/// campaign (so the host's LAN campaign never overwrites its single-player
/// one). Manual saves never get these names (Save As New numbers them per
/// profile), so autosave never overwrites one, whichever save the campaign
/// was loaded from.
pub(in super::super) fn autosave_id(state: &GcState) -> String {
    let lan = if is_lan_state(state) { "lan_" } else { "" };
    match &state.setup.kind {
        GcSetupKind::Scenario(id) => format!("{lan}{id}_auto"),
        GcSetupKind::Custom(c) => format!("{lan}custom_{}_auto", c.era),
    }
}

/// A LAN campaign: some side is commanded over LAN (its save is listed "LAN").
pub(in super::super) fn is_lan_state(state: &GcState) -> bool {
    state
        .sides
        .iter()
        .any(|s| matches!(s.controller, SideController::LanCommander(_)))
}

/// Scan `assets_dir` (and mounted content mods) for installed maps as `MapRef`s.
pub(in super::super) fn installed_maps_in(assets_dir: &Path) -> BTreeSet<MapRef> {
    let mut maps = BTreeSet::new();
    for (key, source_game, _) in game::assets::discover_maps(assets_dir) {
        if key == "tat1" {
            maps.insert(MapRef {
                game: "bf1".into(),
                code: "tat1".into(),
            });
        } else if key == "tat2" {
            maps.insert(MapRef {
                game: "bf2".into(),
                code: "tat2".into(),
            });
        } else if let Some(code) = key.strip_prefix("bf1_") {
            maps.insert(MapRef {
                game: "bf1".into(),
                code: code.to_owned(),
            });
        } else if let Some(code) = key.strip_prefix("bf2_") {
            maps.insert(MapRef {
                game: "bf2".into(),
                code: code.to_owned(),
            });
        } else if source_game.starts_with("mod:") {
            maps.insert(MapRef {
                game: source_game,
                code: key,
            });
        }
    }
    for mounted in game::mods_runtime::active_mods() {
        let game_tag = format!("mod:{}", mounted.mod_id);
        for m in &mounted.maps {
            if !m.map_key.is_empty() {
                maps.insert(MapRef {
                    game: game_tag.clone(),
                    code: m.map_key.clone(),
                });
            }
        }
    }
    maps
}

fn active_mod_stamps_runtime() -> Vec<ModStamp> {
    game::mods_runtime::active_mods()
        .into_iter()
        .map(|m| ModStamp {
            id: m.mod_id,
            version: m.source_fingerprint,
        })
        .collect()
}

/// Victory movie name for a GC winning side (`gcwinrep1`, `gcwincis1`, `gcwinall1`, `gcwinimp1`).
pub(in super::super) fn victory_movie_name(side_code: &str) -> String {
    format!("gcwin{}1", side_code.to_ascii_lowercase())
}

fn parse_overlay_file(path: &Path) -> Option<GalaxyLayer> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("galactic overlay warning ({}): {e}", path.display());
            return None;
        }
    };
    match ron::from_str::<GalaxyLayer>(&text) {
        Ok(layer) => Some(layer),
        Err(e) => {
            eprintln!("galactic overlay parse warning ({}): {e}", path.display());
            None
        }
    }
}

/// Scan `<data_dir>/mods/<mod_id>/galactic.ron` for each active mod (else the overlay
/// `bake mod-convert` imported from the mod's PC Galactic Conquest, in its cache) and
/// `<data_dir>/galactic/overlays/*.ron` for user overlays, parsing each existing file as a
/// [`GalaxyLayer`]. Each layer comes with the mod it belongs to (`None` for a user overlay).
/// Read/parse errors are logged and skipped. An imported overlay is trimmed to `base` first
/// ([`trim_imported_overlay`]), so a stale import never sinks the whole mod merge.
pub(in super::super) fn load_overlays_from_data_dir(
    data_dir: &Path,
    mounted: &[game::mods_runtime::MountedMod],
    base: &GalaxyDef,
) -> Vec<(Option<String>, GalaxyLayer)> {
    let mut overlays = Vec::new();
    let mut imported = Vec::new();
    let mods_root = data_dir.join("mods");
    for m in mounted {
        let by_id = mods_root.join(&m.mod_id).join("galactic.ron");
        let candidate = if by_id.is_file() {
            Some(by_id)
        } else if !m.folder_name.is_empty() && m.folder_name != m.mod_id {
            let by_folder = mods_root.join(&m.folder_name).join("galactic.ron");
            by_folder.is_file().then_some(by_folder)
        } else {
            None
        };
        if let Some(path) = candidate {
            if let Some(layer) = parse_overlay_file(&path) {
                overlays.push((Some(m.mod_id.clone()), layer));
            }
            continue;
        }
        let path = m.cache_dir.join(extensions::mods::MOD_CACHE_GC_OVERLAY);
        if path.is_file() {
            if let Some(layer) = parse_overlay_file(&path) {
                imported.push((m.mod_id.clone(), layer));
            }
        }
    }

    let user_overlays_dir = data_dir.join("galactic").join("overlays");
    if let Ok(entries) = std::fs::read_dir(&user_overlays_dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("ron"))
            })
            .collect();
        paths.sort();
        for path in paths {
            if let Some(layer) = parse_overlay_file(&path) {
                overlays.push((None, layer));
            }
        }
    }

    // Imported overlays come last: a hand-written placement of the same map wins.
    for (mod_id, layer) in imported {
        let placed: BTreeSet<MapRef> = overlays
            .iter()
            .flat_map(|(_, l)| l.bodies.values())
            .flat_map(|b| b.sites.values().map(|s| s.map.clone()))
            .collect();
        let (layer, notes) = trim_imported_overlay(layer, base, &placed);
        for n in notes {
            eprintln!("galactic: imported GC of mod {mod_id}: {n}");
        }
        overlays.push((Some(mod_id), layer));
    }
    overlays
}

/// An imported overlay as the merge can take it: sites only on bodies `base` has, none whose
/// map an earlier overlay already placed, and lanes only between bodies `base` has. The
/// importer checks the same against the galaxy it was baked with; this guards a mod cache
/// that outlived that galaxy. Returns what was left out.
pub(in super::super) fn trim_imported_overlay(
    mut layer: GalaxyLayer,
    base: &GalaxyDef,
    placed: &BTreeSet<MapRef>,
) -> (GalaxyLayer, Vec<String>) {
    let mut notes = Vec::new();
    layer.bodies.retain(|id, body| {
        if !base.bodies.contains_key(id) {
            notes.push(format!(
                "body {id} is not in the galaxy; its sites are left out"
            ));
            return false;
        }
        body.sites.retain(|site_id, site| {
            let keep = !placed.contains(&site.map);
            if !keep {
                notes.push(format!(
                    "site {site_id} is already placed by another overlay"
                ));
            }
            keep
        });
        !body.sites.is_empty()
    });
    layer.lanes.retain(|l| {
        let keep = base.bodies.contains_key(&l.a) && base.bodies.contains_key(&l.b);
        if !keep {
            notes.push(format!(
                "lane {}-{} names a body not in the galaxy",
                l.a, l.b
            ));
        }
        keep
    });
    (layer, notes)
}

/// The custom eras mod overlays declare, as merge inputs (an overlay's sides come before the
/// ones read from the mod's mission files, plan 4.10). A user overlay's eras belong to no mod
/// and are left out.
fn overlay_era_inputs(overlays: &[(Option<String>, GalaxyLayer)]) -> Vec<ModEraInput> {
    let mut out: Vec<ModEraInput> = Vec::new();
    for (mod_id, layer) in overlays {
        for (era_id, era) in &layer.eras {
            let Some(mod_id) = mod_id else {
                eprintln!("galactic: user overlay era {era_id} left out: it names no mod");
                continue;
            };
            if out.iter().any(|e| &e.era_id == era_id) {
                continue;
            }
            let name = |i: usize| {
                if era.side_names[i].is_empty() {
                    side_display_name(&era.sides[i])
                } else {
                    era.side_names[i].clone()
                }
            };
            out.push(ModEraInput {
                mod_id: mod_id.clone(),
                era_id: era_id.clone(),
                sides: era.sides.clone(),
                side_names: [name(0), name(1)],
            });
        }
    }
    out
}

fn resolve_custom_era_sides(
    mounted: &game::mods_runtime::MountedMod,
    map: &extensions::mods::ModMapSummary,
    era_id: &str,
) -> ([String; 2], [String; 2]) {
    for mission in &map.missions {
        if !mission.era.eq_ignore_ascii_case(era_id) || mission.mission_ron.is_empty() {
            continue;
        }
        let path = mounted.cache_dir.join(&mission.mission_ron);
        if let Ok(def) = game::mission::MissionDef::load(&path) {
            let sides = if def.teams.len() >= 2
                && !def.teams[0].faction.is_empty()
                && !def.teams[1].faction.is_empty()
                && !def.teams[0]
                    .faction
                    .eq_ignore_ascii_case(&def.teams[1].faction)
            {
                [
                    def.teams[0].faction.to_ascii_lowercase(),
                    def.teams[1].faction.to_ascii_lowercase(),
                ]
            } else {
                [format!("{era_id}_1"), format!("{era_id}_2")]
            };
            let side_names = match &def.custom_team_names {
                Some([a, b]) if !a.is_empty() && !b.is_empty() => [a.clone(), b.clone()],
                _ => [side_display_name(&sides[0]), side_display_name(&sides[1])],
            };
            return (sides, side_names);
        }
    }
    let sides = [format!("{era_id}_1"), format!("{era_id}_2")];
    let side_names = [side_display_name(&sides[0]), side_display_name(&sides[1])];
    (sides, side_names)
}

/// What the mounted mods add to the galaxy definition.
struct ModInputs {
    maps: Vec<ModMapInput>,
    eras: Vec<ModEraInput>,
    /// Custom era id -> supplying mod id.
    era_mod_map: BTreeMap<String, String>,
    /// Custom era id -> display name from the mod's `era_overrides`.
    era_display_names: BTreeMap<String, String>,
}

fn gather_mod_inputs(
    mounted: &[game::mods_runtime::MountedMod],
    overlay_eras: Vec<ModEraInput>,
) -> ModInputs {
    let mut mod_maps = Vec::new();
    let mut era_mod_map: BTreeMap<String, String> = overlay_eras
        .iter()
        .map(|e| (e.era_id.clone(), e.mod_id.clone()))
        .collect();
    let mut mod_eras = overlay_eras;
    let mut era_display_names = BTreeMap::new();

    for m in mounted {
        for map in &m.maps {
            if !map.map_key.is_empty() {
                mod_maps.push(ModMapInput {
                    mod_id: m.mod_id.clone(),
                    map_code: map.map_key.clone(),
                    name: if map.display_name.is_empty() {
                        map.map_key.clone()
                    } else {
                        map.display_name.clone()
                    },
                    stock_row: map.stock_row.clone(),
                    legacy_code: (!map.legacy_code.is_empty()).then(|| map.legacy_code.clone()),
                    sound_planets: map.sound_planets.clone(),
                });
            }
            for (era_code, ov) in &map.era_overrides {
                if let Some(name) = ov.name.as_deref().filter(|s| !s.is_empty()) {
                    era_display_names
                        .entry(era_code.to_ascii_lowercase())
                        .or_insert_with(|| name.to_owned());
                }
            }
            for era_code in map.modes_custom_eras.keys() {
                let era_id = era_code.to_ascii_lowercase();
                if era_id.is_empty()
                    || era_id == "cw"
                    || era_id == "gcw"
                    || era_mod_map.contains_key(&era_id)
                {
                    continue;
                }
                let (sides, side_names) = resolve_custom_era_sides(m, map, &era_id);
                era_mod_map.insert(era_id.clone(), m.mod_id.clone());
                mod_eras.push(ModEraInput {
                    mod_id: m.mod_id.clone(),
                    era_id,
                    sides,
                    side_names,
                });
            }
        }
    }

    ModInputs {
        maps: mod_maps,
        eras: mod_eras,
        era_mod_map,
        era_display_names,
    }
}

/// The GC difficulty tier (1 Easy .. 4 Elite) for a profile's Options
/// difficulty. Scenario Select, a LAN host's campaign and a custom campaign
/// all start from it, since the GC screens have no difficulty row of their own.
pub(in super::super) fn gc_tier_from_profile(d: core::skill::Difficulty) -> u8 {
    game::shell_ia::ia_level(d) as u8
}

fn difficulty_from_tier(tier: u8) -> GcDifficulty {
    match tier {
        1 => GcDifficulty::Easy,
        2 => GcDifficulty::Normal,
        3 => GcDifficulty::Hard,
        _ => GcDifficulty::Elite,
    }
}

fn victory_from_custom(custom: &GcCustomSetup) -> VictoryRule {
    match custom.victory_type {
        GcVictoryType::TotalConquest => VictoryRule::TotalConquest,
        GcVictoryType::TurnLimit => VictoryRule::TurnLimit(custom.turn_limit),
        GcVictoryType::CreditsLimit => VictoryRule::CreditLimit(custom.credit_limit),
        GcVictoryType::BaseConquest => VictoryRule::BaseConquest,
    }
}

fn victory_goal_label(rule: VictoryRule) -> String {
    match rule {
        VictoryRule::TotalConquest => "Total Conquest".into(),
        VictoryRule::TurnLimit(n) => format!("Turn Limit ({n})"),
        VictoryRule::CreditLimit(c) => {
            format!("Credits Limit ({})", ui::shell_ps2::galactic::gc_credits(c))
        }
        VictoryRule::BaseConquest => "Base Conquest".into(),
    }
}

fn era_display_name(era_id: &str) -> String {
    match era_id {
        "cw" => "Clone Wars".into(),
        "gcw" => "Galactic Civil War".into(),
        other => other.to_owned(),
    }
}

fn side_display_name(code: &str) -> String {
    match code {
        "rep" => "Republic".into(),
        "cis" => "CIS".into(),
        "all" => "Rebels".into(),
        "imp" => "Empire".into(),
        other => other.to_uppercase(), // typography: an unknown code shown as is
    }
}

fn unit_display_name(unit_id: &str) -> String {
    match unit_id {
        "soldier" => "Trooper".into(),
        "assault" => "Heavy Trooper".into(),
        "sniper" => "Sniper".into(),
        "engineer" => "Engineer".into(),
        "officer" => "Officer".into(),
        "special" => "Special Unit".into(),
        "pilot" => "Pilot".into(),
        "marine" => "Marine".into(),
        other => other.to_owned(),
    }
}

fn card_display_name(card_id: &str) -> String {
    card_id
        .split('_')
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn map_source_label(map: &MapRef) -> String {
    match map.game.as_str() {
        "bf1" => "(BF1)".into(),
        "bf2" => "(BF2)".into(),
        other => other
            .strip_prefix("mod:")
            .map_or_else(|| format!("({other})"), |m| format!("({m})")),
    }
}

fn site_display_name(body_name: &str, site_id: &str, map: &MapRef) -> String {
    let code = map.code.as_str();
    let suffix = match (map.game.as_str(), code) {
        ("bf1", "tat1") => "Dune Sea",
        ("bf2", "tat2") => "Mos Eisley",
        ("bf2", "tat3") => "Jabba's Palace",
        ("bf1", "nab1") => "Plains",
        ("bf1", "nab2") | ("bf2", "nab2") => "Theed",
        ("bf1", "kas1") => "Islands",
        ("bf1", "kas2") | ("bf2", "kas2") => "Docks",
        ("bf1", "bes1") => "Platforms",
        ("bf1", "bes2") => "Cloud City",
        ("bf1", "rhn1") => "Harbor",
        ("bf1", "rhn2") => "Citadel",
        ("bf1", "yav1") | ("bf2", "yav1") => "Temple",
        ("bf1", "yav2") => "Arena",
        ("bf2", "tan1") => "Tantive IV",
        ("bf2", "dea1") => "Death Star",
        _ => site_id,
    };
    if suffix == site_id {
        format!("{body_name} ({code})")
    } else {
        suffix.to_owned()
    }
}

impl GcSession {
    /// Load `galactic/galaxy.ron`, merge active mod overlays/maps/custom eras, and scan
    /// installed maps from `assets_dir`.
    pub(in super::super) fn load_from_assets(
        assets_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        Self::load_from_assets_with_data_dir(assets_dir, &game::profile::data_dir(), splitscreen)
    }

    /// Load `galactic/galaxy.ron` with an explicit `data_dir` for mod & user overlays.
    pub(in super::super) fn load_from_assets_with_data_dir(
        assets_dir: &Path,
        data_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        let base_def = load_galaxy_def(&assets_dir.join("galactic/galaxy.ron"))?;
        let installed_maps = installed_maps_in(assets_dir);
        let mounted = game::mods_runtime::active_mods();
        // Mod frontier bodies link to their nearest neighbours by these positions.
        let positions = scene_positions(&assets_dir.join("bf2_gal1")).unwrap_or_else(|e| {
            eprintln!("galactic: no scene positions for mod frontier links: {e}");
            BTreeMap::new()
        });
        let mut session = Self::from_def_and_mods(
            base_def,
            data_dir,
            installed_maps,
            &mounted,
            &positions,
            splitscreen,
        );
        session.assets_dir = assets_dir.to_path_buf();
        session.scenario_titles = scenarios::titles_from_assets(&session.def, assets_dir);
        Ok(session)
    }

    /// Merge overlays, mod maps, and custom eras from `data_dir` and `mounted` into `base_def`.
    pub(in super::super) fn from_def_and_mods(
        base_def: GalaxyDef,
        data_dir: &Path,
        installed_maps: BTreeSet<MapRef>,
        mounted: &[game::mods_runtime::MountedMod],
        scene_positions: &BTreeMap<String, [f32; 3]>,
        splitscreen: bool,
    ) -> Self {
        let tagged = load_overlays_from_data_dir(data_dir, mounted, &base_def);
        let ModInputs {
            maps: mod_maps,
            eras: mod_eras,
            era_mod_map,
            era_display_names,
        } = gather_mod_inputs(mounted, overlay_era_inputs(&tagged));
        let overlays: Vec<GalaxyLayer> = tagged.into_iter().map(|(_, l)| l).collect();

        let def = if overlays.is_empty() && mod_maps.is_empty() && mod_eras.is_empty() {
            base_def
        } else {
            match apply_mod_content(&base_def, &overlays, &mod_maps, &mod_eras, scene_positions) {
                Ok((merged, warnings)) => {
                    for w in warnings {
                        eprintln!("galactic mod warning: {w}");
                    }
                    merged
                }
                Err(e) => {
                    eprintln!("galactic mod merge failed, falling back to base galaxy: {e}");
                    base_def
                }
            }
        };

        let active_mod_ids: BTreeSet<String> = mounted.iter().map(|m| m.mod_id.clone()).collect();
        let active_mod_stamps: Vec<ModStamp> = mounted
            .iter()
            .map(|m| ModStamp {
                id: m.mod_id.clone(),
                version: m.source_fingerprint.clone(),
            })
            .collect();
        let mut session = Self::new_with_def(def, installed_maps, active_mod_ids, splitscreen);
        session.active_mod_stamps = active_mod_stamps;
        session.era_mod_map = era_mod_map
            .into_iter()
            .filter(|(era_id, _)| session.def.eras.contains_key(era_id))
            .collect();
        session.era_display_names = era_display_names;
        session
    }

    /// Construct a session directly from an in-memory `GalaxyDef` (used by tests and `load_from_assets`).
    pub(in super::super) fn new_with_def(
        def: GalaxyDef,
        installed_maps: BTreeSet<MapRef>,
        active_mod_ids: BTreeSet<String>,
        splitscreen: bool,
    ) -> Self {
        let seed_counter = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| (d.as_nanos() as u64) | 1);
        Self {
            def,
            assets_dir: PathBuf::new(),
            installed_maps,
            active_mod_ids,
            active_mod_stamps: active_mod_stamps_runtime(),
            era_mod_map: BTreeMap::new(),
            era_display_names: BTreeMap::new(),
            scenario_titles: BTreeMap::new(),
            state: None,
            save_id: None,
            last_result: None,
            selected_fleet_body: None,
            fleet_pick: None,
            splitscreen,
            read_only_reason: None,
            victory_movie_queued: false,
            card_picked: [false, false],
            cached_saves: Vec::new(),
            seed_counter,
            driver: GcDriver::Local,
            voice: Vec::new(),
            voice_seen: Default::default(),
            show_ai_turns: false,
            replay: None,
        }
    }

    /// Returns the victory cutscene asset name (`gcwin<side>1`) once when the active campaign
    /// has a decided winner, marking it as checked so it is never queued twice.
    pub(in super::super) fn take_victory_movie(&mut self) -> Option<String> {
        if self.victory_movie_queued {
            return None;
        }
        let state = self.state.as_ref()?;
        let winner = state.winner?;
        self.victory_movie_queued = true;
        let side_code = state.galaxy.era.sides.get(winner as usize)?;
        Some(victory_movie_name(side_code))
    }

    fn era_label(&self, era_id: &str) -> String {
        self.era_display_names
            .get(era_id)
            .cloned()
            .unwrap_or_else(|| era_display_name(era_id))
    }

    /// Next launchable battle from `state.pending`, if any.
    pub(in super::super) fn next_battle(&self) -> Option<GcBattle> {
        self.state.as_ref().and_then(next_battle)
    }

    /// The side a battle left early counts as lost for: the side of the seat that chose Quit
    /// (`quitter`, its party seat number), else the only human side, else `fallback_team0_side`.
    pub(in super::super) fn human_side_for_quit(
        &self,
        quitter: Option<u8>,
        fallback_team0_side: u8,
    ) -> u8 {
        let Some(state) = &self.state else {
            return fallback_team0_side;
        };
        if let Some(side) = quitter.and_then(|seat| seat_side(state, seat)) {
            return side;
        }
        let s0_human = matches!(state.sides[0].controller, SideController::Local(_));
        let s1_human = matches!(state.sides[1].controller, SideController::Local(_));
        match (s0_human, s1_human) {
            (true, false) => 0,
            (false, true) => 1,
            _ => fallback_team0_side,
        }
    }

    /// Refresh the cached list of `.gcs` saves from `save_dir`.
    pub(in super::super) fn refresh_saves(&mut self, save_dir: &Path) {
        let paths = list_saves(save_dir).unwrap_or_default();
        let mut summaries = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(state) = read_save(&path) else {
                continue;
            };
            let scenario = match &state.setup.kind {
                GcSetupKind::Scenario(id) => id.clone(),
                GcSetupKind::Custom(_) => "Custom".into(),
            };
            let missing = missing_mods(&state, &self.active_mod_ids);
            let read_only = missing_era_mod(&state, &self.active_mod_ids).is_some();
            summaries.push(GcSaveSummary {
                id: stem.to_owned(),
                name: stem.to_owned(),
                scenario,
                era: era_display_name(&state.galaxy.era_id),
                turn: state.turn,
                splitscreen: state.setup.splitscreen,
                lan: is_lan_state(&state),
                missing_mods: missing,
                read_only,
            });
        }
        self.cached_saves = summaries;
    }

    /// Autosave current state to `save_dir` if writable.
    pub(in super::super) fn autosave(&mut self, save_dir: &Path) {
        if self.read_only_reason.is_some() {
            return;
        }
        let Some(state) = &self.state else {
            return;
        };
        let path = save_dir.join(format!("{}.gcs", autosave_id(state)));
        if let Err(e) = write_save(&path, state) {
            eprintln!("galactic autosave failed ({}): {e}", path.display());
        }
    }

    /// Leaving for the shell: a won campaign is over, so its autosave is
    /// removed (the end screen clears the campaign, main.f3); any other
    /// campaign is autosaved.
    fn autosave_or_clear(&mut self, save_dir: &Path) {
        let Some(state) = self.state.as_ref().filter(|s| s.winner.is_some()) else {
            return self.autosave(save_dir);
        };
        if self.read_only_reason.is_some() {
            return;
        }
        let id = autosave_id(state);
        let _ = std::fs::remove_file(save_dir.join(format!("{id}.gcs")));
        if self.save_id.as_deref() == Some(id.as_str()) {
            self.save_id = None;
        }
    }

    /// Apply a completed battle's outcome, autosave, and advance the UI to `BattleResult` or `CampaignEnd`.
    pub(in super::super) fn apply_battle_outcome(
        &mut self,
        winner_side: u8,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> Result<(), String> {
        let Some(state) = self.state.as_mut() else {
            return Err("no active galactic conquest state".into());
        };
        // The result line needs the battle's attacker, which the outcome clears.
        if let Some(p) = &state.pending {
            self.voice_seen.attacker = Some(p.attacker);
        }
        let result = apply_outcome(state, GcOutcome { winner: winner_side })?;
        let campaign_over = result.campaign_winner.is_some();
        self.last_result = Some(result);
        self.card_picked = [false, false];
        self.lan_note_result();
        self.ensure_selected_fleet();
        self.autosave(save_dir);
        if campaign_over {
            ui.set_screen(GcScreen::CampaignEnd);
        } else {
            ui.set_screen(GcScreen::BattleResult);
        }
        self.sync_ui(ui);
        Ok(())
    }

    /// Populate all display fields of `ui` from the current `GcSession` state.
    pub(in super::super) fn sync_ui(&self, ui: &mut GcUiState) {
        let scenarios =
            scenarios::scenario_options(&self.def, &self.scenario_titles, &self.era_display_names);
        if !scenarios.is_empty() {
            ui.scenarios = scenarios;
        }

        // Custom eras list in deterministic BTreeMap key order.
        let era_names: Vec<String> = self
            .def
            .eras
            .keys()
            .map(|id| self.era_label(id))
            .collect();
        if !era_names.is_empty() {
            ui.custom.eras = era_names;
            if ui.custom.era_index >= ui.custom.eras.len() {
                ui.custom.era_index = 0;
            }
        }

        ui.saves = self.cached_saves.clone();

        let Some(state) = &self.state else {
            return;
        };

        let active = state.active_side;
        let enemy = 1 - active;
        let side_label = |code: &str| {
            state
                .galaxy
                .era
                .side_defs
                .get(code)
                .map(|d| d.name_key.as_str())
                .filter(|k| !k.is_empty() && !k.starts_with("common."))
                .map(str::to_owned)
                .unwrap_or_else(|| side_display_name(code))
        };
        let side_names = [
            side_label(&state.galaxy.era.sides[0]),
            side_label(&state.galaxy.era.sides[1]),
        ];

        let side_codes = [
            state.galaxy.era.sides[0].to_ascii_lowercase(),
            state.galaxy.era.sides[1].to_ascii_lowercase(),
        ];

        ui.active_side = active;
        ui.side_names = side_names.clone();
        ui.side_codes = side_codes.clone();
        ui.active_side_name = side_names[active as usize].clone();
        ui.active_side_code = side_codes[active as usize].clone();
        ui.commander = self
            .splitscreen
            .then(|| side_commander(state, active))
            .flatten()
            .map(|seat| {
                ui.seats
                    .iter()
                    .find(|s| s.seat == seat)
                    .map_or_else(|| format!("Player {}", seat + 1), |s| s.name.clone())
            });
        ui.era_name = self.era_label(&state.galaxy.era_id);
        ui.credits = state.sides[active as usize].credits;
        ui.turn = state.turn;
        ui.victory_goal = victory_goal_label(state.setup.victory);
        ui.fleet_count = state.fleet_count(active) as usize;
        ui.selected_fleet_body = self.picked_fleet().map(str::to_owned);
        ui.fleet_cost = fleet_cost(state, active);
        ui.held_cards = state.sides[active as usize].cards.clone();

        // With a fleet picked, only its own moves count: the Move prompt and
        // the ghost show where that fleet can go.
        let mut legal_moves = move_actions(state);
        if let Some(p) = self.picked_fleet() {
            legal_moves.retain(|m| !matches!(m, GcAction::Move { from, .. } if from != p));
        }

        let texts = planet_text::texts(&self.assets_dir, &self.active_mod_ids);
        let mut bodies = Vec::with_capacity(state.galaxy.bodies.len());
        for (body_id, body) in &state.galaxy.bodies {
            let kind = planet_text::kind_label(body.kind).to_owned();
            let held_by = if state.side_holds_body(body_id, 0) {
                Some(0)
            } else if state.side_holds_body(body_id, 1) {
                Some(1)
            } else {
                None
            };

            let owner_label = if body.kind == BodyKind::Star {
                "Deep Space".to_owned()
            } else if let Some(s) = held_by {
                side_names[s as usize].clone()
            } else if state.side_owns_any_site_on(body_id, 0)
                && state.side_owns_any_site_on(body_id, 1)
            {
                "Contested".to_owned()
            } else {
                "Neutral".to_owned()
            };

            let can_move_here = legal_moves
                .iter()
                .any(|m| matches!(m, GcAction::Move { to, land: None, .. } if to == body_id));

            // Short of credits the build is still offered: pressing it hears the advisor
            // say so, as on the original's fleet screen.
            let can_build_here = match can_build_fleet(state, active, body_id) {
                Ok(_) => true,
                Err(e) => e.starts_with("not enough credits"),
            };
            let neighbors = state
                .galaxy
                .neighbours(body_id)
                .into_iter()
                .map(str::to_owned)
                .collect();

            let mut sites = Vec::new();
            for (site_id, site) in &body.sites {
                if !site_is_listed(site) {
                    continue;
                }
                let st = state.sites.get(site_id);
                let dormant = st.is_some_and(|s| s.dormant);
                let out_of_play = st.is_some_and(|s| s.owner == SiteOwner::OutOfPlay);
                let owner_side = match st.map(|s| s.owner) {
                    Some(SiteOwner::Side(s)) => Some(s),
                    _ => None,
                };
                let site_owner_label = if dormant {
                    "Dormant".to_owned()
                } else if out_of_play {
                    "Destroyed".to_owned()
                } else if let Some(s) = owner_side {
                    side_names[s as usize].clone()
                } else {
                    "Neutral".to_owned()
                };

                let sv = state.galaxy.site_values(site_id);
                let links = state.galaxy.site_links(body_id, site_id);

                let can_land = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Land { body: b, site: s } if b == body_id && s == site_id)
                });
                let can_push_from = legal_moves.iter().find_map(|m| match m {
                    GcAction::Push { from_site, to_site } if to_site == site_id => {
                        Some(from_site.clone())
                    }
                    _ => None,
                });
                let can_move_attack = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Move { to, land: Some(s), .. } if to == body_id && s == site_id)
                });

                sites.push(GcSiteSummary {
                    id: site_id.clone(),
                    map_key: game::gc_battle::catalog_key_for_map(&self.assets_dir, &site.map),
                    name: site_display_name(&body.name, site_id, &site.map),
                    source_label: map_source_label(&site.map),
                    role: match site.role {
                        SiteRole::Ground => "Ground".into(),
                        SiteRole::Orbital => "Orbital".into(),
                        SiteRole::Space => "Space".into(),
                    },
                    owner_label: site_owner_label,
                    owner_side,
                    dormant,
                    out_of_play,
                    is_base: state.galaxy.is_base_site(site_id),
                    victory_credits: sv.victory,
                    defeat_credits: sv.defeat,
                    turn_income: sv.turn,
                    links,
                    can_attack: can_land || can_move_attack || can_push_from.is_some(),
                    can_land,
                    can_push_from,
                });
            }

            bodies.push(GcBodySummary {
                id: body_id.clone(),
                name: body.name.clone(),
                kind,
                owner_label,
                owner_side: held_by,
                held_by,
                has_own_fleet: state.has_fleet(body_id, active),
                has_enemy_fleet: state.has_fleet(body_id, enemy),
                can_move_here,
                can_build_fleet: can_build_here,
                neighbors,
                sites,
                description: planet_text::description(&texts, body_id),
            });
        }

        ui.bodies = bodies;
        if ui.selected_body >= ui.bodies.len() {
            ui.selected_body = 0;
        }
        let site_len = ui.current_body().map_or(0, |b| b.sites.len());
        if ui.selected_site >= site_len {
            ui.selected_site = 0;
        }
        ui.can_build_fleet_here = ui.current_body().is_some_and(|b| b.can_build_fleet);

        // Shop units
        ui.shop_units = state
            .galaxy
            .economy
            .units
            .iter()
            .map(|(unit_id, &cost)| {
                let owned = state.sides[active as usize].owned_units.contains(unit_id);
                let affordable = can_buy_unit(state, active, unit_id).is_ok();
                GcShopItem {
                    id: unit_id.clone(),
                    name: unit_display_name(unit_id),
                    description: if owned {
                        "Unlocked for all battles.".into()
                    } else {
                        format!(
                            "Unlock {} class for {}.",
                            unit_display_name(unit_id),
                            ui::shell_ps2::galactic::gc_credits(cost)
                        )
                    },
                    cost,
                    owned,
                    affordable,
                }
            })
            .collect();
        ui::shell_ps2::galactic::sort_units(&mut ui.shop_units);

        // Shop cards (sorted by Card::order then id)
        let mut cards: Vec<(&String, &manifest::galactic::Card)> =
            state
                .galaxy
                .economy
                .cards
                .iter()
                .filter(|(_, c)| galactic::card_on_sale(c))
                .collect();
        cards.sort_by(|(id_a, a), (id_b, b)| a.order.cmp(&b.order).then_with(|| id_a.cmp(id_b)));
        ui.shop_cards = cards
            .into_iter()
            .map(|(card_id, card)| {
                let affordable = can_buy_card(state, active, card_id).is_ok();
                GcShopItem {
                    id: card_id.clone(),
                    name: card_display_name(card_id),
                    description: format!("Activates {} bonus for one battle.", card_display_name(&card.bonus)),
                    cost: card.cost,
                    owned: false,
                    affordable,
                }
            })
            .collect();

        // Pre-battle card pick choices
        if let Some(pending) = &state.pending {
            let pick_side = self.card_pick_side(state).unwrap_or(pending.attacker);
            ui.card_pick_side = pick_side;
            let role = if pick_side == pending.attacker {
                "Attacker"
            } else {
                "Defender"
            };
            ui.card_pick_role_label = format!("{} ({})", side_names[pick_side as usize], role);
            ui.card_pick_choices = state.sides[pick_side as usize]
                .cards
                .iter()
                .enumerate()
                .filter_map(|(slot, card_opt)| {
                    let card_id = card_opt.as_ref()?;
                    let bonus = state
                        .galaxy
                        .economy
                        .cards
                        .get(card_id)
                        .map(|c| card_display_name(&c.bonus))
                        .unwrap_or_default();
                    Some(GcCardChoice {
                        id: card_id.clone(),
                        name: card_display_name(card_id),
                        description: format!("Bonus: {bonus}"),
                        slot,
                    })
                })
                .collect();
        } else {
            ui.card_pick_choices.clear();
        }

        // Post-battle result summary
        ui.battle_result = self.last_result.as_ref().map(|res| {
            let human_won = self.side_is_mine(state, res.winner);
            // The player's panel first (`ifs_freeform_result`): this
            // machine's side, else side 0 when both or neither are.
            let mine = [0u8, 1].map(|s| self.side_is_mine(state, s));
            let top = u8::from(mine[1] && !mine[0]);
            let panel = |side: u8| {
                let i = usize::from(side);
                let planets = state
                    .galaxy
                    .bodies
                    .keys()
                    .filter(|b| state.side_holds_body(b, side))
                    .count() as u32;
                GcResultPanel {
                    name: side_names[i].clone(),
                    side,
                    won: side == res.winner,
                    battle_credits: res.income.battle_credits[i],
                    planets,
                    // The turn income of every site held, as the PS2's planet credits.
                    planet_credits: res.income.site_income[i],
                    total: res.income.total(side),
                }
            };
            GcResultSummary {
                winner_label: side_names[res.winner as usize].clone(),
                winner_side: res.winner,
                human_won,
                panels: [panel(top), panel(1 - top)],
                campaign_over: res.campaign_winner.is_some(),
            }
        });

        // End-of-campaign summary
        // A guest's log is the last few battles; the host's tally counts them all.
        let tally = match &self.driver {
            GcDriver::LanPeer(p) => p.tally,
            _ => GcLogTally::of(state),
        };
        ui.campaign_end = state.winner.map(|winner| {
            let battles_fought = tally.battles;
            let battles_won = tally.wins[usize::from(winner.min(1))];
            let battle_log = state
                .log
                .iter()
                .map(|e| {
                    let kind = match e.kind {
                        BattleKind::Space => "Space",
                        BattleKind::Ground => "Ground",
                    };
                    format!(
                        "Turn {}: {} at {} - {} victory",
                        e.turn,
                        kind,
                        e.body,
                        side_names[e.winner as usize]
                    )
                })
                .collect();
            GcEndSummary {
                winner_label: side_names[winner as usize].clone(),
                winner_side: winner,
                human_won: self.side_is_mine(state, winner),
                victory_reason: victory_goal_label(state.setup.victory),
                turns_played: state.turn,
                battles_fought,
                battles_won,
                battle_log,
            }
        });

        if let Some(reason) = &self.read_only_reason {
            ui.status_message = Some(reason.clone());
        }
        self.sync_lan_ui(state, ui);
    }

    /// The LAN parts of the screens: the seats on the sides screen, and whether
    /// this machine may act now or waits for someone (single player: always acts).
    fn sync_lan_ui(&self, state: &GcState, ui: &mut GcUiState) {
        let Some(lan) = self.lan_view() else {
            ui.can_act = true;
            ui.waiting_for = None;
            ui.lan_guest = false;
            return;
        };
        ui.lan_guest = lan.guest;
        if lan.phase == GcLanPhase::Sides || ui.screen == GcScreen::Sides {
            ui.seats = lan
                .seats
                .iter()
                .map(|s| ui::shell_ps2::galactic::GcSeatAssignment {
                    seat: s.slot,
                    name: s.name.clone(),
                    side: s.side,
                    editable: !lan.guest || lan.my_slots.contains(&s.slot),
                })
                .collect();
        }
        let picking = state.pending.is_some();
        let side = if picking {
            ui.card_pick_side
        } else {
            state.active_side
        };
        let commander = commander_seat(lan.seats, side);
        let mine = commander.is_some_and(|c| lan.my_slots.contains(&c.slot))
            && !(picking && self.card_picked[usize::from(side.min(1))]);
        ui.can_act = mine && lan.phase == GcLanPhase::Playing && state.winner.is_none();
        ui.waiting_for = (!ui.can_act).then(|| match commander {
            Some(c) if !lan.my_slots.contains(&c.slot) => c.name.clone(),
            Some(_) => "the other side".to_owned(),
            None => "the AI".to_owned(),
        });
        // A guest on the sides screen waits for the host to start.
        if let GcDriver::LanPeer(p) = &self.driver {
            if p.phase == GcLanPhase::Sides {
                ui.waiting_for = Some(p.host_name.clone());
            }
        }
    }

    /// The seats and phase of a LAN campaign, `None` in single player.
    fn lan_view(&self) -> Option<LanView<'_>> {
        match &self.driver {
            GcDriver::Local => None,
            GcDriver::LanHost(h) => Some(LanView {
                seats: h.auth.seats(),
                my_slots: h
                    .auth
                    .seats()
                    .iter()
                    .filter(|s| s.machine == 0)
                    .map(|s| s.slot)
                    .collect(),
                phase: h.phase,
                guest: false,
            }),
            GcDriver::LanPeer(p) => Some(LanView {
                seats: &p.seats,
                my_slots: p.my_slots.clone(),
                phase: p.phase,
                guest: true,
            }),
        }
    }

    /// A side some player on this machine is on (single player: a side local seats command).
    fn side_is_mine(&self, state: &GcState, side: u8) -> bool {
        match self.lan_view() {
            None => matches!(
                state.sides[usize::from(side.min(1))].controller,
                SideController::Local(_)
            ),
            Some(lan) => lan
                .seats
                .iter()
                .any(|s| s.side == side && lan.my_slots.contains(&s.slot)),
        }
    }

    /// The side the card pick screen shows: this machine's own unpicked side
    /// first (LAN: both commanders pick at once), else the next human side to
    /// pick, attacker first.
    fn card_pick_side(&self, state: &GcState) -> Option<u8> {
        let pending = state.pending.as_ref()?;
        let order = [pending.attacker, 1 - pending.attacker];
        let unpicked_human = |s: u8| {
            !self.card_picked[usize::from(s)]
                && state.sides[usize::from(s)].controller != SideController::Ai
        };
        if let Some(lan) = self.lan_view() {
            let mine = order.into_iter().find(|&s| {
                unpicked_human(s)
                    && commander_seat(lan.seats, s).is_some_and(|c| lan.my_slots.contains(&c.slot))
            });
            if mine.is_some() {
                return mine;
            }
        }
        order.into_iter().find(|&s| unpicked_human(s))
    }

    /// Whether this is a LAN campaign, and this machine its host or a guest.
    pub(in super::super) fn is_lan(&self) -> bool {
        !matches!(self.driver, GcDriver::Local)
    }

    pub(in super::super) fn is_lan_host(&self) -> bool {
        matches!(self.driver, GcDriver::LanHost(_))
    }

    pub(in super::super) fn is_lan_peer(&self) -> bool {
        matches!(self.driver, GcDriver::LanPeer(_))
    }

    /// Handle one UI command, mutating `GcState`, running AI turns, autosaving, and syncing `ui`.
    /// The command's own advisor line is asked for from the campaign as it stood before it.
    pub(in super::super) fn handle_command(
        &mut self,
        cmd: GcUiCommand,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) -> GcCommandResult {
        let lines = self.command_voice(&cmd, ui);
        let res = self.apply_command(cmd, ui, save_dir, owner_profile);
        self.voice.extend(lines.into_iter().map(GcVoice::Say));
        res
    }

    fn apply_command(
        &mut self,
        cmd: GcUiCommand,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) -> GcCommandResult {
        ui.status_message = self.read_only_reason.clone();
        if cmd == GcUiCommand::HurryReplay {
            self.hurry_replay();
        }

        // Guard mutating commands when a save is open read-only (missing era mod).
        if self.read_only_reason.is_some()
            && matches!(
                cmd,
                GcUiCommand::MoveFleet { .. }
                    | GcUiCommand::AttackSite { .. }
                    | GcUiCommand::LandSite { .. }
                    | GcUiCommand::PushSite { .. }
                    | GcUiCommand::BuildFleet { .. }
                    | GcUiCommand::BuyUnit { .. }
                    | GcUiCommand::BuyCard { .. }
                    | GcUiCommand::SkipTurn
                    | GcUiCommand::PickCard { .. }
                    | GcUiCommand::SaveGame { .. }
            )
        {
            ui.status_message = self.read_only_reason.clone();
            return GcCommandResult::Stay;
        }

        // A command that changes the campaign is one action, applied by the
        // campaign's authority (module header).
        if let Some(action) = self.command_action(&cmd) {
            return match action {
                Ok(action) => self.submit(action, ui, save_dir),
                Err(e) => {
                    ui.status_message = Some(e);
                    GcCommandResult::Stay
                }
            };
        }

        // The rest are this machine's own screens, but for the LAN setup.
        if self.is_lan_peer()
            && matches!(
                cmd,
                GcUiCommand::StartScenario { .. }
                    | GcUiCommand::StartCustom(_)
                    | GcUiCommand::ConfirmSides(_)
                    | GcUiCommand::SaveGame { .. }
                    | GcUiCommand::LoadGame { .. }
            )
        {
            ui.status_message =
                Some("The host runs this campaign; your copy is in your save list".into());
            return GcCommandResult::Stay;
        }

        match cmd {
            GcUiCommand::StartScenario {
                scenario_id,
                difficulty,
            } => {
                let seed = self.next_seed();
                let era_mod = self
                    .def
                    .scenarios
                    .get(&scenario_id)
                    .and_then(|s| self.era_mod_map.get(&s.era).cloned());
                let setup = GcSetup {
                    kind: GcSetupKind::Scenario(scenario_id.clone()),
                    victory: VictoryRule::TotalConquest,
                    difficulty: difficulty_from_tier(difficulty),
                    seed,
                    mods: self.active_mod_stamps.clone(),
                    era_mod,
                    splitscreen: self.splitscreen,
                };
                match new_game(&self.def, &self.installed_maps, setup, env!("CARGO_PKG_VERSION")) {
                    Ok(mut state) => {
                        if self.is_lan_host() {
                            // Every seat starts on the scenario's side; each moves on the sides screen.
                            let human = state.active_side;
                            self.begin_campaign(state, ui, save_dir);
                            self.lan_enter_sides(ui, |_| Some(human));
                            return GcCommandResult::Stay;
                        }
                        if self.splitscreen && !ui.seats.is_empty() {
                            let human = state.active_side;
                            let seat_ids: Vec<u8> = ui.seats.iter().map(|s| s.seat).collect();
                            state.sides[human as usize].controller = SideController::Local(seat_ids);
                            state.seats = ui
                                .seats
                                .iter()
                                .map(|s| (s.name.clone(), human))
                                .collect();
                        } else if !owner_profile.is_empty() {
                            let human = state.active_side;
                            state.seats.insert(owner_profile.to_owned(), human);
                        }
                        self.begin_campaign(state, ui, save_dir);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Cannot start scenario: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::StartCustom(custom) => {
                self.start_custom_game(&custom, None, ui, save_dir, owner_profile);
                GcCommandResult::Stay
            }
            GcUiCommand::ConfirmSides(pairs) => {
                if self.is_lan_host() {
                    self.lan_confirm_sides(&pairs, ui, save_dir);
                } else {
                    let custom = ui.custom.clone();
                    self.start_custom_game(&custom, Some(&pairs), ui, save_dir, owner_profile);
                }
                GcCommandResult::Stay
            }
            GcUiCommand::SetSeatSide { seat, side } => {
                match &mut self.driver {
                    GcDriver::Local => {}
                    GcDriver::LanHost(h) => {
                        h.auth.set_side(seat, side);
                        h.seq += 1;
                    }
                    GcDriver::LanPeer(p) => {
                        if p.my_slots.contains(&seat) {
                            p.outbox.push(GcRequest::GcSide { slot: seat, side });
                        }
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::SelectBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                if let Some(state) = &self.state {
                    if state.has_fleet(&body_id, state.active_side) && self.picked_fleet().is_none() {
                        self.selected_fleet_body = Some(body_id);
                    }
                }
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::OpenBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                ui.selected_site = 0;
                ui.secondary_cursor = 0;
                ui.screen = GcScreen::BodyView;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CloseBody => {
                ui.screen = GcScreen::GalaxyOverview;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CycleFleet { delta } => {
                if let Some(state) = &self.state {
                    let active = state.active_side;
                    let fleets: Vec<String> = state
                        .fleets
                        .iter()
                        .filter(|(_, f)| f.has(active))
                        .map(|(b, _)| b.clone())
                        .collect();
                    if !fleets.is_empty() {
                        let cur = self
                            .selected_fleet_body
                            .as_deref()
                            .and_then(|b| fleets.iter().position(|x| x == b))
                            .unwrap_or(0) as isize;
                        let next = (cur + delta as isize).rem_euclid(fleets.len() as isize) as usize;
                        self.selected_fleet_body = Some(fleets[next].clone());
                        self.sync_ui(ui);
                        self.focus_selected_fleet_body(ui);
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::PickFleet { body_id } => self.pick_fleet(body_id, ui),
            GcUiCommand::OpenPurchase => {
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::ContinueAfterResult => {
                self.last_result = None;
                if let GcDriver::LanPeer(p) = &mut self.driver {
                    // A guest's result screen is its own: the host's states move it on.
                    let _ = p;
                    self.lan_follow(ui, GcScreen::BattleResult);
                    return GcCommandResult::Stay;
                }
                let (has_winner, has_pending) = self
                    .state
                    .as_ref()
                    .map_or((false, false), |s| (s.winner.is_some(), s.pending.is_some()));
                let res = if has_winner {
                    ui.set_screen(GcScreen::CampaignEnd);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                } else if has_pending {
                    self.begin_card_pick(ui, save_dir)
                } else {
                    self.advance_ai_turns(ui, save_dir)
                };
                self.lan_after_change(ui, ui.screen);
                self.ask_launch(res)
            }
            // The shell opens the shared Options pages over the GC screens.
            GcUiCommand::OpenOptions
            | GcUiCommand::HurryReplay
            | GcUiCommand::NameSave { .. }
            | GcUiCommand::RenameSave { .. } => {
                GcCommandResult::Stay
            }
            GcUiCommand::ReturnToShell | GcUiCommand::QuitToShell => {
                if !self.is_lan_peer() {
                    self.autosave_or_clear(save_dir);
                }
                GcCommandResult::ReturnToShell
            }
            GcUiCommand::OpenSaves { save_mode } => {
                ui.saves_mode_save = save_mode;
                self.refresh_saves(save_dir);
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::SaveGame { save_id } => {
                let Some(state) = &self.state else {
                    ui.status_message = Some("No active campaign to save.".into());
                    return GcCommandResult::Stay;
                };
                // No id: Save As New, a name no save has yet.
                let target_id = save_id.unwrap_or_else(|| {
                    let base = if owner_profile.is_empty() {
                        "save"
                    } else {
                        owner_profile
                    };
                    (self.cached_saves.len() + 1..)
                        .map(|n| format!("{base}_{n}"))
                        .find(|id| !save_dir.join(format!("{id}.gcs")).exists())
                        .expect("an unused save name")
                });
                let path = save_dir.join(format!("{target_id}.gcs"));
                match write_save(&path, state) {
                    Ok(_) => {
                        self.save_id = Some(target_id.clone());
                        self.refresh_saves(save_dir);
                        ui.status_message = Some(format!("Saved {target_id}"));
                        if ui.screen == GcScreen::Saves {
                            ui.set_screen(GcScreen::GcPause);
                        }
                        self.sync_ui(ui);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Save failed: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::LoadGame { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                match read_save(&path) {
                    Ok(mut state) => {
                        self.last_result = None;
                        self.card_picked = [false, false];
                        self.fleet_pick = None;
                        self.save_id = Some(save_id);
                        if let Some(mod_id) = missing_era_mod(&state, &self.active_mod_ids) {
                            let reason = format!("Needs mod {mod_id}");
                            self.read_only_reason = Some(reason.clone());
                            self.state = Some(state);
                            self.ensure_selected_fleet();
                            ui.set_screen(GcScreen::GalaxyOverview);
                            ui.status_message = Some(reason);
                            self.sync_ui(ui);
                            return GcCommandResult::Stay;
                        }
                        self.read_only_reason = None;
                        state.sync_installed_maps(&self.installed_maps);
                        let has_winner = state.winner.is_some();
                        let has_pending = state.pending.is_some();
                        self.victory_movie_queued = has_winner;
                        if self.is_lan_host() {
                            // A saved LAN campaign resumes with this session's seats:
                            // each keeps the side its name had, newcomers the first.
                            let sides = state.seats.clone();
                            self.state = Some(state);
                            self.ensure_selected_fleet();
                            self.lan_enter_sides(ui, |name| sides.get(name).copied());
                            return GcCommandResult::Stay;
                        }
                        self.state = Some(state);
                        self.ensure_selected_fleet();
                        if has_winner {
                            ui.set_screen(GcScreen::CampaignEnd);
                            self.sync_ui(ui);
                            GcCommandResult::Stay
                        } else if has_pending {
                            self.begin_card_pick(ui, save_dir)
                        } else {
                            ui.set_screen(GcScreen::GalaxyOverview);
                            self.sync_ui(ui);
                            self.focus_selected_fleet_body(ui);
                            GcCommandResult::Stay
                        }
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Load failed: {e}"));
                        GcCommandResult::Stay
                    }
                }
            }
            GcUiCommand::DeleteSave { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                if let Err(e) = std::fs::remove_file(&path) {
                    ui.status_message = Some(format!("Delete failed: {e}"));
                } else {
                    if self.save_id.as_deref() == Some(save_id.as_str()) {
                        self.save_id = None;
                    }
                    self.refresh_saves(save_dir);
                    self.sync_ui(ui);
                }
                GcCommandResult::Stay
            }
            // Turned into actions above.
            GcUiCommand::MoveFleet { .. }
            | GcUiCommand::AttackSite { .. }
            | GcUiCommand::LandSite { .. }
            | GcUiCommand::PushSite { .. }
            | GcUiCommand::BuildFleet { .. }
            | GcUiCommand::BuyUnit { .. }
            | GcUiCommand::BuyCard { .. }
            | GcUiCommand::SkipTurn
            | GcUiCommand::PickCard { .. } => GcCommandResult::Stay,
        }
    }

    /// The action a campaign-changing command asks for (`None`: the command
    /// changes only this machine's screens). Every driver builds it the same way.
    fn command_action(&self, cmd: &GcUiCommand) -> Option<Result<GcAction, String>> {
        Some(match cmd.clone() {
            GcUiCommand::MoveFleet { to_body, land_site } => self
                .find_fleet_source_for(&to_body)
                .map(|from| GcAction::Move {
                    from,
                    to: to_body,
                    land: land_site,
                })
                .ok_or_else(|| "No adjacent fleet can move there.".to_owned()),
            GcUiCommand::AttackSite { body_id, site_id } => self
                .resolve_attack_action(&body_id, &site_id)
                .ok_or_else(|| "Cannot attack this site right now.".to_owned()),
            GcUiCommand::LandSite { body_id, site_id } => Ok(GcAction::Land {
                body: body_id,
                site: site_id,
            }),
            GcUiCommand::PushSite { from_site, to_site } => {
                Ok(GcAction::Push { from_site, to_site })
            }
            GcUiCommand::BuildFleet { body_id } => Ok(GcAction::BuildFleet { body: body_id }),
            GcUiCommand::BuyUnit { unit_id } => Ok(GcAction::BuyUnit { unit: unit_id }),
            GcUiCommand::BuyCard { card_id } => Ok(GcAction::BuyCard { card: card_id }),
            GcUiCommand::SkipTurn => Ok(GcAction::Skip),
            GcUiCommand::PickCard { side, card_id } => {
                let state = self.state.as_ref()?;
                if side > 1 {
                    return None;
                }
                let slot = card_id.and_then(|cid| {
                    state.sides[usize::from(side)]
                        .cards
                        .iter()
                        .position(|c| c.as_deref() == Some(cid.as_str()))
                });
                Ok(GcAction::PlayCard { side, slot })
            }
            _ => return None,
        })
    }

    /// One action, by this campaign's authority (module header).
    fn submit(&mut self, action: GcAction, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        match &mut self.driver {
            GcDriver::Local => self.apply_action(action, ui, save_dir),
            GcDriver::LanHost(h) => {
                let Some(state) = self.state.as_ref() else {
                    return GcCommandResult::Stay;
                };
                if h.phase != GcLanPhase::Playing {
                    return GcCommandResult::Stay;
                }
                if let Err(e) = h.auth.authorize(state, 0, &action) {
                    ui.status_message = Some(format!("{e:#}"));
                    return GcCommandResult::Stay;
                }
                let res = self.apply_action(action, ui, save_dir);
                self.lan_after_change(ui, ui.screen);
                self.ask_launch(res)
            }
            GcDriver::LanPeer(p) => {
                if p.phase != GcLanPhase::Playing {
                    return GcCommandResult::Stay;
                }
                if let GcAction::PlayCard { side, .. } = action {
                    // Picked: wait for the other side's card, not a second press.
                    self.card_picked[usize::from(side.min(1))] = true;
                }
                p.outbox.push(GcRequest::GcAction(action));
                ui.status_message = None;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
        }
    }

    /// Apply one action here (single player, or the LAN host's own or a
    /// guest's checked one): the rules, the card picks, the AI's turns that
    /// follow, the autosave and the screens.
    fn apply_action(&mut self, action: GcAction, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        let Some(state) = self.state.as_mut() else {
            return GcCommandResult::Stay;
        };
        match action {
            GcAction::PlayCard { side, slot } => {
                if side > 1 {
                    return GcCommandResult::Stay;
                }
                if let Err(e) = apply(state, GcAction::PlayCard { side, slot }) {
                    ui.status_message = Some(e);
                    return GcCommandResult::Stay;
                }
                self.card_picked[usize::from(side)] = true;
                if self.card_picked[0] && self.card_picked[1] {
                    self.autosave(save_dir);
                    self.sync_ui(ui);
                    GcCommandResult::LaunchBattle
                } else {
                    ui.cursor = 0;
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
            }
            GcAction::BuildFleet { body } => {
                match apply(state, GcAction::BuildFleet { body: body.clone() }) {
                    Ok(_) => {
                        self.autosave(save_dir);
                        self.selected_fleet_body = Some(body);
                        self.fleet_pick = None;
                        self.sync_ui(ui);
                    }
                    Err(e) => ui.status_message = Some(e),
                }
                GcCommandResult::Stay
            }
            action => match apply(state, action) {
                Ok(ActionEffect::BattleQueued) => {
                    self.card_picked = [false, false];
                    self.begin_card_pick(ui, save_dir)
                }
                Ok(ActionEffect::TurnEnded) => {
                    self.ensure_selected_fleet();
                    self.autosave(save_dir);
                    self.advance_ai_turns(ui, save_dir)
                }
                Ok(ActionEffect::CampaignEnded(_)) => {
                    self.autosave(save_dir);
                    ui.set_screen(GcScreen::CampaignEnd);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
                Ok(ActionEffect::Purchased | ActionEffect::CardSelected) => {
                    self.autosave(save_dir);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
                Err(e) => {
                    ui.status_message = Some(e);
                    GcCommandResult::Stay
                }
            },
        }
    }

    /// The card picks before a queued battle: the AI picks for its sides; a
    /// human side picks on the card pick screen. Every side picked: launch.
    fn begin_card_pick(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        let mut played = Vec::new();
        if let Some(state) = self.state.as_mut() {
            if let Some(pending) = &state.pending {
                let attacker = pending.attacker;
                let defender = 1 - attacker;
                for side in [attacker, defender] {
                    if self.card_picked[side as usize] {
                        continue;
                    }
                    if state
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.cards[side as usize].is_some())
                    {
                        self.card_picked[side as usize] = true;
                        continue;
                    }
                    if state.sides[side as usize].controller == SideController::Ai {
                        let slot = choose_battle_card(state, side);
                        played.push(replay::played_card(state, side, slot));
                        let _ = apply(state, GcAction::PlayCard { side, slot });
                        self.card_picked[side as usize] = true;
                    }
                }
            }
        }

        if self.card_picked[0] && self.card_picked[1] {
            self.autosave(save_dir);
            self.sync_ui(ui);
            return GcCommandResult::LaunchBattle;
        }

        ui.set_screen(GcScreen::CardPick);
        self.sync_ui(ui);
        replay::show_played(ui, &played);
        GcCommandResult::Stay
    }

    // -----------------------------------------------------------------------
    // LAN (module header; `netplay::gc` for the wire and the command rule)
    // -----------------------------------------------------------------------

    /// This session as the LAN host's, its seats `seats` (setup comes first).
    pub(in super::super) fn make_lan_host(&mut self, seats: Vec<GcLanSeat>) {
        self.driver = GcDriver::LanHost(Box::new(LanHostDriver {
            auth: GcLanHost::new(seats),
            phase: GcLanPhase::Setup,
            sender: None,
            seq: 0,
            result: None,
            battle_asked: false,
        }));
    }

    /// This session as a LAN guest's.
    pub(in super::super) fn make_lan_peer(&mut self, my_slots: Vec<u8>, host_name: String) {
        self.driver = GcDriver::LanPeer(Box::new(LanPeerDriver {
            my_slots,
            phase: GcLanPhase::Setup,
            seats: Vec::new(),
            tally: GcLogTally::default(),
            result_seen: 0,
            outbox: Vec::new(),
            host_name,
        }));
    }

    /// A new or loaded campaign is in play here: fresh flags, the autosave, the galaxy.
    fn begin_campaign(&mut self, state: GcState, ui: &mut GcUiState, save_dir: &Path) {
        self.state = Some(state);
        self.save_id = None;
        self.last_result = None;
        self.read_only_reason = None;
        self.victory_movie_queued = false;
        self.card_picked = [false, false];
        self.fleet_pick = None;
        self.ensure_selected_fleet();
        // The LAN host saves once its sides are LAN's (`lan_confirm_sides`),
        // so its single-player autosave of the same scenario is never touched.
        if !self.is_lan_host() {
            self.autosave(save_dir);
        }
        ui.set_screen(GcScreen::GalaxyOverview);
        self.sync_ui(ui);
        self.focus_selected_fleet_body(ui);
    }

    /// The host's campaign is built: every seat picks a side (`side_of` gives
    /// each seated name its first side), the galaxy starts going out.
    fn lan_enter_sides(&mut self, ui: &mut GcUiState, side_of: impl Fn(&str) -> Option<u8>) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let first = state.active_side;
        for seat in h.auth.seats().to_vec() {
            h.auth
                .set_side(seat.slot, side_of(&seat.name).unwrap_or(first));
        }
        h.auth.apply_controllers(state);
        h.phase = GcLanPhase::Sides;
        h.result = None;
        h.battle_asked = false;
        h.seq += 1;
        match GalaxySender::new(&state.galaxy) {
            Ok(mut sender) => {
                for s in h.auth.seats() {
                    if s.machine != 0 {
                        sender.add_machine(s.machine);
                    }
                }
                h.sender = Some(sender);
            }
            Err(e) => {
                ui.status_message = Some(format!("Cannot send this galaxy: {e:#}"));
                h.sender = None;
            }
        }
        ui.set_screen(GcScreen::Sides);
        self.sync_ui(ui);
    }

    /// The host starts: the seats' sides decide each side's commander (a
    /// side with no human is the AI's), and play begins.
    fn lan_confirm_sides(&mut self, pairs: &[(u8, u8)], ui: &mut GcUiState, save_dir: &Path) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        for &(slot, side) in pairs {
            h.auth.set_side(slot, side);
        }
        h.auth.apply_controllers(state);
        h.phase = GcLanPhase::Playing;
        h.seq += 1;
        self.card_picked = [false, false];
        self.ensure_selected_fleet();
        self.autosave(save_dir);
        self.lan_follow(ui, GcScreen::Sides);
    }

    /// After a change on the host: the next state number, and the host's own
    /// screens follow the campaign (`prev`: the screen it was on).
    fn lan_after_change(&mut self, ui: &mut GcUiState, prev: GcScreen) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            h.seq += 1;
            self.lan_follow(ui, prev);
        }
    }

    /// A launch asked for on the LAN host is asked once until it is played.
    fn ask_launch(&mut self, res: GcCommandResult) -> GcCommandResult {
        if let (GcCommandResult::LaunchBattle, GcDriver::LanHost(h)) = (res, &mut self.driver) {
            h.battle_asked = true;
        }
        res
    }

    /// LAN screens follow the campaign: the sides screen, the end, an unseen
    /// result, the card pick of a queued battle; otherwise the screen this
    /// machine was browsing (`prev`) stays.
    pub(in super::super) fn lan_follow(&mut self, ui: &mut GcUiState, prev: GcScreen) {
        let Some(lan) = self.lan_view() else {
            return;
        };
        let phase = lan.phase;
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let target = if phase == GcLanPhase::Sides {
            GcScreen::Sides
        } else if state.winner.is_some() {
            GcScreen::CampaignEnd
        } else if self.last_result.is_some() {
            GcScreen::BattleResult
        } else if state.pending.is_some() {
            GcScreen::CardPick
        } else if matches!(
            prev,
            GcScreen::CardPick
                | GcScreen::BattleResult
                | GcScreen::CampaignEnd
                | GcScreen::Sides
                | GcScreen::ScenarioSelect
                | GcScreen::CustomSetup
        ) {
            GcScreen::GalaxyOverview
        } else {
            prev
        };
        self.ensure_selected_fleet();
        if target == ui.screen {
            self.sync_ui(ui);
            return;
        }
        if target == prev {
            ui.screen = prev;
        } else {
            ui.set_screen(target);
        }
        self.sync_ui(ui);
        if ui.screen == GcScreen::GalaxyOverview {
            self.focus_selected_fleet_body(ui);
        }
    }

    /// The host applies a guest machine's action, if that machine holds the
    /// command it needs.
    pub(in super::super) fn lan_apply_remote(
        &mut self,
        machine: u8,
        action: GcAction,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> Result<GcCommandResult, String> {
        let GcDriver::LanHost(h) = &self.driver else {
            return Err("not the LAN host".into());
        };
        if h.phase != GcLanPhase::Playing {
            return Err("the campaign has not started".into());
        }
        let state = self.state.as_ref().ok_or("no campaign")?;
        h.auth
            .authorize(state, machine, &action)
            .map_err(|e| format!("{e:#}"))?;
        let prev = ui.screen;
        let status = ui.status_message.take();
        let res = self.apply_action(action, ui, save_dir);
        // Another machine's error is not this one's to read.
        ui.status_message = status;
        self.lan_after_change(ui, prev);
        Ok(self.ask_launch(res))
    }

    /// The host moves a seat on the sides screen for a guest machine (its own seats only).
    pub(in super::super) fn lan_set_remote_side(&mut self, machine: u8, slot: u8, side: u8, ui: &mut GcUiState) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let own = h.auth.seats().iter().any(|s| s.slot == slot && s.machine == machine);
        if own && h.phase == GcLanPhase::Sides && h.auth.set_side(slot, side) {
            h.seq += 1;
            self.sync_ui(ui);
        }
    }

    /// A guest machine joined the host's campaign: its seats join the side
    /// with fewer humans among the sides humans already hold (an AI side
    /// stays the AI's), or the side their names had in this campaign.
    pub(in super::super) fn lan_seat_machine(&mut self, seats: Vec<GcLanSeat>, ui: &mut GcUiState) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let machine = seats.first().map(|s| s.machine);
        for mut seat in seats {
            if h.auth.side_of(seat.slot).is_some() {
                continue;
            }
            let known = self.state.as_ref().and_then(|s| s.seats.get(&seat.name).copied());
            let count = |side: u8| h.auth.seats().iter().filter(|s| s.side == side).count();
            let held = [count(0) > 0, count(1) > 0];
            seat.side = known.unwrap_or(match held {
                [true, true] => u8::from(count(1) < count(0)),
                [false, true] => 1,
                _ => 0,
            });
            h.auth.seat(seat);
        }
        if let (Some(m), Some(sender)) = (machine, h.sender.as_mut()) {
            sender.add_machine(m);
        }
        h.seq += 1;
        if h.phase == GcLanPhase::Playing {
            if let Some(state) = self.state.as_mut() {
                h.auth.apply_controllers(state);
            }
        }
        self.sync_ui(ui);
    }

    /// A guest's player left the host's campaign: its seat goes (and the
    /// galaxy delivery to its machine once none of its seats is left), and
    /// command of its side passes on, or to the AI. Returns whether anything
    /// changed.
    pub(in super::super) fn lan_remove_slot(&mut self, slot: u8, ui: &mut GcUiState, save_dir: &Path) -> bool {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return false;
        };
        let Some(machine) = h.auth.seats().iter().find(|s| s.slot == slot).map(|s| s.machine) else {
            return false;
        };
        if machine == 0 {
            return false;
        }
        h.auth.remove_slot(slot);
        if !h.auth.seats().iter().any(|s| s.machine == machine) {
            if let Some(sender) = h.sender.as_mut() {
                sender.remove_machine(machine);
            }
        }
        h.seq += 1;
        if h.phase == GcLanPhase::Playing {
            if let Some(state) = self.state.as_mut() {
                h.auth.apply_controllers(state);
            }
            self.autosave(save_dir);
        }
        let prev = ui.screen;
        self.lan_follow(ui, prev);
        true
    }

    /// A guest's galaxy report (`GcRequest::GcGalaxy`).
    pub(in super::super) fn lan_galaxy_report(&mut self, machine: u8, digest: &str, missing: &[u16]) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            if let Some(sender) = h.sender.as_mut() {
                sender.on_report(machine, digest, missing);
            }
        }
    }

    /// The host's work between frames: the AI's turns and card picks when no
    /// human has to act first (after a start, a load, a leave). Waits while
    /// the host reads a battle's result, as single player's Continue does.
    pub(in super::super) fn lan_host_tick(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        let GcDriver::LanHost(h) = &self.driver else {
            return GcCommandResult::Stay;
        };
        if h.phase != GcLanPhase::Playing
            || self.last_result.is_some()
            || ui.screen == GcScreen::BattleResult
        {
            return GcCommandResult::Stay;
        }
        let asked = h.battle_asked;
        let Some(state) = self.state.as_ref() else {
            return GcCommandResult::Stay;
        };
        if state.winner.is_some() {
            return GcCommandResult::Stay;
        }
        let prev = ui.screen;
        let res = match &state.pending {
            None => {
                if let GcDriver::LanHost(h) = &mut self.driver {
                    h.battle_asked = false;
                }
                if state.sides[usize::from(state.active_side.min(1))].controller
                    != SideController::Ai
                {
                    return GcCommandResult::Stay;
                }
                self.advance_ai_turns(ui, save_dir)
            }
            Some(_) if asked => return GcCommandResult::Stay,
            Some(p) => {
                let ai_unpicked = [p.attacker, 1 - p.attacker].into_iter().any(|s| {
                    !self.card_picked[usize::from(s)]
                        && state.sides[usize::from(s)].controller == SideController::Ai
                });
                if !(ai_unpicked || self.card_picked == [true, true]) {
                    return GcCommandResult::Stay;
                }
                self.begin_card_pick(ui, save_dir)
            }
        };
        self.lan_after_change(ui, prev);
        self.ask_launch(res)
    }

    /// The launch asked for could not happen (the map did not load): ask
    /// again only after the campaign moves.
    pub(in super::super) fn lan_battle_played(&mut self) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            h.battle_asked = false;
        }
    }

    /// The host's envelope for this frame's lobby state (`netplay::gc`).
    pub(in super::super) fn lan_envelope(&mut self, now_s: f64) -> Option<GcEnvelope> {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return None;
        };
        let state = match (&self.state, h.phase) {
            (Some(s), GcLanPhase::Sides | GcLanPhase::Playing) => s,
            _ => return Some(GcEnvelope::setup()),
        };
        let sender = h.sender.as_mut()?;
        let (m, tally) = game::netplay::gc::wire_state(state);
        Some(GcEnvelope {
            phase: h.phase,
            digest: sender.digest().to_owned(),
            chunks: sender.total(),
            chunk: sender.chunk_at(now_s),
            seats: h.auth.seats().to_vec(),
            seq: h.seq,
            state: Some(Box::new(m)),
            tally,
            card_picked: self.card_picked,
            result: h.result.clone(),
        })
    }

    /// A guest takes the host's latest envelope (the galaxy is `peer`'s).
    pub(in super::super) fn lan_receive(&mut self, peer: &GcLanPeer, ui: &mut GcUiState) {
        let Some(env) = peer.envelope() else {
            return;
        };
        let first = self.state.is_none();
        let GcDriver::LanPeer(p) = &mut self.driver else {
            return;
        };
        p.phase = env.phase;
        p.seats.clone_from(&env.seats);
        p.tally = env.tally;
        if env.phase == GcLanPhase::Setup {
            self.state = None;
            return;
        }
        let Ok(state) = peer.snapshot_state() else {
            return;
        };
        if let Some((seq, res)) = &env.result {
            // A result from before this guest arrived is not news to it.
            if first {
                p.result_seen = *seq;
            } else if *seq > p.result_seen {
                p.result_seen = *seq;
                self.last_result = Some(res.clone());
            }
        }
        self.card_picked = env.card_picked;
        self.state = Some(state);
        let prev = ui.screen;
        self.lan_follow(ui, prev);
    }

    /// A guest's requests for the host, taken by the frame loop.
    pub(in super::super) fn take_lan_requests(&mut self) -> Vec<GcRequest> {
        match &mut self.driver {
            GcDriver::LanPeer(p) => std::mem::take(&mut p.outbox),
            _ => Vec::new(),
        }
    }

    /// The host applied a battle's outcome: the guests' result screens get it, numbered.
    fn lan_note_result(&mut self) {
        if let (GcDriver::LanHost(h), Some(res)) = (&mut self.driver, &self.last_result) {
            let n = h.result.as_ref().map_or(0, |(n, _)| *n) + 1;
            h.result = Some((n, res.clone()));
            h.battle_asked = false;
            h.seq += 1;
        }
    }

    /// This guest machine's side (its first seat's), for its fork copy.
    pub(in super::super) fn lan_own_side(&self) -> Option<u8> {
        match &self.driver {
            GcDriver::LanPeer(p) => p
                .seats
                .iter()
                .find(|s| p.my_slots.first() == Some(&s.slot))
                .map(|s| s.side),
            _ => None,
        }
    }

    /// The LAN seats and their sides (the host's table or a guest's copy).
    pub(in super::super) fn lan_seats(&self) -> Vec<GcLanSeat> {
        self.lan_view().map(|l| l.seats.to_vec()).unwrap_or_default()
    }

    /// Where the LAN campaign stands (`None` in single player).
    pub(in super::super) fn lan_phase(&self) -> Option<GcLanPhase> {
        self.lan_view().map(|l| l.phase)
    }

    fn next_seed(&mut self) -> u64 {
        let s = self.seed_counter;
        self.seed_counter = self.seed_counter.wrapping_add(0x9e37_79b9_7f4a_7c15);
        s
    }

    fn start_custom_game(
        &mut self,
        custom: &GcCustomSetup,
        seat_pairs: Option<&[(u8, u8)]>,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) {
        let era_ids: Vec<String> = self.def.eras.keys().cloned().collect();
        let era_id = era_ids
            .get(custom.era_index)
            .or_else(|| era_ids.first())
            .cloned()
            .unwrap_or_else(|| "cw".into());
        let seed = self.next_seed();
        let era_mod = self.era_mod_map.get(&era_id).cloned();
        let setup = GcSetup {
            kind: GcSetupKind::Custom(CustomSetup {
                era: era_id.clone(),
                layout: if custom.random_layout {
                    LayoutKind::Random
                } else {
                    LayoutKind::Fixed
                },
                victory: victory_from_custom(custom),
                include_mod_sites: custom.mod_sites,
            }),
            victory: victory_from_custom(custom),
            difficulty: difficulty_from_tier(custom.difficulty),
            seed,
            mods: self.active_mod_stamps.clone(),
            era_mod,
            splitscreen: self.splitscreen || seat_pairs.is_some(),
        };
        match new_game(&self.def, &self.installed_maps, setup, env!("CARGO_PKG_VERSION")) {
            Ok(state) if self.is_lan_host() => {
                // The LAN sides screen comes after the setup, for every seat.
                self.begin_campaign(state, ui, save_dir);
                self.lan_enter_sides(ui, |_| None);
            }
            Ok(mut state) => {
                if let Some(pairs) = seat_pairs {
                    let mut side_seats: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
                    for &(seat, side) in pairs {
                        let s = (side % 2) as usize;
                        side_seats[s].push(seat);
                    }
                    for s in 0..2 {
                        state.sides[s].controller = if side_seats[s].is_empty() {
                            SideController::Ai
                        } else {
                            SideController::Local(side_seats[s].clone())
                        };
                    }
                    let mut seat_map = BTreeMap::new();
                    for assignment in &ui.seats {
                        seat_map.insert(assignment.name.clone(), assignment.side % 2);
                    }
                    state.seats = seat_map;
                } else if custom.versus {
                    state.sides[0].controller = SideController::Local(vec![0]);
                    state.sides[1].controller = SideController::Local(vec![1]);
                } else if !owner_profile.is_empty() {
                    state.seats.insert(owner_profile.to_owned(), 0);
                }
                self.begin_campaign(state, ui, save_dir);
            }
            Err(e) => {
                ui.status_message = Some(format!("Cannot start custom GC: {e}"));
            }
        }
    }

    fn advance_ai_turns(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        const MAX_CONSECUTIVE_AI_TURNS: usize = 16;
        for _ in 0..MAX_CONSECUTIVE_AI_TURNS {
            let should_run_ai = self.state.as_ref().is_some_and(|s| {
                s.winner.is_none()
                    && s.pending.is_none()
                    && s.sides[s.active_side as usize].controller == SideController::Ai
            });
            if !should_run_ai {
                break;
            }
            let show = self.show_ai_turns && matches!(self.driver, GcDriver::Local);
            if let Some(state) = self.state.as_mut() {
                let before = show.then(|| state.clone());
                match ai_turn(state) {
                    Ok(actions) => {
                        if let Some(before) = before {
                            self.replay
                                .get_or_insert_with(|| replay::AiReplay::new(before))
                                .push_turn(&actions);
                        }
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("AI turn error: {e}"));
                        break;
                    }
                }
            }
            self.autosave(save_dir);
        }
        if self.replay.as_ref().is_some_and(|r| !r.is_empty()) {
            self.begin_replay(ui);
            return GcCommandResult::Stay;
        }
        self.replay = None;
        self.after_ai_turns(ui, save_dir)
    }

    /// The screen after the AI's turns: the campaign's end, the card pick of
    /// a battle it queued, or the player's turn on the map.
    fn after_ai_turns(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {

        let (has_winner, has_pending) = self
            .state
            .as_ref()
            .map_or((false, false), |s| (s.winner.is_some(), s.pending.is_some()));
        if has_winner {
            ui.set_screen(GcScreen::CampaignEnd);
            self.sync_ui(ui);
            GcCommandResult::Stay
        } else if has_pending {
            self.begin_card_pick(ui, save_dir)
        } else {
            self.ensure_selected_fleet();
            ui.set_screen(GcScreen::GalaxyOverview);
            self.sync_ui(ui);
            self.focus_selected_fleet_body(ui);
            GcCommandResult::Stay
        }
    }

    fn find_fleet_source_for(&self, to_body: &str) -> Option<String> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        // A picked fleet is the only one that moves; out of reach, no move.
        if let Some(p) = self.picked_fleet() {
            return state.galaxy.are_lane_linked(p, to_body).then(|| p.to_owned());
        }
        if let Some(selected) = &self.selected_fleet_body {
            if state.has_fleet(selected, active) && state.galaxy.are_lane_linked(selected, to_body)
            {
                return Some(selected.clone());
            }
        }
        state
            .fleets
            .iter()
            .find(|(from, f)| f.has(active) && state.galaxy.are_lane_linked(from, to_body))
            .map(|(from, _)| from.clone())
    }

    fn resolve_attack_action(&self, body_id: &str, site_id: &str) -> Option<GcAction> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        let enemy = 1 - active;
        if state.has_fleet(body_id, active) && !state.has_fleet(body_id, enemy) {
            return Some(GcAction::Land {
                body: body_id.to_owned(),
                site: site_id.to_owned(),
            });
        }
        if let Some(from) = self.find_fleet_source_for(body_id) {
            return Some(GcAction::Move {
                from,
                to: body_id.to_owned(),
                land: Some(site_id.to_owned()),
            });
        }
        let legal = move_actions(state);
        legal.into_iter().find(|act| {
            matches!(act, GcAction::Push { to_site, .. } if to_site == site_id)
        })
    }

    fn ensure_selected_fleet(&mut self) {
        let Some(state) = &self.state else {
            self.selected_fleet_body = None;
            return;
        };
        let active = state.active_side;
        if let Some(cur) = &self.selected_fleet_body {
            if state.has_fleet(cur, active) {
                return;
            }
        }
        self.selected_fleet_body = state
            .fleets
            .iter()
            .find(|(_, f)| f.has(active))
            .map(|(b, _)| b.clone());
    }

    fn focus_selected_fleet_body(&self, ui: &mut GcUiState) {
        if let Some(fleet_body) = &self.selected_fleet_body {
            if let Some(idx) = ui.bodies.iter().position(|b| &b.id == fleet_body) {
                ui.selected_body = idx;
            }
        }
    }
}

#[path = "gc_planet_text.rs"]
mod planet_text;
#[path = "gc_voice.rs"]
mod voice;

#[path = "gc_scenarios.rs"]
mod scenarios;

#[path = "gc_replay.rs"]
mod replay;

#[path = "gc_pick.rs"]
mod pick;

#[cfg(test)]
#[path = "galactic_lan_tests.rs"]
mod lan_tests;

#[cfg(test)]
#[path = "galactic_key_tests.rs"]
mod key_tests;

#[cfg(test)]
pub(in super::super) mod tests {
    use super::*;
    use manifest::galactic::{
        AiTuning, Anchor, Body, BonusDef, Card, CardHint, Economy, EraDef, Lane, LaneEras,
        Scenario, SideDef, Site, SiteMarker, SiteValues, GALAXY_FORMAT,
    };
    use ui::menu::MenuInput;

    pub(in super::super) fn test_galaxy_def() -> GalaxyDef {
        let mut bodies = BTreeMap::new();
        let make_site = |code: &str| Site {
            map: MapRef {
                game: "bf2".into(),
                code: code.into(),
            },
            role: SiteRole::Ground,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        };
        let mut nab_sites = BTreeMap::new();
        nab_sites.insert("bf2.nab2".into(), make_site("nab2"));
        nab_sites.insert(
            "bf2.spa1".into(),
            Site {
                map: MapRef {
                    game: "bf2".into(),
                    code: "spa1".into(),
                },
                role: SiteRole::Space,
                marker: SiteMarker::Ring,
                values: None,
                tags: Vec::new(),
                links: None,
            },
        );
        bodies.insert(
            "nab".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Naboo".into(),
                name_key: None,
                anchor: Anchor::Entity("nab".into()),
                model: None,
                sky_world: "nab".into(),
                retired_hold_bonus: Default::default(),
                sites: nab_sites,
            },
        );

        let mut tat_sites = BTreeMap::new();
        tat_sites.insert("bf2.tat2".into(), make_site("tat2"));
        bodies.insert(
            "tat".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Tatooine".into(),
                name_key: None,
                anchor: Anchor::Entity("tat".into()),
                model: None,
                sky_world: "tat".into(),
                retired_hold_bonus: Default::default(),
                sites: tat_sites,
            },
        );

        let make_side = |code: &str| SideDef {
            name_key: format!("common.sides.{code}.name"),
            fleet_name_key: format!("ifs.freeform.fleet.{code}"),
            base_name_key: format!("ifs.freeform.base.{code}"),
            fleet_class: "gal_prp_assaultship".into(),
            fleet_icon: "icon".into(),
            fleet_stroke: "stroke".into(),
            fleet_explosion: "exp".into(),
        };
        let mut side_defs = BTreeMap::new();
        side_defs.insert("rep".into(), make_side("rep"));
        side_defs.insert("cis".into(), make_side("cis"));
        let mut starts = BTreeMap::new();
        starts.insert("rep".into(), vec!["nab".into()]);
        starts.insert("cis".into(), vec!["tat".into()]);
        let mut bases = BTreeMap::new();
        bases.insert("rep".into(), "bf2.nab2".into());
        bases.insert("cis".into(), "bf2.tat2".into());

        let mut eras = BTreeMap::new();
        eras.insert(
            "cw".into(),
            EraDef {
                sides: ["rep".into(), "cis".into()],
                side_defs,
                bases,
                starts,
                site_values: BTreeMap::new(),
            },
        );

        let mut scenarios = BTreeMap::new();
        scenarios.insert(
            "cw_rep".into(),
            Scenario {
                era: "cw".into(),
                name_key: "ifs.freeform.cw_rep".into(),
                human_side: "rep".into(),
                holds: vec!["nab".into()],
            },
        );

        let mut units = BTreeMap::new();
        units.insert("soldier".into(), 0);
        units.insert("pilot".into(), 0);
        units.insert("sniper".into(), 40);

        let mut cards = BTreeMap::new();
        cards.insert(
            "adrenaline".into(),
            Card {
                order: 1,
                bonus: "energy_boost".into(),
                cost: 30,
                mesh: "card".into(),
                hints: vec![CardHint {
                    tag: "any".into(),
                    weight: 4,
                }],
            },
        );

        let mut bonuses = BTreeMap::new();
        bonuses.insert(
            "energy_boost".into(),
            BonusDef {
                params: BTreeMap::from([("stamina_regen_permille".into(), 3000)]),
            },
        );

        GalaxyDef {
            format: GALAXY_FORMAT,
            scene: "bf2_gal1".into(),
            bodies,
            lanes: vec![Lane {
                a: "nab".into(),
                b: "tat".into(),
                eras: LaneEras::All,
            }],
            eras,
            scenarios,
            economy: Economy {
                start_credits: 100,
                fleet_cost_step: 100,
                units,
                cards,
                card_slots: 3,
                site_values: SiteValues {
                    victory: 50,
                    defeat: 20,
                    turn: 20,
                },
                base_values: SiteValues {
                    victory: 100,
                    defeat: 40,
                    turn: 40,
                },
                space_values: SiteValues {
                    victory: 30,
                    defeat: 10,
                    turn: 0,
                },
                retired_hold_bonus: Default::default(),
                retired_base_hold_bonus: Default::default(),
            },
            bonuses,
            ai: AiTuning {
                turn_count: 3,
                fleet_score: 60,
                enemy_value_scale_permille: 1000,
                threat_scale_permille: 1000,
                aggression_permille: 1000,
            },
        }
    }

    pub(in super::super) fn test_installed_maps() -> BTreeSet<MapRef> {
        BTreeSet::from([
            MapRef {
                game: "bf2".into(),
                code: "nab2".into(),
            },
            MapRef {
                game: "bf2".into(),
                code: "tat2".into(),
            },
            MapRef {
                game: "bf2".into(),
                code: "spa1".into(),
            },
        ])
    }

    #[test]
    fn galactic_session_full_lifecycle_autosave_reload_and_victory() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_session_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Test Pilot");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();

        // 1. Start stock scenario -> autosaves and opens GalaxyOverview.
        assert_eq!(
            session.handle_command(
                GcUiCommand::StartScenario {
                    scenario_id: "cw_rep".into(),
                    difficulty: 2,
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.screen, GcScreen::GalaxyOverview);
        assert_eq!(ui.credits, 100);
        assert_eq!(ui.bodies.len(), 2);

        // 2. Purchase a unit and a bonus card.
        assert_eq!(
            session.handle_command(
                GcUiCommand::BuyUnit {
                    unit_id: "sniper".into(),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.credits, 60);
        assert_eq!(
            session.handle_command(
                GcUiCommand::BuyCard {
                    card_id: "adrenaline".into(),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.credits, 30);
        assert_eq!(ui.held_cards[0].as_deref(), Some("adrenaline"));

        // 3. Move fleet from Naboo to Tatooine with landing -> enemy fleet at tat triggers Space battle -> CardPick.
        assert_eq!(
            session.handle_command(
                GcUiCommand::MoveFleet {
                    to_body: "tat".into(),
                    land_site: Some("bf2.tat2".into()),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.screen, GcScreen::CardPick);
        assert_eq!(ui.card_pick_side, 0);
        assert_eq!(ui.card_pick_choices.len(), 1);

        // 4. Pick card -> pre-battle autosave written + LaunchBattle returned!
        assert_eq!(
            session.handle_command(
                GcUiCommand::PickCard {
                    side: 0,
                    card_id: Some("adrenaline".into()),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::LaunchBattle
        );
        let space_battle = session.next_battle().expect("space battle ready");
        assert_eq!(space_battle.kind, BattleKind::Space);
        assert_eq!(space_battle.per_side_card[0].as_deref(), Some("adrenaline"));

        // Verify pre-battle autosave persisted `pending`.
        let save_id = autosave_id(session.state.as_ref().expect("campaign"));
        let saved_pre = read_save(&save_dir.join(format!("{save_id}.gcs"))).expect("pre-battle save");
        assert!(saved_pre.pending.is_some());

        // 5. Apply space battle victory -> BattleResult screen + follow-up ground battle queued!
        session
            .apply_battle_outcome(0, &mut ui, &save_dir)
            .expect("apply space outcome");
        assert_eq!(ui.screen, GcScreen::BattleResult);
        let res = ui.battle_result.as_ref().expect("result summary");
        assert!(res.human_won);
        // The player's panel first, a victory; the enemy's second, a defeat;
        // each total is its battle credits and its planets' credits.
        let [me, them] = &res.panels;
        assert!(me.won && !them.won);
        assert_eq!(me.side, res.winner_side);
        assert_ne!(them.side, me.side);
        for p in [me, them] {
            assert_eq!(p.total, p.battle_credits + p.planet_credits);
        }

        // 6. Reload save into a fresh GcSession to verify persistence across reloads!
        let mut reloaded = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut reloaded_ui = GcUiState::default();
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::OpenSaves { save_mode: false },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert!(reloaded_ui.saves.iter().any(|s| s.id == save_id));
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::LoadGame {
                    save_id: save_id.clone(),
                },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        // Because follow-up ground battle is pending in the autosave, LoadGame enters CardPick!
        assert_eq!(reloaded_ui.screen, GcScreen::CardPick);

        // 7. Pick "No Card" for follow-up ground battle -> LaunchBattle.
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::PickCard {
                    side: 0,
                    card_id: None,
                },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::LaunchBattle
        );
        let ground_battle = reloaded.next_battle().expect("ground battle ready");
        assert_eq!(ground_battle.kind, BattleKind::Ground);
        assert_eq!(ground_battle.site.as_deref(), Some("bf2.tat2"));

        // 8. Win ground battle on enemy's only site -> CampaignEnd!
        reloaded
            .apply_battle_outcome(0, &mut reloaded_ui, &save_dir)
            .expect("apply ground outcome");
        assert_eq!(reloaded_ui.screen, GcScreen::CampaignEnd);
        let end = reloaded_ui.campaign_end.as_ref().expect("campaign end summary");
        assert_eq!(end.winner_side, 0);
        assert_eq!(end.battles_fought, 2);
        assert_eq!(end.battles_won, 2);

        // 9. ReturnToShell from CampaignEnd.
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::ReturnToShell,
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::ReturnToShell
        );
        // The won campaign is over: its autosave is gone, not rewritten.
        assert!(!save_dir.join(format!("{save_id}.gcs")).exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_era_mod_opens_save_read_only() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_readonly_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "ModUser");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "ModUser",
        );
        // Tag the saved state with a required era_mod that is not active.
        let state = session.state.as_mut().unwrap();
        state.setup.era_mod = Some("old_republic".into());
        write_save(&save_dir.join("mod_era.gcs"), state).unwrap();

        let mut loader = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut load_ui = GcUiState::default();
        loader.handle_command(
            GcUiCommand::LoadGame {
                save_id: "mod_era".into(),
            },
            &mut load_ui,
            &save_dir,
            "ModUser",
        );
        assert_eq!(
            loader.read_only_reason.as_deref(),
            Some("Needs mod old_republic")
        );
        assert_eq!(
            load_ui.status_message.as_deref(),
            Some("Needs mod old_republic")
        );
        // Mutating action is refused in read-only mode.
        let turn_before = loader.state.as_ref().unwrap().turn;
        loader.handle_command(GcUiCommand::SkipTurn, &mut load_ui, &save_dir, "ModUser");
        assert_eq!(loader.state.as_ref().unwrap().turn, turn_before);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mod_overlay_and_custom_era_merge_into_session() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_overlay_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let assets_dir = tmp.join("assets");
        let data_dir = tmp.join("openbf_data");
        std::fs::create_dir_all(assets_dir.join("galactic")).unwrap();
        std::fs::create_dir_all(data_dir.join("mods/kotor_mod")).unwrap();
        std::fs::create_dir_all(data_dir.join("galactic/overlays")).unwrap();

        // Build a valid 3-planet triangle so `load_galaxy_def` / `validate` passes (every body >= 2 lanes).
        let mut base_def = test_galaxy_def();
        base_def.bodies.insert(
            "kas".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Kashyyyk".into(),
                name_key: None,
                anchor: Anchor::Entity("kas".into()),
                model: None,
                sky_world: "kas".into(),
                retired_hold_bonus: Default::default(),
                sites: BTreeMap::from([(
                    "bf2.kas2".into(),
                    Site {
                        map: MapRef {
                            game: "bf2".into(),
                            code: "kas2".into(),
                        },
                        role: SiteRole::Ground,
                        marker: SiteMarker::Ring,
                        values: None,
                        tags: Vec::new(),
                        links: None,
                    },
                )]),
            },
        );
        base_def.lanes.push(Lane {
            a: "nab".into(),
            b: "kas".into(),
            eras: LaneEras::All,
        });
        base_def.lanes.push(Lane {
            a: "tat".into(),
            b: "kas".into(),
            eras: LaneEras::All,
        });

        // Write base galaxy.ron so load_from_assets_with_data_dir can also be exercised.
        let base_ron = ron::ser::to_string_pretty(&base_def, Default::default()).unwrap();
        std::fs::write(assets_dir.join("galactic/galaxy.ron"), base_ron).unwrap();

        // Mod overlay adds a site to Tatooine.
        let mod_overlay = r#"(
            bodies: {
                "tat": (
                    sites: {
                        "mod.kotor_mod.kor1": (
                            map: (game: "mod:kotor_mod", code: "kor1"),
                            role: Ground,
                        ),
                    },
                ),
            },
        )"#;
        std::fs::write(data_dir.join("mods/kotor_mod/galactic.ron"), mod_overlay).unwrap();

        // User overlay adds a new body "cor" linked to nab & tat.
        let user_overlay = r#"(
            bodies: {
                "cor": (
                    kind: Some(Planet),
                    name: Some("Coruscant"),
                    anchor: Some(Entity("cor")),
                    sites: {
                        "bf2.cor1": (
                            map: (game: "bf2", code: "cor1"),
                            role: Ground,
                        ),
                    },
                ),
            },
            lanes: [
                (a: "cor", b: "nab", eras: All),
                (a: "cor", b: "tat", eras: All),
            ],
        )"#;
        std::fs::write(
            data_dir.join("galactic/overlays/user_extra.ron"),
            user_overlay,
        )
        .unwrap();

        // Malformed user overlay must warn and be skipped without crashing.
        std::fs::write(
            data_dir.join("galactic/overlays/broken.ron"),
            "this is not valid ron (((",
        )
        .unwrap();

        // 1. Test load_from_assets_with_data_dir loads user overlay cleanly.
        let loaded = GcSession::load_from_assets_with_data_dir(&assets_dir, &data_dir, false)
            .expect("load_from_assets_with_data_dir");
        assert!(loaded.def.bodies.contains_key("cor"));

        // 2. Test from_def_and_mods merges mod overlay, user overlay, and custom era.
        let mounted = vec![game::mods_runtime::MountedMod {
            mod_id: "kotor_mod".into(),
            namespace: "kotor_mod".into(),
            folder_name: "kotor_mod".into(),
            display_name: "KOTOR Mod".into(),
            legacy_addon_id: None,
            cache_dir: tmp.join("cache/kotor_mod"),
            source_fingerprint: "fp_kotor_1".into(),
            maps: vec![extensions::mods::ModMapSummary {
                stock_row: None,
                map_key: "kor1".into(),
                legacy_code: "kor1".into(),
                display_name: "Korriban".into(),
                description: String::new(),
                source_lvl: "kor1.lvl".into(),
                variant_title: None,
                modes_cw: Vec::new(),
                modes_gcw: Vec::new(),
                modes_custom_eras: BTreeMap::from([("kotor".into(), vec!["con".into()])]),
                missions: Vec::new(),
                sound_planets: Vec::new(),
                era_overrides: BTreeMap::from([(
                    "kotor".into(),
                    extensions::mods::ModEraMeta {
                        name: Some("Old Republic".into()),
                        icon: None,
                    },
                )]),
            }],
            declared_overrides: Vec::new(),
            replacement_key: String::new(),
            replaces_gameplay: false,
            warnings: Vec::new(),
        }];

        let mut installed = test_installed_maps();
        installed.insert(MapRef {
            game: "bf2".into(),
            code: "kas2".into(),
        });
        installed.insert(MapRef {
            game: "bf2".into(),
            code: "cor1".into(),
        });
        installed.insert(MapRef {
            game: "mod:kotor_mod".into(),
            code: "kor1".into(),
        });

        let mut session = GcSession::from_def_and_mods(
            base_def,
            &data_dir,
            installed,
            &mounted,
            &BTreeMap::new(),
            false,
        );
        assert!(session.def.bodies["tat"]
            .sites
            .contains_key("mod.kotor_mod.kor1"));
        assert!(session.def.bodies.contains_key("cor"));
        assert!(session.def.eras.contains_key("kotor"));

        // Start a custom game in the custom era -> GcSetup.mods and GcSetup.era_mod populated!
        let mut ui = GcUiState::default();
        session.sync_ui(&mut ui);
        let kotor_idx = session
            .def
            .eras
            .keys()
            .position(|k| k == "kotor")
            .expect("kotor era index");
        assert_eq!(ui.custom.eras[kotor_idx], "Old Republic");

        let mut custom = ui.custom.clone();
        custom.era_index = kotor_idx;
        let save_dir = saves_dir(&data_dir, "ModTester");
        session.handle_command(
            GcUiCommand::StartCustom(custom),
            &mut ui,
            &save_dir,
            "ModTester",
        );
        let state = session.state.as_ref().expect("custom era game started");
        assert_eq!(state.galaxy.era_id, "kotor");
        assert_eq!(state.setup.era_mod.as_deref(), Some("kotor_mod"));
        assert_eq!(
            state.setup.mods,
            vec![ModStamp {
                id: "kotor_mod".into(),
                version: "fp_kotor_1".into(),
            }]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The overlay `bake mod-convert` imports from a PC mod GC (cache `galactic/imported.ron`)
    /// gives the session its site, its era's sides and its scenario; a body the galaxy lacks
    /// is trimmed instead of sinking the merge, and a hand-written `galactic.ron` replaces it.
    #[test]
    fn imported_mod_gc_overlay_joins_the_session() {
        let tmp =
            std::env::temp_dir().join(format!("openbf_gc_imported_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data_dir = tmp.join("openbf_data");
        let cache_dir = tmp.join("cache/kotor_mod");
        std::fs::create_dir_all(cache_dir.join("galactic")).unwrap();

        let mut base_def = test_galaxy_def();
        let mut kas = base_def.bodies["nab"].clone();
        kas.name = "Kashyyyk".into();
        kas.anchor = Anchor::Entity("kas".into());
        kas.sky_world = "kas".into();
        kas.sites = BTreeMap::from([(
            "bf2.kas2".into(),
            Site {
                map: MapRef {
                    game: "bf2".into(),
                    code: "kas2".into(),
                },
                role: SiteRole::Ground,
                marker: SiteMarker::Ring,
                values: None,
                tags: Vec::new(),
                links: None,
            },
        )]);
        base_def.bodies.insert("kas".into(), kas);
        for other in ["nab", "tat"] {
            base_def.lanes.push(Lane {
                a: "kas".into(),
                b: other.into(),
                eras: LaneEras::All,
            });
        }

        let imported = r#"(
            bodies: {
                "kas": (sites: {
                    "mod.kotor_mod.kor1": (map: (game: "mod:kotor_mod", code: "kor1"), role: Ground),
                }),
                "zzz": (sites: {
                    "mod.kotor_mod.kor2": (map: (game: "mod:kotor_mod", code: "kor2"), role: Ground),
                }),
            },
            lanes: [(a: "kas", b: "zzz", eras: Only(["k"]))],
            eras: {
                "k": (sides: ("jed", "sit"), side_names: ("Jedi Order", "Sith Empire"),
                      starts: {"jed": ["tat"], "sit": ["kas"]}),
            },
            scenarios: {
                "mod.kotor_mod.kotor": (era: "k", name_key: "kotor", human_side: "sit", holds: ["kas"]),
            },
        )"#;
        std::fs::write(
            cache_dir.join(extensions::mods::MOD_CACHE_GC_OVERLAY),
            imported,
        )
        .unwrap();

        let map = |key: &str| extensions::mods::ModMapSummary {
            stock_row: None,
            map_key: key.into(),
            legacy_code: key.into(),
            display_name: key.into(),
            description: String::new(),
            source_lvl: format!("{key}.lvl"),
            variant_title: None,
            modes_cw: Vec::new(),
            modes_gcw: Vec::new(),
            // The mission files would give other sides; the overlay's win.
            modes_custom_eras: BTreeMap::from([("k".into(), vec!["con".into()])]),
            missions: Vec::new(),
            sound_planets: Vec::new(),
            era_overrides: BTreeMap::new(),
        };
        let mounted = vec![game::mods_runtime::MountedMod {
            mod_id: "kotor_mod".into(),
            namespace: "kotor_mod".into(),
            folder_name: "kotor_mod".into(),
            display_name: "KOTOR Mod".into(),
            legacy_addon_id: None,
            cache_dir: cache_dir.clone(),
            source_fingerprint: "fp".into(),
            maps: vec![map("kor1"), map("kor2")],
            declared_overrides: Vec::new(),
            replacement_key: String::new(),
            replaces_gameplay: false,
            warnings: Vec::new(),
        }];
        let mut installed = test_installed_maps();
        for code in ["kor1", "kor2"] {
            installed.insert(MapRef {
                game: "mod:kotor_mod".into(),
                code: code.into(),
            });
        }
        installed.insert(MapRef {
            game: "bf2".into(),
            code: "kas2".into(),
        });

        let session = GcSession::from_def_and_mods(
            base_def.clone(),
            &data_dir,
            installed.clone(),
            &mounted,
            &BTreeMap::new(),
            false,
        );
        assert!(session.def.bodies["kas"]
            .sites
            .contains_key("mod.kotor_mod.kor1"));
        assert!(
            !session.def.bodies.contains_key("zzz"),
            "the unknown body is trimmed"
        );
        let era = &session.def.eras["k"];
        assert_eq!(era.sides, ["jed".to_owned(), "sit".to_owned()]);
        assert_eq!(era.starts["sit"], ["kas"]);
        assert_eq!(
            session.era_mod_map.get("k").map(String::as_str),
            Some("kotor_mod")
        );
        let scenario = &session.def.scenarios["mod.kotor_mod.kotor"];
        assert_eq!(scenario.human_side, "sit");
        let mut ui = GcUiState::default();
        session.sync_ui(&mut ui);
        assert!(ui.scenarios.iter().any(|s| s.id == "mod.kotor_mod.kotor"));

        // A hand-written overlay beside the mod replaces the import.
        std::fs::create_dir_all(data_dir.join("mods/kotor_mod")).unwrap();
        std::fs::write(data_dir.join("mods/kotor_mod/galactic.ron"), "()").unwrap();
        let session = GcSession::from_def_and_mods(
            base_def,
            &data_dir,
            installed,
            &mounted,
            &BTreeMap::new(),
            false,
        );
        assert!(!session.def.scenarios.contains_key("mod.kotor_mod.kotor"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn victory_movie_queues_once_for_decided_winner() {
        assert_eq!(victory_movie_name("rep"), "gcwinrep1");
        assert_eq!(victory_movie_name("CIS"), "gcwincis1");
        assert_eq!(victory_movie_name("all"), "gcwinall1");
        assert_eq!(victory_movie_name("imp"), "gcwinimp1");

        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_movie_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "MovieTester");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "MovieTester",
        );
        assert_eq!(session.take_victory_movie(), None);

        session.state.as_mut().unwrap().winner = Some(0);
        assert_eq!(session.take_victory_movie().as_deref(), Some("gcwinrep1"));
        assert_eq!(session.take_victory_movie(), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn site_map_keys_look_in_the_session_assets_dir() {
        let tmp =
            std::env::temp_dir().join(format!("openbf_gc_map_key_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Keys");
        let assets = tmp.join("assets");
        std::fs::create_dir_all(&assets).unwrap();

        let tat2_key = |session: &mut GcSession| {
            let mut ui = GcUiState::default();
            session.handle_command(
                GcUiCommand::StartScenario {
                    scenario_id: "cw_rep".into(),
                    difficulty: 2,
                },
                &mut ui,
                &save_dir,
                "Keys",
            );
            ui.bodies
                .iter()
                .flat_map(|b| &b.sites)
                .find(|s| s.id == "bf2.tat2")
                .map(|s| s.map_key.clone())
                .expect("tat2 site")
        };
        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        session.assets_dir = assets.clone();
        // Legacy layout: the folder is plain `tat2`.
        assert_eq!(tat2_key(&mut session), "tat2");
        // The prefixed folder in the assets dir wins.
        std::fs::create_dir_all(assets.join("bf2_tat2")).unwrap();
        assert_eq!(tat2_key(&mut session), "bf2_tat2");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn autosave_writes_its_own_slot_after_a_manual_save_or_load() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_autosave_slot_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Slots");
        let turn_in = |id: &str| {
            read_save(&save_dir.join(format!("{id}.gcs")))
                .expect("save on disk")
                .turn
        };

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        let run = |session: &mut GcSession, ui: &mut GcUiState, cmd| {
            session.handle_command(cmd, ui, &save_dir, "Slots")
        };
        run(
            &mut session,
            &mut ui,
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
        );
        assert_eq!(turn_in("cw_rep_auto"), 1);

        // Save As New, then end turns: the named save stays at turn 1.
        run(
            &mut session,
            &mut ui,
            GcUiCommand::SaveGame { save_id: None },
        );
        let named = session.save_id.clone().expect("named save");
        assert_eq!(named, "Slots_1");
        assert_eq!(turn_in(&named), 1);
        run(&mut session, &mut ui, GcUiCommand::SkipTurn);
        let turn_after_skip = session.state.as_ref().unwrap().turn;
        assert!(turn_after_skip > 1);
        assert_eq!(turn_in(&named), 1);
        assert_eq!(turn_in("cw_rep_auto"), turn_after_skip);

        // Save As New again never reuses the first name.
        run(
            &mut session,
            &mut ui,
            GcUiCommand::SaveGame { save_id: None },
        );
        let second = session.save_id.clone().expect("second save");
        assert_ne!(second, named);
        assert_eq!(turn_in(&second), turn_after_skip);
        assert_eq!(turn_in(&named), 1);

        // Load the named save and play on: still only the autosave moves.
        run(
            &mut session,
            &mut ui,
            GcUiCommand::LoadGame {
                save_id: named.clone(),
            },
        );
        assert_eq!(session.state.as_ref().unwrap().turn, 1);
        run(&mut session, &mut ui, GcUiCommand::SkipTurn);
        assert_eq!(turn_in(&named), 1);
        assert_eq!(turn_in("cw_rep_auto"), session.state.as_ref().unwrap().turn);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pad_square_ends_the_turn_on_the_galaxy_overview() {
        let tmp =
            std::env::temp_dir().join(format!("openbf_gc_end_turn_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Pad");
        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        // Pad only: A starts the first scenario, then Square ends the turn.
        let press = |session: &mut GcSession, ui: &mut GcUiState, edges: u32| {
            let input = MenuInput {
                confirm: edges & 16 != 0,
                ..Default::default()
            };
            let (cmd, _, _) =
                ui::shell_ps2::galactic::step_state(ui, input, false, gc_extra_input(edges));
            cmd.map(|cmd| session.handle_command(cmd, ui, &save_dir, "Pad"))
        };
        ui.scenarios.retain(|s| s.id == "cw_rep");
        press(&mut session, &mut ui, 16);
        assert_eq!(ui.screen, GcScreen::GalaxyOverview);
        let turn = session.state.as_ref().expect("campaign").turn;
        // A frame without Square does nothing.
        assert_eq!(press(&mut session, &mut ui, 0), None);
        assert_eq!(session.state.as_ref().unwrap().turn, turn);

        // Square opens the turn summary: the turn has not ended yet.
        assert_eq!(press(&mut session, &mut ui, game::kbm::MENU_SQUARE), None);
        assert_eq!(ui.screen, GcScreen::TurnSummary);
        assert_eq!(session.state.as_ref().unwrap().turn, turn);
        // Its End Turn (Accept) ends it.
        assert_eq!(press(&mut session, &mut ui, 16), Some(GcCommandResult::Stay));
        // The human side passed and the AI side took its turn: back to the
        // human, or the card pick for a battle the AI started.
        let state = session.state.as_ref().unwrap();
        assert!(state.turn > turn, "turn {} -> {}", turn, state.turn);
        match &state.pending {
            Some(p) => {
                assert_eq!(p.attacker, 1);
                assert_eq!(ui.screen, GcScreen::CardPick);
            }
            None => {
                assert_eq!(state.active_side, 0);
                assert_eq!(ui.screen, GcScreen::GalaxyOverview);
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    // Splitscreen focus (section 4.9): which seat's pad drives each GC screen.

    use ui::shell_ps2::{Page, ShellCommand, ShellMenus};

    /// A splitscreen custom campaign with `pairs` (seat, side) confirmed on the sides screen,
    /// on the galaxy overview, with the shell's menus on the GC page.
    fn split_campaign(pairs: &[(u8, u8)], tag: &str) -> (GcSession, ShellMenus, PathBuf) {
        let tmp =
            std::env::temp_dir().join(format!("openbf_gc_split_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Host");
        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            true,
        );
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.from_split = true;
        menus.galactic.seats = pairs
            .iter()
            .map(|&(seat, side)| ui::shell_ps2::galactic::GcSeatAssignment {
                seat,
                name: format!("P{}", seat + 1),
                side,
                editable: true,
            })
            .collect();
        session.sync_ui(&mut menus.galactic);
        session.handle_command(
            GcUiCommand::ConfirmSides(pairs.to_vec()),
            &mut menus.galactic,
            &save_dir,
            "Host",
        );
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
        (session, menus, save_dir)
    }

    fn seat_press(seat: u8, f: impl FnOnce(&mut GcSeatPress)) -> GcSeatPress {
        let mut p = GcSeatPress {
            seat,
            ..Default::default()
        };
        f(&mut p);
        p
    }

    /// Step the split GC screen with `presses` and apply any command; the command, if any.
    fn split_step(
        session: &mut GcSession,
        menus: &mut ShellMenus,
        save_dir: &Path,
        presses: &[GcSeatPress],
    ) -> Option<GcUiCommand> {
        let cmd = step_gc_seats(menus, Some(session), presses);
        match cmd {
            Some(ShellCommand::Galactic(c)) => {
                session.handle_command(c.clone(), &mut menus.galactic, save_dir, "Host");
                Some(c)
            }
            _ => None,
        }
    }

    fn end_turn(seat: u8) -> GcSeatPress {
        seat_press(seat, |p| p.extra.end_turn = true)
    }

    /// `seat` presses Skip, then End Turn on the summary it opened (if it did).
    fn end_turn_step(s: &mut GcSession, m: &mut ShellMenus, dir: &Path, seat: u8) -> Option<GcUiCommand> {
        split_step(s, m, dir, &[end_turn(seat)]);
        let accept = seat_press(seat, |p| p.input.confirm = true);
        (m.galactic.screen == GcScreen::TurnSummary).then(|| split_step(s, m, dir, &[accept]))?
    }

    #[test]
    fn gc_split_coop_two_seats_only_the_commander_pad_drives_the_galaxy() {
        let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "coop2");
        let state = session.state.as_ref().unwrap();
        assert_eq!(side_commander(state, 0), Some(0));
        assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(0));
        assert_eq!(menus.galactic.commander.as_deref(), Some("P1"));
        let turn = state.turn;
        let body = menus.galactic.selected_body;
        // P2 presses: no turn end, no cursor move, no shop, no menu.
        let p2 = [
            end_turn(1),
            seat_press(1, |p| p.input.down = true),
            seat_press(1, |p| p.extra.shop = true),
            seat_press(1, |p| p.start = true),
        ];
        for p in p2 {
            assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
        }
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
        assert_eq!(menus.galactic.selected_body, body);
        assert_eq!(session.state.as_ref().unwrap().turn, turn);
        // P1 ends the turn.
        assert_eq!(
            end_turn_step(&mut session, &mut menus, &save_dir, 0),
            Some(GcUiCommand::SkipTurn)
        );
        assert!(session.state.as_ref().unwrap().turn > turn);
    }

    #[test]
    fn gc_split_versus_four_seats_focus_passes_with_the_active_side() {
        // P1 and P3 on side 0, P2 and P4 on side 1.
        let (mut session, mut menus, save_dir) =
            split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "vs4");
        let state = session.state.as_ref().unwrap();
        assert_eq!(state.active_side, 0);
        assert_eq!(side_commander(state, 1), Some(1));
        assert_eq!(menus.galactic.commander.as_deref(), Some("P1"));
        let turn = state.turn;
        // The other side's commander and the active side's second seat do nothing.
        for seat in [1, 2, 3] {
            assert_eq!(
                end_turn_step(&mut session, &mut menus, &save_dir, seat),
                None
            );
        }
        assert_eq!(session.state.as_ref().unwrap().turn, turn);
        // P1 ends side 0's turn: side 1 is active and P2 commands it.
        end_turn_step(&mut session, &mut menus, &save_dir, 0);
        let state = session.state.as_ref().unwrap();
        assert_eq!(state.active_side, 1);
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
        assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(1));
        assert_eq!(menus.galactic.commander.as_deref(), Some("P2"));
        for seat in [0, 2, 3] {
            assert_eq!(
                end_turn_step(&mut session, &mut menus, &save_dir, seat),
                None
            );
        }
        assert_eq!(session.state.as_ref().unwrap().active_side, 1);
        // P2's shop opens; P1's Back there does nothing, P2's closes it.
        split_step(
            &mut session,
            &mut menus,
            &save_dir,
            &[seat_press(1, |p| p.extra.shop = true)],
        );
        assert_eq!(menus.galactic.screen, GcScreen::Purchase);
        split_step(
            &mut session,
            &mut menus,
            &save_dir,
            &[seat_press(0, |p| p.input.back = true)],
        );
        assert_eq!(menus.galactic.screen, GcScreen::Purchase);
        split_step(
            &mut session,
            &mut menus,
            &save_dir,
            &[seat_press(1, |p| p.input.back = true)],
        );
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    }

    #[test]
    fn gc_split_sides_each_seat_picks_its_own_side_and_the_host_confirms() {
        for seats in [2u8, 4] {
            let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
            menus.page = Page::GalacticConquest;
            menus.galactic.from_split = true;
            menus.galactic.seats = (0..seats)
                .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
                    seat,
                    name: format!("P{}", seat + 1),
                    side: 0,
                    editable: true,
                })
                .collect();
            menus.galactic.set_screen(GcScreen::Sides);
            assert_eq!(gc_focus(&menus.galactic, None), GcFocus::EachSeat);
            let last = seats - 1;
            // The last seat flips its own side only.
            let cmd = step_gc_seats(
                &mut menus,
                None,
                &[seat_press(last, |p| p.input.right = true)],
            );
            assert!(cmd.is_none());
            let sides: Vec<u8> = menus.galactic.seats.iter().map(|s| s.side).collect();
            let mut want = vec![0; usize::from(seats)];
            want[usize::from(last)] = 1;
            assert_eq!(sides, want);
            // Its Start and Back neither confirm nor leave.
            let cmd = step_gc_seats(
                &mut menus,
                None,
                &[seat_press(last, |p| {
                    p.start = true;
                    p.input.back = true;
                })],
            );
            assert!(cmd.is_none());
            assert_eq!(menus.galactic.screen, GcScreen::Sides);
            // Two seats in one frame each flip their own.
            step_gc_seats(
                &mut menus,
                None,
                &[
                    seat_press(0, |p| p.input.left = true),
                    seat_press(last, |p| p.input.confirm = true),
                ],
            );
            let sides: Vec<u8> = menus.galactic.seats.iter().map(|s| s.side).collect();
            assert_eq!((sides[0], sides[usize::from(last)]), (1, 0));
            // The host's Start confirms everyone's picks.
            let cmd = step_gc_seats(&mut menus, None, &[seat_press(0, |p| p.start = true)]);
            let mut pairs: Vec<(u8, u8)> = (0..seats).map(|s| (s, 0)).collect();
            pairs[0].1 = 1;
            assert_eq!(
                cmd,
                Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(pairs)))
            );
        }
    }

    #[test]
    fn gc_split_card_pick_belongs_to_the_picking_sides_commander() {
        let (session, mut menus, _save_dir) =
            split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "cards");
        menus.galactic.set_screen(GcScreen::CardPick);
        menus.galactic.card_pick_choices.clear();
        for (side, commander) in [(0u8, 0u8), (1, 1)] {
            menus.galactic.card_pick_side = side;
            let state = Some(&session);
            assert_eq!(gc_focus(&menus.galactic, state), GcFocus::Seat(commander));
            for seat in (0..4).filter(|&s| s != commander) {
                let cmd = step_gc_seats(
                    &mut menus,
                    state,
                    &[seat_press(seat, |p| p.input.confirm = true)],
                );
                assert_eq!(cmd, None, "seat {seat} picked side {side}'s card");
            }
            let cmd = step_gc_seats(
                &mut menus,
                state,
                &[seat_press(commander, |p| p.input.confirm = true)],
            );
            assert_eq!(
                cmd,
                Some(ShellCommand::Galactic(GcUiCommand::PickCard {
                    side,
                    card_id: None
                }))
            );
        }
        // Co-op against the AI: the AI side's card is nobody's to pick.
        let (session, mut menus, _) = split_campaign(&[(0, 0), (1, 0)], "cards_ai");
        menus.galactic.set_screen(GcScreen::CardPick);
        menus.galactic.card_pick_side = 1;
        assert_eq!(
            gc_focus(&menus.galactic, Some(&session)),
            GcFocus::Nobody
        );
        menus.galactic.card_pick_side = 0;
        assert_eq!(
            gc_focus(&menus.galactic, Some(&session)),
            GcFocus::Seat(0)
        );
    }

    #[test]
    fn gc_split_setup_screens_hear_only_the_host_seat() {
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.from_split = true;
        menus.galactic.seats = (0..2)
            .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
                seat,
                name: format!("P{}", seat + 1),
                side: 0,
                editable: true,
            })
            .collect();
        for screen in [
            GcScreen::ScenarioSelect,
            GcScreen::CustomSetup,
            GcScreen::Saves,
        ] {
            menus.galactic.set_screen(screen);
            assert_eq!(gc_focus(&menus.galactic, None), GcFocus::Seat(0));
        }
        menus.galactic.set_screen(GcScreen::ScenarioSelect);
        let cmd = step_gc_seats(
            &mut menus,
            None,
            &[seat_press(1, |p| p.input.confirm = true)],
        );
        assert_eq!(cmd, None);
        let cmd = step_gc_seats(&mut menus, None, &[seat_press(1, |p| p.input.down = true)]);
        assert_eq!((cmd, menus.galactic.cursor), (None, 0));
        let cmd = step_gc_seats(
            &mut menus,
            None,
            &[seat_press(0, |p| p.input.confirm = true)],
        );
        assert!(matches!(
            cmd,
            Some(ShellCommand::Galactic(GcUiCommand::StartScenario { .. }))
        ));
    }

    #[test]
    fn gc_split_pads_and_keyboard_act_for_their_own_seats() {
        use game::local_seats::PartyPress;
        let mut owners = input::owners::PadOwners::<u32>::default();
        owners.join_pad(10);
        owners.join_keyboard();
        let a = PartyPress {
            join: true,
            ..Default::default()
        };
        let presses = gc_seat_presses(&owners, &[(0, 0), (1, 1)], &[(10, a), (99, a)], 16);
        let seats: Vec<(u8, bool)> = presses.iter().map(|p| (p.seat, p.input.confirm)).collect();
        // Pad 10 is P1's; pad 99 holds no seat; the keyboard is P2's.
        assert_eq!(seats, vec![(0, true), (1, true)]);
        assert_eq!(gc_keyboard_seat(&owners), 1);
        // A free keyboard acts for the host.
        let mut free = input::owners::PadOwners::<u32>::default();
        free.join_pad(10);
        free.join_pad(11);
        assert_eq!(gc_keyboard_seat(&free), 0);
        // Y is the shop, Square ends the turn, L1 / R1 cycle fleets.
        let y = PartyPress {
            north: true,
            west: true,
            r1: true,
            ..Default::default()
        };
        let p = gc_seat_presses(&free, &[(0, 0), (1, 1)], &[(11, y)], 0)[0];
        assert_eq!(p.seat, 1);
        assert!(p.extra.shop && p.extra.end_turn && p.extra.next_fleet && !p.input.back);
        // The keyboard's P is its shop, for the keyboard's seat.
        let k = gc_seat_presses::<u32>(&owners, &[(0, 0), (1, 1)], &[], game::kbm::MENU_SHOP)[0];
        assert!(k.keyboard && k.seat == 1 && k.extra.shop && !k.input.back);
        assert!(gc_extra_input(game::kbm::MENU_SHOP).shop);
        // L2 / R2 and the keyboard's Minus / Equal zoom the map.
        assert!(gc_extra_input(game::kbm::MENU_ZOOM_OUT).zoom_out);
        assert!(gc_extra_input(game::kbm::MENU_ZOOM_IN).zoom_in);
        let keys = game::kbm::menu_key(winit::keyboard::KeyCode::Minus)
            | game::kbm::menu_key(winit::keyboard::KeyCode::Equal);
        let edges = game::kbm::menu_bits(keys, true);
        assert!(gc_extra_input(edges).zoom_out && gc_extra_input(edges).zoom_in);
        assert!(!gc_extra_input(32).shop);
    }

    /// The seats with an open view-only menu.
    fn view_seats(menus: &ShellMenus) -> Vec<u8> {
        menus.galactic.view_menus.iter().map(|m| m.seat).collect()
    }

    #[test]
    fn gc_split_view_menu_opens_for_seats_without_focus_and_leaves_the_commander_acting() {
        use ui::shell_ps2::galactic::{gc_view_menu_reason, gc_view_menu_rows};
        for pairs in [&[(0u8, 0u8), (1, 0)][..], &[(0, 0), (1, 1), (2, 0), (3, 1)]] {
            let (mut session, mut menus, save_dir) =
                split_campaign(pairs, &format!("view{}", pairs.len()));
            let others: Vec<u8> = (1..pairs.len() as u8).collect();
            // Every other seat's Start opens its own menu, the screens stay on the overview.
            for &seat in &others {
                let p = seat_press(seat, |p| p.start = true);
                assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
            }
            assert_eq!(view_seats(&menus), others);
            assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
            // Shown with the GC menu's rows: only Resume can be chosen; Save and Quit name P1.
            let rows = gc_view_menu_rows(&menus.galactic);
            assert_eq!(rows.iter().filter(|r| r.1).map(|r| r.0).collect::<Vec<_>>(), ["Resume Game"]);
            assert!(rows.iter().any(|r| r.0 == "Save Game" && !r.1));
            assert!(rows.iter().any(|r| r.0 == "Quit" && !r.1));
            assert_eq!(gc_view_menu_reason(&menus.galactic), "Only P1 can save or quit");
            // A seat's presses go to its own menu: A there picks nothing that saves or quits.
            let p = seat_press(1, |p| p.input.confirm = true);
            assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
            assert!(!view_seats(&menus).contains(&1), "A on Resume closes it");
            let p = seat_press(1, |p| p.start = true);
            split_step(&mut session, &mut menus, &save_dir, &[p]);
            // The commander still drives while the menus are open, in the same frame too.
            let turn = session.state.as_ref().unwrap().turn;
            split_step(&mut session, &mut menus, &save_dir, &[end_turn(0)]);
            let accept = seat_press(0, |p| p.input.confirm = true);
            let frame = [seat_press(1, |p| p.input.down = true), accept];
            assert_eq!(
                split_step(&mut session, &mut menus, &save_dir, &frame),
                Some(GcUiCommand::SkipTurn)
            );
            assert!(session.state.as_ref().unwrap().turn > turn);
            // B closes one.
            let last = *others.last().unwrap();
            let p = seat_press(last, |p| p.input.back = true);
            split_step(&mut session, &mut menus, &save_dir, &[p]);
            assert!(!view_seats(&menus).contains(&last));
        }
    }

    #[test]
    fn gc_split_view_menu_closes_when_the_turn_passes_to_its_seat() {
        let (mut session, mut menus, save_dir) =
            split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "view_focus");
        for seat in [1, 2] {
            split_step(
                &mut session,
                &mut menus,
                &save_dir,
                &[seat_press(seat, |p| p.start = true)],
            );
        }
        assert_eq!(view_seats(&menus), [1, 2]);
        // P1 ends side 0's turn: P2 commands now and starts on the live screens.
        end_turn_step(&mut session, &mut menus, &save_dir, 0);
        split_step(&mut session, &mut menus, &save_dir, &[]);
        assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(1));
        assert_eq!(view_seats(&menus), [2]);
        assert_eq!(menus.galactic.focus_name.as_deref(), Some("P2"));
        assert_eq!(
            end_turn_step(&mut session, &mut menus, &save_dir, 1),
            Some(GcUiCommand::SkipTurn)
        );
        // P1 lost focus: its Start opens its own menu; its Back there closes it.
        split_step(&mut session, &mut menus, &save_dir, &[]);
        let state = session.state.as_ref().unwrap();
        assert_eq!(state.active_side, 0);
        split_step(&mut session, &mut menus, &save_dir, &[seat_press(1, |p| p.start = true)]);
        assert_eq!(view_seats(&menus), [2, 1]);
    }

    #[test]
    fn gc_split_keyboard_esc_opens_its_seats_view_menu_and_the_mouse_keeps_to_it() {
        let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "view_kbm");
        // The keyboard is P2's: Esc (Back) opens P2's menu, the screens stay put.
        let esc = seat_press(1, |p| {
            p.keyboard = true;
            p.input.back = true;
        });
        assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[esc]), None);
        assert_eq!(view_seats(&menus), [1]);
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
        // Esc again closes it; a pad's B does not open one.
        split_step(&mut session, &mut menus, &save_dir, &[esc]);
        split_step(
            &mut session,
            &mut menus,
            &save_dir,
            &[seat_press(1, |p| p.input.back = true)],
        );
        assert!(view_seats(&menus).is_empty());
        // The mouse drives the live screens only for the commander.
        assert!(!gc_mouse_drives(&menus.galactic, Some(&session), 1));
        assert!(gc_mouse_drives(&menus.galactic, Some(&session), 0));
        // P1's Esc on the keyboard opens the commander's own menu.
        let esc0 = seat_press(0, |p| {
            p.keyboard = true;
            p.input.back = true;
        });
        split_step(&mut session, &mut menus, &save_dir, &[esc0]);
        assert_eq!(menus.galactic.screen, GcScreen::GcPause);
        assert!(view_seats(&menus).is_empty());
    }

    #[test]
    fn gc_split_a_pointer_from_a_seat_that_may_not_drive_changes_nothing() {
        use ui::shell_ps2::galactic::GcTarget;
        let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "ptr");
        let before = menus.galactic.clone();
        // P2 holds the mouse: hovering or clicking a marker neither highlights nor selects.
        for click in [false, true] {
            let p = gc_pointer_press(
                &mut menus.galactic,
                Some(&session),
                1,
                1,
                GcTarget::Body(1),
                click,
            );
            assert!(p.is_none());
        }
        assert_eq!(menus.galactic, before);
        // P1's mouse selects, through the same seat press path as its pad.
        let p = gc_pointer_press(
            &mut menus.galactic,
            Some(&session),
            0,
            0,
            GcTarget::Body(1),
            true,
        )
        .expect("the commander's click");
        assert_eq!(menus.galactic.hover_body, Some(1));
        let id = menus.galactic.bodies[1].id.clone();
        assert_eq!(
            split_step(&mut session, &mut menus, &save_dir, &[p]),
            Some(GcUiCommand::SelectBody(id))
        );
    }

    #[test]
    fn gc_split_sides_the_host_seats_click_on_confirm_confirms() {
        use ui::shell_ps2::galactic::GcTarget;
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.from_split = true;
        menus.galactic.seats = (0..2)
            .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
                seat,
                name: format!("P{}", seat + 1),
                side: 0,
                editable: true,
            })
            .collect();
        menus.galactic.set_screen(GcScreen::Sides);
        let confirm = GcTarget::Row(2);
        // P2's click on Confirm does nothing; on its own row it flips its side only.
        assert!(gc_pointer_press(&mut menus.galactic, None, 1, 1, confirm, true).is_none());
        let p = gc_pointer_press(&mut menus.galactic, None, 1, 1, GcTarget::Row(1), true).unwrap();
        assert_eq!(step_gc_seats(&mut menus, None, &[p]), None);
        let sides: Vec<u8> = menus.galactic.seats.iter().map(|s| s.side).collect();
        assert_eq!(sides, [0, 1]);
        // P1 (the host seat) may not flip P2's row, and its click on Confirm starts.
        assert!(
            gc_pointer_press(&mut menus.galactic, None, 0, 0, GcTarget::Row(1), true).is_none()
        );
        let p = gc_pointer_press(&mut menus.galactic, None, 0, 0, confirm, true).unwrap();
        assert_eq!(
            step_gc_seats(&mut menus, None, &[p]),
            Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(vec![
                (0, 0),
                (1, 1)
            ])))
        );
    }

    #[test]
    fn gc_split_quit_counts_against_the_quitting_seats_side() {
        let (session, _, _) = split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "quit4");
        // A versus battle: P2 and P4 quitting lose for side 1, P1 and P3 for side 0, whatever
        // the team-0 fallback says.
        for (seat, side) in [(0u8, 0u8), (1, 1), (2, 0), (3, 1)] {
            assert_eq!(session.human_side_for_quit(Some(seat), 0), side);
            assert_eq!(session.human_side_for_quit(Some(seat), 1), side);
        }
        let (session, _, _) = split_campaign(&[(0, 1), (1, 0)], "quit2");
        assert_eq!(session.human_side_for_quit(Some(0), 0), 1);
        assert_eq!(session.human_side_for_quit(Some(1), 1), 0);
        // Co-op: nobody named, the one human side still loses.
        let (session, _, _) = split_campaign(&[(0, 1), (1, 1)], "quit_coop");
        assert_eq!(session.human_side_for_quit(None, 0), 1);
        assert_eq!(session.human_side_for_quit(Some(1), 0), 1);
    }

    #[test]
    fn baked_scenario_keys_list_in_the_ps2_order_then_mods() {
        // The bake writes the scenarios as all/cis/imp/rep, which never match
        // the stock ids (gcw_all, ...). The list must still follow the PS2
        // Configs order, with a mod scenario after the stock four.
        let mut def = test_galaxy_def();
        def.scenarios.clear();
        for (key, era, side) in [
            ("all", "gcw", "all"),
            ("cis", "cw", "cis"),
            ("imp", "gcw", "imp"),
            ("rep", "cw", "rep"),
            ("mod.kotor_mod.kotor", "k", "sit"),
        ] {
            def.scenarios.insert(
                key.into(),
                Scenario {
                    era: era.into(),
                    name_key: format!("ifs.freeform.{key}"),
                    human_side: side.into(),
                    holds: Vec::new(),
                },
            );
        }
        let session = GcSession::new_with_def(def, test_installed_maps(), BTreeSet::new(), false);
        let mut ui = GcUiState::default();
        session.sync_ui(&mut ui);
        let ids: Vec<&str> = ui.scenarios.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["all", "cis", "rep", "imp", "mod.kotor_mod.kotor"]);
        let labels: Vec<&str> = ui.scenarios.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Rebels - Galactic Civil War",
                "CIS - Clone Wars",
                "Republic - Clone Wars",
                "Empire - Galactic Civil War",
                "SIT - k",
            ]
        );
        // Custom / Versus Setup and Load follow the scenarios in the ui stack
        // (ui view_tests every_screen_is_a_shared_component_view).
    }

    #[test]
    fn profile_difficulty_maps_to_the_gc_tier() {
        use core::skill::Difficulty::*;
        let tiers: Vec<u8> = [Easy, Normal, Hard, Elite]
            .into_iter()
            .map(gc_tier_from_profile)
            .collect();
        assert_eq!(tiers, [1, 2, 3, 4]);
    }
}
