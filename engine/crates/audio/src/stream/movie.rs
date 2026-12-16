//! A movie's sound track (OURS): decoded whole as before, then played as a
//! stream through the music's sinc stage ([`super::sinc`]), so a 48 kHz
//! clip on a 44.1 kHz device goes through the one resampler and not
//! kira's Hermite. Converting a 98 s clip at once held the game frame
//! about 0.3 s; the stream converts a chunk at a time on kira's decode
//! thread instead. It keeps the clip's length in time ([`out_len`]), so
//! the sound stays with the picture (measured in the tests below).
//! That holds while the decode thread keeps ahead: kira pauses a stream
//! whose buffer runs short, and each such stall would leave the sound
//! behind the picture for good. The tests never starve that thread.
//!
//! [`out_len`]: crate::resample::out_len

use kira::sound::static_sound::StaticSoundData;
use kira::sound::streaming::{Decoder, StreamingSoundData};
use kira::Frame;
use std::sync::Arc;

/// Source frames handed out per decode call.
const CHUNK: usize = 4096;

/// A decoded take read as a stream. A slice, which no movie track has, is
/// ignored: the whole take plays.
struct Held {
    frames: Arc<[Frame]>,
    rate: u32,
    at: usize,
}

impl Decoder for Held {
    type Error = std::io::Error;

    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn num_frames(&self) -> usize {
        self.frames.len()
    }

    fn decode(&mut self) -> Result<Vec<Frame>, Self::Error> {
        let end = (self.at + CHUNK).min(self.frames.len());
        let out = self.frames[self.at..end].to_vec();
        self.at = end;
        Ok(out)
    }

    fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
        self.at = index.min(self.frames.len());
        Ok(self.at)
    }
}

/// `sound` as a one-shot stream at `to` Hz (as it is when `to` is 0 or
/// its own rate).
pub(crate) fn data(
    sound: &StaticSoundData,
    to: u32,
    volume_db: f32,
) -> StreamingSoundData<std::io::Error> {
    let held = Held {
        frames: sound.frames.clone(),
        rate: sound.sample_rate,
        at: 0,
    };
    super::stream_data(held, to, volume_db, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resample::out_len;
    use crate::resample::tests::images;
    use kira::backend::mock::{MockBackend, MockBackendSettings};

    const FROM: u32 = 48_000;
    const TO: u32 = 44_100;
    /// The left channel's tone, Hz.
    const TONE: f64 = 10_000.0;
    /// The right channel's clicks: the first, the spacing, how many.
    const CLICK0: usize = 6_000;
    const CLICK_EVERY: usize = 12_000;
    const CLICKS: usize = 15;

    /// Four seconds of a 48 kHz movie track: a tone on the left, a short
    /// click every quarter second on the right.
    fn clip() -> StaticSoundData {
        let n = 4 * FROM as usize;
        let mut right = vec![0.0f32; n];
        for k in 0..CLICKS {
            let c = CLICK0 + k * CLICK_EVERY;
            for d in -3i32..=3 {
                let w = 0.5 + 0.5 * (std::f64::consts::PI * f64::from(d) / 4.0).cos();
                right[(c as i64 + i64::from(d)) as usize] = (0.5 * w) as f32;
            }
        }
        let frames = (0..n)
            .map(|i| {
                let ph = 2.0 * std::f64::consts::PI * TONE * i as f64 / f64::from(FROM);
                Frame::new((0.5 * ph.cos()) as f32, right[i])
            })
            .collect();
        StaticSoundData {
            sample_rate: FROM,
            frames,
            settings: Default::default(),
            slice: None,
        }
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

    /// `frames` of what kira plays of `data` on a `TO` Hz device.
    fn play<D>(data: D, frames: usize) -> Vec<Frame>
    where
        D: kira::sound::SoundData,
        D::Error: std::fmt::Debug,
    {
        let mut mixer = kira::AudioManager::<MockBackend>::new(kira::AudioManagerSettings {
            backend_settings: MockBackendSettings { sample_rate: TO },
            internal_buffer_size: 512,
            ..Default::default()
        })
        .unwrap();
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut track = mixer
            .add_sub_track(kira::track::TrackBuilder::new().with_effect(Capture(got.clone())))
            .unwrap();
        let _h = track.play(data).unwrap();
        // Let the decode thread run well ahead of each block (a debug
        // build converts far slower than real time would need).
        while got.lock().unwrap().len() < frames {
            std::thread::sleep(std::time::Duration::from_millis(4));
            mixer.backend_mut().on_start_processing();
            mixer.backend_mut().process();
        }
        let out = got.lock().unwrap().clone();
        out
    }

    /// Images of the tone (dB re the tone), and each click's offset in
    /// output frames from where its source time falls, after the lead.
    fn measure(out: &[Frame]) -> (usize, f64, Vec<f64>) {
        let m = out_len(4 * FROM as usize, FROM, TO);
        let lead = out.iter().position(|f| f.left != 0.0).expect("sound");
        let left: Vec<f32> = out[lead..lead + m].iter().map(|f| f.left).collect();
        let (image, _) = images(&left, TONE, FROM, TO);
        let offsets = (0..CLICKS)
            .map(|k| {
                let at = (CLICK0 + k * CLICK_EVERY) as f64 * f64::from(TO) / f64::from(FROM);
                let e = lead as f64 + at;
                let lo = e as usize - 40;
                let peak = (lo..lo + 80)
                    .max_by(|&a, &b| out[a].right.total_cmp(&out[b].right))
                    .unwrap();
                peak as f64 - e
            })
            .collect();
        (lead, image, offsets)
    }

    /// The movie path on a 44.1 kHz device against what played before (the
    /// 48 kHz take read by kira's Hermite): the tone's images, the clicks'
    /// timing over the clip, and the clip's length.
    #[test]
    fn movie_sound_converts_with_the_sinc_and_keeps_time() {
        let clip = clip();
        let m = out_len(clip.frames.len(), FROM, TO);
        let want = m + 8_192;
        let sinc = play(data(&clip, TO, 0.0), want);
        let herm = play(clip.clone(), want);
        let (lead, s_img, s_off) = measure(&sinc);
        let (h_lead, h_img, h_off) = measure(&herm);
        let spread = |o: &[f64]| {
            let (lo, hi) = o
                .iter()
                .fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
            hi - lo
        };
        println!(
            "movie 48000 -> 44100, {TONE} Hz tone: worst image sinc {s_img:.1} dB, \
             hermite {h_img:.1} dB; click offsets sinc {:.2}..{:.2} (spread {:.2}), \
             hermite spread {:.2} frames; start sinc {lead}, hermite {h_lead} frames",
            s_off.iter().cloned().fold(f64::MAX, f64::min),
            s_off.iter().cloned().fold(f64::MIN, f64::max),
            spread(&s_off),
            spread(&h_off),
        );
        assert!(
            s_img < -80.0 && s_img < h_img - 20.0,
            "{s_img:.1} vs {h_img:.1}"
        );
        // Every click lands within a frame of its time, first to last: no
        // drift over the clip.
        assert!(s_off.iter().all(|o| o.abs() <= 1.0), "{s_off:?}");
        assert!(spread(&s_off) <= 1.0, "{s_off:?}");
        // The clip ends where its length in time says, then is silent.
        let tail = &sinc[lead + m - 100..lead + m];
        assert!(tail.iter().any(|f| f.left.abs() > 0.1));
        assert!(sinc[lead + m + 4..].iter().all(|f| *f == Frame::ZERO));
    }

    /// At the clip's own rate (or with no device rate) nothing converts.
    #[test]
    fn a_track_at_the_device_rate_plays_as_it_is() {
        let clip = clip();
        let mut held = Held {
            frames: clip.frames.clone(),
            rate: FROM,
            at: 0,
        };
        assert_eq!(held.num_frames(), clip.frames.len());
        assert_eq!(held.decode().unwrap().len(), CHUNK);
        assert_eq!(held.seek(10).unwrap(), 10);
        assert_eq!(held.decode().unwrap()[0], clip.frames[10]);
        assert!(!super::super::sinc::converts(FROM, FROM));
        assert!(!super::super::sinc::converts(FROM, 0));
        assert!(super::super::sinc::converts(FROM, TO));
    }
}
