//! Distance air absorption (OURS, part of "Enhanced sound"): a 3-D voice
//! loses its highs with distance, as sound does outdoors. The originals
//! only turn a far sound down (`game::sounds::attenuation`); here a gentle
//! one-pole low-pass follows the voice, its cutoff falling with the
//! distance the game hands the mixer. Presentation only: the simulation
//! never sees it.
//!
//! Outdoor air at 20 C and 50 % humidity absorbs about 0.1 dB/m at 8 kHz,
//! 0.03 dB/m at 4 kHz and 0.01 dB/m at 2 kHz (ISO 9613-1), roughly as f^2,
//! so the frequency it has cut by 3 dB falls as 1 / sqrt(distance): 8 kHz
//! at 30 m, 4 kHz at 120 m, 2 kHz at 480 m. The cutoff follows that line.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// OURS: the distance at which the cutoff is [`REF_HZ`].
/// measure: a listening check of far gunfire on an open map (BF1 TAT2,
/// BF2 HOT1) with Enhanced sound on and off before changing.
pub const REF_M: f32 = 30.0;
/// OURS: the cutoff at [`REF_M`] (ISO 9613-1 gives about 3 dB of loss at
/// 8 kHz over 30 m). replace: a fit to ISO 9613-1 per band if the one-pole
/// proves too gentle or too strong.
pub const REF_HZ: f32 = 8_000.0;
/// OURS: no filter at or above this cutoff (closer than 7.5 m): baked
/// effects hold nothing above 8 kHz and voice nothing above 11 kHz.
/// measure: same listening check.
pub const OPEN_HZ: f32 = 16_000.0;
/// OURS: the cutoff never falls below this, so the farthest sounds keep
/// their body. measure: same listening check.
pub const MIN_HZ: f32 = 1_500.0;

/// The low-pass cutoff for a voice `dist` metres from the nearest ear, or
/// None for no filter (near, or a distance that is not finite).
pub fn cutoff_hz(dist: f32) -> Option<f32> {
    if !dist.is_finite() || dist <= 0.0 {
        return None;
    }
    let hz = REF_HZ * (REF_M / dist).sqrt();
    if hz >= OPEN_HZ {
        None
    } else {
        Some(hz.max(MIN_HZ))
    }
}

/// The one-pole's coefficient for `hz` at `rate`: y += a (x - y).
pub fn coefficient(hz: f32, rate: f32) -> f32 {
    1.0 - (-2.0 * std::f32::consts::PI * hz / rate.max(1.0)).exp()
}

/// The one-pole's gain at `f` Hz, in dB (for tests and notes).
pub fn response_db(hz: f32, rate: f32, f: f32) -> f32 {
    let a = coefficient(hz, rate);
    let w = 2.0 * std::f32::consts::PI * f / rate;
    // H = a / (1 - (1 - a) e^-jw)
    let b = 1.0 - a;
    let den = (1.0 - b * w.cos()).hypot(b * w.sin());
    20.0 * (a / den).log10()
}

/// Where a voice's cutoff lives between the game and the mixer: Hz as f32
/// bits, 0 for no filter.
#[derive(Clone, Default)]
pub struct Cutoff(Arc<AtomicU32>);

impl Cutoff {
    pub fn new(dist: Option<f32>) -> Cutoff {
        let c = Cutoff::default();
        c.set(dist);
        c
    }

    /// The voice is now `dist` metres away (None: no filter).
    pub fn set(&self, dist: Option<f32>) {
        let hz = dist.and_then(cutoff_hz).unwrap_or(0.0);
        self.0.store(hz.to_bits(), Ordering::Relaxed);
    }

    pub fn hz(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// A one-pole low-pass per channel; passes its input untouched while the
/// cutoff is 0, following it so the filter engages without a step.
#[derive(Default)]
pub struct OnePole {
    y: [f32; 2],
}

impl OnePole {
    /// Filter `frames` (left, right) at `rate` with cutoff `hz`.
    pub fn run(&mut self, frames: &mut [(f32, f32)], hz: f32, rate: f32) {
        if hz <= 0.0 {
            if let Some(&(l, r)) = frames.last() {
                self.y = [l, r];
            }
            return;
        }
        let a = coefficient(hz, rate);
        for (l, r) in frames.iter_mut() {
            self.y[0] += a * (*l - self.y[0]);
            self.y[1] += a * (*r - self.y[1]);
            *l = self.y[0];
            *r = self.y[1];
        }
    }
}

/// A static sound with the air filter after it.
#[cfg(feature = "backend")]
pub(crate) struct Air {
    pub data: kira::sound::static_sound::StaticSoundData,
    pub cutoff: Cutoff,
}

#[cfg(feature = "backend")]
impl kira::sound::SoundData for Air {
    type Error = ();
    type Handle = kira::sound::static_sound::StaticSoundHandle;

    fn into_sound(self) -> Result<(Box<dyn kira::sound::Sound>, Self::Handle), ()> {
        let (inner, handle) = self.data.into_sound()?;
        let sound = AirSound {
            inner,
            cutoff: self.cutoff,
            pole: OnePole::default(),
            scratch: Vec::new(),
        };
        Ok((Box::new(sound), handle))
    }
}

#[cfg(feature = "backend")]
struct AirSound {
    inner: Box<dyn kira::sound::Sound>,
    cutoff: Cutoff,
    pole: OnePole,
    scratch: Vec<(f32, f32)>,
}

#[cfg(feature = "backend")]
impl kira::sound::Sound for AirSound {
    fn on_start_processing(&mut self) {
        self.inner.on_start_processing();
    }

    fn process(&mut self, out: &mut [kira::Frame], dt: f64, info: &kira::info::Info) {
        self.inner.process(out, dt, info);
        self.scratch.clear();
        self.scratch.extend(out.iter().map(|f| (f.left, f.right)));
        let rate = (1.0 / dt) as f32;
        self.pole.run(&mut self.scratch, self.cutoff.hz(), rate);
        for (f, &(l, r)) in out.iter_mut().zip(&self.scratch) {
            f.left = l;
            f.right = r;
        }
    }

    fn finished(&self) -> bool {
        self.inner.finished()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cutoff_falls_with_distance_and_is_off_close_in() {
        assert_eq!(cutoff_hz(0.0), None);
        assert_eq!(cutoff_hz(5.0), None);
        assert_eq!(cutoff_hz(f32::NAN), None);
        assert_eq!(cutoff_hz(f32::INFINITY), None);
        let at = |d: f32| cutoff_hz(d).unwrap();
        assert!((at(30.0) - 8000.0).abs() < 1.0);
        assert!((at(120.0) - 4000.0).abs() < 1.0);
        assert!((at(480.0) - 2000.0).abs() < 1.0);
        assert_eq!(at(10_000.0), MIN_HZ);
        let mut last = f32::MAX;
        for d in [8.0, 15.0, 30.0, 60.0, 120.0, 250.0, 500.0, 1000.0] {
            assert!(at(d) < last);
            last = at(d);
        }
    }

    /// The filter's response matches its law: -3 dB at the cutoff, about
    /// flat an octave below, falling 6 dB per octave above.
    #[test]
    fn the_one_pole_response() {
        for (d, rate) in [(30.0, 48_000.0), (120.0, 44_100.0), (480.0, 48_000.0)] {
            let hz = cutoff_hz(d).unwrap();
            // A measured sine through the filter, against the formula.
            for f in [hz / 4.0, hz, 2.0 * hz] {
                let mut pole = OnePole::default();
                let n = 48_000;
                let mut x: Vec<(f32, f32)> = (0..n)
                    .map(|i| {
                        let v = (2.0 * std::f32::consts::PI * f * i as f32 / rate).sin();
                        (v, v)
                    })
                    .collect();
                pole.run(&mut x, hz, rate);
                // RMS against a unit sine's (1 / sqrt 2): the sample grid
                // misses a high tone's peak.
                let tail = &x[n / 2..];
                let ms = tail.iter().map(|v| v.0 * v.0).sum::<f32>() / tail.len() as f32;
                let got = 10.0 * (2.0 * ms).log10();
                let want = response_db(hz, rate, f);
                println!("{d} m: cutoff {hz:.0} Hz, {f:.0} Hz at {got:.2} dB (law {want:.2})");
                assert!((got - want).abs() < 0.1, "{got} vs {want}");
            }
            let at = response_db(hz, rate, hz);
            assert!((at + 3.0).abs() < 0.4, "{at}");
            assert!(response_db(hz, rate, hz / 4.0) > -0.4);
        }
    }

    /// Off (cutoff 0) the frames pass bit for bit; switching on starts from
    /// the last frame, without a step.
    #[test]
    fn off_is_untouched_and_on_has_no_step() {
        let mut pole = OnePole::default();
        let src: Vec<(f32, f32)> = (0..64).map(|i| (0.5, -0.25 + i as f32 * 1e-3)).collect();
        let mut x = src.clone();
        pole.run(&mut x, 0.0, 48_000.0);
        assert_eq!(x, src);
        let mut y = vec![(0.5, -0.25 + 63e-3); 4];
        pole.run(&mut y, 2000.0, 48_000.0);
        assert!((y[0].0 - 0.5).abs() < 1e-6 && (y[0].1 - (-0.25 + 63e-3)).abs() < 1e-6);
        let c = Cutoff::new(Some(120.0));
        assert!((c.hz() - 4000.0).abs() < 1.0);
        c.set(None);
        assert_eq!(c.hz(), 0.0);
    }

    /// Through kira itself: a take wrapped with no cutoff renders the same
    /// frames as the bare take, and at 480 m a 6 kHz tone comes out at the
    /// filter's law.
    #[cfg(feature = "backend")]
    #[test]
    fn through_kira_off_is_bit_exact_and_far_is_filtered() {
        use kira::sound::{static_sound::StaticSoundData, SoundData};
        let rate = 48_000u32;
        let f = 6_000.0f32;
        let frames: std::sync::Arc<[kira::Frame]> = (0..rate)
            .map(|i| {
                let v = 0.5 * (2.0 * std::f32::consts::PI * f * i as f32 / rate as f32).sin();
                kira::Frame::new(v, v)
            })
            .collect();
        let data = StaticSoundData {
            sample_rate: rate,
            frames,
            settings: Default::default(),
            slice: None,
        };
        let info = kira::info::MockInfoBuilder::new().build();
        let render = |d: Box<dyn kira::sound::Sound>| {
            let mut d = d;
            let mut out = vec![kira::Frame::ZERO; rate as usize / 2];
            d.on_start_processing();
            for chunk in out.chunks_mut(128) {
                d.process(chunk, 1.0 / f64::from(rate), &info);
            }
            out
        };
        let bare = render(data.clone().into_sound().unwrap().0);
        let off = Air {
            data: data.clone(),
            cutoff: Cutoff::new(None),
        };
        assert!(render(off.into_sound().unwrap().0) == bare);
        let far = Air {
            data,
            cutoff: Cutoff::new(Some(480.0)),
        };
        let out = render(far.into_sound().unwrap().0);
        let peak = |x: &[kira::Frame]| {
            x[x.len() / 2..]
                .iter()
                .map(|v| v.left.abs())
                .fold(0.0, f32::max)
        };
        let got = 20.0 * (peak(&out) / peak(&bare)).log10();
        let want = response_db(cutoff_hz(480.0).unwrap(), rate as f32, f);
        println!("480 m, 6 kHz through kira: {got:.2} dB (law {want:.2})");
        assert!((got - want).abs() < 0.2, "{got} vs {want}");
    }

    /// The per-frame cost: one second of a 48 kHz voice rendered bare and
    /// through the filter (printed; release builds for real numbers).
    #[cfg(feature = "backend")]
    #[test]
    fn cost_per_voice_second() {
        use kira::sound::{static_sound::StaticSoundData, SoundData};
        let frames: std::sync::Arc<[kira::Frame]> = (0..48_000)
            .map(|i| kira::Frame::from_mono((i % 97) as f32 * 1e-3))
            .collect();
        let data = StaticSoundData {
            sample_rate: 48_000,
            frames,
            settings: Default::default(),
            slice: None,
        };
        let info = kira::info::MockInfoBuilder::new().build();
        let time = |mut d: Box<dyn kira::sound::Sound>| {
            let mut out = vec![kira::Frame::ZERO; 512];
            let t0 = std::time::Instant::now();
            for _ in 0..(48_000 / 512) {
                d.on_start_processing();
                d.process(&mut out, 1.0 / 48_000.0, &info);
            }
            t0.elapsed().as_secs_f64() * 1e3
        };
        let bare = time(data.clone().into_sound().unwrap().0);
        let air = Air {
            data,
            cutoff: Cutoff::new(Some(200.0)),
        };
        let filtered = time(air.into_sound().unwrap().0);
        println!("one voice-second at 48 kHz: bare {bare:.3} ms, with air filter {filtered:.3} ms");
    }
}
