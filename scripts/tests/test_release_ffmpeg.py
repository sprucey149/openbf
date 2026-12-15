#!/usr/bin/env python3
"""Unit tests for scripts/build_ffmpeg.py (the bundled LGPL FFmpeg)."""

import hashlib
import re
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_ffmpeg  # noqa: E402
import release_stage  # noqa: E402


class BuildFfmpegTests(unittest.TestCase):
    def test_sources_are_pinned_https_tarballs(self) -> None:
        self.assertEqual(set(build_ffmpeg.SOURCES), {"ffmpeg", "libogg", "libvorbis"})
        for name, src in build_ffmpeg.SOURCES.items():
            self.assertRegex(src["sha256"], r"^[0-9a-f]{64}$", name)
            self.assertTrue(src["url"].startswith("https://"), name)
            self.assertTrue(src["url"].endswith(f"-{src['version']}.tar.xz"), name)
        self.assertEqual(build_ffmpeg.SOURCES["ffmpeg"]["license"], "LGPL-2.1-or-later")

    def test_configure_line_is_lgpl_and_minimal_on_every_platform(self) -> None:
        prefix = Path("/work/prefix")
        for plat in build_ffmpeg.PLATFORMS:
            with self.subTest(plat=plat):
                args = build_ffmpeg.configure_args(plat, prefix)
                for bad in ("--enable-gpl", "--enable-version3", "--enable-nonfree"):
                    self.assertNotIn(bad, args)
                self.assertNotIn("--enable-gpl", " ".join(args))
                self.assertIn("--disable-everything", args)
                self.assertIn("--disable-autodetect", args)
                self.assertIn("--disable-network", args)
                self.assertIn("--enable-libvorbis", args)
                self.assertIn("--enable-encoder=flac,libvorbis,mjpeg,pcm_f32le,pcm_s16le", args)
                # The CLI needs a thread library; autodetect is off.
                threads = "--enable-w32threads" if plat == "windows-x64" else "--enable-pthreads"
                self.assertIn(threads, args)
        win = build_ffmpeg.configure_args("windows-x64", prefix)
        self.assertIn("--cross-prefix=x86_64-w64-mingw32-", win)
        self.assertTrue(any(a.startswith("--extra-ldflags=") and "-static" in a for a in win))

    def test_components_cover_every_codec_the_bake_names(self) -> None:
        # Codecs and formats named in the bake and launcher FFmpeg command lines.
        sources = [
            ROOT / "engine/crates/bake/src/ogg.rs",
            ROOT / "engine/crates/bake/src/beep.rs",
            ROOT / "engine/crates/bake/src/music_restore.rs",
            ROOT / "engine/crates/bake/src/shell.rs",
            ROOT / "engine/crates/launcher/src/pipeline/audio_restore.rs",
        ]
        text = "\n".join(p.read_text(encoding="utf-8") for p in sources)
        codecs = set(re.findall(r'"-c:[av]",\s*"([a-z0-9_]+)"', text))
        # FLAC moved to the Rust encoder; pack.py still asks the bundled build for it.
        self.assertTrue({"libvorbis", "mjpeg"} <= codecs, codecs)
        for c in codecs:
            self.assertIn(c, build_ffmpeg.COMPONENTS["encoder"])
        formats = set(re.findall(r'"-f",\s*"([a-z0-9_]+)"', text))
        # The command line says s16le/f32le; configure calls those pcm_s16le/pcm_f32le.
        raw = {"s16le": "pcm_s16le", "f32le": "pcm_f32le"}
        for f in formats:
            name = raw.get(f, f)
            self.assertTrue(
                name in build_ffmpeg.COMPONENTS["muxer"] or name in build_ffmpeg.COMPONENTS["demuxer"],
                f"format {f} not built",
            )
        for f in ("s16le", "f32le"):
            self.assertIn(raw[f], build_ffmpeg.COMPONENTS["muxer"])
        # shell.rs picks the movie demuxer by header.
        for f in ("bink", "xmv", "mpeg"):
            self.assertIn(f'"{f}"', text)
        self.assertIn("mpegps", build_ffmpeg.COMPONENTS["demuxer"])
        # mpegps finds a PS2 movie's video codec by probing with mpegvideo.
        self.assertIn("mpegvideo", build_ffmpeg.COMPONENTS["demuxer"])
        self.assertIn("mpegvideo", build_ffmpeg.LISTED["demuxers"])
        for f in re.findall(r"\b(highpass|bass|equalizer|volume|alimiter|apad|afftdn|atrim)=", text):
            self.assertIn(f, build_ffmpeg.COMPONENTS["filter"])

    def test_macos_build_targets_the_oldest_supported_macos(self) -> None:
        self.assertEqual(build_ffmpeg.MACOS_MIN, "11.0")
        args = build_ffmpeg.configure_args("macos-arm64", Path("/work/prefix"))
        flag = "-mmacosx-version-min=11.0"
        for key in ("--extra-cflags=", "--extra-ldflags="):
            line = [a for a in args if a.startswith(key)]
            self.assertEqual(len(line), 1, key)
            self.assertIn(flag, line[0])
        for plat in ("linux-x64", "windows-x64"):
            self.assertNotIn(flag, " ".join(build_ffmpeg.configure_args(plat, Path("/work/prefix"))))

    def test_workflow_checks_macos_ffmpeg_links_and_minos(self) -> None:
        wf = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        # otool runs on its own line, so its failure fails the step under set -e.
        self.assertIn('libs="$(otool -L ffmpeg_out/ffmpeg)"', wf)
        self.assertNotIn("if otool", wf)
        self.assertIn('loads="$(otool -l ffmpeg_out/ffmpeg)"', wf)
        self.assertIn('"$minos" != "11.0"', wf)

    def test_movie_fixture_is_an_mpeg_ps_stream(self) -> None:
        import base64
        import zlib

        movie = zlib.decompress(base64.b64decode("".join(build_ffmpeg.MPEG_PS_FIXTURE)))
        # An MPEG-PS pack header, then a sequence header inside the video PES.
        self.assertEqual(movie[:4], b"\x00\x00\x01\xba")
        self.assertIn(b"\x00\x00\x01\xe0", movie)
        self.assertIn(b"\x00\x00\x01\xb3", movie)
        self.assertLess(len(movie), 4096)

    def test_notice_carries_source_links_the_stager_requires(self) -> None:
        text = build_ffmpeg.notice_text("linux-x64", ["--disable-everything"], {"libogg": "BSD text"})
        self.assertIn(release_stage.FFMPEG_SOURCE_MARKER, text)
        for src in build_ffmpeg.SOURCES.values():
            self.assertIn(src["url"], text)
            self.assertIn(src["sha256"], text)
        self.assertIn("scripts/build_ffmpeg.py", text)
        self.assertIn("BSD text", text)

    def test_tarball_hash_mismatch_fails_loudly(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / build_ffmpeg.tarball_name("libogg")
            bad.write_bytes(b"not the tarball")
            with self.assertRaises(SystemExit):
                build_ffmpeg.verify_tarball(bad, "libogg")
            good_sha = hashlib.sha256(b"not the tarball").hexdigest()
            self.assertNotEqual(good_sha, build_ffmpeg.SOURCES["libogg"]["sha256"])

    def test_build_refuses_tampered_sources_before_compiling(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "src"
            src.mkdir()
            for name in build_ffmpeg.SOURCES:
                (src / build_ffmpeg.tarball_name(name)).write_bytes(b"x")
            with self.assertRaises(SystemExit):
                build_ffmpeg.build("linux-x64", src, Path(tmp) / "work", Path(tmp) / "out", 1)
            self.assertFalse((Path(tmp) / "work").exists())


if __name__ == "__main__":
    unittest.main()
