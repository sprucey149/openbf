//! scripts/rebake.sh run for real with a stub cargo and a stub bake that
//! logs its arguments: which inputs reach which bake. The old Python cases
//! (scripts/tests/test_input_scan.py Rebake*, test_pc_inputs.py and
//! test_global_sound_cache.py ShellCompatibility and CmpBake) moved here.
#![cfg(unix)]

#[allow(dead_code)]
#[path = "../src/rebake/testing.rs"]
mod testing;

use std::collections::HashMap;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use testing::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Write an executable script.
fn exe(path: &Path, text: &str) -> PathBuf {
    write(path, text.as_bytes());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap()
}

/// The environment without any input a developer's shell may hold.
fn clean_env() -> HashMap<String, String> {
    const DROP: &[&str] = &[
        "PC",
        "PC1",
        "PC2",
        "XB1",
        "XB2",
        "BF2_CONSOLE_ISO",
        "BF2_XBOX_DISC",
        "CARGO_TARGET_DIR",
        "REBAKE_OUT",
        "BAKE",
        "OUT",
        "ROOT",
        "BAKE_LOG",
    ];
    std::env::vars()
        .filter(|(k, _)| !k.starts_with("OPENBF_") && !DROP.contains(&k.as_str()))
        .collect()
}

const LOG_BAKE: &str = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$BAKE_LOG\"\n";

/// A copy of rebake.sh in a fresh root with PS2 trees, a stub cargo and
/// a stub bake (the old RebakeCase).
struct Case {
    _t: Temp,
    root: PathBuf,
    log: PathBuf,
    env: HashMap<String, String>,
}

impl Case {
    fn new(root_name: &str) -> Self {
        let t = Temp::new("rebake_sh");
        let root = t.path().join(root_name);
        let script = std::fs::read(repo().join("scripts/rebake.sh")).unwrap();
        write(&root.join("scripts/rebake.sh"), &script);
        std::fs::create_dir_all(root.join("engine")).unwrap();
        exe(&root.join("target/release/bake"), LOG_BAKE);
        exe(&root.join("bin/cargo"), "#!/bin/sh\nexit 0\n");
        tree(&root.join("extracted/bf1/lvl/DATA/_LVL_PS2"), "bf1", "ps2");
        tree(&root.join("extracted/bf2/lvl/DATA/_LVL_PS2"), "bf2", "ps2");
        let log = root.join("calls.log");
        let mut env = clean_env();
        let path = format!(
            "{}:{}",
            root.join("bin").display(),
            env.get("PATH").cloned().unwrap_or_default()
        );
        for (k, v) in [
            ("PATH", path),
            (
                "CARGO_TARGET_DIR",
                root.join("target").display().to_string(),
            ),
            ("BAKE_LOG", log.display().to_string()),
            ("REBAKE_OUT", root.join("out").display().to_string()),
            ("OPENBF_BF1_MAPS", "BES/BES1".into()),
            ("OPENBF_BF2_MAPS", "MUS/MUS1".into()),
            ("OPENBF_XTASK_BIN", env!("CARGO_BIN_EXE_xtask").into()),
        ] {
            env.insert(k.into(), v);
        }
        Self {
            _t: t,
            root,
            log,
            env,
        }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn run(&self, args: &[&str], extra: &[(&str, &Path)]) -> Output {
        let _ = std::fs::remove_file(&self.log);
        let mut cmd = Command::new("bash");
        cmd.arg(self.at("scripts/rebake.sh"))
            .args(args)
            .env_clear()
            .envs(&self.env);
        for (k, v) in extra {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Run, require success; (stdout, stderr, bake calls).
    fn rebake(&self, args: &[&str], extra: &[(&str, &Path)]) -> (String, String, Vec<String>) {
        let out = self.run(args, extra);
        let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
        assert!(out.status.success(), "{stdout}{stderr}");
        (stdout, stderr, self.calls())
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A path as compared here: upper-cased where the filesystem ignores case,
/// since there a lookup returns the name it was asked for.
fn fold(s: &str) -> String {
    if cfg!(target_os = "linux") {
        s.to_string()
    } else {
        s.to_ascii_uppercase()
    }
}

fn starting<'a>(calls: &'a [String], word: &str) -> Vec<&'a String> {
    calls
        .iter()
        .filter(|l| l.starts_with(&format!("{word} ")))
        .collect()
}

fn chosen() -> (&'static str, &'static Path) {
    ("OPENBF_INPUTS_CHOSEN", Path::new("1"))
}

// RebakeWithheld

#[test]
fn a_left_out_map_is_not_baked_and_an_earlier_copy_goes() {
    let c = Case::new("");
    let stale = write(&c.at("out/bf1_bes2/manifest.ron"), b"");
    write(&c.at("out/bf1_bes1/manifest.ron"), b"");
    let maps = Path::new("BES/BES1 BES/BES2");
    let (_, _, calls) = c.rebake(
        &["maps"],
        &[
            ("OPENBF_BF1_MAPS", maps),
            ("OPENBF_BF1_WITHHELD", Path::new("BES/BES2")),
        ],
    );
    assert!(!stale.exists());
    let kept = format!(" {}", c.at("out/bf1_bes1").display());
    assert!(calls.iter().any(|l| l.contains(&kept)), "{calls:?}");
    assert!(!calls.iter().any(|l| l.to_lowercase().contains("bes2")));
}

#[test]
fn a_link_to_other_assets_keeps_its_maps() {
    let c = Case::new("");
    let stale = write(&c.at("other/bf1_bes2/manifest.ron"), b"");
    symlink(c.at("other"), c.at("link")).unwrap();
    let link = c.at("link");
    c.rebake(
        &["maps"],
        &[
            ("REBAKE_OUT", &link),
            ("OPENBF_BF1_WITHHELD", Path::new("BES/BES2")),
        ],
    );
    assert!(stale.exists());
}

// RebakeDlc

const STALE: [&str; 4] = [
    "side_bf2/dlc_heroes.ron",
    "classes/bf2_dlc.ron",
    "side_bf2/dlc_sounds/sounds.ron",
    "side_bf2/effects/dlc/effects.ron",
];

fn heroes(calls: &[String]) -> Vec<&String> {
    starting(calls, "dlc-heroes")
}

#[test]
fn the_scans_dlc_folder_is_baked_into_the_real_output_with_the_game_reference() {
    let c = Case::new("");
    let dlc = dlc_folder(&c.at("iso/renamed"), &HEROES, b"VBUF");
    let (_, _, calls) = c.rebake(&["dlc"], &[]);
    let found = heroes(&calls);
    assert_eq!(found.len(), 1, "{calls:?}");
    let words: Vec<&str> = found[0].split(' ').collect();
    let ingame = c.at("extracted/bf2/lvl/DATA/_LVL_PS2/INGAME.LVL");
    assert_eq!(
        words[2..],
        [
            ingame.to_str().unwrap(),
            real(&c.at("out")).to_str().unwrap()
        ]
    );
    assert!(dlc.is_dir());
}

#[test]
fn under_pack_the_environment_is_the_dlc_choice() {
    let c = Case::new("");
    dlc_folder(&c.at("iso/not-chosen"), &HEROES, b"VBUF");
    let picked = dlc_folder(&c.at("elsewhere"), &HEROES, b"_PS2");
    let (_, _, calls) = c.rebake(&["dlc"], &[chosen(), ("OPENBF_DLC_DIR", &picked)]);
    assert_eq!(heroes(&calls).len(), 1);
    let (_, _, calls) = c.rebake(&["dlc"], &[chosen()]);
    assert!(heroes(&calls).is_empty());
}

#[test]
fn a_pc_dlc_copy_arrives_as_a_second_source() {
    let c = Case::new("");
    let ps2 = dlc_folder(&c.at("a"), &HEROES, b"_PS2");
    let pc = dlc_folder(&c.at("b"), &HEROES, b"VBUF");
    let (_, _, calls) = c.rebake(
        &["dlc"],
        &[
            chosen(),
            ("OPENBF_DLC_DIR", &ps2),
            ("OPENBF_DLC_DONOR", &pc),
        ],
    );
    // The side, reference, output and donor LVL.
    assert_eq!(heroes(&calls)[0].split(' ').count(), 5, "{calls:?}");
}

#[test]
fn side_runs_dlc_after_clearing_what_it_stands_on() {
    let c = Case::new("");
    dlc_folder(&c.at("iso/a"), &HEROES, b"VBUF");
    let (_, _, calls) = c.rebake(&["side"], &[]);
    let first = calls
        .iter()
        .position(|l| l.starts_with("dlc-heroes "))
        .expect("heroes baked");
    let last = calls
        .iter()
        .rposition(|l| l.starts_with("soldier ") || l.starts_with("vehicle "))
        .unwrap();
    assert!(last < first);
}

#[test]
fn no_dlc_folder_takes_an_earlier_bakes_enabling_files_away() {
    let c = Case::new("");
    for group in ["dlc", "side"] {
        for name in STALE {
            write(&c.at(&format!("out/{name}")), b"an earlier bake");
        }
        let (_, _, calls) = c.rebake(&[group], &[]);
        assert!(heroes(&calls).is_empty());
        for name in STALE {
            assert!(!c.at(&format!("out/{name}")).exists(), "{group} {name}");
        }
    }
}

#[test]
fn other_groups_leave_the_heroes_alone() {
    let c = Case::new("");
    dlc_folder(&c.at("iso/a"), &HEROES, b"VBUF");
    for name in STALE {
        write(&c.at(&format!("out/{name}")), b"an earlier bake");
    }
    let (_, _, calls) = c.rebake(&["beep"], &[]);
    assert!(heroes(&calls).is_empty());
    assert!(c.at(&format!("out/{}", STALE[0])).exists());
}

#[test]
fn a_linked_output_is_refused_and_loses_nothing() {
    let c = Case::new("");
    symlink(c.at("shared"), c.at("linked")).unwrap();
    for name in STALE {
        write(&c.at(&format!("shared/{name}")), b"a shared bake");
    }
    let linked = c.at("linked");
    for folder in [false, true] {
        if folder {
            dlc_folder(&c.at("iso/a"), &HEROES, b"VBUF");
        }
        let out = c.run(&["dlc"], &[("REBAKE_OUT", &linked)]);
        assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("REBAKE_OUT"));
        for name in STALE {
            assert!(
                c.at(&format!("shared/{name}")).exists(),
                "{name}, folder={folder}"
            );
        }
    }
}

#[test]
fn a_dlc_folder_is_refused_over_a_link_before_any_group_runs() {
    let c = Case::new("");
    dlc_folder(&c.at("iso/a"), &HEROES, b"VBUF");
    symlink(c.at("shared"), c.at("linked")).unwrap();
    let kept = write(&c.at("shared/side_bf1/soldiers/kept.glb"), b"a shared bake");
    let out = c.run(&[], &[("REBAKE_OUT", &c.at("linked"))]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(!c.log.exists(), "no bake ran");
    assert!(kept.exists());
}

#[test]
fn side_over_a_link_without_a_folder_still_clears_the_heroes_it_deletes() {
    let c = Case::new("");
    symlink(c.at("shared"), c.at("linked")).unwrap();
    let stale = write(&c.at(&format!("shared/{}", STALE[0])), b"an earlier bake");
    c.rebake(&["side"], &[("REBAKE_OUT", &c.at("linked"))]);
    assert!(!stale.exists());
}

#[test]
fn a_link_above_the_output_is_not_the_outputs_own() {
    let c = Case::new("");
    dlc_folder(&c.at("iso/a"), &HEROES, b"VBUF");
    std::fs::create_dir_all(c.at("real/below")).unwrap();
    symlink(c.at("real"), c.at("above")).unwrap();
    let (_, _, calls) = c.rebake(&["dlc"], &[("REBAKE_OUT", &c.at("above/below"))]);
    let out = heroes(&calls)[0].split(' ').nth(3).unwrap().to_owned();
    assert_eq!(out, real(&c.at("real/below")).to_str().unwrap());
}

// Rebake

#[test]
fn no_donors_means_the_ps2_alone() {
    let c = Case::new("");
    let (_, _, calls) = c.rebake(&["maps", "side"], &[]);
    let maps = starting(&calls, "map");
    assert_eq!(maps.len(), 2);
    assert!(maps.iter().all(|l| l.split(' ').count() == 3), "{maps:?}");
    assert!(!calls.iter().any(|l| l.contains("xbox")));
}

#[test]
fn xbox_trees_reach_every_map_and_side_bake() {
    let c = Case::new("");
    let (x1, x2) = (
        c.at("extracted/xbox/bf1/Data/_LVL_XBOX"),
        c.at("extracted/xbox/bf2/Data/_LVL_XBOX"),
    );
    donors(&x1);
    donors(&x2);
    let (_, _, calls) = c.rebake(
        &["maps", "side", "tat1", "tat2"],
        &[("XB1", &x1), ("XB2", &x2)],
    );
    let ends = |kind: &str, tail: String| {
        starting(&calls, kind)
            .iter()
            .any(|l| fold(l).ends_with(&fold(&tail)))
    };
    assert!(ends("map", format!("{}/bes/bes1.lvl", x1.display())));
    assert!(ends("map", format!("{}/mus/mus1.lvl", x2.display())));
    for kind in ["soldier", "weapon", "vehicle"] {
        for root in [&x1, &x2] {
            for side in ["all", "imp", "rep", "cis"] {
                assert!(
                    ends(kind, format!("{}/side/{side}.lvl", root.display())),
                    "{kind} {root:?} {side}"
                );
            }
        }
    }
}

#[test]
fn pc_and_xbox_join_into_one_argument_pc_first() {
    let c = Case::new("");
    let x2 = c.at("extracted/xbox/bf2/Data/_LVL_XBOX");
    donors(&x2);
    let pc = tree(&c.at("pc/GameData/Data/_LVL_PC"), "bf2", "pc");
    donors(&pc);
    let (_, _, calls) = c.rebake(&["maps", "side"], &[("PC2", &pc), ("XB2", &x2)]);
    let ends = |kind: &str, tail: String| starting(&calls, kind).iter().any(|l| l.ends_with(&tail));
    assert!(ends(
        "map",
        format!(
            "{0}/mus/mus1.lvl,{1}/mus/mus1.lvl",
            pc.display(),
            x2.display()
        )
    ));
    for side in ["all", "imp", "rep", "cis"] {
        let tail = format!(
            "{0}/side/{side}.lvl,{1}/side/{side}.lvl",
            pc.display(),
            x2.display()
        );
        assert!(ends("soldier", tail), "{side}");
    }
}

#[test]
fn run_by_hand_it_scans_iso_by_content() {
    let c = Case::new("");
    let pc = pc_install(&c.at("iso/anything"), "bf2");
    donors(&pc);
    let disc = iso_image(&c.at("iso/not-the-usual-name.iso"), "bf2", "PLAYSTATION");
    let (_, stderr, calls) = c.rebake(&["maps", "common"], &[]);
    assert!(stderr.contains("Inputs (recognized by content)"));
    let tail = format!("{}/mus/mus1.lvl", pc.display());
    assert!(
        starting(&calls, "map").iter().any(|l| l.ends_with(&tail)),
        "{calls:?}"
    );
    assert!(starting(&calls, "shell")[0].contains(disc.to_str().unwrap()));
}

#[test]
fn under_pack_it_does_not_scan() {
    let c = Case::new("");
    pc_install(&c.at("iso/anything"), "bf2");
    let (_, stderr, calls) = c.rebake(&["maps"], &[chosen()]);
    assert!(!stderr.contains("Inputs (recognized by content)"));
    assert!(starting(&calls, "map")
        .iter()
        .all(|l| l.split(' ').count() == 3));
}

#[test]
fn xbox_icons_come_from_the_chosen_disc_or_a_hand_run_tree() {
    let c = Case::new("");
    let icons = |calls: &[String]| -> Vec<String> {
        starting(calls, "xbox-icons")
            .iter()
            .map(|l| l.split(' ').nth(1).unwrap().to_owned())
            .collect()
    };
    write(
        &c.at("extracted/bf2/lvl/DATA/_LVL_PS2/MOVIES/SHELL.MVS"),
        b"",
    );
    let picked = c.at("extracted/xbox/bf2/Data/_LVL_XBOX");
    write(&picked.join("common.lvl"), b"");
    let (_, _, calls) = c.rebake(&["common"], &[("XB2", &picked)]);
    assert_eq!(
        icons(&calls),
        [picked.join("common.lvl").display().to_string()]
    );
    let (_, _, calls) = c.rebake(&["common"], &[]);
    assert!(icons(&calls).is_empty());
    // A leftover extraction is read by hand, never under a scan that did not choose it.
    let leftover = write(&c.at("extracted/xbox_bf2/common.lvl"), b"");
    let (_, _, calls) = c.rebake(&["common"], &[]);
    assert_eq!(icons(&calls), [leftover.display().to_string()]);
    let (_, _, calls) = c.rebake(&["common"], &[chosen()]);
    assert!(icons(&calls).is_empty());
}

#[test]
fn a_named_pc_folder_stops_the_scan_from_adding_another() {
    let c = Case::new("");
    let first = tree(&c.at("named/GameData/Data/_LVL_PC"), "bf2", "pc");
    donors(&first);
    let other = pc_install(&c.at("iso/other"), "bf2");
    donors(&other);
    let (_, _, calls) = c.rebake(&["maps"], &[("PC2", &first)]);
    let tail = format!("{}/mus/mus1.lvl", first.display());
    assert!(calls.iter().any(|l| l.ends_with(&tail)));
    assert!(!calls.iter().any(|l| l.contains(other.to_str().unwrap())));
}

// ReviewFindingsRebake: which install and disc rebake.sh reads when the
// scan chose none.

fn default_install(c: &Case, machine: u16) -> PathBuf {
    let install = c.at("PC_swbf2_exe/Star Wars Battlefront II Classic");
    let lvl = tree(&install.join("GameData/data/_lvl_pc"), "bf2", "pc");
    donors(&lvl);
    windows_program(&install.join("Launcher.exe"), machine);
    lvl
}

#[test]
fn an_install_the_scan_refused_is_not_read() {
    let c = Case::new("");
    let lvl = default_install(&c, 0x8664);
    let (_, stderr, calls) = c.rebake(&["maps"], &[]);
    assert!(stderr.contains("refused"), "{stderr}");
    assert!(
        !calls.iter().any(|l| l.contains(lvl.to_str().unwrap())),
        "{calls:?}"
    );
}

#[test]
fn under_pack_only_the_chosen_inputs_are_read() {
    let c = Case::new("");
    let lvl = default_install(&c, 0x14c);
    let (_, _, calls) = c.rebake(&["maps", "side"], &[chosen()]);
    assert!(
        !calls.iter().any(|l| l.contains(lvl.to_str().unwrap())),
        "{calls:?}"
    );
}

#[test]
fn the_default_install_is_still_found_by_the_scan() {
    let c = Case::new("");
    let lvl = default_install(&c, 0x14c);
    let (_, _, calls) = c.rebake(&["maps"], &[]);
    let tail = format!("{}/mus/mus1.lvl", lvl.display());
    assert!(calls.iter().any(|l| l.ends_with(&tail)), "{calls:?}");
}

#[test]
fn pc_bf1_primary_reaches_the_real_bake_recipe() {
    let c = Case::new("");
    let install = c.at("PC_swbf1_exe/Classic");
    let lvl = tree(&install.join("GameData/Data/_LVL_PC"), "bf1", "pc");
    windows_program(&install.join("Battlefront.exe"), 0x14c);
    donors(&lvl);
    std::fs::remove_dir_all(c.at("extracted/bf1")).unwrap();
    let (_, _, calls) = c.rebake(&["maps"], &[chosen(), ("OPENBF_BF1_TREE", &lvl)]);
    let bf1: Vec<&String> = starting(&calls, "map")
        .into_iter()
        .filter(|l| l.to_uppercase().contains("BES1"))
        .collect();
    assert_eq!(bf1.len(), 1);
    assert!(bf1[0].contains(lvl.to_str().unwrap()));
    assert!(!bf1[0].contains("_LVL_PS2/BES"));
}

#[test]
fn first_person_weapons_take_their_sides_donors() {
    let c = Case::new("");
    let lvl = default_install(&c, 0x14c);
    let x1 = c.at("extracted/xbox/bf1/Data/_LVL_XBOX");
    donors(&x1);
    let (_, _, calls) = c.rebake(&["side"], &[("XB1", &x1)]);
    let first: Vec<&String> = starting(&calls, "weapon")
        .into_iter()
        .filter(|l| l.contains("_1st_weap_inf_") && l.contains("/SIDE/"))
        .collect();
    assert_eq!(first.len(), 8, "{calls:?}");
    for (game, root) in [("bf1", &x1), ("bf2", &lvl)] {
        for side in ["all", "imp", "rep", "cis"] {
            let tail = format!("{}/side/{side}.lvl", root.display());
            let ok = first.iter().any(|l| {
                l.contains(&format!(" {side}_1st_weap"))
                    && l.contains(&format!("/{game}/"))
                    && l.ends_with(&tail)
            });
            assert!(ok, "{game} {side} {first:?}");
        }
    }
}

#[test]
fn every_donor_variable_is_one_the_script_sets() {
    let script = std::fs::read_to_string(repo().join("scripts/rebake.sh")).unwrap();
    assert!(!script.contains("PCSIDE_"));
}

#[test]
fn no_shell_movie_stops_with_a_message() {
    let c = Case::new("");
    let out = c.run(&["common"], &[]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("SHELL.MVS"));
    assert!(starting(&c.calls(), "shell").is_empty());
}

// RebakeOnAnyMachine: a checkout in a folder with spaces.

const SPACES: &str = "a checkout (with spaces)";

#[test]
fn a_folder_with_spaces_keeps_each_sound_folder_one_argument() {
    let c = Case::new(SPACES);
    for name in ["tat1", "bf2_mus1"] {
        std::fs::create_dir_all(c.at(&format!("out/{name}/sounds"))).unwrap();
    }
    exe(
        &c.at("target/release/bake"),
        "#!/bin/sh\nif [ \"$1\" = sound-names ]; then for a; do printf '%s\\n' \"$a\"; done > \"$BAKE_LOG.args\"; fi\n",
    );
    c.rebake(&["sounds"], &[]);
    let args = std::fs::read_to_string(format!("{}.args", c.log.display())).unwrap();
    let out = c.at("out");
    let got: Vec<&str> = args.lines().skip(3).collect();
    assert_eq!(
        got,
        [
            out.join("bf2_mus1").to_str().unwrap(),
            out.join("tat1").to_str().unwrap()
        ]
    );
}

#[test]
fn a_tree_with_lowercase_names_reaches_the_first_person_bake() {
    let c = Case::new(SPACES);
    let lower = c.at("lowercase");
    for name in ["core.lvl", "fpm/all/alltroop.lvl", "common/eng/common.lvl"] {
        write(&lower.join(name), b"");
    }
    let (stdout, _, calls) = c.rebake(&["side"], &[("OPENBF_BF1_TREE", &lower)]);
    let fpm = starting(&calls, "fpm");
    assert!(
        fold(fpm[0]).contains(&fold(lower.join("fpm/all/alltroop.lvl").to_str().unwrap())),
        "{fpm:?}"
    );
    assert!(stdout.contains(&format!("Gameplay data: BF1={} BF2=PS2", lower.display())));
}

#[test]
fn every_lvl_of_a_lowercase_tree_reaches_the_bake() {
    // The bake opens the path it is given, and on Linux FPM/ is not fpm/.
    let c = Case::new(SPACES);
    let (bf1, bf2) = (c.at("lower1"), c.at("lower2"));
    let mut names: Vec<String> = [
        "core.lvl",
        "ingame.lvl",
        "shell.lvl",
        "common/eng/common.lvl",
        "fpm/all/alltroop.lvl",
        "tat/tat1.lvl",
    ]
    .map(String::from)
    .to_vec();
    for side in [
        "all", "imp", "rep", "cis", "gun", "des", "ewk", "gam", "geo", "tur", "wok", "gar", "snw",
        "jed",
    ] {
        names.push(format!("side/{side}.lvl"));
    }
    for root in [&bf1, &bf2] {
        for name in &names {
            write(&root.join(name), b"");
        }
    }
    exe(
        &c.at("target/release/bake"),
        r#"#!/bin/sh
for arg in "$@"; do
  old_ifs=$IFS; IFS=,
  for one in $arg; do
    case "$one" in
      *.lvl|*.LVL) [ -e "$one" ] || printf '%s\n' "$one" >> "$BAKE_LOG.missing" ;;
    esac
  done
  IFS=$old_ifs
done
for one in "$BF1_ANIMS" "$BF2_ANIMS"; do
  [ -z "$one" ] || [ -e "$one" ] || printf '%s\n' "$one" >> "$BAKE_LOG.missing"
done
printf '%s\n' "$*" >> "$BAKE_LOG"
"#,
    );
    let (_, _, calls) = c.rebake(
        &["side"],
        &[("OPENBF_BF1_TREE", &bf1), ("OPENBF_BF2_TREE", &bf2)],
    );
    assert!(!starting(&calls, "soldier").is_empty(), "{calls:?}");
    assert!(!starting(&calls, "fpm").is_empty(), "{calls:?}");
    let missing =
        std::fs::read_to_string(format!("{}.missing", c.log.display())).unwrap_or_default();
    assert_eq!(missing, "");
}

#[test]
fn the_summary_names_the_donors_it_read() {
    let c = Case::new(SPACES);
    let xbox = c.at("xbox");
    std::fs::create_dir_all(&xbox).unwrap();
    let (stdout, _, _) = c.rebake(&["tat1"], &[chosen(), ("XB2", &xbox)]);
    assert!(stdout.contains(&format!("Xbox BF2={}", xbox.display())));
    assert!(!stdout.contains("PS2-only"));
}

#[test]
fn nothing_in_it_needs_a_newer_bash_or_gnu_tools() {
    // macOS ships bash 3.2 and BSD tools. Bash before 4.4 calls an empty
    // array unbound under set -u.
    let script = std::fs::read_to_string(repo().join("scripts/rebake.sh")).unwrap();
    let guarded = regex::Regex::new(r#"\$\{(\w+)\[@\]\+"\$\{(\w+)\[@\]\}"\}"#).unwrap();
    let bare = regex::Regex::new(r#""\$\{\w+\[@\]\}""#).unwrap();
    // A line right after an `if [ ${#X[@]} -gt 0 ]` test is guarded too.
    let lines: Vec<&str> = script.lines().collect();
    let unguarded: Vec<&str> = (0..lines.len())
        .filter(|&i| bare.is_match(&guarded.replace_all(lines[i], "")))
        .filter(|&i| i == 0 || !lines[i - 1].contains("[@]} -gt 0 ]"))
        .map(|i| lines[i])
        .collect();
    assert!(unguarded.is_empty(), "{unguarded:?}");
    assert!(!regex::Regex::new(r"\$\{#(?:SEL|FONT_DONORS)\[@\]\}")
        .unwrap()
        .is_match(&script));
    for needs_more in [
        "mapfile",
        "readarray",
        "declare -A",
        "xargs -r",
        "readlink -f",
        "sed -i",
        "sha256sum",
        "paste -sd,)",
    ] {
        assert!(!script.contains(needs_more), "{needs_more}");
    }
    assert!(!regex::Regex::new(r"\$\{\w+(,,|\^\^)\}")
        .unwrap()
        .is_match(&script));
    assert!(!script.contains("python"), "no Python step left");
}

// test_pc_inputs.py: the shell and HUD come from the selected BF2 copy.

#[test]
fn rebake_uses_the_selected_bf2_shell_sound_on_a_warm_tree() {
    let t = Temp::new("shell_sound");
    let root = t.path();
    write(
        &root.join("scripts/rebake.sh"),
        &std::fs::read(repo().join("scripts/rebake.sh")).unwrap(),
    );
    std::fs::create_dir_all(root.join("engine")).unwrap();
    let console = root.join("extracted/bf2/lvl/DATA/_LVL_PS2");
    let warm = write(
        &root.join("extracted/bf2/sound/DATA/_LVL_PS2/SOUND/SHELL.LVL"),
        b"",
    );
    let (pc, xbox) = (root.join("PC BF2"), root.join("Xbox BF2"));
    for primary in [&console, &pc, &xbox] {
        for file in [
            "MOVIES/SHELL.MVS",
            "SOUND/SHELL.LVL",
            "SHELL.LVL",
            "CORE.LVL",
        ] {
            write(&primary.join(file), b"");
        }
    }
    let target = root.join("engine/target");
    exe(
        &root.join("bin/cargo"),
        "#!/bin/sh\n[ \"$*\" = \"build -p bake --release\" ]\n",
    );
    exe(
        &target.join("release/bake"),
        "#!/bin/sh\nif [ \"$1\" = shell ]; then printf '%s\\000' \"$@\" >> \"$BAKE_LOG\"; fi\n",
    );
    let log = root.join("shell-argv");
    let path = format!(
        "{}:{}",
        root.join("bin").display(),
        std::env::var("PATH").unwrap()
    );
    for (selected, sound) in [
        (None, warm.clone()),
        (Some(&pc), pc.join("SOUND/SHELL.LVL")),
        (Some(&xbox), xbox.join("SOUND/SHELL.LVL")),
    ] {
        let _ = std::fs::remove_file(&log);
        let mut cmd = Command::new("bash");
        cmd.arg(root.join("scripts/rebake.sh"))
            .arg("common")
            .env_clear()
            .env("PATH", &path)
            .env("CARGO_TARGET_DIR", &target)
            .env("BAKE_LOG", &log)
            .env("REBAKE_OUT", root.join("out"))
            .env("OPENBF_INPUTS_CHOSEN", "1")
            .env("OPENBF_XTASK_BIN", env!("CARGO_BIN_EXE_xtask"));
        if let Some(tree) = selected {
            cmd.env("OPENBF_BF2_TREE", tree);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        let primary = selected.unwrap_or(&console);
        let argv = text(&std::fs::read(&log).unwrap());
        let got: Vec<&str> = argv.split('\0').filter(|s| !s.is_empty()).collect();
        let want = [
            "shell".to_owned(),
            primary.join("SHELL.LVL").display().to_string(),
            primary.join("MOVIES/SHELL.MVS").display().to_string(),
            sound.display().to_string(),
            primary.join("CORE.LVL").display().to_string(),
            root.join("out/common_bf2").display().to_string(),
        ];
        assert_eq!(got, want);
    }
}

#[test]
fn rebake_keeps_console_ui_primary_with_a_selected_pc_art_donor() {
    let c = Case::new("");
    let console = c.at("extracted/bf2/lvl/DATA/_LVL_PS2");
    write(&console.join("MOVIES/SHELL.MVS"), b"");
    let pc = tree(&c.at("pc/GameData/Data/_LVL_PC"), "bf2", "pc");
    for dir in ["fonts", "hud", "locl"] {
        write(
            &c.at(&format!("out/common_bf2/{dir}/old-pc-art.txt")),
            b"stale PC UI",
        );
    }
    let pc_arg = pc.to_str().unwrap();
    let (_, _, calls) = c.rebake(&["--pc2", pc_arg, "common", "load"], &[]);
    for dir in ["fonts", "hud", "locl"] {
        assert!(!c
            .at(&format!("out/common_bf2/{dir}/old-pc-art.txt"))
            .exists());
    }
    let shared: Vec<&String> = calls.iter().filter(|l| l.contains("common_bf2")).collect();
    assert!(shared.len() >= 6, "{shared:?}");
    // pc-spec-cube (added after the Python test) reads only the PC CORE.
    let ui: Vec<&&String> = shared
        .iter()
        .filter(|l| !l.starts_with("pc-spec-cube "))
        .collect();
    assert!(
        ui.iter().all(|l| l.contains(console.to_str().unwrap())),
        "{shared:?}"
    );
    let donor: Vec<&&&String> = ui.iter().filter(|l| l.contains(pc_arg)).collect();
    let words: Vec<&str> = donor.iter().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(words, ["fonts", "ui-art"]);
    let core = pc.join("CORE.LVL");
    assert!(
        donor.iter().all(|l| l.ends_with(core.to_str().unwrap())),
        "{donor:?}"
    );

    let (_, _, calls) = c.rebake(
        &["common", "load"],
        &[chosen(), ("OPENBF_BF2_TREE", &console)],
    );
    let shared: Vec<&String> = calls.iter().filter(|l| l.contains("common_bf2")).collect();
    assert!(shared.len() >= 6);
    assert!(shared
        .iter()
        .filter(|l| !l.starts_with("pc-spec-cube "))
        .all(|l| l.contains(console.to_str().unwrap()) && !l.contains(pc_arg)));
    assert!(!shared.iter().any(|l| l.contains(pc_arg)));

    std::fs::remove_dir_all(c.at("extracted")).unwrap();
    let out = c.run(&["--pc2", pc_arg, "common", "load"], &[]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("add a PS2 BF2 disc"),
        "{}",
        text(&out.stderr)
    );
    assert!(!c.log.exists());
}

// test_global_sound_cache.py ShellCompatibility: scratch_bake.sh runs the
// global-sound step on the roots rebake.sh selects, with a bake binary in
// a folder with spaces.

#[test]
fn scratch_runner_uses_selected_legacy_roots_and_binary_with_spaces() {
    let t = Temp::new("global sound");
    let sandbox = t.path().join("sandbox");
    std::fs::create_dir_all(&sandbox).unwrap();
    symlink(repo().join("scripts"), sandbox.join("scripts")).unwrap();
    symlink(repo().join("engine"), sandbox.join("engine")).unwrap();
    for (game, names) in [
        ("bf1", &["CW", "GCW", "NAB"][..]),
        ("bf2", &["GLOBAL", "NAB"][..]),
    ] {
        for (location, content) in [("lvl", "primary"), ("sound", "legacy")] {
            for name in names {
                let path = format!("extracted/{game}/{location}/DATA/_LVL_PS2/SOUND/{name}.LVL");
                write(&sandbox.join(path), content.as_bytes());
            }
        }
    }
    let bake = exe(
        &t.path().join("fake bake"),
        "#!/bin/sh\nif [ \"$1\" = format-versions ]; then echo '{\"groups\":{\"global-sound\":1}}'; exit 0; fi\n\
         mkdir -p \"$3\"; IFS=,; for p in $2 $4; do cat \"$p\"; echo; done > \"$3/global.ron\"\n",
    );
    exe(&t.path().join("bin/ffmpeg"), "#!/bin/sh\nexit 0\n");
    let output = t.path().join("output");
    let mut env = clean_env();
    let path = format!(
        "{}:{}",
        t.path().join("bin").display(),
        env.get("PATH").cloned().unwrap_or_default()
    );
    env.insert("PATH".into(), path);
    for (k, v) in [
        ("ROOT", &sandbox),
        ("OUT", &output),
        ("BAKE", &bake),
        ("OPENBF_BAKE_BIN", &bake),
    ] {
        env.insert(k.into(), v.display().to_string());
    }
    env.insert("OPENBF_INPUTS_CHOSEN".into(), "1".into());
    env.insert(
        "OPENBF_XTASK_BIN".into(),
        env!("CARGO_BIN_EXE_xtask").into(),
    );
    let run = |env: &HashMap<String, String>| -> Vec<String> {
        let out = Command::new("bash")
            .arg(repo().join("scripts/scratch_bake.sh"))
            .arg("global-sound")
            .env_clear()
            .envs(env)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        ["bf1", "bf2"]
            .map(|g| {
                std::fs::read_to_string(output.join(format!("audio/global_{g}/global.ron")))
                    .unwrap()
            })
            .to_vec()
    };
    assert_eq!(run(&env), ["legacy\n".repeat(3), "legacy\n".repeat(2)]);
    env.insert("OPENBF_IMAGE_BF1".into(), "1".into());
    env.insert("OPENBF_IMAGE_BF2".into(), "1".into());
    assert_eq!(run(&env), ["primary\n".repeat(3), "primary\n".repeat(2)]);
    let legacy = sandbox.join("extracted/bf1/sound/DATA/_LVL_PS2");
    env.insert("OPENBF_BF1_TREE".into(), legacy.display().to_string());
    assert_eq!(run(&env)[0], "legacy\n".repeat(3));
    let mut stack = vec![output.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            assert_ne!(
                path.extension().and_then(|e| e.to_str()),
                Some("json"),
                "{path:?}"
            );
            if path.is_dir() && !path.is_symlink() {
                stack.push(path);
            }
        }
    }
}

// CmpBake: scripts/cmp_bake.sh.

#[test]
fn a_map_that_lost_its_foliage_fails_though_no_shared_file_differs() {
    let t = Temp::new("cmp_bake");
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    for side in [&a, &b] {
        write(&side.join("m/manifest.ron"), b"same");
    }
    write(&b.join("m/foliage.bin"), b"placed");
    let fake = exe(&t.path().join("bake"), "#!/bin/sh\nexit 0\n");
    let cmp = || {
        Command::new("bash")
            .arg(repo().join("scripts/cmp_bake.sh"))
            .args([&a, &b])
            .env("BAKE", &fake)
            .output()
            .unwrap()
    };
    let out = cmp();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(text(&out.stdout).contains("FOLIAGE_LOST m"));
    write(&a.join("m/foliage.bin"), b"placed");
    assert_eq!(cmp().status.code(), Some(0));
    // Two trees that agree still fail when the PS2's counts say otherwise.
    exe(&fake, "#!/bin/sh\nexit 1\n");
    assert_eq!(cmp().status.code(), Some(1));
}

#[test]
fn a_pc_bf1_without_ps2_bf1_data_is_refused() {
    let c = Case::new("");
    let lvl = tree(&c.at("pc1/GameData/Data/_LVL_PC"), "bf1", "pc");
    std::fs::remove_dir_all(c.at("extracted/bf1")).unwrap();
    let out = c.run(&["maps"], &[("PC1", &lvl)]);
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("needs verified BF1 PS2"), "{}", text(&out.stderr));
    assert!(c.calls().is_empty(), "{:?}", c.calls());
}

#[test]
fn a_hand_run_forgets_only_the_keys_of_its_groups() {
    let c = Case::new("");
    let keys = c.at("out.groups");
    for group in ["maps", "side", "dlc", "common"] {
        write(&keys.join(format!("{group}.json")), b"{}");
    }
    c.rebake(&["maps"], &[]);
    let left = |g: &str| keys.join(format!("{g}.json")).exists();
    assert!(!left("maps"));
    assert!(left("side") && left("dlc") && left("common"));
    c.rebake(&["side"], &[]);
    assert!(!left("side") && !left("dlc") && left("common"));
}

#[test]
fn without_a_named_binary_it_builds_xtask_locked_under_a_relative_target() {
    let mut c = Case::new("");
    let cargo_log = c.at("cargo.log");
    exe(
        &c.at("bin/cargo"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$CARGO_LOG\"\nmkdir -p \"$CARGO_TARGET_DIR/release\"\n\
         case \"$*\" in *xtask*) cp \"$REAL_XTASK\" \"$CARGO_TARGET_DIR/release/xtask\" ;;\n\
         *) cp \"$STUB_BAKE\" \"$CARGO_TARGET_DIR/release/bake\" ;; esac\n",
    );
    c.env.remove("OPENBF_XTASK_BIN");
    c.env.insert("CARGO_TARGET_DIR".into(), "tgt".into());
    c.env.insert("CARGO_LOG".into(), cargo_log.display().to_string());
    c.env.insert("REAL_XTASK".into(), env!("CARGO_BIN_EXE_xtask").into());
    let stub = c.at("target/release/bake").display().to_string();
    c.env.insert("STUB_BAKE".into(), stub);
    // The bake runs from another folder, so its path is made whole too.
    let (_, _, calls) = c.rebake(&["maps"], &[]);
    assert!(!starting(&calls, "map").is_empty(), "{calls:?}");
    let args = std::fs::read_to_string(&cargo_log).unwrap();
    assert_eq!(args.lines().next(), Some("build --locked -p xtask --release"));
    assert!(c.at("engine/tgt/release/xtask").is_file());
}
