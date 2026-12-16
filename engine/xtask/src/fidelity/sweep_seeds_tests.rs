//! Ports of the Sweep cases of scripts/tests/test_parity_inputs.py that need
//! no binary: the stdout parser and the completed-run inventory.

use super::{completed_artifacts, parse_stdout};

#[test]
fn parse_stdout_skips_round_detail_lines() {
    // round_to_outcome prints setup / opening / timing detail per map; they are
    // not map rows, indented (current) or in column 0 (older builds).
    let text = "setup bf1_nab1 combatants 20/20 tickets 150/150\nopening bf1_nab1 alive 20/20\n\
                \x20   setup bf1_nab1 combatants 20/20 tickets 150/150\n    opening bf1_nab1 alive 20/20\n\
                bf1_nab1   team 1 wins at tick 25000 stuck_max 3 hash 00\n    mission: x\n\
                timing bf1_nab1 median_us 900 p99_us 2000 max_us 5000\n\
                \x20   timing bf1_nab1 median_us 900 p99_us 2000 max_us 5000\n\
                bf2_pol1   NO OUTCOME in 9000 ticks  tickets 3/4\nsweep: finished 1/2  stuck_max median 3\n";
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("sweep_s1.txt");
    std::fs::write(&f, text).unwrap();
    let rows = parse_stdout(&f).unwrap();
    let mut names: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
    names.sort();
    assert_eq!(names, ["bf1_nab1", "bf2_pol1"]);
    let get = |k: &str| &rows.iter().find(|(n, _)| n == k).unwrap().1;
    assert!(get("bf1_nab1").finished);
    assert_eq!(get("bf1_nab1").tick, Some(25000));
    assert!(!get("bf2_pol1").finished);
}

#[test]
fn flyer_diagnostics_do_not_become_map_results() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    std::fs::write(
        p.join("sweep_s1.txt"),
        "a team 0 wins at tick 123 stuck_max 2 hash 00\nflyers a: boarded 49 took-off 49 airborne 7332 s\n\
         b NO OUTCOME in 9000 ticks stuck_max 3 hash 01\nflyers b: boarded 0 took-off 0 airborne 0 s\n\
         sweep: finished 1/2  stuck_max median 2\n",
    )
    .unwrap();
    std::fs::write(
        p.join("sweep_s1.err"),
        "a done (1/2, 0 s)\nb done (2/2, 0 s)\n",
    )
    .unwrap();
    let names: std::collections::BTreeSet<String> = parse_stdout(&p.join("sweep_s1.txt"))
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(names, ["a", "b"].iter().map(|s| s.to_string()).collect());
    assert_eq!(completed_artifacts(p, 1, &[], false).unwrap().len(), 2);
    // A missing genuine result still fails the selected-map inventory.
    std::fs::write(
        p.join("sweep_s1.txt"),
        "flyers a: boarded 49\nsweep: finished 0/2  stuck_max median 2\n",
    )
    .unwrap();
    assert!(completed_artifacts(p, 1, &[], false).is_err());
}

#[test]
fn default_inventory_and_botq() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    std::fs::write(
        p.join("sweep_s1.txt"),
        "a no outcome stuck_max 2\nsweep: finished 0/1  stuck_max median 2\n",
    )
    .unwrap();
    std::fs::write(p.join("sweep_s1.err"), "a done (1/1, 0 s)\n").unwrap();
    assert_eq!(completed_artifacts(p, 1, &[], false).unwrap().len(), 2);
    assert!(completed_artifacts(p, 1, &[], true).is_err());
    std::fs::create_dir_all(p.join("botq")).unwrap();
    for ext in [".csv", ".ev.csv"] {
        std::fs::write(p.join(format!("botq/a_s1{ext}")), "header\n").unwrap();
    }
    assert_eq!(completed_artifacts(p, 1, &[], true).unwrap().len(), 4);
    std::fs::write(p.join("sweep_s1.err"), "a done (1/2, 0 s)\n").unwrap();
    assert!(completed_artifacts(p, 1, &[], false).is_err());
}
