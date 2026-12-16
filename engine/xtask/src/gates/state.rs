//! A gates run with its state file: <out>/gates_state.json is written at
//! every group's start and end (arguments, finished groups and rows, the
//! running group and its child pid), so a dead run can be resumed and a
//! detached one polled.

use super::exec::{ChildHook, Exec, RealExec};
use super::groups::Gates;
use super::plan::{self, ADAPTER_LOST, EXIT_ADAPTER_LOST};
use super::{save_json, Row, RunOptions, GATES_TOML, STATE};
use anyhow::Result;
use serde::Serialize;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// 0 every gate PASS, 7 the goldens' adapter is gone, 1 a gate did not pass.
pub fn rows_exit(rows: &[Row]) -> i32 {
    if rows.iter().any(|r| r.verdict == ADAPTER_LOST) {
        return EXIT_ADAPTER_LOST;
    }
    if rows.iter().all(|r| r.verdict == "PASS") {
        0
    } else {
        1
    }
}

pub fn load_state(out: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(out.join(STATE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Local time as isoformat(timespec="seconds").
pub fn now_iso() -> String {
    std::process::Command::new("date")
        .arg("+%Y-%m-%dT%H:%M:%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "0000-00-00T00:00:00".into())
}

use crate::util::sha256_hex;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunArgs {
    #[serde(flatten)]
    pub options: RunOptions,
    pub groups: Vec<String>,
    pub head: String,
    pub gates_toml: String,
}

/// What a finished group's result depends on: a resume keeps it only when
/// all of these are unchanged.
pub fn run_args(o: &RunOptions, groups: &[String], repo: &Path) -> RunArgs {
    let head = plan::git(Path::new(&o.tree), &["rev-parse", "HEAD"]).1;
    let toml = std::fs::read(repo.join(GATES_TOML)).unwrap_or_default();
    RunArgs {
        options: o.clone(),
        groups: groups.to_vec(),
        head,
        gates_toml: sha256_hex(&toml),
    }
}

pub fn rows_from(v: Option<&serde_json::Value>) -> Vec<Row> {
    v.and_then(|r| r.as_array())
        .map(|a| a.iter().filter_map(Row::from_value).collect())
        .unwrap_or_default()
}

fn str_list(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Serialize)]
struct StateDoc {
    args: RunArgs,
    done: Vec<String>,
    rows: Vec<Row>,
    moved_goldens: Vec<String>,
    current: Option<String>,
    child: Option<u32>,
    pid: u32,
    status: String,
    started: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
}

struct StateFile {
    path: PathBuf,
    st: StateDoc,
}

impl StateFile {
    fn save(&self) -> Result<()> {
        save_json(&self.path, &self.st)
    }
}

/// A Gates for these options with the real tools, ready to run.
pub fn real_gates(
    o: &RunOptions,
    out: &Path,
    repo: &Path,
) -> Result<(Gates, Rc<RefCell<Option<ChildHook>>>)> {
    let ex = RealExec::new(repo);
    let slot: Rc<RefCell<Option<ChildHook>>> = Rc::new(RefCell::new(None));
    let s2 = slot.clone();
    let hook: ChildHook = Rc::new(RefCell::new(move |pid: u32| {
        if let Some(h) = s2.borrow().as_ref() {
            (h.borrow_mut())(pid);
        }
    }));
    let ex = RealExec {
        on_child: Some(hook),
        ..ex
    };
    let g = Gates::new(o, out, repo, Box::new(ex) as Box<dyn Exec>)?;
    Ok((g, slot))
}

/// Run the groups on G, writing the state file. With resume, the groups a
/// previous run of the SAME arguments finished are kept; an unfinished one
/// re-runs, and so does every group of a run that finished with a non-PASS
/// row. `child` receives the child-pid hook. Returns the rows.
pub fn run(
    mut g: Gates,
    o: &RunOptions,
    groups: &[String],
    resume: bool,
    adapter_any: bool,
    child: Option<Rc<RefCell<Option<ChildHook>>>>,
) -> Result<Vec<Row>> {
    let args = run_args(o, groups, &g.repo);
    let old = load_state(&g.out);
    let mut done: Vec<String> = Vec::new();
    // A crashed run must not leave the last run's rows behind.
    let stale = g.out.join("results.json");
    if stale.exists() {
        std::fs::remove_file(&stale)?;
    }
    let replay = old.as_ref().is_some_and(|s| {
        s.get("status").and_then(|x| x.as_str()) == Some("finished")
            && s.get("exit") != Some(&serde_json::Value::from(0))
    });
    if resume {
        if let Some(old) = old.as_ref() {
            let args_val = serde_json::to_value(&args)?;
            if old.get("args") == Some(&args_val) && !replay {
                done = str_list(old.get("done"));
                g.rows = rows_from(old.get("rows"));
                if done.iter().any(|d| d == "rounds") {
                    // Bakes, mission overrides and unstaged source may move at the same HEAD.
                    done.retain(|d| d != "rounds");
                    g.rows.retain(|r| r.gate != "rounds");
                }
                g.moved_goldens = str_list(old.get("moved_goldens"));
                let kept = if done.is_empty() {
                    "nothing".into()
                } else {
                    done.join(" ")
                };
                let left: Vec<&str> = groups
                    .iter()
                    .filter(|x| !done.contains(x))
                    .map(String::as_str)
                    .collect();
                println!(
                    "[gates] --resume: kept {kept}; running {}",
                    if left.is_empty() {
                        "nothing".into()
                    } else {
                        left.join(" ")
                    }
                );
            } else {
                let why = if replay {
                    "finished with a failure (it re-runs whole)"
                } else {
                    "other arguments, another HEAD or another gates.toml"
                };
                println!("[gates] --resume: the saved run had {why} \u{2014} starting fresh");
            }
        }
    }
    let sf = Rc::new(RefCell::new(StateFile {
        path: g.out.join(STATE),
        st: StateDoc {
            args,
            done: done.clone(),
            rows: g.rows.clone(),
            moved_goldens: g.moved_goldens.clone(),
            current: None,
            child: None,
            pid: std::process::id(),
            status: "running".into(),
            started: now_iso(),
            exit: None,
            ended: None,
        },
    }));
    if let Some(slot) = &child {
        let s2 = sf.clone();
        let h: ChildHook = Rc::new(RefCell::new(move |pid: u32| {
            let mut s = s2.borrow_mut();
            s.st.child = Some(pid);
            let _ = s.save();
        }));
        *slot.borrow_mut() = Some(h);
    }
    let finish = |g: &Gates, sf: &Rc<RefCell<StateFile>>, code: i32| -> Result<()> {
        let mut s = sf.borrow_mut();
        s.st.status = "finished".into();
        s.st.exit = Some(code);
        s.st.rows = g.rows.clone();
        s.st.ended = Some(now_iso());
        s.save()
    };
    if groups.iter().any(|x| x == "gpu")
        && !done.iter().any(|x| x == "gpu")
        && !adapter_any
        && !g.golden_plan().0.is_empty()
    {
        let devs = (g.hooks.vulkan)();
        let want = std::env::var("OPENBF_GOLDEN_ADAPTER").ok();
        let (present, line) = plan::adapter_check(devs.as_deref(), want.as_deref());
        println!("[gates] {line}");
        if !present {
            g.row(
                "gpu",
                "vulkaninfo --summary",
                EXIT_ADAPTER_LOST,
                &line,
                "the goldens' adapter present",
                ADAPTER_LOST,
            );
            g.write()?;
            finish(&g, &sf, EXIT_ADAPTER_LOST)?;
            return Ok(g.rows);
        }
    }
    // The sweep skips the fidelity rows on an identical sweep unless asked for.
    g.asked = groups.to_vec();
    let result = (|| -> Result<()> {
        for grp in groups {
            if done.contains(grp) {
                continue;
            }
            {
                let mut s = sf.borrow_mut();
                s.st.current = Some(grp.clone());
                s.st.child = None;
                s.save()?;
            }
            g.group(grp)?;
            done.push(grp.clone());
            let mut s = sf.borrow_mut();
            s.st.done = done.clone();
            s.st.rows = g.rows.clone();
            s.st.moved_goldens = g.moved_goldens.clone();
            s.st.current = None;
            s.st.child = None;
            s.save()?;
        }
        Ok(())
    })();
    if let Some(slot) = &child {
        *slot.borrow_mut() = None;
    }
    result?;
    g.write()?;
    finish(&g, &sf, rows_exit(&g.rows))?;
    Ok(g.rows)
}

/// pid is a live process whose command line holds needle (against pid reuse).
pub fn alive(pid: Option<&serde_json::Value>, needle: &str) -> bool {
    let Some(pid) = pid.and_then(|p| p.as_i64()) else {
        return false;
    };
    if cfg!(target_os = "linux") {
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            return false;
        };
        return needle.is_empty() || String::from_utf8_lossy(&cmdline).contains(needle);
    }
    let live = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .is_ok_and(|o| o.status.success());
    // No /proc to read the command line: a needle cannot be confirmed.
    live && needle.is_empty()
}

/// One line and a code: 0 finished, 3 running, 4 dead (resume it), 5 no state.
pub fn status_line(out: &Path) -> (String, i32) {
    let o = out.display();
    let Some(st) = load_state(out) else {
        return (format!("gates {o}: no state"), 5);
    };
    let done = str_list(st.get("done"));
    let done = if done.is_empty() {
        "-".into()
    } else {
        done.join(" ")
    };
    let s = |k: &str| st.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    if s("status") == "finished" {
        let bad: Vec<String> = rows_from(st.get("rows"))
            .iter()
            .filter(|r| r.verdict != "PASS")
            .map(|r| format!("{}={}", r.gate, r.verdict))
            .collect();
        let tail = if bad.is_empty() {
            "every gate PASS".into()
        } else {
            bad.join(" ")
        };
        return (
            format!("gates {o}: FINISHED {} \u{2014} {tail}", s("ended")),
            0,
        );
    }
    let live = alive(st.get("pid"), "gates");
    let cur = if s("current").is_empty() {
        "-".into()
    } else {
        s("current")
    };
    let ch = match st.get("child").and_then(|c| c.as_i64()) {
        Some(c) => format!(
            ", child {c} {}",
            if alive(st.get("child"), "") {
                "alive"
            } else {
                "dead"
            }
        ),
        None => String::new(),
    };
    let pid = st.get("pid").map(|p| p.to_string()).unwrap_or_default();
    if live {
        return (
            format!("gates {o}: RUNNING pid {pid} \u{2014} done [{done}], now {cur}{ch}"),
            3,
        );
    }
    (
        format!(
            "gates {o}: DEAD pid {pid} \u{2014} done [{done}], died in {cur}{ch} \u{2014} `cargo xtask gates --out {o} --resume`"
        ),
        4,
    )
}

/// Re-run this command line in a new process group (it outlives the
/// caller), output to <out>/<log_name>; returns the pid.
pub fn detach(out: &Path, argv: &[String], log_name: &str) -> Result<u32> {
    use std::io::Write;
    std::fs::create_dir_all(out)?;
    let log = out.join(log_name);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    writeln!(
        f,
        "\n=== detached {}: {}",
        now_iso().replace('T', " "),
        argv.join(" ")
    )?;
    let f2 = f.try_clone()?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(argv)
        .stdin(std::process::Stdio::null())
        .stdout(f)
        .stderr(f2);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd.spawn()?;
    println!("detached: pid {}, log {}", child.id(), log.display());
    Ok(child.id())
}
