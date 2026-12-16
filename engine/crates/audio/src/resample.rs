//! Resampling of a decoded take to the mixer's rate (OURS).
//!
//! kira plays a buffer at another rate through a 4-point Hermite
//! interpolator. Most baked effects are 16 kHz and most voice lines about
//! 22 kHz, so on a 48 kHz device every take goes up by 2-3x through it, and
//! its images (a tone at f also sounds at fs_in - f, fs_in + f, ...) reach
//! the ear 25-60 dB down. Here each take is converted once, when it is
//! decoded, with a Kaiser-windowed sinc to the rate the device runs at, so
//! the mixer reads it at ratio 1 and its Hermite only does pitch and
//! Doppler, on a buffer that is now oversampled (where Hermite is close to
//! exact). Measured in the tests below. WAV takes (the effects) convert at
//! load; the Ogg voice-over at its first play ([`converts`], [`crate::lazy`]),
//! and streamed music and movie sound tracks as they play (`stream::sinc`).
//!
//! The take keeps its length in time: `m = round(n * to / from)` output
//! frames span the same period as the `n` input frames, so a loop stays a
//! loop. A one-shot is converted with silence outside it; a loop needs its
//! own end before its start and its start after its end, so
//! [`Wrap`] keeps the few frames at each end and redoes only the outputs
//! that reach past an edge ([`Wrap::looped`]).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// OURS: the sinc's zero crossings each side of a tap, counted at the lower
/// of the two rates (48 taps going up).
/// measure: image rejection and passband edge in this module's tests.
pub const HALF_WIDTH: usize = 24;
/// OURS: the low-pass edge as a fraction of the lower Nyquist rate; the
/// band from here to Nyquist is the transition.
/// measure: passband flatness at 0.4 x the source rate (test below).
pub const CUTOFF: f64 = 0.94;
/// OURS: the Kaiser window's beta (about 85 dB of side-lobe rejection).
/// measure: image rejection in this module's tests.
pub const KAISER_BETA: f64 = 8.5;
/// Fractional positions tabulated per tap; outputs between two are blended.
const PHASES: usize = 256;
/// OURS: the highest rate a take is converted to. A 96 or 192 kHz device
/// still gets 48 kHz takes (memory), and kira's Hermite does the rest on a
/// buffer that is already oversampled. measure: decoded bytes per battle.
pub const MAX_RATE: u32 = 48_000;
/// OURS: takes below this rate stay as they are (some baked headers carry a
/// rate under 1 kHz that is not the real one; converting those would only
/// spend memory). measure: the bake's rate census before lowering.
pub const MIN_SOURCE_RATE: u32 = 4_000;

/// OURS: takes above this rate stay as they are too. The filter's length
/// grows with the ratio, so a header claiming gigahertz (a broken or
/// hostile mod file) would build a bank of gigabytes; the bake's highest
/// real rate is 200 kHz. measure: the bake's rate census before raising.
pub const MAX_SOURCE_RATE: u32 = 384_000;

/// The device's rate as the mixer last reported it; 0 while none is open.
static DEVICE_RATE: AtomicU32 = AtomicU32::new(0);

/// Called by the output when a stream opens or changes rate.
#[cfg_attr(not(feature = "backend"), allow(dead_code))]
pub(crate) fn set_device_rate(rate: u32) {
    DEVICE_RATE.store(rate, Ordering::Release);
}

/// The rate a take decoded now is converted to: the device's (at most
/// [`MAX_RATE`]), or 0 for none (no device open).
pub fn target_rate() -> u32 {
    DEVICE_RATE.load(Ordering::Acquire).min(MAX_RATE)
}

/// Whether a take decoded from `path` is converted at load: WAV (the
/// effects, mostly 16 kHz) is; Ogg converts at its first play instead
/// ([`crate::lazy`]). OURS: the baked Ogg takes are the voice-over and
/// chatter index, about 22 kHz; a BF2 KAM1 battle decodes 4,436 of them
/// (6,776 s, 1.2 GB as decoded) beside ~230 effect WAVs (about 30 MB), and
/// converting them all at load doubled the 1.2 GB for lines that are
/// mostly never played. measure: decoded MB per battle before widening.
pub fn converts(path: &std::path::Path) -> bool {
    !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("ogg"))
}

/// Output frames for `n` input frames from `from` Hz to `to` Hz.
pub fn out_len(n: usize, from: u32, to: u32) -> usize {
    if n == 0 {
        return 0;
    }
    ((n as f64 * f64::from(to) / f64::from(from.max(1))).round() as usize).max(1)
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, q) = (1.0, 1.0, x * x / 4.0);
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// The filter for one conversion ratio: `taps` coefficients for each of
/// `PHASES + 1` fractional positions.
pub(crate) struct Bank {
    pub(crate) taps: usize,
    coefs: Vec<f32>,
}

impl Bank {
    fn new(scale: f64) -> Bank {
        let reach = HALF_WIDTH as f64 / scale;
        let half = reach.ceil() as usize;
        let taps = 2 * half;
        let fc = 0.5 * CUTOFF * scale;
        let norm = bessel_i0(KAISER_BETA);
        let h = |x: f64| -> f64 {
            let u = x.abs() / reach;
            if u >= 1.0 {
                return 0.0;
            }
            let arg = 2.0 * fc * x;
            let sinc = if arg.abs() < 1e-12 {
                1.0
            } else {
                (std::f64::consts::PI * arg).sin() / (std::f64::consts::PI * arg)
            };
            2.0 * fc * sinc * bessel_i0(KAISER_BETA * (1.0 - u * u).sqrt()) / norm
        };
        let mut coefs = Vec::with_capacity((PHASES + 1) * taps);
        for p in 0..=PHASES {
            let phi = p as f64 / PHASES as f64;
            // Tap i reads source frame floor(t) - half + 1 + i.
            let row: Vec<f64> = (0..taps)
                .map(|i| h(phi + half as f64 - 1.0 - i as f64))
                .collect();
            // Each row sums to 1, so a constant passes at exactly its level.
            let sum: f64 = row.iter().sum();
            coefs.extend(row.iter().map(|c| (c / sum) as f32));
        }
        Bank { taps, coefs }
    }

    /// The bank for `scale` (min(1, to / from)), built once per ratio.
    pub(crate) fn get(scale: f64) -> Arc<Bank> {
        type Banks = Mutex<Vec<(u64, Arc<Bank>)>>;
        static BANKS: OnceLock<Banks> = OnceLock::new();
        let banks = BANKS.get_or_init(Default::default);
        let mut banks = banks.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, b)) = banks.iter().find(|(k, _)| *k == scale.to_bits()) {
            return b.clone();
        }
        let b = Arc::new(Bank::new(scale));
        banks.push((scale.to_bits(), b.clone()));
        b
    }

    pub(crate) fn half(&self) -> usize {
        self.taps / 2
    }

    /// The output at fractional position `phi` from `window` (the `taps`
    /// source frames starting at floor(t) - half + 1).
    pub(crate) fn eval(&self, window: &[f32], phi: f64) -> f32 {
        let p = phi * PHASES as f64;
        let i = (p as usize).min(PHASES - 1);
        let w = (p - i as f64) as f32;
        let a = &self.coefs[i * self.taps..(i + 1) * self.taps];
        let b = &self.coefs[(i + 1) * self.taps..(i + 2) * self.taps];
        let (mut sa, mut sb) = (0.0f32, 0.0f32);
        for ((x, ca), cb) in window.iter().zip(a).zip(b) {
            sa += x * ca;
            sb += x * cb;
        }
        sa + (sb - sa) * w
    }
}

/// Convert `src` (one channel) from `from` Hz to `to` Hz, with silence
/// outside it, or as one period of a loop when `wrap`.
pub fn resample(src: &[f32], from: u32, to: u32, wrap: bool) -> Vec<f32> {
    let n = src.len();
    let m = out_len(n, from, to);
    if n == 0 || from == to {
        return src.to_vec();
    }
    let bank = Bank::get((f64::from(to) / f64::from(from)).min(1.0));
    let half = bank.half();
    // The source with `taps` frames of context each side.
    let pad = bank.taps;
    let mut padded = vec![0.0f32; n + 2 * pad];
    padded[pad..pad + n].copy_from_slice(src);
    if wrap {
        for k in 0..pad {
            let back = (n - 1) - (k % n);
            padded[pad - 1 - k] = src[back];
            padded[pad + n + k] = src[k % n];
        }
    }
    let step = n as f64 / m as f64;
    (0..m)
        .map(|j| {
            let t = j as f64 * step;
            let k0 = t.floor();
            let start = (k0 as i64 - half as i64 + 1 + pad as i64) as usize;
            bank.eval(&padded[start..start + bank.taps], t - k0)
        })
        .collect()
}

/// What a converted one-shot keeps of its source to make its loop: the
/// frames near each end, per channel.
#[derive(Clone)]
pub struct Wrap {
    from: u32,
    to: u32,
    n: usize,
    /// Per channel: (first frames, last frames); the whole source when it
    /// is short.
    edges: Vec<(Vec<f32>, Vec<f32>)>,
}

impl Wrap {
    /// Keep what [`Wrap::looped`] needs of `channels` (each the whole
    /// source of one channel).
    pub fn keep(channels: &[&[f32]], from: u32, to: u32) -> Wrap {
        let bank = Bank::get((f64::from(to) / f64::from(from.max(1))).min(1.0));
        let e = 2 * bank.taps;
        let n = channels.first().map_or(0, |c| c.len());
        let edges = channels
            .iter()
            .map(|c| {
                let k = e.min(n);
                (c[..k].to_vec(), c[n - k..].to_vec())
            })
            .collect();
        Wrap { from, to, n, edges }
    }

    /// Channels kept (1 for a mono take).
    pub fn channels(&self) -> usize {
        self.edges.len()
    }

    fn at(&self, ch: usize, k: i64) -> f32 {
        let n = self.n as i64;
        let k = k.rem_euclid(n) as usize;
        let (head, tail) = &self.edges[ch];
        if k < head.len() {
            head[k]
        } else if k >= self.n - tail.len() {
            tail[k - (self.n - tail.len())]
        } else {
            0.0
        }
    }

    /// `out` (channel `ch` of [`resample`] without wrap) as one period of a
    /// loop: the outputs whose taps reach past either end are redone with
    /// the other end's frames.
    pub fn looped(&self, ch: usize, out: &mut [f32]) {
        let (n, m) = (self.n, out.len());
        if n == 0 || m == 0 || self.from == self.to {
            return;
        }
        let bank = Bank::get((f64::from(self.to) / f64::from(self.from)).min(1.0));
        let half = bank.half() as i64;
        let step = n as f64 / m as f64;
        let mut window = vec![0.0f32; bank.taps];
        for (j, o) in out.iter_mut().enumerate() {
            let t = j as f64 * step;
            let k0 = t.floor() as i64;
            let first = k0 - half + 1;
            if first >= 0 && k0 + half < n as i64 {
                continue;
            }
            for (i, w) in window.iter_mut().enumerate() {
                *w = self.at(ch, first + i as i64);
            }
            *o = bank.eval(&window, t - k0 as f64);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
