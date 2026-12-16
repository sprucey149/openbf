//! LAN Galactic Conquest on the galaxy pages: a host session and guest
//! sessions in one process, over a fake lobby link that drops and coalesces
//! states the way the real one can (only the latest state, at most every
//! 100 ms, some never seen), with reliable requests.

use super::tests::{test_galaxy_def, test_installed_maps};
use super::*;
use ui::menu::MenuInput;

const DT: f64 = 1.0 / 60.0;

/// A small deterministic random source.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn pct(&mut self, p: u32) -> bool {
        self.next() % 100 < p
    }
}

/// One guest machine: its session, its screens, and its view of the host's campaign.
struct Guest {
    machine: u8,
    session: GcSession,
    ui: GcUiState,
    peer: GcLanPeer,
    save_dir: PathBuf,
    /// When the link last handed this guest a state.
    last_delivery: f64,
}

/// A host and its guests over the fake link.
struct Lan {
    host: GcSession,
    hui: GcUiState,
    host_dir: PathBuf,
    guests: Vec<Guest>,
    rng: Lcg,
    /// Share of the link's deliveries that never arrive.
    drop_pct: u32,
    t: f64,
    /// Requests on their way to the host (one frame late).
    in_flight: Vec<(u8, GcRequest)>,
    launches: u32,
    tmp: PathBuf,
}

fn seat(slot: u8, machine: u8, name: &str) -> GcLanSeat {
    GcLanSeat {
        slot,
        machine,
        name: name.into(),
        side: 0,
    }
}

fn session() -> GcSession {
    GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    )
}

impl Lan {
    /// A host (slot 0) and guest machines, each with its slots and names.
    fn new(tag: &str, guests: &[(u8, &[(u8, &str)])], drop_pct: u32) -> Self {
        let tmp = std::env::temp_dir().join(format!("openbf_lan_gc_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut seats = vec![seat(0, 0, "Host")];
        let mut gs = Vec::new();
        for &(machine, slots) in guests {
            for &(slot, name) in slots {
                seats.push(seat(slot, machine, name));
            }
            let mut s = session();
            s.make_lan_peer(slots.iter().map(|(sl, _)| *sl).collect(), "Host".into());
            gs.push(Guest {
                machine,
                session: s,
                ui: GcUiState::default(),
                peer: GcLanPeer::new("test-build"),
                save_dir: tmp.join(format!("guest{machine}")),
                last_delivery: -1.0,
            });
        }
        let mut host = session();
        host.make_lan_host(seats);
        let mut hui = GcUiState::default();
        host.sync_ui(&mut hui);
        hui.scenarios.retain(|s| s.id == "cw_rep");
        Self {
            host,
            hui,
            host_dir: tmp.join("host"),
            guests: gs,
            rng: Lcg(0x5eed),
            drop_pct,
            t: 0.0,
            in_flight: Vec::new(),
            launches: 0,
            tmp,
        }
    }

    /// One pad frame on a screen: `edges` as `menu_edges` gives them.
    fn press(
        session: &mut GcSession,
        ui: &mut GcUiState,
        dir: &Path,
        edges: u32,
    ) -> Option<GcCommandResult> {
        let input = MenuInput {
            up: edges & 1 != 0,
            down: edges & 2 != 0,
            left: edges & 4 != 0,
            right: edges & 8 != 0,
            confirm: edges & 16 != 0,
            back: edges & 32 != 0,
        };
        let (cmd, _, _) =
            ui::shell_ps2::galactic::step_state(ui, input, edges & 64 != 0, gc_extra_input(edges));
        cmd.map(|cmd| session.handle_command(cmd, ui, dir, "Pad"))
    }

    fn host_press(&mut self, edges: u32) -> Option<GcCommandResult> {
        let r = Self::press(&mut self.host, &mut self.hui, &self.host_dir, edges);
        if r == Some(GcCommandResult::LaunchBattle) {
            self.launches += 1;
        }
        r
    }

    /// One frame of a guest machine with several players: each seat's own presses
    /// through the shared per-seat path, the command (if any) handled.
    fn guest_seats(&mut self, g: usize, presses: &[GcSeatPress]) -> Option<GcCommandResult> {
        use ui::shell_ps2::{Page, ShellCommand, ShellMenus};
        let guest = &mut self.guests[g];
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        std::mem::swap(&mut menus.galactic, &mut guest.ui);
        let cmd = step_gc_seats(&mut menus, Some(&guest.session), presses);
        std::mem::swap(&mut menus.galactic, &mut guest.ui);
        match cmd {
            Some(ShellCommand::Galactic(c)) => {
                Some(guest.session.handle_command(c, &mut guest.ui, &guest.save_dir, "Pad"))
            }
            _ => None,
        }
    }

    fn guest_press(&mut self, g: usize, edges: u32) -> Option<GcCommandResult> {
        let guest = &mut self.guests[g];
        Self::press(&mut guest.session, &mut guest.ui, &guest.save_dir, edges)
    }

    /// Skip, then End Turn on the summary it opened (if it did), on the host or guest `g`.
    fn host_end_turn(&mut self) -> Option<GcCommandResult> {
        self.host_press(game::kbm::MENU_SQUARE);
        (self.hui.screen == GcScreen::TurnSummary).then(|| self.host_press(16))?
    }

    fn guest_end_turn(&mut self, g: usize) -> Option<GcCommandResult> {
        self.guest_press(g, game::kbm::MENU_SQUARE);
        (self.guests[g].ui.screen == GcScreen::TurnSummary).then(|| self.guest_press(g, 16))?
    }

    /// The host applies one request, as `App::gc_lan_request` does.
    fn host_take(&mut self, machine: u8, req: GcRequest) {
        match req {
            GcRequest::GcAction(a) => {
                if let Ok(GcCommandResult::LaunchBattle) =
                    self.host
                        .lan_apply_remote(machine, a, &mut self.hui, &self.host_dir)
                {
                    self.launches += 1;
                }
            }
            GcRequest::GcGalaxy { digest, missing } => {
                self.host.lan_galaxy_report(machine, &digest, &missing);
            }
            GcRequest::GcSide { slot, side } => {
                self.host
                    .lan_set_remote_side(machine, slot, side, &mut self.hui);
            }
        }
    }

    /// One frame: the host's tick, the link's delivery, the guests' requests.
    fn frame(&mut self) {
        self.t += DT;
        for (m, req) in std::mem::take(&mut self.in_flight) {
            self.host_take(m, req);
        }
        if self.host.lan_host_tick(&mut self.hui, &self.host_dir) == GcCommandResult::LaunchBattle {
            self.launches += 1;
        }
        self.host.observe_voice(&self.hui);
        let env = self.host.lan_envelope(self.t);
        for g in &mut self.guests {
            // Coalesced: at most one state per 100 ms, the latest; some lost.
            let due = self.t - g.last_delivery >= 0.1;
            if let (true, Some(env)) = (due, env.clone()) {
                g.last_delivery = self.t;
                if !self.rng.pct(self.drop_pct) && g.peer.on_envelope(env).is_ok() {
                    g.session.lan_receive(&g.peer, &mut g.ui);
                }
                g.session.observe_voice(&g.ui);
            }
            for req in g.session.take_lan_requests() {
                self.in_flight.push((g.machine, req));
            }
            if let Some(r) = g.peer.due_report(self.t) {
                self.in_flight.push((g.machine, r));
            }
        }
    }

    /// Frames until `done` holds (at most `secs` of them).
    fn run_until(&mut self, secs: f64, mut done: impl FnMut(&Self) -> bool) -> bool {
        let end = self.t + secs;
        while self.t < end {
            if done(self) {
                return true;
            }
            self.frame();
        }
        done(self)
    }

    /// The host starts the scenario: every seat on the sides screen.
    fn host_starts(&mut self) {
        assert_eq!(self.hui.screen, GcScreen::ScenarioSelect);
        self.host_press(16);
        assert_eq!(
            self.hui.screen,
            GcScreen::Sides,
            "{:?}",
            self.hui.status_message
        );
    }

    /// The host confirms the sides with its pad (the row after the seats).
    fn host_confirms(&mut self) {
        while self.hui.cursor < self.hui.seats.len() {
            self.host_press(2);
        }
        self.host_press(16);
        assert_eq!(self.host.lan_phase(), Some(GcLanPhase::Playing));
    }

    /// Every guest holds the host's latest state.
    fn synced(&self) -> bool {
        let Some(h) = self.host.state.as_ref() else {
            return false;
        };
        self.guests.iter().all(|g| {
            g.session.state.as_ref().is_some_and(|s| {
                s.turn == h.turn
                    && s.active_side == h.active_side
                    && s.sides[0].credits == h.sides[0].credits
                    && s.sides[1].credits == h.sides[1].credits
                    && s.pending.is_some() == h.pending.is_some()
                    && s.fleets == h.fleets
            }) && g.session.card_picked == self.host.card_picked
                && g.session.lan_phase() == self.host.lan_phase()
        })
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

#[test]
fn a_guest_commands_its_side_by_pad_alone_over_a_lossy_link() {
    let mut lan = Lan::new("pad", &[(1, &[(1, "Guest")])], 35);
    lan.host_starts();
    let first = lan.host.state.as_ref().unwrap().active_side;
    // The guest's sides screen opens once the galaxy is through.
    assert!(lan.run_until(30.0, |l| l.guests[0].ui.screen == GcScreen::Sides));
    assert!(lan.guests[0].ui.lan_guest);
    assert_eq!(lan.guests[0].ui.waiting_for.as_deref(), Some("Host"));
    // Its pad: the host's seat is not its to move; its own is.
    assert_eq!(lan.guest_press(0, 8), None, "the host's seat moved");
    lan.guest_press(0, 2);
    assert_eq!(lan.guest_press(0, 8), Some(GcCommandResult::Stay));
    // Back and Start do nothing on a guest's sides screen.
    assert_eq!(lan.guest_press(0, 32), None);
    assert_eq!(lan.guests[0].ui.screen, GcScreen::Sides);
    assert!(lan.run_until(5.0, |l| l
        .hui
        .seats
        .iter()
        .any(|s| s.seat == 1 && s.side != first)));
    lan.host_confirms();
    assert!(lan.run_until(10.0, Lan::synced));
    assert_eq!(lan.guests[0].ui.screen, GcScreen::GalaxyOverview);

    // The host's turn: the guest watches, its inputs off.
    assert!(lan.hui.can_act);
    assert!(!lan.guests[0].ui.can_act);
    assert_eq!(lan.guests[0].ui.waiting_for.as_deref(), Some("Host"));
    assert_eq!(lan.guest_end_turn(0), None);
    let turn = lan.host.state.as_ref().unwrap().turn;
    assert_eq!(
        lan.host_end_turn(),
        Some(GcCommandResult::Stay)
    );
    // The guest's side now: it commands, the host watches.
    let state = lan.host.state.as_ref().unwrap();
    assert_eq!(state.active_side, 1 - first);
    assert!(state.turn > turn);
    assert!(!lan.hui.can_act);
    assert_eq!(lan.hui.waiting_for.as_deref(), Some("Guest"));
    assert_eq!(
        lan.host_end_turn(),
        None,
        "a watcher ended a turn"
    );
    assert!(lan.run_until(10.0, Lan::synced));
    assert!(lan.guests[0].ui.can_act);
    assert_eq!(
        gc_focus(&lan.guests[0].ui, Some(&lan.guests[0].session)),
        GcFocus::Seat(1)
    );
    let turn = lan.host.state.as_ref().unwrap().turn;
    lan.guest_end_turn(0);
    assert!(lan.run_until(5.0, |l| l.host.state.as_ref().unwrap().turn > turn));
    assert_eq!(lan.host.state.as_ref().unwrap().active_side, first);
    assert!(lan.run_until(10.0, Lan::synced));
    assert!(lan.hui.can_act && !lan.guests[0].ui.can_act);
}

#[test]
fn both_sides_pick_cards_then_the_host_launches_and_everyone_sees_the_result() {
    let mut lan = Lan::new("cards", &[(1, &[(1, "Guest")])], 20);
    lan.host_starts();
    let first = lan.host.state.as_ref().unwrap().active_side;
    assert_eq!(first, 0, "the test galaxy's scenario starts with side 0");
    // Versus: the guest takes side 1 (the host moves it on its sides screen).
    lan.host_press(2);
    lan.host_press(8);
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    // The host attacks Tatooine: a space battle, both commanders pick.
    let r = lan.host.handle_command(
        GcUiCommand::MoveFleet {
            to_body: "tat".into(),
            land_site: Some("bf2.tat2".into()),
        },
        &mut lan.hui,
        &lan.host_dir,
        "Host",
    );
    assert_eq!(r, GcCommandResult::Stay);
    assert_eq!(lan.hui.screen, GcScreen::CardPick);
    assert!(lan.run_until(10.0, |l| l.guests[0].ui.screen == GcScreen::CardPick));
    assert_eq!(lan.guests[0].ui.card_pick_side, 1);
    assert!(lan.guests[0].ui.can_act);
    // Simultaneous: the guest picks first ("no card"), then the host.
    assert_eq!(lan.guest_press(0, 16), Some(GcCommandResult::Stay));
    assert!(!lan.guests[0].ui.can_act, "a picked side cannot pick again");
    assert!(lan.run_until(5.0, |l| l.host.card_picked[1]));
    assert_eq!(lan.launches, 0);
    assert_eq!(lan.hui.card_pick_side, 0);
    lan.host_press(16);
    assert_eq!(lan.launches, 1, "both picked: one launch");
    // Asked once: no second launch while it loads.
    lan.run_until(1.0, |_| false);
    assert_eq!(lan.launches, 1);
    let battle = lan.host.next_battle().expect("queued battle");
    assert_eq!(battle.kind, BattleKind::Space);

    // The host applies the battle's outcome; every machine sees the result.
    lan.host
        .apply_battle_outcome(1, &mut lan.hui, &lan.host_dir)
        .expect("outcome");
    assert_eq!(lan.hui.screen, GcScreen::BattleResult);
    assert!(lan.run_until(10.0, |l| l.guests[0].ui.screen == GcScreen::BattleResult));
    assert!(lan.guests[0]
        .ui
        .battle_result
        .as_ref()
        .is_some_and(|r| r.human_won));
    assert!(lan.hui.battle_result.as_ref().is_some_and(|r| !r.human_won));
    // The AI waits while the host reads the result; Continue moves on.
    let turn = lan.host.state.as_ref().unwrap().turn;
    lan.run_until(1.0, |_| false);
    assert_eq!(lan.host.state.as_ref().unwrap().turn, turn);
    lan.host_press(16);
    assert_ne!(lan.hui.screen, GcScreen::BattleResult);
    lan.guest_press(0, 16);
    assert_ne!(lan.guests[0].ui.screen, GcScreen::BattleResult);
    assert!(lan.run_until(10.0, Lan::synced));
}

#[test]
fn co_op_sides_fight_the_ai_which_plays_on_the_host() {
    let mut lan = Lan::new("coop", &[(1, &[(1, "Guest")])], 20);
    lan.host_starts();
    lan.host_confirms();
    let state = lan.host.state.as_ref().unwrap();
    assert!(matches!(
        state.sides[0].controller,
        SideController::LanCommander(0)
    ));
    assert_eq!(state.sides[1].controller, SideController::Ai);
    assert!(lan.run_until(30.0, Lan::synced));
    let turn = lan.host.state.as_ref().unwrap().turn;
    lan.host_end_turn();
    // The AI's turn ran on the host: side 0 again, or a battle it started.
    let state = lan.host.state.as_ref().unwrap();
    assert!(state.turn >= turn + 2 || state.pending.is_some());
    assert!(lan.run_until(10.0, Lan::synced));
    // The guest is on the host's side but not its commander: it watches.
    assert!(!lan.guests[0].ui.can_act);
    assert_eq!(lan.guests[0].ui.waiting_for.as_deref(), Some("Host"));
}

#[test]
fn on_a_two_player_guest_only_the_commander_seat_drives() {
    let mut lan = Lan::new("split", &[(1, &[(1, "Ann"), (2, "Ben")])], 0);
    lan.host_starts();
    // Ann and Ben take side 1 (the host moves both); Ann (slot 1) commands it.
    for _ in 0..2 {
        lan.host_press(2);
        lan.host_press(8);
    }
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    lan.host_end_turn();
    assert!(lan.run_until(10.0, Lan::synced));
    let g = &lan.guests[0];
    assert!(g.ui.can_act);
    assert_eq!(gc_focus(&g.ui, Some(&g.session)), GcFocus::Seat(1));
    // Ben's slot never commands while Ann is seated.
    assert_eq!(
        commander_seat(&g.session.lan_seats(), 1).map(|s| s.slot),
        Some(1)
    );
}

#[test]
fn a_leaving_guest_hands_command_on_or_to_the_ai_and_the_host_save_resumes() {
    let mut lan = Lan::new("leave", &[(1, &[(1, "Ann")]), (3, &[(3, "Cid")])], 10);
    lan.host_starts();
    // Ann and Cid on side 1: Ann commands it.
    for _ in 0..2 {
        lan.host_press(2);
        lan.host_press(8);
    }
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    let ctl = |l: &Lan| l.host.state.as_ref().unwrap().sides[1].controller.clone();
    assert_eq!(ctl(&lan), SideController::LanCommander(1));
    // Ann leaves: Cid commands.
    assert!(lan.host.lan_remove_slot(1, &mut lan.hui, &lan.host_dir));
    assert_eq!(ctl(&lan), SideController::LanCommander(3));
    // Cid leaves: the AI has side 1.
    assert!(lan.host.lan_remove_slot(3, &mut lan.hui, &lan.host_dir));
    assert_eq!(ctl(&lan), SideController::Ai);
    assert!(
        !lan.host.lan_remove_slot(0, &mut lan.hui, &lan.host_dir),
        "the host is never removed"
    );

    // The host's save is a LAN save, listed as one, and resumes on the
    // sides screen with the names' sides.
    let id = autosave_id(lan.host.state.as_ref().unwrap());
    assert!(id.starts_with("lan_"), "{id}");
    let saved = read_save(&lan.host_dir.join(format!("{id}.gcs"))).expect("host save");
    assert_eq!(saved.seats.get("Ann"), Some(&1));
    let mut again = session();
    again.make_lan_host(vec![seat(0, 0, "Host"), seat(1, 1, "Ann")]);
    let mut ui = GcUiState::default();
    again.handle_command(
        GcUiCommand::OpenSaves { save_mode: false },
        &mut ui,
        &lan.host_dir,
        "Host",
    );
    assert!(ui.saves.iter().any(|s| s.id == id && s.lan));
    again.handle_command(
        GcUiCommand::LoadGame { save_id: id },
        &mut ui,
        &lan.host_dir,
        "Host",
    );
    assert_eq!(ui.screen, GcScreen::Sides);
    assert_eq!(again.lan_phase(), Some(GcLanPhase::Sides));
    assert_eq!(
        ui.seats.iter().find(|s| s.seat == 1).map(|s| s.side),
        Some(1)
    );
}

#[test]
fn a_guest_keeps_a_fork_copy_it_can_continue_alone() {
    let mut lan = Lan::new("fork", &[(1, &[(1, "Guest")])], 0);
    lan.host_starts();
    lan.host_press(2);
    lan.host_press(8);
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    let g = &lan.guests[0];
    let own = g.session.lan_own_side();
    assert_eq!(own, Some(1));
    let path = g
        .peer
        .save_fork_copy(&g.save_dir, "Host", own)
        .expect("fork copy");
    // The host leaves: the copy is a solo campaign in the guest's own list.
    let mut solo = session();
    let mut ui = GcUiState::default();
    solo.handle_command(
        GcUiCommand::OpenSaves { save_mode: false },
        &mut ui,
        &g.save_dir,
        "Guest",
    );
    let id = path.file_stem().unwrap().to_string_lossy().into_owned();
    assert!(
        ui.saves.iter().any(|s| s.id == id && !s.lan),
        "{:?}",
        ui.saves
    );
    solo.handle_command(
        GcUiCommand::LoadGame { save_id: id },
        &mut ui,
        &g.save_dir,
        "Guest",
    );
    let state = solo.state.as_ref().expect("solo campaign");
    assert_eq!(state.sides[1].controller, SideController::Local(vec![0]));
    assert_eq!(state.sides[0].controller, SideController::Ai);
    assert!(!solo.is_lan());
}

fn press(seat: u8, pane: u8, f: impl FnOnce(&mut GcSeatPress)) -> GcSeatPress {
    let mut p = GcSeatPress {
        seat,
        pane,
        ..Default::default()
    };
    f(&mut p);
    p
}

/// A guest machine with two players (Ann, slot 1, its own; Ben, slot 2) on side 1.
fn two_player_guest(tag: &str) -> Lan {
    let mut lan = Lan::new(tag, &[(1, &[(1, "Ann"), (2, "Ben")])], 25);
    lan.host_starts();
    assert!(lan.run_until(30.0, |l| l.guests[0].ui.screen == GcScreen::Sides));
    assert_eq!(gc_focus(&lan.guests[0].ui, Some(&lan.guests[0].session)), GcFocus::EachSeat);
    // Ben flips his own row with his own pad; Ann's cursor moves to hers and flips it.
    assert_eq!(
        lan.guest_seats(0, &[press(2, 1, |p| p.input.right = true)]),
        Some(GcCommandResult::Stay)
    );
    lan.guest_seats(0, &[press(1, 0, |p| p.input.down = true)]);
    lan.guest_seats(0, &[press(1, 0, |p| p.input.right = true)]);
    assert!(lan.run_until(5.0, |l| l
        .hui
        .seats
        .iter()
        .filter(|s| s.seat != 0)
        .all(|s| s.side == 1)));
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    lan
}

#[test]
fn a_two_player_guest_watches_a_remote_turn_with_no_local_action_focus() {
    let mut lan = two_player_guest("remote");
    // The host's turn: nobody here acts; Ann (the machine's first seat) browses.
    let g = &lan.guests[0];
    assert_eq!(gc_focus(&g.ui, Some(&g.session)), GcFocus::Watch(1));
    assert!(!g.ui.can_act);
    assert_eq!(g.ui.waiting_for.as_deref(), Some("Host"));
    let turn = lan.host.state.as_ref().unwrap().turn;
    for seat in [1, 2] {
        let p = press(seat, seat - 1, |p| p.extra.end_turn = true);
        assert_eq!(lan.guest_seats(0, &[p]), None, "slot {seat} ended the host's turn");
    }
    // Ben's Start opens his view-only menu, with Leave Game; Ann's mouse browses, Ben's not.
    lan.guest_seats(0, &[press(2, 1, |p| p.start = true)]);
    let g = &lan.guests[0];
    assert_eq!(g.ui.view_menus.len(), 1);
    assert_eq!(g.ui.view_menus[0].name, "Ben");
    let rows = ui::shell_ps2::galactic::gc_view_menu_rows(&g.ui);
    assert_eq!(
        rows.iter().filter(|r| r.1).map(|r| r.0).collect::<Vec<_>>(),
        ["Resume Game", "Leave Game"]
    );
    assert!(gc_mouse_drives(&g.ui, Some(&g.session), 1));
    assert!(!gc_mouse_drives(&g.ui, Some(&g.session), 2));
    // The host acts all along.
    lan.host_end_turn();
    assert!(lan.host.state.as_ref().unwrap().turn > turn);
    assert!(lan.run_until(10.0, Lan::synced));
    lan.guest_seats(0, &[]);
    // Side 1's turn: Ann commands; Ben's menu stays, he still lacks focus.
    let g = &lan.guests[0];
    assert_eq!(gc_focus(&g.ui, Some(&g.session)), GcFocus::Seat(1));
    assert_eq!(g.ui.view_menus.len(), 1);
    assert_eq!(g.ui.focus_name.as_deref(), Some("Ann"));
}

#[test]
fn on_a_two_player_guest_only_the_commander_acts_while_a_view_menu_is_open() {
    let mut lan = two_player_guest("ann");
    lan.host_end_turn();
    assert!(lan.run_until(10.0, Lan::synced));
    let g = &lan.guests[0];
    assert!(g.ui.can_act);
    assert_eq!(gc_focus(&g.ui, Some(&g.session)), GcFocus::Seat(1));
    // Ben neither ends the turn nor moves the screens; his Start opens his menu.
    let body = lan.guests[0].ui.selected_body;
    let turn = lan.host.state.as_ref().unwrap().turn;
    for p in [
        press(2, 1, |p| p.extra.end_turn = true),
        press(2, 1, |p| p.input.down = true),
        press(2, 1, |p| p.start = true),
    ] {
        assert_eq!(lan.guest_seats(0, &[p]), None);
    }
    assert_eq!(lan.guests[0].ui.selected_body, body);
    assert_eq!(lan.guests[0].ui.screen, GcScreen::GalaxyOverview);
    assert_eq!(lan.guests[0].ui.view_menus.len(), 1);
    // The mouse belongs to the commander alone.
    let g = &lan.guests[0];
    assert!(gc_mouse_drives(&g.ui, Some(&g.session), 1));
    assert!(!gc_mouse_drives(&g.ui, Some(&g.session), 2));
    // Ann ends the turn with Ben's menu open.
    lan.guest_seats(0, &[press(1, 0, |p| p.extra.end_turn = true)]);
    assert_eq!(lan.guests[0].ui.screen, GcScreen::TurnSummary);
    assert_eq!(
        lan.guest_seats(0, &[press(1, 0, |p| p.input.confirm = true)]),
        Some(GcCommandResult::Stay)
    );
    assert!(lan.run_until(5.0, |l| l.host.state.as_ref().unwrap().turn > turn));
    assert_eq!(lan.guests[0].ui.view_menus.len(), 1);
}

#[test]
fn a_guest_seat_leaves_the_lan_game_from_its_view_menu() {
    let mut lan = two_player_guest("leave_menu");
    lan.guest_seats(0, &[press(2, 1, |p| p.start = true)]);
    // Down to Leave Game (past the disabled rows), A: the guest's own Quit.
    lan.guest_seats(0, &[press(2, 1, |p| p.input.down = true)]);
    assert_eq!(
        lan.guest_seats(0, &[press(2, 1, |p| p.input.confirm = true)]),
        Some(GcCommandResult::ReturnToShell)
    );
    assert!(lan.guests[0].ui.view_menus.is_empty());
    // The host keeps its campaign (the guest's leaving is the lobby's to report).
    assert!(lan.host.state.is_some());
}

/// Each machine speaks for its own side: the host's attack is its advisor's, the guest
/// defending hears nothing of it, and each hears the result from its own side.
#[test]
fn each_lan_machine_hears_its_own_sides_advisor() {
    let mut lan = Lan::new("voice", &[(1, &[(1, "Guest")])], 0);
    lan.host_starts();
    lan.host_press(2);
    lan.host_press(8);
    lan.host_confirms();
    assert!(lan.run_until(30.0, Lan::synced));
    let says = |v: Vec<GcVoice>| -> Vec<String> {
        v.into_iter()
            .filter_map(|v| match v {
                GcVoice::Say(n) => Some(n),
                GcVoice::Stop => None,
            })
            .collect()
    };
    lan.host.observe_voice(&lan.hui);
    let host_start = says(lan.host.take_voice());
    assert_eq!(host_start, vec!["mtg_rep_fleet_select"], "the host's turn");
    let guest_start = says(lan.guests[0].session.take_voice());
    assert!(guest_start.is_empty(), "not the guest's turn: {guest_start:?}");
    let r = lan.host.handle_command(
        GcUiCommand::MoveFleet {
            to_body: "tat".into(),
            land_site: Some("bf2.tat2".into()),
        },
        &mut lan.hui,
        &lan.host_dir,
        "Host",
    );
    assert_eq!(r, GcCommandResult::Stay);
    assert!(lan.run_until(10.0, |l| l.guests[0].ui.screen == GcScreen::CardPick));
    assert_eq!(says(lan.host.take_voice()), vec!["mtg_rep_fleet_attacking_us"]);
    assert!(says(lan.guests[0].session.take_voice()).is_empty());
    lan.guest_press(0, 16);
    assert!(lan.run_until(5.0, |l| l.host.card_picked[1]));
    lan.host_press(16);
    assert!(lan.run_until(1.0, |l| l.guests[0].session.card_picked == [true, true]));
    // The guest wins: the host's attack lost, the guest defended.
    lan.host
        .apply_battle_outcome(1, &mut lan.hui, &lan.host_dir)
        .expect("outcome");
    lan.host.observe_voice(&lan.hui);
    assert!(lan.run_until(10.0, |l| l.guests[0].ui.screen == GcScreen::BattleResult));
    assert_eq!(says(lan.host.take_voice()), vec!["mtg_rep_fleet_lost_us"]);
    assert_eq!(
        says(lan.guests[0].session.take_voice()),
        vec!["mtg_cis_fleet_defended_us"]
    );
}
