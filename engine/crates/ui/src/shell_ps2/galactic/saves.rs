//! The Galactic Conquest save list's questions. `[ours]`: the original has
//! no GC save list with these popups (its GC load and save screen,
//! `ifs_freeform_load`, shares the Rise of the Empire list). Like the Rise
//! of the Empire list here, a save row's Load asks first, and Options
//! (pad Square, keyboard Space, or a click on its help line) offers Rename,
//! Delete and Cancel. replace: keep in step with `campaign_saves.rs`.

use super::{GcExtraInput, GcScreen, GcUiCommand, GcUiState};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;

/// What the popup over the save list asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveAskKind {
    /// Rename, Delete or Cancel.
    Options,
    /// Delete it? Yes / No, opening on No.
    Delete,
    /// Load it? Cancel / Continue, opening on Continue.
    Load,
}

/// The popup over the save list and the save it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAsk {
    pub kind: SaveAskKind,
    pub id: String,
}

impl SaveAskKind {
    /// Its buttons, top to bottom.
    pub fn buttons(self) -> &'static [&'static str] {
        match self {
            SaveAskKind::Options => &["Rename", "Delete", "Cancel"],
            SaveAskKind::Delete => &["Yes", "No"],
            SaveAskKind::Load => &["Cancel", "Continue"],
        }
    }

    fn first_focus(self) -> usize {
        match self {
            SaveAskKind::Options => 0,
            SaveAskKind::Delete | SaveAskKind::Load => 1,
        }
    }
}

impl GcUiState {
    /// Open the popup `kind` about save `id`.
    pub fn ask_save(&mut self, kind: SaveAskKind, id: &str) {
        self.save_ask = Some(SaveAsk {
            kind,
            id: id.to_owned(),
        });
        self.save_ask_focus = kind.first_focus();
    }

    /// The popup's text.
    pub fn save_ask_text(&self) -> Option<String> {
        let ask = self.save_ask.as_ref()?;
        Some(match ask.kind {
            SaveAskKind::Options => ask.id.clone(),
            SaveAskKind::Delete => "Are you sure you want to delete this saved game?".into(),
            // From the title nothing is lost.
            SaveAskKind::Load if self.return_screen == GcScreen::ScenarioSelect => {
                "Load this saved game?".into()
            }
            SaveAskKind::Load => {
                "Are you sure you want to load? All unsaved game progress will be lost.".into()
            }
        })
    }

    /// Press the popup's button `k`.
    fn answer_save_ask(&mut self, k: usize) -> (Option<GcUiCommand>, Option<MenuSound>) {
        let Some(ask) = self.save_ask.take() else {
            return (None, None);
        };
        let save_id = ask.id;
        match (ask.kind, k) {
            (SaveAskKind::Options, 0) => (
                Some(GcUiCommand::RenameSave { save_id }),
                Some(MenuSound::Accept),
            ),
            (SaveAskKind::Options, 1) => {
                self.ask_save(SaveAskKind::Delete, &save_id);
                (None, Some(MenuSound::Accept))
            }
            (SaveAskKind::Delete, 0) => (
                Some(GcUiCommand::DeleteSave { save_id }),
                Some(MenuSound::Accept),
            ),
            (SaveAskKind::Load, 1) => (
                Some(GcUiCommand::LoadGame { save_id }),
                Some(MenuSound::Accept),
            ),
            _ => (None, Some(MenuSound::Exit)),
        }
    }
}

/// One frame of the save list.
pub(super) fn step_saves(
    gc: &mut GcUiState,
    input: MenuInput,
    extra: GcExtraInput,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if let Some(ask) = &gc.save_ask {
        let count = ask.kind.buttons().len();
        if input.up || input.down {
            let step = if input.up { count - 1 } else { 1 };
            gc.save_ask_focus = (gc.save_ask_focus + step) % count;
            return (None, false, Some(MenuSound::Select));
        }
        // Square on the delete question is Yes, as it asked.
        let k = if extra.delete && ask.kind == SaveAskKind::Delete {
            0
        } else if input.confirm {
            gc.save_ask_focus
        } else if input.back {
            usize::MAX
        } else {
            return (None, false, None);
        };
        let (cmd, cue) = gc.answer_save_ask(k);
        return (cmd, false, cue);
    }
    if input.back {
        let to = if gc.return_screen == GcScreen::ScenarioSelect {
            GcScreen::ScenarioSelect
        } else {
            GcScreen::GcPause
        };
        gc.set_screen(to);
        return (None, false, Some(MenuSound::Exit));
    }
    let count = gc.saves_row_count();
    if count > 0 && (input.up || input.down) {
        let delta = if input.up { -1 } else { 1 };
        gc.cursor = super::wrap_step(gc.cursor, count, delta);
        gc.list_first = super::super::campaign_saves::list_first(gc.cursor, gc.list_first, count);
        return (None, false, Some(MenuSound::Select));
    }
    let save_idx = if gc.saves_mode_save {
        gc.cursor.checked_sub(1)
    } else {
        Some(gc.cursor)
    };
    let save = save_idx.and_then(|i| gc.saves.get(i)).map(|s| s.id.clone());
    if extra.delete {
        if let Some(id) = &save {
            gc.ask_save(SaveAskKind::Options, id);
            return (None, false, Some(MenuSound::Accept));
        }
    }
    if !input.confirm {
        return (None, false, None);
    }
    if gc.saves_mode_save {
        // A save row asks for a name first (ifs_freeform_load proto 0.35 pc 132-186).
        if gc.cursor == 0 || save.is_some() {
            let cmd = GcUiCommand::NameSave { replace: save };
            return (Some(cmd), false, Some(MenuSound::Accept));
        }
        return (None, false, None);
    }
    match save {
        Some(id) => {
            gc.ask_save(SaveAskKind::Load, &id);
            (None, false, Some(MenuSound::Accept))
        }
        None => (None, false, None),
    }
}
