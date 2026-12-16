//! Rise of the Empire's save and load screen (`ifs_campaign_load`) with its
//! popups, as the disc's shell Lua runs them (`extracted/bf2/lua/shell/`;
//! `analysis/re-bf2-menus.md` "Rise of the Empire saves").
//!
//! - **Save prompt** (`Popup_LoadSave2`, `ifs_campaign_load` main.f13):
//!   "Would you like to save your progress?" over Continue Without Saving
//!   (B) and Save (A), focus Save (pc 63-65). `ifs_campaign_main`
//!   ApplyBattleResult (main.f8 pc 36-37) asks for it after every battle
//!   result, the planet screen's Enter shows it (`ifs_campaign_battle`
//!   main.f0 pc 97-99 -> `PromptSave`, main.f4 pc 6-21), and the pause
//!   menu's Quit asks it before leaving (`ifs_campaign_menu` main.f1 pc
//!   11-16).
//! - **Load prompt** (main.f8): "Are you sure you want to load? ..." over
//!   Cancel and Continue, focus Continue; the pause menu's Load Game shows
//!   it, the Rise of the Empire screen's Load skips it (`SkipPromptSave`,
//!   `ifs_freeform_rise_newload` main.f2 pc 28-34).
//! - **The list** (main.f4, f32): Save lists "< Save as New >" first, then
//!   the saves; Load the saves, or "No Saved Games Available". The save
//!   last loaded or written comes first, then the newest
//!   (`ScriptCB_GetSavedCampaignList` FUN_0018a300 sorts with
//!   FUN_00189ec8), and the focus starts on it (main.f4 pc 53-75).
//!   Save as New on a full list (more than `iMaxSaves` rows, 32: FUN_0018a300
//!   pushes 0x42000000) shows the list-full popup (main.f32 pc 95-121);
//!   any other row opens the name keyboard (pc 129-173), and a save with
//!   the same file first asks to overwrite (`ifs_saveop` main.f30). Delete
//!   (the PS2's Square, help text right-justified 40 above the bottom,
//!   main.f36 pc 113-123) asks first (main.f35); only in Save mode (main.f35
//!   pc 0-5, the help shown by main.f2 pc 18-30) and never on Save as New
//!   (main.f4 pc 76-90).
//! - **The look** (main.f0, f1, f36): a `NewButtonWindow` titled "Load
//!   Game" / "Save Game" over the movie already playing (no
//!   `movieBackground`), rows of an icon and two `gamefont_small` lines,
//!   the name and the date, the `listbox_cursor` box on the focused row;
//!   help "Load" / "Save" (main.f23 pc 99-162). The popups are sized by
//!   `gPopup_fnSetTitle_Internal` (`popups_common` main.f0) with their
//!   buttons in `gamefont_small` ([`popup_layout`]).
//! - Back on the list leaves (main.f33); Back on a Yes / No or Save prompt
//!   does nothing (`popup_yesno` main.f5, `popup_loadsave2` main.f4 are
//!   empty); Back on the list-full popup is its OK (`popup_ok_large` pc
//!   26-28).

use super::{Page, RowId, ShellCommand, ShellMenus, Stack, StackRow, BAR_PAD, ROW_REVEAL};
use crate::hud_draw::{Ctx, Screen};
use crate::hud_tree::HAlign;
use crate::input_icons::Prompt;
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::spawn_draw::{screen_at, Anchor};
use crate::typography::{tint, BODY};
use manifest::hud::HudFont;

/// `iMaxSaves`: FUN_0018a300 returns 32.0 beside the list.
pub const MAX_SAVES: usize = 32;
/// A save's name on the PS2 keyboard (`ifs_campaign_load` main.f32 pc
/// 152-156: `MaxLen` 10 on the PS2).
pub const NAME_LIMIT: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    Save,
    Load,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveStep {
    Prompt,
    ConfirmLoad,
    List,
    Overwrite,
    ListFull,
    Delete,
    /// `[ours]` Rename, Delete or Cancel for the focused save (pad Square).
    Options,
}

/// The screen the save screen returns to when it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveReturn {
    /// The planet screen, after a battle's result.
    Battle,
    /// The planet's pause menu (its Save Game / Load Game).
    Menu,
    /// Singleplayer: the pause menu's Quit asked for it (`QuitRequested`,
    /// `ifs_campaign_menu` main.f3 clears the campaign and leaves).
    Quit,
    /// Rise of the Empire's New Game / Load.
    NewLoad,
}

/// A write the game is asked for: `replace` the save of that name (or none:
/// a new one) with one named `name`, as `ScriptCB_StartSaveCampaign
/// (filename1, filename2)` does (`ifs_campaign_load` main.f15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveWrite {
    pub replace: Option<String>,
    pub name: String,
    /// `[ours]` Only rename `replace` to `name`; what it holds stays.
    pub rename: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SaveTexts {
    pub save_title: String,
    pub load_title: String,
    pub save_as_new: String,
    pub no_games: String,
    pub confirm_save: String,
    pub confirm_load: String,
    /// `[ours]` The load question from the title, where nothing is lost.
    pub load_fresh: String,
    pub options: String,
    pub rename: String,
    pub overwrite: String,
    pub list_full: String,
    pub confirm_delete: String,
    pub save: String,
    pub continue_no_save: String,
    pub load_continue: String,
    pub load_cancel: String,
    pub yes: String,
    pub no: String,
    pub ok: String,
    pub delete: String,
    pub keyboard_title: String,
    pub too_short: String,
    pub btn_load: String,
    pub btn_save: String,
}

impl SaveTexts {
    pub(super) fn new(text: &dyn Fn(&str, &str) -> String) -> Self {
        Self {
            save_title: text("ifs.meta.load.save", "Save Game"),
            load_title: text("ifs.meta.load.load", "Load Game"),
            save_as_new: text("ifs.meta.load.saveasnew", "< Save as New >"),
            no_games: text("ifs.meta.load.nogames", "No Saved Games Available"),
            confirm_save: text(
                "ifs.meta.load.confirm_save",
                "Would you like to save your progress?",
            ),
            confirm_load: text(
                "ifs.meta.load.confirm_load",
                "Are you sure you want to load? All unsaved game progress will be lost.",
            ),
            load_fresh: text("openbf.saves.load_fresh", "Load this saved game?"),
            options: text("openbf.saves.options", "Options"),
            rename: text("openbf.saves.rename", "Rename"),
            overwrite: text(
                "ifs.loadsave_ps2.save25",
                "Are you sure you wish to overwrite this Campaign save file?",
            ),
            list_full: text(
                "ifs.meta.load.listfull",
                "Save list is full. To create another save will require deleting an existing item. Or, you can overwrite an existing item.",
            ),
            confirm_delete: text(
                "ifs.meta.load.confirm_delete",
                "Do you really want to delete this saved game?",
            ),
            save: text("ifs.loadsave_ps2.save", "Save"),
            continue_no_save: text("ifs.loadsave_ps2.continuenosave", "Continue Without Saving"),
            load_continue: text("ifs.loadsave_ps2.continue", "Continue"),
            load_cancel: text("ifs.loadsave_ps2.cancel", "Cancel"),
            yes: text("common.yes", "Yes"),
            no: text("common.no", "No"),
            ok: text("common.ok", "OK"),
            delete: text("ifs.profile.delete", "Delete"),
            keyboard_title: text("ifs.vkeyboard.title_rote", "Enter Save Name:"),
            too_short: text("ifs.vkeyboard.tooshort", "Please enter at least one character"),
            btn_load: text("ifs.meta.load.btnload", "Load"),
            btn_save: text("ifs.meta.load.btnsave", "Save"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CampaignSaves {
    pub mode: SaveMode,
    pub step: SaveStep,
    pub back_to: SaveReturn,
    /// The saves' names in the list's order.
    pub names: Vec<String>,
    /// Their dates as the list shows them (beside [`Self::names`]).
    pub dates: Vec<String>,
    /// The save last loaded or written this session (`DAT_0066c438`, the
    /// list's `isCurrent`).
    pub current: Option<String>,
    /// The focused list row (Save: 0 is Save as New).
    pub selected: usize,
    /// The first row the list shows (`FirstShownIdx`): the focused row when
    /// the list opens (main.f4 pc 70-75). OURS: pulled back so the window
    /// stays full and a move scrolls one row past its edge. trace:
    /// `ListManager_fnFillContents` and `fnNavUp` / `fnNavDown`.
    pub first: usize,
    /// The save the keyboard or the overwrite prompt is for.
    pub pending: Option<SaveWrite>,
    /// `[ours]` a failed write or read, under the list.
    pub message: Option<String>,
    pub stack: Stack,
    pub(super) texts: SaveTexts,
}

impl CampaignSaves {
    pub(super) fn new(text: &dyn Fn(&str, &str) -> String) -> Self {
        Self {
            mode: SaveMode::Save,
            step: SaveStep::List,
            back_to: SaveReturn::Battle,
            names: Vec::new(),
            dates: Vec::new(),
            current: None,
            selected: 0,
            first: 0,
            pending: None,
            message: None,
            stack: Stack {
                title: String::new(),
                rows: Vec::new(),
                focus: 0,
                left: true,
                y_add: 0.0,
                note: None,
            },
            texts: SaveTexts::new(text),
        }
    }

    fn first_save_row(&self) -> usize {
        usize::from(self.mode == SaveMode::Save)
    }

    fn row_count(&self) -> usize {
        self.first_save_row() + self.names.len()
    }

    /// The save under the focused row, if it is one.
    pub fn selected_name(&self) -> Option<&str> {
        self.selected
            .checked_sub(self.first_save_row())
            .and_then(|i| self.names.get(i))
            .map(String::as_str)
    }

    /// The text the popup's box shows, `None` on the list.
    pub fn prompt(&self) -> Option<&str> {
        let t = &self.texts;
        Some(match self.step {
            SaveStep::Prompt => &t.confirm_save,
            SaveStep::ConfirmLoad if self.back_to == SaveReturn::NewLoad => &t.load_fresh,
            SaveStep::ConfirmLoad => &t.confirm_load,
            SaveStep::Options => self.selected_name().unwrap_or_default(),
            SaveStep::Overwrite => &t.overwrite,
            SaveStep::ListFull => &t.list_full,
            SaveStep::Delete => &t.confirm_delete,
            SaveStep::List => return None,
        })
    }

    pub fn keyboard_title(&self) -> &str {
        &self.texts.keyboard_title
    }

    pub fn too_short(&self) -> &str {
        &self.texts.too_short
    }

    /// The Options help line's label, while the list has a save focused.
    /// `[ours]`: the PS2 shows Delete there in Save mode only (main.f4 pc
    /// 76-90, main.f35 pc 0-5); Options (Rename, Delete) shows in both.
    pub fn options_help(&self) -> Option<&str> {
        (self.step == SaveStep::List && self.selected_name().is_some())
            .then_some(self.texts.options.as_str())
    }

    /// The accept help: "Load" or "Save" (main.f23 pc 99-162).
    pub fn accept_help(&self) -> &str {
        match self.mode {
            SaveMode::Load => &self.texts.btn_load,
            SaveMode::Save => &self.texts.btn_save,
        }
    }

    /// The window's title (`gButtonWindow_fnSetText`, main.f23 pc 99-146).
    pub fn title(&self) -> &str {
        match self.mode {
            SaveMode::Load => &self.texts.load_title,
            SaveMode::Save => &self.texts.save_title,
        }
    }

    /// The list stays on screen behind this step's popup: the save prompt,
    /// the load prompt and the delete question hide it (`ifs_campaign_load_SetVis`
    /// nil in main.f8, f13, f35), the list-full popup and the overwrite
    /// question do not (main.f32 pc 95-121, `ifs_saveop` main.f30).
    pub fn list_shown(&self) -> bool {
        matches!(
            self.step,
            SaveStep::List | SaveStep::ListFull | SaveStep::Overwrite
        )
    }

    /// The row the list's `k`-th visible line shows: "< Save as New >", a
    /// save's name and date, or none.
    pub fn row(&self, i: usize) -> Option<(&str, &str, bool)> {
        let first = self.first_save_row();
        if i < first {
            return Some((&self.texts.save_as_new, "", false));
        }
        let k = i - first;
        let name = self.names.get(k)?;
        let date = self.dates.get(k).map_or("", String::as_str);
        Some((name, date, true))
    }

    /// The text shown when the list is empty (`nogames`, main pc 65-77).
    pub fn no_games(&self) -> Option<&str> {
        (self.row_count() == 0).then_some(self.texts.no_games.as_str())
    }

    fn popup(&mut self, rows: Vec<(RowId, String)>, focus: usize) {
        self.stack = Stack {
            title: String::new(),
            rows: rows
                .into_iter()
                .map(|(id, label)| StackRow {
                    id,
                    label,
                    enabled: true,
                })
                .collect(),
            focus,
            left: false,
            y_add: -32.0,
            note: None,
        };
    }

    pub(super) fn rebuild(&mut self) {
        let t = self.texts.clone();
        match self.step {
            SaveStep::Prompt => self.popup(
                vec![
                    (RowId::SaveContinue, t.continue_no_save),
                    (RowId::SaveConfirm, t.save),
                ],
                1,
            ),
            SaveStep::ConfirmLoad => self.popup(
                vec![
                    (RowId::LoadCancel, t.load_cancel),
                    (RowId::LoadContinue, t.load_continue),
                ],
                1,
            ),
            SaveStep::Overwrite | SaveStep::Delete => {
                self.popup(vec![(RowId::SaveYes, t.yes), (RowId::SaveNo, t.no)], 1)
            }
            SaveStep::ListFull => self.popup(vec![(RowId::SaveOk, t.ok)], 0),
            SaveStep::Options => self.popup(
                vec![
                    (RowId::SaveRename, t.rename),
                    (RowId::SaveRemove, t.delete),
                    (RowId::LoadCancel, t.load_cancel),
                ],
                0,
            ),
            SaveStep::List => {
                let count = self.row_count();
                let mut rows = Vec::new();
                if count == 0 {
                    rows.push(StackRow {
                        id: RowId::NoSavedGames,
                        label: t.no_games,
                        enabled: false,
                    });
                    self.selected = 0;
                } else {
                    self.selected = self.selected.min(count - 1);
                    let win = count.min(LIST_SHOWN);
                    self.first = list_first(self.selected, self.first, count);
                    let start = self.first;
                    for i in start..start + win {
                        let label = if i < self.first_save_row() {
                            t.save_as_new.clone()
                        } else {
                            self.names[i - self.first_save_row()].clone()
                        };
                        let id = if i < self.first_save_row() {
                            RowId::SaveAsNew
                        } else {
                            RowId::SaveSlot((i - self.first_save_row()) as u8)
                        };
                        rows.push(StackRow {
                            id,
                            label,
                            enabled: true,
                        });
                    }
                    self.stack.focus = self.selected - start;
                }
                let focus = if count == 0 { 0 } else { self.stack.focus };
                self.stack = Stack {
                    title: match self.mode {
                        SaveMode::Save => t.save_title,
                        SaveMode::Load => t.load_title,
                    },
                    rows,
                    focus,
                    left: true,
                    y_add: 0.0,
                    note: self.message.clone(),
                };
            }
        }
    }

    /// The screen as the shared list window draws and hit-tests it, with
    /// `back` as its Back help.
    pub(crate) fn list_view(&self, back: &str) -> ListView {
        ListView {
            title: self.title().to_owned(),
            rows: (0..self.row_count())
                .filter_map(|i| self.row(i))
                .map(|(name, detail, icon)| ListRow {
                    name: name.to_owned(),
                    detail: detail.to_owned(),
                    icon,
                })
                .collect(),
            selected: self.selected,
            first: self.first,
            empty: self.no_games().map(str::to_owned),
            shown: self.list_shown(),
            popup: self
                .popup_spec()
                .zip(self.prompt())
                .map(|(spec, text)| ListPopup {
                    text: text.to_owned(),
                    buttons: self.stack.clone(),
                    spec,
                }),
            message: self.message.clone(),
            back: (self.step != SaveStep::Overwrite).then(|| back.to_owned()),
            accept: self.accept_help().to_owned(),
            delete: self.options_help().map(str::to_owned),
            window: None,
        }
    }

    fn default_row(&self) -> usize {
        self.current
            .as_ref()
            .and_then(|c| self.names.iter().position(|n| n == c))
            .map_or(0, |i| i + self.first_save_row())
    }
}

impl ShellMenus {
    /// Open the save screen in `mode`, back to `back_to` when it closes;
    /// `prompt` first asks the save or the load question.
    pub fn open_campaign_saves(&mut self, mode: SaveMode, back_to: SaveReturn, prompt: bool) {
        let s = &mut self.campaign_saves;
        s.mode = mode;
        s.back_to = back_to;
        s.pending = None;
        s.message = None;
        // `[ours]` Load asks once a save is picked, not before the list.
        s.step = match (prompt, mode) {
            (true, SaveMode::Save) => SaveStep::Prompt,
            _ => SaveStep::List,
        };
        s.selected = s.default_row();
        s.first = s.selected;
        s.rebuild();
        self.go(Page::CampaignSaves);
    }

    /// The saves' names and dates in the list's order (the game sends them
    /// whenever the profile's saves change).
    pub fn set_campaign_saves(&mut self, names: Vec<String>, dates: Vec<String>) {
        let s = &mut self.campaign_saves;
        if s.names == names && s.dates == dates {
            return;
        }
        s.names = names;
        s.dates = dates;
        s.rebuild();
    }

    fn close_campaign_saves(&mut self) {
        self.campaign_saves.pending = None;
        let to = match self.campaign_saves.back_to {
            SaveReturn::Battle => Page::CampaignBattle,
            SaveReturn::Menu => Page::CampaignMenu,
            SaveReturn::Quit => Page::Singleplayer,
            SaveReturn::NewLoad => Page::RiseNewLoad,
        };
        if to == Page::CampaignMenu {
            self.campaign_menu.focus = self.campaign_menu.first();
        }
        self.go(to);
    }

    fn saves_step_to(&mut self, step: SaveStep) {
        self.campaign_saves.step = step;
        self.campaign_saves.rebuild();
        self.on_page = 0.0;
    }

    /// Square on the list: the focused save's Options.
    pub fn campaign_save_options(&mut self) {
        let s = &self.campaign_saves;
        if self.page != Page::CampaignSaves || s.options_help().is_none() {
            return;
        }
        self.cues.play(MenuSound::Accept);
        self.saves_step_to(SaveStep::Options);
    }

    /// The name keyboard's Accept: write the pending save, first asking
    /// when it would replace one.
    pub fn campaign_save_named(&mut self, name: String) -> Option<ShellCommand> {
        let s = &mut self.campaign_saves;
        if let Some(old) = s.pending.take_if(|p| p.rename).and_then(|p| p.replace) {
            let taken = s
                .names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&name) && *n != old);
            if name == old || taken {
                s.message = taken.then(|| format!("A save named {name} already exists"));
                self.saves_step_to(SaveStep::List);
                return None;
            }
            let replace = Some(old);
            s.pending = Some(SaveWrite {
                replace,
                name,
                rename: true,
            });
            return Some(ShellCommand::WriteCampaignSave);
        }
        let replace = s.pending.take().and_then(|p| p.replace).or_else(|| {
            s.names
                .iter()
                .find(|n| n.eq_ignore_ascii_case(&name))
                .cloned()
        });
        let overwrite = replace.is_some();
        s.pending = Some(SaveWrite {
            replace,
            name,
            rename: false,
        });
        if overwrite {
            self.saves_step_to(SaveStep::Overwrite);
            None
        } else {
            Some(ShellCommand::WriteCampaignSave)
        }
    }

    /// The keyboard closed without a name: back on the list.
    pub fn campaign_save_name_cancelled(&mut self) {
        self.campaign_saves.pending = None;
        self.saves_step_to(SaveStep::List);
    }

    /// The game wrote the pending save (`Err`: the reason it did not).
    pub fn campaign_save_written(&mut self, result: Result<(), String>) {
        let written = self.campaign_saves.pending.take();
        if let Some(w) = written.as_ref().filter(|w| w.rename) {
            // A rename stays on the list, on the renamed save.
            let s = &mut self.campaign_saves;
            if s.current.is_some() && s.current == w.replace {
                s.current = Some(w.name.clone());
            }
            if let Some(i) = s.names.iter().position(|n| *n == w.name) {
                s.selected = i + s.first_save_row();
            }
            s.message = result.err();
            self.saves_step_to(SaveStep::List);
            return;
        }
        match result {
            Ok(()) => {
                self.campaign_saves.current = written.map(|w| w.name);
                self.close_campaign_saves();
            }
            Err(message) => {
                self.campaign_saves.message = Some(message);
                self.cues.play(MenuSound::Error);
                self.saves_step_to(SaveStep::List);
            }
        }
    }

    /// The game read the focused save: its turn opens on the planet screen.
    pub fn campaign_save_loaded(&mut self, turn: usize) {
        self.campaign_saves.current = self.campaign_saves.selected_name().map(str::to_owned);
        self.select_campaign_mission(turn);
        self.go(Page::CampaignBattle);
    }

    /// The game could not read or delete a save.
    pub fn campaign_save_failed(&mut self, message: String) {
        self.campaign_saves.message = Some(message);
        self.cues.play(MenuSound::Error);
        self.saves_step_to(SaveStep::List);
    }

    /// The game deleted the focused save (and sent the new names).
    pub fn campaign_save_deleted(&mut self) {
        let s = &mut self.campaign_saves;
        if s.current.as_ref().is_some_and(|c| !s.names.contains(c)) {
            s.current = None;
        }
        self.saves_step_to(SaveStep::List);
    }

    pub(super) fn step_campaign_saves(&mut self, input: MenuInput) -> Option<ShellCommand> {
        let step = self.campaign_saves.step;
        if input.back {
            match step {
                SaveStep::List => {
                    self.cues.play(MenuSound::Exit);
                    self.close_campaign_saves();
                    return None;
                }
                SaveStep::ListFull => {
                    self.cues.play(MenuSound::Accept);
                    self.saves_step_to(SaveStep::List);
                    return None;
                }
                _ => return None,
            }
        }
        if step == SaveStep::List {
            let count = self.campaign_saves.row_count();
            if count > 0 && (input.up || input.down) {
                let s = &mut self.campaign_saves;
                s.selected = if input.up {
                    (s.selected + count - 1) % count
                } else {
                    (s.selected + 1) % count
                };
                s.rebuild();
                self.cues.play(MenuSound::Select);
            }
            if !input.confirm {
                return None;
            }
            let s = &self.campaign_saves;
            if count == 0 {
                self.cues.play(MenuSound::Accept);
                self.close_campaign_saves();
                return None;
            }
            self.cues.play(MenuSound::Accept);
            return match s.mode {
                SaveMode::Load => {
                    self.saves_step_to(SaveStep::ConfirmLoad);
                    None
                }
                SaveMode::Save => {
                    let replace = s.selected_name().map(str::to_owned);
                    if replace.is_none() && s.names.len() >= MAX_SAVES {
                        self.saves_step_to(SaveStep::ListFull);
                        return None;
                    }
                    self.campaign_saves.pending = Some(SaveWrite {
                        replace,
                        name: String::new(),
                        rename: false,
                    });
                    Some(ShellCommand::EditCampaignSaveName)
                }
            };
        }
        let s = &mut self.campaign_saves.stack;
        if input.up || input.down {
            let before = s.focus;
            s.focus = s.follow(if input.up { -1 } else { 1 });
            if s.focus != before {
                self.cues.play(MenuSound::Select);
            }
        }
        if !input.confirm {
            return None;
        }
        let row = s.rows.get(s.focus).map(|r| r.id)?;
        let accept = matches!(
            row,
            RowId::SaveConfirm
                | RowId::LoadContinue
                | RowId::SaveYes
                | RowId::SaveOk
                | RowId::SaveRename
                | RowId::SaveRemove
        );
        self.cues.play(if accept {
            MenuSound::Accept
        } else {
            MenuSound::Cancel
        });
        match row {
            RowId::LoadContinue => return Some(ShellCommand::LoadCampaignSave),
            RowId::SaveConfirm | RowId::SaveOk | RowId::LoadCancel => {
                self.saves_step_to(SaveStep::List)
            }
            RowId::SaveContinue => self.close_campaign_saves(),
            RowId::SaveRename => {
                let replace = self.campaign_saves.selected_name().map(str::to_owned);
                let name = String::new();
                self.campaign_saves.pending = Some(SaveWrite {
                    replace,
                    name,
                    rename: true,
                });
                self.saves_step_to(SaveStep::List);
                return Some(ShellCommand::EditCampaignSaveName);
            }
            RowId::SaveRemove => self.saves_step_to(SaveStep::Delete),
            RowId::SaveYes if step == SaveStep::Overwrite => {
                return Some(ShellCommand::WriteCampaignSave)
            }
            RowId::SaveYes => return Some(ShellCommand::DeleteCampaignSave),
            RowId::SaveNo => {
                self.campaign_saves.pending = None;
                self.saves_step_to(SaveStep::List);
            }
            _ => {}
        }
        None
    }
}

/// The PS2's safe area: x, y, width, height (`analysis/re-bf2-shell.md`
/// §3.5).
const SAFE: [f32; 4] = [25.6, 22.4, 460.8, 403.2];
/// The shell's centre (`ScreenRelativeX` / `ScreenRelativeY` 0.5).
const MID: [f32; 2] = [256.0, 224.0];
/// `ScriptCB_GetFontHeight("gamefont_small")` (`analysis/re-bf2-menus.md`
/// §2.2).
const SMALL_H: f32 = 18.0;
/// A save's row: two lines and 4 (main.f36 pc 4-17).
pub const LIST_ROW: f32 = 2.0 * SMALL_H + 4.0;
/// The rows shown: `floor(safe height x 0.75 / row)` (main.f36 pc 18-28).
pub const LIST_SHOWN: usize = 7;
const WINDOW_W: f32 = 0.9 * SAFE[2];
const WINDOW_H: f32 = LIST_SHOWN as f32 * LIST_ROW + 30.0;
/// The `NewButtonWindow`: 0.9 x the safe width, the rows + 30 tall,
/// centred 10 above the middle (main.f36 pc 0-42).
pub const LIST_WINDOW: [f32; 4] = [
    MID[0] - WINDOW_W * 0.5,
    MID[1] - 10.0 - WINDOW_H * 0.5,
    MID[0] + WINDOW_W * 0.5,
    MID[1] - 10.0 + WINDOW_H * 0.5,
];
/// The rows: the window's width - 40, centred (main.f36 pc 44-48).
const LIST_X: [f32; 2] = [
    MID[0] - (WINDOW_W - 40.0) * 0.5,
    MID[0] + (WINDOW_W - 40.0) * 0.5,
];
/// OURS: the first row's top, the window's 30 spare units split evenly.
/// trace: `ListManager_fnInitList`'s `yTop`.
const LIST_TOP: f32 = LIST_WINDOW[1] + 15.0;
/// The type icon: 1.5 x the font's height square, 10 in, centred on the row
/// (main.f0 pc 10-29).
const ICON: [f32; 2] = [10.0, 1.5 * SMALL_H];
/// The name and date: 20 right of the icon, the name's line one font height
/// - 2 above the row's middle, the date's at it (main.f0 pc 30-71).
const TEXT_X: f32 = ICON[0] + ICON[1] + 10.0;
const NAME_Y: f32 = -SMALL_H + 2.0;
/// A row's lines sit this far apart (the name's above the date's).
const LINE_PITCH: f32 = -NAME_Y;
/// `[ours]` A placed window's (a list beside a scene, [`ListView::window`])
/// rows: inset the border's width a side, its text 10 in (no save icon
/// column). measure: the GC body view's longest stock site name in full.
const PLACED_INSET: f32 = 16.0;
/// The type icon of a Rise of the Empire save (main.f1 pc 22-33).
pub const ROTE_ICON: &str = "rote_icon";
/// The `listbox_cursor` line around the focused row: the sheet's line sits 3
/// texels in across and 4 / 10 down / up of its 64 (`shell_ia`'s
/// `cursor_box`), drawn as a `NewButtonWindow` the row's width and its
/// height + 10 with 16-unit corners (`listmanager` main.f0 pc 149-154): 3 in,
/// 36 tall. [M] centred on the row (the PS2's Load Game frame: the line's
/// middle 0.5 units above the name and date's).
const CURSOR: [f32; 2] = [3.0, LIST_ROW + 10.0 - 14.0];
/// The bottom scroll arrow sits 10 higher (`fBottomArrowYOffset`, main pc
/// 16).
const ARROW_LIFT: f32 = 10.0;
/// `gButtonWidthPad`, `gPopupWidthPad` / `gPopupHeightPad`
/// (`analysis/re-bf2-shell.md` §3.1).
const BUTTON_PAD: f32 = 100.0;
const POPUP_PAD: f32 = 32.0;
/// A popup button: `gamefont_small` + `gButtonHeightPad` 6, every + 4
/// (`gButtonGutter`, `ifelem_button` main.f6 pc 30-42).
const POPUP_ROW: f32 = SMALL_H + 6.0;
const POPUP_PITCH: f32 = POPUP_ROW + 4.0;

/// The first row a list window of [`LIST_SHOWN`] rows shows, from its last
/// `first`, so the `selected` of `count` rows stays in it and the window
/// stays full: a move past an edge scrolls one row.
pub(crate) fn list_first(selected: usize, first: usize, count: usize) -> usize {
    list_first_in(selected, first, count, LIST_SHOWN)
}

/// [`list_first`] for a window of `shown` rows.
pub(crate) fn list_first_in(selected: usize, first: usize, count: usize, shown: usize) -> usize {
    let win = count.min(shown.max(1));
    let first = if selected < first {
        selected
    } else if selected >= first + win {
        selected + 1 - win
    } else {
        first
    };
    first.min(count - win)
}

/// A popup as `NewPopup` builds it.
#[derive(Debug, PartialEq)]
pub(crate) struct PopupSpec {
    width: f32,
    height: f32,
    /// `ButtonHeightHint` (50 when unset, `popups_common` main.f0 pc 106-109).
    hint: f32,
    no_thin: bool,
    /// The text's top from the middle.
    y2: f32,
    /// The button layout's `yTop`.
    y_top: f32,
    /// `fMinWidth` = the buttons' width + 20 (`popup_loadsave2` main.f1 pc
    /// 38-39, `popup_yesno` main.f0 pc 33-34).
    fit_buttons: bool,
}

/// `Popup_LoadSave2` (`popup_loadsave2` main pc 0-18, 35-68).
pub(crate) const LOADSAVE2: PopupSpec = PopupSpec {
    width: 460.0,
    height: 280.0,
    hint: 95.0,
    no_thin: true,
    y2: -80.0,
    y_top: -10.0,
    fit_buttons: true,
};
/// `Popup_YesNo` (`popup_yesno` main pc 8-30; `Vertical_YesNoButtons_layout`
/// `popups_common` main pc 24-39).
/// `[ours]` The save Options popup (Rename, Delete, Cancel): the Yes / No
/// box with room for a third button. replace: a PS2 popup with three
/// buttons, if one is measured.
pub(crate) const OPTIONS: PopupSpec = PopupSpec {
    hint: YESNO.hint + POPUP_PITCH,
    ..YESNO
};

pub(crate) const YESNO: PopupSpec = PopupSpec {
    width: 300.0,
    height: 180.0,
    hint: 75.0,
    no_thin: false,
    y2: -80.0,
    y_top: 1.0,
    fit_buttons: true,
};
/// `Popup_Ok_Large` (`popup_ok_large` main pc 0-14; `OkButton_layout`
/// `popups_common` main pc 0-11). OURS: its `gamefont_medium` text drawn in
/// `gamefont_small` (the menu face has no medium set). trace: the medium
/// set's metrics in the menu face.
pub(crate) const OK_LARGE: PopupSpec = PopupSpec {
    width: 400.0,
    height: 240.0,
    hint: 50.0,
    no_thin: false,
    y2: -110.0,
    y_top: 0.0,
    fit_buttons: false,
};

/// `Popup_Tutorial` (`popup_tutorial` main pc 4-47): the safe width across,
/// 0.4 x the safe height, `ButtonHeightHint` 50, the text 80 above its
/// centre, `OkButton_layout` (`yTop` 0). Its centre is ScreenRelative
/// (0.5, 0.35) on the safe area: [`TUTORIAL_CENTRE`].
pub(crate) const TUTORIAL: PopupSpec = PopupSpec {
    width: SAFE[2],
    height: 0.4 * SAFE[3],
    hint: 50.0,
    no_thin: false,
    y2: -80.0,
    y_top: 0.0,
    fit_buttons: false,
};
pub(crate) const TUTORIAL_CENTRE: [f32; 2] = [MID[0], SAFE[1] + 0.35 * SAFE[3]];

/// A list row of `lines` lines: the save list's two are [`LIST_ROW`], each
/// more adds a [`LINE_PITCH`].
pub(crate) fn list_row_h(lines: usize) -> f32 {
    LIST_ROW + LINE_PITCH * lines.saturating_sub(2) as f32
}

/// A list window's height for `shown` rows of `lines` lines (the rows + 30,
/// main.f36 pc 0-42).
pub(crate) fn list_window_h(shown: usize, lines: usize) -> f32 {
    shown as f32 * list_row_h(lines) + 30.0
}

/// One row of a list window: its name and its detail (a save's date; each
/// further `\n` line of it is one more line in every row), and whether the
/// save icon shows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListRow {
    pub(crate) name: String,
    pub(crate) detail: String,
    pub(crate) icon: bool,
}

/// A popup over a list window: its text, its buttons as a [`Stack`] (their
/// labels, enabled state and focus) and how `NewPopup` sizes it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListPopup {
    pub(crate) text: String,
    pub(crate) buttons: Stack,
    pub(crate) spec: &'static PopupSpec,
}

/// A list window (the save screen, any list drawn like it) as plain data:
/// one drawing ([`Ctx::list_page`]) and one hit test ([`list_target_at`])
/// serve every caller.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListView {
    pub(crate) title: String,
    /// Every row; the window shows [`ListView::shown_rows`] of them from
    /// `first`.
    pub(crate) rows: Vec<ListRow>,
    pub(crate) selected: usize,
    pub(crate) first: usize,
    /// The line shown when there are no rows.
    pub(crate) empty: Option<String>,
    /// The window is drawn (a popup may hide it); its help lines with it.
    pub(crate) shown: bool,
    pub(crate) popup: Option<ListPopup>,
    /// `[ours]` a note under the window.
    pub(crate) message: Option<String>,
    /// The help lines: Back (none: not shown), Accept, and the Delete line.
    pub(crate) back: Option<String>,
    pub(crate) accept: String,
    pub(crate) delete: Option<String>,
    /// The window's box in shell units; `None`: the save screen's own
    /// ([`LIST_WINDOW`]), centred.
    pub(crate) window: Option<[f32; 4]>,
}

impl ListView {
    /// The lines every row has: the name and the detail's lines, at least
    /// the save list's two.
    pub(crate) fn row_lines(&self) -> usize {
        let detail = |r: &ListRow| r.detail.split('\n').count();
        (1 + self.rows.iter().map(detail).max().unwrap_or(1)).max(2)
    }

    /// The room a row's line has across before it ends in an ellipsis.
    #[cfg(test)]
    pub(crate) fn text_room(&self) -> f32 {
        ListGeometry::of(self).text_room()
    }

    /// How many rows the window shows at most: [`LIST_SHOWN`], or as many
    /// of [`ListView::row_lines`] as a placed window's rows + 30 hold.
    pub(crate) fn shown_rows(&self) -> usize {
        match self.window {
            None => LIST_SHOWN,
            Some(w) => {
                let room = w[3] - w[1] - 30.0 + 0.01;
                ((room / list_row_h(self.row_lines())).floor() as usize).max(1)
            }
        }
    }
}

/// Where a list window sits: its box, its rows' span across and height, the
/// first row's top, its text's x in a row, how many rows it shows and the
/// middle its arrows and empty line use, in shell units.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ListGeometry {
    window: [f32; 4],
    xs: [f32; 2],
    top: f32,
    row_h: f32,
    text_x: f32,
    lines: usize,
    shown: usize,
    mid: [f32; 2],
}

impl ListGeometry {
    /// The save screen's window ([`LIST_WINDOW`]), or `v`'s placed box (a
    /// list beside a planet) with [`PLACED_INSET`] rows and no icon column.
    fn of(v: &ListView) -> Self {
        let lines = v.row_lines();
        let shown = v.rows.len().min(v.shown_rows());
        match v.window {
            None => Self {
                window: LIST_WINDOW,
                xs: LIST_X,
                top: LIST_TOP,
                row_h: list_row_h(lines),
                text_x: TEXT_X,
                lines,
                shown,
                mid: MID,
            },
            Some(w) => Self {
                window: w,
                xs: [w[0] + PLACED_INSET, w[2] - PLACED_INSET],
                top: w[1] + 15.0,
                row_h: list_row_h(lines),
                text_x: ICON[0],
                lines,
                shown,
                mid: [(w[0] + w[2]) * 0.5, (w[1] + w[3]) * 0.5],
            },
        }
    }

    /// The `k`-th visible row's box.
    fn row(&self, k: usize) -> [f32; 4] {
        let y = self.top + self.row_h * k as f32;
        [self.xs[0], y, self.xs[1], y + self.row_h]
    }

    /// The room a row's text has across (ended in an ellipsis past it).
    fn text_room(&self) -> f32 {
        self.xs[1] - self.xs[0] - 20.0 - self.text_x
    }
}

/// What a pointer is over on a list window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListTarget {
    /// The row of that index in [`ListView::rows`].
    Row(usize),
    /// The popup's button of that index.
    Popup(usize),
    /// A scroll arrow while it is drawn: the one under the rows (`down`) or
    /// the one over them. A click steps the selection that way, as the pad
    /// does, so the window follows it.
    More { down: bool },
}

/// A popup laid out: its frame, its text's lines from `text_top`, centred,
/// and its buttons' bars, in shell units.
#[derive(Debug, Clone, PartialEq)]
pub struct PopupLayout {
    pub frame: [f32; 4],
    pub lines: Vec<String>,
    pub text_top: f32,
    pub buttons: Vec<[f32; 4]>,
}

impl CampaignSaves {
    fn popup_spec(&self) -> Option<&'static PopupSpec> {
        Some(match self.step {
            SaveStep::Prompt | SaveStep::ConfirmLoad => &LOADSAVE2,
            SaveStep::Overwrite | SaveStep::Delete => &YESNO,
            SaveStep::Options => &OPTIONS,
            SaveStep::ListFull => &OK_LARGE,
            SaveStep::List => return None,
        })
    }

    /// The step's popup laid out ([`popup_layout`]).
    pub fn popup_layout(&self, font: &HudFont) -> Option<PopupLayout> {
        let spec = self.popup_spec()?;
        let text = self.prompt()?;
        Some(popup_layout(font, spec, text, &self.stack.rows))
    }

    /// The list's `k`-th visible row's box.
    #[cfg(test)]
    fn list_row(k: usize) -> [f32; 4] {
        let geometry = ListGeometry {
            window: LIST_WINDOW,
            xs: LIST_X,
            top: LIST_TOP,
            row_h: LIST_ROW,
            text_x: TEXT_X,
            lines: 2,
            shown: LIST_SHOWN,
            mid: MID,
        };
        geometry.row(k)
    }
}

/// A `spec` popup with `text` over the `buttons` as
/// `gPopup_fnSetTitle_Internal` sizes it (`popups_common` main.f0): the text box 0.75 x the width - 32, the
/// width - 32 when the popup is never thin, the text is taller than 0.45 x
/// the height or the box is under 1.5 x `gButtonWidthPad` (pc 0-94); at
/// least `fMinWidth`; the frame the text + 32 across and the text + 32 +
/// `ButtonHeightHint` down, its middle the text's top + half its height -
/// 16; the buttons from the text's bottom + 14 (pc 95-135). Buttons are
/// as wide as the widest label + the pad (`ShowHideVerticalButtons`
/// f7 pc 36-64); button k sits at `yTop` + (k + 1) x height + k x gutter
/// (f7 pc 240-265), the bar centred there ([M] the main menu's rows: row 0
/// at the script's 237.8, its bar 224.3..252.3).
/// OURS: the pad is the stacks' measured [`BAR_PAD`] (the popup's
/// `HardWidthMax` from an earlier showing is not applied). measure: a PS2
/// frame of the save prompt.
pub(crate) fn popup_layout(
    font: &HudFont,
    spec: &PopupSpec,
    text: &str,
    buttons: &[StackRow],
) -> PopupLayout {
    let style = &BODY;
    let measure = |room: f32| {
        let lines = crate::typography::wrap(font, style, text, room);
        let w = lines
            .iter()
            .map(|l| crate::typography::width(font, style, l))
            .fold(0.0, f32::max);
        let h = lines.len() as f32 * style.line;
        (lines, w, h)
    };
    popup_layout_in(font, spec, MID, buttons, &measure)
}

/// [`popup_layout`] for a popup centred on `centre` (its `ScreenRelative`
/// point), its text broken by `measure(room)` into (lines, widest, height).
pub(crate) fn popup_layout_in(
    font: &HudFont,
    spec: &PopupSpec,
    centre: [f32; 2],
    buttons: &[StackRow],
    measure: &dyn Fn(f32) -> (Vec<String>, f32, f32),
) -> PopupLayout {
    let label = buttons
        .iter()
        .map(|r| crate::typography::width(font, &BODY, &r.label))
        .fold(0.0, f32::max);
    let button_w = label + BAR_PAD;
    let min_w = if spec.fit_buttons {
        button_w + 20.0
    } else {
        0.0
    };
    let thin = (spec.width * 0.75 - POPUP_PAD).max(min_w);
    let (mut lines, mut text_w, mut text_h) = measure(thin);
    if spec.no_thin || text_h > 0.45 * spec.height || thin < 1.5 * BUTTON_PAD {
        (lines, text_w, text_h) = measure((spec.width - POPUP_PAD).max(min_w));
    }
    let w = text_w.max(min_w) + POPUP_PAD;
    let h = text_h + POPUP_PAD + spec.hint;
    let text_top = centre[1] + spec.y2;
    let mid = text_top + h * 0.5 - 16.0;
    let first = text_top + text_h + 14.0 + spec.y_top + POPUP_ROW * 0.5;
    let buttons = (0..buttons.len())
        .map(|k| {
            let y = first + POPUP_PITCH * k as f32;
            [
                centre[0] - button_w * 0.5,
                y,
                centre[0] + button_w * 0.5,
                y + POPUP_ROW,
            ]
        })
        .collect();
    PopupLayout {
        frame: [
            centre[0] - w * 0.5,
            mid - h * 0.5,
            centre[0] + w * 0.5,
            mid + h * 0.5,
        ],
        lines,
        text_top,
        buttons,
    }
}

/// The save screen's row (its stack's index) under a window-space pointer:
/// a popup's button, or a visible list row. `font` is `gamefont_small`'s.
pub fn row_at(
    font: &HudFont,
    menus: &ShellMenus,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<usize> {
    if menus.page != Page::CampaignSaves {
        return None;
    }
    let s = &menus.campaign_saves;
    match list_target_at(font, &s.list_view(&menus.back), point, size)? {
        ListTarget::Popup(k) => Some(k),
        ListTarget::Row(i) => Some(i - s.first),
        ListTarget::More { .. } => None,
    }
}

/// The popup button or the visible list row of `v` under a window-space
/// pointer. `font` is `gamefont_small`'s.
pub(crate) fn list_target_at(
    font: &HudFont,
    v: &ListView,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<ListTarget> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let box_w = 4.0 / 3.0 * size[1];
    let x = (point[0] - (size[0] - box_w) * 0.5) / (box_w / 512.0);
    let y = point[1] / (size[1] / 448.0);
    let inside = |[x0, y0, x1, y1]: [f32; 4]| x >= x0 && x <= x1 && y >= y0 && y <= y1;
    if let Some(p) = &v.popup {
        let rows = &p.buttons.rows;
        return popup_layout(font, p.spec, &p.text, rows)
            .buttons
            .into_iter()
            .zip(rows)
            .position(|(r, row)| row.enabled && inside(r))
            .map(ListTarget::Popup);
    }
    if !v.shown {
        return None;
    }
    let g = ListGeometry::of(v);
    let count = v.rows.len();
    let shown = g.shown;
    if let Some(k) = (0..shown).find(|&k| inside(g.row(k))) {
        return Some(ListTarget::Row(v.first + k));
    }
    // The arrows off the rows (the lower one overlaps the last row, which
    // keeps its hits), padded as a help line is across.
    let [a0, _, ah] = crate::shell_ia::ARROW;
    let pad = crate::spawn_draw::HELP_PAD[0];
    let cx = g.mid[0];
    let bottom = g.top + g.row_h * shown as f32 - ARROW_LIFT;
    let up = [cx + a0 - pad, g.top - ah - pad, cx - a0 + pad, g.top];
    let down = [cx + a0 - pad, bottom, cx - a0 + pad, bottom + ah + pad];
    if v.first > 0 && inside(up) {
        Some(ListTarget::More { down: false })
    } else if v.first + shown < count && inside(down) {
        Some(ListTarget::More { down: true })
    } else {
        None
    }
}

impl Ctx<'_> {
    /// The save screen through the shared list window.
    pub(crate) fn campaign_saves_page(&mut self, m: &ShellMenus, size: [f32; 2]) {
        let v = m.campaign_saves.list_view(&m.back);
        self.list_page(&v, m.on_page, m.pulse.alpha(), size);
    }

    /// A list window page: the window (unless its popup hides it), the
    /// popup `on_page` seconds into its buttons' entrance with the focused
    /// one pulsing at `pulse`, and the help lines the window shows.
    pub(crate) fn list_page(&mut self, v: &ListView, on_page: f32, pulse: f32, size: [f32; 2]) {
        let centre = screen_at(size, Anchor::Centre);
        if v.shown {
            self.list_window(&centre, v);
        }
        let popup = v.popup.as_ref().and_then(|p| {
            let f = self.face(BODY.face)?;
            Some((p, popup_layout(f, p.spec, &p.text, &p.buttons.rows)))
        });
        if let Some((popup, p)) = popup {
            self.bordered(&centre, p.frame);
            for (i, line) in p.lines.iter().enumerate() {
                self.text(
                    &centre,
                    &BODY,
                    line,
                    (MID[0], p.text_top + i as f32 * BODY.line),
                    HAlign::Center,
                    tint::BODY,
                );
            }
            let stack = &popup.buttons;
            let n = stack.rows.len();
            for (k, (row, r)) in stack.rows.iter().zip(&p.buttons).enumerate() {
                let row =
                    Ctx::flashy_row_from_stack(row, *r, k, n, false, stack.focus, pulse, &BODY);
                self.flashy_row(&centre, &row, on_page - ROW_REVEAL * (k + 1) as f32);
            }
        }
        if !v.shown {
            return;
        }
        if let Some(back) = &v.back {
            self.help(size, false, Prompt::Back, back);
        }
        self.help(size, true, Prompt::Accept, &v.accept);
        if let Some(delete) = &v.delete {
            self.help_bottom(
                size,
                true,
                Prompt::Done,
                delete,
                size[1] - super::DELETE_HELP_LIFT * size[1] / 448.0,
            );
        }
    }

    /// The list window: its title bar, a row per visible row, the cursor
    /// on the selected one, the scroll arrows, the empty line when there
    /// are no rows, the note under it.
    pub(crate) fn list_window(&mut self, c: &Screen, v: &ListView) {
        let g = ListGeometry::of(v);
        self.window_box(c, g.window, Some(&v.title));
        if let Some(none) = &v.empty {
            self.text(
                c,
                &BODY,
                none,
                (g.mid[0], g.mid[1]),
                HAlign::Center,
                tint::UNSELECTED,
            );
        }
        let count = v.rows.len();
        let shown = g.shown;
        let room = g.text_room();
        // The lines centred on the row as the save list's two are: the
        // name's one font height - 2 above the middle, each next one
        // LINE_PITCH under it.
        let first_y = NAME_Y - LINE_PITCH * (g.lines - 2) as f32 * 0.5;
        for k in 0..shown {
            let i = v.first + k;
            let Some(row) = v.rows.get(i) else {
                continue;
            };
            let [x0, y0, x1, y1] = g.row(k);
            let mid = (y0 + y1) * 0.5;
            let focused = i == v.selected;
            if focused {
                let inset = CURSOR[0];
                let h = CURSOR[1] + g.row_h - LIST_ROW;
                self.cursor_box(c, [x0 + inset, mid - h * 0.5, x1 - inset, mid + h * 0.5]);
            }
            if row.icon {
                let [ix, side] = ICON;
                self.sheet(
                    c,
                    [x0 + ix, mid - side * 0.5, x0 + ix + side, mid + side * 0.5],
                    [0.0, 0.0, 1.0, 1.0],
                    ROTE_ICON,
                    1.0,
                );
            }
            let style = if focused {
                tint::SELECTED
            } else {
                tint::UNSELECTED
            };
            let lines = std::iter::once(row.name.as_str()).chain(row.detail.split('\n'));
            for (j, line) in lines.enumerate().take(g.lines) {
                let line = self.ellipsized(&BODY, line, room);
                let y = mid + first_y + LINE_PITCH * j as f32;
                self.text(c, &BODY, &line, (x0 + g.text_x, y), HAlign::Left, style);
            }
        }
        let bottom = g.top + g.row_h * shown as f32;
        self.more_arrows(
            c,
            g.mid[0],
            [g.top, bottom - ARROW_LIFT],
            v.first > 0,
            v.first + shown < count,
        );
        if let Some(note) = &v.message {
            let at = (g.mid[0], g.window[3] + 6.0);
            self.text(c, &BODY, note, at, HAlign::Center, tint::NOTE);
        }
    }
}

#[cfg(test)]
mod tests;
