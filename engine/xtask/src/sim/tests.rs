//! Unit tests for fdiff, round_goldens, and one_player_gate
//! (ported from scripts/tests/test_fdiff.py and scripts/tests/test_round_goldens.py).

use super::fdiff::{run_with_writers, schema_for, ENCODING, GROUPS};
use super::one_player_gate::check_against;
use super::round_goldens::{
    check_one, first_moved, goldens, judge, make_space_inputs, missing_text, parse_ground,
    parse_pins_toml, parse_space, Golden, PinEntry, RunConfig, RunSample, SPACE_CHECKPOINTS,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---- fdiff tests (all 14 cases from test_fdiff.py) ----

fn base_rows() -> BTreeMap<&'static str, Vec<i128>> {
    BTreeMap::from([
        ("units", vec![1, 25041, 7, 208, -16, 0, 400, 0, 1]),
        ("rng", vec![42]),
        ("score", vec![250, 0, 0, 250, 0, 0]),
        ("posts", vec![1, 0, 0, 255, 0, 0]),
        (
            "timers",
            vec![
                1,
                4294967295,
                255,
                255,
                0,
                0,
                0,
                1,
                25041,
                7,
                18446744073709551615,
            ],
        ),
    ])
}

fn encode_group(group: &str, values: &[i128]) -> String {
    let widths: &[i32] = match group {
        "units" => &[4, 4, 4, -4, -4, -4, -4, 1, 1],
        "rng" => &[4],
        "score" => &[4, 8, 8, 4, 8, 8],
        "posts" => &[4, 4, 1, 1, -4, -4],
        "timers" => &[8, 4, 1, 1, -4, -4, -4, 4, 4, 4, 8],
        _ => &[],
    };
    let mut h: u64 = 14695981039346656037;
    for (&v, &w) in values.iter().zip(widths.iter()) {
        let buf: [u8; 8];
        let slice = match w {
            1 => {
                buf = [v as u8, 0, 0, 0, 0, 0, 0, 0];
                &buf[..1]
            }
            4 => {
                let b = (v as u32).to_le_bytes();
                buf = [b[0], b[1], b[2], b[3], 0, 0, 0, 0];
                &buf[..4]
            }
            -4 => {
                let b = (v as i32).to_le_bytes();
                buf = [b[0], b[1], b[2], b[3], 0, 0, 0, 0];
                &buf[..4]
            }
            8 => {
                buf = (v as u64).to_le_bytes();
                &buf[..8]
            }
            _ => &[],
        };
        for &byte in slice {
            h = (h ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }
    format!("{h:016x}")
}

fn make_trace(
    rows: Option<Vec<BTreeMap<&'static str, Vec<i128>>>>,
    full: bool,
    quantum: &str,
    unavailable: &[&str],
) -> String {
    let rows = rows.unwrap_or_else(|| (0..4).map(|_| base_rows()).collect());
    let mut head = vec![
        "# openbf-trace 1".to_owned(),
        "# map fixture".into(),
        "# seed 42".into(),
        "# tick_hz 30".into(),
        format!("# quanta position={quantum} health=0.25 capture=0.00390625 timer=0.0009765625"),
        format!("# encoding {ENCODING}"),
    ];
    for g in GROUPS {
        head.push(format!("# {g} {}", schema_for(g)));
    }
    head.push("# columns t units rng score posts timers".into());
    head.push(format!("# full {}", if full { "true" } else { "false" }));
    for (idx, row) in rows.iter().enumerate() {
        let tick = idx + 1;
        let hashes: Vec<String> = GROUPS
            .iter()
            .map(|&g| {
                if unavailable.contains(&g) {
                    "n/a".into()
                } else {
                    encode_group(g, &row[g])
                }
            })
            .collect();
        head.push(format!("{tick} {}", hashes.join(" ")));
        if full {
            for &g in &GROUPS {
                if !unavailable.contains(&g) {
                    let nums: Vec<String> = row[g].iter().map(ToString::to_string).collect();
                    head.push(format!("# full {tick} {g} {}", nums.join(" ")));
                }
            }
        }
    }
    head.join("\n") + "\n"
}

fn run_diff(a: &str, b: &str, extra: &[&str]) -> (i32, String) {
    let tmp = tempfile::tempdir().unwrap();
    let pa = tmp.path().join("a");
    let pb = tmp.path().join("b");
    std::fs::write(&pa, a).unwrap();
    std::fs::write(&pb, b).unwrap();
    let mut args = vec![
        pa.to_string_lossy().into_owned(),
        pb.to_string_lossy().into_owned(),
    ];
    args.extend(extra.iter().map(|s| (*s).to_owned()));
    let mut out = Vec::new();
    let mut err = Vec::new();
    let rc = run_with_writers(args, &mut out, &mut err);
    out.extend_from_slice(&err);
    (rc, String::from_utf8_lossy(&out).into_owned())
}

fn changed_trace(group: &'static str, index: usize, value: i128) -> String {
    let mut rows: Vec<_> = (0..4).map(|_| base_rows()).collect();
    rows[2].get_mut(group).unwrap()[index] = value;
    make_trace(Some(rows), true, "0.0625", &[])
}

#[test]
fn fdiff_known_divergence() {
    let (rc, out) = run_diff(
        &make_trace(None, true, "0.0625", &[]),
        &changed_trace("units", 3, 210),
        &[],
    );
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("tick 3, group units, unit 0x61d1, field x: A=13.0000 B=13.1250"));
    assert!(out.contains("previous matching tick 2"));
    assert!(out.contains("fdiff: matched 2 of 4 ticks first_divergence tick 3 group units field x"));
}

#[test]
fn fdiff_equal_compact_and_full() {
    for full in [true, false] {
        let t = make_trace(None, full, "0.0625", &[]);
        let (rc, out) = run_diff(&t, &t, &[]);
        assert_eq!(rc, 0, "{out}");
        assert!(out.contains("matched 4 of 4 ticks first_divergence none"));
    }
}

#[test]
fn fdiff_every_group_and_late_field() {
    let base = make_trace(None, true, "0.0625", &[]);
    for (group, idx, val, field) in [
        ("units", 6, 399, "health"),
        ("rng", 0, 43, "lcg"),
        ("score", 5, 1, "casualties"),
        ("posts", 5, 1, "neutral"),
        ("timers", 10, 300, "respawn_at_tick"),
        ("units", 2, 8, "gen"),
        ("units", 1, 25042, "id"),
    ] {
        let (rc, out) = run_diff(&base, &changed_trace(group, idx, val), &[]);
        assert_eq!(rc, 1, "{group}.{field}: {out}");
        assert!(
            out.contains(&format!("group {group} field {field}")),
            "{out}"
        );
    }
}

#[test]
fn fdiff_tolerance_boundary_and_qualification() {
    let a = make_trace(None, true, "0.0625", &[]);
    let b = changed_trace("units", 3, 210);
    for opt in ["x=0.125", "units.x=0.125"] {
        assert_eq!(run_diff(&a, &b, &["--tol", opt]).0, 0);
    }
    assert_eq!(run_diff(&a, &b, &["--tol", "x=0.124"]).0, 1);
    assert_eq!(run_diff(&a, &b, &["--tol", "health=100"]).0, 1);
}

#[test]
fn fdiff_groups_and_order() {
    let a = make_trace(None, true, "0.0625", &[]);
    let b = changed_trace("units", 3, 210);
    assert_eq!(run_diff(&a, &b, &["--groups", "rng"]).0, 0);
    let mut rows: Vec<_> = (0..4).map(|_| base_rows()).collect();
    rows[2].get_mut("units").unwrap()[3] += 2;
    rows[2].get_mut("rng").unwrap()[0] += 1;
    let (rc, out) = run_diff(
        &a,
        &make_trace(Some(rows), true, "0.0625", &[]),
        &["--groups", "rng,units"],
    );
    assert_eq!(rc, 1);
    assert!(out.contains("group units field x"));
}

#[test]
fn fdiff_header_mismatch() {
    let base = make_trace(None, true, "0.0625", &[]);
    for (old, new) in [
        ("# tick_hz 30", "# tick_hz 60"),
        ("# map fixture", "# map other"),
        ("# seed 42", "# seed 43"),
        ("# openbf-trace 1", "# openbf-trace 2"),
        ("x:i32", "x:i64"),
        ("position=0.0625", "position=0.125"),
    ] {
        assert_eq!(run_diff(&base, &base.replace(old, new), &[]).0, 2, "{new}");
    }
}

#[test]
fn fdiff_coarser_quantum() {
    let mut rows: Vec<_> = (0..4).map(|_| base_rows()).collect();
    for r in &mut rows {
        r.get_mut("units").unwrap()[3] = 104;
        r.get_mut("units").unwrap()[4] = -8;
    }
    let a = make_trace(None, true, "0.0625", &[]);
    let b = make_trace(Some(rows.clone()), true, "0.125", &[]);
    assert_eq!(run_diff(&a, &b, &["--coarser-quanta"]).0, 0);

    // Positive tie away from zero
    rows[0].get_mut("units").unwrap()[3] = 105;
    let mut arows: Vec<_> = (0..4).map(|_| base_rows()).collect();
    arows[0].get_mut("units").unwrap()[3] = 209;
    assert_eq!(
        run_diff(
            &make_trace(Some(arows.clone()), true, "0.0625", &[]),
            &make_trace(Some(rows.clone()), true, "0.125", &[]),
            &["--coarser-quanta"]
        )
        .0,
        0
    );

    // Negative tie away from zero
    arows[0].get_mut("units").unwrap()[4] = -17;
    rows[0].get_mut("units").unwrap()[4] = -9;
    assert_eq!(
        run_diff(
            &make_trace(Some(arows.clone()), true, "0.0625", &[]),
            &make_trace(Some(rows.clone()), true, "0.125", &[]),
            &["--coarser-quanta"]
        )
        .0,
        0
    );

    rows[0].get_mut("units").unwrap()[3] = 104;
    assert_eq!(
        run_diff(
            &make_trace(Some(arows), true, "0.0625", &[]),
            &make_trace(Some(rows), true, "0.125", &[]),
            &["--coarser-quanta"]
        )
        .0,
        1
    );
}

#[test]
fn fdiff_compact_hash_diagnostic_and_raw_requirement() {
    let compact = make_trace(None, false, "0.0625", &[]);
    let mut_compact = compact.replace(
        &encode_group("units", &base_rows()["units"]),
        "0123456789abcdef",
    );
    let (rc, out) = run_diff(&compact, &mut_compact, &[]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("field hash"));
    assert!(out.contains("--trace-full"));
    assert!(out.contains("previous matching tick none"));
    assert_eq!(run_diff(&compact, &compact, &["--tol", "x=1"]).0, 2);
}

#[test]
fn fdiff_unavailable_bad_inputs_and_tick_mismatch() {
    let full = make_trace(None, true, "0.0625", &[]);
    let no_rng = make_trace(None, true, "0.0625", &["rng"]);
    let (rc, out) = run_diff(&full, &no_rng, &[]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("skipped unavailable groups rng"));
    assert_eq!(run_diff(&full, &no_rng, &["--groups", "rng"]).0, 2);

    for bad in [
        String::new(),
        full.replace("# map fixture\n", ""),
        full.replace("# full 2 rng 42", "# full 2 rng 43"),
        full.replace("# full 3 rng 42\n", ""),
        full.replacen("3 ", "2 ", 1),
        full.replace("# full 2 units 1 ", "# full 2 units 2 "),
        full.replace("# full 2 rng 42", "# full 2 rng -1"),
        format!("{full}garbage\n"),
        full.replace("# seed 42", "# seed NaN"),
        full.replace("position=0.0625", "position=NaN"),
    ] {
        assert_eq!(run_diff(&full, &bad, &[]).0, 2);
    }

    for args in [
        vec!["--tol", "id=1"],
        vec!["--tol", "x=-1"],
        vec!["--tol", "x=NaN"],
        vec!["--tol", "x=Infinity"],
        vec!["--groups", "unit"],
        vec!["--groups", "rng,rng"],
        vec!["--tol", "x=1", "--tol", "x=2"],
    ] {
        assert_eq!(run_diff(&full, &full, &args).0, 2, "{args:?}");
    }

    let shifted = full
        .replace("\n3 ", "\n5 ")
        .replace("\n4 ", "\n6 ")
        .replace("# full 3 ", "# full 5 ")
        .replace("# full 4 ", "# full 6 ");
    for (a, b) in [(&full, &shifted), (&shifted, &full)] {
        let (rc, out) = run_diff(a, b, &[]);
        assert_eq!(rc, 1);
        assert!(out.contains("first_divergence tick 3 group trace field tick"));
    }

    let one = make_trace(Some(vec![base_rows()]), true, "0.0625", &[]);
    for (a, b) in [(&full, &one), (&one, &full)] {
        let (rc, out) = run_diff(a, b, &[]);
        assert_eq!(rc, 1);
        assert!(out.contains("group trace field tick"));
    }
}

// ---- round_goldens tests (all 7 cases from test_round_goldens.py) ----

fn mock_cfg() -> RunConfig {
    RunConfig {
        tree: PathBuf::from("/missing/tree"),
        target: PathBuf::from("/missing/target"),
        game: PathBuf::from("/missing/game"),
        rto: PathBuf::from("/missing/round_to_outcome"),
        space_assets: None,
        space_missions: None,
        ground_assets: PathBuf::from("/missing/assets"),
        ground_missions: PathBuf::from("/missing/missions"),
        bake: None,
        bless: false,
    }
}

fn pick_golden(kind: &str) -> Golden {
    goldens(&mock_cfg())
        .into_iter()
        .find(|g| g.kind == kind)
        .unwrap()
}

const GROUND_OUT: &str = concat!(
    "    setup tat1 combatants 16/16 tickets 250/250\n",
    "    checkpoint tat1 3000 00000000000000aa\n",
    "    checkpoint tat1 6000 00000000000000bb\n",
    "tat1       team 0 wins at tick 7406 (247 s)  tickets 4/1  alive 4/1  y 12..18  cps 6  stuck_max 180  hash 00000000000000cc\n",
    "sweep: finished 1/1  stuck_max median 180 (finished-only 180)  >10k 0 maps  sum 180\n",
);

#[test]
fn round_goldens_parsing_missing_verdicts_and_order() {
    let space_out: String = (1795..=9000)
        .map(|t| format!("state {t} {t:016x}\n"))
        .collect::<String>()
        + "trace: 9000 ticks -> x\n";
    let (got, _) = parse_space(&space_out);
    assert_eq!(got.len(), SPACE_CHECKPOINTS.len());
    assert_eq!(got["1800"], format!("{:016x}", 1800));

    let (ggot, result) = parse_ground(GROUND_OUT, "tat1");
    assert_eq!(ggot["3000"], "00000000000000aa");
    assert_eq!(ggot["6000"], "00000000000000bb");
    assert_eq!(ggot["end"], "00000000000000cc");
    assert_eq!(result, "team 0 wins at tick 7406");
    assert!(parse_ground(GROUND_OUT, "bf1_nab2").0.is_empty());

    let cfg = mock_cfg();
    let miss_s = check_one(
        &pick_golden("space"),
        None,
        &cfg,
        Path::new("/unused"),
        None,
    )
    .unwrap();
    assert_eq!(miss_s.verdict, "FAIL");
    assert!(miss_s.value.contains("space inputs unset"));
    assert!(miss_s.value.contains("--make-space-inputs"));

    let miss_g = check_one(
        &pick_golden("ground"),
        None,
        &cfg,
        Path::new("/unused"),
        None,
    )
    .unwrap();
    assert_eq!(miss_g.verdict, "FAIL");
    assert!(miss_g.value.contains("/missing/round_to_outcome"));
    assert!(miss_g.value.contains("rebake.sh"));

    let g = pick_golden("ground");
    assert_eq!(
        missing_text(&g, &[g.cmd[0].clone()]),
        "missing: /missing/round_to_outcome"
    );

    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(make_space_inputs(tmp.path(), &cfg), 1);
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);

    let run = RunSample {
        hashes: ggot.clone(),
        result: result.clone(),
        rc: 0,
        log: "log".into(),
    };
    let pin = PinEntry {
        result: Some(result.clone()),
        fingerprint: Some("f".into()),
        hashes: ggot.clone(),
    };
    assert_eq!(
        judge(
            &g,
            Some(&pin),
            Some("f"),
            "",
            std::slice::from_ref(&run),
            false
        )
        .verdict,
        "PASS"
    );
    assert!(judge(
        &g,
        Some(&pin),
        Some("other"),
        "",
        std::slice::from_ref(&run),
        false
    )
    .value
    .contains("re-bless"));
    assert_eq!(
        judge(&g, None, Some("f"), "", std::slice::from_ref(&run), false).verdict,
        "FAIL"
    );

    let mut moved_pin = pin.clone();
    moved_pin
        .hashes
        .insert("end".into(), "0000000000000000".into());
    assert_eq!(
        judge(
            &g,
            Some(&moved_pin),
            Some("f"),
            "",
            std::slice::from_ref(&run),
            false
        )
        .verdict,
        "RERUN"
    );
    let moved_row = judge(
        &g,
        Some(&moved_pin),
        Some("f"),
        "",
        &[run.clone(), run.clone()],
        false,
    );
    assert_eq!(moved_row.verdict, "MOVED");
    assert!(moved_row.value.contains("from tick end"));

    let mut other_run = run.clone();
    other_run
        .hashes
        .insert("6000".into(), "1111111111111111".into());
    let nd = judge(
        &g,
        Some(&moved_pin),
        Some("f"),
        "",
        &[run, other_run],
        false,
    );
    assert_eq!(nd.verdict, "FAIL");
    assert!(nd.value.contains("nondeterministic"));

    let bad_run = RunSample {
        hashes: BTreeMap::new(),
        result: String::new(),
        rc: 1,
        log: "log".into(),
    };
    assert_eq!(
        judge(&g, None, Some("f"), "", &[bad_run], false).verdict,
        "FAIL"
    );

    let old = BTreeMap::from([
        ("3000".into(), "a".into()),
        ("12000".into(), "b".into()),
        ("end".into(), "c".into()),
    ]);
    let new = BTreeMap::from([
        ("3000".into(), "a".into()),
        ("12000".into(), "x".into()),
        ("end".into(), "y".into()),
    ]);
    assert_eq!(
        first_moved(&old, &new),
        Some(("12000".into(), Some("b".into()), Some("x".into())))
    );

    let pins_path = crate::util::repo_root().join("engine/artifacts/loop/round_goldens.toml");
    if pins_path.exists() {
        let text = std::fs::read_to_string(&pins_path).unwrap();
        // The line parser skips stray prose; a real TOML reader must accept the file too.
        if let Err(e) = text.parse::<toml_edit::DocumentMut>() {
            panic!("round_goldens.toml is not valid TOML: {e}");
        }
        let parsed = parse_pins_toml(&text).unwrap();
        assert!(parsed.pins.contains_key("tat1_easy"));
        assert!(parsed.pins.contains_key("bf2_kas2_ctf"));
    }
}

#[test]
fn one_player_gate_json_roundtrip_and_checks() {
    use crate::json::{self, Style, Value as JVal};
    use std::collections::BTreeMap;

    let golden_path =
        crate::util::repo_root().join("engine/crates/game/tests/data/one_player_gate.json");
    let raw = std::fs::read_to_string(&golden_path).unwrap();
    let parsed = JVal::parse(&raw).unwrap();
    let want: BTreeMap<String, JVal> = parsed.as_obj().unwrap().iter().cloned().collect();
    assert_eq!(
        json::to_string(&want, Style::indent(1).sorted()).unwrap() + "\n",
        raw
    );
    assert!(check_against(&want, &want).is_empty());

    let mut broken = want.clone();
    broken
        .get_mut("bf1_hot1:con")
        .unwrap()
        .set("player_deaths", JVal::Int(0));
    let errs = check_against(&broken, &want);
    assert!(errs.iter().any(|e| e.contains("no longer reaches a death")));

    let mut hash_broken = want.clone();
    if let Some(JVal::Arr(ticks)) = hash_broken
        .get_mut("bf1_hot1:con")
        .unwrap()
        .get_mut("tick_hashes")
    {
        if let Some(JVal::Arr(first)) = ticks.get_mut(0) {
            first[1] = JVal::Str("deadbeefdeadbeef".into());
        }
    }
    let errs2 = check_against(&hash_broken, &want);
    assert!(errs2.iter().any(|e| e.contains("first at tick 30")));
}
