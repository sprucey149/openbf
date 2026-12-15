//! `openbf-launcher --headless-setup`: the setup pipeline from a terminal.
//! Players' setup and `cargo xtask pack` both run it, so a developer build
//! takes the same path as a player's.
//!
//! Sources: `--<bf1|bf2>-<pc|ps2|xbox> <path>` names one copy, `--dlc <dir>`
//! the DLC heroes' folder, and `--game-files <path>` (repeatable) scans a
//! folder or file and picks copies as the Game files page does. Named copies
//! go on top of the scan. The other flags are [`SetupOptions`].

use crate::config::{LauncherConfig, Platform, SourceConfig};
use crate::paths::LauncherPaths;
use crate::pipeline::{ProgressSink, SetupOptions};
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Everything the command line asked for.
#[derive(Debug, Default)]
pub struct Request {
    pub config: LauncherConfig,
    pub options: SetupOptions,
    /// Where the game goes (`openbf_data/` beside it), instead of the
    /// launcher's own layout.
    pub out: Option<PathBuf>,
}

/// `--<bf1|bf2>-<pc|ps2|xbox>` as its game and platform.
fn source_flag(flag: &str) -> Option<(&str, Platform)> {
    let (game, platform) = flag.strip_prefix("--")?.split_once('-')?;
    let platform = Platform::ALL
        .into_iter()
        .find(|p| p.label().eq_ignore_ascii_case(platform))?;
    matches!(game, "bf1" | "bf2").then_some((game, platform))
}

/// Parse the arguments after `--headless-setup`.
pub fn parse(args: &[String]) -> Result<Request> {
    let mut req = Request::default();
    let mut scans = Vec::new();
    let mut named: Vec<(String, Platform, PathBuf)> = Vec::new();
    let mut dlc = None;
    let mut bf2_only = false;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let o = &mut req.options;
        match flag.as_str() {
            "--bake-only" => o.bake_only = true,
            "--full-bake" => o.full_bake = true,
            "--retail-audio" => o.retail_audio = true,
            "--strict-checks" => o.strict_checks = true,
            "--bf2-only" => bf2_only = true,
            "--no-shortcuts" => req.config.desktop_shortcut_off = true,
            _ => {
                let value = it
                    .next()
                    .map(PathBuf::from)
                    .with_context(|| format!("missing path after {flag}"))?;
                match flag.as_str() {
                    "--game-files" => scans.push(value),
                    "--dlc" => dlc = Some(value),
                    "--out" => req.out = Some(value),
                    "--bake" => o.bake_bin = Some(value),
                    "--game-bin" => o.game_bin = Some(value),
                    "--keep-baked" => o.keep_baked = Some(value),
                    "--keep-missions" => o.keep_missions = Some(value),
                    "--menu-font-core" => o.menu_font_core = Some(value),
                    "--visual-packs" => o.visual_packs = Some(value),
                    "--branding-out" => o.branding_out = Some(value),
                    _ => {
                        let (game, platform) = source_flag(flag)
                            .with_context(|| format!("unknown --headless-setup flag: {flag}"))?;
                        named.push((game.to_owned(), platform, value));
                    }
                }
            }
        }
    }
    if req.options.bake_only && req.options.keep_baked.is_none() {
        bail!("--bake-only needs --keep-baked <dir>: the bake is kept nowhere else");
    }
    if !scans.is_empty() {
        let mut found: Vec<_> = scans.iter().map(|p| crate::sources::scan_path(p)).collect();
        for scan in &found {
            if scan.missing {
                bail!("--game-files {}: not found", scan.root.display());
            }
        }
        req.config
            .apply_selection(crate::sources::select(&mut found));
    }
    for (game, platform, path) in named {
        let source = if game == "bf1" {
            &mut req.config.bf1
        } else {
            &mut req.config.bf2
        };
        source.platform = platform;
        source.set_path(platform, path);
    }
    if dlc.is_some() {
        req.config.dlc_dir = dlc;
    }
    if bf2_only {
        req.config.bf1 = SourceConfig::default();
    }
    Ok(req)
}

/// The launcher's paths with the game written to `out` and `openbf_data/`
/// beside it.
pub fn paths_for(out: Option<PathBuf>) -> Result<LauncherPaths> {
    let mut paths = LauncherPaths::discover();
    if let Some(out) = out {
        let out = std::path::absolute(&out).with_context(|| out.display().to_string())?;
        let dir = out
            .parent()
            .context("--out needs a file name inside a folder")?
            .to_path_buf();
        paths.data_dir = dir.join("openbf_data");
        paths.config_path = paths.data_dir.join("launcher.ron");
        paths.logs_dir = paths.data_dir.join("logs");
        paths.game_out = out;
    }
    Ok(paths)
}

/// Run setup as the command line asks, printing progress to `sink`.
pub fn run(args: &[String], sink: Arc<dyn ProgressSink>) -> Result<()> {
    let req = parse(args)?;
    let paths = paths_for(req.out)?;
    crate::pipeline::run_setup_with(
        &paths,
        &req.config,
        &req.options,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(Vec::new())),
        sink,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn named_sources_and_options() {
        let req = parse(&args(&[
            "--bf2-ps2",
            "/d/bf2.iso",
            "--bf1-xbox",
            "/d/bf1.xiso",
            "--dlc",
            "/d/dlc",
            "--retail-audio",
            "--full-bake",
            "--strict-checks",
            "--menu-font-core",
            "/d/CORE.LVL",
            "--out",
            "/o/openbf",
        ]))
        .unwrap();
        assert_eq!(req.config.bf2.platform, Platform::Ps2);
        assert_eq!(
            req.config.bf2.path(Platform::Ps2),
            Some(std::path::Path::new("/d/bf2.iso"))
        );
        assert_eq!(req.config.bf1.platform, Platform::Xbox);
        assert_eq!(req.config.dlc_dir, Some(PathBuf::from("/d/dlc")));
        assert!(req.options.retail_audio && req.options.full_bake);
        assert!(!req.options.bake_only);
        assert!(req.options.strict_checks);
        assert!(!parse(&args(&[])).unwrap().options.strict_checks);
        assert_eq!(
            req.options.menu_font_core,
            Some(PathBuf::from("/d/CORE.LVL"))
        );
        assert_eq!(req.out, Some(PathBuf::from("/o/openbf")));
    }

    #[test]
    fn bf2_only_drops_battlefront_one() {
        let req = parse(&args(&["--bf1-ps2", "/a", "--bf2-ps2", "/b", "--bf2-only"])).unwrap();
        assert!(!req.config.bf1.has_any());
        assert!(req.config.bf2.has_any());
    }

    #[test]
    fn bake_only_needs_a_folder_to_keep() {
        let err = parse(&args(&["--bf2-ps2", "/b", "--bake-only"])).unwrap_err();
        assert!(format!("{err}").contains("--keep-baked"));
        let req = parse(&args(&["--bake-only", "--keep-baked", "/k"])).unwrap();
        assert!(req.options.bake_only);
    }

    #[test]
    fn unknown_flags_and_missing_values_are_refused() {
        assert!(parse(&args(&["--bf3-ps2", "/x"])).is_err());
        assert!(parse(&args(&["--out"])).is_err());
        assert!(parse(&args(&["--game-files", "/no/such/folder/here"])).is_err());
    }

    #[test]
    fn out_puts_the_data_folder_beside_the_game() {
        // An absolute folder on every OS ("/o" gets a drive letter on Windows).
        let dist = std::env::temp_dir().join("o").join("dist");
        let paths = paths_for(Some(dist.join("openbf"))).unwrap();
        assert_eq!(paths.game_out, dist.join("openbf"));
        assert_eq!(paths.data_dir, dist.join("openbf_data"));
        assert_eq!(paths.logs_dir, dist.join("openbf_data").join("logs"));
    }
}
