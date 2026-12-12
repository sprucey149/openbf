#!/usr/bin/env python3
"""Read the update signing keys built into the launcher.

The launcher trusts only the minisign public keys in EMBEDDED_SIGNING_PUBKEYS
(engine/crates/launcher/src/updater/verify.rs). The first is the release key
CI signs with; the second is the offline spare. Release tooling uses this to
refuse a release whose launcher could never verify an update.

Usage:
  release_keys.py check [--min 2] [--verify-rs PATH]
  release_keys.py key --index 0 [--verify-rs PATH]

Only public keys are read or printed. Nothing here touches a secret key.
"""

import argparse
import base64
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_VERIFY_RS = ROOT / "engine" / "crates" / "launcher" / "src" / "updater" / "verify.rs"
MIN_KEYS = 2  # release key plus spare

_LIST_RE = re.compile(
    r"pub\s+const\s+EMBEDDED_SIGNING_PUBKEYS\s*:\s*&\[\s*&str\s*\]\s*=\s*&\[(.*?)\]\s*;",
    re.S,
)
_STR_RE = re.compile(r'"([^"\\]*)"')


def parse_pubkeys(text: str) -> list[str]:
    """Return the key strings of EMBEDDED_SIGNING_PUBKEYS in order.

    Line comments are dropped first, so a commented-out key does not count.
    Every string must be a well-formed minisign Ed25519 public key.
    """
    m = _LIST_RE.search(text)
    if not m:
        raise RuntimeError("EMBEDDED_SIGNING_PUBKEYS not found in verify.rs")
    body = "\n".join(line.split("//", 1)[0] for line in m.group(1).splitlines())
    keys = _STR_RE.findall(body)
    for key in keys:
        key_id(key)  # validates
    return keys


def read_pubkeys(verify_rs: Path = DEFAULT_VERIFY_RS) -> list[str]:
    return parse_pubkeys(verify_rs.read_text(encoding="utf-8"))


def key_id(pubkey: str) -> str:
    """The minisign key ID (upper-case hex, as minisign prints it)."""
    try:
        raw = base64.b64decode(pubkey, validate=True)
    except ValueError as exc:
        raise RuntimeError(f"embedded key is not base64: {pubkey!r}") from exc
    if len(raw) != 42 or raw[:2] != b"Ed":
        raise RuntimeError(f"embedded key is not a minisign Ed25519 public key: {pubkey!r}")
    return raw[2:10][::-1].hex().upper()


def require_keys(keys: list[str], minimum: int = MIN_KEYS) -> None:
    if len(keys) < minimum:
        raise RuntimeError(
            f"launcher embeds {len(keys)} update signing key(s), need at least {minimum} "
            "(release key first, then the spare): a release now could never be updated"
        )
    if len(set(keys)) != len(keys):
        raise RuntimeError("EMBEDDED_SIGNING_PUBKEYS lists the same key twice")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    p_check = sub.add_parser("check", help="Fail unless enough keys are embedded")
    p_check.add_argument("--min", type=int, default=MIN_KEYS)
    p_check.add_argument("--verify-rs", type=Path, default=DEFAULT_VERIFY_RS)
    p_key = sub.add_parser("key", help="Print one embedded public key")
    p_key.add_argument("--index", type=int, required=True)
    p_key.add_argument("--verify-rs", type=Path, default=DEFAULT_VERIFY_RS)
    args = parser.parse_args(argv)

    try:
        keys = read_pubkeys(args.verify_rs)
        if args.cmd == "check":
            require_keys(keys, args.min)
            ids = ", ".join(key_id(k) for k in keys)
            print(f"launcher embeds {len(keys)} update signing keys: {ids}")
            return 0
        if not 0 <= args.index < len(keys):
            raise RuntimeError(f"no embedded key at index {args.index} ({len(keys)} embedded)")
        print(keys[args.index])
        return 0
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
