use super::*;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbf-app-icons-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A 256 px test picture: opaque red left half, clear right half.
fn helmet() -> Vec<u8> {
    let mut img = vec![0u8; 256 * 256 * 4];
    for y in 0..256 {
        for x in 0..128 {
            let i = (y * 256 + x) * 4;
            img[i..i + 4].copy_from_slice(&[200, 10, 10, 255]);
        }
    }
    img
}

#[test]
fn exec_arg_quotes_and_escapes_per_the_desktop_spec() {
    assert_eq!(
        exec_arg(Path::new("/opt/OpenBF/OpenBF")).unwrap(),
        "/opt/OpenBF/OpenBF"
    );
    assert_eq!(
        exec_arg(Path::new("/opt/a b/OpenBF")).unwrap(),
        "\"/opt/a b/OpenBF\""
    );
    // A dollar is escaped inside the quotes, and that backslash doubled.
    assert_eq!(exec_arg(Path::new("/x/$y")).unwrap(), "\"/x/\\\\$y\"");
    assert_eq!(exec_arg(Path::new("/x/100%")).unwrap(), "/x/100%%");
    assert_eq!(exec_arg(Path::new("/x/a\nb")), None);
}

#[test]
fn desktop_entries_name_the_launcher_and_both_window_classes() {
    let [(main_name, main), (l_name, launcher)] =
        desktop_entries(Path::new("/opt/OpenBF/OpenBF")).unwrap();
    assert_eq!(main_name, "openbf.desktop");
    assert!(main.contains("\nName=openbf\n"));
    assert!(main.contains("\nExec=/opt/OpenBF/OpenBF\n"));
    assert!(main.contains("\nIcon=openbf\n"));
    assert!(main.contains("\nStartupWMClass=openbf\n"));
    assert!(main.contains(ENTRY_MARK));
    assert_eq!(l_name, "openbf-launcher.desktop");
    assert!(launcher.contains("\nNoDisplay=true\n"));
    assert!(launcher.contains("\nIcon=openbf-launcher\n"));
    assert!(launcher.contains("\nStartupWMClass=openbf-launcher\n"));
}

#[test]
fn install_linux_writes_entries_and_icon_sizes_in_a_scratch_home() {
    let home = scratch("linux");
    let note = install_linux(&home, Path::new("/opt/OpenBF/OpenBF"), Some(&helmet())).unwrap();
    assert!(note.contains("helmet"), "{note}");
    let apps = home.join("applications");
    let main = std::fs::read_to_string(apps.join("openbf.desktop")).unwrap();
    assert!(main.contains("Exec=/opt/OpenBF/OpenBF"));
    assert!(apps.join("openbf-launcher.desktop").is_file());
    for s in SIZES {
        let dir = home.join(format!("icons/hicolor/{s}x{s}/apps"));
        let (game, size) =
            decode_square_rgba(&std::fs::read(dir.join("openbf.png")).unwrap()).unwrap();
        assert_eq!(size, s);
        // Left half red and opaque, right half clear.
        assert_eq!(&game[..4], &[200, 10, 10, 255]);
        let last = game.len() - 4;
        assert_eq!(game[last + 3], 0);
        let (logo, _) =
            decode_square_rgba(&std::fs::read(dir.join("openbf-launcher.png")).unwrap()).unwrap();
        assert_eq!(logo, logo_rgba(s));
    }
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn install_linux_keeps_an_entry_it_did_not_write_and_falls_back_to_the_logo() {
    let home = scratch("keep");
    let apps = home.join("applications");
    std::fs::create_dir_all(&apps).unwrap();
    let theirs = "[Desktop Entry]\nExec=/dev/dist/openbf\n";
    std::fs::write(apps.join("openbf.desktop"), theirs).unwrap();
    let note = install_linux(&home, Path::new("/opt/OpenBF/OpenBF"), None).unwrap();
    assert!(note.contains("kept openbf.desktop"), "{note}");
    assert_eq!(
        std::fs::read_to_string(apps.join("openbf.desktop")).unwrap(),
        theirs
    );
    let png = std::fs::read(home.join("icons/hicolor/32x32/apps/openbf.png")).unwrap();
    assert_eq!(decode_square_rgba(&png).unwrap().0, logo_rgba(32));
    // A second run rewrites its own launcher entry.
    install_linux(&home, Path::new("/new/OpenBF"), None).unwrap();
    let ours = std::fs::read_to_string(apps.join("openbf-launcher.desktop")).unwrap();
    assert!(ours.contains("Exec=/new/OpenBF"));
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn helmet_ico_holds_every_size_and_reports_changes() {
    let dir = scratch("ico");
    let log = |_: &str| {};
    assert!(write_helmet_ico(&dir, &helmet(), &log));
    assert!(!write_helmet_ico(&dir, &helmet(), &log));
    let data = std::fs::read(dir.join(HELMET_ICO)).unwrap();
    assert_eq!(&data[..4], &[0, 0, 1, 0]);
    assert_eq!(u16::from_le_bytes([data[4], data[5]]) as usize, SIZES.len());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn render_failure_keeps_an_earlier_helmet_and_never_panics() {
    let dir = scratch("render");
    let log = |_: &str| {};
    let missing = dir.join("no-such-game");
    assert_eq!(render_helmet(&missing, &dir, &log), None);
    std::fs::write(dir.join(HELMET_PNG), encode_png(&helmet(), HELMET_SIZE)).unwrap();
    assert_eq!(render_helmet(&missing, &dir, &log), Some(helmet()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn shortcut_command_passes_paths_through_the_environment() {
    let lnk = start_menu_lnk_in(Path::new(r"D:\Profile\Roaming"));
    assert!(lnk.ends_with("Programs/openbf.lnk") || lnk.to_string_lossy().ends_with("openbf.lnk"));
    let cmd = shortcut_command(
        &lnk,
        Path::new("/opt/OpenBF/OpenBF"),
        Path::new("/d/openbf.ico"),
    );
    assert_eq!(cmd.get_program(), "powershell");
    let envs: Vec<_> = cmd
        .get_envs()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    for key in [
        "OPENBF_LNK",
        "OPENBF_TARGET",
        "OPENBF_WORKDIR",
        "OPENBF_ICON_FILE",
    ] {
        assert!(envs.iter().any(|e| e == key), "{key}");
    }
}

/// Ported from scripts/tests/test_make_icons.py: every container from one
/// master, the sizes each OS asks for, and a bad master refused.
#[test]
fn write_branding_writes_each_os_container_from_the_master() {
    let dir = scratch("branding");
    let master = dir.join("openbf.png");
    std::fs::write(&master, encode_png(&helmet(), HELMET_SIZE)).unwrap();
    let out = dir.join("branding_baked");
    write_branding(&master, &out).unwrap();
    for s in SIZES {
        let png = out.join(format!("linux/hicolor/{s}x{s}/apps/openbf.png"));
        let (_, size) = decode_square_rgba(&std::fs::read(png).unwrap()).unwrap();
        assert_eq!(size, s);
    }
    let ico_bytes = std::fs::read(out.join("windows/openbf.ico")).unwrap();
    assert_eq!(&ico_bytes[..4], &[0, 0, 1, 0]);
    assert_eq!(
        u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize,
        SIZES.len()
    );
    let icns = std::fs::read(out.join("macos/openbf.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize,
        icns.len()
    );
    // Walk the entries: only sizes the 256 px master can fill.
    let mut kinds = Vec::new();
    let mut at = 8;
    while at < icns.len() {
        kinds.push(String::from_utf8_lossy(&icns[at..at + 4]).into_owned());
        at += u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
    }
    assert_eq!(at, icns.len());
    assert_eq!(
        kinds,
        ["icp4", "icp5", "icp6", "ic07", "ic08", "ic11", "ic12", "ic13"]
    );
    // The same master gives the same bytes.
    let again = dir.join("again");
    write_branding(&master, &again).unwrap();
    assert_eq!(
        std::fs::read(again.join("macos/openbf.icns")).unwrap(),
        icns
    );
    // A master that is not the 256 px render is refused.
    std::fs::write(&master, encode_png(&vec![0u8; 16 * 16 * 4], 16)).unwrap();
    assert!(write_branding(&master, &dir.join("small")).is_err());
    assert!(write_branding(&dir.join("missing.png"), &dir.join("none")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
