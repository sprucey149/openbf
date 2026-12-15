//! The old scripts/tests/test_dlc_inputs.py cases, now on the launcher's
//! DLC readers, and test_bake_dlc.py on `rebake dlc` with a stub bake.

use super::testing::*;
use launcher::pipeline::scan::{detect_dlc, detect_hero_sounds};

/// The hash the game looks hero_weap_energyBall_throw up by.
const WANTED: u32 = 2186927242;

fn bank(extra: usize) -> Vec<u8> {
    let mut data = b"ucfb".to_vec();
    data.extend_from_slice(&WANTED.to_le_bytes());
    data.resize(data.len() + extra, 0);
    data
}

fn iso_record(name: &str, lba: u32, size: u32, directory: bool) -> Vec<u8> {
    let raw = name.as_bytes();
    let mut data = vec![0u8; 33 + raw.len() + usize::from(raw.len().is_multiple_of(2))];
    data[0] = data.len() as u8;
    data[25] = if directory { 2 } else { 0 };
    data[32] = raw.len() as u8;
    data[2..6].copy_from_slice(&lba.to_le_bytes());
    data[10..14].copy_from_slice(&size.to_le_bytes());
    data[33..33 + raw.len()].copy_from_slice(raw);
    data
}

/// A disc holding `lvl` as RENAMED/HEROES.ANY.
fn image(lvl: &[u8]) -> Vec<u8> {
    let mut data = vec![0u8; 24 * SECTOR];
    let mut put = |at: usize, blob: &[u8]| data[at..at + blob.len()].copy_from_slice(blob);
    put(16 * SECTOR, b"\x01CD001\x01");
    put(16 * SECTOR + 158, &20u32.to_le_bytes());
    put(16 * SECTOR + 166, &(SECTOR as u32).to_le_bytes());
    put(20 * SECTOR, &iso_record("RENAMED", 21, 2048, true));
    put(
        21 * SECTOR,
        &iso_record("HEROES.ANY;1", 22, lvl.len() as u32, false),
    );
    put(22 * SECTOR, lvl);
    data
}

#[test]
fn renamed_folder_and_file_and_read() {
    let t = Temp::new("dlc_renamed");
    let data = hero_lvl(&HEROES, b"VBUF");
    let path = write(&t.path().join("unrelated-name/no-extension"), &data);
    let found = detect_dlc(t.path());
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].platform, found[0].member.clone()), ("pc", None));
    assert_eq!(found[0].read_bytes().unwrap(), data);
    std::fs::write(&path, b"gone").unwrap();
    assert!(found[0].read_bytes().is_err());
}

#[test]
fn hero_sounds_are_the_smallest_bank_naming_them_whatever_it_is_called() {
    let t = Temp::new("dlc_sounds");
    let root = t.path();
    assert_eq!(detect_hero_sounds(root), None);
    assert_eq!(detect_hero_sounds(&root.join("missing")), None);
    write(&root.join("text.lvl"), b"ucfbhero_weap_energyBall_throw");
    let map = write(&root.join("a/map.lvl"), &bank(4096));
    write(&root.join("not_a_level.bin"), &WANTED.to_le_bytes());
    assert_eq!(detect_hero_sounds(root), Some(map));
    let small = write(&root.join("a/z.dat"), &bank(16));
    assert_eq!(detect_hero_sounds(root), Some(small.clone()));
    #[cfg(unix)]
    {
        // A pipe would wait for a writer.
        let pipe = root.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        if made.is_ok_and(|s| s.success()) {
            assert_eq!(detect_hero_sounds(root), Some(small));
        }
    }
    assert!(detect_dlc(root).is_empty());
}

#[test]
fn absence_retail_classes_loose_strings_and_one_hero() {
    let t = Temp::new("dlc_absent");
    assert!(detect_dlc(t.path()).is_empty());
    assert!(detect_dlc(&t.path().join("missing")).is_empty());
    let path = t.path().join("dlc.lvl");
    let names = b"dlc_hero_fisto\0dlc_hero_ventress\0";
    for data in [
        hero_lvl(&["rep_hero_anakin"], b"VBUF"),
        names.to_vec(),
        ucfb(&[chunk(b"tex_", names)]),
        hero_lvl(&["dlc_hero_fisto"], b"VBUF"),
    ] {
        write(&path, &data);
        assert!(detect_dlc(&path).is_empty());
    }
}

#[test]
fn unknown_and_mixed_geometry_refused() {
    let t = Temp::new("dlc_geometry");
    let path = write(&t.path().join("dlc.lvl"), &hero_lvl(&HEROES, b"XBOX"));
    assert!(detect_dlc(&path).is_empty());
    let mut body = hero_lvl(&HEROES, b"VBUF")[8..].to_vec();
    body.extend(chunk(b"modl", &chunk(b"segm", &chunk(b"_PS2", b""))));
    write(&path, &chunk(b"ucfb", &body));
    assert!(detect_dlc(&path).is_empty());
}

#[test]
fn ps2_iso_and_member_names_are_irrelevant() {
    let t = Temp::new("dlc_iso");
    let data = hero_lvl(&HEROES, b"_PS2");
    let path = write(&t.path().join("arbitrary.dat"), &image(&data));
    let found = detect_dlc(&path);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].platform, "ps2");
    assert_eq!(found[0].member.as_deref(), Some("RENAMED/HEROES.ANY"));
    assert_eq!(found[0].offset, 22 * SECTOR as u64);
    assert_eq!(found[0].read_bytes().unwrap(), data);
}

#[test]
fn truncated_and_hostile_sources() {
    let t = Temp::new("dlc_hostile");
    let path = t.path().join("arbitrary.dat");
    let good = hero_lvl(&HEROES, b"VBUF");
    let whole = image(&good);
    for data in [
        Vec::new(),
        b"ucfb\xff\xff\xff\xff".to_vec(),
        good[..good.len() - 1].to_vec(),
        whole[..21 * SECTOR].to_vec(),
    ] {
        write(&path, &data);
        assert!(detect_dlc(&path).is_empty());
    }
    for offset in [16 * SECTOR + 166, 20 * SECTOR + 2, 21 * SECTOR + 10] {
        let mut data = whole.clone();
        data[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        write(&path, &data);
        assert!(detect_dlc(&path).is_empty());
    }
    // Chunk bounds are checked against their parent, not just the file.
    let mut data = good.clone();
    let len = data.len() as u32;
    data[12..16].copy_from_slice(&len.to_le_bytes());
    write(&path, &data);
    assert!(detect_dlc(&path).is_empty());
}

#[cfg(unix)]
mod bake {
    //! `rebake dlc` with a stub bake that logs its arguments.
    use super::super::dlc::bake_dlc;
    use super::*;
    use std::path::{Path, PathBuf};

    /// A stub bake: logs each call's arguments, copies the staged LVLs,
    /// and fails a step named in `fail`.
    fn stub(dir: &Path) -> PathBuf {
        let log = dir.join("log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\n\
             [ -f '{log}.fail.'\"$1\" ] && exit 1\n\
             if [ \"$1\" = dlc-heroes ]; then cp \"$2\" '{log}.lvl'; [ -n \"$5\" ] && cp \"$5\" '{log}.donor'; fi\n\
             exit 0\n",
            log = log.display()
        );
        let bake = write(&dir.join("bake"), script.as_bytes());
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bake, std::fs::Permissions::from_mode(0o755)).unwrap();
        bake
    }

    fn calls(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn absent_is_a_noop_even_without_reference() {
        let t = Temp::new("bake_absent");
        let bake = stub(t.path());
        let got = bake_dlc(
            &[t.path().join("missing")],
            Path::new("missing"),
            &t.path().join("out"),
            &bake,
        );
        assert!(got.unwrap().is_none());
        assert!(calls(t.path()).is_empty());
        assert!(!t.path().join("out").exists());
    }

    #[test]
    fn ps2_gameplay_and_pc_texture_donor_staged_outside_the_output() {
        let t = Temp::new("bake_donor");
        let bake = stub(t.path());
        let heroes = hero_lvl(&HEROES, b"_PS2");
        let pc = hero_lvl(&HEROES, b"VBUF");
        let inputs = t.path().join("inputs");
        let disc = write(&inputs.join("renamed.image"), &image(&heroes));
        write(&inputs.join("pc.lvl"), &pc);
        let ingame = write(&t.path().join("game/INGAME.LVL"), b"reference");
        let out = t.path().join("out");
        let chosen = bake_dlc(std::slice::from_ref(&inputs), &ingame, &out, &bake)
            .unwrap()
            .unwrap();
        assert_eq!((chosen.path, chosen.platform), (disc.clone(), "ps2"));
        let log = calls(t.path());
        let words: Vec<&str> = log[0].split(' ').collect();
        assert_eq!(words[0], "dlc-heroes");
        assert_eq!(
            words[2..4],
            [ingame.to_str().unwrap(), out.to_str().unwrap()]
        );
        assert_eq!(words.len(), 5);
        assert!(!Path::new(words[1]).starts_with(&out));
        assert!(
            !Path::new(words[1]).exists() && !Path::new(words[4]).exists(),
            "staging removed"
        );
        assert_eq!(std::fs::read(t.path().join("log.lvl")).unwrap(), heroes);
        assert_eq!(std::fs::read(t.path().join("log.donor")).unwrap(), pc);
        assert_eq!(
            std::fs::read(&disc).unwrap(),
            image(&heroes),
            "source untouched"
        );
        // No core.lvl beside INGAME: no sound bake.
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn the_heroes_sound_bank_follows_with_the_games_core() {
        let t = Temp::new("bake_sounds");
        let bake = stub(t.path());
        let source = t.path().join("dlc");
        write(&source.join("side.lvl"), &hero_lvl(&HEROES, b"VBUF"));
        let sounds = write(&source.join("anything.dat"), &bank(0));
        let ingame = write(&t.path().join("game/INGAME.LVL"), b"reference");
        let core = write(&t.path().join("game/CORE.LVL"), b"core");
        let out = t.path().join("out");
        bake_dlc(std::slice::from_ref(&source), &ingame, &out, &bake)
            .unwrap()
            .unwrap();
        let last = calls(t.path()).pop().unwrap();
        assert_eq!(
            last,
            format!(
                "dlc-sounds {} {} {}",
                sounds.display(),
                core.display(),
                out.display()
            )
        );
        // An unreadable bank is reported and the heroes still stand.
        write(&t.path().join("log.fail.dlc-sounds"), b"");
        assert!(bake_dlc(&[source], &ingame, &out, &bake).unwrap().is_some());
    }

    #[test]
    fn output_input_and_symlink_guards() {
        let t = Temp::new("bake_guards");
        let bake = stub(t.path());
        let inputs = t.path().join("inputs");
        write(&inputs.join("side"), &hero_lvl(&HEROES, b"VBUF"));
        std::os::unix::fs::symlink(t.path().join("target"), t.path().join("shared")).unwrap();
        for out in [
            inputs.clone(),
            inputs.join("out"),
            t.path().join("unmade/../inputs/out"),
            t.path().join("shared/out"),
            PathBuf::from("/"),
        ] {
            let err = bake_dlc(
                std::slice::from_ref(&inputs),
                Path::new("missing"),
                &out,
                &bake,
            )
            .unwrap_err();
            assert!(err.to_string().contains("output"), "{out:?}: {err}");
        }
        assert!(calls(t.path()).is_empty());
    }

    #[test]
    fn missing_reference_and_bake_failure_propagate() {
        let t = Temp::new("bake_fail");
        let bake = stub(t.path());
        let inputs = t.path().join("inputs");
        let side = write(&inputs.join("side"), &hero_lvl(&HEROES, b"VBUF"));
        let out = t.path().join("out");
        let err = bake_dlc(
            std::slice::from_ref(&inputs),
            &t.path().join("missing"),
            &out,
            &bake,
        )
        .unwrap_err();
        assert!(err.to_string().contains("PS2 BF2 INGAME"));
        assert!(calls(t.path()).is_empty());
        write(&t.path().join("log.fail.dlc-heroes"), b"");
        assert!(bake_dlc(&[inputs], &side, &out, &bake).is_err());
        let log = calls(t.path());
        assert_eq!(log[0].split(' ').count(), 4, "PC-only needs no donor");
    }
}
