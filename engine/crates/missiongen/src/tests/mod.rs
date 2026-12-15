//! Ported Rust unit and data-gated tests for missiongen (task G4).
//!
//! Covers every missiongen case from scripts/tests/test_gameplay_missions.py,
//! test_bf1_heroes.py, test_hunt_sides.py, test_scripted_destroyables.py, and
//! test_version_census.py. Cases that test offline multi-platform census tools
//! (version_geometry.py, version_sky.py, and non-missiongen parts of
//! version_census.py) have no missiongen counterpart and are documented in
//! the module comments.

use crate::build::BuildCtx;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod bf1_heroes;
mod census;
mod gameplay_missions;
mod hunt_sides;
mod scripted_destroyables;

pub(super) fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

/// Root holding owned game data (extracted/, PC_swbf1_exe, PC_swbf2_exe).
/// Uses OPENBF_DATA_ROOT when set (for worktree runs), otherwise repo_root().
pub(super) fn data_root() -> PathBuf {
    if let Ok(root) = std::env::var("OPENBF_DATA_ROOT") {
        if !root.is_empty() {
            return PathBuf::from(root);
        }
    }
    repo_root()
}

pub(super) fn corrections_dir() -> PathBuf {
    repo_root().join("engine/crates/manifest/data/gameplay/corrections-v1")
}

pub(super) fn ps2_bf1_dir() -> Option<PathBuf> {
    if let Ok(root) = std::env::var("OPENBF_CONSOLE_LUA") {
        if !root.is_empty() {
            let p = PathBuf::from(root).join("bf1/mission");
            return p.is_dir().then_some(p);
        }
    }
    let p = data_root().join("extracted/bf1/lua/mission");
    p.is_dir().then_some(p)
}

pub(super) fn ps2_bf2_dir() -> Option<PathBuf> {
    if let Ok(root) = std::env::var("OPENBF_CONSOLE_LUA") {
        if !root.is_empty() {
            let p = PathBuf::from(root).join("bf2/mission");
            return p.join("kas2g_ctf.luac").is_file().then_some(p);
        }
    }
    let p = data_root().join("extracted/bf2/lua/mission");
    p.join("kas2g_ctf.luac").is_file().then_some(p)
}

pub(super) fn ps2_only_ctx(ps2_bf1: PathBuf, ps2_bf2: PathBuf) -> BuildCtx {
    BuildCtx {
        ps2_bf1,
        ps2_bf2,
        ps2_only: true,
        table_only_games: BTreeSet::new(),
        references: BTreeMap::new(),
    }
}

/// Strip top-level named fields from a rendered mission RON document so tests
/// can compare gameplay fields while ignoring presentation-only fields such as
/// source, voice, music, and camera_shots.
pub(super) fn strip_ron_top_fields(ron_text: &str, drop_fields: &[&str]) -> String {
    let mut out = String::with_capacity(ron_text.len());
    let mut skipping = false;
    let mut depth: i32 = 0;
    for line in ron_text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        if skipping {
            depth += bracket_delta(line);
            if depth <= 0 && line.trim_end().ends_with(',') {
                skipping = false;
                depth = 0;
            }
            continue;
        }
        let is_top_field = line.starts_with("    ") && !line.starts_with("     ");
        if is_top_field {
            if let Some((field, _)) = trimmed.split_once(':') {
                if drop_fields.contains(&field.trim()) {
                    let delta = bracket_delta(line);
                    if delta > 0 || !line.trim_end().ends_with(',') {
                        skipping = true;
                        depth = delta;
                    }
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn bracket_delta(line: &str) -> i32 {
    let mut delta = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for ch in line.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' | '[' | '{' => delta += 1,
            ')' | ']' | '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

pub(super) fn unique_temp_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "openbf-missiongen-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn strip_ron_top_fields_keeps_fields_after_a_dropped_block() {
    let doc = "// note\n(\n    map: \"x\",\n    music: (\n        ambient: [\n            (1, \"a(\"),\n        ],\n    ),\n    camera_shots: [\n        (1.0, 2.0),\n    ],\n    source: \"PS2\",\n    ai: (team: 1),\n)\n";
    let out = strip_ron_top_fields(doc, &["music", "camera_shots", "source"]);
    assert_eq!(out, "(\n    map: \"x\",\n    ai: (team: 1),\n)\n");
}
