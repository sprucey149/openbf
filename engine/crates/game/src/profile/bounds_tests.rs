//! Profile tests: saved values are held in range when a profile loads.

use super::*;

#[test]
fn loaded_aim_assist_intensity_stays_in_range() {
    for (value, expected) in [("1.5", 1.0), ("-0.1", 0.0), ("0.7", 0.7), ("NaN", 1.0)] {
        let settings: Settings = ron::from_str(&format!("(assist_intensity: {value})")).unwrap();
        assert_eq!(settings.assist_intensity, expected);
    }
}

/// Issue #142: a profile from before the setting reads 1; a value out of
/// range is held to it; a saved value comes back.
#[test]
fn the_pad_look_sensitivity_loads_in_range() {
    let old: Settings = ron::from_str("(assist_intensity: 0.5)").unwrap();
    assert_eq!(old.pad_look_sensitivity, 1.0);
    let high: Settings =
        ron::from_str("(assist_intensity: 0.5, pad_look_sensitivity: 99.0)").unwrap();
    assert_eq!(high.pad_look_sensitivity, 1.5);
    let low: Settings =
        ron::from_str("(assist_intensity: 0.5, pad_look_sensitivity: 0.0)").unwrap();
    assert_eq!(low.pad_look_sensitivity, 0.5);
    let s = Settings {
        pad_look_sensitivity: 0.7,
        ..Default::default()
    };
    let back: Settings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
    assert_eq!(back.pad_look_sensitivity, 0.7);
}

#[test]
fn a_loaded_mouse_sensitivity_stays_on_the_slider() {
    let (lo, hi) = crate::kbm::SENSITIVITY_RANGE;
    for (saved, want) in [
        (2.8, hi),
        (9.0, hi),
        (0.0, lo),
        (-1.0, lo),
        (f32::NAN, 1.0),
        (0.65, 0.65),
    ] {
        let mut p = Profile {
            name: "p".into(),
            settings: Settings {
                mouse_sensitivity: saved,
                ..Default::default()
            },
            ..Default::default()
        };
        p.normalize();
        assert_eq!(p.settings.mouse_sensitivity, want, "saved {saved}");
    }
}

#[test]
fn saved_percentages_are_bounded_before_the_menu_reads_them() {
    let serialized = ron::to_string(&super::Settings::default()).unwrap();
    assert!(serialized.contains("team_size_pct:100,"));
    assert!(serialized.contains("reinforcement_pct:100,"));
    let extreme = serialized
        .replace("team_size_pct:100", "team_size_pct:0")
        .replace("reinforcement_pct:100", "reinforcement_pct:4294967295");
    let loaded: super::Settings = ron::from_str(&extreme).unwrap();
    assert_eq!((loaded.team_size_pct, loaded.reinforcement_pct), (10, 500));
    let high = serialized.replace("team_size_pct:100", "team_size_pct:500");
    let loaded: super::Settings = ron::from_str(&high).unwrap();
    assert_eq!(loaded.team_size_pct, ui::population::MAX_TEAM_PCT);
}
