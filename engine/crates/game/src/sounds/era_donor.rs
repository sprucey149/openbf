//! An army's voice on a map whose sound bank has no sub-level of its era.
//!
//! Ours: the original never pairs an army with a planet of the other era, so
//! each single-era planet's sound LVL holds only its own era's sub-level
//! (BF1 `end1gcw`, `hot1gcw`, `geo1cw`, `kam1cw`; BF2 `end1gcw`, `hot1gcw`,
//! `geo1cw`). Galactic Conquest and Instant Action's era mix field the other
//! era's armies there, and without this their chatter, cries, squad talk and
//! commander lines find no property.
//!
//! The missing sub-level is filled from the same era's sub-level of a donor
//! map of the same game (BF2 `kas2`, then `uta1`; BF1 `nab1`, then `bes1`),
//! under the target map's own name for it (`end1cw`). The audio is the
//! game's global voice streams, which every map of that game already reads,
//! so only the property records move. What is taken: every record with a
//! take on the global voice streams (some lines have takes the bake holds
//! no file for, as on the donor itself) (unit chatter and squad lines,
//! commander post, bleed, low-reinforcement, leaving and bonus lines), and
//! the sample-bank records the battle's classes name (their hurt and death
//! cries). The map's own sub-level, named first by the mission, still wins
//! for every name it defines; an army of the other era looks its lines up
//! in its own era's sub-level first (`crate::foley::foreign_armies`).

use super::{Bank, SoundLib};
use crate::classdb::fnv1a_lowercase as hash;
use std::collections::BTreeSet;
use std::path::Path;

/// The era of a stock army's lines, as a sub-level suffix.
fn era_of(faction: &str) -> Option<&'static str> {
    match faction {
        "rep" | "cis" => Some("cw"),
        "all" | "imp" => Some("gcw"),
        _ => None,
    }
}

/// Donor maps per game, best first: each has both eras' sub-levels.
fn donors(game: &str) -> &'static [&'static str] {
    match game {
        "bf2" => &["kas2", "uta1"],
        "bf1" => &["nab1", "bes1"],
        _ => &[],
    }
}

/// The map key of a baked map dir (`bf1_end1` -> `end1`).
fn map_key(map_dir: &Path) -> &str {
    let dir = map_dir.file_name().and_then(|d| d.to_str()).unwrap_or("");
    dir.strip_prefix("bf1_")
        .or_else(|| dir.strip_prefix("bf2_"))
        .unwrap_or(dir)
}

impl SoundLib {
    /// Fill each army's era sub-level the map's bank lacks from a donor
    /// map's (module doc). `wanted` are name hashes the battle's classes
    /// ask (cries), taken from the donor even when they are sample-bank
    /// records. Returns the records added.
    pub(super) fn import_missing_eras(
        &mut self,
        map_dir: &Path,
        factions: [&str; 2],
        wanted: &BTreeSet<u32>,
    ) -> usize {
        // A bank without sub-levels (a mod's, or a bake before them) gives
        // no way to tell which era it holds.
        if self.map.by_level.is_empty() {
            return 0;
        }
        let Some(root) = map_dir.parent() else {
            return 0;
        };
        let Some(game) = pak::read_to_string(map_dir.join("manifest.ron"))
            .ok()
            .and_then(|s| ron::from_str::<manifest::ManifestHead>(&s).ok())
            .map(|m| m.source_game.to_ascii_lowercase())
        else {
            return 0;
        };
        let map = map_key(map_dir).to_owned();
        let mut eras: Vec<&str> = factions.iter().filter_map(|f| era_of(f)).collect();
        eras.dedup();
        let mut added = 0;
        for era in eras {
            let level = hash(&format!("{map}{era}"));
            let own = self
                .map
                .by_level
                .iter()
                .any(|((l, _), p)| *l == level && !self.imported_level(p));
            if own {
                continue;
            }
            for donor in donors(&game) {
                if *donor == map {
                    continue;
                }
                let dir = root.join(format!("{game}_{donor}")).join("sounds");
                let Some(bank) = Bank::load(&dir) else {
                    continue;
                };
                let from = hash(&format!("{donor}{era}"));
                if !bank.by_level.keys().any(|(l, _)| *l == from) {
                    continue;
                }
                added += self.adopt_level(&bank, from, level, wanted);
                break;
            }
        }
        added
    }

    /// A record this module put into the map's bank, so a second call (the
    /// classes' cries after the battle's voice) tells a filled sub-level
    /// from the map's own.
    fn imported_level(&self, p: &super::SoundProp) -> bool {
        self.donor_records.contains(&(p.level, p.name_hash))
    }

    /// Copy the donor's sub-level `from` into the map's bank as `to`,
    /// keeping only what plays here (module doc).
    fn adopt_level(&mut self, bank: &Bank, from: u32, to: u32, wanted: &BTreeSet<u32>) -> usize {
        let mut keys: Vec<u32> = bank
            .by_level
            .keys()
            .filter(|(l, _)| *l == from)
            .map(|(_, h)| *h)
            .collect();
        keys.sort_unstable();
        let mut added = 0;
        for name in keys {
            if self.map.by_level.contains_key(&(to, name)) {
                continue;
            }
            let Some(prop) = bank.by_level.get(&(from, name)) else {
                continue;
            };
            let voice = prop.stream.is_some()
                && !prop.segments.is_empty()
                && prop
                    .segments
                    .iter()
                    .any(|(id, _)| self.global_files.contains_key(id));
            let sampled = wanted.contains(&name) && !prop.samples.is_empty();
            if !voice && !sampled {
                continue;
            }
            let mut prop = prop.clone();
            if sampled {
                // The donor's WAVs by absolute path, under ids free in the
                // map's bank (`Bank::import_props_with`).
                let Some(paths) = prop
                    .samples
                    .iter()
                    .map(|(id, _)| {
                        bank.sample_path(*id)
                            .and_then(|p| std::path::absolute(p).ok())
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                for (sample, path) in prop.samples.iter_mut().zip(paths) {
                    let mut id = sample.0;
                    while self.map.sample_paths.contains_key(&id) {
                        id = id.wrapping_sub(1);
                    }
                    self.map
                        .sample_paths
                        .insert(id, path.to_string_lossy().into_owned());
                    sample.0 = id;
                }
                let mut layers = prop.layers.clone();
                self.map.import_props_with(bank, &mut layers, true);
            }
            prop.level = to;
            self.map.by_level.insert((to, name), prop);
            self.donor_records.insert((to, name));
            added += 1;
        }
        added
    }
}
