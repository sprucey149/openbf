//! Tests of release ffmpeg. Ported from scripts/tests/test_release_ffmpeg.py;
//! its workflow check is in tests/release_workflow.rs.

use super::ffmpeg::*;
use super::ffmpeg_check::{
    count_nonoverlapping, movie_fixture, parse_listing, LISTED, MPEG_PS_FIXTURE_FRAMES,
};
use super::smoke::FFMPEG_SOURCE_MARKER;
use crate::util::repo_root;
use regex::Regex;
use std::path::Path;

fn listed(kind: &str) -> &'static [&'static str] {
    LISTED.iter().find(|(k, _)| *k == kind).unwrap().1
}

#[test]
fn sources_are_pinned_https_tarballs() {
    let names: Vec<&str> = SOURCES.iter().map(|s| s.name).collect();
    assert_eq!(names, ["ffmpeg", "libogg", "libvorbis"]);
    let hex = Regex::new("^[0-9a-f]{64}$").unwrap();
    for s in &SOURCES {
        assert!(hex.is_match(s.sha256), "{}", s.name);
        assert!(s.url.starts_with("https://"), "{}", s.name);
        assert!(
            s.url.ends_with(&format!("-{}.tar.xz", s.version)),
            "{}",
            s.name
        );
    }
    assert_eq!(source("ffmpeg").license, "LGPL-2.1-or-later");
}

#[test]
fn configure_line_is_lgpl_and_minimal_on_every_platform() {
    let prefix = Path::new("/work/prefix");
    for plat in PLATFORMS {
        let args = configure_args(plat, prefix).unwrap();
        for bad in FORBIDDEN_SWITCHES {
            assert!(!args.iter().any(|a| a == bad), "{plat} {bad}");
        }
        assert!(!args.join(" ").contains("--enable-gpl"));
        for want in [
            "--disable-everything",
            "--disable-autodetect",
            "--disable-network",
            "--enable-libvorbis",
            "--enable-encoder=flac,libvorbis,mjpeg,pcm_f32le,pcm_s16le",
        ] {
            assert!(args.iter().any(|a| a == want), "{plat} {want}");
        }
        // The CLI needs a thread library; autodetect is off.
        let threads = if plat == "windows-x64" {
            "--enable-w32threads"
        } else {
            "--enable-pthreads"
        };
        assert!(args.iter().any(|a| a == threads));
    }
    let win = configure_args("windows-x64", prefix).unwrap();
    assert!(win
        .iter()
        .any(|a| a == "--cross-prefix=x86_64-w64-mingw32-"));
    assert!(win
        .iter()
        .any(|a| a.starts_with("--extra-ldflags=") && a.contains("-static")));
    assert!(configure_args("bsd-x64", prefix).is_err());
}

#[test]
fn configure_line_is_the_python_one() {
    // build_ffmpeg.configure_args("linux-x64", Path("/work/prefix")), joined
    // with spaces (scripts/build_ffmpeg.py at a14fb547b).
    let want = "--prefix=/work/prefix --disable-everything --disable-autodetect --disable-network \
--disable-doc --disable-debug --disable-ffplay --disable-ffprobe --disable-shared --enable-static \
--disable-asm --enable-ffmpeg --enable-avcodec --enable-avformat --enable-avfilter --enable-swresample \
--enable-swscale --enable-libvorbis --pkg-config-flags=--static --enable-pthreads \
--extra-cflags=-I/work/prefix/include --extra-ldflags=-L/work/prefix/lib \
--enable-protocol=fd,file,pipe --enable-demuxer=bink,mpegps,mpegvideo,pcm_s16le,wav,xmv \
--enable-decoder=adpcm_ima_xbox,bink,binkaudio_dct,binkaudio_rdft,mpeg1video,mpeg2video,pcm_f32le,pcm_s16le,wmav2,wmv2 \
--enable-encoder=flac,libvorbis,mjpeg,pcm_f32le,pcm_s16le \
--enable-muxer=flac,image2pipe,ogg,pcm_f32le,pcm_s16le --enable-parser=mpegvideo \
--enable-filter=abuffer,abuffersink,afftdn,aformat,alimiter,anull,apad,aresample,atrim,bass,buffer,buffersink,equalizer,format,highpass,null,scale,volume";
    let got = configure_args("linux-x64", Path::new("/work/prefix")).unwrap();
    assert_eq!(got.join(" "), want);
}

#[test]
fn components_cover_every_codec_the_bake_names() {
    let sources = [
        "engine/crates/bake/src/ogg.rs",
        "engine/crates/bake/src/beep.rs",
        "engine/crates/bake/src/music_restore.rs",
        "engine/crates/bake/src/shell.rs",
        "engine/crates/launcher/src/pipeline/audio_restore.rs",
    ];
    let text: Vec<String> = sources
        .iter()
        .map(|p| std::fs::read_to_string(repo_root().join(p)).unwrap())
        .collect();
    let text = text.join("\n");
    let codec_re = Regex::new(r#""-c:[av]",\s*"([a-z0-9_]+)""#).unwrap();
    let codecs: std::collections::BTreeSet<&str> = codec_re
        .captures_iter(&text)
        .map(|c| c.get(1).unwrap().as_str())
        .collect();
    // FLAC moved to the Rust encoder.
    assert!(
        codecs.contains("libvorbis") && codecs.contains("mjpeg"),
        "{codecs:?}"
    );
    for c in &codecs {
        assert!(components("encoder").contains(c), "{c}");
    }
    let fmt_re = Regex::new(r#""-f",\s*"([a-z0-9_]+)""#).unwrap();
    // The command line says s16le/f32le; configure calls them pcm_*.
    let raw = |f: &str| match f {
        "s16le" => "pcm_s16le".to_string(),
        "f32le" => "pcm_f32le".to_string(),
        f => f.to_string(),
    };
    for c in fmt_re.captures_iter(&text) {
        let name = raw(c.get(1).unwrap().as_str());
        assert!(
            components("muxer").contains(&name.as_str())
                || components("demuxer").contains(&name.as_str()),
            "format {name} not built"
        );
    }
    for f in ["s16le", "f32le"] {
        assert!(components("muxer").contains(&raw(f).as_str()));
    }
    // shell.rs picks the movie demuxer by header.
    for f in ["bink", "xmv", "mpeg"] {
        assert!(text.contains(&format!("\"{f}\"")), "{f}");
    }
    assert!(components("demuxer").contains(&"mpegps"));
    // mpegps finds a PS2 movie's video codec by probing with mpegvideo.
    assert!(components("demuxer").contains(&"mpegvideo"));
    assert!(listed("demuxers").contains(&"mpegvideo"));
    let filt =
        Regex::new(r"\b(highpass|bass|equalizer|volume|alimiter|apad|afftdn|atrim)=").unwrap();
    for c in filt.captures_iter(&text) {
        assert!(components("filter").contains(&c.get(1).unwrap().as_str()));
    }
}

#[test]
fn macos_build_targets_the_oldest_supported_macos() {
    assert_eq!(MACOS_MIN, "11.0");
    let args = configure_args("macos-arm64", Path::new("/work/prefix")).unwrap();
    let flag = "-mmacosx-version-min=11.0";
    for key in ["--extra-cflags=", "--extra-ldflags="] {
        let lines: Vec<&String> = args.iter().filter(|a| a.starts_with(key)).collect();
        assert_eq!(lines.len(), 1, "{key}");
        assert!(lines[0].contains(flag));
    }
    for plat in ["linux-x64", "windows-x64"] {
        let joined = configure_args(plat, Path::new("/work/prefix"))
            .unwrap()
            .join(" ");
        assert!(!joined.contains(flag));
    }
}

#[test]
fn movie_fixture_is_an_mpeg_ps_stream() {
    let movie = movie_fixture();
    // An MPEG-PS pack header, then a sequence header in the video PES.
    assert_eq!(&movie[..4], b"\x00\x00\x01\xba");
    assert!(movie.windows(4).any(|w| w == b"\x00\x00\x01\xe0"));
    assert!(movie.windows(4).any(|w| w == b"\x00\x00\x01\xb3"));
    assert!(movie.len() < 4096);
    assert_eq!(MPEG_PS_FIXTURE_FRAMES, 8);
}

#[test]
fn notice_carries_source_links_the_stager_requires() {
    let args = vec!["--disable-everything".to_string()];
    let text = notice_text(
        Some(("linux-x64", &args)),
        &[("libogg", "BSD text\n\n".into())],
    );
    assert!(text.contains(FFMPEG_SOURCE_MARKER));
    for s in &SOURCES {
        assert!(
            text.contains(s.url) && text.contains(s.sha256),
            "{}",
            s.name
        );
    }
    assert!(text.contains(RECIPE));
    assert!(
        repo_root().join(RECIPE).is_file(),
        "the notice names a real file"
    );
    assert!(text
        .ends_with("libogg 1.3.6 licence\n----------------------------------------\nBSD text\n"));
    assert!(text.contains("Configure line (linux-x64):\n  ./configure --disable-everything\n"));
    assert!(!notice_text(None, &[]).contains("Configure line"));
}

#[test]
fn tarball_hash_mismatch_fails_loudly() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join(tarball_name(source("libogg")));
    std::fs::write(&bad, b"not the tarball").unwrap();
    let e = format!("{:#}", verify_tarball(&bad, source("libogg")).unwrap_err());
    assert!(e.contains("does not match the pin"), "{e}");
}

#[test]
fn build_refuses_tampered_sources_before_compiling() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir(&src).unwrap();
    for s in &SOURCES {
        std::fs::write(src.join(tarball_name(s)), b"x").unwrap();
    }
    let work = tmp.path().join("work");
    assert!(build("linux-x64", &src, &work, &tmp.path().join("out"), 1).is_err());
    assert!(!work.exists());
}

#[test]
fn listing_parse_splits_comma_names() {
    let text = " DE mpeg            MPEG-PS (MPEG-2 Program Stream)\n ------\n D  mov,mp4,m4a     QuickTime\n";
    let names = parse_listing(text);
    for n in ["mpeg", "mov,mp4,m4a", "mov", "mp4", "m4a"] {
        assert!(names.contains(n), "{n}");
    }
    assert!(!names.contains("------"));
    assert_eq!(
        count_nonoverlapping(b"\xff\xd8\xff\xd8\xff", b"\xff\xd8\xff"),
        1
    );
}

#[test]
fn extract_refuses_unsafe_members_and_unpacks_the_top_folder() {
    let tmp = tempfile::tempdir().unwrap();
    // A .tar.xz holding pkg-1.0/a.txt, made with lzma-rs.
    let mut tar = tar::Builder::new(Vec::new());
    let mut h = tar::Header::new_ustar();
    h.set_size(2);
    h.set_mode(0o755);
    tar.append_data(&mut h, "pkg-1.0/a.txt", &b"hi"[..])
        .unwrap();
    let raw = tar.into_inner().unwrap();
    let xz = |raw: &[u8], name: &str| {
        let mut out = Vec::new();
        lzma_rs::xz_compress(&mut &raw[..], &mut out).unwrap();
        let p = tmp.path().join(name);
        std::fs::write(&p, out).unwrap();
        p
    };
    let good = xz(&raw, "pkg-1.0.tar.xz");
    let top = extract(&good, &tmp.path().join("x")).unwrap();
    assert_eq!(std::fs::read(top.join("a.txt")).unwrap(), b"hi");

    let mut bad = raw.clone();
    bad[..13].copy_from_slice(b"../escape.txt");
    bad[13..100].fill(0);
    // Fix the checksum for the edited name.
    bad[148..156].copy_from_slice(b"        ");
    let sum: u32 = bad[..512].iter().map(|&b| b as u32).sum();
    bad[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let bad = xz(&bad, "pkg-1.0b.tar.xz");
    let e = format!("{:#}", extract(&bad, &tmp.path().join("y")).unwrap_err());
    assert!(e.contains("refusing archive member"), "{e}");
}

#[test]
fn configure_lines_hash_like_python_on_every_platform() {
    // sha256("\n".join(build_ffmpeg.configure_args(P, Path("/w/prefix"))))
    // from scripts/build_ffmpeg.py at a14fb547b, first 16 hex digits.
    use sha2::{Digest, Sha256};
    for (plat, want) in [
        ("linux-x64", "dd21a13a5f91bee9"),
        ("windows-x64", "ea000fedf3cf23e8"),
        ("macos-arm64", "0a0474700bf9ed72"),
    ] {
        let mut text = configure_args(plat, Path::new("/w/prefix"))
            .unwrap()
            .join("\n");
        text.push('\n');
        let got: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(&got[..16], want, "{plat}");
    }
}
