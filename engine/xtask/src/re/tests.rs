//! Unit tests for cargo xtask re tools (ports of test_annotate_hashes.py,
//! test_re_check_hashes.py, test_cards.py, test_eedis.py, re_calc_selftest.sh,
//! and test_parity_inputs.py::Supplemental).

use crate::re::annotate;
use crate::re::calc;
use crate::re::cards::{self, Card, CardsCtx};
use crate::re::check::{self, CheckCtx, CorpusCache};
use crate::re::eedis;
use crate::re::elfrd::{main_checkout_root, Elf};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// test_annotate_hashes.py
// ---------------------------------------------------------------------------

#[test]
fn annotate_known_hash_and_byte_folding() {
    assert_eq!(annotate::fnv("GeometryName"), 0x47c8_6b4a);
    assert_eq!(annotate::fnv("GEOMETRYNAME"), 0x47c8_6b4a);
    assert_eq!(annotate::fnv("GeometryLowRes"), 0xa490_eba1);
    assert_eq!(annotate::fnv("@"), annotate::fnv("`"));
}

#[test]
fn annotate_forms_and_line_preservation() {
    let text = "0xa490eba1 -0x5b6f145f 2760960929 -1534006367 0xffffffffa490eba1ULL\n0x47c86b4a\n";
    let (table, _) = annotate::name_table(["GeometryLowRes", "GeometryName"]).unwrap();
    let (result, counts) = annotate::annotate(text, &table, &annotate::non_hash_set());
    assert_eq!(counts["hex"], 2);
    assert_eq!(counts["negative_hex"], 1);
    assert_eq!(counts["unsigned_decimal"], 1);
    assert_eq!(counts["signed_decimal"], 1);
    assert_eq!(counts["sign_extended"], 1);
    assert_eq!(counts["pointer"], 0);
    assert_eq!(result.matches("FNV:").count(), 6);
    assert_eq!(result.matches('\n').count(), text.matches('\n').count());
    assert_eq!(annotate::strip_markers(&result), text);
}

#[test]
fn annotate_false_positive_controls() {
    let mut words = vec![0x1234u32];
    words.extend_from_slice(annotate::NON_HASH_WORDS);
    let table: BTreeMap<u32, Vec<String>> = words
        .iter()
        .map(|&w| (w, vec!["fake".to_string()]))
        .collect();
    let text = words
        .iter()
        .map(|w| format!("0x{w:x}"))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(
        annotate::annotate(&text, &table, &annotate::non_hash_set()).0,
        text
    );
    let text2 = "/* 0xa490eba1 */ // 0xa490eba1\n\"0xa490eba1\" '1' DAT_a490eba1 FUN_12345678 abc2760960929 2760960929.0 2760960929e0 02760960929 0x12345678a490eba1 0xffffffff47c86b4a -2760960929";
    let (table2, _) = annotate::name_table(["GeometryLowRes", "GeometryName"]).unwrap();
    assert_eq!(
        annotate::annotate(text2, &table2, &annotate::non_hash_set()).0,
        text2
    );
}

#[test]
fn annotate_pointer_form() {
    let (mut table, _) = annotate::name_table(["RollIn", "GeometryName"]).unwrap();
    let text = "a == &DAT_1ce8c2e1 && b == &UNK_1ce8c2e1\n";
    let (result, counts) = annotate::annotate(text, &table, &annotate::non_hash_set());
    assert_eq!(counts["pointer"], 2);
    assert_eq!(result.matches("[\"RollIn\"]").count(), 2);
    assert_eq!(annotate::strip_markers(&result), text);
    table.insert(0x0067_5544, vec!["fake".to_string()]);
    for t in [
        "x = DAT_1ce8c2e1;",
        "p = &DAT_00675544;",
        "p = &DAT_1ce8c2e1x;",
    ] {
        assert_eq!(
            annotate::annotate(t, &table, &annotate::non_hash_set()).0,
            t
        );
    }
}

#[test]
fn annotate_explicit_non_hash_word() {
    let mut table = BTreeMap::new();
    table.insert(0x47c8_6b4a, vec!["GeometryName".to_string()]);
    let mut excl = annotate::non_hash_set();
    excl.insert(0x47c8_6b4a);
    let (result, counts) = annotate::annotate("0x47c86b4a", &table, &excl);
    assert_eq!(result, "0x47c86b4a");
    assert!(counts.values().all(|&v| v == 0));
}

#[test]
fn annotate_collision_and_alias_counts() {
    assert_eq!(annotate::fnv("costarring"), annotate::fnv("liquid"));
    let (table, stats) =
        annotate::name_table(["costarring", "liquid", "MaxSpeed", "MAXSPEED"]).unwrap();
    assert_eq!(stats.collision_buckets, 1);
    assert_eq!(stats.colliding_names, 2);
    let hex_str = format!("0x{:x}", annotate::fnv("liquid"));
    let (result, _) = annotate::annotate(&hex_str, &table, &annotate::non_hash_set());
    assert!(result.contains("[\"costarring\", \"liquid\"]"));
    let (_, stats2) = annotate::name_table(["MaxSpeed", "MAXSPEED"]).unwrap();
    assert_eq!(stats2.collision_buckets, 0);
}

#[test]
fn annotate_unsafe_name_rejected() {
    assert!(annotate::name_table(["unsafe*/name"]).is_err());
}

#[test]
fn annotate_provenance_and_hash_query() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let (table, _) = annotate::name_table(["GeometryName"]).unwrap();
    let source = "/* ==== 00100000 FUN_a ==== */\nx = 0x47c86b4a;\n/* ==== 00100010 FUN_b ==== */\nx = 0x47c86b4a; y = 0x47c86b4a;\n";
    let mut corp = HashMap::new();
    corp.insert("b1".to_string(), "a-decomp.c".to_string());
    corp.insert("b2".to_string(), "b-decomp.c".to_string());
    for rel in corp.values() {
        fs::write(root.join(rel), source).unwrap();
        annotate::write_corpus(&root.join(rel), &table, &annotate::non_hash_set()).unwrap();
    }
    let ctx = CheckCtx {
        root: root.to_path_buf(),
        loop_dir: root.join("loop"),
        corp: corp.clone(),
        elf: HashMap::new(),
        max_src_files: check::MAX_SRC_FILES,
    };
    let mut cache = CorpusCache::new();
    let mut out = Vec::new();
    check::cmd_hash_name(&ctx, &mut cache, "geometryname", &mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    for game in ["B1", "B2"] {
        assert!(s.contains(&format!("{game}:2 is in FUN_a")));
        assert!(s.contains(&format!("{game}:4 is in FUN_b")));
    }
    assert!(s.contains("2 annotated line(s) in 2 function(s)"));
    assert_eq!(fs::read_to_string(root.join(&corp["b1"])).unwrap(), source);

    // No partial B1 result when B2's source changes after annotation.
    fs::write(root.join(&corp["b2"]), format!("{source}changed\n")).unwrap();
    let mut out2 = Vec::new();
    let mut cache2 = CorpusCache::new();
    assert!(check::cmd_hash_name(&ctx, &mut cache2, "GeometryName", &mut out2).is_err());
    assert!(out2.is_empty());

    annotate::write_corpus(&root.join(&corp["b2"]), &table, &annotate::non_hash_set()).unwrap();
    let target = annotate::annotated_path(&root.join(&corp["b1"]));
    let mut tampered = fs::read_to_string(&target).unwrap();
    tampered.push_str("tampered\n");
    fs::write(&target, tampered).unwrap();
    let mut out3 = Vec::new();
    let mut cache3 = CorpusCache::new();
    assert!(check::cmd_hash_name(&ctx, &mut cache3, "GeometryName", &mut out3).is_err());
}

#[test]
fn annotate_sidecar_matches_python_bytes() {
    // Sidecar bytes from the deleted annotate_hashes.py on the same input.
    // Sigma and Rho hash below 10 digits, so numeric and string key order differ.
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("SWBFRONT.ELF-decomp.c");
    fs::write(&source, "x = 0x47c86b4a;\n").unwrap();
    let (table, _) = annotate::name_table(["GeometryName", "Sigma", "Rho"]).unwrap();
    let mut excluded = annotate::non_hash_set();
    excluded.insert(5);
    annotate::write_corpus(&source, &table, &excluded).unwrap();
    let side = annotate::annotated_path(&source).with_extension("json");
    assert_eq!(
        annotate::sha256_hex(&fs::read(side).unwrap()),
        "2df31cc1f32b16f89a7cf23c601dcefe4722a968d6e43c0e9db2f2758be87965"
    );
}

#[test]
fn annotate_cli_both_games_and_missing_input() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("analysis")).unwrap();
    let names = root.join("names.txt");
    fs::write(&names, "GeometryName = \"GeometryLowRes\"\n").unwrap();
    for elf in annotate::CORPORA {
        fs::write(
            root.join("analysis").join(format!("{elf}-decomp.c")),
            "x = 0x47c86b4a;\n",
        )
        .unwrap();
    }
    let code = annotate::run(vec![
        "--root".into(),
        root.to_string_lossy().into(),
        "--names".into(),
        names.to_string_lossy().into(),
    ])
    .unwrap();
    assert_eq!(code, 0);
    for elf in annotate::CORPORA {
        let content = fs::read_to_string(
            root.join("analysis")
                .join(format!("{elf}-decomp.annotated.c")),
        )
        .unwrap();
        assert!(content.contains("GeometryName"));
    }
    // Binary name source fails with exit 2
    fs::write(&names, b"binary\0name").unwrap();
    let code2 = annotate::run(vec![
        "--root".into(),
        root.to_string_lossy().into(),
        "--names".into(),
        names.to_string_lossy().into(),
    ])
    .unwrap();
    assert_eq!(code2, 2);
    // Missing second corpus fails with exit 2
    fs::write(&names, "GeometryName").unwrap();
    fs::remove_file(
        root.join("analysis")
            .join(format!("{}-decomp.c", annotate::CORPORA[1])),
    )
    .unwrap();
    let code3 = annotate::run(vec![
        "--root".into(),
        root.to_string_lossy().into(),
        "--names".into(),
        names.to_string_lossy().into(),
    ])
    .unwrap();
    assert_eq!(code3, 2);
}

#[test]
fn annotate_real_corpus_five_known_properties() {
    let real_root = main_checkout_root();
    let b1 = real_root.join("analysis/SWBFRONT.ELF-decomp.c");
    let b2 = real_root.join("analysis/SWBFRNT2.ELF-decomp.c");
    if !b1.is_file() || !b2.is_file() {
        return;
    }
    let known: &[(&str, &[&str], &[&str])] = &[
        (
            "MaxSpeed",
            &["001cb768", "001d3f68", "001df3f0", "0020f2e0", "0021d980"],
            &[
                "001d1f58", "001f12c0", "001fd2f8", "0020fd58", "00252bb0", "00263f68",
            ],
        ),
        (
            "SkeletonRootScale",
            &["0020f2e0"],
            &["00252bb0", "00263f68"],
        ),
        ("ChunkFrequency", &["0020f2e0"], &["00252bb0"]),
        (
            "FirePointName",
            &["0026e260", "002864f0"],
            &["00302f10", "00328fb0", "00342528"],
        ),
        (
            "TriggerRadius",
            &["001f96b0", "00214140"],
            &["0022c7a8", "002586e0"],
        ),
    ];
    let names: Vec<&str> = known.iter().map(|(n, _, _)| *n).collect();
    let (table, _) = annotate::name_table(names).unwrap();
    let dir = TempDir::new().unwrap();
    let mut corp = HashMap::new();
    corp.insert(
        "b1".to_string(),
        "analysis/SWBFRONT.ELF-decomp.c".to_string(),
    );
    corp.insert(
        "b2".to_string(),
        "analysis/SWBFRNT2.ELF-decomp.c".to_string(),
    );
    fs::create_dir_all(dir.path().join("analysis")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&b1, dir.path().join(&corp["b1"])).unwrap();
        std::os::unix::fs::symlink(&b2, dir.path().join(&corp["b2"])).unwrap();
    }
    #[cfg(not(unix))]
    {
        fs::copy(&b1, dir.path().join(&corp["b1"])).unwrap();
        fs::copy(&b2, dir.path().join(&corp["b2"])).unwrap();
    }
    for rel in corp.values() {
        annotate::write_corpus(&dir.path().join(rel), &table, &annotate::non_hash_set()).unwrap();
    }
    let ctx = CheckCtx {
        root: dir.path().to_path_buf(),
        loop_dir: dir.path().join("loop"),
        corp,
        elf: HashMap::new(),
        max_src_files: check::MAX_SRC_FILES,
    };
    let mut cache = CorpusCache::new();
    for &(name, b1_exp, b2_exp) in known {
        let mut out = Vec::new();
        check::cmd_hash_name(&ctx, &mut cache, name, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        for (game, exp) in [("B1", b1_exp), ("B2", b2_exp)] {
            let re =
                Regex::new(&format!(r"(?m)^{game}:\d+ is in \S+ \(0x([0-9a-f]{{8}})")).unwrap();
            let found: HashSet<String> =
                re.captures_iter(&text).map(|c| c[1].to_string()).collect();
            let expected: HashSet<String> = exp.iter().map(|s| s.to_string()).collect();
            assert_eq!(found, expected, "mismatch for {name} in {game}");
        }
    }
}

// ---------------------------------------------------------------------------
// test_re_check_hashes.py + test_parity_inputs.py::Supplemental
// ---------------------------------------------------------------------------

const LOW: &str = "0xa490eba1";
const CONTROL: &str = "0x47c86b4a";
const ABSENT: &str = "0xdeadbeef";

fn mips_pair(value: u32, op: u32, reg: u32, dest: u32) -> Vec<u8> {
    let low = value & 0xffff;
    let high =
        (value.wrapping_add(if op == 9 && low >= 0x8000 { 0x10000 } else { 0 }) >> 16) & 0xffff;
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&((15 << 26) | (reg << 16) | high).to_le_bytes());
    out.extend_from_slice(&((op << 26) | (reg << 21) | (dest << 16) | low).to_le_bytes());
    out
}

fn synth_elf(code: &[u8]) -> Vec<u8> {
    let mut header = vec![0u8; 52];
    header[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    header[18..20].copy_from_slice(&8u16.to_le_bytes());
    header[28..32].copy_from_slice(&52u32.to_le_bytes());
    header[42..44].copy_from_slice(&32u16.to_le_bytes());
    header[44..46].copy_from_slice(&1u16.to_le_bytes());
    for w in [
        1u32,
        84,
        0x0020_f788,
        0,
        code.len() as u32,
        code.len() as u32,
        5,
        4,
    ] {
        header.extend_from_slice(&w.to_le_bytes());
    }
    header.extend_from_slice(code);
    header
}

fn make_check_ctx(dir: &TempDir) -> CheckCtx {
    let root = dir.path();
    for name in ["a.c", "b.c"] {
        fs::write(root.join(name), "/* ==== 0020f2e0 FUN_0020f2e0 ==== */\n").unwrap();
    }
    let mut corp = HashMap::new();
    corp.insert("b1".to_string(), "a.c".to_string());
    corp.insert("b2".to_string(), "b.c".to_string());
    let mut elf = HashMap::new();
    elf.insert("b1".to_string(), "a.elf".to_string());
    elf.insert("b2".to_string(), "b.elf".to_string());
    CheckCtx {
        root: root.to_path_buf(),
        loop_dir: root.join("loop"),
        corp,
        elf,
        max_src_files: check::MAX_SRC_FILES,
    }
}

#[test]
fn re_check_each_text_form_with_controls() {
    let dir = TempDir::new().unwrap();
    let ctx = make_check_ctx(&dir);
    let forms = [
        "0xa490eba1",
        "0xffffffffa490eba1",
        "-0x5b6f145f",
        "2760960929",
        "-1534006367",
    ];
    let got: HashSet<String> = check::text_forms(LOW).into_iter().collect();
    let exp: HashSet<String> = forms.iter().map(|s| s.to_string()).collect();
    assert_eq!(got, exp);
    for form in forms {
        fs::write(
            dir.path().join("a.c"),
            format!("/* ==== 0020f2e0 FUN_0020f2e0 ==== */\n{form}; {form};\n0x47c86b4a;\n"),
        )
        .unwrap();
        let mut cache = CorpusCache::new();
        let mut out = Vec::new();
        let rec = check::search(
            &ctx,
            &mut cache,
            &[LOW.into(), CONTROL.into(), ABSENT.into()],
            &[],
            false,
            true,
            false,
            &mut out,
        )
        .unwrap();
        let hits: Vec<u64> = rec["corpora"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["hits"].as_u64().unwrap())
            .collect();
        assert_eq!(hits, vec![1, 0, 1, 0, 0, 0]);
    }
}

#[test]
fn re_check_raw_word_offsets_and_no_corpus_delta() {
    let dir = TempDir::new().unwrap();
    let ctx = make_check_ctx(&dir);
    let mut rep = vec![b'X'];
    for w in [0x6d4a_8840u32, 0x129f_08c1, 0x47c8_6b4a] {
        rep.extend_from_slice(&w.to_le_bytes());
    }
    fs::write(dir.path().join("rep.lvl"), &rep).unwrap();
    fs::write(dir.path().join("imp.lvl"), 0x47c8_6b4au32.to_le_bytes()).unwrap();
    let terms: Vec<String> = vec![
        "0x6d4a8840".into(),
        "0x129f08c1".into(),
        CONTROL.into(),
        ABSENT.into(),
    ];
    let mut cache = CorpusCache::new();
    let mut out = Vec::new();
    let base = check::search(&ctx, &mut cache, &terms, &[], false, true, false, &mut out).unwrap();
    let rec = check::search(
        &ctx,
        &mut cache,
        &terms,
        &["rep.lvl".into(), "imp.lvl".into()],
        false,
        true,
        false,
        &mut out,
    )
    .unwrap();
    assert_eq!(rec["corpora"], base["corpora"]);
    let srcs = rec["sources"].as_array().unwrap();
    assert_eq!(srcs[0]["per_term"]["0x6d4a8840"], 1);
    assert_eq!(srcs[0]["per_term"][ABSENT], 0);
    assert_eq!(srcs[1]["per_term"][CONTROL], 1);
    let offsets: Vec<u64> = srcs[0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["offset"].as_u64().unwrap())
        .collect();
    assert_eq!(offsets, vec![1, 5, 9]);
    assert_eq!(srcs[0]["needles"]["0x6d4a8840"][1]["hex"], "40884a6d");
}

#[test]
fn re_check_word_str_repr_and_past_end() {
    let dir = TempDir::new().unwrap();
    let ctx = make_check_ctx(&dir);
    let mut elf = vec![0u8; 0x1000];
    elf.extend_from_slice(b"it's \\\xe9\xa0\x85\x01\0tail");
    fs::write(dir.path().join("a.elf"), elf).unwrap();
    let mut out = Vec::new();
    check::cmd_word(&ctx, "b1", 0x16_0000, 1, "str", &mut out).unwrap();
    check::cmd_word(&ctx, "b1", 0x17_0000, 1, "str", &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    // Python: repr(bytes.decode("latin-1")), and an empty slice past the end.
    let lines: Vec<&str> = text.lines().filter(|l| l.contains("string:")).collect();
    assert_eq!(
        lines,
        [
            "   string: \"it's \\\\\u{e9}\\xa0\\x85\\x01\"",
            "   string: ''"
        ]
    );
}

#[test]
fn re_check_elf_builds_unsigned_and_signed_low() {
    let dir = TempDir::new().unwrap();
    let ctx = make_check_ctx(&dir);
    for op in [13u32, 9] {
        let mut code = mips_pair(0xa490_eba1, op, 8, 8);
        code.extend_from_slice(&mips_pair(0x47c8_6b4a, op, 8, 9));
        for name in ["a.elf", "b.elf"] {
            fs::write(dir.path().join(name), synth_elf(&code)).unwrap();
        }
        let mut cache = CorpusCache::new();
        let mut out = Vec::new();
        let rec = check::search(
            &ctx,
            &mut cache,
            &[LOW.into(), CONTROL.into(), ABSENT.into()],
            &[],
            true,
            false,
            false,
            &mut out,
        )
        .unwrap();
        for src in rec["sources"].as_array().unwrap() {
            assert_eq!(src["per_term"][LOW], 1);
            assert_eq!(src["per_term"][CONTROL], 1);
            assert_eq!(src["per_term"][ABSENT], 0);
            let vas: Vec<u64> = src["matches"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["va"].as_u64().unwrap())
                .collect();
            assert_eq!(vas, vec![0x0020_f788, 0x0020_f790]);
        }
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("VA 0x20f788"));
        assert!(text.contains("other builds are not covered"));
    }
}

#[test]
fn re_check_bad_registers_nonexec_and_malformed_elf() {
    let wanted: HashSet<u32> = [0xa490_eba1].into_iter().collect();
    for code in [
        mips_pair(0xa490_eba1, 13, 0, 8),
        mips_pair(0xa490_eba1, 13, 8, 0),
        mips_pair(0xa490_eba1, 12, 8, 8),
    ] {
        assert!(check::code_builds(&synth_elf(&code), &wanted)
            .unwrap()
            .is_empty());
    }
    let mut data = synth_elf(&mips_pair(0xa490_eba1, 13, 8, 8));
    data[52 + 24..52 + 28].copy_from_slice(&4u32.to_le_bytes());
    assert!(check::code_builds(&data, &wanted).unwrap().is_empty());
    let truncated_hdr = synth_elf(&[])[..60].to_vec();
    let full = synth_elf(&mips_pair(0xa490_eba1, 13, 8, 8));
    let truncated_body = full[..full.len() - 1].to_vec();
    for body in [vec![], b"bad".to_vec(), truncated_hdr, truncated_body] {
        assert!(check::code_builds(&body, &wanted).is_err());
    }
}

#[test]
fn re_check_split_builds_and_delay_slot_branch_target() {
    let value = 0x47c8_6b4au32;
    let wanted: HashSet<u32> = [value].into_iter().collect();
    let hi = ((15u32 << 26) | (5 << 16) | (value >> 16)).to_le_bytes();
    let ori = ((13u32 << 26) | (5 << 21) | (5 << 16) | (value & 0xffff)).to_le_bytes();
    let nop = 0u32.to_le_bytes();
    let jal = ((3u32 << 26) | 0x78d9e).to_le_bytes();
    let relui = ((15u32 << 26) | (5 << 16) | 0x3403).to_le_bytes();
    let jump = ((2u32 << 26) | 0x100).to_le_bytes();

    let mut split_code = Vec::new();
    for w in [hi, nop, nop, jal, ori] {
        split_code.extend_from_slice(&w);
    }
    let split = check::code_builds(&synth_elf(&split_code), &wanted).unwrap();
    assert_eq!(split.len(), 1);
    assert_eq!(
        (split[0].offset, split[0].consumer_va),
        (84, 0x0020_f788 + 16)
    );

    let mut rw_code = Vec::new();
    for w in [hi, relui, ori] {
        rw_code.extend_from_slice(&w);
    }
    assert!(check::code_builds(&synth_elf(&rw_code), &wanted)
        .unwrap()
        .is_empty());

    let mut jmp_after = Vec::new();
    for w in [hi, jump, nop, ori] {
        jmp_after.extend_from_slice(&w);
    }
    assert!(check::code_builds(&synth_elf(&jmp_after), &wanted)
        .unwrap()
        .is_empty());

    let mut jmp_delay = Vec::new();
    for w in [hi, jump, ori] {
        jmp_delay.extend_from_slice(&w);
    }
    assert_eq!(
        check::code_builds(&synth_elf(&jmp_delay), &wanted)
            .unwrap()
            .len(),
        1
    );

    let mut over_win = hi.to_vec();
    for _ in 0..check::BUILD_WINDOW {
        over_win.extend_from_slice(&nop);
    }
    over_win.extend_from_slice(&ori);
    assert!(check::code_builds(&synth_elf(&over_win), &wanted)
        .unwrap()
        .is_empty());

    let mut in_win = hi.to_vec();
    for _ in 0..(check::BUILD_WINDOW - 1) {
        in_win.extend_from_slice(&nop);
    }
    in_win.extend_from_slice(&ori);
    assert_eq!(
        check::code_builds(&synth_elf(&in_win), &wanted)
            .unwrap()
            .len(),
        1
    );

    // Delay slot lui follows branch target, not jal target
    let bne = ((5u32 << 26) | (2 << 21) | 3).to_le_bytes();
    let hi2 = ((15u32 << 26) | (2 << 16) | (value >> 16)).to_le_bytes();
    let ori2 = ((13u32 << 26) | (2 << 21) | (2 << 16) | (value & 0xffff)).to_le_bytes();
    let lw2 = ((35u32 << 26) | (17 << 21) | (2 << 16) | 0x13dc).to_le_bytes();
    let mut br_code = Vec::new();
    for w in [bne, hi2, nop, lw2, ori2] {
        br_code.extend_from_slice(&w);
    }
    let builds = check::code_builds(&synth_elf(&br_code), &wanted).unwrap();
    assert_eq!(builds.len(), 1);
    assert_eq!((builds[0].offset, builds[0].via), (88, "branch target"));

    let jal_t = ((3u32 << 26) | ((0x0020_f788 + 16) >> 2)).to_le_bytes();
    let mut jal_code = Vec::new();
    for w in [jal_t, hi2, nop, lw2, ori2] {
        jal_code.extend_from_slice(&w);
    }
    assert!(check::code_builds(&synth_elf(&jal_code), &wanted)
        .unwrap()
        .is_empty());
}

#[test]
fn re_check_decimal_boundary_unaligned_and_source_boundaries() {
    let dir = TempDir::new().unwrap();
    let mut ctx = make_check_ctx(&dir);
    let body = format!(
        "/* ==== 0020f2e0 FUN_0020f2e0 ==== */\n{}\nx = 1480;\ny = -0x5b6f145f;\n",
        concat!("DAT_", "00201480 = 0;")
    );
    fs::write(dir.path().join("a.c"), body).unwrap();
    let mut cache = CorpusCache::new();
    let mut out = Vec::new();
    let rec = check::search(
        &ctx,
        &mut cache,
        &["0x5c8".into(), LOW.into()],
        &[],
        false,
        true,
        false,
        &mut out,
    )
    .unwrap();
    let hits: Vec<u64> = rec["corpora"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["hits"].as_u64().unwrap())
        .collect();
    assert_eq!(hits, vec![1, 0, 1, 0]);

    // Unaligned raw word
    let mut lvl = b"XY".to_vec();
    lvl.extend_from_slice(&0x70bb_9aa6u32.to_le_bytes());
    lvl.extend_from_slice(&0x70bb_9aa6u32.to_le_bytes());
    fs::write(dir.path().join("end.lvl"), &lvl).unwrap();
    let rec2 = check::search(
        &ctx,
        &mut cache,
        &["0x70bb9aa6".into()],
        &["end.lvl".into()],
        false,
        true,
        false,
        &mut out,
    )
    .unwrap();
    let aligned: Vec<bool> = rec2["sources"][0]["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["aligned"].as_bool().unwrap())
        .collect();
    assert_eq!(aligned, vec![false, false]);

    // Receipt roundtrip + missing source fails (Supplemental)
    let mut rec3 = check::search(
        &ctx,
        &mut cache,
        &[LOW.into(), CONTROL.into(), ABSENT.into()],
        &[],
        false,
        true,
        false,
        &mut out,
    )
    .unwrap();
    let rid = check::write_receipt(&ctx, &mut rec3, Some("RECHK")).unwrap();
    let written: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(format!("loop/receipts/RECHK_{rid}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(written["version"], 2);
    assert!(check::search(
        &ctx,
        &mut cache,
        &[LOW.into()],
        &["missing".into()],
        false,
        true,
        false,
        &mut out,
    )
    .is_err());
    assert!(check::search(
        &ctx,
        &mut cache,
        &[LOW.into()],
        &[String::new()],
        false,
        true,
        false,
        &mut out,
    )
    .is_err());

    // File budget check (Supplemental)
    ctx.max_src_files = 0;
    let err = check::search(
        &ctx,
        &mut cache,
        &["needle".into()],
        &[dir.path().to_string_lossy().into()],
        false,
        true,
        false,
        &mut out,
    )
    .unwrap_err();
    assert!(err.to_string().contains("budget 0"));
}

// ---------------------------------------------------------------------------
// test_cards.py
// ---------------------------------------------------------------------------

fn make_card(ctx: &CardsCtx, cid: &str, issue: &str, extra: &[(&str, &str)]) -> Card {
    let mut fields = BTreeMap::new();
    fields.insert("id".into(), cid.into());
    fields.insert("issue".into(), issue.into());
    fields.insert("title".into(), "Technical scope".into());
    fields.insert("status".into(), "todo".into());
    for &(k, v) in extra {
        fields.insert(k.into(), v.into());
    }
    Card {
        fields,
        path: ctx.cards_dir.join(format!("{cid}.md")),
        body: "\nEvidence remains unchecked.\n".into(),
        private: true,
    }
}

#[test]
fn cards_private_roundtrip_backlog_and_validation() {
    let dir = TempDir::new().unwrap();
    let ctx = CardsCtx {
        root: dir.path().to_path_buf(),
        loop_dir: dir.path().to_path_buf(),
        cards_dir: dir.path().join("cards/private"),
    };
    fs::create_dir_all(&ctx.cards_dir).unwrap();
    let rec = make_card(&ctx, "ISSUE-7", "7", &[]);
    cards::write_card(&rec).unwrap();
    let loaded = cards::load_cards(&ctx).unwrap();
    assert!(cards::check_cards(&ctx, &loaded).is_empty());
    assert_eq!(loaded["ISSUE-7"].body.trim(), rec.body.trim());
    cards::write_backlog(&ctx, &loaded).unwrap();
    let backlog = fs::read_to_string(dir.path().join("BACKLOG.md")).unwrap();
    assert!(backlog.starts_with(cards::PRIVATE_START));
    assert!(backlog.contains("issues/7"));
    assert!(backlog.contains("cards/private/ISSUE-7.md"));
    assert!(backlog.ends_with(cards::PRIVATE_END));

    // Path validation distinguishes (new)
    let mut m = BTreeMap::new();
    m.insert(
        "ISSUE-7".into(),
        make_card(
            &ctx,
            "ISSUE-7",
            "7",
            &[("files", "missing.py, planned.py (new)")],
        ),
    );
    let errs = cards::check_cards(&ctx, &m);
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("missing.py"));
    fs::write(dir.path().join("missing.py"), "").unwrap();
    assert!(cards::check_cards(&ctx, &m).is_empty());

    // Duplicate issue and obsolete field
    let mut m2 = BTreeMap::new();
    m2.insert("ISSUE-7".into(), make_card(&ctx, "ISSUE-7", "7", &[]));
    m2.insert(
        "OTHER".into(),
        make_card(&ctx, "OTHER", "7", &[("phase", "build")]),
    );
    let errs2 = cards::check_cards(&ctx, &m2);
    assert!(errs2.iter().any(|e| e.contains("already has card")));
    assert!(errs2
        .iter()
        .any(|e| e.contains("obsolete header field phase")));

    // Rejects unclosed private block and duplicate fields
    let bad = ctx.cards_dir.join("BAD.md");
    for body in [
        concat!("<!-- ", "private -->\n---\nid: BAD\n---\n"),
        "---\nid: BAD\nid: BAD\n---\n",
    ] {
        fs::write(&bad, body).unwrap();
        assert!(cards::read_card(&bad).is_err());
    }
}

#[test]
fn cards_new_ownership_duplicate_malformed_and_concurrent() {
    let dir = TempDir::new().unwrap();
    let ctx = CardsCtx {
        root: dir.path().to_path_buf(),
        loop_dir: dir.path().to_path_buf(),
        cards_dir: dir.path().join("cards/private"),
    };
    fs::create_dir_all(&ctx.cards_dir).unwrap();

    // Malformed header values rejected before GitHub call
    let mut called = false;
    for (issue, title) in [(0, "Scope"), (7, ""), (7, "Scope\nstatus: done")] {
        let res = cards::new_card_with(&ctx, "ISSUE-7", issue, title, |_| {
            called = true;
            Ok(String::new())
        });
        assert!(res.is_err());
    }
    assert!(!called);

    // Ownership checks
    for live in [
        r#"{"state":"CLOSED","assignees":[{"login":"sprucey149"}]}"#,
        r#"{"state":"OPEN","assignees":[{"login":"contributor"}]}"#,
    ] {
        assert!(cards::new_card_with(&ctx, "ISSUE-7", 7, "Scope", |_| Ok(live.into())).is_err());
    }

    // Concurrent creation keeps one card per issue
    let barrier = Arc::new(Barrier::new(2));
    let open_json = r#"{"state":"OPEN","assignees":[{"login":"sprucey149"}]}"#.to_string();
    let mut handles = Vec::new();
    for cid in ["FIRST", "SECOND"] {
        let b = Arc::clone(&barrier);
        let c = ctx.clone();
        let j = open_json.clone();
        handles.push(thread::spawn(move || {
            b.wait();
            cards::new_card_with(&c, cid, 7, "Scope", |_| {
                thread::sleep(Duration::from_millis(20));
                Ok(j)
            })
            .is_ok()
        }));
    }
    let results: Vec<bool> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|&&ok| ok).count(), 1);
    assert_eq!(cards::load_cards(&ctx).unwrap().len(), 1);
    assert!(cards::check_cards(&ctx, &cards::load_cards(&ctx).unwrap()).is_empty());
}

#[test]
fn cards_new_refuses_duplicate_issue_without_overwriting() {
    let dir = TempDir::new().unwrap();
    let ctx = CardsCtx {
        root: dir.path().to_path_buf(),
        loop_dir: dir.path().to_path_buf(),
        cards_dir: dir.path().join("cards/private"),
    };
    // A refused ownership check leaves no card behind.
    let closed = r#"{"state":"CLOSED","assignees":[{"login":"sprucey149"}]}"#;
    assert!(cards::new_card_with(&ctx, "ISSUE-7", 7, "Scope", |_| Ok(closed.into())).is_err());
    let md = |c: &CardsCtx| {
        fs::read_dir(&c.cards_dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "md")
            })
            .count()
    };
    assert_eq!(md(&ctx), 0);
    let open = r#"{"state":"OPEN","assignees":[{"login":"sprucey149"}]}"#;
    let path = cards::new_card_with(&ctx, "ISSUE-7", 7, "Scope", |_| Ok(open.into())).unwrap();
    let original = fs::read_to_string(&path).unwrap();
    // The duplicate is refused before the issue query, and the card is kept.
    let mut queried = false;
    let res = cards::new_card_with(&ctx, "ANOTHER", 7, "Other scope", |_| {
        queried = true;
        Ok(open.into())
    });
    assert!(res.is_err());
    assert!(!queried);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(md(&ctx), 1);
    assert!(cards::check_cards(&ctx, &cards::load_cards(&ctx).unwrap()).is_empty());
}

// ---------------------------------------------------------------------------
// test_eedis.py
// ---------------------------------------------------------------------------

#[test]
fn eedis_reads_file_backed_and_refuses_bss() {
    let dir = TempDir::new().unwrap();
    let mut header = vec![0u8; 0x54];
    header[..4].copy_from_slice(b"\x7fELF");
    header[0x1c..0x20].copy_from_slice(&0x34u32.to_le_bytes());
    header[0x2a..0x2c].copy_from_slice(&0x20u16.to_le_bytes());
    header[0x2c..0x2e].copy_from_slice(&1u16.to_le_bytes());
    let ph: [u32; 8] = [1, 0x54, 0x1000, 0x1000, 8, 16, 7, 4];
    for (idx, w) in ph.iter().enumerate() {
        header[0x34 + idx * 4..0x34 + (idx + 1) * 4].copy_from_slice(&w.to_le_bytes());
    }
    let mut data = header;
    data.extend_from_slice(&0x03e0_0008u32.to_le_bytes());
    data.extend_from_slice(&0x0000_282du32.to_le_bytes());
    let path = dir.path().join("t.elf");
    fs::write(&path, data).unwrap();
    let elf = Elf::from_file(&path).unwrap();

    assert_eq!(eedis::word(&elf, 0x1000).unwrap(), 0x03e0_0008);
    assert_eq!(eedis::word(&elf, 0x1004).unwrap(), 0x0000_282d);
    for va in [0x1008u32, 0x100c, 0x1010, 0xffc, 0x1006] {
        let err = eedis::word(&elf, va).unwrap_err().to_string();
        assert!(
            err.contains(&format!("0x{va:x}")),
            "expected 0x{va:x} in {err}"
        );
    }
}

// ---------------------------------------------------------------------------
// re_calc_selftest.sh cases
// ---------------------------------------------------------------------------

fn calc_case(args: &str, expected: &str, want_err: bool) {
    let argv: Vec<String> = args.split_whitespace().map(|s| s.to_string()).collect();
    match calc::eval(&argv) {
        Ok(out) => {
            assert!(!want_err, "expected error for {args}, got: {out}");
            assert!(
                out.contains(expected),
                "for {args}, expected {expected:?} in {out:?}"
            );
        }
        Err(e) => {
            let msg = e.to_string();
            assert!(want_err, "unexpected error for {args}: {msg}");
            assert!(
                msg.contains(expected),
                "for {args}, expected {expected:?} in err {msg:?}"
            );
        }
    }
}

#[test]
fn re_calc_selftest_cases() {
    for (args, expected) in [
        ("int 0xffffffff", "s32=-1"),
        ("int -1", "u32=4294967295"),
        ("int 0b1000000000000000", "low u16=32768 s16=-32768"),
        ("int 65536", "high u16=1 s16=1"),
        ("int 4294967296", "u32=0"),
        ("int f32:1.0", "0x3f800000"),
        ("int bits:0x3f800000", "=1.0"),
        ("int f32:-0.0", "0x80000000"),
        ("int 0 0x3ff00000", "= 1.0 (low word first)"),
        ("int 0x7f800000", "=inf"),
        ("int 0x7fc00000", "=nan"),
        ("hilo 0x73 -0x2790 --op addiu", "addiu picks 0x0072d870"),
        ("hilo 0x73 0xd870 --op ori", "ori picks 0x0073d870"),
        (
            "hilo 0xffff -1 --op lw",
            "lw picks 0xfffeffff; access width 4",
        ),
        ("hilo 0 0xffff", "= 0xffffffff"),
        ("off 0x522ac8 -0x228 +4", "= 0x5228a4"),
        (
            "ptrchain 0x522ac8 +0 +0x228",
            "load32(load32(0x522ac8) + 0x0) + 0x228",
        ),
        ("va2off b2 0x60c1fc", "= 0x4ad1fc"),
        ("off2va b2 0x4ad1fc", "= 0x60c1fc"),
        ("va2off b1 0x1000 --reverse", "= 0x160000"),
        ("struct - a:0:u32 b:8:f32", "gap: [0x4, 0x8), 4 bytes"),
        ("struct 16 a:0:u32 b:8:f32", "trailing gap: 16 - 12 = 4"),
        (
            "struct - a:0:u8 b:4:ptr[2]",
            "implied size = align_up(12, 4) = 12",
        ),
        ("struct -", "implied size = align_up(0, 1) = 0"),
    ] {
        calc_case(args, expected, false);
    }

    for (args, expected) in [
        ("struct - a:0:u32 b:2:u16", "overlap"),
        ("struct - a:1:u32", "alignment"),
        ("struct 2 a:0:u32", "declared size"),
        ("struct - a:0:xyz", "invalid type"),
        ("struct - a:-1:u8", "negative field"),
        ("struct - a:0:u8 a:1:u8", "duplicate"),
        ("hilo 65536 0", "lui must fit"),
        ("hilo 0 -32769", "low half must fit"),
        ("hilo 0 0 --op xyz", "unsupported"),
        ("va2off b1 0", "below mapped"),
        ("hilo --elf b1 0x160001", "word-aligned"),
        ("hilo --elf b1 0x160000 0x160024", "low VA 1..8 words"),
        ("hilo --elf b1 0x160000 0x160000", "low VA 1..8 words"),
    ] {
        calc_case(args, expected, true);
    }

    // All opcodes through decode_bytes
    for &(opcode, name, width) in calc::OPS {
        let mut raw = vec![0u8; calc::ELF_FILE_BASE as usize];
        raw.extend_from_slice(&((15u32 << 26) | (2 << 16) | 0x73).to_le_bytes());
        raw.extend_from_slice(&((opcode << 26) | (2 << 21) | (3 << 16) | 0xd870).to_le_bytes());
        let mut out = String::new();
        calc::decode_bytes("b1", "mem.elf", &raw, 0x160000, None, &mut out).unwrap();
        let hi_hex = if name == "ori" { "73" } else { "72" };
        let exp = format!("{name} picks 0x00{hi_hex}d870; access width {width}");
        assert!(out.contains(&exp), "expected {exp} in {out}");
    }

    // Split pairs
    let lui2 = (15u32 << 26) | (2 << 16) | 0x67;
    let lui3 = (15u32 << 26) | (3 << 16) | 0x19;
    let lw = (0x23u32 << 26) | (2 << 21) | (4 << 16) | 0xeed0;
    let pack = |ws: &[u32]| -> Vec<u8> {
        let mut v = vec![0u8; calc::ELF_FILE_BASE as usize];
        v.extend(ws.iter().flat_map(|w| w.to_le_bytes()));
        v
    };
    let mut ok_out = String::new();
    calc::decode_bytes(
        "b1",
        "mem.elf",
        &pack(&[lui2, lui3, lw]),
        0x160000,
        Some(0x160008),
        &mut ok_out,
    )
    .unwrap();
    assert!(ok_out.contains("lw picks 0x0066eed0; access width 4"));
    for (mid, exp) in [
        ((9u32 << 26) | (2 << 16), "redefine r2"),
        ((2u32 << 11) | 0x21, "redefine r2"),
        ((4u32 << 26) | 1, "may branch"),
    ] {
        let mut err_out = String::new();
        let err = calc::decode_bytes(
            "b1",
            "mem.elf",
            &pack(&[lui2, mid, lw]),
            0x160000,
            Some(0x160008),
            &mut err_out,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(exp), "expected {exp} in {err}");
    }

    // Real BF1 LCG pair if ELF is present
    let bf1_elf: PathBuf = main_checkout_root().join("extracted/bf1/SWBFRONT.ELF");
    if bf1_elf.exists() {
        calc_case(
            "hilo --elf b1 0x1d97d4 0x1d97dc",
            "lw picks 0x0066eed0; access width 4",
            false,
        );
        calc_case("hilo --elf b1 0x1d97d4", "using that base", true);
    }
}

#[test]
fn re_calc_bad_pairs_and_truncated_elf() {
    // The re_calc_selftest.sh in-memory refusals: bad base, zero register,
    // unsupported low op, no lui, and an empty file.
    let pack = |ws: &[u32]| -> Vec<u8> {
        let mut v = vec![0u8; calc::ELF_FILE_BASE as usize];
        v.extend(ws.iter().flat_map(|w| w.to_le_bytes()));
        v
    };
    for (data, exp) in [
        (
            pack(&[(15 << 26) | (2 << 16), (9 << 26) | (3 << 21)]),
            "using that base",
        ),
        (pack(&[15 << 26, 9 << 26]), "nonzero"),
        (pack(&[(15 << 26) | (2 << 16), 2 << 21]), "unsupported low"),
        (pack(&[0, 0]), "expected lui"),
        (Vec::new(), "truncated"),
    ] {
        let mut out = String::new();
        let err = calc::decode_bytes("b1", "mem.elf", &data, 0x160000, None, &mut out)
            .unwrap_err()
            .to_string();
        assert!(err.contains(exp), "{exp}: {err}");
    }
}
