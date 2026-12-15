//! audition's join on a small fixture bank.

use super::*;

fn wav(rate: u32, data: usize) -> Vec<u8> {
    let mut v = vec![0u8; 44 + data];
    v[24..28].copy_from_slice(&rate.to_le_bytes());
    v
}

fn bank() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("sounds");
    std::fs::create_dir_all(d.join("0000000a")).unwrap();
    std::fs::write(d.join("0000000a/00000001.wav"), wav(22050, 44100)).unwrap();
    std::fs::write(d.join("0000000a/00000002.wav"), wav(11025, 11025)).unwrap();
    let sounds = r#"(
 samples: [ (1, "0000000a/00000001.wav"), (2, "0000000a/00000002.wav"), (3, "0000000a/00000003.wav") ],
 props: [
  ( name_hash: 255, x: 1, samples: [ (1, 1.0), (9, 0.5) ], layers: [] ),
  ( name_hash: 100, samples: [(2, 1.0)], layers: [] ),
  ( name_hash: 255, samples: [(2, -1), (1, 1.0)], layers: [] ),
  ( name_hash: 7, samples: [(3, 1.0)], layers: [] ),
 ],
)"#;
    std::fs::write(d.join("sounds.ron"), sounds).unwrap();
    std::fs::write(
        d.join("names.ron"),
        r#"[ (100, "Rifle_Fire", Direct), (7, "zz_missing", Derived) ]"#,
    )
    .unwrap();
    (t, d)
}

fn go(mode: &str, d: &Path, out_path: &Path, filter: &str) -> (i32, String) {
    let mut out = Vec::new();
    let rc = join(mode, "tst", d, "OUT", out_path, filter, &[], &mut out).unwrap();
    (rc, String::from_utf8(out).unwrap())
}

#[test]
fn list_named_first_then_hashes() {
    let (_t, d) = bank();
    let (rc, out) = go("list", &d, Path::new("unused"), "");
    assert_eq!(rc, 0);
    let want = format!(
        "{:<52} {:<7} {:>2} sample(s) {}\n{:<52} {:<7} {:>2} sample(s) {}\n{:<52} {:<7} {:>2} sample(s) {}\n\n\
3 properties, 4 samples  [tst]\n\
Direct = string found verbatim on the discs; Derived = recombined candidate that matched the hash (may be a collision); \
hash = name not recovered.\n",
        "Rifle_Fire", "Direct", 1, " 0.50s", "zz_missing", "Derived", 1, "   ?  ", "000000ff", "hash", 2, " 1.50s"
    );
    assert_eq!(out, want);
}

#[test]
fn filter_and_no_match() {
    let (_t, d) = bank();
    let (_, out) = go("list", &d, Path::new("unused"), "RIFLE");
    assert!(out.starts_with("Rifle_Fire "), "{out}");
    assert!(out.contains("\n1 properties, 1 samples  [tst]\n"));
    let (rc, out) = go("list", &d, Path::new("unused"), "Nope");
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "no properties in tst match 'nope' (3 playable of which 2 named)\n"
    );
}

#[test]
fn export_copies_under_names() {
    let (t, d) = bank();
    let o = t.path().join("out");
    let (rc, out) = go("export", &d, &o, "f");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(out, "exported 3 samples in 2 folders -> OUT\n(_unnamed/ holds the properties whose name could not be recovered)\n");
    assert_eq!(
        std::fs::read(o.join("Rifle_Fire/01.wav")).unwrap(),
        wav(11025, 11025)
    );
    assert_eq!(
        std::fs::read(o.join("_unnamed/000000ff/01.wav")).unwrap(),
        wav(22050, 44100)
    );
    assert_eq!(
        std::fs::read(o.join("_unnamed/000000ff/02.wav")).unwrap(),
        wav(11025, 11025)
    );
}

#[test]
fn unknown_mode_fails() {
    let (_t, d) = bank();
    assert_eq!(go("dance", &d, Path::new("x"), "").0, 1);
}
