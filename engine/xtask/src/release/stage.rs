//! release stage: lay out, pack and export one platform's release bundle.
//!
//!     cargo xtask release stage --platform P --launcher F --engine F --bake F
//!         --licenses F --out-archive F --delta-dir D [--ffmpeg F
//!         --ffmpeg-license F --ffmpeg-notice F] [--stage-dir D] [--ad-hoc-sign]
//!         [--icns F]
//!
//! Releases ship only Rust binaries and FFmpeg: no Python. A BAD_EXT guard
//! keeps game data out, the bundled FFmpeg never ships without its LGPL text
//! and source notice, and the macOS bundle carries the launcher logo.
//! smoke.rs checks the packed archive.

use super::smoke::{check_ffmpeg_notices, read_text_lossy};
use crate::util::{usage, Args};
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

pub const PLATFORMS: [&str; 3] = ["linux-x64", "macos-arm64", "windows-x64"];

/// Game asset and OS-litter extensions that must never enter a bundle.
/// The same list as export_public's BAD_EXT (a test checks).
pub const BAD_EXT_ALTS: &str =
    "png|jpe?g|tga|dds|ktx2|glb|gltf|wav|ogg|vag|mp3|ron|lvl|iso|bin|elf|p2s|luac?|mvs|pak";

pub static BAD_EXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)\.({BAD_EXT_ALTS})$")).unwrap());

const MACOS_INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>OpenBF</string>
  <key>CFBundleDisplayName</key><string>OpenBF</string>
  <key>CFBundleIdentifier</key><string>org.openbf.launcher</string>
  <key>CFBundleExecutable</key><string>OpenBF</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
@ICON@</dict>
</plist>
"#;

// The launcher logo: openbf-launcher --write-app-icon DIR writes it from
// the launcher's own drawing code (launcher/src/icon_art.rs).
pub const MACOS_ICNS_REL: &str = "Contents/Resources/OpenBF.icns";
const MACOS_ICON_KEY: &str = "  <key>CFBundleIconFile</key><string>OpenBF.icns</string>\n";

/// macOS bundle seal written by codesign; uploaded on its own so delta
/// updates work.
pub const MACOS_CODE_RESOURCES_REL: &str = "Contents/_CodeSignature/CodeResources";

pub const HELP: &str = "\
release stage --platform P --launcher F --engine F --bake F --licenses F --out-archive F
              --delta-dir D [--ffmpeg F --ffmpeg-license F --ffmpeg-notice F]
              [--stage-dir D] [--ad-hoc-sign] [--icns F]
                                                  stage and pack one platform's release archive
release smoke-check --platform P --archive F [--require-ffmpeg] [--run-binaries]
                    [--require-icon]              verify a packed release archive";

pub fn macos_info_plist(with_icon: bool) -> String {
    MACOS_INFO_PLIST.replace("@ICON@", if with_icon { MACOS_ICON_KEY } else { "" })
}

/// Refuse anything that is not a whole .icns container.
pub fn check_icns(data: &[u8], place: &str) -> Result<()> {
    let be32 = |at: usize| u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    if data.len() < 16 || &data[..4] != b"icns" || be32(4) != data.len() {
        bail!("{place} is not an .icns file");
    }
    let mut at = 8;
    while at < data.len() {
        let size = if at + 8 <= data.len() {
            be32(at + 4)
        } else {
            0
        };
        if size < 8 || at + size > data.len() {
            bail!("{place} has a broken entry at byte {at}");
        }
        at += size;
    }
    Ok(())
}

/// Where things go in one platform's bundle.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub top_dir: &'static str,
    pub is_zip: bool,
    pub exe_suffix: &'static str,
    pub launcher_rel: &'static str,
    pub bin_rel: &'static str,
    /// "" when the notices sit at the top.
    pub notices_rel: &'static str,
    pub is_unix: bool,
}

pub fn layout_for(platform: &str) -> Result<Layout> {
    Ok(match platform {
        "windows-x64" => Layout {
            top_dir: "OpenBF",
            is_zip: true,
            exe_suffix: ".exe",
            launcher_rel: "OpenBF.exe",
            bin_rel: "bin",
            notices_rel: "",
            is_unix: false,
        },
        "linux-x64" => Layout {
            top_dir: "OpenBF",
            is_zip: false,
            exe_suffix: "",
            launcher_rel: "OpenBF",
            bin_rel: "bin",
            notices_rel: "",
            is_unix: true,
        },
        "macos-arm64" => Layout {
            top_dir: "OpenBF.app",
            is_zip: false,
            exe_suffix: "",
            launcher_rel: "Contents/MacOS/OpenBF",
            bin_rel: "Contents/Resources/bin",
            notices_rel: "Contents/Resources",
            is_unix: true,
        },
        _ => bail!("unsupported platform: {platform}"),
    })
}

fn copy_file(src: &Path, dst: &Path, executable: bool) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src, dst)
        .with_context(|| format!("copying {} to {}", src.display(), dst.display()))?;
    set_mode(dst, executable)
}

#[cfg(unix)]
fn set_mode(path: &Path, executable: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _executable: bool) -> Result<()> {
    Ok(())
}

/// Any execute bit set (never on Windows, as os.name == "nt" was).
pub fn has_exec_bit(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

/// Python's universal newlines: \r\n and \r read as \n.
pub fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Every path under root (not root itself), symlinks not followed, sorted.
pub fn walk(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("listing {}", dir.display()))?
        {
            let p = entry?.path();
            if std::fs::symlink_metadata(&p)?.is_dir() {
                todo.push(p.clone());
            }
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

fn rel_posix(p: &Path, base: &Path) -> String {
    let rel = p.strip_prefix(base).unwrap_or(p);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Refuse any BAD_EXT game asset, AppleDouble litter, or symlink in root.
pub fn assert_clean_staged_tree(root: &Path) -> Result<()> {
    let mut bad = Vec::new();
    for p in walk(root)? {
        let rel = rel_posix(&p, root);
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        let meta = std::fs::symlink_metadata(&p)?;
        if meta.file_type().is_symlink() {
            bad.push(format!("symlink not allowed: {rel}"));
        } else if name.starts_with("._") || name == ".DS_Store" {
            bad.push(format!("OS metadata litter not allowed: {rel}"));
        } else if meta.is_file() {
            if let Some(m) = BAD_EXT.find(&name) {
                bad.push(format!("forbidden asset extension ({}): {rel}", m.as_str()));
            }
        }
    }
    if !bad.is_empty() {
        bail!("staged tree failed asset guard:\n  {}", bad.join("\n  "));
    }
    Ok(())
}

/// Zip of stage_parent/top, files only, sorted, deflate level 6, fixed date.
pub fn pack_zip(stage_parent: &Path, top: &str, out: &Path) -> Result<()> {
    use zip::write::FileOptions;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut entries = Vec::new();
    for p in walk(&stage_parent.join(top))? {
        if std::fs::symlink_metadata(&p)?.is_file() {
            entries.push((rel_posix(&p, stage_parent), p));
        }
    }
    entries.sort();
    let date = zip::DateTime::from_date_and_time(2025, 1, 1, 0, 0, 0).unwrap();
    let mut zw = zip::ZipWriter::new(std::fs::File::create(out)?);
    for (rel, p) in entries {
        let lower = p.to_string_lossy().to_lowercase();
        let exec = lower.ends_with(".exe")
            || lower.ends_with(".dll")
            || has_exec_bit(&std::fs::metadata(&p)?);
        let opts = FileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(6))
            .last_modified_time(date)
            .unix_permissions(if exec { 0o755 } else { 0o644 });
        zw.start_file(rel, opts)?;
        zw.write_all(&std::fs::read(&p)?)?;
    }
    zw.finish()?;
    Ok(())
}

/// Release tar entries: 2025-01-01 mtime, root owner with no names.
pub const TAR_MTIME: u64 = 1_735_689_600;

/// One ustar header, field for field as Python's tarfile writes it.
pub fn ustar_header(name: &str, is_dir: bool, mode: u32, size: u64) -> Result<[u8; 512]> {
    let name = if is_dir {
        format!("{name}/")
    } else {
        name.to_string()
    };
    // Deliberate: Python wrote a PAX header past 100 bytes. No release
    // path comes close, so refuse rather than write a long-name header.
    if name.len() > 100 {
        bail!("archive path longer than 100 bytes: {name}");
    }
    let mut h = [0u8; 512];
    let put =
        |h: &mut [u8; 512], at: usize, bytes: &[u8]| h[at..at + bytes.len()].copy_from_slice(bytes);
    let oct = |n: u64, width: usize| format!("{n:0w$o}\0", w = width - 1);
    put(&mut h, 0, name.as_bytes());
    put(&mut h, 100, oct(mode as u64, 8).as_bytes());
    put(&mut h, 108, oct(0, 8).as_bytes());
    put(&mut h, 116, oct(0, 8).as_bytes());
    put(&mut h, 124, oct(size, 12).as_bytes());
    put(&mut h, 136, oct(TAR_MTIME, 12).as_bytes());
    put(&mut h, 148, b"        ");
    h[156] = if is_dir { b'5' } else { b'0' };
    put(&mut h, 257, b"ustar\x0000");
    // Device numbers stay empty for files and folders, as tarfile leaves them.
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    put(&mut h, 148, format!("{sum:06o}\0 ").as_bytes());
    Ok(h)
}

/// The uncompressed tar of stage_parent/top: directories and files sorted
/// by path, the same bytes Python's tarfile wrote.
pub fn tar_bytes(stage_parent: &Path, top: &str) -> Result<Vec<u8>> {
    let top_path = stage_parent.join(top);
    let mut items = vec![(rel_posix(&top_path, stage_parent), top_path.clone(), true)];
    for p in walk(&top_path)? {
        let is_dir = std::fs::symlink_metadata(&p)?.is_dir();
        items.push((rel_posix(&p, stage_parent), p, is_dir));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (rel, p, is_dir) in items {
        if is_dir {
            out.extend_from_slice(&ustar_header(&rel, true, 0o755, 0)?);
            continue;
        }
        let data = std::fs::read(&p)?;
        let exec = has_exec_bit(&std::fs::metadata(&p)?);
        let mode = if exec { 0o755 } else { 0o644 };
        out.extend_from_slice(&ustar_header(&rel, false, mode, data.len() as u64)?);
        out.extend_from_slice(&data);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    // Two zero blocks, then pad to a 20-block record.
    out.resize(out.len() + 1024, 0);
    out.resize(out.len().next_multiple_of(10240), 0);
    Ok(out)
}

pub fn pack_tar_gz(stage_parent: &Path, top: &str, out: &Path) -> Result<()> {
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tar = tar_bytes(stage_parent, top)?;
    let mut gz = flate2::GzBuilder::new()
        .mtime(TAR_MTIME as u32)
        .write(std::fs::File::create(out)?, flate2::Compression::best());
    gz.write_all(&tar)?;
    gz.finish()?;
    Ok(())
}

/// Signs one path for macOS (codesign --force --sign - PATH).
pub type Signer<'a> = &'a dyn Fn(&Path) -> Result<()>;

pub fn codesign(target: &Path) -> Result<()> {
    let st = Command::new("codesign")
        .args(["--force", "--sign", "-"])
        .arg(target)
        .status()
        .context("running codesign")?;
    if !st.success() {
        bail!("codesign failed on {}", target.display());
    }
    Ok(())
}

/// What to stage. Paths are the build outputs; ffmpeg is optional.
pub struct StageInputs<'a> {
    pub platform: &'a str,
    pub launcher: &'a Path,
    pub engine: &'a Path,
    pub bake: &'a Path,
    pub licenses: &'a Path,
    pub out_archive: &'a Path,
    pub delta_dir: &'a Path,
    pub ffmpeg: Option<&'a Path>,
    pub ffmpeg_license: Option<&'a Path>,
    pub ffmpeg_notice: Option<&'a Path>,
    pub stage_parent: Option<&'a Path>,
    /// Some(signer) signs the macOS bundle (ad hoc in CI).
    pub sign: Option<Signer<'a>>,
    pub icns: Option<&'a Path>,
}

pub fn stage_release(inp: &StageInputs) -> Result<PathBuf> {
    let plat = inp.platform;
    let lay = layout_for(plat)?;
    let sfx = lay.exe_suffix;
    for (label, p) in [
        ("launcher", inp.launcher),
        ("engine", inp.engine),
        ("bake", inp.bake),
        ("licenses", inp.licenses),
    ] {
        if !p.is_file() {
            bail!("missing {label}: {}", p.display());
        }
    }
    if let Some(icns) = inp.icns {
        if plat != "macos-arm64" {
            bail!("--icns is for the macOS bundle only");
        }
        if !icns.is_file() {
            bail!("missing icns: {}", icns.display());
        }
        check_icns(&std::fs::read(icns)?, &icns.display().to_string())?;
    }
    let mut ff_files = None;
    if let Some(ff) = inp.ffmpeg {
        if !ff.is_file() {
            bail!("missing ffmpeg: {}", ff.display());
        }
        // LGPL: the binary never ships without its licence and source notice.
        let (Some(lic), Some(notice)) = (inp.ffmpeg_license, inp.ffmpeg_notice) else {
            bail!("bundling ffmpeg needs --ffmpeg-license and --ffmpeg-notice");
        };
        check_ffmpeg_notices(
            &read_text_lossy(lic)?,
            &read_text_lossy(notice)?,
            "staging inputs",
        )?;
        ff_files = Some((ff, lic, notice));
    }

    let tmp_holder;
    let stage_parent = match inp.stage_parent {
        Some(p) => {
            if p.exists() {
                std::fs::remove_dir_all(p)?;
            }
            std::fs::create_dir_all(p)?;
            p.to_path_buf()
        }
        None => {
            tmp_holder = tempfile::Builder::new()
                .prefix(&format!("openbf_stage_{plat}_"))
                .tempdir()?;
            tmp_holder.path().to_path_buf()
        }
    };

    let top = stage_parent.join(lay.top_dir);
    let bin_dir = top.join(lay.bin_rel);
    let notices_dir = if lay.notices_rel.is_empty() {
        top.clone()
    } else {
        top.join(lay.notices_rel)
    };
    let licenses_subdir = notices_dir.join("licenses");
    std::fs::create_dir_all(&bin_dir)?;
    std::fs::create_dir_all(&licenses_subdir)?;

    let launcher_dst = top.join(lay.launcher_rel);
    let engine_dst = bin_dir.join(format!("openbf-engine{sfx}"));
    let bake_dst = bin_dir.join(format!("openbf-bake{sfx}"));
    copy_file(inp.launcher, &launcher_dst, true)?;
    copy_file(inp.engine, &engine_dst, true)?;
    copy_file(inp.bake, &bake_dst, true)?;

    if plat == "macos-arm64" {
        let plist = top.join("Contents/Info.plist");
        std::fs::create_dir_all(plist.parent().unwrap())?;
        std::fs::write(&plist, macos_info_plist(inp.icns.is_some()))?;
        if let Some(icns) = inp.icns {
            // Before codesign, so the seal covers it.
            copy_file(icns, &top.join(MACOS_ICNS_REL), false)?;
        }
    }

    let mut ffmpeg_dst = None;
    if let Some((ff, lic, notice)) = ff_files {
        let dst = bin_dir.join(format!("ffmpeg{sfx}"));
        copy_file(ff, &dst, true)?;
        copy_file(lic, &licenses_subdir.join("FFMPEG_LICENSE.LGPL"), false)?;
        copy_file(notice, &licenses_subdir.join("FFMPEG_NOTICE.txt"), false)?;
        ffmpeg_dst = Some(dst);
    }

    // Third-party notices: Rust crates, plus FFmpeg's when bundled.
    let tpl = notices_dir.join("THIRD_PARTY_LICENSES.txt");
    copy_file(inp.licenses, &tpl, false)?;
    if let Some(notice) = inp.ffmpeg_notice {
        // The notice also goes in the one file players are pointed at.
        let text = std::fs::read_to_string(notice)
            .with_context(|| format!("reading {}", notice.display()))?;
        let mut add = format!(
            "\n\n{}\nThe GNU LGPL 2.1 text is in licenses/FFMPEG_LICENSE.LGPL.\n",
            universal_newlines(&text)
        );
        // Python's text mode wrote CRLF on a Windows host; keep that.
        if cfg!(windows) {
            add = add.replace('\n', "\r\n");
        }
        let mut f = std::fs::OpenOptions::new().append(true).open(&tpl)?;
        f.write_all(add.as_bytes())?;
    }

    assert_clean_staged_tree(&top)?;

    if let (Some(sign), "macos-arm64") = (inp.sign, plat) {
        let mut targets = vec![engine_dst.clone(), bake_dst.clone()];
        targets.extend(ffmpeg_dst.clone());
        targets.push(launcher_dst.clone());
        targets.push(top.clone());
        for t in &targets {
            sign(t)?;
        }
    }

    if lay.is_zip {
        pack_zip(&stage_parent, lay.top_dir, inp.out_archive)?;
    } else {
        pack_tar_gz(&stage_parent, lay.top_dir, inp.out_archive)?;
    }

    // Per-file delta assets, named as cargo xtask release manifest expects.
    let delta = inp.delta_dir;
    std::fs::create_dir_all(delta)?;
    let asset = |name: &str| delta.join(format!("openbf-{plat}-{name}"));
    copy_file(&launcher_dst, &asset(&format!("OpenBF{sfx}")), true)?;
    copy_file(&engine_dst, &asset(&format!("openbf-engine{sfx}")), true)?;
    copy_file(&bake_dst, &asset(&format!("openbf-bake{sfx}")), true)?;
    if let Some(ff) = &ffmpeg_dst {
        copy_file(ff, &asset(&format!("ffmpeg{sfx}")), true)?;
    }
    // Lists our crate versions, so it changes every release; without its
    // own asset every update would be a full download.
    copy_file(&tpl, &asset("THIRD_PARTY_LICENSES.txt"), false)?;
    if plat == "macos-arm64" {
        // The seal changes with any file, so it is uploaded on its own too.
        let code_res = top.join(MACOS_CODE_RESOURCES_REL);
        if code_res.is_file() {
            copy_file(&code_res, &asset("CodeResources"), false)?;
        } else if inp.sign.is_some() {
            bail!(
                "codesign did not write {}/{MACOS_CODE_RESOURCES_REL}",
                lay.top_dir
            );
        }
    }
    Ok(inp.out_archive.to_path_buf())
}

fn path_opt(a: &mut Args, name: &str) -> Result<Option<PathBuf>> {
    Ok(a.value(name)?.map(PathBuf::from))
}

fn path_req(a: &mut Args, name: &str) -> Result<PathBuf> {
    match path_opt(a, name)? {
        Some(p) => Ok(p),
        None => usage(format!("the following arguments are required: {name}")),
    }
}

pub fn platform_arg(a: &mut Args) -> Result<String> {
    let plat = path_req(a, "--platform")?.to_string_lossy().into_owned();
    if !PLATFORMS.contains(&plat.as_str()) {
        return usage(format!(
            "--platform: invalid choice: '{plat}' (choose from {})",
            PLATFORMS.join(", ")
        ));
    }
    Ok(plat)
}

/// cargo xtask release stage ...
pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    let platform = platform_arg(&mut a)?;
    let launcher = path_req(&mut a, "--launcher")?;
    let engine = path_req(&mut a, "--engine")?;
    let bake = path_req(&mut a, "--bake")?;
    let licenses = path_req(&mut a, "--licenses")?;
    let out_archive = path_req(&mut a, "--out-archive")?;
    let delta_dir = path_req(&mut a, "--delta-dir")?;
    let ffmpeg_license = path_opt(&mut a, "--ffmpeg-license")?;
    let ffmpeg_notice = path_opt(&mut a, "--ffmpeg-notice")?;
    let ffmpeg = path_opt(&mut a, "--ffmpeg")?;
    let stage_dir = path_opt(&mut a, "--stage-dir")?;
    let icns = path_opt(&mut a, "--icns")?;
    let ad_hoc = a.flag("--ad-hoc-sign");
    a.positional(0, "")?;
    stage_release(&StageInputs {
        platform: &platform,
        launcher: &launcher,
        engine: &engine,
        bake: &bake,
        licenses: &licenses,
        out_archive: &out_archive,
        delta_dir: &delta_dir,
        ffmpeg: ffmpeg.as_deref(),
        ffmpeg_license: ffmpeg_license.as_deref(),
        ffmpeg_notice: ffmpeg_notice.as_deref(),
        stage_parent: stage_dir.as_deref(),
        sign: ad_hoc.then_some(&codesign as Signer),
        icns: icns.as_deref(),
    })?;
    println!("staged {platform} -> {}", out_archive.display());
    Ok(0)
}
