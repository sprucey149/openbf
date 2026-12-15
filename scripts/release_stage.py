#!/usr/bin/env python3
"""Stage, pack, and smoke-check OpenBF release bundles across Windows, Linux, and macOS.

Replaces the three platform-specific shell blocks in `.github/workflows/release.yml`
with a single cross-platform, unit-tested script:
  - Ships only Rust binaries and FFmpeg: no Python. The archive must hold no
    bin/python or CPython licence, so it cannot come back by mistake.
  - Enforces a BAD_EXT asset guard so game data can never enter a release.
  - Packages third-party notices (cargo-about Rust crate licenses and the
    FFmpeg LGPL license/source notice when bundled).
  - Puts the launcher logo (.icns) in the macOS bundle and names it in Info.plist.
  - Runs package structure checks (expected files, exec bits, no links, no
    game assets, FFmpeg licence and source notice) and optional live binary
    smoke checks (`OpenBF --version`, `openbf-engine --list-extensions`,
    `openbf-bake format-versions`, bundled `ffmpeg -L` and its libvorbis
    encoder).
"""

import argparse
import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile
from pathlib import Path

PLATFORMS = ("linux-x64", "macos-arm64", "windows-x64")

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


# The bundled FFmpeg's licence and the source link its notice must carry.
LGPL_MARKER = "GNU LESSER GENERAL PUBLIC LICENSE"
FFMPEG_SOURCE_MARKER = "https://ffmpeg.org/releases/ffmpeg-"

# macOS bundle seal written by codesign; uploaded on its own so delta updates work.
MACOS_CODE_RESOURCES_REL = "Contents/_CodeSignature/CodeResources"


def layout_for(platform_id: str) -> dict:
    if platform_id == "windows-x64":
        return {
            "top_dir": "OpenBF",
            "archive_kind": "zip",
            "exe_suffix": ".exe",
            "launcher_rel": "OpenBF.exe",
            "bin_rel": "bin",
            "notices_rel": "",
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
            "is_unix": True,
        }
    raise ValueError(f"unsupported platform: {platform_id}")


def _copy_file(src: Path, dst: Path, executable: bool) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)
    if os.name != "nt":
        os.chmod(dst, 0o755 if executable else 0o644)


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


def stage_release(
    *,
    platform_id: str,
    launcher_bin: Path,
    engine_bin: Path,
    bake_bin: Path,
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

        # Third-party notices: Rust crates, plus FFmpeg's when bundled.
        _copy_file(licenses_file, notices_dir / "THIRD_PARTY_LICENSES.txt", executable=False)
        if ffmpeg_notice is not None:
            # The notice also goes in the one file players are pointed at.
            with (notices_dir / "THIRD_PARTY_LICENSES.txt").open("a", encoding="utf-8") as f:
                f.write("\n\n" + ffmpeg_notice.read_text(encoding="utf-8"))
                f.write("\nThe GNU LGPL 2.1 text is in licenses/FFMPEG_LICENSE.LGPL.\n")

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
    licenses_key = f"{notices_prefix}THIRD_PARTY_LICENSES.txt"

    # Releases carry no Python: refuse a bundled interpreter or its licences.
    python_left = [
        k
        for k in members
        if k.startswith(f"{bin_prefix}python/") or k.startswith(f"{notices_prefix}licenses/cpython/")
        or k == f"{notices_prefix}licenses/CPYTHON_LICENSE.txt"
    ]
    if python_left:
        raise RuntimeError(f"archive {archive.name} still bundles Python: {python_left[:3]}")

    required = [launcher_key, engine_key, bake_key, licenses_key]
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
        exec_required = [launcher_key, engine_key, bake_key]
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

        if lay["is_unix"]:
            for exe in (launcher_exe, engine_exe, bake_exe):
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


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_stage = sub.add_parser("stage", help="Stage and pack a platform release archive")
    p_stage.add_argument("--platform", required=True, choices=PLATFORMS)
    p_stage.add_argument("--launcher", required=True, type=Path)
    p_stage.add_argument("--engine", required=True, type=Path)
    p_stage.add_argument("--bake", required=True, type=Path)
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
    p_smoke.add_argument("--platform", required=True, choices=PLATFORMS)
    p_smoke.add_argument("--archive", required=True, type=Path)
    p_smoke.add_argument("--require-ffmpeg", action="store_true")
    p_smoke.add_argument("--run-binaries", action="store_true")
    p_smoke.add_argument("--require-icon", action="store_true", help="macOS: the bundle must carry OpenBF.icns")

    args = parser.parse_args(argv)
    if args.cmd == "stage":
        stage_release(
            platform_id=args.platform,
            launcher_bin=args.launcher,
            engine_bin=args.engine,
            bake_bin=args.bake,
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
