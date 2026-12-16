//! What a gates run decides before it runs anything: the groups a diff
//! needs, which goldens it can move, whether the leak census is due, which
//! bake group wrote a file, and the adapter check (port of scripts/gates.py).

use super::policy::{split_ws, strip};
use super::toml::{self, Tv};
use regex::Regex;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

/// scripts/goldens.sh's groups.
pub const GOLDEN_GROUPS: [&str; 7] = [
    "tat1",
    "hud",
    "shell",
    "spawn",
    "gallery",
    "walkabout",
    "tiers",
];
pub const ROUND_PINS: &str = "engine/artifacts/loop/round_goldens.toml";
pub const CORE_SRC: &str = "engine/crates/core/src/";

/// Everything bake-versions counts as bake code (its SHARED and EXTRA), so a
/// neutral record is always proven by the bake gate.
pub const BAKE_CODE: &str = r"^(?:engine/crates/(mungefs|bake|manifest|audio|pak)/|engine/Cargo\.(toml|lock)$|scripts/(rebake|scratch_bake)\.sh|engine/xtask/src/rebake/|engine/crates/missiongen/src/shell_credits\.rs|engine/crates/launcher/src/(sources|pipeline/scan)\.rs)";

/// git -C tree ARGS: (exit code, stdout stripped). A spawn failure is -1.
pub fn git(tree: &Path, args: &[&str]) -> (i32, String) {
    match Command::new("git").arg("-C").arg(tree).args(args).output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            strip(&String::from_utf8_lossy(&o.stdout)).to_string(),
        ),
        Err(_) => (-1, String::new()),
    }
}

/// Files changed since base (three-dot); empty when git fails.
pub fn changed_files(tree: &Path, base: &str) -> Vec<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(tree)
        .args(["diff", "--name-only", &format!("{base}...HEAD")])
        .output();
    match out {
        Ok(o) => split_ws(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

fn starts_any(f: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| f.starts_with(p.as_str()))
}

/// False when file f (repo-relative) cannot move a golden by deps.toml's rules.
pub fn can_move_golden(f: &str, d: &Tv) -> bool {
    if starts_any(f, &d.str_list("always")) {
        return true;
    }
    if d.str_list("skip_suffix")
        .iter()
        .any(|x| f.ends_with(x.as_str()))
    {
        return false;
    }
    let mut skip = d.str_list("skip");
    skip.extend(d.str_list("skip_tests"));
    !starts_any(f, &skip)
}

/// False when file f cannot change the collision census (leak_deps.toml).
pub fn can_move_leak(f: &str, d: &Tv) -> bool {
    if starts_any(f, &d.str_list("always")) {
        return true;
    }
    if d.str_list("skip_suffix")
        .iter()
        .any(|x| f.ends_with(x.as_str()))
    {
        return false;
    }
    if d.str_list("skip_contains")
        .iter()
        .any(|x| f.contains(x.as_str()))
    {
        return false;
    }
    // Another example program is another binary: only the census's own files count.
    if d.get("skip_examples_except").is_some() {
        static EX: OnceLock<Regex> = OnceLock::new();
        let ex = EX.get_or_init(|| Regex::new(r"^engine/crates/[^/]+/examples/").unwrap());
        let keep = d.str_list("skip_examples_except");
        let base = f.rsplit('/').next().unwrap_or(f);
        if ex.is_match(f) && !keep.iter().any(|k| k == base) {
            return false;
        }
    }
    !starts_any(f, &d.str_list("skip"))
}

/// Write the tree's HEAD into a full-run marker (errors ignored).
pub fn mark_full(tree: &Path, mark: &Path) {
    let (rc, sha) = git(tree, &["rev-parse", "HEAD"]);
    if rc == 0 {
        let _ = std::fs::write(mark, format!("{sha}\n"));
    }
}

/// True when the last full run is unknown, or `every` crate commits landed since.
pub fn full_due(tree: &Path, every: i64, mark: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(mark) else {
        return true;
    };
    let mut sha = strip(&text).to_string();
    if git(tree, &["merge-base", "--is-ancestor", &sha, "HEAD"]).0 != 0 {
        // A branch tip that did not land: count from where it left this history.
        let (rc, base) = git(tree, &["merge-base", &sha, "HEAD"]);
        if rc != 0 || base.is_empty() {
            return true;
        }
        sha = base;
    }
    let (rc, n) = git(
        tree,
        &[
            "rev-list",
            "--count",
            &format!("{sha}..HEAD"),
            "--",
            "engine/crates",
        ],
    );
    if rc != 0 {
        return true;
    }
    let n: i64 = if n.is_empty() {
        0
    } else {
        n.parse().unwrap_or(i64::MAX)
    };
    n >= every
}

fn full_every(d: &Tv) -> i64 {
    d.get("full_every")
        .and_then(Tv::as_f64)
        .map(|f| f as i64)
        .unwrap_or(10)
}

fn deps_file(tree: &Path, repo: &Path, name: &str) -> std::path::PathBuf {
    let p = tree.join("engine/goldens").join(name);
    if p.exists() {
        p
    } else {
        repo.join("engine/goldens").join(name)
    }
}

fn all_goldens() -> Vec<String> {
    GOLDEN_GROUPS.iter().map(|s| s.to_string()).collect()
}

/// (groups, why) for the gpu group's golden step.
pub fn plan_goldens(
    tree: &Path,
    repo: &Path,
    base: &str,
    force_all: bool,
    mark: &Path,
) -> (Vec<String>, String) {
    let d = match toml::load(&deps_file(tree, repo, "deps.toml")) {
        Ok(d) => d,
        Err(_) => {
            return (
                all_goldens(),
                "deps.toml unreadable \u{2014} all groups".into(),
            )
        }
    };
    if force_all {
        return (all_goldens(), "--golden-groups all".into());
    }
    let (rc, out) = git(tree, &["diff", "--name-only", &format!("{base}...HEAD")]);
    if rc != 0 {
        return (
            all_goldens(),
            format!("git diff {base}...HEAD failed \u{2014} all groups"),
        );
    }
    if git(tree, &["rev-parse", base]).1 == git(tree, &["rev-parse", "HEAD"]).1 {
        return (
            all_goldens(),
            format!("HEAD is {base}: no diff to judge by \u{2014} all groups (--golden-groups narrows it)"),
        );
    }
    let files = split_ws(&out);
    let live: Vec<&String> = files.iter().filter(|f| can_move_golden(f, &d)).collect();
    let every = full_every(&d);
    if full_due(tree, every, mark) {
        return (
            all_goldens(),
            format!("full regeneration due (>= {every} crate commits since the last)"),
        );
    }
    if live.is_empty() {
        return (
            Vec::new(),
            format!("{} changed file(s), none can move a golden", files.len()),
        );
    }
    let mut groups = Vec::new();
    for g in GOLDEN_GROUPS {
        let nb = d
            .get("groups")
            .and_then(|t| t.get(g))
            .map(|t| t.str_list("not_by"))
            .unwrap_or_default();
        if !nb.is_empty() && live.iter().all(|f| starts_any(f, &nb)) {
            continue;
        }
        groups.push(g.to_string());
    }
    (
        groups,
        format!(
            "{} of {} changed file(s) can move a golden",
            live.len(),
            files.len()
        ),
    )
}

/// (run, why) for the leak gate under the auto plan.
pub fn plan_leak(tree: &Path, repo: &Path, base: &str, mark: &Path) -> (bool, String) {
    let d = match toml::load(&deps_file(tree, repo, "leak_deps.toml")) {
        Ok(d) => d,
        Err(_) => return (true, "leak_deps.toml unreadable".into()),
    };
    let (rc, out) = git(tree, &["diff", "--name-only", &format!("{base}...HEAD")]);
    if rc != 0 {
        return (true, format!("git diff {base}...HEAD failed"));
    }
    if git(tree, &["rev-parse", base]).1 == git(tree, &["rev-parse", "HEAD"]).1 {
        return (true, format!("HEAD is {base}: no diff to judge by"));
    }
    let files = split_ws(&out);
    let every = full_every(&d);
    if full_due(tree, every, mark) {
        return (
            true,
            format!("a census is due (>= {every} crate commits since the last clean one)"),
        );
    }
    let live = files.iter().filter(|f| can_move_leak(f, &d)).count();
    if live > 0 {
        return (
            true,
            format!(
                "{live} of {} changed file(s) can move the census",
                files.len()
            ),
        );
    }
    (
        false,
        format!("{} changed file(s), none can move the census", files.len()),
    )
}

pub fn touches_bake(files: &[String]) -> bool {
    static RX: OnceLock<Regex> = OnceLock::new();
    let rx = RX.get_or_init(|| Regex::new(BAKE_CODE).unwrap());
    files.iter().any(|f| rx.is_match(f))
}

/// The groups --auto picks for the files changed since base.
pub fn auto_groups_for(files: &[String]) -> Vec<String> {
    static CRATES: OnceLock<[Regex; 3]> = OnceLock::new();
    let [sim, align, parity] = CRATES.get_or_init(|| {
        [
            Regex::new(r"^engine/crates/(core|game|input|net)/").unwrap(),
            Regex::new(r"^(?:engine/.*\.(rs|wgsl|toml|lock|json)$|scripts/(version_|gameplay_|data/|gates\.py))")
                .unwrap(),
            Regex::new(r"^engine/crates/(render|game)/").unwrap(),
        ]
    });
    let mut g: Vec<String> = ["ci", "gpu", "map", "protect"].map(String::from).to_vec();
    if files.iter().any(|f| sim.is_match(f)) {
        g.extend(["sim", "rounds", "sweep", "arena", "leak"].map(String::from));
    } else if files
        .iter()
        .any(|f| f == ROUND_PINS || f == "engine/xtask/src/sim/round_goldens.rs")
    {
        g.push("rounds".into());
    }
    let bake = touches_bake(files);
    if bake {
        g.push("bake".into());
    }
    if bake || files.iter().any(|f| align.is_match(f)) {
        g.push("alignment".into());
    }
    if files.iter().any(|f| parity.is_match(f)) {
        g.push("parity".into());
    }
    g
}

pub fn auto_groups(tree: &Path, base: &str) -> (Vec<String>, Vec<String>) {
    let files = changed_files(tree, base);
    (auto_groups_for(&files), files)
}

/// What the DLC bake writes among the retail files. The dot keeps a longer
/// retail name out.
fn dlc_prefix(path: &str) -> bool {
    const FIXED: [&str; 3] = [
        "side_bf2/dlc_sounds/",
        "side_bf2/effects/dlc/",
        "side_bf2/textures/dlch_",
    ];
    const SOLDIERS: [&str; 2] = ["rep_inf_kitfisto", "cis_inf_asajjventress"];
    const WEAPONS: [&str; 8] = [
        "bubblev3",
        "cis_inf_weap_sabre_b_chain",
        "cis_inf_weap_sabre_f_chain",
        "cis_inf_weap_starblade",
        "fisto_l_fist",
        "fisto_l_foot",
        "fisto_r_fist",
        "temp_saber",
    ];
    FIXED.iter().any(|p| path.starts_with(p))
        || SOLDIERS
            .iter()
            .any(|n| path.starts_with(&format!("side_bf2/soldiers/{n}.")))
        || WEAPONS
            .iter()
            .any(|n| path.starts_with(&format!("side_bf2/weapons/{n}.")))
}

/// The scripts/rebake.sh group that writes a baked file, from its path under
/// assets_baked; None when no rule fits (tests hold it against rebake.sh).
pub fn bake_group_of(path: &str) -> Option<&'static str> {
    let mut parts = path.split('/');
    let top = parts.next().unwrap_or("");
    let sub = parts.next().unwrap_or("");
    if path == "classes/bf2_dlc.ron" || path == "side_bf2/dlc_heroes.ron" || dlc_prefix(path) {
        return Some("dlc");
    }
    if sub == "sounds" {
        return Some("sounds");
    }
    if top == "tat1" || top == "tat2" {
        return Some(if sub == "load" {
            "load"
        } else if top == "tat1" {
            "tat1"
        } else {
            "tat2"
        });
    }
    let b = top.as_bytes();
    if b.len() >= 4 && &b[..2] == b"bf" && (b[2] == b'1' || b[2] == b'2') && b[3] == b'_' {
        return Some("maps");
    }
    if top == "common_bf1" || top == "common_bf2" {
        return Some(if sub == "load" { "load" } else { "common" });
    }
    if top == "side_bf1" || top == "side_bf2" {
        return Some("side");
    }
    if top == "classes" {
        return Some("classes");
    }
    if top == "audio" {
        return Some(if sub.starts_with("global_") {
            "global-sound"
        } else {
            "beep"
        });
    }
    if top == "galactic" {
        // galaxy.ron: rebake.sh's common group writes it after bf2_gal1.
        return Some("common");
    }
    if top == "catalog" {
        // The mods' stock resource catalog (bake stock-catalog / stock-record).
        return Some("catalog");
    }
    None
}

/// The bake row: (verdict, value, expected, stray [(file, group)]).
pub fn bake_verdict(
    cmp_txt: &str,
    declared: &[String],
    full: bool,
    exp_files: &str,
) -> (String, String, String, Vec<(String, String)>) {
    static RX: OnceLock<[Regex; 2]> = OnceLock::new();
    let [counts, lines] = RX.get_or_init(|| {
        [
            Regex::new(r"SAME=(\d+) DIFF=(\d+) ONLY_IN_A=(\d+) ONLY_IN_B=(\d+)").unwrap(),
            Regex::new(r"(?m)^(DIFF|ONLY_IN_A|ONLY_IN_B) (.+)$").unwrap(),
        ]
    });
    let c = counts.captures(cmp_txt);
    let n = |i: usize| -> i64 {
        c.as_ref()
            .and_then(|c| c.get(i))
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0)
    };
    let (same, diff, a, b) = (n(1), n(2), n(3), n(4));
    let mut val = format!("SAME={same} DIFF={diff} ONLY_IN_A={a} ONLY_IN_B={b}");
    let partial = !declared.is_empty() && !full;
    let mut exp = format!(
        "DIFF=0 ONLY_IN_A=0{}",
        if partial {
            String::new()
        } else {
            format!(" ONLY_IN_B=0 ({exp_files} files)")
        }
    );
    let ok = diff == 0 && a == 0 && (partial || b == 0);
    let mut verdict = if same + diff + a == 0 {
        "FAIL"
    } else if ok {
        "PASS"
    } else {
        "MOVED"
    }
    .to_string();
    let mut stray = Vec::new();
    if full {
        for m in lines.captures_iter(cmp_txt) {
            let f = m[2].to_string();
            let g = bake_group_of(&f);
            if !g.is_some_and(|g| declared.iter().any(|d| d == g)) {
                stray.push((f, g.unwrap_or("?").to_string()));
            }
        }
        if !stray.is_empty() {
            let groups: std::collections::BTreeSet<&str> =
                stray.iter().map(|(_, g)| g.as_str()).collect();
            let first: Vec<String> = groups
                .iter()
                .map(|g| {
                    let f = &stray.iter().find(|(_, h)| h == g).unwrap().0;
                    format!("{g}: {f}")
                })
                .collect();
            let known: Vec<&str> = groups.iter().copied().filter(|g| *g != "?").collect();
            val += &format!(
                " \u{2014} {} file(s) differ in group(s) the card does not declare ({}; list in bake_undeclared.txt){}",
                stray.len(),
                first.join("; "),
                if known.is_empty() {
                    String::new()
                } else {
                    format!(" \u{2014} declare rebake={} too", known.join(","))
                }
            );
            exp = format!("no difference outside rebake={}", declared.join(","));
            verdict = "FAIL".into();
        }
    }
    (verdict, val, exp, stray)
}

/// [passed, failed, ignored] from ci.sh's output (cargo test lines and the
/// nextest Summary line).
pub fn ci_counts(txt: &str) -> [i64; 3] {
    static RX: OnceLock<[Regex; 3]> = OnceLock::new();
    let [res, summary, part] = RX.get_or_init(|| {
        [
            Regex::new(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored").unwrap(),
            Regex::new(r"Summary \[[^\]]*\] (\d+) tests? run: ([^\n]*)").unwrap(),
            Regex::new(r"(\d+) (passed|failed|skipped|timed out)").unwrap(),
        ]
    });
    let mut n = [0i64; 3];
    for m in res.captures_iter(txt) {
        for (i, slot) in n.iter_mut().enumerate() {
            *slot += m[i + 1].parse::<i64>().unwrap_or(0);
        }
    }
    if let Some(m) = summary.captures_iter(txt).last() {
        let mut got = std::collections::HashMap::new();
        for p in part.captures_iter(&m[2]) {
            got.insert(p[2].to_string(), p[1].parse::<i64>().unwrap_or(0));
        }
        let g = |k: &str| *got.get(k).unwrap_or(&0);
        n[0] += g("passed");
        n[1] += g("failed") + g("timed out");
        n[2] += g("skipped");
    }
    n
}

/// The core crate's top-level modules: every core/src/<m>.rs and directory.
pub fn core_modules(tree: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(tree.join(CORE_SRC)) else {
        return Vec::new();
    };
    let mut names: std::collections::BTreeSet<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".rs").map(str::to_string).unwrap_or(n)
        })
        .collect();
    names.remove("lib");
    names.into_iter().collect()
}

/// {module: functions} among `nm -C --defined-only` text symbols.
pub fn linked_core(nm_text: &str, mods: &[String]) -> std::collections::BTreeMap<String, i64> {
    let mut got = std::collections::BTreeMap::new();
    if mods.is_empty() {
        return got;
    }
    let alt: Vec<String> = mods.iter().map(|m| regex::escape(m)).collect();
    let pat = Regex::new(&format!(r"^<?core::({})::(.*)", alt.join("|"))).unwrap();
    for line in nm_text.lines() {
        let p: Vec<&str> = line.splitn(3, ' ').collect();
        if p.len() < 3 || !"tTwW".contains(p[1]) {
            continue;
        }
        if let Some(m) = pat.captures(p[2]) {
            // std's own core::unit::IsUnit.
            if m[1].to_string() == "unit" && m[2].starts_with("IsUnit") {
                continue;
            }
            *got.entry(m[1].to_string()).or_insert(0) += 1;
        }
    }
    got
}

/// The linked core modules that deps.toml would skip.
pub fn skipped_but_linked(linked: &[String], d: &Tv) -> Vec<String> {
    let mut out: Vec<String> = linked
        .iter()
        .filter(|m| {
            !(can_move_golden(&format!("{CORE_SRC}{m}.rs"), d)
                && can_move_golden(&format!("{CORE_SRC}{m}/x.rs"), d))
        })
        .cloned()
        .collect();
    out.sort();
    out
}

pub const GOLDEN_ADAPTER: &str = "NVIDIA";
pub const ADAPTER_LOST: &str = "ADAPTER LOST";
pub const EXIT_ADAPTER_LOST: i32 = 7;

/// The deviceName lines of `vulkaninfo --summary`, or None when it cannot tell.
pub fn vulkan_devices() -> Option<Vec<String>> {
    let mut cmd = Command::new("vulkaninfo");
    cmd.arg("--summary");
    let ran = crate::util::run_captured(cmd, None, std::time::Duration::from_secs(60)).ok()?;
    let text = String::from_utf8_lossy(&ran.stdout);
    let rx = Regex::new(r"(?m)^\s*deviceName\s*=\s*(.+?)\s*$").unwrap();
    let names: Vec<String> = rx.captures_iter(&text).map(|c| c[1].to_string()).collect();
    (ran.ok() && !names.is_empty()).then_some(names)
}

/// (present, line): is the goldens' GPU among the devices? None = cannot tell.
pub fn adapter_check(devs: Option<&[String]>, want_env: Option<&str>) -> (bool, String) {
    let want = want_env.filter(|w| !w.is_empty()).unwrap_or(GOLDEN_ADAPTER);
    let wq = crate::util::quote_repr(want);
    let Some(devs) = devs else {
        return (
            true,
            format!("adapter not checked: vulkaninfo cannot tell (want {wq})"),
        );
    };
    let lw = want.to_lowercase();
    if let Some(hit) = devs.iter().find(|d| d.to_lowercase().contains(&lw)) {
        return (
            true,
            format!("adapter {} present", crate::util::quote_repr(hit)),
        );
    }
    (
        false,
        format!(
            "{ADAPTER_LOST}: no Vulkan device matches {wq} (the GPU the goldens were rendered on); devices: {}. \
             Every regenerated golden would move. Fix the GPU (reboot), or --adapter-any / OPENBF_ADAPTER_ANY=1 \
             to render on what is there",
            devs.join(", ")
        ),
    )
}
