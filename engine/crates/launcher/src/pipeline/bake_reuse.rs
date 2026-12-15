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
//! - `OPENBF_FULL_BAKE=1` turns reuse off.

use super::bake_units::{
    decide, summary, unit_keys, Decision, Inputs, Key, Record, Unit, UnitRecord,
};
use super::missions::MaterializedMissions;
use super::rebake::{self, BakeTrees};
use super::scan::BuildPlan;
use super::ExecCtx;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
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

/// Write the files of `units` from `archive` into `out_dir`. Returns the count.
pub fn restore(
    archive: &pak::Archive,
    record: &Record,
    units: &[Unit],
    out_dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<usize> {
    let names: BTreeSet<String> = archive.names().map(str::to_owned).collect();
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
                .with_context(|| format!("{rel}: not in the game archive"))?;
            let bytes = archive
                .read_entry(&entry)
                .with_context(|| format!("reading {entry}"))?;
            if bytes.len() as u64 != *size {
                bail!("{entry}: {} bytes, the record says {size}", bytes.len());
            }
            let path = out_dir.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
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

/// Step 5 of setup: bake what changed into `trees.out_dir`, reusing the rest
/// from the game at `game_out`. Returns the record to write beside the new
/// game, or None when the bake tool reports no group versions.
pub fn bake_assets(
    ctx: &ExecCtx,
    game_out: &Path,
    plan: &BuildPlan,
    trees: &BakeTrees,
    missions: &MaterializedMissions,
) -> Result<Option<Record>> {
    let full = std::env::var_os("OPENBF_FULL_BAKE").is_some_and(|v| v == "1");
    bake_assets_with(ctx, game_out, plan, trees, missions, full)
}

fn bake_assets_with(
    ctx: &ExecCtx,
    game_out: &Path,
    plan: &BuildPlan,
    trees: &BakeTrees,
    missions: &MaterializedMissions,
    full: bool,
) -> Result<Option<Record>> {
    fresh_dir(&trees.out_dir)?;
    let keys = crate::build_stamp::bake_formats(&ctx.bake_bin)
        .and_then(|f| Inputs::from_formats(&f))
        .and_then(|mut inputs| {
            inputs.identify(plan, &ctx.ffmpeg_bin);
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
            return Ok(None);
        }
    };

    let mut last = (!full).then(|| Record::load_trusted(game_out)).flatten();
    let archive = last.as_ref().and_then(|_| pak::find_archive(game_out));
    if archive.is_none() {
        last = None;
    }
    let unusable = match (&last, &archive) {
        (Some(rec), Some(a)) => unusable_units(rec, &a.names().map(str::to_owned).collect()),
        _ => BTreeSet::new(),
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
        Ok(record) => Ok(Some(record)),
        Err(Conflict { baked, reused }) if !full => {
            ctx.log(&format!(
                "{} changed files of {}, which was reused; baking every group",
                baked.name(),
                reused.name()
            ));
            bake_assets_with(ctx, game_out, plan, trees, missions, true)
        }
        Err(c) => bail!("a full bake reported a reused unit ({c:?})"),
    }
}

#[cfg(test)]
#[path = "bake_reuse_tests.rs"]
mod tests;
