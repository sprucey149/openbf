//! Load cost of converting takes to the mixer rate: decodes every WAV and
//! OGG under the given directories as the game does (`audio::decode_at`),
//! once as decoded and once converted, and prints time and bytes.
//!
//! cargo run --release -p audio --example resample_load -- <rate> <dir>...

use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("wav") | Some("ogg")
        ) {
            out.push(p);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let rate: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(48_000);
    let mut files = Vec::new();
    for d in args {
        walk(Path::new(&d), &mut files);
    }
    files.sort();
    for target in [0, rate] {
        let t0 = std::time::Instant::now();
        let (mut n, mut bytes, mut secs, mut failed, mut converted) = (0, 0u64, 0.0f64, 0, 0);
        let mut by_rate = std::collections::BTreeMap::<u32, (usize, u64)>::new();
        for f in &files {
            match audio::decode_at(f, target) {
                Ok(d) => {
                    n += 1;
                    bytes += d.bytes();
                    secs += f64::from(d.duration_secs());
                    converted += usize::from(d.mix_rate() != d.sample_rate());
                    let band = d.sample_rate() / 1000 * 1000;
                    let e = by_rate.entry(band).or_default();
                    e.0 += 1;
                    e.1 += d.bytes();
                }
                Err(_) => failed += 1,
            }
        }
        println!(
            "target {target:>5}: {n} takes ({failed} failed, {converted} converted), \
             {secs:.1} s of sound, {:.1} MB, {:.0} ms",
            bytes as f64 / 1e6,
            t0.elapsed().as_secs_f64() * 1000.0
        );
        for (band, (n, b)) in &by_rate {
            println!("  {band:>6} Hz band: {n} takes, {:.1} MB", *b as f64 / 1e6);
        }
    }
}
