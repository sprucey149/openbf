//! Look data in packs (look.rs): validation, merging and what the built
//! game carries. Synthetic packs only.

use super::apply::{self, PakStock};
use super::tests::{files, no, sha, texture, write_game};
use super::*;
use extensions::look::{Cube, InstalledLook, GRADE_ENTRY, LOOK_ENTRY};
use serde_json::json;

/// A grade that swaps red and blue.
fn swap_cube() -> String {
    let mut c = Cube::identity(4);
    for v in &mut c.table {
        v.swap(0, 2);
    }
    c.to_text()
}

/// A lookup folder with packs written by the test, and a stock bake.
struct Packs {
    root: PathBuf,
}

impl Packs {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "openbf_pack_look_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("packs")).unwrap();
        std::fs::create_dir_all(root.join("assets/bf1_rhn2/textures")).unwrap();
        std::fs::write(root.join("assets/bf1_rhn2/textures/wall.ktx2"), texture()).unwrap();
        std::fs::write(
            root.join("assets/bf1_rhn2/manifest.ron"),
            b"(map: \"rhn2\")",
        )
        .unwrap();
        Self { root }
    }

    fn lookup(&self) -> PathBuf {
        self.root.join("packs")
    }

    fn baked(&self) -> PathBuf {
        self.root.join("assets")
    }

    /// Write pack `name` with `manifest` and `files`.
    fn pack(&self, name: &str, manifest: Value, files: &[(&str, &[u8])]) {
        let dir = self.lookup().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pack.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        for (file, bytes) in files {
            std::fs::write(dir.join(file), bytes).unwrap();
        }
    }

    fn resolve(&self, strict: bool) -> Result<(Vec<Pack>, Mapping, Report)> {
        let (packs, mut report) = discover(&self.lookup(), true, &|_| false)?;
        let m = resolve(&packs, &mut report, &DirStock(self.baked()), strict)?;
        Ok((packs, m, report))
    }
}

impl Drop for Packs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn look_manifest() -> Value {
    json!({"version": 1, "look": {
        "grade": "grades/swap.cube",
        "exposure": {"bf2_kas2": -0.5, "bf1_hot1": 0.25},
        "bloom_scale": {"bf2_mus1": 0.5}
    }})
}

#[test]
fn a_look_only_pack_is_accepted_and_planned() {
    let p = Packs::new("only");
    std::fs::create_dir_all(p.lookup().join("look/grades")).unwrap();
    p.pack(
        "look",
        look_manifest(),
        &[("grades/swap.cube", swap_cube().as_bytes())],
    );
    let (packs, mapping, report) = p.resolve(true).unwrap();
    assert!(mapping.is_empty());
    let look = packs[0].look.as_ref().unwrap();
    assert_eq!(look.grade.as_ref().unwrap().file, "grades/swap.cube");
    assert_eq!(look.exposure["bf2_kas2"], -0.5);
    // The grade is named by the manifest, so it is not an ignored extra.
    assert!(report.ignored.is_empty(), "{:?}", report.ignored);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let plan = report.look.as_ref().unwrap();
    assert_eq!(plan.grade_pack.as_deref(), Some("look"));
    assert_eq!(
        plan.installed.grade.as_deref(),
        Some(&*sha(swap_cube().as_bytes()))
    );
    assert_eq!(plan.bloom_scale["bf2_mus1"], ("look".to_owned(), 0.5));
    let planned = apply::planned(&report);
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[LOOK_ENTRY], plan.sha256);
}

#[test]
fn bad_grade_paths_and_bad_look_values_fail() {
    let cube = swap_cube();
    // A missing data row.
    let short = format!("LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(7));
    let bad: Vec<(Value, &str)> = vec![
        (json!({"grade": "../swap.cube"}), "unsafe relative path"),
        (json!({"grade": "/swap.cube"}), "unsafe relative path"),
        (json!({"grade": "C:/swap.cube"}), "unsafe relative path"),
        (json!({"grade": "missing.cube"}), "missing.cube"),
        (json!({"grade": "swap.txt"}), "must be a .cube file"),
        (json!({"grade": "small.cube"}), "outside 2 to 64"),
        (json!({"grade": "short.cube"}), "found 7"),
        (json!({"grade": 3}), "unsafe relative path"),
        (json!({"contrast": 1.0}), "expected an object"),
        (json!({}), "expected an object"),
        (json!({"exposure": {}}), "look.exposure"),
        (json!({"exposure": {"kas2": 1.0}}), "map folder name"),
        (json!({"exposure": {"bf2_kas2": 5.0}}), "stops"),
        (json!({"exposure": {"bf2_kas2": true}}), "expected a number"),
        (json!({"bloom_scale": {"bf2_kas2": -0.1}}), "bloom_scale"),
    ];
    for (look, want) in bad {
        let p = Packs::new("bad");
        p.pack(
            "look",
            json!({"version": 1, "look": look}),
            &[
                ("swap.cube", cube.as_bytes()),
                ("swap.txt", cube.as_bytes()),
                ("small.cube", b"LUT_3D_SIZE 1\n0 0 0\n"),
                ("short.cube", short.as_bytes()),
            ],
        );
        let e = match p.resolve(true) {
            Ok(_) => panic!("{look}: accepted"),
            Err(e) => format!("{e:#}"),
        };
        assert!(
            e.contains("look/pack.json") && e.contains(want),
            "{look}: {e}"
        );
    }
    // A manifest needs replacements or a look, and nothing else.
    let p = Packs::new("keys");
    for doc in [
        json!({"version": 1}),
        json!({"version": 1, "look": {"exposure": {"bf2_kas2": 1.0}}, "extra": 1}),
        json!({"version": 2, "look": {"exposure": {"bf2_kas2": 1.0}}}),
        json!({"look": {"exposure": {"bf2_kas2": 1.0}}}),
    ] {
        p.pack("look", doc.clone(), &[]);
        assert!(p.resolve(true).is_err(), "{doc}");
    }
}

#[test]
fn two_packs_setting_the_same_look_conflict() {
    let p = Packs::new("clash");
    for name in ["a", "b"] {
        p.pack(
            name,
            json!({"version": 1, "look": {"grade": "g.cube"}}),
            &[("g.cube", swap_cube().as_bytes())],
        );
    }
    let e = format!("{:#}", p.resolve(true).unwrap_err());
    assert!(e.contains("b: look grade is also set"), "{e}");
    let (_, _, report) = p.resolve(false).unwrap();
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.look.unwrap().grade_pack.as_deref(), Some("a"));

    // Different maps merge.
    let p = Packs::new("merge");
    p.pack(
        "a",
        json!({"version": 1, "look": {"exposure": {"bf2_kas2": 1.0}}}),
        &[],
    );
    p.pack(
        "b",
        json!({"version": 1, "look": {"exposure": {"bf1_hot1": -1.0}}}),
        &[],
    );
    let (_, _, report) = p.resolve(true).unwrap();
    assert_eq!(report.look.unwrap().installed.exposure.len(), 2);
    p.pack(
        "b",
        json!({"version": 1, "look": {"exposure": {"bf2_kas2": -1.0}}}),
        &[],
    );
    let e = format!("{:#}", p.resolve(true).unwrap_err());
    assert!(e.contains("exposure for bf2_kas2"), "{e}");
}

/// The built game with a look-carrying pack: the look sits under
/// visual_stock/, every assets_baked/ and missions/ entry (all the sim,
/// the content digest and the LAN handshake read) is byte-identical to the
/// stock game, and switching the pack off gives back the stock archive.
#[test]
fn look_data_stays_out_of_the_game_data() {
    let p = Packs::new("archive");
    let missions = p.root.join("missions");
    std::fs::create_dir_all(&missions).unwrap();
    std::fs::write(missions.join("bf1_rhn2_con.ron"), b"mission").unwrap();
    let stub = p.root.join("stub");
    std::fs::write(&stub, b"exe").unwrap();
    let game = p.root.join("game").join("openbf");
    std::fs::create_dir_all(game.parent().unwrap()).unwrap();
    let stock_mounts = vec![
        ("assets_baked".to_owned(), p.baked()),
        ("missions".to_owned(), missions.clone()),
    ];
    write_game(&stub, &game, &stock_mounts, None);
    let pak_path = game.with_file_name(pak::PAK_NAME);
    let stock_pak = std::fs::read(&pak_path).unwrap();
    let entries = |filter: &dyn Fn(&str) -> bool| -> BTreeMap<String, Vec<u8>> {
        let a = pak::find_archive(&game).unwrap();
        a.names()
            .filter(|n| filter(n))
            .map(|n| (n.to_owned(), a.read_entry(n).unwrap()))
            .collect()
    };
    let game_data = |n: &str| n.starts_with("assets_baked/") || n.starts_with("missions/");
    let before = entries(&game_data);
    assert_eq!(before.len(), 3);

    std::fs::create_dir_all(p.lookup().join("look/grades")).unwrap();
    p.pack(
        "look",
        look_manifest(),
        &[("grades/swap.cube", swap_cube().as_bytes())],
    );
    let (_, mapping, report) = p.resolve(true).unwrap();
    let temp = p.root.join("t");
    std::fs::create_dir_all(&temp).unwrap();
    let extras = apply::stage(
        &mapping,
        &report,
        &p.baked(),
        &temp,
        &p.root.join("cache"),
        &|_| {},
        &no(),
    )
    .unwrap();
    let mut mounts = stock_mounts.clone();
    mounts.extend(extras.mounts);
    write_game(&stub, &game, &mounts, extras.replacements.as_deref());

    assert_eq!(entries(&game_data), before);
    let added: Vec<String> = entries(&|n: &str| !game_data(n)).into_keys().collect();
    assert_eq!(
        added,
        [
            "visual_stock/applied.json",
            "visual_stock/encoder.txt",
            GRADE_ENTRY,
            LOOK_ENTRY
        ]
    );
    let archive = pak::find_archive(&game).unwrap();
    let text = String::from_utf8(archive.read_entry(LOOK_ENTRY).unwrap()).unwrap();
    let look = InstalledLook::parse(&text).unwrap();
    assert_eq!(look.exposure["bf1_hot1"], 0.25);
    assert_eq!(
        archive.read_entry(GRADE_ENTRY).unwrap(),
        swap_cube().as_bytes()
    );
    assert_eq!(apply::applied(&archive).unwrap(), apply::planned(&report));

    // Unpacking leaves the look out; packing that is the stock archive.
    let stock = PakStock::new(archive);
    let unpacked = p.root.join("unpacked");
    let tops = apply::extract_stock(&stock, &unpacked, &no()).unwrap();
    assert_eq!(tops, ["assets_baked", "missions"]);
    assert_eq!(files(&unpacked.join("assets_baked")), files(&p.baked()));
    drop(stock);
    let mounts: Vec<(String, PathBuf)> =
        tops.iter().map(|t| (t.clone(), unpacked.join(t))).collect();
    write_game(&stub, &game, &mounts, None);
    assert_eq!(std::fs::read(&pak_path).unwrap(), stock_pak);
}
