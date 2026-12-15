#!/usr/bin/env python3
"""Unit tests for scripts/release_stage.py and workflow security/hygiene invariants."""

import hashlib
import io
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import release_stage  # noqa: E402

FAKE_LGPL = "GNU LESSER GENERAL PUBLIC LICENSE\nVersion 2.1, February 1999\n"
FAKE_FFMPEG_NOTICE = "FFmpeg\n  https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz\n"

PSF_TEXT = b"PSF LICENSE AGREEMENT\nPYTHON SOFTWARE FOUNDATION LICENSE VERSION 2\n"


def _make_fake_python_tar(
    dest: Path,
    *,
    platform_id: str,
    with_symlink: bool = False,
    with_hardlink: bool = False,
    with_idle_png: bool = False,
    with_bad_pak: bool = False,
    runnable_unix: bool = False,
) -> tuple[Path, str]:
    """Create a minimal CPython tar.gz matching python-build-standalone's layout."""
    py_rel = "python/python.exe" if platform_id == "windows-x64" else "python/bin/python3"
    if runnable_unix and platform_id != "windows-x64":
        py_bytes = f"#!/bin/sh\necho 'Python {release_stage.PY_VER}'\n".encode("utf-8")
    else:
        py_bytes = b"fake-python-binary"

    with tarfile.open(dest, "w:gz") as tf:
        def add_bytes(name: str, data: bytes, mode: int = 0o644) -> None:
            ti = tarfile.TarInfo(name=name)
            ti.size = len(data)
            ti.mode = mode
            tf.addfile(ti, io.BytesIO(data))

        add_bytes(py_rel, py_bytes, mode=0o755)
        lic_rel = (
            "python/Lib/LICENSE.txt"
            if platform_id == "windows-x64"
            else "python/lib/python3.12/LICENSE.txt"
        )
        add_bytes(lic_rel, PSF_TEXT, mode=0o644)

        if with_symlink:
            ti = tarfile.TarInfo(name="python/bin/python")
            ti.type = tarfile.SYMTYPE
            ti.linkname = "python3"
            tf.addfile(ti)

        if with_hardlink:
            ti = tarfile.TarInfo(name="python/bin/python3.12")
            ti.type = tarfile.LNKTYPE
            ti.linkname = py_rel
            tf.addfile(ti)

        if with_idle_png:
            png_rel = (
                "python/Lib/idlelib/Icons/idle_16.png"
                if platform_id == "windows-x64"
                else "python/lib/python3.12/idlelib/Icons/idle_16.png"
            )
            add_bytes(png_rel, b"\x89PNG\r\n\x1a\n", mode=0o644)

        if with_bad_pak:
            add_bytes("python/lib/python3.12/sneaky.pak", b"not-allowed", mode=0o644)

    return dest, hashlib.sha256(dest.read_bytes()).hexdigest()


def _make_fake_binaries(tmp: Path, *, runnable_unix: bool = False) -> tuple[Path, Path, Path, Path]:
    launcher = tmp / "openbf-launcher"
    engine = tmp / "game"
    bake = tmp / "bake"
    licenses = tmp / "THIRD_PARTY_LICENSES.txt"

    if runnable_unix:
        launcher.write_text("#!/bin/sh\necho 'openbf-launcher 0.1.0'\n", encoding="utf-8")
        engine.write_text("#!/bin/sh\necho '[]'\n", encoding="utf-8")
        bake.write_text(
            '#!/bin/sh\necho \'{"schema":1,"groups":{"maps":9}}\'\n', encoding="utf-8"
        )
    else:
        launcher.write_bytes(b"launcher-bin")
        engine.write_bytes(b"engine-bin")
        bake.write_bytes(b"bake-bin")
    licenses.write_text("Third-Party Rust Crate Licenses\nMIT\n", encoding="utf-8")
    return launcher, engine, bake, licenses


class TestReleaseStage(unittest.TestCase):
    def test_stage_and_smoke_all_three_platforms_derefs_links_and_prunes_idle_png(self) -> None:
        for plat in ("windows-x64", "linux-x64", "macos-arm64"):
            with self.subTest(platform=plat), tempfile.TemporaryDirectory() as tmp_str:
                tmp = Path(tmp_str)
                launcher, engine, bake, licenses = _make_fake_binaries(tmp)
                py_tar, py_sha = _make_fake_python_tar(
                    tmp / "py.tar.gz",
                    platform_id=plat,
                    with_symlink=(plat != "windows-x64"),
                    with_hardlink=(plat != "windows-x64"),
                    with_idle_png=True,
                )
                ext = "zip" if plat == "windows-x64" else "tar.gz"
                out_arc = tmp / f"openbf-{plat}.{ext}"
                delta_dir = tmp / "delta"

                release_stage.stage_release(
                    platform_id=plat,
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
                    python_archive=py_tar,
                    python_sha256=py_sha,
                    licenses_file=licenses,
                    out_archive=out_arc,
                    delta_dir=delta_dir,
                )

                res = release_stage.smoke_check_archive(
                    platform_id=plat,
                    archive=out_arc,
                    require_ffmpeg=False,
                    run_binaries=False,
                )
                self.assertEqual(res["platform"], plat)
                self.assertFalse(res["has_ffmpeg"])

                sfx = ".exe" if plat == "windows-x64" else ""
                for name in ("OpenBF", "openbf-engine", "openbf-bake"):
                    self.assertTrue((delta_dir / f"openbf-{plat}-{name}{sfx}").is_file())

                # Verify symlinks/hardlinks became standalone regular files and idle PNG was pruned.
                if plat != "windows-x64":
                    with tarfile.open(out_arc, "r:gz") as tf:
                        members = tf.getmembers()
                        names = {m.name for m in members}
                        self.assertTrue(all(m.isdir() or m.isfile() for m in members))
                        self.assertFalse(any(n.endswith(".png") for n in names))
                        prefix = "OpenBF.app/Contents/Resources/" if plat == "macos-arm64" else "OpenBF/"
                        self.assertIn(f"{prefix}bin/python/bin/python", names)
                        self.assertIn(f"{prefix}bin/python/bin/python3.12", names)
                        self.assertIn(f"{prefix}THIRD_PARTY_LICENSES.txt", names)
                        self.assertIn(f"{prefix}licenses/CPYTHON_LICENSE.txt", names)

    def test_stage_with_ffmpeg_and_notices(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)
            ffmpeg = tmp / "ffmpeg"
            ffmpeg.write_bytes(b"minimal-lgpl-ffmpeg")
            ff_lic = tmp / "LICENSE.LGPL"
            ff_lic.write_text(FAKE_LGPL, encoding="utf-8")
            ff_notice = tmp / "FFMPEG_NOTICE.txt"
            ff_notice.write_text(FAKE_FFMPEG_NOTICE, encoding="utf-8")

            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="linux-x64")
            out_arc = tmp / "openbf-linux-x64.tar.gz"
            delta_dir = tmp / "delta"

            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
                python_archive=py_tar,
                python_sha256=py_sha,
                licenses_file=licenses,
                ffmpeg_bin=ffmpeg,
                ffmpeg_license=ff_lic,
                ffmpeg_notice=ff_notice,
                out_archive=out_arc,
                delta_dir=delta_dir,
            )

            res = release_stage.smoke_check_archive(
                platform_id="linux-x64",
                archive=out_arc,
                require_ffmpeg=True,
                run_binaries=False,
            )
            self.assertTrue(res["has_ffmpeg"])
            self.assertTrue((delta_dir / "openbf-linux-x64-ffmpeg").is_file())
            with tarfile.open(out_arc, "r:gz") as tf:
                names = {m.name for m in tf.getmembers()}
                self.assertIn("OpenBF/licenses/FFMPEG_LICENSE.LGPL", names)
                self.assertIn("OpenBF/licenses/FFMPEG_NOTICE.txt", names)
                tpl = tf.extractfile("OpenBF/THIRD_PARTY_LICENSES.txt").read().decode("utf-8")
                self.assertIn(release_stage.FFMPEG_SOURCE_MARKER, tpl)
                self.assertIn("licenses/FFMPEG_LICENSE.LGPL", tpl)

    def test_ffmpeg_without_licence_or_source_notice_fails_staging(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            ffmpeg = tmp / "ffmpeg"
            ffmpeg.write_bytes(b"minimal-lgpl-ffmpeg")
            lic = tmp / "LICENSE.LGPL"
            lic.write_text(FAKE_LGPL, encoding="utf-8")
            notice = tmp / "FFMPEG_NOTICE.txt"
            notice.write_text(FAKE_FFMPEG_NOTICE, encoding="utf-8")
            gpl = tmp / "COPYING.GPL"
            gpl.write_text("GNU GENERAL PUBLIC LICENSE\nVersion 2\n", encoding="utf-8")
            no_link = tmp / "NOTICE_NO_LINK.txt"
            no_link.write_text("FFmpeg, built here\n", encoding="utf-8")
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="linux-x64")
            cases = [
                (dict(ffmpeg_license=None, ffmpeg_notice=notice), "needs --ffmpeg-license"),
                (dict(ffmpeg_license=lic, ffmpeg_notice=None), "needs --ffmpeg-license"),
                (dict(ffmpeg_license=gpl, ffmpeg_notice=notice), "not the GNU LGPL"),
                (dict(ffmpeg_license=lic, ffmpeg_notice=no_link), "lacks the source link"),
            ]
            for kw, err in cases:
                with self.subTest(err=err), self.assertRaisesRegex(RuntimeError, err):
                    _stage(tmp, "linux-x64", py_tar, py_sha, ffmpeg_bin=ffmpeg, **kw)

    def test_smoke_check_rejects_ffmpeg_without_notices(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="linux-x64")
            good = _stage(tmp, "linux-x64", py_tar, py_sha)
            # Repack with a bare ffmpeg added: no licence, no notice.
            bad = tmp / "bad" / good.name
            bad.parent.mkdir()
            with tarfile.open(good, "r:gz") as src, tarfile.open(bad, "w:gz") as dst:
                for m in src.getmembers():
                    dst.addfile(m, src.extractfile(m) if m.isfile() else None)
                info = tarfile.TarInfo("OpenBF/bin/ffmpeg")
                info.size = 4
                info.mode = 0o755
                dst.addfile(info, io.BytesIO(b"stub"))
            with self.assertRaisesRegex(RuntimeError, "bundles ffmpeg without"):
                release_stage.smoke_check_archive(platform_id="linux-x64", archive=bad)

    def test_cpython_sha256_mismatch_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)
            py_tar, _ = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="linux-x64")
            with self.assertRaisesRegex(RuntimeError, "SHA-256 mismatch"):
                release_stage.stage_release(
                    platform_id="linux-x64",
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
                    python_archive=py_tar,
                    python_sha256="0" * 64,
                    licenses_file=licenses,
                    out_archive=tmp / "out.tar.gz",
                    delta_dir=tmp / "delta",
                )

    def test_bad_ext_rejected_in_stage_and_smoke_check(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)
            py_tar, py_sha = _make_fake_python_tar(
                tmp / "py.tar.gz", platform_id="linux-x64", with_bad_pak=True
            )
            with self.assertRaisesRegex(RuntimeError, "forbidden asset extension"):
                release_stage.stage_release(
                    platform_id="linux-x64",
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
                    python_archive=py_tar,
                    python_sha256=py_sha,
                    licenses_file=licenses,
                    out_archive=tmp / "out.tar.gz",
                    delta_dir=tmp / "delta",
                )

            # Also test smoke_check_archive catches a forbidden file injected into a zip.
            bad_zip = tmp / "bad.zip"
            with zipfile.ZipFile(bad_zip, "w") as zf:
                zf.writestr("OpenBF/OpenBF.exe", b"x")
                zf.writestr("OpenBF/bin/openbf-engine.exe", b"x")
                zf.writestr("OpenBF/bin/openbf-bake.exe", b"x")
                zf.writestr("OpenBF/bin/python/python.exe", b"x")
                zf.writestr("OpenBF/THIRD_PARTY_LICENSES.txt", b"x")
                zf.writestr("OpenBF/licenses/CPYTHON_LICENSE.txt", b"x")
                zf.writestr("OpenBF/data/secret.lvl", b"nope")
            with self.assertRaisesRegex(RuntimeError, "forbidden asset"):
                release_stage.smoke_check_archive(
                    platform_id="windows-x64", archive=bad_zip
                )

    def test_smoke_check_rejects_missing_exec_bit_on_unix(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            arc = tmp / "openbf-linux-x64.tar.gz"
            with tarfile.open(arc, "w:gz") as tf:
                for rel, mode in [
                    ("OpenBF/OpenBF", 0o644),  # missing +x
                    ("OpenBF/bin/openbf-engine", 0o755),
                    ("OpenBF/bin/openbf-bake", 0o755),
                    ("OpenBF/bin/python/bin/python3", 0o755),
                    ("OpenBF/THIRD_PARTY_LICENSES.txt", 0o644),
                    ("OpenBF/licenses/CPYTHON_LICENSE.txt", 0o644),
                ]:
                    ti = tarfile.TarInfo(name=rel)
                    ti.size = 1
                    ti.mode = mode
                    tf.addfile(ti, io.BytesIO(b"x"))
            with self.assertRaisesRegex(RuntimeError, "missing executable bit"):
                release_stage.smoke_check_archive(platform_id="linux-x64", archive=arc)

    @unittest.skipIf(os.name == "nt", "POSIX shell smoke harness")
    def test_run_binaries_smoke_executes_all_four_tools(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            launcher, engine, bake, licenses = _make_fake_binaries(tmp, runnable_unix=True)
            py_tar, py_sha = _make_fake_python_tar(
                tmp / "py.tar.gz", platform_id="linux-x64", runnable_unix=True
            )
            out_arc = tmp / "openbf-linux-x64.tar.gz"
            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
                python_archive=py_tar,
                python_sha256=py_sha,
                licenses_file=licenses,
                out_archive=out_arc,
                delta_dir=tmp / "delta",
            )
            res = release_stage.smoke_check_archive(
                platform_id="linux-x64", archive=out_arc, run_binaries=True
            )
            self.assertEqual(res["platform"], "linux-x64")

            # Bad launcher --version output must fail --run-binaries.
            launcher.write_text("#!/bin/sh\necho 'wrong-tool 0.0.0'\n", encoding="utf-8")
            bad_arc = tmp / "bad-linux-x64.tar.gz"
            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
                python_archive=py_tar,
                python_sha256=py_sha,
                licenses_file=licenses,
                out_archive=bad_arc,
                delta_dir=tmp / "delta2",
            )
            with self.assertRaisesRegex(RuntimeError, "unexpected launcher --version"):
                release_stage.smoke_check_archive(
                    platform_id="linux-x64", archive=bad_arc, run_binaries=True
                )

    def test_workflow_security_and_hygiene_invariants(self) -> None:
        sha_pin = re.compile(r"uses:\s*[^@\s]+@[0-9a-f]{40}\b")
        for wf_name in ("ci.yml", "release.yml"):
            wf_path = ROOT / ".github" / "workflows" / wf_name
            self.assertTrue(wf_path.is_file(), f"missing {wf_path}")
            text = wf_path.read_text(encoding="utf-8")

            # Every external GitHub Action must be pinned to a 40-char commit SHA.
            uses_lines = [ln.strip() for ln in text.splitlines() if re.match(r"^\s*-?\s*uses:\s*", ln)]
            self.assertTrue(uses_lines, f"no uses: lines in {wf_name}")
            for ln in uses_lines:
                self.assertRegex(ln, sha_pin, f"unpinned action in {wf_name}: {ln}")

            # Every checkout must disable persisted credentials.
            checkout_count = len(re.findall(r"uses:\s*actions/checkout@", text))
            persist_false_count = len(re.findall(r"persist-credentials:\s*false", text))
            self.assertGreater(checkout_count, 0)
            self.assertEqual(checkout_count, persist_false_count, f"checkout missing persist-credentials: false in {wf_name}")

            # No unpinned third-party ffmpeg binary downloads.
            self.assertNotIn("--allow-no-ffmpeg", text, f"{wf_name} must not release without ffmpeg")
            for forbidden in ("gyan.dev", "johnvansickle.com", "osxexperts.net"):
                self.assertNotIn(forbidden, text, f"forbidden third-party URL in {wf_name}")

            # Must use --locked on cargo build commands.
            for ln in text.splitlines():
                if "cargo build " in ln or "cargo test " in ln:
                    self.assertIn("--locked", ln, f"cargo command missing --locked in {wf_name}: {ln}")

        release_text = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        self.assertNotIn("workflow_dispatch", release_text)
        self.assertNotIn("generate_release_notes: true", release_text)
        self.assertIn("generate_release_notes: false", release_text)
        self.assertIn("draft: false", release_text)
        self.assertIn("make_latest: true", release_text)
        self.assertIn("environment: release", release_text)
        self.assertIn("ubuntu:22.04", release_text)
        self.assertIn("+crt-static", release_text)
        self.assertIn("libudev-dev", release_text)
        # Every platform bundles the CI-built LGPL ffmpeg with its notices, and fails without it.
        stage_blocks = release_text.count("release_stage.py stage")
        self.assertEqual(stage_blocks, 3)
        for flag in ("--ffmpeg ", "--ffmpeg-license ", "--ffmpeg-notice "):
            self.assertEqual(release_text.count(flag), 3, f"stage calls missing {flag.strip()}")
        self.assertEqual(release_text.count("release_stage.py smoke-check"), 3)
        self.assertEqual(release_text.count("--require-ffmpeg"), 3)
        for plat in ("linux-x64", "windows-x64", "macos-arm64"):
            self.assertIn(f"build_ffmpeg.py build --platform {plat}", release_text)
        self.assertGreaterEqual(release_text.count("build_ffmpeg.py check"), 3)
        self.assertIn("build_ffmpeg.py fetch", release_text)
        # Top-level permissions must be read-only; contents: write only in publish.
        top_section = "\n".join(
            ln for ln in release_text.split("jobs:", 1)[0].splitlines()
            if not ln.lstrip().startswith("#")
        )
        self.assertIn("contents: read", top_section)
        self.assertNotIn("contents: write", top_section)



def _stage(tmp: Path, plat: str, py_tar: Path, py_sha: str, **kw) -> Path:
    launcher, engine, bake, licenses = _make_fake_binaries(tmp)
    ext = "zip" if plat == "windows-x64" else "tar.gz"
    out_arc = kw.pop("out_archive", tmp / f"openbf-{plat}.{ext}")
    release_stage.stage_release(
        platform_id=plat,
        launcher_bin=launcher,
        engine_bin=engine,
        bake_bin=bake,
        python_archive=py_tar,
        python_sha256=py_sha,
        licenses_file=licenses,
        out_archive=out_arc,
        delta_dir=kw.pop("delta_dir", tmp / "delta"),
        **kw,
    )
    return out_arc


def _tar_with(dest: Path, entries: list[tuple[str, bytes | None, str | None]]) -> tuple[Path, str]:
    """entries: (name, data or None for a link, link target)."""
    with tarfile.open(dest, "w:gz") as tf:
        for name, data, target in entries:
            ti = tarfile.TarInfo(name=name)
            if data is None:
                ti.type = tarfile.SYMTYPE
                ti.linkname = target
                tf.addfile(ti)
            else:
                ti.size = len(data)
                ti.mode = 0o755
                tf.addfile(ti, io.BytesIO(data))
    return dest, hashlib.sha256(dest.read_bytes()).hexdigest()


class TestReleaseStageFixes(unittest.TestCase):
    def test_windows_zip_entries_are_deflated(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="windows-x64")
            arc = _stage(tmp, "windows-x64", py_tar, py_sha)
            with zipfile.ZipFile(arc) as zf:
                infos = zf.infolist()
                self.assertTrue(infos)
                for info in infos:
                    self.assertEqual(info.compress_type, zipfile.ZIP_DEFLATED, info.filename)
                lic = zf.getinfo("OpenBF/THIRD_PARTY_LICENSES.txt")
            self.assertEqual(release_stage.smoke_check_archive(platform_id="windows-x64", archive=arc)["platform"], "windows-x64")
            # Compressible content really shrinks.
            big = tmp / "big"
            big.mkdir()
            (big / "OpenBF").mkdir()
            (big / "OpenBF" / "a.txt").write_bytes(b"openbf " * 20000)
            out = tmp / "big.zip"
            release_stage._pack_zip(big, "OpenBF", out)
            with zipfile.ZipFile(out) as zf:
                info = zf.getinfo("OpenBF/a.txt")
                self.assertLess(info.compress_size, info.file_size // 10)
            self.assertGreater(lic.file_size, 0)

    def test_missing_or_wrong_cpython_license_fails_staging(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _tar_with(tmp / "py.tar.gz", [("python/bin/python3", b"py", None)])
            with self.assertRaisesRegex(RuntimeError, "no LICENSE file"):
                _stage(tmp, "linux-x64", py_tar, py_sha)
            py_tar, py_sha = _tar_with(
                tmp / "py2.tar.gz",
                [("python/bin/python3", b"py", None), ("python/lib/python3.12/LICENSE.txt", b"not it\n", None)],
            )
            with self.assertRaisesRegex(RuntimeError, "PSF licence text"):
                _stage(tmp, "linux-x64", py_tar, py_sha)

    def test_cpython_licence_files_are_collected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _tar_with(
                tmp / "py.tar.gz",
                [
                    ("python/bin/python3", b"py", None),
                    ("python/lib/python3.12/LICENSE.txt", PSF_TEXT, None),
                    ("python/lib/Tix8.4.3/license.terms", b"tix terms\n", None),
                    ("python/lib/python3.12/site-packages/pip-24.3.1.dist-info/LICENSE.txt", b"pip mit\n", None),
                    ("python/lib/python3.12/os.py", b"# not a licence\n", None),
                ],
            )
            arc = _stage(tmp, "linux-x64", py_tar, py_sha)
            with tarfile.open(arc, "r:gz") as tf:
                names = {m.name for m in tf.getmembers()}
                cpy = tf.extractfile("OpenBF/licenses/CPYTHON_LICENSE.txt").read()
            self.assertIn(release_stage.PSF_LICENSE_MARKER.encode(), cpy)
            for want in (
                "OpenBF/licenses/cpython/lib__python3.12__LICENSE.txt",
                "OpenBF/licenses/cpython/lib__Tix8.4.3__license.terms",
                "OpenBF/licenses/cpython/lib__python3.12__site-packages__pip-24.3.1.dist-info__LICENSE.txt",
            ):
                self.assertIn(want, names)
            self.assertFalse(any(n.startswith("OpenBF/licenses/cpython/") and n.endswith("os.py") for n in names))

    def test_smoke_check_rejects_stub_cpython_license(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            arc = Path(tmp_str) / "openbf-linux-x64.tar.gz"
            with tarfile.open(arc, "w:gz") as tf:
                for rel in ("OpenBF/OpenBF", "OpenBF/bin/openbf-engine", "OpenBF/bin/openbf-bake",
                            "OpenBF/bin/python/bin/python3", "OpenBF/THIRD_PARTY_LICENSES.txt",
                            "OpenBF/licenses/CPYTHON_LICENSE.txt"):
                    data = b"License: PSF-2.0 stub\n" if rel.endswith("CPYTHON_LICENSE.txt") else b"x"
                    ti = tarfile.TarInfo(name=rel)
                    ti.size = len(data)
                    ti.mode = 0o755
                    tf.addfile(ti, io.BytesIO(data))
            with self.assertRaisesRegex(RuntimeError, "PSF licence text"):
                release_stage.smoke_check_archive(platform_id="linux-x64", archive=arc)

    def test_smoke_check_rejects_dotdot_tar_member(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            arc = Path(tmp_str) / "openbf-linux-x64.tar.gz"
            with tarfile.open(arc, "w:gz") as tf:
                ti = tarfile.TarInfo(name="../OpenBF/x")
                ti.size = 1
                tf.addfile(ti, io.BytesIO(b"x"))
            with self.assertRaisesRegex(RuntimeError, "unsafe path"):
                release_stage.smoke_check_archive(platform_id="linux-x64", archive=arc)

    @unittest.skipUnless((ROOT / "scripts" / "export_public.py").exists(), "private-only check")
    def test_bad_ext_includes_bin_like_export_guard(self) -> None:
        self.assertTrue(release_stage.BAD_EXT.search("data/common.bin"))
        export_src = (ROOT / "scripts" / "export_public.py").read_text(encoding="utf-8")
        m = re.search(r'^BAD_EXT = re\.compile\(r"\\\.\((.*?)\)\$"', export_src, re.M)
        self.assertIsNotNone(m)
        stage_alts = set(re.search(r"\\\.\((.*?)\)\$", release_stage.BAD_EXT.pattern).group(1).split("|"))
        self.assertEqual(set(m.group(1).split("|")), stage_alts)

    @unittest.skipIf(os.name == "nt", "symlinks")
    def test_staged_tree_symlink_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            root = Path(tmp_str) / "OpenBF"
            root.mkdir()
            (root / "a.txt").write_text("a", encoding="utf-8")
            (root / "link").symlink_to("a.txt")
            with self.assertRaisesRegex(RuntimeError, "symlink not allowed"):
                release_stage.assert_clean_staged_tree(root)

    def test_directory_link_with_nested_link_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _tar_with(
                tmp / "py.tar.gz",
                [
                    ("python/bin/python3", b"py", None),
                    ("python/lib/python3.12/LICENSE.txt", PSF_TEXT, None),
                    ("python/lib/real/x.txt", b"x", None),
                    ("python/lib/real/y.txt", None, "x.txt"),
                    ("python/lib/alias", None, "real"),
                ],
            )
            with self.assertRaisesRegex(RuntimeError, "directory link"):
                _stage(tmp, "linux-x64", py_tar, py_sha)

    def test_macos_code_resources_exported_after_ad_hoc_sign(self) -> None:
        real_run = release_stage.subprocess.run

        def fake_codesign(cmd, *a, **kw):
            if cmd[:1] == ["codesign"]:
                target = Path(cmd[-1])
                if target.name == "OpenBF.app":
                    seal = target / release_stage.MACOS_CODE_RESOURCES_REL
                    seal.parent.mkdir(parents=True, exist_ok=True)
                    seal.write_text("<plist>seal</plist>\n", encoding="utf-8")
                return subprocess.CompletedProcess(cmd, 0)
            return real_run(cmd, *a, **kw)

        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="macos-arm64")
            delta = tmp / "delta"
            with mock.patch.object(release_stage.subprocess, "run", side_effect=fake_codesign):
                arc = _stage(tmp, "macos-arm64", py_tar, py_sha, delta_dir=delta, ad_hoc_sign=True)
            asset = delta / "openbf-macos-arm64-CodeResources"
            self.assertTrue(asset.is_file())
            with tarfile.open(arc, "r:gz") as tf:
                seal = tf.extractfile("OpenBF.app/Contents/_CodeSignature/CodeResources").read()
            self.assertEqual(asset.read_bytes(), seal)

            # codesign that writes no seal must fail staging.
            def silent_codesign(cmd, *a, **kw):
                if cmd[:1] == ["codesign"]:
                    return subprocess.CompletedProcess(cmd, 0)
                return real_run(cmd, *a, **kw)

            with mock.patch.object(release_stage.subprocess, "run", side_effect=silent_codesign):
                with self.assertRaisesRegex(RuntimeError, "codesign did not write"):
                    _stage(tmp, "macos-arm64", py_tar, py_sha, delta_dir=tmp / "delta2",
                           out_archive=tmp / "again.tar.gz", ad_hoc_sign=True)


def _fake_icns(dest: Path) -> Path:
    entry = b"ic07" + (8 + 8).to_bytes(4, "big") + b"\x89PNG\r\n\x1a\n"
    dest.write_bytes(b"icns" + (8 + len(entry)).to_bytes(4, "big") + entry)
    return dest


class TestMacosIcon(unittest.TestCase):
    def test_icns_is_staged_named_in_plist_and_sealed(self) -> None:
        real_run = release_stage.subprocess.run
        seen_at_sign: list[bool] = []

        def fake_codesign(cmd, *a, **kw):
            if cmd[:1] == ["codesign"]:
                target = Path(cmd[-1])
                if target.name == "OpenBF.app":
                    seen_at_sign.append((target / release_stage.MACOS_ICNS_REL).is_file())
                    seal = target / release_stage.MACOS_CODE_RESOURCES_REL
                    seal.parent.mkdir(parents=True, exist_ok=True)
                    seal.write_text("<plist>seal</plist>\n", encoding="utf-8")
                return subprocess.CompletedProcess(cmd, 0)
            return real_run(cmd, *a, **kw)

        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="macos-arm64")
            icns = _fake_icns(tmp / "OpenBF.icns")
            with mock.patch.object(release_stage.subprocess, "run", side_effect=fake_codesign):
                arc = _stage(tmp, "macos-arm64", py_tar, py_sha, ad_hoc_sign=True, icns=icns)
            self.assertEqual(seen_at_sign, [True], "icns must be in the bundle before it is signed")
            with tarfile.open(arc, "r:gz") as tf:
                plist = tf.extractfile("OpenBF.app/Contents/Info.plist").read().decode()
                staged = tf.extractfile("OpenBF.app/Contents/Resources/OpenBF.icns").read()
            self.assertIn("<key>CFBundleIconFile</key><string>OpenBF.icns</string>", plist)
            self.assertNotIn("@ICON@", plist)
            self.assertEqual(staged, icns.read_bytes())
            res = release_stage.smoke_check_archive(platform_id="macos-arm64", archive=arc, require_icon=True)
            self.assertEqual(res["platform"], "macos-arm64")

    def test_bundle_without_icns_has_no_icon_key_and_fails_require_icon(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="macos-arm64")
            arc = _stage(tmp, "macos-arm64", py_tar, py_sha)
            with tarfile.open(arc, "r:gz") as tf:
                plist = tf.extractfile("OpenBF.app/Contents/Info.plist").read().decode()
            self.assertNotIn("CFBundleIconFile", plist)
            self.assertNotIn("@ICON@", plist)
            release_stage.smoke_check_archive(platform_id="macos-arm64", archive=arc)
            with self.assertRaisesRegex(RuntimeError, "OpenBF.icns"):
                release_stage.smoke_check_archive(platform_id="macos-arm64", archive=arc, require_icon=True)

    def test_broken_or_misplaced_icns_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="macos-arm64")
            bad = tmp / "bad.icns"
            bad.write_bytes(b"icns\x00\x00\x00\x40not really")
            with self.assertRaisesRegex(RuntimeError, "not an .icns"):
                _stage(tmp, "macos-arm64", py_tar, py_sha, icns=bad)
            good = _fake_icns(tmp / "OpenBF.icns")
            lin_tar, lin_sha = _make_fake_python_tar(tmp / "lin.tar.gz", platform_id="linux-x64")
            with self.assertRaisesRegex(RuntimeError, "macOS bundle only"):
                _stage(tmp, "linux-x64", lin_tar, lin_sha, icns=good)

    def test_release_workflow_stages_and_requires_the_icon(self) -> None:
        text = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        self.assertIn("openbf-launcher --write-app-icon app_icon", text)
        self.assertIn("--icns app_icon/OpenBF.icns", text)
        self.assertIn("--require-icon", text)


if __name__ == "__main__":
    unittest.main()
