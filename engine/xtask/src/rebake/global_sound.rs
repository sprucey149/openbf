//! `cargo xtask rebake global-sound`: the global VO streams' recipe for
//! rebake.sh (the old scripts/global_sound_cache.py, without its cache,
//! which only the old pack.py used).
//!
//! Each game's `bake global-sound` writes into a staging folder beside the
//! output tree, and the finished folder replaces audio/global_<game> by
//! rename, so a failed bake leaves the earlier result whole.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The file names of `dir`, sorted by their bytes.
fn sorted_names(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    entries
}

/// `base/name`, or the first entry of `base` with that name in any case.
fn ci(base: &Path, name: &str) -> PathBuf {
    let direct = base.join(name);
    if direct.exists() {
        return direct;
    }
    sorted_names(base)
        .into_iter()
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or(direct)
}

/// (stream sources, reference banks) of `game` under the sound root `root`.
/// BF1 streams CW and GCW; BF2 streams GLOBAL. Every other sound LVL is a
/// reference, except BF1's TEST.LVL, which is not shipped content.
pub fn recipe(game: &str, root: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let sound = ci(root, "SOUND");
    let (names, excluded): (&[&str], &[&str]) = if game == "bf1" {
        (&["CW.LVL", "GCW.LVL"], &["cw.lvl", "gcw.lvl", "test.lvl"])
    } else {
        (&["GLOBAL.LVL"], &["global.lvl"])
    };
    let sources: Vec<PathBuf> = names.iter().map(|n| ci(&sound, n)).collect();
    let refs: Vec<PathBuf> = sorted_names(&sound)
        .into_iter()
        .filter(|p| {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            p.is_file()
                && name.ends_with(".lvl")
                && name.len() > 4
                && !excluded.contains(&name.as_str())
        })
        .collect();
    if sources
        .iter()
        .chain(&refs)
        .any(|p| p.to_string_lossy().contains(','))
    {
        bail!("global-sound's LVL list cannot represent a comma in an input path");
    }
    Ok((sources, refs))
}

/// `path`, absolute, refused when it or a folder above it is a link.
fn owned(path: &Path) -> Result<PathBuf> {
    let path = super::abs_path(path)?;
    if path.ancestors().any(|p| p.is_symlink()) {
        bail!("output traverses a symlink; select an owned output folder");
    }
    Ok(path)
}

/// Remove a folder or file; nothing when it is not there.
fn discard(path: &Path) -> Result<()> {
    let result = if path.is_dir() && !path.is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", path.display()))
        }
        _ => Ok(()),
    }
}

/// True when `tree` holds a file and no link or special file.
pub(super) fn complete(tree: &Path) -> Result<bool> {
    let mut files = 0usize;
    let mut stack = vec![tree.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                files += 1;
            } else {
                bail!("global-sound output contains a link or special file");
            }
        }
    }
    Ok(files > 0 && tree.join("global.ron").is_file())
}

/// Put `staged` at `destination`; the earlier folder comes back when the
/// rename fails.
pub(super) fn replace_tree(staged: &Path, destination: &Path) -> Result<()> {
    let destination = owned(destination)?;
    let mut name = destination.file_name().unwrap_or_default().to_os_string();
    name.push(".previous");
    let previous = destination.with_file_name(name);
    discard(&previous)?;
    if destination.exists() {
        std::fs::rename(&destination, &previous)?;
    }
    if let Err(e) = std::fs::rename(staged, &destination) {
        if previous.exists() {
            let _ = std::fs::rename(&previous, &destination);
        }
        return Err(e).with_context(|| format!("replacing {}", destination.display()));
    }
    discard(&previous)
}

/// The first `ffmpeg` on PATH.
fn ffmpeg_on_path() -> Option<PathBuf> {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(&name))
        .find(|p| p.is_file())
}

/// Bake one game's streams into `output` through a staging folder in
/// `staging`.
pub(super) fn build(
    game: &str,
    root: &Path,
    output: &Path,
    bake: &Path,
    staging: &Path,
) -> Result<()> {
    let output = owned(output)?;
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (sources, refs) = recipe(game, root)?;
    println!("global-sound {game}: rebuilt");
    let temp = tempfile::Builder::new()
        .prefix("global-sound-")
        .tempdir_in(staging)?;
    let stage = temp.path().join("tree");
    std::fs::create_dir(&stage)?;
    let join = |paths: &[PathBuf]| {
        paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(",")
    };
    let status = Command::new(bake)
        .arg("global-sound")
        .arg(join(&sources))
        .arg(&stage)
        .arg(join(&refs))
        .status()
        .with_context(|| format!("running {}", bake.display()))?;
    if !status.success() {
        bail!("bake global-sound {game} failed ({status})");
    }
    if !complete(&stage)? {
        bail!("global-sound did not write its complete result");
    }
    replace_tree(&stage, &output)
}

/// `rebake global-sound --bake BAKE [--bf1 ROOT] --bf2 ROOT --out DIR`
pub fn run(bake: &Path, bf1: Option<&Path>, bf2: &Path, out: &Path) -> Result<i32> {
    let bake_root = owned(out)?;
    let mut lock_name = bake_root.file_name().unwrap_or_default().to_os_string();
    lock_name.push(".global-sound.lock");
    let lock_path = owned(&bake_root.with_file_name(lock_name))?;
    let staging = bake_root
        .parent()
        .context("--out needs a parent folder")?
        .to_path_buf();
    std::fs::create_dir_all(&staging)?;
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    if lock.try_lock().is_err() {
        bail!("another build is writing this output; retry after it finishes");
    }
    if ffmpeg_on_path().is_none() {
        bail!("global-sound needs ffmpeg on PATH");
    }
    let versions = Command::new(bake)
        .arg("format-versions")
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {} format-versions", bake.display()))?;
    let reported: Option<serde_json::Value> = serde_json::from_slice(&versions.stdout).ok();
    if !versions.status.success()
        || reported
            .as_ref()
            .and_then(|v| v.get("groups")?.get("global-sound")?.as_u64())
            .is_none()
    {
        bail!(
            "{} reports no global-sound version; build it again from this checkout",
            bake.display()
        );
    }
    let audio = bake_root.join("audio");
    if bf1.is_none() {
        discard(&audio.join("global_bf1"))?;
    }
    for (game, root) in [("bf1", bf1), ("bf2", Some(bf2))] {
        if let Some(root) = root {
            build(
                game,
                root,
                &audio.join(format!("global_{game}")),
                bake,
                &staging,
            )?;
        }
    }
    Ok(0)
}
