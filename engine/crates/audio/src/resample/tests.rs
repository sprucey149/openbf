//! Resampler accuracy: images, passband, constants and loop seams, against
//! kira's own Hermite path for the same conversion.

use super::*;

pub(crate) fn tone(f: f64, rate: u32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 * (2.0 * std::f64::consts::PI * f * i as f64 / f64::from(rate)).sin()) as f32)
        .collect()
}

/// kira 0.10's 4-point Hermite (`kira::interpolate_frame`, the x-form of
/// Niemitalo's paper) reading `src` at `from` Hz for a `to` Hz output: what
/// the mixer does today when a take's rate is not the device's.
pub(crate) fn hermite(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    let at = |k: i64| -> f32 {
        if k < 0 || k as usize >= src.len() {
            0.0
        } else {
            src[k as usize]
        }
    };
    let m = out_len(src.len(), from, to);
    let step = f64::from(from) / f64::from(to);
    (0..m)
        .map(|j| {
            let t = j as f64 * step;
            let k = t.floor() as i64;
            let x = (t - k as f64) as f32;
            let (p, c, n1, n2) = (at(k - 1), at(k), at(k + 1), at(k + 2));
            let c1 = (n1 - p) * 0.5;
            let c2 = p - c * 2.5 + n1 * 2.0 - n2 * 0.5;
            let c3 = (n2 - p) * 0.5 + (c - n1) * 1.5;
            ((c3 * x + c2) * x + c1) * x + c
        })
        .collect()
}

/// Level in dB (re full scale of a 1.0 sine) of frequency `f` in `x` at
/// `rate`, through a Blackman-Harris window over the middle of `x`.
pub(crate) fn level_db(x: &[f32], rate: u32, f: f64) -> f64 {
    let x = &x[x.len() / 4..x.len() * 3 / 4];
    let n = x.len() as f64;
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for (i, &v) in x.iter().enumerate() {
        let a = 2.0 * std::f64::consts::PI * i as f64 / (n - 1.0);
        let w = 0.35875 - 0.48829 * a.cos() + 0.14128 * (2.0 * a).cos() - 0.01168 * (3.0 * a).cos();
        let ph = 2.0 * std::f64::consts::PI * f * i as f64 / f64::from(rate);
        re += f64::from(v) * w * ph.cos();
        im += f64::from(v) * w * ph.sin();
        wsum += w;
    }
    20.0 * ((2.0 * (re * re + im * im).sqrt() / wsum).max(1e-12)).log10()
}

/// The worst image of a tone `f` (from `from` Hz to `to` Hz) relative to
/// the tone, in dB, and the tone's own gain in dB.
pub(crate) fn images(out: &[f32], f: f64, from: u32, to: u32) -> (f64, f64) {
    let tone_db = level_db(out, to, f);
    let mut worst = -300.0f64;
    for k in 1..8 {
        for img in [
            k as f64 * f64::from(from) - f,
            k as f64 * f64::from(from) + f,
        ] {
            // An image above the output's Nyquist folds back.
            let ny = f64::from(to) / 2.0;
            let mut g = img % f64::from(to);
            if g > ny {
                g = f64::from(to) - g;
            }
            if (g - f).abs() < 50.0 || g < 20.0 {
                continue;
            }
            worst = worst.max(level_db(out, to, g) - tone_db);
        }
    }
    (worst, tone_db - level_db(&tone(f, to, 1000), to, f))
}

#[test]
fn sinc_images_sit_far_below_hermite_going_up() {
    for (from, tones) in [
        (16_000u32, [1000.0, 3000.0, 5000.0, 6000.0]),
        (22_050, [1000.0, 4000.0, 7000.0, 8500.0]),
        (44_100, [1000.0, 5000.0, 10000.0, 16000.0]),
    ] {
        for f in tones {
            let src = tone(f, from, from as usize);
            let (sinc, gain) = images(&resample(&src, from, 48_000, false), f, from, 48_000);
            let (herm, hgain) = images(&hermite(&src, from, 48_000), f, from, 48_000);
            println!(
                "{from} -> 48000 tone {f} Hz: worst image sinc {sinc:.1} dB, hermite {herm:.1} dB; \
                 gain sinc {gain:.2} dB, hermite {hgain:.2} dB"
            );
            assert!(sinc < -80.0, "{from} {f}: sinc image {sinc:.1} dB");
            assert!(
                sinc < herm.min(-60.0) - 5.0,
                "{from} {f}: {sinc:.1} vs {herm:.1}"
            );
            assert!(gain.abs() < 0.05, "{from} {f}: passband {gain:.3} dB");
        }
    }
}

#[test]
fn the_passband_holds_to_forty_percent_of_the_source_rate() {
    for from in [16_000u32, 22_050] {
        let f = 0.4 * f64::from(from);
        let out = resample(&tone(f, from, from as usize), from, 48_000, false);
        let (_, gain) = images(&out, f, from, 48_000);
        println!("{from}: gain at {f} Hz {gain:.3} dB");
        assert!(gain.abs() < 0.1, "{from}: {gain:.3} dB");
    }
}

#[test]
fn going_down_a_tone_past_the_new_nyquist_is_removed() {
    // 48 kHz to a 44.1 kHz device: 23 kHz would alias to 21.1 kHz.
    let src = tone(23_000.0, 48_000, 48_000);
    let out = resample(&src, 48_000, 44_100, false);
    let alias = level_db(&out, 44_100, 21_100.0) - level_db(&src, 48_000, 23_000.0);
    let herm = level_db(&hermite(&src, 48_000, 44_100), 44_100, 21_100.0)
        - level_db(&src, 48_000, 23_000.0);
    println!("48000 -> 44100, 23 kHz alias: sinc {alias:.1} dB, hermite {herm:.1} dB");
    // 23 kHz is 2.3 kHz into the stop band of a 44.1 kHz output's filter.
    assert!(alias < -55.0 && alias < herm - 40.0, "{alias:.1}");
}

#[test]
fn a_constant_passes_at_its_level_and_silence_stays_silent() {
    let out = resample(&[0.25; 4000], 16_000, 48_000, true);
    assert!(out.iter().all(|v| (v - 0.25).abs() < 1e-6));
    assert!(resample(&[0.0; 4000], 22_050, 48_000, false)
        .iter()
        .all(|v| *v == 0.0));
    assert_eq!(out_len(4000, 16_000, 48_000), 12_000);
    assert_eq!(out_len(22_050, 22_050, 48_000), 48_000);
    assert_eq!(resample(&[0.5; 10], 48_000, 48_000, false), vec![0.5; 10]);
}

#[test]
fn a_loop_redone_at_its_edges_is_the_wrapped_conversion() {
    for (from, n) in [(16_000u32, 4_000usize), (22_050, 3_001), (16_000, 20)] {
        // Noise, so the seam carries every frequency.
        let mut s = 0x1234_5678u32;
        let src: Vec<f32> = (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / 16_777_216.0 - 0.5
            })
            .collect();
        let mut one_shot = resample(&src, from, 48_000, false);
        let wrapped = resample(&src, from, 48_000, true);
        let w = Wrap::keep(&[&src], from, 48_000);
        w.looped(0, &mut one_shot);
        let err = one_shot
            .iter()
            .zip(&wrapped)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(err < 1e-6, "{from} {n}: {err}");
    }
}

#[test]
fn a_periodic_tone_loops_without_a_seam() {
    // 50 cycles of 400 Hz in 2000 frames at 16 kHz: the loop's last output
    // runs into its first as the tone does.
    let src = tone(400.0, 16_000, 2000);
    let out = resample(&src, 16_000, 48_000, true);
    let ideal = tone(400.0, 48_000, 6000);
    let err = out
        .iter()
        .zip(&ideal)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    println!("looped 400 Hz tone, worst error {err:e}");
    assert!(err < 1e-4, "{err}");
}

/// The load cost: one second of a 16 kHz take to 48 kHz.
#[test]
fn conversion_cost_per_second_of_sound() {
    let src = tone(1000.0, 16_000, 16_000);
    let t0 = std::time::Instant::now();
    let reps = 20;
    for _ in 0..reps {
        std::hint::black_box(resample(&src, 16_000, 48_000, false));
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(reps);
    println!("16 kHz -> 48 kHz: {ms:.2} ms per second of mono sound (this build's profile)");
}

#[test]
fn wav_takes_convert_at_load_and_ogg_takes_at_first_play() {
    use std::path::Path;
    assert!(converts(Path::new("bf2_kam1/sounds/4f0d3e52/1.wav")));
    assert!(!converts(Path::new("common_bf2/vo/a.ogg")));
    assert!(!converts(Path::new("common_bf2/vo/A.OGG")));
    assert!(converts(Path::new("no_extension")));
}
