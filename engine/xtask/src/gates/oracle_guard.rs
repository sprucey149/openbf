//! The oracle guard (port of scripts/oracle_guard.py): keep builder sessions'
//! hands off the numbers and files the gates judge a change against.
//!
//! Two enforcement points share this file:
//!   1. The Claude Code PreToolUse hook. scripts/oracle_guard.sh runs the
//!      prebuilt binary (`cargo xtask oracle-guard install`) and DENIES when
//!      the binary is missing or fails. In an agent job (OPENBF_AGENT_JOB, or
//!      OPENBF_LOOP=1) a write to a protected path is denied with a message.
//!      A tripwire for an honest but hasty session, not a sandbox.
//!   2. The gates' `protect` group: `git diff <base>...HEAD` over the same
//!      paths; an undeclared change FAILS, a declared one is MOVED.
//!
//! Classes (matched anywhere in a path, so worktrees count too): goldens,
//! pcsx2 (references and capture data), parity, baselines (gates.toml and
//! loop_baselines), psref (bot_quality_ps2.json) and guards (the gate and
//! hook code, .claude/settings.json, the systemd user unit folders).
//!
//! The guard covers the named files and their folders, and the modules the
//! landing, export and gate code calls directly (CALLED_CODE: the no-Python
//! check, size report, util.rs, fidelity measures, PNG reader, and
//! guarded_commands.rs, which dispatches them). Modules those call in turn
//! are left to review. main.rs stays open so a new command needs no
//! approval; the selftest checks it keeps no arm for a guarded command.
//!
//! Bash commands that start work outside the job's sandbox are guards too:
//! systemd-run without --scope (a service the user manager starts, without
//! the job's read-only paths), systemctl --user start, enable and the like,
//! and busctl / dbus-send / gdbus calls naming the systemd manager. A scope
//! stays in the caller's sandbox and is allowed. Only command position
//! counts, so commit messages, heredoc bodies and grep patterns that name
//! them pass. Left to review: a script file or an interpreter (python, perl)
//! that starts a unit, a command name built at run time ($(...) or a
//! variable as the command), a runner not in sandbox.rs's wrapper list
//! (parallel, su -c, script -c and the like), and a nested scripts/agent_job.sh start
//! --lane land.
//!
//! Who may write: OPENBF_ORACLE_EDIT=1 in the harness environment; a `land`
//! lane job (every class but baselines); a card whose COMMITTED header says
//! `declares: oracle=<classes|any>` (or `goldens=`), or a gates.toml
//! [approvals.<CARD>] oracle entry.

use super::json::J;
use crate::util::usage;
use anyhow::Result;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub const CARDS: &str = "engine/artifacts/loop/cards/private";
pub const EXEMPT_JOBS: [&str; 1] = ["land"];

const DATA_EXT: &str = r"(?:png|mp4|csv|json|log|p2s|sav|state|ron|gz|zst|bin|dump)";
/// The files of engine/xtask/src/gates that were gates.py and oracle_guard.py.
const GATE_CODE: &str =
    "mod|groups|fidelity_gate|fidelity|goldens|plan|policy|state|exec|json|toml|oracle_guard|oracle_table|sandbox";
/// The files of engine/xtask/src/private/export that were export_public.py
/// (its tests stay open). A selftest checks every other file there is listed.
pub const EXPORT_CODE: &str = "mod|corpus|data|expat|message|num|pyjson|pyre|rules|svg|tree";
/// The files under engine/xtask/src that land, publish, export-public and the
/// gates call into directly. util.rs is guarded whole: it is small, shared
/// and rarely changed, and moving its helpers out would touch every tool.
const CALLED_CODE: &str = concat!(
    "check_no_python|guarded_commands|size_report|util|parity/png_io",
    "|fidelity/(?:mod|bot_quality|loop_spells|sweep_seeds)"
);
/// Python's `$` without MULTILINE: the end, or before a final newline.
const END: &str = r"\n?\z";

struct Rule {
    class: &'static str,
    rx: Regex,
    /// The goldens rule: what may follow engine/goldens/ (deps.toml,
    /// leak_deps.toml and README.md are configuration and prose).
    goldens: bool,
}

fn rules() -> &'static [Rule] {
    static R: OnceLock<Vec<Rule>> = OnceLock::new();
    R.get_or_init(|| {
        let r = |class, pat: String, goldens| Rule {
            class,
            rx: Regex::new(&pat).unwrap(),
            goldens,
        };
        vec![
            r("goldens", r"(?:^|/)engine/goldens/".to_string(), true),
            r("pcsx2", r"(?:^|/)engine/artifacts/pcsx2/ref/.+".to_string(), false),
            r(
                "pcsx2",
                format!(r"(?:^|/)engine/artifacts/pcsx2/(?:[^/]+/)*[^/]+\.{DATA_EXT}{END}"),
                false,
            ),
            r("parity", r"(?:^|/)engine/artifacts/loop/parity/.+".to_string(), false),
            r("baselines", format!(r"(?:^|/)engine/artifacts/loop/gates\.toml{END}"), false),
            r(
                "baselines",
                r"(?:^|/)engine/artifacts/lead_tmp/loop_baselines/.+".to_string(),
                false,
            ),
            r("psref", format!(r"(?:^|/)scripts/bot_quality_ps2\.json{END}"), false),
            r(
                "guards",
                format!(
                    r"(?:^|/)(?:scripts/(?:gates|oracle_guard|land)\.py|scripts/(?:claude_guard|oracle_guard)\.sh|\.claude/settings(?:\.local)?\.json){END}"
                ),
                false,
            ),
            // The Rust ports of gates.py and oracle_guard.py (their tests and
            // bake_versions stay open, as the Python ones were), and the
            // installed hook binaries and their pins (main's and each
            // worktree's git dir).
            r(
                "guards",
                format!(
                    r"(?:^|/)(?:engine/xtask/src/gates/(?:{GATE_CODE})\.rs|\.git/(?:worktrees/[^/]+/)?openbf-hooks/.+){END}"
                ),
                false,
            ),
            // The Rust ports of land.py and export_public.py: land, publish,
            // export-public, their dispatch and the export's data tables.
            r(
                "guards",
                format!(
                    r"(?:^|/)engine/xtask/src/private/(?:land\.rs|mod\.rs|export/(?:(?:{EXPORT_CODE})\.rs|[^/]+\.txt)){END}"
                ),
                false,
            ),
            // What land, publish, export and the gates call into directly:
            // the no-Python check, the map size report, util.rs, the
            // fidelity measures and the PNG reader (their *_tests stay open).
            r(
                "guards",
                format!(r"(?:^|/)engine/xtask/src/(?:{CALLED_CODE})\.rs{END}"),
                false,
            ),
            // The folders that hold them: a write through the folder (cp
            // into it, cp -r, git checkout REF -- on it, rm -r, mv it out
            // and back) reaches the guarded files. So do src and xtask
            // themselves, which hold util.rs and the no-Python check.
            r(
                "guards",
                format!(r"(?:^|/)engine/xtask/src/(?:gates|private(?:/export)?|fidelity|parity)/?{END}"),
                false,
            ),
            r("guards", format!(r"(?:^|/)engine/xtask(?:/src)?/?{END}"), false),
            // User unit files: a unit written there starts outside the job.
            r("guards", r"(?:^|/)\.(?:config|local/share)/systemd/.+".to_string(), false),
        ]
    })
}

pub fn all_classes() -> BTreeSet<String> {
    rules().iter().map(|r| r.class.to_string()).collect()
}

/// engine/goldens/<rest>: rest has a character before any newline and is not
/// one of the configuration files (Python's negative lookahead).
fn goldens_hit(rx: &Regex, p: &str) -> bool {
    static CONF: OnceLock<Regex> = OnceLock::new();
    let conf =
        CONF.get_or_init(|| Regex::new(r"^(?:(?:leak_)?deps\.toml|README\.md)\n?\z").unwrap());
    let mut at = 0;
    while let Some(m) = rx.find_at(p, at) {
        let rest = &p[m.end()..];
        if !rest.is_empty() && !rest.starts_with('\n') && !conf.is_match(rest) {
            return true;
        }
        at = m.start() + 1;
        while at < p.len() && !p.is_char_boundary(at) {
            at += 1;
        }
        if at > p.len() {
            break;
        }
    }
    false
}

fn rule_hit(rule: &Rule, p: &str) -> bool {
    if rule.goldens {
        goldens_hit(&rule.rx, p)
    } else {
        rule.rx.is_match(p)
    }
}

/// The protected class of a path, or None.
pub fn classify(path: &str) -> Option<&'static str> {
    static EXT: OnceLock<Regex> = OnceLock::new();
    let ext = EXT.get_or_init(|| Regex::new(&format!(r"\.[A-Za-z0-9]+/?{END}")).unwrap());
    let p = path.replace('\\', "/");
    // The directory itself counts (rm -r, git checkout --).
    let as_dir = format!("{}/_", p.trim_end_matches('/'));
    let dir_ok = !ext.is_match(&p);
    rules()
        .iter()
        .find(|r| rule_hit(r, &p) || (dir_ok && rule_hit(r, &as_dir)))
        .map(|r| r.class)
}

/// posixpath.normpath.
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let initial = if path.starts_with('/') {
        if path.starts_with("//") && !path.starts_with("///") {
            2
        } else {
            1
        }
    } else {
        0
    };
    let mut comps: Vec<&str> = Vec::new();
    for c in path.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (initial == 0 && comps.is_empty()) || comps.last() == Some(&"..") {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let out = "/".repeat(initial) + &comps.join("/");
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

fn is_abs(p: &str) -> bool {
    p.starts_with('/')
}

fn join(a: &str, b: &str) -> String {
    if is_abs(b) {
        b.to_string()
    } else if a.is_empty() || a.ends_with('/') {
        format!("{a}{b}")
    } else {
        format!("{a}/{b}")
    }
}

/// os.path.realpath (not strict): resolve the longest existing prefix.
pub fn realpath(path: &str) -> String {
    let abs = if is_abs(path) {
        normpath(path)
    } else {
        let cwd = std::env::current_dir()
            .map(|c| c.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| "/".into());
        normpath(&join(&cwd, path))
    };
    let parts: Vec<&str> = abs.split('/').filter(|c| !c.is_empty()).collect();
    for n in (0..=parts.len()).rev() {
        let head = format!("/{}", parts[..n].join("/"));
        if let Ok(real) = std::fs::canonicalize(&head) {
            let mut out = real.to_string_lossy().replace('\\', "/");
            for c in &parts[n..] {
                out = join(&out, c);
            }
            return out;
        }
    }
    abs
}

/// The class of a path as given, made absolute, and with symlinks resolved.
pub fn classify_any(path: &str, cwd: Option<&str>) -> Option<&'static str> {
    let mut cands = vec![path.to_string()];
    if let Some(cwd) = cwd.filter(|c| !c.is_empty()) {
        if !is_abs(path) {
            cands.push(join(cwd, path));
        }
    }
    let mut cands: Vec<String> = cands.iter().map(|c| normpath(c)).collect();
    let real: Vec<String> = cands.iter().map(|c| realpath(c)).collect();
    cands.extend(real);
    cands.iter().find_map(|c| classify(c))
}

// ---------- who is exempt / what a card declared ----------

pub fn committed_card(card: &str, root: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("show")
        .arg(format!("HEAD:{CARDS}/{card}.md"))
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

/// A maintainer approval: gates.toml [approvals.<CARD>] <key>.
pub fn approved(card: &str, key: &str, root: &Path) -> String {
    let Ok(t) = super::toml::load(&root.join("engine/artifacts/loop/gates.toml")) else {
        return String::new();
    };
    let Some(ap) = t.get("approvals") else {
        return String::new();
    };
    if !ap.is_table() {
        return String::new();
    }
    let Some(c) = ap.get(card) else {
        return String::new();
    };
    if !c.is_table() {
        return String::new();
    }
    match c.get(key) {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    }
}

pub fn declares_of(text: &str) -> String {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r"(?m)^declares:[ \t]*(.*)$").unwrap());
    rx.captures(text)
        .map(|c| super::policy::strip(&c[1]).to_string())
        .unwrap_or_default()
}

/// Classes a card's `declares:` frees: oracle=<a,b|any>; `goldens=` frees goldens.
pub fn oracle_declared(declares: &str) -> BTreeSet<String> {
    use super::policy::{split_ws, strip};
    let mut out = BTreeSet::new();
    for part in declares.split(';').map(strip).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        match strip(k) {
            "oracle" => {
                for x in split_ws(&v.replace(',', " ")) {
                    if x == "any" {
                        out.extend(all_classes());
                    } else {
                        out.insert(x);
                    }
                }
            }
            "goldens" if !strip(v).is_empty() => {
                out.insert("goldens".into());
            }
            _ => {}
        }
    }
    out
}

pub type Env = BTreeMap<String, String>;

fn env_get<'a>(env: &'a Env, k: &str) -> Option<&'a str> {
    env.get(k).map(String::as_str)
}

/// (job, card) of this session's agent job, or None outside one.
pub fn job_info(env: &Env) -> Option<(&'static str, Option<String>)> {
    if env_get(env, "OPENBF_AGENT_JOB").is_some_and(|v| !v.is_empty()) {
        let lane = env_get(env, "OPENBF_AGENT_LANE").unwrap_or("build");
        let job = if lane == "land" { "land" } else { "card" };
        return Some((job, env.get("OPENBF_CARD").cloned()));
    }
    None
}

/// The classes this session may write.
pub fn allowed_classes(env: &Env, root: &Path) -> BTreeSet<String> {
    if env_get(env, "OPENBF_ORACLE_EDIT") == Some("1") {
        return all_classes();
    }
    let job = job_info(env);
    if let Some((j, _)) = &job {
        if EXEMPT_JOBS.contains(j) {
            let mut ok = all_classes();
            if *j == "land" {
                // A landing session does not approve its own baselines.
                ok.remove("baselines");
            }
            return ok;
        }
    }
    let mut ok = BTreeSet::new();
    if let Some(cid) = job.and_then(|(_, c)| c).filter(|c| !c.is_empty()) {
        let ap = approved(&cid, "oracle", root);
        let extra = if ap.is_empty() {
            String::new()
        } else {
            format!("; oracle={ap}")
        };
        ok.extend(oracle_declared(
            &(declares_of(&committed_card(&cid, root)) + &extra),
        ));
    }
    ok
}

// ---------- the hook ----------

const DEST_ARG: [&str; 5] = ["cp", "mv", "install", "rsync", "ln"];
const ANY_ARG: [&str; 10] = [
    "tee", "rm", "rmdir", "truncate", "touch", "chmod", "chown", "unlink", "shred", "patch",
];
const GIT_WRITES: [&str; 13] = [
    "checkout",
    "restore",
    "rm",
    "apply",
    "mv",
    "stash",
    "reset",
    "clean",
    "am",
    "cherry-pick",
    "revert",
    "merge",
    "rebase",
];
const WRAPPERS: [&str; 6] = ["sudo", "env", "command", "time", "nohup", "flock"];
/// Plain readers: a command made only of these may name the hook folder or
/// its install (grep, git log, a commit message) without being refused.
const READERS: [&str; 10] = [
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "cat",
    "head",
    "tail",
    "wc",
    "sha256sum",
    "cmp",
];
const GIT_READS: [&str; 6] = ["log", "show", "diff", "status", "grep", "commit"];

/// Does the command only read? Every segment must be a plain reader, typed
/// by name (no path, no VAR= prefix, no wrapper), and the command must have
/// no redirect, substitution or background job. Anything unsure is false.
fn only_reads(cmd: &str, segments: &Regex) -> bool {
    let bad = ['>', '`'];
    if cmd.contains(bad) || cmd.contains("$(") || cmd.contains("<(") {
        return false;
    }
    if cmd.replace("&&", "").contains('&') {
        return false;
    }
    segments.split(cmd).all(|seg| {
        if super::policy::strip(seg).is_empty() {
            return true;
        }
        let Ok(t) = shlex_split(seg) else {
            return false;
        };
        let (verb, args) = match t.split_first() {
            Some((v, a)) => (v.as_str(), a),
            None => return true,
        };
        if verb == "git" {
            // No global options (-c, -C): the first word is the subcommand.
            let opens = ["--output", "-O", "--open-files-in-pager", "--ext-diff"];
            return args
                .first()
                .is_some_and(|s| GIT_READS.contains(&s.as_str()))
                && !args.iter().any(|a| opens.iter().any(|o| a.starts_with(o)));
        }
        // rg --pre runs a program on each file.
        READERS.contains(&verb) && !(verb == "rg" && args.iter().any(|a| a.starts_with("--pre")))
    })
}

/// shlex.split(s, posix=True) with whitespace_split; Err on an unclosed
/// quote or a trailing escape.
pub fn shlex_split(s: &str) -> Result<Vec<String>, String> {
    const WS: [char; 4] = [' ', '\t', '\r', '\n'];
    let mut out = Vec::new();
    let mut chars = s.chars();
    loop {
        // One token: state ' ' (between tokens), 'a' (word), a quote, or '\\'.
        let mut state = ' ';
        let mut escaped = ' ';
        let mut token = String::new();
        let mut quoted = false;
        let mut eof = false;
        loop {
            let next = chars.next();
            match state {
                ' ' => match next {
                    None => {
                        eof = true;
                        break;
                    }
                    Some(c) if WS.contains(&c) => {
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some('\\') => {
                        escaped = 'a';
                        state = '\\';
                    }
                    Some(c) if c == '\'' || c == '"' => state = c,
                    Some(c) => {
                        token.push(c);
                        state = 'a';
                    }
                },
                '\'' | '"' => {
                    quoted = true;
                    match next {
                        None => return Err("No closing quotation".into()),
                        Some(c) if c == state => state = 'a',
                        Some('\\') if state == '"' => {
                            escaped = state;
                            state = '\\';
                        }
                        Some(c) => token.push(c),
                    }
                }
                '\\' => match next {
                    None => return Err("No escaped character".into()),
                    Some(c) => {
                        if (escaped == '\'' || escaped == '"') && c != '\\' && c != escaped {
                            token.push('\\');
                        }
                        token.push(c);
                        state = escaped;
                    }
                },
                _ => match next {
                    None => {
                        eof = true;
                        break;
                    }
                    Some(c) if WS.contains(&c) => {
                        if !token.is_empty() || quoted {
                            break;
                        }
                        state = ' ';
                    }
                    Some(c) if c == '\'' || c == '"' => state = c,
                    Some('\\') => {
                        escaped = 'a';
                        state = '\\';
                    }
                    Some(c) => token.push(c),
                },
            }
        }
        if !token.is_empty() || quoted {
            out.push(token);
        }
        if eof {
            return Ok(out);
        }
    }
}

pub fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// [(class, token)] for each protected path a command WRITES (best effort).
pub fn bash_hits(cmd: &str, cwd: Option<&str>) -> Vec<(String, String)> {
    struct Rx {
        redirect: Regex,
        segments: Regex,
        assign: Regex,
        inplace: Regex,
        interp: Regex,
        writes: Regex,
        literal: Regex,
        install: Regex,
    }
    static RX: OnceLock<Rx> = OnceLock::new();
    // Python's \s also matches \x1c-\x1f.
    let rx = RX.get_or_init(|| Rx {
        redirect: Regex::new(r"(?:^|[^<>0-9&\s\x1c-\x1f]|[\s\x1c-\x1f])(?:\d?|&)>{1,2}\|?[\s\x1c-\x1f]*([^\s\x1c-\x1f;&|<>]+)").unwrap(),
        segments: Regex::new(r"\n|;|&&|\|\||\|").unwrap(),
        assign: Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*=.*\z").unwrap(),
        inplace: Regex::new(r"^-[A-Za-z]*i[A-Za-z]*[^\s\x1c-\x1f]*\z").unwrap(),
        interp: Regex::new(r"\b(?:python3?|perl|ruby|node)\b").unwrap(),
        writes: Regex::new(r#"open\([^)]*['"][wa]b?\+?['"]|write_text|write_bytes|\.write\(|shutil\.|os\.(?:remove|unlink|rename|replace)|\.unlink\(|to_csv|json\.dump|savefig|\.save\("#).unwrap(),
        literal: Regex::new(r#"['"]([^'"\s\x1c-\x1f;|&<>]*(?:engine/goldens|artifacts/pcsx2|loop/parity|gates\.toml|loop_baselines|bot_quality_ps2|scripts/(?:gates|land|oracle_guard)\.py|claude_guard|\.claude/settings|xtask/src/(?:gates/|private/|fidelity/|parity/png_io|check_no_python|guarded_commands|size_report|util\.rs))[^'"\s\x1c-\x1f;|&<>]*)['"]"#).unwrap(),
        install: Regex::new(r"oracle[-_]guard\b[^;&|\n]*\binstall\b").unwrap(),
    });
    let mut hits: Vec<(String, String)> = Vec::new();
    let hit = |hits: &mut Vec<(String, String)>, a: &str| {
        if let Some(k) = classify_any(a, cwd) {
            hits.push((k.to_string(), a.to_string()));
        }
    };
    if cmd.contains("OPENBF_ORACLE_EDIT") {
        hits.push((
            "guards".into(),
            "OPENBF_ORACLE_EDIT (set by the operator, never inside a command)".into(),
        ));
    }
    // A job never replaces a hook binary or pin, by name or by install (an
    // emptied env var would pass run()). Read-only commands may name them.
    if (cmd.contains("openbf-hooks") || rx.install.is_match(cmd)) && !only_reads(cmd, &rx.segments)
    {
        hits.push((
            "guards".into(),
            "the installed hook binary (oracle-guard install, openbf-hooks)".into(),
        ));
    }
    if let Some(why) = super::sandbox::unsandboxed_start(cmd) {
        hits.push(("guards".into(), why));
    }
    for m in rx.redirect.captures_iter(cmd) {
        let tok = &m[1];
        if let Some(k) = classify_any(tok.trim_matches(|c| c == '\'' || c == '"'), cwd) {
            hits.push((k.to_string(), tok.to_string()));
        }
    }
    for seg in rx.segments.split(cmd) {
        if super::policy::strip(seg).is_empty() {
            continue;
        }
        let mut t = shlex_split(seg).unwrap_or_else(|_| super::policy::split_ws(seg));
        while !t.is_empty() && (rx.assign.is_match(&t[0]) || WRAPPERS.contains(&t[0].as_str())) {
            t.remove(0);
        }
        if t.is_empty() {
            continue;
        }
        let verb = basename(&t[0]).to_string();
        let args = &t[1..];
        let paths: Vec<&String> = args
            .iter()
            .filter(|a| !a.starts_with('-') || a.contains('/'))
            .collect();
        if ANY_ARG.contains(&verb.as_str()) {
            for a in &paths {
                hit(&mut hits, a);
            }
        } else if DEST_ARG.contains(&verb.as_str()) {
            let mut tgt: Option<&String> = None;
            for (i, a) in args.iter().enumerate() {
                if (a == "-t" || a == "--target-directory") && i + 1 < args.len() {
                    tgt = Some(&args[i + 1]);
                }
            }
            if tgt.is_none() {
                tgt = paths.last().copied();
            }
            // Moving a protected path away modifies it too.
            let cand: Vec<&String> = if verb == "mv" {
                paths.clone()
            } else {
                tgt.into_iter().filter(|t| !t.is_empty()).collect()
            };
            for a in cand {
                hit(&mut hits, a);
            }
        } else if ["sed", "perl", "ruby"].contains(&verb.as_str())
            && args
                .iter()
                .any(|a| rx.inplace.is_match(a) || a.starts_with("--in-place"))
        {
            for a in &paths {
                hit(&mut hits, a);
            }
        } else if verb == "dd" {
            for a in args {
                if let Some(of) = a.strip_prefix("of=") {
                    if let Some(k) = classify_any(of, cwd) {
                        hits.push((k.to_string(), a.clone()));
                    }
                }
            }
        } else if verb == "git" && !args.is_empty() {
            let sub = args
                .iter()
                .find(|a| !a.starts_with('-'))
                .map(String::as_str)
                .unwrap_or("");
            if GIT_WRITES.contains(&sub) {
                for a in args {
                    hit(&mut hits, a);
                }
            }
        }
    }
    // An interpreter script that names a protected path and writes something.
    if rx.interp.is_match(cmd) && rx.writes.is_match(cmd) {
        for m in rx.literal.captures_iter(cmd) {
            hit(&mut hits, &m[1]);
        }
    }
    let mut seen = BTreeSet::new();
    hits.into_iter()
        .filter(|h| seen.insert(h.clone()))
        .collect()
}

/// A malformed payload (a field of the wrong type).
#[derive(Debug)]
pub struct BadPayload(pub String);

fn field<'a>(v: &'a serde_json::Value, k: &str) -> Option<&'a serde_json::Value> {
    v.get(k).filter(|x| !x.is_null())
}

fn opt_str<'a>(
    v: Option<&'a serde_json::Value>,
    what: &str,
) -> Result<Option<&'a str>, BadPayload> {
    match v {
        None => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(BadPayload(format!("{what} is not a string"))),
    }
}

pub fn tool_hits(
    name: &str,
    ti: &serde_json::Value,
    cwd: Option<&str>,
) -> Result<Vec<(String, String)>, BadPayload> {
    fn truthy(v: Option<&serde_json::Value>) -> Option<&serde_json::Value> {
        v.filter(|x| super::json::truthy(x))
    }
    match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let v = truthy(ti.get("file_path")).or_else(|| truthy(ti.get("notebook_path")));
            let p = opt_str(v, "file_path")?.unwrap_or("");
            if p.is_empty() {
                return Ok(Vec::new());
            }
            Ok(classify_any(p, cwd)
                .map(|k| vec![(k.to_string(), p.to_string())])
                .unwrap_or_default())
        }
        "Bash" => {
            let c = opt_str(ti.get("command"), "command")?.unwrap_or("");
            Ok(bash_hits(c, cwd))
        }
        _ => Ok(Vec::new()),
    }
}

/// Is the guard live for this session (an agent job or the loop, and not
/// switched off)? Outside it every payload is allowed unread.
pub fn active(env: &Env) -> bool {
    (env_get(env, "OPENBF_AGENT_JOB").is_some_and(|v| !v.is_empty())
        || env_get(env, "OPENBF_LOOP") == Some("1"))
        && env_get(env, "OPENBF_ORACLE_GUARD") != Some("0")
}

/// The deny reason for one hook payload, or None to allow.
pub fn decide(d: &serde_json::Value, env: &Env, root: &Path) -> Result<Option<String>, BadPayload> {
    if !active(env) {
        return Ok(None);
    }
    if !d.is_object() {
        return Err(BadPayload("payload is not an object".into()));
    }
    // A tool name that is not a string names no file tool: nothing to check.
    let name = field(d, "tool_name").and_then(|v| v.as_str()).unwrap_or("");
    let empty = serde_json::Value::Object(Default::default());
    let ti = match d.get("tool_input") {
        Some(v) if super::json::truthy(v) => {
            if !v.is_object() {
                return Err(BadPayload("tool_input is not an object".into()));
            }
            v
        }
        _ => &empty,
    };
    let cwd = opt_str(field(d, "cwd"), "cwd")?;
    let hits = tool_hits(name, ti, cwd)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let ok = allowed_classes(env, root);
    let bad: Vec<&(String, String)> = hits.iter().filter(|(k, _)| !ok.contains(k)).collect();
    if bad.is_empty() {
        return Ok(None);
    }
    let lines: Vec<String> = bad
        .iter()
        .take(4)
        .map(|(k, p)| format!("{p} [{k}]"))
        .collect();
    let classes: BTreeSet<&str> = bad.iter().map(|(k, _)| k.as_str()).collect();
    if bad.iter().all(|(_, p)| super::sandbox::is_sandbox_hit(p)) {
        return Ok(Some(format!(
            "openbf oracle guard: this would start work outside the job's sandbox ({}). Run cargo, the game and \
             heavy jobs under systemd-run --user --scope (a scope stays in the job's sandbox); a service or a started \
             user unit does not. Text that only names these commands (a commit message, a grep) is allowed; if this \
             card really needs a service, block it with `needs: maintainer`.",
            lines.join("; ")
        )));
    }
    Ok(Some(format!(
        "openbf oracle guard: this would change the yardstick the gates judge against ({}). A builder session does \
         not rewrite goldens, PS2 references, parity scores, gates.toml baselines or the gate/hook code. If this card really \
         must, block it with `needs: maintainer` and ask for `[approvals.<CARD>] oracle = \"{}\"` in \
         engine/artifacts/loop/gates.toml (the planner or the maintainer adds it; a card header is not read); re-baselines go through cargo xtask land. Not for you to work around \
         (AGENTS.md and engine/xtask/src/gates/oracle_guard.rs).",
        lines.join("; "),
        classes.into_iter().collect::<Vec<_>>().join(",")
    )))
}

/// The hook's stdout for a deny reason.
pub fn deny_json(why: &str) -> String {
    J::Obj(vec![(
        "hookSpecificOutput".into(),
        J::Obj(vec![
            ("hookEventName".into(), J::s("PreToolUse")),
            ("permissionDecision".into(), J::s("deny")),
            ("permissionDecisionReason".into(), J::s(why)),
        ]),
    )])
    .dumps(None, false)
}

pub fn process_env() -> Env {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// What the hook prints to allow. scripts/oracle_guard.sh accepts only this
/// or a deny_json line; anything else (empty output included) denies.
pub const ALLOW: &str = "{}";

/// The hook: the payload on stdin, a deny on stdout. In a guarded session a
/// payload that is not JSON (or JSON serde cannot read, such as NaN or
/// 1e400, which Python read and judged) is denied; outside one, or when the
/// payload is empty, it is allowed as before. A malformed payload is an error
/// (exit 1), which scripts/oracle_guard.sh turns into a deny.
pub fn hook(input: &str, env: &Env, root: &Path) -> Result<Option<String>, BadPayload> {
    let Ok(d) = serde_json::from_str::<serde_json::Value>(input) else {
        if active(env) && !input.trim().is_empty() {
            return Ok(Some(deny_json(
                "openbf oracle guard: the hook payload is not JSON this guard can read; refusing.",
            )));
        }
        return Ok(None);
    };
    Ok(decide(&d, env, root)?.map(|why| deny_json(&why)))
}

// ---------- the gates' half ----------

/// {class: [paths]} the tree's HEAD changed since base (three-dot).
pub fn changed_by_class(tree: &Path, base: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(tree)
        .args(["diff", "--name-only", &format!("{base}...HEAD")])
        .output()
        .map_err(|e| {
            format!(
                "git -C {} diff --name-only {base}...HEAD unavailable: {e}",
                tree.display()
            )
        })?;
    if !out.status.success() {
        return Err(format!(
            "git -C {} diff --name-only {base}...HEAD failed ({}): {}",
            tree.display(),
            out.status.code().unwrap_or(-1),
            super::policy::strip(&String::from_utf8_lossy(&out.stderr))
        ));
    }
    let mut res: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in super::policy::split_ws(&String::from_utf8_lossy(&out.stdout)) {
        if let Some(k) = classify(&f) {
            res.entry(k.to_string()).or_default().push(f);
        }
    }
    Ok(res)
}

/// The card this gates run belongs to: OPENBF_CARD, else the card whose
/// `branch:` is the tree's branch; with its declared oracle classes.
pub fn card_declares_for(
    env: &Env,
    tree: Option<&Path>,
    root: &Path,
) -> (Option<String>, BTreeSet<String>) {
    let mut cid = job_info(env).and_then(|(_, c)| c).filter(|c| !c.is_empty());
    if cid.is_none() {
        if let Some(tree) = tree {
            let br = super::plan::git(tree, &["rev-parse", "--abbrev-ref", "HEAD"]).1;
            static RX: OnceLock<Regex> = OnceLock::new();
            let rx = RX.get_or_init(|| Regex::new(r"(?m)^branch:[ \t]*(\S+)").unwrap());
            let mut names: Vec<String> = std::fs::read_dir(root.join(CARDS))
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            for f in names.iter().filter(|f| f.ends_with(".md")) {
                let bytes = std::fs::read(root.join(CARDS).join(f)).unwrap_or_default();
                let text: String = String::from_utf8_lossy(&bytes).chars().take(4000).collect();
                if rx.captures(&text).is_some_and(|m| m[1] == *br) {
                    cid = Some(f[..f.len() - 3].to_string());
                    break;
                }
            }
        }
    }
    let Some(cid) = cid else {
        return (None, BTreeSet::new());
    };
    let ap = approved(&cid, "oracle", root);
    let extra = if ap.is_empty() {
        String::new()
    } else {
        format!("; oracle={ap}")
    };
    let ok = oracle_declared(&(declares_of(&committed_card(&cid, root)) + &extra));
    (Some(cid), ok)
}

// ---------- CLI ----------

pub const HELP: &str = "\
oracle-guard hook [--root DIR]                    PreToolUse hook: payload on stdin, a deny on stdout
oracle-guard check PATH...                        which protected class each path is in (exit 1 if any)
oracle-guard changed BASE [TREE]                  protected paths changed since BASE, by class
oracle-guard selftest                             the hook's allow/deny table
oracle-guard install [--tree WORKTREE]            copy this binary into the tree's own git dir
                                                  (<git dir>/openbf-hooks/xtask) and pin its sha256 in
                                                  the main checkout's .git/openbf-hooks/pins/; the tree
                                                  is the main checkout unless named (main checkout
                                                  only, never in an agent job); it also removes
                                                  the pins of worktrees git no longer has";

fn git_dir(tree: &Path, flag: &str) -> Result<PathBuf> {
    let out = crate::util::git(
        tree,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            flag.into(),
        ],
    )?;
    let p = PathBuf::from(out.trim());
    Ok(p.canonicalize().unwrap_or(p))
}

/// Is root the main worktree (its git dir is the common dir)?
pub fn is_main_worktree(root: &Path) -> Result<bool> {
    Ok(git_dir(root, "--git-dir")? == git_dir(root, "--git-common-dir")?)
}

/// (binary, pin) for a tree. Each tree runs its own copy from its own git
/// dir, so replacing one reaches no other tree. The pins all sit in the main
/// checkout's git dir: pins/main.sha256, or pins/wt-<name>.sha256 for the
/// worktree whose git dir is .git/worktrees/<name>. scripts/oracle_guard.sh
/// computes the same two paths.
pub fn hook_paths(tree: &Path) -> Result<(PathBuf, PathBuf)> {
    let gd = git_dir(tree, "--git-dir")?;
    let common = git_dir(tree, "--git-common-dir")?;
    let id = if gd == common {
        "main".to_string()
    } else {
        format!(
            "wt-{}",
            gd.file_name().unwrap_or_default().to_string_lossy()
        )
    };
    let bin = gd
        .join("openbf-hooks")
        .join(format!("xtask{}", std::env::consts::EXE_SUFFIX));
    let pin = common
        .join("openbf-hooks")
        .join("pins")
        .join(format!("{id}.sha256"));
    Ok((bin, pin))
}

/// Copy src to bin and write its sha256 to pin, each through a temp file and
/// a rename. Returns the hash.
pub fn install_to(src: &Path, bin: &Path, pin: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    std::fs::create_dir_all(bin.parent().unwrap())?;
    std::fs::create_dir_all(pin.parent().unwrap())?;
    let tmp = bin.with_extension("tmp");
    // A child cp: the hook is run right after (see util::copy_exe).
    crate::util::copy_exe(src, &tmp)?;
    let sum = format!("{:x}", Sha256::digest(std::fs::read(&tmp)?));
    std::fs::rename(&tmp, bin)?;
    let ptmp = pin.with_extension("tmp");
    std::fs::write(&ptmp, format!("{sum}\n"))?;
    std::fs::rename(&ptmp, pin)?;
    Ok(sum)
}

/// Delete the pins of worktrees git no longer has (pins/wt-<name>.sha256
/// with no <common>/worktrees/<name>), so a later worktree of that name
/// starts unpinned. Returns the pin names removed.
pub fn prune_pins(common: &Path) -> Result<Vec<String>> {
    let pins = common.join("openbf-hooks").join("pins");
    let Ok(dir) = std::fs::read_dir(&pins) else {
        return Ok(Vec::new());
    };
    let mut gone = Vec::new();
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(wt) = name
            .strip_prefix("wt-")
            .and_then(|n| n.strip_suffix(".sha256"))
        else {
            continue;
        };
        if !wt.is_empty() && !common.join("worktrees").join(wt).is_dir() {
            std::fs::remove_file(e.path())?;
            gone.push(name);
        }
    }
    gone.sort();
    Ok(gone)
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        args.push("hook".into());
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "hook" => {
            let mut a = crate::util::Args::new(args);
            let root = a
                .value("--root")?
                .map(PathBuf::from)
                .unwrap_or_else(crate::util::repo_root);
            a.positional(0, "")?;
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes)?;
            // Bytes that are not UTF-8 are read with replacement characters.
            let input = String::from_utf8_lossy(&bytes);
            match hook(&input, &process_env(), &root) {
                Ok(Some(out)) => {
                    println!("{out}");
                    Ok(0)
                }
                Ok(None) => {
                    println!("{ALLOW}");
                    Ok(0)
                }
                Err(BadPayload(e)) => {
                    eprintln!("oracle-guard: malformed hook payload: {e}");
                    Ok(1)
                }
            }
        }
        "check" => {
            let mut rc = 0;
            for p in args {
                let k = classify_any(&p, None);
                println!("{:10} {p}", k.unwrap_or("-"));
                rc |= k.is_some() as i32;
            }
            Ok(rc)
        }
        "changed" => {
            let pos = args;
            if pos.is_empty() {
                return usage(format!("usage:\n{HELP}"));
            }
            let tree = pos
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(crate::util::repo_root);
            match changed_by_class(&tree, &pos[0]) {
                Ok(r) => {
                    let j = J::Obj(r.iter().map(|(k, v)| (k.clone(), J::strs(v))).collect());
                    println!("{}", j.dumps(Some(1), false));
                    Ok(if r.is_empty() { 0 } else { 1 })
                }
                Err(e) => {
                    eprintln!("{e}");
                    Ok(1)
                }
            }
        }
        "selftest" => {
            let (text, bad) = super::oracle_table::selftest(&crate::util::repo_root());
            print!("{text}");
            Ok(if bad == 0 { 0 } else { 1 })
        }
        "install" => {
            let mut a = crate::util::Args::new(args);
            let tree = a.value("--tree")?;
            a.positional(0, "")?;
            let root = crate::util::repo_root();
            // The installed binary is the hook itself: class guards.
            let env = process_env();
            if active(&env) && !allowed_classes(&env, &root).contains("guards") {
                eprintln!(
                    "oracle-guard: an agent job may not replace the hook binary (class guards)"
                );
                return Ok(1);
            }
            // The pins live in main's git dir: install only from main's tree.
            if !is_main_worktree(&root)? {
                eprintln!(
                    "oracle-guard: install only from the main checkout, not the worktree {}",
                    root.display()
                );
                return Ok(1);
            }
            let tree = tree.map(PathBuf::from).unwrap_or_else(|| root.clone());
            if git_dir(&tree, "--git-common-dir")? != git_dir(&root, "--git-common-dir")? {
                eprintln!(
                    "oracle-guard: {} is not a worktree of {}",
                    tree.display(),
                    root.display()
                );
                return Ok(1);
            }
            let (bin, pin) = hook_paths(&tree)?;
            let sum = install_to(&std::env::current_exe()?, &bin, &pin)?;
            println!("oracle-guard: installed {} (sha256 {sum})", bin.display());
            for p in prune_pins(&git_dir(&root, "--git-common-dir")?)? {
                println!("oracle-guard: removed the stale pin {p}");
            }
            Ok(0)
        }
        _ => usage(format!(
            "unknown oracle-guard command {cmd}\nusage:\n{HELP}"
        )),
    }
}
