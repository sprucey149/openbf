//! sim: simulation regression gates and first-divergence trace differ
//! (ported from scripts/round_goldens.py, scripts/one_player_gate.py, scripts/fdiff.py).

pub mod fdiff;
pub mod one_player_gate;
pub mod round_goldens;
#[cfg(test)]
mod tests;

use crate::util::usage;
use anyhow::Result;

pub const HELP: &str = "\
sim round-goldens [OPTIONS]                       check or bless pinned whole-round sim hashes
sim one-player-gate [--bin BIN] [--assets DIR] [--update]
                                                  check or update one-player scripted + LAN soak gate
sim fdiff A B [--groups ...] [--tol F=E ...] [--coarser-quanta] [--self-test]
                                                  first divergence between two openbf-trace 1 streams";

/// cargo xtask sim <cmd> ...
pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage(format!("usage:\n{HELP}"));
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "round-goldens" => round_goldens::run(args),
        "one-player-gate" => one_player_gate::run(args),
        "fdiff" => fdiff::run(args),
        _ => usage(format!("unknown sim command {cmd}\nusage:\n{HELP}")),
    }
}
