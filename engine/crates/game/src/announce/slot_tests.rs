use super::*;
use crate::classdb::fnv1a_lowercase as h;
use glam::Vec3;

fn bank(map: &str) -> Option<crate::sounds::SoundLib> {
    let dir = crate::assets::baked_root().join(map);
    if !dir.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: {map} sounds are not baked");
        return None;
    }
    crate::sounds::SoundLib::load(&dir)
}

fn commander() -> Commander {
    Commander::new(
        BattleLines::default(),
        ["rep", "cis"],
        0,
        Vec::new(),
        Vec::new(),
    )
}

/// Finding 5 (re-announcer.md 1.7): on BF2 Kashyyyk the Republic's
/// commander line is on `rep_unit_vo_slow` and a droid's chatter on
/// `cis_unit_vo_slow`, two streams of the battle's one slow slot. A
/// droid line asked while the commander speaks waits for him and starts
/// once his take and the slot's gap are over; nothing else sounds
/// meanwhile.
#[test]
fn chatter_asked_during_a_commander_line_waits_for_it() {
    let Some(mut lib) = bank("bf2_kas2") else {
        return;
    };
    let said = "rep_off_com_report_captured_commandpost";
    let chatter = "cis1_inf_chatter_AcquiredTarget";
    assert_eq!(lib.stream_id(said), Some(h("rep_unit_vo_slow")));
    assert_eq!(lib.stream_id(chatter), Some(h("cis_unit_vo_slow")));
    let mut c = commander();
    c.use_battle_slots("bf2");
    let ears = Vec3::ZERO;
    let _ = c.gate_calls(&mut lib, ears);
    c.say(Line::commander(said));
    let _ = c.gate_calls(&mut lib, ears);
    const DT: f32 = 1.0 / 30.0;
    let mut secs = None;
    c.step_slots(DT, |l| {
        secs = lib.line_secs(l);
        secs
    });
    let secs = secs.expect("the commander line has a take");
    assert_eq!(c.started.len(), 1);
    assert_eq!(c.started[0], (h("global_vo_slow"), Line::commander(said)));
    // The droid's call, through the bank's gates, while he speaks.
    // The slot's clock does not run here: only the bank's (its interval).
    let mut asked = false;
    for _ in 0..6000 {
        c.calls_asked.push(CallAsk {
            unit: 7,
            call: core::sim::Call::Acquired,
            name: Some(chatter.into()),
            pos: Vec3::new(0.0, 0.0, 10.0),
            own: false,
        });
        if c.gate_calls(&mut lib, ears).iter().any(|(_, r)| r.is_ok()) {
            asked = true;
            break;
        }
        lib.tick(DT, ears, &mut Vec::new());
    }
    assert!(asked, "the droid's line passed its gates");
    assert!(c.shots.is_empty(), "a stream line is a slot's");
    let mut t = DT;
    let mut started_at = None;
    while t < secs + 5.0 {
        c.step_slots(DT, |l| lib.line_secs(l));
        t += DT;
        if let Some((slot, l)) = c.started.first() {
            assert_eq!(l.name, chatter);
            assert_eq!(*slot, h("global_vo_slow"), "the same slot");
            started_at = Some(t);
            break;
        }
    }
    let at = started_at.expect("the droid's line starts");
    let free = secs + core::announcer::VOICE_GAP_SECS;
    assert!(
        at >= free - 1e-3 && at <= free + 2.0 * DT,
        "{at} s, the commander's slot is free at {free} s"
    );
}

/// BF1 Naboo: the commander and the unit chatter share `cw_vo`'s slot;
/// the squad talk (`*_tac_vo`) has a slot of its own.
#[test]
fn bf1_commander_and_chatter_share_a_slot_and_squad_talk_has_its_own() {
    let Some(lib) = bank("bf1_nab1") else {
        return;
    };
    let mut c = commander();
    c.use_battle_slots("bf1");
    let slot = |c: &mut Commander, name: &str| {
        let stream = lib.stream_id(name);
        assert!(stream.is_some(), "{name} is a stream line");
        let q: *const VoiceQueue = c.queue_for_stream(stream);
        if std::ptr::eq(q, &c.queue) {
            "main"
        } else {
            "side"
        }
    };
    assert_eq!(slot(&mut c, "rep_off_com_report_us_overwhelmed"), "main");
    assert_eq!(slot(&mut c, "cis_inf_com_chatter_acquired"), "main");
    assert_eq!(slot(&mut c, "rep_inf_com_chatter_tac_follow"), "side");
}
