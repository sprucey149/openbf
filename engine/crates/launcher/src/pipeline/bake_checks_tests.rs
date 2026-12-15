//! Ported from scripts/tests/test_pack_limits.py (ShadowSidecars) and
//! pack.py's music check when pack.py went.

use super::*;
use std::fs;

/// A fresh folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("openbf_checks_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A FLAC STREAMINFO header for `rate` Hz, stereo, 16 bit, `frames` samples,
/// padded to `size` bytes.
fn flac(rate: u32, frames: u64, size: usize) -> Vec<u8> {
    let mut h = vec![0u8; 43];
    h[..4].copy_from_slice(b"fLaC");
    h[5..8].copy_from_slice(&[0, 0, 0x22]);
    let layout = (u64::from(rate) << 44) | (1 << 41) | (15 << 36) | frames;
    h[18..26].copy_from_slice(&layout.to_be_bytes());
    h.resize(size, 0);
    h
}

const INDEX: &str = r#"(
    sources: ["gal.lvl"],
    quality: 3,
    streams: [
        (
            name_hash: 16,
            source: "GAL.lvl",
            channels: 2,
            block_size: 16384,
            data_offset: 2048,
            bytes: 100,
            baked: false,
            segments: [
                (id: 1, frequency: 44100, offset: 0, size: 10, frames: 500, restored_bytes: 60),
                (id: 2, frequency: 44100, offset: 4096, size: 10, frames: 9),
            ],
        ),
        (
            name_hash: 17,
            source: "vo.lvl",
            channels: 1,
            block_size: 0,
            data_offset: 0,
            bytes: 100,
            baked: true,
            segments: [],
        ),
    ],
    files: [],
    referenced: 0,
    unreferenced: 0,
)"#;

#[test]
fn music_bodies_and_restored_takes_must_all_be_there() {
    let dir = Scratch::new("music");
    let streams = dir.path().join("bf2_gal1/sounds/streams");
    fs::create_dir_all(&streams).unwrap();
    fs::write(streams.join("streams.ron"), INDEX).unwrap();
    let body = streams.join("music/gal_800.bin");
    let take = streams.join("music_restored/gal_800/00000010_00000001_0.flac");
    assert_eq!(
        missing_music(dir.path()).unwrap(),
        vec![body.clone(), take.clone()]
    );

    fs::create_dir_all(body.parent().unwrap()).unwrap();
    fs::write(&body, b"adpcm").unwrap();
    fs::create_dir_all(take.parent().unwrap()).unwrap();
    // Wrong length, then wrong size, then right.
    fs::write(&take, flac(44100, 499, 60)).unwrap();
    assert_eq!(missing_music(dir.path()).unwrap(), vec![take.clone()]);
    fs::write(&take, flac(44100, 500, 59)).unwrap();
    assert_eq!(missing_music(dir.path()).unwrap(), vec![take.clone()]);
    fs::write(&take, flac(44100, 500, 60)).unwrap();
    assert!(missing_music(dir.path()).unwrap().is_empty());
    assert!(check(dir.path(), false).is_ok());

    // The global index is read too.
    let global = dir.path().join("audio/global_bf2");
    fs::create_dir_all(&global).unwrap();
    fs::write(global.join("global.ron"), INDEX).unwrap();
    let err = check(dir.path(), false).unwrap_err().to_string();
    assert!(err.contains("2 music files missing"), "{err}");
}

#[test]
fn an_unreadable_index_is_an_error() {
    let dir = Scratch::new("index");
    let shell = dir.path().join("common_bf2/shell/sounds/streams");
    fs::create_dir_all(&shell).unwrap();
    fs::write(shell.join("streams.ron"), "(streams: [(name_hash: 1)])").unwrap();
    assert!(missing_music(dir.path()).is_err());
}

#[test]
fn a_bake_without_any_bf1_shadow_is_called_out() {
    let dir = Scratch::new("shadows");
    let side = dir.path().join("side_bf1/vehicles/all");
    fs::create_dir_all(&side).unwrap();
    assert!(
        missing_shadows(dir.path()).is_empty(),
        "no side baked yet is not a missing shadow"
    );
    fs::write(side.join("vehicles.ron"), "()").unwrap();
    assert_eq!(missing_shadows(dir.path()), vec![side.join("vehicles.ron")]);
    assert!(check(dir.path(), true).is_err());
    assert!(
        check(dir.path(), false).is_ok(),
        "a BF2-only build has no BF1 sides"
    );
    fs::create_dir(side.join("shadows")).unwrap();
    fs::write(side.join("shadows/all_fly_xwing.ron"), "[]").unwrap();
    assert!(missing_shadows(dir.path()).is_empty());
}
