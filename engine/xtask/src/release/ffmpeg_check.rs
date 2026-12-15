//! release ffmpeg check: run a built FFmpeg the way the bake does.
//!
//! LGPL 2.1 licence, no GPL, nonfree or version3 switch in -buildconf,
//! every listed component present, one real run of each kind the bake does
//! on a generated tone, and a real MPEG-PS movie decode.

use super::ffmpeg::FORBIDDEN_SWITCHES;
use crate::util::{run_captured, Ran};
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Names as ffmpeg -encoders and friends print them.
pub const LISTED: [(&str, &[&str]); 5] = [
    (
        "encoders",
        &["libvorbis", "flac", "mjpeg", "pcm_s16le", "pcm_f32le"],
    ),
    (
        "decoders",
        &[
            "binkvideo",
            "binkaudio_dct",
            "binkaudio_rdft",
            "mpeg2video",
            "wmv2",
            "wmav2",
            "adpcm_ima_xbox",
            "pcm_s16le",
        ],
    ),
    ("muxers", &["ogg", "flac", "image2pipe", "s16le", "f32le"]),
    (
        "demuxers",
        &["bink", "mpeg", "mpegvideo", "xmv", "wav", "s16le"],
    ),
    (
        "filters",
        &[
            "afftdn",
            "alimiter",
            "apad",
            "aresample",
            "atrim",
            "bass",
            "equalizer",
            "highpass",
            "scale",
            "volume",
        ],
    ),
];

/// A tiny MPEG-PS movie (8 frames, 32x32 test pattern, MPEG-2 video, made
/// with FFmpeg's own encoder; zlib then base64). It reaches the codec probe
/// a PS2 movie needs, which a listing cannot show.
pub const MPEG_PS_FIXTURE_FRAMES: usize = 8;
pub const MPEG_PS_FIXTURE: &[&str] = &[
    "eNpjYGDc5cLAwsDC2JZ2/gcDA+NuBs7DxukMiv8fPHgG5D5gXdxwkM+Qgbl6oyADc/xEgYRn/4HCm5kYFIT//38gAWRvFeli",
    "YGQAAsYdDBwMDgwgDv9/kFlb+/9/dmwAMhiDPxzgc0hqEjjze9r9J3x37mnGeMcqCDO8aIm4uLBV7MzhwEk2dfsmMAtJJoQw",
    "Gwh/+eSYkCiZOyHcy9j+zfOP9b+fMkgxTGFxiX51QJ9p4QqHI2JTclj2H+5PNOZVU5gxQViVfwffT/7JYUsaW1JEZzxz+if+",
    "928KG4O14jSTjMzUzQZXvmx8/H8dQxHjxMSOg0vzJhzRtOEsmfNot5xt2AReBi8mJd0PGw4JOlirCZxsfe6YcXvO4uvza36v",
    "Lwvfr86wp0Wiz1ykpYZl2+F2zokmpoodjEwCtxljnA+uOhep/a79eUt5oh3Qi0zBX1mMJkkwzmDbablf7cuMwvqlss7f7/3k",
    "YGtQZRQU+5og3mCj+OXJu8C983c1uFw7JMDmuMSERWUp97OGrrcMR5idxNUYpzQcVzyjWuhVLpripLNA4INswpUHGhNkGae7",
    "c9ZJz003anp/oyGDKUBQML+J4cUWYS61afNOaDIHX7+d+/9V5PWLDXoMZ4yVFyTWv0k7IvVIgvmSIMfWR5d33pUWrNtjINGQ",
    "xers7Om4wMDT8OzTd5Y5h9Yt4DmlnyBblGTJyxDA9ieLz4/3zaNpCwvAEXj9/29QxG1tlIfGYFAjA3uPQsD2G++/MFjKnTvm",
    "cIVBTfPKzQeMvycklP//eJWpIZ+Bn5/f0se2ljlBQSeA/faB6/8/sN39wL2pF2QAU1BjA/sShz/lsTmHG6f/f2BSI8OSYxMQ",
    "eUhyvly2bICFQQPXyeu/HyyQ7Gpgb76W48bwyqaA4WMPf/IesHvi///eAXaPoDDUPT8Y+BYwbo0AB/3PhCxggsutj7Bj4AEr",
    "n49PedAftvX/96+RZ2DDl5KZGMAm9Y+mZNSU/K1BkSGHNSBO97D1ru3v/J2Fn/EwnDDhetAyZZn9B8bWewx/mJ0EeBtOMP47",
    "l6jdFbxj9ZSZhxn8GGq7eY+oNLzgedcn9Mfc6lzaDbu/EyAG/lDg63Y0WJSZ+aZpgqlt7bb7/5bOrb4gwBDn45GurWD6WbK1",
    "4dsLYQe5CQ3L43T13l7cwHD+fc0PUUZOnllSXmoNhxvdzZcXnk47vD6AOUS4gPE7D8+TK4w+vo8LTx7c2wxLz/IYCaKGgT2A",
    "4dY0sIfrPz14wGAASzzxeNX+Od7Ap5Dy//fPggIGCUgaomV2iWHcEMIz/z9DMcPObAuHP5VrSp0OtjCE+c0DpmFZ4QM1IsfY",
    "N94DatjHZPJ/FIwCEgEAgwF20A==",
];

/// The fixture movie's bytes.
pub fn movie_fixture() -> Vec<u8> {
    let raw = super::keys::b64decode(&MPEG_PS_FIXTURE.concat()).expect("fixture is base64");
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&raw[..])
        .read_to_end(&mut out)
        .expect("fixture is zlib");
    out
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Run ffmpeg with -hide_banner; -nostdin too when nothing is fed.
fn ffmpeg(binary: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Ran> {
    let mut cmd = Command::new(binary);
    cmd.arg("-hide_banner");
    if stdin.is_none() {
        cmd.arg("-nostdin");
    }
    cmd.args(args);
    run_captured(cmd, stdin, Duration::from_secs(120))
}

/// The names one listing prints (second column, comma lists split).
pub fn parse_listing(text: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 && parts[0] != "------" {
            names.insert(parts[1].to_string());
            // Muxer and demuxer rows list several names: "D  mpeg  MPEG-PS".
            names.extend(parts[1].split(',').map(String::from));
        }
    }
    names
}

fn listed(binary: &Path, what: &str) -> Result<HashSet<String>> {
    let res = ffmpeg(binary, &[&format!("-{what}")], None)?;
    if !res.ok() {
        bail!(
            "{} -{what} failed: {}",
            binary.display(),
            lossy(&res.stderr).trim()
        );
    }
    Ok(parse_listing(&lossy(&res.stdout)))
}

/// One second of a 440 Hz tone, s16le mono at rate.
pub fn tone(rate: u32) -> Vec<u8> {
    (0..rate)
        .flat_map(|i| {
            let x = 8000.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin();
            (x as i16).to_le_bytes()
        })
        .collect()
}

/// A 16-bit mono PCM WAV around pcm.
pub fn wav(pcm: &[u8], rate: u32) -> Vec<u8> {
    let mut h = Vec::new();
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * 2).to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    h.extend_from_slice(pcm);
    h
}

pub fn check(binary: &Path) -> Result<()> {
    let shown = binary.display();
    if !binary.is_file() {
        bail!("{shown} not found");
    }
    let res = ffmpeg(binary, &["-L"], None)?;
    let text = lossy(&res.stdout);
    if !res.ok() || !text.contains("GNU Lesser General Public") || !text.contains("version 2.1") {
        let head: String = text.chars().take(400).collect();
        bail!("{shown} -L does not report LGPL 2.1 or later:\n{head}");
    }
    let res = ffmpeg(binary, &["-buildconf"], None)?;
    if !res.ok() {
        bail!("{shown} -buildconf failed");
    }
    let conf = lossy(&res.stdout);
    for bad in FORBIDDEN_SWITCHES {
        if conf.contains(bad) {
            bail!("{shown} was configured with {bad}");
        }
    }
    let mut missing = Vec::new();
    for (what, names) in LISTED {
        let have = listed(binary, what)?;
        let one = &what[..what.len() - 1];
        missing.extend(
            names
                .iter()
                .filter(|n| !have.contains(**n))
                .map(|n| format!("{one} {n}")),
        );
    }
    if !missing.is_empty() {
        bail!("{shown} lacks: {}", missing.join(", "));
    }

    // One real run of each kind the bake does, on a generated tone.
    let rate = 22050;
    let r = rate.to_string();
    let mono = tone(rate);
    let stereo: Vec<u8> = mono
        .chunks(2)
        .flat_map(|s| [s[0], s[1], s[0], s[1]])
        .collect();
    let restore = "highpass=f=60,bass=f=120:g=1,equalizer=f=3000:t=q:w=1.1:g=1,volume=-0.25dB,alimiter=limit=0.99996:level=0:latency=1";
    let denoise = "apad=pad_len=550,afftdn=nr=6:nf=-50.00:gs=5,atrim=start_sample=550";
    // (label, arguments, stdin, magic the output starts with)
    type Run<'a> = (&'a str, Vec<&'a str>, &'a [u8], Option<&'a [u8]>);
    let runs: [Run; 5] = [
        (
            "vorbis",
            vec![
                "-loglevel",
                "error",
                "-f",
                "s16le",
                "-ar",
                &r,
                "-ac",
                "1",
                "-i",
                "-",
                "-c:a",
                "libvorbis",
                "-qscale:a",
                "3",
                "-f",
                "ogg",
                "-",
            ],
            &mono,
            Some(b"OggS"),
        ),
        (
            "flac",
            vec![
                "-loglevel",
                "error",
                "-f",
                "s16le",
                "-ar",
                &r,
                "-ac",
                "2",
                "-i",
                "pipe:0",
                "-map_metadata",
                "-1",
                "-fflags",
                "+bitexact",
                "-c:a",
                "flac",
                "-compression_level",
                "3",
                "-f",
                "flac",
                "pipe:1",
            ],
            &stereo,
            Some(b"fLaC"),
        ),
        (
            "restore filters",
            vec![
                "-loglevel",
                "error",
                "-filter_threads",
                "1",
                "-f",
                "s16le",
                "-ar",
                &r,
                "-ac",
                "1",
                "-i",
                "pipe:0",
                "-af",
                restore,
                "-f",
                "s16le",
                "pipe:1",
            ],
            &mono,
            None,
        ),
        (
            "denoise",
            vec![
                "-loglevel",
                "error",
                "-filter_threads",
                "1",
                "-f",
                "s16le",
                "-ar",
                &r,
                "-ac",
                "1",
                "-i",
                "pipe:0",
                "-af",
                denoise,
                "-f",
                "f32le",
                "pipe:1",
            ],
            &mono,
            None,
        ),
        (
            "resample",
            vec![
                "-loglevel",
                "error",
                "-f",
                "s16le",
                "-ar",
                &r,
                "-ac",
                "1",
                "-i",
                "pipe:0",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-f",
                "s16le",
                "pipe:1",
            ],
            &mono,
            None,
        ),
    ];
    for (label, args, data, magic) in runs {
        let res = ffmpeg(binary, &args, Some(data))?;
        if !res.ok() || res.stdout.is_empty() {
            bail!(
                "{label} run failed ({}): {}",
                res.code.unwrap_or(-1),
                lossy(&res.stderr).trim()
            );
        }
        if let Some(m) = magic {
            if !res.stdout.starts_with(m) {
                bail!("{label} run wrote no {:?} stream", lossy(m));
            }
        }
    }
    let tmp = tempfile::Builder::new()
        .prefix("openbf_ffmpeg_check_")
        .tempdir()?;
    let wav_path = tmp.path().join("beep.wav");
    let ogg_path = tmp.path().join("beep.ogg");
    std::fs::write(&wav_path, wav(&mono, rate))?;
    let (w, o) = (wav_path.to_string_lossy(), ogg_path.to_string_lossy());
    let res = ffmpeg(
        binary,
        &[
            "-y",
            "-loglevel",
            "error",
            "-i",
            &w,
            "-c:a",
            "libvorbis",
            "-qscale:a",
            "6",
            &o,
        ],
        None,
    )?;
    let ogg_ok = std::fs::read(&ogg_path).is_ok_and(|b| b.starts_with(b"OggS"));
    if !res.ok() || !ogg_ok {
        bail!("wav to ogg run failed: {}", lossy(&res.stderr).trim());
    }

    // A PS2 movie's run, as shell.rs transcode() makes it: MPEG-PS through
    // a pipe to MJPEG images. It needs the probe the listing cannot see.
    let movie = movie_fixture();
    let res = ffmpeg(
        binary,
        &[
            "-v",
            "error",
            "-f",
            "mpeg",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "mjpeg",
            "-q:v",
            "3",
            "-f",
            "image2pipe",
            "pipe:1",
        ],
        Some(&movie),
    )?;
    let frames = count_nonoverlapping(&res.stdout, b"\xff\xd8\xff");
    if !res.ok() || frames != MPEG_PS_FIXTURE_FRAMES {
        bail!(
            "MPEG-PS movie run failed ({}, {frames} of {MPEG_PS_FIXTURE_FRAMES} frames): {}",
            res.code.unwrap_or(-1),
            lossy(&res.stderr).trim()
        );
    }
    let count: usize = LISTED.iter().map(|(_, v)| v.len()).sum();
    println!("{shown}: LGPL, {count} components present, 6 encode runs and 1 movie decode ok");
    Ok(())
}

/// bytes.count(): non-overlapping matches.
pub fn count_nonoverlapping(hay: &[u8], needle: &[u8]) -> usize {
    let (mut n, mut i) = (0, 0);
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            n += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    n
}
