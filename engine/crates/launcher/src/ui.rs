//! The launcher window's egui UI: a sidebar of pages beside the page shown.
//!
//! Pure UI state and rendering logic live here so the windowing/wgpu host in
//! `main.rs` stays thin and the layout can be tested headless. Each page
//! lives in its own module below `ui/`.

use crate::build_stamp::{self, Freshness, RebuildReason};
use crate::cache::CacheSummary;
use crate::config::LauncherConfig;
use crate::detect;
use crate::mods_worker::{ModsSnapshot, ModsWorker};
use crate::paths::{open_folder, LauncherPaths};
use crate::runner::{BuildHandle, BuildOutcome, BuildProgress};
use crate::sources::EntryScan;
use crate::updater::{UpdateState, UpdateWorker, WhatsNew, CURRENT_VERSION};
use egui::{Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, Sense, Vec2};
use extensions::profile::{ExtensionProfile, StartupErrorReport, StartupOverrides};
use extensions::registry::ExtensionRegistry;
use extensions::ExtensionManifest;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod game_files;
mod mod_import;
mod options;
mod packs;
mod play;
mod theme;
mod widgets;

pub(crate) use theme::*;
pub(crate) use widgets::*;

/// The window's first size, and the smallest it can be made.
pub const WINDOW_WIDTH: f32 = 980.0;
pub const WINDOW_HEIGHT: f32 = 660.0;
pub const MIN_WINDOW_WIDTH: f32 = 760.0;
pub const MIN_WINDOW_HEIGHT: f32 = 500.0;
const SIDEBAR_WIDTH: f32 = 196.0;
/// How long the note about moved data files stays up.
const MIGRATION_TOAST_SECS: u64 = 15;

/// A finished game files scan and the scan generation it answers.
type ScanResult = (u64, Vec<EntryScan>);

/// Status indicator state for Battlefront / Battlefront II.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotState {
    Missing,
    Building,
    Ready,
}

/// The page shown beside the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Play,
    GameFiles,
    Mods,
    Textures,
    Options,
}

impl Page {
    const ALL: [Page; 5] = [
        Page::Play,
        Page::GameFiles,
        Page::Mods,
        Page::Textures,
        Page::Options,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Play => "Play",
            Page::GameFiles => "Game files",
            Page::Mods => "Mods",
            Page::Textures => "Textures",
            Page::Options => "Options",
        }
    }
}

/// Actions requested by the UI for the window host to execute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostActions {
    pub close: bool,
    pub launch_and_close: bool,
}

/// Top-level launcher application state.
pub struct LauncherApp {
    pub paths: LauncherPaths,
    pub config: LauncherConfig,
    pub page: Page,
    pub game_ready: bool,
    pub built_has_bf1: bool,
    /// Whether the built game matches the installed engine and tools.
    pub freshness: Freshness,
    /// Last freshness check and the file state it saw.
    freshness_cache: Option<(build_stamp::CheckKey, Freshness)>,
    pub extension_catalog: Vec<ExtensionManifest>,
    pub extension_profile: ExtensionProfile,
    pub mods_worker: ModsWorker,
    pub mods_snapshot: ModsSnapshot,
    pub(crate) last_synced_mod_gen: u64,
    pub startup_error: Option<StartupErrorReport>,
    pub whats_new_notice: Option<WhatsNew>,
    pub launch_force_desktop: bool,
    bf1_present: bool,
    bf2_present: bool,
    bf1_cleared: bool,
    bf2_cleared: bool,
    building_with_bf1: bool,
    can_build: bool,
    build: Option<BuildHandle>,
    last_build: Option<BuildProgress>,
    update_worker: UpdateWorker,
    /// A shown-only update state for screenshots and tests (dev builds).
    update_preview: Option<UpdateState>,
    show_update_notes: bool,
    /// What each game files path holds, in list order.
    pub source_scans: Vec<EntryScan>,
    scanning_sources: bool,
    sources_scanned: bool,
    source_scan_gen: u64,
    pending_source_scan: Arc<Mutex<Option<ScanResult>>>,
    cache_summary: CacheSummary,
    pending_cache_summary: Arc<Mutex<Option<CacheSummary>>>,
    pending_cache_clear: Arc<Mutex<Option<Result<(), String>>>>,
    pub(crate) clearing_cache: bool,
    pending_auto_detect: Arc<Mutex<Option<detect::DetectedInstalls>>>,
    show_cache_manager: bool,
    pack_survey: Option<crate::visual_packs::apply::Survey>,
    pending_pack_survey: Arc<Mutex<Option<crate::visual_packs::apply::Survey>>>,
    surveying_packs: bool,
    macos_unwritable: bool,
    health_marked: bool,
    toast: Option<(String, Instant)>,
    archive_import: Option<mod_import::ArchiveImport>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl LauncherApp {
    pub fn new(paths: LauncherPaths, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let mut config = LauncherConfig::load(&paths.config_path);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let mods_worker = ModsWorker::new(Arc::clone(&wake));
        let update_worker = UpdateWorker::new(Arc::clone(&wake));

        let pending_cache_summary: Arc<Mutex<Option<CacheSummary>>> = Arc::new(Mutex::new(None));
        let pending_cache_clear: Arc<Mutex<Option<Result<(), String>>>> =
            Arc::new(Mutex::new(None));
        let pending_auto_detect: Arc<Mutex<Option<detect::DetectedInstalls>>> =
            Arc::new(Mutex::new(None));
        let update_preview = if paths.is_bundled_release() {
            None
        } else {
            play::update_preview_from_env()
        };
        let macos_unwritable = paths.macos_translocated_or_unwritable();
        #[cfg(test)]
        let migration_notice: Option<String> = None;
        #[cfg(not(test))]
        let migration_notice: Option<String>;

        #[cfg(not(test))]
        {
            crate::updater::startup_cleanup_and_rollback(&paths);
            // Older games wrote to openbf_data/game/openbf_data; move it here.
            let moved = extensions::profile::migrate_nested_data(&paths.data_dir);
            if !moved.is_empty() {
                let _ = extensions::profile::log_migration(&paths.data_dir, &moved);
                eprintln!(
                    "launcher: moved {} item(s) from the old game data folder ({} kept aside, {} left)",
                    moved.moved,
                    moved.kept_aside.len(),
                    moved.failed.len()
                );
            }
            migration_notice = moved.player_notice();
            // Zero-friction first run: run PC install auto-detection off the UI
            // thread once so cleared sources are never refilled on restart (R17).
            if !config.auto_detect_done && config.game_paths.is_empty() {
                let slot = Arc::clone(&pending_auto_detect);
                let wake_cb = Arc::clone(&wake);
                std::thread::spawn(move || {
                    let detected = detect::detect_pc_installs();
                    *slot.lock().unwrap() = Some(detected);
                    wake_cb();
                });
            }
            if paths.is_bundled_release()
                && !macos_unwritable
                && UpdateWorker::updates_configured()
            {
                update_worker.check_for_updates(true, paths.data_dir.clone());
            }
            if config.last_seen_version.is_none() {
                config.last_seen_version = Some(CURRENT_VERSION.to_owned());
                if paths.config_path.is_file() {
                    let _ = config.save(&paths.config_path);
                }
            }
        }

        // An older per-game file: write it back as the labelled path list.
        if config.migrated_from_slots {
            config.migrated_from_slots = false;
            let _ = config.save(&paths.config_path);
        }
        let whats_new_notice = load_pending_whats_new(&paths, &config);

        let mut app = Self {
            paths,
            config,
            page: Page::Play,
            game_ready: false,
            built_has_bf1: false,
            freshness: Freshness::Unchecked,
            freshness_cache: None,
            extension_catalog: Vec::new(),
            extension_profile: ExtensionProfile::default(),
            mods_worker,
            mods_snapshot: ModsSnapshot::default(),
            last_synced_mod_gen: 0,
            startup_error: None,
            whats_new_notice,
            launch_force_desktop: false,
            bf1_present: false,
            bf2_present: false,
            bf1_cleared: false,
            bf2_cleared: false,
            building_with_bf1: false,
            can_build: false,
            build: None,
            last_build: None,
            update_worker,
            update_preview,
            show_update_notes: false,
            source_scans: Vec::new(),
            scanning_sources: false,
            sources_scanned: false,
            source_scan_gen: 0,
            pending_source_scan: Arc::new(Mutex::new(None)),
            cache_summary: CacheSummary::default(),
            pending_cache_summary,
            pending_cache_clear,
            clearing_cache: false,
            pending_auto_detect,
            show_cache_manager: false,
            pack_survey: None,
            pending_pack_survey: Arc::new(Mutex::new(None)),
            surveying_packs: false,
            macos_unwritable,
            health_marked: false,
            toast: None,
            archive_import: None,
            wake,
        };
        app.refresh_fs_state();
        if let Some(note) = migration_notice {
            app.show_toast_for(note, MIGRATION_TOAST_SECS);
        }
        app
    }

    /// Re-check cached filesystem flags (called at startup, on source changes,
    /// on build completion, and when the window regains focus — never per frame).
    pub fn refresh_fs_state(&mut self) {
        let built = self.paths.built_status();
        self.game_ready = built.ready;
        self.built_has_bf1 = built.has_bf1;
        self.freshness = build_stamp::check_cached(&self.paths, &mut self.freshness_cache);
        self.bf1_present = self.config.bf1.is_present();
        self.bf2_present = self.config.bf2.is_present();
        self.can_build = self.paths.can_build();
        self.macos_unwritable = self.paths.macos_translocated_or_unwritable();
        self.extension_catalog = self.paths.probe_bundled_extensions();
        self.extension_profile = ExtensionProfile::load(&self.paths.extensions_profile_path());
        self.startup_error = StartupErrorReport::load(&self.paths.startup_error_path());
        self.trigger_cache_summary();
        self.trigger_source_scan();
        self.trigger_mod_scan();
    }

    pub(crate) fn trigger_cache_summary(&self) {
        let cache = self.paths.mod_cache();
        let slot = Arc::clone(&self.pending_cache_summary);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let summary = cache.summarize();
            *slot.lock().unwrap() = Some(summary);
            wake();
        });
    }

    fn poll_background_tasks(&mut self) {
        let summary = self.pending_cache_summary.lock().unwrap().take();
        if let Some(summary) = summary {
            self.cache_summary = summary;
        }
        let clear_res = self.pending_cache_clear.lock().unwrap().take();
        if let Some(res) = clear_res {
            self.clearing_cache = false;
            match res {
                Ok(()) => {
                    self.cache_summary = CacheSummary::default();
                    self.show_toast("Cleared converted mod cache (saves kept)");
                    self.trigger_cache_summary();
                    self.trigger_mod_scan();
                }
                Err(err) => {
                    self.show_toast(err);
                    // Conversions skipped during the clear resume on rescan.
                    self.trigger_mod_scan();
                }
            }
        }
        let survey = self.pending_pack_survey.lock().unwrap().take();
        if let Some(survey) = survey {
            self.surveying_packs = false;
            self.pack_survey = Some(survey);
        }
        let detected = self.pending_auto_detect.lock().unwrap().take();
        if let Some(detected) = detected {
            self.config.auto_detect_done = true;
            let changed = self.add_detected_installs(detected);
            if changed || self.paths.config_path.is_file() {
                self.save_config();
            }
            if changed {
                self.trigger_source_scan();
            }
        }
        self.poll_source_scan();
    }

    /// Called once after the first UI frame is presented so `.healthy` is only
    /// written once the window and GPU renderer actually started (S1).
    pub fn on_first_frame_presented(&mut self) {
        if !self.health_marked {
            self.health_marked = true;
            crate::updater::mark_current_version_healthy(&self.paths);
        }
    }

    pub fn is_installing_update(&self) -> bool {
        self.update_worker.is_installing()
    }

    /// True only during the brief final promote + pointer flip (S7).
    pub fn is_promoting_update(&self) -> bool {
        self.update_worker.is_promoting()
    }

    pub fn cancel_update_if_downloading(&self) {
        if self.update_worker.is_installing() && !self.update_worker.is_promoting() {
            self.update_worker.cancel_download();
        }
    }

    fn save_stock_sources(&self) {
        // Before the first scan the sources are not known yet.
        if !self.sources_scanned {
            return;
        }
        if let Err(e) = self.config.stock_sources().save(&self.paths.data_dir) {
            eprintln!("launcher: writing stock_sources.ron: {e}");
        }
    }

    pub fn cancel_build_if_running(&self) {
        if let Some(handle) = &self.build {
            handle.cancel();
        }
    }

    /// Exit paths: kill setup children and stop a mod import before the
    /// process can end.
    pub fn stop_build_for_exit(&self) {
        self.stop_archive_import_for_exit();
        if let Some(handle) = &self.build {
            handle.cancel_blocking();
        }
    }

    pub(crate) fn save_config(&mut self) {
        self.bf1_present = self.config.bf1.is_present();
        self.bf2_present = self.config.bf2.is_present();
        if let Err(e) = self.config.save(&self.paths.config_path) {
            self.show_toast(format!("Could not save settings: {e}"));
        }
        self.save_stock_sources();
    }

    pub(crate) fn save_extension_profile(&mut self) {
        if let Err(e) = self
            .extension_profile
            .save(&self.paths.extensions_profile_path())
        {
            self.show_toast(format!("Could not save extension settings: {e}"));
        }
    }

    pub(crate) fn clear_startup_error(&mut self) {
        StartupErrorReport::clear(&self.paths.startup_error_path());
        self.startup_error = None;
    }

    pub fn dismiss_whats_new(&mut self) {
        self.whats_new_notice = None;
        let _ = std::fs::remove_file(self.paths.data_dir.join("whats_new.json"));
        self.config.last_seen_version = Some(CURRENT_VERSION.to_owned());
        self.save_config();
    }

    pub fn set_extension_enabled(&mut self, id: &str, enabled: bool) {
        self.extension_profile.set_enabled(id, enabled);
        self.save_extension_profile();
    }

    pub fn resolve_extensions(
        &self,
    ) -> Result<extensions::registry::ActivationPlan, Vec<extensions::registry::ResolutionError>>
    {
        ExtensionRegistry::new(self.extension_catalog.iter().cloned())
            .resolve(&self.extension_profile, &StartupOverrides::default())
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.show_toast_for(msg, 3);
    }

    /// A toast that stays `secs` seconds (long notes the player must read).
    pub fn show_toast_for(&mut self, msg: impl Into<String>, secs: u64) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(secs)));
    }

    fn poll_build(&mut self) {
        let Some(handle) = &self.build else {
            return;
        };
        let snap = handle.snapshot();
        let finished = !snap.running;
        let succeeded = matches!(snap.outcome, Some(BuildOutcome::Succeeded));
        self.last_build = Some(snap);
        if finished {
            self.build = None;
            self.building_with_bf1 = false;
            if succeeded {
                self.bf1_cleared = false;
                self.bf2_cleared = false;
            }
            self.refresh_fs_state();
            if self.page == Page::Textures {
                self.trigger_pack_survey();
            }
        }
    }

    /// Status dot state for Battlefront I:
    /// - Yellow while a build including BF1 is running.
    /// - Red while a BF2-only build is running, when BF1 was cleared, or when not set up.
    /// - Green when the built game includes BF1.
    pub fn bf1_dot_state(&self) -> DotState {
        if self.build.is_some() {
            if self.building_with_bf1 {
                DotState::Building
            } else {
                DotState::Missing
            }
        } else if self.built_has_bf1 && !self.bf1_cleared {
            DotState::Ready
        } else {
            DotState::Missing
        }
    }

    /// Status dot state for Battlefront II:
    /// - Yellow while building.
    /// - Green when the built game is set up and ready.
    /// - Red otherwise.
    pub fn bf2_dot_state(&self) -> DotState {
        if self.build.is_some() {
            DotState::Building
        } else if self.game_ready && !self.bf2_cleared {
            DotState::Ready
        } else {
            DotState::Missing
        }
    }

    /// Install system regular/bold fonts and apply our light theme visuals once.
    pub fn configure_style(ctx: &egui::Context) {
        theme::apply(ctx);
    }

    /// Render one frame of the launcher UI.
    pub fn ui(&mut self, ctx: &egui::Context) -> HostActions {
        let mut actions = HostActions::default();
        self.poll_build();
        self.poll_mods(Some(ctx));
        self.poll_background_tasks();
        self.poll_archive_import(ctx);
        let building = self.build.is_some();
        let updating = self.update_worker.is_busy();
        let installing_update = self.update_worker.is_installing();

        if let Some((_, until)) = &self.toast {
            let now = Instant::now();
            if now >= *until {
                self.toast = None;
            } else {
                ctx.request_repaint_after(until.saturating_duration_since(now));
            }
        }

        egui::SidePanel::left("sidebar")
            .exact_width(SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(true)
            .frame(Frame::new().fill(BG_SIDEBAR).inner_margin(Margin {
                left: 12,
                right: 12,
                top: 24,
                bottom: 16,
            }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("openbf")
                            .font(bold_font(21.0))
                            .color(TEXT_PRIMARY),
                    );
                });
                ui.add_space(22.0);
                for page in Page::ALL {
                    if sidebar_nav_button(ui, page.label(), self.page == page) {
                        if page == Page::Textures && self.page != Page::Textures {
                            self.trigger_pack_survey();
                        }
                        self.page = page;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(format!("v{CURRENT_VERSION}"))
                                .font(regular_font(12.0))
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_MAIN).inner_margin(Margin {
                left: 36,
                right: 36,
                top: 30,
                bottom: 24,
            }))
            .show(ctx, |ui| {
                if self.macos_unwritable {
                    draw_notice_box(
                        ui,
                        ERROR_BG,
                        DOT_MISSING,
                        TEXT_PRIMARY,
                        "Move OpenBF.app to Applications (or a writable folder) before building or updating.",
                    );
                    ui.add_space(10.0);
                }
                match self.page {
                    Page::Play => self.draw_play_page(ui, building, &mut actions),
                    Page::GameFiles => self.draw_game_files_page(ui, building),
                    Page::Mods => self.draw_mods_page(ui),
                    Page::Textures => self.draw_textures_page(ui, building, installing_update),
                    Page::Options => {
                        self.draw_options_page(ui, building, updating, installing_update)
                    }
                }
            });

        if let Some((msg, _)) = &self.toast {
            draw_toast(ctx, msg);
        }

        actions
    }

    /// Start setup (Build game, Rebuild game, or the update rebuild).
    pub(crate) fn start_build(&mut self) {
        let wake = Arc::clone(&self.wake);
        let with_bf1 = self.config.bf1.has_any();
        let handle = BuildHandle::start(&self.paths, &self.config, move || wake());
        self.building_with_bf1 = with_bf1;
        self.last_build = Some(handle.snapshot());
        self.build = Some(handle);
    }

    /// Every condition for starting the game: built, current (or relinkable),
    /// no build, update install or cache clear running, and no mod blocking it.
    pub(crate) fn can_launch(&self) -> bool {
        self.game_ready
            && self.freshness.playable()
            && self.build.is_none()
            && !self.update_worker.is_installing()
            && !self.clearing_cache
            && self.play_blocking_reason().is_none()
    }

    /// The one way to start the game: checks [`Self::can_launch`], relinks when
    /// needed, then asks the host to launch. Returns whether it will launch.
    pub(crate) fn try_launch(&mut self, force_desktop: bool, actions: &mut HostActions) -> bool {
        if !self.can_launch() || !self.prepare_play() {
            return false;
        }
        self.launch_force_desktop = force_desktop;
        actions.launch_and_close = true;
        true
    }

    /// Bring the built game up to the installed engine before Play. Returns
    /// false (with a toast) when it cannot start.
    pub(crate) fn prepare_play(&mut self) -> bool {
        if self.freshness != Freshness::Relink {
            return self.freshness.playable();
        }
        match build_stamp::relink(&self.paths) {
            Ok(()) => {
                self.freshness = Freshness::Current;
                true
            }
            Err(e) => {
                self.freshness = Freshness::Rebuild(RebuildReason::EngineNotSeparable);
                // Keep the answer until the files change.
                if let Some((_, cached)) = &mut self.freshness_cache {
                    *cached = self.freshness.clone();
                }
                self.show_toast(format!("Update needs a rebuild: {e:#}"));
                false
            }
        }
    }
}

fn load_pending_whats_new(paths: &LauncherPaths, config: &LauncherConfig) -> Option<WhatsNew> {
    let prev = config.last_seen_version.as_deref()?;
    if prev == CURRENT_VERSION {
        return None;
    }
    let notes = WhatsNew::load(&paths.data_dir.join("whats_new.json"))
        .filter(|n| n.version.trim_start_matches(['v', 'V']) == CURRENT_VERSION)
        .unwrap_or_else(|| WhatsNew {
            version: format!("v{CURRENT_VERSION}"),
            ..WhatsNew::default()
        });
    Some(notes)
}

fn sidebar_nav_button(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
    let hovered = resp.hovered();
    let bg = if active {
        ACCENT_SOFT
    } else if hovered {
        NAV_HOVER
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, rounded(), bg);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            rounded(),
            egui::Stroke::new(2.0_f32, ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    if active {
        let bar = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 9.0),
            Vec2::new(3.0, rect.height() - 18.0),
        );
        ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
    }
    let (font, color) = if active {
        (bold_font(14.5), ACCENT)
    } else {
        (regular_font(14.5), TEXT_NAV)
    };
    ui.painter().text(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

#[cfg(test)]
mod tests;
