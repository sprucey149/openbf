#!/usr/bin/env python3
"""Write release-manifest.json for a release.

Usage:
  release_manifest.py DIST_DIR TAG REPO
      [--min-launcher-version 0.1.0]
      [--versions-rs engine/crates/bake/src/versions.rs]
      [--allow-no-ffmpeg]

Lists every regular file of each platform archive (full tree), with sha256,
size, and executable bit, plus `min_launcher_version` and `bake_versions`.
Files also uploaded on their own get a download `url`; the launcher downloads
only those and reuses the rest from the installed version by hash, or falls
back to the full archive. Links and other special entries are refused.
"""

import argparse
import hashlib
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_VERSIONS_RS = ROOT / "engine" / "crates" / "bake" / "src" / "versions.rs"
DEFAULT_MIN_LAUNCHER_VERSION = "0.1.0"

# platform -> (archive, top folder to strip or None to keep, {rel_path: asset}, optional_rel_paths)
PLATFORMS = {
    "windows-x64": (
        "openbf-windows-x64.zip",
        "OpenBF",
        {
            "OpenBF.exe": "openbf-windows-x64-OpenBF.exe",
            "bin/openbf-engine.exe": "openbf-windows-x64-openbf-engine.exe",
            "bin/openbf-bake.exe": "openbf-windows-x64-openbf-bake.exe",
            "bin/ffmpeg.exe": "openbf-windows-x64-ffmpeg.exe",
            # Lists our crate versions, so it changes every release.
            "THIRD_PARTY_LICENSES.txt": "openbf-windows-x64-THIRD_PARTY_LICENSES.txt",
        },
        {"bin/ffmpeg.exe"},
    ),
    "linux-x64": (
        "openbf-linux-x64.tar.gz",
        "OpenBF",
        {
            "OpenBF": "openbf-linux-x64-OpenBF",
            "bin/openbf-engine": "openbf-linux-x64-openbf-engine",
            "bin/openbf-bake": "openbf-linux-x64-openbf-bake",
            "bin/ffmpeg": "openbf-linux-x64-ffmpeg",
            "THIRD_PARTY_LICENSES.txt": "openbf-linux-x64-THIRD_PARTY_LICENSES.txt",
        },
        {"bin/ffmpeg"},
    ),
    "macos-arm64": (
        "openbf-macos-arm64.tar.gz",
        None,
        {
            "OpenBF.app/Contents/MacOS/OpenBF": "openbf-macos-arm64-OpenBF",
            "OpenBF.app/Contents/Resources/bin/openbf-engine": "openbf-macos-arm64-openbf-engine",
            "OpenBF.app/Contents/Resources/bin/openbf-bake": "openbf-macos-arm64-openbf-bake",
            "OpenBF.app/Contents/Resources/bin/ffmpeg": "openbf-macos-arm64-ffmpeg",
            "OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt": "openbf-macos-arm64-THIRD_PARTY_LICENSES.txt",
            # The bundle seal changes with every release; without its own url
            # every macOS update would fall back to the full archive.
            "OpenBF.app/Contents/_CodeSignature/CodeResources": "openbf-macos-arm64-CodeResources",
        },
        {"OpenBF.app/Contents/Resources/bin/ffmpeg"},
    ),
}

# Assets needed only when the archive has the file (an unsigned macOS bundle has
# no CodeResources). When the archive has it, its asset is required.
IF_PRESENT = {
    "macos-arm64": {"OpenBF.app/Contents/_CodeSignature/CodeResources"},
}


def parse_bake_versions(versions_rs: Path) -> dict[str, int]:
    """Parse `GROUP_VERSIONS` from `engine/crates/bake/src/versions.rs`."""
    text = versions_rs.read_text(encoding="utf-8")
    m = re.search(r"pub const GROUP_VERSIONS:\s*&\[\(&str,\s*u32\)\]\s*=\s*&\[(.*?)\];", text, re.S)
    if not m:
        raise RuntimeError(f"could not find GROUP_VERSIONS in {versions_rs}")
    groups: dict[str, int] = {}
    for name, ver in re.findall(r'\("([a-z0-9_-]+)"\s*,\s*(\d+)\)', m.group(1)):
        groups[name] = int(ver)
    if not groups:
        raise RuntimeError(f"GROUP_VERSIONS table was empty in {versions_rs}")
    return dict(sorted(groups.items()))


def archive_members(path: Path):
    """Yield (name, bytes, executable) for every regular file; fail on others."""
    if path.name.endswith(".zip"):
        with zipfile.ZipFile(path) as zf:
            for info in zf.infolist():
                name = info.filename.replace("\\", "/")
                if info.is_dir() or name.endswith("/"):
                    continue
                mode = info.external_attr >> 16
                if mode and (mode & 0o170000) not in (0, 0o100000):
                    sys.exit(f"{path.name}: {name} is not a regular file")
                yield name, zf.read(info), bool(mode & 0o111)
    else:
        with tarfile.open(path, "r:gz") as tf:
            for info in tf.getmembers():
                if info.isdir():
                    continue
                if not info.isfile():
                    sys.exit(f"{path.name}: {info.name} is a link or special file")
                data = tf.extractfile(info).read()
                yield info.name, data, bool(info.mode & 0o111)


def rel_in_install(name: str, top: str | None) -> str:
    while name.startswith("./"):
        name = name[2:]
    if top is None:
        return name
    prefix = top + "/"
    if not name.startswith(prefix):
        sys.exit(f"archive entry {name} is outside {prefix}")
    return name[len(prefix) :]


def build(
    dist: Path,
    tag: str,
    repo: str,
    *,
    min_launcher_version: str = DEFAULT_MIN_LAUNCHER_VERSION,
    versions_rs: Path | None = DEFAULT_VERSIONS_RS,
    allow_no_ffmpeg: bool = False,
) -> dict:
    base_url = f"https://github.com/{repo}/releases/download/{tag}"
    platforms = {}
    for plat, (archive, top, assets, optional_rels) in PLATFORMS.items():
        path = dist / archive
        if not path.is_file():
            print(f"note: {archive} missing, {plat} left out", file=sys.stderr)
            continue
        files = []
        seen = set()
        for name, data, executable in archive_members(path):
            rel = rel_in_install(name, top)
            if not rel or rel in seen:
                sys.exit(f"{archive}: bad or duplicate entry {name}")
            seen.add(rel)
            sha = hashlib.sha256(data).hexdigest()
            entry = {"rel_path": rel, "sha256": sha, "size": len(data), "executable": executable}
            asset = assets.get(rel)
            if asset:
                asset_path = dist / asset
                if not asset_path.is_file():
                    sys.exit(f"{asset} missing for {rel}")
                if hashlib.sha256(asset_path.read_bytes()).hexdigest() != sha:
                    sys.exit(f"{asset} differs from {rel} in {archive}")
                entry["url"] = f"{base_url}/{asset}"
            files.append(entry)
        required_rels = set(assets) - (optional_rels if allow_no_ffmpeg else set())
        required_rels -= IF_PRESENT.get(plat, set())
        missing = sorted(required_rels - seen)
        if missing:
            sys.exit(f"{archive} lacks {missing}")
        files.sort(key=lambda e: e["rel_path"])
        platforms[plat] = files

    manifest = {
        "version": tag,
        "full_tree": True,
        "min_launcher_version": min_launcher_version,
        "platforms": platforms,
    }
    if versions_rs is not None and versions_rs.is_file():
        manifest["bake_versions"] = parse_bake_versions(versions_rs)
    return manifest


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dist", type=Path)
    parser.add_argument("tag")
    parser.add_argument("repo")
    parser.add_argument("--min-launcher-version", default=DEFAULT_MIN_LAUNCHER_VERSION)
    parser.add_argument("--versions-rs", type=Path, default=DEFAULT_VERSIONS_RS)
    parser.add_argument("--allow-no-ffmpeg", action="store_true")
    args = parser.parse_args(argv)

    manifest = build(
        args.dist,
        args.tag,
        args.repo,
        min_launcher_version=args.min_launcher_version,
        versions_rs=args.versions_rs,
        allow_no_ffmpeg=args.allow_no_ffmpeg,
    )
    out = args.dist / "release-manifest.json"
    out.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    for plat, files in manifest["platforms"].items():
        print(f"{plat}: {len(files)} files, {sum(1 for f in files if 'url' in f)} with url")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
