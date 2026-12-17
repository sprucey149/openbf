//! release manifest: write release-manifest.json for a release.
//!
//!     cargo xtask release manifest DIST_DIR TAG REPO
//!         [--min-launcher-version 0.1.0]
//!         [--versions-rs engine/crates/bake/src/versions.rs]
//!         [--allow-no-ffmpeg]
//!
//! Lists every regular file of each platform archive (full tree), with
//! sha256, size and executable bit, plus min_launcher_version and
//! bake_versions and each archive's size. Every file is also uploaded on
//! its own, zstd compressed (asset_name), and gets zurl, zsize and zsha256
//! (the compressed asset) beside sha256 and size (the installed file). The
//! launcher downloads only the files that changed, or the archive when that
//! is smaller, and reuses the rest from the installed version by hash. The
//! old url field is left out: a launcher from v0.2.0 reads it as empty and
//! takes the archive. A file without its asset, or an asset with no file,
//! is an error. Links and other special entries are refused.
//!
//! The JSON is written by the xtask JSON writer with a 2-space indent. Its
//! field order is the order of the structs below, not the launcher's struct
//! order. The launcher's ReleaseManifest reads it (tests check the shape).

use crate::json::{self, ordered_map, Style};
use crate::util::{quote_repr, repo_root, Args};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const DEFAULT_MIN_LAUNCHER_VERSION: &str = "0.1.0";

/// One platform archive: its file name, the top folder to strip (None keeps
/// the path), the files it must hold, the ones --allow-no-ffmpeg may leave
/// out, and the asset names kept from before every file had its own asset.
pub struct Platform {
    pub id: &'static str,
    pub archive: &'static str,
    pub top: Option<&'static str>,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    /// (rel path, asset suffix): the asset is openbf-ID-SUFFIX.
    pub named_assets: &'static [(&'static str, &'static str)],
}

pub const PLATFORMS: &[Platform] = &[
    Platform {
        id: "windows-x64",
        archive: "openbf-windows-x64.zip",
        top: Some("OpenBF"),
        required: &[
            "OpenBF.exe",
            "bin/openbf-engine.exe",
            "bin/openbf-bake.exe",
            "bin/ffmpeg.exe",
            "THIRD_PARTY_LICENSES.txt",
        ],
        optional: &["bin/ffmpeg.exe"],
        named_assets: &[
            ("OpenBF.exe", "OpenBF.exe"),
            ("bin/openbf-engine.exe", "openbf-engine.exe"),
            ("bin/openbf-bake.exe", "openbf-bake.exe"),
            ("bin/ffmpeg.exe", "ffmpeg.exe"),
            ("THIRD_PARTY_LICENSES.txt", "THIRD_PARTY_LICENSES.txt"),
        ],
    },
    Platform {
        id: "linux-x64",
        archive: "openbf-linux-x64.tar.gz",
        top: Some("OpenBF"),
        required: &[
            "OpenBF",
            "bin/openbf-engine",
            "bin/openbf-bake",
            "bin/ffmpeg",
            "THIRD_PARTY_LICENSES.txt",
        ],
        optional: &["bin/ffmpeg"],
        named_assets: &[
            ("OpenBF", "OpenBF"),
            ("bin/openbf-engine", "openbf-engine"),
            ("bin/openbf-bake", "openbf-bake"),
            ("bin/ffmpeg", "ffmpeg"),
            ("THIRD_PARTY_LICENSES.txt", "THIRD_PARTY_LICENSES.txt"),
        ],
    },
    Platform {
        id: "macos-arm64",
        archive: "openbf-macos-arm64.tar.gz",
        top: None,
        required: &[
            "OpenBF.app/Contents/MacOS/OpenBF",
            "OpenBF.app/Contents/Resources/bin/openbf-engine",
            "OpenBF.app/Contents/Resources/bin/openbf-bake",
            "OpenBF.app/Contents/Resources/bin/ffmpeg",
            "OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt",
        ],
        optional: &["OpenBF.app/Contents/Resources/bin/ffmpeg"],
        named_assets: &[
            ("OpenBF.app/Contents/MacOS/OpenBF", "OpenBF"),
            (
                "OpenBF.app/Contents/Resources/bin/openbf-engine",
                "openbf-engine",
            ),
            (
                "OpenBF.app/Contents/Resources/bin/openbf-bake",
                "openbf-bake",
            ),
            ("OpenBF.app/Contents/Resources/bin/ffmpeg", "ffmpeg"),
            (
                "OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt",
                "THIRD_PARTY_LICENSES.txt",
            ),
            (
                "OpenBF.app/Contents/_CodeSignature/CodeResources",
                "CodeResources",
            ),
        ],
    },
];

/// The platform with this id.
pub fn platform(id: &str) -> Option<&'static Platform> {
    PLATFORMS.iter().find(|p| p.id == id)
}

/// The zstd compressed release asset that carries one file of a platform's
/// archive. Every regular file gets one, so an update downloads only what
/// changed.
///
/// Files in named_assets are openbf-ID-SUFFIX.zst. Every other file is
/// openbf-ID-- followed by its path and .zst, with "/" written "--", "-"
/// written "-_" and any byte outside A-Z, a-z, 0-9, "." and "_" written
/// "-x" and two hex digits. That code can be read back, so two paths never
/// share a name, and no named suffix starts with "-", so the two kinds
/// never meet. The .zst suffix keeps them apart from the uncompressed
/// assets of v0.2.0. Only characters GitHub keeps in asset names are used.
pub fn asset_name(plat: &Platform, rel: &str) -> String {
    format!("{}{ZST}", plain_name(plat, rel))
}

/// Suffix of every per-file asset.
pub const ZST: &str = ".zst";

/// zstd level of the per-file assets: slow to pack, fast to unpack.
pub const ZST_LEVEL: i32 = 19;

fn plain_name(plat: &Platform, rel: &str) -> String {
    if let Some((_, suffix)) = plat.named_assets.iter().find(|(r, _)| *r == rel) {
        return format!("openbf-{}-{suffix}", plat.id);
    }
    let mut out = format!("openbf-{}--", plat.id);
    for b in rel.bytes() {
        match b {
            b'/' => out.push_str("--"),
            b'-' => out.push_str("-_"),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' => out.push(b as char),
            _ => out.push_str(&format!("-x{b:02X}")),
        }
    }
    out
}

static GROUP_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)pub const GROUP_VERSIONS:\s*&\[\(&str,\s*u32\)\]\s*=\s*&\[(.*?)\];").unwrap()
});
static GROUP_ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\("([a-z0-9_-]+)"\s*,\s*(\d+)\)"#).unwrap());

/// versions.rs in this checkout.
pub fn default_versions_rs() -> PathBuf {
    repo_root().join("engine/crates/bake/src/versions.rs")
}

/// GROUP_VERSIONS from the bake's versions.rs, sorted by name.
pub fn parse_bake_versions(versions_rs: &Path) -> Result<BTreeMap<String, u64>> {
    let text = std::fs::read_to_string(versions_rs)
        .with_context(|| format!("reading {}", versions_rs.display()))?;
    let Some(m) = GROUP_TABLE.captures(&text) else {
        bail!("could not find GROUP_VERSIONS in {}", versions_rs.display());
    };
    let mut groups = BTreeMap::new();
    for row in GROUP_ROW.captures_iter(&m[1]) {
        groups.insert(row[1].to_string(), row[2].parse()?);
    }
    if groups.is_empty() {
        bail!(
            "GROUP_VERSIONS table was empty in {}",
            versions_rs.display()
        );
    }
    Ok(groups)
}

/// One regular file of an archive.
pub(super) struct Member {
    pub name: String,
    pub data: Vec<u8>,
    pub executable: bool,
}

/// Every regular file of a platform archive, as (path in the install,
/// file). Links, special files, paths outside the top folder, duplicates
/// and a bundled Python are errors.
pub(super) fn install_members(plat: &Platform, path: &Path) -> Result<Vec<(String, Member)>> {
    let members = if plat.archive.ends_with(".zip") {
        zip_members(path, plat.archive)?
    } else {
        tar_members(path, plat.archive)?
    };
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(members.len());
    for m in members {
        let rel = rel_in_install(&m.name, plat.top)?;
        if rel.is_empty() || !seen.insert(rel.clone()) {
            bail!("{}: bad or duplicate entry {}", plat.archive, m.name);
        }
        if bundles_python(&rel) {
            bail!(
                "{}: releases ship no Python, found {}",
                plat.archive,
                m.name
            );
        }
        out.push((rel, m));
    }
    Ok(out)
}

/// Every regular file of a zip; any other entry is an error.
fn zip_members(path: &Path, label: &str) -> Result<Vec<Member>> {
    let bytes = std::fs::read(path)?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..]))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name().replace('\\', "/");
        if name.ends_with('/') {
            continue;
        }
        // The raw external attributes, whatever system wrote the entry:
        // offset 38 of the central directory header.
        let at = f.central_header_start() as usize + 38;
        let attr = bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| anyhow!("{label}: bad central directory"))?;
        let mode = attr >> 16;
        if mode != 0 && (mode & 0o170000) != 0 && (mode & 0o170000) != 0o100000 {
            bail!("{label}: {name} is not a regular file");
        }
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        out.push(Member {
            name,
            data,
            executable: mode & 0o111 != 0,
        });
    }
    Ok(out)
}

/// Every regular file of a .tar.gz; links and special files are errors.
fn tar_members(path: &Path, label: &str) -> Result<Vec<Member>> {
    let gz = flate2::read::MultiGzDecoder::new(std::fs::File::open(path)?);
    let mut tar = tar::Archive::new(gz);
    let mut out = Vec::new();
    for entry in tar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let byte = kind.as_byte();
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        if byte == b'g' {
            // A pax global header is not a member.
            continue;
        }
        // An old-style regular entry named with a slash is a folder.
        if byte == b'5' || (byte == 0 && name.ends_with('/')) {
            continue;
        }
        if !matches!(byte, 0 | b'0' | b'7' | b'S') {
            bail!("{label}: {name} is a link or special file");
        }
        // An unreadable mode field reads as 0, as Python's tarfile does.
        let executable = entry.header().mode().unwrap_or(0) & 0o111 != 0;
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        out.push(Member {
            name,
            data,
            executable,
        });
    }
    Ok(out)
}

fn rel_in_install(name: &str, top: Option<&str>) -> Result<String> {
    let mut name = name;
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    let Some(top) = top else {
        return Ok(name.to_string());
    };
    let prefix = format!("{top}/");
    match name.strip_prefix(&prefix) {
        Some(rel) => Ok(rel.to_string()),
        None => bail!("archive entry {name} is outside {prefix}"),
    }
}

use crate::util::sha256_hex;

/// Python repr of a sorted list of str.
fn format_quoted_list(items: &[&str]) -> String {
    let parts: Vec<String> = items.iter().map(|s| quote_repr(s)).collect();
    format!("[{}]", parts.join(", "))
}

/// Options for build().
pub struct Options<'a> {
    pub min_launcher_version: &'a str,
    pub versions_rs: Option<&'a Path>,
    pub allow_no_ffmpeg: bool,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            min_launcher_version: DEFAULT_MIN_LAUNCHER_VERSION,
            versions_rs: None,
            allow_no_ffmpeg: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ManifestFile {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
    pub executable: bool,
    /// The zstd compressed asset, its size and sha256.
    pub zurl: String,
    pub zsize: u64,
    pub zsha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub full_tree: bool,
    pub min_launcher_version: String,
    #[serde(with = "ordered_map")]
    pub platforms: Vec<(String, Vec<ManifestFile>)>,
    /// Size of each platform archive, so the launcher can take it when the
    /// changed files are not smaller.
    #[serde(with = "ordered_map")]
    pub archive_sizes: Vec<(String, u64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bake_versions: Option<BTreeMap<String, u64>>,
}

impl ReleaseManifest {
    pub fn dumps(&self) -> String {
        json::to_string(self, Style::indent(2)).expect("manifest writes")
    }
}

/// Build the manifest. A missing archive leaves its platform out with a
/// note on stderr; anything else wrong is an error.
pub fn build(dist: &Path, tag: &str, repo: &str, opts: &Options) -> Result<ReleaseManifest> {
    let base_url = format!("https://github.com/{repo}/releases/download/{tag}");
    let mut platforms = Vec::new();
    let mut archive_sizes = Vec::new();
    for plat in PLATFORMS {
        let path = dist.join(plat.archive);
        if !path.is_file() {
            eprintln!("note: {} missing, {} left out", plat.archive, plat.id);
            continue;
        }
        let members = install_members(plat, &path)?;
        let mut files: Vec<(String, ManifestFile)> = Vec::new();
        let mut seen = HashSet::new();
        let mut assets = HashSet::new();
        for (rel, m) in members {
            seen.insert(rel.clone());
            let sha = sha256_hex(&m.data);
            // Every file has its own asset, so an update never falls back
            // to the full archive for want of a download. The old url field
            // is left out: a v0.2.0 launcher reads it as empty and takes the
            // archive, which is smaller than its uncompressed files.
            let asset = asset_name(plat, &rel);
            if !assets.insert(asset.clone()) {
                bail!("{}: two files share the asset {asset}", plat.archive);
            }
            let asset_path = dist.join(&asset);
            if !asset_path.is_file() {
                bail!("{asset} missing for {rel}: every file needs its own asset");
            }
            let zdata = std::fs::read(&asset_path)?;
            let unpacked = zstd::stream::decode_all(&zdata[..])
                .with_context(|| format!("{asset} is not zstd"))?;
            if sha256_hex(&unpacked) != sha {
                bail!("{asset} differs from {rel} in {}", plat.archive);
            }
            files.push((
                rel.clone(),
                ManifestFile {
                    rel_path: rel,
                    sha256: sha,
                    size: m.data.len() as u64,
                    executable: m.executable,
                    zurl: format!("{base_url}/{asset}"),
                    zsize: zdata.len() as u64,
                    zsha256: sha256_hex(&zdata),
                },
            ));
        }
        let mut missing: Vec<&str> = plat
            .required
            .iter()
            .copied()
            .filter(|r| !(opts.allow_no_ffmpeg && plat.optional.contains(r)))
            .filter(|r| !seen.contains(*r))
            .collect();
        missing.sort();
        if !missing.is_empty() {
            bail!("{} lacks {}", plat.archive, format_quoted_list(&missing));
        }
        // A per-file asset the archive does not hold would be uploaded for
        // nothing, and is most likely left from another build.
        let prefix = format!("openbf-{}-", plat.id);
        let mut stray: Vec<String> = std::fs::read_dir(dist)?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&prefix) && !assets.contains(n))
            .collect();
        stray.sort();
        if !stray.is_empty() {
            let stray: Vec<&str> = stray.iter().map(|s| s.as_str()).collect();
            bail!(
                "{} holds no file for {}",
                plat.archive,
                format_quoted_list(&stray)
            );
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        archive_sizes.push((plat.id.to_string(), std::fs::metadata(&path)?.len()));
        platforms.push((
            plat.id.to_string(),
            files.into_iter().map(|(_, e)| e).collect(),
        ));
    }
    let bake_versions = match opts.versions_rs.filter(|p| p.is_file()) {
        Some(v) => Some(parse_bake_versions(v)?),
        None => None,
    };
    Ok(ReleaseManifest {
        version: tag.to_string(),
        full_tree: true,
        min_launcher_version: opts.min_launcher_version.to_string(),
        platforms,
        archive_sizes,
        bake_versions,
    })
}

/// A CPython file as v0.2.0 bundled them: bin/python/... or its licences.
/// Releases after v0.2.0 ship none, so the manifest never lists one.
pub fn bundles_python(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    parts.windows(2).any(|w| w == ["bin", "python"])
        || parts.windows(2).any(|w| w == ["licenses", "cpython"])
        || parts.last() == Some(&"CPYTHON_LICENSE.txt")
}

/// cargo xtask release manifest DIST TAG REPO [options]
pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    let allow_no_ffmpeg = a.flag("--allow-no-ffmpeg");
    let min = a
        .value("--min-launcher-version")?
        .unwrap_or_else(|| DEFAULT_MIN_LAUNCHER_VERSION.to_string());
    let versions_rs = a
        .value("--versions-rs")?
        .map(PathBuf::from)
        .unwrap_or_else(default_versions_rs);
    let pos = a.positional(3, "DIST TAG REPO")?;
    let dist = PathBuf::from(&pos[0]);
    let opts = Options {
        min_launcher_version: &min,
        versions_rs: Some(&versions_rs),
        allow_no_ffmpeg,
    };
    let manifest = match build(&dist, &pos[1], &pos[2], &opts) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return Ok(1);
        }
    };
    let out = dist.join("release-manifest.json");
    std::fs::write(&out, manifest.dumps() + "\n")?;
    for (plat, files) in &manifest.platforms {
        let zurls = files.iter().filter(|f| !f.zurl.is_empty()).count();
        let zbytes: u64 = files.iter().map(|f| f.zsize).sum();
        println!(
            "{plat}: {} files, {zurls} with zurl, {zbytes} compressed bytes",
            files.len()
        );
    }
    Ok(0)
}

/// cargo xtask release check-manifest PATH: the manifest lists exactly the
/// three release platforms.
pub fn check(args: Vec<String>) -> Result<i32> {
    let path = Args::new(args).positional(1, "MANIFEST")?.remove(0);
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?;
    let m: serde_json::Value = serde_json::from_str(&text)?;
    let got: Vec<String> = match m.get("platforms").and_then(|p| p.as_object()) {
        Some(p) => {
            let mut v: Vec<String> = p.keys().cloned().collect();
            v.sort();
            v
        }
        None => Vec::new(),
    };
    let mut want: Vec<&str> = PLATFORMS.iter().map(|p| p.id).collect();
    want.sort();
    if got != want {
        let got: Vec<&str> = got.iter().map(|s| s.as_str()).collect();
        eprintln!(
            "manifest platforms {} != expected {}",
            format_quoted_list(&got),
            format_quoted_list(&want)
        );
        return Ok(1);
    }
    println!("manifest lists {}", want.join(", "));
    Ok(0)
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
