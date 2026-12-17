//! The launcher reads the game's --list-extensions stdout to learn which
//! extensions it has. Startup notes (session stats, match log pruning) must
//! go to stderr, or the launcher's parse fails and it silently falls back to
//! its built-in list.

#[test]
fn list_extensions_stdout_is_only_the_list() {
    let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("list_extensions");
    // Session stats on, so the launch prints its note; the stats folder is
    // a scratch one so the prune touches nothing real.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_game"))
        .arg("--list-extensions")
        .env("OPENBF_DEV", "1")
        .env("OPENBF_SESSION_STATS", "1")
        .env("OPENBF_SESSION_STATS_DIR", tmp.join("stats"))
        .env("OPENBF_BLACKBOX_DIR", tmp.join("blackbox"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.trim_start().starts_with('['),
        "text before the list:\n{stdout}"
    );
    let list = extensions::parse_list_output(&stdout)
        .unwrap_or_else(|| panic!("launcher parse failed:\n{stdout}"));
    assert!(!list.is_empty(), "no extensions listed");
    // The note was printed, so the checks above mean something.
    assert!(stderr.contains("session stats: on"), "stderr: {stderr}");
}
