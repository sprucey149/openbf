//! Headless tests of the launcher UI.

use super::options::logs_folder_to_open;
use super::*;
use extensions::{ExtensionOrigin, OPENBF_VR_ID};

#[test]
fn logs_button_opens_real_logs_or_says_what_the_data_folder_holds() {
    let dir = std::env::temp_dir().join(format!("openbf_logs_btn_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);

    let (folder, note) = logs_folder_to_open(&paths);
    assert_eq!(folder, paths.data_dir);
    assert_eq!(
        note.as_deref(),
        Some("No session logs yet. Opened the data folder.")
    );

    std::fs::create_dir_all(paths.data_dir.join("playtest")).unwrap();
    std::fs::write(paths.data_dir.join("playtest").join("snap.json"), b"{}").unwrap();
    let (_, note) = logs_folder_to_open(&paths);
    assert_eq!(
        note.as_deref(),
        Some("No session logs yet. Opened the data folder: playtest (black box).")
    );

    std::fs::create_dir_all(&paths.logs_dir).unwrap();
    std::fs::write(paths.logs_dir.join("openbf-1.log"), b"x").unwrap();
    assert_eq!(logs_folder_to_open(&paths), (paths.logs_dir.clone(), None));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_notice_blocks_play_until_the_game_is_rebuilt() {
    let dir = std::env::temp_dir().join(format!("openbf_rebuild_ui_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths, || {});
    app.game_ready = true;
    app.freshness = Freshness::Rebuild(RebuildReason::DataChanged);
    assert!(!app.prepare_play());
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };
    let mut texts = Vec::new();
    let out = ctx.run(input, |ctx| {
        let _ = app.ui(ctx);
    });
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.starts_with("Update needs a rebuild.")),
        "{texts:?}"
    );
    app.freshness = Freshness::Current;
    assert!(app.prepare_play());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Click the button labelled `label` (found in the last frame) and return
/// the host actions of the frame that saw the release.
/// Run frames until the first background mod scan is done. While it runs,
/// Play is blocked ("Scanning mods...") and the Mods page changes layout,
/// so a click measured before it ends can miss.
fn wait_for_mod_scan(app: &mut LauncherApp, ctx: &egui::Context, input: &egui::RawInput) {
    for _ in 0..250 {
        let _ = ctx.run(input.clone(), |ctx| {
            let _ = app.ui(ctx);
        });
        if !app.mods_snapshot.scanning && app.last_synced_mod_gen > 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("timed out waiting for the background mod scan");
}

fn click_text(app: &mut LauncherApp, ctx: &egui::Context, label: &str) -> HostActions {
    let base = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };
    wait_for_mod_scan(app, ctx, &base);
    let mut last = HostActions::default();
    let out = ctx.run(base.clone(), |ctx| last = app.ui(ctx));
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    let pos = texts
        .iter()
        .find(|(t, _)| t == label)
        .unwrap_or_else(|| panic!("{label} not drawn: {texts:?}"))
        .1
        .center();
    let mut actions = HostActions::default();
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    ] {
        let mut input = base.clone();
        input.events = events;
        let _ = ctx.run(input, |ctx| {
            let a = app.ui(ctx);
            actions.launch_and_close |= a.launch_and_close;
        });
    }
    actions
}

#[test]
fn desktop_mode_retry_obeys_the_rebuild_gate() {
    let dir = std::env::temp_dir().join(format!("openbf_desktop_gate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    StartupErrorReport::new(
        OPENBF_VR_ID,
        "OpenBF VR",
        "No compatible OpenXR runtime found.",
        "",
        true,
    )
    .save(&paths.startup_error_path())
    .unwrap();
    let mut app = LauncherApp::new(paths, || {});
    assert!(app.startup_error.is_some());
    app.game_ready = true;
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);

    // A stale game: the retry button must not start it.
    app.freshness = Freshness::Rebuild(RebuildReason::DataChanged);
    let actions = click_text(&mut app, &ctx, "Play in Desktop Mode");
    assert!(!actions.launch_and_close);
    assert!(app.startup_error.is_some());
    let mut direct = HostActions::default();
    assert!(!app.try_launch(true, &mut direct));
    assert!(!direct.launch_and_close);

    // Control: the same click launches a current game in desktop mode.
    app.freshness = Freshness::Current;
    let actions = click_text(&mut app, &ctx, "Play in Desktop Mode");
    assert!(actions.launch_and_close);
    assert!(app.launch_force_desktop);
    assert!(app.startup_error.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_ui_renders_every_page_without_panic() {
    let dir = std::env::temp_dir().join(format!("openbf_launcher_ui_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths, || {});

    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };

    // Exercise the fading setup console with scrollable lines.
    app.last_build = Some(BuildProgress {
        running: true,
        step_index: 2,
        step_total: crate::pipeline::STEP_COUNT,
        step_label: "the discs".to_string(),
        lines: (0..25).map(|i| format!("line {i}")).collect(),
        outcome: None,
    });

    assert_eq!(app.page, Page::Play);
    for page in Page::ALL {
        app.page = page;
        let out = ctx.run(input.clone(), |ctx| {
            let actions = app.ui(ctx);
            assert!(!actions.close);
            assert!(!actions.launch_and_close);
        });
        assert!(!out.shapes.is_empty());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vr_extension_defaults_disabled_and_persists_toggle() {
    let dir = std::env::temp_dir().join(format!(
        "openbf_launcher_mods_persist_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths.clone(), || {});

    assert!(app
        .extension_catalog
        .iter()
        .any(|m| m.id == OPENBF_VR_ID && m.origin == ExtensionOrigin::Bundled));
    assert!(!app.extension_profile.is_enabled(OPENBF_VR_ID));

    app.set_extension_enabled(OPENBF_VR_ID, true);
    assert!(app.extension_profile.is_enabled(OPENBF_VR_ID));

    let reloaded = LauncherApp::new(paths, || {});
    assert!(reloaded.extension_profile.is_enabled(OPENBF_VR_ID));

    let _ = std::fs::remove_dir_all(&dir);
}

fn collect_shape_texts(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Text(t) => {
            out.push((
                t.galley.text().to_owned(),
                Rect::from_min_size(t.pos, t.galley.size()),
            ));
        }
        egui::Shape::Vec(items) => {
            for s in items {
                collect_shape_texts(s, out);
            }
        }
        _ => {}
    }
}

#[test]
fn mods_cards_start_collapsed_and_expand_when_clicked() {
    let dir = std::env::temp_dir().join(format!(
        "openbf_launcher_mods_expand_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths, || {});
    app.page = Page::Mods;

    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let base_input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };

    wait_for_mod_scan(&mut app, &ctx, &base_input);
    let out = ctx.run(base_input.clone(), |ctx| {
        let _ = app.ui(ctx);
    });
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    let vr_header_rect = texts
        .iter()
        .find(|(text, _)| text == "OpenBF VR")
        .expect("OpenBF VR header")
        .1;
    assert!(texts.iter().any(|(t, _)| t == "Bundled"));
    assert!(!texts.iter().any(|(t, _)| t == "Engine Extension"));
    assert!(!texts.iter().any(|(t, _)| t.contains("Capabilities")));
    assert!(!texts
        .iter()
        .any(|(t, _)| t.contains("Active display backend")));
    assert!(!texts
        .iter()
        .any(|(t, _)| t.contains("OpenXR stereo headset")));

    // Click the header label to expand the card.
    let pos = vr_header_rect.center();
    let mut hover = base_input.clone();
    hover.events = vec![egui::Event::PointerMoved(pos)];
    let _ = ctx.run(hover, |ctx| {
        let _ = app.ui(ctx);
    });
    let mut down = base_input.clone();
    down.events = vec![egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    }];
    let _ = ctx.run(down, |ctx| {
        let _ = app.ui(ctx);
    });
    let mut up = base_input.clone();
    up.events = vec![egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }];
    let out_expanded = ctx.run(up, |ctx| {
        let _ = app.ui(ctx);
    });
    let mut expanded_texts = Vec::new();
    for clipped in &out_expanded.shapes {
        collect_shape_texts(&clipped.shape, &mut expanded_texts);
    }
    assert!(
        expanded_texts
            .iter()
            .any(|(t, _)| t.contains("OpenXR stereo headset")),
        "expected expanded description at {pos:?}; got {expanded_texts:#?}"
    );
    assert!(expanded_texts.iter().any(|(t, _)| t == "Engine Extension"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_ui_renders_startup_error_recovery_banner_without_panic() {
    let dir = std::env::temp_dir().join(format!(
        "openbf_launcher_error_banner_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let report = StartupErrorReport::new(
        OPENBF_VR_ID,
        "OpenBF VR",
        "No compatible OpenXR runtime found.",
        "xrEnumerateInstanceExtensionProperties returned ERROR_RUNTIME_UNAVAILABLE",
        true,
    );
    report.save(&paths.startup_error_path()).unwrap();

    let mut app = LauncherApp::new(paths, || {});
    assert!(app.startup_error.is_some());
    app.game_ready = true;
    app.set_extension_enabled(OPENBF_VR_ID, true);

    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };
    let out = ctx.run(input, |ctx| {
        let _ = app.ui(ctx);
    });
    assert!(!out.shapes.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn status_dots_reflect_missing_cleared_building_and_ready() {
    let dir =
        std::env::temp_dir().join(format!("openbf_launcher_dots_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths, || {});

    // Fresh install: both red.
    assert_eq!(app.bf1_dot_state(), DotState::Missing);
    assert_eq!(app.bf2_dot_state(), DotState::Missing);

    // BF2-only built game: BF1 red, BF2 green.
    app.game_ready = true;
    assert_eq!(app.bf1_dot_state(), DotState::Missing);
    assert_eq!(app.bf2_dot_state(), DotState::Ready);

    // Full BF1+BF2 built game: both green.
    app.built_has_bf1 = true;
    assert_eq!(app.bf1_dot_state(), DotState::Ready);
    assert_eq!(app.bf2_dot_state(), DotState::Ready);

    // Clearing BF1 immediately turns BF1 red while BF2 stays green.
    app.bf1_cleared = true;
    assert_eq!(app.bf1_dot_state(), DotState::Missing);
    assert_eq!(app.bf2_dot_state(), DotState::Ready);

    // Clearing BF2 immediately turns BF2 red as well.
    app.bf2_cleared = true;
    assert_eq!(app.bf2_dot_state(), DotState::Missing);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn whats_new_banner_appears_after_version_upgrade_and_dismisses_cleanly() {
    let dir = std::env::temp_dir().join(format!(
        "openbf_launcher_whats_new_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);

    let cfg = LauncherConfig {
        last_seen_version: Some("0.0.1".to_owned()),
        ..LauncherConfig::default()
    };
    cfg.save(&paths.config_path).unwrap();
    let notes = WhatsNew {
        version: format!("v{CURRENT_VERSION}"),
        added: vec!["Delta updates skip unchanged ffmpeg".to_owned()],
        fixed: vec!["Cleaner startup banner".to_owned()],
    };
    notes.save(&paths.data_dir.join("whats_new.json")).unwrap();

    let mut app = LauncherApp::new(paths.clone(), || {});
    assert!(app.whats_new_notice.is_some());

    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };
    let out = ctx.run(input, |ctx| {
        let _ = app.ui(ctx);
    });
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    assert!(texts
        .iter()
        .any(|(t, _)| t.contains(&format!("What's New in v{CURRENT_VERSION}"))));
    assert!(texts
        .iter()
        .any(|(t, _)| t.contains("Delta updates skip unchanged ffmpeg")));

    app.dismiss_whats_new();
    assert!(app.whats_new_notice.is_none());
    let reloaded = LauncherConfig::load(&paths.config_path);
    assert_eq!(reloaded.last_seen_version.as_deref(), Some(CURRENT_VERSION));
    assert!(!paths.data_dir.join("whats_new.json").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

fn frame_texts(app: &mut LauncherApp, ctx: &egui::Context) -> Vec<String> {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(WINDOW_WIDTH, WINDOW_HEIGHT),
        )),
        ..Default::default()
    };
    let out = ctx.run(input, |ctx| {
        let _ = app.ui(ctx);
    });
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect_shape_texts(&clipped.shape, &mut texts);
    }
    texts.into_iter().map(|(t, _)| t).collect()
}

#[test]
fn game_files_list_shows_what_each_path_holds_and_feeds_the_build() {
    use crate::config::{GamePath, Platform};
    use crate::sources::testing::{fake_iso, BF2_PS2};
    let dir = std::env::temp_dir().join(format!("openbf_ui_game_files_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let discs = dir.join("discs");
    std::fs::create_dir_all(&discs).unwrap();
    let iso = discs.join("SWBF2.iso");
    std::fs::write(&iso, fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let cfg = LauncherConfig {
        game_paths: vec![
            GamePath {
                label: "bf games original".to_owned(),
                path: discs.clone(),
            },
            GamePath {
                label: "old drive".to_owned(),
                path: dir.join("gone"),
            },
        ],
        auto_detect_done: true,
        ..LauncherConfig::default()
    };
    cfg.save(&paths.config_path).unwrap();
    let mut app = LauncherApp::new(paths, || {});
    for _ in 0..250 {
        app.poll_source_scan();
        if app.sources_scanned {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(app.sources_scanned);
    assert_eq!(app.config.bf2.path(Platform::Ps2), Some(iso.as_path()));
    assert!(app.sources_ok());

    app.page = Page::GameFiles;
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);
    let texts = frame_texts(&mut app, &ctx);
    let has = |s: &str| texts.iter().any(|t| t.contains(s));
    assert!(has("Battlefront II - PS2 disc image"), "{texts:?}");
    assert!(has("(SWBF2.iso)  used"), "{texts:?}");
    assert!(has("Not found."), "{texts:?}");
    assert!(
        has("The build uses Battlefront II from the PS2 disc image."),
        "{texts:?}"
    );

    // Play: nothing is built yet, so the page offers the build.
    app.page = Page::Play;
    app.can_build = true;
    let texts = frame_texts(&mut app, &ctx);
    assert!(
        texts
            .iter()
            .any(|t| t == "Battlefront II: not built - game files: PS2 disc image"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t == "Ready to build"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Build game"), "{texts:?}");

    // The file keeps the copies in use, for an older launcher after a
    // rollback.
    let saved = LauncherConfig::load(&app.paths.config_path);
    assert_eq!(saved.bf2.path(Platform::Ps2), Some(iso.as_path()));
    // Removing every path clears them, so they are not converted back.
    app.config.game_paths.clear();
    app.game_paths_changed();
    let saved = LauncherConfig::load(&app.paths.config_path);
    assert!(
        saved.game_paths.is_empty() && !saved.bf2.has_any(),
        "{saved:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_update_banner_on_play_and_only_a_link_in_options() {
    let dir = std::env::temp_dir().join(format!("openbf_ui_update_banner_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let mut app = LauncherApp::new(paths, || {});
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);

    // A plain dev build shows no update UI at all.
    assert!(!app.updates_shown());
    assert!(!frame_texts(&mut app, &ctx)
        .iter()
        .any(|t| t.contains("is available")));

    app.update_preview = play::preview_state("available");
    let texts = frame_texts(&mut app, &ctx);
    assert!(
        texts.iter().any(|t| t == "openbf v9.9.0 is available"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t == "What's new"));
    assert!(texts.iter().any(|t| t == "Install"));
    app.page = Page::Options;
    let texts = frame_texts(&mut app, &ctx);
    assert!(!texts.iter().any(|t| t == "Install"), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("is available - see Play")));

    app.page = Page::Play;
    let actions = click_text(&mut app, &ctx, "Install");
    assert!(!actions.launch_and_close);
    assert!(matches!(app.update_state(), UpdateState::Installing(_)));
    assert!(frame_texts(&mut app, &ctx)
        .iter()
        .any(|t| t == "Installing update"));

    app.update_preview = play::preview_state("restart");
    assert!(frame_texts(&mut app, &ctx)
        .iter()
        .any(|t| t == "openbf v9.9.0 is installed - Restart to finish"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A zip holding one small legacy mod folder named ZipMod.
fn write_mod_zip(path: &std::path::Path) {
    use std::io::Write;
    let mut inner = Vec::new();
    inner.extend_from_slice(b"NAME");
    inner.extend_from_slice(&5u32.to_le_bytes());
    inner.extend_from_slice(b"test\0\0\0\0");
    let mut tex = b"tex_".to_vec();
    tex.extend_from_slice(&(inner.len() as u32).to_le_bytes());
    tex.extend_from_slice(&inner);
    let mut ucfb = b"ucfb".to_vec();
    ucfb.extend_from_slice(&(tex.len() as u32).to_le_bytes());
    ucfb.extend_from_slice(&tex);
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    w.start_file(
        "ZipMod/data/_LVL_PC/SIDE/all.lvl",
        zip::write::FileOptions::default(),
    )
    .unwrap();
    w.write_all(&ucfb).unwrap();
    w.finish().unwrap();
}

/// Draw frames until the archive import has reported its result.
fn wait_for_import(app: &mut LauncherApp, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.is_importing_mod_archive() {
        assert!(Instant::now() < deadline, "import did not finish");
        let _ = frame_texts(app, ctx);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn toast_text(app: &LauncherApp) -> String {
    app.toast
        .as_ref()
        .map(|(t, _)| t.clone())
        .unwrap_or_default()
}

#[test]
fn zip_import_runs_off_the_ui_thread_while_frames_keep_drawing() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = std::env::temp_dir().join(format!("openbf_zip_thread_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    paths.checkout_root = Some(dir.clone());
    let zip_path = dir.join("ZipMod.zip");
    write_mod_zip(&zip_path);
    let mut app = LauncherApp::new(paths, || {});
    app.page = Page::Mods;
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);

    // The worker waits on hold; were the import on this thread, the call
    // below could never return.
    let hold = Arc::new(AtomicBool::new(true));
    app.spawn_archive_import(zip_path, Some(Arc::clone(&hold)));
    assert!(app.is_importing_mod_archive());
    for _ in 0..5 {
        let texts = frame_texts(&mut app, &ctx);
        assert!(
            texts
                .iter()
                .any(|t| t == "Importing ZipMod.zip: checking archive..."),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == "Cancel"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Import Archive..."), "{texts:?}");
    }
    assert!(!app.paths.mods_dir().join("ZipMod").exists());

    hold.store(false, Ordering::SeqCst);
    wait_for_import(&mut app, &ctx);
    assert_eq!(toast_text(&app), "Imported mod 'ZipMod' (1 file).");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let texts = frame_texts(&mut app, &ctx);
        if texts.iter().any(|t| t == "ZipMod") {
            assert!(!texts.iter().any(|t| t.starts_with("Importing ")));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "imported mod not listed: {texts:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zip_import_cancel_and_errors_reach_the_player() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = std::env::temp_dir().join(format!("openbf_zip_cancel_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
    let zip_path = dir.join("ZipMod.zip");
    write_mod_zip(&zip_path);
    let mut app = LauncherApp::new(paths, || {});
    app.page = Page::Mods;
    let ctx = egui::Context::default();
    LauncherApp::configure_style(&ctx);

    let hold = Arc::new(AtomicBool::new(true));
    app.spawn_archive_import(zip_path, Some(Arc::clone(&hold)));
    let _ = click_text(&mut app, &ctx, "Cancel");
    assert!(frame_texts(&mut app, &ctx)
        .iter()
        .any(|t| t == "Cancelling..."));
    hold.store(false, Ordering::SeqCst);
    wait_for_import(&mut app, &ctx);
    assert_eq!(toast_text(&app), "Import cancelled.");
    let mods = app.paths.mods_dir();
    let left: Vec<_> = std::fs::read_dir(&mods)
        .map(|rd| rd.filter_map(Result::ok).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");

    let bad = dir.join("Bad.zip");
    std::fs::write(&bad, b"not a zip").unwrap();
    app.start_mod_archive_import(&bad);
    wait_for_import(&mut app, &ctx);
    let toast = toast_text(&app);
    assert!(toast.starts_with("Could not import archive: "), "{toast}");
    assert!(frame_texts(&mut app, &ctx).contains(&toast));
    let _ = std::fs::remove_dir_all(&dir);
}
