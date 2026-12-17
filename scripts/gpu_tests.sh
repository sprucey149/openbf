#!/usr/bin/env bash
# Run every GPU-bound referee: the ignored `render` tests and the golden
# check, one test at a time. `OPENBF_ADAPTER=igpu|dgpu` picks the GPU. Each
# renderer also takes its turn at the GPU in code (render::device::GpuTurn).
#
#   scripts/gpu_tests.sh            # render GPU tests + goldens --check
#   scripts/gpu_tests.sh --replays  # headless sim/replay referees (GAME overrides binary)
#   scripts/gpu_tests.sh --goldens GROUP... # selected golden groups
#   scripts/gpu_tests.sh --game FILTER # ignored game suite GPU tests
#   scripts/gpu_tests.sh --game --include-ignored FILTER # include ordinary game suite tests
#   scripts/gpu_tests.sh --game-lib [--include-ignored] [CARGO_ARGS] # serial game lib
#   scripts/gpu_tests.sh --presentation-meshes # owned draw-only mesh upload checks
#   scripts/gpu_tests.sh --battle-launch [FILTER] # owned Hunt / Hero Assault shell launch checks
#   scripts/gpu_tests.sh --render [CARGO_ARGS] # only the render crate's GPU tests
#   scripts/gpu_tests.sh --hit-feedback # issue #104 captures on fresh side bakes
#   scripts/gpu_tests.sh --hud-item-layer # issue #114 real-content weapon overlap
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/engine"
export RUST_TEST_THREADS=1
# Each wgpu instance loads the NVIDIA Vulkan driver again; after 10-16 in one
# process glibc runs out of static TLS and the loader drops the NVIDIA GPU.
export GLIBC_TUNABLES="${GLIBC_TUNABLES:+$GLIBC_TUNABLES:}glibc.rtld.optional_static_tls=1048576"

if [ "${1:-}" = "--presentation-meshes" ]; then
    exec cargo test -p game --test presentation_meshes presentation_owned_world_upload -- --ignored --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--replays" ]; then
    exec "$ROOT/scripts/sim_gates.sh"
fi
if [ "${1:-}" = "--goldens" ]; then
    shift
    exec "$ROOT/scripts/goldens.sh" --check "$@"
fi

if [ "${1:-}" = "--game" ]; then
    shift
    test_mode=--ignored
    if [ "${1:-}" = "--include-ignored" ]; then
        test_mode=$1
        shift
    fi
    exec cargo test -p game --test suite "$@" -- "$test_mode" --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--battle-launch" ]; then
  shift
  exec cargo test --release -p game --bin game "${1:-windowed::tests::assault::}" -- --ignored --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--game-lib" ]; then
  shift
  test_args=(--test-threads=1)
  if [ "${1:-}" = "--include-ignored" ]; then
    test_args+=("$1")
    shift
  fi
  for arg in "$@"; do
    if [ "$arg" = -- ]; then
      echo 'gpu_tests: --game-lib accepts Cargo arguments only' >&2
      exit 2
    fi
  done
  exec cargo test -p game --lib "$@" -- "${test_args[@]}"
fi

if [ "${1:-}" = "--hit-feedback" ]; then
  exec cargo test -p game --test hit_feedback -- --ignored --test-threads=1
fi

if [ "${1:-}" = "--hud-item-layer" ]; then
  exec cargo test --release -p game --lib hud_feed::tests::item_layer_tests::weapon_pills_real_content_overlap -- --ignored --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--loading" ]; then
  exec cargo test --release -p game --bin game windowed::loading::tests::capture_loading_overlap_and_setup -- --ignored --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--ui-sharp" ]; then
  shift
  exec cargo test --release -p game --test ui_sharp "$@" -- --ignored --test-threads=1 --nocapture
fi

if [ "${1:-}" = "--render" ]; then
  shift
  exec cargo test -p render "$@" -- --ignored --test-threads=1
fi

cargo test -p render -- --ignored --test-threads=1
exec "$ROOT/scripts/goldens.sh" --check
