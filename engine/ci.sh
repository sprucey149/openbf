#!/usr/bin/env bash
# Tier 0 + Tier 1 gate (PLAN.md testing ladder). Run from engine/.
# Tests run under cargo-nextest when it is installed: every test binary side by side, so the step takes about as long
# as its slowest test instead of the sum of all of them (card TSTX: 267 s -> 53 s on the same tree). Without nextest it
# falls back to `cargo test`, which gives the same counts. Install: `cargo install --locked cargo-nextest`.
# The test steps name their targets (card WEARC, SSD wear): left to its default, `cargo test` / nextest links every
# example as a full engine binary (31 of them) that no test runs. Examples stay compile-checked by clippy's
# --all-targets; `arena` is the one example with tests of its own (`test = true` in game/Cargo.toml) and is named.
# Every step runs even when an earlier one fails, so a fmt or clippy failure
# cannot hide a red test; the script fails at the end and names each failed step.
set -uo pipefail
cd "$(dirname "$0")" || exit 1
failed=()
step() {
  echo "ci.sh: $*"
  "$@" && return 0
  failed+=("$*")
  return 1
}
step cargo xtask check-no-python
step cargo fmt --all -- --check
# A new provisional value must name the measurement that replaces it.
step cargo xtask check-provisional --selftest
if base="$(git merge-base origin/main HEAD 2>/dev/null)"; then
  step cargo xtask check-provisional "$base"..HEAD
fi
step cargo clippy --workspace --all-targets -- -D warnings
if step cargo build --workspace; then
  TEST_TARGETS=(--lib --bins --tests --example arena)
  if cargo nextest --version >/dev/null 2>&1; then
    step cargo nextest run --workspace --profile ci "${TEST_TARGETS[@]}"
  else
    echo "ci.sh: cargo-nextest not installed - falling back to cargo test (slower, same counts)"
    step cargo test --workspace --no-fail-fast "${TEST_TARGETS[@]}"
  fi
  step cargo test --workspace --no-fail-fast --doc
fi
if [ ${#failed[@]} -ne 0 ]; then
  echo "ci.sh: FAILED steps:"
  printf '  %s\n' "${failed[@]}"
  exit 1
fi
echo "CI green (Tier 0 + Tier 1)"
