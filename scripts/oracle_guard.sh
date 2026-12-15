#!/usr/bin/env bash
# oracle_guard.sh - the oracle guard's PreToolUse hook (Edit|Write|MultiEdit|
# NotebookEdit|Bash), wired from .claude/settings.json. The rules live in
# engine/xtask/src/gates/oracle_guard.rs; this runs the prebuilt binary that
# `cargo xtask oracle-guard install [--tree WORKTREE]` (or agent_job.sh, for
# a job's new worktree) puts in this tree's own git dir.
#
# Each tree has its own binary at <git dir>/openbf-hooks/xtask, pinned by its
# sha256 in the main checkout's git dir: <common>/openbf-hooks/pins/main.sha256
# for the main checkout, pins/wt-<name>.sha256 for the worktree whose git dir
# is <common>/worktrees/<name>. A binary replaced in one tree reaches no other
# tree, and fails its own pin. Agent jobs also see the pins and their own
# binary read-only (agent_job.sh). That is no worse than the Python hook, not
# airtight: a write to one tree's scripts, git metadata or local settings can
# still turn that tree's guard off, never every tree's at once.
#
# Fail-closed: in a guarded session (an agent job or the loop, guard not off)
# a missing binary or pin, a hash that differs from the pin, a binary that
# fails, hangs past 8 s or prints anything but {} (allow) or one deny line,
# DENIES the call. Outside one every call is allowed unread, as the Python
# hook did, and no binary is needed. Linux only (sha256sum, timeout).
#
# Tools come from /usr/bin and /bin only, so a shim earlier in PATH (say in
# ~/.local/bin) cannot answer for git, sha256sum or timeout.
set -u
PATH=/usr/bin:/bin
export PATH

if ! { [ -n "${OPENBF_AGENT_JOB:-}" ] || [ "${OPENBF_LOOP:-}" = 1 ]; } || [ "${OPENBF_ORACLE_GUARD:-}" = 0 ]; then
  cat >/dev/null
  exit 0
fi

deny() {
  local why="${1//[\"\\]/}"
  printf '{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "%s"}}\n' "$why"
  exit 0
}

root="${CLAUDE_PROJECT_DIR:-$(cd "$(dirname "$0")/.." && pwd)}"
gitdir="$(git -C "$root" rev-parse --path-format=absolute --git-dir 2>/dev/null)" \
  && common="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" \
  && real_gitdir="$(cd "$gitdir" && pwd -P)" && real_common="$(cd "$common" && pwd -P)" \
  || deny "openbf oracle guard: $root is not a git checkout; refusing."
if [ "$real_gitdir" = "$real_common" ]; then
  id=main
else
  id="wt-${real_gitdir##*/}"
fi
bin="$gitdir/openbf-hooks/xtask"
pin="$real_common/openbf-hooks/pins/$id.sha256"
fix="the maintainer runs cargo xtask oracle-guard install (add --tree $root for a worktree) in the main checkout, outside an agent job"
[ -x "$bin" ] || deny "openbf oracle guard: the hook binary $bin is missing. $fix; refusing until then."
[ -f "$pin" ] || deny "openbf oracle guard: the hook pin $pin is missing. $fix; refusing until then."
want="$(head -c 64 "$pin")"
got="$(sha256sum < "$bin")"
got="${got%% *}"
[[ $want =~ ^[0-9a-f]{64}$ && $got == "$want" ]] \
  || deny "openbf oracle guard: the hook binary $bin does not match its pin $pin. $fix; refusing."

# The binary writes to a temp file, not a pipe: a child it leaves running
# cannot hold the wrapper open past the deadline. -k 1 kills a binary that
# ignores TERM.
tmp="$(mktemp)" || deny "openbf oracle guard: no temp file for the hook output; refusing."
trap 'rm -f "$tmp"' EXIT
timeout -k 1 8 "$bin" oracle-guard hook --root "$root" > "$tmp"
rc=$?
out="$(cat "$tmp")"
[ "$rc" -eq 0 ] || deny "openbf oracle guard: the hook binary failed or hung (exit $rc); refusing."
[ "$out" = '{}' ] && exit 0
# Otherwise only the binary's own deny line passes: that exact prefix, then a
# JSON string body (no raw quote, backslash or control character outside a
# valid escape), then the closing "}}.
pre='{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "'
suf='"}}'
body="${out#"$pre"}"
body="${body%"$suf"}"
json_string='^([^"\\]|\\(["\\/bfnrt]|u[0-9a-fA-F]{4}))*$'
if [ "$out" = "$pre$body$suf" ] && [[ $body != *[[:cntrl:]]* ]] && [[ $body =~ $json_string ]]; then
  printf '%s\n' "$out"
  exit 0
fi
deny "openbf oracle guard: the hook binary printed no valid decision; refusing."
