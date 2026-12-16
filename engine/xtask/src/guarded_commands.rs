//! The commands the oracle guard protects: gates, bake-versions,
//! oracle-guard, check-no-python and the private land, publish and
//! export-public (with the other private commands). main.rs hands every
//! command here first and keeps no arm for these, so adding a command there
//! never touches this dispatch. The selftest checks main.rs names none of
//! them.

use anyhow::Result;

/// The commands this module owns, as typed after cargo xtask.
pub const COMMANDS: &[&str] = &[
    "gates",
    "bake-versions",
    "oracle-guard",
    "check-no-python",
    "land",
    "publish",
    "export-public",
];

/// Run cmd if it is a guarded or private command. None leaves args
/// untouched for main.rs.
pub fn run(cmd: &str, args: &mut Vec<String>) -> Option<Result<i32>> {
    let take = |a: &mut Vec<String>| std::mem::take(a);
    match cmd {
        "gates" => Some(crate::gates::run(take(args))),
        "bake-versions" => Some(crate::gates::bake_versions::run(take(args))),
        "oracle-guard" => Some(crate::gates::oracle_guard::run(take(args))),
        "check-no-python" => Some(crate::check_no_python::run(take(args))),
        #[cfg(xtask_private)]
        _ => crate::private::run(cmd, args),
        #[cfg(not(xtask_private))]
        _ => None,
    }
}
