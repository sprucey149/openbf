//! audition: listen to a map's baked sound bank (scripts/audition.sh runs
//! this; ported from the Python inside it, same output).
//!
//! The discs store every sound property and sample id as an FNV hash, so the
//! baked WAVs are named <bank>/<hash>.wav. bake sound-names recovers the names
//! it can into <mapdir>/sounds/names.ron; this joins the two so a human can
//! browse: property -> weighted sample list -> WAV path.

use anyhow::{Context, Result};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

pub const HELP: &str = "\
audition list|play|export <map> [outdir] [filter]   list, play or copy out a map's baked sounds by name";

const USAGE: &str = "\
Listen to a map's baked sound bank.

The discs store every sound property and sample id as an FNV hash and ship no
strings, so the baked WAVs are named `<bank>/<hash>.wav`. `bake sound-names`
recovers the readable names it can (see crates/bake/src/sound_names.rs) into
`<mapdir>/sounds/names.ron`; this script joins the two so a human can browse.

  scripts/audition.sh list   <map> [filter]        what is in the bank
  scripts/audition.sh play   <map> [filter]        play them in order
  scripts/audition.sh export <map> <outdir> [flt]  copy out under real names

  map    = a directory name under engine/assets_baked (tat1, bf1_hot1, ...)
  filter = case-insensitive substring of the property name, e.g. rifle
           (properties with no recovered name are matched by their hex hash)

Examples:
  scripts/audition.sh list  bf1_hot1
  scripts/audition.sh play  tat1 rifle_fire
  scripts/audition.sh export bf2_kas2 /tmp/kashyyyk-sounds";

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\((\d+),\s*"([^"]+)",\s*(Direct|Derived)\)"#).unwrap());
static SAMPLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\((\d+),\s*"([0-9a-f]{8}/[0-9a-f]{8}\.wav)"\)"#).unwrap());
static PROP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)name_hash:\s*(\d+),(.*?)samples:\s*\[(.*?)\],\s*layers").unwrap()
});
static WEIGHTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((\d+),\s*[-\d.]+\)").unwrap());

fn usage() -> Result<i32> {
    println!("{USAGE}");
    Ok(1)
}

/// cargo xtask audition MODE MAP [OUTDIR] [FILTER]. OPENBF_CWD (set by the
/// script) is where a relative OUTDIR is taken from.
pub fn run(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 {
        return usage();
    }
    let (mode, map) = (args[0].as_str(), args[1].as_str());
    let mut rest = &args[2..];
    let baked = crate::util::repo_root().join("engine").join("assets_baked");
    let dir = baked.join(map).join("sounds");
    if !dir.join("sounds.ron").is_file() {
        eprintln!(
            "no baked sounds for '{map}' ({}/sounds.ron missing).",
            dir.display()
        );
        eprintln!("maps with sounds:");
        eprintln!("{}", maps_with_sounds(&baked));
        eprintln!("run: scripts/rebake.sh sounds");
        return Ok(1);
    }
    let mut outdir = String::new();
    if mode == "export" {
        if rest.is_empty() {
            return usage();
        }
        outdir = rest[0].clone();
        rest = &rest[1..];
    }
    let filter = rest.first().cloned().unwrap_or_default();
    let mut player = Vec::new();
    if mode == "play" {
        player = match pick_player() {
            Some(p) => p,
            None => {
                eprintln!("no audio player found (tried aplay, paplay, ffplay)");
                return Ok(1);
            }
        };
    }
    let out_path = match std::env::var_os("OPENBF_CWD") {
        Some(cwd) if !cwd.is_empty() => PathBuf::from(cwd).join(&outdir),
        _ => PathBuf::from(&outdir),
    };
    let mut out = std::io::stdout().lock();
    join(
        mode, map, &dir, &outdir, &out_path, &filter, &player, &mut out,
    )
}

/// What `ls -d */sounds | cut -d/ -f1 | tr '\n' ' '` printed.
fn maps_with_sounds(baked: &Path) -> String {
    let mut names: Vec<String> = std::fs::read_dir(baked)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir() && e.path().join("sounds").symlink_metadata().is_ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.iter().map(|n| format!("{n} ")).collect()
}

/// aplay is the most predictable for raw mono WAVs; ffplay needs no ALSA device.
fn pick_player() -> Option<Vec<String>> {
    let opts: [&[&str]; 3] = [
        &["aplay", "-q"],
        &["paplay"],
        &["ffplay", "-nodisp", "-autoexit", "-loglevel", "quiet"],
    ];
    opts.iter()
        .find(|o| crate::util::which(o[0]).is_some())
        .map(|o| o.iter().map(|s| s.to_string()).collect())
}

/// A property's label: its recovered name and source, or its hex hash.
fn label(names: &HashMap<u128, (String, String)>, h: u128) -> (String, String) {
    match names.get(&h) {
        Some((n, src)) if !n.is_empty() => (n.clone(), src.clone()),
        _ => (format!("{h:08x}"), "hash".to_string()),
    }
}

fn num(s: &str) -> u128 {
    s.parse().unwrap_or(u128::MAX)
}

/// The join and the chosen mode (the old Python half of the script).
#[allow(clippy::too_many_arguments)]
pub fn join(
    mode: &str,
    mapname: &str,
    d: &Path,
    outdir: &str,
    out_path: &Path,
    filter: &str,
    player: &[String],
    out: &mut dyn Write,
) -> Result<i32> {
    let filt = filter.to_lowercase();
    let sounds = std::fs::read_to_string(d.join("sounds.ron")).context("reading sounds.ron")?;
    let mut names: HashMap<u128, (String, String)> = HashMap::new();
    let npath = d.join("names.ron");
    if npath.exists() {
        let text = std::fs::read_to_string(&npath).context("reading names.ron")?;
        for c in NAME.captures_iter(&text) {
            names.insert(num(&c[1]), (c[2].to_string(), c[3].to_string()));
        }
    } else {
        eprintln!("(no names.ron \u{2014} run: scripts/rebake.sh sounds; names stay hex)");
    }
    let samples: HashMap<u128, String> = SAMPLE
        .captures_iter(&sounds)
        .map(|c| (num(&c[1]), c[2].to_string()))
        .collect();

    // A planet's SOUND LVL defines a property once per sublevel, so collapse
    // by hash and take the union of the samples, in first-seen order.
    let mut order: Vec<u128> = Vec::new();
    let mut by_hash: HashMap<u128, Vec<u128>> = HashMap::new();
    for m in PROP.captures_iter(&sounds) {
        let h = num(&m[1]);
        for c in WEIGHTED.captures_iter(&m[3]) {
            let i = num(&c[1]);
            if samples.contains_key(&i) {
                by_hash
                    .entry(h)
                    .or_insert_with(|| {
                        order.push(h);
                        Vec::new()
                    })
                    .push(i);
            }
        }
    }
    let mut props: Vec<(u128, Vec<u128>)> = order
        .iter()
        .map(|h| {
            let mut seen = HashSet::new();
            let uniq = by_hash[h]
                .iter()
                .copied()
                .filter(|i| seen.insert(*i))
                .collect();
            (*h, uniq)
        })
        .collect();
    // Named first (alphabetical), then the unnamed by hash.
    props.sort_by_cached_key(|(h, _)| {
        let (n, src) = label(&names, *h);
        (src == "hash", n.to_lowercase())
    });
    let sel: Vec<&(u128, Vec<u128>)> = props
        .iter()
        .filter(|(h, _)| filt.is_empty() || label(&names, *h).0.to_lowercase().contains(&filt))
        .collect();

    if sel.is_empty() {
        let named = props
            .iter()
            .filter(|(h, _)| label(&names, *h).1 != "hash")
            .count();
        writeln!(
            out,
            "no properties in {mapname} match {} ({} playable of which {named} named)",
            crate::util::quote_repr(&filt),
            props.len()
        )?;
        return Ok(0);
    }

    match mode {
        "list" => {
            let mut tot = 0;
            for (h, ids) in &sel {
                let (n, src) = label(&names, *h);
                let secs: Vec<f64> = ids
                    .iter()
                    .filter_map(|i| wav_seconds(&d.join(&samples[i])))
                    .collect();
                tot += ids.len();
                let dur = if secs.is_empty() {
                    "   ?  ".to_string()
                } else {
                    format!("{:5.2}s", crate::json::num::fsum(secs))
                };
                writeln!(out, "{n:<52} {src:<7} {:>2} sample(s) {dur}", ids.len())?;
            }
            writeln!(
                out,
                "\n{} properties, {tot} samples  [{mapname}]",
                sel.len()
            )?;
            writeln!(
                out,
                "Direct = string found verbatim on the discs; Derived = recombined candidate that matched the hash \
(may be a collision); hash = name not recovered."
            )?;
        }
        "play" => {
            writeln!(
                out,
                "playing {} properties from {mapname} \u{2014} ctrl-C to stop",
                sel.len()
            )?;
            for (h, ids) in &sel {
                let (n, src) = label(&names, *h);
                for (k, i) in ids.iter().enumerate() {
                    writeln!(out, "  {n}  [{}/{}] {src}", k + 1, ids.len())?;
                    out.flush()?;
                    let _ = Command::new(&player[0])
                        .args(&player[1..])
                        .arg(d.join(&samples[i]))
                        .status();
                }
            }
        }
        "export" => {
            std::fs::create_dir_all(out_path).with_context(|| format!("creating {outdir}"))?;
            let mut written = 0;
            for (h, ids) in &sel {
                let (n, src) = label(&names, *h);
                let sub = if src != "hash" {
                    out_path.join(&n)
                } else {
                    out_path.join("_unnamed").join(&n)
                };
                std::fs::create_dir_all(&sub)
                    .with_context(|| format!("creating {}", sub.display()))?;
                for (k, i) in ids.iter().enumerate() {
                    std::fs::copy(d.join(&samples[i]), sub.join(format!("{:02}.wav", k + 1)))
                        .with_context(|| format!("copying {}", samples[i]))?;
                    written += 1;
                }
            }
            writeln!(
                out,
                "exported {written} samples in {} folders -> {outdir}",
                sel.len()
            )?;
            writeln!(
                out,
                "(_unnamed/ holds the properties whose name could not be recovered)"
            )?;
        }
        _ => {
            eprintln!("unknown mode {}", crate::util::quote_repr(mode));
            return Ok(1);
        }
    }
    Ok(0)
}

/// Seconds of a 16-bit mono WAV: the RIFF header is 44 bytes and the rate is
/// at offset 24. None when the file cannot be read.
fn wav_seconds(p: &Path) -> Option<f64> {
    let size = std::fs::metadata(p).ok()?.len() as f64;
    let mut hdr = Vec::new();
    {
        use std::io::Read;
        std::fs::File::open(p)
            .ok()?
            .take(44)
            .read_to_end(&mut hdr)
            .ok()?;
    }
    let rate = hdr
        .get(24..hdr.len().min(28))
        .unwrap_or(&[])
        .iter()
        .rev()
        .fold(0u64, |a, &b| (a << 8) | b as u64);
    Some((size - 44.0) / 2.0 / (rate.max(1) as f64))
}

#[cfg(test)]
#[path = "audition_tests.rs"]
mod tests;
