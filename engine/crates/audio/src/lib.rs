//! Audio: kira mixer behind the `backend` feature (default on; needs ALSA dev
//! headers to link on Linux — alsa-lib-devel). Without the feature every call
//! is a silent no-op, so the game's audio hooks (loading beeps first — PLAN
//! §Presentation) stay wired on boxes that can't link it.

use std::path::Path;

pub mod air;
pub mod duck;
#[cfg(feature = "backend")]
pub mod lazy;
pub mod limiter;
#[cfg(feature = "backend")]
pub mod output;
pub mod resample;
pub mod stream;
pub use stream::{restored_has_signal, MusicVoice, StreamTake, TakeReader};

/// What the mixer is handed for a level, rate and pan the game computed: a
/// non-finite level is silence (unity for +inf), a non-finite rate plays
/// at unity, a non-finite pan is centred. kira takes NaN as it comes, and a
/// NaN voice writes NaN frames into the mix until it ends.
#[cfg(feature = "backend")]
pub(crate) fn sane(volume_db: f32, rate: f64, pan: f32) -> (f32, f64, f32) {
    let db = if volume_db.is_finite() {
        volume_db
    } else if volume_db == f32::INFINITY {
        0.0
    } else {
        -100.0
    };
    let rate = if rate.is_finite() { rate } else { 1.0 };
    let pan = if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    (db, rate, pan)
}

/// A tween's length: `Duration::from_secs_f32` panics on infinity, so a
/// non-finite or negative time is instant.
#[cfg(feature = "backend")]
pub(crate) fn tween_secs(secs: f32) -> std::time::Duration {
    if secs.is_finite() && secs > 0.0 {
        std::time::Duration::from_secs_f32(secs.min(3600.0))
    } else {
        std::time::Duration::ZERO
    }
}

/// Handle to a playing looped sound.
pub struct LoopHandle {
    #[cfg(feature = "backend")]
    inner: kira::sound::static_sound::StaticSoundHandle,
}

/// A looping voice whose gain, rate and pan follow its source every frame
/// (a vehicle's engine layer, card VSND; card WHUM's hum). Stops when
/// dropped.
pub struct Voice {
    #[cfg(feature = "backend")]
    inner: lazy::Handle,
    /// The air filter's cutoff, for a voice started with a distance.
    #[cfg(feature = "backend")]
    air: Option<air::Cutoff>,
}

impl Voice {
    /// The voice is now `metres` from the nearest ear (None: no air
    /// filter). Only a voice started with a distance has the filter.
    pub fn set_air(&mut self, metres: Option<f32>) {
        #[cfg(feature = "backend")]
        if let Some(c) = &self.air {
            c.set(metres);
        }
        #[cfg(not(feature = "backend"))]
        let _ = metres;
    }

    /// `volume_db` (0 = unity), `rate` (pitch multiplier), `pan` -1 (left)
    /// .. 1 (right), each reached over `secs`.
    pub fn set(&mut self, volume_db: f32, rate: f64, pan: f32, secs: f32) {
        #[cfg(feature = "backend")]
        self.inner.set(volume_db, rate, pan, secs);
        #[cfg(not(feature = "backend"))]
        {
            let _ = (volume_db, rate, pan, secs);
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        #[cfg(feature = "backend")]
        self.inner.stop();
    }
}

/// A one-shot that can be cut short (a unit's hurt or death cry, card
/// UCRY: one voice per unit). Stops when dropped; a finished one stops
/// nothing.
pub struct Shot {
    #[cfg(feature = "backend")]
    inner: lazy::Handle,
}

impl Drop for Shot {
    fn drop(&mut self) {
        #[cfg(feature = "backend")]
        self.inner.stop();
    }
}

/// Decoded one-shot sound.
pub struct SoundData {
    /// What the mixer plays: the source, or the source converted to the
    /// device rate ([`resample`]).
    #[cfg(feature = "backend")]
    inner: kira::sound::static_sound::StaticSoundData,
    /// The source's rate and frames, and whether it holds any signal.
    #[cfg(feature = "backend")]
    source: (u32, usize, bool),
    /// A converted take's edges, for its loop form.
    #[cfg(feature = "backend")]
    wrap: Option<resample::Wrap>,
    /// The loop form, made at its first loop.
    #[cfg(feature = "backend")]
    looped: std::sync::OnceLock<kira::sound::static_sound::StaticSoundData>,
    /// Nonzero: kept as decoded and converted at first play ([`lazy`]).
    #[cfg(feature = "backend")]
    lazy: u64,
    /// An Ogg take kept as read until its first play ([`load`]); `inner`
    /// holds no frames then.
    #[cfg(feature = "backend")]
    packed: Option<std::sync::Arc<[u8]>>,
}

#[cfg(feature = "backend")]
impl Drop for SoundData {
    fn drop(&mut self) {
        if self.lazy != 0 {
            lazy::forget(self.lazy);
        }
    }
}

impl SoundData {
    /// `data` as decoded, converted to `target` Hz when that is set and
    /// differs from its rate.
    #[cfg(feature = "backend")]
    fn new(data: kira::sound::static_sound::StaticSoundData, target: u32) -> SoundData {
        let n = data.frames.len();
        let signal = data.frames.iter().any(|f| f.left != 0.0 || f.right != 0.0);
        let source = (data.sample_rate, n, signal);
        let keep = target == 0
            || data.sample_rate == target
            || data.sample_rate < resample::MIN_SOURCE_RATE
            || data.sample_rate > resample::MAX_SOURCE_RATE
            || n == 0
            || data.slice.is_some();
        if keep {
            return SoundData {
                inner: data,
                source,
                wrap: None,
                looped: Default::default(),
                lazy: 0,
                packed: None,
            };
        }
        let from = data.sample_rate;
        let left: Vec<f32> = data.frames.iter().map(|f| f.left).collect();
        let mono = data.frames.iter().all(|f| f.left == f.right);
        let right: Vec<f32> = if mono {
            Vec::new()
        } else {
            data.frames.iter().map(|f| f.right).collect()
        };
        let l = resample::resample(&left, from, target, false);
        let frames: std::sync::Arc<[kira::Frame]> = if mono {
            l.iter().map(|&v| kira::Frame::new(v, v)).collect()
        } else {
            let r = resample::resample(&right, from, target, false);
            l.iter()
                .zip(&r)
                .map(|(&a, &b)| kira::Frame::new(a, b))
                .collect()
        };
        let channels: Vec<&[f32]> = if mono {
            vec![&left]
        } else {
            vec![&left, &right]
        };
        SoundData {
            inner: kira::sound::static_sound::StaticSoundData {
                sample_rate: target,
                frames,
                settings: data.settings,
                slice: None,
            },
            source,
            wrap: Some(resample::Wrap::keep(&channels, from, target)),
            looped: Default::default(),
            lazy: 0,
            packed: None,
        }
    }

    /// `data` as decoded, converted at its first play ([`lazy`]).
    #[cfg(feature = "backend")]
    fn lazy(data: kira::sound::static_sound::StaticSoundData) -> SoundData {
        let mut d = SoundData::new(data, 0);
        d.lazy = lazy::new_id();
        d
    }

    /// An Ogg file's `bytes`, kept as read: `rate` and `frames` are what
    /// its decode will give ([`lazy::probe`]).
    #[cfg(feature = "backend")]
    fn packed(bytes: std::sync::Arc<[u8]>, rate: u32, frames: usize) -> SoundData {
        SoundData {
            inner: kira::sound::static_sound::StaticSoundData {
                sample_rate: rate,
                frames: std::sync::Arc::new([]),
                settings: Default::default(),
                slice: None,
            },
            source: (rate, frames, true),
            wrap: None,
            looped: Default::default(),
            lazy: lazy::new_id(),
            packed: Some(bytes),
        }
    }

    /// The cache key a play of this take converts under now, or None to
    /// play it as it is (converted at load, no device, or a rate the
    /// sinc does not take). A packed take always has one: the worker
    /// decodes it, and converts it when the rate asks for that.
    #[cfg(feature = "backend")]
    fn late_key(&self, looped: bool) -> Option<lazy::Key> {
        let to = resample::target_rate();
        let from = self.inner.sample_rate;
        let takes = (resample::MIN_SOURCE_RATE..=resample::MAX_SOURCE_RATE).contains(&from);
        if self.packed.is_some() {
            let to = if to != 0 && takes { to } else { from };
            return Some((self.lazy, to, looped));
        }
        (self.lazy != 0 && to != 0 && from != to && takes && self.source.1 != 0)
            .then_some((self.lazy, to, looped))
    }

    /// What a loop of this take plays: a converted take with its edges
    /// redone so its end runs into its start.
    #[cfg(feature = "backend")]
    fn looped(&self) -> &kira::sound::static_sound::StaticSoundData {
        let Some(wrap) = &self.wrap else {
            return &self.inner;
        };
        self.looped.get_or_init(|| {
            let mut left: Vec<f32> = self.inner.frames.iter().map(|f| f.left).collect();
            wrap.looped(0, &mut left);
            let frames: std::sync::Arc<[kira::Frame]> = if wrap.channels() == 1 {
                left.iter().map(|&v| kira::Frame::new(v, v)).collect()
            } else {
                let mut right: Vec<f32> = self.inner.frames.iter().map(|f| f.right).collect();
                wrap.looped(1, &mut right);
                left.iter()
                    .zip(&right)
                    .map(|(&a, &b)| kira::Frame::new(a, b))
                    .collect()
            };
            kira::sound::static_sound::StaticSoundData {
                frames,
                ..self.inner.clone()
            }
        })
    }

    /// Sample rate of the decoded source, 0 without a backend.
    pub fn sample_rate(&self) -> u32 {
        #[cfg(feature = "backend")]
        {
            self.source.0
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// The rate the mixer reads this take at (the device's when it was
    /// converted at load), 0 without a backend.
    pub fn mix_rate(&self) -> u32 {
        #[cfg(feature = "backend")]
        {
            self.late_key(false)
                .map_or(self.inner.sample_rate, |(_, to, _)| to)
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Whether any decoded sample is not silence; true without a backend
    /// and for a take still packed ([`load`]).
    pub fn has_signal(&self) -> bool {
        #[cfg(feature = "backend")]
        {
            self.source.2
        }
        #[cfg(not(feature = "backend"))]
        {
            true
        }
    }

    /// Frames of the decoded source, 0 without a backend.
    pub fn frames(&self) -> usize {
        #[cfg(feature = "backend")]
        {
            self.source.1
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Bytes the mixer holds for this take (8 per stereo f32 frame, its
    /// loop form included once made; a packed take's file size), 0 without
    /// a backend.
    pub fn bytes(&self) -> u64 {
        #[cfg(feature = "backend")]
        {
            if let Some(b) = &self.packed {
                return b.len() as u64;
            }
            let looped = self.looped.get().map_or(0, |l| l.frames.len());
            (self.inner.frames.len() + looped) as u64 * 8
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Length in seconds of the source (a converted take keeps it), 0.0
    /// without a backend.
    pub fn duration_secs(&self) -> f32 {
        #[cfg(feature = "backend")]
        {
            std::time::Duration::from_secs_f64(self.source.1 as f64 / f64::from(self.source.0))
                .as_secs_f32()
        }
        #[cfg(not(feature = "backend"))]
        {
            0.0
        }
    }
}

/// Decode a WAV/OGG off disk WITHOUT opening the mixer — the same decoder
/// playback uses. A headless box (CI: no output device, so
/// [`Audio::new`] is None) can still check what a baked file holds. Without
/// the backend feature this is the silent no-op the rest of the API is.
/// With a device open, a WAV take is converted to
/// the device rate here ([`resample::target_rate`]); an Ogg take at its
/// first play ([`lazy`], [`resample::converts`]). Its rate, frames and
/// length still read as the source's.
pub fn decode(path: &Path) -> anyhow::Result<SoundData> {
    #[cfg(feature = "backend")]
    {
        decode_bytes(path, pak::read(path)?)
    }
    #[cfg(not(feature = "backend"))]
    {
        let _ = path;
        Ok(SoundData {})
    }
}

#[cfg(feature = "backend")]
fn decode_bytes(path: &Path, bytes: Vec<u8>) -> anyhow::Result<SoundData> {
    let data =
        kira::sound::static_sound::StaticSoundData::from_cursor(std::io::Cursor::new(bytes))?;
    if resample::converts(path) {
        Ok(SoundData::new(data, resample::target_rate()))
    } else {
        Ok(SoundData::lazy(data))
    }
}

/// [`decode`] for a battle's sound bank: a WAV take is decoded now; an Ogg
/// take (the voice-over) is only read, and decoded on the worker at its
/// first play with its conversion ([`lazy`]). Its rate, frames and length
/// come from its headers and match the decode's, so it is timed at once.
/// A file the probe cannot read is decoded now, as [`decode`] does.
pub fn load(path: &Path) -> anyhow::Result<SoundData> {
    #[cfg(feature = "backend")]
    {
        let bytes = pak::read(path)?;
        if resample::converts(path) {
            return decode_bytes(path, bytes);
        }
        let bytes: std::sync::Arc<[u8]> = bytes.into();
        match lazy::probe(&bytes) {
            Some((rate, frames)) => Ok(SoundData::packed(bytes, rate, frames)),
            None => decode_bytes(path, bytes.to_vec()),
        }
    }
    #[cfg(not(feature = "backend"))]
    {
        let _ = path;
        Ok(SoundData {})
    }
}

/// [`decode`] converting to `target` Hz (0: as decoded) whatever the
/// device: tests and measurements.
pub fn decode_at(path: &Path, target: u32) -> anyhow::Result<SoundData> {
    #[cfg(feature = "backend")]
    {
        let data = kira::sound::static_sound::StaticSoundData::from_cursor(std::io::Cursor::new(
            pak::read(path)?,
        ))?;
        Ok(SoundData::new(data, target))
    }
    #[cfg(not(feature = "backend"))]
    {
        let _ = (path, target);
        Ok(SoundData {})
    }
}

/// Which mixer bus a sound plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    /// The battle: effects, engines, ambience and music. The pause menu
    /// pauses it.
    Game,
    /// Voice-over lines (commander, squad answers and campaign objective
    /// speech). Its own sub-track so a busy battle can never starve a line:
    /// the PS2 routes these on the separate `voiceover` bus
    /// (`analysis/re-mix-headroom.md` §1.4). Paused with the game bus.
    Voice,
    /// The menu clicks (`shellfx`), heard while the game bus is paused.
    Menu,
}

/// OURS: kira's default `TrackBuilder::new()` allows only 128 simultaneous
/// sounds per sub-track. A 22-flyer space round holds more engine, ordnance
/// and turret loops than that, so a one-shot — including a campaign objective
/// line — gets `PlaySoundError::SoundLimitReached` and is lost. The PS2 does
/// not cap voices by count (`analysis/re-mix-headroom.md` §1.3, §2): this only
/// gives the port enough slots to play what it submits.
/// measure: peak `Audio::num_sounds()` in a full space round before lowering.
pub const GAME_SOUND_CAPACITY: usize = 512;

/// OURS: a handful of slots reserved for voice lines on their own track, so a
/// saturated effects bus cannot drop a line.
/// measure: peak concurrent voice lines in a campaign round before lowering.
pub const VOICE_SOUND_CAPACITY: usize = 32;

/// OURS: slots on the bed track (music, ambient streams, loops and their
/// one-shots), which runs beside the game bus.
/// measure: peak `Audio::bed_num_sounds()` on the busiest ambience map.
pub const BED_SOUND_CAPACITY: usize = 256;

/// OURS: the pause fade, short enough to read as instant without a click.
/// trace: the default fade time of BF1's `ingame` bus and BF2's 0xfa930d1c
/// bus, which the pause menus fade with time -1 (B1 `FUN_002d27f0`, B2
/// `FUN_0038b3c8`).
pub const PAUSE_FADE_SECS: f32 = 0.1;

/// The mixer's backend: the system's default output behind the watchdog
/// that keeps it open ([`output`]).
#[cfg(feature = "backend")]
type Backend = output::Watched<output::Cpal>;

pub struct Audio {
    #[cfg(feature = "backend")]
    manager: kira::AudioManager<Backend>,
    /// [`Bus::Game`]: a sub-track of the main one, so the limiter covers it.
    #[cfg(feature = "backend")]
    game: kira::track::TrackHandle,
    /// [`Bus::Voice`]: a second sub-track, paused and renewed with the game.
    #[cfg(feature = "backend")]
    voice: kira::track::TrackHandle,
    /// The bed: music and ambience, a third sub-track
    /// paused and renewed with the game; the blast duck moves its level.
    #[cfg(feature = "backend")]
    bed: kira::track::TrackHandle,
    /// Starts on [`Bus::Game`] go to the bed ([`Audio::set_bed`]).
    bed_scope: bool,
    ducker: duck::Ducker,
    /// The bed level last handed the mixer, dB, and when the duck last
    /// stepped.
    bed_db: f32,
    duck_stepped: Option<std::time::Instant>,
    game_paused: bool,
    #[cfg_attr(not(feature = "backend"), allow(dead_code))]
    refused: Refused,
}

/// OURS: refused starts are logged at most this often per bus, with a
/// count, instead of one line each (a full bus refuses hundreds a second).
/// measure: none needed - a log rate, not a mix value.
const REFUSED_LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The play-failure log, rate-limited ([`REFUSED_LOG_EVERY`]).
#[derive(Default)]
struct Refused {
    buses: Vec<RefusedBus>,
}

struct RefusedBus {
    name: &'static str,
    /// When this bus last logged a line.
    logged: std::time::Instant,
    /// Starts refused since, and when the first and last of them were.
    count: u64,
    span: Option<(std::time::Instant, std::time::Instant)>,
}

impl RefusedBus {
    /// Log the refusals not logged yet, if any.
    fn flush(&mut self) {
        if let Some((first, last)) = self.span.take() {
            eprintln!(
                "audio: {} more plays refused on {} over {:.1} s",
                self.count,
                self.name,
                last.duration_since(first).as_secs_f32()
            );
            self.count = 0;
        }
    }
}

impl Refused {
    #[cfg_attr(not(feature = "backend"), allow(dead_code))]
    fn note(&mut self, bus: &'static str, why: impl FnOnce() -> String) {
        let now = std::time::Instant::now();
        match self.buses.iter_mut().find(|b| b.name == bus) {
            Some(b) if now.duration_since(b.logged) < REFUSED_LOG_EVERY => {
                b.count += 1;
                b.span = Some((b.span.map_or(now, |s| s.0), now));
            }
            Some(b) => {
                b.flush();
                eprintln!("audio: play failed on {bus} ({})", why());
                b.logged = now;
            }
            None => {
                eprintln!("audio: play failed on {bus} ({})", why());
                self.buses.push(RefusedBus {
                    name: bus,
                    logged: now,
                    count: 0,
                    span: None,
                });
            }
        }
    }

    /// Log every bus's refusals not logged yet (a round ends).
    fn flush(&mut self) {
        self.buses.iter_mut().for_each(RefusedBus::flush);
    }
}

impl Drop for Audio {
    /// Log what first-play conversion did this session.
    fn drop(&mut self) {
        #[cfg(feature = "backend")]
        lazy::log_stats();
    }
}

impl Audio {
    /// None when no backend is compiled in or the device can't be opened.
    /// Everything plays through the master limiter ([`limiter`], card MIXH).
    pub fn new() -> Option<Audio> {
        #[cfg(feature = "backend")]
        {
            let settings = kira::AudioManagerSettings {
                main_track_builder: kira::track::MainTrackBuilder::new()
                    .with_effect(limiter::Builder),
                backend_settings: output::Settings {
                    output: output::Cpal,
                    timing: output::Timing::default(),
                },
                ..Default::default()
            };
            let mut manager = match kira::AudioManager::<Backend>::new(settings) {
                Ok(manager) => manager,
                Err(e) => {
                    eprintln!("audio: backend unavailable ({e})");
                    return None;
                }
            };
            let game = manager.add_sub_track(
                kira::track::TrackBuilder::new().sound_capacity(GAME_SOUND_CAPACITY),
            );
            let game = match game {
                Ok(game) => game,
                Err(e) => {
                    eprintln!("audio: game bus unavailable ({e})");
                    return None;
                }
            };
            let bed = match manager
                .add_sub_track(kira::track::TrackBuilder::new().sound_capacity(BED_SOUND_CAPACITY))
            {
                Ok(bed) => bed,
                Err(e) => {
                    eprintln!("audio: bed bus unavailable ({e})");
                    return None;
                }
            };
            match manager.add_sub_track(
                kira::track::TrackBuilder::new().sound_capacity(VOICE_SOUND_CAPACITY),
            ) {
                Ok(voice) => Some(Audio {
                    manager,
                    game,
                    voice,
                    bed,
                    bed_scope: false,
                    ducker: duck::Ducker::default(),
                    bed_db: 0.0,
                    duck_stepped: None,
                    game_paused: false,
                    refused: Refused::default(),
                }),
                Err(e) => {
                    eprintln!("audio: voice bus unavailable ({e})");
                    None
                }
            }
        }
        #[cfg(not(feature = "backend"))]
        {
            None
        }
    }

    pub fn backend_compiled() -> bool {
        cfg!(feature = "backend")
    }

    /// Pause or resume [`Bus::Game`] and [`Bus::Voice`] (the pause menu),
    /// fading over [`PAUSE_FADE_SECS`]; nothing when already so. OURS (trace:
    /// the original pause fade's length): the
    /// originals fade their in-game bus to silence while its voices run on,
    /// so a line or take that ends inside the pause is lost; here the buses
    /// stop, and everything on them resumes where it stopped.
    pub fn set_game_paused(&mut self, paused: bool) {
        if paused == self.game_paused {
            return;
        }
        self.game_paused = paused;
        #[cfg(feature = "backend")]
        {
            let tween = kira::Tween {
                duration: std::time::Duration::from_secs_f32(PAUSE_FADE_SECS),
                ..Default::default()
            };
            let (game, voice) = (&mut self.game, &mut self.voice);
            if paused {
                game.pause(tween);
                voice.pause(tween);
                self.bed.pause(tween);
            } else {
                game.resume(tween);
                voice.resume(tween);
                self.bed.resume(tween);
            }
        }
    }

    /// Drop everything on [`Bus::Game`] and [`Bus::Voice`] and start fresh,
    /// playing buses. Leaving a battle from the pause menu: the held one-shots
    /// (gunfire, explosion tails, voice-over) would otherwise resume over the
    /// shell.
    pub fn clear_game_bus(&mut self) {
        self.refused.flush();
        #[cfg(feature = "backend")]
        {
            // Pause immediately before renewing so held sounds do not leak
            // during track teardown.
            self.game.pause(kira::Tween::default());
            self.voice.pause(kira::Tween::default());
            self.bed.pause(kira::Tween::default());
            let game = self.manager.add_sub_track(
                kira::track::TrackBuilder::new().sound_capacity(GAME_SOUND_CAPACITY),
            );
            let game = match game {
                Ok(game) => game,
                Err(e) => {
                    eprintln!("audio: game bus not renewed ({e})");
                    self.set_game_paused(false);
                    return;
                }
            };
            // Dropping the old handles removes the tracks and their sounds.
            let voice = self.manager.add_sub_track(
                kira::track::TrackBuilder::new().sound_capacity(VOICE_SOUND_CAPACITY),
            );
            match voice {
                Ok(voice) => {
                    self.game = game;
                    self.voice = voice;
                }
                Err(e) => {
                    eprintln!("audio: voice bus not renewed ({e})");
                    self.set_game_paused(false);
                    return;
                }
            }
            match self
                .manager
                .add_sub_track(kira::track::TrackBuilder::new().sound_capacity(BED_SOUND_CAPACITY))
            {
                Ok(bed) => self.bed = bed,
                Err(e) => {
                    eprintln!("audio: bed bus not renewed ({e})");
                    self.bed.resume(kira::Tween::default());
                }
            }
        }
        self.ducker = duck::Ducker::default();
        self.bed_db = 0.0;
        self.bed_scope = false;
        self.game_paused = false;
    }

    /// While on, starts on [`Bus::Game`] go to the bed track instead (the
    /// game's ambience pass).
    pub fn set_bed(&mut self, on: bool) {
        self.bed_scope = on;
    }

    /// A close blast of `strength` 0..1 ([`duck::strength`]) ducks the bed.
    pub fn duck(&mut self, strength: f32) {
        self.ducker.trigger(strength);
    }

    /// Advance the blast duck `dt` seconds and hand the bed its level,
    /// reached over `dt`. Returns the dip, dB.
    pub fn step_duck(&mut self, dt: f32) -> f32 {
        self.duck_stepped = Some(std::time::Instant::now());
        let db = self.ducker.step(dt);
        if db != self.bed_db {
            self.bed_db = db;
            #[cfg(feature = "backend")]
            self.bed.set_volume(
                db,
                kira::Tween {
                    duration: tween_secs(dt),
                    ..Default::default()
                },
            );
        }
        db
    }

    /// A duck no battle has stepped for a second (the battle ended under
    /// it) lifts at once, so the next music starts at its level.
    #[cfg_attr(not(feature = "backend"), allow(dead_code))]
    pub(crate) fn lift_stale_duck(&mut self) {
        let stale = self
            .duck_stepped
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(1));
        if stale && self.bed_db != 0.0 {
            self.ducker = duck::Ducker::default();
            self.step_duck(0.0);
        }
    }

    /// Live sounds on the bed track, for the sound-limit diagnostic.
    pub fn bed_num_sounds(&self) -> usize {
        #[cfg(feature = "backend")]
        {
            self.bed.num_sounds()
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Whether [`Bus::Game`] is paused ([`Audio::set_game_paused`]).
    pub fn game_paused(&self) -> bool {
        self.game_paused
    }

    /// Live sounds on the game bus, for the sound-limit diagnostic.
    pub fn num_sounds(&self) -> usize {
        #[cfg(feature = "backend")]
        {
            self.game.num_sounds()
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Live sounds on the voice bus, for the sound-limit diagnostic.
    pub fn voice_num_sounds(&self) -> usize {
        #[cfg(feature = "backend")]
        {
            self.voice.num_sounds()
        }
        #[cfg(not(feature = "backend"))]
        {
            0
        }
    }

    /// Loop an OGG/WAV at a playback-rate multiplier (BF1 loading beeps:
    /// load_xtracking 2.1 / load_ytracking 1.8 over the 440 Hz ui_load_lp).
    pub fn play_loop(
        &mut self,
        path: &Path,
        rate: f64,
        volume_db: f32,
    ) -> anyhow::Result<LoopHandle> {
        #[cfg(feature = "backend")]
        {
            use kira::sound::static_sound::StaticSoundData;
            let data = StaticSoundData::from_cursor(std::io::Cursor::new(pak::read(path)?))?
                .loop_region(..)
                .playback_rate(sane(volume_db, rate, 0.0).1)
                .volume(sane(volume_db, rate, 0.0).0);
            let inner = self.game.play(data)?;
            Ok(LoopHandle { inner })
        }
        #[cfg(not(feature = "backend"))]
        {
            let _ = (path, rate, volume_db);
            Ok(LoopHandle {})
        }
    }

    /// Fire-and-forget playback on [`Bus::Game`]: `volume_db` (0 = unity),
    /// `rate` (pitch multiplier), `pan` −1 (left) .. 1 (right).
    pub fn play_oneshot(&mut self, sound: &SoundData, volume_db: f32, rate: f64, pan: f32) {
        self.play_oneshot_on(Bus::Game, sound, volume_db, rate, pan);
    }

    /// [`Audio::play_oneshot`] on `bus`.
    pub fn play_oneshot_on(
        &mut self,
        bus: Bus,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
    ) {
        self.play_oneshot_at(bus, sound, volume_db, rate, pan, None);
    }

    /// [`Audio::play_oneshot_on`] for a 3-D sound `air` metres from the
    /// nearest ear: its highs fall with that distance ([`air`]). None (a 2-D sound) is no filter.
    pub fn play_oneshot_at(
        &mut self,
        bus: Bus,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<f32>,
    ) {
        #[cfg(feature = "backend")]
        {
            let air = air.and_then(air::cutoff_hz).map(|_| air::Cutoff::new(air));
            let _ = self.play_take(bus, sound, false, volume_db, rate, pan, air);
        }
        #[cfg(not(feature = "backend"))]
        {
            let _ = (bus, sound, volume_db, rate, pan, air);
        }
    }

    /// [`Audio::play_oneshot`] with a handle that cuts it ([`Shot`]); None
    /// when the mixer refuses it.
    pub fn play_shot(
        &mut self,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
    ) -> Option<Shot> {
        self.play_shot_on(Bus::Game, sound, volume_db, rate, pan, None)
    }

    /// [`Audio::play_shot`] for a 3-D sound `air` metres away
    /// ([`Audio::play_oneshot_at`]).
    pub fn play_shot_at(
        &mut self,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<f32>,
    ) -> Option<Shot> {
        self.play_shot_on(Bus::Game, sound, volume_db, rate, pan, air)
    }

    fn play_shot_on(
        &mut self,
        bus: Bus,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<f32>,
    ) -> Option<Shot> {
        #[cfg(feature = "backend")]
        {
            let air = air.and_then(air::cutoff_hz).map(|_| air::Cutoff::new(air));
            self.play_take(bus, sound, false, volume_db, rate, pan, air)
                .map(|inner| Shot { inner })
        }
        #[cfg(not(feature = "backend"))]
        {
            let _ = (bus, sound, volume_db, rate, pan, air);
            Some(Shot {})
        }
    }

    /// Loop a decoded sound as a [`Voice`]; None when the mixer refuses it.
    pub fn play_voice(
        &mut self,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
    ) -> Option<Voice> {
        self.play_voice_at(sound, volume_db, rate, pan, None)
    }

    /// [`Audio::play_voice`] for a 3-D source `air` metres away; move it
    /// with [`Voice::set_air`]. None (2-D) has no filter.
    pub fn play_voice_at(
        &mut self,
        sound: &SoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<f32>,
    ) -> Option<Voice> {
        #[cfg(feature = "backend")]
        {
            let air = air.map(|m| air::Cutoff::new(Some(m)));
            self.play_take(Bus::Game, sound, true, volume_db, rate, pan, air.clone())
                .map(|inner| Voice { inner, air })
        }
        #[cfg(not(feature = "backend"))]
        {
            let _ = (sound, volume_db, rate, pan, air);
            Some(Voice {})
        }
    }

    /// Play `sound` (its loop form when `looped`): at once when it needs no
    /// conversion or its conversion is cached, else through a placeholder
    /// that starts it when the worker has converted it ([`lazy`]).
    #[cfg(feature = "backend")]
    #[allow(clippy::too_many_arguments)]
    fn play_take(
        &mut self,
        bus: Bus,
        sound: &SoundData,
        looped: bool,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<air::Cutoff>,
    ) -> Option<lazy::Handle> {
        let Some(key) = sound.late_key(looped) else {
            let data = if looped {
                sound.looped().loop_region(..)
            } else {
                sound.inner.clone()
            };
            return self
                .play_static(bus, &data, volume_db, rate, pan, air.as_ref())
                .map(lazy::Handle::Now);
        };
        if let Some(data) = lazy::cached(key) {
            lazy::note_replay();
            let data = if looped { data.loop_region(..) } else { data };
            return self
                .play_static(bus, &data, volume_db, rate, pan, air.as_ref())
                .map(lazy::Handle::Now);
        }
        let start = lazy::Start {
            volume_db,
            rate,
            pan,
            air,
        };
        let src = match &sound.packed {
            Some(bytes) => lazy::Src::Ogg(bytes.clone()),
            None => lazy::Src::Pcm(Box::new(sound.inner.clone())),
        };
        let late = lazy::Late::new(key, src, start);
        let pending = late.pending();
        self.play_data(bus, lazy::Placeholder(pending.clone()))?;
        late.queue();
        Some(lazy::Handle::Late(pending))
    }

    #[cfg(feature = "backend")]
    fn play_static(
        &mut self,
        bus: Bus,
        sound: &kira::sound::static_sound::StaticSoundData,
        volume_db: f32,
        rate: f64,
        pan: f32,
        air: Option<&air::Cutoff>,
    ) -> Option<kira::sound::static_sound::StaticSoundHandle> {
        let (volume_db, rate, pan) = sane(volume_db, rate, pan);
        let data = sound.volume(volume_db).playback_rate(rate).panning(pan);
        match air {
            Some(cutoff) => self.play_data(
                bus,
                air::Air {
                    data,
                    cutoff: cutoff.clone(),
                },
            ),
            None => self.play_data(bus, data),
        }
    }

    #[cfg(feature = "backend")]
    fn play_data<D>(&mut self, bus: Bus, data: D) -> Option<D::Handle>
    where
        D: kira::sound::SoundData<Error = ()>,
    {
        let (track, name) = match bus {
            Bus::Game if self.bed_scope => (&mut self.bed, "bed"),
            Bus::Game => (&mut self.game, "game"),
            Bus::Voice => (&mut self.voice, "voice"),
            Bus::Menu => {
                let played = self.manager.play(data);
                if let Err(e) = &played {
                    self.refused.note("menu", || e.to_string());
                }
                return played.ok();
            }
        };
        let (num, cap) = (track.num_sounds(), track.sound_capacity());
        let played = track.play(data);
        if let Err(e) = &played {
            self.refused
                .note(name, || format!("{e} [{num} of {cap} sounds]"));
        }
        played.ok()
    }

    pub fn stop(&mut self, handle: &mut LoopHandle) {
        #[cfg(feature = "backend")]
        {
            handle.inner.stop(kira::Tween::default());
        }
        #[cfg(not(feature = "backend"))]
        {
            let _ = handle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A silent mono WAV of 0.1 s, decoded.
    fn silence(tag: &str) -> SoundData {
        let frames = 2205u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 0x0001_0001, 22_050, 44_100, 0x0010_0002] {
            wav.extend_from_slice(&v.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        wav.resize(wav.len() + frames as usize * 2, 0);
        let path = std::env::temp_dir().join(format!("openbf-{tag}-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let data = decode(&path).expect("decode");
        let _ = std::fs::remove_file(&path);
        data
    }

    /// A 22,050 Hz take converted at load to 48 kHz still reads as its
    /// source (rate, frames, length: the game times lines by them), plays
    /// at 48 kHz, and its loop form is the wrapped conversion.
    #[cfg(feature = "backend")]
    #[test]
    fn a_converted_take_keeps_its_source_timing_and_loops_cleanly() {
        let frames = 3001u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 0x0001_0001, 22_050, 44_100, 0x0010_0002] {
            wav.extend_from_slice(&v.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        let mut s = 7u32;
        for _ in 0..frames {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            wav.extend_from_slice(&((s >> 16) as i16 / 4).to_le_bytes());
        }
        let path = std::env::temp_dir().join(format!("openbf-conv-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let plain = decode_at(&path, 0).unwrap();
        let conv = decode_at(&path, 48_000).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!((conv.frames(), conv.sample_rate()), (3001, 22_050));
        assert_eq!(conv.duration_secs(), plain.duration_secs());
        assert_eq!(conv.mix_rate(), 48_000);
        assert_eq!(plain.mix_rate(), 22_050);
        let m = resample::out_len(3001, 22_050, 48_000);
        assert_eq!(conv.bytes(), m as u64 * 8);
        assert!(conv.has_signal());
        let src: Vec<f32> = plain.inner.frames.iter().map(|f| f.left).collect();
        let want = resample::resample(&src, 22_050, 48_000, true);
        let got: Vec<f32> = conv.looped().frames.iter().map(|f| f.left).collect();
        assert_eq!(got.len(), want.len());
        let err = got
            .iter()
            .zip(&want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(err < 1e-6, "{err}");
        assert!(conv.looped().frames.iter().all(|f| f.left == f.right));
        assert_eq!(conv.bytes(), 2 * m as u64 * 8);
    }

    /// A stereo take converts each ear on its own and loops each ear
    /// cleanly (the restored and PC/Xbox banks can be stereo).
    #[cfg(feature = "backend")]
    #[test]
    fn a_stereo_take_converts_each_ear() {
        let frames = 1500u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 4).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 0x0002_0001, 16_000, 64_000, 0x0010_0004] {
            wav.extend_from_slice(&v.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 4).to_le_bytes());
        for i in 0..frames as i32 {
            wav.extend_from_slice(&((i % 50 - 25) as i16 * 300).to_le_bytes());
            wav.extend_from_slice(&((i % 7) as i16 * -900).to_le_bytes());
        }
        let path = std::env::temp_dir().join(format!("openbf-st-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let plain = decode_at(&path, 0).unwrap();
        let conv = decode_at(&path, 48_000).unwrap();
        let _ = std::fs::remove_file(&path);
        let ear = |d: &kira::sound::static_sound::StaticSoundData, right: bool| -> Vec<f32> {
            d.frames
                .iter()
                .map(|f| if right { f.right } else { f.left })
                .collect()
        };
        for right in [false, true] {
            let src = ear(&plain.inner, right);
            let want = resample::resample(&src, 16_000, 48_000, false);
            assert_eq!(ear(&conv.inner, right), want);
            let want = resample::resample(&src, 16_000, 48_000, true);
            let got = ear(conv.looped(), right);
            let err = got
                .iter()
                .zip(&want)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(err < 1e-6, "{err}");
        }
        assert_eq!((conv.frames(), conv.sample_rate()), (1500, 16_000));
    }

    /// A header with an absurd rate (a broken or hostile mod file) stays as
    /// decoded: converting it would build a filter bank of gigabytes.
    #[cfg(feature = "backend")]
    #[test]
    fn a_take_with_an_absurd_rate_is_not_converted() {
        for rate in [20_000_000u32, u32::MAX] {
            let frames = 100u32;
            let mut wav = Vec::new();
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            for v in [16u32, 0x0001_0001, rate, rate.wrapping_mul(2), 0x0010_0002] {
                wav.extend_from_slice(&v.to_le_bytes());
            }
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&(frames * 2).to_le_bytes());
            for i in 0..frames as i16 {
                wav.extend_from_slice(&(i * 100).to_le_bytes());
            }
            let path = std::env::temp_dir().join(format!("openbf-rate-{}.wav", std::process::id()));
            std::fs::write(&path, wav).unwrap();
            let got = decode_at(&path, 48_000);
            let _ = std::fs::remove_file(&path);
            let Ok(d) = got else {
                continue;
            };
            assert_eq!((d.sample_rate(), d.mix_rate()), (rate, rate));
        }
    }

    /// An Ogg-style take kept as decoded reads as its source and, on a
    /// real mixer, plays at once through a placeholder while the worker
    /// converts it; the next play comes from the cache.
    #[cfg(feature = "backend")]
    #[test]
    fn a_first_play_converts_off_the_frame_and_replays_from_cache() {
        let frames: std::sync::Arc<[kira::Frame]> = (0..2205)
            .map(|i| kira::Frame::from_mono(((i % 40) as f32 - 20.0) * 1e-3))
            .collect();
        let src = kira::sound::static_sound::StaticSoundData {
            sample_rate: 22_050,
            frames,
            settings: Default::default(),
            slice: None,
        };
        let data = SoundData::lazy(src);
        assert_eq!((data.frames(), data.sample_rate()), (2205, 22_050));
        assert_eq!(data.bytes(), 2205 * 8);
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        let Some(key) = data.late_key(false) else {
            eprintln!("SKIP: the device runs at the take's rate");
            return;
        };
        assert_eq!(data.mix_rate(), key.1);
        let shot = audio.play_shot_on(Bus::Voice, &data, -60.0, 1.0, 0.0, None);
        assert!(matches!(
            shot.as_ref().map(|s| &s.inner),
            Some(lazy::Handle::Late(_))
        ));
        assert_eq!(audio.voice_num_sounds(), 1);
        let t = std::time::Instant::now();
        while lazy::cached(key).is_none() {
            assert!(t.elapsed().as_secs() < 5, "never converted");
            std::thread::yield_now();
        }
        let again = audio.play_shot_on(Bus::Voice, &data, -60.0, 1.0, 0.0, None);
        assert!(matches!(
            again.as_ref().map(|s| &s.inner),
            Some(lazy::Handle::Now(_))
        ));
        drop(shot);
        drop(data);
        assert!(
            lazy::cached(key).is_none(),
            "a dropped take leaves the cache"
        );
    }

    /// A packed take reads as its probed source and always plays through
    /// the worker, at the device rate or, with none, at its own.
    #[cfg(feature = "backend")]
    #[test]
    fn a_packed_take_always_waits_for_the_worker() {
        let data = SoundData::packed(std::sync::Arc::from(&[0u8; 64][..]), 22_050, 2205);
        assert_eq!(
            (data.frames(), data.sample_rate(), data.bytes()),
            (2205, 22_050, 64)
        );
        assert_eq!(data.duration_secs(), 0.1);
        let to = resample::target_rate();
        let key = data.late_key(true).expect("a packed take has a key");
        assert_eq!(key, (data.lazy, if to == 0 { 22_050 } else { to }, true));
    }

    /// A looping voice starts, takes new values and stops when dropped -
    /// through the real mixer where there is one (silent: a WAV of zeros),
    /// as a no-op without.
    #[test]
    fn a_voice_loops_takes_values_and_stops_on_drop() {
        let data = silence("voice");
        if Audio::backend_compiled() {
            assert_eq!((data.frames(), data.sample_rate()), (2205, 22_050));
        }
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        let mut voice = audio.play_voice(&data, -60.0, 0.8, -0.5).expect("voice");
        voice.set(-40.0, 1.1, 0.5, 1.0 / 30.0);
        voice.set(-60.0, 0.1, 2.0, 0.0);
        drop(voice);
    }

    /// The pause menu pauses the game and voice buses and resumes them, once
    /// per change; the menu bus plays on through it.
    #[cfg(feature = "backend")]
    #[test]
    fn the_game_bus_pauses_and_resumes() {
        let data = silence("pause");
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        use kira::track::TrackPlaybackState as S;
        let _voice = audio.play_voice(&data, -60.0, 1.0, 0.0).expect("voice");
        assert!(!audio.game_paused());
        audio.set_game_paused(true);
        audio.set_game_paused(true);
        assert!(audio.game_paused());
        audio.play_oneshot_on(Bus::Menu, &data, -60.0, 1.0, 0.0);
        let t = std::time::Instant::now();
        while !matches!(audio.game.state(), S::Pausing | S::Paused)
            || !matches!(audio.voice.state(), S::Pausing | S::Paused)
        {
            assert!(t.elapsed().as_secs() < 2, "{:?}", audio.game.state());
            std::thread::yield_now();
        }
        audio.set_game_paused(false);
        assert!(!audio.game_paused());
        let t = std::time::Instant::now();
        while !matches!(audio.game.state(), S::Resuming | S::Playing)
            || !matches!(audio.voice.state(), S::Resuming | S::Playing)
        {
            assert!(t.elapsed().as_secs() < 2, "{:?}", audio.game.state());
            std::thread::yield_now();
        }
    }

    /// Leaving from the pause drops the held sounds instead of resuming
    /// them, and leaves playing game and voice buses behind.
    #[cfg(feature = "backend")]
    #[test]
    fn clearing_the_paused_game_bus_drops_its_sounds() {
        let data = silence("clear");
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        audio.play_oneshot(&data, -60.0, 1.0, 0.0);
        audio.play_oneshot_on(Bus::Voice, &data, -60.0, 1.0, 0.0);
        assert_eq!((audio.num_sounds(), audio.voice_num_sounds()), (1, 1));
        audio.set_game_paused(true);
        audio.clear_game_bus();
        assert!(!audio.game_paused());
        assert_eq!((audio.num_sounds(), audio.voice_num_sounds()), (0, 0));
        assert_eq!(audio.game.state(), kira::track::TrackPlaybackState::Playing);
        assert_eq!(
            audio.voice.state(),
            kira::track::TrackPlaybackState::Playing
        );
        // The old buses and their one-shots go once the mixer next runs.
        let t = std::time::Instant::now();
        while audio.manager.num_sub_tracks() != 3 {
            assert!(t.elapsed().as_secs() < 2, "old buses still held");
            std::thread::yield_now();
        }
    }

    /// The ambience pass and streams go to the bed, which a blast ducks and the pause holds with the game.
    #[cfg(feature = "backend")]
    #[test]
    fn the_bed_takes_the_ambience_pass_and_ducks() {
        let data = silence("bed");
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        audio.set_bed(true);
        let _loop = audio.play_voice(&data, -60.0, 1.0, 0.0).expect("voice");
        audio.set_bed(false);
        audio.play_oneshot(&data, -60.0, 1.0, 0.0);
        assert_eq!((audio.bed_num_sounds(), audio.num_sounds()), (1, 1));
        audio.duck(1.0);
        let mut low = 0.0f32;
        for _ in 0..30 {
            low = low.min(audio.step_duck(1.0 / 30.0));
        }
        assert_eq!(low, -duck::DEPTH_DB);
        audio.set_game_paused(true);
        use kira::track::TrackPlaybackState as S;
        let t = std::time::Instant::now();
        while !matches!(audio.bed.state(), S::Pausing | S::Paused) {
            assert!(t.elapsed().as_secs() < 2, "{:?}", audio.bed.state());
            std::thread::yield_now();
        }
        audio.clear_game_bus();
        assert_eq!(audio.bed_num_sounds(), 0);
        assert_eq!(audio.step_duck(1.0 / 30.0), 0.0);
    }

    /// The game bus has real headroom over kira's 128-sound default, and the
    /// voice bus is independent: a line there cannot be refused because the
    /// effects bus is full (campaign objective VO in a busy space round).
    #[cfg(feature = "backend")]
    #[test]
    fn voice_lines_have_their_own_headroom() {
        let data = silence("headroom");
        let Some(mut audio) = Audio::new() else {
            eprintln!("SKIP: no audio device");
            return;
        };
        assert!(audio.game.sound_capacity() >= 512);
        assert!(audio.voice.sound_capacity() >= 32);
        let before = audio.voice_num_sounds();
        audio.play_oneshot_on(Bus::Voice, &data, -60.0, 1.0, 0.0);
        assert!(audio.voice_num_sounds() > before);
        assert_eq!(audio.num_sounds(), 0);
    }

    /// A level, rate, pan or fade the game got wrong (NaN, infinity) never
    /// reaches kira as it is, and finite values pass untouched.
    #[cfg(feature = "backend")]
    #[test]
    fn non_finite_mix_values_are_made_safe() {
        assert_eq!(sane(-6.0, 0.8, -0.25), (-6.0, 0.8, -0.25));
        assert_eq!(sane(0.0, 1.0, 3.0), (0.0, 1.0, 1.0));
        let (db, rate, pan) = sane(f32::NAN, f64::INFINITY, f32::NAN);
        assert_eq!((db, rate, pan), (-100.0, 1.0, 0.0));
        assert_eq!(sane(f32::NEG_INFINITY, 1.0, 0.0).0, -100.0);
        assert_eq!(sane(f32::INFINITY, 1.0, 0.0).0, 0.0);
        assert_eq!(tween_secs(f32::INFINITY), std::time::Duration::ZERO);
        assert_eq!(tween_secs(f32::NAN), std::time::Duration::ZERO);
        assert_eq!(tween_secs(-1.0), std::time::Duration::ZERO);
        assert_eq!(tween_secs(0.5), std::time::Duration::from_secs_f32(0.5));
    }

    /// Opening the mixer must never panic; a box without an output device
    /// (CI, headless) yields None.
    #[test]
    fn backend_opens_or_degrades() {
        let a = Audio::new();
        println!(
            "backend compiled: {}, opened: {}",
            Audio::backend_compiled(),
            a.is_some()
        );
    }
}
