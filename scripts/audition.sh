#!/usr/bin/env bash
# Listen to a map's baked sound bank. The work is cargo xtask audition
# (engine/xtask/src/audition.rs); this runs it from the checkout's engine/.
# Note: the first call builds the release xtask (a few minutes), and it runs
# with no memory cap; wrap it in the machine's cap if one is needed.
#
# The discs store every sound property and sample id as an FNV hash and ship no
# strings, so the baked WAVs are named `<bank>/<hash>.wav`. `bake sound-names`
# recovers the readable names it can (see crates/bake/src/sound_names.rs) into
# `<mapdir>/sounds/names.ron`; this script joins the two so a human can browse.
#
#   scripts/audition.sh list   <map> [filter]        what is in the bank
#   scripts/audition.sh play   <map> [filter]        play them in order
#   scripts/audition.sh export <map> <outdir> [flt]  copy out under real names
#
#   map    = a directory name under engine/assets_baked (tat1, bf1_hot1, ...)
#   filter = case-insensitive substring of the property name, e.g. rifle
#            (properties with no recovered name are matched by their hex hash)
#
# Examples:
#   scripts/audition.sh list  bf1_hot1
#   scripts/audition.sh play  tat1 rifle_fire
#   scripts/audition.sh export bf2_kas2 /tmp/kashyyyk-sounds
set -euo pipefail

# Relative export folders are taken from where this was run.
cd "$(dirname "${BASH_SOURCE[0]}")/../engine"
OPENBF_CWD="$OLDPWD" exec cargo xtask audition "$@"
