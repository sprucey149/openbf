use super::*;
use crate::build_stamp::{BuildStamp, SCHEMA as STAMP_SCHEMA};

const FORMATS: &str = r#"{"schema":1,"target":"x86_64-windows","groups":{"tat1":7,"tat2":8,"maps":10,"common":10,"side":7,"dlc":6,"classes":4,"sounds":2,"global-sound":2,"load":2,"beep":2,"catalog":1,"extract-iso":2}}"#;

fn inputs(formats: &str) -> Inputs {
    Inputs {
        games: "bf1 ps2-iso a\nbf2 ps2-iso b".into(),
        donors: "bf2 pc-lvl c".into(),
        dlc: String::new(),
        ffmpeg: "ff".into(),
        missions: "m".into(),
        ..Inputs::from_formats(formats).unwrap()
    }
}

fn bumped(group: &str) -> String {
    let mut v: serde_json::Value = serde_json::from_str(FORMATS).unwrap();
    let n = v["groups"][group].as_u64().unwrap();
    v["groups"][group] = (n + 1).into();
    v.to_string()
}

/// The record a build with `keys` leaves, one file per unit.
fn record_of(keys: &BTreeMap<Unit, Key>) -> Record {
    Record {
        schema: SCHEMA,
        units: keys
            .iter()
            .map(|(u, k)| {
                (
                    u.name().to_owned(),
                    UnitRecord {
                        key: k.key.clone(),
                        fields: k.fields.clone(),
                        files: vec![(format!("{}/f", u.name()), 1)],
                        empty_dirs: vec![],
                    },
                )
            })
            .collect(),
        ties: BTreeSet::new(),
    }
}

fn baked(decisions: &[Decision]) -> Vec<&'static str> {
    decisions
        .iter()
        .filter(|d| d.bake)
        .map(|d| d.unit.name())
        .collect()
}

#[test]
fn keys_are_stable_and_follow_versions_inputs_and_reads() {
    let a = unit_keys(&inputs(FORMATS)).unwrap();
    assert_eq!(a, unit_keys(&inputs(FORMATS)).unwrap());
    assert_eq!(a.len(), Unit::ORDER.len());

    let b = unit_keys(&inputs(&bumped("common"))).unwrap();
    let changed: Vec<&str> = Unit::ORDER
        .iter()
        .filter(|u| a[u].key != b[u].key)
        .map(|u| u.name())
        .collect();
    assert_eq!(changed, ["common", "sound-names", "catalog"]);

    // A new ffmpeg changes the units that encode audio and their readers.
    let mut i = inputs(FORMATS);
    i.ffmpeg = "ff2".into();
    let c = unit_keys(&i).unwrap();
    let changed: Vec<&str> = Unit::ORDER
        .iter()
        .filter(|u| a[u].key != c[u].key)
        .map(|u| u.name())
        .collect();
    assert_eq!(
        changed,
        [
            "common",
            "dlc",
            "sounds",
            "sound-names",
            "global-sound",
            "beep",
            "catalog"
        ]
    );

    // The game files reach every unit; the DLC folder only dlc and its readers.
    let mut i = inputs(FORMATS);
    i.games = "bf2 ps2-iso other".into();
    let d = unit_keys(&i).unwrap();
    assert!(Unit::ORDER.iter().all(|u| a[u].key != d[u].key));
    let mut i = inputs(FORMATS);
    i.dlc = "dlc".into();
    let e = unit_keys(&i).unwrap();
    let changed: Vec<&str> = Unit::ORDER
        .iter()
        .filter(|u| a[u].key != e[u].key)
        .map(|u| u.name())
        .collect();
    assert_eq!(changed, ["dlc", "sound-names", "catalog"]);

    // The mission files reach common alone (and its readers).
    let mut i = inputs(FORMATS);
    i.missions = "m2".into();
    let f = unit_keys(&i).unwrap();
    assert_ne!(a[&Unit::Common].key, f[&Unit::Common].key);
    assert_eq!(a[&Unit::Maps].key, f[&Unit::Maps].key);
}

#[test]
fn keys_need_every_group_version() {
    let mut v: serde_json::Value = serde_json::from_str(FORMATS).unwrap();
    v["groups"].as_object_mut().unwrap().remove("maps");
    assert!(unit_keys(&inputs(&v.to_string())).is_err());
    assert!(Inputs::from_formats("not json").is_err());
}

#[test]
fn nothing_changed_bakes_nothing() {
    let keys = unit_keys(&inputs(FORMATS)).unwrap();
    let last = record_of(&keys);
    let d = decide(&keys, Some(&last), &BTreeSet::new());
    assert!(baked(&d).is_empty());
    let (label, lines) = summary(&d);
    assert_eq!(label, "baking game assets: 0 to bake, 14 reused");
    assert_eq!(lines.len(), 1);
}

#[test]
fn one_bumped_group_bakes_it_and_its_readers_only() {
    let old = unit_keys(&inputs(FORMATS)).unwrap();
    let last = record_of(&old);

    let new = unit_keys(&inputs(&bumped("common"))).unwrap();
    let d = decide(&new, Some(&last), &BTreeSet::new());
    assert_eq!(baked(&d), ["common", "sound-names", "catalog"]);
    assert_eq!(d[2].why, "version 10 -> 11");
    let (label, lines) = summary(&d);
    assert_eq!(label, "baking game assets: 3 to bake, 11 reused");
    assert!(lines[1].starts_with("Baking: common (version 10 -> 11)"));

    let new = unit_keys(&inputs(&bumped("side"))).unwrap();
    let d = decide(&new, Some(&last), &BTreeSet::new());
    assert_eq!(baked(&d), ["side", "dlc", "sound-names", "catalog"]);

    let new = unit_keys(&inputs(&bumped("maps"))).unwrap();
    let d = decide(&new, Some(&last), &BTreeSet::new());
    assert_eq!(baked(&d), ["maps", "check-foliage", "catalog"]);
}

#[test]
fn ties_missing_files_and_no_record_bake_more() {
    let old = unit_keys(&inputs(FORMATS)).unwrap();
    let mut last = record_of(&old);
    last.ties.insert(("load".into(), "tat1".into()));
    let new = unit_keys(&inputs(&bumped("tat1"))).unwrap();
    let d = decide(&new, Some(&last), &BTreeSet::new());
    assert_eq!(baked(&d), ["tat1", "load", "check-foliage", "catalog"]);
    assert_eq!(d[9].why, "shares files with tat1");

    let unusable = BTreeSet::from([Unit::Beep]);
    let d = decide(&old, Some(&record_of(&old)), &unusable);
    assert_eq!(baked(&d), ["beep", "catalog"]);

    let d = decide(&old, None, &BTreeSet::new());
    assert_eq!(baked(&d).len(), Unit::ORDER.len());
    let (_, lines) = summary(&d);
    assert_eq!(
        lines,
        ["Baking every group (no record of the last build's groups)"]
    );
}

fn stamp(groups: Option<String>) -> BuildStamp {
    BuildStamp {
        schema: STAMP_SCHEMA,
        launcher_version: "0.2.0".into(),
        engine_sha256: "e".into(),
        data_key: "k".into(),
        bake_formats: "{}".into(),
        bake_groups: groups,
    }
}

#[test]
fn record_is_trusted_only_beside_a_stamp_that_names_it() {
    let dir = std::env::temp_dir().join(format!("openbf_bake_record_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let game = dir.join("openbf");
    let keys = unit_keys(&inputs(FORMATS)).unwrap();
    let record = record_of(&keys);
    let digest = record.save(&game).unwrap();

    // Interrupted build: the stamp was removed before the swap.
    assert_eq!(Record::load_trusted(&game), None);
    // A v0.2.0 stamp names no record: bake in full once.
    stamp(None).save(&game).unwrap();
    assert_eq!(Record::load_trusted(&game), None);
    // Named: trusted.
    stamp(Some(digest.clone())).save(&game).unwrap();
    assert_eq!(Record::load_trusted(&game), Some(record.clone()));
    // A stamp written by an older launcher reads the new field away safely.
    let text = std::fs::read_to_string(crate::build_stamp::stamp_path(&game)).unwrap();
    assert!(text.contains("bake_groups"));
    // A record changed after the stamp: not trusted.
    let mut other = record.clone();
    other.ties.insert(("a".into(), "b".into()));
    other.save(&game).unwrap();
    assert_eq!(Record::load_trusted(&game), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn old_stamp_without_groups_still_loads() {
    let dir = std::env::temp_dir().join(format!("openbf_bake_oldstamp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let game = dir.join("openbf");
    std::fs::write(
        crate::build_stamp::stamp_path(&game),
        r#"{"schema":1,"launcher_version":"0.2.0","engine_sha256":"e","data_key":"k","bake_formats":"{}"}"#,
    )
    .unwrap();
    assert_eq!(BuildStamp::load(&game), Some(stamp(None)));
    let _ = std::fs::remove_dir_all(&dir);
}
