use super::*;

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn host_on_free_port() -> NetplaySession {
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .and_then(|s| s.local_addr())
        .map(|a| a.port())
        .unwrap();
    let args = LanArgs::parse(&["--port".to_owned(), port.to_string()], true).unwrap();
    let mut profile = PlayerProfile::decode_or_default(&[]);
    profile.name = "Host".into();
    NetplaySession::host(args, profile, 4, true).unwrap()
}

/// Issue #194: the host's first player's Cheats page picks a target; a further player of the
/// host's machine gets their own slot's cheats, with no target row, and a toggle there acts
/// on their own row list.
#[test]
fn lan_a_further_players_cheats_page_is_their_own_slot() {
    let mut n = host_on_free_port();
    let mut walk = WalkSim::new(42, glam::Vec3::ZERO, None);
    walk.adopt_local(2);
    let first = n.cheat_entries(&walk, walk.local_slot_of(0));
    assert_eq!(first[0].0, "lan_target");
    assert_eq!(n.cheat_rows[0], CheatRow::Target);
    let further = n.cheat_entries(&walk, 2);
    let all = core::sim::Cheats::default().entries().len();
    assert_eq!(further.len(), all, "every cheat, for their own slot");
    assert!(further
        .iter()
        .all(|e| e.0 != "lan_target" && e.0 != "lan_awards"));
    assert!(n.cheat_rows.iter().all(|r| matches!(r, CheatRow::Cheat(_))));
}

/// Issue #194 B20 review: a further player's Game Menu rows in a LAN round write their own
/// seat's profile, never the first player's; their Respawn is left to their own view.
#[test]
fn lan_a_further_players_game_menu_rows_are_their_own() {
    use ui::menu::MenuAction;
    let mut n = host_on_free_port();
    let mut walk = WalkSim::new(42, glam::Vec3::ZERO, None);
    walk.adopt_local(2);
    let mut host = game::profile::Profile::default();
    host.settings.pad_look_sensitivity = 1.0;
    host.settings.career_awards = true;
    let mut seat_profiles: [Option<game::profile::Profile>; 4] = Default::default();
    seat_profiles[1] = Some(host.clone());
    let seats = game::local_seats::Seats::<gilrs::GamepadId>::new(2, true);
    let (mut paused, mut menu) = (true, game::pause::PauseMenu::default());
    let mut session = ui::shell::SessionOptions::default();
    let mut act = |n: &mut NetplaySession,
                   host: &mut game::profile::Profile,
                   seat_profiles: &mut [Option<game::profile::Profile>; 4],
                   a: MenuAction,
                   opener: usize| {
        n.opener_pause_action(
            &walk,
            a,
            opener,
            &mut paused,
            &mut menu,
            host,
            seat_profiles,
            Some(&seats),
            &mut session,
        )
    };
    assert!(act(
        &mut n,
        &mut host,
        &mut seat_profiles,
        MenuAction::SetPadLookSensitivity(1.7),
        1
    ));
    assert!(act(
        &mut n,
        &mut host,
        &mut seat_profiles,
        MenuAction::SetCareerAwards(false),
        1
    ));
    assert!(act(
        &mut n,
        &mut host,
        &mut seat_profiles,
        MenuAction::SetAssist(0.25),
        1
    ));
    let p2 = seat_profiles[1].as_ref().unwrap();
    assert_eq!(
        p2.settings.pad_look_sensitivity,
        game::profile::clamp_pad_look(1.7)
    );
    assert!(!p2.settings.career_awards);
    assert_eq!(
        p2.settings.assist_intensity,
        game::profile::clamp_assist_intensity(0.25)
    );
    assert_eq!(
        host.settings.pad_look_sensitivity, 1.0,
        "P1's own is untouched"
    );
    assert!(host.settings.career_awards);
    // P1's own row is still P1's.
    assert!(act(
        &mut n,
        &mut host,
        &mut seat_profiles,
        MenuAction::SetPadLookSensitivity(1.3),
        0
    ));
    assert_eq!(
        host.settings.pad_look_sensitivity,
        game::profile::clamp_pad_look(1.3)
    );
    // A further player's Respawn goes to their own view, not the session's.
    assert!(!act(
        &mut n,
        &mut host,
        &mut seat_profiles,
        MenuAction::Respawn,
        1
    ));
    // The next round seats the further player on their profile as it is now.
    n.locals.push(LanLocal {
        seat: 1,
        name: "Han".into(),
        profile: PlayerProfile {
            name: "Han".into(),
            ..PlayerProfile::default()
        },
        slot: Some(2),
    });
    n.refresh_local_profiles(&seat_profiles);
    assert_eq!(n.locals[0].profile.name, "Han");
    assert!(!n.locals[0].profile.award_bonuses);
}

/// Second review of issue #168: a round the host abandons (its game
/// parted twice) takes everyone from the battle to the lobby's results,
/// as a decided round does: the host's ready check runs, the guest is
/// ready by itself, and the playlist's end brings everyone back to the
/// setup screen. Nobody is left frozen in the battle.
#[test]
fn lan_an_abandoned_round_takes_everyone_to_the_results() {
    use super::super::lobby::tests::{lobby_pair, run};
    let (mut host, mut guest) = lobby_pair();
    // Both in a battle when the host gives the round up.
    host.screen = Screen::Battle;
    guest.screen = Screen::Battle;
    {
        let n = host.netplay.as_mut().unwrap();
        n.peer.abandon_round(&mut n.link, "parted twice".into());
    }
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < 5.0
        && !(matches!(host.screen, Screen::Lobby) && matches!(guest.screen, Screen::Lobby))
    {
        for a in [&mut *host, &mut *guest] {
            if matches!(a.screen, Screen::Battle) {
                a.net_idle();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    assert!(
        matches!(host.screen, Screen::Lobby),
        "the host stayed in the battle"
    );
    assert!(
        matches!(guest.screen, Screen::Lobby),
        "the guest stayed in the battle"
    );
    let h = host.netplay.as_mut().unwrap();
    assert!(matches!(h.lobby.phase, LobbyPhase::Results { .. }));
    assert!(h.lobby.ready.contains(&0), "the host left its results");
    for a in [&mut *host, &mut *guest] {
        let lines = a.netplay.as_mut().unwrap().lobby.lines();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("could not be kept in sync")),
            "{lines:?}"
        );
    }
    // The guest is ready at the results; the ready check completes.
    run(&mut host, &mut guest, |h, _| {
        h.netplay.as_ref().unwrap().lobby.phase == LobbyPhase::Choosing
    });
    for mut a in [host, guest] {
        if let Some(n) = a.netplay.take() {
            n.shutdown();
        }
    }
}

/// Only a joining load of the round already in play is a rejoin (its
/// torn-down copy is not recorded): not a first mid-round join, not a
/// new round.
#[test]
fn lan_a_rejoin_is_the_round_in_play_loaded_again() {
    let mut last = None;
    assert!(!note_load(&mut last, 3, true), "a mid-round join");
    assert!(note_load(&mut last, 3, true), "a desync rejoin");
    assert!(!note_load(&mut last, 4, false), "the next round");
    assert!(note_load(&mut last, 4, true));
    assert!(!note_load(&mut last, 5, true), "a new round joined late");
}

/// The launch flags: the host's map, port, players and cheat policy;
/// a guest's address; unknown and host-only flags refused for a guest.
#[test]
fn lan_args_parse_the_host_and_guest_flags() {
    let h = LanArgs::parse(
        &args(&[
            "--port",
            "40000",
            "--map",
            "bf1_tat2",
            "--players",
            "3",
            "--cheats",
            "ammo,stamina",
            "--name",
            "Ann",
        ]),
        true,
    )
    .unwrap();
    assert_eq!((h.port, h.map.as_str(), h.players), (40000, "bf1_tat2", 3));
    assert_eq!(
        h.cheats,
        1 << cheat_index("ammo").unwrap() | 1 << cheat_index("stamina").unwrap()
    );
    assert_eq!(h.name.as_deref(), Some("Ann"));
    assert_eq!(
        LanArgs::parse(&args(&["--cheats", "all"]), true)
            .unwrap()
            .cheats,
        ALL_CHEATS
    );
    let g = LanArgs::parse(&args(&["10.0.0.2:37450"]), false).unwrap();
    assert_eq!(g.addr.as_deref(), Some("10.0.0.2:37450"));
    assert!(LanArgs::parse(&args(&["10.0.0.2", "--map", "x"]), false).is_err());
    assert!(LanArgs::parse(&args(&[]), false).is_err());
    assert!(LanArgs::parse(&args(&["--cheats", "nope"]), true).is_err());
}
