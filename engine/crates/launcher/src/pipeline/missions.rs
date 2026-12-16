//! Mission generation and Lua extraction for setup.
//!
//! Missions come from the missiongen crate, run in process. The correction
//! tables it reads (packed once in mungefs::corrections) are written into the
//! setup's temporary staging directory, which is deleted once packing
//! finishes, so the game folder stays free of `scripts/` and `engine/` clutter.

use super::extract_lua;
use super::rebake::BakeTrees;
use super::scan::{ci_path, BuildPlan, GameId, GameSource};
use super::ExecCtx;
use crate::config::Platform;
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

/// Correction tables the mission generator reads, in build stamp order. The text
/// is embedded once, packed, in mungefs::corrections.
const EMBEDDED_CORRECTIONS: &[&str] = &[
    "bf1-pc.json",
    "bf1-xbox.json",
    "bf2-pc.json",
    "bf2-pc-campaign.json",
    "bf2-xbox.json",
    "bf2-xbox-campaign.json",
];

pub(crate) fn embedded_corrections() -> impl Iterator<Item = (&'static str, &'static str)> {
    EMBEDDED_CORRECTIONS.iter().map(|name| {
        let body = mungefs::corrections::file(name).expect("correction table is embedded");
        (*name, body)
    })
}

const BF1_LUA_LVLS: &[(&str, &str)] = &[
    ("mission", "MISSION.LVL"),
    ("common", "COMMON/ENG/COMMON.LVL"),
    ("shell", "SHELL/ENG/SHELL.LVL"),
];

const BF2_LUA_LVLS: &[(&str, &str)] = &[
    ("mission", "MISSION.LVL"),
    ("common", "COMMON.LVL"),
    ("shell", "SHELL.LVL"),
    ("ingame", "INGAME.LVL"),
    ("inshell", "INSHELL.LVL"),
];

/// The correction tables, written into the setup temp dir for the generator.
pub struct MaterializedMissions {
    pub corrections_dir: PathBuf,
}

impl MaterializedMissions {
    pub fn materialize(temp_root: &Path) -> Result<Self> {
        let corrections_dir = temp_root.join("corrections-v1");
        std::fs::create_dir_all(&corrections_dir)
            .with_context(|| format!("creating {}", corrections_dir.display()))?;
        for (name, body) in embedded_corrections() {
            std::fs::write(corrections_dir.join(name), body)
                .with_context(|| format!("writing embedded {name}"))?;
        }
        Ok(Self { corrections_dir })
    }

    /// Extract compiled Lua bytecode from the active game LVLs into `trees.lua_root`
    /// directly in pure Rust (zero Python subprocesses).
    pub fn extract_lua(&self, ctx: &ExecCtx, trees: &BakeTrees) -> Result<()> {
        for (game, tree) in trees.games() {
            let lvls = match game {
                GameId::Bf1 => BF1_LUA_LVLS,
                GameId::Bf2 => BF2_LUA_LVLS,
            };
            for (sub, rel) in lvls {
                ctx.check_cancelled()?;
                let src = ci_path(tree, rel);
                let out = trees.lua_root.join(game.as_str()).join(sub);
                let report = extract_lua::extract_lvl_scripts(&src, &out)?;
                for warn in &report.warnings {
                    ctx.log(warn);
                }
                ctx.log(&format!(
                    "extracted {}/{sub}: {} scripts, {} configs",
                    game.as_str(),
                    report.scripts,
                    report.configs
                ));
            }
        }
        Ok(())
    }

    /// Generate `missions/*.ron` with missiongen, in process.
    pub fn generate_missions(
        &self,
        ctx: &ExecCtx,
        plan: &BuildPlan,
        trees: &BakeTrees,
        missions_out: &Path,
    ) -> Result<()> {
        ctx.check_cancelled()?;
        std::fs::create_dir_all(missions_out)?;
        let cfg = self.mission_config(plan, trees, missions_out);
        let mut log = |line: &str| ctx.log(line);
        // A panic in the generator fails setup, as a crashed child did.
        let summary = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            missiongen::run_logged(&cfg, &mut log)
        }))
        .map_err(|_| anyhow!("mission generator panicked"))?
        .context("generating missions")?;
        ctx.log(&format!(
            "{} missions, {} written, {} with PROVISIONAL notes",
            summary.missions, summary.written, summary.provisional
        ));
        Ok(())
    }

    /// The generator settings: PS2 scripts with hunt and space modes, plus a
    /// correction table and source for each PC or Xbox primary. A PC primary
    /// is table only.
    fn mission_config(
        &self,
        plan: &BuildPlan,
        trees: &BakeTrees,
        missions_out: &Path,
    ) -> missiongen::Config {
        let mut cfg = missiongen::Config {
            ps2_only: true,
            lua_root: Some(trees.lua_root.clone()),
            out_dir: Some(missions_out.to_path_buf()),
            hunt: true,
            space: true,
            bf2_only: !plan.has_bf1(),
            ..Default::default()
        };
        if let (Some(src), Some(tree)) = (&plan.bf1, &trees.bf1) {
            self.push_correction(GameId::Bf1, src, tree, &mut cfg);
        }
        self.push_correction(GameId::Bf2, &plan.bf2, &trees.bf2, &mut cfg);
        cfg
    }

    fn push_correction(
        &self,
        game: GameId,
        source: &GameSource,
        tree: &Path,
        cfg: &mut missiongen::Config,
    ) {
        let plat_str = match source.platform() {
            Platform::Pc => {
                cfg.table_only_games.push(game.as_str().to_owned());
                "pc"
            }
            Platform::Xbox => "xbox",
            Platform::Ps2 => return,
        };
        let table = self
            .corrections_dir
            .join(format!("{}-{plat_str}.json", game.as_str()));
        cfg.gameplay_references.push(table);
        cfg.gameplay_sources
            .push((game.as_str().to_owned(), tree.to_path_buf()));
    }

    /// Generate `common_bf2/shell/credits.json` from BF2 `SHELL.LVL` directly in pure Rust.
    pub fn generate_shell_credits(
        &self,
        ctx: &ExecCtx,
        shell_lvl: &Path,
        credits_out: &Path,
    ) -> Result<()> {
        ctx.check_cancelled()?;
        let count = extract_lua::write_shell_credits(shell_lvl, credits_out)?;
        if count > 0 {
            ctx.log(&format!("baked {count} shell credit lines"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The build stamp hashes these names and bodies in this order. They must
    // match the files on disk exactly, as the old plain embed did, so existing
    // installs see the same data key.
    #[test]
    fn embedded_corrections_match_files_in_stamp_order() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../manifest/data/gameplay/corrections-v1");
        let names: Vec<&str> = embedded_corrections().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            [
                "bf1-pc.json",
                "bf1-xbox.json",
                "bf2-pc.json",
                "bf2-pc-campaign.json",
                "bf2-xbox.json",
                "bf2-xbox-campaign.json",
            ]
        );
        for (name, body) in embedded_corrections() {
            let disk = std::fs::read(dir.join(name)).unwrap();
            assert!(
                body.as_bytes() == disk.as_slice(),
                "{name} differs from disk"
            );
        }
    }

    fn plan_and_trees(bf1: Option<GameSource>, bf2: GameSource) -> (BuildPlan, BakeTrees) {
        let trees = BakeTrees {
            bf1: bf1.as_ref().map(|_| PathBuf::from("/t/bf1")),
            bf2: PathBuf::from("/t/bf2"),
            donors: Default::default(),
            bf2_iso: None,
            lua_root: PathBuf::from("/t/lua"),
            out_dir: PathBuf::from("/t/out"),
            temp_root: PathBuf::from("/t"),
        };
        let plan = BuildPlan {
            bf1,
            bf2,
            bf1_donors: vec![],
            bf2_donors: vec![],
            dlc_dir: None,
        };
        (plan, trees)
    }

    // The settings match the flags setup passed to gen_missions.py:
    // --ps2-only --hunt --space always, --bf2-only without BF1, and a table
    // and source per PC or Xbox primary, PC ones table only.
    #[test]
    fn mission_config_matches_the_old_generator_flags() {
        let mat = MaterializedMissions {
            corrections_dir: PathBuf::from("/c"),
        };
        let out = Path::new("/m");

        let (plan, trees) = plan_and_trees(
            Some(GameSource::Ps2Iso("a.iso".into())),
            GameSource::Ps2Iso("b.iso".into()),
        );
        let cfg = mat.mission_config(&plan, &trees, out);
        assert!(cfg.ps2_only && cfg.hunt && cfg.space && !cfg.check);
        assert!(!cfg.bf2_only);
        assert_eq!(cfg.lua_root.as_deref(), Some(Path::new("/t/lua")));
        assert_eq!(cfg.out_dir.as_deref(), Some(out));
        assert!(cfg.gameplay_references.is_empty());
        assert!(cfg.gameplay_sources.is_empty());
        assert!(cfg.table_only_games.is_empty());
        assert!(cfg.dump.is_none());

        let (plan, trees) = plan_and_trees(
            Some(GameSource::XboxIso("a.iso".into())),
            GameSource::PcLvlDir("/pc".into()),
        );
        let cfg = mat.mission_config(&plan, &trees, out);
        assert!(!cfg.bf2_only);
        assert_eq!(
            cfg.gameplay_references,
            [
                PathBuf::from("/c/bf1-xbox.json"),
                PathBuf::from("/c/bf2-pc.json")
            ]
        );
        assert_eq!(
            cfg.gameplay_sources,
            [
                ("bf1".to_owned(), PathBuf::from("/t/bf1")),
                ("bf2".to_owned(), PathBuf::from("/t/bf2"))
            ]
        );
        assert_eq!(cfg.table_only_games, ["bf2"]);

        let (plan, trees) = plan_and_trees(None, GameSource::XboxIso("b.iso".into()));
        let cfg = mat.mission_config(&plan, &trees, out);
        assert!(cfg.bf2_only);
        assert_eq!(cfg.gameplay_references, [PathBuf::from("/c/bf2-xbox.json")]);
        assert!(cfg.table_only_games.is_empty());
    }
}
