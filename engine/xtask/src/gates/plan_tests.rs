//! Port of scripts/gates_selftest.py: the gate shortcuts on throwaway repos,
//! with faked tools (no cargo, no GPU, no real repo state).
//!
//! Seven checks of the Python selftest were red on main; each is fixed here:
//! 1. bake_group_of vs rebake.sh: rebake.sh gained the catalog group, so
//!    bake_group_of maps catalog/ to it and the table names it.
//!
//! 2-3. can_move_leak of core/src/ai: leak_deps.toml v2 (issue 182) put
//!    ai.rs in always and stopped skipping core/src/ai/, so both are True.
//!
//! 4. the "skipped" leak plan used ai/brain.rs; it now uses files the census
//!    cannot move (render, docs, ui).
//!
//! 5-7. g_leak needs the private ratchet beside the baselines (option A,
//!    2026-11-20); the fixture never wrote one, so every census row was FAIL.
//!    The fixture now writes it.

use super::exec::{Env, FnExec};
use super::groups::Gates;
use super::plan::{self, GOLDEN_GROUPS};
use super::policy;
use super::toml::{self, Tv};
use super::{Row, RunOptions};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(super) fn real(rel: &str) -> String {
    std::fs::read_to_string(crate::util::repo_root().join(rel)).unwrap()
}

/// A file under engine/goldens/. The public export leaves that folder out and
/// CI runs there, so the tests that need it skip (None). In the private
/// checkout (cfg xtask_private) a missing file is still a failure.
pub(super) fn golden_file(name: &str) -> Option<String> {
    let p = crate::util::repo_root().join("engine/goldens").join(name);
    match std::fs::read_to_string(&p) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !cfg!(xtask_private) => {
            eprintln!("skip: engine/goldens/{name} is not in the public export");
            None
        }
        Err(e) => panic!("{}: {e}", p.display()),
    }
}

pub(super) fn deps(name: &str) -> Option<Tv> {
    golden_file(name).map(|s| toml::parse(&s).unwrap())
}

/// A throwaway git repo.
pub(super) struct Repo {
    pub _tmp: tempfile::TempDir,
    pub dir: PathBuf,
    pub tmp: PathBuf,
}

impl Repo {
    pub fn new() -> Repo {
        let t = tempfile::tempdir().unwrap();
        let tmp = t.path().canonicalize().unwrap();
        let dir = tmp.join("repo");
        std::fs::create_dir_all(&dir).unwrap();
        let r = Repo { _tmp: t, dir, tmp };
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "core.autocrlf", "false"]);
        r
    }

    pub fn git(&self, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    pub fn write(&self, rel: &str, text: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// Append to a file and commit everything.
    pub fn commit(&self, rel: &str) {
        let p = self.dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut old = std::fs::read_to_string(&p).unwrap_or_default();
        old.push_str("x\n");
        std::fs::write(&p, old).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "c"]);
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }
}

/// A Gates on repo with a fixture gates.toml and a fake exec.
pub(super) fn gates_for(repo: &Path, out: &Path, gates_toml: &str, exec: FnExec) -> Gates {
    let p = repo.join(super::GATES_TOML);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, gates_toml).unwrap();
    let o = RunOptions {
        tree: repo.display().to_string(),
        target: repo.join("target").display().to_string(),
        ..RunOptions::default()
    };
    let mut g = Gates::new(&o, out, repo, Box::new(exec)).unwrap();
    g.hooks.build = Some(Box::new(|_, _| 0));
    g
}

pub(super) fn toml_str(p: &Path) -> String {
    format!("'{}'", p.display())
}

#[test]
fn can_move_golden_table() {
    let Some(d) = deps("deps.toml") else { return };
    let t = [
        ("engine/crates/input/src/lib.rs", false),
        ("engine/crates/core/src/ai/steer.rs", true),
        ("engine/crates/core/src/sim/state.rs", true),
        ("engine/crates/core/src/sim.rs", true),
        ("engine/crates/core/src/ai.rs", true),
        ("engine/crates/core/src/squad.rs", true),
        ("engine/crates/core/tests/battle_outcome.rs", false),
        ("engine/crates/core/examples/ttk_trace.rs", false),
        ("engine/crates/core/src/collision/rays.rs", true),
        ("engine/crates/core/src/collision.rs", true),
        ("engine/crates/core/src/heightfield.rs", true),
        ("engine/crates/core/src/door.rs", true),
        ("engine/crates/core/src/vehicle/walker.rs", true),
        ("engine/crates/core/src/fmath.rs", true),
        ("engine/crates/core/src/soldier.rs", true),
        ("engine/crates/core/src/a_new_module.rs", true),
        ("engine/crates/core/Cargo.toml", true),
        ("engine/crates/core/src/lib.rs", true),
        ("engine/crates/audio/src/lib.rs", false),
        ("analysis/re-x.md", false),
        ("PLAN.md", false),
        ("engine/CRATES.md", false),
        ("scripts/cards.py", false),
        ("engine/crates/game/examples/leak_census.rs", false),
        ("engine/crates/game/tests/roster.rs", false),
        ("engine/goldens/README.md", false),
        ("scripts/goldens.sh", true),
        ("scripts/rebake.sh", true),
        ("engine/crates/render/src/lib.rs", true),
        ("engine/crates/game/src/viewer.rs", true),
        ("engine/crates/game/src/main/headless.rs", true),
        ("engine/crates/ui/src/lib.rs", true),
        ("engine/crates/bake/src/main.rs", true),
        ("engine/crates/mungefs/src/lib.rs", true),
        ("engine/crates/game/tests/golden_hud.rs", true),
        ("engine/crates/game/tests/common/mod.rs", true),
        ("engine/crates/game/tests/walkabout_stats.rs", true),
        ("engine/goldens/deps.toml", true),
        ("engine/Cargo.lock", true),
        ("engine/crates/game/Cargo.toml", true),
        ("engine/goldens/maps/bf1_kas2.png", true),
    ];
    for (f, want) in t {
        assert_eq!(plan::can_move_golden(f, &d), want, "{f}");
    }
}

fn all() -> Vec<String> {
    GOLDEN_GROUPS.iter().map(|s| s.to_string()).collect()
}

#[test]
fn plan_goldens_on_a_throwaway_repo() {
    let Some(deps_txt) = golden_file("deps.toml") else {
        return;
    };
    let r = Repo::new();
    r.write("engine/goldens/deps.toml", &deps_txt);
    r.commit("README.md");
    r.git(&["branch", "base"]);
    let mark = r.tmp.join("mark.sha");
    std::fs::write(&mark, r.head() + "\n").unwrap();
    let plan = |base: &str, all_: bool| plan::plan_goldens(&r.dir, &r.dir, base, all_, &mark);

    r.git(&["checkout", "-q", "-b", "docs"]);
    for f in [
        "analysis/re-new.md",
        "engine/crates/input/src/lib.rs",
        "PLAN.md",
    ] {
        r.commit(f);
    }
    assert_eq!(
        plan("base", false).0,
        Vec::<String>::new(),
        "docs + input only"
    );

    for f in [
        "engine/crates/core/src/collision/rays.rs",
        "engine/crates/core/src/heightfield.rs",
    ] {
        let name = format!("core_{}", f.rsplit('/').next().unwrap());
        r.git(&["checkout", "-q", "-b", &name, "base"]);
        r.commit(f);
        assert_eq!(plan("base", false).0, all(), "only {f}");
    }
    for c in ["input", "audio"] {
        r.git(&["checkout", "-q", "-b", &format!("skipped_{c}"), "base"]);
        r.commit(&format!("engine/crates/{c}/src/lib.rs"));
        assert!(plan("base", false).0.is_empty(), "only {c}");
    }
    r.git(&["checkout", "-q", "-b", "grnd", "base"]);
    for f in [
        "engine/crates/core/src/collision/rays.rs",
        "engine/crates/core/src/sim/state.rs",
        "engine/crates/game/examples/ground_probe.rs",
    ] {
        r.commit(f);
    }
    assert_eq!(plan("base", false).0, all());
    r.git(&["checkout", "-q", "-b", "visual", "base"]);
    r.commit("engine/crates/render/src/lib.rs");
    assert_eq!(plan("base", false).0, all());
    r.git(&["checkout", "-q", "-b", "mixed", "base"]);
    r.commit("engine/crates/core/src/sim.rs");
    r.commit("engine/crates/game/src/viewer.rs");
    assert_eq!(plan("base", false).0, all());
    assert_eq!(plan("base", true).0, all(), "--golden-groups all");
    assert_eq!(plan("mixed", false).0, all(), "HEAD == base");

    r.git(&["checkout", "-q", "docs"]);
    std::fs::write(&mark, r.git(&["rev-parse", "base"]) + "\n").unwrap();
    for i in 0..10 {
        r.commit(&format!("engine/crates/core/src/n{i}.rs"));
    }
    let (g, why) = plan("base", false);
    assert!(g == all() && why.contains("due"), "10 crate commits: {why}");
    std::fs::write(&mark, "0".repeat(40) + "\n").unwrap();
    let (g, why) = plan("base", false);
    assert!(g == all() && why.contains("due"), "not an ancestor: {why}");
    std::fs::remove_file(&mark).unwrap();
    assert!(plan::full_due(&r.dir, 10, &mark), "no marker -> due");
    plan::mark_full(&r.dir, &mark);
    assert_eq!(std::fs::read_to_string(&mark).unwrap().trim(), r.head());
    assert!(!plan::full_due(&r.dir, 10, &mark));

    // A group may opt out with not_by.
    r.git(&["checkout", "-q", "-b", "optout", "base"]);
    let dp = "engine/goldens/deps.toml";
    let txt = deps_txt.replace(
        "[groups.hud]\nnot_by = []",
        "[groups.hud]\nnot_by = [\"engine/crates/bake/\"]",
    );
    r.write(dp, &txt);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "deps"]);
    r.git(&["branch", "base2"]);
    r.commit("engine/crates/bake/src/x.rs");
    std::fs::write(&mark, r.git(&["rev-parse", "base2"]) + "\n").unwrap();
    let g = plan("base2", false).0;
    assert!(
        !g.contains(&"hud".into()) && g.contains(&"gallery".into()),
        "{g:?}"
    );
    r.commit("engine/crates/render/src/y.rs");
    assert!(plan("base2", false).0.contains(&"hud".into()));
}

const NM: &str = "0000000000aa1000 t <core::collision::world::CollisionWorld>::ray_down
0000000000aa1100 T core::fmath::sin_cos
0000000000aa1200 t <core::heightfield::Heightfield>::height_at
0000000000aa1300 t <core::heightfield::Heightfield>::normal_at::{closure#0}
0000000000aa1400 W <core::door::Door as core::default::Default>::default
0000000000aa1500 t <alloc::vec::Vec<core::sim::Event>>::push
0000000000aa1600 t <core::option::Option<core::ai::Brain>>::is_none
0000000000aa1700 t core::unit::IsUnit::is_unit
0000000000aa1800 t core::fmt::write
0000000000aa1900 d core::sim::SOME_STATIC
0000000000aa1a00 t game::gallery::map_sheet
";

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn linked_core_and_skip_list() {
    let mods = strs(&[
        "ai",
        "collision",
        "door",
        "fmath",
        "heightfield",
        "sim",
        "unit",
    ]);
    let got = plan::linked_core(NM, &mods);
    let want: BTreeMap<String, i64> = [
        ("collision", 1),
        ("fmath", 1),
        ("heightfield", 2),
        ("door", 1),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), *v))
    .collect();
    assert_eq!(got, want);
    let Some(d) = deps("deps.toml") else { return };
    let today = strs(&[
        "collision",
        "heightfield",
        "door",
        "fmath",
        "region",
        "announcer",
        "vehicle",
    ]);
    assert!(plan::skipped_but_linked(&today, &d).is_empty());
    let keys: Vec<String> = got.keys().cloned().collect();
    let old = toml::parse("skip = [\"engine/crates/core/\"]").unwrap();
    assert_eq!(
        plan::skipped_but_linked(&keys, &old),
        strs(&["collision", "door", "fmath", "heightfield"])
    );
    let sim = toml::parse("skip = [\"engine/crates/core/src/sim\"]").unwrap();
    assert_eq!(
        plan::skipped_but_linked(&strs(&["sim", "door"]), &sim),
        strs(&["sim"])
    );
    let veh = toml::parse("skip = [\"engine/crates/core/src/vehicle.rs\"]").unwrap();
    assert_eq!(
        plan::skipped_but_linked(&strs(&["vehicle"]), &veh),
        strs(&["vehicle"])
    );

    let t = tempfile::tempdir().unwrap();
    let core = t.path().join(plan::CORE_SRC);
    std::fs::create_dir_all(core.join("zdir")).unwrap();
    for n in ["lib.rs", "zfile.rs", "zdir.rs"] {
        std::fs::write(core.join(n), "").unwrap();
    }
    let cm = plan::core_modules(t.path());
    assert!(
        !cm.contains(&"lib".into())
            && cm.iter().filter(|m| *m == "zdir").count() == 1
            && cm.contains(&"zfile".into())
    );
}

/// A fake exec for example programs: prog(name, call) -> (stdout, rc).
pub(super) type Prog = Rc<RefCell<dyn FnMut(&str, usize) -> (String, i32)>>;

/// An exec whose run_split calls prog with the program name and a per-name
/// call count; sh writes "" and returns 0. Counts land in `calls`.
pub(super) fn fake_exec(prog: Prog, calls: Rc<RefCell<Vec<String>>>) -> FnExec {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    FnExec(Box::new(
        move |cmd: &str, _cwd: &Path, _env: &Env, out: &Path, err: Option<&Path>| {
            calls.borrow_mut().push(cmd.to_string());
            if err.is_none() {
                std::fs::write(out, "")?;
                return Ok(0);
            }
            let exe = cmd.split_whitespace().next().unwrap_or("");
            let name = exe.rsplit(['/', '\\']).next().unwrap_or(exe).to_string();
            let k = n.entry(name.clone()).or_insert(0);
            *k += 1;
            let (text, rc) = (prog.borrow_mut())(&name, *k);
            std::fs::write(out, text)?;
            std::fs::write(err.unwrap(), "")?;
            Ok(rc)
        },
    ))
}

fn pair_case(kind: &'static str) -> (String, usize) {
    let r = Repo::new();
    let base = r.tmp.join("baseline.txt");
    std::fs::write(&base, "sweep: ok\n").unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let prog: Prog = Rc::new(RefCell::new(move |_: &str, k: usize| match kind {
        "same" => ("sweep: ok\n".to_string(), 0),
        "moved" => ("sweep: moved\n".to_string(), 0),
        "flaky" => (format!("sweep: {k}\n"), 0),
        _ => (String::new(), 3),
    }));
    let out = r.tmp.join(format!("out_{kind}"));
    let mut g = gates_for(&r.dir, &out, "", fake_exec(prog, calls.clone()));
    g.pair("t", kind, &base).unwrap();
    let n = calls.borrow().len();
    (g.rows.last().unwrap().verdict.clone(), n)
}

#[test]
fn pair_runs_twice_only_on_a_difference() {
    assert_eq!(pair_case("same"), ("PASS".into(), 1));
    assert_eq!(pair_case("moved"), ("MOVED".into(), 2));
    assert_eq!(pair_case("flaky"), ("FAIL".into(), 2));
    assert_eq!(pair_case("broken"), ("FAIL".into(), 1));
}

#[test]
fn bake_group_of_table() {
    let t: [(&str, Option<&str>); 33] = [
        ("tat1/manifest.ron", Some("tat1")),
        ("tat2/collision/a.glb", Some("tat2")),
        ("tat1/load/load.ron", Some("load")),
        ("common_bf2/load/load.ron", Some("load")),
        ("common_bf1/common.ron", Some("common")),
        ("common_bf2/locl/english.ron", Some("common")),
        ("bf1_kas2/models/a.glb", Some("maps")),
        ("bf2_kam1/load/load.ron", Some("maps")),
        ("bf2_kam1/sounds/names.ron", Some("sounds")),
        ("tat1/sounds/sounds.ron", Some("sounds")),
        ("core_bf1/sounds/sounds.ron", Some("sounds")),
        (
            "side_bf2/vehicles/rep/collision/rep_fly_vwing.glb",
            Some("side"),
        ),
        ("classes/bf1_all.ron", Some("classes")),
        ("audio/global_bf2/1.ogg", Some("global-sound")),
        ("audio/ui_load_lp.ogg", Some("beep")),
        ("a_new_dir/x.ron", None),
        ("galactic/galaxy.ron", Some("common")),
        ("classes/bf2_dlc.ron", Some("dlc")),
        ("side_bf2/dlc_heroes.ron", Some("dlc")),
        ("side_bf2/dlc_sounds/a.ogg", Some("dlc")),
        ("side_bf2/effects/dlc/a.ron", Some("dlc")),
        ("side_bf2/soldiers/rep_inf_kitfisto.glb", Some("dlc")),
        (
            "side_bf2/soldiers/cis_inf_asajjventress.low.skins.ron",
            Some("dlc"),
        ),
        ("side_bf2/textures/dlch_rep_inf_kitfisto.ktx2", Some("dlc")),
        ("side_bf2/weapons/fisto_l_fist.nodes.ron", Some("dlc")),
        ("side_bf2/weapons/cis_inf_weap_starblade.glb", Some("dlc")),
        ("side_bf2/weapons/temp_saber.glb", Some("dlc")),
        ("side_bf2/weapons/bubblev3.glb", Some("dlc")),
        ("side_bf2/soldiers/rep_inf_ep3anakin.glb", Some("side")),
        ("side_bf2/textures/rep_inf_ep3anakin.ktx2", Some("side")),
        ("side_bf2/weapons/temp_saber_x.glb", Some("side")),
        ("side_bf1/soldiers/rep_inf_kitfisto.glb", Some("side")),
        ("catalog/x", Some("catalog")),
    ];
    for (f, want) in t {
        assert_eq!(plan::bake_group_of(f), want, "{f}");
    }
    // Fix 1: rebake.sh gained the catalog group.
    let sh = real("scripts/rebake.sh");
    let line = sh
        .lines()
        .find(|l| l.starts_with("REBAKE_GROUPS=\""))
        .unwrap();
    let groups: std::collections::BTreeSet<&str> = line
        .trim_start_matches("REBAKE_GROUPS=\"")
        .trim_end_matches('"')
        .split_whitespace()
        .collect();
    let table: std::collections::BTreeSet<&str> = [
        "tat1/a",
        "tat2/a",
        "bf1_x/a",
        "common_bf1/a",
        "side_bf1/a",
        "classes/a",
        "x/sounds/a",
        "audio/global_bf1/a",
        "tat1/load/a",
        "audio/a",
        "classes/bf2_dlc.ron",
        "catalog/x",
    ]
    .iter()
    .filter_map(|f| plan::bake_group_of(f))
    .collect();
    assert_eq!(table, groups);
}

const VWING: &str = "side_bf2/vehicles/rep/collision/rep_fly_vwing.glb";

fn cmp_text() -> String {
    format!("DIFF bf1_kas2/collision/a.glb\nDIFF {VWING}\nA=x\nB=y\nSAME=22000 DIFF=2 ONLY_IN_A=0 ONLY_IN_B=0\n")
}

const PART: &str = "DIFF bf1_kas2/collision/a.glb\nSAME=5000 DIFF=1 ONLY_IN_A=0 ONLY_IN_B=17000\n";

fn maps() -> Vec<String> {
    policy::parse_declares("rebake=maps").rebake
}

#[test]
fn bake_verdicts() {
    let pair = |s: &str, f: &str| vec![(s.to_string(), f.to_string())];
    let (_, _, _, s) = plan::bake_verdict(
        "SAME=1 DIFF=1 ONLY_IN_A=0 ONLY_IN_B=0\nDIFF side_bf2/soldiers/rep_inf_kitfisto.glb\n",
        &strs(&["dlc"]),
        true,
        "2",
    );
    assert!(s.is_empty(), "a dlc card moving a hero's body");
    let g = "SAME=1 DIFF=0 ONLY_IN_A=1 ONLY_IN_B=0\nONLY_IN_A galactic/galaxy.ron\n";
    assert!(plan::bake_verdict(g, &strs(&["common"]), true, "1")
        .3
        .is_empty());
    assert_eq!(
        plan::bake_verdict(g, &strs(&["maps"]), true, "1").3,
        pair("galactic/galaxy.ron", "common")
    );
    assert_eq!(maps(), strs(&["maps", "tat1", "tat2"]));

    let (v, val, _, s) = plan::bake_verdict(&cmp_text(), &maps(), true, "22690");
    assert!(
        v == "FAIL"
            && val.contains(VWING)
            && val.contains("rebake=side")
            && s == pair(VWING, "side"),
        "{v} {val}"
    );
    let mut ms = maps();
    ms.push("side".into());
    let (v, _, _, s) = plan::bake_verdict(&cmp_text(), &ms, true, "22690");
    assert_eq!((v.as_str(), s.len()), ("MOVED", 0));
    let (v, _, _, s) = plan::bake_verdict(
        "A=x\nSAME=22690 DIFF=0 ONLY_IN_A=0 ONLY_IN_B=0\n",
        &maps(),
        true,
        "22690",
    );
    assert_eq!((v.as_str(), s.len()), ("PASS", 0));
    let t = format!("ONLY_IN_B {VWING}\nSAME=22689 DIFF=0 ONLY_IN_A=0 ONLY_IN_B=1\n");
    let (v, val, _, _) = plan::bake_verdict(&t, &maps(), true, "22690");
    assert!(v == "FAIL" && val.contains(VWING));
    let (v, val, _, _) = plan::bake_verdict(
        "DIFF zzz/a.ron\nSAME=9 DIFF=1 ONLY_IN_A=0 ONLY_IN_B=0\n",
        &maps(),
        true,
        "22690",
    );
    assert!(v == "FAIL" && val.contains("zzz/a.ron"));
    assert_eq!(plan::bake_verdict(PART, &maps(), false, "22690").0, "MOVED");
    assert_eq!(
        plan::bake_verdict(
            "SAME=5000 DIFF=0 ONLY_IN_A=0 ONLY_IN_B=17000\n",
            &maps(),
            false,
            "22690"
        )
        .0,
        "PASS"
    );
    assert_eq!(
        plan::bake_verdict(&cmp_text(), &[], false, "22690").0,
        "MOVED"
    );
    assert_eq!(
        plan::bake_verdict(
            "SAME=0 DIFF=0 ONLY_IN_A=0 ONLY_IN_B=22690\n",
            &maps(),
            false,
            "22690"
        )
        .0,
        "FAIL"
    );
}

/// g_bake on a branch that changes path, the build and bake tools faked:
/// (the scratch_bake command, the row, policy::undeclared's refusals, out).
fn bake_gate(
    r: &Repo,
    branch: &str,
    path: &str,
    declares: &str,
    cmp_txt: &str,
) -> (String, Row, Vec<String>, PathBuf) {
    r.git(&["checkout", "-q", "-b", branch, "main"]);
    r.commit(path);
    let out = r.tmp.join(format!("out_{branch}"));
    let cmds = Rc::new(RefCell::new(Vec::<String>::new()));
    let c2 = cmds.clone();
    let cmp = cmp_txt.to_string();
    let ex = FnExec(Box::new(
        move |cmd: &str, _: &Path, _: &Env, out: &Path, _: Option<&Path>| {
            c2.borrow_mut().push(cmd.to_string());
            std::fs::write(
                out,
                if cmd.contains("cmp_bake.sh") {
                    cmp.as_str()
                } else {
                    ""
                },
            )?;
            Ok(0)
        },
    ));
    let dec = policy::parse_declares(declares);
    let mut g = gates_for(&r.dir, &out, "[bake]\nfiles = 22690\n", ex);
    g.base = "main".into();
    g.bake_groups = dec.rebake.clone();
    g.g_bake().unwrap();
    r.git(&["checkout", "-q", "main"]);
    let cmd = cmds
        .borrow()
        .iter()
        .find(|c| c.contains("scratch_bake.sh"))
        .unwrap()
        .clone();
    let row = g.rows.last().unwrap().clone();
    let bad = policy::undeclared(&g.rows, &dec, &[]);
    (cmd, row, bad, out)
}

#[test]
fn bake_gate_bakes_everything_on_bake_code() {
    let r = Repo::new();
    r.commit("README.md");
    let (cmd, row, bad, out) = bake_gate(
        &r,
        "starc",
        "engine/crates/mungefs/src/coll.rs",
        "rebake=maps",
        &cmp_text(),
    );
    assert!(cmd.trim_end().ends_with("scratch_bake.sh"), "{cmd}");
    assert!(
        row.verdict == "FAIL"
            && bad.len() == 1
            && bad[0].contains(VWING)
            && bad[0].contains("rebake=side"),
        "{row:?} {bad:?}"
    );
    assert_eq!(
        std::fs::read_to_string(out.join("bake_undeclared.txt")).unwrap(),
        format!("side\t{VWING}\n")
    );
    let (_, row, bad, _) = bake_gate(
        &r,
        "starc2",
        "engine/crates/mungefs/src/coll.rs",
        "rebake=maps,side",
        &cmp_text(),
    );
    assert!(row.verdict == "MOVED" && bad.is_empty(), "{row:?} {bad:?}");
    let (cmd, row, bad, _) = bake_gate(
        &r,
        "snd",
        "engine/crates/game/src/x.rs",
        "rebake=sounds",
        PART,
    );
    assert!(
        cmd.ends_with("scratch_bake.sh sounds") && row.verdict == "MOVED" && bad.is_empty(),
        "{cmd} {row:?}"
    );
}

#[test]
fn can_move_leak_table() {
    let Some(d) = deps("leak_deps.toml") else {
        return;
    };
    let t = [
        // Fixes 2-3: leak_deps.toml v2 un-skipped core/src/ai/ and put ai.rs in always.
        ("engine/crates/core/src/ai/brain.rs", true),
        ("engine/crates/core/src/ai.rs", true),
        ("engine/crates/core/src/collision.rs", true),
        ("engine/crates/core/src/collision/rays.rs", true),
        ("engine/crates/core/src/soldier.rs", true),
        ("engine/crates/core/src/sim/step.rs", true),
        ("engine/crates/core/src/sim.rs", true),
        ("engine/crates/core/src/door.rs", true),
        ("engine/crates/core/src/nav.rs", true),
        ("engine/crates/core/src/a_new_module.rs", true),
        ("engine/crates/core/src/lib.rs", true),
        ("engine/crates/game/src/walk.rs", true),
        ("engine/crates/game/src/assets.rs", true),
        ("engine/crates/game/src/roster.rs", true),
        ("engine/crates/game/src/mission.rs", true),
        ("engine/crates/game/src/a_new_module.rs", true),
        ("engine/crates/game/examples/leak_census.rs", true),
        ("engine/crates/game/examples/leak_census_accepted.txt", true),
        ("engine/crates/game/src/animator.rs", false),
        ("engine/crates/game/src/animator/clips.rs", false),
        ("engine/crates/game/src/main/windowed.rs", false),
        ("engine/crates/game/src/blackbox.rs", false),
        ("engine/crates/game/src/engine_sound/mix.rs", false),
        ("engine/crates/game/src/fx/emit.rs", false),
        ("engine/crates/render/src/lib.rs", false),
        ("engine/crates/ui/src/hud.rs", false),
        ("engine/crates/input/src/lib.rs", false),
        ("engine/crates/audio/src/lib.rs", false),
        ("engine/crates/net/src/lib.rs", false),
        ("engine/crates/bake/src/main.rs", true),
        ("engine/crates/mungefs/src/coll.rs", true),
        ("engine/crates/manifest/src/lib.rs", true),
        ("engine/missions/bf1_kas2_con.ron", true),
        ("engine/Cargo.lock", true),
        ("engine/crates/core/Cargo.toml", true),
        ("analysis/re-x.md", false),
        ("PLAN.md", false),
        ("engine/CRATES.md", false),
        ("scripts/cards.py", false),
        ("engine/xtask/src/gates/groups.rs", true),
        ("scripts/rebake.sh", true),
        ("engine/goldens/leak_deps.toml", true),
        ("engine/goldens/deps.toml", false),
        ("engine/artifacts/loop/STATUS.md", false),
    ];
    for (f, want) in t {
        assert_eq!(plan::can_move_leak(f, &d), want, "{f}");
    }
}

/// The leak fixture: lbase with leak_deps.toml and one branch per case.
/// None in the public export (no engine/goldens).
fn leak_repo() -> Option<(Repo, PathBuf)> {
    let leak_txt = golden_file("leak_deps.toml")?;
    let r = Repo::new();
    r.commit("README.md");
    r.write("engine/goldens/leak_deps.toml", &leak_txt);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "leak deps"]);
    r.git(&["branch", "-f", "lbase"]);
    let mark = r.tmp.join("leak_mark.sha");
    std::fs::write(&mark, r.head() + "\n").unwrap();
    let cases: [(&str, &[&str]); 5] = [
        // Fix 4: core/src/ai is census input now; render + docs + ui are not.
        (
            "l_skip",
            &[
                "engine/crates/render/src/lib.rs",
                "analysis/re-x.md",
                "engine/crates/ui/src/hud.rs",
            ],
        ),
        (
            "l_col",
            &[
                "engine/crates/core/src/ai/brain.rs",
                "engine/crates/core/src/collision.rs",
            ],
        ),
        ("l_walk", &["engine/crates/game/src/walk.rs"]),
        (
            "l_vis",
            &[
                "engine/crates/game/src/animator.rs",
                "engine/crates/audio/src/lib.rs",
            ],
        ),
        ("l_gates", &["engine/xtask/src/gates/plan.rs"]),
    ];
    for (name, files) in cases {
        r.git(&["checkout", "-q", "-b", name, "lbase"]);
        for f in files {
            r.commit(f);
        }
    }
    Some((r, mark))
}

#[test]
fn plan_leak_cases() {
    let Some((r, mark)) = leak_repo() else { return };
    let lp = |b: &str, m: &Path| {
        r.git(&["checkout", "-q", b]);
        plan::plan_leak(&r.dir, &r.dir, "lbase", m)
    };
    assert!(!lp("l_skip", &mark).0, "render + docs + ui only -> skipped");
    assert!(lp("l_col", &mark).0);
    assert!(lp("l_walk", &mark).0);
    assert!(!lp("l_vis", &mark).0);
    assert!(
        lp("l_gates", &mark).0,
        "a change to the gates code itself -> runs"
    );
    let (run, why) = lp("l_skip", &r.tmp.join("no_such_mark"));
    assert!(run && why.contains("due"), "{why}");
    r.git(&["checkout", "-q", "-b", "l_ten", "lbase"]);
    for i in 0..10 {
        r.commit(&format!("engine/crates/render/src/m{i}.rs"));
    }
    let (run, why) = plan::plan_leak(&r.dir, &r.dir, "lbase", &mark);
    assert!(run && why.contains("due"), "{why}");
    let (run, _) = lp("lbase", &mark);
    assert!(run, "HEAD == base");
}

const LEAK_OK: &str = "m1  runs 4\nleak: maps 1  samples 1  runs 4  sites 0  accepted 0  new 0\n";
const LEAK_NEW: &str = "m1  runs 4\nleak: maps 1  samples 1  runs 4  sites 1  accepted 0  new 1\n";

/// g_leak under a plan with the census faked: (rows, census runs, marked).
fn leak_gate(r: &Repo, branch: &str, plan_: &str, text: &'static str) -> (Vec<Row>, usize, bool) {
    r.git(&["checkout", "-q", branch]);
    let lbase = r.git(&["rev-parse", "lbase"]);
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let out = r.tmp.join(format!("out_leak_{branch}_{plan_}_{k}"));
    let base = r.tmp.join("baselines");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("leak_main_1.txt"), LEAK_OK).unwrap();
    // Fixes 5-7: the private ratchet must sit beside the baselines.
    std::fs::write(base.join("leak_census_accepted.txt"), "").unwrap();
    let lm = r.tmp.join(format!("lm_{branch}_{plan_}_{k}"));
    std::fs::write(&lm, format!("{lbase}\n")).unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let prog: Prog = Rc::new(RefCell::new(move |_: &str, _: usize| (text.to_string(), 0)));
    let mut g = gates_for(
        &r.dir,
        &out,
        &format!("baseline_dir = {}\n", toml_str(&base)),
        fake_exec(prog, calls.clone()),
    );
    g.base = "lbase".into();
    g.leak_plan = plan_.into();
    g.leak_mark = lm.clone();
    g.g_leak().unwrap();
    let ran = calls
        .borrow()
        .iter()
        .filter(|c| c.contains("leak_census"))
        .count();
    let marked = std::fs::read_to_string(&lm).unwrap().trim() != lbase;
    (g.rows, ran, marked)
}

#[test]
fn leak_gate_under_the_auto_plan() {
    let Some((r, _)) = leak_repo() else { return };
    let (rows, ran, marked) = leak_gate(&r, "l_skip", "auto", LEAK_OK);
    let last = rows.last().unwrap();
    assert!(
        last.verdict == "PASS" && last.cmd.contains("skipped") && ran == 0 && !marked,
        "{rows:?} {ran}"
    );
    let (rows, ran, marked) = leak_gate(&r, "l_col", "auto", LEAK_OK);
    assert!(
        rows.last().unwrap().verdict == "PASS" && ran == 1 && marked,
        "{rows:?} {ran} {marked}"
    );
    let (rows, ran, _) = leak_gate(&r, "l_skip", "always", LEAK_OK);
    assert!(
        ran == 1 && rows.last().unwrap().verdict == "PASS",
        "{rows:?} {ran}"
    );
    let (rows, _, marked) = leak_gate(&r, "l_col", "auto", LEAK_NEW);
    assert!(
        rows.iter().any(|r| r.verdict == "FAIL") && !marked,
        "{rows:?}"
    );
}

#[test]
fn leak_gate_without_the_ratchet_fails() {
    let Some((r, _)) = leak_repo() else { return };
    r.git(&["checkout", "-q", "l_col"]);
    let out = r.tmp.join("out_noratchet");
    let base = r.tmp.join("empty_baselines");
    std::fs::create_dir_all(&base).unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let prog: Prog = Rc::new(RefCell::new(|_: &str, _: usize| (LEAK_OK.to_string(), 0)));
    let mut g = gates_for(
        &r.dir,
        &out,
        &format!("baseline_dir = {}\n", toml_str(&base)),
        fake_exec(prog, calls),
    );
    g.leak_mark = r.tmp.join("lm_none");
    g.g_leak().unwrap();
    let last = g.rows.last().unwrap();
    assert!(
        last.verdict == "FAIL" && last.value.contains("no ratchet"),
        "{last:?}"
    );
}

/// build_release with the shell faked: (the cargo args, the codes, rows).
fn build_plan(
    calls: &[&[&str]],
    fail_on: Option<&'static str>,
) -> (Vec<String>, Vec<i32>, Vec<Row>) {
    let r = Repo::new();
    let cmds = Rc::new(RefCell::new(Vec::<String>::new()));
    let c2 = cmds.clone();
    let ex = FnExec(Box::new(
        move |cmd: &str, _: &Path, _: &Env, out: &Path, _: Option<&Path>| {
            c2.borrow_mut().push(cmd.to_string());
            std::fs::write(out, "")?;
            Ok(if fail_on.is_some_and(|f| cmd.contains(f)) {
                101
            } else {
                0
            })
        },
    ));
    let mut g = gates_for(&r.dir, &r.tmp.join("out_build"), "", ex);
    g.hooks.build = None;
    let rcs: Vec<i32> = calls
        .iter()
        .map(|c| g.build_release(c, "build").unwrap())
        .collect();
    let args = cmds
        .borrow()
        .iter()
        .map(|c| c.split("-p game ").nth(1).unwrap_or("").to_string())
        .collect();
    (args, rcs, g.rows)
}

#[test]
fn build_release_builds_each_example_once() {
    let (cmds, rcs, _) = build_plan(
        &[
            &[],
            &["arena"],
            &["arena"],
            &["round_to_outcome"],
            &["arena", "round_to_outcome"],
        ],
        None,
    );
    assert_eq!(
        cmds,
        strs(&["--bins", "--example arena", "--example round_to_outcome"])
    );
    assert_eq!(rcs, vec![0; 5]);
    let (cmds, rcs, rows) = build_plan(&[&["leak_census"], &["arena"]], Some("leak_census"));
    assert_eq!(cmds, strs(&["--bins --example leak_census"]));
    assert_eq!(rcs, vec![101, 101]);
    assert_eq!(
        rows.iter().map(|r| r.verdict.as_str()).collect::<Vec<_>>(),
        ["FAIL"]
    );
}

const DEVS: [&str; 3] = [
    "Intel(R) Graphics (RPL-S)",
    "NVIDIA RTX 4000 Ada Generation Laptop GPU",
    "llvmpipe (LLVM 22.1.8, 256 bits)",
];

#[test]
fn adapter_checks() {
    let all = strs(&DEVS);
    let lost = strs(&[DEVS[0], DEVS[2]]);
    assert!(plan::adapter_check(Some(&all), None).0);
    let (ok, line) = plan::adapter_check(Some(&lost), None);
    assert!(!ok && line.starts_with("ADAPTER LOST"));
    assert!(!plan::adapter_check(Some(&all), Some("nosuchgpu")).0);
    assert!(
        plan::adapter_check(Some(&all), Some("rpl-s")).0,
        "case-insensitive"
    );
    let (ok, line) = plan::adapter_check(Some(&[]), None);
    assert!(!ok && line.starts_with("ADAPTER LOST"));
    let (ok, line) = plan::adapter_check(None, None);
    assert!(ok && line.contains("not checked"));
    let row = |v: &str| Row {
        verdict: v.into(),
        ..Row::default()
    };
    let codes: Vec<i32> = [row("PASS"), row("MOVED"), row("ADAPTER LOST")]
        .iter()
        .map(|r| super::state::rows_exit(std::slice::from_ref(r)))
        .collect();
    assert_eq!(codes, [0, 1, 7]);
}

/// state::run with every group faked: (rows, groups run, SUMMARY.md, exit, out).
pub(super) fn adapter_run(
    devices: &[&str],
    plan_: &[&str],
    any: bool,
) -> (Vec<Row>, Vec<String>, String, i64, PathBuf, Repo) {
    let r = Repo::new();
    let out = r.tmp.join("adapter_out");
    let calls = Rc::new(RefCell::new(Vec::new()));
    let prog: Prog = Rc::new(RefCell::new(|_: &str, _: usize| (String::new(), 0)));
    let mut g = gates_for(&r.dir, &out, "", fake_exec(prog, calls));
    let devs = strs(devices);
    g.hooks.vulkan = Box::new(move || Some(devs.clone()));
    g.hooks.golden_plan = Some((strs(plan_), "fixture".into()));
    let ran = Rc::new(RefCell::new(Vec::<String>::new()));
    for n in super::ALL {
        let ran = ran.clone();
        g.hooks.groups.insert(
            n.to_string(),
            Box::new(move |g: &mut Gates| {
                ran.borrow_mut().push(n.to_string());
                g.row(n, n, 0, "ok", "ok", "PASS");
                Ok(())
            }),
        );
    }
    let o = RunOptions {
        tree: r.dir.display().to_string(),
        ..RunOptions::default()
    };
    let groups = strs(&["ci", "gpu", "map", "protect"]);
    let rows = super::state::run(g, &o, &groups, false, any, None).unwrap();
    let st = super::state::load_state(&out).unwrap();
    let summ = std::fs::read_to_string(out.join("SUMMARY.md")).unwrap();
    let ex = st["exit"].as_i64().unwrap();
    let ran = ran.borrow().clone();
    (rows, ran, summ, ex, out, r)
}

#[test]
fn adapter_lost_stops_the_run() {
    if std::env::var("OPENBF_GOLDEN_ADAPTER").is_ok_and(|v| !v.is_empty()) {
        return; // the run reads it; this fixture assumes the default name
    }
    let four = strs(&["ci", "gpu", "map", "protect"]);
    let (rows, ran, summ, ex, out, _r) = adapter_run(&[DEVS[0]], &["tat1"], false);
    assert_eq!(
        rows.iter().map(|r| r.verdict.as_str()).collect::<Vec<_>>(),
        ["ADAPTER LOST"]
    );
    assert!(
        ran.is_empty() && ex == 7 && summ.starts_with("ADAPTER LOST"),
        "{ran:?} {ex} {summ}"
    );
    assert_eq!(super::state::status_line(&out).1, 0);
    let (_, ran, _, ex, _, _) = adapter_run(&DEVS, &["tat1"], false);
    assert!(ran == four && ex == 0);
    let (_, ran, _, ex, _, _) = adapter_run(&[DEVS[0]], &[], false);
    assert!(
        ran == four && ex == 0,
        "no golden to regenerate -> not checked"
    );
    let (_, ran, _, ex, _, _) = adapter_run(&[DEVS[0]], &["tat1"], true);
    assert!(ran == four && ex == 0, "--adapter-any");
    let dec = policy::parse_declares("goldens=any");
    let row = Row {
        gate: "gpu".into(),
        verdict: "ADAPTER LOST".into(),
        value: "ADAPTER LOST: no Vulkan device".into(),
        ..Row::default()
    };
    assert_eq!(
        policy::undeclared(&[row], &dec, &[]),
        strs(&["gpu ADAPTER LOST: no Vulkan device"])
    );
}

#[test]
fn landing_gate_groups_keeps_the_audit_order() {
    let g = policy::landing_gate_groups(&["map", "ci", "protect", "gpu"]);
    assert_eq!(g, strs(&["ci", "gpu", "map"]));
}

#[test]
fn ci_counts_reads_cargo_and_nextest() {
    let t = "test result: ok. 3 passed; 1 failed; 2 ignored\n     Summary [  1.2s] 10 tests run: 9 passed, 1 failed, 4 skipped\n";
    assert_eq!(plan::ci_counts(t), [12, 2, 6]);
}
