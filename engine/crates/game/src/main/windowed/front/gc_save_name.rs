//! The Galactic Conquest save's name keyboard: a save row (or Save As New)
//! asks for a name first, the profile's name for a new save and the save's
//! own for one written over (`ifs_freeform_load` proto 0.35 pc 132-186,
//! `ifs.vkeyboard.title_gc`, MaxLen 10 on the PS2). It is the Rise of the
//! Empire save's keyboard (`campaign_saves.rs`).

use super::galactic::GcSession;
use super::{App, FrontShell};
use std::path::Path;
use ui::shell_ps2::{
    campaign_saves::NAME_LIMIT,
    galactic::{GcScreen, GcUiCommand, GcUiState},
    profiles::Picker,
};

/// A typed name as a save file's name: characters a file name cannot hold
/// become `_`; no leading dot.
pub(super) fn file_safe(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.'()!".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    safe.trim_start_matches('.').to_owned()
}

impl App {
    /// Open the keyboard for a save over `replace` (None: a new save).
    pub(super) fn open_gc_save_name(&mut self, front: &mut FrontShell, replace: Option<String>) {
        let name = replace.clone().unwrap_or_else(|| self.profile.name.clone());
        let mut pick = Picker::new(Vec::new(), None);
        pick.name_title = Some(front.menus.campaign_saves.keyboard_title().to_owned());
        pick.resume_name(name.chars().take(NAME_LIMIT).collect());
        front.save_name = Some(pick);
        front.gc_save_replace = Some(replace);
    }

    /// The keyboard's Done: write the save under `name`.
    pub(super) fn gc_save_named(&mut self, front: &mut FrontShell, name: &str) {
        let Some(replace) = front.gc_save_replace.take() else {
            return;
        };
        let save_dir = super::galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        if let Some(gc) = self.active_gc.as_mut() {
            let ui = &mut front.menus.galactic;
            save_named(gc, ui, &save_dir, &self.profile.name, replace, name);
        }
    }
}

/// Write the campaign as `name`. A save written over under a new name is
/// renamed: the old file goes once the new one is written.
fn save_named(
    gc: &mut GcSession,
    ui: &mut GcUiState,
    save_dir: &Path,
    owner: &str,
    replace: Option<String>,
    name: &str,
) {
    let id = file_safe(name);
    let save = GcUiCommand::SaveGame {
        save_id: Some(id.clone()),
    };
    gc.handle_command(save, ui, save_dir, owner);
    let saved = gc.save_id.as_deref() == Some(id.as_str());
    if let Some(old) = replace.filter(|old| saved && *old != id) {
        gc.handle_command(
            GcUiCommand::DeleteSave { save_id: old },
            ui,
            save_dir,
            owner,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::galactic::tests::{test_galaxy_def, test_installed_maps};
    use super::*;

    #[test]
    fn a_named_save_is_written_and_a_renamed_one_moves() {
        let dir = std::env::temp_dir().join(format!("openbf_gc_name_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let def = test_galaxy_def();
        let mut gc = GcSession::new_with_def(def, test_installed_maps(), Default::default(), false);
        let mut ui = GcUiState::default();
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        gc.handle_command(start, &mut ui, &dir, "P1");
        let file = |n: &str| dir.join(format!("{n}.gcs")).exists();

        ui.set_screen(GcScreen::Saves);
        save_named(&mut gc, &mut ui, &dir, "P1", None, "Hoth run");
        assert!(file("Hoth run"));
        assert_eq!(ui.screen, GcScreen::GcPause);

        save_named(
            &mut gc,
            &mut ui,
            &dir,
            "P1",
            Some("Hoth run".into()),
            "Endor/2",
        );
        assert!(file("Endor_2"));
        assert!(!file("Hoth run"));
        assert_eq!(gc.save_id.as_deref(), Some("Endor_2"));

        save_named(
            &mut gc,
            &mut ui,
            &dir,
            "P1",
            Some("Endor_2".into()),
            "Endor_2",
        );
        assert!(file("Endor_2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_typed_name_becomes_a_file_name() {
        assert_eq!(file_safe("Rex 2"), "Rex 2");
        assert_eq!(file_safe("a/b\\c:d"), "a_b_c_d");
        assert_eq!(file_safe("..x"), "x");
        assert_eq!(file_safe("  Hoth  "), "Hoth");
    }
}
