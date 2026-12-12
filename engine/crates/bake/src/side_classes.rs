//! The building-turret classes a BF2 map's worlds place without carrying
//! them (card VTUR2): BF2's `SIDE/TUR.LVL`, one `lvl_` sublevel per class,
//! read by the mission lua (`ReadDataFile("SIDE\\tur.lvl", "tur_bldg_laser",
//! …)`). `crate::map` joins the pulled sublevels to its walk as layer content.
//! Issue #202 adds the faction side LVLs (`SIDE/REP.LVL` and the like): a
//! placed `commandpost` class is pulled from the sublevel its name hashes to.

use anyhow::{anyhow, Result};
use std::path::Path;

/// `SIDE/TUR.LVL` beside the map's directory — the conquest missions of 11
/// of the 17 BF2 ground maps read it. BF1 ships none (its turrets are the
/// maps' own classes). `None` when it is absent.
pub(crate) fn side_classes_lvl(lvl_path: &str) -> Option<std::path::PathBuf> {
    Path::new(lvl_path)
        .parent()
        .and_then(|p| p.parent())
        .map(|p| crate::join_ci(p, "SIDE/TUR.LVL"))
        .filter(|p| p.is_file())
}

/// The content of every `lvl_` sublevel of `side` (a [`side_classes_lvl`])
/// whose `entc` is a class the map's worlds place (`instance_classes`) and
/// the map does not define (`defined`): the whole sublevel — its models,
/// `skel`s, `coll`/`prim`, textures and weapon classes, the unit the
/// mission's `ReadDataFile` loads — minus any `wrld`/`plan`/`plnp`/`lght`
/// (a TUR sublevel carries none). Which sublevel holds a class is read from
/// its `entc` TYPE, not from the sublevel's hashed tag. Every TUR.LVL
/// sublevel ends with its one turret `entc`.
pub(crate) fn pull_side_classes<'a>(
    side: &'a [u8],
    instance_classes: &std::collections::BTreeSet<String>,
    defined: &std::collections::HashSet<String>,
) -> Result<(Vec<mungefs::Chunk<'a>>, Vec<String>)> {
    let inner = mungefs::open(side).map_err(|e| anyhow!("{e}"))?;
    let mut out = Vec::new();
    let mut taken = Vec::new();
    for c in mungefs::chunks(inner) {
        let c = c.map_err(|e| anyhow!("{e}"))?;
        if &c.tag != b"lvl_" {
            continue;
        }
        for sub in c.children().flatten() {
            let items: Vec<_> = sub.children().flatten().collect();
            let wants = items.iter().any(|i| {
                &i.tag == b"entc"
                    && mungefs::entity::EntityClass::parse(i).is_ok_and(|e| {
                        let n = e.name.to_ascii_lowercase();
                        let hit = instance_classes.contains(&n)
                            && !defined.contains(&n)
                            && !taken.contains(&n);
                        if hit {
                            taken.push(n);
                        }
                        hit
                    })
            });
            if wants {
                out.extend(
                    items
                        .into_iter()
                        .filter(|i| !matches!(&i.tag, b"wrld" | b"plan" | b"plnp" | b"lght")),
                );
            }
        }
    }
    Ok((out, taken))
}

/// Bases a faction side sublevel is pulled for (issue #202). BF1 Geonosis'
/// conquest mission loads its Republic forward centre, a `commandpost`, by
/// sublevel name: `ReadDataFile("SIDE\\rep.lvl", "rep_bldg_forwardcenter", ...)`
/// (analysis/re-skipped-classes.md section 5). A scan of every ground and
/// space map LVL of both discs finds one other placed class in a named side
/// sublevel, BF2 Coruscant space's `rep_veh_remote_terminal`; it is left out
/// so no other map's bake changes. replace: widen once that class is wanted.
pub(crate) const NAMED_SIDE_BASES: &[&str] = &["commandpost"];

/// The faction side LVLs beside the map's directory that could hold one of
/// `classes`: `SIDE/<prefix>.LVL`, the prefix being the class name before its
/// first `_` (`rep_bldg_forwardcenter` -> `SIDE/REP.LVL`). TUR is
/// [`side_classes_lvl`]'s. Sorted, each once; only files that exist.
pub(crate) fn named_side_lvls<'c>(
    lvl_path: &str,
    classes: impl IntoIterator<Item = &'c String>,
) -> Vec<std::path::PathBuf> {
    let Some(root) = Path::new(lvl_path).parent().and_then(|p| p.parent()) else {
        return Vec::new();
    };
    let stems: std::collections::BTreeSet<String> = classes
        .into_iter()
        .filter_map(|c| c.split_once('_').map(|(p, _)| p.to_ascii_uppercase()))
        .filter(|p| !p.is_empty() && p != "TUR" && p.bytes().all(|b| b.is_ascii_alphanumeric()))
        .collect();
    stems
        .into_iter()
        .map(|s| crate::join_ci(root, &format!("SIDE/{s}.LVL")))
        .filter(|p| p.is_file())
        .collect()
}

/// The content of each `lvl_` sublevel of the faction side LVL `side` whose
/// hashed tag names a class in `wanted` (placed by the map, defined nowhere
/// in it), when that sublevel holds that class's `entc` with a base in
/// [`NAMED_SIDE_BASES`]: what the mission's `ReadDataFile` of that name
/// loads. Taken classes are added to `taken` (a class is pulled once).
/// `wrld`/`plan`/`plnp`/`lght` are dropped as in [`pull_side_classes`].
pub(crate) fn pull_named_side_classes<'a>(
    side: &'a [u8],
    wanted: &std::collections::BTreeSet<String>,
    taken: &mut Vec<String>,
) -> Result<Vec<mungefs::Chunk<'a>>> {
    let by_tag: std::collections::HashMap<u32, &String> = wanted
        .iter()
        .map(|c| (mungefs::fnv1a_lowercase(c), c))
        .collect();
    let inner = mungefs::open(side).map_err(|e| anyhow!("{e}"))?;
    let mut out = Vec::new();
    for c in mungefs::chunks(inner) {
        let c = c.map_err(|e| anyhow!("{e}"))?;
        if &c.tag != b"lvl_" {
            continue;
        }
        for sub in c.children().flatten() {
            let Some(class) = by_tag.get(&sub.tag_u32()).copied() else {
                continue;
            };
            if taken.contains(class) {
                continue;
            }
            let items: Vec<_> = sub.children().flatten().collect();
            let holds = items.iter().any(|i| {
                &i.tag == b"entc"
                    && mungefs::entity::EntityClass::parse(i).is_ok_and(|e| {
                        e.name.eq_ignore_ascii_case(class)
                            && NAMED_SIDE_BASES
                                .iter()
                                .any(|b| e.base.eq_ignore_ascii_case(b))
                    })
            });
            if holds {
                taken.push(class.clone());
                out.extend(
                    items
                        .into_iter()
                        .filter(|i| !matches!(&i.tag, b"wrld" | b"plan" | b"plnp" | b"lght")),
                );
            }
        }
    }
    Ok(out)
}

/// [`named_side_lvls`] read into `store` (set here, once) and pulled with
/// [`pull_named_side_classes`] for the classes in `wanted`, in file order.
/// Logs each side LVL that gave a class. Best effort: a side LVL that cannot
/// be read or parsed (a mod's own SIDE folder, say) is warned about and
/// skipped, so it can never fail the map's bake.
pub(crate) fn pull_named_for_map<'a>(
    lvl_path: &str,
    wanted: &std::collections::BTreeSet<String>,
    store: &'a std::cell::OnceCell<Vec<(std::path::PathBuf, Vec<u8>)>>,
) -> Vec<mungefs::Chunk<'a>> {
    let bufs = store.get_or_init(|| {
        named_side_lvls(lvl_path, wanted)
            .into_iter()
            .filter_map(|p| match crate::gameplay::read_with_original(&p) {
                Ok((b, _)) => Some((p, b)),
                Err(e) => {
                    eprintln!("side classes: skipped {}: {e:#}", p.display());
                    None
                }
            })
            .collect()
    });
    let mut out = Vec::new();
    let mut taken = Vec::new();
    for (path, buf) in bufs {
        let before = taken.len();
        match pull_named_side_classes(buf, wanted, &mut taken) {
            Ok(pulled) => {
                if taken.len() > before {
                    eprintln!(
                        "side classes: {} chunk(s) from {} for {}",
                        pulled.len(),
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        taken[before..].join(" ")
                    );
                }
                out.extend(pulled);
            }
            Err(e) => {
                taken.truncate(before);
                eprintln!("side classes: skipped {}: {e:#}", path.display());
            }
        }
    }
    out
}
