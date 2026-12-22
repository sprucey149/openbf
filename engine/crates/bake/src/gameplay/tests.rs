use super::*;
use rebuild::chunk;
use serde_json::json;

fn wrap(bytes: &[u8]) -> Vec<u8> {
    chunk(b"ucfb", bytes)
}
fn text(tag: &[u8; 4], value: &str) -> Vec<u8> {
    chunk(tag, format!("{value}\0").as_bytes())
}
fn first(bytes: &[u8]) -> mungefs::Chunk<'_> {
    mungefs::chunks(bytes).next().unwrap().unwrap()
}

fn flat_terrain() -> Vec<u8> {
    let mut info = Vec::new();
    for f in [1.0f32, 0.5, 0.0, 10.0] {
        info.extend(f.to_le_bytes());
    }
    info.extend(16u16.to_le_bytes());
    info.resize(28, 0);
    let mut body = text(b"NAME", "ground");
    body.extend(chunk(b"INFO", &info));
    body.extend(chunk(b"HGT8", &[255, 0, 255, 0]));
    body.extend(chunk(b"HEXP", &[0; 8]));
    chunk(b"tern", &body)
}

fn fixture() -> (Table, File, Vec<u8>) {
    let speed = mungefs::fnv1a_lowercase("MaxSpeed");
    let label = mungefs::fnv1a_lowercase("Label");
    let class = [
        text(b"TYPE", "unit"),
        text(b"BASE", "soldier"),
        chunk(b"PROP", &[speed.to_le_bytes().as_slice(), b"12\0"].concat()),
        chunk(
            b"PROP",
            &[label.to_le_bytes().as_slice(), b"Donor\0"].concat(),
        ),
    ]
    .concat();
    let bytes = wrap(&[chunk(b"entc", &class), flat_terrain()].concat());
    let table: Table = serde_json::from_value(json!({
        "schema":2,"reference":"ps2-v1","game":"bf1","platform":"pc",
        "presentation_hashes":[label],"files":[]
    }))
    .unwrap();
    let xform = [1, 0, 0, 0, 1, 0, 0, 0, 1, 2, 3, 4];
    let file: File = serde_json::from_value(json!({
        "file":"fixture.lvl","sha256":digest(&bytes),
        "classes":[{"scope":[],"name":"unit","ordinal":0,"kind":"entc","base":"soldier","properties":[[speed,"4"]]},
                   {"scope":[123],"name":"missing","ordinal":0,"kind":"wpnc","base":"weapon","properties":[]}],
        "world":[{"scope":[],"name":"world","ordinal":0,"terrain_name":"ground","sky_name":"sky","records":[
            {"kind":"inst","name":"post","class":"unit","transform":xform,"properties":[]}
        ]}],
        "primitives":[{"scope":[],"name":"body","ordinal":0,"records":[
            {"name":"box","parent":"root","mask":3,"mask_own":1,"kind":4,"dimensions":[2,3,4],"transform":xform}
        ]}],
        "terrain":[{"scope":[],"name":"ground","ordinal":0,"grid_size":16,"grid_unit":1,"height_scale":0.5,
            "height_samples":[[0,1,1]],"boundaries":[[[-2,-2],[2,-2],[2,2],[-2,2]]],
            "cutters":[{"sphere":[2,0,0,0],"planes":[[0,1,0,-1]]}]}],
        "sky":[{"scope":[],"name":"","ordinal":0,"nodes":[
            {"hash":mungefs::fnv1a_lowercase("SkyInfo"),"arguments":[],"children":[
                {"hash":mungefs::fnv1a_lowercase("FogRange"),"arguments":[10,50],"children":[]}
            ]}
        ]}]
    })).unwrap();
    (table, file, bytes)
}

#[test]
fn absolute_corrections_apply_together_before_all_readers() {
    let (table, file, bytes) = fixture();
    let rebuilt = rebuild::apply(&bytes, &table, &file).unwrap();
    let inner = mungefs::open(&rebuilt).unwrap();
    let chunks = mungefs::content_chunks(inner).unwrap();
    let c = chunks.iter().find(|c| &c.tag == b"entc").unwrap();
    let class = mungefs::entity::EntityClass::parse(c).unwrap();
    assert_eq!(
        class
            .props
            .iter()
            .find(|p| p.key_hash == mungefs::fnv1a_lowercase("MaxSpeed"))
            .unwrap()
            .value,
        "4"
    );
    assert_eq!(
        class
            .props
            .iter()
            .find(|p| p.key_hash == mungefs::fnv1a_lowercase("Label"))
            .unwrap()
            .value,
        "Donor"
    );
    assert!(chunks
        .iter()
        .any(|c| &c.tag == b"wpnc" && c.child_str(b"TYPE") == Some("missing")));
    let w =
        mungefs::world::World::parse(chunks.iter().find(|c| &c.tag == b"wrld").unwrap()).unwrap();
    assert_eq!(w.instances[0].transform.translation, [2.0, 3.0, 4.0]);
    let p = mungefs::coll::Primitives::parse(chunks.iter().find(|c| &c.tag == b"prim").unwrap())
        .unwrap();
    assert!(matches!(
        p.prims[0].kind,
        mungefs::coll::PrimKind::Box {
            half: [2.0, 3.0, 4.0]
        }
    ));
    let sky = mungefs::sky::Sky::parse(chunks.iter().find(|c| &c.tag == b"sky_").unwrap()).unwrap();
    assert_eq!(sky.info.fog_range, Some([10.0, 50.0]));
    let mut ground =
        mungefs::terrain::Terrain::parse(chunks.iter().find(|c| &c.tag == b"tern").unwrap())
            .unwrap();
    assert_eq!(ground.cutters[0].planes, vec![[0.0, 1.0, 0.0, -1.0]]);
    terrain::apply(&file.terrain[0], &mut ground).unwrap();
    assert_eq!(ground.raw[8 * 16 + 8], 2);
    assert_eq!(ground.raw.iter().filter(|&&v| v != 0).count(), 1);
}

/// Rebuild one class whose `kept` keys stay the donor's; no donor class at
/// all when `donor` is `None`.
fn rebuilt_class(
    kind: &[u8; 4],
    kept: &[&str],
    donor: Option<&[(&str, &str)]>,
    target: &[(&str, &str)],
) -> Vec<(String, String)> {
    let hash = mungefs::fnv1a_lowercase;
    let (mut table, mut file, _) = fixture();
    table.presentation_hashes = kept.iter().map(|k| hash(k)).collect();
    file.world.clear();
    file.primitives.clear();
    file.terrain.clear();
    file.sky.clear();
    let props: Vec<_> = target.iter().map(|(k, v)| json!([hash(k), v])).collect();
    file.classes = vec![serde_json::from_value(json!({
        "scope":[],"name":"unit","ordinal":0,"kind":String::from_utf8_lossy(kind),
        "base":"base","properties":props
    }))
    .unwrap()];
    let bytes = donor.map_or_else(Vec::new, |donor| {
        let mut body = [text(b"BASE", "base"), text(b"TYPE", "unit")].concat();
        for (k, v) in donor {
            body.extend(chunk(
                b"PROP",
                &[hash(k).to_le_bytes().as_slice(), v.as_bytes(), &[0]].concat(),
            ));
        }
        chunk(kind, &body)
    });
    let rebuilt = rebuild::apply(&wrap(&bytes), &table, &file).unwrap();
    let class =
        mungefs::entity::EntityClass::parse(&first(mungefs::open(&rebuilt).unwrap())).unwrap();
    let names: Vec<&str> = donor
        .into_iter()
        .flatten()
        .chain(target)
        .map(|(k, _)| *k)
        .collect();
    class
        .props
        .into_iter()
        .map(|p| {
            let name = names.iter().find(|n| hash(n) == p.key_hash).unwrap();
            ((*name).to_owned(), p.value)
        })
        .collect()
}

fn owned(props: &[(&str, &str)]) -> Vec<(String, String)> {
    props
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn presentation_keys_keep_their_charge_segment() {
    let donor = [
        ("FireSound", "a"),
        ("MaxPressedTime", "1.75"),
        ("NextCharge", "0.15"),
        ("NextCharge", "0.95"),
        ("FireSound", "b"),
    ];
    let target = [
        ("MaxPressedTime", "2.0"),
        ("NextCharge", "0.15"),
        ("NextCharge", "0.95"),
    ];
    let mut want = donor;
    want[1].1 = "2.0";
    assert_eq!(
        rebuilt_class(b"wpnc", &["FireSound"], Some(&donor), &target),
        owned(&want)
    );
}

const SLOT_KEYS: [&str; 3] = ["DamageEffect", "ChunkTrailEffect", "ThrustEffect"];

#[test]
fn presentation_keys_keep_their_section_and_slot() {
    let donor = [
        ("CHUNKSECTION", "CHUNK1"),
        ("ChunkGeometryName", "one"),
        ("ChunkTrailEffect", "trail1"),
        ("CHUNKSECTION", "CHUNK2"),
        ("ChunkGeometryName", "two"),
        ("ChunkTrailEffect", "trail2"),
        ("ThrustEffect", "burn1"),
        ("ThrustAttachPoint", "hp_1"),
        ("ThrustEffect", "burn2"),
        ("ThrustAttachPoint", "hp_2"),
        ("DamageStartPercent", "75.0"),
        ("DamageEffect", "spark"),
        ("DamageStartPercent", "50.0"),
        ("DamageEffect", "smoke"),
    ];
    let target: Vec<_> = donor
        .into_iter()
        .filter(|(k, _)| !SLOT_KEYS.contains(k))
        .map(|(k, v)| (k, if v == "50.0" { "40" } else { v }))
        .collect();
    let mut want = donor;
    want[12].1 = "40";
    assert_eq!(
        rebuilt_class(b"entc", &SLOT_KEYS, Some(&donor), &target),
        owned(&want)
    );
}

/// The last damage slot and chunk section are gone from the target: their
/// effects go too, and the sound after them stays. A slot only the target
/// has takes no effect from its neighbours.
#[test]
fn a_dropped_slot_takes_its_presentation_keys_with_it() {
    let kept = ["DamageEffect", "ChunkTrailEffect", "EngineSound"];
    let donor = [
        ("CHUNKSECTION", "CHUNK1"),
        ("ChunkTrailEffect", "trail1"),
        ("CHUNKSECTION", "CHUNK2"),
        ("ChunkTrailEffect", "trail2"),
        ("DamageStartPercent", "50"),
        ("DamageEffect", "smoke"),
        ("DamageStartPercent", "5"),
        ("DamageEffect", "flame"),
        ("EngineSound", "hum"),
    ];
    let target = [("CHUNKSECTION", "CHUNK1"), ("DamageStartPercent", "50.0")];
    assert_eq!(
        rebuilt_class(b"entc", &kept, Some(&donor), &target),
        owned(&[
            ("CHUNKSECTION", "CHUNK1"),
            ("ChunkTrailEffect", "trail1"),
            ("DamageStartPercent", "50.0"),
            ("DamageEffect", "smoke"),
            ("EngineSound", "hum"),
        ])
    );
    let donor = [
        ("DamageStartPercent", "50"),
        ("DamageEffect", "smoke"),
        ("DamageStartPercent", "20"),
        ("DamageEffect", "flame"),
    ];
    let target = [
        ("DamageStartPercent", "50"),
        ("DamageStartPercent", "19"),
        ("DamageStartPercent", "20"),
    ];
    assert_eq!(
        rebuilt_class(b"entc", &kept, Some(&donor), &target),
        owned(&[
            ("DamageStartPercent", "50"),
            ("DamageEffect", "smoke"),
            ("DamageStartPercent", "19"),
            ("DamageStartPercent", "20"),
            ("DamageEffect", "flame"),
        ])
    );
}

/// The target writes one of the donor's kept keys itself: once, not twice.
#[test]
fn a_kept_key_the_target_also_writes_is_not_doubled() {
    let donor = [("Offset", "1.0 2.0"), ("MaxSpeed", "3"), ("Offset", "bad")];
    let target = [("Offset", "1 2"), ("MaxSpeed", "3")];
    assert_eq!(
        rebuilt_class(b"entc", &["Offset"], Some(&donor), &target),
        owned(&[("Offset", "1 2"), ("MaxSpeed", "3"), ("Offset", "bad")])
    );
}

#[test]
fn a_class_with_no_donor_is_the_target_alone() {
    let target = [
        ("NextCharge", "0.15"),
        ("MaxSpeed", "4"),
        ("NextCharge", "0.95"),
    ];
    assert_eq!(
        rebuilt_class(b"wpnc", &["FireSound"], None, &target),
        owned(&target)
    );
}

#[test]
fn donor_only_water_is_removed_before_readers_without_changing_other_terrain() {
    let (table, mut file, _) = fixture();
    let ground = flat_terrain();
    let source = first(&ground);
    let wet = wrap(&chunk(
        b"tern",
        &[source.payload, chunk(b"WATR", b"donor water").as_slice()].concat(),
    ));
    file.classes.clear();
    file.world.clear();
    file.primitives.clear();
    file.sky.clear();
    file.remove_water = vec![Locator {
        scope: Vec::new(),
        name: "ground".into(),
        ordinal: 0,
    }];
    let rebuilt = rebuild::apply(&wet, &table, &file).unwrap();
    let terrain = first(mungefs::open(&rebuilt).unwrap());
    assert!(terrain.child(b"WATR").is_none());
    assert_eq!(
        terrain.child(b"HGT8").unwrap().payload,
        source.child(b"HGT8").unwrap().payload
    );
    // A simultaneous cutter correction must survive removal of WATR.
    assert!(terrain.child(b"CUTS").is_some());
    file.terrain.clear();
    let rebuilt = rebuild::apply(&wet, &table, &file).unwrap();
    assert_eq!(rebuilt, wrap(&ground));
    assert!(rebuild::apply(&wrap(&ground), &table, &file).is_err());
    file.remove_water[0].name = "absent".into();
    assert!(rebuild::apply(&wet, &table, &file).is_err());
}

#[test]
fn height_rejection_is_atomic_and_bounds_include_edges() {
    let (_, mut file, _) = fixture();
    let raw = flat_terrain();
    let mut ground = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
    // The fixture's boundary ends at 2 with cells of 1: a sample at 3 is a corner of a
    // cell the boundary reaches, a sample at 4 is not.
    file.terrain[0].height_samples.push([4.0, 1.0, 1.0]);
    assert!(terrain::apply(&file.terrain[0], &mut ground)
        .unwrap_err()
        .to_string()
        .contains("outside playable bounds"));
    assert!(ground.raw.iter().all(|&v| v == 0));
    file.terrain[0].height_samples = vec![[2.0, 2.0, 1.0]];
    terrain::apply(&file.terrain[0], &mut ground).unwrap();
    assert_eq!(ground.raw[9 * 16 + 10], 2);
    file.terrain[0].height_samples = vec![[3.0, 1.0, 1.0]];
    terrain::apply(&file.terrain[0], &mut ground).unwrap();
    assert_eq!(ground.raw[8 * 16 + 11], 2);
}

/// Nothing keeps a soldier inside the boundary (issue #168), so a fill may set
/// any sample of the grid, however far past the line; never off the grid, and
/// never on a map without a boundary.
#[test]
fn height_fills_reach_the_whole_grid_of_a_bounded_map() {
    let (_, mut file, _) = fixture();
    let raw = flat_terrain();
    let mut ground = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
    // The fixture's 16-sample grid of cell 1 runs x -8..7 and z -7..8.
    file.terrain[0].height_samples.clear();
    file.terrain[0].height_fills = vec![[-8.0, -7.0, 16.0, 1.0, 1.0], [7.0, 8.0, 1.0, 1.0, 1.5]];
    terrain::apply(&file.terrain[0], &mut ground).unwrap();
    assert!(ground.raw[..16].iter().all(|&v| v == 2));
    assert_eq!(ground.raw[15 * 16 + 15], 3);
    for fill in [[7.0, 0.0, 2.0, 1.0, 1.0], [-9.0, 0.0, 1.0, 1.0, 1.0]] {
        let mut fresh = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
        file.terrain[0].height_fills = vec![fill];
        assert!(terrain::apply(&file.terrain[0], &mut fresh).is_err());
        assert!(fresh.raw.iter().all(|&v| v == 0));
    }
    let mut fresh = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
    file.terrain[0].height_fills = vec![[0.0, 0.0, 1.0, 1.0, 1.0]];
    file.terrain[0].boundaries.clear();
    assert!(terrain::apply(&file.terrain[0], &mut fresh)
        .unwrap_err()
        .to_string()
        .contains("without a boundary"));
}

#[test]
fn terrain_query_window_rejects_noncentered_sizes_without_mutating_heights() {
    let (_, mut file, _) = fixture();
    let raw = flat_terrain();
    let mut ground = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
    for size in [0, 1, 15, 17] {
        file.terrain[0].grid_size = size;
        assert!(terrain::apply(&file.terrain[0], &mut ground).is_err());
        assert!(ground.raw.iter().all(|&v| v == 0));
    }
    file.terrain[0].grid_size = 8;
    file.terrain[0].height_samples.clear();
    file.terrain[0].boundaries.clear();
    terrain::apply(&file.terrain[0], &mut ground).unwrap();
    assert_eq!(ground.info.grid_size, 16);
    assert!(ground.raw.iter().all(|&v| v == 0));
}

#[test]
fn sparse_world_patch_keeps_donor_records_and_canonical_order() {
    let (table, mut file, bytes) = fixture();
    let donor = rebuild::apply(&bytes, &table, &file).unwrap();
    file.world[0].patch_records = true;
    file.world[0].record_order = vec![("target".into(), 0), ("donor".into(), 0)];
    file.world[0].records[0].name = "new_post".into();
    file.world[0].records[0].transform[9] = 99.0;
    let result = rebuild::apply(&donor, &table, &file).unwrap();
    let chunks = mungefs::content_chunks(mungefs::open(&result).unwrap()).unwrap();
    let world =
        mungefs::world::World::parse(chunks.iter().find(|c| &c.tag == b"wrld").unwrap()).unwrap();
    assert_eq!(
        world
            .instances
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["new_post", "post"]
    );
    assert_eq!(world.instances[0].transform.translation[0], 99.0);
    assert_eq!(world.instances[1].transform.translation[0], 2.0);
    file.world[0].record_order = vec![("donor".into(), 1)];
    assert!(rebuild::apply(&donor, &table, &file)
        .unwrap_err()
        .to_string()
        .contains("out of bounds"));
}

#[test]
fn unknown_donor_fingerprint_fails_closed_but_ps2_uses_no_table() {
    let pc = wrap(&chunk(b"tex_", &chunk(b"FMT_", &[])));
    let error = correction(Path::new("fixture.lvl"), &pc)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unknown pc gameplay source fingerprint"),
        "{error}"
    );
    let ps2 = wrap(&chunk(b"tex_", &chunk(b"INFO", &[0; 24])));
    assert!(correction(Path::new("fixture.lvl"), &ps2)
        .unwrap()
        .is_none());
    let path = std::env::temp_dir().join(format!(
        "openbf-ps2-pass-through-{}.lvl",
        std::process::id()
    ));
    std::fs::write(&path, &ps2).unwrap();
    assert_eq!(read(&path).unwrap(), ps2);
    let (unchanged, donor) = read_with_original(&path).unwrap();
    assert_eq!(unchanged, ps2);
    assert!(donor.is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn only_the_named_hero_pack_skips_the_source_gate() {
    let pc = wrap(&chunk(b"tex_", &chunk(b"FMT_", &[])));
    let pack = Path::new("named-hero-pack.lvl");
    assert!(correction(pack, &pc).is_err());
    exempt_addon(pack);
    assert!(correction(pack, &pc).unwrap().is_none());
    assert!(correction(Path::new("another-pack.lvl"), &pc).is_err());
}

#[test]
fn one_file_under_two_names_takes_the_row_of_its_own_path() {
    let (table, _, _) = fixture();
    let row = |file: &str| -> File {
        serde_json::from_value(json!({"file": file, "sha256": "same"})).unwrap()
    };
    let (eng, uk) = (row("common/eng/common.lvl"), row("common/uk_/common.lvl"));
    let both = || vec![(&table, &eng), (&table, &uk)];
    let picked = same_bytes_by_path(Path::new("/d/_LVL_XBOX/COMMON/UK_/COMMON.LVL"), both());
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].1.file, "common/uk_/common.lvl");
    // A name that says nothing stays ambiguous and is refused by the caller.
    assert_eq!(same_bytes_by_path(Path::new("/d/x.lvl"), both()).len(), 2);
    // A longer name is not this name.
    assert_eq!(
        same_bytes_by_path(Path::new("/d/mycommon/eng/common.lvl"), both()).len(),
        2
    );
}

#[test]
fn generated_correction_schemas_load() {
    let loaded = tables().unwrap();
    assert_eq!(loaded.len(), 5);
    for table in loaded {
        assert!(!table.files.is_empty());
    }
}

/// Every instruction list in all four tables, over the real files where present: each rebuilds its table's SHA-256.
#[test]
fn every_program_rebuilds_its_reference_from_the_real_donor() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let sources = [
        ("bf1", "xbox", root.join("extracted/xbox_bf1")),
        ("bf2", "xbox", root.join("extracted/xbox_bf2")),
        (
            "bf1",
            "pc",
            root.join("PC_swbf1_exe/Star Wars Battlefront (Classic 2004)/GameData/Data/_LVL_PC"),
        ),
        (
            "bf2",
            "pc",
            root.join("PC_swbf2_exe/Star Wars Battlefront II Classic/GameData/data/_lvl_pc"),
        ),
    ];
    let mut rebuilt = 0;
    for (game, platform, source) in sources {
        if !source.is_dir() {
            eprintln!("SKIP: no {game} {platform} source");
            continue;
        }
        let table = tables()
            .unwrap()
            .iter()
            .find(|t| t.game == game && t.platform == platform)
            .unwrap();
        for file in &table.files {
            if file.collision.is_empty() && file.resources.is_empty() {
                continue;
            }
            let path = crate::join_ci(&source, &file.file);
            if !path.is_file() {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(digest(&bytes), file.sha256, "{}", path.display());
            rebuild::apply(&bytes, table, file)
                .unwrap_or_else(|e| panic!("{game} {platform} {}: {e:#}", file.file));
            rebuilt += 1;
        }
    }
    eprintln!("{rebuilt} source files rebuilt");
}

/// Written outright, so nothing can fail before the fingerprint does.
#[test]
fn only_the_table_fingerprint_lets_a_collision_program_through() {
    let programs: program::Programs = serde_json::from_value(json!({
        "schema":2,"reference":"ps2-v1","game":"bf1","platform":"pc","skeleton":[],"route":[],"bank":[],
        "collision":[{"n":"node","b":[0.0,0.0,0.0,1.0,1.0,1.0],"v":[4,1.5,2.5,-0.0],"p":[3,0,0,0]}]
    }))
    .unwrap();
    let target = |sha256: &str| -> Collision {
        serde_json::from_value(
            json!({"scope":[],"name":"mesh","ordinal":0,"program":0,"sha256":sha256}),
        )
        .unwrap()
    };
    let error = program::collision(&programs, &target(&"0".repeat(64)), None).unwrap_err();
    assert!(error.to_string().contains("did not rebuild"), "{error}");
    let leaf = [&[3u8][..], &[0; 6], &[0; 6]].concat();
    let mut info = [1u32, 0, 1, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<u8>>();
    info.extend(
        [0f32, 0.0, 0.0, 1.0, 1.0, 1.0]
            .iter()
            .flat_map(|v| v.to_le_bytes()),
    );
    let position = [1.5f32, 2.5, -0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<u8>>();
    let expected = chunk(
        b"coll",
        &[
            chunk(b"NAME", b"mesh\0"),
            chunk(b"NODE", b"node\0"),
            chunk(b"INFO", &info),
            chunk(b"POSI", &position),
            chunk(b"TREE", &chunk(b"LEAF", &leaf)),
        ]
        .concat(),
    );
    assert_eq!(
        program::collision(&programs, &target(&digest(&expected)), None).unwrap(),
        expected
    );
}

#[test]
fn a_program_that_rebuilds_something_else_is_refused() {
    let table = tables()
        .unwrap()
        .iter()
        .find(|t| t.game == "bf1" && t.platform == "xbox")
        .unwrap();
    let file = table
        .files
        .iter()
        .find(|f| !f.collision.is_empty())
        .unwrap();
    let mut target = file.collision[0].clone();
    target.sha256 = "0".repeat(64);
    let programs = table.programs.as_ref().unwrap();
    let error = program::collision(programs, &target, None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("outside the donor") || error.contains("did not rebuild"),
        "{error}"
    );
}

#[test]
fn model_bounds_keep_vertex_dequantization_and_optional_sphere_semantics() {
    let (table, mut file, _) = fixture();
    file.classes.clear();
    file.world.clear();
    file.primitives.clear();
    file.terrain.clear();
    file.sky.clear();
    file.models = vec![
        serde_json::from_value(json!({"scope":[],"name":"station","ordinal":0,
        "sphere":null,"vis_box":[[-1,-2,-3],[1,2,3]]}))
        .unwrap(),
    ];
    let mut info = vec![0u8; 68];
    let original_vertex_box = [10.0f32, 20.0, 30.0, 40.0, 50.0, 60.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<_>>();
    info[12..36].copy_from_slice(&original_vertex_box);
    let original = wrap(&chunk(
        b"modl",
        &[
            text(b"NAME", "station"),
            chunk(b"INFO", &info),
            chunk(b"SPHR", &[0; 16]),
        ]
        .concat(),
    ));
    let result = rebuild::apply(&original, &table, &file).unwrap();
    let chunks = mungefs::content_chunks(mungefs::open(&result).unwrap()).unwrap();
    let model = mungefs::model::Model::parse(&chunks[0]).unwrap();
    assert_eq!(model.vertex_box.min, [10.0, 20.0, 30.0]);
    assert_eq!(model.vertex_box.max, [40.0, 50.0, 60.0]);
    assert_eq!(model.vis_box.min, [-1.0, -2.0, -3.0]);
    assert_eq!(model.vis_box.max, [1.0, 2.0, 3.0]);
    assert_eq!(model.sphere, None);
    assert_eq!(
        crate::glb::model_sphere(&model),
        [0.0, 0.0, 0.0, 56.0f32.sqrt() * 0.5]
    );
    file.models[0].sphere = Some([1.0, 2.0, 3.0, 9.0]);
    let result = rebuild::apply(&original, &table, &file).unwrap();
    let chunks = mungefs::content_chunks(mungefs::open(&result).unwrap()).unwrap();
    let model = mungefs::model::Model::parse(&chunks[0]).unwrap();
    assert_eq!(model.sphere, Some([1.0, 2.0, 3.0, 9.0]));
}

#[test]
fn public_kaadu_program_restores_exact_reference_root_motion() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let reference = root.join("extracted/bf1/lvl/DATA/_LVL_PS2/SIDE/GUN.LVL");
    let donor = root.join(
        "PC_swbf1_exe/Star Wars Battlefront (Classic 2004)/GameData/Data/_LVL_PC/SIDE/gun.lvl",
    );
    if !reference.is_file() || !donor.is_file() {
        return;
    }
    fn root_motion(bytes: &[u8]) -> Vec<f32> {
        let inner = mungefs::open(bytes).unwrap();
        let banks = mungefs::anim::find_banks(inner).unwrap();
        let bank = banks
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case("rep_walk_kaadu"))
            .unwrap();
        let clips = crate::walker::clips_of(bank, &[("walk_rightfoot_leftfoot", true)]);
        clips[0].as_ref().unwrap().root_z.clone()
    }
    let target = root_motion(&std::fs::read(&reference).unwrap());
    let original = root_motion(&std::fs::read(&donor).unwrap());
    assert_ne!(
        original, target,
        "the supplied donor must exercise the shifted root-motion defect"
    );
    assert_eq!(root_motion(&read(&donor).unwrap()), target);
}

#[test]
fn render_terrain_heights_allow_distant_grid_samples_without_changing_gameplay_heights() {
    let (_, mut file, _) = fixture();
    let raw = flat_terrain();
    let ground = mungefs::terrain::Terrain::parse(&first(&raw)).unwrap();
    let mut heights = vec![0.0; 256];
    file.terrain[0].render_grid_size = Some(16);
    file.terrain[0].render_height_fills = vec![[-8.0, -7.0, 2.0, 2.0, 3.0]];
    terrain::apply_render(&file.terrain[0], &ground, &mut heights).unwrap();
    assert_eq!(&heights[..2], &[3.0, 3.0]);
    assert_eq!(&heights[16..18], &[3.0, 3.0]);
    assert!(ground.raw.iter().all(|&v| v == 0));
    let original = heights.clone();
    file.terrain[0]
        .render_height_fills
        .push([7.0, 8.0, 2.0, 1.0, 1.0]);
    assert!(terrain::apply_render(&file.terrain[0], &ground, &mut heights).is_err());
    assert_eq!(heights, original);
    file.terrain[0].render_height_fills =
        vec![[-8.0, -7.0, 2.0, 2.0, 3.0], [-8.0, -7.0, 1.0, 1.0, 3.0]];
    assert!(terrain::apply_render(&file.terrain[0], &ground, &mut heights).is_err());
    assert_eq!(heights, original);
}
