//! check-no-python on throwaway git repos (needs git, as CI has).

use super::*;
use std::path::PathBuf;

struct Repo {
    _t: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn new() -> Repo {
        let t = tempfile::tempdir().unwrap();
        // macOS /var is a link to /private/var; git reports the real path.
        // Windows keeps the raw path: canonicalize gives a \\?\ verbatim one.
        #[cfg(not(windows))]
        let root = t.path().canonicalize().unwrap();
        #[cfg(windows)]
        let root = t.path().to_path_buf();
        let ok = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(ok.success());
        Repo { _t: t, root }
    }

    fn add(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        let ok = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["add", "--", rel])
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn problems(&self) -> Vec<String> {
        check(&self.root).unwrap()
    }
}

fn clean() -> Repo {
    let r = Repo::new();
    r.add("scripts/ok.sh", "#!/usr/bin/env bash\n# The old Python tool is gone (python3 was here).\ncargo xtask pack\n");
    r.add(
        ".github/workflows/ci.yml",
        "jobs:\n  a:\n    steps:\n      # not python any more\n      - run: cargo test\n",
    );
    r.add(
        "docs/notes.md",
        "History: we ran python3 scripts/gates.py then.\n",
    );
    r.add("engine/data/table.json", "{\"python\": 3}\n");
    r.add(
        "engine/src/lib.rs",
        "#![allow(dead_code)]\n// python3 -c is only text here\nconst P: &str = \"python3\";\n",
    );
    r.add("scripts/t.sh", "x=1 # then python3\necho \"a # b\"\n");
    r.add(
        ".claude/notes.md",
        "History: python3 scripts/gates.py was the old way. <!-- history -->\n",
    );
    r.add(
        "engine/build.rs",
        "fn main() { let _ = std::process::Command::new(\"cargo\"); }\n",
    );
    r.add(
        ".claude/settings.json",
        "{\"hooks\": {\"command\": \"scripts/guard.sh\"}}\n",
    );
    r
}

#[test]
fn a_clean_tree_passes() {
    assert_eq!(clean().problems(), Vec::<String>::new());
}

#[test]
fn a_tracked_py_file_fails_in_any_case() {
    for name in [
        "tool.py",
        "deep/dir/Tool.PY",
        "stub.pyi",
        "gui.pyw",
        "a.ipynb",
        "fast.pyx",
        "old.pyc",
        "pyproject.toml",
        "tools/requirements-dev.txt",
    ] {
        let r = clean();
        r.add(name, "x = 1\n");
        assert_eq!(
            r.problems(),
            vec![format!("{name}: a tracked Python file")],
            "{name}"
        );
    }
}

#[test]
fn a_script_running_python_fails() {
    let cases = [
        (
            "scripts/a.sh",
            "#!/bin/sh\necho hi\npython3 -c 'print(1)'\n",
            3,
        ),
        ("tools/run", "#!/usr/bin/env python3\nprint(1)\n", 1),
        ("engine/ci.sh", "set -e\n  x=$(python - <<'EOF'\n", 2),
        (
            ".github/workflows/release.yml",
            "steps:\n  - run: |\n      python3.12 scripts/x\n",
            3,
        ),
        (
            ".claude/settings.json",
            "{\"command\": \"python3 scripts/oracle_guard.py hook\"}\n",
            1,
        ),
        (".other/skills/t/run.md", "python3 x\n", 1),
        (
            ".agents/skills/s/SKILL.md",
            "Run `pip install ziglang` first.\n",
            1,
        ),
        (
            "engine/.cargo/config.toml",
            "[alias]\nx = \"!python tool\"\n",
            2,
        ),
        ("scripts/b.bat", "@echo off\r\npythonw app\r\n", 2),
        ("scripts/c.sh", "set -e\npy -3 tool.py\n", 2),
        ("scripts/d.bat", "rem py tool\r\npy tool.py\r\n", 2),
        ("scripts/e.ps1", "$x = 1\n& python.exe -m x\n", 2),
        ("scripts/f.ps1", "py.exe -3 x\n", 1),
        ("scripts/g.sh", "PYTHON3 x\n", 1),
        ("scripts/h.sh", "Python3 x\n", 1),
        ("scripts/i.sh", "python2 x\n", 1),
        ("scripts/j.sh", "python3.12.1 x\n", 1),
        ("scripts/k.sh", "pip3.11 install x\n", 1),
        ("scripts/l.sh", "pipx run x\n", 1),
        ("scripts/m.sh", "pypy3 x\n", 1),
        ("scripts/n.sh", "uv run x\n", 1),
        ("scripts/o.sh", "uvx ruff\n", 1),
        ("Dockerfile", "FROM debian\nRUN pip install x\n", 2),
        ("docker/release.Dockerfile", "RUN python3 -m x\n", 1),
        (
            ".pre-commit-config.yaml",
            "repos:\n  - entry: python3 hook\n",
            2,
        ),
        (
            "package.json",
            "{\"scripts\": {\n  \"a\": \"python3 x\"}}\n",
            2,
        ),
        (".vscode/tasks.json", "{\"command\": \"python\"}\n", 1),
        (".githooks/pre-commit", "set -e\npython3 x\n", 2),
        ("tools/run", "python3 x\n", 1),
        ("Makefile", "all:\n\t$(PYTHON) x\n", 2),
        (
            "engine/build.rs",
            "fn main() {\n    Command::new(\"python3\");\n}\n",
            2,
        ),
        ("engine/src/a.rs", "let c = sv(&[\"python3\", \"x\"]);\n", 1),
        ("engine/src/b.rs", "Command::new( \"py\" )\n", 1),
        ("scripts/p.sh", "echo done; python3 x # note\n", 1),
        (".claude/commands/x.md", "Then run python3.\n", 1),
    ];
    for (path, text, line) in cases {
        let r = clean();
        r.add(path, text);
        let p = r.problems();
        assert_eq!(p.len(), 1, "{path}: {p:?}");
        assert!(
            p[0].starts_with(&format!("{path}:{line}: runs Python: ")),
            "{path}: {p:?}"
        );
    }
}

#[test]
fn words_that_only_contain_python_pass() {
    let r = clean();
    r.add(
        "scripts/c.sh",
        "#!/bin/sh\nmy_python3=1\necho python3_tests pythonic pipe pipeline\ncat x.py.txt\nrm -rf /tmp/pip-cache\n",
    );
    assert_eq!(r.problems(), Vec::<String>::new());
}

#[test]
fn links_and_untracked_files_are_not_read() {
    let r = clean();
    std::fs::write(r.root.join("untracked.py"), "x\n").unwrap();
    std::fs::write(r.root.join("scripts/untracked.sh"), "python3 x\n").unwrap();
    assert_eq!(r.problems(), Vec::<String>::new());
}

#[test]
fn scan_text_skips_comments_but_reads_a_python_shebang() {
    assert!(scan_text("a.sh", "# python3 old\n  # pip install x\n").is_empty());
    assert_eq!(scan_text("a.sh", "#!/usr/bin/python3\n").len(), 1);
    assert_eq!(scan_text("a.md", "# python3 heading in a skill\n").len(), 1);
}

#[test]
fn a_named_exception_passes_only_its_own_line() {
    let r = clean();
    let land = "engine/xtask/src/private/land.rs";
    r.add(
        land,
        "let mut cmd = sv(&[\"python3\", \"scripts/bake_versions.py\"]);\n",
    );
    assert_eq!(r.problems(), Vec::<String>::new());
    r.add(
        land,
        "let mut cmd = sv(&[\"python3\", \"scripts/other.py\"]);\n",
    );
    assert_eq!(r.problems().len(), 1);
    r.add(
        "engine/src/other.rs",
        "sv(&[\"python3\", \"scripts/bake_versions.py\"]);\n",
    );
    assert_eq!(r.problems().len(), 2);
}

#[test]
fn comments_and_history_marks_are_not_read() {
    assert!(scan_text("a.sh", "x=1 # python3 later\n").is_empty());
    assert!(scan_text("a.yml", "run: echo hi  # pip\n").is_empty());
    assert_eq!(
        scan_text("a.sh", "echo '# not a comment'; python3 x\n").len(),
        1
    );
    assert_eq!(scan_text("a.sh", "echo \"#\" && python3 x\n").len(), 1);
    assert!(scan_text("a.bat", "REM python3 old\r\n:: pip too\r\n@rem py -3\r\n").is_empty());
    assert!(scan_text("a.rs", "// Command::new(\"python3\") was here\n").is_empty());
    assert!(scan_text("a.md", "Was python3 x. <!-- history -->\n").is_empty());
    assert_eq!(scan_text("a.md", "Run python3 x.\n").len(), 1);
}

#[test]
fn prose_messages_and_patterns_about_python_pass() {
    let r = clean();
    r.add(
        ".agents/skills/port/SKILL.md",
        "Port any old Python helper to Rust.\n",
    );
    r.add(
        ".claude/rules.md",
        "Never run Python; the repo is Rust only.\n",
    );
    r.add(
        ".github/workflows/guard.yml",
        "jobs:\n  a:\n    steps:\n      - name: Repository has no Python\n        run: cargo xtask check-no-python\n",
    );
    r.add(
        "scripts/msg.sh",
        "echo \"error: Python is not allowed here\"\n",
    );
    r.add("scripts/msg.ps1", "Write-Host \"Install Python 3\"\n");
    r.add("scripts/find.sh", "grep -rn \"uv run\" docs/\n");
    assert_eq!(r.problems(), Vec::<String>::new());
}

#[test]
fn messages_and_markdown_code_are_still_read_where_they_run() {
    // A substitution inside the message runs; a command after it runs.
    assert_eq!(scan_text("a.sh", "echo \"$(python3 x)\"\n").len(), 1);
    assert_eq!(scan_text("a.sh", "grep -q x f && python3 y\n").len(), 1);
    assert_eq!(scan_text("a.sh", "echo 'python3 x'; python3 y\n").len(), 1);
    // Markdown code: a fence, a Python fence and a span, in any words.
    let fence = "Steps:\n```sh\npip install x\n```\nDone.\n";
    assert_eq!(scan_text("s/SKILL.md", fence).len(), 1);
    assert_eq!(
        scan_text("s/SKILL.md", "```python\nprint(1)\n```\n").len(),
        1
    );
    assert_eq!(
        scan_text("s/SKILL.md", "Run `uv run tool` here.\n").len(),
        1
    );
    assert!(scan_text("s/SKILL.md", "```sh\ncargo test\n```\nPython is gone.\n").is_empty());
    // Windows files and .exe names keep any case.
    assert_eq!(scan_text("a.bat", "Python tool\r\n").len(), 1);
    assert_eq!(scan_text("a.ps1", "& Python x\n").len(), 1);
    assert_eq!(scan_text("a.sh", "./Python.EXE x\n").len(), 1);
}

#[test]
fn installing_python_fails() {
    let cases = [
        (
            "scripts/a.sh",
            "sudo apt-get install -y python3-venv python3-pip\n",
        ),
        ("scripts/b.sh", "dnf install python3-devel\n"),
        ("scripts/c.ps1", "winget install Python.Python.3.12\n"),
        (
            ".github/workflows/x.yml",
            "      - uses: actions/setup-python@v5\n",
        ),
        (
            ".github/workflows/y.yml",
            "      - uses: astral-sh/setup-uv@v3\n",
        ),
        ("Dockerfile", "RUN apk add python3\n"),
    ];
    for (path, text) in cases {
        assert_eq!(scan_text(path, text).len(), 1, "{path}");
    }
    assert!(scan_text("a.sh", "sudo apt-get install -y libpython-free pkg\n").is_empty());
}

#[test]
fn a_shebang_without_a_slash_is_read() {
    let r = clean();
    r.add("e04", "#!python3\nprint(1)\n");
    assert_eq!(
        r.problems(),
        vec!["e04:1: runs Python: #!python3".to_string()]
    );
}

#[test]
fn an_exception_is_the_whole_line() {
    let land = "engine/xtask/src/private/land.rs";
    let line = "let mut cmd = sv(&[\"python3\", \"scripts/bake_versions.py\"]);";
    assert!(scan_text(land, &format!("        {line}\n")).is_empty());
    assert_eq!(
        scan_text(land, &format!("{line} sv(&[\"python3\", \"x\"]);\n")).len(),
        1
    );
}

#[test]
fn plain_python_commands_in_prose_and_indented_code_fail() {
    let skill = "Steps:\n\n    python scripts/gen.py\n\nOr: python scripts/gen.py --all\n";
    assert_eq!(scan_text(".claude/skills/x/SKILL.md", skill).len(), 2);
    let b = "Then pip install foo and py -3 tools/x.py.\n";
    assert_eq!(scan_text(".claude/skills/x/b.md", b).len(), 1);
    for line in [
        "Run python -m tool.",
        "Use pip3 or pip install x",
        "python -c 1",
    ] {
        assert_eq!(
            scan_text("s/SKILL.md", &format!("{line}\n")).len(),
            1,
            "{line}"
        );
    }
    // Indented code reads every word, even with no script after it.
    assert_eq!(scan_text("s/SKILL.md", "Run:\n\n    python\n").len(), 1);
    // Plain words, and an indented line inside a list, are prose.
    let ok = "Never run Python or python here; pip is gone.\n\
              - item\n\n    a python note in the item\n";
    assert!(scan_text("s/SKILL.md", ok).is_empty());
}

#[test]
fn an_install_split_over_lines_fails() {
    let docker =
        "RUN apt-get update && apt-get install -y \\\n    python3-venv \\\n    python3-pip\n";
    assert_eq!(scan_text("tools/Dockerfile", docker).len(), 2);
    let wf = "      - run: |\n          sudo apt-get install -y \\\n            python3-pip\n";
    assert_eq!(scan_text(".github/workflows/ci.yml", wf).len(), 1);
    let bat = "choco install -y ^\r\n  python3\r\n";
    assert_eq!(scan_text("a.bat", bat).len(), 1);
    let md = "```sh\nsudo apt-get install -y \\\n  python3-pip\n```\n";
    assert_eq!(scan_text("s/SKILL.md", md).len(), 1);
    // The continuation ends with the line that has no trailing backslash.
    let ok = "sudo apt-get install -y \\\n  mold\nls python3-x\n";
    assert!(scan_text("a.sh", ok).is_empty());
}

#[test]
fn unquoted_messages_pass_but_a_message_run_by_a_shell_fails() {
    assert!(scan_text("s/b.cmd", "echo Install Python is not needed\r\n").is_empty());
    assert!(scan_text("s/b.cmd", "if errorlevel 1 echo python missing\r\n").is_empty());
    assert!(scan_text(
        "s/a.sh",
        "echo error: python3 is not supported, use cargo xtask\n"
    )
    .is_empty());
    assert!(scan_text("s/a.sh", "echo python3 x > note.txt\n").is_empty());
    assert_eq!(scan_text("s/a.sh", "echo \"python3 x.py\" | sh\n").len(), 1);
    assert_eq!(scan_text("s/a.sh", "echo python3 x.py | bash\n").len(), 1);
    assert_eq!(scan_text("s/a.sh", "echo ok $(python3 x)\n").len(), 1);
    assert_eq!(scan_text("s/a.sh", "echo ok $( python3 x)\n").len(), 1);
    assert_eq!(scan_text("s/a.sh", "echo ok || python3 x\n").len(), 1);
    assert_eq!(
        scan_text("s/a.sh", "echo ok | tee log; python3 x\n").len(),
        1
    );
}
