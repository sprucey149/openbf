#!/usr/bin/env python3
"""Byte-for-byte parity harness comparing scripts/gen_missions.py against Rust missiongen.

Runs both generators into two temporary directories on identical inputs and flag
combinations, then compares every emitted .ron file byte for byte.
Prints counts of identical / different / missing / extra files and returns
non-zero if any case has differences, missing files, extra files, or errors.
"""

import argparse
import difflib
import os
import subprocess
import sys
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent


def main_checkout():
    """The main checkout (worktrees share its git dir); ROOT when that fails."""
    try:
        common = subprocess.run(
            ["git", "-C", str(ROOT), "rev-parse", "--path-format=absolute", "--git-common-dir"],
            check=True, capture_output=True, text=True,
        ).stdout.strip()
        return Path(common).parent
    except (OSError, subprocess.CalledProcessError):
        return ROOT


MAIN_EXTRACTED = main_checkout() / "extracted"
CORRECTIONS_DIR = ROOT / "engine/crates/manifest/data/gameplay/corrections-v1"


def default_rust_bin():
    for env_key in ("MISSIONGEN_BIN",):
        if os.environ.get(env_key):
            return Path(os.environ[env_key])
    target_dir = os.environ.get("CARGO_TARGET_DIR")
    if target_dir:
        for profile in ("release", "debug"):
            cand = Path(target_dir) / profile / "missiongen"
            if cand.is_file():
                return cand
    for profile in ("release", "debug"):
        cand = ROOT / "engine/target" / profile / "missiongen"
        if cand.is_file():
            return cand
    return None


def make_lua_root(extracted: Path, dest: Path):
    """Build a --lua-root tree with symlinks to extracted/<game>/lua/mission."""
    for game in ("bf1", "bf2"):
        src = extracted / game / "lua" / "mission"
        if not src.is_dir():
            raise FileNotFoundError(f"missing extracted PS2 Lua dir: {src}")
        dst = dest / game / "mission"
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.symlink_to(src)


def extract_lvl_lua(lvls, dest: Path):
    """Extract each game's MISSION.LVL scripts into dest/<game>/mission using extract_lua.py."""
    script = ROOT / "scripts/extract_lua.py"
    for game, lvl in lvls:
        if not lvl.is_file():
            return False
        out = dest / game / "mission"
        out.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [sys.executable, "-I", str(script), str(lvl), "--out", str(out)],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    return True


def extract_xbox_lua(extracted: Path, dest: Path):
    return extract_lvl_lua(
        (("bf1", extracted / "xbox_bf1/mission.lvl"), ("bf2", extracted / "xbox_bf2/mission.lvl")), dest
    )


def find_lvl_dir(install: Path, name: str):
    """The LVL folder (holding mission.lvl) under an install, matched case-insensitively."""
    if install is None or not install.is_dir():
        return None
    for lvl in sorted(install.rglob("*")):
        if lvl.name.lower() == "mission.lvl" and lvl.parent.name.lower() == name and "addon" not in str(lvl).lower():
            return lvl.parent
    return None


def compare_dirs(py_dir: Path, rs_dir: Path, show_diffs: int):
    py_files = sorted(str(p.relative_to(py_dir)) for p in py_dir.rglob("*.ron"))
    rs_files = sorted(str(p.relative_to(rs_dir)) for p in rs_dir.rglob("*.ron"))
    py_set = set(py_files)
    rs_set = set(rs_files)

    identical = 0
    different = []
    missing = sorted(py_set - rs_set)
    extra = sorted(rs_set - py_set)

    for rel in sorted(py_set & rs_set):
        py_bytes = (py_dir / rel).read_bytes()
        rs_bytes = (rs_dir / rel).read_bytes()
        if py_bytes == rs_bytes:
            identical += 1
        else:
            different.append(rel)

    if show_diffs > 0 and different:
        for rel in different[:show_diffs]:
            py_lines = (py_dir / rel).read_text(encoding="utf-8", errors="replace").splitlines(True)
            rs_lines = (rs_dir / rel).read_text(encoding="utf-8", errors="replace").splitlines(True)
            diff = list(difflib.unified_diff(py_lines, rs_lines, fromfile=f"py/{rel}", tofile=f"rs/{rel}", n=2))
            print("".join(diff[:40]))

    return identical, len(different), len(missing), len(extra), different, missing, extra


def run_case(name, extra_args, lua_root: Path, rust_bin: Path, show_diffs: int):
    env = {
        k: v
        for k, v in os.environ.items()
        if k
        not in (
            "OPENBF_GAMEPLAY_CORRECTIONS",
            "OPENBF_GAMEPLAY_SOURCE_BF1",
            "OPENBF_GAMEPLAY_SOURCE_BF2",
        )
    }
    with tempfile.TemporaryDirectory(prefix=f"mgen_parity_{name}_") as td:
        td = Path(td)
        py_out = td / "py"
        rs_out = td / "rs"
        py_out.mkdir()
        rs_out.mkdir()

        common = ["--ps2-only", "--lua-root", str(lua_root)] + extra_args
        py_cmd = [sys.executable, "-I", str(ROOT / "scripts/gen_missions.py")] + common + ["--out", str(py_out)]
        rs_cmd = [str(rust_bin)] + common + ["--out", str(rs_out)]

        py_res = subprocess.run(py_cmd, env=env, capture_output=True, text=True)
        if py_res.returncode != 0:
            print(f"[{name}] PYTHON FAILED (rc={py_res.returncode}):\n{py_res.stderr}")
            return False

        rs_res = subprocess.run(rs_cmd, env=env, capture_output=True, text=True)
        if rs_res.returncode != 0:
            print(f"[{name}] RUST FAILED (rc={rs_res.returncode}):\n{rs_res.stderr}")
            return False

        ident, diff, miss, extra, diff_list, miss_list, extra_list = compare_dirs(py_out, rs_out, show_diffs)
        print(f"[{name}] identical={ident} different={diff} missing={miss} extra={extra}")
        if ident == 0:
            print(f"[{name}] FAILED: no mission files written, nothing was compared")
            return False
        if diff_list:
            print(f"  different (first 10): {', '.join(diff_list[:10])}")
        if miss_list:
            print(f"  missing   (first 10): {', '.join(miss_list[:10])}")
        if extra_list:
            print(f"  extra     (first 10): {', '.join(extra_list[:10])}")
        return diff == 0 and miss == 0 and extra == 0


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--extracted", type=Path, default=MAIN_EXTRACTED, help="read-only extracted/ root")
    ap.add_argument("--rust-bin", type=Path, default=None, help="path to built missiongen binary")
    ap.add_argument("--show-diffs", type=int, default=2, help="number of differing files to print unified diffs for")
    ap.add_argument("--case", action="append", default=[], help="run only named case(s)")
    ap.add_argument("--pc-bf1", type=Path, default=None, help="read-only PC BF1 install (default: PC_swbf1_exe beside extracted/)")
    ap.add_argument("--pc-bf2", type=Path, default=None, help="read-only PC BF2 install (default: PC_swbf2_exe beside extracted/)")
    ap.add_argument("--check-committed", type=Path, default=None, help="optional reference engine/missions dir to sanity-check Python output")
    args = ap.parse_args()

    rust_bin = args.rust_bin or default_rust_bin()
    if rust_bin is None or not rust_bin.is_file():
        sys.exit("missiongen binary not found; build it or pass --rust-bin PATH")

    with tempfile.TemporaryDirectory(prefix="mgen_parity_inputs_") as td:
        td = Path(td)
        ps2_lua = td / "ps2_lua"
        make_lua_root(args.extracted, ps2_lua)

        cases = [
            ("ps2_full", ["--hunt", "--space"], ps2_lua),
            ("ps2_bf2_only", ["--hunt", "--space", "--bf2-only"], ps2_lua),
            ("ps2_default", [], ps2_lua),
        ]

        xb1_lvl = args.extracted / "xbox_bf1/mission.lvl"
        xb2_lvl = args.extracted / "xbox_bf2/mission.lvl"
        xb1_dir = args.extracted / "xbox/bf1"
        xb2_dir = args.extracted / "xbox/bf2"
        if xb1_lvl.is_file() and xb2_lvl.is_file():
            xb_lua = td / "xbox_lua"
            if extract_xbox_lua(args.extracted, xb_lua):
                cases.append((
                    "xbox_lvl",
                    [
                        "--hunt", "--space",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf1-xbox.json"),
                        "--gameplay-source", f"bf1={xb1_lvl}",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-xbox.json"),
                        "--gameplay-source", f"bf2={xb2_lvl}",
                    ],
                    xb_lua,
                ))
                cases.append((
                    "xbox_table_only",
                    [
                        "--hunt", "--space",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf1-xbox.json"),
                        "--gameplay-source", f"bf1={xb1_lvl}",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-xbox.json"),
                        "--gameplay-source", f"bf2={xb2_lvl}",
                        "--table-only-game", "bf1",
                        "--table-only-game", "bf2",
                    ],
                    xb_lua,
                ))
                cases.append((
                    "xbox_bf2_only",
                    [
                        "--hunt", "--space", "--bf2-only",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-xbox.json"),
                        "--gameplay-source", f"bf2={xb2_lvl}",
                    ],
                    xb_lua,
                ))
                xl1 = find_lvl_dir(xb1_dir, "_lvl_xbox")
                xl2 = find_lvl_dir(xb2_dir, "_lvl_xbox")
                if xl1 and xl2:
                    # The launcher passes the _LVL_XBOX folder itself.
                    cases.append((
                        "xbox_lvl_dir",
                        [
                            "--hunt", "--space",
                            "--gameplay-reference", str(CORRECTIONS_DIR / "bf1-xbox.json"),
                            "--gameplay-source", f"bf1={xl1}",
                            "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-xbox.json"),
                            "--gameplay-source", f"bf2={xl2}",
                        ],
                        xb_lua,
                    ))
                if xb1_dir.is_dir() and xb2_dir.is_dir():
                    cases.append((
                        "xbox_dir",
                        [
                            "--hunt", "--space",
                            "--gameplay-reference", str(CORRECTIONS_DIR / "bf1-xbox.json"),
                            "--gameplay-source", f"bf1={xb1_dir}",
                            "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-xbox.json"),
                            "--gameplay-source", f"bf2={xb2_dir}",
                        ],
                        xb_lua,
                    ))

        else:
            print("[xbox_*] SKIPPED: no Xbox mission.lvl under --extracted")

        # PC primaries: the launcher passes the _LVL_PC folder and always adds --table-only-game.
        pc1 = find_lvl_dir(args.pc_bf1 or args.extracted.parent / "PC_swbf1_exe", "_lvl_pc")
        pc2 = find_lvl_dir(args.pc_bf2 or args.extracted.parent / "PC_swbf2_exe", "_lvl_pc")
        if pc1 and pc2:
            pc_lua = td / "pc_lua"
            if extract_lvl_lua((("bf1", pc1 / "mission.lvl"), ("bf2", pc2 / "mission.lvl")), pc_lua):
                cases.append((
                    "pc_full",
                    [
                        "--hunt", "--space",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf1-pc.json"),
                        "--gameplay-source", f"bf1={pc1}",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-pc.json"),
                        "--gameplay-source", f"bf2={pc2}",
                        "--table-only-game", "bf1",
                        "--table-only-game", "bf2",
                    ],
                    pc_lua,
                ))
                cases.append((
                    "pc_bf2_only",
                    [
                        "--hunt", "--space", "--bf2-only",
                        "--gameplay-reference", str(CORRECTIONS_DIR / "bf2-pc.json"),
                        "--gameplay-source", f"bf2={pc2}",
                        "--table-only-game", "bf2",
                    ],
                    pc_lua,
                ))
        else:
            print("[pc_*] SKIPPED: no PC BF1 and BF2 _LVL_PC folders (use --pc-bf1/--pc-bf2)")

        if args.check_committed is not None:
            ref_out = td / "committed_check"
            ref_out.mkdir()
            subprocess.run(
                [
                    sys.executable, "-I", str(ROOT / "scripts/gen_missions.py"),
                    "--ps2-only", "--hunt", "--space",
                    "--lua-root", str(ps2_lua), "--out", str(ref_out),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            ident, diff, miss, extra, *_ = compare_dirs(args.check_committed, ref_out, 0)
            print(f"[sanity_vs_committed] identical={ident} different={diff} missing={miss} extra={extra}")

        selected = [c for c in cases if not args.case or c[0] in args.case]
        if not selected:
            sys.exit(f"no matching cases for {args.case}")

        all_ok = True
        for name, extra_args, lua_root in selected:
            if not run_case(name, extra_args, lua_root, rust_bin, args.show_diffs):
                all_ok = False

        sys.exit(0 if all_ok else 1)


if __name__ == "__main__":
    main()
