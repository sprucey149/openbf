//! Reverse-engineering and developer tools (cargo xtask re <subcmd>).

pub mod analysis_index;
pub mod annotate;
pub mod calc;
pub mod cards;
pub mod check;
pub mod dev_tools;
pub mod eedis;
pub mod elfrd;
pub mod ucfb_tree;
pub mod vu1dis;

#[cfg(test)]
mod absence_tests;
#[cfg(test)]
mod tests;

use crate::util;
use anyhow::Result;

pub const HELP: &str = "\
re check <hash|fn|absent|check-absence|writers|word|callers> ...
                                                  PS2 RE corpus and ELF self-checks
re annotate-hashes --names PATH ... [--root DIR]  annotate FNV name-hash literals in decomp corpora
re calc <int|off|ptrchain|hilo|va2off|off2va|struct> ...
                                                  deterministic RE arithmetic and struct layout
re ucfb-tree FILE [opts]                          walk a ucfb LVL chunk tree
re analysis-index [--check] [--root DIR]          generate analysis/INDEX.md
re cards <check|list|show|new> ...                validate and manage technical issue cards
re eedis <bf1|bf2> <va_start> <va_end>            disassemble PS2 R5900 / COP2 instructions
re vu1dis <bf1|bf2> [lo hi | tags | find PAT]     disassemble PS2 VU1 main program
re elfrd <elf> <va_hex> [n=16]                    dump 32-bit words from a PS2 ELF via PT_LOAD
re refs <b1|b2> <va_hex>...                       find jal, j and data-word references in an ELF
re pure-move-check <old> <new>...                 verify a file split moved code without edits
re xkey <display> <key HEX|close|list>            raw X11 XTEST key/close helper for Xvfb
re mix <log|snapshot> <baked_root> [opts]         offline audio mix and limiter analysis";

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{HELP}");
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "check" => check::run(args),
        "annotate-hashes" => annotate::run(args),
        "calc" => calc::run(args),
        "ucfb-tree" => ucfb_tree::run(args),
        "analysis-index" => analysis_index::run(args),
        "cards" => cards::run(args),
        "eedis" => eedis::run(args),
        "vu1dis" => vu1dis::run(args),
        "elfrd" => elfrd::run_elfrd(args),
        "refs" => elfrd::run_refs(args),
        "pure-move-check" => dev_tools::run_pure_move_check(args),
        "xkey" => dev_tools::run_xkey(args),
        "mix" => dev_tools::run_mix(args),
        _ => util::usage(format!(
            "unknown re subcommand {sub} (cargo xtask re --help lists them)"
        )),
    }
}
