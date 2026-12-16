//! Port of scripts/tests/test_gate_boundaries.py, test_gates_alignment.py
//! and the GatesParity cases: the gate boundaries with faked tools.

use super::exec::{Env, FnExec};
use super::fidelity::{FidValues, Metric};
use super::groups::Gates;
use super::plan_tests::{gates_for, Repo};
use super::{state, Row, RunOptions};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

fn quiet_exec() -> FnExec {
    FnExec(Box::new(
        |_: &str, _: &Path, _: &Env, out: &Path, err: Option<&Path>| {
            std::fs::write(out, "")?;
            if let Some(e) = err {
                std::fs::write(e, "")?;
            }
            Ok(0)
        },
    ))
}

fn verdicts(rows: &[Row]) -> Vec<(String, String)> {
    rows.iter()
        .map(|r| (r.gate.clone(), r.verdict.clone()))
        .collect()
}

#[test]
fn rounds_build_failure_clears_previous_receipt() {
    let r = Repo::new();
    let out = r.tmp.join("out");
    let ran = Rc::new(RefCell::new(0));
    let r2 = ran.clone();
    let ex = FnExec(Box::new(
        move |_: &str, _: &Path, _: &Env, _: &Path, _: Option<&Path>| {
            *r2.borrow_mut() += 1;
            Ok(0)
        },
    ));
    let mut g = gates_for(&r.dir, &out, "", ex);
    let builds = Rc::new(RefCell::new(Vec::new()));
    let b2 = builds.clone();
    g.hooks.build = Some(Box::new(move |ex: &[&str], gate: &str| {
        b2.borrow_mut().push((ex.join(" "), gate.to_string()));
        101
    }));
    let receipt = out.join("rounds").join("results.json");
    std::fs::create_dir_all(receipt.parent().unwrap()).unwrap();
    std::fs::write(&receipt, "stale receipt").unwrap();
    g.g_rounds().unwrap();
    assert_eq!(
        *builds.borrow(),
        vec![("round_to_outcome".to_string(), "rounds".to_string())]
    );
    assert_eq!(*ran.borrow(), 0);
    assert!(!receipt.exists());
}

#[test]
fn rounds_build_failure_is_replaced_when_resumed() {
    let r = Repo::new();
    let out = r.tmp.join("out");
    let groups = vec!["rounds".to_string(), "protect".to_string()];
    let o = RunOptions {
        tree: r.dir.display().to_string(),
        ..RunOptions::default()
    };
    let make = |resumed: bool, builds: Rc<RefCell<Vec<String>>>| -> Gates {
        let ex = FnExec(Box::new(
            move |cmd: &str, _: &Path, _: &Env, log: &Path, _: Option<&Path>| {
                if cmd.starts_with("cargo build") {
                    builds.borrow_mut().push(cmd.to_string());
                    std::fs::write(log, "")?;
                    return Ok(if !resumed && cmd.contains("--example round_to_outcome") {
                        101
                    } else {
                        0
                    });
                }
                std::fs::write(log, "round goldens: 14 PASS\n")?;
                Ok(0)
            },
        ));
        let mut g = gates_for(&r.dir, &out, "", ex);
        g.hooks.build = None;
        g.hooks.groups.insert(
            "protect".into(),
            Box::new(move |g: &mut Gates| {
                if !resumed {
                    g.build_release(&["ordnance_census"], "build")?;
                    anyhow::bail!("interrupted");
                }
                g.row("protect", "probe", 0, "clean", "clean", "PASS");
                Ok(())
            }),
        );
        g
    };
    let builds = Rc::new(RefCell::new(Vec::new()));
    let g = make(false, builds.clone());
    assert!(state::run(g, &o, &groups, false, true, None).is_err());
    let saved = state::load_state(&out).unwrap();
    assert_eq!(saved["done"], serde_json::json!(["rounds"]));
    let rows = state::rows_from(saved.get("rows"));
    assert_eq!(verdicts(&rows), vec![("rounds".into(), "FAIL".into())]);
    assert!(
        builds.borrow()[1].contains("--example ordnance_census"),
        "{:?}",
        builds.borrow()
    );
    let g = make(true, Rc::new(RefCell::new(Vec::new())));
    let rows = state::run(g, &o, &groups, true, true, None).unwrap();
    assert_eq!(
        verdicts(&rows),
        vec![
            ("rounds".into(), "PASS".into()),
            ("protect".into(), "PASS".into())
        ]
    );
}

fn metric(agg: Option<f64>, maps: &[(&str, f64)]) -> Metric {
    Metric {
        maps: maps.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        agg,
        int: false,
    }
}

fn vals(m: Option<Metric>) -> FidValues {
    m.into_iter().map(|m| ("still".to_string(), m)).collect()
}

const CFG: &str = "[fidelity]\nenabled = true\n[fidelity.metrics.still]\ndir = 'down'\nagg = 3\nmaps = { m1 = 2, m2 = 4 }\n";
const CFG_CONFIRM: &str =
    "[fidelity]\nenabled = true\nconfirm_seeds = '9-16'\nseeds = '1-8'\n[fidelity.metrics.still]\ndir = 'down'\nagg = 3\nmaps = { m1 = 2, m2 = 4 }\n";

/// A Gates for the fidelity group with measure faked by a queue.
fn fid_gates(
    r: &Repo,
    cfg: &str,
    queue: Vec<anyhow::Result<FidValues>>,
    allow: Option<&str>,
    ex: FnExec,
) -> Gates {
    let mut g = gates_for(&r.dir, &r.tmp.join("out"), cfg, ex);
    let q = Rc::new(RefCell::new(queue.into_iter()));
    g.hooks.measure = Box::new(move |_| {
        q.borrow_mut()
            .next()
            .unwrap_or_else(|| Ok(FidValues::new()))
    });
    g.hooks.card_allow = Box::new(|_| BTreeSet::new());
    g.hooks.card_exposes = Box::new(|_| String::new());
    g.hooks.confirm_base = Box::new(|_| None);
    g.fidelity_allow = allow.map(|a| super::split_tokens(a).into_iter().collect());
    g
}

fn fidelity(cfg: &str, values: FidValues, allow: Option<&str>) -> Row {
    let r = Repo::new();
    let mut g = fid_gates(&r, cfg, vec![Ok(values)], allow, quiet_exec());
    g.fidelity_dir = Some(r.tmp.join("fixture"));
    g.g_fidelity().unwrap();
    g.rows[0].clone()
}

#[test]
fn fidelity_completeness() {
    let full = || vals(Some(metric(Some(3.0), &[("m1", 2.0), ("m2", 4.0)])));
    assert_eq!(fidelity(CFG, full(), None).verdict, "PASS");
    let cases: [(FidValues, &[&str]); 3] = [
        (vals(None), &["still@agg", "still@m1", "still@m2"]),
        (vals(Some(metric(Some(3.0), &[("m1", 2.0)]))), &["still@m2"]),
        (
            vals(Some(metric(None, &[("m1", 2.0), ("m2", 4.0)]))),
            &["still@agg"],
        ),
    ];
    for (v, missing) in cases {
        let row = fidelity(CFG, v, Some("all"));
        assert_eq!(row.verdict, "FAIL");
        for k in missing {
            assert!(row.value.contains(k), "{k} in {}", row.value);
        }
    }
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let row = fidelity(
            CFG,
            vals(Some(metric(Some(bad), &[("m1", 2.0), ("m2", 4.0)]))),
            Some("all"),
        );
        assert!(row.verdict == "FAIL" && row.value.contains("still@agg"));
        let row = fidelity(
            CFG,
            vals(Some(metric(Some(3.0), &[("m1", bad), ("m2", 4.0)]))),
            Some("all"),
        );
        assert!(row.verdict == "FAIL" && row.value.contains("still@m1"));
    }
    let moved = || vals(Some(metric(Some(9.0), &[("m1", 2.0), ("m2", 4.0)])));
    assert_eq!(fidelity(CFG, moved(), Some("all")).verdict, "MOVED");
    assert_eq!(fidelity(CFG, moved(), Some("")).verdict, "FAIL");
    // Partial helper consumers keep their intersection behaviour.
    let cfg = super::toml::parse(CFG).unwrap();
    let res = super::fidelity::fidelity_compare(
        cfg.get("fidelity").unwrap(),
        &FidValues::new(),
        &BTreeSet::new(),
    );
    assert_eq!(res.checked, 0);
}

#[test]
fn confirmation_requires_complete_finite_evidence() {
    let first = || vals(Some(metric(Some(3.0), &[("m1", 8.0), ("m2", 4.0)])));
    let complete = || vals(Some(metric(Some(3.0), &[("m1", 2.0), ("m2", 4.0)])));
    let invalid = || vals(Some(metric(Some(3.0), &[("m1", f64::NAN), ("m2", 4.0)])));
    for (second, want) in [
        (vals(None), "FAIL"),
        (invalid(), "FAIL"),
        (complete(), "PASS"),
    ] {
        let r = Repo::new();
        let mut g = fid_gates(
            &r,
            CFG_CONFIRM,
            vec![Ok(first()), Ok(second)],
            Some(""),
            quiet_exec(),
        );
        g.fidelity_dir = Some(r.tmp.join("first"));
        g.fidelity_confirm_dir = Some(r.tmp.join("second"));
        g.g_fidelity().unwrap();
        assert_eq!(g.rows[0].verdict, want);
    }
}

#[test]
fn required_baseline_confirm_block() {
    let complete = || vals(Some(metric(Some(3.0), &[("m1", 2.0), ("m2", 4.0)])));
    type Second = Box<dyn Fn() -> anyhow::Result<FidValues>>;
    let cases: Vec<(Second, Option<i32>, &str)> = vec![
        (Box::new(move || Ok(complete())), Some(0), "PASS"),
        (Box::new(|| Ok(vals(None))), Some(0), "FAIL"),
        (
            Box::new(|| Ok(vals(Some(metric(Some(3.0), &[("m1", 2.0)]))))),
            Some(0),
            "FAIL",
        ),
        (
            Box::new(|| {
                Ok(vals(Some(metric(
                    Some(f64::INFINITY),
                    &[("m1", 2.0), ("m2", 4.0)],
                ))))
            }),
            Some(0),
            "FAIL",
        ),
        (
            Box::new(|| Err(anyhow::anyhow!("unreadable fixture"))),
            Some(0),
            "FAIL",
        ),
        (Box::new(move || Ok(complete())), Some(8), "FAIL"),
        (Box::new(move || Ok(complete())), None, "FAIL"),
    ];
    for (second, rc, want) in cases {
        let r = Repo::new();
        let mut n = 0;
        let ex = FnExec(Box::new(
            move |_: &str, _: &Path, _: &Env, out: &Path, _: Option<&Path>| {
                n += 1;
                std::fs::write(out, "")?;
                match (n, rc) {
                    (1, _) => Ok(0),
                    (_, Some(c)) => Ok(c),
                    (_, None) => anyhow::bail!("exec fixture"),
                }
            },
        ));
        let mut g = fid_gates(
            &r,
            CFG_CONFIRM,
            vec![Ok(complete()), second()],
            Some("all"),
            ex,
        );
        g.fidelity_both = true;
        let receipt = g.out.join("fidelity").join("fidelity_confirm_new.json");
        std::fs::create_dir_all(receipt.parent().unwrap()).unwrap();
        std::fs::write(&receipt, "stale receipt").unwrap();
        g.g_fidelity().unwrap();
        assert_eq!(g.rows[0].verdict, want, "{:?}", g.rows[0]);
        if want == "PASS" {
            let got: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&receipt).unwrap()).unwrap();
            let exp = serde_json::json!({"seeds": "9-16", "values": {"still": {"agg": 3.0, "maps": {"m1": 2.0, "m2": 4.0}}}});
            assert_eq!(got, exp);
        } else {
            assert!(!receipt.exists());
            assert_eq!(state::rows_exit(&g.rows), 1);
        }
    }
}

#[test]
fn fidelity_explicit_unchecked() {
    for cfg in [
        "[fidelity]\nenabled = false\n",
        "",
        "[fidelity.metrics.x]\ndir = 'track'\nagg = 1\n",
        "[fidelity.metrics.x]\ndir = 'down'\n",
    ] {
        let row = fidelity(cfg, FidValues::new(), None);
        assert_eq!(row.verdict, "PASS", "{cfg}");
        assert!(row.value.contains("not checked:"), "{}", row.value);
    }
}

#[test]
fn resume_restoration_and_retention() {
    let r = Repo::new();
    r.commit("a");
    let out = r.tmp.join("out");
    let ran = Rc::new(RefCell::new(0));
    let groups = vec!["protect".to_string()];
    let run = |o: &RunOptions, resume: bool| {
        let mut g = gates_for(&r.dir, &out, "", quiet_exec());
        let ran = ran.clone();
        g.hooks.groups.insert(
            "protect".into(),
            Box::new(move |g: &mut Gates| {
                *ran.borrow_mut() += 1;
                g.row("protect", "fixture", 0, "ok", "", "PASS");
                Ok(())
            }),
        );
        state::run(g, o, &groups, resume, true, None).unwrap();
    };
    let a = RunOptions {
        tree: r.dir.display().to_string(),
        target: r.dir.join("target").display().to_string(),
        base: "custom".into(),
        fidelity_both: true,
        leak_plan: "auto".into(),
        ..RunOptions::default()
    };
    run(&a, false);
    let saved = state::load_state(&out).unwrap()["args"].clone();
    let resumed = RunOptions::from_saved(&saved);
    assert_eq!(
        (
            resumed.base.as_str(),
            resumed.fidelity_both,
            resumed.leak_plan.as_str()
        ),
        ("custom", true, "auto")
    );
    assert_eq!(resumed.fidelity_allow, None);
    assert_eq!(resumed, a);
    run(&resumed, true);
    assert_eq!(*ran.borrow(), 1, "a finished PASS run is kept on resume");
    let gates_toml = std::fs::read_to_string(r.dir.join(super::GATES_TOML)).unwrap_or_default();
    let changes: [fn(&mut RunOptions); 4] = [
        |o| o.base = "another".into(),
        |o| o.fidelity_both = false,
        |o| o.leak_plan = "always".into(),
        |o| o.fidelity_allow = Some(String::new()),
    ];
    let state_with = |args: serde_json::Value| {
        let st =
            serde_json::json!({"args": args, "rows": [], "done": ["protect"], "status": "running"});
        std::fs::write(out.join(super::STATE), st.to_string()).unwrap();
    };
    for ch in changes {
        let mut c = resumed.clone();
        ch(&mut c);
        assert_ne!(
            serde_json::to_value(state::run_args(&c, &groups, &r.dir)).unwrap(),
            saved
        );
        state_with(saved.clone());
        run(&c, true);
    }
    assert_eq!(*ran.borrow(), 5);
    for missing in ["base", "fidelity_both", "leak_plan"] {
        let mut old = saved.clone();
        old.as_object_mut().unwrap().remove(missing);
        state_with(old.clone());
        let o = RunOptions::from_saved(&old);
        run(&o, true);
    }
    assert_eq!(*ran.borrow(), 8);
    let _ = gates_toml;
}

#[test]
fn oracle_comparison() {
    let r = Repo::new();
    let cbc = |tree: &Path, base: &str| super::oracle_guard::changed_by_class(tree, base);
    r.write("plain.txt", "one");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "initial"]);
    assert!(cbc(&r.dir, "main").unwrap().is_empty());
    r.git(&["checkout", "-qb", "fixture"]);
    r.write("plain.txt", "two");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "unprotected"]);
    assert!(cbc(&r.dir, "main").unwrap().is_empty());
    r.write("scripts/gates.py", "protected");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "protected"]);
    let got = cbc(&r.dir, "main").unwrap();
    assert_eq!(
        got.get("guards"),
        Some(&vec!["scripts/gates.py".to_string()])
    );
    assert_eq!(got.len(), 1);
    // A valid unrelated root has no merge base.
    r.git(&["checkout", "--orphan", "unrelated"]);
    r.git(&["commit", "-qm", "root"]);
    let absent = r.tmp.join("absent");
    for (base, tree) in [
        ("main", r.dir.clone()),
        ("missing-base", r.dir.clone()),
        ("main", absent),
    ] {
        assert!(cbc(&tree, base).is_err(), "{base} {}", tree.display());
        let mut g = gates_for(&r.dir, &r.tmp.join("out"), "", quiet_exec());
        g.tree = tree;
        g.base = base.into();
        g.g_protect().unwrap();
        assert_eq!(g.rows[0].verdict, "FAIL");
        assert_eq!(state::rows_exit(&g.rows), 1);
        assert!(g.rows[0].value.contains(base));
    }
    r.git(&["checkout", "-q", "fixture"]);
    let cases: [(&str, &str, &[&str]); 3] = [
        ("HEAD", "PASS", &[]),
        ("main", "FAIL", &[]),
        ("main", "MOVED", &["guards"]),
    ];
    for (base, want, approved) in cases {
        let mut g = gates_for(&r.dir, &r.tmp.join("out"), "", quiet_exec());
        g.base = base.into();
        let ok: BTreeSet<String> = approved.iter().map(|s| s.to_string()).collect();
        g.hooks.card_declares = Box::new(move |_| (Some("FIX".into()), ok.clone()));
        g.g_protect().unwrap();
        assert_eq!(g.rows[0].verdict, want, "{base}");
    }
    // The ported gates code is guarded as well.
    r.write("engine/xtask/src/gates/plan.rs", "x");
    r.git(&["add", "."]);
    r.git(&["commit", "-qm", "gates code"]);
    let got = cbc(&r.dir, "main").unwrap();
    assert!(
        got["guards"].contains(&"engine/xtask/src/gates/plan.rs".to_string()),
        "{got:?}"
    );
}

// ---- test_gates_alignment ----------------------------------------------------

const REQUIRED_BF1: &str =
    "bes1 bes2 end1 geo1 hot1 kam1 kas1 kas2 nab1 nab2 rhn1 rhn2 tat2 yav1 yav2";
const REQUIRED_BF2: &str = "cor1 dag1 dea1 end1 fel1 geo1 hot1 kam1 kas2 mus1 myg1 nab2 pol1 tan1 tat3 uta1 yav1 spa1 spa3 spa6 spa7 spa8 spa9";

struct Align {
    r: Repo,
    reference: String,
    cases: Vec<String>,
    receipt: serde_json::Value,
}

impl Align {
    fn new() -> Align {
        let r = Repo::new();
        let reference = r.tmp.join("reference").display().to_string();
        let source = r.tmp.join("source").display().to_string();
        let mut keys: Vec<String> = REQUIRED_BF1
            .split_whitespace()
            .map(|n| format!("bf1_{n}"))
            .collect();
        keys.extend(REQUIRED_BF2.split_whitespace().map(|n| format!("bf2_{n}")));
        keys.extend(["tat1".to_string(), "tat2".to_string()]);
        let anc = serde_json::json!({"status": "pass", "complete": true});
        let maps: Vec<serde_json::Value> = keys
            .iter()
            .map(|k| {
                serde_json::json!({"source": "xbox", "map": k, "placements": 1, "extra_source_placements": 0,
                    "counts": {"pass": 1}, "objects": [{"status": "pass", "index": 0}],
                    "terrain": anc.clone(), "attachment": anc.clone()})
            })
            .collect();
        let receipt = serde_json::json!({"schema": 2, "complete": true, "method": "continuous_surface_certificates",
            "tolerance_m": 0.01, "reference": reference, "source_paths": {"xbox": source}, "maps": maps});
        Align {
            cases: vec![format!("xbox={source}")],
            r,
            reference,
            receipt,
        }
    }

    /// Run g_alignment with the tools faked: (verdict, value, commands).
    fn execute(
        &self,
        raw: Option<String>,
        vrc: i32,
        vout: &str,
    ) -> (String, String, Vec<Vec<String>>) {
        let cmds = Rc::new(RefCell::new(Vec::new()));
        let c2 = cmds.clone();
        let vout = vout.to_string();
        let ex = FnExec(Box::new(
            move |cmd: &str, _: &Path, _: &Env, out: &Path, _: Option<&Path>| {
                let argv = super::oracle_guard::shlex_split(cmd).unwrap();
                c2.borrow_mut().push(argv.clone());
                if cmd.contains("validate-report") {
                    std::fs::write(out, &vout)?;
                    return Ok(vrc);
                }
                std::fs::write(out, "")?;
                if let Some(t) = &raw {
                    let rep = &argv[argv.iter().position(|a| a == "--out").unwrap() + 1];
                    std::fs::write(rep, t)?;
                }
                Ok(0)
            },
        ));
        let mut g = gates_for(&self.r.dir, &self.r.tmp.join("out"), "", ex);
        g.alignment_reference = Some(self.reference.clone());
        g.alignment_cases = self.cases.clone();
        g.g_alignment().unwrap();
        let row = g.rows.last().unwrap().clone();
        let c = cmds.borrow().clone();
        (row.verdict, row.value, c)
    }

    fn with(&self, edit: impl FnOnce(&mut serde_json::Value)) -> Option<String> {
        let mut r = self.receipt.clone();
        edit(&mut r);
        Some(r.to_string())
    }
}

#[test]
fn required_alignment_without_configured_roots_fails() {
    let r = Repo::new();
    let mut g = gates_for(&r.dir, &r.tmp.join("out"), "", quiet_exec());
    g.alignment_reference = None;
    g.alignment_cases = vec!["xbox=/x".into()];
    g.g_alignment().unwrap();
    assert_eq!(g.rows.last().unwrap().verdict, "FAIL");
}

#[test]
fn landing_filter_keeps_automatically_required_alignment() {
    assert_eq!(
        super::policy::landing_gate_groups(&["map", "alignment"]),
        vec!["map", "alignment"]
    );
}

#[test]
fn auto_groups_keeps_alignment_for_every_surface_consumer_change() {
    for path in [
        "engine/crates/bake/src/lib.rs",
        "engine/crates/game/src/viewer/scene.rs",
        "engine/crates/core/src/collision.rs",
        "engine/crates/render/src/main.wgsl",
        "engine/crates/manifest/src/lib.rs",
        "engine/xtask/src/alignment/collision_check.rs",
        "engine/xtask/src/alignment/fingerprint.rs",
        "engine/xtask/data/alignment_known.toml",
        "engine/xtask/src/version/terrain_play.rs",
        "engine/Cargo.lock",
        "engine/Cargo.toml",
        "scripts/data/terrain_play.json",
    ] {
        assert!(
            super::plan::auto_groups_for(&[path.to_string()]).contains(&"alignment".to_string()),
            "{path}"
        );
    }
}

#[test]
fn check_and_validator_receive_the_same_roots() {
    let mut a = Align::new();
    a.cases.push("pc1=/bakes/a pc source".into());
    a.receipt["source_paths"]["pc1"] = serde_json::json!("/bakes/a pc source");
    let (v, _, cmds) = a.execute(Some(a.receipt.to_string()), 0, "");
    assert_eq!(v, "PASS");
    let (check, validate) = (&cmds[0], &cmds[1]);
    let after = |c: &Vec<String>, k: &str| c[c.iter().position(|x| x == k).unwrap() + 1].clone();
    assert_eq!(after(check, "alignment"), "check");
    assert_eq!(after(validate, "alignment"), "validate-report");
    for c in [check, validate] {
        assert!(c.contains(&"--locked".to_string()));
        assert_eq!(after(c, "--reference"), a.reference);
        let cases: Vec<String> = c
            .iter()
            .enumerate()
            .filter(|(_, x)| *x == "--case")
            .map(|(i, _)| c[i + 1].clone())
            .collect();
        assert_eq!(cases, a.cases);
    }
    let report = a.r.tmp.join("out").join("alignment.json");
    assert_eq!(after(validate, "--report"), report.display().to_string());
}

#[test]
fn alignment_receipt_rules() {
    let a = Align::new();
    let (v, _, cmds) = a.execute(None, 0, "");
    assert_eq!(
        (v.as_str(), cmds.len()),
        ("FAIL", 1),
        "a zero helper without output"
    );
    assert_eq!(
        a.execute(Some("{\"complete\":".into()), 0, "").0,
        "FAIL",
        "truncated json"
    );
    let (v, val, _) = a.execute(
        Some(a.receipt.to_string()),
        1,
        "missing continuous camera visibility certificate\n",
    );
    assert!(v == "FAIL" && val.contains("missing continuous camera visibility certificate"));
    let (v, val, _) = a.execute(Some(a.receipt.to_string()), 101, "");
    assert!(v == "FAIL" && val.contains("validator exit 101"));
    assert_eq!(a.execute(Some(a.receipt.to_string()), 0, "\n").0, "PASS");
    let m0 = |e: &dyn Fn(&mut serde_json::Value)| a.with(|r| e(&mut r["maps"][0]));
    let bad: Vec<Option<String>> = vec![
        m0(&|m| {
            m["counts"] = serde_json::json!({"offender": 1});
            m["objects"] = serde_json::json!([{"status": "offender"}]);
        }),
        m0(&|m| {
            m["counts"] = serde_json::json!({"unmeasured": 1});
            m["objects"] = serde_json::json!([{"status": "unmeasured"}]);
        }),
        m0(&|m| m["extra_source_placements"] = serde_json::json!(1)),
        m0(&|m| m["error"] = serde_json::json!("unreadable bake")),
        m0(&|m| {
            m.as_object_mut().unwrap().remove("terrain");
        }),
        m0(&|m| {
            m.as_object_mut().unwrap().remove("attachment");
        }),
        m0(&|m| m["attachment"] = serde_json::json!({"status": "unmeasured", "complete": false})),
        Some("[1, 2]".into()),
        Some("{\"maps\": [null]}".into()),
    ];
    for (i, raw) in bad.into_iter().enumerate() {
        assert_eq!(a.execute(raw, 0, "").0, "FAIL", "case {i}");
    }
    let (v, val, _) = a.execute(Some(a.receipt.to_string()), 0, "");
    assert!(v == "PASS" && val.contains("40 source/maps"), "{val}");
}

// ---- GatesParity (test_parity_inputs) -----------------------------------------

#[test]
fn parity_wrapper_errors_and_prerequisite() {
    let r = Repo::new();
    let cases: [(i32, Option<serde_json::Value>, &str); 3] = [
        (
            2,
            Some(serde_json::json!({"status": "error", "error": "no common pairs"})),
            "FAIL",
        ),
        (1, None, "FAIL"),
        (
            3,
            Some(serde_json::json!({"status": "no-baseline", "tree": 2})),
            "PASS",
        ),
    ];
    for (rc, payload, want) in cases {
        let ex = FnExec(Box::new(
            move |_: &str, _: &Path, _: &Env, out: &Path, _: Option<&Path>| {
                std::fs::write(out, "")?;
                Ok(rc)
            },
        ));
        let mut g = gates_for(&r.dir, &r.tmp.join("out"), "", ex);
        let dest = g.out.join("parity").join("parity.json");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        match &payload {
            Some(p) => std::fs::write(&dest, p.to_string()).unwrap(),
            None => {
                let _ = std::fs::remove_file(&dest);
            }
        }
        g.g_parity().unwrap();
        assert_eq!(g.rows.last().unwrap().verdict, want, "rc {rc}");
    }
}
