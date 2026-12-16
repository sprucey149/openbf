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
    for (rel, asset) in p.assets {
        if let Some((_, data, _)) = files.iter().find(|(r, _, _)| r == rel) {
            std::fs::write(dist.join(asset), data).unwrap();
        }
    }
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
        let with_url: Vec<_> = entries.iter().filter(|e| e.get("url").is_some()).collect();
        assert_eq!(
            with_url.len(),
            4,
            "{plat} expected 4 delta urls without ffmpeg"
        );
        assert!(with_url
            .iter()
            .all(|e| e["url"].as_str().unwrap().starts_with(URL)));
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
        let n = platform_entries(&m, plat)
            .iter()
            .filter(|e| e.get("url").is_some())
            .count();
        assert_eq!(n, 5, "{plat}");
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
}

#[test]
fn mismatched_delta_asset_fails() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "linux-x64", false, false);
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF"), b"tampered").unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("differs from OpenBF"), "{err}");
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
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF"), b"x").unwrap();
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
fn signed_macos_bundle_seal_gets_its_own_url() {
    let tmp = tempfile::tempdir().unwrap();
    stage(tmp.path(), "macos-arm64", false, true);
    let m = build(tmp.path(), "v0.2.0", REPO, &opts(true)).unwrap();
    let entries = platform_entries(&m, "macos-arm64");
    let url_of = |rel: &str| {
        entries
            .iter()
            .find(|e| e["rel_path"] == rel)
            .and_then(|e| e.get("url").and_then(|u| u.as_str()).map(String::from))
    };
    assert_eq!(
        url_of("OpenBF.app/Contents/_CodeSignature/CodeResources").as_deref(),
        Some(
            "https://github.com/sprucey149/openbf/releases/download/v0.2.0/openbf-macos-arm64-CodeResources"
        )
    );
    // THIRD_PARTY_LICENSES.txt lists our crate versions, so it has its own
    // url too; the other licence files stay url-less.
    assert!(url_of("OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt").is_some());
    assert!(url_of("OpenBF.app/Contents/Resources/LICENSES/extra.txt").is_none());

    // The seal is in the archive but its asset was not uploaded: refuse.
    std::fs::remove_file(tmp.path().join("openbf-macos-arm64-CodeResources")).unwrap();
    let err = build(tmp.path(), "v0.2.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("openbf-macos-arm64-CodeResources missing"),
        "{err}"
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
    std::fs::write(tmp.path().join("openbf-linux-x64-OpenBF"), b"x").unwrap();
    let err = build(tmp.path(), "v0.3.0", REPO, &opts(true))
        .unwrap_err()
        .to_string();
    assert!(err.contains("releases ship no Python"), "{err}");
}
