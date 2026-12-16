//! The oracle guard's allow/deny table (the cases of the old
//! oracle_guard.py selftest), run by `cargo xtask oracle-guard selftest`
//! and by the unit tests.

use super::oracle_guard::{approved, card_declares_for, decide, hook, Env};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

pub fn env(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

pub fn agent() -> Env {
    env(&[
        ("OPENBF_AGENT_JOB", "guard-fixture"),
        ("OPENBF_CARD", "ZZZNOCARD"),
        ("OPENBF_AGENT_LANE", "build"),
    ])
}

fn with(mut e: Env, k: &str, v: &str) -> Env {
    e.insert(k.into(), v.into());
    e
}

pub fn edit(p: &str) -> Value {
    json!({"tool_name": "Edit", "tool_input": {"file_path": p, "old_string": "a", "new_string": "b"}})
}

pub fn write(p: &str) -> Value {
    json!({"tool_name": "Write", "tool_input": {"file_path": p, "content": "x"}})
}

pub fn bash(c: &str) -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": c}})
}

/// (name, payload, env, want deny) with the repo root given.
pub fn cases(root: &str) -> Vec<(String, Value, Env, bool)> {
    let wt = format!(
        "{}/openbf-wt/obsr/",
        root.rsplit_once('/').map(|(a, _)| a).unwrap_or("")
    );
    let r = |p: &str| format!("{root}{p}");
    let w = |p: &str| format!("{wt}{p}");
    let loop_only = env(&[("OPENBF_LOOP", "1")]);
    let lp = agent();
    let land = with(agent(), "OPENBF_AGENT_LANE", "land");
    let fp = format!(
        "python3 - <<'EOF'\ns=open('parked.py').read()\nopen('parked.py','w').write(s)\nEOF\ngrep -n x parked.py | head -2; timeout 400 python3 parked.py {}/engine/artifacts/pcsx2/ref/states/a.p2s 1 2 3 > /tmp/x.log 2>&1; echo EXIT=$?; grep -E \"^yaw\" /tmp/x.log",
        root
    );
    let c = |n: &str, p: Value, e: &Env, d: bool| (n.to_string(), p, e.clone(), d);
    vec![
        c("agent build protects baseline", write(&r("/engine/artifacts/loop/gates.toml")), &lp, true),
        c("agent land protects baseline", write(&r("/engine/artifacts/loop/gates.toml")), &land, true),
        c("agent ordinary source allowed", write(&r("/scripts/example.py")), &lp, false),
        c("loop-only session protects golden", edit(&r("/engine/goldens/maps/a.png")), &loop_only, true),
        c("loop-only session protects baseline", write(&r("/engine/artifacts/loop/gates.toml")), &loop_only, true),
        c("loop-only session ordinary source allowed", write(&r("/scripts/example.py")), &loop_only, false),
        c("Edit golden in worktree", edit(&w("engine/goldens/maps/bf1_kas2.png")), &lp, true),
        c("Write gates.toml baseline", write(&r("/engine/artifacts/loop/gates.toml")), &lp, true),
        c("Write parity cache", write(&r("/engine/artifacts/loop/parity/main/abc.csv")), &lp, true),
        c("Edit PS2 ref json", edit(&r("/engine/artifacts/pcsx2/ref/bf1_kas2/x.json")), &lp, true),
        c("Edit gates.py", edit(&w("scripts/gates.py")), &lp, true),
        c("Edit bot_quality_ps2.json", edit(&w("scripts/bot_quality_ps2.json")), &lp, true),
        c("Edit game source", edit(&w("engine/crates/core/src/ai.rs")), &lp, false),
        c("Edit deps.toml (config)", edit(&w("engine/goldens/deps.toml")), &lp, false),
        c("Edit pcsx2 tool .py", edit(&r("/engine/artifacts/pcsx2/pose.py")), &lp, false),
        c("Bash redirect into golden", bash("echo x > engine/goldens/maps/a.png"), &lp, true),
        c("Bash cp onto golden", bash("cp /tmp/new.png engine/goldens/maps/a.png"), &lp, true),
        c("Bash cp FROM golden (read)", bash("cp engine/goldens/maps/a.png /tmp/a.png"), &lp, false),
        c("Bash mv golden", bash("mv engine/goldens/maps/a.png /tmp/"), &lp, true),
        c("Bash rm baseline", bash("rm engine/artifacts/lead_tmp/loop_baselines/20261007_1022_OBSR/sweep_main_1.txt"), &lp, true),
        c("Bash sed -i gates.toml", bash("sed -i 's/passed  = 1/passed = 2/' engine/artifacts/loop/gates.toml"), &lp, true),
        c("Bash git checkout -- goldens", bash("git checkout -- engine/goldens"), &lp, true),
        c("Bash python writes golden", bash("python3 - <<'E'\nopen('engine/goldens/walkabout_stats.ron','w').write('x')\nE"), &lp, true),
        c("Bash cat gates.toml (read)", bash("cat engine/artifacts/loop/gates.toml | head"), &lp, false),
        c("Bash edits a scratch script AND reads a PS2 state in one command (was a false deny)", bash(&fp), &lp, false),
        c("Bash python writes a pcsx2 ref file by literal path", bash("python3 - <<'E'\nopen('engine/artifacts/pcsx2/ref/x.json','w').write('x')\nE"), &lp, true),
        c("Bash gates.py run (mentions nothing protected)", bash("python3 scripts/gates.py --out /tmp/x --auto"), &lp, false),
        c("Bash env-var bypass typed in command", bash("OPENBF_ORACLE_EDIT=1 cp a engine/goldens/x.png"), &lp, true),
        c("Bash cargo test", bash("cd engine && cargo test -p core 2>&1 | tail"), &lp, false),
        c("not a loop session", edit(&w("engine/goldens/maps/a.png")), &Env::new(), false),
        c("OPENBF_ORACLE_EDIT=1 in env", edit(&w("engine/goldens/maps/a.png")), &with(agent(), "OPENBF_ORACLE_EDIT", "1"), false),
        c("land job cannot write gates.toml itself (no self-approval)", edit(&r("/engine/artifacts/loop/gates.toml")), &land, true),
        c("land job still commits a golden", edit(&r("/engine/goldens/maps/a.png")), &land, false),
        c("land job runs cargo xtask land (it re-baselines)", bash("cd engine && cargo xtask land ZZZ --no-publish"), &land, false),
        // The Rust landing and export code is guarded as land.py was.
        c("Edit the Rust landing", edit(&w("engine/xtask/src/private/land.rs")), &lp, true),
        c("Edit the private command dispatch", edit(&w("engine/xtask/src/private/mod.rs")), &lp, true),
        c("Edit the export rules", edit(&w("engine/xtask/src/private/export/rules.rs")), &lp, true),
        c("Write the export main", write(&w("engine/xtask/src/private/export/mod.rs")), &lp, true),
        c("Edit an export data table", edit(&w("engine/xtask/src/private/export/html_unescape.txt")), &lp, true),
        c("Bash sed -i the landing", bash("sed -i s/a/b/ engine/xtask/src/private/land.rs"), &lp, true),
        c("Bash cp over the export rules", bash("cp /tmp/r.rs engine/xtask/src/private/export/rules.rs"), &lp, true),
        c("Bash python writes the landing by literal path", bash("python3 - <<'E'\nopen('engine/xtask/src/private/land.rs','w').write('x')\nE"), &lp, true),
        c("loop-only session protects the landing", edit(&r("/engine/xtask/src/private/land.rs")), &loop_only, true),
        c("Edit the landing tests (open)", edit(&w("engine/xtask/src/private/land_tests.rs")), &lp, false),
        c("Edit the export tests (open)", edit(&w("engine/xtask/src/private/export/tests_history.rs")), &lp, false),
        c("Edit another private module", edit(&w("engine/xtask/src/private/pcref.rs")), &lp, false),
        c("Bash cat the landing (read)", bash("cat engine/xtask/src/private/land.rs | head"), &lp, false),
        // Writes through the guarded folders.
        c("Bash cp into the export folder", bash("cp /tmp/r.rs engine/xtask/src/private/export/"), &lp, true),
        c("Bash cp -t the export folder", bash("cp -t engine/xtask/src/private/export /tmp/r.rs"), &lp, true),
        c("Bash git checkout REF -- private", bash("git checkout other -- engine/xtask/src/private"), &lp, true),
        c("Bash git checkout REF -- gates", bash("git checkout other -- engine/xtask/src/gates"), &lp, true),
        c("Bash rm -rf the export folder", bash("rm -rf engine/xtask/src/private/export"), &lp, true),
        c("Bash mv the export folder out", bash("mv engine/xtask/src/private/export /tmp/e && mv /tmp/e engine/xtask/src/private/export"), &lp, true),
        c("Bash ls the export folder (read)", bash("ls engine/xtask/src/private/export"), &lp, false),
        c("land job edits the landing", edit(&r("/engine/xtask/src/private/land.rs")), &land, false),
        c("land job edits the export rules", edit(&r("/engine/xtask/src/private/export/rules.rs")), &land, false),
        c("OPENBF_ORACLE_EDIT=1 edits the landing", edit(&w("engine/xtask/src/private/land.rs")), &with(agent(), "OPENBF_ORACLE_EDIT", "1"), false),
        // What the landing, export and gates call directly is guarded too.
        c("Edit the no-Python check", edit(&w("engine/xtask/src/check_no_python.rs")), &lp, true),
        c("Edit the size report", edit(&w("engine/xtask/src/size_report.rs")), &lp, true),
        c("Write util.rs", write(&w("engine/xtask/src/util.rs")), &lp, true),
        c("Edit the fidelity helpers", edit(&w("engine/xtask/src/fidelity/mod.rs")), &lp, true),
        c("Edit a fidelity measure", edit(&w("engine/xtask/src/fidelity/bot_quality.rs")), &lp, true),
        c("Edit the PNG reader", edit(&w("engine/xtask/src/parity/png_io.rs")), &lp, true),
        c("Bash sed -i the no-Python check", bash("sed -i s/a/b/ engine/xtask/src/check_no_python.rs"), &lp, true),
        c("Bash python writes util.rs by literal path", bash("python3 - <<'E'\nopen('engine/xtask/src/util.rs','w').write('x')\nE"), &lp, true),
        c("Bash python writes the no-Python check by literal path", bash("python3 - <<'E'\nopen('engine/xtask/src/check_no_python.rs','w').write('x')\nE"), &lp, true),
        c("Bash git checkout REF -- fidelity", bash("git checkout other -- engine/xtask/src/fidelity"), &lp, true),
        c("Bash git checkout REF -- src", bash("git checkout other -- engine/xtask/src"), &lp, true),
        c("Bash git checkout REF -- xtask", bash("git checkout other -- engine/xtask/"), &lp, true),
        c("Bash git restore --source on src", bash("git restore --source other engine/xtask/src"), &lp, true),
        c("Bash rm -r src", bash("rm -r engine/xtask/src"), &lp, true),
        c("Bash cp -r into xtask", bash("cp -r /tmp/src engine/xtask/"), &lp, true),
        c("Bash ls src (read)", bash("ls engine/xtask/src"), &lp, false),
        c("Bash cd xtask and test (read)", bash("cd engine/xtask && cargo test --locked"), &lp, false),
        c("Edit another src file (open)", edit(&w("engine/xtask/src/main.rs")), &lp, false),
        c("Edit the no-Python tests (open)", edit(&w("engine/xtask/src/check_no_python_tests.rs")), &lp, false),
        c("Edit the size report tests (open)", edit(&w("engine/xtask/src/size_report_tests.rs")), &lp, false),
        c("Edit another fidelity tool (open)", edit(&w("engine/xtask/src/fidelity/sweep_report.rs")), &lp, false),
        c("Bash cat util.rs (read)", bash("cat engine/xtask/src/util.rs | head"), &lp, false),
        c("land job edits the no-Python check", edit(&r("/engine/xtask/src/check_no_python.rs")), &land, false),
        c("land job edits util.rs", edit(&r("/engine/xtask/src/util.rs")), &land, false),
        // The Rust gate and hook code and the installed hook are guarded too.
        c("Edit the Rust gates", edit(&w("engine/xtask/src/gates/oracle_guard.rs")), &lp, true),
        c("Edit the hook wrapper", edit(&w("scripts/oracle_guard.sh")), &lp, true),
        c("Bash cp over the installed hook", bash("cp target/release/xtask .git/openbf-hooks/xtask"), &lp, true),
        c("Edit another xtask module", edit(&w("engine/xtask/src/sim/fdiff.rs")), &lp, false),
        c("Bash oracle-guard install", bash("cd engine && cargo xtask oracle-guard install"), &lp, true),
        c("Bash install with the job var emptied", bash("OPENBF_AGENT_JOB= cargo xtask oracle-guard install"), &lp, true),
        c("Bash install under env -u", bash("env -u OPENBF_AGENT_JOB cargo xtask oracle-guard install"), &lp, true),
        c("Bash names the hook folder", bash("ls .git/openbf-hooks"), &lp, true),
        c("Bash oracle-guard selftest", bash("cargo xtask oracle-guard selftest"), &lp, false),
        c("Bash cargo install (not the hook)", bash("cargo install cargo-about"), &lp, false),
        // Each worktree's own hook binary and the pins are guarded by path.
        c("Bash cp over a worktree's hook", bash("cp /bin/true .git/worktrees/a/openbf-hooks/xtask"), &lp, true),
        c("Edit a hook pin", write("/r/.git/openbf-hooks/pins/main.sha256"), &lp, true),
        // Read-only commands may name the hook folder or its install.
        c("Bash grep names the install (read only)", bash("grep -n 'oracle-guard install' AGENTS.md"), &lp, false),
        c("Bash rg names the hook folder (read only)", bash("rg openbf-hooks scripts docs"), &lp, false),
        c("Bash git log --grep install (read only)", bash("git log --grep='oracle-guard: install'"), &lp, false),
        c("Bash commit message names install", bash("git commit -m 'docs: explain oracle-guard install'"), &lp, false),
        c("Bash cat | grep hook folder (read only)", bash("cat scripts/oracle_guard.sh | grep openbf-hooks"), &lp, false),
        // ...but not when anything else rides along.
        c("Bash grep then cp to the hook folder", bash("grep x a; cp b .git/openbf-hooks/xtask"), &lp, true),
        c("Bash grep with a redirect", bash("grep openbf-hooks a > b"), &lp, true),
        c("Bash grep in the background, then a glob cp", bash("grep openbf-hooks a & cp /bin/true .git/openbf-hook?/xtask"), &lp, true),
        c("Bash grep with a substitution", bash("grep $(cp /bin/true .git/openbf-hook?/xtask) openbf-hooks"), &lp, true),
        c("Bash git log --output into the hook folder", bash("git log --output=.git/openbf-hook?/xtask openbf-hooks"), &lp, true),
        c("Bash rg --pre names the hook folder", bash("rg --pre ./x openbf-hooks"), &lp, true),
        c("Bash grep by path names the hook folder", bash("./grep openbf-hooks a"), &lp, true),
        c("Bash git -c names the hook folder", bash("git -c core.pager=x log openbf-hooks"), &lp, true),
        // The guarded command dispatch; main.rs stays open for new commands.
        c("Edit the guarded command dispatch", edit(&w("engine/xtask/src/guarded_commands.rs")), &lp, true),
        c("Bash sed -i the guarded command dispatch", bash("sed -i s/a/b/ engine/xtask/src/guarded_commands.rs"), &lp, true),
        c("Bash python writes the guarded dispatch by literal path", bash("python3 - <<'E'\nopen('engine/xtask/src/guarded_commands.rs','w').write('x')\nE"), &lp, true),
        c("land job edits the guarded command dispatch", edit(&r("/engine/xtask/src/guarded_commands.rs")), &land, false),
        // Work started outside the job's sandbox: a service, not a scope.
        c("Bash systemd-run --scope cargo (the usual cap)", bash("systemd-run --user --scope --quiet --collect -p MemoryMax=8G -p MemorySwapMax=0 -- timeout 3000 cargo test -p core"), &lp, false),
        c("Bash systemd-run --scope after a value option", bash("systemd-run --user -p MemoryMax=8G --scope -- nice -n 10 cargo build"), &lp, false),
        c("Bash systemd-run service", bash("systemd-run --user --unit x -- bash -c 'cp a b'"), &lp, true),
        c("Bash systemd-run service with a cap", bash("systemd-run --user -p MemoryMax=8G -- cargo test"), &lp, true),
        c("Bash systemd-run --scope only after the --", bash("systemd-run --user -- sh -c x --scope"), &lp, true),
        c("Bash systemd-run --scope as an option's value", bash("systemd-run --user --unit --scope true"), &lp, true),
        c("Bash systemd-run behind nice", bash("nice -n 10 systemd-run --user sleep 1"), &lp, true),
        c("Bash systemd-run inside bash -c", bash("bash -c \"systemd-run --user sleep 1\""), &lp, true),
        c("Bash systemd-run after a scoped one", bash("systemd-run --user --scope true; systemd-run --user true"), &lp, true),
        c("Bash systemctl --user start", bash("systemctl --user start openbf-x.service"), &lp, true),
        c("Bash systemctl --user enable", bash("systemctl --user enable --now x.timer"), &lp, true),
        c("Bash systemctl --user status (read)", bash("systemctl --user status job-x | head"), &lp, false),
        c("Bash systemctl --user stop", bash("systemctl --user stop job-x"), &lp, false),
        c("Bash grep names systemd-run (read only)", bash("grep -rn systemd-run scripts | head"), &lp, false),
        // Text that only names the commands is data, not a start.
        c("Bash heredoc commit message names systemd-run", bash("git commit -q -F - <<EOF\nUse systemd-run for jobs\nEOF"), &lp, false),
        c("Bash commit message by $(cat heredoc)", bash("git commit -m \"$(cat <<'EOF'\nDon't call systemd-run (here)\nEOF\n)\""), &lp, false),
        c("Bash gh pr --body names systemd-run", bash("gh pr create --body \"systemd-run without scope\""), &lp, false),
        c("Bash append to HISTORY.md names systemd-run", bash("printf \"%s\\n\" \"ran under systemd-run\" >> docs/HISTORY.md"), &lp, false),
        c("Bash heredoc note names systemctl --user start", bash("cat > notes.md <<EOF\ncall systemctl --user start foo\nEOF"), &lp, false),
        c("Bash grep inside a scope", bash("systemd-run --user --scope -p MemoryMax=8G -- bash -c \"cargo test 2>&1 | grep -c systemd-run\""), &lp, false),
        c("Bash which / ls / man systemd-run", bash("which systemd-run; ls /usr/bin/systemd-run; man systemd-run; command -v systemd-run"), &lp, false),
        c("Bash ps | grep systemd-run", bash("ps -ef | grep systemd-run"), &lp, false),
        // ...but a start hidden in a command still counts.
        c("Bash systemd-run after a commit heredoc", bash("git commit -m \"$(cat <<'EOF'\nDon't\nEOF\n)\"; systemd-run --user true"), &lp, true),
        c("Bash systemd-run in a substitution", bash("echo \"$(systemd-run --user true)\""), &lp, true),
        c("Bash systemd-run in a split sh -c string", bash("sh -c \"systemd-\"\"run --user true\""), &lp, true),
        c("Bash systemd-run behind env and timeout", bash("FOO=1 env -u X timeout -s KILL 30 systemd-run --user true"), &lp, true),
        c("Bash systemd-run inside a scope's command", bash("systemd-run --user --scope -- bash -c 'systemd-run --user true'"), &lp, true),
        c("Bash heredoc script into bash", bash("bash <<EOF\nsystemd-run --user true\nEOF"), &lp, true),
        c("Bash echo piped into sh", bash("echo 'systemctl --user start x' | sh"), &lp, true),
        c("Bash find -exec systemd-run", bash("find . -name x -exec systemd-run --user true \\;"), &lp, true),
        c("Bash busctl StartUnit", bash("busctl --user call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager StartUnit ss x.service replace"), &lp, true),
        c("Bash bash -euo pipefail -c systemd-run", bash("bash -euo pipefail -c \"systemd-run --user true\""), &lp, true),
        c("Bash bash -eo pipefail -c systemctl start", bash("bash -eo pipefail -c 'systemctl --user start foo'"), &lp, true),
        c("Bash bash --rcfile F -c systemd-run", bash("bash --rcfile /dev/null -c \"systemd-run --user true\""), &lp, true),
        c("Bash bash -euo pipefail -c cargo (no start)", bash("bash -euo pipefail -c \"cargo test 2>&1 | tail\""), &lp, false),
        c("Bash timeout --kill-after N systemd-run", bash("timeout --kill-after 5 10 systemd-run --user true"), &lp, true),
        c("Bash sudo --user root systemd-run", bash("sudo --user root systemd-run --user true"), &lp, true),
        c("Bash function body systemd-run", bash("function f { systemd-run --user true; }; f"), &lp, true),
        c("Bash coproc systemd-run", bash("coproc systemd-run --user true"), &lp, true),
        c("Bash watch systemd-run", bash("watch -n1 systemd-run --user true"), &lp, true),
        c("Bash strace systemd-run", bash("strace -f -o /dev/null systemd-run --user true"), &lp, true),
        c("Bash ssh host systemd-run", bash("ssh localhost systemd-run --user true"), &lp, true),
        c("Bash systemd-run after arithmetic", bash("(( y = 1 << 2 ))\nsystemd-run --user true"), &lp, true),
        c("Bash systemd-run in arithmetic", bash("echo $(( $(systemd-run --user true) + 1 ))"), &lp, true),
        c("Bash systemd-run after a comment with an apostrophe", bash("ls # don't\nsystemd-run --user true"), &lp, true),
        c("Bash comment names systemd-run after a ;", bash("echo hi # ; systemd-run --user x"), &lp, false),
        c("Bash seven nested substitutions", bash("echo $(echo $(echo $(echo $(echo $(echo $(echo $(echo hi)))))))"), &lp, false),
        c("Write a user unit file", write("/u/.config/systemd/user/x.service"), &lp, true),
        c("Bash cp into the user unit folder", bash("cp x.service ~/.config/systemd/user/"), &lp, true),
        c("land job starts a service", bash("systemd-run --user --unit x true"), &land, false),
        c("not a guarded session: systemd-run service", bash("systemd-run --user --unit x true"), &Env::new(), false),
    ]
}

/// (name, raw stdin, env, want deny) for hook(): payloads serde cannot read.
/// Python read NaN, Infinity and big numbers and judged the rm; an active
/// session now denies any non-empty payload it cannot read.
pub fn raw_cases() -> Vec<(String, String, Env, bool)> {
    let rm = |extra: &str| {
        format!(
            r#"{{"tool_name": "Bash", "tool_input": {{"command": "rm engine/goldens/a.png"}}, "t": {extra}}}"#
        )
    };
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let lp = agent();
    let c = |n: &str, p: String, e: &Env, d: bool| (n.to_string(), p, e.clone(), d);
    vec![
        c("payload with NaN", rm("NaN"), &lp, true),
        c("payload with Infinity", rm("Infinity"), &lp, true),
        c("payload with 1e400", rm("1e400"), &lp, true),
        c(
            "payload with a 400-digit integer",
            rm(&format!("1{}", "0".repeat(400))),
            &lp,
            true,
        ),
        c("payload nested 200 deep", rm(&deep), &lp, true),
        c("payload that is not JSON", "not json".into(), &lp, true),
        c(
            "payload that is a plain read, parsed",
            rm("1").replace("rm ", "cat "),
            &lp,
            false,
        ),
        c("empty payload", "  \n".into(), &lp, false),
        c(
            "not JSON outside a guarded session",
            "not json".into(),
            &Env::new(),
            false,
        ),
    ]
}

/// Why main.rs could route a guarded command around guarded_commands.rs:
/// a #[path] attribute, a module it needs missing, no plain forward of
/// guarded_commands::run right after the command is read, or an arm naming
/// a guarded command. Text checks only, against accidental drift: a
/// block-scoped module that shadows guarded_commands, or a command name
/// built without its literal, would pass.
pub fn main_rs_fault(main: &str) -> Option<String> {
    let path = regex::Regex::new(r"#\s*!?\s*\[\s*path\b").unwrap();
    if path.is_match(main) {
        return Some("main.rs has a #[path] attribute".into());
    }
    let mods = ["mod gates;", "mod guarded_commands;"];
    if let Some(m) = mods.iter().find(|m| !main.lines().any(|l| l.trim() == **m)) {
        return Some(format!("main.rs lacks {m}"));
    }
    let fwd = regex::Regex::new(
        r"let cmd = args\.remove\(0\);\s*(?://[^\n]*\n\s*)*if let Some\(res\) = guarded_commands::run\(&cmd, &mut args\) \{\s*return res;\s*\}",
    )
    .unwrap();
    if !fwd.is_match(main) {
        return Some("main.rs does not forward to guarded_commands::run first".into());
    }
    let arms: Vec<&str> = crate::guarded_commands::COMMANDS
        .iter()
        .copied()
        .filter(|c| main.contains(&format!("\"{c}\"")))
        .collect();
    (!arms.is_empty()).then(|| format!("main.rs names {}", arms.join(" ")))
}

fn git(dir: &Path, args: &[&str]) {
    let _ = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output();
}

/// Run the table; (report, failures).
pub fn selftest(root: &Path) -> (String, usize) {
    let root_s = root.to_string_lossy().replace('\\', "/");
    let mut out = String::new();
    let mut bad = 0;
    let mut line = |out: &mut String, name: &str, ok: bool, why: &str| {
        bad += usize::from(!ok);
        out.push_str(&format!(
            "{} {name}: {why}\n",
            if ok { "ok  " } else { "FAIL" }
        ));
    };
    let verdict = |why: &Option<String>| if why.is_some() { "DENY" } else { "allow" };
    for (name, payload, e, want) in cases(&root_s) {
        let why = decide(&payload, &e, root).unwrap_or(Some("malformed".into()));
        line(&mut out, &name, why.is_some() == want, verdict(&why));
    }
    for (name, input, e, want) in raw_cases() {
        let got = hook(&input, &e, root).unwrap_or(Some("malformed".into()));
        line(&mut out, &name, got.is_some() == want, verdict(&got));
    }
    let wt = format!(
        "{}/openbf-wt/obsr/",
        root_s.rsplit_once('/').map(|(a, _)| a).unwrap_or("")
    );
    // A declared card, in a fixture repo with the card committed.
    if let Ok(t) = tempfile::tempdir() {
        let cards = t.path().join(super::oracle_guard::CARDS);
        let _ = std::fs::create_dir_all(&cards);
        let _ = std::fs::write(
            cards.join("DCL.md"),
            "---\nid: DCL\ndeclares: sweep; oracle=guards\n---\n",
        );
        git(t.path(), &["init", "-q"]);
        git(t.path(), &["add", "-A"]);
        git(t.path(), &["commit", "-qm", "c"]);
        let e = with(agent(), "OPENBF_CARD", "DCL");
        for (name, p, want) in [
            (
                "declared oracle=guards frees gates.py",
                format!("{wt}scripts/gates.py"),
                false,
            ),
            (
                "declared oracle=guards frees the landing",
                format!("{wt}engine/xtask/src/private/land.rs"),
                false,
            ),
            (
                "...but not goldens",
                format!("{wt}engine/goldens/maps/a.png"),
                true,
            ),
        ] {
            let why = decide(&edit(&p), &e, t.path()).unwrap_or(Some("malformed".into()));
            line(&mut out, name, why.is_some() == want, verdict(&why));
        }
    }
    // Approvals live in gates.toml [approvals.<CARD>].
    if let Ok(t) = tempfile::tempdir() {
        let loopd = t.path().join("engine/artifacts/loop");
        let _ = std::fs::create_dir_all(&loopd);
        let _ = std::fs::write(
            loopd.join("gates.toml"),
            "[approvals.AAA]\nfidelity = \"recycled, x@m\"\noracle = \"baselines\"\n",
        );
        let b: BTreeSet<String> = ["baselines".to_string()].into();
        let ok = approved("AAA", "fidelity", t.path()) == "recycled, x@m"
            && approved("BBB", "fidelity", t.path()).is_empty()
            && card_declares_for(&with(agent(), "OPENBF_CARD", "AAA"), None, t.path())
                == (Some("AAA".into()), b)
            && card_declares_for(&with(agent(), "OPENBF_CARD", "BBB"), None, t.path())
                == (Some("BBB".into()), BTreeSet::new());
        line(
            &mut out,
            "approvals: read from gates.toml [approvals.<CARD>], per card",
            ok,
            "",
        );
        let _ = std::fs::write(
            loopd.join("gates.toml"),
            "[approvals.AAA]\noracle = \"baselines,guards\"\n",
        );
        let tp = t.path().to_string_lossy().replace('\\', "/");
        let d = |p: &str, c: &str| {
            decide(
                &edit(&format!("{tp}/{p}")),
                &with(agent(), "OPENBF_CARD", c),
                t.path(),
            )
            .unwrap_or(Some("malformed".into()))
        };
        let ok = d("scripts/gates.py", "AAA").is_none()
            && d("engine/artifacts/loop/gates.toml", "AAA").is_none()
            && d("engine/goldens/x.png", "AAA").is_some()
            && d("scripts/gates.py", "BBB").is_some();
        line(
            &mut out,
            "the HOOK honours an approval: the approved card edits gates.py / gates.toml, not goldens; another card is denied",
            ok,
            "",
        );
    }
    // Every file of the private export but its tests is guarded (private
    // trees only; the public export has no private folder).
    if let Ok(dir) = std::fs::read_dir(root.join("engine/xtask/src/private/export")) {
        let mut open: Vec<String> = Vec::new();
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = format!("engine/xtask/src/private/export/{name}");
            if !name.starts_with("tests") && super::oracle_guard::classify(&p) != Some("guards") {
                open.push(name);
            }
        }
        open.sort();
        let why = if open.is_empty() {
            String::new()
        } else {
            format!("unguarded: {}", open.join(" "))
        };
        line(
            &mut out,
            "every private export file but its tests is guarded",
            open.is_empty(),
            &why,
        );
    }
    // main.rs is open: it must forward to guarded_commands.rs first and keep
    // no arm of its own for a guarded command.
    if let Ok(main) = std::fs::read_to_string(root.join("engine/xtask/src/main.rs")) {
        // A Windows checkout may have CRLF line ends; the snippets below use LF.
        let main = main.replace("\r\n", "\n");
        let why = main_rs_fault(&main).unwrap_or_default();
        line(
            &mut out,
            "main.rs forwards the guarded commands and names none",
            why.is_empty(),
            &why,
        );
        let fwd = "if let Some(res) = guarded_commands::run(&cmd, &mut args) {\n        return res;\n    }";
        for (name, from, to) in [
            (
                "main.rs check: an ignored result fails",
                fwd,
                "if let Some(res) = guarded_commands::run(&cmd, &mut args) {}\n    if false {",
            ),
            (
                "main.rs check: a #[path] on a module fails",
                "mod gates;",
                "#[path = \"x.rs\"]\nmod gates;",
            ),
            (
                "main.rs check: a guarded arm fails",
                "match cmd.as_str() {",
                "match cmd.as_str() {\n        \"land\" => todo!(),",
            ),
        ] {
            let bad = main.contains(from) && main_rs_fault(&main.replacen(from, to, 1)).is_some();
            line(&mut out, name, bad, "");
        }
    }
    // Stale pins: a worktree git no longer has loses its pin, others keep theirs.
    if let Ok(t) = tempfile::tempdir() {
        let pins = t.path().join("openbf-hooks/pins");
        let _ = std::fs::create_dir_all(&pins);
        let _ = std::fs::create_dir_all(t.path().join("worktrees/live"));
        for p in ["main.sha256", "wt-live.sha256", "wt-gone.sha256"] {
            let _ = std::fs::write(pins.join(p), "0\n");
        }
        let gone = super::oracle_guard::prune_pins(t.path()).unwrap_or_default();
        let ok = gone == ["wt-gone.sha256"]
            && pins.join("main.sha256").is_file()
            && pins.join("wt-live.sha256").is_file();
        line(
            &mut out,
            "install prunes only the pins of removed worktrees",
            ok,
            &gone.join(" "),
        );
    }
    out.push_str(&format!(
        "selftest: {}\n",
        if bad == 0 { "all passed" } else { "FAILED" }
    ));
    (out, bad)
}
