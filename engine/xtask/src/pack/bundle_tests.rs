//! Ported from scripts/tests/test_pack_limits.py (MacOsBundle, the desktop
//! entry, the ffmpeg, CMake and Mac checks) when pack.py went.

use super::*;
use std::fs;

const MAGIC: &[u8] = b"OPENBFPK";

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    out: PathBuf,
    icns: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let out = root.join("openbf");
    fs::write(&out, b"game binary").unwrap();
    fs::write(root.join(PAK_NAME), [MAGIC, &[0u8; 200]].concat()).unwrap();
    fs::create_dir(root.join("openbf_data")).unwrap();
    fs::write(root.join("openbf_data").join("profile.json"), "{}").unwrap();
    let icns = root.join("openbf.icns");
    fs::write(&icns, b"icns\0\0\0\x0c").unwrap();
    Fixture {
        _dir: dir,
        root,
        out,
        icns,
    }
}

impl Fixture {
    fn repack(&self, game: &[u8], pak: bool) {
        fs::write(&self.out, game).unwrap();
        if pak {
            fs::write(self.root.join(PAK_NAME), [MAGIC, &[1u8; 200]].concat()).unwrap();
        }
    }

    fn bundle_data(&self) -> PathBuf {
        bundle_paths(&self.out)
            .game
            .parent()
            .unwrap()
            .join("openbf_data")
    }
}

#[test]
fn info_plist_matches_what_plistlib_wrote() {
    let text = info_plist();
    assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist"));
    for pair in [
        "\t<key>CFBundleExecutable</key>\n\t<string>openbf</string>\n",
        "\t<key>CFBundleIconFile</key>\n\t<string>openbf.icns</string>\n",
        "\t<key>CFBundlePackageType</key>\n\t<string>APPL</string>\n",
        "\t<key>NSHighResolutionCapable</key>\n\t<true/>\n",
    ] {
        assert!(text.contains(pair), "{pair}");
    }
    // plistlib sorts the keys.
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("<key>")?.strip_suffix("</key>"))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert!(text.ends_with("</dict>\n</plist>\n"));
}

#[test]
fn the_bundle_holds_the_game_the_archive_and_the_icon() {
    let f = fixture();
    let (app, left) = build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    assert!(left.is_empty());
    let b = bundle_paths(&f.out);
    assert_eq!(app, b.app);
    assert_eq!(app.file_name().unwrap(), "openbf.app");
    assert!(
        !f.out.exists(),
        "the bundle takes the files, it does not copy them"
    );
    let plist = fs::read_to_string(app.join("Contents").join("Info.plist")).unwrap();
    assert_eq!(plist, info_plist());
    assert_eq!(fs::read(&b.game).unwrap(), b"game binary");
    assert_eq!(fs::read(&b.pak).unwrap(), [MAGIC, &[0u8; 200]].concat());
    assert_eq!(b.game.parent(), b.pak.parent());
    assert!(f.bundle_data().join("profile.json").is_file());
    assert_eq!(fs::read(&b.icon).unwrap(), b"icns\0\0\0\x0c");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&b.game).unwrap().permissions().mode();
        assert!(
            mode & 0o111 != 0,
            "the game inside the bundle is executable"
        );
    }
}

#[test]
fn packing_again_keeps_the_profiles_in_the_bundle() {
    let f = fixture();
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    fs::write(f.bundle_data().join("profile.json"), "played since").unwrap();
    fs::create_dir(f.bundle_data().join("logs")).unwrap();
    fs::write(f.bundle_data().join("logs").join("a.log"), "log").unwrap();
    f.repack(b"new game", true);
    let (_, left) = build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    assert!(left.is_empty());
    assert_eq!(
        fs::read_to_string(f.bundle_data().join("profile.json")).unwrap(),
        "played since"
    );
    assert!(f.bundle_data().join("logs").join("a.log").is_file());
    let b = bundle_paths(&f.out);
    assert_eq!(fs::read(&b.game).unwrap(), b"new game");
    assert_eq!(fs::read(&b.pak).unwrap(), [MAGIC, &[1u8; 200]].concat());
}

#[test]
fn an_older_flat_data_folder_is_moved_into_an_existing_bundle() {
    let f = fixture();
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    fs::create_dir(f.bundle_data().join("saves")).unwrap();
    fs::write(f.bundle_data().join("saves").join("bundle.sav"), "bundle").unwrap();
    let flat = f.root.join("openbf_data");
    fs::create_dir_all(flat.join("saves")).unwrap();
    fs::write(flat.join("saves").join("flat.sav"), "flat").unwrap();
    fs::write(flat.join("profile.json"), "older").unwrap();
    f.repack(b"new game", true);
    let (_, left) = build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    let data = f.bundle_data();
    assert_eq!(
        fs::read_to_string(data.join("saves").join("flat.sav")).unwrap(),
        "flat"
    );
    assert_eq!(
        fs::read_to_string(data.join("saves").join("bundle.sav")).unwrap(),
        "bundle"
    );
    assert_eq!(fs::read_to_string(data.join("profile.json")).unwrap(), "{}");
    assert_eq!(left, vec![flat.join("profile.json")]);
    assert_eq!(
        fs::read_to_string(flat.join("profile.json")).unwrap(),
        "older"
    );
    assert!(!flat.join("saves").exists());
}

#[test]
fn a_flat_data_folder_alone_is_moved_in_whole() {
    let f = fixture();
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    fs::remove_dir_all(f.bundle_data()).unwrap();
    fs::create_dir(f.root.join("openbf_data")).unwrap();
    fs::write(f.root.join("openbf_data").join("profile.json"), "flat").unwrap();
    f.repack(b"new game", true);
    let (_, left) = build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    assert!(left.is_empty());
    assert!(!f.root.join("openbf_data").exists());
    assert_eq!(
        fs::read_to_string(f.bundle_data().join("profile.json")).unwrap(),
        "flat"
    );
}

#[test]
fn a_one_file_build_drops_the_old_archive_and_no_icon_keeps_the_old_one() {
    let f = fixture();
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    f.repack(b"new game", false);
    build_app_bundle(&f.out, None).unwrap();
    let b = bundle_paths(&f.out);
    assert!(!b.pak.exists());
    assert!(b.icon.is_file());
    assert_eq!(fs::read(&b.game).unwrap(), b"new game");
}

#[test]
fn the_stamp_and_the_bake_record_move_in_with_the_game() {
    let f = fixture();
    for name in BESIDE_GAME {
        fs::write(f.root.join(name), name).unwrap();
    }
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    let macos = bundle_paths(&f.out).game.parent().unwrap().to_path_buf();
    for name in BESIDE_GAME {
        assert!(!f.root.join(name).exists());
        assert_eq!(fs::read_to_string(macos.join(name)).unwrap(), name);
    }
    // A flat game packed without them leaves no stale copy inside.
    f.repack(b"new game", true);
    build_app_bundle(&f.out, None).unwrap();
    for name in BESIDE_GAME {
        assert!(!macos.join(name).exists(), "{name}");
    }
}

#[test]
fn a_game_set_up_inside_the_bundle_stays_with_its_archive_and_stamp() {
    let f = fixture();
    build_app_bundle(&f.out, Some(&f.icns)).unwrap();
    let b = bundle_paths(&f.out);
    let macos = b.game.parent().unwrap();
    // Setup writes straight into Contents/MacOS; no flat game is left.
    fs::write(&b.game, b"set up inside").unwrap();
    fs::write(&b.pak, [MAGIC, &[2u8; 200]].concat()).unwrap();
    fs::write(macos.join(BESIDE_GAME[0]), "stamp").unwrap();
    build_app_bundle(&f.out, None).unwrap();
    assert_eq!(fs::read(&b.game).unwrap(), b"set up inside");
    assert_eq!(fs::read(&b.pak).unwrap(), [MAGIC, &[2u8; 200]].concat());
    assert_eq!(
        fs::read_to_string(macos.join(BESIDE_GAME[0])).unwrap(),
        "stamp"
    );
}

#[test]
fn a_bundle_needs_a_game_somewhere() {
    let f = fixture();
    fs::remove_file(&f.out).unwrap();
    assert!(build_app_bundle(&f.out, None).is_err());
}

#[test]
fn a_bundle_without_a_rendered_icon_still_builds() {
    let f = fixture();
    build_app_bundle(&f.out, None).unwrap();
    let b = bundle_paths(&f.out);
    assert!(b.game.is_file());
    assert!(!b.icon.exists());
}

#[test]
fn the_desktop_entry_names_the_game_and_the_icon() {
    let text = desktop_entry(
        "Exec=@EXE@\nIcon=openbf\nStartupWMClass=openbf\n",
        Path::new("/games/openbf"),
    );
    assert!(text.contains("Exec=/games/openbf\n"));
    assert!(text.contains("Icon=openbf") && text.contains("StartupWMClass=openbf"));
}

#[test]
fn the_committed_desktop_template_is_text_with_the_keys() {
    let path = crate::util::repo_root().join("branding/linux/openbf.desktop.template");
    let text = fs::read_to_string(path).unwrap();
    for key in ["Exec=@EXE@", "Icon=openbf", "StartupWMClass=openbf"] {
        assert!(text.contains(key), "{key}");
    }
}

#[test]
fn vorbis_needs_the_libvorbis_encoder() {
    let listing = " V....D libx264  H.264\n A....D libvorbis            libvorbis (codec vorbis)\n";
    assert_eq!(vorbis_problem(listing, false), None);
    // ffmpeg's own encoder alone is refused, never used instead.
    let native = " A....D vorbis               Vorbis (codec vorbis)\n";
    assert!(vorbis_problem(native, false).unwrap().contains("libvorbis"));
    // A decoder line or the name in other text is not an encoder.
    let decoder = " V....D libvorbis_text  something\n libvorbis is mentioned here\n";
    assert!(vorbis_problem(decoder, false).is_some());
    assert!(vorbis_problem("", true).unwrap().contains("ffmpeg-full"));
}

#[test]
fn cmake_is_needed_only_by_a_windows_vr_game_build() {
    let problem = cmake_problem(true, true, false, false).unwrap();
    assert!(problem.contains("winget install Kitware.CMake") && problem.contains("--no-vr"));
    assert_eq!(cmake_problem(true, true, false, true), None);
    assert_eq!(cmake_problem(false, true, false, false), None);
    assert_eq!(cmake_problem(true, true, true, false), None);
    assert_eq!(cmake_problem(true, false, false, false), None);
}

#[test]
fn mac_warnings_name_slow_setups_only() {
    let home = Path::new("/h/p");
    let ok = mac_warnings(
        Path::new("/h/p/openbf"),
        home,
        true,
        Some("aarch64-apple-darwin"),
        Some(100_000_000_000),
    );
    assert!(ok.is_empty(), "{ok:?}");
    let rosetta = mac_warnings(
        Path::new("/h/p/openbf"),
        home,
        true,
        Some("x86_64-apple-darwin"),
        None,
    );
    assert!(rosetta[0].contains("Rosetta"));
    let synced = mac_warnings(
        Path::new("/h/p/Documents/openbf"),
        home,
        false,
        None,
        None,
    );
    assert!(synced[0].contains("iCloud"));
    let external = mac_warnings(
        &Path::new("/Volumes").join("usb/openbf"),
        home,
        false,
        None,
        None,
    );
    assert!(external[0].contains("external volume"));
    let space = mac_warnings(
        Path::new("/h/p/openbf"),
        home,
        false,
        None,
        Some(5_000_000_000),
    );
    assert!(space[0].contains("5 GB free"));
}

#[test]
fn the_summary_warns_about_fat32_only_when_there_are_two_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("openbf");
    let pak = dir.path().join(PAK_NAME);
    fs::write(&out, vec![0u8; 3 << 20]).unwrap();
    let one = summary(&out, &pak);
    assert_eq!(one.len(), 1);
    assert!(one[0].contains("nothing else is needed"));
    fs::write(&pak, b"x").unwrap();
    let two = summary(&out, &pak);
    assert_eq!(two.len(), 2);
    assert!(two[0].contains("3 MiB") && two[0].contains("same folder"));
    assert!(two[1].starts_with("FAT32 cannot hold"));
}
