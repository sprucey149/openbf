//! check-no-python: the repository holds no Python and runs none.
//!
//! Fails when git tracks a Python file (.py, .pyw, .pyi, .pyx, .pxd, .pyc,
//! .pyo, .ipynb, pyproject.toml, requirements*.txt and the like, any case),
//! or when a tracked script, workflow, hook, Dockerfile, cargo alias, agent
//! skill or Rust source runs python, py, pip, pipx, pypy, uv or poetry, or
//! installs Python (python3-* packages, setup-python, setup-uv).
//! Comments in scripts, workflows and TOML are not read, so a note about the
//! old Python tools may stay. Nor are workflow name: values, the text of
//! echo, printf and Write-Host (unless piped into a shell), or grep and rg
//! patterns. An install split over lines with a trailing \ or ^ is read whole.
//! Matching is case-sensitive (python, PYTHON, Python3; not the word Python)
//! except in .bat, .cmd and .ps1 files and for .exe names, as Windows is.
//! In markdown, code (fenced and indented blocks, backticked spans) is read
//! in full; prose for versioned names (python3, pip3) and the like, and for
//! python, pip or py used as a command (python x.py, pip install x, py -3).
//! A markdown line marked <!-- history --> is not read. History notes and
//! docs are out of scope; data files are fine.
//! EXCEPTIONS names the few lines still allowed, each with its reason.
//!
//!     cargo xtask check-no-python            # this checkout
//!     cargo xtask check-no-python --root DIR # another git work tree

use crate::util::{repo_root, usage, Args};
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;

pub const HELP: &str = "\
check-no-python [--root DIR]                       fail if git tracks a Python file, or a tracked script,
                                                  workflow, hook, skill or Rust source runs or installs
                                                  Python (python, py, pip, pipx, pypy, uv, poetry)";

/// Word edges: a command word is not part of a longer name.
const LEFT: &str = r"(^|[^A-Za-z0-9_.-])";
const RIGHT: &str = r"(\.exe)?([^A-Za-z0-9_.-]|\.([^A-Za-z0-9]|$)|$)";
/// python, pip, pipx, pypy, uv or poetry command words, with an optional
/// version (python3.12.1, pip3.11).
const WORDS: &str = concat!(
    r"python[0-9]*(\.[0-9]+)*w?|pip[0-9]*(\.[0-9]+)*|pipx|pipenv|pypy[0-9]*(\.[0-9]+)*|uvx",
    r"|uv\s+(run|pip|tool|venv|python|sync)|poetry\s+(run|install|shell)"
);
/// Case-sensitive extras: the PYTHON variable and a versioned Python3.
const UPPER: &str = r"PYTHON[0-9]*(\.[0-9]+)*W?|Python[0-9]+(\.[0-9]+)*w?";
/// Markdown prose: only names no sentence uses as a plain word.
const PROSE: &str = concat!(
    r"python[0-9]+(\.[0-9]+)*w?|pip[0-9]+(\.[0-9]+)*|pypy[0-9]+(\.[0-9]+)*|pipx|pipenv|uvx",
    r"|uv\s+(run|pip|tool|venv|python|sync)|poetry\s+(run|install|shell)"
);

fn words(case: &str, words: &str) -> Regex {
    Regex::new(&format!("{case}{LEFT}({words}){RIGHT}")).unwrap()
}

static RUNS_PYTHON: LazyLock<Regex> = LazyLock::new(|| words("", &format!("{WORDS}|{UPPER}")));
/// .bat, .cmd and .ps1 files: Windows runs PYTHON or Python as python.
static RUNS_PYTHON_ANY_CASE: LazyLock<Regex> = LazyLock::new(|| words("(?i)", WORDS));
static PROSE_RUNS_PYTHON: LazyLock<Regex> = LazyLock::new(|| words("", PROSE));
/// Markdown prose: a lowercase python, pip or py used as a command, with a
/// script, -m, -c or -3 after it, or install.
static PROSE_COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(^|[^A-Za-z0-9_.-])(python[0-9.]*w?|pip[0-9.]*|py)(\.exe)?\s+",
        r"(-[mc0-9]([^A-Za-z0-9_-]|$)|[^\s`]+\.pyw?([^A-Za-z0-9_.-]|$)|(un)?install(\s|$))"
    ))
    .unwrap()
});
/// A markdown list item: "- x", "* x", "+ x", "1. x", "1) x".
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([-*+]|[0-9]+[.)])(\s|$)").unwrap());

/// A .exe name in any case: Python.exe, PIP.EXE, py.exe.
static EXE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i){LEFT}(python[0-9.]*w?|pip[0-9.]*x?|pipenv|pypy[0-9.]*|py|uvx?|poetry)\.exe([^a-z0-9_.-]|$)"
    ))
    .unwrap()
});

/// The Windows py launcher: py -3, py tool.py, py.exe -m x.
const LAUNCHER: &str = r"(^|[^A-Za-z0-9_.-])py(\.exe)?\s+(-[0-9a-z]|\S+\.pyw?([^A-Za-z0-9_.-]|$))";
static PY_LAUNCHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(LAUNCHER).unwrap());
static PY_LAUNCHER_ANY_CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("(?i){LAUNCHER}")).unwrap());

/// CI steps that install Python or uv.
static SETUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(setup-python|setup-uv)@").unwrap());

/// A package manager install line, and a Python package on it
/// (python3-venv, python3-devel, Python.Python.3.12).
static INSTALLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(^|[^a-z0-9_.-])(apt-get|apt|dnf|yum|zypper|apk|pacman|brew|winget|choco|scoop)(\.exe)?\s.*\b(install|add)\b",
    )
    .unwrap()
});
static PY_PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[\s=])python[0-9.]*([-.][a-z0-9.+_-]*)?(\s|$|\\|;|&|\|)").unwrap()
});

/// Commands whose quoted text is a message or a pattern, not a command:
/// echo, printf, Write-Host and the like, grep and rg.
static MESSAGE_CMD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(^|[\s;&|(@`'"=:])(echo|printf|write-host|write-output|write-error|write-warning"#,
        r"|write-verbose|write-information|grep|egrep|fgrep|rg|select-string)(\s|$)"
    ))
    .unwrap()
});

/// Rust code that starts a Python process: Command::new("python3") or
/// sv(&["python3", ...]).
static RUST_RUNS_PYTHON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(Command::new|\bsv)\(\s*&?\[?\s*""#,
        r#"(python[0-9.]*w?|pip[0-9.]*x?|pypy[0-9.]*|py|uvx?)(\.exe)?""#
    ))
    .unwrap()
});

/// A markdown line with this mark is a history note and is not read.
const HISTORY_MARK: &str = "<!-- history -->";

/// Lines still allowed to run Python: (path, the whole trimmed line, reason).
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "engine/xtask/src/private/land.rs",
        "let mut cmd = sv(&[\"python3\", \"scripts/bake_versions.py\"]);",
        "land checks a branch from before the Rust port with its own script",
    ),
    (
        "engine/xtask/src/private/land.rs",
        "let mut cmd = sv(&[\"python3\", \"scripts/export_public.py\"]);",
        "land exports a branch from before the Rust port with its own script",
    ),
];

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let root = a
        .value("--root")?
        .map(std::path::PathBuf::from)
        .unwrap_or_else(repo_root);
    if !a.rest()?.is_empty() {
        return usage("check-no-python takes no positional arguments");
    }
    let problems = check(&root)?;
    for p in &problems {
        println!("{p}");
    }
    if problems.is_empty() {
        println!("check-no-python: no Python tracked or run");
        Ok(0)
    } else {
        println!("check-no-python: {} problem(s)", problems.len());
        Ok(1)
    }
}

/// A Python source, build or project file by its name.
fn is_python_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let exts = [
        ".py", ".pyw", ".pyi", ".pyx", ".pxd", ".pyc", ".pyo", ".pyd", ".ipynb",
    ];
    exts.iter().any(|e| name.ends_with(e))
        || [
            "pyproject.toml",
            "setup.cfg",
            "pipfile",
            "pipfile.lock",
            "tox.ini",
            "poetry.lock",
        ]
        .contains(&name.as_str())
        || (name.starts_with("requirements") && name.ends_with(".txt"))
}

/// Tracked files that can run commands: shell and batch scripts, CI
/// workflows, Claude hooks and commands, agent skills, git hooks, Docker and
/// pre-commit files, package.json, editor tasks, cargo config, make and just
/// files, Rust sources. Files with a #! line are scripts too (see caller).
fn is_runner(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let ext = |e: &str| name.ends_with(e);
    let in_dir = |d: &str| lower.starts_with(d) || lower.contains(&format!("/{d}"));
    ext(".sh")
        || ext(".bash")
        || ext(".bat")
        || ext(".cmd")
        || ext(".ps1")
        || ext(".rs")
        || ext(".mk")
        || (lower.starts_with(".github/") && (ext(".yml") || ext(".yaml")))
        || (lower.starts_with(".claude/") && (ext(".json") || ext(".md")))
        // Skills under any agent's dot folder (.agents/skills/ and the like).
        || (lower.starts_with('.') && lower.split('/').nth(1) == Some("skills"))
        || (lower.starts_with("scripts/") && !ext(".md") && !ext(".txt"))
        || (lower.contains(".cargo/") && (name == "config.toml" || name == "config"))
        || in_dir(".githooks/")
        || in_dir(".husky/")
        || (in_dir(".vscode/") && ext(".json"))
        || ((in_dir("tools/") || in_dir("bin/")) && !name.contains('.'))
        || name.starts_with("dockerfile")
        || name.starts_with("containerfile")
        || ext(".dockerfile")
        || name.starts_with(".pre-commit-config.")
        || name == "package.json"
        || name == "makefile"
        || name == "gnumakefile"
        || name == "justfile"
}

#[derive(PartialEq)]
enum Kind {
    Markdown,
    Rust,
    Batch,
    Json,
    /// Shell, YAML, TOML, make, Docker, PowerShell: # starts a comment.
    Hash,
}

fn kind(path: &str) -> Kind {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".md") {
        Kind::Markdown
    } else if lower.ends_with(".rs") {
        Kind::Rust
    } else if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        Kind::Batch
    } else if lower.ends_with(".json") {
        Kind::Json
    } else {
        Kind::Hash
    }
}

/// The line without a trailing # comment: a # at the start or after a
/// space, outside quotes.
fn strip_hash_comment(line: &str) -> &str {
    let (mut single, mut double, mut escaped) = (false, false, false);
    let mut prev_space = true;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && !single {
            escaped = true;
        } else if c == '\'' && !double {
            single = !single;
        } else if c == '"' && !single {
            double = !double;
        } else if c == '#' && !single && !double && prev_space {
            return &line[..i];
        }
        prev_space = c.is_whitespace();
    }
    line
}

/// Blank the arguments of a message or search command: quoted text (unless
/// it runs a $( ) or backtick substitution), the bare words of a message up
/// to a substitution, and a grep or rg bare pattern. Stops at ; | & < > so
/// a command after it is still read. A message piped into a shell is kept.
fn quiet_messages(line: &str) -> String {
    let mut c: Vec<char> = line.chars().collect();
    for m in MESSAGE_CMD.captures_iter(line) {
        let word = m.get(2).unwrap();
        let lower = word.as_str().to_ascii_lowercase();
        let search = ["grep", "egrep", "fgrep", "rg", "select-string"].contains(&lower.as_str());
        let start = line[..word.end()].chars().count();
        let mut d = c.clone();
        if quiet_one(&mut d, start, search) {
            c = d;
        }
    }
    c.into_iter().collect()
}

/// Blank one message or search command's arguments in c, from i. False
/// when its output is piped into a shell, as that runs the text.
fn quiet_one(c: &mut [char], mut i: usize, search: bool) -> bool {
    let mut pattern_done = !search;
    // After a substitution the rest of a message is read.
    let mut live = false;
    while i < c.len() {
        match c[i] {
            '|' if c.get(i + 1) != Some(&'|') => return search || !piped_to_shell(c, i + 1),
            ';' | '|' | '&' | '<' | '>' => break,
            q @ ('"' | '\'') => {
                let mut j = i + 1;
                while j < c.len() && c[j] != q {
                    if c[j] == '\\' && q == '"' {
                        j += 1;
                    }
                    j += 1;
                }
                let end = j.min(c.len());
                let inner: String = c[i + 1..end].iter().collect();
                if q == '"' && (inner.contains("$(") || inner.contains('`')) {
                    live = true;
                } else if !live {
                    c[i + 1..end].fill(' ');
                }
                pattern_done = true;
                i = end + 1;
            }
            ch if ch.is_whitespace() => i += 1,
            _ => {
                let s = i;
                while i < c.len() && !c[i].is_whitespace() && !";|&<>\"'".contains(c[i]) {
                    i += 1;
                }
                let w: String = c[s..i].iter().collect();
                if w.contains("$(") || w.contains('`') {
                    live = true;
                } else if !search && !live {
                    c[s..i].fill(' ');
                } else if !pattern_done && c[s] != '-' {
                    c[s..i].fill(' ');
                    pattern_done = true;
                }
            }
        }
    }
    true
}

/// The word after a pipe is a shell or eval that runs its input.
fn piped_to_shell(c: &[char], from: usize) -> bool {
    let rest: String = c[from.min(c.len())..].iter().collect();
    let word = rest
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = word.rsplit(['/', '\\']).next().unwrap_or("");
    let name = name.strip_suffix(".exe").unwrap_or(name);
    [
        "sh",
        "bash",
        "zsh",
        "dash",
        "ksh",
        "fish",
        "cmd",
        "powershell",
        "pwsh",
        "iex",
        "invoke-expression",
        "xargs",
        "sudo",
        "env",
        "source",
        ".",
    ]
    .contains(&name)
}

/// A line of code (script, workflow, code span) that runs or installs Python.
fn code_runs_python(code: &str, any_case: bool) -> bool {
    let code = quiet_messages(code);
    let (words, launcher) = if any_case {
        (&*RUNS_PYTHON_ANY_CASE, &*PY_LAUNCHER_ANY_CASE)
    } else {
        (&*RUNS_PYTHON, &*PY_LAUNCHER)
    };
    words.is_match(&code)
        || launcher.is_match(&code)
        || EXE.is_match(&code)
        || SETUP.is_match(&code)
        || (INSTALLS.is_match(&code) && PY_PACKAGE.is_match(&code))
}

/// A package line of an install split over lines: the line before ended in
/// a continuation (a backslash in shells, ^ in batch, a backtick in
/// PowerShell) and was an install or another such line.
fn continued_install(code: &str, on: &mut bool) -> bool {
    let hit = *on && PY_PACKAGE.is_match(code);
    let t = code.trim_end();
    let cont = t.ends_with('\\') || t.ends_with('^') || t.ends_with('`');
    *on = cont && (*on || INSTALLS.is_match(code));
    hit
}

/// Where a markdown file is: in a fence, in a list, after a blank line or
/// an indented code line, inside a split install.
struct Md {
    fence: bool,
    list: bool,
    blank: bool,
    code: bool,
    install: bool,
}

impl Md {
    fn new() -> Md {
        Md {
            fence: false,
            list: false,
            blank: true,
            code: false,
            install: false,
        }
    }
}

/// The width of a line's indent, a tab as 4.
fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// A markdown line: fenced code, indented code (4 spaces after a blank
/// line, outside a list) and backticked spans are code, the rest prose.
/// A fence that opens Python code counts too.
fn markdown_runs_python(line: &str, md: &mut Md) -> bool {
    let t = line.trim_start();
    if t.starts_with("```") || t.starts_with("~~~") {
        md.fence = !md.fence;
        (md.blank, md.code, md.install) = (false, false, false);
        let info = t.trim_start_matches(['`', '~']).trim().to_ascii_lowercase();
        let lang = info
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .next()
            .unwrap_or("");
        return md.fence && ["python", "python3", "py", "pycon", "ipython"].contains(&lang);
    }
    if md.fence {
        return code_runs_python(line, false) | continued_install(line, &mut md.install);
    }
    if t.is_empty() {
        md.blank = true;
        return false;
    }
    if indent(line) >= 4 && !md.list && (md.blank || md.code) {
        (md.blank, md.code) = (false, true);
        return code_runs_python(line, false) | continued_install(line, &mut md.install);
    }
    if LIST_ITEM.is_match(line) {
        md.list = true;
    } else if indent(line) == 0 && md.blank {
        md.list = false;
    }
    (md.blank, md.code, md.install) = (false, false, false);
    let parts: Vec<&str> = line.split('`').collect();
    parts.iter().enumerate().any(|(i, part)| {
        // An odd part is inside a span when a closing backtick follows.
        if i % 2 == 1 && i + 1 < parts.len() {
            code_runs_python(part, false)
        } else {
            PROSE_RUNS_PYTHON.is_match(part)
                || PROSE_COMMAND.is_match(part)
                || PY_LAUNCHER.is_match(part)
                || EXE.is_match(part)
        }
    })
}

/// A workflow name: value (a label, not a command).
fn yaml_name(path: &str, t: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (lower.ends_with(".yml") || lower.ends_with(".yaml"))
        && t.trim_start_matches("- ").trim_start().starts_with("name:")
}

/// The lines of a runner that run Python, as "path:line: text".
pub fn scan_text(path: &str, text: &str) -> Vec<String> {
    let kind = kind(path);
    let lower = path.to_ascii_lowercase();
    let any_case = kind == Kind::Batch || lower.ends_with(".ps1");
    let mut md = Md::new();
    let mut install = false;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_start();
        let hit = match kind {
            Kind::Markdown if line.contains(HISTORY_MARK) => continue,
            Kind::Markdown => markdown_runs_python(line, &mut md),
            Kind::Json => code_runs_python(line, false),
            Kind::Rust if t.starts_with("//") => continue,
            Kind::Rust => RUST_RUNS_PYTHON.is_match(line),
            Kind::Batch => {
                let l = t.trim_start_matches('@').to_ascii_lowercase();
                if l.starts_with("::")
                    || l == "rem"
                    || l.starts_with("rem ")
                    || l.starts_with("rem\t")
                {
                    continue;
                }
                code_runs_python(line, true) | continued_install(line, &mut install)
            }
            Kind::Hash if i == 0 && t.starts_with("#!") => code_runs_python(line, any_case),
            Kind::Hash if yaml_name(path, t) => continue,
            Kind::Hash => {
                let code = strip_hash_comment(line);
                code_runs_python(code, any_case) | continued_install(code, &mut install)
            }
        };
        let excepted = EXCEPTIONS
            .iter()
            .any(|(p, l, _)| *p == path && line.trim() == *l);
        if hit && !excepted {
            out.push(format!("{path}:{}: runs Python: {}", i + 1, line.trim()));
        }
    }
    out
}

/// A file that starts with "#!" (read without loading the file), as
/// "#!/usr/bin/env python3" or "#!python3". Rust's #![attr] is not one.
fn starts_with_shebang(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 3];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head.starts_with(b"#!")
        && head[2] != b'['
}

/// Every problem in the git work tree at root.
pub fn check(root: &Path) -> Result<Vec<String>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-s", "-z"])
        .output()
        .context("running git ls-files")?;
    if !out.status.success() {
        bail!(
            "git ls-files failed in {}: {}",
            root.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut problems = Vec::new();
    for entry in out.stdout.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        // "<mode> <object> <stage>\t<path>"
        let entry = String::from_utf8_lossy(entry);
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mode = meta.split(' ').next().unwrap_or("");
        if is_python_file(path) {
            problems.push(format!("{path}: a tracked Python file"));
            continue;
        }
        // Links and submodules are not read.
        if mode == "120000" || mode == "160000" {
            continue;
        }
        let full = root.join(path);
        if !is_runner(path) && !starts_with_shebang(&full) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&full) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        problems.extend(scan_text(path, &text));
    }
    Ok(problems)
}

#[cfg(test)]
#[path = "check_no_python_tests.rs"]
mod tests;
