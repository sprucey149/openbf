//! Bake only the units whose key changed; take the others from the built game.
//!
//! Setup bakes into a fresh temporary `assets_baked`. The unpacked bake is
//! about twice the size of `openbf.pak` (11.1 GB against 5.1 GB for a full
//! BF1 + BF2 build), so no second unpacked copy is kept. Instead the files of
//! each reused unit are read back out of the current `openbf.pak` (the stock
//! original under `visual_stock/` when a texture pack replaced it) before the
//! changed units run. Each file's size is checked against the record.
//!
//! Safety:
//! - The record is trusted only when the build stamp names its digest, and
//!   setup removes the stamp before it swaps in a new game. A build that
//!   stopped part way has no stamp, so it bakes in full.
//! - A setup that fails or is cancelled leaves the old game, stamp and record
//!   untouched; the next setup reuses from them again. Its own temporary
//!   files are deleted with the setup workspace and never reused.
//! - Every run records which files each unit wrote (size and time compared
//!   before and after it). When a unit that bakes changes or deletes a file of
//!   a reused unit, reuse was not sound: the bake starts again in full and the
//!   two units are recorded as tied.
//! - `OPENBF_FULL_BAKE=1` (or `cargo xtask pack --rebake`) turns reuse off.
//! - Bake only writes no game, so it reuses from the tree kept by
//!   `--keep-baked` and the record beside it ([`kept_record_path`]). Setup
//!   removes that record before it replaces the tree and writes it after.
//!   No stamp vouches for that tree, and a hand edit or a rebake.sh run can
//!   change a file without changing its size, so a unit with any file newer
//!   than the record bakes again ([`edited_units`]).

use super::bake_units::{
    decide, kept_record_path, summary, unit_keys, Decision, Inputs, Key, Record, Unit, UnitRecord,
};
use super::missions::MaterializedMissions;
use super::rebake::{self, BakeTrees};
use super::scan::BuildPlan;
use super::ExecCtx;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Every file (size, time) and folder (None) under a tree, by relative path.
pub type Snapshot = BTreeMap<String, Option<(u64, u128)>>;

pub fn snapshot(root: &Path) -> Result<Snapshot> {
    let mut out = Snapshot::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && prefix.is_empty() => {
                return Ok(out)
            }
            Err(e) => return Err(e).with_context(|| format!("listing {}", dir.display())),
        };
        for entry in rd {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let meta = entry.metadata()?;
            if meta.is_dir() {
                out.insert(rel.clone(), None);
                stack.push((entry.path(), rel));
            } else {
                let t = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                out.insert(rel, Some((meta.len(), t)));
            }
        }
    }
    Ok(out)
}

/// What one unit's run did to the tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Touch {
    /// Files made or changed.
    pub written: BTreeSet<String>,
    /// Files removed.
    pub deleted: BTreeSet<String>,
    /// Folders made.
    pub new_dirs: BTreeSet<String>,
}

impl Touch {
    fn hits(&self, path: &str) -> bool {
        self.written.contains(path) || self.deleted.contains(path)
    }
}

pub fn diff(before: &Snapshot, after: &Snapshot) -> Touch {
    let mut t = Touch::default();
    for (path, meta) in after {
        match (meta, before.get(path)) {
            (None, None) => {
                t.new_dirs.insert(path.clone());
            }
            (Some(m), Some(Some(old))) if m == old => {}
            (Some(_), _) => {
                t.written.insert(path.clone());
            }
            (None, Some(_)) => {}
        }
    }
    for (path, meta) in before {
        if meta.is_some() && !matches!(after.get(path), Some(Some(_))) {
            t.deleted.insert(path.clone());
        }
    }
    t
}

/// A relative archive path with no way out of its folder.
fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains(['\\', ':', '\0'])
        && rel
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The archive entry with the stock bytes of `assets_baked/<rel>`.
fn stock_entry(names: &BTreeSet<String>, rel: &str) -> Option<String> {
    use crate::visual_packs::apply::STOCK_DIR;
    [
        format!("{STOCK_DIR}/assets_baked/{rel}"),
        format!("assets_baked/{rel}"),
    ]
    .into_iter()
    .find(|n| names.contains(n))
}

/// Units whose recorded files are not all in the archive.
pub fn unusable_units(record: &Record, names: &BTreeSet<String>) -> BTreeSet<Unit> {
    Unit::ORDER
        .into_iter()
        .filter(|u| {
            record.units.get(u.name()).is_some_and(|r| {
                r.files
                    .iter()
                    .any(|(f, _)| !safe_rel(f) || stock_entry(names, f).is_none())
                    || r.empty_dirs.iter().any(|d| !safe_rel(d))
            })
        })
        .collect()
}

/// Units of a kept tree's record with a file changed after the record was
/// written at `since` (a hand edit, or rebake.sh writing into the tree),
/// each with the first such file. Files the tree lacks are left to
/// [`unusable_units`].
pub fn edited_units(
    record: &Record,
    tree: &Path,
    since: std::time::SystemTime,
) -> BTreeMap<Unit, String> {
    let mut out = BTreeMap::new();
    for unit in Unit::ORDER {
        let Some(rec) = record.units.get(unit.name()) else {
            continue;
        };
        let edited = rec.files.iter().find(|(rel, _)| {
            safe_rel(rel)
                && std::fs::metadata(tree.join(rel))
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t > since)
        });
        if let Some((rel, _)) = edited {
            out.insert(unit, rel.clone());
        }
    }
    out
}

/// Where the reused units' files come from.
pub enum Source {
    /// The built game's archive.
    Pak(pak::Archive),
    /// A baked tree kept by an earlier setup (bake only).
    Tree(PathBuf),
}

impl Source {
    /// Every entry, named as in the archive (`assets_baked/<rel>`).
    pub fn names(&self) -> Result<BTreeSet<String>> {
        match self {
            Source::Pak(archive) => Ok(archive.names().map(str::to_owned).collect()),
            Source::Tree(root) => Ok(snapshot(root)?
                .into_iter()
                .filter(|(_, meta)| meta.is_some())
                .map(|(rel, _)| format!("assets_baked/{rel}"))
                .collect()),
        }
    }

    /// Write `entry` to `to`; returns its size.
    fn copy(&self, entry: &str, to: &Path) -> Result<u64> {
        match self {
            Source::Pak(archive) => {
                let bytes = archive
                    .read_entry(entry)
                    .with_context(|| format!("reading {entry}"))?;
                std::fs::write(to, &bytes).with_context(|| format!("writing {}", to.display()))?;
                Ok(bytes.len() as u64)
            }
            Source::Tree(root) => {
                let rel = entry
                    .strip_prefix("assets_baked/")
                    .with_context(|| format!("{entry}: not a baked file"))?;
                let from = root.join(rel);
                std::fs::copy(&from, to).with_context(|| format!("copying {}", from.display()))
            }
        }
    }
}

/// Write the files of `units` from `source` into `out_dir`. Returns the count.
pub fn restore(
    source: &Source,
    record: &Record,
    units: &[Unit],
    out_dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize> {
    let names = source.names()?;
    let mut count = 0;
    for unit in units {
        let Some(rec) = record.units.get(unit.name()) else {
            bail!("{} is not in the record", unit.name());
        };
        for dir in &rec.empty_dirs {
            std::fs::create_dir_all(out_dir.join(dir))?;
        }
        for (rel, size) in &rec.files {
            if count % 256 == 0 && cancelled() {
                bail!("setup cancelled");
            }
            if !safe_rel(rel) {
                bail!("unsafe recorded path {rel:?}");
            }
            let entry = stock_entry(&names, rel)
                .with_context(|| format!("{rel}: not in the last build"))?;
            let path = out_dir.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let len = source.copy(&entry, &path)?;
            if len != *size {
                bail!("{entry}: {len} bytes, the record says {size}");
            }
            count += 1;
        }
    }
    Ok(count)
}

/// A baked unit changed a reused unit's file: reuse was not sound.
#[derive(Debug, PartialEq, Eq)]
pub struct Conflict {
    pub baked: Unit,
    pub reused: Unit,
}

/// The record of this run. `touches` holds every baked unit's run.
pub fn build_record(
    keys: &BTreeMap<Unit, Key>,
    decisions: &[Decision],
    last: Option<&Record>,
    touches: &BTreeMap<Unit, Touch>,
    final_tree: &Snapshot,
) -> std::result::Result<Record, Conflict> {
    let reused: Vec<Unit> = decisions
        .iter()
        .filter(|d| !d.bake)
        .map(|d| d.unit)
        .collect();
    let mut record = Record {
        schema: super::bake_units::SCHEMA,
        ..Record::default()
    };
    for unit in &reused {
        let old = last
            .and_then(|r| r.units.get(unit.name()))
            .cloned()
            .unwrap_or_default();
        for (baked, touch) in touches {
            if old.files.iter().any(|(f, _)| touch.hits(f)) {
                return Err(Conflict {
                    baked: *baked,
                    reused: *unit,
                });
            }
        }
        record.units.insert(
            unit.name().to_owned(),
            UnitRecord {
                key: keys[unit].key.clone(),
                fields: keys[unit].fields.clone(),
                ..old
            },
        );
    }
    let empty = |dir: &str| {
        let prefix = format!("{dir}/");
        final_tree.get(dir) == Some(&None)
            && final_tree
                .range(prefix.clone()..)
                .next()
                .is_none_or(|(k, _)| !k.starts_with(&prefix))
    };
    for (unit, touch) in touches {
        let files = touch
            .written
            .iter()
            .filter_map(|f| match final_tree.get(f) {
                Some(Some((len, _))) => Some((f.clone(), *len)),
                _ => None,
            })
            .collect();
        let empty_dirs = touch
            .new_dirs
            .iter()
            .filter(|d| empty(d))
            .cloned()
            .collect();
        record.units.insert(
            unit.name().to_owned(),
            UnitRecord {
                key: keys[unit].key.clone(),
                fields: keys[unit].fields.clone(),
                files,
                empty_dirs,
            },
        );
    }
    // Ties: baked units that touched the same file, and old ties kept by reuse.
    let baked: Vec<(&Unit, &Touch)> = touches.iter().collect();
    for (i, (a, ta)) in baked.iter().enumerate() {
        for (b, tb) in &baked[i + 1..] {
            let shared = ta.written.iter().chain(&ta.deleted).any(|f| tb.hits(f));
            if shared {
                record
                    .ties
                    .insert((a.name().to_owned(), b.name().to_owned()));
            }
        }
    }
    if let Some(last) = last {
        let names: BTreeSet<&str> = reused.iter().map(|u| u.name()).collect();
        for (a, b) in &last.ties {
            if names.contains(a.as_str()) && names.contains(b.as_str()) {
                record.ties.insert((a.clone(), b.clone()));
            }
        }
    }
    Ok(record)
}

fn run_unit(
    unit: Unit,
    ctx: &ExecCtx,
    plan: &BuildPlan,
    trees: &BakeTrees,
    missions: &MaterializedMissions,
) -> Result<()> {
    match unit {
        Unit::Tat1 => rebake::bake_tat1(ctx, trees),
        Unit::Tat2 => rebake::bake_tat2(ctx, trees),
        Unit::Common => rebake::bake_common(ctx, plan, trees, missions),
        Unit::Side => rebake::bake_sides(ctx, trees),
        Unit::Dlc => rebake::bake_dlc(ctx, plan, trees),
        Unit::Classes => rebake::bake_classes(ctx, trees),
        Unit::Sounds => rebake::bake_sounds(ctx, trees),
        Unit::SoundNames => rebake::bake_sound_names(ctx, trees),
        Unit::GlobalSound => rebake::bake_global_sound(ctx, trees),
        Unit::Load => rebake::bake_load_screens(ctx, trees),
        Unit::Maps => rebake::bake_maps(ctx, trees),
        Unit::Beep => rebake::bake_beep(ctx, trees),
        Unit::Foliage => rebake::check_foliage(ctx, plan, trees),
        Unit::Catalog => rebake::bake_stock_catalog(ctx, plan, trees),
    }
}

fn fresh_dir(dir: &Path) -> Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("clearing {}", dir.display())),
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))
}

fn all_bake(why: &str) -> Vec<Decision> {
    Unit::ORDER
        .into_iter()
        .map(|unit| Decision {
            unit,
            bake: true,
            why: why.to_owned(),
        })
        .collect()
}

/// Where step 5 reuses units from.
#[derive(Clone, Copy, Debug)]
pub enum ReuseFrom<'a> {
    /// The game at this path, its archive and its trusted record.
    Game(&'a Path),
    /// A tree kept by `--keep-baked` and the record beside it (bake only).
    KeptTree(&'a Path),
}

/// The last run's record and where its files are, or None to bake in full.
fn last_build(from: ReuseFrom<'_>) -> Option<(Record, Source)> {
    match from {
        ReuseFrom::Game(game_out) => {
            let record = Record::load_trusted(game_out)?;
            let archive = pak::find_archive(game_out)?;
            Some((record, Source::Pak(archive)))
        }
        ReuseFrom::KeptTree(tree) => {
            let record = Record::load_at(&kept_record_path(tree))?;
            tree.is_dir()
                .then(|| (record, Source::Tree(tree.to_path_buf())))
        }
    }
}

/// What step 5 left in `trees.out_dir`.
pub struct Baked {
    /// The record to write beside the new game; None when the bake tool
    /// reports no group versions.
    pub record: Option<Record>,
    /// Some units were taken from the last build instead of baked.
    pub reused: bool,
}

/// Step 5 of setup: bake what changed into `trees.out_dir`, reusing the rest
/// from the last build.
pub fn bake_assets(
    ctx: &ExecCtx,
    from: ReuseFrom<'_>,
    plan: &BuildPlan,
    trees: &BakeTrees,
    missions: &MaterializedMissions,
    full: bool,
) -> Result<Baked> {
    let full = full || std::env::var_os("OPENBF_FULL_BAKE").is_some_and(|v| v == "1");
    bake_assets_with(ctx, from, plan, trees, missions, full)
}

fn bake_assets_with(
    ctx: &ExecCtx,
    from: ReuseFrom<'_>,
    plan: &BuildPlan,
    trees: &BakeTrees,
    missions: &MaterializedMissions,
    full: bool,
) -> Result<Baked> {
    fresh_dir(&trees.out_dir)?;
    let keys = crate::build_stamp::bake_formats(&ctx.bake_bin)
        .and_then(|f| Inputs::from_formats(&f))
        .and_then(|mut inputs| {
            inputs.identify(plan, &ctx.ffmpeg_bin);
            inputs.choose(ctx.restore_audio, ctx.menu_font_core.as_deref());
            unit_keys(&inputs)
        });
    let keys = match keys {
        Ok(keys) => keys,
        Err(e) => {
            ctx.step(5, "baking game assets");
            ctx.log(&format!("Baking every group (no group versions: {e:#})"));
            for unit in Unit::ORDER {
                run_unit(unit, ctx, plan, trees, missions)?;
            }
            return Ok(Baked {
                record: None,
                reused: false,
            });
        }
    };

    let found = if full { None } else { last_build(from) };
    let found = found.and_then(|(rec, source)| match source.names() {
        Ok(names) => {
            let mut unusable = unusable_units(&rec, &names);
            if let Source::Tree(tree) = &source {
                let since = std::fs::metadata(kept_record_path(tree)).and_then(|m| m.modified());
                let edited = match since {
                    Ok(since) => edited_units(&rec, tree, since),
                    // No time to compare with: trust no unit of the tree.
                    Err(_) => Unit::ORDER.map(|u| (u, String::new())).into(),
                };
                for (unit, file) in edited {
                    if !file.is_empty() {
                        ctx.log(&format!(
                            "{file} changed after the kept bake was recorded; {} bakes again",
                            unit.name()
                        ));
                    }
                    unusable.insert(unit);
                }
            }
            Some((unusable, rec, source))
        }
        Err(e) => {
            ctx.log(&format!("Could not list the last build ({e:#})"));
            None
        }
    });
    let (unusable, mut last, archive) = match found {
        Some((unusable, rec, source)) => (unusable, Some(rec), Some(source)),
        None => (BTreeSet::new(), None, None),
    };
    let mut decisions = if full {
        all_bake("full bake")
    } else {
        decide(&keys, last.as_ref(), &unusable)
    };

    let (label, lines) = summary(&decisions);
    ctx.step(5, &label);
    for line in &lines {
        ctx.log(line);
    }
    let reused: Vec<Unit> = decisions
        .iter()
        .filter(|d| !d.bake)
        .map(|d| d.unit)
        .collect();
    if let (Some(rec), Some(archive), false) = (&last, &archive, reused.is_empty()) {
        let cancelled = || ctx.cancel.load(std::sync::atomic::Ordering::SeqCst);
        match restore(archive, rec, &reused, &trees.out_dir, &cancelled) {
            Ok(n) => ctx.log(&format!(
                "Took {n} files of the reused groups from the last build"
            )),
            Err(e) => {
                ctx.check_cancelled()?;
                ctx.log(&format!(
                    "Could not reuse the last build ({e:#}); baking every group"
                ));
                fresh_dir(&trees.out_dir)?;
                decisions = all_bake("the last build could not be read");
                last = None;
            }
        }
    }
    drop(archive);

    let mut touches = BTreeMap::new();
    let mut before = snapshot(&trees.out_dir)?;
    for d in decisions.iter().filter(|d| d.bake) {
        ctx.check_cancelled()?;
        run_unit(d.unit, ctx, plan, trees, missions)?;
        let after = snapshot(&trees.out_dir)?;
        touches.insert(d.unit, diff(&before, &after));
        before = after;
    }
    match build_record(&keys, &decisions, last.as_ref(), &touches, &before) {
        Ok(record) => Ok(Baked {
            record: Some(record),
            reused: decisions.iter().any(|d| !d.bake),
        }),
        Err(Conflict { baked, reused }) if !full => {
            ctx.log(&format!(
                "{} changed files of {}, which was reused; baking every group",
                baked.name(),
                reused.name()
            ));
            bake_assets_with(ctx, from, plan, trees, missions, true)
        }
        Err(c) => bail!("a full bake reported a reused unit ({c:?})"),
    }
}

#[cfg(test)]
#[path = "bake_reuse_tests.rs"]
mod tests;
