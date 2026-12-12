//! The Galactic Conquest advisor's one voice (`galactic::GcVoice`, `gc_voice.rs`): the
//! galaxy bank kept for the shell, a new request stopping the line playing (the original's
//! PlayVoice), the lines asked together played one after another, 2-D at the Dialogue level.
//! Takes are drawn by the galaxy bank's own picker: the campaign's and the battle's
//! randomness are untouched.

use std::collections::VecDeque;
use std::path::PathBuf;

use super::galactic::GcVoice;

pub(in super::super) struct GcVoicePlayer {
    /// The galaxy bank (`bf2_gal1`).
    lib: Option<game::sounds::SoundLib>,
    /// The line playing and the seconds it has left.
    voice: Option<(audio::Shot, f32)>,
    queue: VecDeque<String>,
    /// Every line started (its name and take), for the headless check and the tests.
    pub(in super::super) started: Vec<(String, PathBuf)>,
}

impl GcVoicePlayer {
    pub(in super::super) fn new(lib: Option<game::sounds::SoundLib>) -> Self {
        Self {
            lib,
            voice: None,
            queue: VecDeque::new(),
            started: Vec::new(),
        }
    }

    /// New requests: any one stops the line playing; the lines wait their turn.
    pub(in super::super) fn ask(&mut self, lines: Vec<GcVoice>) {
        if lines.is_empty() {
            return;
        }
        self.stop();
        for l in lines {
            match l {
                GcVoice::Say(name) => self.queue.push_back(name),
                GcVoice::Stop => self.stop(),
            }
        }
    }

    pub(in super::super) fn stop(&mut self) {
        self.voice = None;
        self.queue.clear();
    }

    /// The shell is left for a battle: the line playing finishes, the rest are dropped.
    pub(in super::super) fn drop_queue(&mut self) {
        self.queue.clear();
    }

    /// The take a line plays, its level (the bank's gain x the voiceover bus x the Dialogue
    /// slider) and its length; `None` when the bank has no such line or the level is off.
    pub(in super::super) fn take_for(
        &mut self,
        name: &str,
        effects: f32,
        dialogue: f32,
    ) -> Option<(PathBuf, f32, f32)> {
        let lib = self.lib.as_mut()?;
        lib.set_user_volumes(effects, dialogue);
        lib.voice_line(name).filter(|(_, gain, _)| *gain > 0.001)
    }

    /// One shell frame: the next waiting line starts once the one playing has ended.
    pub(in super::super) fn step(
        &mut self,
        audio: Option<&mut audio::Audio>,
        dt: f32,
        effects: f32,
        dialogue: f32,
    ) {
        if let Some((_, left)) = self.voice.as_mut() {
            *left -= dt;
            if *left > 0.0 {
                return;
            }
        }
        self.voice = None;
        let Some(audio) = audio else {
            self.queue.clear();
            return;
        };
        while let Some(name) = self.queue.pop_front() {
            let Some((path, gain, secs)) = self.take_for(&name, effects, dialogue) else {
                continue;
            };
            let data = match audio::decode(&path) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("gc voice {name}: {e:#}");
                    continue;
                }
            };
            if let Some(shot) = audio.play_shot(&data, game::sounds::level_db(gain), 1.0, 0.0) {
                self.voice = Some((shot, secs));
                self.started.push((name, path));
                // Kept short: a log for the headless check, not a history.
                if self.started.len() > 64 {
                    self.started.remove(0);
                }
                return;
            }
        }
    }
}
