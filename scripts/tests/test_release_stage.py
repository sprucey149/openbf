#!/usr/bin/env python3
"""Unit tests for scripts/release_stage.py and workflow security/hygiene invariants."""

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
    def test_stage_and_smoke_all_three_platforms(self) -> None:
        for plat in ("windows-x64", "linux-x64", "macos-arm64"):
            with self.subTest(platform=plat), tempfile.TemporaryDirectory() as tmp_str:
                tmp = Path(tmp_str)
                launcher, engine, bake, licenses = _make_fake_binaries(tmp)
                ext = "zip" if plat == "windows-x64" else "tar.gz"
                out_arc = tmp / f"openbf-{plat}.{ext}"
                delta_dir = tmp / "delta"

                release_stage.stage_release(
                    platform_id=plat,
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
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

                # Regular files only, and no Python of any kind.
                if plat == "windows-x64":
                    with zipfile.ZipFile(out_arc) as zf:
                        names = set(zf.namelist())
                else:
                    with tarfile.open(out_arc, "r:gz") as tf:
                        members = tf.getmembers()
                        names = {m.name for m in members}
                        self.assertTrue(all(m.isdir() or m.isfile() for m in members))
                prefix = "OpenBF.app/Contents/Resources/" if plat == "macos-arm64" else "OpenBF/"
                self.assertIn(f"{prefix}THIRD_PARTY_LICENSES.txt", names)
                self.assertFalse([n for n in names if "python" in n.lower()], names)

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

            out_arc = tmp / "openbf-linux-x64.tar.gz"
            delta_dir = tmp / "delta"

            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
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
            cases = [
                (dict(ffmpeg_license=None, ffmpeg_notice=notice), "needs --ffmpeg-license"),
                (dict(ffmpeg_license=lic, ffmpeg_notice=None), "needs --ffmpeg-license"),
                (dict(ffmpeg_license=gpl, ffmpeg_notice=notice), "not the GNU LGPL"),
                (dict(ffmpeg_license=lic, ffmpeg_notice=no_link), "lacks the source link"),
            ]
            for kw, err in cases:
                with self.subTest(err=err), self.assertRaisesRegex(RuntimeError, err):
                    _stage(tmp, "linux-x64", ffmpeg_bin=ffmpeg, **kw)

    def test_smoke_check_rejects_ffmpeg_without_notices(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            good = _stage(tmp, "linux-x64")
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

    def test_bad_ext_rejected_in_stage_and_smoke_check(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            staged = tmp / "OpenBF"
            (staged / "bin").mkdir(parents=True)
            (staged / "bin" / "sneaky.pak").write_bytes(b"not-allowed")
            with self.assertRaisesRegex(RuntimeError, "forbidden asset extension"):
                release_stage.assert_clean_staged_tree(staged)

            # Also test smoke_check_archive catches a forbidden file injected into a zip.
            bad_zip = tmp / "bad.zip"
            with zipfile.ZipFile(bad_zip, "w") as zf:
                zf.writestr("OpenBF/OpenBF.exe", b"x")
                zf.writestr("OpenBF/bin/openbf-engine.exe", b"x")
                zf.writestr("OpenBF/bin/openbf-bake.exe", b"x")
                zf.writestr("OpenBF/THIRD_PARTY_LICENSES.txt", b"x")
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
                    ("OpenBF/THIRD_PARTY_LICENSES.txt", 0o644),
                ]:
                    ti = tarfile.TarInfo(name=rel)
                    ti.size = 1
                    ti.mode = mode
                    tf.addfile(ti, io.BytesIO(b"x"))
            with self.assertRaisesRegex(RuntimeError, "missing executable bit"):
                release_stage.smoke_check_archive(platform_id="linux-x64", archive=arc)

    @unittest.skipIf(os.name == "nt", "POSIX shell smoke harness")
    def test_run_binaries_smoke_executes_the_tools(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            launcher, engine, bake, licenses = _make_fake_binaries(tmp, runnable_unix=True)
            out_arc = tmp / "openbf-linux-x64.tar.gz"
            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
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
        # Releases bundle no CPython.
        for gone in ("python-info", "--python-archive", "python-build-standalone", "py.tar.gz"):
            self.assertNotIn(gone, release_text)
        # Top-level permissions must be read-only; contents: write only in publish.
        top_section = "\n".join(
            ln for ln in release_text.split("jobs:", 1)[0].splitlines()
            if not ln.lstrip().startswith("#")
        )
        self.assertIn("contents: read", top_section)
        self.assertNotIn("contents: write", top_section)



def _stage(tmp: Path, plat: str, **kw) -> Path:
    launcher, engine, bake, licenses = _make_fake_binaries(tmp)
    ext = "zip" if plat == "windows-x64" else "tar.gz"
    out_arc = kw.pop("out_archive", tmp / f"openbf-{plat}.{ext}")
    release_stage.stage_release(
        platform_id=plat,
        launcher_bin=launcher,
        engine_bin=engine,
        bake_bin=bake,
        licenses_file=licenses,
        out_archive=out_arc,
        delta_dir=kw.pop("delta_dir", tmp / "delta"),
        **kw,
    )
    return out_arc


class TestReleaseStageFixes(unittest.TestCase):
    def test_windows_zip_entries_are_deflated(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            arc = _stage(tmp, "windows-x64")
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

    def test_smoke_check_rejects_a_bundled_python(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            good = _stage(tmp, "linux-x64")
            for extra in ("OpenBF/bin/python/bin/python3", "OpenBF/licenses/CPYTHON_LICENSE.txt"):
                with self.subTest(extra=extra):
                    bad = tmp / "bad" / extra.replace("/", "_") / good.name
                    bad.parent.mkdir(parents=True)
                    with tarfile.open(good, "r:gz") as src, tarfile.open(bad, "w:gz") as dst:
                        for m in src.getmembers():
                            dst.addfile(m, src.extractfile(m) if m.isfile() else None)
                        info = tarfile.TarInfo(extra)
                        info.size = 1
                        info.mode = 0o755
                        dst.addfile(info, io.BytesIO(b"x"))
                    with self.assertRaisesRegex(RuntimeError, "still bundles Python"):
                        release_stage.smoke_check_archive(platform_id="linux-x64", archive=bad)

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
            delta = tmp / "delta"
            with mock.patch.object(release_stage.subprocess, "run", side_effect=fake_codesign):
                arc = _stage(tmp, "macos-arm64", delta_dir=delta, ad_hoc_sign=True)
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
                    _stage(tmp, "macos-arm64", delta_dir=tmp / "delta2",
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
            icns = _fake_icns(tmp / "OpenBF.icns")
            with mock.patch.object(release_stage.subprocess, "run", side_effect=fake_codesign):
                arc = _stage(tmp, "macos-arm64", ad_hoc_sign=True, icns=icns)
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
            arc = _stage(tmp, "macos-arm64")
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
            bad = tmp / "bad.icns"
            bad.write_bytes(b"icns\x00\x00\x00\x40not really")
            with self.assertRaisesRegex(RuntimeError, "not an .icns"):
                _stage(tmp, "macos-arm64", icns=bad)
            good = _fake_icns(tmp / "OpenBF.icns")
            with self.assertRaisesRegex(RuntimeError, "macOS bundle only"):
                _stage(tmp, "linux-x64", icns=good)

    def test_release_workflow_stages_and_requires_the_icon(self) -> None:
        text = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        self.assertIn("openbf-launcher --write-app-icon app_icon", text)
        self.assertIn("--icns app_icon/OpenBF.icns", text)
        self.assertIn("--require-icon", text)


if __name__ == "__main__":
    unittest.main()
