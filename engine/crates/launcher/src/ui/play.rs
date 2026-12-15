//! The Play page (the home page): the update banner, the game's build
//! status with the Play and Build buttons, and the build's progress.

use super::*;
use egui::Stroke;

/// The env var that shows a made-up update in a dev build, for screenshots:
/// "available", "installing", "restart" or "failed". A bundled release
/// ignores it.
pub(crate) const UPDATE_PREVIEW_ENV: &str = "OPENBF_LAUNCHER_PREVIEW_UPDATE";

/// The update state `OPENBF_LAUNCHER_PREVIEW_UPDATE` asks for, if any.
pub(crate) fn update_preview_from_env() -> Option<UpdateState> {
    let stage = std::env::var(UPDATE_PREVIEW_ENV).ok()?;
    preview_state(&stage)
}

fn preview_release() -> crate::updater::ReleaseInfo {
    crate::updater::ReleaseInfo {
        tag: "v9.9.0".to_owned(),
        version: crate::updater::SemVer::parse("9.9.0").expect("valid version"),
        html_url: String::new(),
        asset_name: String::new(),
        asset_url: String::new(),
        checksums_url: String::new(),
        checksums_sig_url: String::new(),
        manifest_url: String::new(),
        whats_new: WhatsNew {
            version: "v9.9.0".to_owned(),
            added: vec![
                "Example new feature line".to_owned(),
                "Another example line".to_owned(),
            ],
            fixed: vec!["Example fixed line".to_owned()],
        },
    }
}

pub(crate) fn preview_state(stage: &str) -> Option<UpdateState> {
    Some(match stage {
        "available" => UpdateState::Available(Box::new(preview_release())),
        "installing" => UpdateState::Installing("Downloading v9.9.0... 42%".to_owned()),
        "restart" => UpdateState::InstalledRestartRequired("v9.9.0".to_owned()),
        "failed" => UpdateState::Failed("could not reach the update server".to_owned()),
        _ => return None,
    })
}

/// The tag shown as "openbf vX.Y.Z".
fn shown_tag(tag: &str) -> String {
    if tag.starts_with(['v', 'V']) {
        tag.to_owned()
    } else {
        format!("v{tag}")
    }
}

impl LauncherApp {
    /// The update state shown: the preview when one is set, else the worker's.
    pub(crate) fn update_state(&self) -> UpdateState {
        self.update_preview
            .clone()
            .unwrap_or_else(|| self.update_worker.snapshot())
    }

    /// True when this launcher can update itself (or shows a preview).
    pub(crate) fn updates_shown(&self) -> bool {
        self.update_preview.is_some()
            || (self.paths.is_bundled_release() && UpdateWorker::updates_configured())
    }

    /// Ask the update server again (Options link and the retry button).
    pub(crate) fn check_for_updates_now(&mut self) {
        if self.update_preview.is_some() {
            self.update_preview = preview_state("available");
            return;
        }
        self.update_worker
            .check_for_updates(false, self.paths.data_dir.clone());
    }

    fn install_update(&mut self, info: crate::updater::ReleaseInfo) {
        if self.update_preview.is_some() {
            self.update_preview = preview_state("installing");
            return;
        }
        self.update_worker.install_update(self.paths.clone(), info);
    }

    /// The single update banner at the top of the Play page: an available
    /// update, its install progress, the restart note, or a failure.
    fn draw_update_banner(&mut self, ui: &mut egui::Ui, building: bool, actions: &mut HostActions) {
        let state = self.update_state();
        let (fill, border) = match &state {
            UpdateState::Available(_) | UpdateState::Installing(_) => (ACCENT_SOFT, ACCENT),
            UpdateState::InstalledRestartRequired(_) => (OK_BG, DOT_READY),
            UpdateState::Failed(_) => (ERROR_BG, DOT_MISSING),
            _ => return,
        };
        let width = ui.available_width();
        Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(rounded())
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width((width - 30.0).max(200.0));
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                let row = Vec2::new(ui.available_width(), 32.0);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    match &state {
                        UpdateState::Available(info) => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "openbf {} is available",
                                    shown_tag(&info.tag)
                                ))
                                .font(bold_font(14.0))
                                .color(TEXT_PRIMARY),
                            );
                            if !info.whats_new.is_empty() {
                                ui.label(egui::RichText::new("-").color(TEXT_MUTED));
                                let label = if self.show_update_notes {
                                    "Hide what's new"
                                } else {
                                    "What's new"
                                };
                                if link_button(ui, label, 14.0, true) {
                                    self.show_update_notes = !self.show_update_notes;
                                }
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let can = !building && !self.macos_unwritable;
                                if primary_button(ui, "Install", Vec2::new(96.0, 32.0), can) {
                                    self.install_update((**info).clone());
                                }
                            });
                        }
                        UpdateState::Installing(msg) => {
                            ui.add(egui::Spinner::new().size(16.0).color(ACCENT));
                            ui.label(
                                egui::RichText::new("Installing update")
                                    .font(bold_font(14.0))
                                    .color(TEXT_PRIMARY),
                            );
                            line(ui, msg.clone(), 13.5, TEXT_NAV);
                        }
                        UpdateState::InstalledRestartRequired(tag) => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "openbf {} is installed - Restart to finish",
                                    shown_tag(tag)
                                ))
                                .font(bold_font(14.0))
                                .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if flat_button(
                                    ui,
                                    "Close launcher",
                                    Vec2::new(128.0, 32.0),
                                    !building,
                                ) {
                                    actions.close = true;
                                }
                            });
                        }
                        UpdateState::Failed(err) => {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if flat_button(ui, "Try again", Vec2::new(96.0, 32.0), true) {
                                    self.check_for_updates_now();
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.label(
                                        egui::RichText::new("Update failed:")
                                            .font(bold_font(14.0))
                                            .color(DOT_MISSING),
                                    );
                                    line(ui, truncate_banner_text(err, 160), 13.5, TEXT_NAV);
                                });
                            });
                        }
                        _ => {}
                    }
                });
                if let (UpdateState::Available(info), true) = (&state, self.show_update_notes) {
                    ui.add_space(4.0);
                    for item in &info.whats_new.added {
                        line(ui, format!("New: {item}"), 13.0, TEXT_NAV);
                    }
                    for item in &info.whats_new.fixed {
                        line(ui, format!("Fixed: {item}"), 13.0, TEXT_NAV);
                    }
                }
            });
        ui.add_space(12.0);
    }

    /// True when the copies the build needs are found and still on disk.
    pub(crate) fn sources_ok(&self) -> bool {
        let bf1_ok = !self.config.bf1.has_any() || self.bf1_present;
        self.bf2_present && bf1_ok
    }

    pub(super) fn draw_play_page(
        &mut self,
        ui: &mut egui::Ui,
        building: bool,
        actions: &mut HostActions,
    ) {
        let installing_update = self.update_worker.is_installing();
        if self.updates_shown() {
            self.draw_update_banner(ui, building, actions);
        }
        if self.startup_error.is_some() {
            self.draw_startup_error_banner(ui, building || installing_update, actions);
            ui.add_space(12.0);
        }
        if self.whats_new_notice.is_some() {
            self.draw_whats_new_banner(ui);
            ui.add_space(12.0);
        }
        if let Some(reason) = self.play_blocking_reason() {
            draw_notice_box(
                ui,
                WARN_BG,
                DOT_BUILDING,
                TEXT_PRIMARY,
                &format!("Play paused: {reason}"),
            );
            ui.add_space(12.0);
        }

        page_title(ui, "Play", "");
        let width = ui.available_width();
        card_frame().show(ui, |ui| {
            ui.set_width((width - 34.0).max(240.0));
            self.draw_status_card(ui, building, installing_update, actions);
        });
        self.draw_build_progress(ui);
    }

    /// The build status, the per-game status rows and the buttons.
    fn draw_status_card(
        &mut self,
        ui: &mut egui::Ui,
        building: bool,
        updating: bool,
        actions: &mut HostActions,
    ) {
        let sources_ok = self.sources_ok();
        let can_start = sources_ok
            && self.can_build
            && !updating
            && !self.macos_unwritable
            && !self.scanning_sources;
        let needs_rebuild = self.game_ready && self.freshness.needs_rebuild();
        let (dot, headline, detail) = if building {
            (
                DOT_BUILDING,
                "Building the game",
                "This takes a few minutes. Your game files are only read.".to_owned(),
            )
        } else if needs_rebuild {
            let why = match self.freshness {
                Freshness::Rebuild(RebuildReason::NoStamp) => {
                    "The game was built by an older launcher or its last build did not finish."
                }
                _ => "This update changes the game data.",
            };
            let tail = if sources_ok {
                "Rebuild it from your game files to play. Profiles and saves are kept."
            } else {
                "Add your Battlefront II files in Game files, then rebuild. Profiles and saves are kept."
            };
            (
                DOT_BUILDING,
                "Needs a rebuild",
                format!("Update needs a rebuild. {why} {tail}"),
            )
        } else if self.game_ready {
            let games = if self.built_has_bf1 {
                "Battlefront and Battlefront II"
            } else {
                "Battlefront II"
            };
            (DOT_READY, "Ready to play", format!("Built with {games}."))
        } else if !self.can_build {
            (
                DOT_MISSING,
                "Build tools not found",
                "This launcher is missing its bake or game program, so it cannot build. \
                 Download openbf again and run the launcher from its folder."
                    .to_owned(),
            )
        } else if self.scanning_sources && !sources_ok {
            (
                DOT_BUILDING,
                "Looking at your game files",
                "Checking the paths in Game files...".to_owned(),
            )
        } else if sources_ok {
            (
                DOT_BUILDING,
                "Ready to build",
                "Build the game once from your game files. It takes a few minutes.".to_owned(),
            )
        } else {
            (
                DOT_MISSING,
                "Add your game files",
                "openbf is built from your own copy of Battlefront II (PS2, Xbox or PC). \
                 Add the folder or disc image that holds it in Game files."
                    .to_owned(),
            )
        };

        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 5.0, dot);
            ui.label(
                egui::RichText::new(headline)
                    .font(bold_font(18.0))
                    .color(TEXT_PRIMARY),
            );
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(detail)
                    .font(regular_font(14.0))
                    .color(TEXT_NAV),
            )
            .wrap(),
        );
        ui.add_space(12.0);
        for (name, state, source) in [
            ("Battlefront II", self.bf2_dot_state(), &self.config.bf2),
            ("Battlefront", self.bf1_dot_state(), &self.config.bf1),
        ] {
            ui.horizontal(|ui| {
                let color = match state {
                    DotState::Missing => Color32::from_rgb(0xc4, 0xc8, 0xce),
                    DotState::Building => DOT_BUILDING,
                    DotState::Ready => DOT_READY,
                };
                let (r, _) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, color);
                let text = match state {
                    DotState::Ready => "built",
                    DotState::Building => "building",
                    DotState::Missing => "not built",
                };
                let from = match game_files::source_summary(source) {
                    Some(copies) => format!(" - game files: {copies}"),
                    None => " - no game files".to_owned(),
                };
                line(ui, format!("{name}: {text}{from}"), 13.5, TEXT_NAV);
            });
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let big = Vec2::new(200.0, 48.0);
            if building {
                if flat_button(ui, "Cancel build", Vec2::new(150.0, 48.0), true) {
                    self.cancel_build_if_running();
                }
                return;
            }
            let play_first = self.game_ready && !needs_rebuild;
            if play_first && primary_button(ui, "Play", big, self.can_launch()) {
                self.try_launch(false, actions);
            }
            if !sources_ok && !self.scanning_sources {
                if primary_button(ui, "Open Game files", Vec2::new(170.0, 48.0), true) {
                    self.page = Page::GameFiles;
                }
            } else if play_first {
                if flat_button(ui, "Rebuild", Vec2::new(110.0, 48.0), can_start) {
                    self.start_build();
                }
            } else {
                let label = if needs_rebuild {
                    "Rebuild game"
                } else {
                    "Build game"
                };
                if primary_button(ui, label, big, can_start) {
                    self.start_build();
                }
            }
        });
    }

    /// The last build's progress bar, status line and console.
    fn draw_build_progress(&mut self, ui: &mut egui::Ui) {
        let Some(snap) = &self.last_build else {
            return;
        };
        ui.add_space(18.0);
        let frac = if snap.step_total > 0 {
            snap.step_index as f32 / snap.step_total as f32
        } else {
            0.0
        };
        let bar_width = ui.available_width().max(200.0);
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_width, 6.0), Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(3), BORDER_SIDEBAR);
        let fill_color = outcome_color(snap.outcome.as_ref(), ACCENT);
        let fill_rect = Rect::from_min_size(
            bar_rect.min,
            Vec2::new(bar_rect.width() * frac.clamp(0.0, 1.0), bar_rect.height()),
        );
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(3), fill_color);

        ui.add_space(8.0);
        let status_text = match &snap.outcome {
            Some(BuildOutcome::Succeeded) => format!("{} - ready to play.", snap.step_label),
            Some(BuildOutcome::Cancelled) => "Setup cancelled.".to_string(),
            Some(BuildOutcome::Failed(err)) => format!("Failed: {err}"),
            None if snap.step_index > 0 => format!(
                "Step {}/{}: {}",
                snap.step_index, snap.step_total, snap.step_label
            ),
            None => snap.step_label.clone(),
        };
        let status_color = outcome_color(snap.outcome.as_ref(), TEXT_PRIMARY);
        line(ui, status_text, 13.5, status_color);
        if !snap.lines.is_empty() {
            ui.add_space(6.0);
            let console_h = ui.available_height().max(48.0);
            draw_fading_console(ui, bar_width, console_h, &snap.lines);
        }
    }

    fn draw_whats_new_banner(&mut self, ui: &mut egui::Ui) {
        let Some(notes) = self.whats_new_notice.clone() else {
            return;
        };
        let mut dismiss = false;
        let width = ui.available_width();
        let title_ver = if notes.version.starts_with(['v', 'V']) {
            notes.version.clone()
        } else {
            format!("v{}", notes.version)
        };
        Frame::new()
            .fill(OK_BG)
            .stroke(Stroke::new(1.0_f32, DOT_READY))
            .corner_radius(rounded())
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width((width - 24.0).max(160.0));
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("What's New in {title_ver}"))
                            .font(bold_font(14.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if flat_button(ui, "Dismiss", Vec2::new(72.0, 24.0), true) {
                            dismiss = true;
                        }
                    });
                });
                if notes.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("OpenBF was updated to {title_ver}."))
                            .font(regular_font(13.0))
                            .color(TEXT_NAV),
                    );
                } else {
                    for item in &notes.added {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("• New: {item}"))
                                    .font(regular_font(13.0))
                                    .color(TEXT_PRIMARY),
                            )
                            .wrap(),
                        );
                    }
                    for item in &notes.fixed {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("• Fixed: {item}"))
                                    .font(regular_font(13.0))
                                    .color(TEXT_NAV),
                            )
                            .wrap(),
                        );
                    }
                }
            });
        if dismiss {
            self.dismiss_whats_new();
        }
    }

    fn draw_startup_error_banner(
        &mut self,
        ui: &mut egui::Ui,
        building: bool,
        actions: &mut HostActions,
    ) {
        let Some(report) = self.startup_error.clone() else {
            return;
        };
        let mut clear_error = false;
        let width = ui.available_width();
        Frame::new()
            .fill(ERROR_BG)
            .stroke(Stroke::new(1.0_f32, DOT_MISSING))
            .corner_radius(rounded())
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width((width - 24.0).max(160.0));
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                ui.label(
                    egui::RichText::new(format!("{} failed to start", report.extension_name))
                        .font(bold_font(14.0))
                        .color(DOT_MISSING),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&report.summary)
                            .font(regular_font(13.5))
                            .color(TEXT_PRIMARY),
                    )
                    .wrap(),
                );
                if !report.details.trim().is_empty() {
                    let details = truncate_banner_text(&report.details, 180);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{details} (see openbf_data/logs/startup_error.log)"
                            ))
                            .font(regular_font(12.5))
                            .color(TEXT_MUTED),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if report.can_retry_desktop
                        && primary_button(
                            ui,
                            "Play in Desktop Mode",
                            Vec2::new(156.0, 28.0),
                            !building && self.can_launch(),
                        )
                        && self.try_launch(true, actions)
                    {
                        clear_error = true;
                    }
                    if self.extension_profile.is_enabled(&report.extension_id)
                        && flat_button(
                            ui,
                            &format!("Disable {}", report.extension_name),
                            Vec2::new(144.0, 28.0),
                            true,
                        )
                    {
                        self.set_extension_enabled(&report.extension_id, false);
                        clear_error = true;
                        self.show_toast(format!("Disabled {}", report.extension_name));
                    }
                    if flat_button(ui, "Dismiss", Vec2::new(76.0, 28.0), true) {
                        clear_error = true;
                    }
                });
            });
        if clear_error {
            self.clear_startup_error();
        }
    }
}
