//! release smoke-check: verify a packed release archive.
//!
//! Structure, exec bits, the asset guard, no Python, the FFmpeg licence and
//! notice, the macOS icon, and with --run-binaries a live run of each tool.

use super::stage::{
    check_icns, layout_for, platform_arg, universal_newlines, Layout, BAD_EXT, MACOS_ICNS_REL,
};
use crate::util::{run_captured, Args};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// The bundled FFmpeg's licence and the source link its notice must carry.
pub const LGPL_MARKER: &str = "GNU LESSER GENERAL PUBLIC LICENSE";
pub const FFMPEG_SOURCE_MARKER: &str = "https://ffmpeg.org/releases/ffmpeg-";

pub fn check_ffmpeg_notices(license: &str, notice: &str, place: &str) -> Result<()> {
    if !license.contains(LGPL_MARKER) || !license.contains("Version 2.1") {
        bail!("{place}: FFmpeg licence is not the GNU LGPL 2.1 text");
    }
    if !notice.contains(FFMPEG_SOURCE_MARKER) {
        bail!("{place}: FFmpeg notice lacks the source link {FFMPEG_SOURCE_MARKER}");
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub struct SmokeResult {
    pub platform: String,
    pub file_count: usize,
    pub has_ffmpeg: bool,
}

fn has_dotdot(name: &str) -> bool {
    name.split('/').any(|c| c == "..")
}

fn is_zip(archive: &Path) -> bool {
    archive.to_string_lossy().ends_with(".zip")
}

fn strip_dot_slash(mut name: &str) -> &str {
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    name
}

/// Archive files: name -> (size, any exec bit). Refuses unsafe paths, links
/// and special entries.
pub fn list_members(archive: &Path) -> Result<BTreeMap<String, (u64, bool)>> {
    let mut members = BTreeMap::new();
    if is_zip(archive) {
        let mut zf = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
        for i in 0..zf.len() {
            let f = zf.by_index(i)?;
            let name = f.name().replace('\\', "/");
            if f.is_dir() || name.ends_with('/') {
                continue;
            }
            if name.starts_with('/') || has_dotdot(&name) {
                bail!("unsafe path in archive: {name}");
            }
            let mode = f.unix_mode().unwrap_or(0);
            if mode != 0 && !matches!(mode & 0o170000, 0 | 0o100000) {
                bail!("non-regular entry in zip: {name}");
            }
            members.insert(name, (f.size(), mode & 0o111 != 0));
        }
        return Ok(members);
    }
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
    let mut tar = tar::Archive::new(gz);
    for entry in tar.entries()? {
        let entry = entry?;
        let h = entry.header();
        let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let raw = raw.trim_end_matches('/').to_string();
        use tar::EntryType as T;
        match h.entry_type() {
            T::Directory => continue,
            T::XGlobalHeader => continue,
            T::Regular | T::Continuous | T::GNUSparse => {}
            _ => bail!("link or special entry in tar: {raw}"),
        }
        if raw.starts_with('/') || has_dotdot(&raw) {
            bail!("unsafe path in archive: {raw}");
        }
        let name = strip_dot_slash(&raw).to_string();
        if name.starts_with('/') || has_dotdot(&name) {
            bail!("unsafe path in archive: {name}");
        }
        let mode = h.mode().unwrap_or(0);
        members.insert(name, (entry.size(), mode & 0o111 != 0));
    }
    Ok(members)
}

/// One regular file's bytes from the archive.
pub fn read_member(archive: &Path, name: &str) -> Result<Vec<u8>> {
    let file_name = archive.file_name().unwrap_or_default().to_string_lossy();
    if is_zip(archive) {
        let mut zf = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
        let mut f = zf
            .by_name(name)
            .with_context(|| format!("{name} not found in {file_name}"))?;
        let mut out = Vec::new();
        f.read_to_end(&mut out)?;
        return Ok(out);
    }
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
    let mut tar = tar::Archive::new(gz);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let regular = matches!(
            entry.header().entry_type(),
            tar::EntryType::Regular | tar::EntryType::Continuous
        );
        if strip_dot_slash(&raw) == name && regular {
            let mut out = Vec::new();
            entry.read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    bail!("{name} not found in {file_name}")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What smoke_check_archive requires.
#[derive(Default, Clone, Copy)]
pub struct SmokeOpts {
    pub require_ffmpeg: bool,
    pub run_binaries: bool,
    pub require_icon: bool,
}

pub fn smoke_check_archive(platform: &str, archive: &Path, opts: SmokeOpts) -> Result<SmokeResult> {
    let lay = layout_for(platform)?;
    let sfx = lay.exe_suffix;
    let top = format!("{}/", lay.top_dir);
    let arc_name = archive
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let members = list_members(archive)?;

    // Asset guard and AppleDouble check across every member.
    for name in members.keys() {
        if !name.starts_with(&top) {
            bail!("archive member outside {top}: {name}");
        }
        let base = name.rsplit('/').next().unwrap_or(name);
        if base.starts_with("._") || base == ".DS_Store" {
            bail!("OS metadata litter in archive: {name}");
        }
        if BAD_EXT.is_match(base) {
            bail!("forbidden asset in archive: {name}");
        }
    }

    let notices = if lay.notices_rel.is_empty() {
        top.clone()
    } else {
        format!("{top}{}/", lay.notices_rel)
    };
    let bin = format!("{top}{}/", lay.bin_rel);
    let launcher_key = format!("{top}{}", lay.launcher_rel);
    let engine_key = format!("{bin}openbf-engine{sfx}");
    let bake_key = format!("{bin}openbf-bake{sfx}");
    let ffmpeg_key = format!("{bin}ffmpeg{sfx}");
    let licenses_key = format!("{notices}THIRD_PARTY_LICENSES.txt");

    // Releases carry no Python: refuse a bundled interpreter or its licences.
    let python_left: Vec<&String> = members
        .keys()
        .filter(|k| {
            k.starts_with(&format!("{bin}python/"))
                || k.starts_with(&format!("{notices}licenses/cpython/"))
                || **k == format!("{notices}licenses/CPYTHON_LICENSE.txt")
        })
        .take(3)
        .collect();
    if !python_left.is_empty() {
        bail!("archive {arc_name} still bundles Python: {python_left:?}");
    }

    let mut required = vec![
        launcher_key.clone(),
        engine_key.clone(),
        bake_key.clone(),
        licenses_key.clone(),
    ];
    let plist_key = format!("{top}Contents/Info.plist");
    let icns_key = format!("{top}{MACOS_ICNS_REL}");
    if platform == "macos-arm64" {
        required.push(plist_key.clone());
        if opts.require_icon {
            required.push(icns_key.clone());
        }
    }
    if opts.require_ffmpeg {
        required.push(ffmpeg_key.clone());
    }
    let missing: Vec<&String> = required
        .iter()
        .filter(|k| !members.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        bail!("archive {arc_name} missing required files: {missing:?}");
    }

    if platform == "macos-arm64" {
        let plist = text(&read_member(archive, &plist_key)?);
        let names_icon = plist.contains("<key>CFBundleIconFile</key>");
        if names_icon != members.contains_key(&icns_key) {
            bail!("Info.plist CFBundleIconFile and {MACOS_ICNS_REL} disagree in {arc_name}");
        }
        if members.contains_key(&icns_key) {
            check_icns(&read_member(archive, &icns_key)?, &icns_key)?;
        }
    }

    if lay.is_unix {
        let mut exec_required = vec![&launcher_key, &engine_key, &bake_key];
        if members.contains_key(&ffmpeg_key) {
            exec_required.push(&ffmpeg_key);
        }
        let not_exec: Vec<&&String> = exec_required.iter().filter(|k| !members[**k].1).collect();
        if !not_exec.is_empty() {
            bail!("archive {arc_name} missing executable bit on: {not_exec:?}");
        }
    }

    let has_ffmpeg = members.contains_key(&ffmpeg_key);
    if has_ffmpeg {
        let lic_key = format!("{notices}licenses/FFMPEG_LICENSE.LGPL");
        let notice_key = format!("{notices}licenses/FFMPEG_NOTICE.txt");
        let absent: Vec<&String> = [&lic_key, &notice_key]
            .into_iter()
            .filter(|k| !members.contains_key(*k))
            .collect();
        if !absent.is_empty() {
            bail!("archive {arc_name} bundles ffmpeg without {absent:?}");
        }
        check_ffmpeg_notices(
            &text(&read_member(archive, &lic_key)?),
            &text(&read_member(archive, &notice_key)?),
            &arc_name,
        )?;
        let tpl = text(&read_member(archive, &licenses_key)?);
        if !tpl.contains(FFMPEG_SOURCE_MARKER) {
            bail!("{licenses_key} lacks the FFmpeg notice and source link");
        }
    }

    if opts.run_binaries {
        run_launch_smoke(archive, platform, &lay)?;
    }
    Ok(SmokeResult {
        platform: platform.to_string(),
        file_count: members.len(),
        has_ffmpeg,
    })
}

/// Unpack the archive into dest (files and directories only).
fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    if is_zip(archive) {
        let mut zf = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
        zf.extract(dest)?;
        return Ok(());
    }
    let gz = flate2::read::GzDecoder::new(std::fs::File::open(archive)?);
    let mut tar = tar::Archive::new(gz);
    tar.unpack(dest)?;
    Ok(())
}

#[cfg(unix)]
fn make_exec(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_exec(_p: &Path) -> Result<()> {
    Ok(())
}

/// Run a tool for at most 30 seconds; a non-zero exit is an error.
fn run_ok(exe: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    let ran = run_captured(cmd, None, Duration::from_secs(30))?;
    if !ran.ok() {
        bail!(
            "{} {} failed ({:?}): {}",
            exe.display(),
            args.join(" "),
            ran.code,
            text(&ran.stderr).trim()
        );
    }
    Ok(text(&ran.stdout))
}

fn run_launch_smoke(archive: &Path, platform: &str, lay: &Layout) -> Result<()> {
    let tmp = tempfile::Builder::new()
        .prefix(&format!("openbf_smoke_{platform}_"))
        .tempdir()?;
    unpack(archive, tmp.path())?;
    let top = tmp.path().join(lay.top_dir);
    let sfx = lay.exe_suffix;
    let bin = top.join(lay.bin_rel);
    let launcher = top.join(lay.launcher_rel);
    let engine = bin.join(format!("openbf-engine{sfx}"));
    let bake = bin.join(format!("openbf-bake{sfx}"));
    if lay.is_unix {
        for exe in [&launcher, &engine, &bake] {
            make_exec(exe)?;
        }
    }
    let out = run_ok(&launcher, &["--version"])?;
    if !out.trim().starts_with("openbf-launcher ") {
        bail!("unexpected launcher --version output: {out:?}");
    }
    if run_ok(&engine, &["--list-extensions"])?.trim().is_empty() {
        bail!("openbf-engine --list-extensions produced empty output");
    }
    let out = run_ok(&bake, &["format-versions"])?;
    if !out.contains("\"groups\"") {
        bail!("unexpected bake format-versions output: {out:?}");
    }
    let ffmpeg = bin.join(format!("ffmpeg{sfx}"));
    if ffmpeg.is_file() {
        if lay.is_unix {
            make_exec(&ffmpeg)?;
        }
        let lic = run_ok(&ffmpeg, &["-hide_banner", "-L"])?;
        if !lic.contains("GNU Lesser General Public") {
            let head: String = lic.chars().take(200).collect();
            bail!("bundled ffmpeg is not LGPL: {head:?}");
        }
        if !run_ok(&ffmpeg, &["-hide_banner", "-encoders"])?.contains(" libvorbis ") {
            bail!("bundled ffmpeg has no libvorbis encoder");
        }
    }
    Ok(())
}

/// cargo xtask release smoke-check ...
pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    let platform = platform_arg(&mut a)?;
    let Some(archive) = a.value("--archive")? else {
        return crate::util::usage("the following arguments are required: --archive");
    };
    let opts = SmokeOpts {
        require_ffmpeg: a.flag("--require-ffmpeg"),
        run_binaries: a.flag("--run-binaries"),
        require_icon: a.flag("--require-icon"),
    };
    a.positional(0, "")?;
    let res = smoke_check_archive(&platform, Path::new(&archive), opts)?;
    println!(
        "smoke-check OK: {} ({} files, ffmpeg={})",
        res.platform,
        res.file_count,
        if res.has_ffmpeg { "yes" } else { "no" }
    );
    Ok(0)
}

/// Normalise a notice read from disk, for callers outside this module.
pub fn read_text_lossy(p: &Path) -> Result<String> {
    Ok(universal_newlines(&text(&std::fs::read(p)?)))
}
