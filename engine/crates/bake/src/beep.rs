//! P1: extract the BF1 loading-screen beep to WAV.
//!
//! The beep wave is ui_load_lp (hash 0xB62DC1E9) in CORE.LVL's global
//! SampleBank; on the loading screen it plays as two looping pitched
//! soundproperties: load_xtracking (pitch 2.1) and load_ytracking (pitch 1.8)
//! (RE: analysis/re-sound-banks.md). We emit the native sample plus both
//! as-played renders (same PCM, pitched playback rate) as PCM WAVs only
//! (2,564 bytes each, smaller than Vorbis OGG, and decoded directly by kira).

use anyhow::{anyhow, Context, Result};
use std::path::Path;

pub const UI_LOAD_LP_HASH: u32 = 0xB62D_C1E9;

pub struct BeepBake {
    /// (file stem, sample rate, pcm)
    pub outputs: Vec<(String, u32, Vec<i16>)>,
    pub ogg_written: bool,
}

pub fn bake_beep(core_lvl: &[u8], outdir: &str) -> Result<BeepBake> {
    bake_beep_with_path(None, core_lvl, outdir)
}

pub fn bake_beep_with_path(
    core_path: Option<&Path>,
    core_lvl: &[u8],
    outdir: &str,
) -> Result<BeepBake> {
    let inner = mungefs::open(core_lvl).map_err(|e| anyhow!("{e}"))?;
    let global_hash = mungefs::fnv1a_lowercase("global");
    let shallow_banks = mungefs::soundbank::find_banks(inner);
    let deep_banks;
    let bank = match shallow_banks.iter().find(|b| b.name_hash == global_hash) {
        Some(b) => b,
        None => {
            deep_banks = mungefs::soundbank::find_banks_deep(inner);
            deep_banks
                .iter()
                .find(|b| b.name_hash == global_hash)
                .ok_or_else(|| anyhow!("no 'global' SampleBank in CORE.LVL"))?
        }
    };
    let s = bank
        .samples
        .iter()
        .find(|s| s.id_hash == UI_LOAD_LP_HASH)
        .ok_or_else(|| anyhow!("ui_load_lp not found in global bank"))?;
    let bnk_buf = if bank.data.is_empty() {
        core_path
            .and_then(crate::sounds::find_common_bnk)
            .and_then(|p| std::fs::read(p).ok())
    } else {
        None
    };
    let (format, native, expected_frames, raw_bytes): (u32, u32, usize, &[u8]) =
        if !bank.data.is_empty() {
            (
                bank.format,
                s.frequency,
                s.frames as usize,
                &bank.data[s.offset..s.offset + s.size],
            )
        } else if let Some(ref bbuf) = bnk_buf {
            let common = crate::sounds::common_bnk_samples(bbuf);
            let &(fmt, freq, frames, slice) = common
                .get(&UI_LOAD_LP_HASH)
                .ok_or_else(|| anyhow!("ui_load_lp not found in common.bnk"))?;
            (fmt, freq, frames as usize, slice)
        } else {
            return Err(anyhow!("global bank has no local data and no common.bnk"));
        };
    let mut pcm = crate::adpcm::decode_bank_sample(format, raw_bytes);
    if pcm.len() != expected_frames {
        return Err(anyhow!(
            "decoded {} frames, info says {}",
            pcm.len(),
            expected_frames
        ));
    }
    let mut restoration = crate::audio_restore::AudioRestore::from_env("effects");
    restoration.apply(native, &mut pcm)?;
    restoration.finish()?;
    let pitched = |p: f64| (native as f64 * p).round() as u32;
    let outputs = vec![
        ("ui_load_lp".to_string(), native, pcm.clone()),
        ("load_xtracking".to_string(), pitched(2.1), pcm.clone()),
        ("load_ytracking".to_string(), pitched(1.8), pcm),
    ];

    write_beep_wavs(Path::new(outdir), &outputs)?;
    Ok(BeepBake {
        outputs,
        ogg_written: false,
    })
}

fn write_beep_wavs(outdir: &Path, outputs: &[(String, u32, Vec<i16>)]) -> Result<()> {
    std::fs::create_dir_all(outdir)?;
    for (stem, rate, pcm) in outputs {
        let wav = crate::adpcm::wav_mono_s16(*rate, pcm);
        let wav_path = outdir.join(format!("{stem}.wav"));
        std::fs::write(&wav_path, wav).with_context(|| stem.clone())?;
        // Drop any stale OGG from an older bake so the runtime falls back to WAV.
        let ogg_path = outdir.join(format!("{stem}.ogg"));
        crate::remove_optional_file(&ogg_path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_beep_wavs_omits_ogg_and_clears_stale_ogg() {
        let dir = std::env::temp_dir().join(format!("beep-wav-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("load_xtracking.ogg"), b"stale").unwrap();
        let outputs = vec![
            ("ui_load_lp".to_string(), 3605, vec![0i16, 1000, -1000, 0]),
            (
                "load_xtracking".to_string(),
                7571,
                vec![0i16, 1000, -1000, 0],
            ),
            (
                "load_ytracking".to_string(),
                6489,
                vec![0i16, 1000, -1000, 0],
            ),
        ];
        write_beep_wavs(&dir, &outputs).unwrap();
        for (stem, _, _) in &outputs {
            assert!(dir.join(format!("{stem}.wav")).exists());
            assert!(!dir.join(format!("{stem}.ogg")).exists());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
