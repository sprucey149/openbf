//! cargo xtask gates: run the project's gates on a tree and compare them with
//! engine/artifacts/loop/gates.toml (port of scripts/gates.py). It runs,
//! records and compares; the card's declared moves and the session's
//! judgement decide whether a move is acceptable.
//!
//! Also here: cargo xtask bake-versions (the bake groups' version guard) and
//! cargo xtask oracle-guard (the PreToolUse hook and the protect group).
//!
//! Groups (each writes rows; SUMMARY.md and results.json in --out):
//!   ci       ./ci.sh; passed/failed/ignored vs [ci]
//!   gpu      gpu_tests.sh --render, then goldens.sh REGENERATES the goldens a
//!            change can move (engine/goldens/deps.toml); moved ones are
//!            quantified, sheeted and restored from HEAD unless --keep-goldens
//!   sim      scripts/sim_gates.sh and `game --sim-hash 100`
//!   rounds   cargo xtask sim round-goldens
//!   sweep    round_to_outcome 60000 42 vs <baseline_dir>/sweep_main_1.txt; a
//!            differing run runs twice (pair identical = MOVED, else FAIL);
//!            then the fidelity rows unless the sweep is identical
//!   arena    arena flat and tat2, the same way
//!   leak     leak_census (and ordnance_census); its footer's `new` must be 0
//!   bake     scratch_bake.sh then cmp_bake.sh (card BAKEG: a bake-code diff
//!            bakes every group and fails on an undeclared group)
//!   alignment  cargo xtask alignment check + validate-report
//!   map      cargo xtask size-report --check-map, in process (and protect)
//!   parity   cargo xtask parity gate (per-map block error vs main)
//!   fidelity cargo xtask fidelity sweep-seeds --botq vs gates.toml [fidelity]
//!   protect  protected paths changed without a declaration FAIL
//! --auto picks the groups from the files changed since --base. Exit 0 =
//! every gate PASS, 1 = a gate did not, 7 = ADAPTER LOST (the goldens' GPU is
//! gone; nothing ran).

pub mod bake_versions;
pub mod exec;
pub mod fidelity;
mod fidelity_gate;
pub mod goldens;
pub mod groups;
pub mod json;
pub mod oracle_guard;
pub mod oracle_table;
pub mod plan;
pub mod policy;
pub mod state;
pub mod toml;

#[cfg(test)]
mod bake_versions_tests;
#[cfg(test)]
mod fidelity_tests;
#[cfg(test)]
mod oracle_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod run_tests;

use crate::util::{repo_root, usage};
use anyhow::Result;
use json::J;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const GATES_TOML: &str = "engine/artifacts/loop/gates.toml";
pub const FULL_MARK: &str = "engine/artifacts/loop/goldens_full.sha";
/// The last clean census run (card GSPD).
pub const LEAK_MARK: &str = "engine/artifacts/loop/leak_full.sha";
pub const CONFIRM_BASE: &str = "engine/artifacts/lead_tmp/loop_baselines/fidelity_confirm_main.json";
pub const STATE: &str = "gates_state.json";
pub const ALL: [&str; 13] = [
    "ci", "gpu", "parity", "sim", "rounds", "sweep", "arena", "leak", "bake", "map", "protect", "fidelity",
    "alignment",
];

pub const HELP: &str = "\
gates --out DIR (--auto [--base main] | --groups G...) [options]
                                                  run the gates, compare with gates.toml
gates --out DIR --status | --resume | --detach    poll, resume or background a run
gates --plan [--tree T] [--base main]             print the --auto group, golden and leak plan
gates --rebaseline-fidelity FILE [--only M,..] [--source S]
                                                  write a fidelity run into gates.toml
bake-versions check|bump|neutral [args]           the bake groups' version guard
oracle-guard hook|check|changed|selftest|install  the oracle guard (PreToolUse hook)";

/// One gate result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub gate: String,
    pub cmd: String,
    pub exit: i32,
    pub value: String,
    pub expected: String,
    pub verdict: String,
}

impl Row {
    pub fn to_json(&self) -> J {
        J::Obj(vec![
            ("gate".into(), J::s(&self.gate)),
            ("cmd".into(), J::s(&self.cmd)),
            ("exit".into(), J::Int(i64::from(self.exit))),
            ("value".into(), J::s(&self.value)),
            ("expected".into(), J::s(&self.expected)),
            ("verdict".into(), J::s(&self.verdict)),
        ])
    }

    pub fn from_value(v: &serde_json::Value) -> Option<Row> {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        Some(Row {
            gate: s("gate"),
            cmd: s("cmd"),
            exit: v.get("exit").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            value: s("value"),
            expected: s("expected"),
            verdict: v.get("verdict")?.as_str()?.to_string(),
        })
    }
}

/// The options a run's result depends on (saved in the state file).
#[derive(Clone, Debug, PartialEq)]
pub struct RunOptions {
    pub tree: String,
    pub target: String,
    pub bake_groups: Vec<String>,
    pub keep_goldens: bool,
    pub parity_allow: String,
    pub golden_groups: String,
    pub base: String,
    pub leak_plan: String,
    /// None: the card's declarations decide; Some("") allows nothing.
    pub fidelity_allow: Option<String>,
    pub fidelity_dir: String,
    pub fidelity_confirm_dir: String,
    pub fidelity_both: bool,
    pub alignment_reference: String,
    pub alignment_cases: Vec<String>,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            tree: String::new(),
            target: String::new(),
            bake_groups: Vec::new(),
            keep_goldens: false,
            parity_allow: String::new(),
            golden_groups: "auto".into(),
            base: "main".into(),
            leak_plan: "always".into(),
            fidelity_allow: None,
            fidelity_dir: String::new(),
            fidelity_confirm_dir: String::new(),
            fidelity_both: false,
            alignment_reference: String::new(),
            alignment_cases: Vec::new(),
        }
    }
}

impl RunOptions {
    pub fn to_json(&self) -> J {
        J::Obj(vec![
            ("tree".into(), J::s(&self.tree)),
            ("target".into(), J::s(&self.target)),
            ("bake_groups".into(), J::strs(&self.bake_groups)),
            ("keep_goldens".into(), J::Bool(self.keep_goldens)),
            ("parity_allow".into(), J::s(&self.parity_allow)),
            ("golden_groups".into(), J::s(&self.golden_groups)),
            ("base".into(), J::s(&self.base)),
            ("leak_plan".into(), J::s(&self.leak_plan)),
            (
                "fidelity_allow".into(),
                self.fidelity_allow.as_ref().map(J::s).unwrap_or(J::Null),
            ),
            ("fidelity_dir".into(), J::s(&self.fidelity_dir)),
            ("fidelity_confirm_dir".into(), J::s(&self.fidelity_confirm_dir)),
            ("fidelity_both".into(), J::Bool(self.fidelity_both)),
            ("alignment_reference".into(), J::s(&self.alignment_reference)),
            ("alignment_cases".into(), J::strs(&self.alignment_cases)),
        ])
    }

    /// The saved options of a state file; a missing or empty one takes its
    /// default (older provenance cannot match a new complete run key).
    pub fn from_saved(v: &serde_json::Value) -> RunOptions {
        let d = RunOptions::default();
        let s = |k: &str, def: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .filter(|x| !x.is_empty())
                .unwrap_or(def)
                .to_string()
        };
        let l = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let b = |k: &str| v.get(k).is_some_and(json::truthy);
        RunOptions {
            tree: s("tree", &d.tree),
            target: s("target", &d.target),
            bake_groups: l("bake_groups"),
            keep_goldens: b("keep_goldens"),
            parity_allow: s("parity_allow", ""),
            golden_groups: s("golden_groups", &d.golden_groups),
            base: s("base", &d.base),
            leak_plan: s("leak_plan", &d.leak_plan),
            fidelity_allow: v.get("fidelity_allow").and_then(|x| x.as_str()).map(String::from),
            fidelity_dir: s("fidelity_dir", ""),
            fidelity_confirm_dir: s("fidelity_confirm_dir", ""),
            fidelity_both: b("fidelity_both"),
            alignment_reference: s("alignment_reference", ""),
            alignment_cases: l("alignment_cases"),
        }
    }
}

/// Write-then-rename, so a kill mid-write never leaves half a file.
pub fn save_json(path: &Path, obj: &J) -> Result<()> {
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    std::fs::write(&tmp, obj.dumps(Some(1), false))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// re.split(r"[,\s]+", s) without the empty pieces.
pub fn split_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || crate::util::py_space(c))
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

/// shlex.quote.
pub fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

pub fn shlex_join(args: &[String]) -> String {
    args.iter().map(|a| shlex_quote(a)).collect::<Vec<_>>().join(" ")
}

/// `fidelity=` tokens of the running card's COMMITTED header, and the
/// gates.toml [approvals.<CARD>] fidelity entry.
pub fn card_fidelity_allow(tree: &Path, repo: &Path) -> BTreeSet<String> {
    let env = oracle_guard::process_env();
    let (cid, _) = oracle_guard::card_declares_for(&env, Some(tree), repo);
    let Some(cid) = cid else {
        return BTreeSet::new();
    };
    let mut toks = BTreeSet::new();
    let decl = oracle_guard::declares_of(&oracle_guard::committed_card(&cid, repo));
    for part in decl.split(';') {
        let (k, v) = policy::strip(part).split_once('=').unwrap_or((policy::strip(part), ""));
        if policy::strip(k) == "fidelity" {
            toks.extend(split_tokens(v));
        }
    }
    toks.extend(split_tokens(&oracle_guard::approved(&cid, "fidelity", repo)));
    toks
}

/// The `exposes` of the running card's approval ("" = an ordinary approval).
pub fn card_exposes(tree: &Path, repo: &Path) -> String {
    let env = oracle_guard::process_env();
    match oracle_guard::card_declares_for(&env, Some(tree), repo).0 {
        Some(cid) => oracle_guard::approved(&cid, "exposes", repo),
        None => String::new(),
    }
}

fn abspath(p: &str) -> String {
    let path = Path::new(p);
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    oracle_guard::normpath(&abs.to_string_lossy())
}

/// The parsed command line.
#[derive(Default)]
struct Cli {
    out: Option<String>,
    tree: Option<String>,
    target: Option<String>,
    groups: Vec<String>,
    auto: bool,
    alignment_reference: Option<String>,
    alignment_cases: Vec<String>,
    base: Option<String>,
    bake_groups: Vec<String>,
    keep_goldens: bool,
    golden_groups: Option<String>,
    leak_plan: Option<String>,
    parity_allow: Option<String>,
    fidelity_dir: Option<String>,
    fidelity_confirm_dir: Option<String>,
    fidelity_allow: Option<String>,
    rebaseline_fidelity: Option<String>,
    only: Option<String>,
    fidelity_both: bool,
    source: String,
    detach: bool,
    adapter_any: bool,
    status: bool,
    resume: bool,
    plan: bool,
}

fn parse_cli(args: &[String]) -> Result<Cli> {
    let mut c = Cli::default();
    let mut i = 0;
    let val = |i: &mut usize, name: &str| -> Result<String> {
        *i += 1;
        match args.get(*i) {
            Some(v) if !v.starts_with("--") || v == "--" => Ok(v.clone()),
            Some(v) if name == "--fidelity-allow" => Ok(v.clone()),
            _ => usage(format!("argument {name}: expected one argument")),
        }
    };
    let many = |i: &mut usize| -> Vec<String> {
        let mut v = Vec::new();
        while *i + 1 < args.len() && !args[*i + 1].starts_with("--") {
            *i += 1;
            v.push(args[*i].clone());
        }
        v
    };
    while i < args.len() {
        let a = args[i].as_str();
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a, None),
        };
        let get = |i: &mut usize| -> Result<String> {
            match &inline {
                Some(v) => Ok(v.clone()),
                None => val(i, name),
            }
        };
        match name {
            "--out" => c.out = Some(get(&mut i)?),
            "--tree" => c.tree = Some(get(&mut i)?),
            "--target" => c.target = Some(get(&mut i)?),
            "--groups" => {
                let g = many(&mut i);
                if g.is_empty() {
                    return usage("argument --groups: expected at least one argument");
                }
                if let Some(bad) = g.iter().find(|x| !ALL.contains(&x.as_str())) {
                    return usage(format!("argument --groups: invalid choice: '{bad}'"));
                }
                c.groups = g;
            }
            "--auto" => c.auto = true,
            "--alignment-reference" => c.alignment_reference = Some(get(&mut i)?),
            "--alignment-case" => c.alignment_cases.push(get(&mut i)?),
            "--base" => c.base = Some(get(&mut i)?),
            "--bake-groups" => c.bake_groups = many(&mut i),
            "--keep-goldens" => c.keep_goldens = true,
            "--golden-groups" => c.golden_groups = Some(get(&mut i)?),
            "--leak-plan" => {
                let v = get(&mut i)?;
                if v != "always" && v != "auto" {
                    return usage(format!("argument --leak-plan: invalid choice: '{v}'"));
                }
                c.leak_plan = Some(v);
            }
            "--parity-allow" => c.parity_allow = Some(get(&mut i)?),
            "--fidelity-dir" => c.fidelity_dir = Some(get(&mut i)?),
            "--fidelity-confirm-dir" => c.fidelity_confirm_dir = Some(get(&mut i)?),
            "--fidelity-allow" => c.fidelity_allow = Some(get(&mut i)?),
            "--rebaseline-fidelity" => c.rebaseline_fidelity = Some(get(&mut i)?),
            "--only" => c.only = Some(get(&mut i)?),
            "--fidelity-both" => c.fidelity_both = true,
            "--source" => c.source = get(&mut i)?,
            "--detach" => c.detach = true,
            "--adapter-any" => c.adapter_any = true,
            "--status" => c.status = true,
            "--resume" => c.resume = true,
            "--plan" => c.plan = true,
            _ => return usage(format!("unrecognized argument: {a}\n{HELP}")),
        }
        i += 1;
    }
    Ok(c)
}

fn today() -> String {
    state::now_iso().split('T').next().unwrap_or("").to_string()
}

/// --plan: what --auto would run on a tree, without running it.
pub fn plan_json(tree: &Path, base: &str, repo: &Path) -> J {
    let (groups, files) = plan::auto_groups(tree, base);
    let gm = repo.join(FULL_MARK);
    let lm = repo.join(LEAK_MARK);
    let (gg, gwhy) = plan::plan_goldens(tree, repo, base, false, &gm);
    let (leak, lwhy) = plan::plan_leak(tree, repo, base, &lm);
    J::Obj(vec![
        ("files".into(), J::Int(files.len() as i64)),
        ("groups".into(), J::strs(&groups)),
        ("golden_groups".into(), J::strs(&gg)),
        ("golden_why".into(), J::s(gwhy)),
        ("leak_runs".into(), J::Bool(leak)),
        ("leak_why".into(), J::s(lwhy)),
    ])
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let repo = repo_root();
    let c = parse_cli(&args)?;
    if c.plan {
        let tree = PathBuf::from(abspath(c.tree.as_deref().unwrap_or(&repo.to_string_lossy())));
        println!("{}", plan_json(&tree, c.base.as_deref().unwrap_or("main"), &repo).dumps(Some(1), false));
        return Ok(0);
    }
    if let Some(nj) = &c.rebaseline_fidelity {
        let only: Option<BTreeSet<String>> = c.only.as_ref().map(|o| o.split(',').map(String::from).collect());
        let toml_path = repo.join(GATES_TOML);
        fidelity::fidelity_rebaseline(&toml_path, Path::new(nj), only.as_ref(), &c.source, &today())?;
        println!("gates.toml [fidelity] rewritten from {nj}");
        let cj = Path::new(nj).parent().unwrap_or(Path::new("")).join("fidelity_confirm_new.json");
        if cj.exists() && c.only.is_none() {
            let cb = repo.join(CONFIRM_BASE);
            std::fs::create_dir_all(cb.parent().unwrap())?;
            let mut d = J::from_value(&serde_json::from_str(&std::fs::read_to_string(&cj)?)?);
            let src = if c.source.is_empty() { cj.display().to_string() } else { c.source.clone() };
            d.set("source", J::s(src));
            std::fs::write(&cb, d.dumps(Some(1), true))?;
            let seeds = d.get("seeds").map(|s| s.dumps(None, false)).unwrap_or_default();
            println!("main's confirm-seed values ({}) written to {}", seeds.trim_matches('"'), cb.display());
        } else if c.only.is_none() {
            println!(
                "NOTE: no fidelity_confirm_new.json beside it (run the baseline with --fidelity-both): a per-map failure is \
                 confirmed against the seeds 1-8 baseline, which lets block-to-block noise through"
            );
        }
        return Ok(0);
    }
    let Some(out) = &c.out else {
        return usage("--out is required");
    };
    let out = PathBuf::from(abspath(out));
    if c.status {
        let (line, code) = state::status_line(&out);
        println!("{line}");
        return Ok(code);
    }
    let st = state::load_state(&out);
    if let Some(st) = &st {
        let running = st.get("status").and_then(|s| s.as_str()) == Some("running");
        if running && state::alive(st.get("pid"), "gates") {
            eprintln!(
                "a gates run (pid {}) is running on {} \u{2014} poll `--status`",
                st.get("pid").map(|p| p.to_string()).unwrap_or_default(),
                out.display()
            );
            return Ok(1);
        }
        if c.resume && running && state::alive(st.get("child"), "") {
            eprintln!(
                "--resume: the dead run's child (pid {}) is still running and writing into {} \u{2014} wait for it or kill it first",
                st.get("child").map(|p| p.to_string()).unwrap_or_default(),
                out.display()
            );
            return Ok(1);
        }
    }
    if c.detach {
        let mut argv = vec!["gates".to_string()];
        argv.extend(args.iter().filter(|a| *a != "--detach").cloned());
        state::detach(&out, &argv, "gates.log")?;
        return Ok(0);
    }
    let (opts, groups) = if c.resume && c.groups.is_empty() && !c.auto {
        let Some(st) = &st else {
            eprintln!("--resume: no state in {}", out.display());
            return Ok(1);
        };
        let saved = st.get("args").cloned().unwrap_or_default();
        let groups: Vec<String> = saved
            .get("groups")
            .and_then(|g| g.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .unwrap_or_default();
        (RunOptions::from_saved(&saved), groups)
    } else {
        let tree = abspath(c.tree.as_deref().unwrap_or(&repo.to_string_lossy()));
        let target = abspath(&c.target.clone().unwrap_or_else(|| format!("{tree}/engine/target")));
        let base = c.base.clone().unwrap_or_else(|| "main".into());
        let mut leak_plan = c.leak_plan.clone();
        let groups = if c.auto {
            leak_plan = leak_plan.or(Some("auto".into()));
            let (g, files) = plan::auto_groups(Path::new(&tree), &base);
            println!("[gates] --auto: {} files changed since {base} -> groups {}", files.len(), g.join(" "));
            g
        } else if c.groups.is_empty() {
            ["ci", "gpu", "map", "alignment"].map(String::from).to_vec()
        } else {
            c.groups.clone()
        };
        let groups: Vec<String> = ALL.iter().filter(|g| groups.iter().any(|x| x == *g)).map(|g| g.to_string()).collect();
        let d = RunOptions::default();
        let opts = RunOptions {
            tree,
            target,
            bake_groups: c.bake_groups.clone(),
            keep_goldens: c.keep_goldens,
            parity_allow: c.parity_allow.clone().unwrap_or_default(),
            golden_groups: c.golden_groups.clone().filter(|g| !g.is_empty()).unwrap_or(d.golden_groups),
            base,
            leak_plan: leak_plan.filter(|l| !l.is_empty()).unwrap_or(d.leak_plan),
            fidelity_allow: c.fidelity_allow.clone(),
            fidelity_dir: c.fidelity_dir.clone().unwrap_or_default(),
            fidelity_confirm_dir: c.fidelity_confirm_dir.clone().unwrap_or_default(),
            fidelity_both: c.fidelity_both,
            alignment_reference: c.alignment_reference.clone().unwrap_or_default(),
            alignment_cases: c.alignment_cases.clone(),
        };
        (opts, groups)
    };
    let adapter_any = c.adapter_any || std::env::var("OPENBF_ADAPTER_ANY").as_deref() == Ok("1");
    let (g, slot) = state::real_gates(&opts, &out, &repo)?;
    let rows = state::run(g, &opts, &groups, c.resume, adapter_any, Some(slot))?;
    Ok(state::rows_exit(&rows))
}
