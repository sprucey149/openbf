//! release ffmpeg: build and check the small LGPL FFmpeg that releases
//! bundle as bin/ffmpeg.
//!
//! Players never install FFmpeg: the launcher's setup bake finds this copy
//! beside the engine. It holds only what the bake asks of it (COMPONENTS)
//! and links libvorbis and libogg (BSD) statically. Nothing GPL, version 3
//! or nonfree is enabled, so the binary is LGPL 2.1 or later.
//!
//!     cargo xtask release ffmpeg fetch --dest DIR
//!         Download the pinned source tarballs into DIR and verify their
//!         SHA-256. A tarball already in DIR with the right hash is kept.
//!     cargo xtask release ffmpeg build --platform P --sources DIR --work DIR --out DIR [--jobs N]
//!         Build from the verified tarballs. windows-x64 cross-compiles with
//!         x86_64-w64-mingw32 (run it on Linux). Writes OUT/ffmpeg(.exe),
//!         OUT/FFMPEG_LICENSE.LGPL and OUT/FFMPEG_NOTICE.txt.
//!     cargo xtask release ffmpeg check --binary PATH
//!         Run the binary (ffmpeg_check.rs): LGPL licence, no GPL, nonfree
//!         or version3 switches, every component the bake uses, a real
//!         encode of each kind and a real MPEG-PS movie decode.
//!     cargo xtask release ffmpeg notice --out FILE
//!         Write the notice alone (versions, source links and hashes).

use crate::util::{is_space_any, sha256_file, usage, which, Args};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// One pinned source tarball.
pub struct Source {
    pub name: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub license_file: &'static str,
    pub license: &'static str,
}

// The FFmpeg tarball's hash was checked against its release signature
// (FFmpeg release signing key FCF9 86EA 15E6 E293 A564 4F10 B432 2F04 D676
// 58D8); the Xiph hashes match downloads.xiph.org's SHA256SUMS.
pub const SOURCES: [Source; 3] = [
    Source {
        name: "ffmpeg",
        version: "8.1.4",
        url: "https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz",
        sha256: "8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac",
        license_file: "COPYING.LGPLv2.1",
        license: "LGPL-2.1-or-later",
    },
    Source {
        name: "libogg",
        version: "1.3.6",
        url: "https://downloads.xiph.org/releases/ogg/libogg-1.3.6.tar.xz",
        sha256: "5c8253428e181840cd20d41f3ca16557a9cc04bad4a3d04cce84808677fa1061",
        license_file: "COPYING",
        license: "BSD-3-Clause",
    },
    Source {
        name: "libvorbis",
        version: "1.3.7",
        url: "https://downloads.xiph.org/releases/vorbis/libvorbis-1.3.7.tar.xz",
        sha256: "b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b",
        license_file: "COPYING",
        license: "BSD-3-Clause",
    },
];

pub const PLATFORMS: [&str; 3] = ["linux-x64", "windows-x64", "macos-arm64"];
pub const MINGW_HOST: &str = "x86_64-w64-mingw32";

// What the bake and the launcher ask FFmpeg to do, by caller:
//   bake ogg.rs / global_sound.rs: s16le pipe -> libvorbis -> ogg
//   bake beep.rs: wav file -> libvorbis -> ogg file
//   bake music_restore.rs: s16le pipe -> flac file
//   bake shell.rs: a Bink, MPEG-PS or XMV movie -> scale -> mjpeg
//     image2pipe, and the Bink/XMV sound -> 48 kHz stereo s16le
//   launcher pipeline/audio_restore.rs: s16le pipe -> highpass, bass,
//     equalizer, volume, alimiter, apad, afftdn, atrim -> s16le or f32le
pub const COMPONENTS: [(&str, &[&str]); 7] = [
    // "-" on the command line opens the fd protocol; pipe:N opens pipe.
    ("protocol", &["fd", "file", "pipe"]),
    // mpegps leaves its video codec to probing, and that probe is the raw
    // mpegvideo demuxer's: without it a PS2 movie has no decoder.
    (
        "demuxer",
        &["bink", "mpegps", "mpegvideo", "pcm_s16le", "wav", "xmv"],
    ),
    (
        "decoder",
        &[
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
    ),
    (
        "encoder",
        &["flac", "libvorbis", "mjpeg", "pcm_f32le", "pcm_s16le"],
    ),
    // Raw PCM formats are pcm_* here and s16le/f32le on the command line.
    (
        "muxer",
        &["flac", "image2pipe", "ogg", "pcm_f32le", "pcm_s16le"],
    ),
    ("parser", &["mpegvideo"]),
    (
        "filter",
        &[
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
    ),
];

/// The oldest macOS the bundled ffmpeg runs on: the Rust binaries' default
/// for aarch64-apple-darwin. Without it clang targets the build machine.
pub const MACOS_MIN: &str = "11.0";

/// Configure switches that would make the binary GPL, LGPLv3 or nonfree.
pub const FORBIDDEN_SWITCHES: [&str; 3] = ["--enable-gpl", "--enable-version3", "--enable-nonfree"];

/// Where the build recipe lives, as the notice names it.
pub const RECIPE: &str = "engine/xtask/src/release/ffmpeg.rs";

pub const HELP: &str = "\
release ffmpeg fetch --dest DIR                   download the pinned FFmpeg, libogg, libvorbis sources
release ffmpeg build --platform P --sources DIR --work DIR --out DIR [--jobs N]
                                                  build the LGPL FFmpeg releases bundle
release ffmpeg check --binary PATH                run it: LGPL, components, encodes, a movie decode
release ffmpeg notice --out FILE                  write the source notice alone";

#[cfg(test)]
pub fn components(kind: &str) -> &'static [&'static str] {
    COMPONENTS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, v)| *v)
        .unwrap_or(&[])
}

pub fn source(name: &str) -> &'static Source {
    SOURCES.iter().find(|s| s.name == name).unwrap()
}

pub fn tarball_name(src: &Source) -> &'static str {
    src.url.rsplit('/').next().unwrap()
}

pub fn verify_tarball(path: &Path, src: &Source) -> Result<()> {
    let got = sha256_file(path)?;
    if got != src.sha256 {
        bail!(
            "{}: sha256 {got} does not match the pin {}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            src.sha256
        );
    }
    Ok(())
}

pub fn fetch(dest: &Path) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dest)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(120)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(120)))
        // Total body time; a stalled download fails instead of hanging.
        .timeout_recv_body(Some(std::time::Duration::from_secs(1200)))
        .build()
        .into();
    let mut out = Vec::new();
    for src in &SOURCES {
        let name = tarball_name(src);
        let path = dest.join(name);
        if path.is_file() && sha256_file(&path)? == src.sha256 {
            println!("{name}: present, sha256 ok");
            out.push(path);
            continue;
        }
        let tmp = dest.join(format!("{name}.part"));
        println!("fetching {}", src.url);
        let resp = agent
            .get(src.url)
            .call()
            .with_context(|| format!("fetching {}", src.url))?;
        let mut reader = resp.into_body().into_reader();
        let mut f = std::fs::File::create(&tmp)?;
        std::io::copy(&mut reader, &mut f).with_context(|| format!("reading {}", src.url))?;
        drop(f);
        verify_tarball(&tmp, src)?;
        std::fs::rename(&tmp, &path)?;
        println!("{name}: sha256 ok");
        out.push(path);
    }
    Ok(out)
}

/// Unpack a .tar.xz into into after refusing absolute or .. paths, links
/// that leave the tree and any entry that is not a file, folder or symlink.
pub fn extract(tarball: &Path, into: &Path) -> Result<PathBuf> {
    let fname = tarball
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    std::fs::create_dir_all(into)?;
    let tar_path = into.join(format!("{fname}.tar-unpacked"));
    {
        let mut input = std::io::BufReader::new(std::fs::File::open(tarball)?);
        let mut output = std::io::BufWriter::new(std::fs::File::create(&tar_path)?);
        lzma_rs::xz_decompress(&mut input, &mut output)
            .map_err(|e| anyhow::anyhow!("{fname}: xz: {e}"))?;
    }
    let bad = |p: &str| p.starts_with('/') || p.split('/').any(|c| c == "..");
    let mut ar = tar::Archive::new(std::fs::File::open(&tar_path)?);
    for entry in ar.entries()? {
        let entry = entry?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        use tar::EntryType as T;
        let kind = entry.header().entry_type();
        if matches!(kind, T::XGlobalHeader) {
            continue;
        }
        let ok_kind = matches!(
            kind,
            T::Regular | T::Continuous | T::GNUSparse | T::Directory | T::Symlink
        );
        if bad(&name) || !ok_kind {
            bail!("{fname}: refusing archive member {name}");
        }
        if kind == T::Symlink {
            let link = entry
                .link_name_bytes()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            if bad(&link) {
                bail!("{fname}: refusing link {name} -> {link}");
            }
        }
    }
    let mut ar = tar::Archive::new(std::fs::File::open(&tar_path)?);
    ar.set_preserve_mtime(true);
    ar.unpack(into)?;
    std::fs::remove_file(&tar_path)?;
    let top = into.join(fname.trim_end_matches(".tar.xz"));
    if !top.is_dir() {
        bail!(
            "{fname}: expected folder {}",
            top.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    Ok(top)
}

/// FFmpeg's configure line for platform (prefix holds libogg/libvorbis).
pub fn configure_args(platform: &str, prefix: &Path) -> Result<Vec<String>> {
    if !PLATFORMS.contains(&platform) {
        bail!("unknown platform {platform}");
    }
    let p = prefix.display();
    let mut args: Vec<String> = [
        format!("--prefix={p}"),
        "--disable-everything".into(),
        "--disable-autodetect".into(),
        "--disable-network".into(),
        "--disable-doc".into(),
        "--disable-debug".into(),
        "--disable-ffplay".into(),
        "--disable-ffprobe".into(),
        "--disable-shared".into(),
        "--enable-static".into(),
        // Plain C on every platform: no assembler needed to build, and
        // every platform runs the same arithmetic.
        "--disable-asm".into(),
        "--enable-ffmpeg".into(),
        "--enable-avcodec".into(),
        "--enable-avformat".into(),
        "--enable-avfilter".into(),
        "--enable-swresample".into(),
        "--enable-swscale".into(),
        "--enable-libvorbis".into(),
        "--pkg-config-flags=--static".into(),
    ]
    .to_vec();
    // Always '/': configure runs in a Unix shell (Linux, macOS, MSYS-style
    // cross build), and the line must hash the same on every host.
    let mut cflags = vec![format!("-I{}/include", prefix.display())];
    let mut ldflags = vec![format!("-L{}/lib", prefix.display())];
    if platform == "windows-x64" {
        args.extend([
            "--target-os=mingw32".into(),
            "--arch=x86_64".into(),
            format!("--cross-prefix={MINGW_HOST}-"),
            "--pkg-config=pkg-config".into(),
            "--enable-w32threads".into(),
        ]);
        // No libgcc or winpthread DLLs beside the exe.
        ldflags.push("-static".into());
    } else {
        args.push("--enable-pthreads".into());
    }
    if platform == "macos-arm64" {
        args.extend(["--cc=clang".into(), "--arch=arm64".into()]);
        cflags.push(format!("-mmacosx-version-min={MACOS_MIN}"));
        ldflags.push(format!("-mmacosx-version-min={MACOS_MIN}"));
    }
    args.push(format!("--extra-cflags={}", cflags.join(" ")));
    args.push(format!("--extra-ldflags={}", ldflags.join(" ")));
    for (kind, names) in COMPONENTS {
        args.push(format!("--enable-{kind}={}", names.join(",")));
    }
    for bad in FORBIDDEN_SWITCHES {
        if args.iter().any(|a| a == bad) {
            bail!("configure line has {bad}");
        }
    }
    Ok(args)
}

fn run(cmd: &[String], cwd: &Path, env: &[(String, Option<String>)]) -> Result<()> {
    println!("+ {}", cmd.join(" "));
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).current_dir(cwd);
    for (k, v) in env {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let st = c.status().with_context(|| format!("running {}", cmd[0]))?;
    if !st.success() {
        bail!(
            "{} failed ({}) in {}",
            cmd[0],
            st.code().unwrap_or(-1),
            cwd.display()
        );
    }
    Ok(())
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

pub fn build(
    platform: &str,
    sources: &Path,
    work: &Path,
    out: &Path,
    jobs: usize,
) -> Result<PathBuf> {
    if platform == "windows-x64" && which(&format!("{MINGW_HOST}-gcc")).is_none() {
        bail!("{MINGW_HOST}-gcc not found (install mingw-w64 to cross-build windows-x64)");
    }
    if which("pkg-config").is_none() {
        bail!("pkg-config not found");
    }
    if which("make").is_none() {
        bail!("make not found");
    }
    for src in &SOURCES {
        verify_tarball(&sources.join(tarball_name(src)), src)?;
    }
    if work.exists() {
        std::fs::remove_dir_all(work)?;
    }
    let src_root = work.join("src");
    let prefix = work.join("prefix");
    let mut trees = std::collections::HashMap::new();
    for src in &SOURCES {
        trees.insert(
            src.name,
            extract(&sources.join(tarball_name(src)), &src_root)?,
        );
    }

    let pc = prefix.join("lib").join("pkgconfig").display().to_string();
    let mut env: Vec<(String, Option<String>)> = vec![
        ("PKG_CONFIG_PATH".into(), Some(pc.clone())),
        ("PKG_CONFIG_LIBDIR".into(), Some(pc)),
        ("PKG_CONFIG_SYSROOT_DIR".into(), None),
    ];
    let mut host = Vec::new();
    if platform == "windows-x64" {
        host.push(format!("--host={MINGW_HOST}"));
    } else if platform == "macos-arm64" {
        // libogg, libvorbis and FFmpeg all target MACOS_MIN, not this machine.
        let min_flag = format!("-mmacosx-version-min={MACOS_MIN}");
        let joined = |key: &str| {
            let old = std::env::var(key).unwrap_or_default();
            format!("{old} {min_flag}")
                .trim_matches(is_space_any)
                .to_string()
        };
        env.push(("CC".into(), Some("clang".into())));
        env.push(("MACOSX_DEPLOYMENT_TARGET".into(), Some(MACOS_MIN.into())));
        env.push(("CFLAGS".into(), Some(joined("CFLAGS"))));
        env.push(("LDFLAGS".into(), Some(joined("LDFLAGS"))));
        // libvorbis 1.3.7's configure adds a PowerPC-era linker flag that
        // the Apple Silicon linker rejects.
        let cfg = trees["libvorbis"].join("configure");
        let text = std::fs::read_to_string(&cfg)?;
        std::fs::write(&cfg, text.replace(" -force_cpusubtype_ALL", ""))?;
    }

    let prefix_arg = format!("--prefix={}", prefix.display());
    let make = vec!["make".to_string(), format!("-j{jobs}")];
    let install = strs(&["make", "install"]);
    let ogg = &trees["libogg"];
    let mut cmd = strs(&["./configure"]);
    cmd.push(prefix_arg.clone());
    cmd.extend(strs(&["--disable-shared", "--enable-static"]));
    cmd.extend(host.iter().cloned());
    run(&cmd, ogg, &env)?;
    run(&make, ogg, &env)?;
    run(&install, ogg, &env)?;

    let vorbis = &trees["libvorbis"];
    let mut cmd = strs(&["./configure"]);
    cmd.push(prefix_arg);
    cmd.extend(strs(&[
        "--disable-shared",
        "--enable-static",
        "--disable-oggtest",
        "--disable-docs",
        "--disable-examples",
    ]));
    cmd.push(format!("--with-ogg={}", prefix.display()));
    cmd.extend(host.iter().cloned());
    run(&cmd, vorbis, &env)?;
    run(&make, vorbis, &env)?;
    run(&install, vorbis, &env)?;

    let ff = &trees["ffmpeg"];
    let args = configure_args(platform, &prefix)?;
    let mut cmd = strs(&["./configure"]);
    cmd.extend(args.iter().cloned());
    run(&cmd, ff, &env)?;
    run(&make, ff, &env)?;

    let exe = if platform == "windows-x64" {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    let built = ff.join(exe);
    if !built.is_file() {
        bail!("build produced no {exe}");
    }
    std::fs::create_dir_all(out)?;
    let dst = out.join(exe);
    std::fs::copy(&built, &dst)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::copy(
        ff.join(source("ffmpeg").license_file),
        out.join("FFMPEG_LICENSE.LGPL"),
    )?;
    let mut licences = Vec::new();
    for src in SOURCES.iter().filter(|s| s.name != "ffmpeg") {
        let text = std::fs::read_to_string(trees[src.name].join(src.license_file))?;
        licences.push((src.name, text));
    }
    // The notice shows the configure line without this machine's folder.
    let p = prefix.display().to_string();
    let public: Vec<String> = args.iter().map(|a| a.replace(&p, "<prefix>")).collect();
    std::fs::write(
        out.join("FFMPEG_NOTICE.txt"),
        notice_text(Some((platform, &public)), &licences),
    )?;
    println!(
        "wrote {} ({} bytes, sha256 {})",
        dst.display(),
        std::fs::metadata(&dst)?.len(),
        sha256_file(&dst)?
    );
    Ok(dst)
}

pub fn notice_text(configure: Option<(&str, &[String])>, licences: &[(&str, String)]) -> String {
    let mut lines: Vec<String> = strs(&[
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
        "as cargo xtask release ffmpeg does; libogg and libvorbis are otherwise",
        "unchanged.",
        "",
        "Corresponding source (exact tarballs, SHA-256):",
    ]);
    for src in &SOURCES {
        lines.push(format!("  {} {} ({})", src.name, src.version, src.license));
        lines.push(format!("    {}", src.url));
        lines.push(format!("    sha256 {}", src.sha256));
    }
    lines.extend(strs(&[
        "",
        "The same three tarballs are attached to every OpenBF release on GitHub.",
        &format!("The build recipe is {RECIPE} in the OpenBF source:"),
        "  https://github.com/sprucey149/openbf",
        "You may rebuild FFmpeg from that source, with or without changes, and use",
        "your build in place of bin/ffmpeg (or point OPENBF_FFMPEG at it).",
    ]));
    if let Some((platform, args)) = configure {
        lines.push(String::new());
        lines.push(format!("Configure line ({platform}):"));
        lines.push(format!("  ./configure {}", args.join(" ")));
    }
    for (name, text) in licences {
        lines.push(String::new());
        lines.push(format!("{name} {} licence", source(name).version));
        lines.push("-".repeat(40));
        lines.push(text.trim_end_matches(is_space_any).to_string());
    }
    lines.join("\n") + "\n"
}

/// cargo xtask release ffmpeg <fetch|build|check|notice> ...
pub fn run_cmd(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage(format!("usage:\n{HELP}"));
    }
    let cmd = args.remove(0);
    let mut a = Args::new(args);
    let mut req = |name: &str| -> Result<PathBuf> {
        match a.value(name)? {
            Some(v) => Ok(PathBuf::from(v)),
            None => usage(format!("the following arguments are required: {name}")),
        }
    };
    let abs = |p: PathBuf| resolve(&p);
    match cmd.as_str() {
        "fetch" => {
            let dest = req("--dest")?;
            a.positional(0, "")?;
            fetch(&dest)?;
        }
        "build" => {
            let platform = req("--platform")?.to_string_lossy().into_owned();
            let sources = abs(req("--sources")?)?;
            let work = abs(req("--work")?)?;
            let out = abs(req("--out")?)?;
            let jobs = match a.int("--jobs")? {
                Some(n) if n > 0 => n as usize,
                Some(_) => return usage("--jobs must be positive"),
                None => std::thread::available_parallelism().map_or(2, |n| n.get()),
            };
            a.positional(0, "")?;
            if !PLATFORMS.contains(&platform.as_str()) {
                return usage(format!(
                    "--platform: invalid choice: '{platform}' (choose from {})",
                    PLATFORMS.join(", ")
                ));
            }
            build(&platform, &sources, &work, &out, jobs)?;
        }
        "check" => {
            let binary = abs(req("--binary")?)?;
            a.positional(0, "")?;
            super::ffmpeg_check::check(&binary)?;
        }
        "notice" => {
            let out = req("--out")?;
            a.positional(0, "")?;
            std::fs::write(out, notice_text(None, &[]))?;
        }
        _ => return usage(format!("unknown ffmpeg command {cmd}\nusage:\n{HELP}")),
    }
    Ok(0)
}

/// Python's Path.resolve(): absolute, with symlinks resolved as far as the
/// path exists.
pub fn resolve(p: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(p)?;
    if let Ok(c) = abs.canonicalize() {
        return Ok(c);
    }
    match (abs.parent(), abs.file_name()) {
        (Some(parent), Some(name)) => Ok(resolve(parent)?.join(name)),
        _ => Ok(abs),
    }
}
