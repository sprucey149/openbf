#!/usr/bin/env python3
"""Stage, pack, and smoke-check OpenBF release bundles across Windows, Linux, and macOS.

Replaces the three platform-specific shell blocks in `.github/workflows/release.yml`
with a single cross-platform, unit-tested script:
  - Verifies the pinned CPython archive SHA-256 before unpacking.
  - Dereferences symlinks and breaks hard links inside bundled tools into
    standalone regular files (required by the launcher updater).
  - Enforces a BAD_EXT asset guard so game data can never enter a release.
  - Packages third-party notices (cargo-about Rust crate licenses, CPython
    license, and FFmpeg LGPL license/source notice when bundled).
  - Puts the launcher logo (.icns) in the macOS bundle and names it in Info.plist.
  - Runs package structure checks (expected files, exec bits, no links, no
    game assets, FFmpeg licence and source notice) and optional live binary
    smoke checks (`OpenBF --version`, `openbf-engine --list-extensions`,
    `openbf-bake format-versions`, bundled `python3 --version`, bundled
    `ffmpeg -L` and its libvorbis encoder).
"""

import argparse
import hashlib
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

PY_RELEASE = "20250409"
PY_VER = "3.12.10"

# Verified SHA-256 digests from astral-sh/python-build-standalone release 20250409.
PINNED_CPYTHON = {
    "windows-x64": {
        "triple": "x86_64-pc-windows-msvc",
        "sha256": "08670ab68f041481b8127b2ea27e01ddf56131e61fcf845f489024fddcd3deec",
    },
    "linux-x64": {
        "triple": "x86_64-unknown-linux-gnu",
        "sha256": "8c59b9ac6bff2dc3934181d7bc82594f9f59a613afed8d72c9e89d7194e790ee",
    },
    "macos-arm64": {
        "triple": "aarch64-apple-darwin",
        "sha256": "0be1fe0b35a4d3c382141764ef16ed3b8cc2b4620b657f678daa7b7f8df39699",
    },
}

# Game asset and OS-litter extensions that must NEVER enter a release bundle.
BAD_EXT = re.compile(
    r"\.(png|jpe?g|tga|dds|ktx2|glb|gltf|wav|ogg|vag|mp3|ron|lvl|iso|bin|elf|p2s|luac?|mvs|pak)$",
    re.I,
)

MACOS_INFO_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>OpenBF</string>
  <key>CFBundleDisplayName</key><string>OpenBF</string>
  <key>CFBundleIdentifier</key><string>org.openbf.launcher</string>
  <key>CFBundleExecutable</key><string>OpenBF</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
@ICON@</dict>
</plist>
"""

# The launcher logo in the bundle: `openbf-launcher --write-app-icon <dir>`
# writes it from the launcher's own drawing code (launcher/src/icon_art.rs).
MACOS_ICNS_NAME = "OpenBF.icns"
MACOS_ICNS_REL = f"Contents/Resources/{MACOS_ICNS_NAME}"
MACOS_ICON_KEY = f"  <key>CFBundleIconFile</key><string>{MACOS_ICNS_NAME}</string>\n"


def macos_info_plist(with_icon: bool) -> str:
    return MACOS_INFO_PLIST.replace("@ICON@", MACOS_ICON_KEY if with_icon else "")


def check_icns(data: bytes, where: str) -> None:
    """Refuse anything that is not a whole .icns container."""
    if len(data) < 16 or data[:4] != b"icns" or int.from_bytes(data[4:8], "big") != len(data):
        raise RuntimeError(f"{where} is not an .icns file")
    at = 8
    while at < len(data):
        size = int.from_bytes(data[at + 4 : at + 8], "big")
        if size < 8 or at + size > len(data):
            raise RuntimeError(f"{where} has a broken entry at byte {at}")
        at += size


# Text every real CPython LICENSE carries; a stub or wrong file fails staging and smoke-check.
PSF_LICENSE_MARKER = "PYTHON SOFTWARE FOUNDATION LICENSE VERSION 2"

# The bundled FFmpeg's licence and the source link its notice must carry.
LGPL_MARKER = "GNU LESSER GENERAL PUBLIC LICENSE"
FFMPEG_SOURCE_MARKER = "https://ffmpeg.org/releases/ffmpeg-"

# Licence files the CPython archive ships, matched by file name (copied to licenses/cpython/).
_CPYTHON_LICENSE_NAME = re.compile(r"^(licen[cs]e|copying|notice)([._-].*)?$|^license\.terms$", re.I)

# macOS bundle seal written by codesign; uploaded on its own so delta updates work.
MACOS_CODE_RESOURCES_REL = "Contents/_CodeSignature/CodeResources"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(65536)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def pinned_cpython_url(platform_id: str) -> str:
    info = PINNED_CPYTHON[platform_id]
    triple = info["triple"]
    return (
        f"https://github.com/astral-sh/python-build-standalone/releases/download/"
        f"{PY_RELEASE}/cpython-{PY_VER}+{PY_RELEASE}-{triple}-install_only_stripped.tar.gz"
    )


def layout_for(platform_id: str) -> dict:
    if platform_id == "windows-x64":
        return {
            "top_dir": "OpenBF",
            "archive_kind": "zip",
            "exe_suffix": ".exe",
            "launcher_rel": "OpenBF.exe",
            "bin_rel": "bin",
            "notices_rel": "",
            "python_exe_rel": "bin/python/python.exe",
            "is_unix": False,
        }
    if platform_id == "linux-x64":
        return {
            "top_dir": "OpenBF",
            "archive_kind": "tar.gz",
            "exe_suffix": "",
            "launcher_rel": "OpenBF",
            "bin_rel": "bin",
            "notices_rel": "",
            "python_exe_rel": "bin/python/bin/python3",
            "is_unix": True,
        }
    if platform_id == "macos-arm64":
        return {
            "top_dir": "OpenBF.app",
            "archive_kind": "tar.gz",
            "exe_suffix": "",
            "launcher_rel": "Contents/MacOS/OpenBF",
            "bin_rel": "Contents/Resources/bin",
            "notices_rel": "Contents/Resources",
            "python_exe_rel": "Contents/Resources/bin/python/bin/python3",
            "is_unix": True,
        }
    raise ValueError(f"unsupported platform: {platform_id}")


def _copy_file(src: Path, dst: Path, executable: bool) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)
    if os.name != "nt":
        os.chmod(dst, 0o755 if executable else 0o644)


_PRUNED_CPYTHON_PREFIXES = (
    "python/lib/python3.12/idlelib/",
    "python/lib/python3.12/turtledemo/",
    "python/lib/python3.12/ensurepip/",
    "python/lib/python3.12/test/",
    "python/lib/tk8.6/demos/",
    "python/Lib/idlelib/",
    "python/Lib/turtledemo/",
    "python/Lib/ensurepip/",
    "python/Lib/test/",
    "python/tcl/tk8.6/demos/",
    "python/share/terminfo/",
    "python/share/man/",
)


def _norm_tar_path(raw: str) -> str:
    norm = raw.replace("\\", "/")
    while norm.startswith("./"):
        norm = norm[2:]
    norm = norm.rstrip("/")
    if not norm or norm.startswith("/") or ".." in Path(norm).parts:
        raise RuntimeError(f"unsafe path in CPython archive: {raw}")
    return norm


def _is_pruned_cpython_path(norm_path: str) -> bool:
    for pref in _PRUNED_CPYTHON_PREFIXES:
        if norm_path == pref.rstrip("/") or norm_path.startswith(pref):
            return True
    return False


def _safe_extract_cpython(archive: Path, expected_sha256: str, bin_dir: Path) -> None:
    actual = sha256_file(archive)
    if actual.lower() != expected_sha256.lower():
        raise RuntimeError(
            f"CPython archive SHA-256 mismatch for {archive.name}: "
            f"expected {expected_sha256}, got {actual}"
        )

    # Resolve every regular file, hard link, and symlink directly from the tar
    # stream into standalone regular files under `bin/python/`. This avoids
    # OS symlink privilege issues on Windows and prevents hardlink TarInfo
    # modes from clobbering the target file's executable bit on Unix.
    py_dst = bin_dir / "python"
    if py_dst.exists():
        shutil.rmtree(py_dst)
    py_dst.mkdir(parents=True, exist_ok=True)

    with tarfile.open(archive, "r:gz") as tf:
        members = tf.getmembers()
        reg_by_path: dict[str, tarfile.TarInfo] = {}
        links: list[tuple[str, str, bool]] = []  # (norm_name, raw_target, is_symlink)
        has_python_root = False

        for m in members:
            norm = _norm_tar_path(m.name)
            if norm == "python" or norm.startswith("python/"):
                has_python_root = True
            else:
                raise RuntimeError(f"CPython archive entry outside python/: {m.name}")
            if _is_pruned_cpython_path(norm):
                continue
            base = Path(norm).name
            if base.startswith("._") or base == ".DS_Store":
                continue

            if m.isdir():
                continue
            if m.isfile():
                reg_by_path[norm] = m
            elif m.islnk():
                links.append((norm, m.linkname, False))
            elif m.issym():
                links.append((norm, m.linkname, True))
            else:
                raise RuntimeError(f"unsupported special file in CPython archive: {m.name}")

        if not has_python_root:
            raise RuntimeError(f"CPython archive {archive.name} did not contain top-level python/")

        def write_regular(dst_norm: str, src_info: tarfile.TarInfo) -> None:
            rel = dst_norm[len("python/") :]
            dst = py_dst / Path(rel)
            dst.parent.mkdir(parents=True, exist_ok=True)
            fobj = tf.extractfile(src_info)
            if fobj is None:
                raise RuntimeError(f"failed to read tar member: {src_info.name}")
            with fobj, dst.open("wb") as out:
                shutil.copyfileobj(fobj, out, length=65536)
            if os.name != "nt":
                os.chmod(dst, 0o755 if (src_info.mode & 0o111) else 0o644)

        for norm, info in sorted(reg_by_path.items()):
            write_regular(norm, info)

        # Build link lookup map to follow chained symlinks/hardlinks safely.
        link_map: dict[str, tuple[str, bool]] = {n: (t, is_sym) for n, t, is_sym in links}

        def resolve_link(start: str) -> str:
            cur = start
            seen: set[str] = set()
            for _ in range(32):
                if cur in seen:
                    raise RuntimeError(f"symlink cycle in CPython archive: {start}")
                seen.add(cur)
                if cur in reg_by_path:
                    return cur
                # Check if `cur` is a directory prefix in reg_by_path.
                dir_pref = cur + "/"
                if any(p.startswith(dir_pref) for p in reg_by_path):
                    return cur
                if cur not in link_map:
                    raise RuntimeError(f"dangling link in CPython archive: {start} -> {cur}")
                target_raw, is_sym = link_map[cur]
                if is_sym:
                    if target_raw.startswith("/"):
                        raise RuntimeError(f"absolute symlink in CPython archive: {cur} -> {target_raw}")
                    parent = Path(cur).parent
                    joined = os.path.normpath((parent / target_raw).as_posix()).replace("\\", "/")
                else:
                    joined = _norm_tar_path(target_raw)
                if not (joined == "python" or joined.startswith("python/")) or ".." in Path(joined).parts:
                    raise RuntimeError(f"link escapes python/ in CPython archive: {cur} -> {target_raw}")
                cur = joined
            raise RuntimeError(f"symlink depth exceeded in CPython archive: {start}")

        for norm, _, _ in sorted(links):
            target = resolve_link(norm)
            if target in reg_by_path:
                write_regular(norm, reg_by_path[target])
            else:
                dir_pref = target + "/"
                nested = [n for n in link_map if n.startswith(dir_pref)]
                if nested:
                    raise RuntimeError(
                        f"directory link {norm} covers links {nested[:3]}; not supported in CPython archive"
                    )
                matched = [p for p in sorted(reg_by_path) if p.startswith(dir_pref)]
                if not matched:
                    raise RuntimeError(f"empty or unresolved directory link in CPython archive: {norm}")
                for p in matched:
                    suffix = p[len(dir_pref) :]
                    write_regular(f"{norm}/{suffix}", reg_by_path[p])


def assert_clean_staged_tree(root: Path) -> None:
    """Refuse any BAD_EXT game asset, AppleDouble litter, or symlink in `root`."""
    bad = []
    for cur, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            p = Path(cur) / name
            rel = p.relative_to(root).as_posix()
            if p.is_symlink():
                bad.append(f"symlink not allowed: {rel}")
            elif name.startswith("._") or name == ".DS_Store":
                bad.append(f"OS metadata litter not allowed: {rel}")
            elif p.is_file() and BAD_EXT.search(name):
                bad.append(f"forbidden asset extension ({BAD_EXT.search(name).group(0)}): {rel}")
    if bad:
        raise RuntimeError("staged tree failed asset guard:\n  " + "\n  ".join(bad))


def _pack_zip(stage_parent: Path, top_dir_name: str, out_archive: Path) -> None:
    out_archive.parent.mkdir(parents=True, exist_ok=True)
    top = stage_parent / top_dir_name
    entries = []
    for cur, _, files in os.walk(top):
        for f in files:
            p = Path(cur) / f
            rel = p.relative_to(stage_parent).as_posix()
            entries.append((rel, p))
    entries.sort(key=lambda item: item[0])

    with zipfile.ZipFile(out_archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        for rel, p in entries:
            zi = zipfile.ZipInfo(rel)
            zi.date_time = (2025, 1, 1, 0, 0, 0)
            is_exec = p.name.lower().endswith((".exe", ".dll")) or (
                os.name != "nt" and bool(p.stat().st_mode & 0o111)
            )
            mode = 0o100755 if is_exec else 0o100644
            zi.external_attr = mode << 16
            zi.create_system = 3  # Unix external attributes
            # A ZipInfo keeps its own compress_type (stored by default), so set it here.
            zf.writestr(zi, p.read_bytes(), compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)


def _pack_tar_gz(stage_parent: Path, top_dir_name: str, out_archive: Path) -> None:
    out_archive.parent.mkdir(parents=True, exist_ok=True)
    top = stage_parent / top_dir_name
    items = []
    for cur, dirs, files in os.walk(top):
        dirs.sort()
        files.sort()
        cur_p = Path(cur)
        items.append((cur_p.relative_to(stage_parent).as_posix(), cur_p, True))
        for f in files:
            fp = cur_p / f
            items.append((fp.relative_to(stage_parent).as_posix(), fp, False))
    items.sort(key=lambda item: item[0])

    with tarfile.open(out_archive, "w:gz", format=tarfile.PAX_FORMAT) as tf:
        for rel, p, is_dir in items:
            ti = tarfile.TarInfo(name=rel)
            ti.uid = 0
            ti.gid = 0
            ti.uname = ""
            ti.gname = ""
            ti.mtime = 1735689600  # 2025-01-01T00:00:00Z
            if is_dir:
                ti.type = tarfile.DIRTYPE
                ti.mode = 0o755
                tf.addfile(ti)
            else:
                data = p.read_bytes()
                ti.type = tarfile.REGTYPE
                ti.size = len(data)
                is_exec = os.name != "nt" and bool(p.stat().st_mode & 0o111)
                ti.mode = 0o755 if is_exec else 0o644
                tf.addfile(ti, fileobj=_BytesIO(data))


class _BytesIO:
    def __init__(self, data: bytes):
        self._data = data
        self._pos = 0

    def read(self, n: int = -1) -> bytes:
        if n < 0:
            chunk = self._data[self._pos :]
            self._pos = len(self._data)
            return chunk
        chunk = self._data[self._pos : self._pos + n]
        self._pos += len(chunk)
        return chunk


def _copy_cpython_licenses(py_root: Path, licenses_subdir: Path) -> None:
    """Ship the PSF licence as CPYTHON_LICENSE.txt plus every licence file the archive has."""
    main_license = None
    for cand in [
        py_root / "LICENSE.txt",
        py_root / "LICENSE",
        py_root / "lib" / "python3.12" / "LICENSE.txt",
        py_root / "Lib" / "LICENSE.txt",
    ]:
        if cand.is_file():
            main_license = cand
            break
    if main_license is None:
        raise RuntimeError(f"CPython archive has no LICENSE file under {py_root.name}/")
    if PSF_LICENSE_MARKER not in main_license.read_text(encoding="utf-8", errors="replace"):
        raise RuntimeError(f"{main_license} does not contain the PSF licence text")
    _copy_file(main_license, licenses_subdir / "CPYTHON_LICENSE.txt", executable=False)

    out_dir = licenses_subdir / "cpython"
    for cur, dirs, files in os.walk(py_root):
        dirs.sort()
        for name in sorted(files):
            if not _CPYTHON_LICENSE_NAME.match(name):
                continue
            src = Path(cur) / name
            rel = src.relative_to(py_root).as_posix()
            _copy_file(src, out_dir / rel.replace("/", "__"), executable=False)


def stage_release(
    *,
    platform_id: str,
    launcher_bin: Path,
    engine_bin: Path,
    bake_bin: Path,
    python_archive: Path,
    python_sha256: str,
    licenses_file: Path,
    out_archive: Path,
    delta_dir: Path,
    ffmpeg_bin: Path | None = None,
    ffmpeg_license: Path | None = None,
    ffmpeg_notice: Path | None = None,
    stage_parent: Path | None = None,
    ad_hoc_sign: bool = False,
    icns: Path | None = None,
) -> Path:
    lay = layout_for(platform_id)
    sfx = lay["exe_suffix"]

    for label, p in [
        ("launcher", launcher_bin),
        ("engine", engine_bin),
        ("bake", bake_bin),
        ("python-archive", python_archive),
        ("licenses", licenses_file),
    ]:
        if not p.is_file():
            raise FileNotFoundError(f"missing {label}: {p}")

    if icns is not None:
        if platform_id != "macos-arm64":
            raise RuntimeError("--icns is for the macOS bundle only")
        if not icns.is_file():
            raise FileNotFoundError(f"missing icns: {icns}")
        check_icns(icns.read_bytes(), str(icns))

    if ffmpeg_bin is not None:
        if not ffmpeg_bin.is_file():
            raise FileNotFoundError(f"missing ffmpeg: {ffmpeg_bin}")
        # LGPL: the binary never ships without its licence and source notice.
        if ffmpeg_license is None or ffmpeg_notice is None:
            raise RuntimeError("bundling ffmpeg needs --ffmpeg-license and --ffmpeg-notice")
        _check_ffmpeg_notices(
            ffmpeg_license.read_text(encoding="utf-8", errors="replace"),
            ffmpeg_notice.read_text(encoding="utf-8", errors="replace"),
            "staging inputs",
        )

    tmp_ctx = None
    if stage_parent is None:
        tmp_ctx = tempfile.TemporaryDirectory(prefix=f"openbf_stage_{platform_id}_")
        stage_parent = Path(tmp_ctx.name)
    else:
        if stage_parent.exists():
            shutil.rmtree(stage_parent)
        stage_parent.mkdir(parents=True, exist_ok=True)

    try:
        top = stage_parent / lay["top_dir"]
        bin_dir = top / lay["bin_rel"]
        notices_dir = top / lay["notices_rel"] if lay["notices_rel"] else top
        licenses_subdir = notices_dir / "licenses"
        bin_dir.mkdir(parents=True, exist_ok=True)
        licenses_subdir.mkdir(parents=True, exist_ok=True)

        launcher_dst = top / lay["launcher_rel"]
        engine_dst = bin_dir / f"openbf-engine{sfx}"
        bake_dst = bin_dir / f"openbf-bake{sfx}"
        _copy_file(launcher_bin, launcher_dst, executable=True)
        _copy_file(engine_bin, engine_dst, executable=True)
        _copy_file(bake_bin, bake_dst, executable=True)

        if platform_id == "macos-arm64":
            plist_path = top / "Contents" / "Info.plist"
            plist_path.parent.mkdir(parents=True, exist_ok=True)
            plist_path.write_text(macos_info_plist(icns is not None), encoding="utf-8")
            if icns is not None:
                # Before codesign, so the seal covers it.
                _copy_file(icns, top / MACOS_ICNS_REL, executable=False)

        ffmpeg_dst = None
        if ffmpeg_bin is not None:
            ffmpeg_dst = bin_dir / f"ffmpeg{sfx}"
            _copy_file(ffmpeg_bin, ffmpeg_dst, executable=True)
            _copy_file(ffmpeg_license, licenses_subdir / "FFMPEG_LICENSE.LGPL", executable=False)
            _copy_file(ffmpeg_notice, licenses_subdir / "FFMPEG_NOTICE.txt", executable=False)

        _safe_extract_cpython(python_archive, python_sha256, bin_dir)

        # Third-party notices: Rust crates + CPython license.
        _copy_file(licenses_file, notices_dir / "THIRD_PARTY_LICENSES.txt", executable=False)
        if ffmpeg_notice is not None:
            # The notice also goes in the one file players are pointed at.
            with (notices_dir / "THIRD_PARTY_LICENSES.txt").open("a", encoding="utf-8") as f:
                f.write("\n\n" + ffmpeg_notice.read_text(encoding="utf-8"))
                f.write("\nThe GNU LGPL 2.1 text is in licenses/FFMPEG_LICENSE.LGPL.\n")
        _copy_cpython_licenses(bin_dir / "python", licenses_subdir)

        assert_clean_staged_tree(top)

        if ad_hoc_sign and platform_id == "macos-arm64":
            to_sign = [engine_dst, bake_dst]
            if ffmpeg_dst is not None:
                to_sign.append(ffmpeg_dst)
            to_sign.extend([launcher_dst, top])
            for target in to_sign:
                subprocess.run(
                    ["codesign", "--force", "--sign", "-", str(target)],
                    check=True,
                )

        if lay["archive_kind"] == "zip":
            _pack_zip(stage_parent, lay["top_dir"], out_archive)
        else:
            _pack_tar_gz(stage_parent, lay["top_dir"], out_archive)

        # Export standalone per-file delta binaries matching cargo xtask release manifest.
        delta_dir.mkdir(parents=True, exist_ok=True)
        _copy_file(launcher_dst, delta_dir / f"openbf-{platform_id}-OpenBF{sfx}", executable=True)
        _copy_file(
            engine_dst, delta_dir / f"openbf-{platform_id}-openbf-engine{sfx}", executable=True
        )
        _copy_file(bake_dst, delta_dir / f"openbf-{platform_id}-openbf-bake{sfx}", executable=True)
        if ffmpeg_dst is not None:
            _copy_file(ffmpeg_dst, delta_dir / f"openbf-{platform_id}-ffmpeg{sfx}", executable=True)
        # Lists our crate versions, so it changes every release; without its
        # own asset every update would be a full download.
        _copy_file(
            notices_dir / "THIRD_PARTY_LICENSES.txt",
            delta_dir / f"openbf-{platform_id}-THIRD_PARTY_LICENSES.txt",
            executable=False,
        )
        if platform_id == "macos-arm64":
            # Signing the bundle seals every file in CodeResources, so it changes with
            # any change. Upload it on its own or every macOS update is a full download.
            code_res = top / MACOS_CODE_RESOURCES_REL
            if code_res.is_file():
                _copy_file(code_res, delta_dir / f"openbf-{platform_id}-CodeResources", executable=False)
            elif ad_hoc_sign:
                raise RuntimeError(f"codesign did not write {lay['top_dir']}/{MACOS_CODE_RESOURCES_REL}")

        return out_archive
    finally:
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


def smoke_check_archive(
    *,
    platform_id: str,
    archive: Path,
    require_ffmpeg: bool = False,
    run_binaries: bool = False,
    require_icon: bool = False,
) -> dict:
    """Verify staged archive structure, exec bits, asset guard, and optional live launch."""
    lay = layout_for(platform_id)
    sfx = lay["exe_suffix"]
    top_prefix = lay["top_dir"] + "/"

    members: dict[str, tuple[int, bool]] = {}
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as zf:
            for info in zf.infolist():
                name = info.filename.replace("\\", "/")
                if info.is_dir() or name.endswith("/"):
                    continue
                if name.startswith("/") or ".." in Path(name).parts:
                    raise RuntimeError(f"unsafe path in archive: {name}")
                mode = info.external_attr >> 16
                if mode and (mode & 0o170000) not in (0, 0o100000):
                    raise RuntimeError(f"non-regular entry in zip: {name}")
                members[name] = (info.file_size, bool(mode & 0o111))
    else:
        with tarfile.open(archive, "r:gz") as tf:
            for info in tf.getmembers():
                if info.isdir():
                    continue
                if not info.isfile():
                    raise RuntimeError(f"link or special entry in tar: {info.name}")
                if info.name.startswith("/") or ".." in Path(info.name).parts:
                    raise RuntimeError(f"unsafe path in archive: {info.name}")
                name = info.name
                while name.startswith("./"):
                    name = name[2:]
                if name.startswith("/") or ".." in Path(name).parts:
                    raise RuntimeError(f"unsafe path in archive: {name}")
                members[name] = (info.size, bool(info.mode & 0o111))

    # Asset guard and AppleDouble check across every archive member.
    for name in members:
        if not name.startswith(top_prefix):
            raise RuntimeError(f"archive member outside {top_prefix}: {name}")
        base = Path(name).name
        if base.startswith("._") or base == ".DS_Store":
            raise RuntimeError(f"OS metadata litter in archive: {name}")
        if BAD_EXT.search(base):
            raise RuntimeError(f"forbidden asset in archive: {name}")

    notices_prefix = f"{top_prefix}{lay['notices_rel']}/" if lay["notices_rel"] else top_prefix
    bin_prefix = f"{top_prefix}{lay['bin_rel']}/"
    launcher_key = f"{top_prefix}{lay['launcher_rel']}"
    engine_key = f"{bin_prefix}openbf-engine{sfx}"
    bake_key = f"{bin_prefix}openbf-bake{sfx}"
    ffmpeg_key = f"{bin_prefix}ffmpeg{sfx}"
    python_key = f"{top_prefix}{lay['python_exe_rel']}"
    licenses_key = f"{notices_prefix}THIRD_PARTY_LICENSES.txt"
    cpy_license_key = f"{notices_prefix}licenses/CPYTHON_LICENSE.txt"

    required = [launcher_key, engine_key, bake_key, python_key, licenses_key, cpy_license_key]
    if platform_id == "macos-arm64":
        required.append(f"{top_prefix}Contents/Info.plist")
        if require_icon:
            required.append(f"{top_prefix}{MACOS_ICNS_REL}")
    if require_ffmpeg:
        required.append(ffmpeg_key)

    missing = [k for k in required if k not in members]
    if missing:
        raise RuntimeError(f"archive {archive.name} missing required files: {missing}")

    if platform_id == "macos-arm64":
        plist = _read_archive_member(archive, f"{top_prefix}Contents/Info.plist").decode("utf-8", "replace")
        icns_key = f"{top_prefix}{MACOS_ICNS_REL}"
        names_icon = "<key>CFBundleIconFile</key>" in plist
        if names_icon != (icns_key in members):
            raise RuntimeError(f"Info.plist CFBundleIconFile and {MACOS_ICNS_REL} disagree in {archive.name}")
        if icns_key in members:
            check_icns(_read_archive_member(archive, icns_key), icns_key)

    if lay["is_unix"]:
        exec_required = [launcher_key, engine_key, bake_key, python_key]
        if ffmpeg_key in members:
            exec_required.append(ffmpeg_key)
        not_exec = [k for k in exec_required if not members[k][1]]
        if not_exec:
            raise RuntimeError(f"archive {archive.name} missing executable bit on: {not_exec}")

    if ffmpeg_key in members:
        lic_key = f"{notices_prefix}licenses/FFMPEG_LICENSE.LGPL"
        notice_key = f"{notices_prefix}licenses/FFMPEG_NOTICE.txt"
        absent = [k for k in (lic_key, notice_key) if k not in members]
        if absent:
            raise RuntimeError(f"archive {archive.name} bundles ffmpeg without {absent}")
        _check_ffmpeg_notices(
            _read_archive_member(archive, lic_key).decode("utf-8", errors="replace"),
            _read_archive_member(archive, notice_key).decode("utf-8", errors="replace"),
            archive.name,
        )
        tpl = _read_archive_member(archive, licenses_key).decode("utf-8", errors="replace")
        if FFMPEG_SOURCE_MARKER not in tpl:
            raise RuntimeError(f"{licenses_key} lacks the FFmpeg notice and source link")

    cpy_text = _read_archive_member(archive, cpy_license_key).decode("utf-8", errors="replace")
    if PSF_LICENSE_MARKER not in cpy_text:
        raise RuntimeError(f"{cpy_license_key} does not contain the PSF licence text")

    if run_binaries:
        _run_launch_smoke(archive, platform_id, lay, sfx)

    return {"platform": platform_id, "file_count": len(members), "has_ffmpeg": ffmpeg_key in members}


def _check_ffmpeg_notices(license_text: str, notice_text: str, where: str) -> None:
    if LGPL_MARKER not in license_text or "Version 2.1" not in license_text:
        raise RuntimeError(f"{where}: FFmpeg licence is not the GNU LGPL 2.1 text")
    if FFMPEG_SOURCE_MARKER not in notice_text:
        raise RuntimeError(f"{where}: FFmpeg notice lacks the source link {FFMPEG_SOURCE_MARKER}")


def _read_archive_member(archive: Path, name: str) -> bytes:
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as zf:
            return zf.read(name)
    with tarfile.open(archive, "r:gz") as tf:
        for info in tf.getmembers():
            cur = info.name
            while cur.startswith("./"):
                cur = cur[2:]
            if cur == name and info.isfile():
                fobj = tf.extractfile(info)
                if fobj is not None:
                    return fobj.read()
    raise RuntimeError(f"{name} not found in {archive.name}")


def _run_launch_smoke(archive: Path, platform_id: str, lay: dict, sfx: str) -> None:
    with tempfile.TemporaryDirectory(prefix=f"openbf_smoke_{platform_id}_") as tmp:
        tmp_path = Path(tmp)
        if archive.name.endswith(".zip"):
            with zipfile.ZipFile(archive) as zf:
                zf.extractall(tmp_path)
        else:
            with tarfile.open(archive, "r:gz") as tf:
                try:
                    tf.extractall(tmp_path, filter="tar")
                except TypeError:
                    tf.extractall(tmp_path)

        top = tmp_path / lay["top_dir"]
        launcher_exe = top / lay["launcher_rel"]
        engine_exe = top / lay["bin_rel"] / f"openbf-engine{sfx}"
        bake_exe = top / lay["bin_rel"] / f"openbf-bake{sfx}"
        py_exe = top / lay["python_exe_rel"]

        if lay["is_unix"]:
            for exe in (launcher_exe, engine_exe, bake_exe, py_exe):
                os.chmod(exe, 0o755)

        out = subprocess.run(
            [str(launcher_exe), "--version"],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        )
        if not out.stdout.strip().startswith("openbf-launcher "):
            raise RuntimeError(f"unexpected launcher --version output: {out.stdout!r}")

        eng_out = subprocess.run(
            [str(engine_exe), "--list-extensions"],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        )
        if not eng_out.stdout.strip():
            raise RuntimeError("openbf-engine --list-extensions produced empty output")

        bake_out = subprocess.run(
            [str(bake_exe), "format-versions"],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        )
        if '"groups"' not in bake_out.stdout:
            raise RuntimeError(f"unexpected bake format-versions output: {bake_out.stdout!r}")

        ffmpeg_exe = top / lay["bin_rel"] / f"ffmpeg{sfx}"
        if ffmpeg_exe.is_file():
            if lay["is_unix"]:
                os.chmod(ffmpeg_exe, 0o755)
            ff_l = subprocess.run(
                [str(ffmpeg_exe), "-hide_banner", "-L"], check=True, capture_output=True, text=True, timeout=30
            )
            if "GNU Lesser General Public" not in ff_l.stdout:
                raise RuntimeError(f"bundled ffmpeg is not LGPL: {ff_l.stdout[:200]!r}")
            ff_e = subprocess.run(
                [str(ffmpeg_exe), "-hide_banner", "-encoders"], check=True, capture_output=True, text=True, timeout=30
            )
            if " libvorbis " not in ff_e.stdout:
                raise RuntimeError("bundled ffmpeg has no libvorbis encoder")

        py_out = subprocess.run(
            [str(py_exe), "--version"],
            check=True,
            capture_output=True,
            text=True,
            timeout=30,
        )
        combined = (py_out.stdout + py_out.stderr).strip()
        if PY_VER not in combined:
            raise RuntimeError(f"unexpected bundled python version: {combined!r}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_url = sub.add_parser("python-info", help="Print pinned CPython URL or SHA-256 for a platform")
    p_url.add_argument("--platform", required=True, choices=sorted(PINNED_CPYTHON))
    p_url.add_argument("--field", required=True, choices=("url", "sha256", "version", "release"))

    p_stage = sub.add_parser("stage", help="Stage and pack a platform release archive")
    p_stage.add_argument("--platform", required=True, choices=sorted(PINNED_CPYTHON))
    p_stage.add_argument("--launcher", required=True, type=Path)
    p_stage.add_argument("--engine", required=True, type=Path)
    p_stage.add_argument("--bake", required=True, type=Path)
    p_stage.add_argument("--python-archive", required=True, type=Path)
    p_stage.add_argument("--python-sha256", type=str, default=None)
    p_stage.add_argument("--ffmpeg", type=Path, default=None)
    p_stage.add_argument("--ffmpeg-license", type=Path, default=None)
    p_stage.add_argument("--ffmpeg-notice", type=Path, default=None)
    p_stage.add_argument("--licenses", required=True, type=Path)
    p_stage.add_argument("--out-archive", required=True, type=Path)
    p_stage.add_argument("--delta-dir", required=True, type=Path)
    p_stage.add_argument("--stage-dir", type=Path, default=None)
    p_stage.add_argument("--ad-hoc-sign", action="store_true")
    p_stage.add_argument("--icns", type=Path, default=None, help="macOS: the launcher logo for the bundle")

    p_smoke = sub.add_parser("smoke-check", help="Verify a packed release archive")
    p_smoke.add_argument("--platform", required=True, choices=sorted(PINNED_CPYTHON))
    p_smoke.add_argument("--archive", required=True, type=Path)
    p_smoke.add_argument("--require-ffmpeg", action="store_true")
    p_smoke.add_argument("--run-binaries", action="store_true")
    p_smoke.add_argument("--require-icon", action="store_true", help="macOS: the bundle must carry OpenBF.icns")

    args = parser.parse_args(argv)
    if args.cmd == "python-info":
        if args.field == "url":
            print(pinned_cpython_url(args.platform))
        elif args.field == "sha256":
            print(PINNED_CPYTHON[args.platform]["sha256"])
        elif args.field == "version":
            print(PY_VER)
        elif args.field == "release":
            print(PY_RELEASE)
        return 0

    if args.cmd == "stage":
        sha = args.python_sha256 or PINNED_CPYTHON[args.platform]["sha256"]
        stage_release(
            platform_id=args.platform,
            launcher_bin=args.launcher,
            engine_bin=args.engine,
            bake_bin=args.bake,
            python_archive=args.python_archive,
            python_sha256=sha,
            licenses_file=args.licenses,
            out_archive=args.out_archive,
            delta_dir=args.delta_dir,
            ffmpeg_bin=args.ffmpeg,
            ffmpeg_license=args.ffmpeg_license,
            ffmpeg_notice=args.ffmpeg_notice,
            stage_parent=args.stage_dir,
            ad_hoc_sign=args.ad_hoc_sign,
            icns=args.icns,
        )
        print(f"staged {args.platform} -> {args.out_archive}")
        return 0

    if args.cmd == "smoke-check":
        res = smoke_check_archive(
            platform_id=args.platform,
            archive=args.archive,
            require_ffmpeg=args.require_ffmpeg,
            run_binaries=args.run_binaries,
            require_icon=args.require_icon,
        )
        print(
            f"smoke-check OK: {res['platform']} ({res['file_count']} files, "
            f"ffmpeg={'yes' if res['has_ffmpeg'] else 'no'})"
        )
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
