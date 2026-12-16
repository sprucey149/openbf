//! How the gates run their commands: a shell line, its output to a file,
//! under ci.lock (and gpu.lock) when asked. A trait so tests can fake it.

use anyhow::{Context, Result};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

pub type Env = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lock {
    None,
    /// engine/artifacts/loop/ci.lock.
    Ci,
    /// ci.lock, then gpu.lock shared (HW PCSX2 sessions take it shared too).
    Gpu,
}

pub trait Exec {
    /// A shell line, stdout and stderr to out_file; the exit code.
    fn sh(&mut self, cmd: &str, cwd: &Path, env: &Env, out_file: &Path, lock: Lock) -> Result<i32>;
    /// A shell line, stdout and stderr to separate files.
    fn run_split(
        &mut self,
        cmd: &str,
        cwd: &Path,
        env: &Env,
        out: &Path,
        err: &Path,
    ) -> Result<i32>;
}

pub type ChildHook = Rc<RefCell<dyn FnMut(u32)>>;

/// The real one: /bin/sh -c, flock for the locks.
pub struct RealExec {
    pub ci_lock: PathBuf,
    pub gpu_lock: PathBuf,
    /// Told each child's pid (the state file records it).
    pub on_child: Option<ChildHook>,
}

impl RealExec {
    pub fn new(repo: &Path) -> Self {
        RealExec {
            ci_lock: repo.join("engine/artifacts/loop/ci.lock"),
            gpu_lock: repo.join("engine/artifacts/loop/gpu.lock"),
            on_child: None,
        }
    }

    fn spawn(&mut self, cmd: &str, cwd: &Path, env: &Env, out: File, err: File) -> Result<i32> {
        let mut c = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(cmd);
            c
        } else {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(cmd);
            c
        };
        c.current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::inherit())
            .stdout(out)
            .stderr(err);
        let mut child = c.spawn().with_context(|| format!("running {cmd}"))?;
        if let Some(h) = &self.on_child {
            (h.borrow_mut())(child.id());
        }
        let st = child.wait()?;
        Ok(exit_code(&st))
    }
}

/// The exit code, or minus the signal that killed it (as Popen.wait gives).
pub fn exit_code(st: &std::process::ExitStatus) -> i32 {
    if let Some(c) = st.code() {
        return c;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(s) = st.signal() {
            return -s;
        }
    }
    -1
}

impl Exec for RealExec {
    fn sh(&mut self, cmd: &str, cwd: &Path, env: &Env, out_file: &Path, lock: Lock) -> Result<i32> {
        let q = crate::json::quote;
        let line = match lock {
            // gpu.lock is taken SHARED, after ci.lock, so the two locks keep one order.
            Lock::Gpu => format!(
                "flock {} flock -s {} bash -c {}",
                self.ci_lock.display(),
                self.gpu_lock.display(),
                q(cmd)
            ),
            Lock::Ci => format!("flock {} bash -c {}", self.ci_lock.display(), q(cmd)),
            Lock::None => cmd.to_string(),
        };
        let f =
            File::create(out_file).with_context(|| format!("writing {}", out_file.display()))?;
        let f2 = f.try_clone()?;
        self.spawn(&line, cwd, env, f, f2)
    }

    fn run_split(
        &mut self,
        cmd: &str,
        cwd: &Path,
        env: &Env,
        out: &Path,
        err: &Path,
    ) -> Result<i32> {
        let o = File::create(out).with_context(|| format!("writing {}", out.display()))?;
        let e = File::create(err).with_context(|| format!("writing {}", err.display()))?;
        self.spawn(cmd, cwd, env, o, e)
    }
}

/// A fake for tests: a closure sees (cmd, cwd, env, out, err) and returns the code.
#[cfg(test)]
pub type FakeFn = dyn FnMut(&str, &Path, &Env, &Path, Option<&Path>) -> Result<i32>;

#[cfg(test)]
pub struct FnExec(pub Box<FakeFn>);

#[cfg(test)]
impl Exec for FnExec {
    fn sh(
        &mut self,
        cmd: &str,
        cwd: &Path,
        env: &Env,
        out_file: &Path,
        _lock: Lock,
    ) -> Result<i32> {
        (self.0)(cmd, cwd, env, out_file, None)
    }

    fn run_split(
        &mut self,
        cmd: &str,
        cwd: &Path,
        env: &Env,
        out: &Path,
        err: &Path,
    ) -> Result<i32> {
        (self.0)(cmd, cwd, env, out, Some(err))
    }
}
