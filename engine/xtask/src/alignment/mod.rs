//! Alignment gate and world fingerprint tools (cargo xtask alignment <subcmd>).

pub mod attachment_check;
pub mod attachment_validate;
pub mod class_inputs;
pub mod collision_check;
pub mod collision_cli;
pub mod contact;
pub mod fingerprint;
pub mod gpu_identity;
pub mod input_stability;
pub mod known;
pub mod model_deps;
pub mod probe;
pub mod pynum;
pub mod pyset;
pub mod query_frame;
pub mod scene;
pub mod scene_surface;
pub mod surface;
pub mod sweep;
pub mod sweep_gate;
pub mod terrain_check;
pub mod terrain_deps;
pub mod terrain_deps_validate;

#[cfg(test)]
mod attach_tests;
#[cfg(test)]
mod commit2_tests;
#[cfg(test)]
mod commit3_tests;
#[cfg(test)]
mod fingerprint_tests;
#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod port_fixtures;
#[cfg(test)]
mod qf_tests;
#[cfg(test)]
mod sweep_tests;
#[cfg(test)]
mod scene_tests;
#[cfg(test)]
mod collision_tests;
#[cfg(test)]
mod model_deps_tests;
#[cfg(test)]
mod gpu_bounds_tests;
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
mod contact_tests;
#[cfg(test)]
mod gate_receipt_tests;
#[cfg(test)]
mod terrain_deps_tests;
#[cfg(test)]
mod terrain_tests;

use crate::util;
use anyhow::Result;

pub const HELP: &str = "\
alignment fingerprint ASSETS MISSIONS MAP [--out FILE]
                                                  hash baked gameplay inputs independently of render art
alignment known [--json]                          print open alignment candidate ledger from data file
alignment terrain --reference DIR --case DIR --map MAP [--out FILE]
                                                  exhaustive terrain facet and dependency check
alignment attachments --reference DIR --case DIR --map MAP --out FILE
                                                  conservative attachment dependency inventory
alignment check --reference DIR --case NAME=ASSETS [--map MAP] --out FILE [...]
                                                  continuous placed art vs collision alignment gate
alignment validate-report --report FILE --reference DIR --case NAME=ASSETS [--tolerance M]
                                                  independently validate an alignment check report
alignment probe --reference DIR --case NAME=ASSETS [--map MAP] --out FILE [...]
                                                  fast sampled active-contact probe against PS2
alignment sweep --reference DIR --case NAME=ASSETS [--map MAP] [--gate] --out FILE [...]
                                                  scene-composed alignment sweep and regression gate";

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{HELP}");
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "fingerprint" => fingerprint::run(args),
        "known" => known::run(args),
        "terrain" => terrain_check::run(args),
        "attachments" => attachment_check::run(args),
        "check" => collision_check::run_check(args),
        "validate-report" => collision_check::run_validate_report(args),
        "probe" => probe::run_probe(args),
        "sweep" => sweep_gate::run_sweep(args),
        _ => util::usage(format!(
            "unknown alignment subcommand {sub} (cargo xtask alignment --help lists them)"
        )),
    }
}
