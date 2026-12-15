//! release.yml's key and signature checks, and the xtask release CLI.
//! Ported from scripts/tests/test_release_keys.py.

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

fn write_exe(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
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
