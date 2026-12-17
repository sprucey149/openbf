use super::*;

fn voice() -> VoiceDef {
    VoiceDef {
        out_of_bounds: vec![(2, "Allleaving".into()), (1, "Impleaving".into())],
        ..Default::default()
    }
}

#[test]
fn the_leaving_line_is_the_one_the_script_gives_the_listeners_army() {
    let v = voice();
    let line = |f, l| leaving_line(&v, ["imp", "all"], f, l);
    assert_eq!(line(["imp", "all"], 0).as_deref(), Some("Impleaving"));
    assert_eq!(line(["imp", "all"], 1).as_deref(), Some("Allleaving"));
    // The shell can seat the armies either way round.
    assert_eq!(line(["all", "imp"], 0).as_deref(), Some("Allleaving"));
    // An army the mission lacks takes its slot's, in its commander's name.
    assert_eq!(line(["rep", "all"], 0).as_deref(), Some("repleaving"));
}

/// One second of sim ticks.
const SEC: u64 = core::TICK_HZ as u64;

#[test]
fn the_line_is_asked_once_an_excursion() {
    let lines = BattleLines::default();
    let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
    assert_eq!(
        c.leaving_now(true, 0, 0),
        None,
        "a side with no line (a native one)"
    );
    c.leaving_now(false, 0, 1);
    c.leaving_lines[0] = Some("Impleaving".into());
    let said = [true, true, true, false, false]
        .into_iter()
        .zip(2..)
        .map(|(now, t)| c.leaving_now(now, 0, t).is_some())
        .collect::<Vec<_>>();
    assert_eq!(said, [true, false, false, false, false]);
    c.queue.step(0.0, |_| Some(1.0));
    assert!(
        c.leaving_now(true, 0, 2 + 10 * SEC).is_some(),
        "the next excursion, 10 s on"
    );
    assert_eq!(c.leaving_now(false, 0, 3 + 10 * SEC), None);
}

/// A soldier on foot runs out of the battlefield: his own countdown starts the line,
/// once, however long he stays out.
#[test]
fn an_on_foot_excursion_asks_the_line_once() {
    let mut sim = Sim::empty(1);
    let p = sim
        .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
        .unwrap();
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    assert!(sim.units[p.index as usize].mount.is_none(), "on foot");
    assert_eq!(c.leaving(&sim, p), None, "inside");
    let mut asked = 0;
    for t in 1..=6 * SEC {
        sim.tick = t;
        sim.units[p.index as usize].leaving = Some(6.5 - t as f32 / SEC as f32);
        asked += usize::from(c.leaving(&sim, p).is_some());
    }
    assert_eq!(asked, 1);
    assert!(c.queue.waiting("Impleaving"));
}

/// Out, back in and out again inside the line's 10 s: nothing more is asked, even once
/// the first ask has played. After 10 s a new excursion asks again.
#[test]
fn re_crossing_within_ten_seconds_asks_nothing_and_after_ten_asks_again() {
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    assert!(c.leaving_now(true, 0, 100).is_some());
    c.queue.step(0.0, |_| Some(1.0));
    assert!(!c.queue.waiting("Impleaving"), "it has started");
    c.leaving_now(false, 0, 100 + SEC);
    assert_eq!(c.leaving_now(true, 0, 100 + 2 * SEC), None, "2 s on");
    c.leaving_now(false, 0, 100 + 3 * SEC);
    assert_eq!(
        c.leaving_now(true, 0, 100 + 10 * SEC - 1),
        None,
        "a tick short of 10 s"
    );
    c.leaving_now(false, 0, 100 + 10 * SEC);
    assert!(
        c.leaving_now(true, 0, 100 + 10 * SEC + 1).is_some(),
        "past 10 s"
    );
}

/// The lock counts from the line's play, not its ask: a line that waits behind
/// another starts its 10 s when it plays.
#[test]
fn the_lock_counts_from_the_play() {
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    assert!(c.leaving_now(true, 0, 0).is_some());
    // It waits 3 s behind another line, then plays.
    let started = c.queue.step(0.0, |_| Some(1.0)).unwrap();
    c.leaving_played(&started.name, 3 * SEC);
    c.leaving_now(false, 0, 4 * SEC);
    assert_eq!(c.leaving_now(true, 0, 11 * SEC), None, "8 s after its play");
    c.leaving_now(false, 0, 12 * SEC);
    assert!(
        c.leaving_now(true, 0, 13 * SEC + 1).is_some(),
        "past 10 s from the play"
    );
}

/// An excursion that starts inside the lock asks nothing, and nothing later while it
/// lasts, even past the lock: the original asks only when the countdown starts.
#[test]
fn an_excursion_starting_inside_the_lock_stays_silent() {
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    assert!(c.leaving_now(true, 0, 0).is_some());
    c.queue.step(0.0, |_| Some(1.0));
    c.leaving_now(false, 0, SEC);
    let said = (2 * SEC..=20 * SEC).filter(|&t| c.leaving_now(true, 0, t).is_some());
    assert_eq!(said.count(), 0);
}

/// The invincibility cheat: a spared player's countdown runs below 0 and starts again
/// (`Sim::tick_boundary`); each restart is a new excursion, asked again once the line's
/// 10 s from its last play are over. BF2: asked at 0, not at 6.5 s, again at 13 s.
#[test]
fn a_spared_players_restarting_countdown_asks_again_after_the_lock() {
    let mut sim = Sim::empty(1);
    let p = sim
        .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
        .unwrap();
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    let period = 196;
    let mut asked = Vec::new();
    for t in 1..=3 * period {
        sim.tick = t;
        // 6.5 s less each update, below 0 on the period's last update, then full again.
        let k = (t - 1) % period + 1;
        sim.units[p.index as usize].leaving = Some(6.5 - k as f32 / SEC as f32);
        if c.leaving(&sim, p).is_some() {
            asked.push(t);
            if let Some(l) = c.queue.step(0.0, |_| Some(1.0)) {
                c.leaving_played(&l.name, t);
            }
            c.queue.step(10.0, |_| None);
        }
    }
    assert_eq!(asked, [1, 2 * period + 1]);
}

/// The bank's `PlayInterval` for the line sets the lock when it gives one.
#[test]
fn the_lock_is_the_lines_own_interval() {
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.leaving_lines[0] = Some("Impleaving".into());
    c.leaving_lock_secs[0] = 4.0;
    assert!(c.leaving_now(true, 0, 0).is_some());
    c.queue.step(0.0, |_| Some(1.0));
    c.leaving_now(false, 0, 1);
    assert_eq!(c.leaving_now(true, 0, 4 * SEC - 1), None);
    c.leaving_now(false, 0, 4 * SEC);
    assert!(c.leaving_now(true, 0, 4 * SEC + 1).is_some());
}

#[test]
fn crossing_the_edge_again_and_again_queues_the_line_once() {
    let lines = BattleLines::default();
    let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
    c.leaving_lines[0] = Some("Impleaving".into());
    let said = [true, false, true, false, true].map(|now| c.leaving_now(now, 0, 0).is_some());
    assert_eq!(said, [true, false, false, false, false]);
    // It has started and its lock has run out, so the next crossing may say it again.
    c.queue.step(0.0, |_| Some(1.0));
    c.leaving_now(false, 0, 10 * SEC);
    assert!(c.leaving_now(true, 0, 10 * SEC).is_some());
}

/// Issue #194 B12: the voice's followed unit changes (splitscreen's first awake player, or
/// a respawn): the new one starts with no excursion, and his team's line is said.
#[test]
fn a_new_followed_unit_starts_its_own_excursion() {
    let lines = BattleLines::default();
    let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
    c.leaving_lines = [Some("Impleaving".into()), Some("Allleaving".into())];
    let p1 = UnitHandle { index: 1, gen: 0 };
    let p2 = UnitHandle { index: 2, gen: 0 };
    c.follow_leaving(p1);
    assert_eq!(
        c.leaving_now(true, 0, 0).map(|l| l.name),
        Some("Impleaving".into())
    );
    // P1 drops mid-excursion; P2, outside on the other side, leads: his line, not swallowed.
    c.follow_leaving(p2);
    assert_eq!(
        c.leaving_now(true, 1, 0).map(|l| l.name),
        Some("Allleaving".into())
    );
    // Back to P1, still outside once his line's 10 s lock is over: no stale edge from
    // P2's excursion either way.
    c.queue.step(0.0, |_| Some(1.0));
    c.follow_leaving(p1);
    assert!(c.leaving_now(true, 0, 10 * SEC).is_some());
    assert_eq!(
        c.leaving_now(true, 0, 10 * SEC + 1),
        None,
        "once an excursion"
    );
}

/// OURS: a script with no line for an army's team gets `<faction>leaving`; a native
/// side has no commander and stays silent.
#[test]
fn a_script_with_no_line_fills_an_army_and_leaves_natives_silent() {
    let v = VoiceDef::default();
    let line = |m, f, l| leaving_line(&v, m, f, l);
    assert_eq!(
        line(["imp", "all"], ["imp", "all"], 0).as_deref(),
        Some("impleaving")
    );
    assert_eq!(
        line(["imp", "all"], ["rep", "all"], 0).as_deref(),
        Some("repleaving")
    );
    // bf1_rhn1_con_cw sets none for either army.
    assert_eq!(
        line(["rep", "cis"], ["rep", "cis"], 1).as_deref(),
        Some("cisleaving")
    );
    // bf1_nab2_hunt: the CIS army is filled, the Gungans stay silent.
    assert_eq!(
        line(["cis", "gar"], ["cis", "gar"], 0).as_deref(),
        Some("cisleaving")
    );
    assert_eq!(line(["cis", "gar"], ["cis", "gar"], 1), None);
    for native in ["tusken", "jawa", "ewok", "gungan"] {
        assert_eq!(line(["imp", native], ["imp", native], 1), None, "{native}");
    }
    // A script line for one team fills only the other army.
    let one = VoiceDef {
        out_of_bounds: vec![(1, "Impleaving".into())],
        ..Default::default()
    };
    let line = |l| leaving_line(&one, ["imp", "all"], ["imp", "all"], l);
    assert_eq!(line(0).as_deref(), Some("Impleaving"));
    assert_eq!(line(1).as_deref(), Some("allleaving"));
}
