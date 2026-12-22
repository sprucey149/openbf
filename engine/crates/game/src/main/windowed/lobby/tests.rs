use super::*;

/// Boxed: the test's own frame would hold every by-value copy of the
/// 100 KB App a debug build makes.
fn app() -> Box<App> {
    Box::new(App::new(
        Default::default(),
        Default::default(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    ))
}

fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .expect("a free UDP port")
}

/// Both lobbies, frame by frame, until `done` holds (5 s at most).
pub(crate) fn run(host: &mut App, guest: &mut App, mut done: impl FnMut(&App, &App) -> bool) {
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < 5.0 {
        if done(host, guest) {
            return;
        }
        for a in [&mut *host, &mut *guest] {
            if matches!(a.screen, Screen::Lobby) {
                a.redraw_lobby(1.0 / 60.0).expect("lobby frame");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    assert!(done(host, guest), "not reached in 5 s");
}

/// A host's lobby and a guest in it, over UDP on this machine.
pub(crate) fn lobby_pair() -> (Box<App>, Box<App>) {
    let port = free_port();
    let mut host = app();
    host.host_from_shell(4, port, 0, true).expect("hosting");
    host.enter_lobby();
    let mut guest = app();
    let mut args = guest.lan_args(false);
    args.addr = Some(format!("127.0.0.1:{port}"));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let n = NetplaySession::join(args, guest.lan_profile(), addr).expect("joining");
    guest.netplay = Some(n);
    guest.enter_lobby();
    run(&mut host, &mut guest, |_, g| {
        g.netplay
            .as_ref()
            .and_then(|n| n.lobby.state.as_ref())
            .is_some_and(|s| s.roster.len() == 2)
    });
    (host, guest)
}

/// The Tailscale fix, over UDP on this machine: a recent game is written
/// only once the host accepts the guest, under the host's name; the next
/// Join Game asks that address by unicast (no broadcast is needed to
/// reach it), shows the host's answer on the recent row, and one press
/// joins it.
#[test]
fn a_recent_game_is_written_on_welcome_and_found_again_by_unicast() {
    let port = free_port();
    let mut host = app();
    host.profile.name = "Ann".into();
    host.host_from_shell(4, port, 0, true).expect("hosting");
    host.enter_lobby();
    let mut guest = app();
    guest.profile.name = "Bo".into();
    // An address nobody hosts on: no welcome, no recent game.
    let dead = free_port();
    let dead_text = format!("127.0.0.1:{dead}");
    guest
        .join_from_shell(&dead_text, SocketAddr::from(([127, 0, 0, 1], dead)))
        .expect("joining");
    for _ in 0..50 {
        guest.net_idle();
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    assert!(
        guest.recent_games().games.is_empty(),
        "not before a welcome"
    );
    guest.netplay.take().unwrap().shutdown();
    let text = format!("127.0.0.1:{port}");
    guest
        .join_from_shell(&text, SocketAddr::from(([127, 0, 0, 1], port)))
        .expect("joining");
    guest.enter_lobby();
    run(&mut host, &mut guest, |_, g| {
        g.recent_games
            .as_ref()
            .and_then(|r| r.games.first())
            .is_some_and(|r| r.addr == text && r.name == "Ann" && r.last_joined_unix > 0)
    });
    assert_eq!(guest.recent_games().games.len(), 1);
    guest.netplay.take().unwrap().shutdown();
    // Join Game again: the recent game answers on its own row.
    let mut front = FrontShell::new(&guest.assets_dir);
    front.mp = Some(MpPage::join(guest.recent_rows()));
    let live = |f: &FrontShell| match f.mp.as_ref() {
        Some(MpPage::Join(j)) => j.page.recent.first().and_then(|r| r.live.clone()),
        _ => None,
    };
    let start = Instant::now();
    while live(&front).is_none() && start.elapsed().as_secs_f32() < 5.0 {
        host.redraw_lobby(1.0 / 60.0).expect("host frame");
        assert!(guest
            .step_mp(&mut front, Default::default(), false, 1.0 / 60.0)
            .is_none());
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    let row = live(&front).expect("the recent game answered within 5 s");
    assert_eq!(row.name, "Ann");
    assert_eq!(row.refusal, None, "same build");
    let Some(MpPage::Join(j)) = front.mp.as_ref() else {
        unreachable!()
    };
    assert!(j.page.hosts.is_empty(), "listed once, on its recent row");
    assert_eq!(
        j.page.row_ids()[j.page.cursor],
        ui::lobby::JoinRow::Recent(0)
    );
    assert!(j.page.rows()[j.page.cursor]
        .label
        .starts_with("Ann \u{2014} in the lobby"));
    let press = ui::menu::MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert!(matches!(
        guest.step_mp(&mut front, press, false, 1.0 / 60.0),
        Some(MpDone::Join(ui::lobby::JoinCommand::Connect(t))) if t == text
    ));
    // Square forgets it, and the next Join Game no longer lists it.
    let forget = guest.step_mp(&mut front, Default::default(), true, 1.0 / 60.0);
    guest.front = Some(front);
    guest.mp_done(forget.expect("forget"));
    assert!(guest.recent_games().games.is_empty());
    if let Some(n) = host.netplay.take() {
        n.shutdown();
    }
}

/// Headless, over UDP on this machine: Start Hosting opens the lobby;
/// a guest joins and draws the host's state (roster, phase); at the
/// results it is ready by itself, so the host's ready check completes
/// and the playlist's end returns everyone to the setup screen; Kick
/// ends the guest's session with plain text.
#[test]
fn a_guest_joins_the_lobby_waits_at_the_results_and_can_be_kicked() {
    let port = free_port();
    let mut host = app();
    host.profile.name = "Ann".into();
    host.host_from_shell(4, port, 0b11, true).expect("hosting");
    host.enter_lobby();
    assert!(matches!(host.screen, Screen::Lobby));
    let mut guest = app();
    guest.profile.name = "Bo".into();
    let mut args = guest.lan_args(false);
    args.addr = Some(format!("127.0.0.1:{port}"));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let n = NetplaySession::join(args, guest.lan_profile(), addr).expect("joining");
    guest.netplay = Some(n);
    guest.enter_lobby();
    let state = |a: &App| a.netplay.as_ref().and_then(|n| n.lobby.state.clone());
    run(&mut host, &mut guest, |_, g| {
        state(g).is_some_and(|s| s.roster.len() == 2)
    });
    let s = state(&guest).unwrap();
    assert_eq!(s.phase, LobbyPhase::Choosing);
    assert_eq!(
        s.roster.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["Ann", "Bo"]
    );
    assert_eq!((s.cheat_policy, s.max_players, s.lag_comp), (0b11, 4, true));
    assert!(guest.netplay.as_ref().unwrap().lobby.ia.is_some());
    host.profile.career.medals[0] = 3;
    guest.profile.career.medals[0] = 7;
    // The results' ready check: the host has left its pages.
    {
        let n = host.netplay.as_mut().unwrap();
        n.lobby.phase = LobbyPhase::Results { ready: Vec::new() };
        n.lobby.ready.insert(0);
        n.lobby.results_at = Some(Instant::now());
    }
    run(&mut host, &mut guest, |h, _| {
        h.netplay.as_ref().unwrap().lobby.phase == LobbyPhase::Choosing
    });
    let setup = host
        .netplay
        .as_ref()
        .unwrap()
        .host_setup("bf2", &host.session, &host.profile);
    assert_eq!(setup.humans[0].name, "Ann");
    assert_eq!(setup.humans[0].profile.medals[0], 3);
    assert_eq!(setup.humans[1].name, "Bo");
    assert_eq!(setup.humans[1].profile.medals[0], 7);
    let lines = host.netplay.as_mut().unwrap().lobby.lines();
    assert!(
        lines.iter().any(|l| l.contains("playlist is over")),
        "{lines:?}"
    );
    // Kick: the guest's session ends with why.
    let slot = *host
        .netplay
        .as_ref()
        .unwrap()
        .peer
        .guests()
        .keys()
        .next()
        .unwrap();
    host.netplay
        .as_mut()
        .unwrap()
        .link
        .host(net::HostCommand::Kick { slot, ban: false });
    run(&mut host, &mut guest, |_, g| {
        g.netplay.as_ref().is_some_and(|n| n.ended.is_some())
    });
    let why = guest.netplay.as_ref().unwrap().ended.clone().unwrap().0;
    assert_eq!(why, "The host removed you from the game");
    for mut a in [host, guest] {
        if let Some(n) = a.netplay.take() {
            n.shutdown();
        }
    }
}

/// Issue #194 B19, headless over UDP on this machine: the host plays with
/// a second local player (Rex) and a guest machine joins with two (Bo and
/// Leia). Every roster groups the rows by machine (the host's own first,
/// a machine's first player before its further one), the round's seats
/// carry the host's local with its own profile, one Ready answers for the
/// guest machine, the host's own player is never kicked, and a kick from
/// Leia's row removes the whole guest machine.
#[test]
fn a_two_player_guest_machine_groups_readies_and_is_kicked_whole() {
    let port = free_port();
    let mut host = app();
    host.profile.name = "Ann".into();
    host.host_from_shell(4, port, 0, true).expect("hosting");
    let local = |base: PlayerProfile, seat: u8, name: &str, medals: u32| {
        let mut profile = base;
        profile.name = name.into();
        profile.medals[0] = medals;
        super::super::lan::LanLocal {
            seat,
            name: name.into(),
            profile,
            slot: None,
        }
    };
    let rex = local(host.lan_profile(), 1, "Rex", 5);
    host.netplay.as_mut().unwrap().add_host_locals(vec![rex]);
    host.enter_lobby();
    let mut guest = app();
    guest.profile.name = "Bo".into();
    let mut args = guest.lan_args(false);
    args.addr = Some(format!("127.0.0.1:{port}"));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let leia = local(guest.lan_profile(), 2, "Leia", 0);
    let n =
        NetplaySession::join_locals(args, guest.lan_profile(), addr, vec![leia]).expect("joining");
    guest.netplay = Some(n);
    guest.enter_lobby();
    let state = |a: &App| a.netplay.as_ref().and_then(|n| n.lobby.state.clone());
    run(&mut host, &mut guest, |_, g| {
        state(g).is_some_and(|s| s.roster.len() == 4)
    });
    let rows = |a: &App| {
        roster_rows(a.netplay.as_ref().unwrap())
            .into_iter()
            .map(|r| (r.name.clone(), r.machine, r.follows()))
            .collect::<Vec<_>>()
    };
    let bo = guest.netplay.as_ref().unwrap().peer.local_slot;
    let leia_slot = guest.netplay.as_ref().unwrap().locals[0]
        .slot
        .expect("Leia's slot");
    assert_ne!(bo, 0);
    let want = vec![
        ("Ann".to_owned(), 0, false),
        ("Rex".to_owned(), 0, true),
        ("Bo".to_owned(), bo, false),
        ("Leia".to_owned(), bo, true),
    ];
    assert_eq!(rows(&host), want, "the host's roster, grouped");
    assert_eq!(rows(&guest), want, "the guest's copy, grouped the same");
    {
        let n = host.netplay.as_ref().unwrap();
        let rex = n.locals[0].slot.expect("Rex's slot");
        assert!(n.peer.host_local(rex) && !n.peer.host_local(bo));
        assert_eq!(n.peer.machine_of(leia_slot), bo);
        let setup = n.host_setup("bf2", &host.session, &host.profile);
        let seats: Vec<_> = setup
            .humans
            .iter()
            .map(|h| (h.slot, h.name.as_str()))
            .collect();
        assert_eq!(
            seats,
            [(0, "Ann"), (rex, "Rex"), (bo, "Bo"), (leia_slot, "Leia")]
        );
        assert_eq!(setup.humans[1].profile.medals[0], 5, "Rex's own profile");
    }
    // The results' ready check: the guest machine's one Ready answers.
    {
        let n = host.netplay.as_mut().unwrap();
        n.lobby.phase = LobbyPhase::Results { ready: Vec::new() };
        n.lobby.ready.insert(0);
        n.lobby.results_at = Some(Instant::now());
    }
    run(&mut host, &mut guest, |h, _| {
        h.netplay.as_ref().unwrap().lobby.phase == LobbyPhase::Choosing
    });
    // The host's own Rex: no kick.
    let n = host.netplay.as_mut().unwrap();
    let rex = n.locals[0].slot.unwrap();
    lobby_kick(n, rex);
    assert_eq!(roster_rows(n).len(), 4, "the host's own player stays");
    // From Leia's row the pad asks for, then kicks, her machine.
    let table = roster_rows(n);
    let mut nav = ui::lobby::RosterNav::default();
    nav.input(true, Default::default(), &table, true);
    nav.focus = table.iter().position(|r| r.slot == leia_slot);
    let accept = ui::menu::MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert_eq!(nav.input(false, accept, &table, true), None);
    let machine = nav.input(false, accept, &table, true);
    assert_eq!(machine, Some(bo), "the machine, by its first slot");
    lobby_kick(n, bo);
    run(&mut host, &mut guest, |h, g| {
        g.netplay.as_ref().is_some_and(|n| n.ended.is_some())
            && h.netplay.as_ref().unwrap().peer.guests().is_empty()
    });
    assert_eq!(
        rows(&host),
        want[..2].to_vec(),
        "both of the machine's players left"
    );
    let lines = host.netplay.as_mut().unwrap().lobby.lines();
    assert!(
        lines
            .iter()
            .any(|l| l == "Bo and Leia were removed from the game"),
        "{lines:?}"
    );
    for mut a in [host, guest] {
        if let Some(n) = a.netplay.take() {
            n.shutdown();
        }
    }
}

/// Issue #168, the first VPN playtest: the host's player list works
/// without a mouse (Square / X / Space in, Up / Down, Accept twice to
/// kick, Back out; keys and pad buttons make the same menu bits), the
/// setup screen under it gets none of those presses, and every peer
/// knows every human by his session name, kept after he leaves.
#[test]
fn the_host_kicks_from_the_player_list_without_a_mouse() {
    let port = free_port();
    let mut host = app();
    host.profile.name = "Ann".into();
    host.host_from_shell(4, port, 0, true).expect("hosting");
    host.enter_lobby();
    let mut guest = app();
    guest.profile.name = "Bo".into();
    let mut args = guest.lan_args(false);
    args.addr = Some(format!("127.0.0.1:{port}"));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let n = NetplaySession::join(args, guest.lan_profile(), addr).expect("joining");
    guest.netplay = Some(n);
    guest.enter_lobby();
    let names = |a: &App| {
        a.netplay
            .as_ref()
            .map(|n| n.names().values().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    run(&mut host, &mut guest, |h, g| {
        names(h) == ["Ann", "Bo"] && names(g) == ["Ann", "Bo"]
    });
    let nav = |a: &App| a.netplay.as_ref().unwrap().lobby.roster_nav;
    // The setup screen's place, its entrance clock aside.
    let ia = |a: &App| {
        let mut ia = a.netplay.as_ref().unwrap().lobby.ia.clone().unwrap();
        ia.on_page = 0.0;
        ia
    };
    let screen = ia(&host);
    // One frame of the host with `keys` tapped.
    let press = |a: &mut App, keys: u32| {
        a.keys_tapped |= keys;
        a.redraw_lobby(1.0 / 60.0).expect("lobby frame");
    };
    let space = game::kbm::menu_key(winit::keyboard::KeyCode::Space);
    let down = game::kbm::menu_key(winit::keyboard::KeyCode::ArrowDown);
    let enter = game::kbm::menu_key(winit::keyboard::KeyCode::Enter);
    let back = game::kbm::menu_key(winit::keyboard::KeyCode::Backspace);
    press(&mut host, space);
    assert_eq!(nav(&host).focus, Some(0), "in the list, on the host");
    press(&mut host, down);
    assert_eq!(nav(&host).focus, Some(1), "on Bo");
    assert_eq!(ia(&host), screen, "the setup screen saw no press");
    press(&mut host, enter);
    assert_eq!(nav(&host).confirm, Some(1), "asks first, for Bo");
    press(&mut host, back);
    assert!(
        nav(&host).active() && nav(&host).confirm.is_none(),
        "Back cancels"
    );
    press(&mut host, enter);
    press(&mut host, enter);
    assert!(matches!(host.screen, Screen::Lobby), "Back never left");
    run(&mut host, &mut guest, |_, g| {
        g.netplay.as_ref().is_some_and(|n| n.ended.is_some())
    });
    let why = guest.netplay.as_ref().unwrap().ended.clone().unwrap().0;
    assert_eq!(why, "The host removed you from the game");
    run(&mut host, &mut guest, |h, _| {
        h.netplay.as_ref().unwrap().peer.guests().is_empty()
    });
    let host_lines = host.netplay.as_mut().unwrap().lobby.lines();
    assert!(host_lines
        .iter()
        .any(|l| l == "Bo was removed from the game"));
    assert_eq!(names(&host), ["Ann", "Bo"], "Bo keeps his name");
    // Back closes the list and gives the screen its input back.
    press(&mut host, back);
    assert!(!nav(&host).active() && nav(&host).hidden);
    assert!(matches!(host.screen, Screen::Lobby));
    // Back from a round, the list never keeps the pad it held.
    press(&mut host, space);
    assert!(nav(&host).active());
    host.net_to_lobby(None);
    assert!(!nav(&host).active() && nav(&host).confirm.is_none());
    for mut a in [host, guest] {
        if let Some(n) = a.netplay.take() {
            n.shutdown();
        }
    }
}

/// Discovery asks the limited broadcast first, on the default port.
#[test]
fn the_browser_asks_the_limited_broadcast() {
    let t = browse_targets();
    assert_eq!(
        t[0],
        SocketAddr::from(([255, 255, 255, 255], net::DEFAULT_PORT))
    );
    assert!(t.iter().all(|a| a.port() == net::DEFAULT_PORT));
}

/// Join Game asks the broadcasts and, by unicast, every recent game
/// that resolved (over a tunnel the only way to hear it), once each.
#[test]
fn the_browser_asks_the_recent_games_by_unicast() {
    let a = |s: &str| s.parse::<SocketAddr>().unwrap();
    let broadcasts = [a("255.255.255.255:37450"), a("192.168.1.255:37450")];
    let recent = [
        Some(a("100.64.0.9:37450")),
        None,
        Some(a("100.64.0.9:37450")),
        Some(a("10.0.0.4:40000")),
    ];
    assert_eq!(
        join_targets(&broadcasts, &recent),
        [
            a("255.255.255.255:37450"),
            a("192.168.1.255:37450"),
            a("100.64.0.9:37450"),
            a("10.0.0.4:40000"),
        ]
    );
    assert_eq!(resolve_v4("10.0.0.4"), Some(a("10.0.0.4:37450")));
    assert_eq!(
        resolve_v4("[::1]:37450"),
        None,
        "the browser's socket is IPv4"
    );
}

/// Issue #128: the LAN lobby is a menu too, and its frames keep the
/// shell music going: over twelve minutes in the host's lobby a take
/// follows the last after the shell's gap (the lobby used to leave the
/// playlist unstepped, so the music ended with its take and never came
/// back between rounds).
#[test]
fn the_lobby_keeps_the_shell_music_going_for_twelve_minutes() {
    let port = free_port();
    let mut host = app();
    host.host_from_shell(4, port, 0b11, true).expect("hosting");
    host.enter_lobby();
    let mut front = FrontShell::new(&host.assets_dir);
    front.set_music_takes(vec![
        super::super::front::test_take(95),
        super::super::front::test_take(140),
    ]);
    host.front = Some(front);
    let dt = 0.5;
    let (mut silent, mut longest, mut starts, mut was) = (0.0f32, 0.0f32, 0, None);
    for _ in 0..(12.0 * 60.0 / dt) as usize {
        host.redraw_lobby(dt).expect("lobby frame");
        assert!(matches!(host.screen, Screen::Lobby));
        let now = host.front.as_ref().expect("front").music_playing();
        if now.is_some() && was.is_none() {
            starts += 1;
        }
        if now.is_some() {
            silent = 0.0;
        } else {
            silent += dt;
            longest = longest.max(silent);
        }
        was = now;
    }
    assert!(starts >= 4, "{starts} takes in twelve minutes");
    assert!(
        longest <= ui::shell_feel::MUSIC_GAP + dt,
        "{longest} s without music"
    );
}

/// A guest who joins once a round has ended, and one who joins again then,
/// is ready at once: the host's ready check does not wait for them.
#[test]
fn a_guest_who_joins_at_the_results_does_not_hold_the_lobby() {
    let port = free_port();
    let mut host = app();
    host.host_from_shell(4, port, 0, true).expect("hosting");
    host.enter_lobby();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    for round in 1..=2 {
        {
            let n = host.netplay.as_mut().unwrap();
            let setup = n.host_setup("bf2", &host.session, &host.profile);
            n.host_start(&setup).expect("a round");
            assert_eq!(n.peer.round_id(), round);
            n.link.host(net::HostCommand::StartRound);
            n.round_decided();
            n.lobby.ready.insert(0);
        }
        // The round's end goes out with its next tick.
        for _ in 0..250 {
            host.net_idle();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        let mut guest = app();
        let mut args = guest.lan_args(false);
        args.addr = Some(addr.to_string());
        let n = NetplaySession::join(args, guest.lan_profile(), addr).expect("joining");
        guest.netplay = Some(n);
        guest.enter_lobby();
        // The guest is in before the host's first look at the ready check.
        let start = Instant::now();
        while host.netplay.as_ref().unwrap().peer.guests().is_empty() {
            assert!(start.elapsed().as_secs_f32() < 5.0, "never joined");
            guest.redraw_lobby(1.0 / 60.0).expect("lobby frame");
            host.net_idle();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        let id = guest.netplay.as_ref().unwrap().peer.round_id();
        assert_eq!(id, 0, "joined after the round");
        run(&mut host, &mut guest, |h, _| {
            h.netplay.as_ref().unwrap().lobby.phase == LobbyPhase::Choosing
        });
        guest.netplay.take().unwrap().shutdown();
        let start = Instant::now();
        while !host.netplay.as_ref().unwrap().peer.guests().is_empty() {
            assert!(start.elapsed().as_secs_f32() < 5.0, "never left");
            host.net_idle();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    host.netplay.take().unwrap().shutdown();
}
