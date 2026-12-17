//! Tests of release stage and smoke-check. Ported from
//! scripts/tests/test_release_stage.py; its workflow checks are in
//! tests/release_workflow.rs.

use super::smoke::{
    list_members, read_member, smoke_check_archive, SmokeOpts, FFMPEG_SOURCE_MARKER,
};
use super::stage::*;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};

const FAKE_LGPL: &str = "GNU LESSER GENERAL PUBLIC LICENSE\nVersion 2.1, February 1999\n";
const FAKE_FFMPEG_NOTICE: &str = "FFmpeg\n  https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz\n";

struct Fakes {
    launcher: PathBuf,
    engine: PathBuf,
    bake: PathBuf,
    licenses: PathBuf,
}

fn fake_binaries(tmp: &Path, runnable_unix: bool) -> Fakes {
    let f = Fakes {
        launcher: tmp.join("openbf-launcher"),
        engine: tmp.join("game"),
        bake: tmp.join("bake"),
        licenses: tmp.join("THIRD_PARTY_LICENSES.txt"),
    };
    if runnable_unix {
        std::fs::write(&f.launcher, "#!/bin/sh\necho 'openbf-launcher 0.1.0'\n").unwrap();
        std::fs::write(&f.engine, "#!/bin/sh\necho '[]'\n").unwrap();
        std::fs::write(
            &f.bake,
            "#!/bin/sh\necho '{\"schema\":1,\"groups\":{\"maps\":9}}'\n",
        )
        .unwrap();
    } else {
        std::fs::write(&f.launcher, b"launcher-bin").unwrap();
        std::fs::write(&f.engine, b"engine-bin").unwrap();
        std::fs::write(&f.bake, b"bake-bin").unwrap();
    }
    std::fs::write(&f.licenses, "Third-Party Rust Crate Licenses\nMIT\n").unwrap();
    f
}

fn ext(plat: &str) -> &'static str {
    if plat == "windows-x64" {
        "zip"
    } else {
        "tar.gz"
    }
}

#[derive(Default)]
struct Extra<'a> {
    ffmpeg: Option<&'a Path>,
    ffmpeg_license: Option<&'a Path>,
    ffmpeg_notice: Option<&'a Path>,
    out_archive: Option<PathBuf>,
    delta_dir: Option<PathBuf>,
    sign: Option<Signer<'a>>,
    icns: Option<&'a Path>,
}

fn stage(tmp: &Path, plat: &str, x: Extra) -> Result<PathBuf> {
    let f = fake_binaries(tmp, false);
    let out = x
        .out_archive
        .unwrap_or_else(|| tmp.join(format!("openbf-{plat}.{}", ext(plat))));
    let delta = x.delta_dir.unwrap_or_else(|| tmp.join("delta"));
    stage_release(&StageInputs {
        platform: plat,
        launcher: &f.launcher,
        engine: &f.engine,
        bake: &f.bake,
        licenses: &f.licenses,
        out_archive: &out,
        delta_dir: &delta,
        ffmpeg: x.ffmpeg,
        ffmpeg_license: x.ffmpeg_license,
        ffmpeg_notice: x.ffmpeg_notice,
        stage_parent: None,
        sign: x.sign,
        icns: x.icns,
    })
}

fn err_text<T: std::fmt::Debug>(r: Result<T>) -> String {
    format!("{:#}", r.expect_err("expected an error"))
}

fn smoke(plat: &str, arc: &Path) -> Result<super::smoke::SmokeResult> {
    smoke_check_archive(plat, arc, SmokeOpts::default())
}

/// A tar.gz of (name, data, mode) entries, written raw like tarfile does.
fn write_tar(out: &Path, entries: &[(String, Vec<u8>, u32)]) {
    let mut tar = Vec::new();
    for (name, data, mode) in entries {
        tar.extend_from_slice(&ustar_header(name, false, *mode, data.len() as u64).unwrap());
        tar.extend_from_slice(data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    tar.resize(tar.len() + 1024, 0);
    let mut gz = flate2::write::GzEncoder::new(
        std::fs::File::create(out).unwrap(),
        flate2::Compression::default(),
    );
    gz.write_all(&tar).unwrap();
    gz.finish().unwrap();
}

/// good repacked with one more file.
fn repack_with(good: &Path, out: &Path, extra: &str, mode: u32) {
    let mut entries: Vec<(String, Vec<u8>, u32)> = list_members(good)
        .unwrap()
        .into_iter()
        .map(|(name, (_, exec))| {
            let data = read_member(good, &name).unwrap();
            (name, data, if exec { 0o755 } else { 0o644 })
        })
        .collect();
    entries.push((extra.to_string(), b"x".to_vec(), mode));
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    write_tar(out, &entries);
}

#[test]
fn stage_and_smoke_all_three_platforms() {
    for plat in ["windows-x64", "linux-x64", "macos-arm64"] {
        // A Windows host has no exec bits, so it stages only the zip (the
        // release stages each archive on its own OS).
        if cfg!(windows) && plat != "windows-x64" {
            continue;
        }
        let tmp = tempfile::tempdir().unwrap();
        let tmp = tmp.path();
        let arc = stage(tmp, plat, Extra::default()).unwrap();
        let res = smoke(plat, &arc).unwrap();
        assert_eq!(res.platform, plat);
        assert!(!res.has_ffmpeg);
        let sfx = if plat == "windows-x64" { ".exe" } else { "" };
        for name in ["OpenBF", "openbf-engine", "openbf-bake"] {
            assert!(tmp
                .join(format!("delta/openbf-{plat}-{name}{sfx}.zst"))
                .is_file());
        }
        // Regular files only (list_members refuses anything else), no Python.
        let names = list_members(&arc).unwrap();
        let prefix = if plat == "macos-arm64" {
            "OpenBF.app/Contents/Resources/"
        } else {
            "OpenBF/"
        };
        assert!(names.contains_key(&format!("{prefix}THIRD_PARTY_LICENSES.txt")));
        assert!(!names.keys().any(|n| n.to_lowercase().contains("python")));
    }
}

// Unix-only: a Windows host has no exec bits to stage (as release_stage.py).
#[cfg(unix)]
#[test]
fn stage_with_ffmpeg_and_notices() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let ff = tmp.join("ffmpeg");
    std::fs::write(&ff, b"minimal-lgpl-ffmpeg").unwrap();
    let lic = tmp.join("LICENSE.LGPL");
    std::fs::write(&lic, FAKE_LGPL).unwrap();
    let notice = tmp.join("FFMPEG_NOTICE.txt");
    std::fs::write(&notice, FAKE_FFMPEG_NOTICE).unwrap();
    let arc = stage(
        tmp,
        "linux-x64",
        Extra {
            ffmpeg: Some(&ff),
            ffmpeg_license: Some(&lic),
            ffmpeg_notice: Some(&notice),
            ..Default::default()
        },
    )
    .unwrap();
    let opts = SmokeOpts {
        require_ffmpeg: true,
        ..Default::default()
    };
    assert!(
        smoke_check_archive("linux-x64", &arc, opts)
            .unwrap()
            .has_ffmpeg
    );
    assert!(tmp.join("delta/openbf-linux-x64-ffmpeg.zst").is_file());
    let names = list_members(&arc).unwrap();
    assert!(names.contains_key("OpenBF/licenses/FFMPEG_LICENSE.LGPL"));
    assert!(names.contains_key("OpenBF/licenses/FFMPEG_NOTICE.txt"));
    let tpl =
        String::from_utf8(read_member(&arc, "OpenBF/THIRD_PARTY_LICENSES.txt").unwrap()).unwrap();
    assert!(tpl.contains(FFMPEG_SOURCE_MARKER));
    assert!(tpl.contains("licenses/FFMPEG_LICENSE.LGPL"));
    // Byte for byte what release_stage.py appended.
    assert_eq!(
        tpl,
        format!(
            "Third-Party Rust Crate Licenses\nMIT\n\n\n{FAKE_FFMPEG_NOTICE}\nThe GNU LGPL 2.1 text is in licenses/FFMPEG_LICENSE.LGPL.\n"
        )
    );

    // Every file of the archive is a delta asset, and the manifest built
    // from them gives every file a url.
    let mut delta: Vec<String> = std::fs::read_dir(tmp.join("delta"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    delta.sort();
    assert_eq!(
        delta,
        [
            "openbf-linux-x64--licenses--FFMPEG_LICENSE.LGPL.zst",
            "openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst",
            "openbf-linux-x64-OpenBF.zst",
            "openbf-linux-x64-THIRD_PARTY_LICENSES.txt.zst",
            "openbf-linux-x64-ffmpeg.zst",
            "openbf-linux-x64-openbf-bake.zst",
            "openbf-linux-x64-openbf-engine.zst",
        ]
    );
    assert_eq!(names.len(), delta.len());
    let dist = tmp.join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::copy(&arc, dist.join("openbf-linux-x64.tar.gz")).unwrap();
    for name in &delta {
        std::fs::copy(tmp.join("delta").join(name), dist.join(name)).unwrap();
    }
    let m = super::manifest::build(
        &dist,
        "v0.3.0",
        "sprucey149/openbf",
        &super::manifest::Options::default(),
    )
    .unwrap();
    let files = &m.platforms[0].1;
    assert_eq!(files.len(), 7);
    assert!(files.iter().all(|f| !f.zurl.is_empty() && f.zsize > 0));
    // Each asset unpacks to the file in the archive.
    let notice_asset =
        std::fs::read(tmp.join("delta/openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst")).unwrap();
    assert_eq!(
        zstd::stream::decode_all(&notice_asset[..]).unwrap(),
        read_member(&arc, "OpenBF/licenses/FFMPEG_NOTICE.txt").unwrap()
    );
}

#[test]
fn ffmpeg_without_licence_or_source_notice_fails_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let ff = tmp.join("ffmpeg");
    std::fs::write(&ff, b"minimal-lgpl-ffmpeg").unwrap();
    let lic = tmp.join("LICENSE.LGPL");
    std::fs::write(&lic, FAKE_LGPL).unwrap();
    let notice = tmp.join("FFMPEG_NOTICE.txt");
    std::fs::write(&notice, FAKE_FFMPEG_NOTICE).unwrap();
    let gpl = tmp.join("COPYING.GPL");
    std::fs::write(&gpl, "GNU GENERAL PUBLIC LICENSE\nVersion 2\n").unwrap();
    let no_link = tmp.join("NOTICE_NO_LINK.txt");
    std::fs::write(&no_link, "FFmpeg, built here\n").unwrap();
    let cases: [(Option<&Path>, Option<&Path>, &str); 4] = [
        (None, Some(&notice), "needs --ffmpeg-license"),
        (Some(&lic), None, "needs --ffmpeg-license"),
        (Some(&gpl), Some(&notice), "not the GNU LGPL"),
        (Some(&lic), Some(&no_link), "lacks the source link"),
    ];
    for (l, n, want) in cases {
        let e = err_text(stage(
            tmp,
            "linux-x64",
            Extra {
                ffmpeg: Some(&ff),
                ffmpeg_license: l,
                ffmpeg_notice: n,
                ..Default::default()
            },
        ));
        assert!(e.contains(want), "{want}: {e}");
    }
}

// Unix-only: a Windows host has no exec bits to stage (as release_stage.py).
#[cfg(unix)]
#[test]
fn smoke_check_rejects_ffmpeg_without_notices() {
    let tmp = tempfile::tempdir().unwrap();
    let good = stage(tmp.path(), "linux-x64", Extra::default()).unwrap();
    let bad = tmp.path().join("bad/openbf-linux-x64.tar.gz");
    repack_with(&good, &bad, "OpenBF/bin/ffmpeg", 0o755);
    assert!(err_text(smoke("linux-x64", &bad)).contains("bundles ffmpeg without"));
}

#[test]
fn bad_ext_rejected_in_stage_and_smoke_check() {
    let tmp = tempfile::tempdir().unwrap();
    let staged = tmp.path().join("OpenBF");
    std::fs::create_dir_all(staged.join("bin")).unwrap();
    std::fs::write(staged.join("bin/sneaky.pak"), b"not-allowed").unwrap();
    assert!(err_text(assert_clean_staged_tree(&staged)).contains("forbidden asset extension"));

    let bad_zip = tmp.path().join("bad.zip");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&bad_zip).unwrap());
    for (name, data) in [
        ("OpenBF/OpenBF.exe", &b"x"[..]),
        ("OpenBF/bin/openbf-engine.exe", b"x"),
        ("OpenBF/bin/openbf-bake.exe", b"x"),
        ("OpenBF/THIRD_PARTY_LICENSES.txt", b"x"),
        ("OpenBF/data/secret.lvl", b"nope"),
    ] {
        zw.start_file(name, zip::write::FileOptions::default())
            .unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
    assert!(err_text(smoke("windows-x64", &bad_zip)).contains("forbidden asset"));
}

#[test]
fn smoke_check_rejects_missing_exec_bit_on_unix() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = tmp.path().join("openbf-linux-x64.tar.gz");
    let e = |n: &str, m: u32| (n.to_string(), b"x".to_vec(), m);
    write_tar(
        &arc,
        &[
            e("OpenBF/OpenBF", 0o644),
            e("OpenBF/bin/openbf-engine", 0o755),
            e("OpenBF/bin/openbf-bake", 0o755),
            e("OpenBF/THIRD_PARTY_LICENSES.txt", 0o644),
        ],
    );
    assert!(err_text(smoke("linux-x64", &arc)).contains("missing executable bit"));
}

#[cfg(unix)]
#[test]
fn run_binaries_smoke_executes_the_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let f = fake_binaries(tmp, true);
    let stage_to = |out: &Path, delta: &Path| {
        stage_release(&StageInputs {
            platform: "linux-x64",
            launcher: &f.launcher,
            engine: &f.engine,
            bake: &f.bake,
            licenses: &f.licenses,
            out_archive: out,
            delta_dir: delta,
            ffmpeg: None,
            ffmpeg_license: None,
            ffmpeg_notice: None,
            stage_parent: None,
            sign: None,
            icns: None,
        })
        .unwrap()
    };
    let run = SmokeOpts {
        run_binaries: true,
        ..Default::default()
    };
    let arc = stage_to(&tmp.join("openbf-linux-x64.tar.gz"), &tmp.join("delta"));
    assert_eq!(
        smoke_check_archive("linux-x64", &arc, run)
            .unwrap()
            .platform,
        "linux-x64"
    );
    // A wrong launcher --version must fail.
    std::fs::write(&f.launcher, "#!/bin/sh\necho 'wrong-tool 0.0.0'\n").unwrap();
    let bad = stage_to(&tmp.join("bad-linux-x64.tar.gz"), &tmp.join("delta2"));
    let e = err_text(smoke_check_archive("linux-x64", &bad, run));
    assert!(e.contains("unexpected launcher --version"), "{e}");
}

#[test]
fn windows_zip_entries_are_deflated() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let arc = stage(tmp, "windows-x64", Extra::default()).unwrap();
    let mut zf = zip::ZipArchive::new(std::fs::File::open(&arc).unwrap()).unwrap();
    assert!(!zf.is_empty());
    for i in 0..zf.len() {
        let f = zf.by_index(i).unwrap();
        assert_eq!(
            f.compression(),
            zip::CompressionMethod::Deflated,
            "{}",
            f.name()
        );
        assert_eq!(f.unix_mode().unwrap() & 0o170000, 0o100000);
        let exe = f.name().ends_with(".exe");
        assert_eq!(
            f.unix_mode().unwrap() & 0o777,
            if exe { 0o755 } else { 0o644 }
        );
        let dt = f.last_modified();
        assert_eq!((dt.year(), dt.month(), dt.day()), (2025, 1, 1));
    }
    assert!(
        zf.by_name("OpenBF/THIRD_PARTY_LICENSES.txt")
            .unwrap()
            .size()
            > 0
    );
    assert_eq!(smoke("windows-x64", &arc).unwrap().platform, "windows-x64");
    // Compressible content really shrinks.
    let big = tmp.join("big");
    std::fs::create_dir_all(big.join("OpenBF")).unwrap();
    std::fs::write(big.join("OpenBF/a.txt"), b"openbf ".repeat(20000)).unwrap();
    let out = tmp.join("big.zip");
    pack_zip(&big, "OpenBF", &out).unwrap();
    let mut zf = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let f = zf.by_name("OpenBF/a.txt").unwrap();
    assert!(f.compressed_size() < f.size() / 10);
}

#[test]
fn smoke_check_rejects_a_bundled_python() {
    let tmp = tempfile::tempdir().unwrap();
    let good = stage(tmp.path(), "linux-x64", Extra::default()).unwrap();
    for extra in [
        "OpenBF/bin/python/bin/python3",
        "OpenBF/licenses/CPYTHON_LICENSE.txt",
    ] {
        let bad = tmp
            .path()
            .join("bad")
            .join(extra.replace('/', "_"))
            .join("openbf-linux-x64.tar.gz");
        repack_with(&good, &bad, extra, 0o755);
        assert!(err_text(smoke("linux-x64", &bad)).contains("still bundles Python"));
    }
}

#[test]
fn smoke_check_rejects_dotdot_tar_member() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = tmp.path().join("openbf-linux-x64.tar.gz");
    write_tar(&arc, &[("../OpenBF/x".into(), b"x".to_vec(), 0o644)]);
    assert!(err_text(smoke("linux-x64", &arc)).contains("unsafe path"));
}

#[test]
fn bad_ext_includes_bin_like_export_guard() {
    assert!(BAD_EXT.is_match("data/common.bin"));
    assert!(BAD_EXT.is_match("X.JPEG") && !BAD_EXT.is_match("a.binx"));
    // Private only: the export guard's list must be the same set. The public
    // tree has no private folder; a private build must find it.
    let export = crate::util::repo_root().join("engine/xtask/src/private/export/rules.rs");
    let Ok(src) = std::fs::read_to_string(&export) else {
        if cfg!(xtask_private) {
            panic!("{} is missing", export.display());
        }
        return;
    };
    let re = regex::Regex::new(r#"(?m)^\s*bad_ext: Re::new\(r"\\\.\((.*?)\)\$""#).unwrap();
    let theirs: std::collections::BTreeSet<&str> = re
        .captures(&src)
        .unwrap()
        .get(1)
        .unwrap()
        .as_str()
        .split('|')
        .collect();
    let ours: std::collections::BTreeSet<&str> = BAD_EXT_ALTS.split('|').collect();
    assert_eq!(theirs, ours);
}

#[cfg(unix)]
#[test]
fn staged_tree_symlink_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("OpenBF");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("a.txt"), "a").unwrap();
    std::os::unix::fs::symlink("a.txt", root.join("link")).unwrap();
    assert!(err_text(assert_clean_staged_tree(&root)).contains("symlink not allowed"));
}

/// A fake codesign: seals the bundle when signing OpenBF.app, and records
/// whether the icon was there at that moment.
fn fake_codesign(
    seen_icon: &RefCell<Vec<bool>>,
    write_seal: bool,
) -> impl Fn(&Path) -> Result<()> + '_ {
    move |target: &Path| {
        if target.file_name().is_some_and(|n| n == "OpenBF.app") {
            seen_icon
                .borrow_mut()
                .push(target.join(MACOS_ICNS_REL).is_file());
            if write_seal {
                let seal = target.join(MACOS_CODE_RESOURCES_REL);
                std::fs::create_dir_all(seal.parent().unwrap())?;
                std::fs::write(seal, "<plist>seal</plist>\n")?;
            }
        }
        Ok(())
    }
}

#[test]
fn macos_code_resources_exported_after_ad_hoc_sign() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let seen = RefCell::new(Vec::new());
    let sign = fake_codesign(&seen, true);
    let arc = stage(
        tmp,
        "macos-arm64",
        Extra {
            sign: Some(&sign),
            ..Default::default()
        },
    )
    .unwrap();
    let asset = tmp.join("delta/openbf-macos-arm64-CodeResources.zst");
    let seal = read_member(&arc, "OpenBF.app/Contents/_CodeSignature/CodeResources").unwrap();
    let packed = std::fs::read(asset).unwrap();
    assert_eq!(zstd::stream::decode_all(&packed[..]).unwrap(), seal);

    // codesign that writes no seal must fail staging.
    let silent = fake_codesign(&seen, false);
    let e = err_text(stage(
        tmp,
        "macos-arm64",
        Extra {
            sign: Some(&silent),
            delta_dir: Some(tmp.join("delta2")),
            out_archive: Some(tmp.join("again.tar.gz")),
            ..Default::default()
        },
    ));
    assert!(e.contains("codesign did not write"), "{e}");
}

fn fake_icns(dest: &Path) -> PathBuf {
    let mut entry = b"ic07".to_vec();
    entry.extend_from_slice(&16u32.to_be_bytes());
    entry.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut data = b"icns".to_vec();
    data.extend_from_slice(&(8 + entry.len() as u32).to_be_bytes());
    data.extend_from_slice(&entry);
    std::fs::write(dest, data).unwrap();
    dest.to_path_buf()
}

// Unix-only: a Windows host has no exec bits to stage (as release_stage.py).
#[cfg(unix)]
#[test]
fn icns_is_staged_named_in_plist_and_sealed() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let icns = fake_icns(&tmp.join("OpenBF.icns"));
    let seen = RefCell::new(Vec::new());
    let sign = fake_codesign(&seen, true);
    let arc = stage(
        tmp,
        "macos-arm64",
        Extra {
            sign: Some(&sign),
            icns: Some(&icns),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        *seen.borrow(),
        [true],
        "icns must be in the bundle before it is signed"
    );
    let plist =
        String::from_utf8(read_member(&arc, "OpenBF.app/Contents/Info.plist").unwrap()).unwrap();
    assert!(plist.contains("<key>CFBundleIconFile</key><string>OpenBF.icns</string>"));
    assert!(!plist.contains("@ICON@"));
    let staged = read_member(&arc, "OpenBF.app/Contents/Resources/OpenBF.icns").unwrap();
    assert_eq!(staged, std::fs::read(&icns).unwrap());
    let opts = SmokeOpts {
        require_icon: true,
        ..Default::default()
    };
    assert_eq!(
        smoke_check_archive("macos-arm64", &arc, opts)
            .unwrap()
            .platform,
        "macos-arm64"
    );
}

// Unix-only: a Windows host has no exec bits to stage (as release_stage.py).
#[cfg(unix)]
#[test]
fn bundle_without_icns_has_no_icon_key_and_fails_require_icon() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = stage(tmp.path(), "macos-arm64", Extra::default()).unwrap();
    let plist =
        String::from_utf8(read_member(&arc, "OpenBF.app/Contents/Info.plist").unwrap()).unwrap();
    assert!(!plist.contains("CFBundleIconFile") && !plist.contains("@ICON@"));
    smoke("macos-arm64", &arc).unwrap();
    let opts = SmokeOpts {
        require_icon: true,
        ..Default::default()
    };
    assert!(err_text(smoke_check_archive("macos-arm64", &arc, opts)).contains("OpenBF.icns"));
}

#[test]
fn broken_or_misplaced_icns_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path();
    let bad = tmp.join("bad.icns");
    std::fs::write(&bad, b"icns\x00\x00\x00\x40not really").unwrap();
    let e = err_text(stage(
        tmp,
        "macos-arm64",
        Extra {
            icns: Some(&bad),
            ..Default::default()
        },
    ));
    assert!(e.contains("not an .icns"), "{e}");
    let good = fake_icns(&tmp.join("OpenBF.icns"));
    let e = err_text(stage(
        tmp,
        "linux-x64",
        Extra {
            icns: Some(&good),
            ..Default::default()
        },
    ));
    assert!(e.contains("macOS bundle only"), "{e}");
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

#[test]
fn tar_headers_match_python_tarfile() {
    // SHA-256 of tarfile.TarInfo(...).tobuf(PAX_FORMAT) with uid/gid 0,
    // empty names and mtime 1735689600, from Python 3 (2026-12-14).
    let cases = [
        (
            "OpenBF/bin/openbf-engine",
            false,
            0o755,
            10,
            "7f11865aa0bae79fd10a3570444783323dfb6433cf74e8ed2aca9c1c7c1f3562",
        ),
        (
            "OpenBF",
            true,
            0o755,
            0,
            "c7e0db0459ff7be3051861b3e7a32bd5b164f2fc26196c5dacffb9291ecf95f2",
        ),
        (
            "OpenBF/THIRD_PARTY_LICENSES.txt",
            false,
            0o644,
            123456,
            "46b4bfdde5db1be94646d38f5c95fe52780373773ce6eb8b505ff02235e36522",
        ),
    ];
    for (name, dir, mode, size, want) in cases {
        assert_eq!(
            sha_hex(&ustar_header(name, dir, mode, size).unwrap()),
            want,
            "{name}"
        );
    }
    assert!(ustar_header(&"a".repeat(101), false, 0o644, 0).is_err());
}

#[test]
fn tar_lists_directories_and_files_in_path_order() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = stage(tmp.path(), "linux-x64", Extra::default()).unwrap();
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(&arc).unwrap());
    let mut ar = tar::Archive::new(gz);
    let names: Vec<String> = ar
        .entries()
        .unwrap()
        .map(|e| String::from_utf8_lossy(&e.unwrap().path_bytes()).into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "OpenBF/",
            "OpenBF/OpenBF",
            "OpenBF/THIRD_PARTY_LICENSES.txt",
            "OpenBF/bin/",
            "OpenBF/bin/openbf-bake",
            "OpenBF/bin/openbf-engine",
            "OpenBF/licenses/",
        ]
    );
    // A 20-block record, as tarfile pads it.
    let mut raw = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::GzDecoder::new(std::fs::File::open(&arc).unwrap()),
        &mut raw,
    )
    .unwrap();
    assert_eq!(raw.len() % 10240, 0);
}
