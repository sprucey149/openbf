//! release: the tools release.yml runs.
//!
//!     cargo xtask release keys check [--min 2] | key --index 0
//!     cargo xtask release manifest DIST TAG REPO [--allow-no-ffmpeg] ...
//!     cargo xtask release check-manifest PATH
//!     cargo xtask release version [--crate NAME]
//!     cargo xtask release stage ... | smoke-check ...   (stage.rs, smoke.rs)
//!     cargo xtask release ffmpeg fetch|build|check|notice  (ffmpeg.rs)

pub mod ffmpeg;
pub mod ffmpeg_check;
#[cfg(test)]
mod ffmpeg_tests;
pub mod keys;
pub mod manifest;
pub mod smoke;
pub mod stage;
#[cfg(test)]
mod stage_tests;

use crate::util::{repo_root, usage, Args};
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

pub const HELP: &str = "\
release keys check [--min N] [--verify-rs PATH]   fail unless the launcher embeds N signing keys
release keys key --index I [--verify-rs PATH]     print one embedded public key
release manifest DIST TAG REPO [--allow-no-ffmpeg] [--min-launcher-version V] [--versions-rs PATH]
                                                  write DIST/release-manifest.json
release check-manifest PATH                       fail unless the manifest lists all three platforms
release version [--crate NAME]                    print the workspace version, or one crate's
                                                  version from cargo metadata --locked";

/// Every release subcommand's help, for cargo xtask --help.
pub fn help() -> String {
    format!("{HELP}\n{}\n{}", stage::HELP, ffmpeg::HELP)
}

/// [workspace.package].version from a Cargo.toml text.
pub fn workspace_version(text: &str, where_: &str) -> Result<String> {
    let mut in_section = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == "version" {
                let v = value.trim().trim_matches('"').trim();
                if !v.is_empty() {
                    return Ok(v.to_string());
                }
            }
        }
    }
    bail!("missing [workspace.package].version in {where_}")
}

/// A package's version from cargo metadata --locked --no-deps.
fn crate_version(engine: &Path, name: &str) -> Result<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(engine)
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()
        .context("running cargo metadata")?;
    if !out.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let packages = meta["packages"].as_array().cloned().unwrap_or_default();
    match packages.iter().find(|p| p["name"] == name) {
        Some(p) => Ok(p["version"].as_str().unwrap_or("").to_string()),
        None => bail!("no package {name} in cargo metadata"),
    }
}

fn version(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    let krate = a.value("--crate")?;
    a.positional(0, "")?;
    let engine = repo_root().join("engine");
    let v = match krate {
        Some(name) => crate_version(&engine, &name)?,
        None => {
            let path = engine.join("Cargo.toml");
            workspace_version(
                &std::fs::read_to_string(&path)?,
                &path.display().to_string(),
            )?
        }
    };
    println!("{v}");
    Ok(0)
}

/// cargo xtask release <cmd> ...
pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage(format!("usage:\n{}", help()));
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "keys" => keys::run(args),
        "manifest" => manifest::run(args),
        "check-manifest" => manifest::check(args),
        "version" => version(args),
        "stage" => stage::run(args),
        "smoke-check" => smoke::run(args),
        "ffmpeg" => ffmpeg::run_cmd(args),
        _ => usage(format!("unknown release command {cmd}\nusage:\n{}", help())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_version_reads_the_package_table() {
        let text = "[workspace]\nversion = \"9\"\n[workspace.package]\n# c\nversion = \"0.2.0\" # x\nedition = \"2021\"\n";
        assert_eq!(workspace_version(text, "t").unwrap(), "0.2.0");
        assert!(workspace_version("[workspace]\nversion = \"1\"\n", "t").is_err());
        let real = std::fs::read_to_string(repo_root().join("engine/Cargo.toml")).unwrap();
        let v = workspace_version(&real, "engine/Cargo.toml").unwrap();
        assert_eq!(v, env!("CARGO_PKG_VERSION"));
    }
}
