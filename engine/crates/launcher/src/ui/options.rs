//! The Options page: graphics API, map folders, logs, mod cache and the
//! small update check link.

use super::*;
use crate::cache::format_bytes;
use crate::config::GraphicsApi;
use crate::paths::open_folder;
use egui::Stroke;
use std::path::PathBuf;

const LABEL_W: f32 = 140.0;

/// A muted help line under an options row.
fn help(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W + 8.0);
        line(ui, text, 13.0, TEXT_MUTED);
    });
}

impl LauncherApp {
    pub(super) fn draw_options_page(
        &mut self,
        ui: &mut egui::Ui,
        building: bool,
        updating: bool,
        installing_update: bool,
    ) {
        page_title(ui, "Options", "");
        let mut changed = false;

        ui.horizontal(|ui| {
            row_label(ui, "Graphics API", LABEL_W);
            let supported = GraphicsApi::supported_on_host();
            let labels: Vec<&str> = supported.iter().map(|a| a.label()).collect();
            let cur_idx = supported
                .iter()
                .position(|a| *a == self.config.graphics_api)
                .unwrap_or(0);
            if let Some(new_idx) =
                dropdown_picker(ui, "graphics_api", 180.0, &labels, cur_idx, true)
            {
                self.config.graphics_api = supported[new_idx];
                changed = true;
            }
        });
        ui.add_space(20.0);

        ui.horizontal(|ui| {
            row_label(ui, "Map folders", LABEL_W);
            let enabled = self.config.group_maps_by_source;
            if extension_toggle(ui, "group_maps_by_source", enabled, true) {
                self.config.group_maps_by_source = !enabled;
                changed = true;
            }
        });
        help(
            ui,
            "Group Instant Action maps by Battlefront, Battlefront II and each mod",
        );
        ui.add_space(20.0);

        ui.horizontal(|ui| {
            row_label(ui, "Desktop shortcut", LABEL_W);
            let enabled = !self.config.desktop_shortcut_off;
            if extension_toggle(ui, "desktop_shortcut", enabled, true) {
                self.config.desktop_shortcut_off = enabled;
                changed = true;
                if enabled {
                    crate::app_icons::remove_shortcuts(&|_| {});
                }
            }
        });
        help(
            ui,
            "Add openbf to the app menu or Start Menu after each build",
        );
        ui.add_space(20.0);

        ui.horizontal(|ui| {
            row_label(ui, "Logs", LABEL_W);
            if flat_button(ui, "Open logs folder", Vec2::new(150.0, 34.0), true) {
                let (folder, note) = logs_folder_to_open(&self.paths);
                match open_folder(&folder) {
                    Ok(()) => {
                        if let Some(note) = note {
                            self.show_toast(note);
                        }
                    }
                    Err(e) => self.show_toast(format!("{e}")),
                }
            }
        });
        ui.add_space(20.0);

        // Portable mod cache row (all data stays inside openbf_data/mod_cache/).
        let cache_busy = building
            || installing_update
            || self.clearing_cache
            || self.mods_snapshot.converting_id.is_some();
        ui.horizontal(|ui| {
            row_label(ui, "Mod cache", LABEL_W);
            let toggle_label = if self.show_cache_manager {
                "Hide cache"
            } else {
                "Manage cache"
            };
            if flat_button(ui, toggle_label, Vec2::new(150.0, 34.0), !cache_busy) {
                self.show_cache_manager = !self.show_cache_manager;
                if self.show_cache_manager {
                    self.trigger_cache_summary();
                }
            }
            ui.add_space(4.0);
            let total_label = if self.cache_summary.total_bytes() == 0 {
                "Empty".to_owned()
            } else {
                format!(
                    "{} ({} files)",
                    format_bytes(self.cache_summary.total_bytes()),
                    self.cache_summary.mod_cache_files
                )
            };
            line(ui, total_label, 13.0, TEXT_MUTED);
        });
        if self.show_cache_manager {
            ui.add_space(10.0);
            self.draw_cache_manager_panel(ui, cache_busy);
        }

        // Updates: the version and a small check link. Installing happens
        // from the banner on the Play page.
        if self.updates_shown() {
            ui.add_space(20.0);
            let state = self.update_state();
            ui.horizontal(|ui| {
                row_label(ui, "Updates", LABEL_W);
                line(ui, format!("openbf v{CURRENT_VERSION}"), 14.0, TEXT_PRIMARY);
                ui.add_space(8.0);
                let (status, color) = match &state {
                    UpdateState::Checking => ("Checking...".to_owned(), TEXT_MUTED),
                    UpdateState::UpToDate => ("Up to date".to_owned(), DOT_READY),
                    UpdateState::Available(info) => {
                        (format!("{} is available - see Play", info.tag), ACCENT)
                    }
                    UpdateState::Installing(_) => ("Installing - see Play".to_owned(), ACCENT),
                    UpdateState::InstalledRestartRequired(_) => {
                        ("Restart to finish".to_owned(), DOT_READY)
                    }
                    UpdateState::Failed(err) => (truncate_banner_text(err, 80), DOT_MISSING),
                    UpdateState::Idle => (String::new(), TEXT_MUTED),
                };
                let idle = matches!(
                    state,
                    UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed(_)
                );
                if idle
                    && link_button(
                        ui,
                        "Check for updates",
                        13.5,
                        !building && !updating && !self.macos_unwritable,
                    )
                {
                    self.check_for_updates_now();
                }
                if !status.is_empty() {
                    line(ui, status, 13.0, color);
                }
            });
        }

        if changed {
            self.save_config();
        }
    }

    fn draw_cache_manager_panel(&mut self, ui: &mut egui::Ui, busy: bool) {
        let cache = self.paths.mod_cache();
        let width = ui.available_width();
        Frame::new()
            .fill(BG_SIDEBAR)
            .stroke(Stroke::new(1.0_f32, BORDER_SIDEBAR))
            .corner_radius(rounded())
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width((width - 24.0).max(160.0));
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Converted mod cache (openbf_data/mod_cache)")
                            .font(bold_font(13.5))
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let has_data = self.cache_summary.total_bytes() > 0;
                        let btn_label = if self.clearing_cache {
                            "Clearing..."
                        } else {
                            "Clear cache"
                        };
                        if flat_button(ui, btn_label, Vec2::new(104.0, 30.0), !busy && has_data) {
                            self.clearing_cache = true;
                            let slot = Arc::clone(&self.pending_cache_clear);
                            let wake = Arc::clone(&self.wake);
                            std::thread::spawn(move || {
                                let res = cache.clear().map_err(|e| format!("{e}"));
                                *slot.lock().unwrap() = Some(res);
                                wake();
                            });
                        }
                    });
                });

                ui.add_space(4.0);
                let msg = if self.cache_summary.mod_cache_bytes == 0 {
                    "No converted mod files cached yet.".to_owned()
                } else {
                    format!(
                        "{} across {} cached file(s). Clearing forces mods to reconvert next launch.",
                        format_bytes(self.cache_summary.mod_cache_bytes),
                        self.cache_summary.mod_cache_files
                    )
                };
                ui.label(
                    egui::RichText::new(msg)
                        .font(regular_font(13.0))
                        .color(TEXT_MUTED),
                );
            });
    }
}

/// The folder "Open logs folder" opens, and a note when it is not the logs
/// folder (before the first session, open the data folder and say what is there).
pub(crate) fn logs_folder_to_open(paths: &LauncherPaths) -> (PathBuf, Option<String>) {
    let has_files =
        |dir: &std::path::Path| std::fs::read_dir(dir).is_ok_and(|mut rd| rd.next().is_some());
    if has_files(&paths.logs_dir) {
        return (paths.logs_dir.clone(), None);
    }
    let found: Vec<&str> = [
        ("playtest", "playtest (black box)"),
        ("session_stats", "session_stats (round stats)"),
    ]
    .into_iter()
    .filter(|(dir, _)| has_files(&paths.data_dir.join(dir)))
    .map(|(_, label)| label)
    .collect();
    let first = "No session logs yet.";
    let rest = if found.is_empty() {
        "Opened the data folder.".to_owned()
    } else {
        format!("Opened the data folder: {}.", found.join(", "))
    };
    (paths.data_dir.clone(), Some(format!("{first} {rest}")))
}
