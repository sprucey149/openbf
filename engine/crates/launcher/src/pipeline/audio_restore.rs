//! Native Rust PCM restoration worker for the pack bake.
//!
//! Serves the same protocol as `scripts/restore_audio.py` so `bake` can invoke
//! `openbf-launcher --audio-restore-worker <dialogue|effects|music>` without
//! spawning Python per sound bank or voice encoder thread. Dialogue and
//! effects match the script. Music runs its filter chain here in Rust instead
//! of FFmpeg, so it is close to the script but not bit-identical (about
//! -80 dB RMS difference on real music).
//!
//! Wire protocol (identical to `scripts/restore_audio.py`):
//! Each request is `<u32 le sample_rate><u32 le byte_len><s16le PCM>`.
//! Each reply is `<byte_len bytes of s16le PCM>`. Clean EOF ends the worker.

use anyhow::{bail, Context, Result};
use std::f64::consts::TAU;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::process::{Command, Stdio};

const FULL_SCALE: f64 = 32768.0;

#[derive(Clone, Copy, Debug)]
struct Profile {
    channels: usize,
    rumble_hz: f64,
    body_hz: f64,
    body_db: f64,
    presence_db: f64,
}

fn profile_for(kind: &str) -> Result<Profile> {
    // Deliberate presentation choices (mirrors scripts/restore_audio.py PROFILES).
    match kind {
        "dialogue" => Ok(Profile {
            channels: 1,
            rumble_hz: 65.0,
            body_hz: 210.0,
            body_db: 1.6,
            presence_db: 1.4,
        }),
        "effects" => Ok(Profile {
            channels: 1,
            rumble_hz: 28.0,
            body_hz: 160.0,
            body_db: 0.9,
            presence_db: 0.9,
        }),
        "music" => Ok(Profile {
            channels: 2,
            rumble_hz: 16.0,
            body_hz: 145.0,
            body_db: 0.35,
            presence_db: 0.25,
        }),
        other => bail!("unknown audio restoration profile: {other}"),
    }
}

fn decode_s16le(bytes: &[u8]) -> Vec<f64> {
    bytes
        .as_chunks::<2>().0.iter()
        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f64)
        .collect()
}

fn decode_f32le(bytes: &[u8]) -> Vec<f64> {
    bytes
        .as_chunks::<4>().0.iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64)
        .collect()
}

fn round_s16(v: f64) -> i16 {
    v.round_ties_even().clamp(i16::MIN as f64, i16::MAX as f64) as i16
}

fn window_powers(samples: &[f64], size: usize) -> Vec<f64> {
    samples
        .chunks(size)
        .map(|w| w.iter().map(|&s| s * s).sum::<f64>() / (w.len() as f64))
        .collect()
}

fn noise_floor(samples: &[f64], powers: &[f64], window: usize) -> Option<f64> {
    let peak = powers.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let fs2 = FULL_SCALE * FULL_SCALE;
    if peak < fs2 * 10f64.powf(-3.0) {
        return None;
    }
    let floor_min = fs2 * 10f64.powf(-6.8);
    let floor_max = (peak * 10f64.powf(-2.2)).min(fs2 * 10f64.powf(-3.7));
    if powers.len() < 6 {
        return None;
    }
    for start in 2..(powers.len() - 3) {
        let candidate = &powers[start..start + 3];
        let lowest = candidate.iter().copied().fold(f64::INFINITY, f64::min);
        let highest = candidate.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if !(floor_min <= lowest && highest <= floor_max) || highest > 1.65 * lowest {
            continue;
        }
        let s0 = start * window;
        let s1 = ((start + 3) * window).min(samples.len());
        let chunk = &samples[s0..s1];
        let diff: f64 = chunk
            .windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                d * d
            })
            .sum();
        if diff >= 0.16 * (chunk.len() as f64) * highest {
            let avg = candidate.iter().sum::<f64>() / (candidate.len() as f64 * fs2);
            return Some(10.0 * avg.log10());
        }
    }
    None
}

fn ffmpeg_filter(
    pcm: &[u8],
    rate: u32,
    channels: usize,
    filters: &str,
    ffmpeg: &str,
    output_format: &str,
) -> Result<Vec<u8>> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-filter_threads",
        "1",
        "-f",
        "s16le",
        "-ar",
        &rate.to_string(),
        "-ac",
        &channels.to_string(),
        "-i",
        "pipe:0",
        "-af",
        filters,
        "-f",
        output_format,
        "pipe:1",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    super::hide_console(&mut cmd);

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawning {ffmpeg} for audio restoration"))?;
    let mut child_in = child.stdin.take().context("ffmpeg stdin unavailable")?;
    let mut child_out = child.stdout.take().context("ffmpeg stdout unavailable")?;
    let mut child_err = child.stderr.take().context("ffmpeg stderr unavailable")?;

    let input = pcm.to_vec();
    let writer = std::thread::spawn(move || -> io::Result<()> {
        child_in.write_all(&input)?;
        child_in.flush()?;
        drop(child_in);
        Ok(())
    });
    let err_reader = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        let _ = child_err.read_to_end(&mut buf);
        buf
    });

    let mut stdout = Vec::new();
    child_out
        .read_to_end(&mut stdout)
        .context("reading ffmpeg audio filter stdout")?;
    let write_res = writer
        .join()
        .map_err(|_| anyhow::anyhow!("ffmpeg writer panicked"))?;
    let stderr = err_reader.join().unwrap_or_default();
    let status = child.wait().context("waiting for ffmpeg audio filter")?;

    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        if detail.is_empty() {
            bail!("FFmpeg audio filter failed: {status}");
        } else {
            bail!("FFmpeg audio filter failed: {detail}");
        }
    }
    if let Err(e) = write_res {
        if e.kind() != io::ErrorKind::BrokenPipe {
            return Err(e).context("writing PCM to ffmpeg");
        }
    }

    let expected = pcm.len() * if output_format == "f32le" { 2 } else { 1 };
    if stdout.len() != expected {
        bail!(
            "FFmpeg audio filter changed the sample count (expected {expected}, got {})",
            stdout.len()
        );
    }
    Ok(stdout)
}

fn denoise(pcm: &[u8], rate: u32, floor: f64, ffmpeg: &str) -> Result<Vec<f64>> {
    let delay = 2 * (rate / 80);
    let filters =
        format!("apad=pad_len={delay},afftdn=nr=6:nf={floor:.2}:gs=5,atrim=start_sample={delay}");
    let out = ffmpeg_filter(pcm, rate, 1, &filters, ffmpeg, "f32le")?;
    Ok(decode_f32le(&out))
}

fn shape_tone(samples: &[f64], rate: u32, profile: Profile) -> Vec<f64> {
    let rate_f = rate as f64;
    let coeff = |hz: f64| -((-TAU * hz / rate_f).exp_m1());
    let ac = coeff(profile.rumble_hz);
    let ab = coeff(profile.body_hz);
    let al = coeff(850.0_f64.min(rate_f * 0.16));
    let ah = coeff(2850.0_f64.min(rate_f * 0.38));
    let body_gain = 10f64.powf(profile.body_db / 20.0) - 1.0;
    let presence_gain = 10f64.powf(profile.presence_db / 20.0) - 1.0;

    let mut output = vec![0.0_f64; samples.len()];
    for ch in 0..profile.channels {
        let mut rumble = samples[ch];
        let mut body = samples[ch];
        let mut low = samples[ch];
        let mut high = samples[ch];
        let mut i = ch;
        while i < samples.len() {
            let current = samples[i];
            rumble += ac * (current - rumble);
            body += ab * (current - body);
            low += al * (current - low);
            high += ah * (current - high);
            output[i] =
                current - rumble + body_gain * (body - rumble) + presence_gain * (high - low);
            i += profile.channels;
        }
    }
    output
}

fn music_edge(
    original_pcm: &[u8],
    restored_pcm: &[u8],
    channels: usize,
    frames: usize,
    reverse: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(original_pcm.len());
    for (i, (oc, rc)) in original_pcm
        .as_chunks::<2>().0.iter()
        .zip(restored_pcm.as_chunks::<2>().0)
        .enumerate()
    {
        let old = i16::from_le_bytes([oc[0], oc[1]]) as f64;
        let new = i16::from_le_bytes([rc[0], rc[1]]) as f64;
        let frame = i / channels;
        let num = if reverse { frames - 1 - frame } else { frame };
        let blend = (num as f64) / (frames as f64);
        out.extend_from_slice(&round_s16(old + blend * (new - old)).to_le_bytes());
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    // 2-pole RBJ highpass matching FFmpeg highpass default (width_type=q, width=0.707).
    fn highpass(freq: f64, rate: f64) -> Self {
        let w0 = TAU * freq / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * 0.707);
        let b0 = (1.0 + cos_w0) * 0.5;
        let b1 = -(1.0 + cos_w0);
        let b2 = b0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    // RBJ low-shelf matching FFmpeg bass default (width=0.5, S=1.0 slope).
    fn lowshelf_bass(freq: f64, gain_db: f64, rate: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = TAU * freq / rate;
        let cos_w0 = w0.cos();
        let beta = (2.0 * a).sqrt() * w0.sin();
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + beta);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - beta);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + beta;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - beta;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    // 2-pole RBJ peaking EQ matching FFmpeg equalizer=f=...:t=q:w=q:g=gain_db.
    fn peaking_eq(freq: f64, q: f64, gain_db: f64, rate: f64) -> Self {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = TAU * freq / rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    #[inline]
    fn step(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

// Lookahead stereo peak limiter matching alimiter=limit=0.99996:level=0:latency=1
// (5 ms attack lookahead, 50 ms linear release, delay compensated).
fn apply_lookahead_limiter(frames: &mut [[f64; 2]], rate: u32, limit: f64) {
    let attack_len = ((0.005 * (rate as f64)).round() as usize).max(1);
    let release_len = ((0.050 * (rate as f64)).round() as usize).max(1);
    let mut delay = vec![[0.0_f64; 2]; attack_len];
    let mut peaks = vec![0.0_f64; attack_len];
    let mut pos = 0usize;
    let mut att = 1.0_f64;
    let mut delta = 0.0_f64;
    let mut attack_left = 0usize;
    let total = frames.len();

    for i in 0..(total + attack_len) {
        let incoming = if i < total { frames[i] } else { [0.0, 0.0] };
        let in_peak = incoming[0].abs().max(incoming[1].abs());
        let delayed = delay[pos];

        // Emit delayed sample with current attenuation before stepping for incoming.
        if i >= attack_len {
            let out_idx = i - attack_len;
            frames[out_idx] = [
                (delayed[0] * att).clamp(-limit, limit),
                (delayed[1] * att).clamp(-limit, limit),
            ];
        }

        delay[pos] = incoming;
        peaks[pos] = in_peak;
        pos = (pos + 1) % attack_len;

        // Check if the newly entered sample demands a steeper downward ramp.
        if in_peak > limit {
            let needed = (limit / in_peak - att) / (attack_len as f64);
            if needed < delta || (attack_left == 0 && needed < 0.0) {
                delta = needed;
                attack_left = attack_len;
            }
        }

        // When a downward ramp finishes at its target peak, scan the lookahead
        // window for any remaining peak that still needs attenuation; otherwise
        // start a linear release back to unity over release_len samples.
        if attack_left == 0 && att < 1.0 && delta <= 0.0 {
            let mut steepest = 0.0_f64;
            let mut steepest_dist = 0usize;
            for ahead in 0..attack_len {
                let p = peaks[(pos + ahead) % attack_len];
                if p > limit {
                    let dist = ahead + 1;
                    let slope = (limit / p - att) / (dist as f64);
                    if slope < steepest {
                        steepest = slope;
                        steepest_dist = dist;
                    }
                }
            }
            if steepest_dist > 0 {
                delta = steepest;
                attack_left = steepest_dist;
            } else {
                delta = (1.0 - att) / (release_len as f64);
            }
        } else if delta > 0.0 && in_peak > limit {
            // While releasing, ensure we still dip for an incoming peak if needed.
            let target_at_exit = att + delta * (attack_len as f64);
            if target_at_exit * in_peak > limit {
                delta = (limit / in_peak - att) / (attack_len as f64);
                attack_left = attack_len;
            }
        }

        att += delta;
        if attack_left > 0 {
            attack_left -= 1;
            if attack_left == 0 {
                delta = 0.0;
            }
        }
        if att >= 1.0 {
            att = 1.0;
            delta = 0.0;
        }
    }
}

fn filter_music_rust(pcm: &[u8], rate: u32, profile: Profile) -> Vec<u8> {
    let rate_f = rate as f64;
    let presence = 2600_u32.min(rate / 3) as f64;
    let mut hp = [
        Biquad::highpass(profile.rumble_hz, rate_f),
        Biquad::highpass(profile.rumble_hz, rate_f),
    ];
    let mut bass = [
        Biquad::lowshelf_bass(profile.body_hz, profile.body_db, rate_f),
        Biquad::lowshelf_bass(profile.body_hz, profile.body_db, rate_f),
    ];
    let mut eq = [
        Biquad::peaking_eq(presence, 1.1, profile.presence_db, rate_f),
        Biquad::peaking_eq(presence, 1.1, profile.presence_db, rate_f),
    ];
    let vol_gain = 10f64.powf(-0.25 / 20.0);

    let frame_count = pcm.len() / 4;
    let mut stereo = Vec::with_capacity(frame_count);
    for chunk in pcm.as_chunks::<4>().0 {
        let l0 = (i16::from_le_bytes([chunk[0], chunk[1]]) as f64) / FULL_SCALE;
        let r0 = (i16::from_le_bytes([chunk[2], chunk[3]]) as f64) / FULL_SCALE;
        let l1 = eq[0].step(bass[0].step(hp[0].step(l0))) * vol_gain;
        let r1 = eq[1].step(bass[1].step(hp[1].step(r0))) * vol_gain;
        stereo.push([l1, r1]);
    }

    apply_lookahead_limiter(&mut stereo, rate, 0.99996);

    let mut out = Vec::with_capacity(pcm.len());
    for [l, r] in stereo {
        out.extend_from_slice(&round_s16(l * FULL_SCALE).to_le_bytes());
        out.extend_from_slice(&round_s16(r * FULL_SCALE).to_le_bytes());
    }
    out
}

fn restore_music(
    pcm: &[u8],
    rate: u32,
    frames: usize,
    profile: Profile,
) -> Result<Vec<u8>> {
    let result = filter_music_rust(pcm, rate, profile);
    let edge = 1usize.max(((rate as usize) / 120).min(frames / 4));
    let size = edge * 2 * profile.channels;
    let prefix = music_edge(&pcm[..size], &result[..size], profile.channels, edge, false);
    let suffix = music_edge(
        &pcm[pcm.len() - size..],
        &result[result.len() - size..],
        profile.channels,
        edge,
        true,
    );
    let mut out = Vec::with_capacity(result.len());
    out.extend_from_slice(&prefix);
    out.extend_from_slice(&result[size..result.len() - size]);
    out.extend_from_slice(&suffix);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn tone(
    pcm: &[u8],
    original: &[f64],
    rate: u32,
    kind: &str,
    profile: Profile,
    powers: &[f64],
    window: usize,
    ffmpeg: &str,
) -> Result<Vec<f64>> {
    let floor = if kind == "dialogue" && rate >= 8000 {
        noise_floor(original, powers, window)
    } else {
        None
    };
    let Some(floor) = floor else {
        return Ok(shape_tone(original, rate, profile));
    };

    let mut filtered = denoise(pcm, rate, floor, ffmpeg)?;
    let floor_power = FULL_SCALE * FULL_SCALE * 10f64.powf(floor / 10.0);
    let wet: Vec<f64> = powers
        .iter()
        .map(|&power| 1.0_f64.min(32.0 * floor_power / power.max(floor_power)))
        .collect();
    let mut at = 0usize;
    for i in 0..filtered.len() {
        if (at + 1) * window <= i && at + 1 < wet.len() {
            at += 1;
        }
        let left = wet[at.saturating_sub(1)];
        let amount = left + (wet[at] - left) * (((i - at * window) as f64) / (window as f64));
        let original_sample = original[i];
        filtered[i] = original_sample + amount * (filtered[i] * FULL_SCALE - original_sample);
    }
    Ok(shape_tone(&filtered, rate, profile))
}

/// Restore one interleaved s16le PCM take, preserving sample rate and length.
pub fn process_pcm(pcm: &[u8], rate: u32, kind: &str, ffmpeg: &str) -> Result<Vec<u8>> {
    let profile = profile_for(kind)?;
    let frame_bytes = 2 * profile.channels;
    if rate == 0 || !pcm.len().is_multiple_of(frame_bytes) {
        bail!("Invalid {kind} PCM: {rate} Hz, {} bytes", pcm.len());
    }
    let frames = pcm.len() / frame_bytes;
    if frames < (rate as usize) / 35 {
        return Ok(pcm.to_vec());
    }
    if kind == "music" {
        if frames < 4 {
            return Ok(pcm.to_vec());
        }
        return restore_music(pcm, rate, frames, profile);
    }

    let original = decode_s16le(pcm);
    let window = 1usize.max((rate as usize) / 20) * profile.channels;
    let powers = window_powers(&original, window);
    let peak_power = powers.iter().copied().fold(0.0_f64, f64::max);
    if peak_power <= 1.0 {
        return Ok(pcm.to_vec());
    }
    let restored = tone(pcm, &original, rate, kind, profile, &powers, window, ffmpeg)?;

    let restored_power = window_powers(&restored, window);
    let mut input_power = 0.0_f64;
    let mut output_power = 0.0_f64;
    for (idx, &p) in powers.iter().enumerate() {
        if p >= peak_power * 0.01 {
            input_power += p;
            output_power += restored_power[idx];
        }
    }
    let peak = restored.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
    if output_power <= 0.0 || !output_power.is_finite() || !peak.is_finite() || peak <= 0.0 {
        return Ok(pcm.to_vec());
    }
    let gain = (input_power / output_power)
        .sqrt()
        .min((FULL_SCALE - 1.0) / peak);

    let edge = 1usize.max(((rate as usize) / 120).min(frames / 4));
    let mut out = Vec::with_capacity(pcm.len());
    for (idx, (&old, &new)) in original.iter().zip(restored.iter()).enumerate() {
        let frame = idx / profile.channels;
        let dist = frame.min(frames - 1 - frame).min(edge);
        let blend = (dist as f64) / (edge as f64);
        out.extend_from_slice(&round_s16(old + blend * (gain * new - old)).to_le_bytes());
    }
    Ok(out)
}

/// Run the stdin/stdout binary worker loop for `bake`.
pub fn run_worker(kind: &str) -> Result<()> {
    let _ = profile_for(kind)?;
    let paths = crate::paths::LauncherPaths::discover();
    let ffmpeg = paths
        .ffmpeg_bin()
        .or_else(|| paths.ensure_embedded_ffmpeg().ok().flatten())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "ffmpeg".to_string());
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());

    let mut header = [0u8; 8];
    loop {
        let mut got = 0usize;
        while got < 8 {
            let n = reader.read(&mut header[got..])?;
            if n == 0 {
                if got == 0 {
                    writer.flush()?;
                    return Ok(());
                }
                bail!("Truncated audio request header");
            }
            got += n;
        }
        let rate = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let mut pcm = vec![0u8; size];
        reader
            .read_exact(&mut pcm)
            .context("Truncated audio request payload")?;
        let restored = process_pcm(&pcm, rate, kind, &ffmpeg)?;
        writer.write_all(&restored)?;
        writer.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_silent_buffers_pass_through_unchanged() {
        let short = vec![0u8; 100];
        assert_eq!(
            process_pcm(&short, 22050, "effects", "ffmpeg").unwrap(),
            short
        );
        let silent = vec![0u8; 22050 * 2];
        assert_eq!(
            process_pcm(&silent, 22050, "dialogue", "ffmpeg").unwrap(),
            silent
        );
    }

    #[test]
    fn effects_tone_shaping_preserves_length_and_boundary_samples() {
        let rate = 22050u32;
        let frames = 4410usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = (10000.0 * (TAU * 440.0 * (i as f64) / (rate as f64)).sin()) as i16;
            pcm.extend_from_slice(&s.to_le_bytes());
        }
        let out = process_pcm(&pcm, rate, "effects", "ffmpeg").unwrap();
        assert_eq!(out.len(), pcm.len());
        // Edge taper keeps first and last frames identical to original.
        assert_eq!(&out[..2], &pcm[..2]);
        assert_eq!(&out[out.len() - 2..], &pcm[pcm.len() - 2..]);
    }

    fn music_ffmpeg_reference(pcm: &[u8], rate: u32, profile: Profile) -> Option<Vec<u8>> {
        let presence = 2600_u32.min(rate / 3);
        let filters = format!(
            "highpass=f={},bass=f={}:g={},equalizer=f={}:t=q:w=1.1:g={},volume=-0.25dB,alimiter=limit=0.99996:level=0:latency=1",
            profile.rumble_hz, profile.body_hz, profile.body_db, presence, profile.presence_db
        );
        match ffmpeg_filter(pcm, rate, profile.channels, &filters, "ffmpeg", "s16le") {
            Ok(out) => Some(out),
            Err(err) => {
                // Skip when ffmpeg is not installed (the message differs by OS).
                let missing = err.chain().any(|c| {
                    c.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                        || c.to_string().contains("No such file or directory")
                        || c.to_string().contains("program not found")
                });
                if missing {
                    None
                } else {
                    panic!("ffmpeg reference failed: {err:#}");
                }
            }
        }
    }

    fn diff_stats_s16(a: &[u8], b: &[u8]) -> (i32, f64) {
        assert_eq!(a.len(), b.len());
        let mut max_diff = 0i32;
        let mut sum_sq = 0.0_f64;
        let count = a.len() / 2;
        for (ca, cb) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0) {
            let sa = i16::from_le_bytes([ca[0], ca[1]]) as i32;
            let sb = i16::from_le_bytes([cb[0], cb[1]]) as i32;
            let d = (sa - sb).abs();
            if d > max_diff {
                max_diff = d;
            }
            let df = (sa - sb) as f64 / FULL_SCALE;
            sum_sq += df * df;
        }
        let rms = (sum_sq / (count.max(1) as f64)).sqrt();
        let rms_db = if rms > 0.0 {
            20.0 * rms.log10()
        } else {
            f64::NEG_INFINITY
        };
        (max_diff, rms_db)
    }

    #[test]
    fn music_rust_filters_match_ffmpeg_on_synthetic_and_limited_signals() {
        let profile = profile_for("music").unwrap();
        for rate in [44_100u32, 48_000u32] {
            let frames = rate as usize;
            let mut pcm = Vec::with_capacity(frames * 4);
            for i in 0..frames {
                let t = (i as f64) / (rate as f64);
                // Normal broadband mix + loud bass burst in the middle to trigger the limiter.
                let burst = if i > frames / 3 && i < frames / 3 + 2000 {
                    32760.0 * (TAU * 90.0 * t).sin()
                } else {
                    0.0
                };
                let l = 12000.0 * (TAU * 80.0 * t).sin()
                    + 6000.0 * (TAU * 2600.0 * t).sin()
                    + 2000.0 * (TAU * 12.0 * t).sin()
                    + burst;
                let r = 11000.0 * (TAU * 145.0 * t).cos()
                    + 5000.0 * (TAU * 1200.0 * t).sin()
                    + burst * 0.9;
                pcm.extend_from_slice(&round_s16(l).to_le_bytes());
                pcm.extend_from_slice(&round_s16(r).to_le_bytes());
            }
            let Some(ref_out) = music_ffmpeg_reference(&pcm, rate, profile) else {
                eprintln!("SKIP: ffmpeg unavailable");
                return;
            };
            let rust_out = filter_music_rust(&pcm, rate, profile);
            let (max_diff, rms_db) = diff_stats_s16(&rust_out, &ref_out);
            eprintln!("synthetic music {rate} Hz: max_sample_diff={max_diff}, rms_diff={rms_db:.2} dB");
            assert!(
                rms_db < -60.0,
                "synthetic music {rate} Hz rms_diff {rms_db:.2} dB >= -60 dB (max_diff={max_diff})"
            );
        }
    }

    #[test]
    fn music_rust_filters_match_ffmpeg_on_real_music_when_env_set() {
        let Ok(root) = std::env::var("OPENBF_REAL_FLAC_DIR") else {
            return;
        };
        let profile = profile_for("music").unwrap();
        let mut files = Vec::new();
        fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    collect(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("flac") {
                    out.push(p);
                }
            }
        }
        collect(std::path::Path::new(&root), &mut files);
        assert!(!files.is_empty(), "no .flac files found under {root}");

        let step = (files.len() / 10).max(1);
        let mut worst_max = 0i32;
        let mut worst_rms_db = f64::NEG_INFINITY;
        let mut checked = 0usize;
        for path in files.iter().step_by(step).take(10) {
            let raw = std::fs::read(path).unwrap();
            assert!(raw.len() >= 42 && &raw[..4] == b"fLaC");
            let packed = u64::from_be_bytes(raw[18..26].try_into().unwrap());
            let rate = ((packed >> 44) & 0xF_FFFF) as u32;
            let dec = Command::new("ffmpeg")
                .args([
                    "-nostdin", "-hide_banner", "-loglevel", "error", "-i",
                ])
                .arg(path)
                .args(["-f", "s16le", "-ac", "2", "pipe:1"])
                .output()
                .expect("decode flac via ffmpeg");
            assert!(dec.status.success());
            let pcm = dec.stdout;
            let Some(ref_out) = music_ffmpeg_reference(&pcm, rate, profile) else {
                return;
            };
            let rust_out = filter_music_rust(&pcm, rate, profile);
            let (max_diff, rms_db) = diff_stats_s16(&rust_out, &ref_out);
            eprintln!(
                "real music {} ({rate} Hz, {} frames): max_sample_diff={max_diff}, rms_diff={rms_db:.2} dB",
                path.file_name().unwrap().to_string_lossy(),
                pcm.len() / 4
            );
            worst_max = worst_max.max(max_diff);
            if rms_db > worst_rms_db {
                worst_rms_db = rms_db;
            }
            checked += 1;
        }
        eprintln!(
            "real music summary ({checked} files): worst_max_sample_diff={worst_max}, worst_rms_diff={worst_rms_db:.2} dB"
        );
        assert!(
            worst_rms_db < -60.0,
            "real music worst_rms_diff {worst_rms_db:.2} dB >= -60 dB (worst_max={worst_max})"
        );
    }
}
