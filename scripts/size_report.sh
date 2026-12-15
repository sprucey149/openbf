#!/usr/bin/env bash
# Source-size report for engine/crates, and the check that keeps engine/CRATES.md
# (the crate/module map) true. Queue CMAP, 2026-09-23. NOT part of ci: a build
# must never fail on size mid-feature - a cleanse or a split runs this. The
# work is cargo xtask size-report (engine/xtask/src/size_report.rs), run here.
#
#   scripts/size_report.sh              per-crate line totals (src, and tests +
#                                       examples) and every non-test src file
#                                       over 1,500 lines
#   scripts/size_report.sh --check-map  also: exit 1 unless every
#                                       engine/crates/*/src/**/*.rs has its own
#                                       row in engine/CRATES.md and every path named
#                                       there exists, except local game data;
#                                       rows whose recorded line
#                                       count is stale are listed (not a failure)
#   scripts/size_report.sh --strict     also: exit 1 for any src file over 2,000
#                                       lines that scripts/size_waivers.txt does
#                                       not name (the flags combine)
#
# Env:  ROOT  repo or worktree root (default: this script's ..)
#
# "src" = engine/crates/<crate>/src/**/*.rs; lines are `wc -l`. "Non-test" drops
# src files that are test modules of their own (`tests.rs`, anything under a
# `tests/` dir); an in-file `mod tests` counts, since a session reads it too.
# 1,500 is the cap a new split aims under (engine/artifacts/briefs/SPLIT_RECIPE.md);
# 2,000 is the line --strict holds. A path in CRATES.md is any backticked token
# of letters, digits, `_ . - /` with a `/` in it (so `<name>`, `*` and `::` are
# not paths), resolved against the repo root, engine/ and engine/crates/.
#
# Exit: 0 clean, 1 a check failed, 2 bad args or a missing input file.
# (Not in --help.) The first call builds the release xtask, a few minutes, with
# no memory cap; wrap it in the machine's cap if needed. cargo xtask gates runs
# the same check in process.
set -u

ROOT="${ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
for arg in "$@"; do
  case "$arg" in
    -h|--help) sed -n '2,30p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    --check-map|--strict) ;;
    *) echo "size_report: unknown argument: $arg (try --help)" >&2; exit 2 ;;
  esac
done
[ -d "$ROOT/engine/crates" ] || { echo "size_report: no engine/crates under $ROOT" >&2; exit 2; }

ROOT="$(cd "$ROOT" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/../engine" || exit 2
ROOT="$ROOT" exec cargo xtask size-report "$@"
