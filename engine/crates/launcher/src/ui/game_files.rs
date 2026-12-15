//! The Game files page: the player's labelled list of folders and disc
//! images, and what the launcher found in each.

use super::*;
use crate::config::{GamePath, Platform};
use crate::pipeline::scan::GameId;
use crate::sources::{self, CopyUse, EntryScan};
use std::path::{Path, PathBuf};

impl LauncherApp {
    /// Scan every game files path off the UI thread. A newer scan replaces
    /// one still running.
    pub(crate) fn trigger_source_scan(&mut self) {
        self.source_scan_gen += 1;
        self.scanning_sources = true;
        let generation = self.source_scan_gen;
        let roots: Vec<PathBuf> = self
            .config
            .game_paths
            .iter()
            .map(|g| g.path.clone())
            .collect();
        let slot = Arc::clone(&self.pending_source_scan);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let scans: Vec<EntryScan> = roots.iter().map(|r| sources::scan_path(r)).collect();
            *slot.lock().unwrap() = Some((generation, scans));
            wake();
        });
    }

    /// Take a finished scan: pick the copies the build uses.
    pub(crate) fn poll_source_scan(&mut self) {
        let Some((generation, mut scans)) = self.pending_source_scan.lock().unwrap().take() else {
            return;
        };
        if generation != self.source_scan_gen {
            return;
        }
        // A running build keeps the sources it started with; take this after.
        if self.build.is_some() {
            self.pending_source_scan
                .lock()
                .unwrap()
                .replace((generation, scans));
            return;
        }
        let selection = sources::select(&mut scans);
        let changed = selection.bf1 != self.config.bf1
            || selection.bf2 != self.config.bf2
            || selection.dlc_dir != self.config.dlc_dir;
        self.config.apply_selection(selection);
        self.source_scans = scans;
        self.scanning_sources = false;
        self.sources_scanned = true;
        if changed {
            // The file keeps the copies in use for older launchers.
            self.save_config();
        } else {
            self.bf1_present = self.config.bf1.is_present();
            self.bf2_present = self.config.bf2.is_present();
            self.save_stock_sources();
        }
    }

    /// Add PC installs found by [`detect::detect_pc_installs`] that are not
    /// listed yet. True when the list changed.
    pub(crate) fn add_detected_installs(&mut self, detected: detect::DetectedInstalls) -> bool {
        let mut changed = false;
        for (path, label) in [
            (detected.bf2, "Battlefront II PC"),
            (detected.bf1, "Battlefront PC"),
        ] {
            if let Some(path) = path {
                changed |= self.add_game_path(path, label.to_owned());
            }
        }
        changed
    }

    /// Add `path` to the list unless it is there already.
    fn add_game_path(&mut self, path: PathBuf, label: String) -> bool {
        if self.config.game_paths.iter().any(|g| g.path == path) {
            return false;
        }
        self.config.game_paths.push(GamePath { label, path });
        true
    }

    fn add_picked(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else {
            return;
        };
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if self.add_game_path(path, label) {
            self.game_paths_changed();
        } else {
            self.show_toast("That path is already in the list");
        }
    }

    /// Save and rescan after the player changed the list.
    pub(super) fn game_paths_changed(&mut self) {
        self.bf1_cleared = false;
        self.bf2_cleared = false;
        if self.config.game_paths.is_empty() {
            // Else the saved copies would be converted back into the list.
            self.config.apply_selection(sources::Selection::default());
        }
        self.save_config();
        self.trigger_source_scan();
    }

    pub(super) fn draw_game_files_page(&mut self, ui: &mut egui::Ui, building: bool) {
        page_title(
            ui,
            "Game files",
            "Add the folders and disc images that hold your games. A folder can hold \
             several: PS2 or Xbox disc images, a PC install, the Xbox DLC pack. \
             openbf looks inside each one and only reads them.",
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if primary_button(ui, "Add folder", Vec2::new(118.0, 34.0), !building) {
                self.add_picked(pick_folder("Add a folder with your game files"));
            }
            if flat_button(ui, "Add disc image", Vec2::new(132.0, 34.0), !building) {
                self.add_picked(pick_disc_image("Add a disc image"));
            }
            if flat_button(ui, "Find PC installs", Vec2::new(142.0, 34.0), !building) {
                if self.add_detected_installs(detect::detect_pc_installs()) {
                    self.game_paths_changed();
                    self.show_toast("Added the PC installs found");
                } else {
                    self.show_toast("No new Steam, GOG or EA Battlefront installs found");
                }
            }
            if self.scanning_sources {
                ui.add_space(8.0);
                ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                line(ui, "Checking...", 13.0, TEXT_MUTED);
            }
        });
        ui.add_space(16.0);

        let footer_h = 56.0;
        let list_h = (ui.available_height() - footer_h).max(80.0);
        let width = ui.available_width();
        let mut remove = None;
        let mut renamed = false;
        egui::ScrollArea::vertical()
            .id_salt("game_files_list")
            .max_height(list_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(width - 12.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                if self.config.game_paths.is_empty() {
                    line(
                        ui,
                        "No game files yet. Add a folder or a disc image to start.",
                        14.0,
                        TEXT_MUTED,
                    );
                }
                for index in 0..self.config.game_paths.len() {
                    let path = self.config.game_paths[index].path.clone();
                    let scan = self.source_scans.iter().find(|s| s.root == path).cloned();
                    card_frame().show(ui, |ui| {
                        ui.set_width(width - 46.0);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal(|ui| {
                            let edit = egui::TextEdit::singleline(
                                &mut self.config.game_paths[index].label,
                            )
                            .hint_text("Name this path")
                            .font(bold_font(15.0))
                            .desired_width((width - 200.0).clamp(160.0, 360.0))
                            .margin(Margin::symmetric(6, 4));
                            if ui.add_enabled(!building, edit).changed() {
                                renamed = true;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if flat_button(ui, "Remove", Vec2::new(84.0, 30.0), !building) {
                                    remove = Some(index);
                                }
                            });
                        });
                        line(ui, path.to_string_lossy(), 12.5, TEXT_MUTED);
                        ui.add_space(4.0);
                        draw_scan(ui, &path, scan.as_ref());
                    });
                }
            });
        if renamed {
            if let Err(e) = self.config.save(&self.paths.config_path) {
                self.show_toast(format!("Could not save settings: {e}"));
            }
        }
        if let Some(index) = remove {
            self.config.game_paths.remove(index);
            self.game_paths_changed();
        }

        ui.add_space(12.0);
        self.draw_selection_summary(ui);
    }

    /// One line on what the build will use, or what is missing.
    fn draw_selection_summary(&self, ui: &mut egui::Ui) {
        if !self.sources_scanned {
            return;
        }
        if !self.config.bf2.has_any() {
            line(
                ui,
                "Battlefront II is required to build. Add a folder or disc image that holds it.",
                13.5,
                DOT_MISSING,
            );
            return;
        }
        let mut parts = Vec::new();
        for (game, source) in [
            (GameId::Bf2, &self.config.bf2),
            (GameId::Bf1, &self.config.bf1),
        ] {
            if !source.has_any() {
                continue;
            }
            let extras: Vec<&str> = source
                .sources()
                .filter(|(p, _)| *p != source.platform)
                .map(|(p, _)| platform_copy(p))
                .collect();
            let mut text = format!(
                "{} from the {}",
                sources::game_name(game),
                platform_copy(source.platform)
            );
            if !extras.is_empty() {
                text.push_str(&format!(" (and the {})", extras.join(" and ")));
            }
            parts.push(text);
        }
        if self.config.dlc_dir.is_some() {
            parts.push("the Xbox DLC heroes".to_owned());
        }
        line(
            ui,
            format!("The build uses {}.", parts.join(", ")),
            13.5,
            TEXT_NAV,
        );
    }
}

/// The copies one game is built from, main first, e.g.
/// "PS2 disc image + PC install"; `None` when there are none.
pub(super) fn source_summary(source: &crate::config::SourceConfig) -> Option<String> {
    if !source.has_any() {
        return None;
    }
    let mut parts = vec![platform_copy(source.platform)];
    parts.extend(
        source
            .sources()
            .filter(|(p, _)| *p != source.platform)
            .map(|(p, _)| platform_copy(p)),
    );
    Some(parts.join(" + "))
}

fn platform_copy(platform: Platform) -> &'static str {
    match platform {
        Platform::Ps2 => "PS2 disc image",
        Platform::Xbox => "Xbox disc image",
        Platform::Pc => "PC install",
    }
}

/// What one path holds, one short line per copy.
fn draw_scan(ui: &mut egui::Ui, root: &Path, scan: Option<&EntryScan>) {
    let Some(scan) = scan else {
        line(ui, "Checking...", 13.0, TEXT_MUTED);
        return;
    };
    if scan.missing {
        line(
            ui,
            "Not found. Is the drive connected, or was the folder moved?",
            13.5,
            DOT_MISSING,
        );
        return;
    }
    if scan.copies.is_empty() && scan.skipped.is_empty() {
        line(
            ui,
            "Nothing openbf can use was found here.",
            13.5,
            TEXT_MUTED,
        );
    }
    for copy in &scan.copies {
        ui.horizontal(|ui| {
            let (dot, tag) = match copy.used {
                CopyUse::Main => (DOT_READY, "used"),
                CopyUse::Extra => (DOT_READY, "used for extras"),
                CopyUse::Used => (DOT_READY, "used"),
                CopyUse::Duplicate => (
                    Color32::from_rgb(0xc4, 0xc8, 0xce),
                    "not used: another copy comes first",
                ),
            };
            let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 20.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, dot);
            ui.label(
                egui::RichText::new(copy.title())
                    .font(regular_font(14.0))
                    .color(TEXT_PRIMARY),
            );
            line(
                ui,
                format!("({})  {tag}", sources::shown_below(root, &copy.path)),
                13.0,
                TEXT_MUTED,
            );
        });
    }
    for skip in &scan.skipped {
        line(
            ui,
            format!(
                "Not used: {} is {}",
                sources::shown_below(root, &skip.path),
                skip.why
            ),
            13.0,
            DOT_BUILDING,
        );
    }
    if scan.cut_short {
        line(
            ui,
            "Stopped looking after many folders. Add a smaller folder to see everything.",
            13.0,
            DOT_BUILDING,
        );
    }
}
