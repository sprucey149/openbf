#!/usr/bin/env bash
# Fixture referee only; real BF1 evidence remains a separate acceptance obligation.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cargo test --locked --manifest-path "$ROOT/engine/Cargo.toml" -p xtask re::tests::re_calc_selftest_cases -- --nocapture
OUT=$(cargo run --locked -q --manifest-path "$ROOT/engine/Cargo.toml" -p xtask -- re calc off 0x100 -4)
printf '%s\n' "$OUT" | grep -q '= 0xfc'
set +e
ERR=$(cargo run --locked -q --manifest-path "$ROOT/engine/Cargo.toml" -p xtask -- re calc int garbage 2>&1)
RC=$?
set -e
[ "$RC" -eq 2 ]
printf '%s\n' "$ERR" | grep -q 're_calc:'
echo "re_calc_selftest: PASS (cargo xtask re calc)"
