//! CLI front-end for missiongen matching scripts/gen_missions.py flags.

use anyhow::{bail, Result};
use missiongen::{run, Config};
use std::env;
use std::path::PathBuf;

fn parse_args() -> Result<Config> {
    let mut cfg = Config::default();
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        match s.as_ref() {
            "--check" => cfg.check = true,
            "--ps2-only" => cfg.ps2_only = true,
            "--space" => cfg.space = true,
            "--hunt" => cfg.hunt = true,
            "--bf2-only" => cfg.bf2_only = true,
            "--lua-root" => {
                let v = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--lua-root needs a DIR"))?;
                cfg.lua_root = Some(PathBuf::from(v));
            }
            "--table-only-game" => {
                let v = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--table-only-game needs bf1 or bf2"))?;
                let game = v.to_string_lossy().into_owned();
                if game != "bf1" && game != "bf2" {
                    bail!("--table-only-game must be bf1 or bf2, got {game}");
                }
                cfg.table_only_games.push(game);
            }
            "--out" => {
                let v = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--out needs a DIR"))?;
                cfg.out_dir = Some(PathBuf::from(v));
            }
            "--gameplay-reference" => {
                let v = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--gameplay-reference needs a TABLE"))?;
                cfg.gameplay_references.push(PathBuf::from(v));
            }
            "--gameplay-source" => {
                let v = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--gameplay-source needs GAME=SOURCE"))?;
                let text = v.to_string_lossy();
                let Some((game, source)) = text.split_once('=') else {
                    bail!("--gameplay-source must be bf1=SOURCE or bf2=SOURCE");
                };
                if (game != "bf1" && game != "bf2") || source.is_empty() {
                    bail!("--gameplay-source must be bf1=SOURCE or bf2=SOURCE");
                }
                cfg.gameplay_sources
                    .push((game.to_owned(), PathBuf::from(source)));
            }
            "--dump" => {
                let game = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--dump needs GAME SCRIPT"))?
                    .to_string_lossy()
                    .into_owned();
                let script = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--dump needs GAME SCRIPT"))?
                    .to_string_lossy()
                    .into_owned();
                cfg.dump = Some((game, script));
            }
            "--help" | "-h" => {
                println!(
                    "usage: missiongen [--check] [--ps2-only] [--lua-root DIR] \
                     [--table-only-game bf1|bf2] [--out DIR] [--space] [--hunt] \
                     [--bf2-only] [--gameplay-reference TABLE] [--gameplay-source GAME=SOURCE] \
                     [--dump GAME SCRIPT]"
                );
                std::process::exit(0);
            }
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(cfg)
}

/// The env overrides gen_missions.py reads: a source per game, used unless a
/// --gameplay-source names one, and correction tables, used when no
/// --gameplay-reference is given.
fn apply_env(cfg: &mut Config) {
    for game in ["bf1", "bf2"] {
        let key = format!("OPENBF_GAMEPLAY_SOURCE_{}", game.to_ascii_uppercase());
        let Some(val) = env::var_os(&key).filter(|v| !v.is_empty()) else {
            continue;
        };
        if !cfg.gameplay_sources.iter().any(|(g, _)| g == game) {
            cfg.gameplay_sources
                .insert(0, (game.to_owned(), PathBuf::from(val)));
        }
    }
    if cfg.gameplay_references.is_empty() {
        if let Some(refs) = env::var_os("OPENBF_GAMEPLAY_CORRECTIONS") {
            cfg.gameplay_references = env::split_paths(&refs)
                .filter(|p| !p.as_os_str().is_empty())
                .collect();
        }
    }
}

fn main() -> Result<()> {
    let mut cfg = parse_args()?;
    apply_env(&mut cfg);
    let summary = run(&cfg)?;
    println!(
        "\n{} missions, {} written, {} with PROVISIONAL notes",
        summary.missions, summary.written, summary.provisional
    );
    Ok(())
}
