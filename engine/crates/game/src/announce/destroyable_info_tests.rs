use super::*;

const SEC: u64 = core::TICK_HZ as u64;

/// Two destroyable posts of the Alliance (team 1) that name the same lines, as the
/// techno unions do, and a capture post; the listener on `listener`'s team.
fn commander(listener: usize) -> Commander {
    let all = faction_index("all").unwrap();
    let imp = faction_index("imp").unwrap();
    let mut gen = PostLines::default();
    gen.set(all, all, PostEvent::Info, "all_alldefend_shieldgenerator");
    gen.set(imp, all, PostEvent::Info, "imp_impdestroy_shieldgenerator");
    gen.set(all, all, PostEvent::Lost, "all_alllost_shieldgenerator");
    gen.set(
        imp,
        all,
        PostEvent::Lost,
        "imp_impdestroyed_shieldgenerator",
    );
    let posts = vec![PostLines::default(), gen.clone(), gen];
    let mut c = Commander::new(
        BattleLines::default(),
        ["imp", "all"],
        listener,
        posts,
        vec![Some(0), Some(1), Some(1)],
    );
    c.set_destroyable(1, false);
    c.set_destroyable(2, false);
    c.announcer.player_spawned();
    c
}

fn names(l: &[Line]) -> Vec<&str> {
    l.iter().map(|l| l.name.as_str()).collect()
}

const OWNERS: [Option<u8>; 3] = [Some(0), Some(1), Some(1)];

#[test]
fn destroyable_info_is_asked_for_the_owner_while_the_post_stands() {
    let mut def = commander(1);
    let mut att = commander(0);
    let up = [false; 3];
    assert_eq!(
        names(&def.observe_posts(&up, &OWNERS, 1)),
        ["all_alldefend_shieldgenerator"]
    );
    assert_eq!(
        names(&att.observe_posts(&up, &OWNERS, 1)),
        ["imp_impdestroy_shieldgenerator"]
    );
}

#[test]
fn destroyable_info_is_gated_to_one_line_every_90_s_per_shared_name() {
    let mut c = commander(1);
    let up = [false; 3];
    let mut asked = Vec::new();
    for t in 1..=200 * SEC {
        for l in c.observe_posts(&up, &OWNERS, t) {
            asked.push((t, l.name));
        }
        // The line plays at once.
        c.queue.step(core::TICK_DT, |_| Some(3.0));
    }
    let ticks: Vec<u64> = asked.iter().map(|(t, _)| *t).collect();
    assert_eq!(ticks, [1, 1 + 90 * SEC, 1 + 180 * SEC], "{asked:?}");
}

#[test]
fn destroyable_info_reads_the_lines_own_interval() {
    let mut c = commander(1);
    c.info_locks
        .push(("all_alldefend_shieldgenerator".into(), 30.0));
    let up = [false; 3];
    let mut n = 0;
    for t in 1..=61 * SEC {
        n += c.observe_posts(&up, &OWNERS, t).len();
        c.queue.step(core::TICK_DT, |_| Some(1.0));
    }
    assert_eq!(n, 3);
}

#[test]
fn destroyable_info_stops_on_the_kill_lost_is_asked_and_info_resumes_after_a_rebuild() {
    let mut c = commander(0);
    let up = [false; 3];
    assert_eq!(c.observe_posts(&up, &OWNERS, 1).len(), 1);
    c.queue.step(core::TICK_DT, |_| Some(1.0));
    // Both posts fall on one tick: one Lost line (the same name).
    let down = [false, true, true];
    assert_eq!(
        names(&c.observe_posts(&down, &OWNERS, 2)),
        ["imp_impdestroyed_shieldgenerator"]
    );
    c.queue.step(core::TICK_DT, |_| Some(1.0));
    for t in 3..=200 * SEC {
        assert!(
            c.observe_posts(&down, &OWNERS, t).is_empty(),
            "silent while down"
        );
        c.queue.step(core::TICK_DT, |_| Some(1.0));
    }
    // Rebuilt: Info again (its 90 s are long over).
    let t = 200 * SEC + 1;
    assert_eq!(
        names(&c.observe_posts(&[false, true, false], &OWNERS, t)),
        ["imp_impdestroy_shieldgenerator"]
    );
}

#[test]
fn a_capture_post_and_a_muted_script_say_nothing() {
    let mut c = commander(1);
    c.enable_post_vo(false);
    assert!(c.observe_posts(&[false; 3], &OWNERS, 1).is_empty());
    let mut plain = Commander::new(
        BattleLines::default(),
        ["imp", "all"],
        1,
        vec![PostLines::default()],
        vec![Some(1)],
    );
    plain.announcer.player_spawned();
    assert!(plain.observe_posts(&[true], &[Some(1)], 1).is_empty());
}
