//! `cargo xtask rebake dlc`: bake only the optional DLC heroes (Kit Fisto and
//! Asajj Ventress) from the folders the scan chose (the old
//! scripts/bake_dlc.py). rebake.sh runs it after its side group. Missing
//! DLC is a no-op. It does not clear an earlier bake: rebake.sh owns that.

use anyhow::{bail, Context, Result};
use launcher::pipeline::scan::{detect_dlc, detect_hero_sounds, DlcSource};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The source bake: PS2 geometry first, then by path, member and offset.
fn preferred(candidates: &[DlcSource]) -> Option<&DlcSource> {
    candidates.iter().min_by(|a, b| {
        let key = |s: &DlcSource| {
            (
                s.platform != "ps2",
                s.path.as_os_str().to_owned(),
                s.member.clone().unwrap_or_default(),
                s.offset,
            )
        };
        key(a).cmp(&key(b))
    })
}

/// A PC copy lending its larger textures to a PS2 source.
fn pc_donor<'a>(candidates: &'a [DlcSource], chosen: &DlcSource) -> Option<&'a DlcSource> {
    if chosen.platform != "ps2" {
        return None;
    }
    candidates
        .iter()
        .filter(|s| s.platform == "pc")
        .min_by(|a, b| {
            let key = |s: &DlcSource| {
                (
                    s.path.as_os_str().to_owned(),
                    s.member.clone().unwrap_or_default(),
                    s.offset,
                )
            };
            key(a).cmp(&key(b))
        })
}

/// Refuse an output that is a link, under one, a file, a root, inside an
/// input folder or the source itself.
fn check_output(out: &Path, roots: &[PathBuf], chosen: &Path) -> Result<()> {
    if out.ancestors().any(|p| p.is_symlink()) {
        bail!("DLC output must be an owned directory, without symlink ancestors");
    }
    if out.parent().is_none() || out.is_file() {
        bail!("DLC output must be an owned directory");
    }
    for root in roots {
        if root.is_dir() {
            let real = std::fs::canonicalize(root)?;
            if out == real || out.starts_with(&real) {
                bail!("DLC output must be outside the input directories");
            }
        }
    }
    if std::fs::canonicalize(chosen).is_ok_and(|real| real == out) {
        bail!("DLC output cannot replace its source");
    }
    Ok(())
}

fn run_bake(bake: &Path, args: &[PathBuf]) -> Result<()> {
    let status = Command::new(bake)
        .args(args)
        .status()
        .with_context(|| format!("running {}", bake.display()))?;
    if !status.success() {
        bail!("{} {} failed ({status})", bake.display(), args[0].display());
    }
    Ok(())
}

/// Bake the preferred source into `out`; the chosen source, or None when
/// no input holds the heroes.
pub fn bake_dlc(
    inputs: &[PathBuf],
    ingame: &Path,
    out: &Path,
    bake: &Path,
) -> Result<Option<DlcSource>> {
    let roots: Vec<PathBuf> = inputs
        .iter()
        .map(std::path::absolute)
        .collect::<Result<_, _>>()?;
    let candidates: Vec<DlcSource> = roots.iter().flat_map(|r| detect_dlc(r)).collect();
    let Some(chosen) = preferred(&candidates) else {
        return Ok(None);
    };
    let pc = pc_donor(&candidates, chosen);
    let out = super::abs_path(out)?;
    check_output(&out, &roots, &chosen.path)?;
    let ingame = std::path::absolute(ingame)?;
    if !ingame.is_file() {
        bail!("DLC heroes need the PS2 BF2 INGAME.LVL reference");
    }
    let bake = std::path::absolute(bake)?;
    let temp = tempfile::Builder::new().prefix("openbf-dlc-").tempdir()?;
    let lvl = temp.path().join("heroes.lvl");
    std::fs::write(&lvl, chosen.read_bytes()?)?;
    let mut args = vec!["dlc-heroes".into(), lvl, ingame.clone(), out.clone()];
    if let Some(pc) = pc {
        let donor = temp.path().join("pc-heroes.lvl");
        std::fs::write(&donor, pc.read_bytes()?)?;
        args.push(donor);
    }
    run_bake(&bake, &args)?;
    drop(temp);
    bake_sounds(&roots, &ingame, &out, &bake);
    Ok(Some(chosen.clone()))
}

/// The heroes' own sound effects, when a source folder holds them.
/// Optional: a hero without them still plays, so a bank the bake cannot
/// read is reported and left out rather than stopping the build.
fn bake_sounds(roots: &[PathBuf], ingame: &Path, out: &Path, bake: &Path) {
    let bank = roots
        .iter()
        .filter_map(|r| detect_hero_sounds(r))
        .min_by_key(|p| p.metadata().map(|m| m.len()).unwrap_or(u64::MAX));
    let core = ingame.parent().and_then(|dir| {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("core.lvl"))
            })
    });
    let (Some(bank), Some(core)) = (bank, core) else {
        println!("DLC heroes: no sound bank of their own found; they use the game's sounds");
        return;
    };
    if let Err(e) = run_bake(bake, &["dlc-sounds".into(), bank, core, out.to_path_buf()]) {
        println!("DLC heroes: their sound bank was not baked ({e}); they use the game's sounds");
    }
}

/// `rebake dlc --source S [--source S] --ingame INGAME.LVL --out DIR --bake BAKE`
pub fn run(sources: Vec<String>, ingame: String, out: String, bake: String) -> Result<i32> {
    let sources: Vec<PathBuf> = sources.into_iter().map(PathBuf::from).collect();
    match bake_dlc(
        &sources,
        Path::new(&ingame),
        Path::new(&out),
        Path::new(&bake),
    ) {
        Ok(None) => println!("DLC heroes absent; ordinary game assets unchanged"),
        Ok(Some(source)) => {
            let member = source
                .member
                .as_ref()
                .map(|m| format!("::{m}"))
                .unwrap_or_default();
            println!(
                "DLC heroes baked from {}{member} ({})",
                source.path.display(),
                source.platform
            );
        }
        Err(e) => {
            eprintln!("DLC bake: {e:#}");
            return Ok(1);
        }
    }
    Ok(0)
}
