//! Is the built game current with the installed engine and tools?
//!
//! A bundled release builds the playable game once (`openbf_data/game/openbf`
//! plus `openbf.pak`). An update replaces the engine and the bake tools in
//! `versions/<v>/bin/` but not that copy, so after an update the game would
//! still run the old engine. Setup now writes `build_stamp.json` beside the
//! game, and the launcher compares it with what is installed:
//!
//! - data key: `bake format-versions` (one number per bake group), the setup
//!   pipeline's [`PIPELINE_VERSION`] and [`missions_digest`]. A difference
//!   means the built game is out of date: run setup again. Setup reuses the
//!   bake units whose keys did not change (`pipeline::bake_units`) and always
//!   generates the missions afresh.
//! - engine: the built executable is a plain copy of `bin/openbf-engine` (setup
//!   always splits the data into `openbf.pak`). When only that differs, copying
//!   the new engine over it ("relink") is enough and takes seconds.
//!
//! The comparison is equality, so a rollback to an older version is caught the
//! same way as an update. Setup removes the stamp just before it swaps in the
//! new files, so an interrupted build reads as "needs a rebuild", never as
//! current. Source checkouts are not checked: `cargo xtask pack` keeps `dist/`
//! current there.

use crate::paths::{LauncherPaths, EXE_SUFFIX};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// File beside the built game.
pub const STAMP_FILE: &str = "build_stamp.json";
/// Raised when the stamp's meaning changes; an old stamp then reads as stale.
pub const SCHEMA: u32 = 1;

/// Version of what the launcher's setup code (`src/pipeline/`) writes into the
/// built game.
///
/// Bump rule: raise it by one in the same commit as any pipeline change that
/// alters the baked output (files written, their bytes, the mounts packed, the
/// steps run on the game files). Do not raise it for refactors, logging, UI
/// text, tests or comments. A bump makes every player rebuild from their game
/// files after the update, so it must mean the old build is really wrong. The
/// bake tool's own formats (`bake format-versions`) and the mission generator
/// ([`missions_digest`]) are keyed separately and need no bump here.
pub const PIPELINE_VERSION: u32 = 1;

/// What built the current game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildStamp {
    pub schema: u32,
    /// Launcher version that built it (for reports only).
    pub launcher_version: String,
    /// SHA-256 of the engine copied into the game.
    pub engine_sha256: String,
    /// [`data_key`] of the tools that baked the data.
    pub data_key: String,
    /// `bake format-versions` as printed (for reports only).
    pub bake_formats: String,
    /// Digest of the per-unit bake record beside the game
    /// (`pipeline::bake_units`), so the next setup can reuse unchanged units.
    /// Absent in stamps from v0.2.0 and older: that game bakes in full once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bake_groups: Option<String>,
}

/// What the launcher should do before Play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Freshness {
    /// Not checked: a source checkout, or the tools to check are missing.
    Unchecked,
    /// No built game yet (first install): Setup builds it.
    NotBuilt,
    /// The game matches the installed engine and tools.
    Current,
    /// Only the engine changed: copy it in, then play.
    Relink,
    /// The baked data is out of date, or the last build did not finish.
    Rebuild(RebuildReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildReason {
    /// No stamp: built by an older launcher, or a build stopped part way.
    NoStamp,
    /// The bake formats, pipeline version, mission generator or stamp schema differ.
    DataChanged,
    /// The engine changed and the game cannot take a plain engine copy.
    EngineNotSeparable,
}

impl Freshness {
    /// Play may start (after a relink, for [`Freshness::Relink`]).
    pub fn playable(&self) -> bool {
        matches!(self, Self::Unchecked | Self::Current | Self::Relink)
    }

    pub fn needs_rebuild(&self) -> bool {
        matches!(self, Self::Rebuild(_))
    }
}

/// The decision, from facts gathered by [`check_with`].
pub fn assess(
    game_built: bool,
    stamp: Option<&BuildStamp>,
    current_data_key: &str,
    engine_same: bool,
    relinkable: bool,
) -> Freshness {
    if !game_built {
        return Freshness::NotBuilt;
    }
    let Some(stamp) = stamp else {
        return Freshness::Rebuild(RebuildReason::NoStamp);
    };
    if stamp.schema != SCHEMA || stamp.data_key != current_data_key {
        return Freshness::Rebuild(RebuildReason::DataChanged);
    }
    if engine_same {
        Freshness::Current
    } else if relinkable {
        Freshness::Relink
    } else {
        Freshness::Rebuild(RebuildReason::EngineNotSeparable)
    }
}

/// Where the stamp of the game at `game_out` lives.
pub fn stamp_path(game_out: &Path) -> PathBuf {
    game_out.with_file_name(STAMP_FILE)
}

impl BuildStamp {
    pub fn load(game_out: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(stamp_path(game_out)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, game_out: &Path) -> Result<()> {
        let path = stamp_path(game_out);
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        if let Err(e) = crate::pipeline::replace_file(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

/// Remove the stamp: the game beside it is about to change.
pub fn clear(game_out: &Path) -> Result<()> {
    match std::fs::remove_file(stamp_path(game_out)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("removing the build stamp"),
    }
}

/// `bake format-versions`, trimmed.
pub fn bake_formats(bake_bin: &Path) -> Result<String> {
    let mut cmd = std::process::Command::new(bake_bin);
    cmd.arg("format-versions")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::pipeline::hide_console(&mut cmd);
    let out = cmd
        .output()
        .with_context(|| format!("running {} format-versions", bake_bin.display()))?;
    if !out.status.success() {
        bail!(
            "{} format-versions failed ({})",
            bake_bin.display(),
            out.status
        );
    }
    let text = String::from_utf8(out.stdout).context("bake format-versions output")?;
    let text = text.trim();
    if text.is_empty() {
        bail!("bake format-versions printed nothing");
    }
    Ok(text.to_owned())
}

/// Digest of everything besides the engine that decides the baked data.
pub fn data_key(bake_formats: &str) -> String {
    let mut h = Sha256::new();
    let mut part = |bytes: &[u8]| {
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    part(&SCHEMA.to_le_bytes());
    part(bake_formats.as_bytes());
    part(&PIPELINE_VERSION.to_le_bytes());
    part(missions_digest().as_bytes());
    hex(&h.finalize())
}

/// Digest of what decides the generated missions: the missiongen version
/// and the correction tables it reads.
pub fn missions_digest() -> String {
    let mut h = Sha256::new();
    let mut part = |bytes: &[u8]| {
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    part(b"missiongen");
    part(&missiongen::VERSION.to_le_bytes());
    for (name, body) in crate::pipeline::missions::embedded_corrections() {
        part(name.as_bytes());
        part(body.as_bytes());
    }
    hex(&h.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let mut ba = vec![0u8; 1 << 20];
    let mut bb = vec![0u8; 1 << 20];
    loop {
        let Ok(n) = fa.read(&mut ba) else {
            return false;
        };
        if n == 0 {
            return true;
        }
        if fb.read_exact(&mut bb[..n]).is_err() || ba[..n] != bb[..n] {
            return false;
        }
    }
}

/// The game keeps its data in `openbf.pak` beside it and carries none itself,
/// so a new engine can replace the executable alone.
pub fn relinkable(game_out: &Path) -> bool {
    let carries_none = matches!(pak::Archive::open(game_out), Ok(None));
    let pak_file = game_out.with_file_name(pak::PAK_NAME);
    carries_none && matches!(pak::Archive::open(&pak_file), Ok(Some(_)))
}

/// Check the game at `game_out` against `base_engine` and `bake_bin`.
pub fn check_with(game_out: &Path, base_engine: &Path, bake_bin: &Path) -> Freshness {
    let built = game_out.is_file() && pak::find_archive(game_out).is_some();
    if !built {
        return Freshness::NotBuilt;
    }
    let Ok(formats) = bake_formats(bake_bin) else {
        return Freshness::Unchecked;
    };
    let stamp = BuildStamp::load(game_out);
    assess(
        true,
        stamp.as_ref(),
        &data_key(&formats),
        same_bytes(game_out, base_engine),
        relinkable(game_out),
    )
}

/// Size and modification time of every file [`check`] reads; equal keys give
/// equal answers, so the launcher can skip the check (it runs a process and
/// reads two engine copies) when the window regains focus. Built without
/// running anything: the bake tool is keyed by the files in the runtime `bin/`
/// folder, whose path changes with every installed version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckKey(Vec<(PathBuf, Option<(u64, std::time::SystemTime)>)>);

impl CheckKey {
    pub fn of(paths: &LauncherPaths) -> Self {
        let mut files = vec![paths.game_out.clone(), stamp_path(&paths.game_out)];
        files.push(paths.game_out.with_file_name(pak::PAK_NAME));
        files.extend(paths.base_game_bin());
        if let Some(bin) = paths.runtime_bin_dir() {
            files.push(bin.join(format!("openbf-bake{EXE_SUFFIX}")));
            files.push(bin.join(format!("bake{EXE_SUFFIX}")));
        }
        Self(
            files
                .into_iter()
                .map(|f| {
                    let meta = std::fs::metadata(&f)
                        .ok()
                        .and_then(|m| Some((m.len(), m.modified().ok()?)));
                    (f, meta)
                })
                .collect(),
        )
    }
}

/// [`check`], reusing `cache` when nothing it reads has changed.
pub fn check_cached(paths: &LauncherPaths, cache: &mut Option<(CheckKey, Freshness)>) -> Freshness {
    let key = CheckKey::of(paths);
    if let Some((k, f)) = cache {
        if *k == key {
            return f.clone();
        }
    }
    let fresh = check(paths);
    *cache = Some((key, fresh.clone()));
    fresh
}

/// [`check_with`] for this install; [`Freshness::Unchecked`] outside a
/// bundled release or when the engine or bake tool is missing.
pub fn check(paths: &LauncherPaths) -> Freshness {
    if !paths.is_bundled_release() {
        return Freshness::Unchecked;
    }
    if !paths.is_game_ready() {
        return Freshness::NotBuilt;
    }
    match (paths.base_game_bin(), paths.bake_bin()) {
        (Some(engine), Some(bake)) if engine != paths.game_out => {
            check_with(&paths.game_out, &engine, &bake)
        }
        _ => Freshness::Unchecked,
    }
}

/// Write the stamp for a game just built from `base_engine` with `bake_bin`.
pub fn write(game_out: &Path, base_engine: &Path, bake_bin: &Path) -> Result<BuildStamp> {
    write_with_groups(game_out, base_engine, bake_bin, None)
}

/// [`write`], naming the per-unit bake record written beside the game.
pub fn write_with_groups(
    game_out: &Path,
    base_engine: &Path,
    bake_bin: &Path,
    bake_groups: Option<String>,
) -> Result<BuildStamp> {
    let formats = bake_formats(bake_bin)?;
    let stamp = BuildStamp {
        schema: SCHEMA,
        launcher_version: crate::updater::CURRENT_VERSION.to_owned(),
        engine_sha256: sha256_file(base_engine)?,
        data_key: data_key(&formats),
        bake_formats: formats,
        bake_groups,
    };
    stamp.save(game_out)?;
    Ok(stamp)
}

/// Copy `base_engine` over the built game's executable, keeping its
/// `openbf.pak`, and update the stamp. Only for [`Freshness::Relink`].
pub fn relink_with(game_out: &Path, base_engine: &Path) -> Result<()> {
    if !relinkable(game_out) {
        bail!("the built game keeps its data inside the executable; rebuild it instead");
    }
    let mut stamp = BuildStamp::load(game_out).context("the build stamp is missing")?;
    let staged = game_out.with_file_name(format!("openbf.new{EXE_SUFFIX}"));
    let _ = std::fs::remove_file(&staged);
    std::fs::copy(base_engine, &staged)
        .with_context(|| format!("copying {} to {}", base_engine.display(), staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Err(e) = crate::pipeline::replace_file(&staged, game_out) {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    stamp.engine_sha256 = sha256_file(base_engine)?;
    stamp.launcher_version = crate::updater::CURRENT_VERSION.to_owned();
    stamp.save(game_out)
}

/// [`relink_with`] for this install.
pub fn relink(paths: &LauncherPaths) -> Result<()> {
    let engine = paths
        .base_game_bin()
        .filter(|e| *e != paths.game_out)
        .context("the installed engine was not found")?;
    relink_with(&paths.game_out, &engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(key: &str) -> BuildStamp {
        BuildStamp {
            schema: SCHEMA,
            launcher_version: "0.0.0".into(),
            engine_sha256: "e".into(),
            data_key: key.into(),
            bake_formats: "{}".into(),
            bake_groups: None,
        }
    }

    #[test]
    fn assess_covers_first_install_interrupted_update_rollback_and_relink() {
        let s = stamp("k1");
        // First install: nothing built.
        assert_eq!(assess(false, None, "k1", false, false), Freshness::NotBuilt);
        // Built by an older launcher, or a build stopped after removing the stamp.
        assert_eq!(
            assess(true, None, "k1", true, true),
            Freshness::Rebuild(RebuildReason::NoStamp)
        );
        // Nothing changed.
        assert_eq!(assess(true, Some(&s), "k1", true, true), Freshness::Current);
        // Engine-only update, or a rollback to an engine with the same data.
        assert_eq!(assess(true, Some(&s), "k1", false, true), Freshness::Relink);
        assert_eq!(
            assess(true, Some(&s), "k1", false, false),
            Freshness::Rebuild(RebuildReason::EngineNotSeparable)
        );
        // Bake formats or setup code changed, either direction.
        assert_eq!(
            assess(true, Some(&s), "k2", true, true),
            Freshness::Rebuild(RebuildReason::DataChanged)
        );
        let mut old_schema = s.clone();
        old_schema.schema = SCHEMA + 1;
        assert_eq!(
            assess(true, Some(&old_schema), "k1", true, true),
            Freshness::Rebuild(RebuildReason::DataChanged)
        );
        assert!(Freshness::Relink.playable());
        assert!(!Freshness::Rebuild(RebuildReason::NoStamp).playable());
    }

    #[test]
    fn data_key_follows_bake_formats_and_is_stable() {
        let a = data_key(r#"{"groups":{"maps":10},"schema":1}"#);
        assert_eq!(a, data_key(r#"{"groups":{"maps":10},"schema":1}"#));
        assert_ne!(a, data_key(r#"{"groups":{"maps":11},"schema":1}"#));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn check_key_changes_when_the_game_or_stamp_changes() {
        let dir = std::env::temp_dir().join(format!("openbf_stamp_key_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = LauncherPaths::from_exe(&dir.join("openbf-launcher"), None);
        let empty = CheckKey::of(&paths);
        assert_eq!(empty, CheckKey::of(&paths));
        std::fs::create_dir_all(paths.game_out.parent().unwrap()).unwrap();
        std::fs::write(&paths.game_out, b"exe").unwrap();
        let built = CheckKey::of(&paths);
        assert_ne!(empty, built);
        stamp("k").save(&paths.game_out).unwrap();
        assert_ne!(built, CheckKey::of(&paths));

        // A cached answer is reused until a file changes.
        let mut cache = Some((CheckKey::of(&paths), Freshness::Relink));
        assert_eq!(check_cached(&paths, &mut cache), Freshness::Relink);
        clear(&paths.game_out).unwrap();
        assert_eq!(check_cached(&paths, &mut cache), check(&paths));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stamp_round_trips_and_clears() {
        let dir = std::env::temp_dir().join(format!("openbf_stamp_rt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let game = dir.join("openbf");
        assert_eq!(BuildStamp::load(&game), None);
        stamp("k").save(&game).unwrap();
        assert_eq!(BuildStamp::load(&game), Some(stamp("k")));
        clear(&game).unwrap();
        clear(&game).unwrap();
        assert_eq!(BuildStamp::load(&game), None);
        std::fs::write(stamp_path(&game), "not json").unwrap();
        assert_eq!(BuildStamp::load(&game), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
