//! The files `cargo xtask pack` lays out around the built game: the macOS
//! app bundle, the Linux desktop entry, and the checks run before a build.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// The packed game's own name, which the bundle and the entry use.
pub const APP_NAME: &str = "openbf";
/// The archive the game reads beside itself (pak::PAK_NAME).
pub const PAK_NAME: &str = "openbf.pak";

/// The bundle's Info.plist: the keys macOS reads for the game, its icon and
/// its type. Keys sorted, as plistlib wrote them.
pub fn info_plist() -> String {
    let keys = [
        ("CFBundleDisplayName", "OpenBF"),
        ("CFBundleExecutable", APP_NAME),
        ("CFBundleIconFile", "openbf.icns"),
        ("CFBundleIdentifier", "com.openbf.openbf"),
        ("CFBundleName", "OpenBF"),
        ("CFBundlePackageType", "APPL"),
    ];
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in keys {
        out.push_str(&format!("\t<key>{key}</key>\n\t<string>{value}</string>\n"));
    }
    out.push_str("\t<key>NSHighResolutionCapable</key>\n\t<true/>\n</dict>\n</plist>\n");
    out
}

/// The bundle's own paths: the app, the game, the archive beside the game,
/// and the icon in Resources.
pub struct BundlePaths {
    pub app: PathBuf,
    pub game: PathBuf,
    pub pak: PathBuf,
    pub icon: PathBuf,
}

pub fn bundle_paths(out: &Path) -> BundlePaths {
    let mut app = out.as_os_str().to_owned();
    app.push(".app");
    let app = PathBuf::from(app);
    let macos = app.join("Contents").join("MacOS");
    BundlePaths {
        game: macos.join(APP_NAME),
        pak: macos.join(PAK_NAME),
        icon: app.join("Contents").join("Resources").join("openbf.icns"),
        app,
    }
}

/// Move the tree `source` into `dest` without losing either side: what
/// `dest` lacks is moved in, a folder both have is merged, and a file both
/// have keeps `dest`'s copy. Returns the paths left in `source`, which is
/// removed once empty.
pub fn merge_into(source: &Path, dest: &Path) -> Result<Vec<PathBuf>> {
    if !dest.exists() {
        std::fs::rename(source, dest).with_context(|| dest.display().to_string())?;
        return Ok(Vec::new());
    }
    let mut names: Vec<_> = std::fs::read_dir(source)?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<std::io::Result<_>>()?;
    names.sort();
    let mut left = Vec::new();
    for name in names {
        let (src, dst) = (source.join(&name), dest.join(&name));
        if !dst.exists() {
            std::fs::rename(&src, &dst).with_context(|| dst.display().to_string())?;
        } else if src.is_dir() && dst.is_dir() {
            left.extend(merge_into(&src, &dst)?);
        } else {
            left.push(src);
        }
    }
    if left.is_empty() {
        std::fs::remove_dir(source)?;
    }
    Ok(left)
}

/// What setup writes beside the game and the bundle keeps beside it: the
/// build stamp, and the bake record the next pack reuses groups from.
pub const BESIDE_GAME: [&str; 2] = ["build_stamp.json", "bake_groups.json"];

/// `<out>.app`. When a flat game is at `out` (an older pack), the bundle
/// takes it: the game, openbf.pak, the files in [`BESIDE_GAME`] and
/// openbf_data/ go inside Contents/MacOS, because the game looks for its
/// archive and data beside itself. Otherwise the game must already be in
/// the bundle (setup writes it there). Packing again keeps the bundle's
/// openbf_data/; a flat one beside `out` is merged in. Without `icns` the
/// bundle keeps the icon it has.
/// Returns the paths of an old flat openbf_data/ that were not moved in.
pub fn build_app_bundle(out: &Path, icns: Option<&Path>) -> Result<(PathBuf, Vec<PathBuf>)> {
    let b = bundle_paths(out);
    let macos = b.game.parent().unwrap();
    std::fs::create_dir_all(macos)?;
    std::fs::create_dir_all(b.icon.parent().unwrap())?;
    std::fs::write(b.app.join("Contents").join("Info.plist"), info_plist())?;
    let dir = out.parent().unwrap_or(Path::new("."));
    if out.is_file() {
        std::fs::rename(out, &b.game).with_context(|| b.game.display().to_string())?;
        let flat_pak = dir.join(PAK_NAME);
        if flat_pak.exists() {
            std::fs::rename(&flat_pak, &b.pak)?;
        } else if b.pak.exists() {
            // The game is one file now and reads itself first.
            std::fs::remove_file(&b.pak)?;
        }
        for name in BESIDE_GAME {
            let (flat, inside) = (dir.join(name), macos.join(name));
            if flat.exists() {
                std::fs::rename(&flat, &inside)?;
            } else if inside.exists() {
                // Not the moved game's: a stale stamp or record misleads.
                std::fs::remove_file(&inside)?;
            }
        }
    } else if !b.game.is_file() {
        anyhow::bail!("no game at {} or {}", out.display(), b.game.display());
    }
    set_executable(&b.game)?;
    let flat_data = dir.join("openbf_data");
    let left = if flat_data.is_dir() {
        merge_into(&flat_data, &macos.join("openbf_data"))?
    } else {
        Vec::new()
    };
    if let Some(icns) = icns.filter(|p| p.is_file()) {
        std::fs::copy(icns, &b.icon)?;
    }
    Ok((b.app, left))
}

pub fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// The Linux application entry: the template with the game's path filled in.
pub fn desktop_entry(template: &str, game: &Path) -> String {
    template.replace("@EXE@", &game.display().to_string())
}

/// Why the ffmpeg at `ffmpeg` cannot make the bake's OGGs, from the text of
/// `ffmpeg -hide_banner -encoders`. ffmpeg's own `vorbis` encoder makes
/// other bytes, so it is never a fallback.
pub fn vorbis_problem(encoders: &str, macos: bool) -> Option<String> {
    let has = encoders.lines().any(|line| {
        let mut words = line.split_whitespace();
        matches!((words.next(), words.next()), (Some(flags), Some("libvorbis")) if flags.starts_with('A'))
    });
    if has {
        return None;
    }
    Some(format!(
        "ffmpeg has no libvorbis encoder, and the bake encodes speech and effects to OGG with it. {}",
        ffmpeg_fix(macos)
    ))
}

pub fn ffmpeg_fix(macos: bool) -> &'static str {
    if macos {
        "On macOS: `brew install ffmpeg-full` (plain `brew install ffmpeg` has no libvorbis), then put \
         `$(brew --prefix ffmpeg-full)/bin` first on PATH."
    } else {
        "Install an ffmpeg whose `ffmpeg -encoders` lists libvorbis."
    }
}

/// Why the Windows game build would stop for want of CMake: the bundled VR
/// extension builds the OpenXR loader with it. Other systems and builds
/// without VR need none.
pub fn cmake_problem(
    windows: bool,
    builds_game: bool,
    no_vr: bool,
    has_cmake: bool,
) -> Option<String> {
    if !windows || !builds_game || no_vr || has_cmake {
        return None;
    }
    Some(
        "`cmake` is not on PATH. On Windows the game bundles OpenBF VR, whose OpenXR loader is \
         built with CMake. Install it with `winget install Kitware.CMake` and open a new terminal, \
         or build without VR: `cargo xtask pack --no-vr`."
            .to_owned(),
    )
}

/// Warnings, never refusals, for the Mac setups that make the bake much
/// slower. Pure: the caller measures everything.
pub fn mac_warnings(
    root: &Path,
    home: &Path,
    arm64_hardware: bool,
    rustc_host: Option<&str>,
    free_bytes: Option<u64>,
) -> Vec<String> {
    const FREE_GB: u64 = 30;
    let mut out = Vec::new();
    if let Some(host) = rustc_host.filter(|h| arm64_hardware && h.starts_with("x86_64")) {
        out.push(format!(
            "Rust builds for {host} on an Apple Silicon Mac: the bake runs under Rosetta, 2-3x \
             slower. Install Rust from https://rustup.rs in an arm64 Terminal."
        ));
    }
    let synced = [
        home.join("Desktop"),
        home.join("Documents"),
        home.join("Library").join("Mobile Documents"),
    ];
    if synced.iter().any(|f| root.starts_with(f)) {
        out.push(format!(
            "the checkout is in {}: with iCloud Drive on, macOS uploads (and may evict) the files \
             the build writes. A folder iCloud does not sync, such as ~/openbf, is much faster.",
            root.display()
        ));
    } else if root.starts_with("/Volumes") {
        out.push(format!(
            "the checkout is on an external volume ({}): the build reads and writes about 20-30 \
             GB; a folder on the internal disk is much faster.",
            root.display()
        ));
    }
    if let Some(free) = free_bytes.filter(|&f| f < FREE_GB * 1_000_000_000) {
        out.push(format!(
            "{} GB free; a first build needs about {FREE_GB} GB.",
            free / 1_000_000_000
        ));
    }
    out
}

/// The closing lines about the files just written.
pub fn summary(out: &Path, pak: &Path) -> Vec<String> {
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let gib = |n: u64| format!("{:.2} GiB", n as f64 / (1u64 << 30) as f64);
    if !pak.is_file() {
        return vec![format!(
            "done: {} ({}). Run it from anywhere; nothing else is needed beside it.",
            out.display(),
            gib(size(out))
        )];
    }
    let fat32 = if size(pak) >= 1u64 << 32 {
        format!("{PAK_NAME} is 4 GiB or more and FAT32 cannot hold such a file: keep this build on another filesystem.")
    } else {
        "FAT32 cannot hold a file of 4 GiB or more: keep this build on another filesystem."
            .to_owned()
    };
    vec![
        format!(
            "done: {} ({} MiB) and {} ({}). Run it from anywhere; keep the two files in the same folder.",
            out.display(),
            size(out) >> 20,
            pak.display(),
            gib(size(pak))
        ),
        fat32,
    ]
}

#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
