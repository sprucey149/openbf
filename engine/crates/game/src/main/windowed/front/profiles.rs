//! Startup profile selection and the active save binding.

use super::{App, FrontShell, Screen};
use game::profile::{valid_name_char, Store, NAME_LIMIT};
use ui::{
    menu::MenuInput,
    shell_feel::MenuSound,
    shell_ps2::{
        profiles::{Page, Picker, Target},
        Page as ShellPage,
    },
};

#[derive(Default)]
pub(super) struct NameInput {
    pub(super) text: String,
    pub(super) backspaces: usize,
}

fn picker(store: &Store) -> Picker {
    match store.list() {
        Ok(list) => Picker::new(list.names, list.last),
        Err(error) => {
            eprintln!("profiles: {error:#}");
            let mut picker = Picker::new(Vec::new(), None);
            picker.message = Some("Could not read profiles".into());
            picker
        }
    }
}

#[derive(Default)]
pub(super) struct FrameInput {
    pub menu: MenuInput,
    pub start: bool,
    pub edges: u32,
    pub dt: f32,
    pub pointer: Option<([f32; 2], bool)>,
    pub wheel: f32,
}

/// What the one name keyboard asks its screen to do after a frame. The
/// mechanics (typed letters, backspace, the symbols page, focus and pointer
/// clicks) and the common key / symbols / backspace targets are applied in
/// [`step_name_keyboard`]; the two screens keep their own prompts and
/// accept / cancel behaviour.
pub(super) enum NameKeyAction {
    /// Keyboard stays up; nothing else to do.
    None,
    /// The symbols page was toggled: return from the frame's step.
    Symbols,
    /// Back was pressed: close the keyboard the screen's way.
    Cancel,
    /// A picker target the screen must apply (its accept or its profile action).
    Target(Target),
}

/// The screen-specific bits of the shared keyboard. Profile creation pages
/// and scrolls its name list with L1/R1 and the wheel, lets Square delete a
/// listed profile, and only types on the Name page. The save-name keyboard is
/// a bare name page with none of those.
pub(super) struct NameKeys<'a> {
    pub frame: &'a FrameInput,
    pub name_limit: usize,
    pub renderer: Option<&'a render::Renderer>,
    pub list: bool,
}

/// One frame of the profile picker's name keyboard, shared by profile
/// creation and the campaign save-name screen. Both put a `Picker` on `front`
/// (`front.picker` / `front.save_name`); this steps the typed glyphs fed by
/// [`App::profile_keyboard`], the backspaces and symbols key, the focus and
/// pointer clicks, and handles the common key / symbols / backspace targets.
/// The caller applies the returned accept or cancel with its own cues.
pub(super) fn step_name_keyboard(
    menus: &mut ui::shell_ps2::ShellMenus,
    name_input: &mut NameInput,
    pick: &mut Picker,
    keys: NameKeys<'_>,
) -> NameKeyAction {
    let NameKeys {
        frame,
        name_limit,
        renderer,
        list,
    } = keys;
    let editing = matches!(pick.page, Page::Name { .. });
    menus.tick(frame.dt);
    pick.advance(frame.dt);
    let typed = std::mem::take(name_input);
    if !list || editing {
        if typed.backspaces != 0 || frame.edges & game::kbm::MENU_SQUARE != 0 {
            for _ in 0..typed.backspaces.max(1) {
                pick.backspace();
            }
            menus.cues.play(MenuSound::Backspace);
        }
        if !typed.text.is_empty() {
            pick.type_name(&typed.text, name_limit);
            menus.cues.play(MenuSound::Key);
        }
        if typed.backspaces != 0 || !typed.text.is_empty() {
            // After typing, Enter accepts the name.
            pick.set_focus(Target::Accept);
        }
        if frame.edges & game::kbm::MENU_EAST != 0 {
            pick.toggle_symbols();
            menus.cues.play(MenuSound::Key);
            return NameKeyAction::Symbols;
        }
    }
    if frame.menu.back {
        return NameKeyAction::Cancel;
    }
    let old = pick.focus;
    let mut x = isize::from(frame.menu.right) - isize::from(frame.menu.left);
    if !list || editing {
        x += isize::from(frame.edges & game::kbm::MENU_R1 != 0)
            - isize::from(frame.edges & game::kbm::MENU_L1 != 0);
    }
    let y = isize::from(frame.menu.down) - isize::from(frame.menu.up);
    if x != 0 || y != 0 {
        pick.move_focus(x, y);
    }
    // L1 / R1 page the profile list; the save keyboard only moves focus.
    if list {
        if frame.edges & game::kbm::MENU_L1 != 0 {
            pick.page_list(-1);
        } else if frame.edges & game::kbm::MENU_R1 != 0 {
            pick.page_list(1);
        }
        if frame.wheel != 0.0 {
            pick.wheel(frame.wheel);
        }
    }
    let mut action = if frame.start && (!list || editing) {
        // The keyboard's Enter is Start and Select at once: it presses the
        // focused button. The pad's Start always accepts.
        Some(match frame.menu.confirm {
            true => pick.enter_target(),
            false => Target::Accept,
        })
    } else if frame.menu.confirm {
        Some(pick.focus)
    } else if list && matches!(pick.page, Page::List) && frame.edges & game::kbm::MENU_SQUARE != 0 {
        Some(Target::Delete)
    } else {
        None
    };
    if let (Some((point, click)), Some(renderer)) = (frame.pointer, renderer) {
        let (w, h) = renderer.size();
        if let Some(target) = pick.target(point, [w as f32, h as f32]) {
            if !matches!(
                target,
                Target::Delete | Target::Previous | Target::Next | Target::Symbols
            ) {
                pick.point_focus(target);
            }
            if click {
                action = Some(target);
            }
        }
    }
    if pick.focus != old {
        menus.cues.play(MenuSound::Select);
    }
    match action {
        Some(Target::Key(i)) => {
            if let Some(c) = pick.keys().as_bytes().get(i) {
                let mut key = [0; 1];
                pick.type_name(char::from(*c).encode_utf8(&mut key), name_limit);
            }
            menus.cues.play(MenuSound::Key);
            NameKeyAction::None
        }
        Some(Target::Symbols) => {
            pick.toggle_symbols();
            menus.cues.play(MenuSound::Key);
            NameKeyAction::Symbols
        }
        Some(Target::Backspace) => {
            pick.backspace();
            menus.cues.play(MenuSound::Backspace);
            NameKeyAction::None
        }
        Some(Target::Cancel) => NameKeyAction::Cancel,
        Some(other) => NameKeyAction::Target(other),
        None => NameKeyAction::None,
    }
}

impl FrontShell {
    /// A name keyboard takes the typed letters, so they are no menu keys.
    pub(in super::super) fn name_typing(&self) -> bool {
        (self.menus.page == ShellPage::Players
            && self.picker.is_none()
            && self.party.keyboard_typing())
            || self
                .picker
                .as_ref()
                .or(self.save_name.as_ref())
                .is_some_and(|p| matches!(p.page, Page::Name { .. }))
    }

    /// One key for the open name keyboard; whether it was used.
    fn name_key(&mut self, key: &winit::keyboard::Key, text: Option<&str>, pressed: bool) -> bool {
        if *key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Backspace) {
            // Letters of this frame go on after its backspaces: take back one
            // of those first.
            if pressed && self.name_input.text.pop().is_none() {
                self.name_input.backspaces = self.name_input.backspaces.saturating_add(1);
            }
            // The release still lets go of a Backspace held since before.
            return pressed;
        }
        let before = self.name_input.text.len();
        if pressed {
            let typed = text.unwrap_or("").chars().filter(|&c| valid_name_char(c));
            self.name_input.text.extend(typed);
        }
        self.name_input.text.len() != before
    }
}

impl App {
    /// The main menu's Options can rename the current profile: one saved in
    /// the catalog, with no LAN session. Galactic Conquest opens the same
    /// pages over its own page, where the name stays.
    pub(super) fn can_rename_profile(&self, front: &FrontShell) -> bool {
        front.menus.page == ShellPage::Options
            && self.netplay.is_none()
            && self.profile.id().is_some()
    }

    /// Open the name keyboard on the profile's name.
    pub(super) fn open_profile_rename(&mut self, front: &mut FrontShell) {
        if !self.can_rename_profile(front) {
            return;
        }
        // An imported name can be longer than the keyboard allows.
        let name: String = self
            .profile
            .name
            .chars()
            .filter(|&c| valid_name_char(c))
            .take(NAME_LIMIT)
            .collect();
        let mut pick = Picker::new(Vec::new(), None);
        pick.name_title = Some("Rename Profile".into());
        pick.resume_name(name.clone());
        front.name_input = NameInput::default();
        front.save_name = Some(pick);
        front.renaming_profile = Some(name);
    }

    /// The rename keyboard's Accept. A refused name keeps the keyboard up
    /// with the reason; the name it opened with changes nothing.
    pub(super) fn accept_profile_rename(&mut self, front: &mut FrontShell, name: &str) {
        let same = front.renaming_profile.as_deref().map(str::trim) == Some(name.trim());
        if !same || name.trim().is_empty() {
            if let Err(error) = self.profile.rename(name) {
                eprintln!("profile rename: {error:#}");
                if let Some(pick) = front.save_name.as_mut() {
                    pick.message = Some(error.to_string());
                }
                front.cue(MenuSound::Error);
                return;
            }
        }
        front.save_name = None;
        front.renaming_profile = None;
        front.cue(MenuSound::Accept);
    }

    pub(super) fn step_profiles(&mut self, front: &mut FrontShell, frame: FrameInput) -> bool {
        let Some(store) = self.profile_store.as_ref() else {
            return false;
        };
        // Issue #194: profiles P2-P4 hold are greyed here and refused (`title_refuses`).
        let held = front.party.guest_ids();
        if let Some(pick) = front.picker.as_mut() {
            pick.taken = held;
        }
        let Some(pick) = front.picker.as_mut() else {
            let cue = match (front.menus.page, frame.start, frame.menu.back) {
                (ShellPage::Title, true, _) => MenuSound::Accept,
                (ShellPage::Main, _, true) => MenuSound::Exit,
                _ => return false,
            };
            front.picker = Some(picker(store));
            front.menus.tick(frame.dt);
            front.cue(cue);
            return true;
        };

        match step_name_keyboard(
            &mut front.menus,
            &mut front.name_input,
            pick,
            NameKeys {
                frame: &frame,
                name_limit: NAME_LIMIT,
                renderer: self.renderer.as_ref(),
                list: true,
            },
        ) {
            NameKeyAction::None => {}
            NameKeyAction::Symbols => return true,
            NameKeyAction::Cancel => {
                if matches!(front.picker.as_ref().map(|p| &p.page), Some(Page::List)) {
                    front.picker = None;
                    front.menus.profile_cancelled();
                } else if front
                    .picker
                    .as_ref()
                    .is_some_and(|p| matches!(p.page, Page::Delete(_)))
                {
                    self.profile_action(front, Target::No);
                } else {
                    self.profile_action(front, Target::Cancel);
                }
                front.cue(MenuSound::Exit);
                return true;
            }
            NameKeyAction::Target(action) => self.profile_action(front, action),
        }
        true
    }

    fn profile_action(&mut self, front: &mut FrontShell, action: Target) {
        let pick = front.picker.as_mut().unwrap();
        let store = self.profile_store.as_ref().unwrap();
        if game::local_seats::title_refuses(pick, action) {
            pick.message = Some(game::local_seats::TAKEN.into());
            front.cue(MenuSound::Error);
            return;
        }
        let result = match action {
            Target::Profile(i) => store.select(pick.names[i].0).map(Some),
            Target::Create => {
                let suggestion = (1..)
                    .map(|i| format!("Player {i}"))
                    .find(|name| !pick.names.iter().any(|(_, n)| n.eq_ignore_ascii_case(name)))
                    .unwrap();
                pick.edit_name(suggestion);
                Ok(None)
            }
            Target::Delete => {
                let Some((id, _)) = pick.selected() else {
                    return;
                };
                pick.page = Page::Delete(id);
                pick.set_focus(Target::No);
                Ok(None)
            }
            Target::Key(i) => {
                if let Some(c) = pick.keys().as_bytes().get(i) {
                    let mut key = [0; 1];
                    pick.type_name(char::from(*c).encode_utf8(&mut key), NAME_LIMIT);
                }
                front.cue(MenuSound::Key);
                return;
            }
            Target::Symbols => {
                pick.toggle_symbols();
                front.cue(MenuSound::Key);
                return;
            }
            Target::Backspace => {
                pick.backspace();
                front.cue(MenuSound::Backspace);
                return;
            }
            Target::Accept => {
                let Page::Name { text, .. } = &pick.page else {
                    return;
                };
                let name = text.trim();
                let message = if name.is_empty() {
                    Some("Enter at least one character")
                } else if pick
                    .names
                    .iter()
                    .any(|(_, n)| n.trim().eq_ignore_ascii_case(name))
                {
                    Some("That profile name already exists")
                } else {
                    None
                };
                if let Some(message) = message {
                    pick.message = Some(message.into());
                    front.cue(MenuSound::Error);
                    return;
                }
                pick.page = Page::Difficulty(name.to_owned());
                pick.set_focus(Target::Difficulty(1));
                Ok(None)
            }
            Target::Difficulty(i) => {
                let Page::Difficulty(name) = &pick.page else {
                    return;
                };
                store
                    .create(name, core::skill::Difficulty::ALL[i])
                    .map(Some)
            }
            Target::Yes => {
                let Page::Delete(id) = pick.page else { return };
                if let Err(error) = store.delete(id) {
                    Err(error)
                } else {
                    *pick = picker(store);
                    front.cue(MenuSound::Accept);
                    return;
                }
            }
            Target::No => {
                let Page::Delete(id) = pick.page else { return };
                pick.page = Page::List;
                pick.set_focus(
                    pick.names
                        .iter()
                        .position(|(key, _)| *key == id)
                        .map_or(Target::Create, Target::Profile),
                );
                Ok(None)
            }
            Target::Cancel => {
                if let Page::Difficulty(name) = &pick.page {
                    pick.resume_name(name.clone());
                } else {
                    pick.page = Page::List;
                    pick.set_focus(Target::Create);
                }
                Ok(None)
            }
            Target::Previous | Target::Next => {
                pick.page_list(if action == Target::Previous { -1 } else { 1 });
                front.cue(MenuSound::Select);
                return;
            }
        };
        match result {
            Ok(Some(profile)) => {
                self.apply_host_profile(front, profile);
                self.session = Default::default();
                front.ia = None;
                front.menus.profile_selected();
                front.picker = None;
                front.cue(MenuSound::Accept);
            }
            Ok(None) => {
                pick.message = None;
                front.cue(MenuSound::Accept);
            }
            Err(error) => {
                eprintln!("profiles: {error:#}");
                pick.message = Some(error.to_string());
                front.cue(MenuSound::Error);
            }
        }
    }

    /// `profile` becomes the current profile (seat 0's, the host's): its window mode, keys,
    /// bindings, pad warning, music level and campaign unlocks. The title picker also resets
    /// the session and goes to the main menu; the Players screen's seat 0 picker calls only
    /// this, so the other seats and the session options stay as they were (issue #194).
    pub(super) fn apply_host_profile(
        &mut self,
        front: &mut FrontShell,
        profile: game::profile::Profile,
    ) {
        self.profile = profile;
        // The save list's current save was the old profile's.
        front.menus.campaign_saves.current = None;
        super::super::display::hold_window_mode(&mut self.display.held, &mut self.profile);
        self.apply_window_mode();
        self.kbm.follow(&self.profile.settings);
        self.kbm.release_keys();
        self.refresh_context_bindings();
        if let Some(g) = &self.gilrs {
            self.pad_warning = input::log_pads_with(
                g,
                &self.profile.settings.controller_bindings,
                &self.active_pad,
            );
        }
        if let (Some(voice), Some((gain, _))) = (&mut front.music, &front.music_takes) {
            voice.set_volume(
                game::sounds::level_db(*gain * self.profile.settings.music_volume),
                0.1,
            );
        } else {
            front.music_replay = true;
        }
        front
            .menus
            .set_campaign_unlocked(self.profile.campaign.unlocked);
    }

    /// A name keyboard is open and on screen.
    pub(super) fn name_keyboard_up(&self) -> bool {
        matches!(self.screen, Screen::Shell)
            && self.front.as_ref().is_some_and(FrontShell::name_typing)
    }

    pub(in super::super) fn profile_keyboard(&mut self, event: &winit::event::WindowEvent) -> bool {
        if !self.name_keyboard_up() {
            return false;
        }
        let Some(front) = self.front.as_mut() else {
            return false;
        };
        let winit::event::WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } = event
        else {
            return false;
        };
        front.name_key(
            &event.logical_key,
            event.text.as_deref(),
            event.state.is_pressed(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PausePage, Screen};
    use super::*;
    use core::skill::Difficulty;
    use std::path::PathBuf;
    use winit::keyboard::{Key, KeyCode, NamedKey};

    #[test]
    fn profile_picker_routes_start_create_switch_and_delete() {
        let dir =
            std::env::temp_dir().join(format!("openbf-profile-picker-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let store = Store::new(dir.clone());
        let mut app = App::new(
            PathBuf::new(),
            PathBuf::new(),
            super::super::super::tests::setup(None),
            None,
            None,
            None,
            Default::default(),
        );
        app.profile_store = Some(store.clone());
        let mut front = FrontShell::new(&dir);
        let step = |app: &mut App, front: &mut FrontShell, menu: MenuInput, start, edges| {
            assert!(app.step_profiles(
                front,
                FrameInput {
                    menu,
                    start,
                    edges,
                    ..Default::default()
                }
            ));
        };
        let confirm = MenuInput {
            confirm: true,
            ..Default::default()
        };
        let back = MenuInput {
            back: true,
            ..Default::default()
        };
        let start = MenuInput::default();

        step(&mut app, &mut front, start, true, 0);
        assert_eq!(front.menus.page, ShellPage::Title);
        assert_eq!(front.picker.as_ref().unwrap().focus, Target::Create);
        step(&mut app, &mut front, confirm, false, 0);
        front.name_input.text = "Pilot".into();
        step(&mut app, &mut front, confirm, true, 0);
        assert_eq!(front.picker.as_ref().unwrap().focus, Target::Difficulty(1));
        step(&mut app, &mut front, confirm, false, 0);
        assert_eq!(front.menus.page, ShellPage::Main);
        assert!(front.picker.is_none());
        assert_eq!(app.profile.name, "Pilot");
        app.profile.career.kills = 25;
        app.profile.save().unwrap();

        store.create("Rebel", Difficulty::Easy).unwrap();
        step(&mut app, &mut front, back, false, 0);
        assert_eq!(front.picker.as_ref().unwrap().focus, Target::Profile(1));
        step(&mut app, &mut front, confirm, false, 0);
        assert_eq!(app.profile.name, "Rebel");
        assert_eq!(app.profile.settings.difficulty, Difficulty::Easy);
        assert_eq!(app.profile.career.kills, 0);

        step(&mut app, &mut front, back, false, 0);
        step(&mut app, &mut front, start, false, game::kbm::MENU_SQUARE);
        assert_eq!(front.picker.as_ref().unwrap().focus, Target::No);
        step(&mut app, &mut front, confirm, false, 0);
        assert_eq!(store.list().unwrap().names.len(), 2);
        step(&mut app, &mut front, start, false, game::kbm::MENU_SQUARE);
        step(
            &mut app,
            &mut front,
            MenuInput {
                down: true,
                ..Default::default()
            },
            false,
            0,
        );
        step(&mut app, &mut front, confirm, false, 0);
        assert_eq!(store.list().unwrap().names.len(), 1);
        step(&mut app, &mut front, confirm, false, 0);
        assert_eq!(app.profile.name, "Pilot");
        assert_eq!(app.profile.career.kills, 25);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Issue #194: seat 0's pick on the Players screen changes the current profile and
    /// nothing else: the page, the session options and the Instant Action screen stay.
    #[test]
    fn a_seat_zero_pick_keeps_the_players_screen_and_the_session() {
        let dir = std::env::temp_dir().join(format!("openbf-profile-seat0-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let store = Store::new(dir.clone());
        let mut app = App::new(
            PathBuf::new(),
            PathBuf::new(),
            super::super::super::tests::setup(None),
            None,
            None,
            None,
            Default::default(),
        );
        app.profile_store = Some(store.clone());
        app.profile = store.create("Ann", Difficulty::Normal).unwrap();
        let mut front = FrontShell::new(&dir);
        front.menus.open_page(ShellPage::Players);
        app.session.num_bots = 17;
        let session = app.session;
        let mut cy = store.create_quiet("Cy", Difficulty::Hard).unwrap();
        cy.settings.music_volume = 0.25;
        app.apply_host_profile(&mut front, cy);
        assert_eq!(app.profile.name, "Cy");
        assert_eq!(app.profile.settings.difficulty, Difficulty::Hard);
        assert_eq!(
            front.menus.page,
            ShellPage::Players,
            "the Players screen stays"
        );
        assert_eq!(app.session, session, "the session options as they were");
        assert!(front.picker.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Issue #194 review: P2-P4's profiles go into every split round that starts loading (the
    /// next round and a Restart Mission included), come back on the shell, and stay on their
    /// seats when nothing loads.
    #[test]
    fn split_profiles_are_lent_every_round_and_back_on_the_shell() {
        use game::local_seats::{PartyEnv, PartyFrame, SeatProfile};
        let dir = std::env::temp_dir().join(format!("openbf-split-lend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let mut app = App::new(
            PathBuf::new(),
            PathBuf::new(),
            super::super::super::tests::setup(None),
            None,
            None,
            None,
            Default::default(),
        );
        let mut front = FrontShell::new(&dir);
        // The keyboard on seat 1 (a pad seat needs a real gilrs id); with no catalog it sits
        // at once on an unsaved "Player 2".
        let mut kb = input::owners::PadOwners::<gilrs::GamepadId>::default();
        kb.join_keyboard();
        let owners = kb.unpacked(&[1]);
        front.set_party(owners.clone());
        let env = PartyEnv {
            store: None,
            host_id: None,
            difficulty: Difficulty::Normal,
        };
        front.party.step(&PartyFrame::default(), &env);
        assert!(matches!(front.party.profile(1), SeatProfile::Ready(p) if p.name == "Player 2"));
        app.front = Some(front);
        app.split_party = Some(owners);
        let lent = |app: &App| app.split_profiles[1].as_ref().map(|p| p.name.clone());
        let on_seat = |app: &App| {
            matches!(
                app.front.as_ref().unwrap().party.profile(1),
                SeatProfile::Ready(_)
            )
        };
        // A launch whose rows all fail to load lends nothing.
        app.start_playlist(Vec::new(), Default::default());
        assert_eq!(lent(&app), None);
        assert!(on_seat(&app));
        for round in 1..=3 {
            // A round starts loading (`next_round`), then leaves the battle (the round's end,
            // or Restart Mission) before the next one loads.
            app.lend_split_profiles();
            assert_eq!(lent(&app).as_deref(), Some("Player 2"), "round {round}");
            assert!(
                !on_seat(&app),
                "round {round}: one live copy, in the battle"
            );
            app.leave_battle();
            assert_eq!(lent(&app), None, "round {round}");
            assert!(on_seat(&app), "round {round}: back on its seat");
        }
        // A load that fails after the lend (the worker's error) returns to the shell too.
        app.lend_split_profiles();
        app.init_shell();
        assert!(on_seat(&app));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A2 wiring: F11 on the title screen, before any profile is picked,
    /// writes nothing and reaches the profile created next.
    #[test]
    fn a_title_screen_window_mode_reaches_the_profile_created_next() {
        use ui::menu::WindowMode;
        let dir =
            std::env::temp_dir().join(format!("openbf-profile-picker-mode-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let store = Store::new(dir.clone());
        let mut app = App::new(
            PathBuf::new(),
            PathBuf::new(),
            super::super::super::tests::setup(None),
            None,
            None,
            None,
            Default::default(),
        );
        app.profile_store = Some(store.clone());
        assert!(!app.profile.persists());

        // A first launch is fullscreen; F11 on the title screen leaves it.
        assert_eq!(app.profile.settings.window_mode, WindowMode::Borderless);
        app.set_window_mode(WindowMode::Windowed);
        assert_eq!(app.display.held, Some(WindowMode::Windowed));
        assert!(!dir.join("profile.ron").exists());
        assert!(store.list().unwrap().names.is_empty());

        let mut front = FrontShell::new(&dir);
        let confirm = MenuInput {
            confirm: true,
            ..Default::default()
        };
        let step = |app: &mut App, front: &mut FrontShell, menu: MenuInput, start| {
            assert!(app.step_profiles(
                front,
                FrameInput {
                    menu,
                    start,
                    ..Default::default()
                }
            ));
        };
        step(&mut app, &mut front, MenuInput::default(), true);
        step(&mut app, &mut front, confirm, false);
        front.name_input.text = "Pilot".into();
        step(&mut app, &mut front, confirm, true);
        step(&mut app, &mut front, confirm, false);
        assert_eq!(app.profile.name, "Pilot");
        assert_eq!(app.display.held, None);
        assert_eq!(app.profile.settings.window_mode, WindowMode::Windowed);
        let (id, _) = store.list().unwrap().names[0].clone();
        let saved = store.select(id).unwrap();
        assert_eq!(saved.settings.window_mode, WindowMode::Windowed);
        assert_eq!(saved.settings.last_fullscreen, WindowMode::Borderless);
        assert!(!dir.join("profile.ron").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An app with the profiles "Ann" (selected) and "Bob", on Game Options'
    /// name row over the main menu's Options page.
    fn on_the_name_row(tag: &str) -> (App, Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("openbf-rename-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let store = Store::new(dir.clone());
        store.create("Bob", Difficulty::Normal).unwrap();
        let mut app = App::new(
            PathBuf::new(),
            PathBuf::new(),
            super::super::super::tests::setup(None),
            None,
            None,
            None,
            Default::default(),
        );
        app.profile_store = Some(store.clone());
        app.profile = store.create("Ann", Difficulty::Normal).unwrap();
        app.profile.career.kills = 7;
        app.profile.save().unwrap();
        let mut front = FrontShell::new(&dir);
        front.menus.open_page(ShellPage::Options);
        let game = PausePage::Settings(ui::menu::SettingsPage::Game);
        let model = ui::menu::MenuModel {
            page: Some(game),
            in_shell: Some(String::new()),
            ..Default::default()
        };
        let row = ui::menu::rows(&model)
            .iter()
            .position(|r| *r == ui::menu::Row::PlayerName)
            .unwrap();
        front.settings = Some((game, row));
        front.settings_root = game;
        app.front = Some(front);
        app.screen = Screen::Shell;
        (app, store, dir)
    }

    /// One shell frame with `key` pressed and released.
    fn frame(app: &mut App, key: Option<KeyCode>) {
        app.keys_tapped = key.map_or(0, game::kbm::menu_key);
        app.redraw_shell(0.016);
    }

    fn typed(app: &App) -> Option<(String, Option<String>)> {
        let pick = app.front.as_ref()?.save_name.as_ref()?;
        match &pick.page {
            Page::Name { text, .. } => Some((text.clone(), pick.message.clone())),
            _ => None,
        }
    }

    fn type_keys(app: &mut App, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            let key = Key::Character(c.as_str().into());
            assert!(app.front.as_mut().unwrap().name_key(&key, Some(&c), true));
        }
    }

    fn backspace(app: &mut App) {
        let front = app.front.as_mut().unwrap();
        assert!(front.name_key(&Key::Named(NamedKey::Backspace), Some("\u{8}"), true));
    }

    /// The whole route through the shell's frames: the row, typing (WASD, Q
    /// and E are letters there), Backspace, Enter.
    #[test]
    fn the_options_row_renames_the_profile() {
        let (mut app, store, dir) = on_the_name_row("row");
        let id = app.profile.id().unwrap();
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), Some(("Ann".into(), None)));
        // A held letter moves nothing while the keyboard is up.
        let focus = |app: &App| {
            app.front
                .as_ref()
                .unwrap()
                .save_name
                .as_ref()
                .unwrap()
                .focus
        };
        for code in [
            KeyCode::KeyW,
            KeyCode::KeyA,
            KeyCode::KeyS,
            KeyCode::KeyD,
            KeyCode::KeyQ,
            KeyCode::KeyE,
        ] {
            app.keys_held = game::kbm::menu_key(code);
            frame(&mut app, Some(code));
            assert_eq!(focus(&app), Target::Accept, "{code:?}");
        }
        app.keys_held = 0;
        for _ in 0..3 {
            backspace(&mut app);
        }
        frame(&mut app, None);
        assert_eq!(typed(&app).unwrap().0, "");
        type_keys(&mut app, "wasdqe X");
        backspace(&mut app);
        frame(&mut app, None);
        assert_eq!(typed(&app).unwrap().0, "wasdqe ");
        type_keys(&mut app, "X");
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None);
        assert_eq!(app.profile.name, "wasdqe X");
        let saved = store.select(id).unwrap();
        assert_eq!((saved.name.as_str(), saved.career.kills), ("wasdqe X", 7));
        assert_eq!(saved.gc_folder(), "Ann");
        assert_eq!(app.profile.gc_folder(), "Ann");
        // Back on the same row.
        let front = app.front.as_ref().unwrap();
        let game = PausePage::Settings(ui::menu::SettingsPage::Game);
        assert!(matches!(front.settings, Some((page, row)) if page == game && row > 0));
        assert!(front.renaming_profile.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_taken_or_empty_name_keeps_the_rename_keyboard() {
        let (mut app, store, dir) = on_the_name_row("taken");
        frame(&mut app, Some(KeyCode::Enter));
        for _ in 0..3 {
            backspace(&mut app);
        }
        frame(&mut app, Some(KeyCode::Enter));
        let (text, message) = typed(&app).unwrap();
        assert_eq!(text, "");
        assert_eq!(message.as_deref(), Some("Enter at least one character"));
        type_keys(&mut app, "bob");
        frame(&mut app, Some(KeyCode::Enter));
        let (text, message) = typed(&app).unwrap();
        assert_eq!(text, "bob");
        assert_eq!(message.as_deref(), Some("That profile name already exists"));
        assert_eq!(app.profile.name, "Ann");
        type_keys(&mut app, "by");
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(app.profile.name, "bobby");
        assert_eq!(store.list().unwrap().names.len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_cancelled_or_unchanged_rename_changes_nothing() {
        let (mut app, _, dir) = on_the_name_row("cancel");
        let before = std::fs::read(dir.join("profiles.ron")).unwrap();
        frame(&mut app, Some(KeyCode::Enter));
        type_keys(&mut app, "ie");
        frame(&mut app, None);
        frame(&mut app, Some(KeyCode::Escape));
        assert_eq!(typed(&app), None);
        assert!(app.front.as_ref().unwrap().renaming_profile.is_none());
        assert!(app.front.as_ref().unwrap().settings.is_some());
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), Some(("Ann".into(), None)));
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None);
        assert_eq!(app.profile.name, "Ann");
        assert_eq!(std::fs::read(dir.join("profiles.ron")).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Enter presses the button the arrows reached. Typing goes back to Accept.
    #[test]
    fn enter_presses_the_focused_button() {
        let (mut app, _, dir) = on_the_name_row("focus");
        frame(&mut app, Some(KeyCode::Enter));
        type_keys(&mut app, "ie");
        frame(&mut app, Some(KeyCode::ArrowLeft));
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app).unwrap().0, "Anni", "Backspace");
        frame(&mut app, Some(KeyCode::ArrowUp));
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app).unwrap().0.len(), 5, "a letter");
        frame(&mut app, Some(KeyCode::ArrowDown));
        frame(&mut app, Some(KeyCode::ArrowLeft));
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None, "Cancel");
        assert_eq!(app.profile.name, "Ann");

        frame(&mut app, Some(KeyCode::Enter));
        frame(&mut app, Some(KeyCode::ArrowLeft));
        type_keys(&mut app, "ie");
        frame(&mut app, None);
        // Letters clicked with the mouse: Enter still accepts.
        let front = app.front.as_mut().unwrap();
        front
            .save_name
            .as_mut()
            .unwrap()
            .point_focus(Target::Key(3));
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None);
        assert_eq!(app.profile.name, "Annie");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Galactic Conquest's Options and an unsaved profile keep the row locked.
    #[test]
    fn the_name_row_is_locked_off_the_main_menu() {
        let (mut app, _, dir) = on_the_name_row("locked");
        let front = app.front.as_mut().unwrap();
        front.menus.open_page(ShellPage::GalacticConquest);
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None);
        let front = app.front.as_mut().unwrap();
        front.menus.open_page(ShellPage::Options);
        app.profile = Default::default();
        frame(&mut app, Some(KeyCode::Enter));
        assert_eq!(typed(&app), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The pad: East turns to the symbols, a focused key types, West deletes,
    /// Start accepts.
    #[test]
    fn a_pad_renames_the_profile() {
        let (mut app, _, dir) = on_the_name_row("pad");
        let mut front = app.front.take().unwrap();
        app.open_profile_rename(&mut front);
        let step = |app: &mut App, front: &mut FrontShell, confirm, start, edges| {
            let menu = MenuInput {
                confirm,
                ..Default::default()
            };
            app.step_save_name(
                front,
                FrameInput {
                    menu,
                    start,
                    edges,
                    ..Default::default()
                },
            );
        };
        step(&mut app, &mut front, false, false, game::kbm::MENU_SQUARE);
        step(&mut app, &mut front, false, false, game::kbm::MENU_EAST);
        front.save_name.as_mut().unwrap().set_focus(Target::Key(7));
        step(&mut app, &mut front, true, false, 0);
        step(&mut app, &mut front, false, true, 0);
        assert!(front.save_name.is_none());
        assert_eq!(app.profile.name, "An7");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The mouse: a click on the row, on the keys and on Accept. Draws each
    /// step to RENAME_SHOTS_OUT when it is set.
    #[test]
    #[ignore = "GPU, RENAME_ASSETS bake with the HUD fonts"]
    fn a_mouse_renames_the_profile() {
        // The GPU runs' static TLS setting takes from a test thread's stack.
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(mouse_rename)
            .unwrap()
            .join()
            .unwrap();
    }

    fn mouse_rename() {
        let assets = PathBuf::from(std::env::var_os("RENAME_ASSETS").expect("RENAME_ASSETS"));
        let out = std::env::var_os("RENAME_SHOTS_OUT").map(PathBuf::from);
        let (mut app, _, dir) = on_the_name_row("mouse");
        let size = [1280.0, 720.0];
        let renderer = render::Renderer::new_headless(1280, 720).unwrap();
        app.assets_dir = assets.clone();
        let front = app.front.as_mut().unwrap();
        front.view = Some(game::hud_feed::HudView::for_renderer(&assets, &renderer).unwrap());
        let (game, row) = front.settings.unwrap();
        front.settings = Some((game, 0));
        app.renderer = Some(renderer);
        let model = |app: &App, cursor| ui::menu::MenuModel {
            page: Some(game),
            in_shell: Some(String::new()),
            player_name: app.profile.name.clone(),
            player_name_editable: true,
            difficulty: 2,
            cursor,
            ..Default::default()
        };
        let find = |hit: &dyn Fn([f32; 2]) -> bool| {
            (0..90)
                .flat_map(|y| (0..160).map(move |x| [x as f32 * 8.0 + 4.0, y as f32 * 8.0 + 4.0]))
                .find(|&p| hit(p))
                .expect("a point on the target")
        };
        let click = |app: &mut App, point| {
            app.shell_pointer.moved_to(point);
            app.shell_pointer.click();
            frame(app, None);
        };
        let shot = |app: &mut App, name: &str| {
            let Some(out) = &out else { return };
            let shown = model(app, row);
            let front = app.front.as_mut().unwrap();
            front.menus.on_page = 5.0;
            let view = front.view.as_mut().unwrap();
            match &front.save_name {
                Some(pick) => view.update_shell_profiles(&front.menus, false, pick, [1280, 720]),
                None => view.update_shell_options(
                    &front.menus,
                    false,
                    &shown,
                    &front.settings_animation,
                    [1280, 720],
                ),
            }
            let r = app.renderer.as_mut().unwrap();
            r.render_frame(
                &render::Camera::default(),
                &[],
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, target, size| view.paint(dev, q, enc, target, size)),
            )
            .unwrap();
            let (rgba, w, h) = r.capture_rgba().unwrap();
            let png = render::encode_png(&rgba, w, h).unwrap();
            std::fs::write(out.join(format!("{name}.png")), png).unwrap();
        };
        for _ in 0..120 {
            frame(&mut app, None);
        }
        shot(&mut app, "1_row");
        let point = find(&|p| {
            let anim = &app.front.as_ref().unwrap().settings_animation;
            ui::pause_draw::target(&model(&app, 0), anim, p, size)
                == Some(ui::pause_draw::Target::Row(row))
        });
        click(&mut app, point);
        assert_eq!(typed(&app), Some(("Ann".into(), None)));
        let key = |app: &App, target| {
            let pick = app.front.as_ref().unwrap().save_name.clone().unwrap();
            find(&|p| pick.target(p, size) == Some(target))
        };
        let point = key(&app, Target::Key(26));
        click(&mut app, point);
        assert_eq!(typed(&app).unwrap().0, "Anna");
        shot(&mut app, "2_keyboard");
        let point = key(&app, Target::Accept);
        click(&mut app, point);
        assert_eq!(app.profile.name, "Anna");
        assert_eq!(typed(&app), None);
        // A taken name, for its message.
        app.front.as_mut().unwrap().settings = Some((game, row));
        frame(&mut app, Some(KeyCode::Enter));
        for _ in 0..4 {
            backspace(&mut app);
        }
        frame(&mut app, None);
        type_keys(&mut app, "Bob");
        frame(&mut app, Some(KeyCode::Enter));
        assert!(typed(&app).unwrap().1.is_some());
        shot(&mut app, "3_taken");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
