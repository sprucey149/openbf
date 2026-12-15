//! cargo xtask <cmd>: the repo's developer, CI and release tools in one
//! binary, run from engine/ (alias in engine/.cargo/config.toml).
//!
//! Commands are thin: they parse arguments and call crate code or small
//! modules here. Code players need lives in the library crates instead.
//! Private-only commands live in src/private/, which the public export
//! drops; build.rs sets cfg xtask_private only when that folder exists.

mod alignment;
mod check_provisional;
mod parity;
mod fidelity;
mod gameplay;
mod pack;
#[cfg(xtask_private)]
mod private;
mod re;
mod rebake;
mod release;
mod sim;
mod util;
mod version;

use std::process::ExitCode;

const HELP: &str = "\
cargo xtask <command> [args]

check-provisional [--selftest | GIT_DIFF_ARGS...]
                                                  newly labelled provisional values must name a
                                                  replace:, measure: or trace: plan (default: tree vs HEAD)";

fn print_help() {
    println!("{HELP}");
    for line in parity::HELP.lines() {
        println!("{line}");
    }
    for line in fidelity::HELP.lines() {
        println!("{line}");
    }
    println!("{}", pack::HELP);
    println!("{}", rebake::HELP);
    for line in release::help().lines() {
        println!("{line}");
    }
    for line in re::HELP.lines() {
        println!("{line}");
    }
    for line in version::HELP.lines() {
        println!("{line}");
    }
    for line in gameplay::HELP.lines() {
        println!("{line}");
    }
    for line in sim::HELP.lines() {
        println!("{line}");
    }
    for line in alignment::HELP.lines() {
        println!("{line}");
    }
    #[cfg(xtask_private)]
    for (cmd, help) in private::HELP {
        println!("{cmd:<50}{help}");
    }
}

fn dispatch(mut args: Vec<String>) -> anyhow::Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_help();
        return Ok(0);
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "check-provisional" => check_provisional::run(args),
        "parity" => parity::run(args),
        "fidelity" => fidelity::run(args),
        "pack" => pack::run(args),
        "re" => re::run(args),
        "rebake" => rebake::run(args),
        "release" => release::run(args),
        "sim" => sim::run(args),
        "version" => version::run(args),
        "gameplay" => gameplay::run(args),
        "alignment" => alignment::run(args),
        _ => {
            #[cfg(xtask_private)]
            if let Some(res) = private::run(&cmd, args) {
                return res;
            }
            util::usage(format!(
                "unknown command {cmd} (cargo xtask --help lists them)"
            ))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(args) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) if e.is::<util::UsageError>() => {
            eprintln!("xtask: {e}");
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("xtask: error: {e:#}");
            ExitCode::from(1)
        }
    }
}
