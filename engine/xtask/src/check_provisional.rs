//! check-provisional: a new provisional value must say what measurement
//! replaces it.
//!
//! A line ADDED with PROVISIONAL, OURS or INTERIM must carry replace:,
//! measure: or trace: in the same comment, naming the capture, disc read or
//! run that will settle it:
//!
//!     // PROVISIONAL, replace: a PS2 trace of the hero's yaw rate
//!     const TURN_RATE: f32 = 12.0;
//!
//! Lines that were already there are not checked.
//!
//!     cargo xtask check-provisional               # working tree against HEAD
//!     cargo xtask check-provisional main...HEAD   # what a branch brings in
//!     cargo xtask check-provisional --selftest
//!
//! Any other arguments go to git diff as they are (for example --cached).
//! git runs at the repo root, so the result does not depend on the cwd.

use crate::util::{git, py_space, repo_root};
use anyhow::{bail, Result};
use regex::Regex;
use std::sync::LazyLock;

static LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(PROVISIONAL|OURS|INTERIM)\b").unwrap());
static PLAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(replace:|measure:|trace:)").unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(//|#|\*)").unwrap());
static HUNK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)").unwrap());

/// Where new values are checked. engine/xtask is new with this tool.
const PATHS: &[&str] = &["engine/crates", "engine/xtask", "scripts"];

/// The checker's own sources hold labels on purpose.
const SELF_NAMES: &[&str] = &["check_provisional.py", "check_provisional.rs"];

/// One hunk's run of added lines: path, first line number, the lines.
struct Block {
    path: Option<String>,
    first: u64,
    lines: Vec<String>,
}

fn added_blocks(diff: &str) -> Result<Vec<Block>> {
    let mut out = Vec::new();
    let mut path: Option<String> = None;
    let mut line = 0u64;
    let mut first = 0u64;
    let mut block: Vec<String> = Vec::new();
    for raw in diff.split('\n') {
        if raw.starts_with("+++ ") {
            if !block.is_empty() {
                out.push(Block {
                    path: path.clone(),
                    first,
                    lines: std::mem::take(&mut block),
                });
            }
            // "+++ b/path": drop the first six chars.
            path = Some(raw.chars().skip(6).collect());
        } else if raw.starts_with("@@") {
            if !block.is_empty() {
                out.push(Block {
                    path: path.clone(),
                    first,
                    lines: std::mem::take(&mut block),
                });
            }
            let Some(m) = HUNK.captures(raw) else {
                bail!("unreadable hunk header: {raw}");
            };
            line = m[1].parse()?;
        } else if let Some(text) = raw.strip_prefix('+') {
            if block.is_empty() {
                first = line;
            }
            block.push(text.to_string());
            line += 1;
        }
    }
    if !block.is_empty() {
        out.push(Block {
            path,
            first,
            lines: block,
        });
    }
    Ok(out)
}

/// Added labels with no plan in their comment: the labelled line and the
/// comment lines touching it.
pub fn findings(diff: &str) -> Result<Vec<String>> {
    let mut bad = Vec::new();
    for b in added_blocks(diff)? {
        let Some(path) = &b.path else { continue };
        if SELF_NAMES.iter().any(|n| path.ends_with(n)) {
            continue;
        }
        let lines = &b.lines;
        for (i, text) in lines.iter().enumerate() {
            if !LABEL.is_match(text) {
                continue;
            }
            let mut low = i;
            while low > 0 && COMMENT.is_match(&lines[low - 1]) {
                low -= 1;
            }
            let mut high = i;
            while high + 1 < lines.len() && COMMENT.is_match(&lines[high + 1]) {
                high += 1;
            }
            if !PLAN.is_match(&lines[low..=high].join("\n")) {
                let shown: String = text.trim_matches(py_space).chars().take(140).collect();
                bad.push(format!("{path}:{}: {shown}", b.first + i as u64));
            }
        }
    }
    Ok(bad)
}

/// The self-test cases, shared with the unit tests.
fn selftest() -> Result<()> {
    fn one(text: &[&str]) -> String {
        let mut s = format!("+++ b/engine/crates/x.rs\n@@ -0,0 +1,{} @@\n", text.len());
        for t in text {
            s.push('+');
            s.push_str(t);
            s.push('\n');
        }
        s
    }
    let check = |ok: bool, what: &str| -> Result<()> {
        if !ok {
            bail!("check_provisional selftest failed: {what}");
        }
        Ok(())
    };
    let label = ["const A: f32 = 1.0; // ", "PROVISIONAL"].concat();
    check(!findings(&one(&[&label]))?.is_empty(), "bare label")?;
    let planned = [&label, ", measure: a PS2 trace of A"].concat();
    check(findings(&one(&[&planned]))?.is_empty(), "label with plan")?;
    let interim = ["// ", "INTERIM until the disc is read."].concat();
    check(
        findings(&one(&[
            &interim,
            "// replace: the disc read of A",
            "const A: u8 = 1;",
        ]))?
        .is_empty(),
        "plan in the comment run",
    )?;
    let ours = ["// ", "OURS."].concat();
    check(
        !findings(&one(&[
            &ours,
            "const A: u8 = 1;",
            "// replace: unrelated, not this comment",
        ]))?
        .is_empty(),
        "plan in another comment",
    )?;
    check(
        findings(&one(&["let hours = 1;"]))?.is_empty(),
        "a label is a whole word",
    )?;
    let bare = ["// ", "OURS"].concat();
    let two =
        format!("+++ b/a.rs\n@@ -0,0 +1 @@\n+{bare}\n+++ b/b.rs\n@@ -0,0 +1 @@\n+let b = 1;\n");
    check(
        findings(&two)? == [format!("a.rs:1: {bare}")],
        "a file's last block is that file's",
    )?;
    for own in SELF_NAMES {
        let skip = format!(
            "+++ b/{own}\n@@ -0,0 +1 @@\n+{bare}\n+++ b/b.rs\n@@ -0,0 +1 @@\n+let b = 1;\n"
        );
        check(
            findings(&skip)?.is_empty(),
            "the checker's own lines stay its own",
        )?;
    }
    Ok(())
}

/// cargo xtask check-provisional [--selftest | git diff args...]
pub fn run(args: Vec<String>) -> Result<i32> {
    if args == ["--selftest"] {
        selftest()?;
        println!("check_provisional: selftest ok");
        return Ok(0);
    }
    let mut cmd = vec!["diff".to_string(), "-U0".to_string()];
    if args.is_empty() {
        cmd.push("HEAD".into());
    } else {
        cmd.extend(args);
    }
    cmd.push("--".into());
    cmd.extend(PATHS.iter().map(|p| p.to_string()));
    let diff = git(&repo_root(), &cmd)?;
    let bad = findings(&diff)?;
    for b in &bad {
        println!("{b}");
    }
    println!(
        "check_provisional: {} new provisional value(s) without a replace:/measure:/trace: plan",
        bad.len()
    );
    Ok(if bad.is_empty() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selftest_cases_pass() {
        selftest().unwrap();
    }

    #[test]
    fn line_numbers_follow_the_hunk_header() {
        let label = ["// ", "INTERIM"].concat();
        let diff = format!("+++ b/x.rs\n@@ -3,0 +10,2 @@\n+let a = 1;\n+{label}\n");
        assert_eq!(findings(&diff).unwrap(), [format!("x.rs:11: {label}")]);
    }

    #[test]
    fn long_lines_are_cut_to_140_chars() {
        let label = ["// ", "OURS "].concat();
        let text = format!("   {label}{}", "x".repeat(300));
        let diff = format!("+++ b/x.rs\n@@ -0,0 +1 @@\n+{text}\n");
        let got = findings(&diff).unwrap();
        assert_eq!(got[0].len(), "x.rs:1: ".len() + 140);
    }

    #[test]
    fn plan_match_ignores_case() {
        let text = ["// ", "PROVISIONAL, Measure: a run"].concat();
        let diff = format!("+++ b/x.rs\n@@ -0,0 +1 @@\n+{text}\n");
        assert!(findings(&diff).unwrap().is_empty());
    }
}
