//! Embedded mission-generation and Lua-extraction helper.
//!
//! Embeds the exact Python mission scripts (via `include_str!`) and correction
//! JSONs (packed once in mungefs::corrections) inside `openbf-launcher` and
//! materializes them inside the setup's temporary staging directory (which is
//! deleted once packing finishes),
//! keeping the game folder completely free of `scripts/` and `engine/` clutter.

use super::extract_lua;
use super::rebake::BakeTrees;
use super::scan::{ci_path, BuildPlan, GameId, GameSource};
use super::{args, ExecCtx};
use crate::config::Platform;
use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const EMBEDDED_PY: &[(&str, &str)] = &[
    (
        "extract_lua.py",
        include_str!("../../../../../scripts/extract_lua.py"),
    ),
    (
        "gen_missions.py",
        include_str!("../../../../../scripts/gen_missions.py"),
    ),
    (
        "gameplay_missions.py",
        include_str!("../../../../../scripts/gameplay_missions.py"),
    ),
    (
        "campaign_ir.py",
        include_str!("../../../../../scripts/campaign_ir.py"),
    ),
    (
        "campaign_programs.py",
        include_str!("../../../../../scripts/campaign_programs.py"),
    ),
    (
        "version_census.py",
        include_str!("../../../../../scripts/version_census.py"),
    ),
    (
        "version_geometry.py",
        include_str!("../../../../../scripts/version_geometry.py"),
    ),
    (
        "version_sky.py",
        include_str!("../../../../../scripts/version_sky.py"),
    ),
];

/// Correction tables the mission scripts read, in build stamp order. The text
/// is embedded once, packed, in mungefs::corrections.
const EMBEDDED_CORRECTIONS: &[&str] = &[
    "bf1-pc.json",
    "bf1-xbox.json",
    "bf2-pc.json",
    "bf2-pc-campaign.json",
    "bf2-xbox.json",
    "bf2-xbox-campaign.json",
];

fn embedded_corrections() -> impl Iterator<Item = (&'static str, &'static str)> {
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

/// Every embedded script and correction file (name, text), for the build stamp.
pub(crate) fn embedded_files() -> impl Iterator<Item = (&'static str, &'static str)> {
    EMBEDDED_PY
        .iter()
        .map(|(name, body)| (*name, *body))
        .chain(embedded_corrections())
}

/// Materialized copies of the embedded mission scripts inside the setup temp dir.
pub struct MaterializedMissions {
    pub scripts_dir: PathBuf,
    pub corrections_dir: PathBuf,
}

impl MaterializedMissions {
    pub fn materialize(temp_root: &Path) -> Result<Self> {
        let scripts_dir = temp_root.join("mission_scripts");
        let corrections_dir = temp_root.join("corrections-v1");
        std::fs::create_dir_all(&scripts_dir)
            .with_context(|| format!("creating {}", scripts_dir.display()))?;
        std::fs::create_dir_all(&corrections_dir)
            .with_context(|| format!("creating {}", corrections_dir.display()))?;
        for (name, body) in EMBEDDED_PY {
            std::fs::write(scripts_dir.join(name), body)
                .with_context(|| format!("writing embedded {name}"))?;
        }
        for (name, body) in embedded_corrections() {
            std::fs::write(corrections_dir.join(name), body)
                .with_context(|| format!("writing embedded {name}"))?;
        }
        Ok(Self {
            scripts_dir,
            corrections_dir,
        })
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

    /// Generate `missions/*.ron` using `gen_missions.py`.
    pub fn generate_missions(
        &self,
        ctx: &ExecCtx,
        plan: &BuildPlan,
        trees: &BakeTrees,
        missions_out: &Path,
    ) -> Result<()> {
        ctx.check_cancelled()?;
        std::fs::create_dir_all(missions_out)?;
        let mut args = Vec::from(args![
            "--ps2-only",
            "--lua-root",
            trees.lua_root,
            "--out",
            missions_out,
            "--hunt",
            "--space",
        ]);
        if !plan.has_bf1() {
            args.push("--bf2-only".into());
        }

        // Gameplay reference tables + sources for PC/Xbox primaries.
        let mut table_only_games: Vec<&'static str> = Vec::new();
        if let (Some(src), Some(tree)) = (&plan.bf1, &trees.bf1) {
            self.push_correction_args(GameId::Bf1, src, tree, &mut args, &mut table_only_games);
        }
        self.push_correction_args(
            GameId::Bf2,
            &plan.bf2,
            &trees.bf2,
            &mut args,
            &mut table_only_games,
        );
        for game in table_only_games {
            args.extend(args!["--table-only-game", game]);
        }

        ctx.run_python(
            &self.scripts_dir.join("gen_missions.py"),
            &args,
            &[
                ("OPENBF_GAMEPLAY_CORRECTIONS", None),
                ("OPENBF_GAMEPLAY_SOURCE_BF1", None),
                ("OPENBF_GAMEPLAY_SOURCE_BF2", None),
            ],
        )
    }

    fn push_correction_args(
        &self,
        game: GameId,
        source: &GameSource,
        tree: &Path,
        args: &mut Vec<OsString>,
        table_only: &mut Vec<&'static str>,
    ) {
        let plat_str = match source.platform() {
            Platform::Pc => {
                table_only.push(game.as_str());
                "pc"
            }
            Platform::Xbox => "xbox",
            Platform::Ps2 => return,
        };
        let table = self
            .corrections_dir
            .join(format!("{}-{plat_str}.json", game.as_str()));
        let mut source_arg = OsString::from(format!("{}=", game.as_str()));
        source_arg.push(tree);
        args.extend(args![
            "--gameplay-reference",
            table,
            "--gameplay-source",
            source_arg
        ]);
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
    use std::process::Command;

    // The build stamp hashes these names and bodies in this order. They must
    // match the files on disk exactly, as the old plain embed did, so existing
    // installs see the same data key.
    #[test]
    fn embedded_corrections_match_files_in_stamp_order() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../manifest/data/gameplay/corrections-v1");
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
            assert!(body.as_bytes() == disk.as_slice(), "{name} differs from disk");
        }
        let all: Vec<&str> = embedded_files().map(|(name, _)| name).collect();
        assert_eq!(&all[EMBEDDED_PY.len()..], names.as_slice());
    }

    #[test]
    fn materialized_embedded_py_modules_all_import_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "openbf_embedded_py_import_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mat = MaterializedMissions::materialize(&dir).expect("materialize scripts");

        // Fixed minimum expected set (so dropping any module from EMBEDDED_PY fails).
        let expected_modules = [
            "extract_lua",
            "gen_missions",
            "gameplay_missions",
            "campaign_ir",
            "campaign_programs",
            "version_census",
            "version_geometry",
            "version_sky",
        ];

        let run_ast_and_import_check = |scripts_dir: &Path| -> Option<std::process::Output> {
            let script = format!(
                r#"import ast, importlib, os, sys
scripts_dir = r'{dir}'
sys.path.insert(0, scripts_dir)
expected = {expected:?}
present = {{f[:-3] for f in os.listdir(scripts_dir) if f.endswith('.py')}}
missing_expected = [m for m in expected if m not in present]
if missing_expected:
    sys.exit(f'missing expected modules: {{missing_expected}}')
stdlib = set(sys.stdlib_module_names) | set(sys.builtin_module_names)
missing_imports = []
for mod in sorted(present):
    src = open(os.path.join(scripts_dir, mod + '.py'), encoding='utf-8').read()
    tree = ast.parse(src, filename=mod + '.py')
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                root = alias.name.split('.')[0]
                if root not in stdlib and root not in present:
                    missing_imports.append((mod, root))
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            root = node.module.split('.')[0]
            if root not in stdlib and root not in present:
                missing_imports.append((mod, root))
if missing_imports:
    sys.exit(f'unresolved local imports: {{missing_imports}}')
for mod in sorted(present):
    importlib.import_module(mod)
"#,
                dir = scripts_dir.display(),
                expected = expected_modules
            );
            match Command::new("python3").args(["-I", "-c", &script]).output() {
                Ok(out) => Some(out),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => panic!("failed to invoke python3: {e}"),
            }
        };

        // Skip, not fail, without a usable python3 >= 3.10 (sys.stdlib_module_names);
        // this also covers the Windows Store stub, which exits non-zero.
        let usable_python = Command::new("python3")
            .args(["-I", "-c", "import sys; print(sys.version_info >= (3, 10))"])
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "True");
        if !usable_python {
            eprintln!("skipping embedded module check: no python3 >= 3.10");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let Some(out) = run_ast_and_import_check(&mat.scripts_dir) else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        assert!(
            out.status.success(),
            "embedded Python AST/import check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );

        // Self-check: removing an inside-function imported module (`campaign_ir.py`)
        // MUST cause the AST/import check to fail (proving the test is non-hollow, N2).
        std::fs::remove_file(mat.scripts_dir.join("campaign_ir.py")).unwrap();
        let bad_out = run_ast_and_import_check(&mat.scripts_dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            !bad_out.status.success(),
            "removing campaign_ir.py must fail the embedded module check"
        );
    }
}
