use super::*;

#[test]
fn pads_become_players_in_the_order_they_send_input() {
    let mut s = Seats::<u8>::new(3, false);
    assert_eq!(s.offer(20), Some(0));
    assert_eq!(s.offer(10), Some(1));
    assert_eq!(s.offer(20), Some(0), "a seated pad stays put");
    assert_eq!(s.offer(30), Some(2));
    assert_eq!(s.offer(40), None, "no fourth seat in a 3-player match");
    assert_eq!((s.player_of(10), s.player_of(40)), (Some(1), None));
}

#[test]
fn the_keyboard_is_unbound_unless_asked_for_and_then_holds_seat_zero() {
    let mut s = Seats::<u8>::new(2, false);
    assert_eq!(s.keyboard_player(), None);
    assert!(s.is_waiting(0) && s.is_waiting(1));
    assert_eq!(s.offer(5), Some(0));
    let mut k = Seats::<u8>::new(2, true);
    assert_eq!(k.keyboard_player(), Some(0));
    assert!(!k.is_waiting(0), "the keyboard player never waits");
    assert!(k.is_waiting(1));
    assert_eq!(k.offer(5), Some(1), "the first pad is player 1");
    assert_eq!(k.offer(6), None, "a 2-player match is full");
    assert_eq!(
        k.pad_of(0),
        None,
        "the keyboard player owns no pad unless given one"
    );
}

#[test]
fn a_lost_pad_leaves_its_player_waiting_and_a_pad_returns_to_it() {
    let mut s = Seats::<u8>::new(2, false);
    s.offer(1);
    s.offer(2);
    assert_eq!(s.gone(1), Some(0));
    assert!(s.is_waiting(0) && !s.is_waiting(1));
    assert_eq!(s.offer(2), Some(1), "player 1's pad is unaffected");
    assert_eq!(s.offer(9), Some(0), "a new pad id takes the waiting seat");
    assert_eq!(s.pad_of(0), Some(9));
    assert!(!s.is_waiting(0));
}

/// Drive the seats and the presence the way the window does each frame.
fn settle(s: &Seats<u8>, p: &mut Presence) -> Vec<Change> {
    let c = p.pending(s);
    for x in &c {
        p.done(*x);
    }
    c
}

#[test]
fn a_lost_pad_suspends_only_its_player_and_its_return_resumes_them() {
    let mut s = Seats::<u8>::new(3, false);
    let mut p = Presence::new(3);
    for pad in [1, 2, 3] {
        s.offer(pad);
    }
    assert!(settle(&s, &mut p).is_empty(), "nobody is away at the start");
    s.gone(2);
    assert_eq!(settle(&s, &mut p), vec![Change::Suspend(1)]);
    assert!(p.is_away(1) && !p.is_away(0) && !p.is_away(2));
    assert!(settle(&s, &mut p).is_empty(), "a suspend is made once");
    assert_eq!(s.offer(7), Some(1), "the pad comes back under a new id");
    assert_eq!(settle(&s, &mut p), vec![Change::Resume(1)]);
    assert!(!p.is_away(1));
    assert!(settle(&s, &mut p).is_empty());
}

#[test]
fn two_lost_pads_return_in_either_order() {
    let mut s = Seats::<u8>::new(2, false);
    let mut p = Presence::new(2);
    s.offer(1);
    s.offer(2);
    s.gone(1);
    s.gone(2);
    assert_eq!(
        settle(&s, &mut p),
        vec![Change::Suspend(0), Change::Suspend(1)]
    );
    assert_eq!(s.offer(2), Some(1), "the same id returns to its own seat");
    assert_eq!(settle(&s, &mut p), vec![Change::Resume(1)]);
    assert_eq!(s.offer(9), Some(0));
    assert_eq!(settle(&s, &mut p), vec![Change::Resume(0)]);
}

/// Integration finding (issue #194): in battle, a pad that is not a waiting seat's own takes
/// no seat whose own pad is plugged back in (that player keeps their cell for it); with that
/// pad still gone, a new id takes the seat as before.
/// Issue #194, the Players screen: two seats' identical pads drop, and one comes back on
/// P2's old id. It is not taken for P2's own pad: the seat it fills asks its player for their
/// profile, as for any other pad, so nobody sits on somebody else's pick. A pad of a model
/// only one seat lost is still that seat's, pick and all.
#[test]
fn an_identical_pad_on_the_players_screen_asks_for_its_profile() {
    let c = catalog("alike", &["Ann", "Bo", "Cy", "Di"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [5, 1, 2, 7] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    for (pad, k) in [(1, 1), (2, 2), (7, 3)] {
        choose(&mut p, &e, pad, c.ids[k]);
        assert!(p.profile(k).is_ready(), "seat {k}");
    }
    let models = vec![(1, [1; 16]), (2, [1; 16]), (5, [5; 16]), (7, [7; 16])];
    let frame = |connected: Vec<u8>, presses: &[(u8, PartyPress)]| PartyFrame {
        connected,
        pads: presses.to_vec(),
        models: models.clone(),
        ..Default::default()
    };
    p.step(&frame(vec![5], &[]), &e);
    assert!((1..4).all(|k| p.owners().is_lost(k)));
    // The unique model goes straight back to its seat and pick.
    p.step(&frame(vec![5, 7], &[(7, A)]), &e);
    assert_eq!(p.owners().route(7), Some(3));
    assert!(p.profile(3).is_ready());
    // Id 1 is back, but either identical pad could carry it: P2's seat asks.
    p.step(&frame(vec![5, 7, 1], &[(1, A)]), &e);
    assert_eq!(p.owners().route(1), Some(1));
    assert!(
        p.profile(1).picker().is_some(),
        "the seat asks for a profile"
    );
    assert!(p.profile(2).is_ready() && p.owners().is_lost(2));
    // Finding players-screen-second-identical-pad-trusted: P3's seat can't trust its pad
    // either now, and its pick is no one's to grey: the pad on P2's seat may be P3's own
    // player, who picks their own profile there.
    assert!(p.is_unsure(2));
    let picker = p.profile(1).picker().expect("P2's seat asks");
    assert!(
        !picker.taken.contains(&c.ids[2]),
        "Cy, P3's pick, is free to the player choosing on P2's seat"
    );
    choose(&mut p, &e, 1, c.ids[2]);
    assert!(p.profile(1).is_ready());
    assert!(!p.can_start(), "two seats Ready on one profile never start");
    // Finding players-continue-live-but-refused-duplicate-profile: the party names the
    // later seat of the pair, and both cards can say they share a profile.
    assert_eq!(p.twice(), vec![2]);
    assert!(p.shares_profile(1) && p.shares_profile(2) && !p.shares_profile(3));
    // The second identical pad comes back on P3's old id with only P3 waiting: it is not
    // trusted to be P3's own either. P3's seat asks too, and Cy is taken there now.
    p.step(&frame(vec![5, 7, 1, 2], &[(2, A)]), &e);
    assert_eq!(p.owners().route(2), Some(2));
    let picker = p.profile(2).picker().expect("P3's seat asks too");
    assert!(picker.taken.contains(&c.ids[2]), "Cy is P2's seat's now");
    assert!(!p.is_unsure(2), "answered by its picker");
    choose(&mut p, &e, 2, c.ids[1]);
    assert!(p.profile(2).is_ready());
    assert!(p.can_start(), "Bo and Cy each on their own seat");
}

/// Issue #194: two players' identical pads drop together and one comes back on the other's
/// old id (the platform gives the lowest). It is seated on neither: both are offered, its
/// d-pad moves the pick and its A takes the seat its holder picked, so nobody's seat, cell or
/// profile swaps. The second then comes back with one seat left and takes it by itself; a
/// pad of a model only one waiting player lost goes straight back too.
#[test]
fn identical_pads_coming_back_ask_whose_they_are() {
    let mut s = Seats::<u8>::new(3, false);
    for pad in [1, 2, 7] {
        s.offer(pad);
    }
    s.gone(1);
    s.gone(2);
    // Pads 1 and 2 are one model, 7 another.
    let alike = |pad: u8| move |old: u8| (old == 7) == (pad == 7);
    // Player 1's pad comes back first and is handed player 0's old id, 1.
    let Some(Offered::Choose(mut c)) = s.offer_alike(1, |_| true, alike(1)) else {
        panic!("an ambiguous pad is asked, not seated");
    };
    assert_eq!((c.seats.clone(), c.seat()), (vec![0, 1], Some(0)));
    assert!(s.is_waiting(0) && s.is_waiting(1), "nobody seated yet");
    c.step(1);
    assert_eq!(c.seat(), Some(1));
    assert_eq!(s.take_choice(&c), Some(1));
    assert_eq!((s.player_of(1), s.is_waiting(0)), (Some(1), true));
    // The other pad comes back on id 2: one such seat waits, so it goes there by itself.
    assert_eq!(s.offer_alike(2, |_| true, alike(2)), Some(Offered::Seat(0)));
    // A unique model is never asked about.
    s.gone(7);
    s.gone(1);
    assert_eq!(s.offer_alike(7, |_| true, alike(7)), Some(Offered::Seat(2)));
    // A choice whose seat was taken meanwhile keeps the ones still waiting.
    s.gone(2);
    let Some(Offered::Choose(mut c)) = s.offer_alike(9, |_| false, alike(9)) else {
        panic!("two of the model wait again");
    };
    c.step(1);
    assert_eq!(
        s.offer_with(8, |_| false),
        Some(0),
        "another pad takes seat 0"
    );
    s.still_waiting(&mut c);
    assert_eq!((c.seats.clone(), c.seat()), (vec![1], Some(1)));
    c.step(-1);
    assert_eq!(s.take_choice(&c), Some(1));
}

#[test]
fn another_pad_takes_no_seat_whose_own_pad_is_back() {
    let mut s = Seats::<u8>::new(3, false);
    for pad in [1, 2, 3] {
        s.offer(pad);
    }
    s.gone(1);
    s.gone(2);
    // Pad 1 is plugged back in but has not pressed yet; a spare pad 9 presses.
    assert_eq!(
        s.offer_with(9, |id| id == 1),
        Some(1),
        "not P1's seat: P2's"
    );
    assert!(s.is_waiting(0));
    assert_eq!(
        s.offer_with(1, |id| id == 1),
        Some(0),
        "P1's own pad comes home"
    );
    s.gone(3);
    assert_eq!(
        s.offer_with(8, |_| false),
        Some(2),
        "a new id, the old pad still gone"
    );
}

#[test]
fn a_player_who_never_had_a_pad_is_waiting_not_away() {
    let s = Seats::<u8>::new(2, false);
    let p = Presence::new(2);
    assert!(s.is_waiting(0) && !s.is_lost(0));
    assert!(p.pending(&s).is_empty());
}

#[test]
fn the_keyboard_player_never_waits_or_goes_away() {
    let mut s = Seats::<u8>::new(2, true);
    let mut p = Presence::new(2);
    s.offer(5);
    assert_eq!(s.gone(5), Some(1));
    assert_eq!(settle(&s, &mut p), vec![Change::Suspend(1)]);
    assert!(!p.is_away(0) && !s.is_lost(0));
}

#[test]
fn a_failed_resume_is_retried() {
    let mut s = Seats::<u8>::new(2, false);
    let mut p = Presence::new(2);
    s.offer(1);
    s.offer(2);
    s.gone(1);
    settle(&s, &mut p);
    s.offer(1);
    assert_eq!(p.pending(&s), vec![Change::Resume(0)]);
    assert_eq!(p.pending(&s), vec![Change::Resume(0)], "not done yet");
}

const NONE: PartyPress = PartyPress {
    join: false,
    start: false,
    back: false,
    west: false,
    north: false,
    up: false,
    down: false,
    left: false,
    right: false,
    l1: false,
    r1: false,
    l2: false,
    r2: false,
    remove: false,
    select: false,
};
const A: PartyPress = PartyPress { join: true, ..NONE };
const START: PartyPress = PartyPress {
    start: true,
    ..NONE
};
const B: PartyPress = PartyPress { back: true, ..NONE };
const WEST: PartyPress = PartyPress { west: true, ..NONE };
const NORTH: PartyPress = PartyPress {
    north: true,
    ..NONE
};
const DOWN: PartyPress = PartyPress { down: true, ..NONE };
const UP: PartyPress = PartyPress { up: true, ..NONE };
const RIGHT: PartyPress = PartyPress {
    right: true,
    ..NONE
};

fn pads(presses: &[(u8, PartyPress)]) -> PartyFrame<u8> {
    PartyFrame {
        connected: vec![1, 2, 3, 4, 5, 6, 7, 8, 9],
        pads: presses.to_vec(),
        ..Default::default()
    }
}

fn keys(k: PartyPress) -> PartyFrame<u8> {
    PartyFrame {
        keyboard: k,
        ..pads(&[])
    }
}

fn enter() -> PartyFrame<u8> {
    keys(A)
}

fn esc() -> PartyFrame<u8> {
    keys(B)
}

/// No catalog: P2-P4 sit on unsaved "Player N" profiles at once (a dev profile file).
const BARE: PartyEnv<'static> = PartyEnv {
    store: None,
    host_id: None,
    difficulty: core::skill::Difficulty::Normal,
};

/// A profile catalog in a temp dir, removed on drop.
struct Cat {
    dir: std::path::PathBuf,
    store: Store,
    ids: Vec<u64>,
}

impl Drop for Cat {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn catalog(tag: &str, names: &[&str]) -> Cat {
    let dir = std::env::temp_dir().join(format!("openbf-seats-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::new(dir.clone());
    let ids = names
        .iter()
        .map(|n| {
            store
                .create_quiet(n, core::skill::Difficulty::Normal)
                .unwrap()
                .id()
                .unwrap()
        })
        .collect();
    Cat { dir, store, ids }
}

/// The host (seat 0, `App.profile`) plays on `ids[0]`.
fn env(c: &Cat) -> PartyEnv<'_> {
    PartyEnv {
        store: Some(&c.store),
        host_id: Some(c.ids[0]),
        difficulty: core::skill::Difficulty::Hard,
    }
}

fn focus(p: &Party<u8>, seat: usize) -> Target {
    p.profile(seat).picker().expect("picking").focus
}

/// Pad `pad` moves its picker to `id` and presses A.
fn choose(p: &mut Party<u8>, e: &PartyEnv<'_>, pad: u8, id: u64) -> PartyOutcome {
    let seat = p.owners().route(pad).expect("seated");
    let picker = p.profile(seat).picker().expect("picking");
    let want = picker.names.iter().position(|(k, _)| *k == id).unwrap();
    let mut at = match picker.focus {
        Target::Profile(i) => i,
        _ => picker.names.len(),
    };
    while at != want {
        let arm = if at < want { DOWN } else { UP };
        p.step(&pads(&[(pad, arm)]), e);
        at = match focus(p, seat) {
            Target::Profile(i) => i,
            _ => picker_len(p, seat),
        };
    }
    p.step(&pads(&[(pad, A)]), e)
}

fn picker_len(p: &Party<u8>, seat: usize) -> usize {
    p.profile(seat).picker().unwrap().names.len()
}

fn ready_id(p: &Party<u8>, seat: usize) -> Option<u64> {
    match p.profile(seat) {
        SeatProfile::Ready(profile) => profile.id(),
        _ => None,
    }
}

#[test]
fn players_take_seats_in_the_order_they_join_and_never_move() {
    let mut p = Party::<u8>::default();
    assert_eq!(p.step(&pads(&[(3, A)]), &BARE).step, PartyStep::Stay);
    assert_eq!(
        p.step(&pads(&[(1, START)]), &BARE).step,
        PartyStep::Stay,
        "Start joins too"
    );
    p.step(&pads(&[(2, A)]), &BARE);
    let o = p.owners();
    assert_eq!(
        (o.route(3), o.route(1), o.route(2)),
        (Some(0), Some(1), Some(2))
    );
    assert!(matches!(p.profile(0), SeatProfile::Host));
    // Pressing again changes nothing; a seated pad's A is not a second seat.
    p.step(&pads(&[(2, A), (1, A)]), &BARE);
    assert_eq!(p.count(), 3);
    assert_eq!(p.owners().route(3), Some(0));
}

#[test]
fn a_pad_joining_opens_its_own_picker() {
    let c = catalog("join", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    assert!(matches!(p.profile(0), SeatProfile::Host), "P1 is the host");
    p.step(&pads(&[(2, A)]), &e);
    let pick = p.profile(1).picker().expect("P2 chooses");
    assert!(pick.seat, "no Delete in a seat's picker");
    assert_eq!(pick.taken, vec![c.ids[0]], "the host's profile is greyed");
    assert!(matches!(p.profile(0), SeatProfile::Host));
    // Joining with A does not also pick: P2 is still on the list.
    assert_eq!(p.count(), 2);
    let out = choose(&mut p, &e, 2, c.ids[1]);
    assert_eq!(out.step, PartyStep::Stay);
    assert_eq!(ready_id(&p, 1), Some(c.ids[1]));
    match p.profile(1) {
        SeatProfile::Ready(profile) => {
            assert!(profile.is_seat(), "bound quietly");
            assert_eq!(profile.name, "Bob");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        c.store.list().unwrap().last,
        None,
        "a seat's pick never moves the catalog's last-used"
    );
    // A new profile made on a seat takes the host's difficulty and no Difficulty page.
    p.step(&pads(&[(3, A)]), &e);
    let len = picker_len(&p, 2);
    for _ in 0..len {
        p.step(&pads(&[(3, DOWN)]), &e);
    }
    assert_eq!(focus(&p, 2), Target::Create);
    p.step(&pads(&[(3, A)]), &e);
    assert!(
        matches!(
            &p.profile(2).picker().unwrap().page,
            Page::Name { text, .. } if text == "Player 3"
        ),
        "P3's suggestion is their own number"
    );
    p.step(&pads(&[(3, START)]), &e);
    match p.profile(2) {
        SeatProfile::Ready(profile) => {
            assert_eq!(profile.name, "Player 3");
            assert_eq!(profile.settings.difficulty, core::skill::Difficulty::Hard);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn b_on_the_list_unseats_only_the_presser() {
    let c = catalog("back", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [1, 2, 3, 4] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    p.step(&pads(&[(4, DOWN)]), &e);
    let p4 = focus(&p, 3);
    // P3 (pad 3) leaves; P2 and P4 stay where they are, P4's picker untouched.
    let out = p.step(&pads(&[(3, B)]), &e);
    assert_eq!(out.step, PartyStep::Stay);
    assert!(out.cues.contains(&MenuSound::Exit));
    let o = p.owners();
    assert_eq!(
        (o.route(1), o.route(2), o.route(3), o.route(4)),
        (Some(0), Some(1), None, Some(3))
    );
    assert!(matches!(p.profile(2), SeatProfile::Open));
    assert_eq!(focus(&p, 3), p4);
    assert!(p.profile(1).picker().is_some());
    // B on a name keyboard is that picker's list, not a leave.
    p.step(&pads(&[(2, UP)]), &e);
    assert_eq!(focus(&p, 1), Target::Create);
    p.step(&pads(&[(2, A)]), &e);
    assert!(matches!(
        p.profile(1).picker().unwrap().page,
        Page::Name { .. }
    ));
    p.step(&pads(&[(2, B)]), &e);
    assert!(matches!(p.profile(1).picker().unwrap().page, Page::List));
    assert_eq!(p.owners().route(2), Some(1));
    // B on a Ready card is the picker again.
    choose(&mut p, &e, 2, c.ids[1]);
    assert!(ready_id(&p, 1).is_some());
    p.step(&pads(&[(2, B)]), &e);
    assert_eq!(focus(&p, 1), Target::Profile(1), "on its own profile");
}

/// Integration finding: P1's B on their own list while others sit backs the whole screen
/// out to the main menu, every seat emptied (two presses on P1's pad from the Ready card).
#[test]
fn seat_zeros_back_while_others_sit_leaves_the_screen() {
    let c = catalog("host", &["Ann", "Bob"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    // B on the host card with P2 seated opens P1's picker on the current profile.
    p.step(&pads(&[(1, B)]), &e);
    assert_eq!(focus(&p, 0), Target::Profile(0));
    // B on seat 0's list leaves the screen, P2 unseated with them.
    let out = p.step(&pads(&[(1, B)]), &e);
    assert_eq!(out.step, PartyStep::Leave);
    assert!(out.cues.contains(&MenuSound::Exit));
    assert_eq!(p.count(), 0);
    assert_eq!(p.owners().route(2), None);
}

#[test]
fn seat_zeros_back_alone_empties_the_seat_then_leaves() {
    let c = catalog("host_alone", &["Ann", "Bob"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    // P2 leaves; now seat 0's B empties it, and the next B leaves the screen.
    p.step(&pads(&[(2, B)]), &e);
    assert_eq!(p.count(), 1);
    assert_eq!(p.step(&pads(&[(1, B)]), &e).step, PartyStep::Stay);
    assert_eq!(p.count(), 0);
    assert_eq!(p.step(&pads(&[(1, B)]), &e).step, PartyStep::Leave);
    // Alone, B on the host card empties the seat at once, as before profiles.
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(1, B)]), &e);
    assert_eq!(p.count(), 0);
}

#[test]
fn a_taken_id_is_refused_and_the_hosts_while_seat_zero_picks() {
    let c = catalog("taken", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [1, 2, 3] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    choose(&mut p, &e, 2, c.ids[1]);
    assert_eq!(ready_id(&p, 1), Some(c.ids[1]));
    // P3 cannot take Bob, nor the host's Ann.
    for id in [c.ids[1], c.ids[0]] {
        let out = choose(&mut p, &e, 3, id);
        assert!(out.cues.contains(&MenuSound::Error), "{id}");
        let pick = p.profile(2).picker().expect("still choosing");
        assert_eq!(pick.message.as_deref(), Some(TAKEN));
        assert!(pick.taken.contains(&id));
    }
    // While seat 0 chooses again, the current profile's id still counts as held.
    p.step(&pads(&[(1, WEST)]), &e);
    assert!(p.profile(0).picker().is_some());
    let out = choose(&mut p, &e, 3, c.ids[0]);
    assert!(out.cues.contains(&MenuSound::Error));
    assert!(p.profile(2).picker().is_some());
    // Seat 0 sees Bob greyed but its own Ann free.
    let p1 = p.profile(0).picker().unwrap();
    assert_eq!(p1.taken, vec![c.ids[1]]);
    // A lent profile is held too.
    assert_eq!(p.lend(1).and_then(|x| x.id()), Some(c.ids[1]));
    assert!(matches!(p.profile(1), SeatProfile::Lent(Some(id)) if *id == c.ids[1]));
    assert!(p.held_ids(2, e.host_id).contains(&c.ids[1]));
    assert_eq!(p.guest_ids(), vec![c.ids[1]]);
    // Cy is free.
    choose(&mut p, &e, 3, c.ids[2]);
    assert_eq!(ready_id(&p, 2), Some(c.ids[2]));
}

#[test]
fn continue_waits_for_every_seat() {
    let c = catalog("continue", &["Ann", "Bob"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&enter(), &e);
    assert_eq!(p.owners().keyboard_player(), Some(0), "the keyboard is P1");
    assert_eq!(
        p.step(&enter(), &e).step,
        PartyStep::Stay,
        "alone, Enter waits"
    );
    p.step(&pads(&[(1, A)]), &e);
    assert!(!p.can_start());
    // Start, Enter, Space, a click and A on a Ready card are all refused while P2 chooses.
    let space = keys(START);
    let click = PartyFrame {
        click_continue: true,
        ..pads(&[])
    };
    for f in [pads(&[(1, START)]), enter(), space.clone(), click.clone()] {
        let out = p.step(&f, &e);
        assert_eq!(out.step, PartyStep::Stay);
        assert!(out.cues.contains(&MenuSound::Error));
    }
    assert!(p.profile(1).picker().is_some(), "P2's Start did not pick");
    choose(&mut p, &e, 1, c.ids[1]);
    assert!(p.can_start());
    for f in [pads(&[(1, START)]), pads(&[(1, A)]), enter(), space, click] {
        assert_eq!(p.step(&f, &e).step, PartyStep::Continue);
    }
    // A joining pad's own press does not also continue, and its picker holds the rest.
    assert_eq!(p.step(&pads(&[(3, START)]), &e).step, PartyStep::Stay);
    assert_eq!(p.count(), 3);
    assert_eq!(p.step(&pads(&[(1, START)]), &e).step, PartyStep::Stay);
}

#[test]
fn a_pads_input_moves_only_its_own_picker_and_north_is_not_back() {
    let c = catalog("own", &["Ann", "Bob", "Cy", "Di"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [1, 2, 3] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    let before = focus(&p, 2);
    p.step(&pads(&[(2, DOWN)]), &e);
    p.step(&pads(&[(2, DOWN)]), &e);
    assert_ne!(focus(&p, 1), before);
    assert_eq!(focus(&p, 2), before, "P3's picker did not move");
    // North on the list is nothing; on the name keyboard it is the symbols page.
    let out = p.step(&pads(&[(2, NORTH)]), &e);
    assert_eq!(out.step, PartyStep::Stay);
    assert_eq!(p.owners().route(2), Some(1), "North is not Back");
    assert!(p.profile(1).picker().is_some());
    for _ in 0..3 {
        p.step(&pads(&[(2, UP), (3, UP)]), &e);
    }
    assert_eq!(focus(&p, 1), Target::Create);
    p.step(&pads(&[(2, A)]), &e);
    p.step(&pads(&[(2, NORTH)]), &e);
    assert!(matches!(
        p.profile(1).picker().unwrap().page,
        Page::Name { symbols: true, .. }
    ));
    assert!(matches!(p.profile(2).picker().unwrap().page, Page::List));
}

/// With no catalog, another pad taking lost seat 0 seats the host again (no empty picker
/// it could never leave), and a lost guest seat an unsaved guest.
#[test]
fn another_pad_on_a_lost_seat_without_a_catalog_starts_it_afresh() {
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &BARE);
    p.step(&pads(&[(2, A)]), &BARE);
    let only = |connected: Vec<u8>, presses: &[(u8, PartyPress)]| PartyFrame {
        connected,
        pads: presses.to_vec(),
        ..Default::default()
    };
    p.step(&only(vec![2, 3], &[]), &BARE);
    assert!(p.owners().is_lost(0));
    p.step(&only(vec![2, 3], &[(3, A)]), &BARE);
    assert_eq!(p.owners().route(3), Some(0));
    assert!(matches!(p.profile(0), SeatProfile::Host));
    let out = p.step(&only(vec![2, 3], &[(3, START)]), &BARE);
    assert_eq!(out.step, PartyStep::Continue);
    p.step(&only(vec![3, 4], &[]), &BARE);
    p.step(&only(vec![3, 4], &[(4, A)]), &BARE);
    assert_eq!(p.owners().route(4), Some(1));
    assert!(matches!(p.profile(1), SeatProfile::Ready(g) if g.name == "Player 2"));
}

#[test]
fn only_the_keyboard_seat_types() {
    let c = catalog("type", &["Ann"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&enter(), &e);
    p.step(&pads(&[(2, A)]), &e);
    assert_eq!(p.owners().keyboard_player(), Some(1));
    // Both open their name keyboards (Create is below the one name).
    p.step(&keys(DOWN), &e);
    p.step(&pads(&[(2, DOWN)]), &e);
    p.step(
        &PartyFrame {
            keyboard: A,
            pads: vec![(2, A)],
            ..pads(&[])
        },
        &e,
    );
    assert!(p.keyboard_typing());
    p.step(
        &PartyFrame {
            typed: "Zed".into(),
            ..pads(&[])
        },
        &e,
    );
    let text = |seat: usize| match &p.profile(seat).picker().unwrap().page {
        Page::Name { text, .. } => text.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(text(1), "Zed", "the keyboard seat's own name");
    assert_eq!(
        text(2),
        "Player 3",
        "the pad seat's suggestion (its own number) is untouched"
    );
    // Typing with nobody on the keyboard types nowhere.
    let mut q = Party::<u8>::default();
    q.step(&pads(&[(1, A)]), &e);
    q.step(&pads(&[(2, A)]), &e);
    q.step(&pads(&[(2, DOWN)]), &e);
    q.step(&pads(&[(2, A)]), &e);
    assert!(!q.keyboard_typing());
    q.step(
        &PartyFrame {
            typed: "Zed".into(),
            ..pads(&[])
        },
        &e,
    );
    assert!(matches!(
        &q.profile(1).picker().unwrap().page,
        Page::Name { text, .. } if text == "Player 2"
    ));
    // The pointer reaches the keyboard seat's picker only.
    let before = focus(&q, 1);
    q.step(
        &PartyFrame {
            pointer: Some((1, Target::Cancel, true)),
            ..pads(&[])
        },
        &e,
    );
    assert_eq!(focus(&q, 1), before);
    // Enter accepts the typed name (Space is a letter there), whatever key has the focus.
    p.step(&keys(RIGHT), &e);
    p.step(&enter(), &e);
    assert!(!p.keyboard_typing());
    match p.profile(1) {
        SeatProfile::Ready(profile) => assert_eq!(profile.name, "Zed"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn seat_zeros_pick_changes_the_host_and_nobody_else() {
    let c = catalog("repick", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    choose(&mut p, &e, 2, c.ids[1]);
    p.step(&pads(&[(1, WEST)]), &e);
    let out = choose(&mut p, &e, 1, c.ids[2]);
    assert_eq!(out.step, PartyStep::Stay, "the Players screen stays");
    let host = out.host.expect("the current profile changes");
    assert_eq!(host.name, "Cy");
    assert!(!host.is_seat(), "the host's moves the catalog's last-used");
    assert_eq!(c.store.list().unwrap().last, Some(c.ids[2]));
    assert!(matches!(p.profile(0), SeatProfile::Host));
    assert_eq!(ready_id(&p, 1), Some(c.ids[1]), "P2 is as it was");
    assert_eq!(p.owners().route(2), Some(1));
}

/// Integration finding: a keyboard that only drives the menus continues with Space once
/// every seated pad is Ready, without sitting down itself.
#[test]
fn an_unseated_keyboards_space_continues() {
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &BARE);
    assert_eq!(p.step(&keys(START), &BARE).step, PartyStep::Stay, "alone");
    p.step(&pads(&[(2, A)]), &BARE);
    assert!(p.can_start());
    assert_eq!(p.step(&keys(START), &BARE).step, PartyStep::Continue);
    assert_eq!(
        p.owners().keyboard_player(),
        None,
        "the keyboard did not sit"
    );
}

/// Integration finding: with nobody on the keyboard, Esc backs the whole screen out to the
/// main menu, every seat emptied; an unseated pad's B is nothing while anyone sits.
#[test]
fn an_unbound_esc_with_pad_seats_seated_leaves_the_screen() {
    let c = catalog("esc", &["Ann", "Bob"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    p.step(&pads(&[(2, DOWN)]), &e);
    let before = focus(&p, 1);
    // An unseated pad's B is nothing while anyone sits.
    assert_eq!(p.step(&pads(&[(7, B)]), &e).step, PartyStep::Stay);
    assert_eq!(p.count(), 2);
    assert_eq!(focus(&p, 1), before);
    let out = p.step(&esc(), &e);
    assert_eq!(out.step, PartyStep::Leave);
    assert!(out.cues.contains(&MenuSound::Exit));
    assert_eq!(p.count(), 0);
    // On an empty screen Esc and any pad's B leave.
    let mut q = Party::<u8>::default();
    assert_eq!(q.step(&esc(), &e).step, PartyStep::Leave);
    assert_eq!(q.step(&pads(&[(4, B)]), &e).step, PartyStep::Leave);
    // The keyboard seat's Esc is its own B.
    q.step(&enter(), &e);
    q.step(&esc(), &e);
    assert_eq!(q.count(), 0);
}

/// Finding players-screen-lost-seat-cannot-be-freed: a guest seat whose pad is gone for good
/// is emptied by Select held on another seated pad (or Tab on the keyboard), the lowest such
/// seat only, and nobody is renumbered. Seat 0 (the host) is never emptied this way while
/// others sit; an unseated pad's hold does nothing.
#[test]
fn a_held_select_empties_a_lost_guest_seat_only() {
    let c = catalog("remove", &["Ann", "Bob", "Cy", "Di"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [1, 2, 3, 4] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    for (pad, k) in [(2, 1), (3, 2), (4, 3)] {
        choose(&mut p, &e, pad, c.ids[k]);
    }
    let hold = PartyPress {
        remove: true,
        ..NONE
    };
    let frame = |connected: Vec<u8>, presses: &[(u8, PartyPress)]| PartyFrame {
        connected,
        pads: presses.to_vec(),
        ..Default::default()
    };
    // P3's and P4's pads die.
    p.step(&frame(vec![1, 2], &[]), &e);
    assert!(p.owners().is_lost(2) && p.owners().is_lost(3));
    assert!(p.can_start(), "a lost seat still counts, as before");
    assert!(p.removable(2) && !p.removable(0) && !p.removable(1));
    // An unseated pad's hold is nothing.
    p.step(&frame(vec![1, 2, 9], &[(9, hold)]), &e);
    assert_eq!(p.count(), 4);
    // P2 holds Select: P3's seat (the lowest lost one) empties, nobody else changes.
    let out = p.step(&frame(vec![1, 2], &[(2, hold)]), &e);
    assert!(out.cues.contains(&MenuSound::Exit));
    assert_eq!(out.step, PartyStep::Stay);
    assert!(!p.owners().is_seated(2));
    assert_eq!(p.owners().route(1), Some(0));
    assert_eq!(p.owners().route(2), Some(1));
    assert_eq!(ready_id(&p, 1), Some(c.ids[1]));
    assert!(p.owners().is_lost(3) && ready_id(&p, 3) == Some(c.ids[3]));
    // The free keyboard's Tab hold empties P4's.
    p.step(
        &PartyFrame {
            keyboard: hold,
            ..frame(vec![1, 2], &[])
        },
        &e,
    );
    assert!(!p.owners().is_seated(3));
    assert_eq!(p.count(), 2);
    assert!(p.can_start());
    // P1's pad dies: P2's hold never empties the host's seat.
    p.step(&frame(vec![2], &[]), &e);
    assert!(p.owners().is_lost(0));
    p.step(&frame(vec![2], &[(2, hold)]), &e);
    assert!(p.owners().is_seated(0) && p.count() == 2);
}

/// The hold fires once, after [`REMOVE_HOLD`], and needs letting go to fire again; a tap
/// never fires.
#[test]
fn a_remove_hold_fires_once_per_full_hold() {
    let mut h = RemoveHold::default();
    assert!(!h.step(true, 0.5));
    assert!(!h.step(false, 0.5), "let go early: nothing");
    assert!(!h.step(true, 0.6));
    assert!(h.step(true, 0.5), "a full second held");
    assert!(!h.step(true, 2.0), "once per hold");
    h.step(false, 0.1);
    assert!(!h.step(true, 0.9));
    assert!(h.step(true, 0.2));
}

#[test]
fn a_dropped_pad_changes_only_its_region_and_comes_back_to_its_pick() {
    let c = catalog("drop", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    for pad in [1, 2, 3] {
        p.step(&pads(&[(pad, A)]), &e);
    }
    choose(&mut p, &e, 2, c.ids[1]);
    p.step(&pads(&[(3, DOWN)]), &e);
    let p3 = focus(&p, 2);
    let gone = PartyFrame {
        connected: vec![1, 3],
        ..Default::default()
    };
    p.step(&gone, &e);
    assert!(p.owners().is_lost(1) && p.owners().is_seated(1));
    assert_eq!(
        ready_id(&p, 1),
        Some(c.ids[1]),
        "the pick waits with the seat"
    );
    assert_eq!(focus(&p, 2), p3, "P3 is untouched");
    assert!(matches!(p.profile(0), SeatProfile::Host));
    // The same pad comes back: the seat and its pick as they were.
    p.step(&pads(&[(2, A)]), &e);
    assert_eq!(p.owners().route(2), Some(1));
    assert_eq!(ready_id(&p, 1), Some(c.ids[1]));
    // Another pad takes the waiting seat: it chooses its own profile.
    p.step(&gone, &e);
    p.step(&pads(&[(9, A)]), &e);
    assert_eq!(p.owners().route(9), Some(1));
    assert!(
        p.profile(1).picker().is_some(),
        "nobody plays on Bob's profile"
    );
    assert_eq!(focus(&p, 2), p3);
}

#[test]
fn the_title_picker_refuses_select_and_delete_on_a_held_id() {
    let c = catalog("title", &["Ann", "Bob", "Cy"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    choose(&mut p, &e, 2, c.ids[1]);
    let list = c.store.list().unwrap();
    let mut title = Picker::new(list.names, None);
    title.taken = p.guest_ids();
    assert_eq!(title.taken, vec![c.ids[1]], "P2's, not the host's own");
    let bob = title
        .names
        .iter()
        .position(|(k, _)| *k == c.ids[1])
        .unwrap();
    title.set_focus(Target::Profile(bob));
    assert!(title_refuses(&title, Target::Profile(bob)));
    assert!(title_refuses(&title, Target::Delete));
    title.set_focus(Target::Profile((bob + 1) % 3));
    assert!(!title_refuses(&title, Target::Profile((bob + 1) % 3)));
    assert!(!title_refuses(&title, Target::Delete));
}

#[test]
fn lend_moves_the_one_profile_out_and_back() {
    let c = catalog("lend", &["Ann", "Bob"]);
    let e = env(&c);
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &e);
    p.step(&pads(&[(2, A)]), &e);
    choose(&mut p, &e, 2, c.ids[1]);
    assert_eq!(p.lend(0).map(|x| x.name), None, "the host lends nothing");
    let mut bob = p.lend(1).expect("P2's profile");
    assert!(p.lend(1).is_none(), "moved, not copied");
    assert!(p.can_start(), "a lent seat counts as Ready");
    bob.career.kills = 7;
    p.give_back(1, bob);
    match p.profile(1) {
        SeatProfile::Ready(profile) => assert_eq!(profile.career.kills, 7),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_keyboard_joins_like_a_pad_and_enter_again_moves_nobody() {
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &BARE);
    assert_eq!(p.step(&enter(), &BARE).step, PartyStep::Stay);
    assert_eq!(p.owners().keyboard_player(), Some(1), "the keyboard is P2");
    p.step(&pads(&[(2, A)]), &BARE);
    assert_eq!(p.owners().route(2), Some(2));
    assert_eq!(p.owners().keyboard_player(), Some(1));
    assert_eq!(p.count(), 3);
    // Esc is the keyboard seat's B: P2 leaves, P3 stays P3.
    p.step(&esc(), &BARE);
    assert_eq!((p.count(), p.owners().keyboard_player()), (2, None));
    assert_eq!(p.owners().route(2), Some(2), "P3 stays P3");
}

#[test]
fn seats_from_the_party_keep_its_order() {
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(3, A)]), &BARE);
    p.step(&enter(), &BARE);
    p.step(&pads(&[(5, A)]), &BARE);
    let s = Seats::from_owners(p.owners().clone(), p.count());
    assert_eq!(s.players(), 3);
    assert_eq!(
        (s.pad_of(0), s.keyboard_player(), s.pad_of(2)),
        (Some(3), Some(1), Some(5))
    );
    assert!(!s.is_waiting(1));
    assert_eq!(&s.party_owners(), p.owners());
}

/// Seat `i` empties with the others in place: how a match can hand seats back with a hole.
fn free_seat(p: &mut Party<u8>, i: usize) {
    let mut o = p.owners().clone();
    o.leave(i);
    p.set_owners(o);
}

/// P1 pad, P2 keyboard, P3 pad, P4 pad.
fn four_with_the_keyboard_second() -> Party<u8> {
    let mut p = Party::<u8>::default();
    p.step(&pads(&[(1, A)]), &BARE);
    p.step(&enter(), &BARE);
    p.step(&pads(&[(3, A)]), &BARE);
    p.step(&pads(&[(4, A)]), &BARE);
    let o = p.owners();
    assert_eq!(
        (o.route(1), o.keyboard_player(), o.route(3), o.route(4)),
        (Some(0), Some(1), Some(2), Some(3))
    );
    p
}

#[test]
fn a_free_middle_seat_renumbers_nobody_and_the_next_joiner_takes_it() {
    let mut p = four_with_the_keyboard_second();
    free_seat(&mut p, 1);
    p.step(&pads(&[]), &BARE);
    let o = p.owners();
    assert_eq!(o.keyboard_player(), None);
    assert!(!o.is_seated(1), "P2 is free");
    assert!(matches!(p.profile(1), SeatProfile::Open));
    assert_eq!(
        (o.route(1), o.route(3), o.route(4)),
        (Some(0), Some(2), Some(3))
    );
    // A new pad takes the lowest free seat, P2.
    p.step(&pads(&[(5, A)]), &BARE);
    assert_eq!(p.owners().route(5), Some(1));
    assert_eq!(
        (p.owners().route(3), p.owners().route(4)),
        (Some(2), Some(3))
    );
    // P4's own B empties P4 and moves nobody else.
    p.step(&pads(&[(4, B)]), &BARE);
    let o = p.owners();
    assert_eq!(
        (o.route(1), o.route(5), o.route(3), o.route(4)),
        (Some(0), Some(1), Some(2), None)
    );
    // The keyboard rejoining takes the lowest free seat, P4.
    p.step(&enter(), &BARE);
    assert_eq!(p.owners().keyboard_player(), Some(3));
}

#[test]
fn a_battle_plays_seats_one_three_four_as_local_players_zero_one_two() {
    let mut p = four_with_the_keyboard_second();
    free_seat(&mut p, 1);
    let s = Seats::from_owners(p.owners().clone(), p.count());
    assert_eq!(s.players(), 3);
    assert_eq!(
        (s.pad_of(0), s.pad_of(1), s.pad_of(2)),
        (Some(1), Some(3), Some(4))
    );
    assert_eq!(
        (s.player_of(1), s.player_of(3), s.player_of(4)),
        (Some(0), Some(1), Some(2))
    );
    assert_eq!(s.keyboard_player(), None);
    assert!((0..3).all(|i| !s.is_waiting(i)));
    assert_eq!(
        (s.seat_number(0), s.seat_number(1), s.seat_number(2)),
        (0, 2, 3),
        "each view knows its Players screen number"
    );
}

#[test]
fn back_from_the_battle_the_players_screen_shows_the_same_numbers() {
    let mut p = four_with_the_keyboard_second();
    free_seat(&mut p, 1);
    let before = p.owners().clone();
    let mut s = Seats::from_owners(before.clone(), p.count());
    assert_eq!(s.party_owners(), before);
    // P3's pad drops and comes back under a new id during the battle.
    assert_eq!(s.gone(3), Some(1));
    assert_eq!(s.offer(9), Some(1));
    p.set_owners(s.party_owners());
    let o = p.owners();
    assert_eq!(
        (o.route(1), o.route(9), o.route(4)),
        (Some(0), Some(2), Some(3))
    );
    assert!(!o.is_seated(1), "P2 is still the free seat");
    // A round played with the keyboard on P2 hands it back on P2.
    let k = four_with_the_keyboard_second();
    let s = Seats::from_owners(k.owners().clone(), k.count());
    assert_eq!(&s.party_owners(), k.owners());
}

#[test]
fn the_player_count_is_clamped_to_two_to_four() {
    assert_eq!(Seats::<u8>::new(1, false).players(), 2);
    assert_eq!(Seats::<u8>::new(9, false).players(), 4);
}
