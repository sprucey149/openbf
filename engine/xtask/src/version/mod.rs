//! version: cross-platform disc/install census, sky, geometry, heights, collision,
//! terrain-play, and measurement report tools.

pub mod census;
pub mod collision;
#[cfg(test)]
mod extra_tests;
pub mod geometry;
pub mod heights;
pub mod py_json;
pub mod report;
pub mod sky;
pub mod terrain_play;

use crate::util::usage;
use anyhow::Result;

pub const HELP: &str = "\
version census scan INPUT --out OUT [--no-geometry]
                                                  scan an install or disc into a census JSON
version census compare LEFT RIGHT --out OUT       compare two census JSON files
version heights compare LEFT RIGHT --out OUT      compare terrain height samples across editions
version collision LEFT RIGHT --out OUT            compare collision mesh distances across editions
version terrain-play REF OTHER BAKED ... --out OUT
                                                  classify terrain height diffs vs baked map
version report CENSUS... --out OUT                build measurement receipt or update doc blocks";

/// cargo xtask version <cmd> ...
pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage(format!("usage:\n{HELP}"));
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "census" => census::run(args),
        "heights" => heights::run(args),
        "collision" => collision::run(args),
        "terrain-play" => terrain_play::run(args),
        "report" => report::run(args),
        _ => usage(format!("unknown version command {cmd}\nusage:\n{HELP}")),
    }
}
