#!/usr/bin/env python3
"""Unit tests for scripts/release_manifest.py."""

import io
import json
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = ROOT / "scripts"
TESTS_DIR = Path(__file__).resolve().parent
for _d in (SCRIPTS_DIR, TESTS_DIR):
    if str(_d) not in sys.path:
        sys.path.insert(0, str(_d))

import release_manifest  # noqa: E402
import release_stage  # noqa: E402
from test_release_stage import _make_fake_binaries, _make_fake_python_tar  # noqa: E402


class TestReleaseManifest(unittest.TestCase):
    def test_parse_bake_versions_reads_real_versions_rs(self) -> None:
        versions = release_manifest.parse_bake_versions(
            ROOT / "engine" / "crates" / "bake" / "src" / "versions.rs"
        )
        self.assertGreaterEqual(len(versions), 10)
        for key in ("maps", "common", "sounds", "extract-iso", "catalog"):
            self.assertIn(key, versions)
            self.assertIsInstance(versions[key], int)
            self.assertGreaterEqual(versions[key], 1)

    def test_build_manifest_from_staged_archives_with_and_without_ffmpeg(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            dist = tmp / "dist"
            dist.mkdir()
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)

            for plat in ("windows-x64", "linux-x64", "macos-arm64"):
                py_tar, py_sha = _make_fake_python_tar(
                    tmp / f"py-{plat}.tar.gz", platform_id=plat
                )
                ext = "zip" if plat == "windows-x64" else "tar.gz"
                release_stage.stage_release(
                    platform_id=plat,
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
                    python_archive=py_tar,
                    python_sha256=py_sha,
                    licenses_file=licenses,
                    out_archive=dist / f"openbf-{plat}.{ext}",
                    delta_dir=dist,
                )

            # Without --allow-no-ffmpeg, missing ffmpeg must fail.
            with self.assertRaises(SystemExit):
                release_manifest.build(dist, "v0.2.0", "sprucey149/openbf")

            # With --allow-no-ffmpeg, manifest succeeds and carries full_tree, min_launcher_version, bake_versions.
            manifest = release_manifest.build(
                dist,
                "v0.2.0",
                "sprucey149/openbf",
                min_launcher_version="0.1.0",
                allow_no_ffmpeg=True,
            )
            self.assertEqual(manifest["version"], "v0.2.0")
            self.assertTrue(manifest["full_tree"])
            self.assertEqual(manifest["min_launcher_version"], "0.1.0")
            self.assertIn("bake_versions", manifest)
            self.assertIn("maps", manifest["bake_versions"])
            self.assertEqual(
                set(manifest["platforms"]),
                {"windows-x64", "linux-x64", "macos-arm64"},
            )
            for plat, entries in manifest["platforms"].items():
                with_url = [e for e in entries if "url" in e]
                self.assertEqual(len(with_url), 4, f"{plat} expected 4 delta URLs without ffmpeg")
                self.assertTrue(
                    all(e["url"].startswith("https://github.com/sprucey149/openbf/releases/download/v0.2.0/") for e in with_url)
                )

            # CLI writes release-manifest.json cleanly.
            rc = release_manifest.main(
                [str(dist), "v0.2.0", "sprucey149/openbf", "--allow-no-ffmpeg"]
            )
            self.assertEqual(rc, 0)
            written = json.loads((dist / "release-manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(written, manifest)

    def test_mismatched_delta_asset_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            dist = tmp / "dist"
            dist.mkdir()
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="linux-x64")
            release_stage.stage_release(
                platform_id="linux-x64",
                launcher_bin=launcher,
                engine_bin=engine,
                bake_bin=bake,
                python_archive=py_tar,
                python_sha256=py_sha,
                licenses_file=licenses,
                out_archive=dist / "openbf-linux-x64.tar.gz",
                delta_dir=dist,
            )
            # Tamper with standalone delta binary.
            (dist / "openbf-linux-x64-OpenBF").write_bytes(b"tampered")
            with self.assertRaises(SystemExit):
                release_manifest.build(
                    dist, "v0.2.0", "sprucey149/openbf", allow_no_ffmpeg=True
                )

    def test_symlink_in_tar_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            dist = tmp / "dist"
            dist.mkdir()
            arc = dist / "openbf-linux-x64.tar.gz"
            with tarfile.open(arc, "w:gz") as tf:
                ti = tarfile.TarInfo(name="OpenBF/OpenBF")
                ti.size = 1
                ti.mode = 0o755
                tf.addfile(ti, io.BytesIO(b"x"))
                link = tarfile.TarInfo(name="OpenBF/bin/python/bin/python")
                link.type = tarfile.SYMTYPE
                link.linkname = "python3"
                tf.addfile(link)
            (dist / "openbf-linux-x64-OpenBF").write_bytes(b"x")
            with self.assertRaises(SystemExit):
                release_manifest.build(
                    dist, "v0.2.0", "sprucey149/openbf", allow_no_ffmpeg=True
                )


    def test_signed_macos_bundle_seal_gets_its_own_url(self) -> None:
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
            dist = tmp / "dist"
            dist.mkdir()
            launcher, engine, bake, licenses = _make_fake_binaries(tmp)
            py_tar, py_sha = _make_fake_python_tar(tmp / "py.tar.gz", platform_id="macos-arm64")
            with mock.patch.object(release_stage.subprocess, "run", side_effect=fake_codesign):
                release_stage.stage_release(
                    platform_id="macos-arm64",
                    launcher_bin=launcher,
                    engine_bin=engine,
                    bake_bin=bake,
                    python_archive=py_tar,
                    python_sha256=py_sha,
                    licenses_file=licenses,
                    out_archive=dist / "openbf-macos-arm64.tar.gz",
                    delta_dir=dist,
                    ad_hoc_sign=True,
                )
            manifest = release_manifest.build(dist, "v0.2.0", "sprucey149/openbf", allow_no_ffmpeg=True)
            entries = {e["rel_path"]: e for e in manifest["platforms"]["macos-arm64"]}
            seal = entries["OpenBF.app/Contents/_CodeSignature/CodeResources"]
            self.assertEqual(
                seal["url"],
                "https://github.com/sprucey149/openbf/releases/download/v0.2.0/openbf-macos-arm64-CodeResources",
            )
            # Every changed file in a typical code release now has a url, so the
            # launcher's delta path (install.rs: any url-less change -> full archive)
            # can run. THIRD_PARTY_LICENSES.txt lists our crate versions, so it
            # has its own url too; the other licence files stay url-less.
            url_less = sorted(r for r, e in entries.items() if "url" not in e)
            self.assertNotIn("OpenBF.app/Contents/_CodeSignature/CodeResources", url_less)
            self.assertNotIn("OpenBF.app/Contents/Resources/THIRD_PARTY_LICENSES.txt", url_less)

            # The seal is in the archive but its asset was not uploaded: refuse.
            (dist / "openbf-macos-arm64-CodeResources").unlink()
            with self.assertRaises(SystemExit):
                release_manifest.build(dist, "v0.2.0", "sprucey149/openbf", allow_no_ffmpeg=True)


if __name__ == "__main__":
    unittest.main()
