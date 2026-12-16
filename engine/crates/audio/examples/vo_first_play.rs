//! First play of the voice-over on the real mixer: loads every Ogg take
//! under the given directories as a battle's preload does (`load`: kept
//! packed until it plays; `decode`: decoded now, as before), then plays `plays` lines drawn from a pool of `pool`
//! of them on the voice bus, one every `gap_ms`, and prints what each play
//! call cost the calling frame, what the first-play path measured
//! (`audio::lazy::stats`) and the process memory. Needs an output device;
//! run it with a null ALSA sink so nothing is heard.
//!
//! cargo run --release -p audio --example vo_first_play -- <load|decode> <plays> <pool> <gap_ms> <dir>...

use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("ogg") {
            out.push(p);
        }
    }
}

/// VmRSS and VmHWM of this process, MB.
fn rss_mb() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = |key: &str| {
        s.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
            / 1024.0
    };
    (kb("VmRSS:"), kb("VmHWM:"))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let packed = args.next().as_deref() != Some("decode");
    let mut num = |d: usize| args.next().and_then(|a| a.parse().ok()).unwrap_or(d);
    let (plays, pool, gap_ms) = (num(300), num(400), num(100));
    let mut files = Vec::new();
    for d in std::env::args().skip(5) {
        walk(Path::new(&d), &mut files);
    }
    files.sort();
    let Some(mut audio) = audio::Audio::new() else {
        eprintln!("no output device");
        return;
    };
    let t0 = std::time::Instant::now();
    let takes: Vec<audio::SoundData> = files
        .iter()
        .filter_map(|f| {
            if packed {
                audio::load(f).ok()
            } else {
                audio::decode(f).ok()
            }
        })
        .collect();
    let bytes: u64 = takes.iter().map(|t| t.bytes()).sum();
    println!(
        "loaded {} Ogg takes ({:.1} MB held) in {} ms; rss {:.0} MB (peak {:.0})",
        takes.len(),
        bytes as f64 / 1048576.0,
        t0.elapsed().as_millis(),
        rss_mb().0,
        rss_mb().1
    );
    if takes.is_empty() {
        return;
    }
    let mut s = 0x5d0u32;
    let mut next = |n: usize| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 8) as usize % n.max(1)
    };
    let picks: Vec<usize> = (0..pool.min(takes.len()))
        .map(|_| next(takes.len()))
        .collect();
    let (mut worst_us, mut sum_us) = (0u128, 0u128);
    for _ in 0..plays {
        let take = &takes[picks[next(picks.len())]];
        let t = std::time::Instant::now();
        audio.play_oneshot_on(audio::Bus::Voice, take, -30.0, 1.0, 0.0);
        let us = t.elapsed().as_micros();
        worst_us = worst_us.max(us);
        sum_us += us;
        std::thread::sleep(std::time::Duration::from_millis(gap_ms as u64));
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    let st = audio::lazy::stats();
    let (rss, peak) = rss_mb();
    println!(
        "{plays} plays from a pool of {} at {} Hz: play call mean {:.1} us, max {} us",
        picks.len(),
        takes[0].mix_rate(),
        sum_us as f64 / plays.max(1) as f64,
        worst_us
    );
    println!(
        "made ready at first play {} times, to the mixer mean {:.2} ms, max {:.2} ms; \
         {} replays from the cache ({:.1} MB); rss {rss:.0} MB (peak {peak:.0})",
        st.converted,
        st.mean_ms,
        st.max_ms,
        st.replays,
        st.cache_bytes as f64 / 1048576.0
    );
}
