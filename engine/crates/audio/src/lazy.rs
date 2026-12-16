//! Voice-over decoded and converted to the device rate at its first play
//! (OURS).
//!
//! A battle holds about 4,400 Ogg voice-over takes (1.2 GB as decoded at
//! ~22 kHz on BF2 KAM1), and most never play. So a battle's Ogg take is
//! kept as read ([`crate::load`]), its rate and length from its headers
//! ([`probe`]), and when it first plays a worker thread decodes it and
//! converts it with the take sinc ([`crate::resample`]) while the mixer
//! holds a silent placeholder that starts the take as soon as it is
//! ready. Neither the game frame nor the audio thread waits on that.
//! Ready takes stay in a cache of at most [`BUDGET`] bytes, least recently
//! played dropped first, so a line heard again starts at once.

use crate::{air, resample};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::{Sound, SoundData};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Instant;

/// OURS: bytes of converted voice-over kept for replays (about 175 s of
/// mono 48 kHz lines). measure: cache hit rate and RSS over a full BF2
/// battle before changing.
pub const BUDGET: u64 = 64 << 20;

/// A converted take: its source's id, the rate, and loop form or not.
pub(crate) type Key = (u64, u32, bool);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh id for a take converted at first play.
pub(crate) fn new_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
struct Cache {
    used: u64,
    clock: u64,
    /// Converted take, its bytes, when last played.
    map: HashMap<Key, (StaticSoundData, u64, u64)>,
}

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// The converted take for `key`, if cached (marks it played).
pub(crate) fn cached(key: Key) -> Option<StaticSoundData> {
    let mut c = cache();
    c.clock += 1;
    let now = c.clock;
    let e = c.map.get_mut(&key)?;
    e.2 = now;
    Some(e.0.clone())
}

fn put(key: Key, data: &StaticSoundData) {
    let bytes = data.frames.len() as u64 * 8;
    if bytes > BUDGET {
        return;
    }
    let mut c = cache();
    c.clock += 1;
    let now = c.clock;
    if let Some(old) = c.map.insert(key, (data.clone(), bytes, now)) {
        c.used -= old.1;
    }
    c.used += bytes;
    while c.used > BUDGET {
        let Some(oldest) = c.map.iter().min_by_key(|(_, e)| e.2).map(|(k, _)| *k) else {
            break;
        };
        if let Some(e) = c.map.remove(&oldest) {
            c.used -= e.1;
        }
    }
}

/// Drop every converted form of take `id` (its source is gone).
pub(crate) fn forget(id: u64) {
    let mut c = cache();
    let gone: Vec<Key> = c.map.keys().filter(|k| k.0 == id).copied().collect();
    for k in gone {
        if let Some(e) = c.map.remove(&k) {
            c.used -= e.1;
        }
    }
}

/// Counts for the log and the measurements.
#[derive(Debug, Clone, Copy, Default)]
pub struct LateStats {
    /// Plays that waited for a conversion, and replays from the cache.
    pub converted: u64,
    pub replays: u64,
    /// From the play call to the mixer starting the converted take, ms.
    pub mean_ms: f64,
    pub max_ms: f64,
    /// Bytes of converted takes held now.
    pub cache_bytes: u64,
}

static CONVERTED: AtomicU64 = AtomicU64::new(0);
static REPLAYS: AtomicU64 = AtomicU64::new(0);
static STARTED: AtomicU64 = AtomicU64::new(0);
static SUM_US: AtomicU64 = AtomicU64::new(0);
static MAX_US: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_replay() {
    REPLAYS.fetch_add(1, Ordering::Relaxed);
}

/// What the first-play path has done so far.
pub fn stats() -> LateStats {
    let started = STARTED.load(Ordering::Relaxed);
    LateStats {
        converted: CONVERTED.load(Ordering::Relaxed),
        replays: REPLAYS.load(Ordering::Relaxed),
        mean_ms: SUM_US.load(Ordering::Relaxed) as f64 / 1e3 / started.max(1) as f64,
        max_ms: MAX_US.load(Ordering::Relaxed) as f64 / 1e3,
        cache_bytes: cache().used,
    }
}

/// OURS: the worker logs [`stats`] at most this often while it converts.
/// measure: none needed - a log rate, not a mix value.
const LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(20);

/// Log [`stats`] when anything has played through this path.
pub fn log_stats() {
    let s = stats();
    if s.converted + s.replays > 0 {
        eprintln!(
            "audio: voice-over converted at first play {} times (to the mixer mean {:.1} ms, \
             max {:.1} ms), {} replays from the cache ({:.1} MB)",
            s.converted,
            s.mean_ms,
            s.max_ms,
            s.replays,
            s.cache_bytes as f64 / 1048576.0
        );
    }
}

/// The rate and frame count an Ogg file decodes to, read from its headers
/// and its last pages without decoding it; None when it does not probe
/// as a mono or stereo take of known length.
pub(crate) fn probe(bytes: &Arc<[u8]>) -> Option<(u32, usize)> {
    use symphonia::core::io::MediaSourceStream;
    let source = Box::new(std::io::Cursor::new(bytes.clone()));
    let mss = MediaSourceStream::new(source, Default::default());
    let format = symphonia::default::get_probe()
        .format(
            &Default::default(),
            mss,
            &Default::default(),
            &Default::default(),
        )
        .ok()?
        .format;
    let p = &format.default_track()?.codec_params;
    let channels = p.channels?.count();
    let frames = usize::try_from(p.n_frames?).ok()?;
    ((1..=2).contains(&channels) && frames > 0).then_some((p.sample_rate?, frames))
}

/// Where a take waiting for the worker comes from.
pub(crate) enum Src {
    /// Decoded at load.
    Pcm(Box<StaticSoundData>),
    /// An Ogg file as read ([`crate::load`]).
    Ogg(Arc<[u8]>),
}

/// `src` converted to `to` Hz, each ear on its own, as a loop when
/// `looped`.
pub(crate) fn convert(src: &StaticSoundData, to: u32, looped: bool) -> StaticSoundData {
    let from = src.sample_rate;
    let left: Vec<f32> = src.frames.iter().map(|f| f.left).collect();
    let l = resample::resample(&left, from, to, looped);
    let frames: Arc<[kira::Frame]> = if src.frames.iter().all(|f| f.left == f.right) {
        l.iter().map(|&v| kira::Frame::new(v, v)).collect()
    } else {
        let right: Vec<f32> = src.frames.iter().map(|f| f.right).collect();
        let r = resample::resample(&right, from, to, looped);
        l.iter()
            .zip(&r)
            .map(|(&a, &b)| kira::Frame::new(a, b))
            .collect()
    };
    StaticSoundData {
        sample_rate: to,
        frames,
        settings: src.settings,
        slice: None,
    }
}

/// How a waiting take is to start.
pub(crate) struct Start {
    pub volume_db: f32,
    pub rate: f64,
    pub pan: f32,
    pub air: Option<air::Cutoff>,
}

#[derive(Default)]
struct State {
    handle: Option<StaticSoundHandle>,
    /// The last level, rate, pan and fade asked before the take started.
    set: Option<(f32, f64, f32, f32)>,
    stopped: bool,
}

/// A take between its play call and its converted start.
pub(crate) struct Pending {
    state: Mutex<State>,
    /// The converted take's sound, handed to the placeholder.
    slot: Mutex<Option<Box<dyn Sound>>>,
    /// The placeholder ends without a take (stopped, or no conversion).
    gone: AtomicBool,
    asked: Instant,
}

impl Pending {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn stop(&self) {
        let mut s = self.state();
        s.stopped = true;
        self.gone.store(true, Ordering::Release);
        if let Some(h) = &mut s.handle {
            h.stop(kira::Tween::default());
        }
    }

    fn set(&self, volume_db: f32, rate: f64, pan: f32, secs: f32) {
        let mut s = self.state();
        match &mut s.handle {
            Some(h) => apply(h, volume_db, rate, pan, secs),
            None => s.set = Some((volume_db, rate, pan, secs)),
        }
    }

    fn deliver(&self, sound: Box<dyn Sound>, mut handle: StaticSoundHandle) {
        let mut s = self.state();
        if s.stopped {
            return;
        }
        if let Some((db, rate, pan, secs)) = s.set.take() {
            apply(&mut handle, db, rate, pan, secs);
        }
        s.handle = Some(handle);
        *self.slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(sound);
    }
}

fn apply(h: &mut StaticSoundHandle, volume_db: f32, rate: f64, pan: f32, secs: f32) {
    let tween = kira::Tween {
        duration: crate::tween_secs(secs),
        ..Default::default()
    };
    let (volume_db, rate, pan) = crate::sane(volume_db, rate, pan);
    h.set_volume(volume_db, tween);
    h.set_playback_rate(rate, tween);
    h.set_panning(pan, tween);
}

/// A playing take: started at once, or waiting for its conversion.
pub(crate) enum Handle {
    Now(StaticSoundHandle),
    Late(Arc<Pending>),
}

impl Handle {
    pub(crate) fn stop(&mut self) {
        match self {
            Handle::Now(h) => h.stop(kira::Tween::default()),
            Handle::Late(p) => p.stop(),
        }
    }

    pub(crate) fn set(&mut self, volume_db: f32, rate: f64, pan: f32, secs: f32) {
        match self {
            Handle::Now(h) => apply(h, volume_db, rate, pan, secs),
            Handle::Late(p) => p.set(volume_db, rate, pan, secs),
        }
    }
}

struct Job {
    key: Key,
    src: Src,
    start: Start,
    pending: Arc<Pending>,
}

/// The take `src` ready to play at `to` Hz: decoded if packed, then
/// converted unless it is at that rate already.
fn ready(src: Src, to: u32, looped: bool) -> Option<StaticSoundData> {
    let pcm = match src {
        Src::Pcm(d) => *d,
        Src::Ogg(bytes) => StaticSoundData::from_cursor(std::io::Cursor::new(bytes)).ok()?,
    };
    Some(if pcm.sample_rate == to {
        pcm
    } else {
        convert(&pcm, to, looped)
    })
}

fn run(job: Job) {
    if job.pending.gone.load(Ordering::Acquire) {
        return;
    }
    let (_, to, looped) = job.key;
    let data = match cached(job.key) {
        Some(d) => d,
        None => match ready(job.src, to, looped) {
            Some(d) => {
                put(job.key, &d);
                d
            }
            None => {
                job.pending.gone.store(true, Ordering::Release);
                return;
            }
        },
    };
    let s = &job.start;
    let mut data = data
        .volume(s.volume_db)
        .playback_rate(s.rate)
        .panning(s.pan);
    if looped {
        data = data.loop_region(..);
    }
    let made = match &s.air {
        Some(cutoff) => air::Air {
            data,
            cutoff: cutoff.clone(),
        }
        .into_sound(),
        None => data.into_sound(),
    };
    match made {
        Ok((sound, handle)) => job.pending.deliver(sound, handle),
        Err(()) => job.pending.gone.store(true, Ordering::Release),
    }
}

/// OURS: worker threads that make takes ready. Decoding at first play costs
/// about a third of a take's conversion, so a burst of first plays (eight at
/// once) waited up to twice as long on one thread as it did when the takes
/// were decoded at load; two bring it back. measure: vo_first_play bursts.
const WORKERS: usize = 2;

/// Queue a take on the worker threads.
fn submit(job: Job) {
    static WORKER: OnceLock<Mutex<Option<mpsc::Sender<Job>>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let logged = Arc::new(Mutex::new(Instant::now()));
        let mut any = false;
        for _ in 0..WORKERS {
            let (rx, logged) = (rx.clone(), logged.clone());
            let spawned = std::thread::Builder::new()
                .name("openbf-vo-sinc".into())
                .spawn(move || loop {
                    // The lock is held only while waiting for the next job.
                    let next = rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok(job) = next else {
                        return;
                    };
                    run(job);
                    let mut at = logged.lock().unwrap_or_else(|p| p.into_inner());
                    if at.elapsed() >= LOG_EVERY {
                        log_stats();
                        *at = Instant::now();
                    }
                });
            any |= spawned.is_ok();
        }
        Mutex::new(any.then_some(tx))
    });
    let tx = worker.lock().unwrap_or_else(|p| p.into_inner());
    match tx.as_ref() {
        Some(tx) => {
            if let Err(e) = tx.send(job) {
                e.0.pending.gone.store(true, Ordering::Release);
            }
        }
        None => job.pending.gone.store(true, Ordering::Release),
    }
}

/// The placeholder for `src` converted as `key`, and its handle. The
/// conversion is queued once the mixer has taken the placeholder
/// ([`Late::queue`]).
pub(crate) struct Late {
    job: Job,
}

impl Late {
    pub(crate) fn new(key: Key, src: Src, start: Start) -> Late {
        let pending = Arc::new(Pending {
            state: Default::default(),
            slot: Mutex::new(None),
            gone: AtomicBool::new(false),
            asked: Instant::now(),
        });
        Late {
            job: Job {
                key,
                src,
                start,
                pending,
            },
        }
    }

    pub(crate) fn pending(&self) -> Arc<Pending> {
        self.job.pending.clone()
    }

    /// Hand the conversion to the worker.
    pub(crate) fn queue(self) {
        CONVERTED.fetch_add(1, Ordering::Relaxed);
        submit(self.job);
    }
}

/// What the mixer holds: only the shared part, the job stays behind.
pub(crate) struct Placeholder(pub Arc<Pending>);

impl SoundData for Placeholder {
    type Error = ();
    type Handle = ();

    fn into_sound(self) -> Result<(Box<dyn Sound>, ()), ()> {
        Ok((
            Box::new(LateSound {
                pending: self.0,
                inner: None,
            }),
            (),
        ))
    }
}

struct LateSound {
    pending: Arc<Pending>,
    inner: Option<Box<dyn Sound>>,
}

impl Sound for LateSound {
    fn on_start_processing(&mut self) {
        if let Some(s) = &mut self.inner {
            s.on_start_processing();
        }
    }

    fn process(&mut self, out: &mut [kira::Frame], dt: f64, info: &kira::info::Info) {
        if self.inner.is_none() {
            // Never wait on the worker: try again next block.
            if let Ok(mut slot) = self.pending.slot.try_lock() {
                self.inner = slot.take();
            }
            if let Some(s) = &mut self.inner {
                let us = self.pending.asked.elapsed().as_micros() as u64;
                STARTED.fetch_add(1, Ordering::Relaxed);
                SUM_US.fetch_add(us, Ordering::Relaxed);
                MAX_US.fetch_max(us, Ordering::Relaxed);
                s.on_start_processing();
            }
        }
        match &mut self.inner {
            Some(s) => s.process(out, dt, info),
            None => out.fill(kira::Frame::ZERO),
        }
    }

    fn finished(&self) -> bool {
        match &self.inner {
            Some(s) => s.finished(),
            None => self.pending.gone.load(Ordering::Acquire),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cache is shared: tests that fill or read it run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn take(n: usize, rate: u32, seed: u32) -> StaticSoundData {
        let mut s = seed;
        let frames: Arc<[kira::Frame]> = (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                kira::Frame::from_mono((s >> 8) as f32 / 16_777_216.0 - 0.5)
            })
            .collect();
        StaticSoundData {
            sample_rate: rate,
            frames,
            settings: Default::default(),
            slice: None,
        }
    }

    fn render(sound: &mut dyn Sound, blocks: usize) -> Vec<kira::Frame> {
        let info = kira::info::MockInfoBuilder::new().build();
        let mut out = Vec::new();
        for _ in 0..blocks {
            let mut b = [kira::Frame::ZERO; 128];
            sound.on_start_processing();
            sound.process(&mut b, 1.0 / 48_000.0, &info);
            out.extend(b);
        }
        out
    }

    fn start() -> Start {
        Start {
            volume_db: 0.0,
            rate: 1.0,
            pan: 0.0,
            air: None,
        }
    }

    fn wait_for(p: &Pending) {
        let t = Instant::now();
        while p.slot.lock().unwrap().is_none() {
            assert!(t.elapsed().as_secs() < 5, "no conversion");
            std::thread::yield_now();
        }
    }

    /// The placeholder is silent until the worker has converted the take,
    /// then plays exactly the converted take, which is cached for the next
    /// play.
    #[test]
    fn the_placeholder_plays_the_converted_take_once_ready() {
        let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        let src = take(22_050, 22_050, 3);
        let key = (new_id(), 48_000, false);
        let late = Late::new(key, Src::Pcm(Box::new(src.clone())), start());
        let pending = late.pending();
        let (mut sound, ()) = Placeholder(pending.clone()).into_sound().unwrap();
        let quiet = render(sound.as_mut(), 4);
        assert!(quiet.iter().all(|f| *f == kira::Frame::ZERO));
        assert!(!sound.finished());
        late.queue();
        wait_for(&pending);
        let got = render(sound.as_mut(), 100);
        let want = convert(&src, 48_000, false);
        let (mut direct, _) = want.clone().into_sound().unwrap();
        assert!(got == render(direct.as_mut(), 100));
        assert_eq!(want.frames.len(), resample::out_len(22_050, 22_050, 48_000));
        assert!(cached(key).is_some_and(|c| c.frames == want.frames));
        forget(key.0);
        assert!(cached(key).is_none());
        assert!(stats().converted >= 1);
    }

    /// A take stopped before its conversion ends without playing, and a
    /// loop converts as one wrapped period.
    #[test]
    fn a_stopped_wait_ends_and_a_loop_converts_wrapped() {
        let src = take(5_000, 16_000, 9);
        let late = Late::new(
            (new_id(), 48_000, false),
            Src::Pcm(Box::new(src.clone())),
            start(),
        );
        let pending = late.pending();
        let (sound, ()) = Placeholder(pending.clone()).into_sound().unwrap();
        Handle::Late(pending.clone()).stop();
        assert!(sound.finished());
        late.queue();
        let left: Vec<f32> = src.frames.iter().map(|f| f.left).collect();
        let want = resample::resample(&left, 16_000, 48_000, true);
        let got = convert(&src, 48_000, true);
        assert!(got.frames.iter().map(|f| f.left).eq(want.iter().copied()));
        assert!(got.frames.iter().all(|f| f.left == f.right));
    }

    /// A level set while the take waits for its conversion reaches it as
    /// a level set at once on a take that needed none: same frames.
    #[test]
    fn a_level_set_before_the_start_is_applied() {
        let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        let src = take(8_000, 16_000, 5);
        let key = (new_id(), 48_000, false);
        let late = Late::new(key, Src::Pcm(Box::new(src.clone())), start());
        let pending = late.pending();
        let (mut sound, ()) = Placeholder(pending.clone()).into_sound().unwrap();
        Handle::Late(pending.clone()).set(-40.0, 1.0, 0.0, 0.0);
        late.queue();
        wait_for(&pending);
        let got = render(sound.as_mut(), 40);
        let (mut now, h) = convert(&src, 48_000, false).into_sound().unwrap();
        Handle::Now(h).set(-40.0, 1.0, 0.0, 0.0);
        let want = render(now.as_mut(), 40);
        let (mut loud, _) = convert(&src, 48_000, false).into_sound().unwrap();
        assert!(got == want && got != render(loud.as_mut(), 40));
        forget(key.0);
    }

    /// A packed Ogg take made ready on the worker has the samples of the
    /// same file decoded at load and then converted, at the device rate and
    /// at its own; it probes to the decode's rate and length. Skips when
    /// the global voice-over is not baked.
    #[test]
    fn a_packed_take_plays_the_samples_of_its_decode() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets_baked/audio/global_bf2"
        );
        let Some(path) = std::fs::read_dir(dir).ok().and_then(|rd| {
            rd.flatten()
                .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten())
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|x| x == "ogg"))
        }) else {
            eprintln!("SKIP: the global voice-over is not baked");
            return;
        };
        let bytes: Arc<[u8]> = std::fs::read(&path).unwrap().into();
        let full = StaticSoundData::from_cursor(std::io::Cursor::new(bytes.clone())).unwrap();
        let from = full.sample_rate;
        assert_eq!(probe(&bytes), Some((from, full.frames.len())));
        for looped in [false, true] {
            let got = ready(Src::Ogg(bytes.clone()), 48_000, looped).unwrap();
            assert!(got.frames == convert(&full, 48_000, looped).frames);
            let same = ready(Src::Ogg(bytes.clone()), from, looped).unwrap();
            assert!(same.frames == full.frames && same.sample_rate == from);
        }
        assert!(ready(Src::Ogg(Arc::from(&b"not an ogg"[..])), 48_000, false).is_none());
    }

    /// The cache holds at most its budget and drops the least recently
    /// played take first.
    #[test]
    fn the_cache_keeps_its_budget_least_recent_out_first() {
        let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        let big = |seed| {
            let mut d = take(1, 22_050, seed);
            d.frames = vec![kira::Frame::ZERO; (BUDGET / 8 / 3) as usize].into();
            d
        };
        let keys: Vec<Key> = (0..4).map(|_| (new_id(), 48_000, false)).collect();
        put(keys[0], &big(1));
        put(keys[1], &big(2));
        assert!(cached(keys[0]).is_some());
        put(keys[2], &big(3));
        put(keys[3], &big(4));
        assert!(cache().used <= BUDGET);
        assert!(cached(keys[1]).is_none(), "least recent stays");
        assert!(cached(keys[0]).is_some() && cached(keys[3]).is_some());
        for k in keys {
            forget(k.0);
        }
    }
}
