#!/usr/bin/env python3
"""Build and check the small LGPL FFmpeg that releases bundle as bin/ffmpeg.

Players never install FFmpeg: the launcher's setup bake finds this copy beside
the engine. It holds only what the bake asks of it (see COMPONENTS) and links
libvorbis and libogg (BSD) statically. Nothing GPL, version 3 or nonfree is
enabled, so the binary is LGPL 2.1 or later.

Commands:
  fetch  --dest DIR
      Download the pinned source tarballs into DIR and verify their SHA-256.
      A tarball already in DIR with the right hash is kept.
  build  --platform {linux-x64,windows-x64,macos-arm64} --sources DIR --work DIR --out DIR
      Build from the verified tarballs. windows-x64 cross-compiles with
      x86_64-w64-mingw32 (run it on Linux). Writes OUT/ffmpeg(.exe),
      OUT/FFMPEG_LICENSE.LGPL and OUT/FFMPEG_NOTICE.txt.
  check  --binary PATH
      Run the binary: LGPL licence, no GPL/nonfree/version3 switches, every
      component the bake uses present, a real encode of each kind and a
      real MPEG-PS movie decode.
  notice --out FILE
      Write the notice alone (versions, source links and hashes, build line).

Every failure exits non-zero with a message naming what was wrong.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Pinned sources. The FFmpeg tarball's hash was checked against its release
# signature (FFmpeg release signing key FCF9 86EA 15E6 E293 A564 4F10 B432 2F04
# D676 58D8); the Xiph hashes match downloads.xiph.org's SHA256SUMS.
SOURCES = {
    "ffmpeg": {
        "version": "8.1.4",
        "url": "https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz",
        "sha256": "8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac",
        "license_file": "COPYING.LGPLv2.1",
        "license": "LGPL-2.1-or-later",
    },
    "libogg": {
        "version": "1.3.6",
        "url": "https://downloads.xiph.org/releases/ogg/libogg-1.3.6.tar.xz",
        "sha256": "5c8253428e181840cd20d41f3ca16557a9cc04bad4a3d04cce84808677fa1061",
        "license_file": "COPYING",
        "license": "BSD-3-Clause",
    },
    "libvorbis": {
        "version": "1.3.7",
        "url": "https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz",
        "sha256": "b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b",
        "license_file": "COPYING",
        "license": "BSD-3-Clause",
    },
}

PLATFORMS = ("linux-x64", "windows-x64", "macos-arm64")
MINGW_HOST = "x86_64-w64-mingw32"

# What the bake and the launcher ask FFmpeg to do, by caller:
#   bake ogg.rs / global_sound.rs: s16le pipe -> libvorbis -> ogg
#   bake beep.rs: wav file -> libvorbis -> ogg file
#   bake music_restore.rs: s16le pipe -> flac file
#   bake shell.rs: a Bink, MPEG-PS or XMV movie -> scale -> mjpeg
#     image2pipe, and the Bink/XMV sound -> 48 kHz stereo s16le
#   launcher pipeline/audio_restore.rs: s16le pipe -> highpass, bass, equalizer,
#     volume, alimiter, apad, afftdn, atrim -> s16le or f32le pipe
COMPONENTS = {
    # "-" on the command line opens the fd protocol; pipe:N opens pipe.
    "protocol": ["fd", "file", "pipe"],
    # mpegps leaves its video stream's codec to probing, and that probe is the
    # raw mpegvideo demuxer's: without it a PS2 movie has no decoder.
    "demuxer": ["bink", "mpegps", "mpegvideo", "pcm_s16le", "wav", "xmv"],
    "decoder": [
        "adpcm_ima_xbox",
        "bink",
        "binkaudio_dct",
        "binkaudio_rdft",
        "mpeg1video",
        "mpeg2video",
        "pcm_f32le",
        "pcm_s16le",
        "wmav2",
        "wmv2",
    ],
    "encoder": ["flac", "libvorbis", "mjpeg", "pcm_f32le", "pcm_s16le"],
    # Raw PCM formats are named pcm_* here and s16le/f32le on the command line.
    "muxer": ["flac", "image2pipe", "ogg", "pcm_f32le", "pcm_s16le"],
    "parser": ["mpegvideo"],
    "filter": [
        "abuffer",
        "abuffersink",
        "afftdn",
        "aformat",
        "alimiter",
        "anull",
        "apad",
        "aresample",
        "atrim",
        "bass",
        "buffer",
        "buffersink",
        "equalizer",
        "format",
        "highpass",
        "null",
        "scale",
        "volume",
    ],
}

# Names as `ffmpeg -encoders` and friends print them, for check.
LISTED = {
    "encoders": ["libvorbis", "flac", "mjpeg", "pcm_s16le", "pcm_f32le"],
    "decoders": [
        "binkvideo",
        "binkaudio_dct",
        "binkaudio_rdft",
        "mpeg2video",
        "wmv2",
        "wmav2",
        "adpcm_ima_xbox",
        "pcm_s16le",
    ],
    "muxers": ["ogg", "flac", "image2pipe", "s16le", "f32le"],
    "demuxers": ["bink", "mpeg", "mpegvideo", "xmv", "wav", "s16le"],
    "filters": [
        "afftdn",
        "alimiter",
        "apad",
        "aresample",
        "atrim",
        "bass",
        "equalizer",
        "highpass",
        "scale",
        "volume",
    ],
}

# The oldest macOS the bundled ffmpeg runs on: the Rust binaries' default for
# aarch64-apple-darwin. Without it clang targets the build machine's own macOS.
MACOS_MIN = "11.0"

# A tiny MPEG-PS movie (8 frames, 32x32 test pattern, MPEG-2 video, made with
# FFmpeg's own encoder; zlib then base64) for check's movie decode run. It
# reaches the codec probe that a PS2 movie needs, which a listing cannot show.
MPEG_PS_FIXTURE_FRAMES = 8
MPEG_PS_FIXTURE = (
    "eNpjYGDc5cLAwsDC2JZ2/gcDA+NuBs7DxukMiv8fPHgG5D5gXdxwkM+Qgbl6oyADc/xEgYRn/4HCm5kYFIT//38gAWRvFeli"
    "YGQAAsYdDBwMDgwgDv9/kFlb+/9/dmwAMhiDPxzgc0hqEjjze9r9J3x37mnGeMcqCDO8aIm4uLBV7MzhwEk2dfsmMAtJJoQw"
    "Gwh/+eSYkCiZOyHcy9j+zfOP9b+fMkgxTGFxiX51QJ9p4QqHI2JTclj2H+5PNOZVU5gxQViVfwffT/7JYUsaW1JEZzxz+if+"
    "928KG4O14jSTjMzUzQZXvmx8/H8dQxHjxMSOg0vzJhzRtOEsmfNot5xt2AReBi8mJd0PGw4JOlirCZxsfe6YcXvO4uvza36v"
    "Lwvfr86wp0Wiz1ykpYZl2+F2zokmpoodjEwCtxljnA+uOhep/a79eUt5oh3Qi0zBX1mMJkkwzmDbablf7cuMwvqlss7f7/3k"
    "YGtQZRQU+5og3mCj+OXJu8C983c1uFw7JMDmuMSERWUp97OGrrcMR5idxNUYpzQcVzyjWuhVLpripLNA4INswpUHGhNkGae7"
    "c9ZJz003anp/oyGDKUBQML+J4cUWYS61afNOaDIHX7+d+/9V5PWLDXoMZ4yVFyTWv0k7IvVIgvmSIMfWR5d33pUWrNtjINGQ"
    "xers7Om4wMDT8OzTd5Y5h9Yt4DmlnyBblGTJyxDA9ieLz4/3zaNpCwvAEXj9/29QxG1tlIfGYFAjA3uPQsD2G++/MFjKnTvm"
    "cIVBTfPKzQeMvycklP//eJWpIZ+Bn5/f0se2ljlBQSeA/faB6/8/sN39wL2pF2QAU1BjA/sShz/lsTmHG6f/f2BSI8OSYxMQ"
    "eUhyvly2bICFQQPXyeu/HyyQ7Gpgb76W48bwyqaA4WMPf/IesHvi///eAXaPoDDUPT8Y+BYwbo0AB/3PhCxggsutj7Bj4AEr"
    "n49PedAftvX/96+RZ2DDl5KZGMAm9Y+mZNSU/K1BkSGHNSBO97D1ru3v/J2Fn/EwnDDhetAyZZn9B8bWewx/mJ0EeBtOMP47"
    "l6jdFbxj9ZSZhxn8GGq7eY+oNLzgedcn9Mfc6lzaDbu/EyAG/lDg63Y0WJSZ+aZpgqlt7bb7/5bOrb4gwBDn45GurWD6WbK1"
    "4dsLYQe5CQ3L43T13l7cwHD+fc0PUUZOnllSXmoNhxvdzZcXnk47vD6AOUS4gPE7D8+TK4w+vo8LTx7c2wxLz/IYCaKGgT2A"
    "4dY0sIfrPz14wGAASzzxeNX+Od7Ap5Dy//fPggIGCUgaomV2iWHcEMIz/z9DMcPObAuHP5VrSp0OtjCE+c0DpmFZ4QM1IsfY"
    "N94DatjHZPJ/FIwCEgEAgwF20A=="
)

# Configure switches that would make the binary GPL, LGPLv3 or nonfree.
FORBIDDEN_SWITCHES = ("--enable-gpl", "--enable-version3", "--enable-nonfree")


def die(msg: str) -> "None":
    print(f"build_ffmpeg: error: {msg}", file=sys.stderr)
    raise SystemExit(1)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def tarball_name(name: str) -> str:
    return SOURCES[name]["url"].rsplit("/", 1)[1]


def verify_tarball(path: Path, name: str) -> None:
    want = SOURCES[name]["sha256"]
    got = sha256_file(path)
    if got != want:
        die(f"{path.name}: sha256 {got} does not match the pin {want}")


def fetch(dest: Path) -> list[Path]:
    dest.mkdir(parents=True, exist_ok=True)
    out = []
    for name, src in SOURCES.items():
        path = dest / tarball_name(name)
        if path.is_file() and sha256_file(path) == src["sha256"]:
            print(f"{path.name}: present, sha256 ok")
            out.append(path)
            continue
        tmp = path.with_suffix(path.suffix + ".part")
        print(f"fetching {src['url']}")
        with urllib.request.urlopen(src["url"], timeout=120) as r, tmp.open("wb") as f:
            shutil.copyfileobj(r, f)
        verify_tarball(tmp, name)
        tmp.replace(path)
        print(f"{path.name}: sha256 ok")
        out.append(path)
    return out


def extract(tarball: Path, into: Path) -> Path:
    into.mkdir(parents=True, exist_ok=True)
    with tarfile.open(tarball, "r:xz") as tf:
        for m in tf.getmembers():
            p = Path(m.name)
            if p.is_absolute() or ".." in p.parts or not (m.isfile() or m.isdir() or m.issym()):
                die(f"{tarball.name}: refusing archive member {m.name}")
            if m.issym() and (Path(m.linkname).is_absolute() or ".." in Path(m.linkname).parts):
                die(f"{tarball.name}: refusing link {m.name} -> {m.linkname}")
        if hasattr(tarfile, "data_filter"):
            tf.extractall(into, filter="data")
        else:
            tf.extractall(into)
    top = into / tarball.name[: -len(".tar.xz")]
    if not top.is_dir():
        die(f"{tarball.name}: expected folder {top.name}")
    return top


def configure_args(platform_id: str, prefix: Path) -> list[str]:
    """FFmpeg's configure line for `platform_id` (prefix holds libogg/libvorbis)."""
    if platform_id not in PLATFORMS:
        die(f"unknown platform {platform_id}")
    args = [
        f"--prefix={prefix}",
        "--disable-everything",
        "--disable-autodetect",
        "--disable-network",
        "--disable-doc",
        "--disable-debug",
        "--disable-ffplay",
        "--disable-ffprobe",
        "--disable-shared",
        "--enable-static",
        # Plain C on every platform: no assembler needed to build, and every
        # platform runs the same arithmetic.
        "--disable-asm",
        "--enable-ffmpeg",
        "--enable-avcodec",
        "--enable-avformat",
        "--enable-avfilter",
        "--enable-swresample",
        "--enable-swscale",
        "--enable-libvorbis",
        "--pkg-config-flags=--static",
    ]
    cflags = [f"-I{prefix / 'include'}"]
    ldflags = [f"-L{prefix / 'lib'}"]
    if platform_id == "windows-x64":
        args += [
            "--target-os=mingw32",
            "--arch=x86_64",
            f"--cross-prefix={MINGW_HOST}-",
            "--pkg-config=pkg-config",
            "--enable-w32threads",
        ]
        # No libgcc or winpthread DLLs beside the exe.
        ldflags.append("-static")
    else:
        args.append("--enable-pthreads")
    if platform_id == "macos-arm64":
        args += ["--cc=clang", "--arch=arm64"]
        cflags.append(f"-mmacosx-version-min={MACOS_MIN}")
        ldflags.append(f"-mmacosx-version-min={MACOS_MIN}")
    args.append("--extra-cflags=" + " ".join(cflags))
    args.append("--extra-ldflags=" + " ".join(ldflags))
    for kind, names in COMPONENTS.items():
        args.append(f"--enable-{kind}=" + ",".join(names))
    for bad in FORBIDDEN_SWITCHES:
        if bad in args:
            die(f"configure line has {bad}")
    return args


def run(cmd: list[str], cwd: Path, env: dict) -> None:
    print("+ " + " ".join(cmd), flush=True)
    res = subprocess.run(cmd, cwd=cwd, env=env)
    if res.returncode != 0:
        die(f"{cmd[0]} failed ({res.returncode}) in {cwd}")


def build(platform_id: str, sources: Path, work: Path, out: Path, jobs: int) -> Path:
    if platform_id == "windows-x64" and shutil.which(f"{MINGW_HOST}-gcc") is None:
        die(f"{MINGW_HOST}-gcc not found (install mingw-w64 to cross-build windows-x64)")
    if shutil.which("pkg-config") is None:
        die("pkg-config not found")
    if shutil.which("make") is None:
        die("make not found")
    for name in SOURCES:
        verify_tarball(sources / tarball_name(name), name)

    if work.exists():
        shutil.rmtree(work)
    src_root = work / "src"
    prefix = work / "prefix"
    trees = {name: extract(sources / tarball_name(name), src_root) for name in SOURCES}

    env = dict(os.environ)
    env["PKG_CONFIG_PATH"] = str(prefix / "lib" / "pkgconfig")
    env["PKG_CONFIG_LIBDIR"] = str(prefix / "lib" / "pkgconfig")
    env.pop("PKG_CONFIG_SYSROOT_DIR", None)
    host = []
    if platform_id == "windows-x64":
        host = [f"--host={MINGW_HOST}"]
    elif platform_id == "macos-arm64":
        env["CC"] = "clang"
        # libogg, libvorbis and FFmpeg all target MACOS_MIN, not this machine.
        env["MACOSX_DEPLOYMENT_TARGET"] = MACOS_MIN
        min_flag = f"-mmacosx-version-min={MACOS_MIN}"
        env["CFLAGS"] = (env.get("CFLAGS", "") + " " + min_flag).strip()
        env["LDFLAGS"] = (env.get("LDFLAGS", "") + " " + min_flag).strip()

    if platform_id == "macos-arm64":
        # libvorbis 1.3.7's configure adds a PowerPC-era linker flag that the
        # Apple Silicon linker rejects.
        cfg = trees["libvorbis"] / "configure"
        cfg.write_text(cfg.read_text(encoding="utf-8").replace(" -force_cpusubtype_ALL", ""), encoding="utf-8")

    make = ["make", f"-j{jobs}"]
    run(["./configure", f"--prefix={prefix}", "--disable-shared", "--enable-static", *host], trees["libogg"], env)
    run(make, trees["libogg"], env)
    run(["make", "install"], trees["libogg"], env)

    run(
        [
            "./configure",
            f"--prefix={prefix}",
            "--disable-shared",
            "--enable-static",
            "--disable-oggtest",
            "--disable-docs",
            "--disable-examples",
            f"--with-ogg={prefix}",
            *host,
        ],
        trees["libvorbis"],
        env,
    )
    run(make, trees["libvorbis"], env)
    run(["make", "install"], trees["libvorbis"], env)

    args = configure_args(platform_id, prefix)
    run(["./configure", *args], trees["ffmpeg"], env)
    run(make, trees["ffmpeg"], env)

    exe = "ffmpeg.exe" if platform_id == "windows-x64" else "ffmpeg"
    built = trees["ffmpeg"] / exe
    if not built.is_file():
        die(f"build produced no {exe}")
    out.mkdir(parents=True, exist_ok=True)
    dst = out / exe
    shutil.copy2(built, dst)
    dst.chmod(0o755)
    shutil.copyfile(trees["ffmpeg"] / SOURCES["ffmpeg"]["license_file"], out / "FFMPEG_LICENSE.LGPL")
    licences = {name: (trees[name] / SOURCES[name]["license_file"]).read_text(encoding="utf-8") for name in SOURCES if name != "ffmpeg"}
    # The notice shows the configure line without this machine's build folder.
    public = [a.replace(str(prefix), "<prefix>") for a in args]
    (out / "FFMPEG_NOTICE.txt").write_text(notice_text(platform_id, public, licences), encoding="utf-8")
    print(f"wrote {dst} ({dst.stat().st_size} bytes, sha256 {sha256_file(dst)})")
    return dst


def notice_text(platform_id: str | None, args: list[str] | None, licences: dict[str, str] | None) -> str:
    lines = [
        "FFmpeg (bin/ffmpeg)",
        "===================",
        "",
        "OpenBF bundles a build of FFmpeg, used only while setting up the game, to",
        "encode and convert its sound and movies. FFmpeg is free software licensed",
        "under the GNU Lesser General Public License version 2.1 or later; the full",
        "text is in FFMPEG_LICENSE.LGPL beside this file. This build enables no GPL,",
        "version 3 or nonfree parts. FFmpeg itself is not modified: it is built",
        "from the unchanged source release below. The macOS build drops one",
        "linker flag (-force_cpusubtype_ALL) from libvorbis's configure script,",
        "as scripts/build_ffmpeg.py does; libogg and libvorbis are otherwise",
        "unchanged.",
        "",
        "Corresponding source (exact tarballs, SHA-256):",
    ]
    for name, src in SOURCES.items():
        lines.append(f"  {name} {src['version']} ({src['license']})")
        lines.append(f"    {src['url']}")
        lines.append(f"    sha256 {src['sha256']}")
    lines += [
        "",
        "The same three tarballs are attached to every OpenBF release on GitHub.",
        "The build recipe is scripts/build_ffmpeg.py in the OpenBF source:",
        "  https://github.com/sprucey149/openbf",
        "You may rebuild FFmpeg from that source, with or without changes, and use",
        "your build in place of bin/ffmpeg (or point OPENBF_FFMPEG at it).",
    ]
    if platform_id is not None and args is not None:
        lines += ["", f"Configure line ({platform_id}):", "  ./configure " + " ".join(args)]
    if licences:
        for name, text in licences.items():
            lines += ["", f"{name} {SOURCES[name]['version']} licence", "-" * 40, text.rstrip()]
    return "\n".join(lines) + "\n"


def _ffmpeg(binary: Path, *args: str, stdin: bytes | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(binary), "-hide_banner", "-nostdin", *args] if stdin is None else [str(binary), "-hide_banner", *args],
        input=stdin,
        capture_output=True,
        timeout=120,
    )


def _listed(binary: Path, what: str) -> set[str]:
    res = _ffmpeg(binary, f"-{what}")
    if res.returncode != 0:
        die(f"{binary} -{what} failed: {res.stderr.decode(errors='replace').strip()}")
    names = set()
    for line in res.stdout.decode(errors="replace").splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[0] != "------":
            names.add(parts[1])
            # Muxer and demuxer rows list several names: "D  mpeg  MPEG-PS".
            names.update(parts[1].split(","))
    return names


def check(binary: Path) -> None:
    if not binary.is_file():
        die(f"{binary} not found")
    res = _ffmpeg(binary, "-L")
    text = res.stdout.decode(errors="replace")
    if res.returncode != 0 or "GNU Lesser General Public" not in text or "version 2.1" not in text:
        die(f"{binary} -L does not report LGPL 2.1 or later:\n{text[:400]}")
    res = _ffmpeg(binary, "-buildconf")
    conf = res.stdout.decode(errors="replace")
    if res.returncode != 0:
        die(f"{binary} -buildconf failed")
    for bad in FORBIDDEN_SWITCHES:
        if bad in conf:
            die(f"{binary} was configured with {bad}")
    missing = []
    for what, names in LISTED.items():
        have = _listed(binary, what)
        missing += [f"{what[:-1]} {n}" for n in names if n not in have]
    if missing:
        die(f"{binary} lacks: {', '.join(missing)}")

    # One real run of each kind the bake does, on a generated tone.
    rate = 22050
    import math

    tone = b"".join(
        int(8000 * math.sin(2 * math.pi * 440 * i / rate)).to_bytes(2, "little", signed=True) for i in range(rate)
    )
    stereo = b"".join(tone[i : i + 2] * 2 for i in range(0, len(tone), 2))
    runs = [
        ("vorbis", ["-loglevel", "error", "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", "-", "-c:a", "libvorbis", "-qscale:a", "3", "-f", "ogg", "-"], tone, b"OggS"),
        ("flac", ["-loglevel", "error", "-f", "s16le", "-ar", str(rate), "-ac", "2", "-i", "pipe:0", "-map_metadata", "-1", "-fflags", "+bitexact", "-c:a", "flac", "-compression_level", "3", "-f", "flac", "pipe:1"], stereo, b"fLaC"),
        (
            "restore filters",
            ["-loglevel", "error", "-filter_threads", "1", "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", "pipe:0", "-af",
             "highpass=f=60,bass=f=120:g=1,equalizer=f=3000:t=q:w=1.1:g=1,volume=-0.25dB,alimiter=limit=0.99996:level=0:latency=1",
             "-f", "s16le", "pipe:1"],
            tone,
            None,
        ),
        (
            "denoise",
            ["-loglevel", "error", "-filter_threads", "1", "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", "pipe:0", "-af",
             "apad=pad_len=550,afftdn=nr=6:nf=-50.00:gs=5,atrim=start_sample=550", "-f", "f32le", "pipe:1"],
            tone,
            None,
        ),
        ("resample", ["-loglevel", "error", "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", "pipe:0", "-ac", "2", "-ar", "48000", "-f", "s16le", "pipe:1"], tone, None),
    ]
    for label, args, data, magic in runs:
        res = _ffmpeg(binary, *args, stdin=data)
        if res.returncode != 0 or not res.stdout:
            die(f"{label} run failed ({res.returncode}): {res.stderr.decode(errors='replace').strip()}")
        if magic is not None and not res.stdout.startswith(magic):
            die(f"{label} run wrote no {magic!r} stream")
    with tempfile.TemporaryDirectory(prefix="openbf_ffmpeg_check_") as tmp:
        wav = Path(tmp) / "beep.wav"
        ogg = Path(tmp) / "beep.ogg"
        hdr = b"RIFF" + (36 + len(tone)).to_bytes(4, "little") + b"WAVEfmt " + (16).to_bytes(4, "little")
        hdr += (1).to_bytes(2, "little") + (1).to_bytes(2, "little") + rate.to_bytes(4, "little")
        hdr += (rate * 2).to_bytes(4, "little") + (2).to_bytes(2, "little") + (16).to_bytes(2, "little")
        hdr += b"data" + len(tone).to_bytes(4, "little")
        wav.write_bytes(hdr + tone)
        res = _ffmpeg(binary, "-y", "-loglevel", "error", "-i", str(wav), "-c:a", "libvorbis", "-qscale:a", "6", str(ogg))
        if res.returncode != 0 or not ogg.is_file() or not ogg.read_bytes().startswith(b"OggS"):
            die(f"wav to ogg run failed: {res.stderr.decode(errors='replace').strip()}")

    # A PS2 movie's run, as shell.rs transcode() makes it: MPEG-PS through a
    # pipe to MJPEG images. It needs the probe the listing above cannot see.
    import base64
    import zlib

    movie = zlib.decompress(base64.b64decode("".join(MPEG_PS_FIXTURE)))
    res = _ffmpeg(binary, "-v", "error", "-f", "mpeg", "-i", "pipe:0", "-an", "-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "pipe:1", stdin=movie)
    frames = res.stdout.count(b"\xff\xd8\xff")
    if res.returncode != 0 or frames != MPEG_PS_FIXTURE_FRAMES:
        die(
            f"MPEG-PS movie run failed ({res.returncode}, {frames} of {MPEG_PS_FIXTURE_FRAMES} frames): "
            + res.stderr.decode(errors="replace").strip()
        )
    print(f"{binary}: LGPL, {sum(len(v) for v in LISTED.values())} components present, 6 encode runs and 1 movie decode ok")


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    p_fetch = sub.add_parser("fetch")
    p_fetch.add_argument("--dest", type=Path, required=True)
    p_build = sub.add_parser("build")
    p_build.add_argument("--platform", choices=PLATFORMS, required=True)
    p_build.add_argument("--sources", type=Path, required=True)
    p_build.add_argument("--work", type=Path, required=True)
    p_build.add_argument("--out", type=Path, required=True)
    p_build.add_argument("--jobs", type=int, default=os.cpu_count() or 2)
    p_check = sub.add_parser("check")
    p_check.add_argument("--binary", type=Path, required=True)
    p_notice = sub.add_parser("notice")
    p_notice.add_argument("--out", type=Path, required=True)
    args = p.parse_args(argv)

    if args.cmd == "fetch":
        fetch(args.dest)
    elif args.cmd == "build":
        build(args.platform, args.sources.resolve(), args.work.resolve(), args.out.resolve(), args.jobs)
    elif args.cmd == "check":
        check(args.binary.resolve())
    elif args.cmd == "notice":
        args.out.write_text(notice_text(None, None, None), encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
