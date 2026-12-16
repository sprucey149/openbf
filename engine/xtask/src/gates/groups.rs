//! The gate groups (port of the Gates class of scripts/gates.py): each runs
//! its tool, reads the result and appends rows with a verdict.

use super::exec::{Env, Exec, Lock};
use super::fidelity::{self as fid, FidValues};
use super::plan::{self, GOLDEN_GROUPS};
use super::toml::Tv;
use super::{shlex_join, Row, RunOptions};
use anyhow::Result;
use regex::Regex;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub type GroupFn = Box<dyn FnMut(&mut Gates) -> Result<()>>;
type MeasureFn = Box<dyn FnMut(&Path) -> Result<FidValues>>;
type ConfirmFn = Box<dyn FnMut(&Tv) -> Option<FidValues>>;
type AllowFn = Box<dyn FnMut(&Path) -> BTreeSet<String>>;
type DeclaresFn = Box<dyn FnMut(&Path) -> (Option<String>, BTreeSet<String>)>;
type BuildFn = Box<dyn FnMut(&[&str], &str) -> i32>;

/// Test seams; each defaults to the real thing.
pub struct Hooks {
    pub measure: MeasureFn,
    pub confirm_base: ConfirmFn,
    pub card_allow: AllowFn,
    pub card_exposes: Box<dyn FnMut(&Path) -> String>,
    pub card_declares: DeclaresFn,
    pub vulkan: Box<dyn FnMut() -> Option<Vec<String>>>,
    /// Replaces build_release: (examples, failure gate) -> exit code.
    pub build: Option<BuildFn>,
    /// Replaces golden_plan.
    pub golden_plan: Option<(Vec<String>, String)>,
    /// Replaces a group by name.
    pub groups: std::collections::BTreeMap<String, GroupFn>,
}

impl Hooks {
    pub fn real(repo: &Path) -> Hooks {
        let r1 = repo.to_path_buf();
        let r2 = repo.to_path_buf();
        let r3 = repo.to_path_buf();
        let r4 = repo.to_path_buf();
        Hooks {
            measure: Box::new(fid::fidelity_measure),
            confirm_base: Box::new(move |cfg| {
                fid::confirm_base(cfg, &r1.join(super::CONFIRM_BASE))
            }),
            card_allow: Box::new(move |tree| super::card_fidelity_allow(tree, &r2)),
            card_exposes: Box::new(move |tree| super::card_exposes(tree, &r3)),
            card_declares: Box::new(move |tree| {
                super::oracle_guard::card_declares_for(
                    &super::oracle_guard::process_env(),
                    Some(tree),
                    &r4,
                )
            }),
            vulkan: Box::new(plan::vulkan_devices),
            build: None,
            golden_plan: None,
            groups: Default::default(),
        }
    }
}

pub struct Gates {
    pub repo: PathBuf,
    pub tree: PathBuf,
    pub target: PathBuf,
    pub out: PathBuf,
    pub exp: Tv,
    pub env: Env,
    pub rows: Vec<Row>,
    pub bake_groups: Vec<String>,
    pub parity_allow: String,
    pub keep_goldens: bool,
    pub golden_arg: String,
    pub base: String,
    pub leak_plan: String,
    pub fidelity_dir: Option<PathBuf>,
    pub fidelity_confirm_dir: Option<PathBuf>,
    pub fidelity_both: bool,
    pub fidelity_allow: Option<BTreeSet<String>>,
    pub alignment_reference: Option<String>,
    pub alignment_cases: Vec<String>,
    pub moved_goldens: Vec<String>,
    pub asked: Vec<String>,
    pub golden_mark: PathBuf,
    pub leak_mark: PathBuf,
    pub built: BTreeSet<String>,
    pub build_rc: i32,
    pub protect_done: bool,
    pub fid_done: bool,
    pub exec: Box<dyn Exec>,
    pub hooks: Hooks,
}

fn read_lossy(p: &Path) -> String {
    String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).into_owned()
}

fn same(a: &Path, b: &Path) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

const DASH: &str = "\u{2014}";

impl Gates {
    /// A run's gates from its options (the real tools, gates.toml from repo).
    pub fn new(o: &RunOptions, out: &Path, repo: &Path, exec: Box<dyn Exec>) -> Result<Gates> {
        let exp = super::toml::load(&repo.join(super::GATES_TOML))?;
        let mut env = super::oracle_guard::process_env();
        env.insert("CARGO_TARGET_DIR".into(), o.target.clone());
        std::fs::create_dir_all(out)?;
        let fa = o
            .fidelity_allow
            .as_ref()
            .map(|s| super::split_tokens(s).into_iter().collect());
        let reference = (!o.alignment_reference.is_empty())
            .then(|| o.alignment_reference.clone())
            .or_else(|| {
                std::env::var("OPENBF_ALIGNMENT_REFERENCE")
                    .ok()
                    .filter(|s| !s.is_empty())
            });
        let cases = if o.alignment_cases.is_empty() {
            super::oracle_guard::shlex_split(
                &std::env::var("OPENBF_ALIGNMENT_CASES").unwrap_or_default(),
            )
            .unwrap_or_default()
        } else {
            o.alignment_cases.clone()
        };
        let opt_path = |s: &str| (!s.is_empty()).then(|| PathBuf::from(s));
        Ok(Gates {
            repo: repo.to_path_buf(),
            tree: PathBuf::from(&o.tree),
            target: PathBuf::from(&o.target),
            out: out.to_path_buf(),
            exp,
            env,
            rows: Vec::new(),
            bake_groups: o.bake_groups.clone(),
            parity_allow: o.parity_allow.clone(),
            keep_goldens: o.keep_goldens,
            golden_arg: o.golden_groups.clone(),
            base: o.base.clone(),
            leak_plan: o.leak_plan.clone(),
            fidelity_dir: opt_path(&o.fidelity_dir),
            fidelity_confirm_dir: opt_path(&o.fidelity_confirm_dir),
            fidelity_both: o.fidelity_both,
            fidelity_allow: fa,
            alignment_reference: reference,
            alignment_cases: cases,
            moved_goldens: Vec::new(),
            asked: Vec::new(),
            golden_mark: repo.join(super::FULL_MARK),
            leak_mark: repo.join(super::LEAK_MARK),
            built: BTreeSet::new(),
            build_rc: 0,
            protect_done: false,
            fid_done: false,
            exec,
            hooks: Hooks::real(repo),
        })
    }

    pub fn row(
        &mut self,
        gate: &str,
        cmd: &str,
        rc: i32,
        value: &str,
        expected: &str,
        verdict: &str,
    ) {
        self.rows.push(Row {
            gate: gate.into(),
            cmd: cmd.into(),
            exit: rc,
            value: value.into(),
            expected: expected.into(),
            verdict: verdict.into(),
        });
        println!("[gates] {gate:8} {verdict:6} {value}");
    }

    pub fn p(&self, rel: &str) -> PathBuf {
        self.out.join(rel)
    }

    fn sh(
        &mut self,
        cmd: &str,
        cwd: &Path,
        env: Option<&Env>,
        out: &Path,
        lock: Lock,
    ) -> Result<i32> {
        let env = env.cloned().unwrap_or_else(|| self.env.clone());
        self.exec.sh(cmd, cwd, &env, out, lock)
    }

    fn engine(&self) -> PathBuf {
        self.tree.join("engine")
    }

    /// gates.toml's baseline_dir, relative to the repo.
    fn baseline(&self, name: &str) -> PathBuf {
        let d = self
            .exp
            .get("baseline_dir")
            .map(Tv::as_text)
            .unwrap_or_default();
        self.repo.join(d).join(name)
    }

    /// Run one group by name (a test may replace it).
    pub fn group(&mut self, g: &str) -> Result<()> {
        if let Some(mut f) = self.hooks.groups.remove(g) {
            let r = f(self);
            self.hooks.groups.insert(g.to_string(), f);
            return r;
        }
        match g {
            "ci" => self.g_ci(),
            "gpu" => self.g_gpu(),
            "parity" => self.g_parity(),
            "sim" => self.g_sim(),
            "rounds" => self.g_rounds(),
            "sweep" => self.g_sweep(),
            "arena" => self.g_arena(),
            "leak" => self.g_leak(),
            "bake" => self.g_bake(),
            "map" => self.g_map(),
            "protect" => self.g_protect(),
            "fidelity" => self.g_fidelity(),
            "alignment" => self.g_alignment(),
            _ => anyhow::bail!("unknown group {g}"),
        }
    }

    pub fn g_alignment(&mut self) -> Result<()> {
        let (Some(reference), false) = (
            self.alignment_reference.clone(),
            self.alignment_cases.is_empty(),
        ) else {
            self.row(
                "alignment",
                "cargo xtask alignment check",
                2,
                "reference and source bakes required",
                "--alignment-reference ASSETS --alignment-case NAME=ASSETS",
                "FAIL",
            );
            return Ok(());
        };
        let manifest = self
            .tree
            .join("engine/Cargo.toml")
            .to_string_lossy()
            .into_owned();
        let xtask: Vec<String> = [
            "cargo",
            "run",
            "-q",
            "--locked",
            "--manifest-path",
            &manifest,
            "-p",
            "xtask",
            "--release",
            "--",
            "alignment",
        ]
        .map(String::from)
        .to_vec();
        let case_args: Vec<String> = self
            .alignment_cases
            .iter()
            .flat_map(|c| ["--case".to_string(), c.clone()])
            .collect();
        let report = self.p("alignment.json");
        let rs = |p: &Path| p.to_string_lossy().into_owned();
        let mut cmd = xtask.clone();
        cmd.extend([
            "check".into(),
            "--reference".into(),
            reference.clone(),
            "--out".into(),
            rs(&report),
        ]);
        cmd.extend(["--table".into(), rs(&self.p("alignment.csv"))]);
        cmd.extend(case_args.clone());
        if report.is_file() {
            std::fs::remove_file(&report)?;
        }
        let line = shlex_join(&cmd);
        let tree = self.tree.clone();
        let rc = self.sh(&line, &tree, None, &self.p("alignment.log"), Lock::None)?;
        let mut valid = false;
        let mut clean = false;
        let value = match std::fs::read_to_string(&report)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|e| e.to_string()))
        {
            Err(e) => format!("invalid/missing alignment report: {e}"),
            Ok(rep) => {
                let mut check = xtask.clone();
                check.extend(["validate-report".into(), "--report".into(), rs(&report)]);
                check.extend(["--reference".into(), reference.clone()]);
                check.extend(case_args.clone());
                let vlog = self.p("alignment_validate.log");
                let vrc = self.sh(&shlex_join(&check), &tree, None, &vlog, Lock::None)?;
                let problems: Vec<String> = read_lossy(&vlog)
                    .lines()
                    .map(|l| super::policy::strip(l).to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
                if vrc != 0 {
                    let first: Vec<String> = if problems.is_empty() {
                        vec![format!("validator exit {vrc}")]
                    } else {
                        problems.into_iter().take(3).collect()
                    };
                    format!("invalid report: {}", first.join("; "))
                } else {
                    match alignment_summary(&rep) {
                        Ok((v, c)) => {
                            valid = true;
                            clean = c;
                            v
                        }
                        Err(e) => format!("invalid/missing alignment report: {e}"),
                    }
                }
            }
        };
        let verdict = if rc == 0 && valid && clean {
            "PASS"
        } else {
            "FAIL"
        };
        self.row(
            "alignment",
            &line,
            rc,
            &value,
            "complete report; 0 offenders; 0 unmeasured; 0 extras",
            verdict,
        );
        Ok(())
    }

    /// The release game binary plus only the named examples, each built once
    /// per run; a failed build stops the later ones.
    pub fn build_release(&mut self, examples: &[&str], failure_gate: &str) -> Result<i32> {
        if let Some(f) = self.hooks.build.as_mut() {
            return Ok(f(examples, failure_gate));
        }
        if self.build_rc != 0 {
            return Ok(self.build_rc);
        }
        let want: Vec<String> = std::iter::once("game")
            .chain(examples.iter().copied())
            .filter(|x| !self.built.contains(*x))
            .map(String::from)
            .collect();
        if want.is_empty() {
            return Ok(0);
        }
        let mut args: Vec<String> = Vec::new();
        if want.iter().any(|x| x == "game") {
            args.push("--bins".into());
        }
        let exs: Vec<&String> = want.iter().filter(|x| *x != "game").collect();
        args.extend(exs.iter().map(|x| format!("--example {x}")));
        let cmd = format!("cargo build --release -p game {}", args.join(" "));
        let mut log = if self.built.is_empty() {
            "build_release.txt".to_string()
        } else {
            format!(
                "build_release_{}.txt",
                exs.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("_")
            )
        };
        if failure_gate != "build" {
            log = format!("{failure_gate}_build.txt");
        }
        let eng = self.engine();
        let rc = self.sh(&cmd, &eng, None, &self.p(&log), Lock::None)?;
        if rc != 0 {
            if failure_gate == "build" {
                self.build_rc = rc;
            }
            self.row(
                failure_gate,
                &cmd,
                rc,
                &format!("FAILED {DASH} see {log}"),
                "",
                "FAIL",
            );
        } else {
            self.built.extend(want);
        }
        Ok(rc)
    }

    pub fn g_ci(&mut self) -> Result<()> {
        let eng = self.engine();
        let rc = self.sh("./ci.sh", &eng, None, &self.p("ci.txt"), Lock::Ci)?;
        let n = plan::ci_counts(&read_lossy(&self.p("ci.txt")));
        let e = self.exp.get("ci").cloned().unwrap_or_else(Tv::empty);
        let g = |k: &str| e.get(k).map(Tv::as_text).unwrap_or_default();
        let val = format!("{} / {} / {}", n[0], n[1], n[2]);
        let exp = format!("{} / {} / {}", g("passed"), g("failed"), g("ignored"));
        let verdict = if rc != 0 || n[1] != 0 {
            "FAIL"
        } else if val == exp {
            "PASS"
        } else {
            "MOVED"
        };
        self.row("ci", "./ci.sh", rc, &val, &exp, verdict);
        Ok(())
    }

    /// (groups, why): the golden groups this run regenerates.
    pub fn golden_plan(&self) -> (Vec<String>, String) {
        if let Some(p) = &self.hooks.golden_plan {
            return p.clone();
        }
        if self.golden_arg == "none" {
            return (Vec::new(), "--golden-groups none".into());
        }
        if self.golden_arg != "auto" && self.golden_arg != "all" {
            return (
                self.golden_arg
                    .split(',')
                    .filter(|g| !g.is_empty())
                    .map(String::from)
                    .collect(),
                "--golden-groups".into(),
            );
        }
        plan::plan_goldens(
            &self.tree,
            &self.repo,
            &self.base,
            self.golden_arg == "all",
            &self.golden_mark,
        )
    }

    pub fn g_gpu(&mut self) -> Result<()> {
        let (groups, why) = self.golden_plan();
        #[derive(serde::Serialize)]
        struct GoldensPlan<'a> {
            groups: &'a [String],
            why: &'a str,
        }
        let plan_j = GoldensPlan {
            groups: &groups,
            why: &why,
        };
        super::save_json(&self.p("goldens_plan.json"), &plan_j)?;
        if groups.is_empty() {
            self.row(
                "gpu",
                "goldens skipped (engine/goldens/deps.toml)",
                0,
                &format!("no golden can move: {why}"),
                "goldens unchanged",
                "PASS",
            );
            self.moved_goldens.clear();
            return Ok(());
        }
        println!("[gates] goldens: {} ({why})", groups.join(" "));
        let t = self.tree.display().to_string();
        let tree = self.tree.clone();
        let rc1 = self.sh(
            &format!("{t}/scripts/gpu_tests.sh --render"),
            &tree,
            None,
            &self.p("gpu_render.txt"),
            Lock::Gpu,
        )?;
        let rc2 = self.sh(
            &format!("{t}/scripts/goldens.sh {}", groups.join(" ")),
            &tree,
            None,
            &self.p("goldens_regen.txt"),
            Lock::Gpu,
        )?;
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.tree)
            .args(["status", "--porcelain", "--", "engine/goldens"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let moved: Vec<String> = st
            .lines()
            .filter(|l| !super::policy::strip(l).is_empty())
            .map(|l| super::policy::strip(l.get(3..).unwrap_or("")).to_string())
            .collect();
        if !moved.is_empty() {
            super::goldens::golden_report(&self.tree, &moved, &self.p("goldens"))?;
            println!(
                "[gates] goldens moved: {} {DASH} numbers in goldens/QUANT.md, sheets in goldens/",
                moved.len()
            );
            if !self.keep_goldens {
                for rel in &moved {
                    super::goldens::restore_from_head(&self.tree, rel);
                }
            }
        }
        let (wrong, note) = super::goldens::core_link_check(
            &self.tree,
            &self.target,
            &groups,
            &self.p("goldens_core_link.txt"),
        );
        println!("[gates] goldens: {note}");
        let bad = rc1 != 0 || rc2 != 0 || !wrong.is_empty();
        let verdict = if bad {
            "FAIL"
        } else if !moved.is_empty() {
            "MOVED"
        } else {
            "PASS"
        };
        let all: BTreeSet<&str> = GOLDEN_GROUPS.into_iter().collect();
        let have: BTreeSet<&str> = groups.iter().map(String::as_str).collect();
        if !bad && have == all {
            plan::mark_full(&self.tree, &self.golden_mark);
        }
        let mut value = if moved.is_empty() {
            "goldens unchanged".to_string()
        } else {
            format!(
                "{} moved: {}",
                moved.len(),
                moved
                    .iter()
                    .map(|m| m.replace("engine/goldens/", ""))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        if !wrong.is_empty() {
            value = format!(
                "deps.toml skips core::{}, which a golden test links {DASH} un-skip it; {value}",
                wrong.join(", core::")
            );
        }
        let rc = if rc1 != 0 { rc1 } else { rc2 };
        self.row(
            "gpu",
            &format!("gpu_tests.sh --render + goldens.sh {}", groups.join(" ")),
            rc,
            &value,
            "goldens unchanged",
            verdict,
        );
        self.moved_goldens = moved;
        Ok(())
    }

    pub fn g_sim(&mut self) -> Result<()> {
        if self.build_release(&[], "build")? != 0 {
            return Ok(());
        }
        let mut env = self.env.clone();
        env.insert("ROOT".into(), self.tree.display().to_string());
        env.insert("TARGET".into(), self.target.display().to_string());
        env.insert("OUT".into(), self.p("sim").display().to_string());
        env.insert(
            "BASE".into(),
            self.exp
                .get("motion_base")
                .map(Tv::as_text)
                .unwrap_or_default(),
        );
        let tree = self.tree.clone();
        let script = self.tree.join("scripts/sim_gates.sh").display().to_string();
        let rc = self.sh(
            &script,
            &tree,
            Some(&env),
            &self.p("sim_gates.txt"),
            Lock::None,
        )?;
        let txt = read_lossy(&self.p("sim_gates.txt"));
        let rx = Regex::new(r"sim hash after (\d+) ticks: ([0-9a-f]{16})").unwrap();
        let h: Vec<(String, String)> = rx
            .captures_iter(&txt)
            .map(|c| (c[1].to_string(), c[2].to_string()))
            .collect();
        let got = |t: &str| {
            h.iter()
                .rev()
                .find(|(k, _)| k == t)
                .map(|(_, v)| v.clone())
                .unwrap_or("?".into())
        };
        let e = self.exp.get("sim").cloned().unwrap_or_else(Tv::empty);
        let eg = |k: &str| e.get(k).map(Tv::as_text).unwrap_or_default();
        let val = format!("walk {} aim {} 600 {}", got("407"), got("120"), got("600"));
        let exp = format!(
            "walk {} aim {} 600 {}",
            eg("walk"),
            eg("aim"),
            eg("hash600")
        );
        let motion_ok =
            txt.contains("walk/motion.csv identical") && txt.contains("aim/motion.csv identical");
        let verdict = if val == exp && motion_ok && rc == 0 {
            "PASS"
        } else if h.is_empty() {
            "FAIL"
        } else {
            "MOVED"
        };
        let mv = if motion_ok {
            " motion identical"
        } else {
            " motion DIFFERS"
        };
        self.row(
            "sim",
            "scripts/sim_gates.sh (BASE=motion_base)",
            rc,
            &format!("{val}{mv}"),
            &format!("{exp} motion identical"),
            verdict,
        );
        let eng = self.engine();
        let cmd = format!("{}/release/game --sim-hash 100", self.target.display());
        let rc2 = self.sh(&cmd, &eng, None, &self.p("sim_hash_100.txt"), Lock::None)?;
        let text = read_lossy(&self.p("sim_hash_100.txt"));
        let v = crate::util::split_lines_all(super::policy::strip(&text))
            .last()
            .map(|l| super::policy::strip(l).to_string())
            .unwrap_or_else(|| "?".into());
        let want = eg("hash100");
        let verdict = if v == want {
            "PASS"
        } else if rc2 != 0 {
            "FAIL"
        } else {
            "MOVED"
        };
        self.row("simhash", "game --sim-hash 100", rc2, &v, &want, verdict);
        Ok(())
    }

    pub fn g_rounds(&mut self) -> Result<()> {
        let receipt = self.out.join("rounds").join("results.json");
        if receipt.is_file() {
            std::fs::remove_file(&receipt)?;
        }
        // A resume reruns rounds, a failed build included; later groups build their own.
        if self.build_release(&["round_to_outcome"], "rounds")? != 0 {
            return Ok(());
        }
        let cmd = shlex_join(&[
            "cargo".into(),
            "xtask".into(),
            "sim".into(),
            "round-goldens".into(),
            "--tree".into(),
            self.tree.display().to_string(),
            "--target".into(),
            self.target.display().to_string(),
            "--out".into(),
            self.p("rounds").display().to_string(),
        ]);
        let log = self.p("rounds.log");
        let eng = self.engine();
        let rc = self.sh(&cmd, &eng, None, &log, Lock::None)?;
        let summary = read_lossy(&log)
            .lines()
            .find(|l| l.starts_with("round goldens: "))
            .map(|l| super::policy::strip(l).to_string());
        let verdict = match (&summary, rc) {
            (Some(_), 0) => "PASS",
            (Some(_), 3) => "MOVED",
            _ => "FAIL",
        };
        let value = summary.unwrap_or_else(|| "no round summary (see rounds.log)".into());
        self.row(
            "rounds",
            &cmd,
            rc,
            &value,
            "all round hashes match",
            verdict,
        );
        Ok(())
    }

    /// One run of an example; identical to the baseline = PASS. Anything else
    /// runs it a second time: pair identical = MOVED, pair differs = FAIL.
    /// None when the build failed.
    pub fn pair(&mut self, name: &str, cmd: &str, baseline: &Path) -> Result<Option<bool>> {
        let first = cmd.split_whitespace().next().unwrap_or("");
        if self.build_release(&[first], "build")? != 0 {
            return Ok(None);
        }
        let ex = format!("{}/release/examples/", self.target.display());
        let eng = self.engine();
        let env = self.env.clone();
        let o1 = self.p(&format!("{name}_1.txt"));
        let mut rcs = vec![self.exec.run_split(
            &format!("{ex}{cmd}"),
            &eng,
            &env,
            &o1,
            &self.p(&format!("{name}_1.err")),
        )?];
        let base = same(&o1, baseline);
        if rcs[0] == 0 && base {
            self.row(
                name,
                cmd,
                0,
                "vs baseline identical (single run)",
                "vs baseline identical",
                "PASS",
            );
            return Ok(Some(true));
        }
        let o2 = self.p(&format!("{name}_2.txt"));
        if rcs[0] == 0 {
            rcs.push(self.exec.run_split(
                &format!("{ex}{cmd}"),
                &eng,
                &env,
                &o2,
                &self.p(&format!("{name}_2.err")),
            )?);
        }
        let pair = rcs.len() == 2 && same(&o1, &o2);
        let rc = *rcs.iter().max().unwrap();
        let verdict = if rc != 0 || !pair { "FAIL" } else { "MOVED" };
        let val = format!(
            "pair {}; vs baseline DIFFERS",
            if pair { "identical" } else { "DIFFERS" }
        );
        self.row(
            name,
            &format!("{cmd} \u{d7}2"),
            rc,
            &val,
            "vs baseline identical",
            verdict,
        );
        Ok(Some(base))
    }

    pub fn g_sweep(&mut self) -> Result<()> {
        let bl = self.baseline("sweep_main_1.txt");
        let base = self.pair("sweep", "round_to_outcome 60000 42", &bl)?;
        if base == Some(false) && self.p("sweep_1.txt").exists() {
            let old = read_lossy(&bl);
            let new = read_lossy(&self.p("sweep_1.txt"));
            let key = |l: &str| l.split_whitespace().next().unwrap_or("").to_string();
            let om: std::collections::HashMap<String, String> = crate::util::split_lines_all(&old)
                .into_iter()
                .filter(|l| !super::policy::strip(l).is_empty())
                .map(|l| (key(l), l.to_string()))
                .collect();
            let moved: Vec<&str> = crate::util::split_lines_all(&new)
                .into_iter()
                .filter(|l| {
                    !super::policy::strip(l).is_empty()
                        && om.get(&key(l)).map(String::as_str) != Some(*l)
                })
                .collect();
            std::fs::write(self.p("sweep_moved_rows.txt"), moved.join("\n") + "\n")?;
            println!(
                "[gates] sweep rows that moved: {} (sweep_moved_rows.txt)",
                moved.len()
            );
        }
        // A sweep byte-identical to main's moved no bot: skip the fidelity run
        // unless `fidelity` itself was asked for.
        let enabled = self
            .exp
            .get("fidelity")
            .filter(|f| f.truthy())
            .and_then(|f| f.get("enabled"))
            .map(Tv::truthy)
            .unwrap_or(true);
        if base == Some(true) && !self.asked.iter().any(|g| g == "fidelity") && enabled {
            self.fid_done = true;
            self.row(
                "fidelity",
                "skipped: the sweep is byte-identical to main's",
                0,
                "no behaviour change to measure",
                "",
                "PASS",
            );
            return Ok(());
        }
        self.g_fidelity()
    }

    pub fn g_arena(&mut self) -> Result<()> {
        let a = self.baseline("arena_flat_1.txt");
        self.pair("arena_flat", "arena 3000 42 flat all", &a)?;
        let b = self.baseline("arena_tat2_1.txt");
        self.pair("arena_tat2", "arena 9000 42 tat2 all", &b)?;
        Ok(())
    }

    pub fn g_leak(&mut self) -> Result<()> {
        self.g_ordnance()?;
        if self.leak_plan == "auto" {
            let (run_it, why) =
                plan::plan_leak(&self.tree, &self.repo, &self.base, &self.leak_mark);
            if !run_it {
                self.row(
                    "leak",
                    "leak_census skipped (engine/goldens/leak_deps.toml)",
                    0,
                    &format!("no census input moved: {why}"),
                    "vs baseline identical",
                    "PASS",
                );
                return Ok(());
            }
            println!("[gates] leak: {why}");
        }
        let n0 = self.rows.len();
        // The ratchet is private: beside the baselines.
        let ratchet = self.baseline("leak_census_accepted.txt");
        if !ratchet.exists() {
            self.row(
                "leak",
                "leak_census",
                1,
                &format!("no ratchet at {}", ratchet.display()),
                "a private ratchet",
                "FAIL",
            );
            return Ok(());
        }
        self.env
            .insert("LEAK_ACCEPTED".into(), ratchet.display().to_string());
        let bl = self.baseline("leak_main_1.txt");
        let r = self.pair("leak", "leak_census", &bl);
        self.env.remove("LEAK_ACCEPTED");
        r?;
        let l1 = self.p("leak_1.txt");
        let text = std::fs::read(&l1)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let last_new0 = text
            .as_deref()
            .map(|t| {
                crate::util::split_lines_all(t)
                    .last()
                    .is_some_and(|l| l.contains("new 0"))
            })
            .unwrap_or(true);
        if self.rows.len() > n0 && self.rows[n0..].iter().all(|r| r.verdict != "FAIL") && last_new0
        {
            plan::mark_full(&self.tree, &self.leak_mark);
        }
        if let Some(t) = text {
            let foot: Vec<&str> = crate::util::split_lines_all(&t)
                .into_iter()
                .filter(|l| l.starts_with("leak:"))
                .collect();
            let rx = Regex::new(r"new (\d+)").unwrap();
            let n = foot
                .last()
                .and_then(|f| rx.captures(f))
                .and_then(|m| m[1].parse::<i64>().ok());
            if n != Some(0) {
                let v = foot
                    .last()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "no footer".into());
                self.row("leak_new", "leak_census footer", 0, &v, "new 0", "FAIL");
            }
        }
        Ok(())
    }

    pub fn g_ordnance(&mut self) -> Result<()> {
        let want = self
            .exp
            .get("ordnance")
            .and_then(|o| o.get("footer"))
            .filter(|v| v.truthy())
            .map(Tv::as_text);
        let Some(want) = want else {
            self.row(
                "ordnance",
                "ordnance_census skipped",
                0,
                "no [ordnance] footer in gates.toml",
                "",
                "PASS",
            );
            return Ok(());
        };
        if self.build_release(&["ordnance_census"], "build")? != 0 {
            return Ok(());
        }
        let exe = format!("{}/release/examples/ordnance_census", self.target.display());
        let eng = self.engine();
        let env = self.env.clone();
        let rc = self.exec.run_split(
            &exe,
            &eng,
            &env,
            &self.p("ordnance_1.txt"),
            &self.p("ordnance_1.err"),
        )?;
        let text = read_lossy(&self.p("ordnance_1.txt"));
        let foot: Vec<&str> = crate::util::split_lines_all(&text)
            .into_iter()
            .filter(|l| l.starts_with("ordnance:"))
            .collect();
        let mut got = foot
            .last()
            .map(|l| super::policy::strip(l).to_string())
            .unwrap_or_else(|| "no footer - see ordnance_1.txt / .err".into());
        let ok = rc == 0 && Regex::new(r"\bnew 0$").unwrap().is_match(&got);
        if ok && got != want {
            got += " (counts moved from gates.toml's line, new 0)";
        }
        self.row(
            "ordnance",
            "ordnance_census",
            rc,
            &got,
            &want,
            if ok { "PASS" } else { "FAIL" },
        );
        Ok(())
    }

    pub fn g_bake(&mut self) -> Result<()> {
        let bake_bin = self.target.join("release").join("bake");
        let mut env = self.env.clone();
        env.insert("ROOT".into(), self.tree.display().to_string());
        env.insert("OUT".into(), self.p("bake").display().to_string());
        // Build the tree's OWN bake first: a target seeded from main holds main's.
        let eng = self.engine();
        if self.sh(
            "cargo build --release -p bake",
            &eng,
            None,
            &self.p("build_bake.txt"),
            Lock::None,
        )? != 0
        {
            self.row(
                "bake",
                "cargo build --release -p bake",
                1,
                &format!("FAILED {DASH} see build_bake.txt"),
                "",
                "FAIL",
            );
            return Ok(());
        }
        if is_executable(&bake_bin) {
            env.insert("BAKE".into(), bake_bin.display().to_string());
        }
        // A diff in the bake code bakes every group, declared or not.
        let full = !self.bake_groups.is_empty()
            && plan::touches_bake(&plan::changed_files(&self.tree, &self.base));
        let grp = if full {
            String::new()
        } else {
            self.bake_groups.join(" ")
        };
        let tree = self.tree.clone();
        let rc = self.sh(
            &format!("{}/scripts/scratch_bake.sh {grp}", self.tree.display()),
            &tree,
            Some(&env),
            &self.p("scratch_bake.txt"),
            Lock::Ci,
        )?;
        let mut cenv = super::oracle_guard::process_env();
        cenv.insert("ROOT".into(), self.repo.display().to_string());
        let rc2 = self.sh(
            &format!(
                "{}/scripts/cmp_bake.sh {}",
                self.repo.display(),
                self.p("bake").display()
            ),
            &tree,
            Some(&cenv),
            &self.p("cmp_bake.txt"),
            Lock::None,
        )?;
        let txt = read_lossy(&self.p("cmp_bake.txt"));
        let counted = Regex::new(r"SAME=(\d+) DIFF=(\d+) ONLY_IN_A=(\d+) ONLY_IN_B=(\d+)")
            .unwrap()
            .is_match(&txt);
        if rc != 0 || !counted {
            self.row(
                "bake",
                &format!("scratch_bake.sh {grp} + cmp_bake.sh"),
                if rc != 0 { rc } else { rc2 },
                &format!("FAILED {DASH} see scratch_bake.txt / cmp_bake.txt"),
                "",
                "FAIL",
            );
            return Ok(());
        }
        let files = self
            .exp
            .get("bake")
            .and_then(|b| b.get("files"))
            .map(Tv::as_text)
            .unwrap_or_default();
        let (verdict, val, exp, stray) = plan::bake_verdict(&txt, &self.bake_groups, full, &files);
        if !stray.is_empty() {
            let body: String = stray.iter().map(|(f, g)| format!("{g}\t{f}\n")).collect();
            std::fs::write(self.p("bake_undeclared.txt"), body)?;
        }
        let shown = if grp.is_empty() {
            "(all)".to_string()
        } else {
            grp
        };
        self.row(
            "bake",
            &format!("scratch_bake.sh {shown} + cmp_bake.sh"),
            rc,
            &val,
            &exp,
            &verdict,
        );
        Ok(())
    }

    /// The PS2 parity score: the tree vs main HEAD, per map. Exit 3 = main has
    /// no pose_render yet (no baseline): PASS, said so.
    pub fn g_parity(&mut self) -> Result<()> {
        let allow = if self.parity_allow.is_empty() {
            String::new()
        } else {
            format!(" --allow {}", self.parity_allow)
        };
        let cmd = format!(
            "cargo xtask parity gate --tree {} --target {} --out {}{allow}",
            self.tree.display(),
            self.target.display(),
            self.p("parity").display()
        );
        let eng = self.engine();
        let rc = self.sh(&cmd, &eng, None, &self.p("parity.txt"), Lock::None)?;
        let j: Option<serde_json::Value> =
            std::fs::read_to_string(self.out.join("parity").join("parity.json"))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok());
        let exp = format!(
            "no map +0.5 past main{}",
            if self.parity_allow.is_empty() {
                String::new()
            } else {
                format!(" (declared: {})", self.parity_allow)
            }
        );
        let label = "cargo xtask parity gate";
        if rc == 3 {
            if let Some(j) = j
                .as_ref()
                .filter(|j| j.get("status").and_then(|s| s.as_str()) == Some("no-baseline"))
            {
                let t = j.get("tree").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
                self.row(
                    "parity",
                    label,
                    0,
                    &format!("tree {t:.3}; main has no pose_render \u{2014} no baseline"),
                    &exp,
                    "PASS",
                );
                return Ok(());
            }
        }
        let j = match j.filter(super::json::truthy) {
            Some(j) if rc == 0 || rc == 1 => j,
            _ => {
                self.row(
                    "parity",
                    label,
                    rc,
                    &format!("FAILED {DASH} see parity.txt"),
                    &exp,
                    "FAIL",
                );
                return Ok(());
            }
        };
        let num =
            |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(f64::NAN);
        let rows = j
            .get("rows")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        let name = |r: &serde_json::Value| {
            r.get("map")
                .map(|m| m.as_str().map(String::from).unwrap_or(m.to_string()))
                .unwrap_or_default()
        };
        let past: Vec<String> = rows
            .iter()
            .filter(|r| {
                matches!(
                    r.get("verdict").and_then(|v| v.as_str()),
                    Some("FAIL" | "ALLOWED")
                )
            })
            .map(|r| format!("{} {:+.2}", name(r), num(r, "delta")))
            .collect();
        let better: Vec<String> = rows
            .iter()
            .filter(|r| num(r, "delta") < -0.5)
            .map(|r| format!("{} {:+.2}", name(r), num(r, "delta")))
            .collect();
        let mut val = format!(
            "mean block error {:.3} (main {:.3})",
            num(&j, "tree"),
            num(&j, "main")
        );
        if !past.is_empty() {
            val += &format!("; rose: {}", past.join(", "));
        }
        if !better.is_empty() {
            val += &format!("; improved: {}", better.join(", "));
        }
        val += &format!(" {DASH} parity/parity.md, parity/tree/worst.png");
        let verdict = if rc == 1 {
            "FAIL"
        } else if !past.is_empty() {
            "MOVED"
        } else {
            "PASS"
        };
        self.row("parity", label, rc, &val, &exp, verdict);
        Ok(())
    }

    /// The oracle is not changed by a card that did not declare it.
    pub fn g_protect(&mut self) -> Result<()> {
        if self.protect_done {
            return Ok(());
        }
        self.protect_done = true;
        let cmd = format!("git diff {}...HEAD (oracle paths)", self.base);
        let ch = match super::oracle_guard::changed_by_class(&self.tree, &self.base) {
            Ok(c) => c,
            Err(e) => {
                self.row(
                    "protect",
                    &cmd,
                    1,
                    &e,
                    "successful protected-path comparison",
                    "FAIL",
                );
                return Ok(());
            }
        };
        let tree = self.tree.clone();
        let (cid, ok) = (self.hooks.card_declares)(&tree);
        if ch.is_empty() {
            self.row(
                "protect",
                &cmd,
                0,
                "no protected path changed",
                "none changed",
                "PASS",
            );
            return Ok(());
        }
        let undecl: Vec<&String> = ch.keys().filter(|k| !ok.contains(*k)).collect();
        let lst: Vec<String> = ch
            .iter()
            .map(|(k, v)| {
                let more = if v.len() > 3 {
                    format!(" +{}", v.len() - 3)
                } else {
                    String::new()
                };
                format!(
                    "{k}: {}{more}",
                    v.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
                )
            })
            .collect();
        let lst = lst.join("; ");
        if !undecl.is_empty() {
            let names: Vec<&str> = undecl.iter().map(|s| s.as_str()).collect();
            self.row(
                "protect",
                &cmd,
                1,
                &format!(
                    "UNDECLARED change of the yardstick - {lst} (card {}; declare `oracle=<{}>` on the card if intended)",
                    cid.as_deref().unwrap_or("?"),
                    names.join("|")
                ),
                "none changed",
                "FAIL",
            );
        } else {
            self.row(
                "protect",
                &cmd,
                0,
                &format!("declared by {}: {lst}", cid.as_deref().unwrap_or("None")),
                "none changed",
                "MOVED",
            );
        }
        Ok(())
    }

    pub fn g_map(&mut self) -> Result<()> {
        // `map` is in every landing's list, so the oracle diff rides here.
        self.g_protect()?;
        // In process: the tree's map checked by this binary's size-report.
        let mut buf = Vec::new();
        let rc = if !self.tree.join("engine/crates").is_dir() {
            buf.extend_from_slice(
                format!(
                    "size_report: no engine/crates under {}\n",
                    self.tree.display()
                )
                .as_bytes(),
            );
            2
        } else {
            match crate::size_report::report(&self.tree, true, false, &mut buf) {
                Ok(rc) => rc,
                Err(e) => {
                    buf.extend_from_slice(format!("size-report: error: {e:#}\n").as_bytes());
                    1
                }
            }
        };
        std::fs::write(self.p("size_report.txt"), &buf)?;
        let value = if rc == 0 {
            "ok".to_string()
        } else {
            format!("FAILED {DASH} see size_report.txt")
        };
        self.row(
            "map",
            "cargo xtask size-report --check-map",
            rc,
            &value,
            "ok",
            if rc == 0 { "PASS" } else { "FAIL" },
        );
        Ok(())
    }

    /// SUMMARY.md and results.json.
    pub fn write(&self) -> Result<()> {
        let mut l = vec![
            "| gate | command | exit | value | expected | verdict |".to_string(),
            "|---|---|---|---|---|---|".to_string(),
        ];
        for r in &self.rows {
            l.push(format!(
                "| {} | `{}` | {} | {} | {} | **{}** |",
                r.gate, r.cmd, r.exit, r.value, r.expected, r.verdict
            ));
        }
        let lost: String = self
            .rows
            .iter()
            .filter(|r| r.verdict == plan::ADAPTER_LOST)
            .map(|r| format!("{}\n\n", r.value))
            .collect();
        std::fs::write(
            self.p("SUMMARY.md"),
            format!(
                "{lost}Gates on `{}` (outputs in `{}`)\n\n{}\n",
                self.tree.display(),
                self.out.display(),
                l.join("\n")
            ),
        )?;
        let rows_text =
            crate::json::to_string(&self.rows, crate::json::Style::indent(1).allow_nan())?;
        std::fs::write(self.p("results.json"), rows_text)?;
        println!("{}", l.join("\n"));
        Ok(())
    }
}

fn is_executable(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        m.is_file()
    }
}

/// Python sum() of JSON numbers: an int unless a float is among them.
fn num_sum<'a>(
    items: impl Iterator<Item = &'a serde_json::Value>,
) -> std::result::Result<String, String> {
    let (mut i, mut f, mut any_f) = (0i64, Vec::new(), false);
    for v in items {
        match v {
            serde_json::Value::Bool(b) => i += i64::from(*b),
            serde_json::Value::Number(n) if n.is_i64() => i += n.as_i64().unwrap(),
            serde_json::Value::Number(n) => {
                any_f = true;
                f.push(n.as_f64().unwrap_or(f64::NAN));
            }
            other => return Err(format!("unsupported operand type for +: {other}")),
        }
    }
    Ok(if any_f {
        crate::json::num::float_repr(crate::json::num::fsum(std::iter::once(i as f64).chain(f)))
    } else {
        i.to_string()
    })
}

/// (value, clean) from a validated alignment receipt; Err where the Python
/// read failed on a malformed one.
pub fn alignment_summary(
    report: &serde_json::Value,
) -> std::result::Result<(String, bool), String> {
    let maps = report
        .get("maps")
        .ok_or("'maps'")?
        .as_array()
        .ok_or("maps is not a list")?;
    let mut offenders = Vec::new();
    let mut missing = Vec::new();
    let mut extras = Vec::new();
    for row in maps {
        let counts = row.get("counts").ok_or("'counts'")?;
        let counts = counts.as_object().ok_or("counts is not a dict")?;
        offenders.push(
            counts
                .get("offender")
                .cloned()
                .unwrap_or(serde_json::Value::from(0)),
        );
        missing.push(
            counts
                .get("unmeasured")
                .cloned()
                .unwrap_or(serde_json::Value::from(0)),
        );
        extras.push(
            row.get("extra_source_placements")
                .ok_or("'extra_source_placements'")?
                .clone(),
        );
    }
    let (o, m, e) = (
        num_sum(offenders.iter())?,
        num_sum(missing.iter())?,
        num_sum(extras.iter())?,
    );
    let mut incomplete = 0;
    for row in maps {
        for name in ["terrain", "attachment"] {
            let sub = match row.get(name) {
                None => serde_json::Value::Object(Default::default()),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => return Err(format!("{name} is not a dict")),
            };
            let complete = sub.get("complete") == Some(&serde_json::Value::Bool(true));
            let pass = sub.get("status").and_then(|s| s.as_str()) == Some("pass");
            incomplete += usize::from(!complete || !pass);
        }
    }
    let err = maps
        .iter()
        .any(|r| r.get("error").is_some_and(super::json::truthy));
    let zero = |s: &str| s == "0" || s == "0.0" || s == "-0.0";
    let clean = zero(&o) && zero(&m) && zero(&e) && incomplete == 0 && !err;
    Ok((
        format!(
            "{} source/maps, {o} offending placements, {m} unmeasured, {e} extra, {incomplete} terrain/attachment gaps",
            maps.len()
        ),
        clean,
    ))
}
