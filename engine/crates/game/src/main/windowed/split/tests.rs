use super::*;

/// Issue #194 B20 review: a LAN round maps each walk local to its own seat in whatever
/// order the session adopted them, and a seat the session left out keeps its pad aside: it
/// never takes a waiting player's seat (the split's offer loop skips `left_out`).
#[test]
fn a_lan_round_seats_each_local_by_seat_and_sets_left_out_pads_aside() {
    let mut party = input::owners::PadOwners::<u8>::default();
    party.join_pad(10); // seat 0
    party.join_pad(11); // seat 1: refused by the host
    party.join_pad(12); // seat 2
    party.join_pad(13); // seat 3
                        // The walk adopted seat 3's slot before seat 2's.
    let lan = [0, 3, 2];
    let mut seats = game::local_seats::Seats::from_seats(&party, &lan);
    assert_eq!(
        (0..3).map(|k| seats.seat_number(k)).collect::<Vec<_>>(),
        lan
    );
    assert_eq!(
        (0..3).map(|k| seats.pad_of(k)).collect::<Vec<_>>(),
        [Some(10), Some(13), Some(12)],
        "each view keeps its own seat's pad"
    );
    let left_out = left_out_pads(&party, &lan);
    assert_eq!(left_out, vec![11]);
    // Seat 3's pad drops: the refused pad's press is not offered (the window skips it), and
    // the same pad coming back still finds its own seat.
    assert_eq!(seats.gone(13), Some(1));
    assert!(seats.is_waiting(1));
    assert!(left_out.contains(&11), "the offer loop skips this pad");
    assert_eq!(seats.offer_with(13, |_| true), Some(1));
    // The round's end hands the left-out seat back to the Players screen.
    let mut back = seats.party_owners();
    assert!(!back.is_seated(1));
    back.take_seat_from(&party, 1);
    assert_eq!(back.pad_of(1), Some(11));
    assert_eq!(back.pad_of(3), Some(13));
}
use core::sim::buttons;
use game::viewpoint::Viewpoint;

/// A hosted LAN session on a free port, for the window's LAN branches (`App.netplay`).
fn lan_host() -> super::super::lan::NetplaySession {
    let mut args = super::super::lan::LanArgs::parse(&[], true).expect("defaults parse");
    args.port = 0;
    let profile = game::netplay::PlayerProfile::from_profile(&game::profile::Profile::default());
    super::super::lan::NetplaySession::host(args, profile, 4, true).expect("hosting")
}

fn state(n: usize, keyboard: bool) -> SplitState {
    SplitState {
        seats: game::local_seats::Seats::new(n, keyboard),
        inputs: (0..n).map(|_| PlayerInput::new(Viewpoint::Third)).collect(),
        pads: Vec::new(),
        looks: Vec::new(),
        presence: game::local_seats::Presence::new(n),
        away: vec![None; n],
        score_holds: vec![Default::default(); n],
        stats: vec![None; n],
        menu_prev: vec![0; n],
        left_out: Vec::new(),
        lan: false,
        picks: Vec::new(),
    }
}

/// Each player's pad lands in its own slot, the first player's is the frame's own, and each
/// player's viewpoint is stamped on their pad alone.
#[test]
fn each_players_pad_goes_to_its_own_slot_with_its_own_viewpoint() {
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let mut s = state(2, false);
    s.inputs[1].viewpoint = Viewpoint::First;
    let fire = PadState {
        buttons: buttons::FIRE,
        ..Default::default()
    };
    let jump = PadState {
        buttons: buttons::JUMP,
        ..Default::default()
    };
    s.pads = vec![PadState::default(), jump];
    let pads = s.finish_pads(fire, &walk);
    assert_eq!(pads.len(), 2);
    assert!(pads[0].pressed(buttons::FIRE) && !pads[0].pressed(buttons::JUMP));
    assert!(pads[1].pressed(buttons::JUMP) && !pads[1].pressed(buttons::FIRE));
    assert!(
        pads[1].pressed(buttons::FIRST_PERSON),
        "player 1 is in first person"
    );
    assert!(!pads[0].pressed(buttons::FIRST_PERSON), "player 0 is not");
}

/// Seat profiles for tests: `names[i]` on seat `i` (seat 0 is the host's, never read).
fn seat_profiles(names: [Option<&str>; 4]) -> [Option<game::profile::Profile>; 4] {
    names.map(|n| {
        n.map(|n| {
            let mut p = game::profile::Profile::default();
            p.name = n.to_owned();
            p
        })
    })
}

/// Issue #194: a returning pad that could be either of two waiting players (identical
/// models) is seated nowhere until its holder picks: the A that opened the question does not
/// answer it, a fresh d-pad press moves the pick, a fresh A takes that seat and nobody else's.
#[test]
fn a_pad_pick_takes_only_the_seat_its_holder_picks() {
    let mut seats = game::local_seats::Seats::<u8>::new(2, false);
    seats.offer(1);
    seats.offer(2);
    seats.gone(1);
    seats.gone(2);
    let Some(game::local_seats::Offered::Choose(c)) = seats.offer_alike(1, |_| true, |_| true)
    else {
        panic!("two identical pads wait: ask");
    };
    let mut pick = PadPick::new(c, PICK_TAKE);
    assert!(pick.open());
    assert_eq!(
        pick.step(&mut seats, 1, PICK_TAKE),
        None,
        "the opening A still held"
    );
    assert_eq!(pick.step(&mut seats, 1, 0), None);
    assert_eq!(pick.step(&mut seats, 1, PICK_RIGHT), None);
    assert_eq!(pick.choice.seat(), Some(1));
    assert_eq!(
        pick.step(&mut seats, 1, PICK_RIGHT),
        None,
        "held, not pressed again"
    );
    assert_eq!(pick.choice.seat(), Some(1));
    assert!(seats.is_waiting(0) && seats.is_waiting(1));
    assert_eq!(pick.step(&mut seats, 1, PICK_TAKE), Some(1));
    assert_eq!((seats.player_of(1), seats.is_waiting(0)), (Some(1), true));
}

/// Finding pick-ignores-second-identical-pad-silently: three players' identical pads drop;
/// the first comes back and its question opens. The second comes back while it is open and
/// joins it: its own d-pad moves the shared pick and its own A takes the seat shown, for
/// itself, never for the first pad. The first pad then answers what is left, and the last
/// pad back goes to the last seat by itself. A pad of another model opens its own question.
#[test]
fn a_second_identical_pad_answers_the_open_pick_too() {
    let mut seats = game::local_seats::Seats::<u8>::new(4, false);
    for pad in [1, 2, 3, 9] {
        seats.offer(pad);
    }
    for pad in [1, 2, 3] {
        seats.gone(pad);
    }
    let alike = |id: u8| id != 9;
    let Some(game::local_seats::Offered::Choose(c)) = seats.offer_alike(1, |_| true, alike) else {
        panic!("three identical pads wait: ask");
    };
    assert_eq!(c.seats, [0, 1, 2]);
    let mut pick = PadPick::new(c, PICK_TAKE);
    // The second identical pad (new id 4) presses while the question is open: it joins.
    let Some(game::local_seats::Offered::Choose(c2)) = seats.offer_alike(4, |_| true, alike) else {
        panic!("still ambiguous");
    };
    assert!(pick.join(&c2, PICK_TAKE));
    assert!(pick.has(4) && pick.has(1));
    assert_eq!(pick.pads(), [1, 4]);
    // Its held A does not count; its fresh d-pad press moves the pick, its A takes it.
    assert_eq!(pick.step(&mut seats, 4, PICK_TAKE), None);
    assert_eq!(pick.step(&mut seats, 4, 0), None);
    assert_eq!(pick.step(&mut seats, 4, PICK_RIGHT), None);
    assert_eq!(pick.choice.seat(), Some(1));
    assert_eq!(pick.step(&mut seats, 4, PICK_TAKE), Some(1));
    assert_eq!(
        seats.player_of(4),
        Some(1),
        "the pad that pressed is seated"
    );
    assert_eq!(seats.player_of(1), None, "the opener is not");
    assert!(!pick.has(4), "a seated pad answers no more");
    assert!(pick.open(), "two seats still wait and pad 1 is left");
    // The opener answers what is left.
    assert_eq!(pick.step(&mut seats, 1, 0), None);
    assert_eq!(pick.choice.seats, [0, 2]);
    assert_eq!(pick.choice.seat(), Some(0));
    assert_eq!(pick.step(&mut seats, 1, PICK_TAKE), Some(0));
    assert_eq!(seats.player_of(1), Some(0));
    assert!(!pick.open());
    // The last pad back has one seat left: it takes it by itself.
    assert_eq!(
        seats.offer_alike(5, |_| false, alike),
        Some(game::local_seats::Offered::Seat(2))
    );
    // A pad of another model's question shares no waiting player: it is not joined.
    let other = game::local_seats::SeatChoice {
        pad: 7u8,
        seats: vec![3],
        at: 0,
    };
    let mut open = PadPick::new(
        game::local_seats::SeatChoice {
            pad: 1u8,
            seats: vec![0, 1],
            at: 0,
        },
        0,
    );
    assert!(!open.join(&other, 0));
    assert!(!open.has(7));
    // A pad that went: the next one answers, and the lines name its model.
    assert!(open.join(
        &game::local_seats::SeatChoice {
            pad: 6,
            seats: vec![0, 1],
            at: 0,
        },
        0
    ));
    assert!(open.retain(|id| id != 1));
    assert_eq!(open.choice.pad, 6);
    assert!(!open.retain(|_| false));
}

/// Finding split-controls-editor-and-pick-line-host-icons: P2's Controls editor and the
/// lost-controller pick line in P2's cell name buttons by P2's own icon choice, not the
/// host's; P1's follow the host's.
#[test]
fn the_editor_and_the_pick_line_use_the_players_own_icons() {
    use game::input_icons::{Device, IconChoice};
    use ui::input_icons::IconSet;
    let mut host = game::profile::Profile::default();
    host.settings.input_icons = IconChoice::Auto;
    let mut profiles = seat_profiles([None, Some("Leia"), None, None]);
    let leia = &mut profiles[1].as_mut().unwrap().settings.input_icons;
    *leia = IconChoice::Ds4;
    assert_ne!(*leia, IconChoice::Auto, "the test needs a forced choice");
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_pad(10);
    o.join_pad(20);
    let seats = game::local_seats::Seats::from_owners(o, 2);
    let xbox = |_: usize| Some(input::PadFamily::XboxOne);
    let fallback = Device::Pad(input::PadFamily::XboxOne);
    let p2 = seat_icon_set(&host, &profiles, &seats, 1, xbox, fallback);
    let want = game::input_icons::set_for(IconChoice::Ds4, Device::Pad(input::PadFamily::XboxOne));
    assert_eq!(p2, Some(want), "P2's editor: P2's own choice");
    assert_eq!(
        seat_icon_set(&host, &profiles, &seats, 0, xbox, fallback),
        Some(IconSet::XboxOne),
        "P1's editor: the host's Auto on P1's Xbox pad"
    );
    assert_eq!(
        seat_icon_set(&host, &profiles, &seats, 3, xbox, fallback),
        None,
        "nobody on seat 4"
    );
    // Both pads drop; the pick line in each waiting cell follows that player's choice.
    let mut seats = seats;
    seats.gone(10);
    seats.gone(20);
    let pick = PadPick::new(
        game::local_seats::SeatChoice {
            pad: 10u8,
            seats: vec![0, 1],
            at: 1,
        },
        0,
    );
    let line = |i: usize, name: &str| {
        pick_line_for(
            &pick,
            &seats,
            &host,
            &profiles,
            Some(input::PadFamily::XboxOne),
            fallback,
            i,
            name,
        )
    };
    assert_eq!(
        line(1, "Leia"),
        Some(game::split_ui::pick_line(want, true, "Leia"))
    );
    assert_eq!(
        line(0, "Han"),
        Some(game::split_ui::pick_line(IconSet::XboxOne, false, "Han"))
    );
    assert_ne!(
        line(1, "Leia"),
        Some(game::split_ui::pick_line(IconSet::XboxOne, true, "Leia")),
        "P2's line names PlayStation buttons, not the host's Xbox ones"
    );
    assert_eq!(line(2, "Cy"), None, "not a waiting player of the pick");
}

#[test]
fn the_notice_names_the_player() {
    let none = seat_profiles([None; 4]);
    assert_eq!(seat_name(1, "Ann", &none), "Player 2", "no seat profile");
    assert_eq!(seat_name(0, "Ann", &none), "Ann");
    assert_eq!(seat_name(0, "  ", &none), "Player 1");
    let han = seat_profiles([None, Some("Han"), Some("  "), None]);
    assert_eq!(seat_name(1, "Ann", &han), "Han", "P2 by their own profile");
    assert_eq!(seat_name(2, "Ann", &han), "Player 3", "a refused name");
    let n = lost_notice("Han".into());
    assert_eq!(
        [n.notice.as_str(), n.name.as_str(), n.action.as_str()],
        [
            "Controller disconnected",
            "Han",
            "Reconnect and press any button"
        ]
    );
}

/// P1 pad, P2 keyboard, P3 pad, P4 pad; the keyboard leaves, so the battle plays seats P1,
/// P3 and P4 as local slots 0, 1 and 2. Each is named by their own seat's profile, and a
/// seat without one by the number it had on the Players screen.
#[test]
fn a_battle_of_seats_one_three_four_names_each_by_their_seat() {
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_pad(1);
    o.join_keyboard();
    o.join_pad(3);
    o.join_pad(4);
    o.leave(1);
    let seats = game::local_seats::Seats::from_owners(o, 3);
    let profiles = seat_profiles([None, None, Some("Leia"), None]);
    let names = battle_names(&seats, &[0, 1, 2], "Ann", &profiles);
    assert_eq!(
        names,
        vec![
            (0, "Ann".to_string()),
            (1, "Leia".to_string()),
            (2, "Player 4".to_string())
        ]
    );
    // P1 left instead: the first local slot is P2 and does not take P1's profile name.
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_keyboard();
    o.join_pad(2);
    o.join_pad(3);
    o.leave(0);
    let seats = game::local_seats::Seats::from_owners(o, 2);
    let none = seat_profiles([None; 4]);
    assert_eq!(
        battle_names(&seats, &[0, 1], "Ann", &none),
        vec![(0, "Player 2".to_string()), (1, "Player 3".to_string())]
    );
    // Even with a profile on seat P2: local player 0 plays on the host's profile, so it is
    // not named by P2's.
    let p2 = seat_profiles([None, Some("Han"), Some("Leia"), None]);
    assert_eq!(
        battle_names(&seats, &[0, 1], "Ann", &p2),
        vec![(0, "Player 2".to_string()), (1, "Leia".to_string())]
    );
    // The developer flag's seats are numbered by slot.
    let seats = game::local_seats::Seats::<u8>::new(2, true);
    assert_eq!(
        battle_names(&seats, &[0, 1], "Ann", &none),
        vec![(0, "Ann".to_string()), (1, "Player 2".to_string())]
    );
}

/// Issue #194 B4, in the game's per-tick order: the hook notes P1's medals first, then P2's
/// feed scores P2's points (War Hero), then the second pass (`note_split_medals`) runs.
/// P1's view gets "Han earned ..." on that tick, so the next frame's rebuilt seen maps
/// (`TickState::new`) taking in the new counts loses nothing; and nothing repeats after.
#[test]
fn a_later_players_medal_reaches_the_first_view_on_the_same_tick() {
    use game::event_feed::{EventFeed, Texts};
    let mut w = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    let opening = [0; 9];
    let p2 = w.add_local_player(1, Some(1)).expect("slot 1 is free");
    w.sim.install_medal_career(w.player, opening);
    w.sim.install_slot_medal_career(1, p2, opening);
    let mut names = game::player_names::PlayerNames::default();
    names.set([(0, "Luke"), (1, "Han")]);
    let new_feed = || {
        let mut f = EventFeed::new(Texts::builtin(), ["all", "imp"], &[]);
        f.set_player_names(names.iter());
        f
    };
    let mut feed = new_feed();
    let mut feeds = vec![new_feed()];
    let mut seen0 = EventFeed::medals_seen(&w, opening);
    let mut views = vec![seen0.clone()];
    // The tick: the hook's note for P1, then P2 scores, then the second pass.
    feed.note_medals(&w.sim, w.player, w.local_slot, &mut seen0);
    w.sim.score_medal_points(w.local_unit(1), 36);
    note_split_medals(&w, &mut feed, &mut seen0, &mut feeds, &mut views);
    let said =
        |f: &mut EventFeed| -> Vec<String> { f.take().into_iter().map(|m| m.text).collect() };
    let p1 = said(&mut feed);
    assert!(
        p1.iter().any(|t| t.starts_with("Han earned ")),
        "P1 sees P2's medal on the tick it was earned: {p1:?}"
    );
    let p2_lines = said(&mut feeds[0]);
    assert!(
        !p2_lines.is_empty() && p2_lines.iter().all(|t| !t.contains("earned")),
        "P2 sees their own medal line: {p2_lines:?}"
    );
    // Next frame: the maps are rebuilt from the counts now; a further pass says nothing.
    let mut seen0 = EventFeed::medals_seen(&w, opening);
    let mut views = vec![seen0.clone()];
    note_split_medals(&w, &mut feed, &mut seen0, &mut feeds, &mut views);
    assert!(
        feed.take().is_empty() && feeds[0].take().is_empty(),
        "once only"
    );
}

/// Issue #194 B4: the names are keyed by each local player's sim slot
/// (`WalkSim::local_slot_of`), never by the local index: a battle whose second local player
/// sits on slot 3 names slot 3.
#[test]
fn battle_names_key_each_player_by_their_slot() {
    let seats = game::local_seats::Seats::<u8>::new(2, true);
    let profiles = seat_profiles([None, Some("Han"), None, None]);
    assert_eq!(
        battle_names(&seats, &[2, 3], "Ann", &profiles),
        vec![(2, "Ann".to_string()), (3, "Han".to_string())]
    );
    // From a real walk: the slots come from `local_slot_of`.
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(2, Some(1)).expect("slot 2 is free");
    let slots: Vec<u8> = (0..walk.local_count())
        .map(|k| walk.local_slot_of(k))
        .collect();
    assert_eq!(slots, [0, 2]);
    assert_eq!(
        battle_names(&seats, &slots, "Ann", &profiles),
        vec![(0, "Ann".to_string()), (2, "Han".to_string())]
    );
}

/// The keyboard on the second seat: its mouse look goes back to the keyboard, not the
/// first player's look-less gamepad pad, so one push of the mouse turns once.
#[test]
fn the_keyboard_on_a_later_seat_gives_back_its_own_mouse_look() {
    let mut kbm = game::kbm::Kbm::default();
    kbm.click_in();
    kbm.sync_grab_with(true, |_| Ok::<_, ()>(())).unwrap();
    kbm.motion(40.0, 0.0);
    let gamepad = PadState::default();
    let keys = kbm.pad(PadState::default());
    assert_ne!(keys.mx, 0, "the mouse turns the keyboard player");
    let pads = [gamepad, keys];
    kbm.consumed(&keyboard_pad(Some(1), &pads, gamepad), 1);
    assert_eq!(kbm.pad(PadState::default()).mx, 0, "the turn is spent");
    assert_eq!(keyboard_pad(Some(0), &pads, keys), keys);
    assert_eq!(keyboard_pad(None, &pads, keys), PadState::default());
}

/// A player whose pad has not been sampled yet drives nothing.
#[test]
fn start_on_any_seated_pad_opens_the_menu_as_that_player() {
    let mut prev = Vec::new();
    // Both pads busy (sticks moving: either may be the active pad); P2 presses Start.
    assert_eq!(seat_start_edge(&mut prev, &[false, false]), None);
    assert_eq!(seat_start_edge(&mut prev, &[false, true]), Some(1));
    // Held: once only.
    assert_eq!(seat_start_edge(&mut prev, &[false, true]), None);
    // P1 next, while P2 still holds.
    assert_eq!(seat_start_edge(&mut prev, &[true, true]), Some(0));
    // A seat joining mid-battle starts released.
    assert_eq!(seat_start_edge(&mut prev, &[true, true, true]), Some(2));
}

#[test]
fn a_menu_whose_owner_lost_their_pad_passes_to_someone_who_can_drive_it() {
    // P2 (pad) opened it and keeps it while their pad is there.
    assert_eq!(menu_driver(1, 3, None, |_| true), 1);
    // P2's pad is gone: the lowest seat with a pad.
    assert_eq!(menu_driver(1, 3, None, |i| i != 1), 0);
    assert_eq!(menu_driver(1, 3, None, |i| i == 2), 2);
    // Nobody's pad: the keyboard's seat (P1 with nobody on it), which Esc drives.
    assert_eq!(menu_driver(1, 3, None, |_| false), 0);
    assert_eq!(menu_driver(1, 3, Some(2), |_| false), 2);
    // A keyboard owner never loses it.
    assert_eq!(menu_driver(2, 3, Some(2), |_| false), 2);
}

#[test]
fn a_player_with_no_pad_yet_gets_a_neutral_pad() {
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let s = state(2, false);
    let pads = s.finish_pads(PadState::default(), &walk);
    assert_eq!(pads[1], PadState::default());
}

/// Issue #194 B3: a freshly seated split battle gives P2 their own seat profile (career,
/// assist, viewpoint) and nothing of it to P1; the round lands in P2's seat profile, never
/// in the host's `App.profile`.
#[test]
fn a_seat_profile_reaches_its_player_and_takes_its_round() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let mut han = game::profile::Profile::default().into_seat();
    han.name = "Han".into();
    han.career.medals = [2; 9];
    han.settings.viewpoint = Viewpoint::First;
    app.split_profiles[1] = Some(han);
    app.split = Some(state(2, false));
    app.install_seat_profiles(&mut walk);
    assert_eq!(walk.sim.slot_medal_counts(1), Some([2; 9]));
    assert!(walk.netplay.profiles.contains_key(&1));
    assert!(
        !walk.netplay.profiles.contains_key(&0),
        "P1 keeps the host path"
    );
    assert!(walk.sim.slot_assist.get(1).copied().flatten().is_some());
    let split = app.split.as_ref().unwrap();
    assert_eq!(split.inputs[1].viewpoint, Viewpoint::First);
    assert_eq!(split.inputs[0].viewpoint, Viewpoint::Third);
    let seats = seat_numbers(app.split.as_ref(), walk.local_count());
    let i = walk.local_unit(1).index as usize;
    walk.sim.units[i].kills = 4;
    super::super::career::record_split_rounds(&mut app.split_profiles, &mut walk, &[], &seats);
    let han = app.split_profiles[1].as_ref().unwrap();
    assert_eq!((han.career.rounds, han.career.kills), (1, 4));
    assert_eq!(app.profile.career.rounds, 0);
}

/// Issue #194 B22: while the first player is away the stand-in bot fires from their unit
/// index; the feed still scores the round but the bot's shots and hits never reach P1's
/// profile: P1 keeps the 3 shots they fired. P1's slot has no medal career while away (the
/// bot's soldier has no player slot), so no class kill or medal of the bot's is credited.
#[test]
fn an_away_first_player_keeps_none_of_the_bots_shots() {
    use core::sim::Event;
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    walk.sim.install_medal_career(walk.player, [0; 9]);
    let mut feed = game::event_feed::EventFeed::default();
    let shoot = |walk: &mut game::walk::WalkSim, n: usize| {
        walk.sim.tick += 1;
        walk.sim.events.clear();
        for _ in 0..n {
            walk.sim.events.push(Event::Shot {
                unit: walk.player,
                weapon_class: 0,
                origin: glam::Vec3::ZERO,
                dir: glam::Vec3::Z,
            });
        }
    };
    shoot(&mut walk, 3);
    feed.tick(&walk.sim, walk.player);
    assert_eq!(feed.battle_stats().shots, 3);
    walk.suspend_local_player(0).expect("P1 drops");
    assert_eq!(walk.sim.slot_medal_counts(0), None, "no career to credit");
    for _ in 0..2 {
        shoot(&mut walk, 5);
        feed.tick_away(&walk.sim, walk.player);
    }
    let stats = feed.battle_stats();
    assert_eq!((stats.shots, stats.hits, stats.captures), (3, 0, 0));
    let mut p1 = game::profile::Profile::default();
    walk.record_battle(&mut p1, stats);
    assert_eq!(p1.career.shots, 3);
    // The same frames ticked normally would have counted the bot's.
    let mut plain = game::event_feed::EventFeed::default();
    shoot(&mut walk, 5);
    plain.tick(&walk.sim, walk.player);
    assert_eq!(plain.battle_stats().shots, 5);
}

/// Issue #194 B22: P2 in a starfighter flies with their own seat profile's flyer layout (two
/// buttons swapped), not P1's; P1's own table (the host profile's) is untouched. A layout
/// edit in battle rebuilds it.
#[test]
fn split_seat_vehicle_layout() {
    use ui::menu::ControlContext::Starfighter;
    let host = game::profile::Profile::default();
    let defaults: Vec<gilrs::Button> =
        game::control_layout::gamepad_defaults(Starfighter, &host.settings.controller_bindings)
            .into_iter()
            .map(|b| b.expect("a default for every flyer action"))
            .collect();
    let mut swapped = defaults.clone();
    swapped.swap(0, 1);
    let mut leia = game::profile::Profile::default();
    leia.name = "Leia".into();
    leia.settings.gamepad_layouts.starfighter = swapped.clone();
    let mut profiles: [Option<game::profile::Profile>; 4] = Default::default();
    profiles[1] = Some(leia);
    let s = state(2, false);
    let mut input = PlayerInput::new(Viewpoint::Third);
    let leia_settings = seat_settings(&host, &profiles, &s.seats, 1);
    input.follow_context(Some(Starfighter), leia_settings);
    let own =
        game::control_layout::context_gamepad(Starfighter, leia_settings).expect("a valid layout");
    assert_eq!(input.pad_map.as_ref(), Some(&own), "P2's own flyer layout");
    assert!(
        own.table
            .iter()
            .any(|&(b, bits)| b == gilrs::Button::DPadLeft
                && bits & core::sim::buttons::HERO_ACCEPT != 0),
        "P2's saved flyer layout still answers hero offers"
    );
    // P1 plays on the host's table, which knows nothing of P2's.
    let p1 = seat_settings(&host, &profiles, &s.seats, 0);
    assert!(p1.gamepad_layouts.starfighter.is_empty());
    assert_ne!(
        game::control_layout::gamepad(Starfighter, &defaults).as_ref(),
        Some(&own)
    );
    // An edit to P2's layout in battle (the Controls editor) is picked up on the next sample.
    profiles[1]
        .as_mut()
        .unwrap()
        .settings
        .gamepad_layouts
        .starfighter = defaults.clone();
    input.relayout();
    let leia_settings = seat_settings(&host, &profiles, &s.seats, 1);
    input.follow_context(Some(Starfighter), leia_settings);
    assert_eq!(
        input.pad_map,
        game::control_layout::context_gamepad(Starfighter, leia_settings)
    );
}

/// Issue #194 B22: P1 on team 0 and P2 on team 1, team 0 wins: P1's cell shows VICTORY and
/// P2's DEFEAT (the walk's shared round end carries P1's result).
#[test]
fn split_banner_per_team() {
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let p1 = walk.player.index as usize;
    walk.sim.units[p1].team = 0;
    assert_eq!(walk.with_local(1, |w| w.viewer_team()), 1);
    walk.sim.outcome = Some(0);
    walk.follow_round_end(0.0, Default::default(), None, false);
    let mut feed = game::event_feed::EventFeed::default();
    let m0 = super::super::hud_model(&walk, &mut feed, 16.0 / 9.0);
    assert_eq!(m0.round_end.as_ref().map(|r| r.result), Some(0));
    let m1 = walk.with_local(1, |w| {
        let mut m = super::super::hud_model(w, &mut feed, 16.0 / 9.0);
        own_banner(w, m.round_end.as_mut().expect("the round ended"));
        m
    });
    assert_eq!(m1.round_end.as_ref().map(|r| r.result), Some(1));
    // An away first player's side is the one they left on, whoever holds the unit now.
    walk.suspend_local_player(0).expect("P1 drops");
    walk.sim.units[p1].team = 1;
    assert_eq!(walk.viewer_team(), 0);
}

/// Issue #194 B22: the Game Menu says who paused by name ("Paused by Leia"), the name the
/// feed and the lost notice give; the keyboard with nobody on it says so. Local player 0 on a
/// seat other than P1 plays on the host's profile and is "Player N" there (`local_name`).
#[test]
fn paused_by_names_the_opener() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Han".into();
    app.split_profiles = seat_profiles([None, Some("Leia"), None, None]);
    assert_eq!(
        app.paused_by_line(Some(1), Some(1)),
        None,
        "not a split battle"
    );
    app.split = Some(state(2, false));
    assert_eq!(
        app.paused_by_line(Some(1), Some(1)).as_deref(),
        Some("Paused by Leia")
    );
    assert_eq!(
        app.paused_by_line(Some(0), Some(0)).as_deref(),
        Some("Paused by Han")
    );
    assert_eq!(app.paused_by_line(None, None), None, "no menu");
    // Leia opened it and her pad dropped: the menu passed to P1, and the line names Han.
    assert_eq!(
        app.paused_by_line(Some(1), Some(0)).as_deref(),
        Some("Paused by Han")
    );
    // The Splitscreen page's rows name each player as the pause line does.
    let rows = |app: &App| app.split_seat_names(&app.split.as_ref().expect("split").seats);
    assert_eq!(
        rows(&app)[..2],
        [Some("Han".to_string()), Some("Leia".to_string())]
    );
    // A session name (the feed's) wins on both.
    app.names.set([(1, "Chewie")]);
    assert_eq!(
        app.paused_by_line(Some(1), Some(1)).as_deref(),
        Some("Paused by Chewie")
    );
    assert_eq!(rows(&app)[1].as_deref(), Some("Chewie"));
    app.names.clear();
    app.pause_opened_by = Some((0, true));
    assert_eq!(
        app.paused_by_line(Some(0), Some(0)).as_deref(),
        Some("Paused (keyboard)")
    );
    // A LAN round never pauses: the line names whose menu it is and that the battle runs on.
    app.netplay = Some(lan_host());
    app.pause_opened_by = Some((1, false));
    let lan = app.paused_by_line(Some(1), Some(1));
    assert_eq!(lan.as_deref(), Some("Leia's menu (battle runs on)"));
    assert!(!lan.unwrap().contains("Paused"));
    assert_eq!(
        app.paused_by_line(Some(1), Some(0)).as_deref(),
        Some("Leia's menu (battle runs on)"),
        "never passed on in a LAN round"
    );
    app.pause_opened_by = Some((0, true));
    assert_eq!(
        app.paused_by_line(Some(0), Some(0)).as_deref(),
        Some("Keyboard menu (battle runs on)")
    );
    app.netplay = None;
    app.pause_opened_by = None;
    // Local player 0 on seat P2 (P1 left the Players screen): "Player 2", not P2's profile.
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_keyboard();
    o.join_pad(2);
    o.join_pad(3);
    o.leave(0);
    let seats = game::local_seats::Seats::from_owners(o, 2);
    assert_eq!(
        local_name(&seats, 0, "Han", &app.split_profiles),
        "Player 2"
    );
}

/// Issue #194 B4: each view's scoreboard names the other local player by their profile,
/// never "Player N": view 0 lists P2 as "Han", view 1 (P2's own feed, under
/// `with_local(1)`) lists P1 as "Luke", and each view marks its own row.
#[test]
fn each_views_scoreboard_names_the_other_player_by_profile() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Luke".into();
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let mut han = game::profile::Profile::default().into_seat();
    han.name = "Han".into();
    app.split_profiles[1] = Some(han);
    app.split = Some(state(2, false));
    app.split_feeds = vec![game::event_feed::EventFeed::default()];
    app.name_split_players(&walk);
    assert_eq!(app.names.get(0), Some("Luke"));
    assert_eq!(app.names.get(1), Some("Han"));
    let titles = || [String::from("A"), String::from("B")];
    let rows = |b: &ui::scoreboard::Scoreboard| -> Vec<(String, bool)> {
        b.teams
            .iter()
            .flat_map(|t| t.rows.iter())
            .filter(|r| r.human)
            .map(|r| (r.name.clone(), r.me))
            .collect()
    };
    let view0 = super::super::events::scoreboard_of(&walk, &app.feed, titles(), None);
    let mut view0 = rows(&view0);
    view0.sort();
    assert_eq!(
        view0,
        [("Han".to_string(), false), ("Luke".to_string(), true)]
    );
    let feed1 = &app.split_feeds[0];
    let view1 = walk.with_local(1, |w| {
        super::super::events::scoreboard_of(w, feed1, titles(), None)
    });
    let mut view1 = rows(&view1);
    view1.sort();
    assert_eq!(
        view1,
        [("Han".to_string(), true), ("Luke".to_string(), false)]
    );
    // A rename reaches every feed once its generation moves; nothing is copied otherwise.
    let fed = app.names_fed;
    app.feed_names();
    assert_eq!(app.names_fed, fed);
    app.split_profiles[1].as_mut().unwrap().name = "Solo".into();
    app.name_split_players(&walk);
    let h = walk.local_unit(1);
    assert_eq!(app.split_feeds[0].unit_name(&walk.sim, h), "Solo");
    assert_eq!(app.feed.unit_name(&walk.sim, h), "Solo");
}

/// Issue #194 B9: each view's round-end stats pages are its own player's. View 1's pages
/// (`split_stats_pages`, under `with_local(1)` with P2's feed) mark P2 ("Han") as "me", carry
/// P2's own career, and count P2's "medals this match" from P2's slot against P2's opening
/// counts; view 0's mark P1 ("Luke") with P1's career and no medal. Each lists the other by
/// profile name, never "Player N". An away player gets no pages.
#[test]
fn each_views_stats_pages_are_its_own_players() {
    use game::event_feed::EventFeed;
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Luke".into();
    app.profile.career.kills = 7;
    let mut walk = game::walk::WalkSim::new(7, glam::Vec3::ZERO, None);
    let p2 = walk.add_local_player(1, Some(1)).expect("slot 1 is free");
    let mut han = game::profile::Profile::default().into_seat();
    han.name = "Han".into();
    han.career.kills = 42;
    app.split_profiles[1] = Some(han);
    app.split = Some(state(2, false));
    app.split_feeds = vec![EventFeed::default()];
    // P2 comes in with one of every medal already; P1 with none.
    walk.sim.install_medal_career(walk.player, [0; 9]);
    walk.sim.install_slot_medal_career(1, p2, [1; 9]);
    app.feed.set_opening_medals(&walk);
    let feed1 = &mut app.split_feeds[0];
    walk.with_local(1, |w| feed1.set_opening_medals(w));
    app.name_split_players(&walk);
    // P2 earns War Hero this match.
    walk.sim.score_medal_points(walk.local_unit(1), 36);
    let earned = walk.sim.slot_medal_counts(1).expect("P2's career");
    assert!(
        earned.iter().sum::<u32>() > 9,
        "P2 earned a medal: {earned:?}"
    );

    let me = |s: &ui::stats::StatsScreens| s.player_row().cloned().expect("a me row");
    let humans = |s: &ui::stats::StatsScreens| -> Vec<(String, bool)> {
        let mut v: Vec<(String, bool)> = s
            .lists
            .iter()
            .flat_map(|l| l.rows.iter())
            .filter(|r| r.human)
            .map(|r| (r.name.clone(), r.me))
            .collect();
        v.sort();
        v
    };
    let kills = |s: &ui::stats::StatsScreens| s.career.values[2].1.clone();

    let view0 = super::super::stats_pages(&walk, &app.feed, &app.profile.career);
    let seats = seat_numbers(app.split.as_ref(), walk.local_count());
    let pages = split_stats_pages(&mut walk, &app.split_feeds, &app.split_profiles, &seats);
    assert_eq!(pages.len(), 2);
    assert!(
        pages[0].is_none(),
        "view 0's pages are made as in single player"
    );
    let view1 = pages[1].clone().expect("P2's pages");

    assert_eq!(me(&view0).name, "Luke");
    assert_eq!(kills(&view0), "7", "P1's career");
    assert!(me(&view0).medals.is_empty(), "P1 earned nothing");
    assert_eq!(
        humans(&view0),
        [("Han".to_string(), false), ("Luke".to_string(), true)]
    );

    assert_eq!(me(&view1).name, "Han");
    assert_eq!(kills(&view1), "42", "P2's own career");
    let medals = me(&view1).medals;
    assert!(
        medals.iter().any(|(n, _)| n == "War Hero"),
        "P2's War Hero this match: {medals:?}"
    );
    assert!(
        medals.iter().all(|&(_, n)| n == 1),
        "counted from P2's opening counts (1 of each), not from 0: {medals:?}"
    );
    assert_eq!(
        humans(&view1),
        [("Han".to_string(), true), ("Luke".to_string(), false)]
    );
    assert!(
        view0
            .lists
            .iter()
            .chain(&view1.lists)
            .flat_map(|l| &l.rows)
            .all(|r| !r.name.starts_with("Player ")),
        "nobody is \"Player N\""
    );

    // An away player gets no pages, and gets their own once back while the pages are up;
    // pages already made are kept.
    let away = walk.suspend_local_player(1).expect("P2 suspended");
    let mut pages = split_stats_pages(&mut walk, &app.split_feeds, &app.split_profiles, &seats);
    assert!(pages[1].is_none());
    fill_split_stats_pages(
        &mut walk,
        &app.split_feeds,
        &app.split_profiles,
        &seats,
        &mut pages,
    );
    assert!(pages[1].is_none(), "still away");
    walk.resume_local_player(1, away).expect("P2 back");
    fill_split_stats_pages(
        &mut walk,
        &app.split_feeds,
        &app.split_profiles,
        &seats,
        &mut pages,
    );
    let back = pages[1].as_mut().expect("P2's pages once back");
    assert_eq!(me(back).name, "Han");
    back.page = ui::stats::Page::Career;
    fill_split_stats_pages(
        &mut walk,
        &app.split_feeds,
        &app.split_profiles,
        &seats,
        &mut pages,
    );
    assert_eq!(
        pages[1].as_ref().unwrap().page,
        ui::stats::Page::Career,
        "made pages are kept"
    );
}

/// Issue #194 B9: each player's scoreboard is held on their own pad. P2 holding their board
/// button shows P2's board only; a frame whose pads were not sampled (paused, round end)
/// releases every hold.
#[test]
fn each_players_board_is_held_on_their_own_pad() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    let mut split = state(3, false);
    let select = PadState {
        buttons: buttons::SPAWN_CLASS_PREV,
        ..Default::default()
    };
    split.pads = vec![PadState::default(), select, PadState::default()];
    app.split = Some(split);
    for _ in 0..30 {
        app.step_split_score_holds(true, 1.0 / 60.0);
    }
    let shown = |app: &App| -> Vec<bool> {
        app.split
            .as_ref()
            .unwrap()
            .score_holds
            .iter()
            .map(|h| h.shown())
            .collect()
    };
    assert_eq!(shown(&app), [false, true, false]);
    app.step_split_score_holds(false, 1.0 / 60.0);
    assert_eq!(shown(&app), [false, false, false]);
}

/// Issue #194 B21: two teams with a post each on flat ground, `classes` soldier classes a
/// side, a first player (team 0) and P2 (team 1), both on the field.
fn posts_two_locals(classes: usize) -> game::walk::WalkSim {
    use glam::Vec3;
    let flat = core::heightfield::Heightfield {
        size: 33,
        unit: 8.0,
        offset_x: 128.0,
        offset_z: 128.0,
        heights: vec![0.0; 33 * 33],
    };
    let mut w = game::walk::WalkSim::new(7, Vec3::ZERO, Some(flat));
    for (x, team) in [(0.0f32, 0u8), (-300.0, 1)] {
        let pos = Vec3::new(x, 0.0, 0.0);
        w.sim.add_cp(
            core::cp::CpDef {
                name: format!("cp{x}"),
                pos,
                capture: core::region::Region::sphere(pos, 8.0),
                control: None,
                value_bleed: 1,
                value_atk: [1, 1],
                value_def: [1, 1],
                spawn_nodes: vec![(pos + Vec3::new(0.0, 0.0, 1.0), 0.0)],
                capture_time: 10.0,
                neutralize_time: 10.0,
            },
            Some(team),
        );
    }
    let trooper = core::unit::UnitClass {
        consts: core::soldier::SoldierConstants::default(),
        max_health: 300.0,
        health_type: core::weapon::HealthType::Person,
        weapon_class: 0,
        total_clips: 6,
        weapon_slot: 0,
        slots: std::sync::Arc::new([]),
        jet: false,
        capture_posts: true,
        drops: core::sim::DropTable::default(),
        chunk: None,
        min: 0,
        max: None,
        unlock_points: 0,
        droideka: None,
    };
    for t in 0..2 {
        w.teams[t].classes = (0..classes)
            .map(|c| game::walk::ClassVisual {
                name: format!("class{c}"),
                label: format!("Class {c}"),
                ..Default::default()
            })
            .collect();
        w.sim.classes[t] = vec![trooper.clone(); classes];
    }
    w.add_local_player(1, Some(1)).expect("slot 1 is free");
    for slot in 0..2 {
        w.sim.open_spawn_screens(slot, false);
        tap(&mut w, slot, buttons::SPAWN_ACCEPT);
        tap(&mut w, slot, buttons::SPAWN_ACCEPT);
    }
    for i in 0..2 {
        assert!(w.sim.unit(w.local_unit(i)).is_some_and(|u| u.alive));
    }
    w
}

fn tap(w: &mut game::walk::WalkSim, slot: usize, bit: u32) {
    let mut p = [PadState::default(); 2];
    p[slot].buttons = bit;
    w.step_tick(&p);
    w.step_tick(&[PadState::default(); 2]);
}

/// Each view's HUD model as the window builds them: view 0's from the round's feed, the
/// others' from [`further_view_models`].
fn view_models(
    walk: &mut game::walk::WalkSim,
    feed: &mut game::event_feed::EventFeed,
    feeds: &mut [game::event_feed::EventFeed],
) -> Vec<(Option<ui::hud::HudModel>, bool)> {
    let away: Vec<bool> = (0..walk.local_count())
        .map(|i| walk.is_suspended(i))
        .collect();
    let first = (
        Some(super::super::hud_model(walk, feed, 16.0 / 9.0)),
        super::super::spawn_screen_up(walk),
    );
    let mut out = vec![first];
    out.extend(further_view_models(walk, feeds, &away, 16.0 / 9.0, &[]));
    out
}

/// Issue #194 B21: a split space round builds a HUD model for every view, each of its own
/// player, and installs no medal career for any local player, the first included (a space
/// round keeps none, `Sim::install_slot_medal_career`).
#[test]
fn a_split_space_round_has_a_hud_per_view_and_no_medal_careers() {
    use game::event_feed::EventFeed;
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    let mut walk = posts_two_locals(1);
    walk.sim.space_assault = Some(core::sim::SpaceAssault::new(10));
    assert!(walk.space_battle());
    let mut han = game::profile::Profile::default().into_seat();
    han.name = "Han".into();
    han.career.medals = [2; 9];
    app.split_profiles[1] = Some(han);
    app.split = Some(state(2, false));
    // The window's installs: the host's career on P1, the seat profiles on the others.
    walk.sim.install_medal_career(walk.player, [3; 9]);
    app.install_seat_profiles(&mut walk);
    for slot in 0..2 {
        assert_eq!(walk.sim.slot_medal_counts(slot), None, "slot {slot}");
    }
    assert!(walk.netplay.profiles.contains_key(&1), "P2's profile is in");
    // P2 is hurt; P1 is not.
    let p2 = walk.local_unit(1).index as usize;
    walk.sim.units[p2].health.cur = 120.0;
    let mut feed = EventFeed::default();
    let mut feeds = vec![EventFeed::default()];
    let models = view_models(&mut walk, &mut feed, &mut feeds);
    assert_eq!(models.len(), 2);
    let hp: Vec<f32> = models
        .iter()
        .map(|(m, _)| m.as_ref().expect("a HUD model for every view").hp)
        .collect();
    assert_eq!(hp, [300.0, 120.0], "each view shows its own player");
    assert!(models.iter().all(|(_, spawn)| !spawn));
    // P2 takes off in a starfighter, damaged: view 1 shows its ship's health, view 0 none.
    {
        use core::vehicle::{flyer::FlyerParams, SeatKind, VehicleKind, VehicleSpec};
        walk.sim.flyer_params = vec![Some(FlyerParams::default())];
        let at = walk.sim.unit(walk.local_unit(1)).unwrap().soldier.pos;
        let ship = walk.sim.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: None,
            neutral_when_empty: false,
            spawn_pad: None,
            pos: at + glam::Vec3::new(-6.0, 0.0, 0.0),
            yaw: 0.0,
            max_health: 100.0,
            health_type: core::weapon::HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        });
        assert!(walk.sim.seat_unit(walk.local_unit(1), ship, 0));
        walk.sim.vehicle_mut(ship).unwrap().pos.y = 30.0;
        walk.sim.vehicle_mut(ship).unwrap().health.cur = 40.0;
        let models = view_models(&mut walk, &mut feed, &mut feeds);
        let seat: Vec<Option<(f32, f32)>> = models
            .iter()
            .map(|(m, _)| m.as_ref().expect("a HUD model").seat_health)
            .collect();
        assert_eq!(seat, [None, Some((40.0, 100.0))], "P2's ship on P2's view");
    }
    // Unchanged a step later: the space round keeps no careers.
    walk.step_tick(&[PadState::default(); 2]);
    for slot in 0..2 {
        assert_eq!(walk.sim.slot_medal_counts(slot), None, "slot {slot}");
    }
}

/// Issue #194 B21: P2 dies and opens the class screen on their spawn page, then moves its
/// class row with their own pad: view 1's spawn page moves, P1's stays.
#[test]
fn p2s_class_row_moves_on_p2s_pad_only() {
    use game::event_feed::EventFeed;
    let mut walk = posts_two_locals(3);
    let mut s = state(2, false);
    for slot in 0..2 {
        walk.sim.open_spawn_screens(slot, false);
        tap(&mut walk, slot, buttons::SPAWN_ACCEPT);
    }
    let (mut feed, mut feeds) = (EventFeed::default(), vec![EventFeed::default()]);
    // Each view's spawn page as its HUD shows it: whether the class screen is up, and the
    // class row's selection.
    let row = |walk: &mut game::walk::WalkSim,
               feed: &mut EventFeed,
               feeds: &mut [EventFeed]|
     -> Vec<(bool, usize)> {
        let models = view_models(walk, feed, feeds);
        assert!(models
            .iter()
            .all(|(m, up)| *up && m.as_ref().unwrap().spawn.is_some()));
        let f1 = &feeds[0];
        [
            super::super::spawn_model(walk, feed),
            walk.with_local(1, |w| super::super::spawn_model(w, f1)),
        ]
        .into_iter()
        .map(|m| {
            let m = m.expect("a spawn page");
            let class = matches!(m.screen, Some(ui::spawn::SpawnScreen::Class));
            (class, m.selected_class)
        })
        .collect()
    };
    let before = row(&mut walk, &mut feed, &mut feeds);
    assert_eq!(before, [(true, 0), (true, 0)], "both on the class screen");
    // P2's pad holds next class for a few frames, then lets go; P1's pad does nothing.
    s.pads = vec![
        PadState::default(),
        PadState {
            buttons: buttons::SPAWN_CLASS_NEXT | buttons::SWITCH_WEAPON,
            ..Default::default()
        },
    ];
    for _ in 0..3 {
        let pads = s.finish_pads(PadState::default(), &walk);
        walk.step_tick(&pads);
    }
    s.pads = vec![PadState::default(); 2];
    let pads = s.finish_pads(PadState::default(), &walk);
    walk.step_tick(&pads);
    let after = row(&mut walk, &mut feed, &mut feeds);
    assert_eq!(after[0], before[0], "P1's page did not move");
    assert_eq!(after[1], (true, 1), "P2's class row moved one step");
    assert_eq!((walk.sim.spawn_choice[0], walk.sim.spawn_choice[1]), (0, 1));
}

/// Two-flag CTF with P1 (team 0) and P2 (team 1) on opposite sides: each view colours its
/// own side's flag as the friend's and the other's as the enemy's. The one `VehicleVisuals`
/// serves every cell, so each view sets its viewer ([`set_ctf_viewer`]) before it draws.
#[test]
fn each_view_colours_the_ctf_flags_for_its_own_side() {
    use game::point_light::Relation;
    let mut walk = posts_two_locals(1);
    walk.sim.ctf = Some(core::sim::CtfState::new_two_flag(
        5,
        glam::Vec3::ZERO,
        glam::Vec3::ZERO,
        glam::Vec3::X * 50.0,
        glam::Vec3::X * 50.0,
    ));
    let team = |w: &game::walk::WalkSim| w.sim.unit(w.player).map(|u| u.team);
    assert_eq!(team(&walk), Some(0));
    assert_eq!(walk.with_local(1, |w| team(w)), Some(1));
    let rgb = |rel| {
        Some(
            game::holo::relation_rgb(rel, false).map(|x| render::srgb_decode(f32::from(x) / 255.0)),
        )
    };
    let (friend, enemy) = (rgb(Relation::Friend), rgb(Relation::Enemy));
    let mut vis = game::viewer::VehicleVisuals::default();
    // The frame's order: view 0 first, then each further view in its cell.
    set_ctf_viewer(&mut vis, &walk);
    assert_eq!(
        vis.ctf_flag_tints(&walk.sim),
        [friend, enemy],
        "view 0: team 0's flag is P1's"
    );
    let view1 = walk.with_local(1, |w| {
        set_ctf_viewer(&mut vis, w);
        vis.ctf_flag_tints(&w.sim)
    });
    assert_eq!(view1, [enemy, friend], "view 1: team 1's flag is P2's");
    set_ctf_viewer(&mut vis, &walk);
    assert_eq!(
        vis.ctf_flag_tints(&walk.sim),
        [friend, enemy],
        "view 0 again next frame"
    );
}

/// Issue #194 B21: P2 dies. View 1 shows P2's death camera and then P2's spawn screens, while
/// view 0 plays on: no death camera, no spawn page, and P1 walks.
#[test]
fn p2s_death_shows_in_view_1_only() {
    use game::event_feed::EventFeed;
    let mut walk = posts_two_locals(1);
    let (mut feed, mut feeds) = (EventFeed::default(), vec![EventFeed::default()]);
    let cell: Cell = [0, 0, 640, 720];
    let foot = game::render_blend::view_camera(&mut walk, 1, cell, &PadState::default(), None);
    let h = walk.local_unit(1);
    walk.sim.kill_environment(h, core::sim::DeathCause::Water);
    let go = [
        PadState {
            ly: 20000,
            ..Default::default()
        },
        PadState::default(),
    ];
    let p1_at = |w: &game::walk::WalkSim| w.sim.unit(w.local_unit(0)).unwrap().soldier.pos;
    let start = p1_at(&walk);
    for _ in 0..3 {
        walk.step_tick(&go);
    }
    assert!(
        walk.with_local(1, |w| w.death_cam.is_some()),
        "P2's death camera"
    );
    assert!(walk.death_cam.is_none(), "P1 plays on");
    let dead = game::render_blend::view_camera(&mut walk, 1, cell, &PadState::default(), None);
    assert_ne!(dead.position, foot.position, "view 1 films the death");
    let models = view_models(&mut walk, &mut feed, &mut feeds);
    assert!(models[0]
        .0
        .as_ref()
        .is_some_and(|m| !m.dead && m.spawn.is_none()));
    assert!(models[1].0.as_ref().is_some_and(|m| m.dead));
    // The respawn timer runs out: P2's spawn screens come up in view 1 alone.
    let mut up = false;
    for _ in 0..900 {
        walk.step_tick(&go);
        if view_models(&mut walk, &mut feed, &mut feeds)[1].1 {
            up = true;
            break;
        }
    }
    assert!(up, "P2's spawn screens came up");
    let models = view_models(&mut walk, &mut feed, &mut feeds);
    assert!(models[1].0.as_ref().is_some_and(|m| m.spawn.is_some()));
    assert!(!models[0].1, "no spawn screens in view 0");
    assert!(models[0]
        .0
        .as_ref()
        .is_some_and(|m| !m.dead && m.spawn.is_none()));
    assert!(walk.sim.unit(walk.local_unit(0)).is_some_and(|u| u.alive));
    assert!(
        (p1_at(&walk) - start).length() > 1.0,
        "P1 walked on throughout"
    );
}

/// Issue #194 B21: P2 opens the Game Menu and P2's pad drops. The menu passes to P1
/// ([`menu_driver`]) and its title then names P1 ("Paused by Han"); [`apply_presence`] run
/// afterwards suspends P2 alone, and P1 plays on. This pins the hand-off and the
/// suspension's result only. That the window never calls `apply_presence` while the menu is
/// up rests on `events.rs`'s per-frame branch order (the pad-sampling branches that seat
/// pads are skipped while `self.paused` or a popup is up); this test does not drive that
/// path, so a change there must keep the rule by hand.
#[test]
fn a_lost_pad_under_p2s_menu_passes_it_on_then_suspends_p2_alone() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Han".into();
    app.split_profiles = seat_profiles([None, Some("Leia"), None, None]);
    app.split = Some(state(2, false));
    let mut walk = posts_two_locals(1);
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_pad(10);
    o.join_pad(20);
    let mut seats = game::local_seats::Seats::from_owners(o, 2);
    let mut presence = game::local_seats::Presence::new(2);
    let mut away: Vec<Option<game::walk::Suspended>> = vec![None; 2];
    let profiles: [Option<game::profile::Profile>; 4] = Default::default();
    let connected = |seats: &game::local_seats::Seats<u8>, i: usize| seats.pad_of(i).is_some();
    // P2 (local 1) opens the menu and drives it.
    let owner = 1;
    let driver = menu_driver(owner, 2, None, |i| connected(&seats, i));
    assert_eq!(driver, 1);
    assert_eq!(
        app.paused_by_line(Some(owner), Some(driver)).as_deref(),
        Some("Paused by Leia")
    );
    // P2's pad drops while the menu is up: the menu passes to P1, whose name the title now
    // gives; nobody is suspended yet.
    assert_eq!(seats.gone(20), Some(1));
    let driver = menu_driver(owner, 2, None, |i| connected(&seats, i));
    assert_eq!(driver, 0);
    assert_eq!(
        app.paused_by_line(Some(owner), Some(driver)).as_deref(),
        Some("Paused by Han")
    );
    assert!(!walk.is_suspended(1));
    // The game resumes: the next sampled frame suspends P2, and only P2.
    let back = apply_presence(&seats, &mut presence, &mut away, &mut walk, &profiles);
    assert!(back.is_empty());
    assert!(walk.is_suspended(1) && !walk.is_suspended(0));
    assert!(away[1].is_some() && away[0].is_none());
    let start = walk.sim.unit(walk.local_unit(0)).unwrap().soldier.pos;
    let go = PadState {
        ly: 20000,
        ..Default::default()
    };
    for _ in 0..60 {
        walk.step_tick(&[go, PadState::default()]);
    }
    let now = walk.sim.unit(walk.local_unit(0)).unwrap().soldier.pos;
    assert!((now - start).length() > 1.0, "P1 plays on");
    // A second pass changes nothing; the pad coming back seats P2 behind the spawn screens.
    assert!(apply_presence(&seats, &mut presence, &mut away, &mut walk, &profiles).is_empty());
    assert_eq!(seats.offer(20), Some(1));
    let back = apply_presence(&seats, &mut presence, &mut away, &mut walk, &profiles);
    assert_eq!(back, [1]);
    assert!(!walk.is_suspended(1) && away[1].is_none());
    assert_ne!(walk.sim.spawn_stage[1], core::sim::SpawnStage::Accepted);
}

/// Finding split-round-end-pads-never-seated-offline: an offline round's end holds the game
/// as a popup does (`App::round_end_held`), yet its frames still take the round-end branch
/// ([`frame_pads`]), which seats and drops split pads. P2's pad drops before the end; the
/// stats come up without P2's pages; P2's pad comes back during the stats and P2 is seated,
/// gets their own pages and is no longer away. Then P1 leaves their pages and the round waits
/// for P2; P2's pad goes again, P2 is away, loses their pages and is not waited for, so the
/// stats end without the idle timeout.
#[test]
fn an_offline_round_end_still_seats_and_drops_split_pads() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Han".into();
    app.split_profiles = seat_profiles([None, Some("Leia"), None, None]);
    app.split = Some(state(2, false));
    app.split_feeds = vec![game::event_feed::EventFeed::default()];
    app.walk = Some((posts_two_locals(1), render::MeshHandle::default()));
    let mut o = input::owners::PadOwners::<u8>::default();
    o.join_pad(10);
    o.join_pad(20);
    let mut seats = game::local_seats::Seats::from_owners(o, 2);
    let mut presence = game::local_seats::Presence::new(2);
    let mut away: Vec<Option<game::walk::Suspended>> = vec![None; 2];
    let profiles = app.split_profiles.clone();
    let seat_nums = [0usize, 1];
    // P2's pad drops while the round runs: P2 is away.
    assert_eq!(seats.gone(20), Some(1));
    {
        let walk = &mut app.walk.as_mut().unwrap().0;
        apply_presence(&seats, &mut presence, &mut away, walk, &profiles);
        assert!(walk.is_suspended(1));
        walk.sim.outcome = Some(0);
    }
    // The round has its result: offline that holds the game, and the frame's pads still go
    // to the round-end branch, never to the popup's (which seats nothing).
    assert!(app.round_end_held());
    assert_eq!(
        frame_pads(false, false, app.round_end_held(), true),
        FramePads::RoundEnd
    );
    assert_eq!(frame_pads(false, false, true, false), FramePads::Popup);
    assert_eq!(frame_pads(true, false, true, true), FramePads::Paused);
    assert_eq!(frame_pads(false, false, false, false), FramePads::Play);
    // The stats come up, as the frame makes them; P2 is away and has none.
    let mut pages = vec![None; 2];
    {
        let walk = &mut app.walk.as_mut().unwrap().0;
        let mut r =
            game::round_end::RoundEnd::start(game::round_end::Result::Victory, &[], 1, None, None);
        r.phase = game::round_end::Phase::Stats;
        r.stats = Some(super::super::stats_pages(
            walk,
            &app.feed,
            &app.profile.career,
        ));
        r.hold_for_players(2);
        walk.round_end = Some(r);
        fill_split_stats_pages(walk, &app.split_feeds, &profiles, &seat_nums, &mut pages);
    }
    assert!(pages[1].is_none(), "away: no pages");
    assert_eq!(app.away_flags(), [false, true]);
    // P2's pad comes back during the stats: seated, back, with their own pages.
    assert_eq!(seats.offer(20), Some(1));
    {
        let walk = &mut app.walk.as_mut().unwrap().0;
        let back = apply_presence(&seats, &mut presence, &mut away, walk, &profiles);
        assert_eq!(back, [1]);
        fill_split_stats_pages(walk, &app.split_feeds, &profiles, &seat_nums, &mut pages);
    }
    assert!(pages[1].is_some(), "P2's own pages once back");
    assert_eq!(app.away_flags(), [false, false]);
    // P1 leaves their pages: P1's cell waits for P2 by name.
    let quit = ui::stats::Pad {
        square: true,
        ..Default::default()
    };
    {
        let r = app.walk.as_mut().unwrap().0.round_end.as_mut().unwrap();
        r.step(0.0, quit);
        assert!(r.has_left(0) && !r.done());
    }
    let cells: Vec<game::split_layout::Cell> = vec![[0, 0, 640, 720], [640, 0, 640, 720]];
    let here = app.away_flags();
    assert_eq!(
        app.split_waiting(&cells, &here),
        [(cells[0], "Waiting for Leia".to_string())]
    );
    // P2's pad goes during the stats: P2 is away, loses their pages and is not waited for.
    assert_eq!(seats.gone(20), Some(1));
    {
        let walk = &mut app.walk.as_mut().unwrap().0;
        apply_presence(&seats, &mut presence, &mut away, walk, &profiles);
        fill_split_stats_pages(walk, &app.split_feeds, &profiles, &seat_nums, &mut pages);
    }
    let gone = app.away_flags();
    assert_eq!(gone, [false, true]);
    assert!(app.split_waiting(&cells, &gone).is_empty());
    assert!(pages[1].is_none(), "away: their pages go");
    let r = app.walk.as_mut().unwrap().0.round_end.as_mut().unwrap();
    r.step_views(&[ui::stats::Pad::default()], &mut pages[1..2], false);
    assert!(r.done(), "the stats end without waiting for P2");
}

/// A LAN split round (findings lan-menu-handoff-freezes-other-player and
/// lan-free-keyboard-esc-covers-p1): the round runs on under the Game Menu, so it is never
/// passed to another player. P2's pad drops under P2's menu: the menu closes (offline it
/// passes to P1). With nobody on the keyboard, Esc opens nothing while a seated pad is
/// connected; once every pad is gone it opens, and it closes again when a pad is back.
#[test]
fn a_lan_menu_closes_when_its_openers_pad_goes_and_is_never_passed_on() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.split = Some(state(2, false));
    let open = |app: &mut App, owner: usize, by_keys: bool| {
        app.paused = true;
        app.pause_owner = Some(owner);
        app.pause_opened_by = Some((owner, by_keys));
    };
    // Offline: P2's pad drops, the menu passes to P1 and stays open.
    open(&mut app, 1, false);
    app.settle_split_menu(None, &[true, false]);
    assert!(app.paused);
    assert_eq!(app.pause_owner, Some(0));
    // LAN: the same drop closes the menu; nobody else is handed it.
    app.netplay = Some(lan_host());
    open(&mut app, 1, false);
    app.settle_split_menu(None, &[true, true]);
    assert!(
        app.paused && app.pause_owner == Some(1),
        "P2's pad is still here"
    );
    app.settle_split_menu(None, &[true, false]);
    assert!(!app.paused, "closed, not passed on");
    assert_eq!((app.pause_owner, app.pause_opened_by), (None, None));
    assert_eq!(app.lan_menu_view(), None, "no cell holds a menu");
    // A keyboard player's menu never closes for a pad.
    open(&mut app, 0, false);
    app.settle_split_menu(Some(0), &[false, false]);
    assert!(app.paused);
    // The free keyboard: no Esc while either pad plays; with both gone it may open, and a
    // pad coming back closes it.
    assert!(!lan_free_keyboard_opens(2, |i| i == 1));
    assert!(lan_free_keyboard_opens(2, |_| false));
    open(&mut app, 0, true);
    app.settle_split_menu(None, &[false, false]);
    assert!(app.paused, "the keyboard drives it while every pad is gone");
    app.settle_split_menu(None, &[false, true]);
    assert!(!app.paused, "a pad is back: it does not cover P1");
    // With no pads known (no gilrs) the keyboard's Esc opens as the first seat, as before.
    assert_eq!(app.pause_opener(true), Some(0));
}

/// Finding esc-menu-p1-away-passes-to-p2-keyboard-locked-out: an offline split round on pads
/// only, P1 away. Esc opens the Game Menu as the lowest seat still here (P2), not away P1;
/// the keyboard drives and closes it whichever pad drives it too, and the title keeps
/// "Paused (keyboard)" rather than naming a pad player who never opened it.
#[test]
fn esc_with_p1_away_opens_a_keyboard_menu_the_keyboard_keeps() {
    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Han".into();
    app.split_profiles = seat_profiles([None, Some("Leia"), None, None]);
    app.split = Some(state(2, false));
    let mut walk = posts_two_locals(1);
    walk.suspend_local_player(0).expect("P1 drops");
    app.walk = Some((walk, render::MeshHandle::default()));
    assert!(app.split_on());
    assert_eq!(app.split.as_ref().unwrap().seats.keyboard_player(), None);
    // The opener: P2, the lowest seat not away.
    assert_eq!(app.pause_opener(true), Some(1));
    assert_eq!(free_keyboard_opener(2, |_| false, &[true, false]), 1);
    assert_eq!(
        free_keyboard_opener(2, |i| i == 1, &[false, false]),
        1,
        "pad first"
    );
    assert_eq!(
        free_keyboard_opener(2, |_| false, &[true, true]),
        0,
        "nobody here"
    );
    let open = |app: &mut App, owner: usize| {
        app.paused = true;
        app.pause_owner = Some(owner);
        app.pause_opened_by = Some((owner, true));
    };
    open(&mut app, 1);
    app.settle_split_menu(None, &[false, true]);
    assert_eq!(app.pause_owner, Some(1));
    assert!(
        app.pause_keyboard_drives(),
        "the keyboard opened it and drives it"
    );
    assert_eq!(
        app.paused_by_line(Some(1), app.pause_owner).as_deref(),
        Some("Paused (keyboard)")
    );
    // A keyboard menu opened as P1 (the probe's path) passes its pad side to P2 when P1's
    // pad is gone; the keyboard still drives and closes it, and the title stays the keyboard's.
    open(&mut app, 0);
    app.settle_split_menu(None, &[false, true]);
    assert_eq!(app.pause_owner, Some(1), "P2's pad drives it too");
    assert!(app.pause_keyboard_drives());
    assert_eq!(
        app.paused_by_line(Some(0), app.pause_owner).as_deref(),
        Some("Paused (keyboard)")
    );
    // A pad player's menu is still not the free keyboard's.
    app.pause_opened_by = Some((1, false));
    app.pause_owner = Some(1);
    assert!(!app.pause_keyboard_drives());
    assert_eq!(
        app.paused_by_line(Some(1), Some(1)).as_deref(),
        Some("Paused by Leia")
    );
}

/// Issue #225: in splitscreen, a non-zero seat's own General Controls edits
/// apply to that seat only — both for a seat-1 keyboard player's Scoreboard key
/// and for a seat-1 gamepad player's hero accept/decline buttons.
#[test]
fn split_seat_general_controls_follow_their_own_profile() {
    use super::super::front::{Binding, Capture, Controls};
    use game::kbm::Trigger;
    use ui::menu::{ControlContext, SettingsPage};
    use winit::keyboard::KeyCode;

    let mut app = App::new(
        std::path::PathBuf::new(),
        std::path::PathBuf::new(),
        super::super::tests::setup(None),
        None,
        None,
        None,
        Default::default(),
    );
    app.profile.name = "Han".into();
    app.split_profiles = seat_profiles([None, Some("Leia"), None, None]);
    // Seat 0 on pad, seat 1 on keyboard (seat 1 = Leia's profile).
    let mut kb = input::owners::PadOwners::<gilrs::GamepadId>::default();
    kb.join_keyboard();
    let owners = kb.unpacked(&[1]);
    let mut split = state(2, false);
    split.seats = game::local_seats::Seats::from_seats(&owners, &[0, 1]);
    assert_eq!(split.seats.keyboard_player(), Some(1));
    assert_eq!(profile_seat(&split.seats, 1), 1);
    app.split = Some(split);
    app.walk = Some((posts_two_locals(1), render::MeshHandle::default()));
    app.binding_context = Some(ControlContext::Infantry);

    // Seat 1 edits General Controls on keyboard (Scoreboard -> B).
    let leia_settings = &app.split_profiles[1].as_ref().unwrap().settings;
    let mut c = Controls::new(
        SettingsPage::KeyboardMouse,
        ControlContext::General,
        leia_settings,
    )
    .for_seat(1);
    c.capture = Some(Capture {
        row: 2,
        ready: false,
        controller: None,
        candidate: None,
    });
    assert_eq!(
        c.assign(Binding::Keyboard(Trigger::Key(KeyCode::KeyB))),
        ui::shell_feel::MenuSound::Accept
    );
    app.controls = Some(c);
    assert_eq!(
        app.activate_control_row(0),
        Some(ui::shell_feel::MenuSound::Exit)
    );
    assert!(app.profile.settings.keyboard_layouts.general.is_empty());
    assert_eq!(app.kbm.scoreboard_key, Trigger::Key(KeyCode::KeyB));

    // Holding B opens seat 1's scoreboard only, not seat 0's.
    app.kbm.press(Trigger::Key(KeyCode::KeyB), true);
    app.step_split_score_holds(false, 1.0 / 60.0);
    let holds = &app.split.as_ref().unwrap().score_holds;
    assert!(!holds[0].shown(), "seat 0 board stays hidden");
    assert!(holds[1].shown(), "seat 1 keyboard board opens on B");

    // Seat 1 edits General Controls on gamepad (Accept hero -> DPadUp) and relayouts.
    let leia_settings = &app.split_profiles[1].as_ref().unwrap().settings;
    let mut c = Controls::new(
        SettingsPage::Gamepad,
        ControlContext::General,
        leia_settings,
    )
    .for_seat(1);
    c.capture = Some(Capture {
        row: 0,
        ready: false,
        controller: None,
        candidate: None,
    });
    assert_eq!(
        c.assign(Binding::Gamepad(gilrs::Button::DPadUp)),
        ui::shell_feel::MenuSound::Accept
    );
    app.controls = Some(c);
    assert_eq!(
        app.activate_control_row(0),
        Some(ui::shell_feel::MenuSound::Exit)
    );
    let leia_settings = &app.split_profiles[1].as_ref().unwrap().settings;
    let split = app.split.as_mut().unwrap();
    split.inputs[1].follow_context(Some(ControlContext::Vehicle), leia_settings);
    assert!(split.inputs[1]
        .pad_map
        .as_ref()
        .unwrap()
        .table
        .iter()
        .any(
            |&(b, bits)| b == gilrs::Button::DPadUp && bits & core::sim::buttons::HERO_ACCEPT != 0
        ));
}
