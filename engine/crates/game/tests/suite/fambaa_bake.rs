//! Card FAMB-1 (data-gated): BF1 Naboo Plains' Gungan fambaas, baked from
//! `NAB/NAB1_H.LVL` the way `scripts/rebake.sh` bakes them (the classes and
//! vehicle bakes filtered to the two fambaa classes and what they reach,
//! the effects bake with its `Shield` records), read back through `ClassDb`
//! and the vehicle manifest (`analysis/plan/FAMBAA.md`,
//! `analysis/re-fambaa-shield.md`).

use game::classdb::ClassDb;
use std::path::{Path, PathBuf};

const SHIELD: &str = "nab_bldg_fambaa_shield";
const GENERATOR: &str = "nab_bldg_fambaa_generator";
const SHIELD_WEAPON: &str = "nab_weap_bldg_fambaa_shield";
const GENERATOR_WEAPON: &str = "nab_weap_bldg_fambaa_generator";

fn lvl() -> Option<PathBuf> {
    let p = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../extracted/bf1/lvl/DATA/_LVL_PS2/NAB/NAB1_H.LVL"
    ));
    if p.exists() {
        Some(p)
    } else {
        eprintln!("SKIP: {} not present", p.display());
        None
    }
}

fn only() -> Vec<String> {
    vec![SHIELD.to_owned(), GENERATOR.to_owned()]
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("openbf-famb-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn drop_scratch(d: &Path) {
    if std::env::var_os("OPENBF_KEEP_SCRATCH").is_none() {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn fambaa_bake_classes_hold_the_buildings_turrets_and_weapons() {
    let Some(lvl) = lvl() else { return };
    let dir = scratch("classes");
    let out = dir.join("bf1_nab1_h.ron");
    let baked = bake::classes::bake_classes_only(
        lvl.to_str().unwrap(),
        out.to_str().unwrap(),
        Some(&only()),
    )
    .unwrap();
    let mut names: Vec<&str> = baked.iter().map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, [GENERATOR, SHIELD, GENERATOR_WEAPON, SHIELD_WEAPON]);
    let mut db = ClassDb::default();
    assert_eq!(db.load(&out).unwrap(), 4);
    let p = |class: &str, key: &str| db.prop(class, key).map(str::trim);
    let f = |class: &str, key: &str| db.prop_f32(class, key);
    for (class, weapon, ammo) in [
        (SHIELD, SHIELD_WEAPON, "2"),
        (GENERATOR, GENERATOR_WEAPON, "0"),
    ] {
        assert_eq!(
            db.engine_base(class),
            Some("commandarmedanimatedbuilding"),
            "{class}"
        );
        assert_eq!(f(class, "MaxHealth"), Some(10000.0), "{class}");
        // TURRET1 (RE 2): a self-piloted seat no one controls, firing on its own.
        assert_eq!(p(class, "PilotType"), Some("self"), "{class}");
        assert_eq!(p(class, "Controllable"), Some("0"), "{class}");
        assert_eq!(p(class, "AutoFire"), Some("1"), "{class}");
        assert_eq!(p(class, "TurretNodeName"), Some("hp_fire"), "{class}");
        assert_eq!(p(class, "WeaponName"), Some(weapon), "{class}");
        assert_eq!(p(class, "WeaponAmmo"), Some(ammo), "{class}");
        // Recorded for FAMB-2: neither class authors a death blast.
        assert_eq!(
            game::vehicle_class::explosion_name(&db, class),
            None,
            "{class}"
        );
        eprintln!(
            "{class}: ExplosionName {:?}, AnimationName {:?}, YawLimits {:?}",
            game::vehicle_class::explosion_name(&db, class),
            p(class, "AnimationName"),
            p(class, "YawLimits")
        );
    }
    // Only the generator turns, between 150 and 210 degrees.
    assert_eq!(p(GENERATOR, "YawLimits"), Some("150.0 210.0"));
    assert_eq!(p(SHIELD, "YawLimits"), Some("0.0 0.0"));

    // The shield weapon: the dome's pool and its 60 x 30 size.
    assert_eq!(db.engine_base(SHIELD_WEAPON), Some("shield"));
    assert_eq!(f(SHIELD_WEAPON, "MaxShield"), Some(100000.0));
    assert_eq!(f(SHIELD_WEAPON, "AddShield"), Some(-100000.0));
    assert_eq!(p(SHIELD_WEAPON, "ShieldRadius"), Some("60.0 30.0"));
    assert_eq!(p(SHIELD_WEAPON, "ShieldEffect"), Some("fambaa_shield"));
    // The generator's: a repair ray at 50 m that feeds buildings.
    assert_eq!(db.engine_base(GENERATOR_WEAPON), Some("repair"));
    assert_eq!(f(GENERATOR_WEAPON, "LockOnRange"), Some(50.0));
    assert_eq!(p(GENERATOR_WEAPON, "BuildingAmmo"), Some("1"));
    for (weapon, clip) in [(SHIELD_WEAPON, "1"), (GENERATOR_WEAPON, "0")] {
        assert_eq!(p(weapon, "RoundsPerClip"), Some(clip), "{weapon}");
        assert_eq!(f(weapon, "ShotDelay"), Some(0.1), "{weapon}");
        assert_eq!(p(weapon, "TriggerSingle"), Some("0"), "{weapon}");
    }
    drop_scratch(&dir);
}

/// The texture file names (up to the first '.') under every `textures`
/// directory below `root`, except `skip`'s.
fn texture_names(root: &Path, skip: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p == skip || !p.is_dir() {
            continue;
        }
        if p.file_name().is_some_and(|n| n == "textures") {
            for t in std::fs::read_dir(&p).unwrap().flatten() {
                let n = t.file_name().to_string_lossy().into_owned();
                let stem = n.split('.').next().unwrap_or_default().to_ascii_lowercase();
                out.push((stem, t.path()));
            }
        } else {
            texture_names(&p, skip, out);
        }
    }
}

#[test]
fn fambaa_bake_vehicles_hold_only_the_two_fambaas_with_skin_node_and_collision() {
    let Some(lvl) = lvl() else { return };
    let dir = scratch("vehicles");
    let v = bake::vehicle::bake_vehicles_only(
        lvl.to_str().unwrap(),
        dir.to_str().unwrap(),
        None,
        Some(&only()),
    )
    .unwrap();
    let back: manifest::VehicleManifest =
        ron::from_str(&std::fs::read_to_string(dir.join("vehicles.ron")).unwrap()).unwrap();
    assert_eq!(back, v);
    let mut classes: Vec<&str> = v.vehicles.iter().map(|x| x.class.name.as_str()).collect();
    classes.sort_unstable();
    assert_eq!(classes, [GENERATOR, SHIELD]);
    assert!(v.droidekas.is_empty());
    for x in &v.vehicles {
        let name = &x.class.name;
        assert_eq!(
            x.class.geometry.as_deref(),
            Some("nab1_walk_fambaa"),
            "{name}"
        );
        let a = x
            .animated
            .as_ref()
            .unwrap_or_else(|| panic!("{name}: no skin"));
        assert_eq!(a.bank, "nab_walk_fambaa");
        assert_eq!(a.idle.as_deref(), Some("fambaa_idle"));
        assert_eq!(a.death.as_deref(), Some("fambaa_death"));
        let hp = x
            .class
            .hardpoints
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("hp_fire"))
            .unwrap_or_else(|| panic!("{name}: no hp_fire"));
        eprintln!("{name}: hp_fire at {:?} (bind pose, model space)", hp.pos);
        assert!(hp.pos[1] > 10.0 && hp.pos[1] < 12.0, "{:?}", hp.pos);
        assert!(x.walker.is_none() && x.flyer.is_none() && x.hover.is_none());
        // The skin GLB carries both clips by their authored names.
        let glb = gltf::Gltf::open(dir.join("walkers").join(format!("{}.glb", a.skin))).unwrap();
        let clips: Vec<String> = glb
            .animations()
            .filter_map(|c| c.name().map(str::to_owned))
            .collect();
        assert!(clips.contains(&"fambaa_idle".to_owned()), "{clips:?}");
        assert!(clips.contains(&"fambaa_death".to_owned()), "{clips:?}");
    }
    let geometry = &v.geometries[0];
    assert_eq!(v.geometries.len(), 1);
    let lods: Vec<&str> = geometry.lods.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(lods, ["LOD0", "LOWD"]);
    let prims: Vec<&str> = v
        .collision
        .iter()
        .flat_map(|c| c.prims.iter().map(|p| p.name.as_str()))
        .collect();
    assert!(prims.contains(&"p_collision12"), "{prims:?}");
    eprintln!("{} collision prims: {prims:?}", prims.len());

    // Every BF1 map stacks side_bf1/vehicles/* texture dirs in sorted order,
    // nab1_h first of all but `gun`/`imp`/`cis`/`all`: none of the bake's
    // textures may shadow another side_bf1 dir's.
    let side = game::assets::baked_root().join("side_bf1");
    if !side.is_dir() {
        eprintln!("SKIP texture check: no baked side_bf1");
    } else {
        let mut others = Vec::new();
        texture_names(&side, &side.join("vehicles/nab1_h"), &mut others);
        let fx = scratch("fx");
        bake::effects::bake_side_shielded(lvl.to_str().unwrap(), fx.to_str().unwrap(), "bf1")
            .unwrap();
        let mut ours = Vec::new();
        texture_names(&dir, Path::new(""), &mut ours);
        texture_names(&fx, Path::new(""), &mut ours);
        others.retain(|(_, p)| !p.starts_with(side.join("effects/nab1_h")));
        assert!(!ours.is_empty());
        for (n, p) in &ours {
            let clash: Vec<_> = others.iter().filter(|(o, _)| o == n).collect();
            assert!(
                clash.is_empty(),
                "{}: shares a name with {clash:?}",
                p.display()
            );
        }
        eprintln!(
            "{} baked textures against {} in other side_bf1 dirs: no shared name",
            ours.len(),
            others.len()
        );
        drop_scratch(&fx);
    }
    drop_scratch(&dir);
}
