//! Port of scripts/tests/test_hunt_sides.py.
//! Hunt sides: alive counts above floor, extra alive, pools and skill bounds.

use crate::tables::{
    hunt_alive_extra, hunt_alive_ok, hunt_alive_rows, hunt_alive_with_extra, hunt_extra_ok,
    hunt_skill_ok, hunt_targets_ok, hunt_units_ok, HUNT_ALIVE_DEFAULT, HUNT_ALIVE_EXTRA,
    HUNT_ALIVE_FLOOR, HUNT_ALIVE_KEYS, HUNT_EXTRA_MAX, HUNT_POINT_TARGETS, HUNT_SKILL_FLOOR,
    HUNT_SKILL_PCT,
};
use std::collections::BTreeSet;

#[test]
fn unlisted_hunt_plays_the_default_on_every_tier() {
    assert_eq!(
        hunt_alive_rows("unlisted_hunt_map"),
        [(HUNT_ALIVE_DEFAULT, HUNT_ALIVE_DEFAULT); 4]
    );
}

#[test]
fn extra_alive_adds_on_top_of_the_side_count() {
    let base = [(24, 24), (24, 24), (32, 32), (32, 32)];
    let extra = [(0, 1), (0, 2), (2, 0), (0, 0)];
    assert_eq!(
        hunt_alive_with_extra(base, extra),
        [(24, 25), (24, 26), (34, 32), (32, 32)]
    );
    // The generator adds the table's extra rows; each one stays in bounds.
    for &(key, rows) in HUNT_ALIVE_EXTRA {
        assert!(hunt_extra_ok(&rows), "{key}");
    }
    for &key in HUNT_ALIVE_KEYS {
        assert_eq!(
            hunt_alive_rows(key),
            hunt_alive_with_extra([(32, 32); 4], hunt_alive_extra(key)),
            "{key}"
        );
    }
}

#[test]
fn every_tier_keeps_both_sides_at_or_above_the_floor() {
    let floor = HUNT_ALIVE_FLOOR;
    assert_eq!(floor, 8);
    assert!(hunt_alive_ok(&[(floor, 40); 4]));
    assert!(!hunt_alive_ok(&[
        (floor - 1, 40),
        (floor, floor),
        (floor, floor),
        (floor, floor),
    ]));
    // Above the disc's units is allowed: no ceiling.
    assert!(hunt_alive_ok(&[(64, 64); 4]));
    assert!(!hunt_alive_ok(&[(16, 16); 3]));
}

#[test]
fn extra_skill_and_pool_bounds() {
    let top = HUNT_EXTRA_MAX;
    assert!(hunt_extra_ok(&[(0, top); 4]));
    assert!(!hunt_extra_ok(&[(0, top + 1); 4]));
    assert!(!hunt_extra_ok(&[(-1, 0); 4]));
    assert!(hunt_skill_ok(&[(100, 30); 4]));
    assert!(!hunt_skill_ok(&[(101, 100); 4]));
    let rows = [(16, 16), (16, 18), (24, 16), (16, 16)];
    assert!(hunt_units_ok((24, 18), &rows));
    assert!(!hunt_units_ok((23, 40), &rows));
}

#[test]
fn generator_refuses_a_skill_below_30_percent() {
    assert_eq!(HUNT_SKILL_FLOOR, 30);
    assert!(!hunt_skill_ok(&[
        (29, 100),
        (100, 100),
        (100, 100),
        (100, 100),
    ]));
    assert!(!hunt_skill_ok(&[(100, 1); 4]));
    for &(key, rows) in HUNT_SKILL_PCT {
        assert!(hunt_skill_ok(&rows), "{key}");
    }
}

#[test]
fn rejected_low_caps_are_gone() {
    let mut keys = BTreeSet::new();
    for &(key, rows) in HUNT_POINT_TARGETS {
        assert!(hunt_targets_ok(&rows), "{key}");
        keys.insert(key);
    }
    for &key in HUNT_ALIVE_KEYS {
        keys.insert(key);
    }
    for key in keys {
        assert!(hunt_alive_ok(&hunt_alive_rows(key)), "{key}");
    }
}
