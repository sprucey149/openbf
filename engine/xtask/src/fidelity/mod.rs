//! Bot fidelity, sweep, calibration, perf matrix, and session stats tools
//! (cargo xtask fidelity <subcmd>).

pub mod bot_census;
pub mod bot_quality;
pub mod bot_quality_report;
pub mod calibrate_match_length;
pub mod human_profile;
pub mod human_profile_cli;
pub mod loop_spells;
pub mod perf_matrix;
pub mod session_stats;
pub mod sweep_report;
pub mod sweep_seeds;

#[cfg(test)]
mod tests;

use crate::util;
use anyhow::Result;

/// Float sum as Python 3.12+ sum() does it (Neumaier compensation), so
/// means print the same last digit as the old Python tools.
pub fn py_sum<I: IntoIterator<Item = f64>>(xs: I) -> f64 {
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for x in xs {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    if c != 0.0 && c.is_finite() {
        s += c;
    }
    s
}

/// A float as Python str() / repr() prints it (csv rows, f-strings).
pub fn py_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sci = format!("{f:e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..16).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mant}e{sign}{:02}", exp.abs());
    }
    let s = format!("{f}");
    if s.contains('.') {
        s
    } else {
        format!("{s}.0")
    }
}

pub const HELP: &str = "\
fidelity sweep-seeds [args]                       run multi-seed bot sweeps and report/check
fidelity bot-quality [args]                       analyse bot sample CSVs and PS2 reference
fidelity loop-spells <dir> [--min S] [--all] [--rows]
                                                  census RLOOP spells over bot sample CSVs
fidelity bot-census <census|compare|dc|timing|selftest> [args]
                                                  summarise bot census logs and intervals
fidelity calibrate-match-length [args]            measure and refit Instant Action match length
fidelity human-profile <subcmd> [args]            analyse human play logs and bot proxies
fidelity perf-matrix <run|table|compare> [args]   run and compare detailed perf benchmarks
fidelity session-stats [paths...] [args]          summarise playtest session round JSONs";

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{HELP}");
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "sweep-seeds" => sweep_seeds::run(args),
        "bot-quality" => bot_quality_report::run(args),
        "loop-spells" => loop_spells::run(args),
        "bot-census" => bot_census::run(args),
        "calibrate-match-length" => calibrate_match_length::run(args),
        "human-profile" => human_profile_cli::run(args),
        "perf-matrix" => perf_matrix::run(args),
        "session-stats" => session_stats::run(args),
        _ => util::usage(format!(
            "unknown fidelity subcommand {sub} (cargo xtask fidelity --help lists them)"
        )),
    }
}
