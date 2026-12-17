//! Tests for release manifest, ported from scripts/tests/test_release_manifest.py.
//! The archives are written here instead of by release_stage.py.

use super::*;
use std::io::Write;

const REPO: &str = "sprucey149/openbf";
const URL: &str = "https://github.com/sprucey149/openbf/releases/download/v0.2.0/";

/// The files of a staged install: (path inside the install, bytes, executable).
fn install_files(plat: &str, ffmpeg: bool, seal: bool) -> Vec<(String, Vec<u8>, bool)> {
    let (exe, res) = match plat {
        "windows-x64" => (".exe", ""),
        "linux-x64" => ("", ""),
        _ => ("", "OpenBF.app/Contents/Resources/"),
    };
    let launcher = match plat {
        "macos-arm64" => "OpenBF.app/Contents/MacOS/OpenBF".to_string(),
        _ => format!("OpenBF{exe}"),
    };
    let mut files = vec![
        (launcher, b"launcher".to_vec(), true),
        (
            format!("{res}bin/openbf-engine{exe}"),
            b"engine".to_vec(),
            true,
        ),
        (format!("{res}bin/openbf-bake{exe}"), b"bake".to_vec(), true),
        (
            format!("{res}THIRD_PARTY_LICENSES.txt"),
            b"crates\n".to_vec(),
            false,
        ),
        (
            format!("{res}LICENSES/extra.txt"),
            b"extra\n".to_vec(),
            false,
        ),
        (
            format!("{res}bin/data/notes.txt"),
            b"notes\n".to_vec(),
            false,
        ),
    ];
    if ffmpeg {
        files.push((format!("{res}bin/ffmpeg{exe}"), b"ffmpeg".to_vec(), true));
    }
    if seal {
        files.push((
            "OpenBF.app/Contents/_CodeSignature/CodeResources".to_string(),
            b"<plist>seal</plist>\n".to_vec(),
            false,
        ));
    }
    files
}

/// Write one platform archive and its delta assets into `dist`.
fn stage(dist: &Path, plat: &str, ffmpeg: bool, seal: bool) {
    let p = PLATFORMS.iter().find(|p| p.id == plat).unwrap();
    let files = install_files(plat, ffmpeg, seal);
    let entry_name = |rel: &str| match p.top {
        Some(top) => format!("{top}/{rel}"),
        None => rel.to_string(),
    };
    let out = std::fs::File::create(dist.join(p.archive)).unwrap();
    if p.archive.ends_with(".zip") {
        let mut zip = zip::ZipWriter::new(out);
        for (rel, data, exe) in &files {
            let mode = if *exe { 0o755 } else { 0o644 };
            let opts = zip::write::FileOptions::default().unix_permissions(mode);
            zip.start_file(entry_name(rel), opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    } else {
        let gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        for (rel, data, exe) in &files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(if *exe { 0o755 } else { 0o644 });
            h.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut h, entry_name(rel), &data[..]).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
    }
    for (rel, data, _) in &files {
        std::fs::write(dist.join(asset_name(p, rel)), zst(data)).unwrap();
    }
}

fn zst(data: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(data, 3).unwrap()
}

fn opts(allow_no_ffmpeg: bool) -> Options<'static> {
    Options {
        allow_no_ffmpeg,
        ..Options::default()
    }
}

/// The url-carrying entries and every rel path of one platform.
fn platform_entries(m: &ReleaseManifest, plat: &str) -> Vec<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(&m.dumps()).unwrap();
    v["platforms"][plat].as_array().unwrap().clone()
}

#[test]
fn parse_bake_versions_reads_real_versions_rs() {
    let versions = parse_bake_versions(&default_versions_rs()).unwrap();
    assert!(versions.len() >= 10);
    for key in ["maps", "common", "sounds", "extract-iso", "catalog"] {
        assert!(versions[key] >= 1, "{key}");
    }
}

#[test]
fn build_manifest_from_staged_archives_with_and_without_ffmpeg() {
    let tmp = tempfile::tempdir().unwrap();
    let dist = tmp.path();
    for plat in ["windows-x64", "linux-x64", "macos-arm64"] {
        stage(dist, plat, false, false);
    }
    // Without --allow-no-ffmpeg, missing ffmpeg must fail.
    let err = build(dist, "v0.2.0", REPO, &opts(false))
        .unwrap_err()
        .to_string();
    assert_eq!(err, "openbf-windows-x64.zip lacks ['bin/ffmpeg.exe']");

    let versions = default_versions_rs();
    let o = Options {
        versions_rs: Some(&versions),
        ..opts(true)
    };
    let m = build(dist, "v0.2.0", REPO, &o).unwrap();
    let v: serde_json::Value = serde_json::from_str(&m.dumps()).unwrap();
    assert_eq!(v["version"], "v0.2.0");
    assert_eq!(v["full_tree"], true);
    assert_eq!(v["min_launcher_version"], "0.1.0");
    assert!(v["bake_versions"]["maps"].as_u64().unwrap() >= 1);
    let keys: Vec<&String> = v["platforms"].as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 3);
    for plat in ["windows-x64", "linux-x64", "macos-arm64"] {
        let entries = platform_entries(&m, plat);
        let with_url: Vec<_> = entries.iter().filter(|e| e.get("zurl").is_some()).collect();
        assert_eq!(
            with_url.len(),
            entries.len(),
            "{plat}: every file has a url"
        );
        assert!(with_url
            .iter()
            .all(|e| e["zurl"].as_str().unwrap().starts_with(URL)));
        // Sorted by rel_path, executable bits kept.
        let rels: Vec<&str> = entries
            .iter()
            .map(|e| e["rel_path"].as_str().unwrap())
            .collect();
        let mut sorted = rels.clone();
        sorted.sort();
        assert_eq!(rels, sorted);
        let staged = install_files(plat, false, false);
        assert_eq!(entries.len(), staged.len());
        for (rel, data, exe) in staged {
            let e = entries
                .iter()
                .find(|e| e["rel_path"] == rel.as_str())
                .unwrap();
            assert_eq!(e["executable"], exe, "{rel}");
            assert_eq!(e["size"], data.len() as u64, "{rel}");
            assert_eq!(e["sha256"], sha256_hex(&data), "{rel}");
        }
    }

    // The CLI writes the same manifest to release-manifest.json.
    let args = [
        dist.to_str().unwrap(),
        "v0.2.0",
        REPO,
        "--allow-no-ffmpeg",
        "--versions-rs",
        versions.to_str().unwrap(),
    ];
    assert_eq!(run(args.map(String::from).to_vec()).unwrap(), 0);
    let written = std::fs::read_to_string(dist.join("release-manifest.json")).unwrap();
    assert_eq!(written, m.dumps() + "\n");

    // With ffmpeg in every archive, no flag is needed and each gets a url.
    for plat in ["windows-x64", "linux-x64", "macos-arm64"] {
        stage(dist, plat, true, false);
    }
    let m = build(dist, "v0.2.0", REPO, &opts(false)).unwrap();
    for plat in ["windows-x64", "linux-x64", "macos-arm64"] {
        let entries = platform_entries(&m, plat);
        let n = entries.iter().filter(|e| e.get("zurl").is_some()).count();
        assert_eq!(n, entries.len(), "{plat}");
        assert_eq!(n, install_files(plat, true, false).len(), "{plat}");
    }
}

#[test]
fn entries_carry_the_launcher_manifest_file_fields() {
    // The launcher's ManifestFile must read every entry this writes.
    let src =
        std::fs::read_to_string(repo_root().join("engine/crates/launcher/src/updater/mod.rs"))
            .unwrap();
    let start = src.find("pub struct ManifestFile").unwrap();
    let body = &src[start..start + src[start..].find('}').unwrap()];
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", true, false);
    let m = build(tmp.path(), "v0.2.0", REPO, &opts(false)).unwrap();
    for e in platform_entries(&m, "linux-x64") {
        for key in e.as_object().unwrap().keys() {
            assert!(body.contains(&format!("pub {key}:")), "{key}");
        }
    }
    // It reads the archive sizes that pick between files and archive.
    let start = src.find("pub struct ReleaseManifest").unwrap();
    let body = &src[start..start + src[start..].find("\n}").unwrap()];
    assert!(body.contains("pub archive_sizes:"));
}

#[test]
fn mismatched_delta_asset_fails() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", false, false);
    std::fs::write(
        tmp.path().join("openbf-linux-x64-OpenBF.zst"),
        zst(b"tampered"),
    )
    .unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("differs from OpenBF"), "{err}");

    // An asset that is not zstd is refused.
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF.zst"), b"launcher").unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("is not zstd"), "{err}");

    // An uncompressed copy under a v0.2.0 name is a stray: it must not be
    // uploaded, or a v0.2.0 launcher could use it.
    std::fs::write(
        tmp.path().join("openbf-linux-x64-OpenBF.zst"),
        zst(b"launcher"),
    )
    .unwrap();
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF"), b"launcher").unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("holds no file for ['openbf-linux-x64-OpenBF']"),
        "{err}"
    );
}

#[test]
fn entries_carry_compressed_sizes_and_hashes_and_no_plain_url() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", true, false);
    let m = build(tmp.path(), "v0.3.0", REPO, &opts(false)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&m.dumps()).unwrap();
    let archive = std::fs::metadata(tmp.path().join("openbf-linux-x64.tar.gz")).unwrap();
    assert_eq!(v["archive_sizes"]["linux-x64"], archive.len());
    for (rel, data, _) in install_files("linux-x64", true, false) {
        let e = platform_entries(&m, "linux-x64")
            .into_iter()
            .find(|e| e["rel_path"] == rel.as_str())
            .unwrap();
        // v0.2.0 launchers read a missing url as empty and take the archive.
        assert!(e.get("url").is_none(), "{rel}");
        let asset = asset_name(platform("linux-x64").unwrap(), &rel);
        let z = std::fs::read(tmp.path().join(&asset)).unwrap();
        assert_eq!(
            e["zurl"],
            format!("https://github.com/{REPO}/releases/download/v0.3.0/{asset}")
        );
        assert_eq!(e["zsize"], z.len() as u64);
        assert_eq!(e["zsha256"], sha256_hex(&z));
        assert_eq!(e["sha256"], sha256_hex(&data));
        assert_eq!(e["size"], data.len() as u64);
    }
}

#[test]
fn symlink_in_tar_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = std::fs::File::create(tmp.path().join("openbf-linux-x64.tar.gz")).unwrap();
    let gz = flate2::write::GzEncoder::new(arc, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mut h = tar::Header::new_gnu();
    h.set_size(1);
    h.set_mode(0o755);
    tar.append_data(&mut h, "OpenBF/OpenBF", &b"x"[..]).unwrap();
    let mut link = tar::Header::new_gnu();
    link.set_entry_type(tar::EntryType::Symlink);
    link.set_size(0);
    tar.append_link(&mut link, "OpenBF/bin/python/bin/python", "python3")
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF.zst"), b"x").unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("is a link or special file"), "{err}");
}

#[test]
fn symlink_in_zip_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = std::fs::File::create(tmp.path().join("openbf-windows-x64.zip")).unwrap();
    let mut zip = zip::ZipWriter::new(arc);
    let o = zip::write::FileOptions::default();
    zip.add_symlink("OpenBF/OpenBF.exe", "target", o).unwrap();
    zip.finish().unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("is not a regular file"), "{err}");
}

#[test]
fn entry_outside_the_top_folder_or_twice_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let arc = std::fs::File::create(tmp.path().join("openbf-linux-x64.tar.gz")).unwrap();
    let gz = flate2::write::GzEncoder::new(arc, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mut h = tar::Header::new_gnu();
    h.set_size(1);
    h.set_mode(0o644);
    tar.append_data(&mut h, "Other/OpenBF", &b"x"[..]).unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert_eq!(err, "archive entry Other/OpenBF is outside OpenBF/");

    let arc = std::fs::File::create(tmp.path().join("openbf-linux-x64.tar.gz")).unwrap();
    let gz = flate2::write::GzEncoder::new(arc, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for name in ["./OpenBF/a.txt", "OpenBF/a.txt"] {
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        tar.append_data(&mut h, name, &b"x"[..]).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("bad or duplicate entry"), "{err}");
}

#[test]
fn every_file_gets_its_own_url_and_old_asset_names_stay() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "macos-arm64", false, true);
    let m = build(tmp.path(), "v0.2.0", REPO, &opts(true)).unwrap();
    let entries = platform_entries(&m, "macos-arm64");
    let url_of = |rel: &str| {
        entries
            .iter()
            .find(|e| e["rel_path"] == rel)
            .and_then(|e| e.get("zurl").and_then(|u| u.as_str()).map(String::from))
    };
    // The names v0.2.0 used are kept.
    assert_eq!(
        url_of("OpenBF.app/Contents/_CodeSignature/CodeResources").as_deref(),
        Some(&format!("{URL}openbf-macos-arm64-CodeResources.zst")[..])
    );
    assert_eq!(
        url_of("OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt").as_deref(),
        Some(&format!("{URL}openbf-macos-arm64-THIRD_PARTY_LICENSES.txt.zst")[..])
    );
    // A file no table names gets one from its path.
    assert_eq!(
        url_of("OpenBF.app/Contents/Resources/LICENSES/extra.txt").as_deref(),
        Some(
            &format!(
                "{URL}openbf-macos-arm64--OpenBF.app--Contents--Resources--LICENSES--extra.txt.zst"
            )[..]
        )
    );

    // A file in the archive whose asset was not uploaded: refuse.
    std::fs::remove_file(tmp.path().join("openbf-macos-arm64-CodeResources.zst")).unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("openbf-macos-arm64-CodeResources.zst missing"),
        "{err}"
    );
}

#[test]
fn a_new_file_needs_its_asset_and_a_stray_asset_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", true, false);
    // The FFmpeg notice: the file whose missing url made the v0.2.0 to
    // v0.3.0 rehearsal take the full archive.
    let notice = tmp
        .path()
        .join("openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst");
    std::fs::write(&notice, zst(b"notice\n")).unwrap();
    let err = build(tmp.path(), "v0.3.0", REPO, &opts(false))
        .unwrap_err()
        .to_string();
    assert!(err.contains("holds no file for"), "{err}");
    assert!(err.contains("FFMPEG_NOTICE"), "{err}");
    std::fs::remove_file(&notice).unwrap();
    assert!(build(tmp.path(), "v0.3.0", REPO, &opts(false)).is_ok());

    // Add the notice to the archive without its asset: refuse.
    let p = platform("linux-x64").unwrap();
    let mut files = install_files("linux-x64", true, false);
    files.push((
        "licenses/FFMPEG_NOTICE.txt".into(),
        b"notice\n".to_vec(),
        false,
    ));
    let out = std::fs::File::create(tmp.path().join(p.archive)).unwrap();
    let gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (rel, data, exe) in &files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(if *exe { 0o755 } else { 0o644 });
        tar.append_data(&mut h, format!("OpenBF/{rel}"), &data[..])
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    let err = build(tmp.path(), "v0.3.0", REPO, &opts(false))
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst missing for \
         licenses/FFMPEG_NOTICE.txt: every file needs its own asset"
    );
    std::fs::write(&notice, zst(b"notice\n")).unwrap();
    let m = build(tmp.path(), "v0.3.0", REPO, &opts(false)).unwrap();
    assert!(platform_entries(&m, "linux-x64")
        .iter()
        .all(|e| e.get("zurl").is_some()));
}

#[test]
fn asset_names_keep_the_old_ones_and_never_collide() {
    let linux = platform("linux-x64").unwrap();
    let win = platform("windows-x64").unwrap();
    let mac = platform("macos-arm64").unwrap();
    // The names releases up to v0.2.0 used.
    assert_eq!(asset_name(linux, "OpenBF"), "openbf-linux-x64-OpenBF.zst");
    assert_eq!(
        asset_name(linux, "bin/openbf-engine"),
        "openbf-linux-x64-openbf-engine.zst"
    );
    assert_eq!(
        asset_name(linux, "bin/ffmpeg"),
        "openbf-linux-x64-ffmpeg.zst"
    );
    assert_eq!(
        asset_name(win, "bin/openbf-bake.exe"),
        "openbf-windows-x64-openbf-bake.exe.zst"
    );
    assert_eq!(
        asset_name(mac, "OpenBF.app/Contents/Resources/bin/openbf-engine"),
        "openbf-macos-arm64-openbf-engine.zst"
    );
    assert_eq!(
        asset_name(mac, "OpenBF.app/Contents/_CodeSignature/CodeResources"),
        "openbf-macos-arm64-CodeResources.zst"
    );
    // A named suffix never starts with "-", so it never meets a path name.
    for p in PLATFORMS {
        for (rel, suffix) in p.named_assets {
            assert!(!suffix.starts_with('-') && !suffix.is_empty(), "{suffix}");
            assert!(p.required.contains(rel) || rel.ends_with("CodeResources"));
        }
    }
    // Paths that differ only in the characters the code escapes.
    let rels = [
        "ffmpeg",
        "bin/ffmpeg",
        "bin-ffmpeg",
        "bin--ffmpeg",
        "bin/-ffmpeg",
        "bin-/ffmpeg",
        "bin//ffmpeg",
        "bin/_ffmpeg",
        "bin/ffmpeg x",
        "bin/ffmpeg-x20",
        "bin/ffmpeg-_",
        "bin/ffmpeg\u{e9}",
        "a/b.c",
        "a.b/c",
        "licenses/FFMPEG_NOTICE.txt",
        "licenses/FFMPEG_LICENSE.LGPL",
    ];
    let mut names = HashSet::new();
    for p in PLATFORMS {
        let all: std::collections::BTreeSet<&str> =
            p.named_assets.iter().map(|(r, _)| *r).chain(rels).collect();
        for rel in all {
            let name = asset_name(p, rel);
            assert!(names.insert(name.clone()), "{name} twice");
            assert!(name.starts_with(&format!("openbf-{}-", p.id)));
            let ok = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            assert!(name.chars().all(ok), "{name}");
        }
    }
    assert_eq!(
        asset_name(linux, "bin/ffmpeg x"),
        "openbf-linux-x64--bin--ffmpeg-x20x.zst"
    );
}

#[test]
fn missing_archive_leaves_its_platform_out() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", false, false);
    let m = build(tmp.path(), "v0.2.0", REPO, &opts(true)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&m.dumps()).unwrap();
    let keys: Vec<&String> = v["platforms"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["linux-x64"]);
    assert!(v.get("bake_versions").is_none());

    // check-manifest wants all three platforms.
    let path = tmp.path().join("m.json");
    std::fs::write(&path, m.dumps()).unwrap();
    let arg = vec![path.to_str().unwrap().to_string()];
    assert_eq!(check(arg).unwrap(), 1);
}

#[test]
fn a_bundled_python_is_refused() {
    for rel in [
        "bin/python/bin/python3",
        "Contents/Resources/bin/python/lib/os.py",
        "licenses/cpython/LICENSE.txt",
        "licenses/CPYTHON_LICENSE.txt",
    ] {
        assert!(bundles_python(rel), "{rel}");
    }
    for rel in [
        "bin/ffmpeg",
        "bin/pythonic.txt",
        "licenses/FFMPEG_NOTICE.txt",
    ] {
        assert!(!bundles_python(rel), "{rel}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let arc = std::fs::File::create(tmp.path().join("openbf-linux-x64.tar.gz")).unwrap();
    let gz = flate2::write::GzEncoder::new(arc, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for name in ["OpenBF/OpenBF", "OpenBF/bin/python/bin/python3"] {
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o755);
        tar.append_data(&mut h, name, &b"x"[..]).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap();
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF.zst"), b"x").unwrap();
    let err = build(tmp.path(), "v0.3.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("releases ship no Python"), "{err}");
}
