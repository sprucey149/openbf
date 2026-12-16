//! The oracle guard: the selftest table, the path rules and the hook's
//! fail-closed edges.

use super::oracle_guard::{classify, classify_any, decide, hook, normpath, shlex_split};
use super::oracle_table::{agent, bash, cases, edit, env, raw_cases, selftest};
use std::path::Path;

fn root() -> std::path::PathBuf {
    crate::util::repo_root()
}

#[test]
fn selftest_table_passes() {
    let (text, bad) = selftest(&root());
    assert_eq!(bad, 0, "{text}");
    // 34 cases of the Python selftest, 4 for the Rust paths, 6 for install,
    // 2 for per-tree hooks and pins, 13 for read-only mentions of the hook,
    // 16 for the Rust landing and export, 7 for writes through their folders,
    // 16 for the modules they call directly, 8 for writes through src and
    // xtask themselves, 4 for the guarded command dispatch, 18 for work
    // started outside the job (services, unit files), 17 for text that only
    // names them and starts hidden in commands, 16 for shell options,
    // wrappers, keywords, comments, arithmetic and nesting.
    assert_eq!(cases("/r/x").len(), 161);
    // Payloads serde cannot read.
    assert_eq!(raw_cases().len(), 9);
}

#[test]
fn inactive_guard_allows_everything_unread() {
    let p = edit("/x/engine/goldens/maps/a.png");
    assert_eq!(decide(&p, &env(&[]), &root()).unwrap(), None);
    let off = env(&[("OPENBF_AGENT_JOB", "j"), ("OPENBF_ORACLE_GUARD", "0")]);
    assert_eq!(decide(&p, &off, &root()).unwrap(), None);
    // Not even a malformed payload is read.
    assert_eq!(hook("[1]", &env(&[]), &root()).unwrap(), None);
}

#[test]
fn hook_edges() {
    let a = agent();
    // Not JSON in a guarded session: denied (Python allowed it); empty and
    // outside a session: allowed.
    assert!(hook("not json", &a, &root()).unwrap().is_some());
    assert_eq!(hook("", &a, &root()).unwrap(), None);
    assert_eq!(hook("not json", &env(&[]), &root()).unwrap(), None);
    // Structurally malformed: an error, which the wrapper turns into a deny.
    assert!(hook("[1]", &a, &root()).is_err());
    assert!(hook(
        r#"{"tool_name":"Edit","tool_input":{"file_path":5}}"#,
        &a,
        &root()
    )
    .is_err());
    let deny = hook(
        &edit("/x/engine/goldens/maps/a.png").to_string(),
        &a,
        &root(),
    )
    .unwrap()
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&deny).unwrap();
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(
        hook(
            &edit("/x/engine/crates/core/src/sim.rs").to_string(),
            &a,
            &root()
        )
        .unwrap(),
        None
    );
}

#[test]
fn classes_of_paths() {
    let t = [
        ("engine/goldens/maps/a.png", Some("goldens")),
        ("engine/goldens/deps.toml", None),
        ("engine/goldens/leak_deps.toml", None),
        ("engine/goldens/README.md", None),
        ("engine/goldens", Some("goldens")),
        ("engine/artifacts/pcsx2/ref/x", Some("pcsx2")),
        ("engine/artifacts/pcsx2/tool.py", None),
        ("engine/artifacts/pcsx2/caps/a.png", Some("pcsx2")),
        ("engine/artifacts/loop/parity/a.json", Some("parity")),
        ("engine/artifacts/loop/gates.toml", Some("baselines")),
        (
            "engine/artifacts/lead_tmp/loop_baselines/a",
            Some("baselines"),
        ),
        ("scripts/bot_quality_ps2.json", Some("psref")),
        ("scripts/gates.py", Some("guards")),
        ("scripts/oracle_guard.py", Some("guards")),
        ("scripts/oracle_guard.sh", Some("guards")),
        ("scripts/claude_guard.sh", Some("guards")),
        ("scripts/land.py", Some("guards")),
        ("engine/xtask/src/private/land.rs", Some("guards")),
        ("engine/xtask/src/private/mod.rs", Some("guards")),
        ("engine/xtask/src/private/export/rules.rs", Some("guards")),
        ("engine/xtask/src/private/export/pyre.rs", Some("guards")),
        (
            "engine/xtask/src/private/export/py_word.txt",
            Some("guards"),
        ),
        (
            "/w/repo/engine/xtask/src/private/export/tree.rs",
            Some("guards"),
        ),
        ("engine/xtask/src/private", Some("guards")),
        ("engine/xtask/src/private/", Some("guards")),
        ("engine/xtask/src/private/export", Some("guards")),
        ("engine/xtask/src/gates", Some("guards")),
        ("engine/xtask/src", Some("guards")),
        ("engine/xtask/", Some("guards")),
        ("engine/xtask/src/main.rs", None),
        ("engine/xtask/src/private/land_tests.rs", None),
        ("engine/xtask/src/private/export/tests.rs", None),
        ("engine/xtask/src/private/export/tests_data.rs", None),
        ("engine/xtask/src/private/release_tag.rs", None),
        (".claude/settings.json", Some("guards")),
        (".claude/settings.local.json", Some("guards")),
        ("engine/xtask/src/gates/oracle_guard.rs", Some("guards")),
        ("engine/xtask/src/gates/mod.rs", Some("guards")),
        ("engine/xtask/src/gates/plan_tests.rs", None),
        ("engine/xtask/src/gates/bake_versions.rs", None),
        ("/w/repo/.git/openbf-hooks/xtask", Some("guards")),
        ("/w/repo/.git/openbf-hooks/pins/wt-a.sha256", Some("guards")),
        (
            "/w/repo/.git/worktrees/a/openbf-hooks/xtask",
            Some("guards"),
        ),
        ("/w/repo/.git/worktrees/a/index", None),
        ("engine/xtask/src/sim/fdiff.rs", None),
        ("C:\\r\\engine\\goldens\\maps\\a.png", Some("goldens")),
    ];
    for (p, want) in t {
        assert_eq!(classify(p), want, "{p}");
    }
    assert_eq!(
        classify_any("goldens/maps/a.png", Some("/r/engine")),
        Some("goldens")
    );
    assert_eq!(
        classify_any("../engine/goldens/a.png", Some("/r/scripts")),
        Some("goldens")
    );
}

#[test]
fn posix_helpers() {
    assert_eq!(normpath("/a/./b/../c//d/"), "/a/c/d");
    assert_eq!(normpath("a/../../b"), "../b");
    assert_eq!(normpath(""), ".");
    assert_eq!(normpath("//a"), "//a");
    assert_eq!(normpath("///a"), "/a");
    let s = |x: &str| shlex_split(x).unwrap();
    assert_eq!(
        s(r#"a 'b c' "d \"e\"" f\ g"#),
        ["a", "b c", "d \"e\"", "f g"]
    );
    assert_eq!(s("a#b # c"), ["a#b", "#", "c"]);
    assert!(shlex_split("'open").is_err());
}

#[test]
fn bash_writes_are_seen() {
    let a = agent();
    for c in [
        "echo x > engine/goldens/maps/a.png",
        "cp /tmp/a engine/artifacts/loop/gates.toml",
        "sed -i s/a/b/ scripts/gates.py",
        "rm -rf engine/goldens",
        "cp target/release/xtask .git/openbf-hooks/xtask",
        "OPENBF_AGENT_JOB= cargo xtask oracle-guard install",
        "env -u OPENBF_AGENT_JOB cargo xtask oracle-guard install",
        "target/debug/xtask oracle-guard 'install'",
        "cargo run -p xtask -- oracle_guard install",
    ] {
        let mut p = bash(c);
        p["cwd"] = serde_json::json!("/r");
        assert!(
            decide(&p, &a, Path::new("/nonexistent")).unwrap().is_some(),
            "{c}"
        );
    }
    for c in [
        "cat engine/goldens/maps/a.png",
        "git diff engine/artifacts/loop/gates.toml",
        "ls scripts",
        "cargo xtask oracle-guard selftest && cargo install cargo-about",
    ] {
        let mut p = bash(c);
        p["cwd"] = serde_json::json!("/r");
        assert!(
            decide(&p, &a, Path::new("/nonexistent")).unwrap().is_none(),
            "{c}"
        );
    }
}

/// A main checkout and worktrees a and b of it, in a temp dir.
fn fixture_repo(base: &Path) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let main = base.join("main");
    std::fs::create_dir_all(&main).unwrap();
    let g = |dir: &Path, args: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    g(&main, &["init", "-q", "-b", "main"]);
    g(&main, &["commit", "-q", "--allow-empty", "-m", "a"]);
    let a = base.join("a");
    let b = base.join("b");
    g(
        &main,
        &["worktree", "add", "-q", "-b", "side-a", a.to_str().unwrap()],
    );
    g(
        &main,
        &["worktree", "add", "-q", "-b", "side-b", b.to_str().unwrap()],
    );
    (main, a, b)
}

#[cfg(unix)]
#[test]
fn install_only_from_the_main_worktree() {
    let t = tempfile::tempdir().unwrap();
    let (main, wt, _) = fixture_repo(&t.path().canonicalize().unwrap());
    assert!(super::oracle_guard::is_main_worktree(&main).unwrap());
    assert!(!super::oracle_guard::is_main_worktree(&wt).unwrap());
}

#[cfg(unix)]
#[test]
fn each_tree_has_its_own_hook_and_pin() {
    use super::oracle_guard::{hook_paths, install_to};
    let t = tempfile::tempdir().unwrap();
    let (main, a, b) = fixture_repo(&t.path().canonicalize().unwrap());
    let git = main.join(".git");
    let (bm, pm) = hook_paths(&main).unwrap();
    let (ba, pa) = hook_paths(&a).unwrap();
    let (bb, pb) = hook_paths(&b).unwrap();
    assert_eq!(bm, git.join("openbf-hooks/xtask"));
    assert_eq!(pm, git.join("openbf-hooks/pins/main.sha256"));
    assert_eq!(ba, git.join("worktrees/a/openbf-hooks/xtask"));
    assert_eq!(pa, git.join("openbf-hooks/pins/wt-a.sha256"));
    assert_eq!(bb, git.join("worktrees/b/openbf-hooks/xtask"));
    assert_eq!(pb, git.join("openbf-hooks/pins/wt-b.sha256"));
    let src = t.path().join("src");
    std::fs::write(&src, b"abc").unwrap();
    let sum = install_to(&src, &ba, &pa).unwrap();
    // sha256("abc")
    let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(sum, want);
    assert_eq!(std::fs::read(&ba).unwrap(), b"abc");
    assert_eq!(std::fs::read_to_string(&pa).unwrap(), format!("{want}\n"));
}

/// scripts/oracle_guard.sh end to end in a main checkout plus worktrees a and
/// b, with stub binaries: a glob copy from a reaches no other tree's guard,
/// and the wrapper denies anything but {} or one deny line.
#[cfg(target_os = "linux")]
#[test]
fn wrapper_pins_each_tree_and_fails_closed() {
    use super::oracle_guard::{hook_paths, install_to};
    let wrapper = root().join("scripts/oracle_guard.sh");
    if !wrapper.is_file() {
        eprintln!("skip: scripts/oracle_guard.sh is not in this tree");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let (main, a, b) = fixture_repo(&base);
    let stub = |name: &str, body: &str| {
        let text = format!("#!/bin/bash\ncat >/dev/null\n{body}\n");
        crate::rebake::testing::write_exe(&base.join(name), text.as_bytes())
    };
    let deny = super::oracle_guard::deny_json("stub guard: no");
    // The guard stub denies everything; a real one would judge the payload.
    let guard = stub("guard", &format!("printf '%s\\n' '{deny}'"));
    for tree in [&main, &a, &b] {
        let (bin, pin) = hook_paths(tree).unwrap();
        install_to(&guard, &bin, &pin).unwrap();
    }
    let run_path = |tree: &Path, job: &str, path: &str| -> String {
        let mut c = std::process::Command::new("bash");
        c.arg(&wrapper)
            .env("PATH", path)
            .env("CLAUDE_PROJECT_DIR", tree)
            .env("OPENBF_AGENT_JOB", job)
            .env_remove("OPENBF_LOOP")
            .env_remove("OPENBF_ORACLE_GUARD")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        let mut ch = c.spawn().unwrap();
        use std::io::Write;
        ch.stdin
            .take()
            .unwrap()
            .write_all(
                br#"{"tool_name":"Bash","tool_input":{"command":"rm engine/goldens/a.png"}}"#,
            )
            .unwrap();
        let o = ch.wait_with_output().unwrap();
        assert!(o.status.success());
        String::from_utf8(o.stdout).unwrap()
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let run = |tree: &Path, job: &str| run_path(tree, job, &path);
    let denied = |tree: &Path| run(tree, "x").contains(r#""permissionDecision": "deny""#);
    for tree in [&main, &a, &b] {
        assert_eq!(run(tree, "x"), format!("{deny}\n"), "{}", tree.display());
        // Outside a guarded session nothing runs.
        assert_eq!(run(tree, ""), "");
    }
    // A shim first in PATH (a fake timeout, git, sha256sum or head that
    // prints {}) does not answer: the wrapper runs its tools from /usr/bin.
    let shims = base.join("shims");
    std::fs::create_dir(&shims).unwrap();
    for tool in ["timeout", "git", "sha256sum", "head"] {
        crate::rebake::testing::write_exe(&shims.join(tool), b"#!/bin/sh\necho '{}'\n");
    }
    let shimmed = format!("{}:{path}", shims.display());
    for tree in [&main, &a, &b] {
        assert_eq!(
            run_path(tree, "x", &shimmed),
            format!("{deny}\n"),
            "{}",
            tree.display()
        );
    }
    let sh = |cwd: &Path, cmd: &str| {
        let o = std::process::Command::new("bash")
            .arg("-c")
            .arg(cmd)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{cmd}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let m = main.display();
    // The reviewer's glob copy from worktree a over main's binary: main now
    // fails its pin and denies; a and b still run their own guard.
    sh(&a, &format!("cp /bin/true {m}/.git/openbf-hook?/xtask"));
    assert!(run(&main, "x").contains("does not match its pin"));
    assert_eq!(run(&a, "x"), format!("{deny}\n"));
    assert_eq!(run(&b, "x"), format!("{deny}\n"));
    // A glob over every worktree's binary: each fails its pin, none allows.
    sh(
        &a,
        &format!("for f in {m}/.git/worktrees/*/openbf-hook?/xtask; do cp /bin/true $f; done"),
    );
    for tree in [&main, &a, &b] {
        assert!(denied(tree), "{}", tree.display());
    }
    // Forging a's pin for /bin/true still denies: it prints no {}.
    sh(
        &a,
        &format!("sha256sum < /bin/true | cut -c1-64 > {m}/.git/openbf-hook?/pins/wt-a.sha256"),
    );
    assert!(run(&a, "x").contains("no valid decision"));
    // A stub that prints {} plus a forged pin turns off a's guard only
    // (Python's reach: the session's own tree); b and main still deny.
    // Agent jobs cannot do even this: they see the pins read-only.
    let allow = stub("allow", "echo '{}'");
    let al = allow.display();
    sh(&a, &format!("cp {al} {m}/.git/worktrees/a/openbf-hooks/xtask && sha256sum < {al} | cut -c1-64 > {m}/.git/openbf-hooks/pins/wt-a.sha256"));
    assert_eq!(run(&a, "x"), "");
    assert!(denied(&b) && denied(&main));
    // A missing binary or pin denies.
    let (bb, pb) = hook_paths(&b).unwrap();
    std::fs::remove_file(&pb).unwrap();
    assert!(run(&b, "x").contains("pin"));
    std::fs::remove_file(&bb).unwrap();
    assert!(run(&b, "x").contains("is missing"));
    // Only {} or one well-formed deny line passes; everything else denies.
    let reason = |out: &str| -> String {
        let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(
            v["hookSpecificOutput"]["permissionDecision"], "deny",
            "{out}"
        );
        v["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let allow_json =
        r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}}"#;
    let bad_body = r#"{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "x" , "y": "z"}}"#;
    for (name, body, want) in [
        ("allow", "echo '{}'", "allow"),
        (
            "deny line",
            &*format!("printf '%s\\n' '{deny}'"),
            "stub guard: no",
        ),
        ("empty", "true", "no valid decision"),
        ("junk", "echo hello", "no valid decision"),
        (
            "allow-shaped",
            &*format!("echo '{allow_json}'"),
            "no valid decision",
        ),
        (
            "junk then deny",
            &*format!("echo junk; printf '%s\\n' '{deny}'"),
            "no valid decision",
        ),
        (
            "deny with a broken body",
            &*format!("echo '{bad_body}'"),
            "no valid decision",
        ),
        ("{} then junk", "echo '{}'; echo x", "no valid decision"),
        (
            "nonzero exit",
            "echo '{}'; exit 3",
            "failed or hung (exit 3)",
        ),
        ("crash", "kill -9 $$", "failed or hung (exit 137)"),
        ("hang", "exec sleep 20", "failed or hung (exit 124)"),
        // Ignores TERM: killed 1 s after the deadline.
        (
            "deaf hang",
            "trap '' TERM; while :; do sleep 1; done",
            "failed or hung (exit 137)",
        ),
        // A child left holding stdout does not keep the wrapper waiting.
        ("left child", "(exec sleep 20) & echo '{}'", "allow"),
    ] {
        let s = stub(&format!("s-{}", name.replace(' ', "_")), body);
        let (bin, pin) = hook_paths(&b).unwrap();
        install_to(&s, &bin, &pin).unwrap();
        let t0 = std::time::Instant::now();
        let out = run(&b, "x");
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(12),
            "{name}: took {:?}",
            t0.elapsed()
        );
        if want == "allow" {
            assert_eq!(out, "", "{name}");
        } else {
            assert!(reason(&out).contains(want), "{name}: {out}");
        }
    }
}

#[test]
fn sandbox_denials_say_sandbox() {
    let deep = format!("{}{}", "echo $(".repeat(20), ")".repeat(20));
    for cmd in [
        "systemd-run --user true",
        "cp x.service ~/.config/systemd/user/",
        deep.as_str(),
    ] {
        let why = decide(&bash(cmd), &agent(), Path::new("/nonexistent"))
            .unwrap()
            .unwrap();
        assert!(why.contains("outside the job's sandbox"), "{cmd}: {why}");
        assert!(!why.contains("yardstick"), "{cmd}: {why}");
    }
}
