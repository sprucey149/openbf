//! The Galactic Conquest save's name keyboard: a save row (or Save As New)
//! asks for a name first, the profile's name for a new save and the save's
//! own for one written over (`ifs_freeform_load` proto 0.35 pc 132-186,
//! `ifs.vkeyboard.title_gc`, MaxLen 10 on the PS2). It is the Rise of the
//! Empire save's keyboard (`campaign_saves.rs`).

use super::galactic::{same_file, GcSession};
use super::{App, FrontShell};
use std::path::Path;
use ui::shell_ps2::{
    campaign_saves::NAME_LIMIT,
    galactic::{GcUiCommand, GcUiState},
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

/// What the keyboard names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GcNaming {
    /// The campaign, written over `replace` (None: a new save).
    Save { replace: Option<String> },
    /// The save of this id, renamed; what it holds stays.
    Rename(String),
}

impl App {
    /// Open the keyboard: the save's own name, or the profile's for a new one.
    pub(super) fn open_gc_save_name(&mut self, front: &mut FrontShell, naming: GcNaming) {
        let save_dir =
            super::galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
        let (own, name) = match &naming {
            GcNaming::Save { replace: Some(id) } | GcNaming::Rename(id) => (Some(&**id), &**id),
            GcNaming::Save { replace: None } => (None, &*self.profile.name),
        };
        let name = offered_name(&front.menus.galactic, &save_dir, own, name);
        let mut pick = Picker::new(Vec::new(), None);
        pick.name_title = Some(front.menus.campaign_saves.keyboard_title().to_owned());
        pick.resume_name(name);
        front.save_name = Some(pick);
        front.gc_naming = Some(naming);
    }

    /// The keyboard's Done. A refused name says why, and the keyboard stays.
    pub(super) fn gc_save_named(
        &mut self,
        front: &mut FrontShell,
        name: &str,
    ) -> Result<(), String> {
        let Some(naming) = front.gc_naming.clone() else {
            return Ok(());
        };
        let save_dir =
            super::galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
        let Some(gc) = self.active_gc.as_mut() else {
            front.gc_naming = None;
            return Ok(());
        };
        let ui = &mut front.menus.galactic;
        match naming {
            GcNaming::Save { replace } => {
                save_named(gc, ui, &save_dir, &self.profile.name, replace, name)
            }
            GcNaming::Rename(old) => rename_save(gc, ui, &save_dir, &old, name),
        }?;
        front.gc_naming = None;
        Ok(())
    }
}

/// The save id a typed name gives, or why it cannot be used. No save takes
/// another's name; `own` is the save being replaced or renamed.
fn save_id_for(
    ui: &GcUiState,
    save_dir: &Path,
    own: Option<&str>,
    name: &str,
) -> Result<String, String> {
    let id = file_safe(name);
    if id.is_empty() {
        return Err("That name cannot be used".into());
    }
    if own == Some(id.as_str()) {
        return Ok(id);
    }
    // A name that differs only in case is the same file on Windows.
    let listed = ui
        .saves
        .iter()
        .any(|s| s.id.eq_ignore_ascii_case(&id) && Some(s.id.as_str()) != own);
    // The list leaves out files it cannot read.
    let path = |id: &str| save_dir.join(format!("{id}.gcs"));
    let on_disk = path(&id).exists() && !own.is_some_and(|own| same_file(&path(own), &path(&id)));
    if listed || on_disk {
        return Err(format!("A save named {id} already exists"));
    }
    Ok(id)
}

/// The name the keyboard opens on: `name`, cut to the keyboard's limit, and
/// numbered when another save has it.
fn offered_name(ui: &GcUiState, save_dir: &Path, own: Option<&str>, name: &str) -> String {
    let cut = |limit: usize| name.chars().take(limit).collect::<String>();
    let numbered = (2..100).map(|n| {
        let end = format!("_{n}");
        cut(NAME_LIMIT - end.len()) + &end
    });
    std::iter::once(cut(NAME_LIMIT))
        .chain(numbered)
        .find(|name| save_id_for(ui, save_dir, own, name).is_ok())
        .unwrap_or_else(|| cut(NAME_LIMIT))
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
) -> Result<(), String> {
    let id = save_id_for(ui, save_dir, replace.as_deref(), name)?;
    let save = GcUiCommand::SaveGame {
        save_id: Some(id),
        replace,
    };
    gc.handle_command(save, ui, save_dir, owner);
    Ok(())
}

/// Rename save `old` to `name`, never over another save. The list keeps
/// its cursor on the renamed save.
fn rename_save(
    gc: &mut GcSession,
    ui: &mut GcUiState,
    save_dir: &Path,
    old: &str,
    name: &str,
) -> Result<(), String> {
    let id = save_id_for(ui, save_dir, Some(old), name)?;
    let path = |id: &str| save_dir.join(format!("{id}.gcs"));
    if id == old {
        return Ok(());
    }
    if let Err(e) = std::fs::rename(path(old), path(&id)) {
        ui.status_message = Some(format!("Rename failed: {e}"));
        return Ok(());
    }
    if gc.save_id.as_deref() == Some(old) {
        gc.save_id = Some(id.clone());
    }
    gc.refresh_saves(save_dir);
    gc.sync_ui(ui);
    let first = usize::from(ui.saves_mode_save);
    if let Some(i) = ui.saves.iter().position(|s| s.id == id) {
        ui.cursor = i + first;
    }
    ui.status_message = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::galactic::tests::{test_galaxy_def, test_installed_maps};
    use super::*;
    use ui::shell_ps2::galactic::GcScreen;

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
        save_named(&mut gc, &mut ui, &dir, "P1", None, "Hoth run").unwrap();
        assert!(file("Hoth run"));
        assert_eq!(ui.screen, GcScreen::GcPause);

        save_named(
            &mut gc,
            &mut ui,
            &dir,
            "P1",
            Some("Hoth run".into()),
            "Endor/2",
        )
        .unwrap();
        assert!(file("Endor_2"));
        assert!(!file("Hoth run"));
        assert_eq!(gc.save_id.as_deref(), Some("Endor_2"));
        let ids: Vec<_> = ui.saves.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"Endor_2") && !ids.contains(&"Hoth run"));

        save_named(
            &mut gc,
            &mut ui,
            &dir,
            "P1",
            Some("Endor_2".into()),
            "Endor_2",
        )
        .unwrap();
        assert!(file("Endor_2"));

        // Rename: the file moves, what it holds stays, never over another save.
        save_named(&mut gc, &mut ui, &dir, "P1", None, "Bespin").unwrap();
        let held = std::fs::read(dir.join("Endor_2.gcs")).unwrap();
        ui.set_screen(GcScreen::Saves);
        rename_save(&mut gc, &mut ui, &dir, "Endor_2", "Kamino").unwrap();
        assert!(file("Kamino") && !file("Endor_2"));
        assert_eq!(std::fs::read(dir.join("Kamino.gcs")).unwrap(), held);
        assert_eq!(ui.saves[ui.cursor].id, "Kamino");
        assert_eq!(gc.save_id.as_deref(), Some("Bespin"));
        let refused = rename_save(&mut gc, &mut ui, &dir, "Kamino", "bespin");
        assert!(file("Kamino"));
        assert!(refused.unwrap_err().contains("already exists"));
        // Renaming the campaign's own save follows it.
        rename_save(&mut gc, &mut ui, &dir, "Bespin", "Yavin").unwrap();
        assert_eq!(gc.save_id.as_deref(), Some("Yavin"));
        assert_eq!(ui.status_message, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A campaign with the saves "Hoth" and "Endor" (its own), the list open.
    fn two_saves(tag: &str) -> (std::path::PathBuf, GcSession, GcUiState) {
        let dir = std::env::temp_dir().join(format!("openbf_gc_{tag}_{}", std::process::id()));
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
        for name in ["Hoth", "Endor"] {
            save_named(&mut gc, &mut ui, &dir, "P1", None, name).unwrap();
        }
        ui.set_screen(GcScreen::Saves);
        (dir, gc, ui)
    }

    fn rows(ui: &GcUiState) -> Vec<&str> {
        ui.saves.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn a_delete_drops_its_own_row_and_reads_no_other_save() {
        let (dir, mut gc, mut ui) = two_saves("delete");
        let before = rows(&ui).len();
        assert!(rows(&ui).contains(&"Hoth") && rows(&ui).contains(&"Endor"));
        // A save the list has not seen: a rescan would add its row.
        std::fs::copy(dir.join("Hoth.gcs"), dir.join("Unseen.gcs")).unwrap();
        let delete = |gc: &mut GcSession, ui: &mut GcUiState, id: &str| {
            let cmd = GcUiCommand::DeleteSave { save_id: id.into() };
            gc.handle_command(cmd, ui, &dir, "P1");
        };

        delete(&mut gc, &mut ui, "Hoth");
        assert!(!dir.join("Hoth.gcs").exists() && dir.join("Endor.gcs").exists());
        assert_eq!(rows(&ui).len(), before - 1);
        assert!(!rows(&ui).contains(&"Hoth") && !rows(&ui).contains(&"Unseen"));
        assert_eq!(gc.save_id.as_deref(), Some("Endor"));

        // Already gone from the disk: the row still goes, with no error.
        std::fs::remove_file(dir.join("Endor.gcs")).unwrap();
        delete(&mut gc, &mut ui, "Endor");
        assert!(!rows(&ui).contains(&"Endor"));
        assert_eq!((&gc.save_id, &ui.status_message), (&None, &None));

        // Any other failure keeps the row and says so.
        gc.refresh_saves(&dir);
        gc.sync_ui(&mut ui);
        std::fs::remove_file(dir.join("Unseen.gcs")).unwrap();
        std::fs::create_dir(dir.join("Unseen.gcs")).unwrap();
        delete(&mut gc, &mut ui, "Unseen");
        assert!(rows(&ui).contains(&"Unseen"));
        assert!(ui
            .status_message
            .as_deref()
            .unwrap()
            .contains("Delete failed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_keeps_the_old_save() {
        let (dir, mut gc, mut ui) = two_saves("failed_write");
        // A folder where the write puts its temporary file.
        std::fs::create_dir(dir.join("Bespin.gcs.tmp")).unwrap();
        save_named(&mut gc, &mut ui, &dir, "P1", Some("Hoth".into()), "Bespin").unwrap();
        assert!(dir.join("Hoth.gcs").is_file());
        assert!(ui
            .status_message
            .as_deref()
            .unwrap()
            .contains("Save failed"));
        assert_eq!(ui.screen, GcScreen::Saves);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_never_takes_another_saves_name() {
        let (dir, mut gc, mut ui) = two_saves("taken");
        let held = |n: &str| std::fs::read(dir.join(format!("{n}.gcs"))).unwrap();
        // Told apart from what a write would leave.
        std::fs::write(dir.join("Hoth.gcs"), b"hoth").unwrap();
        std::fs::write(dir.join("Endor.gcs"), b"endor").unwrap();
        // In place of Hoth, and as a new save; a name in other case is taken too.
        for (replace, name) in [
            (Some("Hoth"), "Endor"),
            (Some("Hoth"), "endor"),
            (None, "Hoth"),
        ] {
            let replace = replace.map(str::to_owned);
            let refused = save_named(&mut gc, &mut ui, &dir, "P1", replace, name);
            assert!(refused.unwrap_err().contains("already exists"));
            assert_eq!(held("Hoth"), b"hoth", "{name}");
            assert_eq!(held("Endor"), b"endor", "{name}");
            assert_eq!(ui.screen, GcScreen::Saves);
            assert!(!dir.join("endor.gcs").exists() || held("endor") == b"endor");
        }
        // Over itself is still a save.
        save_named(&mut gc, &mut ui, &dir, "P1", Some("Hoth".into()), "Hoth").unwrap();
        assert_ne!(held("Hoth"), b"hoth");
        assert_eq!(held("Endor"), b"endor");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_of_dots_is_refused() {
        let (dir, mut gc, mut ui) = two_saves("dots");
        save_named(&mut gc, &mut ui, &dir, "P1", Some("Hoth".into()), ".").unwrap_err();
        save_named(&mut gc, &mut ui, &dir, "P1", None, "..").unwrap_err();
        rename_save(&mut gc, &mut ui, &dir, "Endor", ".").unwrap_err();
        assert!(dir.join("Hoth.gcs").exists() && dir.join("Endor.gcs").exists());
        assert!(!dir.join(".gcs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_offered_name_is_free() {
        let (dir, mut gc, mut ui) = two_saves("offered");
        let offer = |ui: &GcUiState, own, name| offered_name(ui, &dir, own, name);
        assert_eq!(offer(&ui, None, "Cody"), "Cody");
        assert_eq!(offer(&ui, None, "Hoth"), "Hoth_2");
        assert_eq!(offer(&ui, Some("Hoth"), "Hoth"), "Hoth");
        // Long names that share their first ten letters, saved over in turn.
        for own in ["lan_cody_cw_rep", "lan_cody_cw_cis"] {
            std::fs::copy(dir.join("Hoth.gcs"), dir.join(format!("{own}.gcs"))).unwrap();
        }
        gc.refresh_saves(&dir);
        gc.sync_ui(&mut ui);
        for (own, want) in [
            ("lan_cody_cw_rep", "lan_cody_c"),
            ("lan_cody_cw_cis", "lan_cody_2"),
        ] {
            let name = offer(&ui, Some(own), own);
            assert_eq!(name, want);
            save_named(&mut gc, &mut ui, &dir, "P1", Some(own.into()), &name).unwrap();
        }
        assert!(rows(&ui).contains(&"lan_cody_c") && rows(&ui).contains(&"lan_cody_2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_the_last_row_keeps_the_cursor_on_the_list() {
        for save_mode in [false, true] {
            let (dir, mut gc, mut ui) = two_saves("delete_last");
            ui.saves_mode_save = save_mode;
            let id = ui.saves.last().unwrap().id.clone();
            let last = ui.saves.len() - 1 + usize::from(save_mode);
            ui.cursor = last;
            let cmd = GcUiCommand::DeleteSave { save_id: id };
            gc.handle_command(cmd, &mut ui, &dir, "P1");
            assert_eq!(ui.cursor, last - 1);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_typed_name_becomes_a_file_name() {
        assert_eq!(file_safe("Rex 2"), "Rex 2");
        assert_eq!(file_safe("a/b\\c:d"), "a_b_c_d");
        assert_eq!(file_safe("..x"), "x");
        assert_eq!(file_safe("  Hoth  "), "Hoth");
    }
}
