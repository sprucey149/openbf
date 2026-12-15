use super::*;
use crate::pipeline::bake_units::{Fields, SCHEMA};

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("openbf_reuse_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// One unit's files: (path, bytes).
type Files<'a> = &'a [(&'a str, &'a [u8])];

fn key(name: &str) -> Key {
    Key {
        key: format!("k-{name}"),
        fields: Fields::new(),
    }
}

fn keys() -> BTreeMap<Unit, Key> {
    Unit::ORDER.iter().map(|u| (*u, key(u.name()))).collect()
}

fn decisions(baking: &[Unit]) -> Vec<Decision> {
    Unit::ORDER
        .iter()
        .map(|u| Decision {
            unit: *u,
            bake: baking.contains(u),
            why: String::new(),
        })
        .collect()
}

#[test]
fn diff_sees_new_changed_and_removed_files() {
    let dir = scratch("diff");
    put(&dir, "tat1/manifest.ron", b"a");
    put(&dir, "tat1/old.ron", b"a");
    let before = snapshot(&dir).unwrap();
    put(&dir, "tat1/manifest.ron", b"bb");
    put(&dir, "tat1/load/load.ron", b"c");
    std::fs::remove_file(dir.join("tat1/old.ron")).unwrap();
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    let t = diff(&before, &snapshot(&dir).unwrap());
    assert_eq!(
        t.written,
        BTreeSet::from([
            "tat1/load/load.ron".to_owned(),
            "tat1/manifest.ron".to_owned()
        ])
    );
    assert_eq!(t.deleted, BTreeSet::from(["tat1/old.ron".to_owned()]));
    assert_eq!(
        t.new_dirs,
        BTreeSet::from(["empty".to_owned(), "tat1/load".to_owned()])
    );
    assert_eq!(snapshot(&dir.join("none")).unwrap(), Snapshot::new());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A full build: every unit's files and ties, then a pak of them; the reused
/// units come back byte for byte, texture packs' stock originals included.
#[test]
fn reused_units_round_trip_through_the_archive() {
    let dir = scratch("pak");
    let baked = dir.join("assets_baked");
    let mut touches = BTreeMap::new();
    let mut before = snapshot(&baked).unwrap();
    let writes: &[(Unit, Files)] = &[
        (Unit::Tat1, &[("tat1/manifest.ron", b"tat1 map")]),
        (
            Unit::Common,
            &[
                ("common_bf2/common.ron", b"common"),
                ("common_bf2/t.ktx2", b"stock tex"),
            ],
        ),
        (Unit::Sounds, &[("tat1/sounds/sounds.ron", b"bank")]),
        (Unit::Load, &[("tat1/load/load.ron", b"load")]),
    ];
    for (unit, files) in writes {
        for (rel, bytes) in *files {
            put(&baked, rel, bytes);
        }
        if *unit == Unit::Common {
            std::fs::create_dir_all(baked.join("galactic")).unwrap();
        }
        let after = snapshot(&baked).unwrap();
        touches.insert(*unit, diff(&before, &after));
        before = after;
    }
    let all: Vec<Unit> = touches.keys().copied().collect();
    let record = build_record(&keys(), &decisions(&all), None, &touches, &before).unwrap();
    assert!(record.ties.is_empty());
    assert_eq!(
        record.units["tat1"].files,
        [("tat1/manifest.ron".to_owned(), 8)]
    );
    assert_eq!(record.units["common"].empty_dirs, ["galactic"]);

    // Pack it, with a texture pack that replaced common_bf2/t.ktx2.
    let stock = dir.join("visual_stock");
    put(&stock, "assets_baked/common_bf2/t.ktx2", b"stock tex");
    let packed = dir.join("packed_baked");
    put(&packed, "common_bf2/t.ktx2", b"PACK TEXTURE");
    for rel in [
        "tat1/manifest.ron",
        "common_bf2/common.ron",
        "tat1/sounds/sounds.ron",
        "tat1/load/load.ron",
    ] {
        put(&packed, rel, &std::fs::read(baked.join(rel)).unwrap());
    }
    let mut entries = pak::collect(&packed, "assets_baked").unwrap();
    entries.extend(pak::collect(&stock, "visual_stock").unwrap());
    entries.sort();
    let exe = dir.join("stub");
    std::fs::write(&exe, b"exe").unwrap();
    let game = dir.join("openbf");
    pak::write_pack_at(&exe, &game, &dir.join(pak::PAK_NAME), &entries, 0).unwrap();
    let archive = Source::Pak(pak::find_archive(&game).unwrap());

    let names = archive.names().unwrap();
    assert!(unusable_units(&record, &names).is_empty());
    let out = dir.join("restored");
    let n = restore(
        &archive,
        &record,
        &[Unit::Common, Unit::Load],
        &out,
        &|| false,
    )
    .unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        std::fs::read(out.join("common_bf2/t.ktx2")).unwrap(),
        b"stock tex"
    );
    assert_eq!(
        std::fs::read(out.join("common_bf2/common.ron")).unwrap(),
        b"common"
    );
    assert_eq!(
        std::fs::read(out.join("tat1/load/load.ron")).unwrap(),
        b"load"
    );
    assert!(out.join("galactic").is_dir());
    assert!(!out.join("tat1/manifest.ron").exists());

    // Bake only reuses from the kept tree the same way.
    let kept = Source::Tree(baked.clone());
    assert!(unusable_units(&record, &kept.names().unwrap()).is_empty());
    let from_tree = dir.join("from_tree");
    let n = restore(
        &kept,
        &record,
        &[Unit::Common, Unit::Load],
        &from_tree,
        &|| false,
    )
    .unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        std::fs::read(from_tree.join("tat1/load/load.ron")).unwrap(),
        b"load"
    );
    assert!(from_tree.join("galactic").is_dir());

    // A size that does not match the record fails, and a missing entry
    // makes its unit unusable.
    let mut bad = record.clone();
    bad.units.get_mut("load").unwrap().files[0].1 = 99;
    assert!(restore(&archive, &bad, &[Unit::Load], &dir.join("r2"), &|| false).is_err());
    let mut gone = record.clone();
    gone.units
        .get_mut("tat1")
        .unwrap()
        .files
        .push(("tat1/none".into(), 1));
    gone.units
        .get_mut("load")
        .unwrap()
        .files
        .push(("../escape".into(), 1));
    assert_eq!(
        unusable_units(&gone, &names),
        BTreeSet::from([Unit::Tat1, Unit::Load])
    );
    assert!(
        restore(&archive, &record, &[Unit::Common], &dir.join("r3"), &|| {
            true
        })
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn touch(written: &[&str]) -> Touch {
    Touch {
        written: written.iter().map(|s| s.to_string()).collect(),
        ..Touch::default()
    }
}

#[test]
fn shared_files_tie_units_and_a_touched_reused_file_forces_a_full_bake() {
    let tree: Snapshot = [
        ("tat1/manifest.ron".to_owned(), Some((5, 1))),
        ("tat1/load/load.ron".to_owned(), Some((4, 1))),
    ]
    .into_iter()
    .collect();
    let touches = BTreeMap::from([
        (Unit::Tat1, touch(&["tat1/manifest.ron"])),
        (
            Unit::Load,
            touch(&["tat1/manifest.ron", "tat1/load/load.ron"]),
        ),
    ]);
    let all = decisions(&[Unit::Tat1, Unit::Load]);
    let first = build_record(&keys(), &all, None, &touches, &tree).unwrap();
    assert_eq!(
        first.ties,
        BTreeSet::from([("tat1".to_owned(), "load".to_owned())])
    );
    assert_eq!(first.units["load"].files.len(), 2);

    // tat1 reused, load baked and rewrote tat1's file: not sound.
    let touches = BTreeMap::from([(Unit::Load, touch(&["tat1/manifest.ron"]))]);
    let d = decisions(&[Unit::Load]);
    assert_eq!(
        build_record(&keys(), &d, Some(&first), &touches, &tree),
        Err(Conflict {
            baked: Unit::Load,
            reused: Unit::Tat1
        })
    );

    // Both reused: the record and its tie carry over with the new keys.
    let d = decisions(&[]);
    let again = build_record(&keys(), &d, Some(&first), &BTreeMap::new(), &tree).unwrap();
    assert_eq!(again.ties, first.ties);
    assert_eq!(again.units["tat1"].files, first.units["tat1"].files);
    assert_eq!(again.schema, SCHEMA);
}

#[test]
fn a_kept_file_changed_after_its_record_bakes_its_unit_again() {
    let dir = scratch("edited");
    put(&dir, "side_bf1/a.ron", b"shadow");
    put(&dir, "audio/m.flac", b"music");
    let mut record = Record {
        schema: SCHEMA,
        ..Record::default()
    };
    for (unit, rel) in [
        (Unit::Side, "side_bf1/a.ron"),
        (Unit::GlobalSound, "audio/m.flac"),
    ] {
        record.units.insert(
            unit.name().into(),
            UnitRecord {
                files: vec![(rel.into(), 6), ("../escape".into(), 1)],
                ..UnitRecord::default()
            },
        );
    }
    let since = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    assert!(edited_units(&record, &dir, since).is_empty());

    // Same size, newer than the record: a hand edit or a rebake.sh run.
    let since = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let file = std::fs::File::options()
        .write(true)
        .open(dir.join("audio/m.flac"))
        .unwrap();
    file.set_modified(since - std::time::Duration::from_secs(60))
        .unwrap();
    put(&dir, "side_bf1/a.ron", b"spaces");
    assert_eq!(
        edited_units(&record, &dir, since),
        BTreeMap::from([(Unit::Side, "side_bf1/a.ron".to_owned())])
    );
    let _ = std::fs::remove_dir_all(&dir);
}
