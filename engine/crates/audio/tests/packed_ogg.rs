//! A battle's Ogg takes are kept packed until their first play
//! (`audio::load`). Their rate, frames and length come from a header probe,
//! and the game times voice lines by them, so the probe must give what the
//! full decode gives for every baked Ogg take: the global voice-over and
//! the map banks' takes, anywhere under assets_baked. Skips when none is
//! baked.

#![cfg(feature = "backend")]

use std::path::{Path, PathBuf};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if !audio::resample::converts(&p) {
            out.push(p);
        }
    }
}

#[test]
fn every_baked_ogg_take_probes_to_its_decoded_length() {
    // Every take load() keeps packed: the loader's own Ogg test.
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets_baked"));
    let mut files = Vec::new();
    walk(root, &mut files);
    if files.is_empty() {
        eprintln!("SKIP: no Ogg take is baked");
        return;
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, 8));
    let chunk = files.len().div_ceil(threads);
    let bad: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|c| {
                s.spawn(move || {
                    let mut bad = Vec::new();
                    for f in c {
                        let (Ok(packed), Ok(full)) = (audio::load(f), audio::decode(f)) else {
                            bad.push(format!("{}: will not load", f.display()));
                            continue;
                        };
                        // A packed take holds the file as read, not its frames.
                        let size = std::fs::metadata(f).map_or(0, |m| m.len());
                        if packed.bytes() != size {
                            bad.push(format!("{}: not kept packed", f.display()));
                        }
                        let got = (packed.sample_rate(), packed.frames());
                        let want = (full.sample_rate(), full.frames());
                        if got != want || packed.duration_secs() != full.duration_secs() {
                            bad.push(format!("{}: probe {got:?}, decode {want:?}", f.display()));
                        }
                    }
                    bad
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    println!("{} Ogg takes probed, {} differ", files.len(), bad.len());
    assert!(bad.is_empty(), "{}", bad[..bad.len().min(20)].join("\n"));
}
