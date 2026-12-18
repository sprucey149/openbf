//! The Textures page: optional texture packs from `openbf_data/visual_packs/`.

use super::*;
use crate::visual_packs::apply::{packs_dir, survey, PackRow};

impl LauncherApp {
    /// Check the player's packs against the built game off the UI thread.
    pub(crate) fn trigger_pack_survey(&mut self) {
        if self.surveying_packs {
            return;
        }
        self.surveying_packs = true;
        let paths = self.paths.clone();
        let disabled = self.config.disabled_visual_packs.clone();
        let slot = Arc::clone(&self.pending_pack_survey);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let result = survey(&paths, &disabled);
            *slot.lock().unwrap() = Some(result);
            wake();
        });
    }

    fn set_pack_enabled(&mut self, name: &str, enabled: bool) {
        if enabled {
            self.config.disabled_visual_packs.remove(name);
        } else {
            self.config.disabled_visual_packs.insert(name.to_owned());
        }
        self.save_config();
        self.trigger_pack_survey();
    }

    pub(super) fn draw_textures_page(
        &mut self,
        ui: &mut egui::Ui,
        building: bool,
        installing_update: bool,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Texture packs")
                    .font(bold_font(22.0))
                    .color(TEXT_PRIMARY),
            );
            if self.surveying_packs {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Checking...")
                        .font(regular_font(12.0))
                        .color(TEXT_MUTED),
                );
            }
        });
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Optional. Put texture pack folders in openbf_data/visual_packs, then apply them. \
                     Switching every pack off and applying gives back the original look.",
                )
                .font(regular_font(12.0))
                .color(TEXT_MUTED),
            )
            .wrap(),
        );
        ui.add_space(14.0);

        let survey = self.pack_survey.clone().unwrap_or_default();
        let busy = building || installing_update || self.surveying_packs;
        let can_apply = self.game_ready
            && survey.game_built
            && !survey.blocked
            && self.can_build
            && !self.macos_unwritable;
        ui.horizontal(|ui| {
            if building {
                if flat_button(ui, "Cancel", Vec2::new(104.0, 32.0), true) {
                    self.cancel_build_if_running();
                }
            } else if primary_button(
                ui,
                "Apply packs",
                Vec2::new(112.0, 32.0),
                can_apply && !busy && survey.needs_apply,
            ) {
                let wake = Arc::clone(&self.wake);
                let handle =
                    BuildHandle::start_apply_packs(&self.paths, &self.config, move || wake());
                self.building_with_bf1 = self.built_has_bf1;
                self.last_build = Some(handle.snapshot());
                self.build = Some(handle);
            }
            ui.add_space(8.0);
            if flat_button(ui, "Open folder", Vec2::new(98.0, 32.0), true) {
                let dir = packs_dir(&self.paths);
                let opened = std::fs::create_dir_all(&dir)
                    .map_err(anyhow::Error::from)
                    .and_then(|()| open_folder(&dir));
                if let Err(e) = opened {
                    self.show_toast(format!("{e}"));
                }
            }
            ui.add_space(8.0);
            if flat_button(ui, "Rescan", Vec2::new(80.0, 32.0), !busy) {
                self.trigger_pack_survey();
            }
            ui.add_space(10.0);
            let (text, color) = pack_status(&survey, self.game_ready, self.pack_survey.is_some());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(regular_font(12.0))
                        .color(color),
                )
                .truncate(),
            );
        });

        if let Some(snap) = &self.last_build {
            if building || snap.outcome.is_some() {
                ui.add_space(8.0);
                let text = match &snap.outcome {
                    Some(BuildOutcome::Succeeded) => snap.step_label.clone(),
                    Some(BuildOutcome::Cancelled) => "Cancelled.".to_owned(),
                    Some(BuildOutcome::Failed(err)) => format!("Failed: {err}"),
                    None => format!(
                        "Step {}/{}: {}",
                        snap.step_index, snap.step_total, snap.step_label
                    ),
                };
                let color = outcome_color(snap.outcome.as_ref(), TEXT_PRIMARY);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .font(regular_font(12.0))
                            .color(color),
                    )
                    .truncate(),
                );
            }
        }

        if let Some(err) = &survey.error {
            ui.add_space(10.0);
            draw_notice_box(
                ui,
                Color32::from_rgb(0xfd, 0xf3, 0xf2),
                DOT_MISSING,
                TEXT_PRIMARY,
                err,
            );
        }

        ui.add_space(12.0);
        if survey.rows.is_empty() {
            if self.pack_survey.is_some() && survey.error.is_none() {
                ui.label(
                    egui::RichText::new("No texture packs found.")
                        .font(regular_font(12.5))
                        .color(TEXT_MUTED),
                );
            }
            return;
        }
        let mut toggled: Option<(String, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt("texture_packs")
            .max_height(ui.available_height() - 24.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for row in &survey.rows {
                    ui.horizontal(|ui| {
                        if extension_toggle(ui, &row.name, row.enabled, !busy) {
                            toggled = Some((row.name.clone(), !row.enabled));
                        }
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&row.name)
                                    .font(regular_font(12.5))
                                    .color(TEXT_PRIMARY),
                            )
                            .truncate(),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(44.0);
                        ui.label(
                            egui::RichText::new(row_counts(row, survey.game_built))
                                .font(regular_font(11.5))
                                .color(TEXT_MUTED),
                        );
                    });
                    if let Some(err) = &row.error {
                        ui.horizontal(|ui| {
                            ui.add_space(44.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(err)
                                        .font(regular_font(11.5))
                                        .color(DOT_MISSING),
                                )
                                .wrap(),
                            );
                        });
                    }
                    ui.add_space(8.0);
                }
            });
        if let Some((name, enabled)) = toggled {
            self.set_pack_enabled(&name, enabled);
        }
    }
}

/// One line under a pack's name.
pub(crate) fn row_counts(row: &PackRow, game_built: bool) -> String {
    if !row.enabled {
        return "Off".to_owned();
    }
    if !game_built {
        return "Build the game to check this pack".to_owned();
    }
    let mut parts = vec![
        format!("{} installed", row.installed),
        format!("{} missing", row.missing),
        format!("{} mismatch", row.mismatch),
    ];
    if row.duplicate > 0 {
        parts.push(format!("{} conflict", row.duplicate));
    }
    if row.invalid > 0 {
        parts.push(format!("{} invalid", row.invalid));
    }
    if row.look {
        parts.push("look data".to_owned());
    }
    parts.join(" · ")
}

/// The status beside the buttons.
fn pack_status(
    survey: &crate::visual_packs::apply::Survey,
    game_ready: bool,
    checked: bool,
) -> (String, Color32) {
    if !checked {
        return (String::new(), TEXT_MUTED);
    }
    if !game_ready || !survey.game_built {
        return ("Build the game first".to_owned(), TEXT_MUTED);
    }
    if survey.blocked {
        return ("Fix the errors below to apply".to_owned(), DOT_MISSING);
    }
    if survey.needs_apply {
        return ("Changes not applied yet".to_owned(), DOT_BUILDING);
    }
    let text = if survey.applied_files == 0 {
        "Up to date (original textures)".to_owned()
    } else {
        format!("Up to date ({} files replaced)", survey.applied_files)
    };
    (text, DOT_READY)
}
