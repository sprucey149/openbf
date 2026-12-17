//! release.yml's key and signature checks, and the xtask release CLI.
//! Ported from scripts/tests/test_release_keys.py.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const RELEASE_KEY: &str = "RWSU6VwSxGL/41MXdM0wyfsbKc4ALZEvFhSExZ4vhLTKTKdFZGAEHiTr";
const SPARE_KEY: &str = "RWReYprukd9qQ5gpE+OeDOXBN+Msuo9upLToR0F33PXcAo7ibjz17NPf";
const VERIFY_STEP: &str = "Verify the signature with the launcher's release key (fail closed)";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap()
}

fn release_yml() -> String {
    read(".github/workflows/release.yml")
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The run: block of the release.yml step called `name`, dedented.
fn workflow_step_script(name: &str) -> String {
    let text = release_yml();
    let lines: Vec<&str> = text.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.trim() == format!("- name: {name}"))
        .unwrap_or_else(|| panic!("release.yml has no step named {name:?}"));
    let step_indent = indent(lines[i]);
    let mut j = i + 1;
    while !lines[j].trim().starts_with("run: |") {
        assert!(
            !lines[j].trim().starts_with("- name:"),
            "step {name:?} has no run block"
        );
        j += 1;
    }
    let run_indent = indent(lines[j]);
    let body: Vec<&str> = lines[j + 1..]
        .iter()
        .take_while(|l| l.trim().is_empty() || indent(l) > run_indent.max(step_indent))
        .copied()
        .collect();
    let cut = body
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| indent(l))
        .min()
        .unwrap_or(0);
    let mut out: String = body
        .iter()
        .map(|l| if l.len() >= cut { &l[cut..] } else { "" })
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

fn verify_rs_text(keys: &[&str]) -> String {
    let lines: Vec<String> = keys.iter().map(|k| format!("    \"{k}\",")).collect();
    format!(
        "pub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[\n{}\n];\n",
        lines.join("\n")
    )
}

fn xtask(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(args)
        .output()
        .unwrap()
}

/// A child cp writes the script, so no handle of this process is open for
/// writing when a test runs it (else ETXTBSY under parallel tests).
fn write_exe(path: &Path, text: &str) {
    let src = path.with_extension("src");
    std::fs::write(&src, text).unwrap();
    assert!(Command::new("cp")
        .arg(&src)
        .arg(path)
        .status()
        .unwrap()
        .success());
    std::fs::remove_file(&src).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn cli_check_and_key() {
    let tmp = tempfile::tempdir().unwrap();
    let vrs = tmp.path().join("verify.rs");
    let vrs_arg = vrs.to_str().unwrap();
    std::fs::write(&vrs, verify_rs_text(&[RELEASE_KEY])).unwrap();
    let out = xtask(&["release", "keys", "check", "--verify-rs", vrs_arg]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: launcher embeds 1"));

    std::fs::write(&vrs, verify_rs_text(&[RELEASE_KEY, SPARE_KEY])).unwrap();
    let out = xtask(&[
        "release",
        "keys",
        "key",
        "--index",
        "0",
        "--verify-rs",
        vrs_arg,
    ]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), RELEASE_KEY);

    let out = xtask(&["release", "keys", "check", "--verify-rs", vrs_arg]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "launcher embeds 2 update signing keys: E3FF62C4125CE994, 436ADF91EE9A625E\n"
    );

    let out = xtask(&[
        "release",
        "keys",
        "key",
        "--index",
        "2",
        "--verify-rs",
        vrs_arg,
    ]);
    assert_eq!(out.status.code(), Some(1));
    let out = xtask(&["release", "keys", "key"]);
    assert_eq!(out.status.code(), Some(2), "--index is required");
}

#[test]
fn cli_version_matches_the_workspace() {
    let out = xtask(&["release", "version"]);
    assert!(out.status.success());
    let v = String::from_utf8_lossy(&out.stdout);
    assert_eq!(v.trim(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn verify_job_requires_two_embedded_keys() {
    let text = release_yml();
    let verify_job = text.split("\n  build-linux:").next().unwrap();
    assert!(verify_job.contains("cargo xtask release keys check --min 2"));
    assert!(verify_job.contains("cargo test --locked -p xtask"));
}

#[test]
fn release_workflow_runs_no_inline_python() {
    let text = release_yml();
    assert!(!text.contains("python3 -I -c"));
    assert!(!text.contains("release_keys.py"));
    assert!(!text.contains("release_manifest.py"));
    assert!(text.contains("cargo xtask release check-manifest ../dist/release-manifest.json"));
}

#[test]
fn publish_verifies_signature_after_signing_without_the_secret() {
    let text = release_yml();
    let publish = text.split("\n  publish:").nth(1).unwrap();
    let sign_at = publish.find("- name: Sign SHA256SUMS.txt").unwrap();
    let verify_at = publish
        .find("- name: Verify the signature with the launcher's release key")
        .unwrap();
    let upload_at = publish.find("- name: Publish GitHub Release").unwrap();
    assert!(sign_at < verify_at && verify_at < upload_at);
    // Only the sign step sees the secret.
    assert_eq!(text.matches("secrets.MINISIGN_SECRET_KEY").count(), 1);
    let step = workflow_step_script(VERIFY_STEP);
    assert!(!step.contains("$MINISIGN_SECRET_KEY"));
    assert!(!step.contains("minisign.key"));
}

#[test]
fn verify_step_script_accepts_only_the_release_key_and_tag() {
    if Command::new("bash").arg("-c").arg("true").output().is_err() {
        eprintln!("skipped: needs bash");
        return;
    }
    let script = workflow_step_script(VERIFY_STEP);
    // Fake minisign -V: verifies iff -P is SIGNED_WITH; prints the trusted
    // comment for -Q.
    let fake_minisign = r#"#!/bin/sh
key=""
while [ $# -gt 0 ]; do
  case "$1" in -P) key="$2"; shift 2;; *) shift;; esac
done
[ "$key" = "$SIGNED_WITH" ] || { echo "Signature verification failed" >&2; exit 1; }
printf 'timestamp:1\tfile:SHA256SUMS.txt\ttag:%s\n' "$SIGNED_TAG"
"#;
    // Fake cargo: "cargo xtask ..." runs the xtask binary under test, which
    // reads this checkout's verify.rs.
    let fake_cargo = "#!/bin/sh\n[ \"$1\" = xtask ] && shift\nexec \"$XTASK_BIN\" \"$@\"\n";
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    for d in ["dist", "bin", "engine"] {
        std::fs::create_dir(t.join(d)).unwrap();
    }
    write_exe(&t.join("bin/minisign"), fake_minisign);
    write_exe(&t.join("bin/cargo"), fake_cargo);
    let cases = [
        (RELEASE_KEY, "v0.2.0", true),
        // The secret holds a key other than the release key.
        (SPARE_KEY, "v0.2.0", false),
        (
            "RWQotherkeyotherkeyotherkeyotherkeyotherkeyother",
            "v0.2.0",
            false,
        ),
        // The signature binds another tag.
        (RELEASE_KEY, "v0.1.0", false),
    ];
    let path = format!(
        "{}:{}",
        t.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    for (signed_with, signed_tag, ok) in cases {
        let out = Command::new("bash")
            .args(["-e", "-c", &script])
            .current_dir(t.join("dist"))
            .env("PATH", &path)
            .env("XTASK_BIN", env!("CARGO_BIN_EXE_xtask"))
            .env("RELEASE_TAG", "v0.2.0")
            .env("SIGNED_WITH", signed_with)
            .env("SIGNED_TAG", signed_tag)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{} {signed_tag}: {}{}",
            &signed_with[..12],
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn secret_error_text_names_the_environment_secret_setup() {
    let text = release_yml();
    assert!(text.contains("environment secret of the 'release' environment"));
    assert!(text.contains("v* tags"));
    let doc = read("docs/release-signing.md").to_lowercase();
    assert!(doc.contains("no repository-level") || doc.contains("no repository level"));
}

#[test]
fn about_accepts_font_licences_and_fails_on_unmet() {
    let toml = read("engine/about.toml");
    for lic in ["OFL-1.1", "Ubuntu-font-1.0"] {
        assert!(toml.contains(&format!("\"{lic}\"")), "{lic}");
    }
    let text = release_yml();
    let gen = text.split("cargo about generate").nth(1).unwrap();
    let gen = gen.split("test -s").next().unwrap();
    assert!(gen.contains("--fail"));
}

/// Double-brace substitutions in a handlebars template that are not helpers
/// or block ends (triple braces are skipped).
fn double_brace_values(hbs: &str) -> Vec<String> {
    let b = hbs.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < b.len() {
        let open = b[i] == b'{' && b[i + 1] == b'{';
        let triple_before = i > 0 && b[i - 1] == b'{';
        let triple_after = b.get(i + 2) == Some(&b'{');
        if !open || triple_before || triple_after {
            i += 1;
            continue;
        }
        let rest = &hbs[i + 2..];
        if let Some(end) = rest.find('}') {
            let closes = rest[end..].starts_with("}}") && !rest[end..].starts_with("}}}");
            let inner = rest[..end].trim();
            if closes && !inner.is_empty() && !inner.starts_with(['#', '/']) {
                out.push(inner.to_string());
            }
        }
        i += 2;
    }
    out
}

#[test]
fn about_template_never_html_escapes() {
    let hbs = read("engine/about.hbs");
    // Every value substitution uses triple braces; only helpers and count
    // stay double.
    let doubles: Vec<String> = double_brace_values(&hbs)
        .into_iter()
        .filter(|d| d != "count")
        .collect();
    assert!(doubles.is_empty(), "{doubles:?}");
    assert!(release_yml().contains("&(quot|lt|gt|#x27|#39);"));
    assert_eq!(
        double_brace_values("{{#each x}}{{name}}{{{ok}}}{{/each}}{{count}}"),
        ["name", "count"]
    );
}

// Ported from scripts/tests/test_release_stage.py and test_release_ffmpeg.py.

fn workflow(name: &str) -> String {
    read(&format!(".github/workflows/{name}"))
}

#[test]
fn workflow_security_and_hygiene_invariants() {
    let sha_pin = regex::Regex::new(r"uses:\s*[^@\s]+@[0-9a-f]{40}\b").unwrap();
    let uses = regex::Regex::new(r"^\s*-?\s*uses:\s*").unwrap();
    let persist_re = regex::Regex::new(r"persist-credentials:\s*false").unwrap();
    for name in ["ci.yml", "release.yml"] {
        let text = workflow(name);
        // Every external action is pinned to a 40-char commit SHA.
        let lines: Vec<&str> = text.lines().filter(|l| uses.is_match(l)).collect();
        assert!(!lines.is_empty(), "no uses: lines in {name}");
        for l in lines {
            assert!(
                sha_pin.is_match(l),
                "unpinned action in {name}: {}",
                l.trim()
            );
        }
        // Every checkout disables persisted credentials.
        let checkouts = text.matches("uses: actions/checkout@").count();
        let persist = persist_re.find_iter(&text).count();
        assert!(checkouts > 0);
        assert_eq!(
            checkouts, persist,
            "checkout missing persist-credentials: false in {name}"
        );
        // No release without ffmpeg, no third-party ffmpeg binaries.
        assert!(!text.contains("--allow-no-ffmpeg"), "{name}");
        for bad in ["gyan.dev", "johnvansickle.com", "osxexperts.net"] {
            assert!(!text.contains(bad), "{bad} in {name}");
        }
        for l in text.lines() {
            if l.contains("cargo build ") || l.contains("cargo test ") {
                assert!(
                    l.contains("--locked"),
                    "cargo command missing --locked in {name}: {l}"
                );
            }
        }
        // Nobody building or releasing needs Python; the one mention is
        // the guard that keeps it so.
        assert!(
            !text
                .to_lowercase()
                .replace("cargo xtask check-no-python", "")
                .contains("python"),
            "{name} mentions python"
        );
        if name == "ci.yml" {
            assert!(
                text.contains("run: cargo xtask check-no-python"),
                "ci.yml runs the guard"
            );
        }
    }

    let text = release_yml();
    assert!(!text.contains("workflow_dispatch"));
    assert!(!text.contains("generate_release_notes: true"));
    for want in [
        "generate_release_notes: false",
        "draft: false",
        "make_latest: true",
        "environment: release",
        "ubuntu:22.04",
        "+crt-static",
        "libudev-dev",
    ] {
        assert!(text.contains(want), "{want}");
    }
    // Every platform bundles the CI-built LGPL ffmpeg with its notices.
    assert_eq!(text.matches("cargo xtask release stage").count(), 3);
    for flag in ["--ffmpeg ", "--ffmpeg-license ", "--ffmpeg-notice "] {
        assert_eq!(
            text.matches(flag).count(),
            3,
            "stage calls missing {}",
            flag.trim()
        );
    }
    assert_eq!(text.matches("cargo xtask release smoke-check").count(), 3);
    assert_eq!(text.matches("--require-ffmpeg").count(), 3);
    for plat in ["linux-x64", "windows-x64", "macos-arm64"] {
        assert!(text.contains(&format!(
            "cargo xtask release ffmpeg build --platform {plat}"
        )));
    }
    assert!(text.matches("cargo xtask release ffmpeg check").count() >= 3);
    assert!(text.contains("cargo xtask release ffmpeg fetch"));
    // Releases bundle no CPython.
    for gone in [
        "python-info",
        "--python-archive",
        "python-build-standalone",
        "py.tar.gz",
    ] {
        assert!(!text.contains(gone), "{gone}");
    }
    // Workflow scope is read-only; contents: write only in publish.
    let top: Vec<&str> = text
        .split("jobs:")
        .next()
        .unwrap()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .collect();
    let top = top.join("\n");
    assert!(top.contains("contents: read"));
    assert!(!top.contains("contents: write"));
}

#[test]
fn release_workflow_stages_and_requires_the_icon() {
    let text = release_yml();
    assert!(text.contains("openbf-launcher --write-app-icon app_icon"));
    assert!(text.contains("--icns ../app_icon/OpenBF.icns"));
    assert!(text.contains("--require-icon"));
}

#[test]
fn workflow_checks_macos_ffmpeg_links_and_minos() {
    let wf = release_yml();
    // otool runs on its own line, so its failure fails the step under set -e.
    assert!(wf.contains("libs=\"$(otool -L ffmpeg_out/ffmpeg)\""));
    assert!(!wf.contains("if otool"));
    assert!(wf.contains("loads=\"$(otool -l ffmpeg_out/ffmpeg)\""));
    assert!(wf.contains("\"$minos\" != \"11.0\""));
}

#[test]
fn cli_stage_then_smoke_check() {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    for (name, body) in [
        ("launcher", "#!/bin/sh\necho 'openbf-launcher 9.9.9'\n"),
        ("game", "#!/bin/sh\necho '[]'\n"),
        ("bake", "#!/bin/sh\necho '{\"groups\":{}}'\n"),
    ] {
        write_exe(&t.join(name), body);
    }
    std::fs::write(t.join("LICENSES.txt"), "MIT\n").unwrap();
    let p = |n: &str| t.join(n).to_string_lossy().into_owned();
    let out = xtask(&[
        "release",
        "stage",
        "--platform",
        "linux-x64",
        "--launcher",
        &p("launcher"),
        "--engine",
        &p("game"),
        "--bake",
        &p("bake"),
        "--licenses",
        &p("LICENSES.txt"),
        "--out-archive",
        &p("openbf-linux-x64.tar.gz"),
        "--delta-dir",
        &p("delta"),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = xtask(&[
        "release",
        "smoke-check",
        "--platform",
        "linux-x64",
        "--archive",
        &p("openbf-linux-x64.tar.gz"),
        "--run-binaries",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "smoke-check OK: linux-x64 (4 files, ffmpeg=no)\n"
    );
    let out = xtask(&["release", "stage", "--platform", "bsd-x64"]);
    assert_eq!(out.status.code(), Some(2));
    let out = xtask(&["release", "ffmpeg", "notice", "--out", &p("NOTICE.txt")]);
    assert!(out.status.success());
    let notice = std::fs::read_to_string(t.join("NOTICE.txt")).unwrap();
    assert!(notice.contains("https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz"));
}

/// The game builds of ci.yml and release.yml leave the dev-tools feature
/// out: each names --no-default-features and never dev-tools, directly or
/// through every matrix game_flags value.
#[test]
fn shipped_game_builds_leave_out_dev_tools() {
    for name in ["ci.yml", "release.yml"] {
        let text = workflow(name);
        let flags: Vec<&str> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix("game_flags:"))
            .collect();
        assert!(!flags.is_empty(), "{name}: no matrix game_flags");
        for f in &flags {
            assert!(f.contains("--no-default-features"), "{name}: {f}");
            assert!(!f.contains("dev-tools"), "{name}: {f}");
        }
        let builds: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("cargo build") && l.contains("-p game"))
            .collect();
        assert!(builds.len() >= 2, "{name}: game builds {builds:?}");
        for b in builds {
            assert!(!b.contains("dev-tools"), "{name}: {b}");
            assert!(
                b.contains("--no-default-features") || b.contains("${{ matrix.game_flags }}"),
                "{name}: game build keeps the default features: {b}"
            );
        }
    }
}
