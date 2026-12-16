//! Icons and shortcuts after a successful setup, all best effort.
//!
//! The game's icon is the clone trooper's helmet, drawn from the player's own
//! build: the launcher runs the built game's `--render-icon` once the pack is
//! written (it reads the baked trooper out of openbf.pak) and keeps the result
//! in `openbf_data/icons/` as `openbf.png` (256 px) and `openbf.ico`. The game
//! window loads that PNG as its icon (`game::icon::window_icon`).
//!
//! With "Desktop shortcut" on (the default) a release install also gets:
//! - Linux: `openbf.desktop` (runs the launcher, matches the game window's
//!   app id `openbf`) and a hidden `openbf-launcher.desktop` (matches the
//!   launcher window), with hicolor icons, under `$XDG_DATA_HOME`.
//! - Windows: a Start Menu `openbf.lnk` to the launcher with the helmet .ico,
//!   made by one PowerShell call (WScript.Shell), only when it is missing or
//!   the icon changed.
//! - macOS: nothing here; the app bundle carries the launcher logo.
//!
//! Any failure only logs a line. A development checkout skips the shortcuts
//! unless `OPENBF_DESKTOP_ENTRY=1` (scripts/install_linux.sh covers it there).

use crate::icon_art::{box_down, decode_square_rgba, encode_png, ico, logo_rgba};
use crate::paths::LauncherPaths;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Folder under `openbf_data/` that holds the rendered helmet.
pub const ICON_DIR: &str = "icons";
/// The helmet master and its Windows container.
pub const HELMET_PNG: &str = "openbf.png";
pub const HELMET_ICO: &str = "openbf.ico";
/// Edge of the rendered helmet, pixels.
pub const HELMET_SIZE: u32 = 256;
/// Icon theme and .ico sizes, each a whole fraction of [`HELMET_SIZE`].
pub const SIZES: [u32; 5] = [16, 32, 64, 128, 256];
/// Line that marks a desktop entry as the launcher's own.
pub const ENTRY_MARK: &str = "X-OpenBF-Launcher=true";
/// Longest wait for the helmet render.
const RENDER_TIMEOUT: Duration = Duration::from_secs(120);
/// Forces the shortcuts in a development checkout.
pub const FORCE_ENV: &str = "OPENBF_DESKTOP_ENTRY";

/// Render the helmet and install the shortcuts. Never fails.
pub fn after_setup(paths: &LauncherPaths, shortcuts: bool, log: &dyn Fn(&str)) {
    let dir = paths.data_dir.join(ICON_DIR);
    let helmet = render_helmet(&paths.game_out, &dir, log);
    let ico_changed = helmet
        .as_deref()
        .map(|rgba| write_helmet_ico(&dir, rgba, log))
        .unwrap_or(false);
    if !shortcuts {
        log("Desktop shortcut: off in Options");
        return;
    }
    let forced = std::env::var(FORCE_ENV).is_ok_and(|v| v == "1");
    if !paths.is_bundled_release() && !forced {
        log("Desktop shortcut: skipped in a development checkout");
        return;
    }
    let Some(exec) = entry_exe(paths) else {
        log("Desktop shortcut: the launcher's path is unknown");
        return;
    };
    #[cfg(target_os = "linux")]
    match xdg_data_home() {
        Some(home) => match install_linux(&home, &exec, helmet.as_deref()) {
            Ok(note) => log(&format!("Desktop shortcut: {note}")),
            Err(e) => log(&format!("Desktop shortcut: not written ({e})")),
        },
        None => log("Desktop shortcut: no XDG_DATA_HOME or HOME"),
    }
    #[cfg(target_os = "windows")]
    windows_shortcut(&exec, &dir.join(HELMET_ICO), ico_changed, log);
    #[cfg(not(target_os = "windows"))]
    let _ = ico_changed;
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let _ = exec;
}

/// Run `game --render-icon` into `dir` and return the 256 px RGBA. A failed
/// render keeps and returns an earlier one.
fn render_helmet(game: &Path, dir: &Path, log: &dyn Fn(&str)) -> Option<Vec<u8>> {
    let out = dir.join(HELMET_PNG);
    if let Err(e) = std::fs::create_dir_all(dir) {
        log(&format!("Game icon: cannot create {} ({e})", dir.display()));
        return None;
    }
    let tmp = dir.join("openbf.render.png");
    let _ = std::fs::remove_file(&tmp);
    let started = Instant::now();
    let mut cmd = Command::new(game);
    // The working folder has no assets_baked/, so the game reads its pack.
    cmd.arg("--render-icon")
        .arg(&tmp)
        .arg("--size")
        .arg(HELMET_SIZE.to_string())
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::pipeline::hide_console(&mut cmd);
    let status = run_with_timeout(cmd, RENDER_TIMEOUT);
    let secs = started.elapsed().as_secs_f32();
    let fresh = std::fs::read(&tmp)
        .ok()
        .and_then(|b| decode_square_rgba(&b).map(|d| (b, d)));
    let _ = std::fs::remove_file(&tmp);
    match (status, fresh) {
        (Ok(()), Some((bytes, (rgba, HELMET_SIZE)))) => {
            if let Err(e) = std::fs::write(&out, bytes) {
                log(&format!("Game icon: not saved ({e})"));
            } else {
                log(&format!("Game icon: rendered in {secs:.1} s"));
            }
            Some(rgba)
        }
        (status, _) => {
            let why = status.err().unwrap_or_else(|| "no usable picture".into());
            log(&format!(
                "Game icon: not rendered ({why}), keeping any earlier one"
            ));
            let (rgba, size) = decode_square_rgba(&std::fs::read(&out).ok()?)?;
            (size == HELMET_SIZE).then_some(rgba)
        }
    }
}

fn run_with_timeout(mut cmd: Command, limit: Duration) -> Result<(), String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start the game: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => return Ok(()),
            Ok(Some(st)) => return Err(format!("the game exited with {st}")),
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {} s", limit.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Each of [`SIZES`] scaled from the 256 px helmet.
pub fn helmet_sizes(rgba: &[u8]) -> Vec<(u32, Vec<u8>)> {
    SIZES
        .iter()
        .map(|&s| {
            let img = if s == HELMET_SIZE {
                rgba.to_vec()
            } else {
                box_down(rgba, HELMET_SIZE, HELMET_SIZE / s)
            };
            (s, img)
        })
        .collect()
}

/// The helmet for each OS under `dir`, from the rendered 256 px master:
/// `linux/hicolor/<N>x<N>/apps/openbf.png` (scripts/install_linux.sh installs
/// them), `windows/openbf.ico` (build_icon.rs embeds it through OPENBF_ICON)
/// and `macos/openbf.icns` (the app bundle's icon). The .icns keeps the
/// entries of 256 px and below, since the render is 256 px.
pub fn write_branding(master: &Path, dir: &Path) -> anyhow::Result<()> {
    use anyhow::Context;
    let bytes = std::fs::read(master).with_context(|| master.display().to_string())?;
    let (rgba, size) =
        decode_square_rgba(&bytes).context("the rendered icon is not a square PNG")?;
    anyhow::ensure!(
        size == HELMET_SIZE,
        "the rendered icon is {size} px, not {HELMET_SIZE}"
    );
    let sizes = helmet_sizes(&rgba);
    let png_of = |want: u32| {
        sizes
            .iter()
            .find(|(s, _)| *s == want)
            .map(|(s, img)| encode_png(img, *s))
    };
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (s, img) in &sizes {
        let rel = format!("linux/hicolor/{s}x{s}/apps/openbf.png");
        files.push((dir.join(rel), encode_png(img, *s)));
    }
    let ico_entries: Vec<(u32, Vec<u8>)> = sizes
        .iter()
        .map(|(s, img)| (*s, encode_png(img, *s)))
        .collect();
    files.push((dir.join("windows").join(HELMET_ICO), ico(&ico_entries)));
    let icns_entries: Vec<(&[u8; 4], Vec<u8>)> = crate::icon_art::ICNS_TYPES
        .iter()
        .filter_map(|&(kind, s)| png_of(s).map(|png| (kind, png)))
        .collect();
    files.push((
        dir.join("macos").join("openbf.icns"),
        crate::icon_art::icns(&icns_entries),
    ));
    for (path, data) in files {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| parent.display().to_string())?;
        }
        std::fs::write(&path, data).with_context(|| path.display().to_string())?;
    }
    Ok(())
}

/// Write `openbf.ico`; true when its bytes changed.
fn write_helmet_ico(dir: &Path, rgba: &[u8], log: &dyn Fn(&str)) -> bool {
    let entries: Vec<(u32, Vec<u8>)> = helmet_sizes(rgba)
        .into_iter()
        .map(|(s, img)| (s, encode_png(&img, s)))
        .collect();
    let bytes = ico(&entries);
    let path = dir.join(HELMET_ICO);
    if std::fs::read(&path).is_ok_and(|old| old == bytes) {
        return false;
    }
    match std::fs::write(&path, bytes) {
        Ok(()) => true,
        Err(e) => {
            log(&format!("Game icon: {} not written ({e})", path.display()));
            false
        }
    }
}

/// The launcher a shortcut should start: the install's top-level launcher
/// (it hands off to the current version), else this executable.
pub fn entry_exe(paths: &LauncherPaths) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let top = paths.install_root().join(exe.file_name()?);
    Some(if top.is_file() { top } else { exe })
}

/// `$XDG_DATA_HOME`, or `$HOME/.local/share`.
pub fn xdg_data_home() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        if p.is_absolute() {
            return Some(p);
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute()
        .then(|| home.join(".local").join("share"))
}

/// A path as one desktop-entry Exec argument (quoted when needed, then
/// escaped as a string value). None for a path with a line break.
pub fn exec_arg(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    if s.contains(['\n', '\r']) {
        return None;
    }
    let reserved = " \t\"'\\><~|&;$*?#()`";
    let quoted = if s.chars().any(|c| reserved.contains(c)) {
        let mut q = String::from("\"");
        for c in s.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    } else {
        s.to_owned()
    };
    Some(quoted.replace('\\', "\\\\").replace('%', "%%"))
}

/// The two desktop entries: the visible one (game icon, game window class)
/// and the hidden one that gives the launcher window its logo.
pub fn desktop_entries(exec: &Path) -> Option<[(&'static str, String); 2]> {
    let exec = exec_arg(exec)?;
    let main = format!(
        "[Desktop Entry]\nType=Application\nName=openbf\n\
         Comment=Play openbf, built from your own game files\nExec={exec}\n\
         Icon=openbf\nTerminal=false\nCategories=Game;\nStartupWMClass=openbf\n{ENTRY_MARK}\n"
    );
    let launcher = format!(
        "[Desktop Entry]\nType=Application\nName=openbf launcher\nExec={exec}\n\
         Icon=openbf-launcher\nTerminal=false\nNoDisplay=true\n\
         StartupWMClass=openbf-launcher\n{ENTRY_MARK}\n"
    );
    Some([
        ("openbf.desktop", main),
        ("openbf-launcher.desktop", launcher),
    ])
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("openbf-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// True when `path` is free to write: missing or one of ours.
fn ours_or_missing(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(text) => text.lines().any(|l| l.trim() == ENTRY_MARK),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Write the entries and hicolor icons under `data_home`. The helmet falls
/// back to the logo when none was rendered. An entry someone else wrote
/// (scripts/install_linux.sh) is kept.
pub fn install_linux(
    data_home: &Path,
    exec: &Path,
    helmet: Option<&[u8]>,
) -> std::io::Result<String> {
    let hicolor = data_home.join("icons").join("hicolor");
    let game_icons = match helmet {
        Some(rgba) => helmet_sizes(rgba),
        None => SIZES.iter().map(|&s| (s, logo_rgba(s))).collect(),
    };
    for (s, img) in game_icons {
        let apps = hicolor.join(format!("{s}x{s}")).join("apps");
        write_atomic(&apps.join("openbf.png"), &encode_png(&img, s))?;
        write_atomic(
            &apps.join("openbf-launcher.png"),
            &encode_png(&logo_rgba(s), s),
        )?;
    }
    let entries = desktop_entries(exec).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "launcher path not usable")
    })?;
    let apps = data_home.join("applications");
    let mut kept = Vec::new();
    for (name, text) in entries {
        let path = apps.join(name);
        if ours_or_missing(&path) {
            write_atomic(&path, text.as_bytes())?;
        } else {
            kept.push(name);
        }
    }
    let icon = if helmet.is_some() {
        "helmet"
    } else {
        "logo, no helmet yet"
    };
    let mut note = format!("{} ({icon})", apps.join("openbf.desktop").display());
    if !kept.is_empty() {
        note.push_str(&format!(
            "; kept {} not written by the launcher",
            kept.join(", ")
        ));
    }
    Ok(note)
}

/// Remove the launcher's own entries (Options toggle turned off).
pub fn remove_shortcuts(log: &dyn Fn(&str)) {
    #[cfg(target_os = "linux")]
    if let Some(home) = xdg_data_home() {
        for name in ["openbf.desktop", "openbf-launcher.desktop"] {
            let path = home.join("applications").join(name);
            if path.is_file() && ours_or_missing(&path) {
                match std::fs::remove_file(&path) {
                    Ok(()) => log(&format!("Desktop shortcut: removed {}", path.display())),
                    Err(e) => log(&format!("Desktop shortcut: {} kept ({e})", path.display())),
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(lnk) = start_menu_lnk() {
        if lnk.is_file() {
            match std::fs::remove_file(&lnk) {
                Ok(()) => log(&format!("Desktop shortcut: removed {}", lnk.display())),
                Err(e) => log(&format!("Desktop shortcut: {} kept ({e})", lnk.display())),
            }
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let _ = log;
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\openbf.lnk`.
pub fn start_menu_lnk_in(appdata: &Path) -> PathBuf {
    appdata
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("openbf.lnk")
}

#[cfg(target_os = "windows")]
fn start_menu_lnk() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| start_menu_lnk_in(Path::new(&a)))
}

/// The PowerShell call that writes the shortcut. Paths go in through the
/// environment, so no quoting is needed.
pub fn shortcut_command(lnk: &Path, target: &Path, icon: &Path) -> Command {
    const SCRIPT: &str =
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:OPENBF_LNK);\
        $s.TargetPath=$env:OPENBF_TARGET;$s.WorkingDirectory=$env:OPENBF_WORKDIR;\
        $s.IconLocation=$env:OPENBF_ICON_FILE+',0';$s.Save()";
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        SCRIPT,
    ])
    .env("OPENBF_LNK", lnk)
    .env("OPENBF_TARGET", target)
    .env("OPENBF_WORKDIR", target.parent().unwrap_or(Path::new(".")))
    .env("OPENBF_ICON_FILE", icon)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    cmd
}

#[cfg(target_os = "windows")]
fn windows_shortcut(exec: &Path, icon: &Path, icon_changed: bool, log: &dyn Fn(&str)) {
    let Some(lnk) = start_menu_lnk() else {
        log("Desktop shortcut: no APPDATA");
        return;
    };
    if lnk.is_file() && !icon_changed {
        return;
    }
    if let Some(parent) = lnk.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut cmd = shortcut_command(&lnk, exec, icon);
    crate::pipeline::hide_console(&mut cmd);
    match run_with_timeout(cmd, Duration::from_secs(30)) {
        Ok(()) => log(&format!("Desktop shortcut: {}", lnk.display())),
        Err(e) => log(&format!("Desktop shortcut: not written ({e})")),
    }
}

#[cfg(test)]
#[path = "app_icons_tests.rs"]
mod tests;
