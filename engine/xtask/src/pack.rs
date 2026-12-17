//! cargo xtask pack: a self-contained game from the copies you own.
//!
//! It builds `game`, `bake` and `openbf-launcher` (or takes `--game-bin`)
//! and runs the launcher's own setup (`openbf-launcher --headless-setup`),
//! so a developer build takes the same path as a player's. Then it lays out
//! the extras a checkout build has: the launcher and bake beside the game,
//! a Linux desktop entry or the macOS app bundle, and the helmet icon for
//! each OS in engine/branding_baked/.

mod bundle;

use crate::util::{repo_root, usage, Args};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const HELP: &str = "\
pack [--out dist/openbf] [--game-files PATH]... [--bf1-ps2 PATH ...] [--dlc DIR]
     [--baked DIR] [--missions DIR] [--rebake] [--bake-only] [--explain]
     [--visual-packs DIR] [--retail-audio] [--menu-font-core CORE.LVL]
     [--app-bundle | --no-app-bundle] [--bf2-only] [--no-vr] [--game-bin GAME]
     [--scan-only]
                                                  build the game from the copies you own (default
                                                  game files: iso/ and PC_swbf1_exe, PC_swbf2_exe)";

const EXE: &str = std::env::consts::EXE_SUFFIX;
const SOURCE_FLAGS: [&str; 6] = [
    "--bf1-ps2",
    "--bf1-xbox",
    "--bf1-pc",
    "--bf2-ps2",
    "--bf2-xbox",
    "--bf2-pc",
];

/// What the command line asked for.
#[derive(Debug, Default)]
struct Opts {
    out: PathBuf,
    game_files: Vec<PathBuf>,
    sources: Vec<(String, PathBuf)>,
    dlc: Option<PathBuf>,
    baked: PathBuf,
    missions: PathBuf,
    rebake: bool,
    bake_only: bool,
    visual_packs: Option<PathBuf>,
    retail_audio: bool,
    menu_font_core: Option<PathBuf>,
    app_bundle: bool,
    bf2_only: bool,
    no_vr: bool,
    game_bin: Option<PathBuf>,
    scan_only: bool,
}

fn parse(items: Vec<String>, root: &Path) -> Result<Opts> {
    let mut a = Args::new(items);
    let path = |v: Option<String>| v.map(PathBuf::from);
    let mut o = Opts {
        out: path(a.value("--out")?)
            .unwrap_or_else(|| root.join("dist").join(format!("openbf{EXE}"))),
        baked: path(a.value("--baked")?)
            .unwrap_or_else(|| root.join("engine").join("assets_baked")),
        missions: path(a.value("--missions")?)
            .unwrap_or_else(|| root.join("engine").join("missions")),
        dlc: path(a.value("--dlc")?),
        visual_packs: path(a.value("--visual-packs")?),
        menu_font_core: path(a.value("--menu-font-core")?).or_else(|| {
            std::env::var_os("OPENBF_MENU_FONT_CORE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        }),
        game_bin: path(a.value("--game-bin")?),
        rebake: a.flag("--rebake"),
        bake_only: a.flag("--bake-only"),
        retail_audio: a.flag("--retail-audio"),
        bf2_only: a.flag("--bf2-only"),
        no_vr: a.flag("--no-vr"),
        scan_only: a.flag("--scan-only"),
        ..Opts::default()
    };
    // The launcher always says which groups it bakes and why.
    a.flag("--explain");
    let bundle_on = a.flag("--app-bundle");
    let bundle_off = a.flag("--no-app-bundle");
    if bundle_on && bundle_off {
        return usage("--app-bundle and --no-app-bundle together");
    }
    o.app_bundle = bundle_on || (cfg!(target_os = "macos") && !bundle_off);
    o.game_files = a
        .values("--game-files")?
        .into_iter()
        .map(PathBuf::from)
        .collect();
    for flag in SOURCE_FLAGS {
        if let Some(p) = a.value(flag)? {
            o.sources.push((flag.to_owned(), PathBuf::from(p)));
        }
    }
    a.positional(0, "(none)")?;
    if o.no_vr && (o.game_bin.is_some() || o.bake_only) {
        return usage("--no-vr builds the game; it cannot apply to --game-bin or --bake-only");
    }
    if o.out.starts_with(root.join("engine")) || o.out.is_dir() {
        return usage(format!(
            "--out {} must be a file outside engine/",
            o.out.display()
        ));
    }
    if o.game_files.is_empty() && o.sources.is_empty() {
        o.game_files = default_game_files(root);
    }
    if o.visual_packs.is_none() && root.join("visual_packs").is_dir() {
        o.visual_packs = Some(root.join("visual_packs"));
    }
    Ok(o)
}

/// iso/ (or the main checkout's, in a worktree without one) and the
/// development PC install folders, those that exist.
fn default_game_files(root: &Path) -> Vec<PathBuf> {
    let mut iso = root.join("iso");
    if !iso.is_dir() {
        let common = crate::util::git(
            root,
            &[
                "rev-parse".into(),
                "--path-format=absolute".into(),
                "--git-common-dir".into(),
            ],
        );
        if let Ok(dir) = common {
            if let Some(main) = Path::new(dir.trim()).parent() {
                iso = main.join("iso");
            }
        }
    }
    [iso, root.join("PC_swbf1_exe"), root.join("PC_swbf2_exe")]
        .into_iter()
        .filter(|p| p.exists())
        .collect()
}

pub fn run(items: Vec<String>) -> Result<i32> {
    let root = repo_root();
    let o = parse(items, &root)?;
    let started = std::time::Instant::now();
    let tools = Tools::find(&root, &o)?;
    if o.scan_only {
        let mut cmd = Command::new(&tools.launcher);
        cmd.arg("--scan").args(&o.game_files);
        for (_, p) in &o.sources {
            cmd.arg(p);
        }
        return status(cmd, "openbf-launcher --scan");
    }

    let work = WorkDir::beside(&o.out)?;
    let out = setup_out(&o)?;
    // Bake only writes no game, so it hands setup none.
    let game = match (&tools.game, o.bake_only) {
        (Some(game), false) => Some(stripped_copy(game, &work.0)?),
        _ => None,
    };
    let branding = root.join("engine").join("branding_baked");
    let ico = branding.join("windows").join("openbf.ico");
    let icon_before = std::fs::read(&ico).ok();
    let mut cmd = setup_command(&tools, game.as_deref(), &o, &out, &branding);
    status(cmd, "openbf-launcher --headless-setup")?;
    // Windows reads the icon out of game.exe: when setup rendered a new or
    // changed icon, build again with it and pack that game (the bake is all
    // reused).
    let icon_changed = ico.is_file() && std::fs::read(&ico).ok() != icon_before;
    if cfg!(windows) && icon_changed && o.game_bin.is_none() && !o.bake_only {
        cargo_build(&root, &["-p", "game"], o.no_vr, &ico)?;
        let game = stripped_copy(tools.game.as_ref().unwrap(), &work.0)?;
        cmd = setup_command(&tools, Some(&game), &o, &out, &branding);
        status(cmd, "openbf-launcher --headless-setup")?;
    }
    drop(work);
    if o.bake_only {
        println!(
            "bake only: {} and {} are current; no game written",
            o.baked.display(),
            o.missions.display()
        );
        return Ok(0);
    }
    finish(&root, &o, &tools, &branding)?;
    let secs = started.elapsed().as_secs();
    println!("pack: total {:02}:{:02}", secs / 60, secs % 60);
    Ok(0)
}

/// The binaries a pack runs.
struct Tools {
    bake: PathBuf,
    launcher: PathBuf,
    game: Option<PathBuf>,
}

impl Tools {
    fn find(root: &Path, o: &Opts) -> Result<Tools> {
        let release = target_dir(root).join("release");
        let ico = root.join("engine/branding_baked/windows/openbf.ico");
        if o.scan_only {
            let release = cargo_build(root, &["-p", "launcher"], false, &ico)?;
            return Ok(Tools {
                bake: PathBuf::new(),
                launcher: release.join(format!("openbf-launcher{EXE}")),
                game: None,
            });
        }
        check_ffmpeg()?;
        warn_mac(root);
        let has_cmake = std::env::var_os("CMAKE").is_some() || on_path("cmake");
        let builds_game = o.game_bin.is_none() && !o.bake_only;
        if let Some(p) = bundle::cmake_problem(cfg!(windows), builds_game, o.no_vr, has_cmake) {
            bail!("{p}");
        }
        let Some(game) = &o.game_bin else {
            let mut packages = vec!["-p", "bake", "-p", "launcher"];
            if !o.bake_only {
                packages.extend(["-p", "game"]);
            }
            let release = cargo_build(root, &packages, o.no_vr, &ico)?;
            return Ok(Tools {
                bake: release.join(format!("bake{EXE}")),
                launcher: release.join(format!("openbf-launcher{EXE}")),
                game: (!o.bake_only).then(|| release.join(format!("game{EXE}"))),
            });
        };
        let game = std::path::absolute(game)?;
        if !game.is_file() {
            bail!("--game-bin {} not found", game.display());
        }
        let dir = game.parent().unwrap_or(Path::new("."));
        let pick = |name: &str| -> Option<PathBuf> {
            [dir.join(name), release.join(name)]
                .into_iter()
                .find(|p| p.is_file())
        };
        let (bake, launcher) = (format!("bake{EXE}"), format!("openbf-launcher{EXE}"));
        if pick(&bake).is_none() || pick(&launcher).is_none() {
            cargo_build(root, &["-p", "bake", "-p", "launcher"], false, &ico)?;
        }
        println!("   using existing game binary: {}", game.display());
        Ok(Tools {
            bake: pick(&bake).context("bake not found")?,
            launcher: pick(&launcher).context("openbf-launcher not found")?,
            game: Some(game),
        })
    }
}

/// cargo's target folder: CARGO_TARGET_DIR (relative to engine/) or engine/target.
fn target_dir(root: &Path) -> PathBuf {
    let engine = root.join("engine");
    match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => engine.join(dir),
        None => engine.join("target"),
    }
}

/// The folder a build of packages goes to. A game build leaves out
/// dev-tools, so it gets its own folder under the target folder: the shared
/// target/release/game stays the default build that scripts and gates run.
fn build_dir(root: &Path, packages: &[&str]) -> PathBuf {
    let target = target_dir(root);
    if packages.contains(&"game") {
        target.join(PACK_TARGET)
    } else {
        target
    }
}

/// The subfolder of the target folder for pack's game builds.
const PACK_TARGET: &str = "pack";

/// `cargo build --release` of `packages`, with OPENBF_ICON naming the .ico
/// that engine/crates/game/build_icon.rs embeds on Windows. Returns the
/// release folder the binaries are in.
fn cargo_build(root: &Path, packages: &[&str], no_vr: bool, ico: &Path) -> Result<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let dir = build_dir(root, packages);
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root.join("engine"))
        .args(["build", "--locked", "--release", "--target-dir"])
        .arg(&dir)
        .args(packages)
        .env("OPENBF_ICON", ico)
        .args(feature_args(packages, no_vr));
    status(cmd, "cargo build")?;
    Ok(dir.join("release"))
}

/// The feature flags of a pack build. A game build drops the default
/// features, so dev-tools stays out, and keeps VR unless no_vr.
fn feature_args(packages: &[&str], no_vr: bool) -> Vec<String> {
    if !packages.contains(&"game") {
        return Vec::new();
    }
    let mut features = Vec::new();
    if !no_vr {
        features.push("game/vr");
    }
    // --no-default-features reaches every package named; the launcher keeps its window.
    if packages.contains(&"launcher") {
        features.push("launcher/gui");
    }
    let mut args = vec!["--no-default-features".to_string()];
    if !features.is_empty() {
        args.extend(["--features".to_string(), features.join(",")]);
    }
    args
}

fn on_path(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

/// The bake encodes speech to OGG with libvorbis: checked once, before any build.
fn check_ffmpeg() -> Result<()> {
    let macos = cfg!(target_os = "macos");
    let ffmpeg = std::env::var_os("OPENBF_FFMPEG")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "ffmpeg".into());
    let listed = Command::new(&ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .stdin(std::process::Stdio::null())
        .output();
    let listed = match listed {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(e) => bail!(
            "`{}` did not run ({e}); the bake encodes speech and effects to OGG. {}",
            ffmpeg.to_string_lossy(),
            bundle::ffmpeg_fix(macos)
        ),
    };
    match bundle::vorbis_problem(&listed, macos) {
        Some(p) => bail!("{p} `ffmpeg -hide_banner -encoders | grep libvorbis` must print a line."),
        None => Ok(()),
    }
}

fn warn_mac(root: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let out = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    let arm64 = out("sysctl", &["-n", "hw.optional.arm64"]) == "1";
    let rustc = out("rustc", &["-vV"]);
    let host = rustc
        .lines()
        .find_map(|l| l.strip_prefix("host:"))
        .map(str::trim);
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let real = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for w in bundle::mac_warnings(&real, &home, arm64, host, None) {
        println!("   macOS warning: {w}");
    }
}

/// Where setup writes the game. With the app bundle that is the game inside
/// it, so the build stamp and the bake record stay beside the game and the
/// next pack reuses the bake. A flat game from an older pack moves in first.
fn setup_out(o: &Opts) -> Result<PathBuf> {
    let out = std::path::absolute(&o.out)?;
    if !o.app_bundle || o.bake_only {
        return Ok(out);
    }
    if out.is_file() {
        bundle::build_app_bundle(&out, None)?;
    }
    let game = bundle::bundle_paths(&out).game;
    std::fs::create_dir_all(game.parent().unwrap())?;
    Ok(game)
}

/// A scratch folder beside --out, removed when the pack ends, also on error.
struct WorkDir(PathBuf);

impl WorkDir {
    fn beside(out: &Path) -> Result<WorkDir> {
        let dir = out
            .parent()
            .unwrap_or(Path::new("."))
            .join(format!(".openbf-pack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).with_context(|| dir.display().to_string())?;
        Ok(WorkDir(dir))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The game without its symbols (about 100 MB less), as the packed copy.
fn stripped_copy(game: &Path, work: &Path) -> Result<PathBuf> {
    let copy = work.join(format!("game{EXE}"));
    std::fs::copy(game, &copy).with_context(|| format!("copying {}", game.display()))?;
    bundle::set_executable(&copy)?;
    strip(&copy);
    Ok(copy)
}

/// MSVC keeps the symbols in a .pdb, so Windows has nothing to strip.
fn strip(file: &Path) {
    if cfg!(windows) {
        return;
    }
    if !on_path("strip") {
        println!(
            "   (no `strip` on PATH: {} keeps its symbols)",
            file.display()
        );
        return;
    }
    let _ = Command::new("strip").arg(file).status();
}

fn setup_command(
    tools: &Tools,
    game: Option<&Path>,
    o: &Opts,
    out: &Path,
    branding: &Path,
) -> Command {
    let mut cmd = Command::new(&tools.launcher);
    let mut args: Vec<OsString> = vec!["--headless-setup".into()];
    let mut pair = |flag: &str, value: &Path| {
        args.push(flag.into());
        args.push(value.into());
    };
    for p in &o.game_files {
        pair("--game-files", p);
    }
    for (flag, p) in &o.sources {
        pair(flag, p);
    }
    if let Some(dlc) = &o.dlc {
        pair("--dlc", dlc);
    }
    pair("--out", out);
    pair("--bake", &tools.bake);
    if let Some(game) = game {
        pair("--game-bin", game);
    }
    pair("--keep-baked", &o.baked);
    pair("--keep-missions", &o.missions);
    pair("--branding-out", branding);
    if let Some(core) = &o.menu_font_core {
        pair("--menu-font-core", core);
    }
    if let Some(dir) = &o.visual_packs {
        pair("--visual-packs", dir);
    }
    // A developer build fails the bake checks where a player's setup warns.
    for (on, flag) in [
        (true, "--strict-checks"),
        (o.bake_only, "--bake-only"),
        (o.rebake, "--full-bake"),
        (o.retail_audio, "--retail-audio"),
        (o.bf2_only, "--bf2-only"),
    ] {
        if on {
            args.push(flag.into());
        }
    }
    cmd.args(args);
    cmd
}

fn status(mut cmd: Command, what: &str) -> Result<i32> {
    let st = cmd.status().with_context(|| format!("starting {what}"))?;
    if !st.success() {
        bail!("{what} failed ({st})");
    }
    Ok(0)
}

/// Copy `src` beside the game as `name`, stripped, through a temporary name.
fn install_companion(src: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    let dst = dir.join(name);
    let tmp = dir.join(format!("{name}.new"));
    std::fs::copy(src, &tmp).with_context(|| format!("copying {}", src.display()))?;
    bundle::set_executable(&tmp)?;
    strip(&tmp);
    let swapped = std::fs::rename(&tmp, &dst);
    let _ = std::fs::remove_file(&tmp);
    swapped.with_context(|| format!("{} is in use: close it and pack again", dst.display()))?;
    Ok(dst)
}

/// What a checkout build has beside the game.
fn finish(root: &Path, o: &Opts, tools: &Tools, branding: &Path) -> Result<()> {
    let out = std::path::absolute(&o.out)?;
    let dir = out.parent().unwrap_or(Path::new(".")).to_path_buf();
    let (game, pak) = if o.app_bundle {
        let b = bundle::bundle_paths(&out);
        (b.game, b.pak)
    } else {
        (out.clone(), dir.join(bundle::PAK_NAME))
    };
    let mut lines = bundle::summary(&game, &pak);
    let launcher = install_companion(&tools.launcher, &dir, &format!("openbf-launcher{EXE}"))?;
    let bake = install_companion(&tools.bake, &dir, &format!("bake{EXE}"))?;
    // Only an ffmpeg named in OPENBF_FFMPEG is bundled: the one on PATH is
    // usually linked to system libraries.
    let ffmpeg = match std::env::var_os("OPENBF_FFMPEG").map(PathBuf::from) {
        Some(src) if src.is_file() => {
            let tools_dir = dir.join("openbf_data").join("tools");
            std::fs::create_dir_all(&tools_dir)?;
            Some(install_companion(
                &src,
                &tools_dir,
                &format!("ffmpeg{EXE}"),
            )?)
        }
        _ => None,
    };
    if o.app_bundle {
        let icns = branding.join("macos").join("openbf.icns");
        let (app, left) = bundle::build_app_bundle(&out, Some(&icns))?;
        let macos = app.join("Contents").join("MacOS");
        for companion in [&launcher, &bake] {
            std::fs::rename(companion, macos.join(companion.file_name().unwrap()))?;
        }
        if let Some(ffmpeg) = ffmpeg {
            let tools_dir = macos.join("openbf_data").join("tools");
            std::fs::create_dir_all(&tools_dir)?;
            std::fs::rename(&ffmpeg, tools_dir.join(ffmpeg.file_name().unwrap()))?;
        }
        lines.push(format!(
            "bundle: {}. Run it from Finder. openbf.pak and openbf_data/ stay in Contents/MacOS, beside the game.",
            app.display()
        ));
        if let Some(first) = left.first() {
            lines.push(format!(
                "   {} file(s) of the old {} were already in the bundle and were left where they are, e.g. {}",
                left.len(),
                dir.join("openbf_data").display(),
                first.display()
            ));
        }
    } else if !cfg!(windows) {
        let template = root.join("branding/linux/openbf.desktop.template");
        if let Ok(text) = std::fs::read_to_string(&template) {
            let entry = dir.join("openbf.desktop");
            std::fs::write(&entry, bundle::desktop_entry(&text, &out))?;
            lines.push(format!(
                "entry: {}. scripts/install_linux.sh installs it with the icon theme files.",
                entry.display()
            ));
        }
    }
    lines.push(
        "companions: openbf-launcher, bake (native launcher & automatic mod converter).".into(),
    );
    println!();
    for line in lines {
        println!("{line}");
    }
    println!(
        "It contains the games' own content: keep it on your machine, never upload or share it."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_follow_the_checkout() {
        let root = Path::new("/r");
        let o = parse(args(&["--bf2-ps2", "/d/bf2.iso"]), root).unwrap();
        assert_eq!(o.out, root.join("dist").join(format!("openbf{EXE}")));
        assert_eq!(o.baked, root.join("engine/assets_baked"));
        assert_eq!(o.missions, root.join("engine/missions"));
        assert_eq!(
            o.sources,
            vec![("--bf2-ps2".to_owned(), PathBuf::from("/d/bf2.iso"))]
        );
        assert!(
            o.game_files.is_empty(),
            "a named copy replaces the default scan"
        );
    }

    #[test]
    fn options_pass_through_to_the_setup() {
        let root = Path::new("/r");
        let o = parse(
            args(&[
                "--game-files",
                "/a",
                "--game-files",
                "/b",
                "--rebake",
                "--retail-audio",
                "--bf2-only",
                "--explain",
                "--baked",
                "/k",
                "--no-app-bundle",
            ]),
            root,
        )
        .unwrap();
        assert_eq!(o.game_files, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        let tools = Tools {
            bake: "/t/bake".into(),
            launcher: "/t/openbf-launcher".into(),
            game: None,
        };
        let cmd = setup_command(
            &tools,
            Some(Path::new("/t/game")),
            &o,
            Path::new("/r/dist/openbf"),
            Path::new("/r/br"),
        );
        let got: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let text = got.join(" ");
        for want in [
            "--headless-setup --game-files /a --game-files /b",
            "--bake /t/bake --game-bin /t/game --keep-baked /k",
            "--branding-out /r/br",
            "--strict-checks --full-bake --retail-audio --bf2-only",
        ] {
            assert!(text.contains(want), "{want} in {text}");
        }
        assert!(!o.app_bundle);
    }

    #[test]
    fn bad_combinations_are_usage_errors() {
        let root = Path::new("/r");
        assert!(parse(args(&["--no-vr", "--bake-only"]), root).is_err());
        assert!(parse(args(&["--no-vr", "--game-bin", "/g"]), root).is_err());
        assert!(parse(args(&["--out", "/r/engine/x"]), root).is_err());
        assert!(parse(args(&["--app-bundle", "--no-app-bundle"]), root).is_err());
        assert!(parse(args(&["--session-stats"]), root).is_err());
    }
}
