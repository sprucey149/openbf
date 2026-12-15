//! Mission RON generator ported from scripts/gen_missions.py.
//!
//! Reads Battlefront I (Lua 4.0) and Battlefront II (Lua 5.0) mission scripts
//! and optional fingerprinted gameplay correction tables, emitting byte-for-byte
//! identical mission RON files.

use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub mod build;
pub mod campaign_facts;
pub mod campaign_ir;
pub mod campaign_programs;
pub mod census;
pub mod facts;
pub mod lua40;
pub mod lua50_calls;
pub mod modes;
pub mod ron_fmt;
pub mod shell_credits;
pub mod tables;
pub mod vm;

#[cfg(test)]
mod tests;

use build::{BuildCtx, Script};
use campaign_facts::{build_campaign, campaign_libs, load_bf2_campaign_programs};
use campaign_ir::{ron_lib, ron_script};
use census::load_gameplay_references;
use lua40::calls40;
use lua50_calls::{calls50, ProtoTree};
use ron_fmt::render_ron;
use tables::{
    bf1_hunt_spec, is_space_script, mission_mode, mode_name, CAMPAIGN_MISSIONS, HUNT_MAPS, MAPS,
};

/// Configuration for a mission generation run, mirroring gen_missions.py flags.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub check: bool,
    pub ps2_only: bool,
    pub lua_root: Option<PathBuf>,
    pub table_only_games: Vec<String>,
    pub out_dir: Option<PathBuf>,
    pub space: bool,
    pub hunt: bool,
    pub bf2_only: bool,
    pub gameplay_references: Vec<PathBuf>,
    pub gameplay_sources: Vec<(String, PathBuf)>,
    pub dump: Option<(String, String)>,
}

/// Summary counts returned by a generation run.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub missions: usize,
    pub written: usize,
    pub provisional: usize,
}

/// Version of what the generator writes. Raise it by one in the same commit
/// as any change that alters the generated mission files. The launcher keys
/// its built game on it, so a bump makes every install regenerate missions.
pub const VERSION: u32 = 2;

/// Run the mission generator, printing its notes to stdout.
pub fn run(cfg: &Config) -> Result<Summary> {
    run_logged(cfg, &mut |line| println!("{line}"))
}

/// Run the mission generator with the given configuration. Reads no
/// environment: the CLI folds its env overrides into `cfg`. Notes about
/// missions left out go to `log`.
pub fn run_logged(cfg: &Config, log: &mut dyn FnMut(&str)) -> Result<Summary> {
    let mut source_map: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (game, path) in &cfg.gameplay_sources {
        source_map.insert(game.clone(), path.clone());
    }

    let references = load_gameplay_references(&cfg.gameplay_references, &source_map, true)?;
    for game in &cfg.table_only_games {
        if !references.contains_key(game) {
            bail!("--table-only-game {game} requires its canonical mission correction table");
        }
    }

    let (ps2_bf1, ps2_bf2) = if let Some(ref root) = cfg.lua_root {
        (root.join("bf1/mission"), root.join("bf2/mission"))
    } else {
        (
            PathBuf::from("extracted/bf1/lua/mission"),
            PathBuf::from("extracted/bf2/lua/mission"),
        )
    };

    let out_dir = cfg
        .out_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("engine/missions"));
    std::fs::create_dir_all(&out_dir)?;

    let ctx = BuildCtx {
        ps2_bf1,
        ps2_bf2,
        ps2_only: cfg.ps2_only,
        table_only_games: cfg
            .table_only_games
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>(),
        references,
    };

    if let Some((ref game, ref name)) = cfg.dump {
        let Some(script) = ctx.load_ps2(game, name)? else {
            bail!("no such PS2 script");
        };
        match script {
            Script::Lua40(p) => {
                for c in calls40(&p)? {
                    println!("{c}");
                }
            }
            Script::Lua50(p) => {
                let tree = ProtoTree::build(&p, 0);
                let mut globs = BTreeMap::new();
                let mut seq = Vec::new();
                calls50(&tree, tree.root_id(), &mut globs, &[], true, &mut seq);
                for c in seq {
                    println!("{c}");
                }
            }
        }
        return Ok(Summary::default());
    }

    let mut summary = Summary::default();
    let entries = MAPS.iter().chain(if cfg.hunt {
        HUNT_MAPS.iter()
    } else {
        [].iter()
    });

    for entry in entries {
        if cfg.bf2_only && entry.game == "bf1" {
            continue;
        }
        let has_gcw = entry.eras.iter().any(|(e, _, _)| *e == "gcw");
        for want_era in ["gcw", "cw"] {
            let Some(&(_, stem, ps2)) = entry.eras.iter().find(|(e, _, _)| *e == want_era) else {
                continue;
            };
            if is_space_script(stem) && !cfg.space {
                continue;
            }
            if ctx.is_optional_missing(entry.game, ps2)? {
                continue;
            }
            let mode = mission_mode(stem);
            if matches!(mode, "ass" | "1flag" | "ctf") {
                if let Some(refs) = ctx.references.get(entry.game) {
                    if !refs.missions.contains_key(&ps2.to_ascii_lowercase()) {
                        log(&format!(
                            "{}: no correction record for the source, no {} mission",
                            entry.key,
                            mode_name(mode)
                        ));
                        continue;
                    }
                }
            }
            let m = ctx.build_mission(entry.key, entry.game, want_era, ps2, false)?;
            let suffix = if want_era == "gcw" || !has_gcw {
                format!("_{mode}.ron")
            } else {
                format!("_{mode}_cw.ron")
            };
            let out_path = out_dir.join(format!("{}{suffix}", entry.key));
            if !cfg.check {
                let text = render_ron(&m, None)?;
                std::fs::write(&out_path, text.as_bytes())?;
                summary.written += 1;
            }
            if !m.prov.is_empty() {
                summary.provisional += 1;
            }
            summary.missions += 1;
        }
    }

    if cfg.hunt && !cfg.bf2_only {
        for entry in MAPS {
            if entry.game != "bf1" || bf1_hunt_spec(entry.key).is_none() {
                continue;
            }
            let era = if matches!(entry.key, "bf1_end1" | "tat1" | "bf1_tat2") {
                "gcw"
            } else {
                "cw"
            };
            let m = ctx.build_bf1_hunt(entry.key, era)?;
            let out_path = out_dir.join(format!("{}_hunt.ron", entry.key));
            if !cfg.check {
                let text = render_ron(&m, None)?;
                std::fs::write(&out_path, text.as_bytes())?;
                summary.written += 1;
            }
            if !m.prov.is_empty() {
                summary.provisional += 1;
            }
            summary.missions += 1;
        }
    }

    let camp_dir = out_dir.join("campaign");
    let prog_table = load_bf2_campaign_programs(&ctx)?;
    let mut camp_scripts = Vec::new();
    for &(key, game, _planet, era, ps2) in CAMPAIGN_MISSIONS {
        if ctx.load_campaign_script(game, ps2)?.is_none() {
            log(&format!(
                "{key}: no campaign script {ps2} in the source, no campaign mission"
            ));
            continue;
        }
        let (m, sc) = build_campaign(&ctx, prog_table.as_ref(), key, game, era, ps2)?;
        if !cfg.check {
            std::fs::create_dir_all(&camp_dir)?;
            let sc_ron = ron_script(&sc, 8)?;
            let text = render_ron(&m, Some(&sc_ron))?;
            std::fs::write(camp_dir.join(format!("{game}_{ps2}.ron")), text.as_bytes())?;
            summary.written += 1;
        }
        if !m.prov.is_empty() {
            summary.provisional += 1;
        }
        summary.missions += 1;
        camp_scripts.push(sc);
    }

    let lib_dir = camp_dir.join("lib");
    for (name, sc) in campaign_libs(&ctx, prog_table.as_ref(), &camp_scripts)? {
        if !cfg.check {
            std::fs::create_dir_all(&lib_dir)?;
            let mut text =
                format!("// Generated by scripts/gen_missions.py from PS2 {name}.luac\n");
            text.push_str(&ron_lib(&sc)?);
            std::fs::write(lib_dir.join(format!("{name}.ron")), text.as_bytes())?;
            summary.written += 1;
        }
    }

    Ok(summary)
}
