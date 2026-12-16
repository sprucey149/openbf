//! The oracle guard's sandbox rule: does a Bash command start work outside
//! the agent job's sandbox (a systemd-run service, a started user unit)?
//! Only words in command position count; quoted text, heredoc bodies and
//! the arguments of other commands are data. See oracle_guard.rs.

use super::oracle_guard::{basename, shlex_split};
use regex::Regex;
use std::sync::OnceLock;

/// systemd-run options that take the next word as their value.
const RUN_VALUE_LONG: [&str; 26] = [
    "--host",
    "--machine",
    "--unit",
    "--property",
    "--description",
    "--slice",
    "--expand-environment",
    "--service-type",
    "--uid",
    "--gid",
    "--nice",
    "--working-directory",
    "--root-directory",
    "--setenv",
    "--json",
    "--job-mode",
    "--background",
    "--path-property",
    "--socket-property",
    "--timer-property",
    "--on-active",
    "--on-boot",
    "--on-startup",
    "--on-unit-active",
    "--on-unit-inactive",
    "--on-calendar",
];
const RUN_VALUE_SHORT: &str = "HMupE";
/// systemctl --user verbs that start, load or change a unit.
const CTL_STARTS: [&str; 16] = [
    "start",
    "restart",
    "reload-or-restart",
    "try-restart",
    "try-reload-or-restart",
    "enable",
    "reenable",
    "link",
    "edit",
    "set-property",
    "set-environment",
    "import-environment",
    "revert",
    "preset",
    "unmask",
    "isolate",
];

/// Every sandbox deny reason ends in this; decide() words those apart.
pub const OUTSIDE: &str = "outside the job's sandbox";

/// A deny hit that is about the sandbox: a start reason, or a path in the
/// systemd user unit folders.
pub fn is_sandbox_hit(p: &str) -> bool {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(r"\.(?:config|local/share)/systemd/").unwrap());
    p.ends_with(&format!("{OUTSIDE})")) || rx.is_match(p)
}

/// systemd-run's options: (has --scope, index of its command).
fn run_opts(words: &[String]) -> (bool, usize) {
    let (mut scope, mut skip) = (false, false);
    for (i, w) in words.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if w == "--" {
            return (scope, i + 1);
        }
        if !w.starts_with('-') {
            return (scope, i);
        }
        match w.as_str() {
            "--scope" | "-h" | "--help" | "--version" => scope = true,
            _ if w.starts_with("--") => {
                skip = !w.contains('=') && RUN_VALUE_LONG.contains(&w.as_str())
            }
            _ => {
                // A short cluster: a value letter takes the rest, or the next word.
                let tail = &w[1..];
                if let Some(i) = tail.find(|c| RUN_VALUE_SHORT.contains(c)) {
                    skip = i + 1 == tail.len();
                }
            }
        }
    }
    (scope, words.len())
}

/// systemctl's arguments: a reason when they start or change a user unit.
fn ctl_start(args: &[String]) -> Option<String> {
    if !args.iter().any(|w| w == "--user") {
        return None;
    }
    let v = args.iter().find(|w| CTL_STARTS.contains(&w.as_str()))?;
    Some(format!("systemctl --user {v} (a unit {OUTSIDE})"))
}

/// The fallback when a shell reads its script from stdin (a pipe or a
/// heredoc into bash): any mention of the names counts, read to the end of
/// its segment.
fn mentions_start(cmd: &str) -> Option<String> {
    static RX: OnceLock<(Regex, Regex)> = OnceLock::new();
    let (rx, segments) = RX.get_or_init(|| {
        (
            Regex::new(r"(?:^|[^A-Za-z0-9_.-])(systemd-run|systemctl)(?:[^A-Za-z0-9_.-]|$)")
                .unwrap(),
            Regex::new(r"\n|;|&&|\|\||\|").unwrap(),
        )
    });
    let mut at = 0;
    while let Some(m) = rx.captures_at(cmd, at) {
        let name = m.get(1).unwrap();
        at = name.end();
        let rest = segments.split(&cmd[name.end()..]).next().unwrap_or("");
        let words: Vec<String> = super::policy::split_ws(rest)
            .into_iter()
            .map(|w| w.trim_matches(|c| c == '\'' || c == '"').to_string())
            .filter(|w| !w.is_empty())
            .collect();
        let why = if name.as_str() == "systemctl" {
            ctl_start(&words)
        } else if !run_opts(&words).0 {
            Some(format!("systemd-run without --scope (a service {OUTSIDE})"))
        } else {
            None
        };
        if why.is_some() {
            return why;
        }
    }
    None
}

/// Shells whose -c string is a command line.
const SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "ksh"];
/// Shell long options that take the next word as their value.
const SHELL_VALUE_LONG: [&str; 2] = ["--rcfile", "--init-file"];
/// Shell words that may come before a command.
const KEYWORDS: [&str; 12] = [
    "!", "{", "}", "if", "then", "elif", "else", "while", "until", "do", "function", "coproc",
];

/// A prefix command that runs the rest of its words.
struct Wrap {
    /// Short options that take a value.
    short: &'static str,
    /// Long options that take the next word as their value.
    long: &'static [&'static str],
    /// Positional words before the command.
    pos: usize,
    /// The command is its words joined into one line for a shell.
    joined: bool,
}

fn wrapper(verb: &str) -> Option<Wrap> {
    let w = |short, long, pos, joined| Wrap {
        short,
        long,
        pos,
        joined,
    };
    Some(match verb {
        "sudo" | "doas" => w(
            "ugCDhprtUTR",
            &[
                "--user",
                "--group",
                "--close-from",
                "--chdir",
                "--host",
                "--prompt",
                "--role",
                "--type",
                "--other-user",
                "--command-timeout",
                "--chroot",
            ][..],
            0,
            false,
        ),
        "env" => w("uCS", &["--unset", "--chdir"][..], 0, false),
        "nice" => w("n", &["--adjustment"][..], 0, false),
        "timeout" => w("sk", &["--signal", "--kill-after"][..], 1, false),
        "flock" => w(
            "wE",
            &["--wait", "--timeout", "--conflict-exit-code"][..],
            1,
            false,
        ),
        "ionice" => w(
            "cnpPtu",
            &["--class", "--classdata", "--pid", "--pgid", "--uid"][..],
            0,
            false,
        ),
        "stdbuf" => w("ioe", &["--input", "--output", "--error"][..], 0, false),
        "xargs" => w(
            "InPdELsa",
            &[
                "--arg-file",
                "--delimiter",
                "--max-args",
                "--max-procs",
                "--max-chars",
                "--process-slot-var",
            ][..],
            0,
            false,
        ),
        "taskset" | "chrt" | "chroot" => w("", &[][..], 1, false),
        "exec" => w("a", &[][..], 0, false),
        "strace" | "ltrace" => w(
            "abeEIoOpPsSuUXAnD",
            &[
                "--output",
                "--attach",
                "--env",
                "--user",
                "--string-limit",
                "--trace-path",
                "--columns",
            ][..],
            0,
            false,
        ),
        "watch" => w("nq", &["--interval", "--equexit"][..], 0, true),
        // ssh HOST COMMAND: the command runs there as one line (the same user
        // manager for localhost).
        "ssh" => w("BbcDEeFIiJLlmOoPpQRSWw", &[][..], 1, true),
        "nohup" | "setsid" | "command" | "builtin" | "time" | "unbuffer" | "catchsegv"
        | "pkexec" | "unshare" | "systemd-inhibit" | "nsenter" => w("", &[][..], 0, false),
        _ => return None,
    })
}

/// Read state for one hook command.
struct Reader {
    /// A shell runs a script from stdin somewhere in the command.
    stdin_shell: bool,
}

impl Reader {
    /// One command line: its heredoc bodies and quoted text are data, its
    /// substitutions and the -c strings of shells are commands.
    fn line(&mut self, cmd: &str, depth: usize) -> Option<String> {
        if depth > 16 {
            return Some(format!(
                "a command nested too deep to read (it may start work {OUTSIDE})"
            ));
        }
        let (text, subs) = split_line(cmd);
        for s in subs {
            if let Some(why) = self.line(&s, depth + 1) {
                return Some(why);
            }
        }
        for seg in text {
            let words = shlex_split(&seg).unwrap_or_else(|_| {
                super::policy::split_ws(&seg)
                    .into_iter()
                    .map(|w| w.trim_matches(|c| c == '\'' || c == '"').to_string())
                    .collect()
            });
            if let Some(why) = self.words(&words, depth) {
                return Some(why);
            }
        }
        None
    }

    /// One simple command, already split into words.
    fn words(&mut self, w: &[String], depth: usize) -> Option<String> {
        let mut i = 0;
        let verb = loop {
            let word = w.get(i)?;
            if KEYWORDS.contains(&word.as_str()) || is_assign(word) {
                // function NAME and coproc NAME { name a body, not a command.
                let named = word == "function"
                    || (word == "coproc" && w.get(i + 2).is_some_and(|b| b == "{"));
                i += if named { 2 } else { 1 };
                continue;
            }
            if word.starts_with(['<', '>'])
                || (word.starts_with(|c: char| c.is_ascii_digit()) && word.contains(['<', '>']))
            {
                // A redirect; a bare operator takes the next word.
                i += if word
                    .trim_start_matches(|c: char| c.is_ascii_digit() || "<>&|".contains(c))
                    .is_empty()
                {
                    2
                } else {
                    1
                };
                continue;
            }
            let verb = basename(word);
            let Some(wrap) = wrapper(verb) else {
                break verb;
            };
            if verb == "command" && w.get(i + 1).is_some_and(|o| o == "-v" || o == "-V") {
                return None;
            }
            i += 1;
            while let Some(o) = w.get(i) {
                if o == "--" {
                    i += 1;
                    break;
                }
                if verb == "env" && is_assign(o) {
                    i += 1;
                    continue;
                }
                if !o.starts_with('-') || o == "-" {
                    break;
                }
                if verb == "env" && (o == "-S" || o.starts_with("--split-string")) {
                    // env -S runs its string as a command line.
                    let s = o
                        .split_once('=')
                        .map(|(_, v)| v.to_string())
                        .or_else(|| w.get(i + 1).cloned());
                    return self.line(&s.unwrap_or_default(), depth + 1);
                }
                let last = o.chars().last().unwrap_or(' ');
                let long_val = wrap.long.contains(&o.as_str());
                i += if long_val
                    || (!o.starts_with("--") && o.len() == 2 && wrap.short.contains(last))
                {
                    2
                } else {
                    1
                };
            }
            i += wrap.pos;
            if wrap.joined {
                return self.line(&w[i.min(w.len())..].join(" "), depth + 1);
            }
            if verb == "flock" && w.get(i).is_some_and(|o| o == "-c" || o == "--command") {
                return self.line(w.get(i + 1).map(String::as_str).unwrap_or(""), depth + 1);
            }
        };
        let args = &w[i + 1..];
        match verb {
            "systemd-run" => {
                let (scope, at) = run_opts(args);
                if !scope {
                    return Some(format!("systemd-run without --scope (a service {OUTSIDE})"));
                }
                self.words(&args[at..], depth + 1)
            }
            "systemctl" => ctl_start(args),
            "busctl" | "dbus-send" | "gdbus"
                if args.iter().any(|a| a.contains("org.freedesktop.systemd1")) =>
            {
                Some(format!("{verb} to the systemd manager (a unit {OUTSIDE})"))
            }
            "eval" => self.line(&args.join(" "), depth + 1),
            "find" => {
                let mut k = 0;
                while k < args.len() {
                    if ["-exec", "-execdir", "-ok", "-okdir"].contains(&args[k].as_str()) {
                        let end = args[k + 1..]
                            .iter()
                            .position(|a| a == ";" || a == "+")
                            .map_or(args.len(), |e| k + 1 + e);
                        if let Some(why) = self.words(&args[k + 1..end], depth + 1) {
                            return Some(why);
                        }
                        k = end;
                    }
                    k += 1;
                }
                None
            }
            _ if SHELLS.contains(&verb) => {
                // bash [opts] -c STRING; with no -c and no script, stdin is the script.
                let mut k = 0;
                let mut c = false;
                while let Some(o) = args.get(k) {
                    if o == "--" || !o.starts_with(['-', '+']) {
                        break;
                    }
                    let short = !o.starts_with("--");
                    c |= short && o.contains('c');
                    // -o NAME and -O NAME take a value, also at the end of a
                    // cluster (-euo pipefail); so do --rcfile and --init-file.
                    let value = if short {
                        o.ends_with(['o', 'O'])
                    } else {
                        SHELL_VALUE_LONG.contains(&o.as_str())
                    };
                    k += if value { 2 } else { 1 };
                }
                if c {
                    return self.line(args.get(k).map(String::as_str).unwrap_or(""), depth + 1);
                }
                if args.get(k).is_none_or(|o| o == "-" || o == "--")
                    || args.iter().any(|o| o == "-s")
                {
                    self.stdin_shell = true;
                }
                None
            }
            _ => None,
        }
    }
}

fn is_assign(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Split a command line into its simple-command segments (on unquoted
/// ; & | newlines and parentheses) with heredoc bodies dropped; and list the
/// substitutions ($(...), backticks, <(...)) found outside single quotes,
/// heredoc bodies with an unquoted delimiter included.
fn split_line(cmd: &str) -> (Vec<String>, Vec<String>) {
    let c: Vec<char> = cmd.chars().collect();
    let (mut segs, mut subs) = (Vec::new(), Vec::new());
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    // Heredocs opened on this line: (delimiter, body may substitute, strip tabs).
    let mut pending: Vec<(String, bool, bool)> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if quote == Some('\'') {
            cur.push(ch);
            if ch == '\'' {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            if let Some(&n) = c.get(i + 1) {
                cur.push(n);
            }
            i += 2;
            continue;
        }
        // Arithmetic, $(( )) or (( )): no heredocs inside. Its words are
        // read as commands too, for bash's nested-subshell fallback.
        let a = if ch == '$' { i + 1 } else { i };
        if (ch == '$' || (ch == '(' && quote.is_none()))
            && c.get(a) == Some(&'(')
            && c.get(a + 1) == Some(&'(')
        {
            let (body, end) = arith_body(&c, a);
            let (s, b) = split_line(&body.replace("<<", "  "));
            subs.extend(s);
            subs.extend(b);
            if ch == '$' {
                cur.push_str(" _ ");
            } else {
                segs.push(std::mem::take(&mut cur));
            }
            i = end;
            continue;
        }
        // A substitution, in or out of double quotes.
        let open = (ch == '$' || (quote.is_none() && (ch == '<' || ch == '>')))
            && c.get(i + 1) == Some(&'(');
        if open || ch == '`' {
            let (body, end) = if ch == '`' {
                tick_body(&c, i + 1)
            } else {
                paren_body(&c, i + 2)
            };
            subs.push(body);
            cur.push_str(" _ ");
            i = end;
            continue;
        }
        if quote == Some('"') {
            cur.push(ch);
            if ch == '"' {
                quote = None;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '<' if c.get(i + 1) == Some(&'<') && c.get(i + 2) != Some(&'<') => {
                let (word, quoted, strip, end) = heredoc_word(&c, i + 2);
                if !word.is_empty() {
                    pending.push((word, !quoted, strip));
                }
                cur.push(' ');
                i = end;
                continue;
            }
            '#' if cur.is_empty() || cur.ends_with(char::is_whitespace) => {
                // A comment, to the end of its line.
                i = c[i..]
                    .iter()
                    .position(|&x| x == '\n')
                    .map_or(c.len(), |e| i + e);
                continue;
            }
            '\n' => {
                segs.push(std::mem::take(&mut cur));
                i += 1;
                for (word, live, strip) in std::mem::take(&mut pending) {
                    let (body, end) = skip_body(&c, i, &word, strip);
                    i = end;
                    if live {
                        subs.extend(split_line(&format!("\"{}\"", body.replace('"', "'"))).1);
                    }
                }
                continue;
            }
            ';' | '&' | '|' | '(' | ')' => segs.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
        i += 1;
    }
    segs.push(cur);
    (
        segs.into_iter().filter(|s| !s.trim().is_empty()).collect(),
        subs,
    )
}

/// A heredoc delimiter at c[i..]: (word, quoted, strip tabs, end index).
fn heredoc_word(c: &[char], mut i: usize) -> (String, bool, bool, usize) {
    let strip = c.get(i) == Some(&'-');
    if strip {
        i += 1;
    }
    while c.get(i).is_some_and(|x| *x == ' ' || *x == '\t') {
        i += 1;
    }
    let (mut word, mut quoted, mut q) = (String::new(), false, None);
    while let Some(&x) = c.get(i) {
        match (q, x) {
            (None, '\'' | '"') => {
                q = Some(x);
                quoted = true;
            }
            (Some(o), _) if o == x => q = None,
            (None, '\\') => quoted = true,
            (None, _) if x.is_whitespace() || ";&|<>()".contains(x) => break,
            _ => word.push(x),
        }
        i += 1;
    }
    (word, quoted, strip, i)
}

/// The text of $( ... ) from c[start..] to its closing paren, and the index
/// after it. Heredoc bodies inside are skipped, as bash does.
fn paren_body(c: &[char], start: usize) -> (String, usize) {
    let (mut depth, mut q, mut i) = (1, None, start);
    let mut pending: Vec<(String, bool)> = Vec::new();
    while let Some(&x) = c.get(i) {
        match (q, x) {
            (None, '\'' | '"') => q = Some(x),
            (Some(o), _) if o == x => q = None,
            (Some('\''), _) => {}
            (_, '\\') => i += 1,
            (None, '<') if c.get(i + 1) == Some(&'<') && c.get(i + 2) != Some(&'<') => {
                let (word, _, strip, end) = heredoc_word(c, i + 2);
                if !word.is_empty() {
                    pending.push((word, strip));
                }
                i = end;
                continue;
            }
            (None, '\n') if !pending.is_empty() => {
                i += 1;
                for (word, strip) in std::mem::take(&mut pending) {
                    i = skip_body(c, i, &word, strip).1;
                }
                continue;
            }
            (None, '(') if c.get(i + 1) == Some(&'(') => {
                i = arith_body(c, i).1;
                continue;
            }
            (None, '#') if i == start || c[i - 1].is_whitespace() || ";&|(".contains(c[i - 1]) => {
                i = c[i..]
                    .iter()
                    .position(|&x| x == '\n')
                    .map_or(c.len(), |e| i + e);
                continue;
            }
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return (c[start..i].iter().collect(), i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (c[start.min(c.len())..].iter().collect(), c.len())
}

/// The body of arithmetic (( ... )) opening at c[i], and the index after it.
fn arith_body(c: &[char], i: usize) -> (String, usize) {
    let mut depth = 0;
    for (k, &x) in c.iter().enumerate().skip(i) {
        match x {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (c[(i + 2).min(k)..k].iter().collect(), k + 1);
                }
            }
            _ => {}
        }
    }
    (c[(i + 2).min(c.len())..].iter().collect(), c.len())
}

/// A heredoc body from c[i..] up to its delimiter line: (body, index after).
fn skip_body(c: &[char], mut i: usize, word: &str, strip: bool) -> (String, usize) {
    let mut body = String::new();
    while i < c.len() {
        let end = c[i..]
            .iter()
            .position(|&x| x == '\n')
            .map_or(c.len(), |e| i + e);
        let l: String = c[i..end].iter().collect();
        i = end + 1;
        if (if strip {
            l.trim_start_matches('\t')
        } else {
            l.as_str()
        }) == word
        {
            break;
        }
        body.push_str(&l);
        body.push('\n');
    }
    (body, i.min(c.len()))
}

/// The text of a backtick substitution from c[i..], and the index after it.
fn tick_body(c: &[char], start: usize) -> (String, usize) {
    let mut i = start;
    while let Some(&x) = c.get(i) {
        if x == '\\' {
            i += 2;
            continue;
        }
        if x == '`' {
            return (c[start..i].iter().collect(), i + 1);
        }
        i += 1;
    }
    (c[start.min(c.len())..].iter().collect(), c.len())
}

/// A reason when the command starts work outside the job's sandbox: a
/// systemd-run service (no --scope before its command), systemctl --user
/// starting or changing a unit, or a D-Bus call to the systemd manager.
/// Only words in command position count (after env assignments, wrappers
/// such as nice, timeout, env or sudo, inside a scope's command, a bash -c
/// string, eval or a substitution); quoted text, heredoc bodies and the
/// arguments of other commands are data. A shell reading its script from
/// stdin falls back to counting every mention.
pub fn unsandboxed_start(cmd: &str) -> Option<String> {
    let mut r = Reader { stdin_shell: false };
    let why = r.line(cmd, 0);
    if why.is_none() && r.stdin_shell {
        return mentions_start(cmd);
    }
    why
}
