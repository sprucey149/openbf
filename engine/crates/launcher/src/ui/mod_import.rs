//! Mods tab footer and the background .zip mod import.
//!
//! The unpack runs on its own thread so a large archive never freezes the
//! window. The footer shows a progress bar and a Cancel button meanwhile;
//! the result (or the error) arrives as a toast.

use super::{flat_button, pick_mod_archive, regular_font, LauncherApp, BG_SIDEBAR, DOT_BUILDING};
use super::{TEXT_MUTED, TEXT_PRIMARY};
use crate::mod_archive::{import_zip_mod_controlled, ArchiveLimits, ImportControl, ImportedMod};
use crate::paths::open_folder;
use egui::{Align, CornerRadius, Layout, Rect, Sense, Vec2};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long an import error toast stays up.
const IMPORT_ERROR_TOAST_SECS: u64 = 8;

/// One running (or just finished) archive import.
pub(crate) struct ArchiveImport {
    archive_name: String,
    control: Arc<ImportControl>,
    result: Arc<Mutex<Option<Result<ImportedMod, String>>>>,
}

impl ArchiveImport {
    fn finished(&self) -> bool {
        self.result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

impl Drop for ArchiveImport {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl LauncherApp {
    /// Start importing a mod .zip on a worker thread. Returns at once; the
    /// result shows as a toast and the mod list refreshes on success.
    pub fn start_mod_archive_import(&mut self, archive_path: &Path) {
        self.spawn_archive_import(archive_path.to_path_buf(), None);
    }

    /// True while an import is unpacking.
    pub fn is_importing_mod_archive(&self) -> bool {
        self.archive_import.is_some()
    }

    /// hold (tests only pass one) keeps the worker waiting before it starts.
    pub(crate) fn spawn_archive_import(
        &mut self,
        archive_path: PathBuf,
        hold: Option<Arc<AtomicBool>>,
    ) {
        if self.archive_import.is_some() {
            return;
        }
        let archive_name = archive_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| archive_path.display().to_string());
        let control = Arc::new(ImportControl::default());
        let result = Arc::new(Mutex::new(None));
        let mods_dir = self.paths.mods_dir();
        let (control_bg, result_bg) = (Arc::clone(&control), Arc::clone(&result));
        let wake = Arc::clone(&self.wake);
        let spawned = std::thread::Builder::new()
            .name("launcher-mod-import".into())
            .spawn(move || {
                while hold.as_ref().is_some_and(|h| h.load(Ordering::SeqCst)) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let res = import_zip_mod_controlled(
                    &archive_path,
                    &mods_dir,
                    ArchiveLimits::default(),
                    &control_bg,
                )
                .map_err(|e| format!("{e:#}"));
                *result_bg.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                wake();
            });
        if let Err(e) = spawned {
            self.show_toast_for(
                format!("Could not import archive: {e}"),
                IMPORT_ERROR_TOAST_SECS,
            );
            return;
        }
        self.archive_import = Some(ArchiveImport {
            archive_name,
            control,
            result,
        });
    }

    /// Cancel a running import (it removes what it unpacked).
    pub fn cancel_mod_archive_import(&self) {
        if let Some(job) = &self.archive_import {
            job.control.cancel();
        }
    }

    /// Exit path: cancel and wait briefly so no staging folder is left.
    pub(crate) fn stop_archive_import_for_exit(&self) {
        let Some(job) = &self.archive_import else {
            return;
        };
        job.control.cancel();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !job.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Called every frame: report a finished import, keep the bar moving.
    pub(crate) fn poll_archive_import(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.archive_import else {
            return;
        };
        let res = job.result.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(res) = res else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        let cancelled = job.control.is_cancelled();
        self.archive_import = None;
        match res {
            Ok(imported) => {
                self.refresh_fs_state();
                let s = if imported.files == 1 { "" } else { "s" };
                self.show_toast(format!(
                    "Imported mod '{}' ({} file{s}).",
                    imported.folder_name, imported.files
                ));
            }
            Err(_) if cancelled => self.show_toast("Import cancelled."),
            Err(err) => self.show_toast_for(
                format!("Could not import archive: {err}"),
                IMPORT_ERROR_TOAST_SECS,
            ),
        }
    }

    pub(crate) fn draw_mods_footer_actions(&mut self, ui: &mut egui::Ui, mods_dir: &Path) {
        let busy = self.archive_import.is_some();
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if flat_button(ui, "Open Mods Folder", Vec2::new(124.0, 26.0), true) {
                    if let Err(e) = open_folder(mods_dir) {
                        self.show_toast(format!("Could not open mods folder: {e}"));
                    }
                }
                if flat_button(ui, "Import Archive...", Vec2::new(118.0, 26.0), !busy) {
                    if let Some(path) = pick_mod_archive("Import Mod Archive (.zip)") {
                        self.start_mod_archive_import(&path);
                    }
                }
                if flat_button(ui, "Refresh", Vec2::new(72.0, 26.0), true) {
                    self.refresh_fs_state();
                }
            });
            if busy {
                self.draw_archive_import_progress(ui);
            }
        });
    }

    /// Bottom-up: the text row with Cancel, then the bar above it.
    fn draw_archive_import_progress(&mut self, ui: &mut egui::Ui) {
        let Some(job) = &self.archive_import else {
            return;
        };
        let (done, total) = job.control.progress();
        let frac = if total == 0 {
            0.0
        } else {
            (done as f64 / total as f64).clamp(0.0, 1.0) as f32
        };
        let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
        let msg = if total == 0 {
            format!("Importing {}: checking archive...", job.archive_name)
        } else {
            format!(
                "Importing {}: {:.0}% ({:.1} of {:.1} MB)",
                job.archive_name,
                frac * 100.0,
                mb(done),
                mb(total)
            )
        };
        let mut cancel = false;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(msg)
                    .font(regular_font(11.5))
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                cancel = flat_button(ui, "Cancel", Vec2::new(62.0, 22.0), true);
            });
        });
        let width = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::ZERO, BG_SIDEBAR);
        let fill = Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, bar.height()));
        ui.painter()
            .rect_filled(fill, CornerRadius::ZERO, DOT_BUILDING);
        if job.control.is_cancelled() {
            ui.label(
                egui::RichText::new("Cancelling...")
                    .font(regular_font(11.0))
                    .color(TEXT_MUTED),
            );
        }
        if cancel {
            self.cancel_mod_archive_import();
        }
    }
}
