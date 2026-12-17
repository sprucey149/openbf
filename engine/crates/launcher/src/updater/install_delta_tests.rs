//! Updates from v0.3.0 on: every file of the release has its own zstd
//! compressed asset, so a changed file is downloaded alone, unless the
//! archive is the smaller download.

use super::tests::{write_tree, TreeFile};
use super::*;
use crate::updater::verify::hex_encode;
use crate::updater::WhatsNew;
use sha2::{Digest, Sha256};
use std::cell::RefCell;

const BASE: &str = "https://github.com/sprucey149/openbf/releases/download/v0.4.0/";

fn sha(data: &[u8]) -> String {
    hex_encode(&Sha256::digest(data))
}

fn zst(data: &[u8]) -> Vec<u8> {
    zstd::stream::encode_all(data, 19).unwrap()
}

/// A v0.3.0 Linux install: the seven files of the archive.
fn linux_v030() -> Vec<TreeFile<'static>> {
    vec![
        ("OpenBF", b"launcher", true),
        ("bin/openbf-engine", b"engine", true),
        ("bin/openbf-bake", b"bake", true),
        ("bin/ffmpeg", b"ffmpeg", true),
        ("THIRD_PARTY_LICENSES.txt", b"crates", false),
        ("licenses/FFMPEG_NOTICE.txt", b"notice", false),
        ("licenses/FFMPEG_LICENSE.LGPL", b"lgpl", false),
    ]
}

/// The next release as the generator writes it: no url, a zst asset for
/// every file. `changed` gives new bytes for some files. Returns the
/// manifest and what each zurl serves.
fn release_v040(changed: &[(&str, &[u8])]) -> (Vec<ManifestFile>, Vec<(String, Vec<u8>)>) {
    let mut files = Vec::new();
    let mut served = Vec::new();
    for (rel, old, exec) in linux_v030() {
        let data = changed
            .iter()
            .find(|(r, _)| *r == rel)
            .map_or(old, |(_, d)| *d);
        let packed = zst(data);
        let zurl = format!("{BASE}asset-{}.zst", rel.replace('/', "--"));
        files.push(ManifestFile {
            rel_path: rel.to_owned(),
            sha256: sha(data),
            size: data.len() as u64,
            url: String::new(),
            executable: exec,
            zurl: zurl.clone(),
            zsize: packed.len() as u64,
            zsha256: sha(&packed),
        });
        served.push((zurl, packed));
    }
    (files, served)
}

struct Run {
    result: Result<Option<UpdateOutcome>>,
    fetched: Vec<String>,
    status: Vec<String>,
    dir: PathBuf,
}

/// A v0.3.0 install in a version folder under a fresh test folder.
fn install_v030(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbf_zdelta_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir.join("versions").join("v0.3.0"), &linux_v030());
    VersionPointer {
        current: "v0.3.0".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    dir
}

/// Serves `served`; a url not in it is a 404. Records each url and the cap.
fn serve<'a>(
    served: &'a [(String, Vec<u8>)],
    fetched: &'a RefCell<Vec<String>>,
) -> impl Fn(&str, &Path, bool, u64, &AtomicBool) -> Result<String> + 'a {
    move |url, dst, _, max, _| {
        fetched.borrow_mut().push(url.to_owned());
        let (_, data) = served
            .iter()
            .find(|(u, _)| u == url)
            .ok_or_else(|| anyhow!("HTTP 404 for {url}"))?;
        // As http_download: never more than max bytes.
        if data.len() as u64 > max {
            bail!("download of {url} is larger than {max} bytes");
        }
        std::fs::write(dst, data)?;
        Ok(sha(data))
    }
}

/// Install v0.3.0 as a version folder and apply the release.
fn update(
    tag: &str,
    files: &[ManifestFile],
    served: &[(String, Vec<u8>)],
    archive_size: Option<u64>,
) -> Run {
    let dir = install_v030(tag);
    let old = dir.join("versions").join("v0.3.0");
    let fetched = RefCell::new(Vec::new());
    let status = RefCell::new(Vec::new());
    let fetch = serve(served, &fetched);
    let paths = LauncherPaths::from_exe(&old.join("OpenBF"), None);
    let scratch = dir.join("scratch");
    let result = apply_delta_with_fetcher(
        &paths,
        "v0.4.0",
        files,
        archive_size,
        &scratch,
        false,
        &AtomicBool::new(false),
        &AtomicBool::new(false),
        &|m| status.borrow_mut().push(m),
        &fetch,
    );
    // The compressed download never stays behind.
    drop(fetch);
    let left = std::fs::read_dir(&scratch).map_or(0, |d| d.count());
    assert_eq!(left, 0, "{tag}: scratch left over");
    Run {
        result,
        fetched: fetched.into_inner(),
        status: status.into_inner(),
        dir,
    }
}

/// The new version holds exactly the manifest's files.
fn assert_installed(run: &Run, files: &[ManifestFile]) {
    let new = run.dir.join("versions").join("v0.4.0");
    for f in files {
        let got = std::fs::read(new.join(&f.rel_path)).unwrap();
        assert_eq!(sha(&got), f.sha256, "{}", f.rel_path);
    }
    let ptr = VersionPointer::load(&run.dir).unwrap();
    assert_eq!(ptr.current, "v0.4.0");
}

/// Nothing of the new version is left and v0.3.0 stays current.
fn assert_untouched(run: &Run) {
    let versions: Vec<String> = std::fs::read_dir(run.dir.join("versions"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(versions, ["v0.3.0"]);
    assert_eq!(VersionPointer::load(&run.dir).unwrap().current, "v0.3.0");
}

const ARCHIVE: Option<u64> = Some(37_000_000);

#[cfg(not(windows))]
#[test]
fn a_changed_licence_text_downloads_only_its_zst_asset() {
    let (files, served) = release_v040(&[("licenses/FFMPEG_NOTICE.txt", b"notice v2")]);
    let run = update("notice", &files, &served, ARCHIVE);
    assert_eq!(
        run.result.as_ref().unwrap(),
        &Some(UpdateOutcome::Updated("v0.4.0".into()))
    );
    assert_eq!(
        run.fetched,
        [format!("{BASE}asset-licenses--FFMPEG_NOTICE.txt.zst")]
    );
    assert_installed(&run, &files);
    let _ = std::fs::remove_dir_all(&run.dir);
}

#[cfg(not(windows))]
#[test]
fn a_changed_engine_downloads_only_its_zst_asset() {
    let (files, served) = release_v040(&[("bin/openbf-engine", b"engine v2")]);
    let run = update("engine", &files, &served, ARCHIVE);
    assert_eq!(
        run.result.as_ref().unwrap(),
        &Some(UpdateOutcome::Updated("v0.4.0".into()))
    );
    assert_eq!(run.fetched, [format!("{BASE}asset-bin--openbf-engine.zst")]);
    assert_installed(&run, &files);
    let new = run.dir.join("versions/v0.4.0/bin/openbf-engine");
    use std::os::unix::fs::PermissionsExt;
    assert!(std::fs::metadata(new).unwrap().permissions().mode() & 0o111 != 0);
    let _ = std::fs::remove_dir_all(&run.dir);
}

#[cfg(not(windows))]
#[test]
fn when_the_changed_files_are_not_smaller_the_archive_is_used() {
    let (files, served) = release_v040(&[
        ("OpenBF", b"launcher v2"),
        ("bin/openbf-engine", b"engine v2"),
        ("bin/openbf-bake", b"bake v2"),
    ]);
    let changed: u64 = files
        .iter()
        .filter(|f| ["OpenBF", "bin/openbf-engine", "bin/openbf-bake"].contains(&&*f.rel_path))
        .map(|f| f.zsize)
        .sum();
    // An archive exactly as big as the changed files: take the archive.
    let run = update("most", &files, &served, Some(changed));
    assert_eq!(run.result.as_ref().unwrap(), &None);
    assert!(run.fetched.is_empty());
    assert_untouched(&run);
    let _ = std::fs::remove_dir_all(&run.dir);
    // One byte bigger: the files are the smaller download.
    let run = update("most1", &files, &served, Some(changed + 1));
    assert_eq!(run.fetched.len(), 3);
    assert_installed(&run, &files);
    let _ = std::fs::remove_dir_all(&run.dir);
}

/// The per-file path gave up: nothing is installed, v0.3.0 stays, and the
/// caller is told to use the archive. Returns the reason given.
fn assert_falls_back(run: &Run) -> String {
    assert_eq!(run.result.as_ref().unwrap(), &None);
    assert_untouched(run);
    let why = run
        .status
        .iter()
        .find(|m| m.starts_with("Per-file download failed"))
        .cloned()
        .unwrap_or_default();
    assert!(why.contains("downloading the full release"), "{why}");
    why
}

#[cfg(not(windows))]
#[test]
fn a_bad_zst_asset_is_refused_and_the_archive_used_instead() {
    let (files, mut served) = release_v040(&[
        ("THIRD_PARTY_LICENSES.txt", b"crates v2"),
        ("bin/openbf-engine", b"engine v2"),
    ]);
    let engine = served
        .iter()
        .position(|(u, _)| u.ends_with("bin--openbf-engine.zst"))
        .unwrap();

    // Bytes that are not what the manifest hashed.
    let good = served[engine].1.clone();
    served[engine].1[4] ^= 0xff;
    let run = update("zbad", &files, &served, ARCHIVE);
    let why = assert_falls_back(&run);
    assert!(why.contains("checksum mismatch for the download"), "{why}");
    let _ = std::fs::remove_dir_all(&run.dir);

    // Missing (a 404) or bigger than the manifest says.
    served[engine].1 = good.clone();
    served[engine].0.push_str(".gone");
    let run = update("z404", &files, &served, ARCHIVE);
    assert!(assert_falls_back(&run).contains("HTTP 404"));
    let _ = std::fs::remove_dir_all(&run.dir);
    let keep = served[engine].0.len() - ".gone".len();
    served[engine].0.truncate(keep);
    served[engine].1.extend_from_slice(b"tail");
    let run = update("zlong", &files, &served, ARCHIVE);
    assert!(assert_falls_back(&run).contains("larger than"));
    let _ = std::fs::remove_dir_all(&run.dir);

    // A signed manifest whose asset unpacks to other bytes, or is not zstd.
    for bad in [zst(b"engine v3"), b"not zstd at all".to_vec()] {
        let mut files = files.clone();
        let e = files
            .iter_mut()
            .find(|f| f.rel_path == "bin/openbf-engine")
            .unwrap();
        e.zsha256 = sha(&bad);
        e.zsize = bad.len() as u64;
        served[engine].1 = bad;
        let run = update("zwrong", &files, &served, ARCHIVE);
        assert_falls_back(&run);
        let _ = std::fs::remove_dir_all(&run.dir);
    }
}

#[cfg(not(windows))]
#[test]
fn unpacking_stops_at_one_byte_past_the_file_size() {
    let (mut files, mut served) = release_v040(&[("bin/openbf-engine", b"engine v2")]);
    let engine = served
        .iter()
        .position(|(u, _)| u.ends_with("bin--openbf-engine.zst"))
        .unwrap();
    // A bomb: a megabyte where the manifest says 9 bytes.
    let big = zst(&vec![0u8; 1 << 20]);
    let e = files
        .iter_mut()
        .find(|f| f.rel_path == "bin/openbf-engine")
        .unwrap();
    e.zsha256 = sha(&big);
    e.zsize = big.len() as u64;
    served[engine].1 = big;
    let run = update("zbomb", &files, &served, ARCHIVE);
    let why = assert_falls_back(&run);
    // The cap stops at size + 1; without it the whole megabyte is written.
    assert!(
        why.contains("unpacking stopped at 10 bytes, past the 9 expected"),
        "{why}"
    );
    let _ = std::fs::remove_dir_all(&run.dir);
}

/// A gzip tar of the v0.4.0 tree under OpenBF/, as the release packs it.
fn archive_v040(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (rel, data, exe) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(if *exe { 0o755 } else { 0o644 });
        h.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut h, format!("OpenBF/{rel}"), &data[..])
            .unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

// Linux x64 only: the archive and manifest key are that platform's.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn a_failed_file_download_completes_the_update_from_the_signed_archive() {
    let changed: [(&str, &[u8]); 2] = [
        ("bin/openbf-engine", b"engine v2"),
        ("licenses/FFMPEG_NOTICE.txt", b"notice v2"),
    ];
    let (files, served_files) = release_v040(&changed);
    let tree: Vec<(&str, &[u8], bool)> = linux_v030()
        .into_iter()
        .map(|(rel, data, exe)| {
            let data = changed
                .iter()
                .find(|(r, _)| *r == rel)
                .map_or(data, |(_, d)| *d);
            (rel, data, exe)
        })
        .collect();
    let archive = archive_v040(&tree);
    let archive_url = format!("{BASE}openbf-linux-x64.tar.gz");
    let sums = format!("{}  openbf-linux-x64.tar.gz\n", sha(&archive));
    let release = ReleaseInfo {
        tag: "v0.4.0".into(),
        version: SemVer::parse("0.4.0").unwrap(),
        html_url: String::new(),
        asset_name: "openbf-linux-x64.tar.gz".into(),
        asset_url: archive_url.clone(),
        checksums_url: String::new(),
        checksums_sig_url: String::new(),
        manifest_url: String::new(),
        whats_new: WhatsNew::default(),
    };
    let mut manifest = ReleaseManifest {
        version: "v0.4.0".into(),
        full_tree: true,
        ..Default::default()
    };
    manifest.platforms.insert("linux-x64".into(), files.clone());
    // Larger than the changed files, so the per-file path is tried first.
    manifest
        .archive_sizes
        .insert("linux-x64".into(), 37_000_000);

    for case in ["404", "corrupt"] {
        let mut served = served_files.clone();
        let notice = served
            .iter()
            .position(|(u, _)| u.ends_with("FFMPEG_NOTICE.txt.zst"))
            .unwrap();
        match case {
            "404" => served[notice].0.push_str(".renamed"),
            _ => served[notice].1[3] ^= 0xff,
        }
        served.push((archive_url.clone(), archive.clone()));
        let dir = install_v030(&format!("arc{case}"));
        let old = dir.join("versions").join("v0.3.0");
        let paths = LauncherPaths::from_exe(&old.join("OpenBF"), None);
        let tmp = dir.join("update_tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let fetched = RefCell::new(Vec::new());
        let status = RefCell::new(Vec::new());
        let fetch = serve(&served, &fetched);
        let _lock = UpdateLock::acquire(&dir).unwrap();
        let outcome = install_release(
            &paths,
            &release,
            &manifest,
            &sums,
            &tmp,
            false,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            &|m| status.borrow_mut().push(m),
            &fetch,
        )
        .unwrap();
        assert_eq!(outcome, UpdateOutcome::Updated("v0.4.0".into()), "{case}");
        drop(fetch);
        let fetched = fetched.into_inner();
        assert_eq!(fetched.last(), Some(&archive_url), "{case}: {fetched:?}");
        assert!(status
            .borrow()
            .iter()
            .any(|m| m.starts_with("Per-file download failed")));
        // The installed version is exactly the release, from the archive.
        let new = dir.join("versions").join("v0.4.0");
        for f in &files {
            let got = std::fs::read(new.join(&f.rel_path)).unwrap();
            assert_eq!(sha(&got), f.sha256, "{case}: {}", f.rel_path);
        }
        assert_eq!(VersionPointer::load(&dir).unwrap().current, "v0.4.0");
        let names: Vec<String> = std::fs::read_dir(dir.join("versions"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!names.iter().any(|n| n.contains("staging")), "{names:?}");
        drop(_lock);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The manifest structs as v0.2.0 shipped them (updater/mod.rs at v0.2.0).
mod v020 {
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
    pub struct ManifestFile {
        pub rel_path: String,
        pub sha256: String,
        pub size: u64,
        #[serde(default)]
        pub url: String,
        #[serde(default)]
        pub executable: bool,
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
    pub struct ReleaseManifest {
        pub version: String,
        #[serde(default)]
        pub full_tree: bool,
        #[serde(default)]
        pub platforms: BTreeMap<String, Vec<ManifestFile>>,
    }
}

/// Part of the v0.3.0 manifest from the release rehearsal (cargo xtask
/// release manifest on the rehearsal's Linux archive), two files kept.
const V030_MANIFEST: &str = r#"{
  "version": "v0.3.0",
  "full_tree": true,
  "min_launcher_version": "0.1.0",
  "platforms": {
    "linux-x64": [
      {
        "rel_path": "OpenBF",
        "sha256": "81917dc6e48e64d4aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "size": 25349168,
        "executable": true,
        "zurl": "https://github.com/sprucey149/openbf/releases/download/v0.3.0/openbf-linux-x64-OpenBF.zst",
        "zsize": 9000000,
        "zsha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
      },
      {
        "rel_path": "licenses/FFMPEG_NOTICE.txt",
        "sha256": "3f5288c75e8804aeaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "size": 5555,
        "executable": false,
        "zurl": "https://github.com/sprucey149/openbf/releases/download/v0.3.0/openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst",
        "zsize": 2000,
        "zsha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
      }
    ]
  },
  "archive_sizes": {
    "linux-x64": 37159887
  },
  "bake_versions": {
    "beep": 3,
    "catalog": 1
  }
}"#;

#[test]
fn a_v020_launcher_reads_the_new_manifest_and_takes_the_archive() {
    // serde ignores the fields v0.2.0 does not know, and a missing url reads
    // as empty.
    let old: v020::ReleaseManifest = serde_json::from_str(V030_MANIFEST).unwrap();
    assert_eq!(old.version, "v0.3.0");
    assert!(old.full_tree);
    let files = &old.platforms["linux-x64"];
    assert_eq!(files.len(), 2);
    // v0.2.0's apply_delta_with_fetcher returns Ok(None), the full archive,
    // when any changed file has an empty url; here every url is empty.
    assert!(files.iter().all(|f| f.url.is_empty()));

    // This launcher reads the same manifest with its zst fields.
    let new = parse_and_verify_manifest(V030_MANIFEST, "v0.3.0").unwrap();
    assert_eq!(new.archive_sizes["linux-x64"], 37159887);
    let notice = &new.platforms["linux-x64"][1];
    assert_eq!(notice.zsize, 2000);
    assert!(notice.zurl.ends_with("FFMPEG_NOTICE.txt.zst"));
    assert!(notice.url.is_empty());
}
