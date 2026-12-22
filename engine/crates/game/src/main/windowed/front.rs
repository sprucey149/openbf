//! The windowed shell's front screens (card BSHLA, `ui::shell_ps2`): the
//! PS2's Press START, Main Menu, Singleplayer and Options over the shell
//! movie, with the shell music; Instant Action and its Session Options
//! (`ui::shell`, `ui::shell_ia`, `analysis/re-bf2-menus.md` ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§1-ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§2) and the
//! settings page (`ui::menu` in its shell form). A child of `windowed` so it
//! reaches the `App` state.
//!
//! The menus' clicks (`analysis/re-bf2-menus.md` ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§4.1) are asked for by
//! `ui::shell_ps2` and, for the pages of the port's own, here; all of them go
//! through `ShellMenus::cues` (the select click's 0.1 s limit) and play from
//! the CORE.LVL bank (`SoundLib::load_shell`).

use super::{lobby, menu_actions, single_player_name, split, App, Camera, CloseReason, Screen};
use core::fmath::FloatExt;
use ui::menu::PausePage;
// The extracted `front/tests.rs` reaches these through `use super::*`.
#[cfg(test)]
use ui::menu::{ControlContext, SettingsPage};
use ui::shell_feel::MenuSound;

#[path = "front/app.rs"]
mod app;
#[path = "front/campaign.rs"]
mod campaign;
#[path = "front/campaign_saves.rs"]
mod campaign_saves;
#[path = "front/controls.rs"]
mod controls;
#[path = "front/credits.rs"]
mod credits;
#[path = "front/gal.rs"]
mod gal;
#[path = "front/galactic.rs"]
pub(super) mod galactic;
#[path = "front/galaxy.rs"]
pub(super) mod galaxy;
#[path = "front/gc_end_movie.rs"]
mod gc_end_movie;
#[path = "front/gc_save_name.rs"]
mod gc_save_name;
#[path = "front/gc_voice_player.rs"]
pub(super) mod gc_voice_player;
#[path = "front/hover.rs"]
pub(super) mod hover;
#[path = "front/players.rs"]
mod players;
#[path = "front/profiles.rs"]
mod profiles;
#[path = "front/redraw.rs"]
mod redraw;
#[path = "front/stall.rs"]
mod stall;

// The binding editor is built in `windowed` (the pause / shell command path)
// and its state travels with `App`, so keep the facade's names visible there.
pub(super) use controls::{
    Binding, Capture, Controls, Layout, CANCEL_HOLD, CONTROL_COMMAND_ROWS, PAD_BUTTONS,
};

/// The BF2 PS2 shell's front screens (card BSHLA, `ui::shell_ps2`): Press
/// START, the Main Menu, Singleplayer and Options over the background
/// movie, with the shell music; Instant Action opens the PS2's screen
/// (`ui::shell`) and Game / Audio Options the settings page (`ui::menu` in
/// its shell form).
pub(super) struct FrontShell {
    pub(super) menus: ui::shell_ps2::ShellMenus,
    picker: Option<ui::shell_ps2::profiles::Picker>,
    /// The name keyboard outside the picker: a save's (Rise of the Empire,
    /// or GC) or the profile's (see below).
    save_name: Option<ui::shell_ps2::profiles::Picker>,
    /// Some while the keyboard names a GC save (`gc_save_name.rs`).
    gc_naming: Option<gc_save_name::GcNaming>,
    /// Some while the keyboard renames the profile: the text it opened with.
    renaming_profile: Option<String>,
    name_input: profiles::NameInput,
    pub(super) movie: Option<game::shell_movie::ShellMovie>,
    /// Built at the first frame with a renderer.
    pub(super) view: Option<game::hud_feed::HudView>,
    /// The Instant Action screen: built at its first Enter, kept (with its
    /// playlist and session options) for the process, as the PS2 keeps
    /// `gPickedMapList` (ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§1.3).
    ia: Option<ui::shell::InstantAction>,
    /// It is up.
    ia_open: bool,
    /// The settings page is up, at this cursor.
    pub(super) settings: Option<(PausePage, usize)>,
    /// The page the settings were opened on: Back there closes them (a shell
    /// Options row opens one category, the GC menu's Options row the Options
    /// page with every category).
    settings_root: PausePage,
    settings_animation: ui::pause_draw::Animation,
    /// The Galactic Conquest screens' animations (their value stacks' and
    /// each seat's view-only menu's).
    gc_anims: ui::shell_ps2::galactic::GcAnimations,
    sounds: Option<game::sounds::SoundLib>,
    pub(super) music: Option<audio::MusicVoice>,
    /// Synced audio track for an active cutscene in `cutscenes`.
    pub(super) movie_audio: Option<(String, audio::MusicVoice)>,
    /// Queued full-screen campaign cutscenes (`crawl1`/`crawl2`, `*tran1`, `*mon01`, `*mon02`).
    pub(super) cutscenes: std::collections::VecDeque<String>,
    /// Mission index in `ui::campaign::RISE_OF_THE_EMPIRE` waiting on `cutscenes`.
    pub(super) pending_campaign: Option<usize>,
    /// The GC victory movie playing behind the end screen (`front/gc_end_movie.rs`).
    pub(super) gc_end_movie: Option<String>,
    credits: Option<credits::Crawl>,
    /// Lazy 3D spinning planet backdrop (`bf2_gal1`) for the campaign battle screen.
    gal: Option<gal::GalPlanetView>,
    gal_load_failed: bool,
    /// Lazy 3D whole-galaxy backdrop (`bf2_gal1`) for Galactic Conquest.
    galaxy_view: Option<galaxy::GalaxyView>,
    galaxy_load_failed: bool,
    /// `metagame_menu_music` from `bf2_gal1/sounds`, played over the planet screen.
    gal_music: Option<(f32, Vec<audio::StreamTake>)>,
    /// Whether `self.music` currently plays `gal_music` instead of `shell_soundtrack`.
    active_gal_music: bool,
    /// The Galactic Conquest advisor's voice, from the same `bf2_gal1` bank.
    pub(super) gc_voice: gc_voice_player::GcVoicePlayer,
    /// `shell_soundtrack`'s gain (x its bus) and takes, and which one plays
    /// when (re-bf2-menus ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§4.4).
    music_takes: Option<(f32, Vec<audio::StreamTake>)>,
    playlist: ui::shell_feel::ShellPlaylist,
    /// The random take picker's state (the shell is not the sim: seeded
    /// from the clock, menuref ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§9.3.9).
    music_rng: u64,
    /// A held D-pad arm's repeat (menuref: 0.62 s, then every 0.167 s).
    pub(super) repeat: ui::shell_feel::HoldRepeat,
    /// The music level was raised from off: the take of the moment again.
    music_replay: bool,
    /// Issue #128: when the music's clock last moved. The menus' frames can
    /// stall (a hidden window draws no frames, and each frame's step is
    /// clamped) while the take plays on in real time.
    music_clock: Option<std::time::Instant>,
    /// A page of the port's own covered the screen last frame.
    was_covered: bool,
    /// Issue #168: Multiplayer's Host Game or Join Game page is up.
    pub(super) mp: Option<super::lobby::MpPage>,
    /// A text box had the keyboard last frame: the menu keys wait.
    pub(super) text_focus: bool,
    /// Issue #194: the Players screen's seats, kept for the session (the shell lives across
    /// battles), and each connected pad's held buttons last frame.
    pub(super) party: game::local_seats::Party<gilrs::GamepadId>,
    party_held: Vec<players::PadHeld>,
    /// The keyboard seat's held arrows repeat on the Players screen.
    party_key_repeat: ui::shell_feel::HoldRepeat,
    /// The keyboard's Tab held toward emptying a lost seat (`PartyPress::remove`).
    party_key_remove: game::local_seats::RemoveHold,
}

impl FrontShell {
    /// The front screens' menus, with the texts of whatever is mounted now.
    fn menus(assets_dir: &std::path::Path) -> ui::shell_ps2::ShellMenus {
        let texts = game::event_feed::Texts::load(assets_dir, "bf2");
        let mut menus = ui::shell_ps2::ShellMenus::new(&|key: &str, english: &str| {
            texts
                .bf2_text(key)
                .map_or_else(|| english.to_owned(), |t| t.trim_end().to_owned())
        });
        menus.set_galactic_available(::galactic::is_baked(assets_dir));
        menus
    }

    /// `[ours]` The mods finished mounting behind the title screen: their
    /// texts and icons go into the menus, which are still on the title. The
    /// movie and the music carry on (a mod replaces neither).
    pub(super) fn reload_menus(&mut self, assets_dir: &std::path::Path) {
        self.menus = Self::menus(assets_dir);
        // Rebuilt at this frame's start, with the mods' icon folders.
        self.view = None;
    }

    pub(super) fn new(assets_dir: &std::path::Path) -> Self {
        let movie = game::shell_movie::ShellMovie::load(assets_dir);
        if movie.is_none() {
            eprintln!("shell: no movie baked (bake common); the menus draw over black");
        }
        let sounds = game::sounds::SoundLib::load_shell(
            &game::shell_movie::shell_dir(assets_dir),
            assets_dir,
        );
        let music_takes = sounds
            .as_ref()
            .and_then(|sl| sl.stream_takes(ui::shell_ps2::MUSIC));
        // Kept for the GC advisor's lines (`gc_voice_player`), not only for its music.
        let gal_sounds = game::sounds::SoundLib::load(&assets_dir.join("bf2_gal1"));
        let gal_music = gal_sounds
            .as_ref()
            .and_then(|sl| sl.stream_takes("metagame_menu_music"))
            .or_else(|| {
                sounds
                    .as_ref()
                    .and_then(|sl| sl.stream_takes("metagame_menu_music"))
            });
        FrontShell {
            gc_voice: gc_voice_player::GcVoicePlayer::new(gal_sounds),
            menus: Self::menus(assets_dir),
            picker: None,
            save_name: None,
            gc_naming: None,
            renaming_profile: None,
            name_input: Default::default(),
            movie,
            view: None,
            ia: None,
            ia_open: false,
            settings: None,
            settings_root: PausePage::Options,
            settings_animation: Default::default(),
            gc_anims: Default::default(),
            sounds,
            music: None,
            movie_audio: None,
            gc_end_movie: None,
            cutscenes: std::collections::VecDeque::new(),
            pending_campaign: None,
            credits: None,
            gal: None,
            gal_load_failed: false,
            galaxy_view: None,
            galaxy_load_failed: false,
            gal_music,
            active_gal_music: false,
            music_takes,
            playlist: Default::default(),
            music_rng: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0x9e37_79b9, |d| d.as_nanos() as u64)
                | 1,
            repeat: Default::default(),
            music_replay: false,
            music_clock: None,
            was_covered: false,
            mp: None,
            text_focus: false,
            party: Default::default(),
            party_held: Vec::new(),
            party_key_repeat: Default::default(),
            party_key_remove: Default::default(),
        }
    }

    /// The seats as a split match left them.
    pub(super) fn set_party(&mut self, owners: input::owners::PadOwners<gilrs::GamepadId>) {
        self.party.set_owners(owners);
    }

    /// Each split round moves P2-P4's Ready profiles into the battle (`App.split_profiles`, by
    /// seat number), never a copy (`SPLITSCREEN.md` 18.1 item 1).
    pub(super) fn lend_seat_profiles(&mut self, to: &mut [Option<game::profile::Profile>; 4]) {
        for (seat, slot) in to.iter_mut().enumerate().skip(1) {
            if let Some(p) = self.party.lend(seat) {
                *slot = Some(p);
            }
        }
    }

    /// The battle is over: the seats' profiles come back to their seats as it left them.
    pub(super) fn give_back_seat_profiles(
        &mut self,
        from: &mut [Option<game::profile::Profile>; 4],
    ) {
        for (seat, slot) in from.iter_mut().enumerate() {
            if let Some(p) = slot.take() {
                self.party.give_back(seat, p);
            }
        }
    }

    /// The shell is left for a battle: its music stops, and starts with a
    /// new random take when the shell comes back.
    pub(super) fn stop_music(&mut self) {
        self.music = None;
        self.movie_audio = None;
        self.active_gal_music = false;
        self.playlist = Default::default();
        self.music_clock = None;
    }

    pub(super) fn clear_gal(&mut self) {
        self.gal = None;
        self.gal_load_failed = false;
        self.galaxy_view = None;
        self.galaxy_load_failed = false;
    }

    /// Tests: the shell music's takes in place of the bank's.
    #[cfg(test)]
    pub(super) fn set_music_takes(&mut self, takes: Vec<audio::StreamTake>) {
        self.music_takes = Some((1.0, takes));
    }

    /// Tests: the take playing now (`None` in a gap or before the first).
    #[cfg(test)]
    pub(super) fn music_playing(&self) -> Option<usize> {
        self.playlist.playing(&self.music_secs())
    }

    /// The takes' lengths in list order (none without the bank).
    fn music_secs(&self) -> Vec<f32> {
        self.music_takes
            .as_ref()
            .map_or_else(Vec::new, |(_, takes)| {
                takes.iter().map(audio::StreamTake::secs).collect()
            })
    }

    /// The music's schedule moved on by one menu frame: `dt` the frame's
    /// step, `wall` the real seconds since the last one (the take keeps
    /// playing in real time, so the next is due by the later of the two).
    /// Returns the take to start now: the playlist's next, or the take of
    /// the moment again after the level was raised from off.
    fn music_due(&mut self, dt: f32, wall: f32) -> Option<usize> {
        let secs = self.music_secs();
        let mut rng = self.music_rng;
        let due = {
            let mut pick = |n: usize| (xorshift(&mut rng) % n.max(1) as u64) as usize;
            self.playlist.step(dt.fmax(wall), &secs, &mut pick)
        };
        self.music_rng = rng;
        // A replay asked for waits until there is a take to play (none
        // loaded yet, or a gap between takes).
        let start = due.or_else(|| self.playlist.playing(&secs).filter(|_| self.music_replay));
        if start.is_some() {
            self.music_replay = false;
        }
        start
    }

    /// Ask for a menu click (rate limited, `ShellMenus::cues`).
    fn cue(&mut self, s: MenuSound) {
        self.menus.cues.play(s);
    }

    /// Play this frame's cues on the shell's clock.
    pub(super) fn play_cues(&mut self, audio: Option<&mut audio::Audio>, dt: f32) {
        let cues = self.menus.cues.take();
        let Some(sl) = self.sounds.as_mut() else {
            return;
        };
        sl.advance_menu_clock(dt);
        sl.tick(dt, glam::Vec3::ZERO, &mut Vec::new());
        let mut audio = audio;
        for s in cues {
            sl.play_2d(audio.as_deref_mut(), s.name());
        }
    }
}

/// The music's random pick: xorshift64 over `state`.
fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

/// A settings page frame's click (re-bf2-menus ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§4.1 [V]): a cursor move
/// clicks; Left / Right on a Game Options row plays accept, even at a clamp
/// (`common_ifs_opt_general` main.f6 / f8 pc 113); the music row plays
/// nothing but the music (`common_ifs_opt_sound`); Cross on a toggle
/// accept. Back is the Options stack's exit click on its re-Enter.
fn setting_sound(
    model: &ui::menu::MenuModel,
    input: ui::menu::MenuInput,
    to: usize,
) -> Option<MenuSound> {
    use ui::menu::Row;
    if input.back {
        return None;
    }
    let rows = ui::menu::rows(model);
    if to != model.cursor.min(rows.len().saturating_sub(1)) {
        return Some(MenuSound::Select);
    }
    match rows.get(to)? {
        Row::Music | Row::Resume => None,
        Row::InvertY
        | Row::InputIcons
        | Row::FlightControls
        | Row::CareerAwards
        | Row::HardShadows
        | Row::WindowMode
        | Row::GraphicsQuality
            if input.confirm || input.left || input.right =>
        {
            Some(MenuSound::Accept)
        }
        _ if input.left || input.right => Some(MenuSound::Accept),
        _ => None,
    }
}

/// A settings page click's sound, as its pad press's ([`setting_sound`]): a
/// toggle or a value step accept, the music's step nothing but the music,
/// Back nothing here.
fn shell_click_sound(action: ui::menu::MenuAction) -> Option<MenuSound> {
    use ui::menu::MenuAction;
    match action {
        MenuAction::Denied => Some(MenuSound::Error),
        MenuAction::SetMusic(_) | MenuAction::Resume | MenuAction::Quit | MenuAction::ClosePage => {
            None
        }
        _ => Some(MenuSound::Accept),
    }
}

/// Which seats the Players screen's party holds.
fn party_seated<Id: Copy + PartialEq>(owners: &input::owners::PadOwners<Id>) -> [bool; 4] {
    std::array::from_fn(|i| owners.is_seated(i))
}

#[cfg(test)]
#[path = "front/gc_shots.rs"]
mod gc_shots;
#[cfg(test)]
#[path = "front/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "front/overlay_tests.rs"]
mod overlay_tests;
#[cfg(test)]
pub(super) use tests::test_take;
