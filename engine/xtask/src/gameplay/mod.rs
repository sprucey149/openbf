//! gameplay: PS2 reference tables, foliage lookup tables, and donor correction tables.
//!
//!     cargo xtask gameplay foliage --bf1 ELF --bf2 ELF --output OUT
//!     cargo xtask gameplay table CENSUS.json ... --out DIR
//!     cargo xtask gameplay corrections REF DONOR --out OUT --programs-out PROG

pub mod corrections;
pub mod corrections_terrain;
pub mod foliage;
pub mod programs;
pub mod table;
#[cfg(test)]
mod tests;

use crate::util::usage;
use anyhow::Result;

pub const HELP: &str = "\
gameplay foliage --bf1 ELF --bf2 ELF --output OUT extract PS2 foliage lookup tables
gameplay table CENSUS... --out DIR                export PS2 reference gameplay table
gameplay corrections REF DONOR --out OUT --programs-out PROG
                                                  generate PS2 gameplay corrections for a donor";

/// cargo xtask gameplay <cmd> ...
pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage(format!("usage:\n{HELP}"));
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "foliage" => foliage::run(args),
        "table" => table::run(args),
        "corrections" => corrections::run(args),
        _ => usage(format!("unknown gameplay command {cmd}\nusage:\n{HELP}")),
    }
}
