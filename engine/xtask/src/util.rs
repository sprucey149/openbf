//! Helpers shared by the xtask commands: the repo root, argument parsing,
//! git, and the small JSON tree private/land.rs writes.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The repository root (engine/xtask/../..). xtask always runs from its own
/// source tree, so the build-time path is the checkout it belongs to.
pub fn repo_root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = here.join("..").join("..");
    root.canonicalize().unwrap_or(root)
}

/// A usage error: main prints it and exits 2, like argparse.
#[derive(Debug)]
pub struct UsageError(pub String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// Return a usage error.
pub fn usage<T>(msg: impl Into<String>) -> Result<T> {
    Err(UsageError(msg.into()).into())
}

/// Small hand-rolled argument list: flags and options are taken out by name,
/// and what is left is positional.
pub struct Args {
    items: Vec<String>,
}

impl Args {
    pub fn new(items: Vec<String>) -> Self {
        Self { items }
    }

    /// Take a bare flag such as --allow-no-ffmpeg.
    pub fn flag(&mut self, name: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|a| a != name);
        self.items.len() != before
    }

    /// Take "--name value" or "--name=value". The last one given wins.
    pub fn value(&mut self, name: &str) -> Result<Option<String>> {
        let mut out = None;
        let mut i = 0;
        let eq = format!("{name}=");
        while i < self.items.len() {
            if self.items[i] == name {
                if i + 1 >= self.items.len() {
                    return usage(format!("{name} needs a value"));
                }
                out = Some(self.items.remove(i + 1));
                self.items.remove(i);
            } else if let Some(v) = self.items[i].strip_prefix(&eq) {
                out = Some(v.to_string());
                self.items.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(out)
    }

    /// Take every "--name value" or "--name=value", in order.
    pub fn values(&mut self, name: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut i = 0;
        let eq = format!("{name}=");
        while i < self.items.len() {
            if self.items[i] == name {
                if i + 1 >= self.items.len() {
                    return usage(format!("{name} needs a value"));
                }
                out.push(self.items.remove(i + 1));
                self.items.remove(i);
            } else if let Some(v) = self.items[i].strip_prefix(&eq) {
                out.push(v.to_string());
                self.items.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(out)
    }

    /// Take "--name v1 v2 ..." (every following arg not starting with '-'), repeated flags allowed.
    pub fn values_multi(&mut self, name: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.items.len() {
            if self.items[i] == name {
                self.items.remove(i);
                let mut count = 0;
                while i < self.items.len() && !self.items[i].starts_with('-') {
                    out.push(self.items.remove(i));
                    count += 1;
                }
                if count == 0 {
                    return usage(format!("{name} needs at least one value"));
                }
            } else {
                i += 1;
            }
        }
        Ok(out)
    }

    /// Take an integer option.
    pub fn int(&mut self, name: &str) -> Result<Option<i64>> {
        match self.value(name)? {
            None => Ok(None),
            Some(v) => match v.trim().parse() {
                Ok(n) => Ok(Some(n)),
                Err(_) => usage(format!("{name}: invalid int value: '{v}'")),
            },
        }
    }

    /// Every argument left, after refusing unknown options.
    pub fn rest(self) -> Result<Vec<String>> {
        if let Some(bad) = self.items.iter().find(|a| a.starts_with("--")) {
            return usage(format!("unrecognized argument: {bad}"));
        }
        Ok(self.items)
    }

    /// The positional arguments left, after refusing unknown options.
    pub fn positional(self, count: usize, names: &str) -> Result<Vec<String>> {
        if let Some(bad) = self.items.iter().find(|a| a.starts_with("--")) {
            return usage(format!("unrecognized argument: {bad}"));
        }
        if self.items.len() != count {
            return usage(format!("expected arguments: {names}"));
        }
        Ok(self.items)
    }
}

/// Run git with the given arguments in `dir` and return its stdout.
/// Invalid UTF-8 is replaced, not refused.
pub fn git(dir: &Path, args: &[String]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A finished child process: exit code (None when killed) and output.
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Ran {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// Run cmd with stdout and stderr captured, feeding stdin when given
/// (otherwise stdin is inherited). Fails after timeout, killing the child.
pub fn run_captured(
    mut cmd: Command,
    stdin: Option<&[u8]>,
    timeout: std::time::Duration,
) -> Result<Ran> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let shown = format!("{:?}", cmd.get_program());
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().with_context(|| format!("running {shown}"))?;
    let feed = stdin.map(|data| {
        let data = data.to_vec();
        let mut pipe = child.stdin.take().unwrap();
        // A child that stops reading early closes the pipe; that is fine.
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        })
    });
    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    let out_t = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out_pipe.read_to_end(&mut b);
        b
    });
    let err_t = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err_pipe.read_to_end(&mut b);
        b
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{shown} timed out after {} seconds", timeout.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    if let Some(t) = feed {
        let _ = t.join();
    }
    Ok(Ran {
        code: status.code(),
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
    })
}

/// The first name on PATH, like shutil.which (PATHEXT is not tried).
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let p = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        p.is_file().then_some(p)
    })
}

/// Copy a file that will be run. On Unix a child cp writes it, so this
/// process never holds it open for writing. Otherwise a fork by another
/// thread can inherit that handle, and running the file then fails with
/// "text file busy" (ETXTBSY). The tests use rebake::testing::write_exe,
/// the same child cp (it also builds in the rebake_sh test crate).
pub fn copy_exe(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let ok = Command::new("cp")
            .arg("--")
            .arg(src)
            .arg(dst)
            .status()
            .context("running cp")?
            .success();
        if !ok {
            bail!("cp {} {} failed", src.display(), dst.display());
        }
        // Mode as fs::copy sets it, also over an existing file.
        std::fs::set_permissions(dst, std::fs::metadata(src)?.permissions())?;
    }
    #[cfg(not(unix))]
    std::fs::copy(src, dst).with_context(|| format!("copying {}", src.display()))?;
    Ok(())
}

/// SHA-256 of bytes, lower-case hex.
pub fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(data))
}

/// SHA-256 of a file, lower-case hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).with_context(|| format!("reading {}", path.display()))?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Whitespace check including ASCII file/group/record/unit separators.
pub fn is_space_any(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Split text on all Unicode line breaks without keeping line endings.
pub fn split_lines_all(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let end = match c {
            '\r' => {
                if let Some(&(_, '\n')) = it.peek() {
                    it.next();
                    i + 2
                } else {
                    i + 1
                }
            }
            '\n' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}'
            | '\u{2029}' => i + c.len_utf8(),
            _ => continue,
        };
        out.push(&text[start..i]);
        start = end;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Single- or double-quoted repr string for error messages and tables.
pub fn quote_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

// Compatibility aliases kept only for off-limits private/land.rs. Private
// build only: the public export has no land.rs, so they would be dead code.
#[cfg(xtask_private)]
pub use is_space_any as py_space;
#[cfg(xtask_private)]
pub use quote_repr as py_repr;
#[cfg(xtask_private)]
pub use split_lines_all as py_splitlines;

/// Compatibility JSON tree kept only for off-limits private/land.rs (P12).
#[cfg(xtask_private)]
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Bool(bool),
    Int(u64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

#[cfg(xtask_private)]
impl Json {
    /// Indent 2, keys in their own order, strings as raw UTF-8.
    pub fn dumps(&self) -> String {
        // No floats and no sorting: nothing here can fail.
        crate::json::to_string(self, crate::json::Style::indent(2))
            .expect("a Json value always writes")
    }
}

#[cfg(xtask_private)]
impl serde::Serialize for Json {
    /// Objects in their own order.
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Json::Bool(b) => s.serialize_bool(*b),
            Json::Int(n) => s.serialize_u64(*n),
            Json::Str(t) => s.serialize_str(t),
            Json::Arr(items) => s.collect_seq(items),
            Json::Obj(items) => s.collect_map(items.iter().map(|(k, v)| (k, v))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(xtask_private)]
    #[test]
    fn json_dumps_indent_two_in_given_order() {
        let v = Json::Obj(vec![
            ("z".into(), Json::Int(u64::MAX)),
            (
                "a".into(),
                Json::Arr(vec![Json::Bool(true), Json::Str("q\"\u{e9}\n".into())]),
            ),
            ("e".into(), Json::Obj(Vec::new())),
        ]);
        assert_eq!(
            v.dumps(),
            "{\n  \"z\": 18446744073709551615,\n  \"a\": [\n    true,\n    \"q\\\"\u{e9}\\n\"\n  ],\n  \"e\": {}\n}"
        );
    }

    #[test]
    fn split_lines_all_covers_line_breaks() {
        assert_eq!(split_lines_all("a\r\nb\rc\n\nd"), ["a", "b", "c", "", "d"]);
        assert_eq!(split_lines_all("a\n"), ["a"]);
        assert!(split_lines_all("").is_empty());
    }

    #[test]
    fn args_take_flags_values_and_positionals() {
        let mut a = Args::new(
            ["x", "--min", "3", "--flag", "--k=v", "y"]
                .map(String::from)
                .to_vec(),
        );
        assert!(a.flag("--flag"));
        assert_eq!(a.int("--min").unwrap(), Some(3));
        assert_eq!(a.value("--k").unwrap().as_deref(), Some("v"));
        assert_eq!(a.positional(2, "X Y").unwrap(), ["x", "y"]);
        let a = Args::new(vec!["--bad".into()]);
        assert!(a.positional(0, "").is_err());
    }

    #[test]
    fn repo_root_holds_the_engine_workspace() {
        assert!(repo_root().join("engine").join("Cargo.toml").is_file());
    }
}
