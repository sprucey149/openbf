//! Streamed music converted to the device rate as it plays (OURS), with the
//! same sinc as the takes ([`crate::resample`]), so the mixer reads it at
//! ratio 1 and kira's Hermite leaves no images.
//!
//! Output frame j sits at source time j * n / m (n source frames, m =
//! [`out_len`]), so the take keeps its length and one loop of m output
//! frames spans exactly its n source frames. A looping take reads its own
//! start past its end and, once it has looped, its own end before its
//! start: the frames [`crate::resample::resample`] reads with wrap.

use crate::resample::{out_len, Bank};
use kira::sound::streaming::Decoder;
use kira::Frame;
use std::sync::Arc;

/// Output frames per decode call (about 85 ms at 48 kHz).
const CHUNK: usize = 4096;

/// A decoder whose frames come out at `to` Hz.
pub(crate) struct Sinc<D: Decoder> {
    inner: D,
    to: u32,
    n: usize,
    m: usize,
    looping: bool,
    bank: Arc<Bank>,
    step: f64,
    /// Source frames from source index `base`, per channel.
    buf: [Vec<f32>; 2],
    base: usize,
    /// The inner decoder has given all it will.
    done: bool,
    /// The next output frame.
    next: usize,
    /// The first and last source frames, once seen (loop context).
    head: Option<[Vec<f32>; 2]>,
    tail: Option<[Vec<f32>; 2]>,
    /// Frames before 0 read the tail: the take has looped.
    wrapped: bool,
    window: Vec<f32>,
}

/// Whether a stream at `from` Hz is converted for a device at `to` Hz.
pub(crate) fn converts(from: u32, to: u32) -> bool {
    to != 0
        && from != to
        && (crate::resample::MIN_SOURCE_RATE..=crate::resample::MAX_SOURCE_RATE).contains(&from)
}

impl<D: Decoder> Sinc<D> {
    pub(crate) fn new(inner: D, to: u32, looping: bool) -> Sinc<D> {
        let (from, n) = (inner.sample_rate(), inner.num_frames());
        let m = out_len(n, from, to);
        let bank = Bank::get((f64::from(to) / f64::from(from.max(1))).min(1.0));
        let taps = bank.taps;
        Sinc {
            inner,
            to,
            n,
            m,
            looping,
            bank,
            step: if m == 0 { 0.0 } else { n as f64 / m as f64 },
            buf: [Vec::new(), Vec::new()],
            base: 0,
            done: n == 0,
            next: 0,
            head: None,
            tail: None,
            wrapped: false,
            window: vec![0.0; taps],
        }
    }

    /// Decode until source frame `need` is held (or the source ends).
    fn fill(&mut self, need: i64) -> Result<(), D::Error> {
        let taps = self.bank.taps;
        while !self.done && ((self.base + self.buf[0].len()) as i64) <= need {
            let frames = self.inner.decode()?;
            let room = self.n - (self.base + self.buf[0].len());
            if frames.is_empty() {
                self.done = true;
            }
            for f in frames.iter().take(room) {
                self.buf[0].push(f.left);
                self.buf[1].push(f.right);
            }
            if self.base + self.buf[0].len() >= self.n {
                self.done = true;
            }
            if self.head.is_none() && self.base == 0 && (self.buf[0].len() >= taps || self.done) {
                let k = taps.min(self.buf[0].len());
                self.head = Some([self.buf[0][..k].to_vec(), self.buf[1][..k].to_vec()]);
            }
            if self.done && self.base + self.buf[0].len() == self.n {
                let len = self.buf[0].len();
                let k = taps.min(len);
                self.tail = Some([
                    self.buf[0][len - k..].to_vec(),
                    self.buf[1][len - k..].to_vec(),
                ]);
            }
        }
        Ok(())
    }

    /// Source frame `s` of channel `c`, with silence or the loop's other
    /// end outside the take.
    fn at(&self, c: usize, s: i64) -> f32 {
        let n = self.n as i64;
        if (0..n).contains(&s) {
            let i = s - self.base as i64;
            return if i >= 0 {
                self.buf[c].get(i as usize).copied().unwrap_or(0.0)
            } else {
                0.0
            };
        }
        if !self.looping || (s < 0 && !self.wrapped) {
            return 0.0;
        }
        let k = s.rem_euclid(n) as usize;
        if let Some(head) = &self.head {
            if k < head[c].len() {
                return head[c][k];
            }
        }
        if let Some(tail) = &self.tail {
            let from = self.n - tail[c].len();
            if k >= from {
                return tail[c][k - from];
            }
        }
        0.0
    }
}

impl<D: Decoder> Decoder for Sinc<D> {
    type Error = D::Error;

    fn sample_rate(&self) -> u32 {
        self.to
    }

    fn num_frames(&self) -> usize {
        self.m
    }

    fn decode(&mut self) -> Result<Vec<Frame>, Self::Error> {
        let end = (self.next + CHUNK).min(self.m);
        let half = self.bank.half() as i64;
        let taps = self.bank.taps;
        let mut out = Vec::with_capacity(end.saturating_sub(self.next));
        for j in self.next..end {
            let t = j as f64 * self.step;
            let k0 = t.floor() as i64;
            let first = k0 - half + 1;
            let last = first + taps as i64 - 1;
            self.fill(last.min(self.n as i64 - 1))?;
            let phi = t - k0 as f64;
            let i = first - self.base as i64;
            let inside = first >= 0
                && last < self.n as i64
                && i >= 0
                && i as usize + taps <= self.buf[0].len();
            let mut lr = [0.0f32; 2];
            for (c, v) in lr.iter_mut().enumerate() {
                *v = if inside {
                    let i = i as usize;
                    self.bank.eval(&self.buf[c][i..i + taps], phi)
                } else {
                    let mut w = std::mem::take(&mut self.window);
                    for (k, x) in w.iter_mut().enumerate() {
                        *x = self.at(c, first + k as i64);
                    }
                    let y = self.bank.eval(&w, phi);
                    self.window = w;
                    y
                };
            }
            out.push(Frame::new(lr[0], lr[1]));
        }
        self.next = end;
        // Keep the next window's frames and a window more.
        let keep = ((self.next as f64 * self.step).floor() as i64 - half + 1 - taps as i64).max(0);
        let drop = (keep as usize)
            .saturating_sub(self.base)
            .min(self.buf[0].len());
        if drop > 0 {
            self.buf[0].drain(..drop);
            self.buf[1].drain(..drop);
            self.base += drop;
        }
        Ok(out)
    }

    fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
        let j = index.min(self.m);
        let first = (j as f64 * self.step).floor() as i64 - self.bank.half() as i64 + 1;
        let want = first.clamp(0, self.n as i64) as usize;
        let mut at = self.inner.seek(want)?;
        if at > want {
            at = self.inner.seek(0)?;
        }
        self.base = at.min(want);
        self.buf = [Vec::new(), Vec::new()];
        self.done = self.base >= self.n;
        self.next = j;
        self.wrapped = self.looping && self.tail.is_some() && first < 0;
        Ok(j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resample::resample;

    /// A decoder over `frames` handing out uneven chunks, seeking to the
    /// start of a chunk as the ADPCM reader does.
    struct Chunks {
        frames: Vec<Frame>,
        rate: u32,
        at: usize,
        chunk: usize,
    }

    impl Decoder for Chunks {
        type Error = std::io::Error;
        fn sample_rate(&self) -> u32 {
            self.rate
        }
        fn num_frames(&self) -> usize {
            self.frames.len()
        }
        fn decode(&mut self) -> Result<Vec<Frame>, Self::Error> {
            let end = (self.at + self.chunk).min(self.frames.len());
            let out = self.frames[self.at..end].to_vec();
            self.at = end;
            Ok(out)
        }
        fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
            self.at = index / self.chunk * self.chunk;
            Ok(self.at)
        }
    }

    fn take(n: usize, rate: u32) -> (Vec<f32>, Vec<f32>, Chunks) {
        let mut s = 11u32;
        let mut noise = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 16_777_216.0 - 0.5
        };
        let l: Vec<f32> = (0..n).map(|_| noise()).collect();
        let r: Vec<f32> = (0..n).map(|_| noise()).collect();
        let frames = l.iter().zip(&r).map(|(&a, &b)| Frame::new(a, b)).collect();
        let dec = Chunks {
            frames,
            rate,
            at: 0,
            chunk: 1000,
        };
        (l, r, dec)
    }

    fn worst(a: &[f32], b: &[f32]) -> f32 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max)
    }

    /// Drive the decoder as kira does: decode to the end of the take.
    fn period(s: &mut Sinc<Chunks>) -> (Vec<f32>, Vec<f32>) {
        let mut got = Vec::new();
        while got.len() < s.num_frames() {
            let f = s.decode().unwrap();
            assert!(!f.is_empty());
            got.extend(f);
        }
        (
            got.iter().map(|f| f.left).collect(),
            got.iter().map(|f| f.right).collect(),
        )
    }

    /// A one-shot stream is the whole-take conversion, frame for frame,
    /// and keeps its length in time.
    #[test]
    fn a_stream_converts_like_the_whole_take() {
        for (from, to) in [
            (22_050, 48_000),
            (44_100, 48_000),
            (48_000, 44_100),
            (32_000, 48_000),
        ] {
            let (l, r, dec) = take(12_345, from);
            let mut s = Sinc::new(dec, to, false);
            assert_eq!(s.seek(0).unwrap(), 0);
            assert_eq!(s.num_frames(), out_len(12_345, from, to));
            assert_eq!(s.sample_rate(), to);
            let (gl, gr) = period(&mut s);
            let el = worst(&gl, &resample(&l, from, to, false));
            let er = worst(&gr, &resample(&r, from, to, false));
            assert!(el < 1e-6 && er < 1e-6, "{from}->{to}: {el} {er}");
        }
    }

    /// A looping stream's first pass starts from silence and runs into its
    /// start; every later pass is the wrapped conversion (no seam).
    #[test]
    fn a_looping_stream_runs_into_its_start_without_a_seam() {
        let (from, to) = (44_100, 48_000);
        let (l, r, dec) = take(9_001, from);
        let mut s = Sinc::new(dec, to, true);
        s.seek(0).unwrap();
        let (first, _) = period(&mut s);
        let plain = resample(&l, from, to, false);
        let wrapped_l = resample(&l, from, to, true);
        let wrapped_r = resample(&r, from, to, true);
        let m = first.len();
        // The start reads silence before it, the end the take's start.
        assert!(worst(&first[..m / 2], &plain[..m / 2]) < 1e-6);
        assert!(worst(&first[m / 2..], &wrapped_l[m / 2..]) < 1e-6);
        for _ in 0..2 {
            assert_eq!(s.seek(0).unwrap(), 0);
            let (gl, gr) = period(&mut s);
            let (el, er) = (worst(&gl, &wrapped_l), worst(&gr, &wrapped_r));
            assert!(el < 1e-6 && er < 1e-6, "{el} {er}");
        }
    }

    /// A seek into the take resumes the same frames a straight run gives.
    #[test]
    fn a_seek_resumes_the_same_frames() {
        let (from, to) = (22_050, 48_000);
        let (l, _, dec) = take(20_000, from);
        let mut s = Sinc::new(dec, to, false);
        let at = 17_777;
        assert_eq!(s.seek(at).unwrap(), at);
        let f = s.decode().unwrap();
        let want = resample(&l, from, to, false);
        let got: Vec<f32> = f.iter().map(|f| f.left).collect();
        assert!(worst(&got, &want[at..at + got.len()]) < 1e-6);
    }

    /// Music through the stream stage: a 44.1 kHz tone's images at 48 kHz
    /// against kira's Hermite reading the same take (what played before).
    #[test]
    fn streamed_images_sit_far_below_hermite() {
        use crate::resample::tests::{hermite, images, tone};
        for (from, to, tones) in [
            (44_100u32, 48_000u32, [1000.0, 5000.0, 10000.0, 16000.0]),
            (32_000, 48_000, [1000.0, 5000.0, 10000.0, 12000.0]),
            (48_000, 44_100, [1000.0, 5000.0, 10000.0, 16000.0]),
        ] {
            for f in tones {
                let src = tone(f, from, from as usize);
                let dec = Chunks {
                    frames: src.iter().map(|&v| Frame::new(v, v)).collect(),
                    rate: from,
                    at: 0,
                    chunk: 16_384 / 16 * 28,
                };
                let (out, _) = period(&mut Sinc::new(dec, to, false));
                let (sinc, gain) = images(&out, f, from, to);
                let (herm, _) = images(&hermite(&src, from, to), f, from, to);
                println!(
                    "stream {from} -> {to} tone {f} Hz: worst image sinc {sinc:.1} dB, \
                     hermite {herm:.1} dB; sinc gain {gain:.2} dB"
                );
                assert!(sinc < -80.0 && sinc < herm - 5.0, "{from} {f}: {sinc:.1}");
                assert!(gain.abs() < 0.05, "{from} {f}: {gain:.3} dB");
            }
        }
    }

    /// The streaming cost: one second of stereo music, 44.1 to 48 kHz
    /// (printed; release builds for real numbers).
    #[test]
    fn cost_per_second_of_stereo_music() {
        let (_, _, mut dec) = take(441_000, 44_100);
        dec.chunk = 16_384 / 16 * 28;
        let mut s = Sinc::new(dec, 48_000, true);
        let t0 = std::time::Instant::now();
        let (l, _) = period(&mut s);
        let ms = t0.elapsed().as_secs_f64() * 1e3 / 10.0;
        assert_eq!(l.len(), 480_000);
        println!("44.1 -> 48 kHz stereo stream: {ms:.2} ms per second of music");
    }

    /// Records what a track outputs.
    struct Capture(Arc<std::sync::Mutex<Vec<Frame>>>);

    impl kira::effect::Effect for Capture {
        fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &kira::info::Info) {
            self.0.lock().unwrap().extend_from_slice(input);
        }
    }

    impl kira::effect::EffectBuilder for Capture {
        type Handle = ();
        fn build(self) -> (Box<dyn kira::effect::Effect>, ()) {
            (Box::new(self), ())
        }
    }

    /// A looping stream played by kira itself (its decode thread, ring and
    /// interpolator) at the device rate: from the second pass on, every
    /// loop is the wrapped conversion, across the seam.
    #[test]
    fn kira_loops_the_converted_stream_without_a_seam() {
        use kira::backend::mock::{MockBackend, MockBackendSettings};
        use kira::sound::streaming::StreamingSoundData;
        let (from, to) = (44_100, 48_000);
        let (l, _, dec) = take(4_001, from);
        let want = resample(&l, from, to, true);
        let m = want.len();
        let mut mixer = kira::AudioManager::<MockBackend>::new(kira::AudioManagerSettings {
            backend_settings: MockBackendSettings { sample_rate: to },
            ..Default::default()
        })
        .unwrap();
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut track = mixer
            .add_sub_track(kira::track::TrackBuilder::new().with_effect(Capture(got.clone())))
            .unwrap();
        let data = StreamingSoundData::from_decoder(Sinc::new(dec, to, true)).loop_region(..);
        let _h = track.play(data).unwrap();
        // Let the decode thread run ahead of each block.
        while got.lock().unwrap().len() < 5 * m {
            std::thread::sleep(std::time::Duration::from_millis(1));
            mixer.backend_mut().on_start_processing();
            mixer.backend_mut().process();
        }
        let out: Vec<f32> = got.lock().unwrap().iter().map(|f| f.left).collect();
        // kira starts some blocks late: the take starts at the first sound.
        let lead = out.iter().position(|v| *v != 0.0).unwrap();
        for pass in 1..4 {
            let at = pass * m + lead;
            let e = worst(&out[at..at + m], &want);
            assert!(e < 1e-5, "pass {pass} (lead {lead}): worst {e}");
        }
    }
}
