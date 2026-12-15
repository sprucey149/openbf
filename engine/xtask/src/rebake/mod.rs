//! cargo xtask rebake <step>: the steps scripts/rebake.sh runs between its
//! bake commands. rebake.sh builds xtask once and runs the binary.

mod content;
mod dlc;
mod global_sound;
mod inputs;

#[cfg(test)]
mod content_tests;
#[cfg(test)]
mod dlc_tests;
#[cfg(test)]
mod global_sound_tests;
#[cfg(test)]
mod inputs_tests;
#[cfg(test)]
#[allow(dead_code)]
pub(crate) mod testing;

use crate::util::{usage, Args};
use anyhow::Result;
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
rebake scan [--root DIR] [--iso-dir DIR]          the copies a hand-run scripts/rebake.sh bakes from
                                                  (summary on stderr, SCAN_* lines on stdout)
rebake pc-data <bf1|bf2> DIR                      exit 0 when DIR holds that game's PC LVLs
rebake check-console DIR                          refuse a BF2 tree that is not PS2 data
rebake check-bf1-reference DIR                    refuse a PC BF1 build without PS2 BF1 data
rebake forget-keys OUT [GROUP...]                 drop the old pack keys of the groups baked
rebake shell-credits SHELL.LVL OUT.json           BF2's credits as JSON (missiongen)
rebake dlc --source S [--source S] --ingame INGAME.LVL --out DIR --bake BAKE
                                                  bake the optional DLC heroes
rebake global-sound --bake BAKE [--bf1 ROOT] --bf2 ROOT --out DIR
                                                  bake the global VO streams";

/// `path` made absolute with `.` and `..` dropped by name, as Python's
/// os.path.abspath: links are not followed.
pub fn abs_path(path: &Path) -> Result<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// `path` with every link resolved, as Python's os.path.realpath: the part
/// that does not exist yet is kept as written.
pub fn real_path(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut rest = Vec::new();
    let mut here = path.as_path();
    loop {
        if let Ok(real) = std::fs::canonicalize(here) {
            let mut out = real;
            out.extend(rest.iter().rev());
            return Ok(out);
        }
        match (here.parent(), here.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                here = parent;
            }
            _ => return Ok(path),
        }
    }
}

/// Drop the keys the old scripts/pack.py kept beside the real output folder
/// (`<out>.groups/<group>.json`) for the groups this run bakes, so the next
/// pack bakes them again its own way. No group named means every key.
pub fn forget_keys(out: &Path, groups: &[String]) -> Result<()> {
    let real = real_path(out)?;
    let mut name = real.file_name().unwrap_or_default().to_os_string();
    name.push(".groups");
    let keys = real.with_file_name(name);
    let mut names: Vec<String> = if groups.is_empty() {
        std::fs::read_dir(&keys)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_str()?.to_owned();
                name.strip_suffix(".json").map(str::to_owned)
            })
            .collect()
    } else {
        groups.to_vec()
    };
    if names.iter().any(|g| g == "side") {
        names.push("dlc".into());
    }
    for group in names {
        let key = keys.join(format!("{group}.json"));
        match std::fs::remove_file(&key) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).map_err(|e| anyhow::anyhow!("removing {}: {e}", key.display()))
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn run(mut items: Vec<String>) -> Result<i32> {
    if items.is_empty() {
        return usage(format!("rebake needs a step:\n{HELP}"));
    }
    let step = items.remove(0);
    if step == "forget-keys" {
        if let Some(bad) = items.iter().find(|a| a.starts_with("--")) {
            return usage(format!("unrecognized argument: {bad}"));
        }
        if items.is_empty() {
            return usage("expected arguments: OUT [GROUP...]");
        }
        let out = PathBuf::from(items.remove(0));
        forget_keys(&out, &items)?;
        return Ok(0);
    }
    let mut a = Args::new(items);
    match step.as_str() {
        "scan" => {
            let root = a.value("--root")?;
            let iso_dir = a.value("--iso-dir")?;
            a.positional(0, "")?;
            inputs::run(root, iso_dir)
        }
        "pc-data" => {
            let p = a.positional(2, "<bf1|bf2> DIR")?;
            Ok(
                if content::pc_game(Path::new(&p[1])) == Some(p[0].as_str()) {
                    0
                } else {
                    2
                },
            )
        }
        "check-console" => {
            let p = a.positional(1, "DIR")?;
            if content::is_ps2_bf2_tree(Path::new(&p[0])) {
                return Ok(0);
            }
            eprintln!("rebake: {}", content::MISSING_CONSOLE_BF2);
            Ok(2)
        }
        "check-bf1-reference" => {
            let p = a.positional(1, "DIR")?;
            if content::has_ps2_bf1_reference(Path::new(&p[0])) {
                return Ok(0);
            }
            eprintln!("rebake: {}", content::MISSING_BF1_REFERENCE);
            Ok(1)
        }
        "shell-credits" => {
            let p = a.positional(2, "SHELL.LVL OUT.json")?;
            missiongen::shell_credits::write(Path::new(&p[0]), Path::new(&p[1]))?;
            Ok(0)
        }
        "dlc" => {
            let sources = a.values("--source")?;
            let ingame = a.value("--ingame")?;
            let out = a.value("--out")?;
            let bake = a.value("--bake")?;
            a.positional(0, "")?;
            let (Some(ingame), Some(out), Some(bake)) = (ingame, out, bake) else {
                return usage("dlc needs --ingame, --out and --bake");
            };
            if sources.is_empty() {
                return usage("dlc needs --source");
            }
            dlc::run(sources, ingame, out, bake)
        }
        "global-sound" => {
            let bake = a.value("--bake")?;
            let bf1 = a.value("--bf1")?.filter(|v| !v.is_empty());
            let bf2 = a.value("--bf2")?;
            let out = a.value("--out")?;
            a.positional(0, "")?;
            let (Some(bake), Some(bf2), Some(out)) = (bake, bf2, out) else {
                return usage("global-sound needs --bake, --bf2 and --out");
            };
            global_sound::run(
                Path::new(&bake),
                bf1.as_deref().map(Path::new),
                Path::new(&bf2),
                Path::new(&out),
            )
        }
        _ => usage(format!("unknown rebake step {step}:\n{HELP}")),
    }
}
