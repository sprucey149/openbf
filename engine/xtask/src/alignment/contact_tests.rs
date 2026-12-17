//! Contact proxy, group bounds, and absolute active-contact receipt tests.

use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::contact::{
    absolute_contact, analytic_proxy, axis_frame, contact_problems, layer_bodies, proxy_surface,
    ContactSurface,
};
use crate::alignment::port_fixtures::{
    cglb, edit_glb, ktx, ktx_default, remove_key_val, to_ron_val, val, TempDir, V3,
};
use crate::alignment::query_frame::Transform3;
use crate::alignment::scene::{clear_surface_cache, parse_transform_val, Scene};
use crate::alignment::surface::placed;
use crate::json::{self, value::Value, Style};
use std::fs;
use std::path::{Path, PathBuf};

const ID: (usize, usize) = (0, 0);
const FLAT: [V3; 3] = [[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];

fn flat(y: f64) -> [V3; 3] {
    FLAT.map(|p| [p[0], y, p[2]])
}

pub(crate) struct Ct {
    _tmp: TempDir,
    pub roots: [PathBuf; 2],
    pub a: Scene,
    pub b: Scene,
}

fn write_side(root: &Path, raw: &str) {
    let folder = root.join("map");
    let doc = val(
        r#"{"source_game":"bf1","models":["m"],"textures":["noicon"],
        "classes":[{"name":"wall","base":"prop","geometry":"g","collision":[]}],
        "geometries":[{"name":"g","model":"m"}],
        "collision":[{"geometry":"g","glb":"collision/c.glb","prims":[]}],
        "instances":[{"name":"wall","class":"wall","rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0]}],
        "paths":[],"layers":[]}"#,
    );
    fs::write(folder.join("manifest.ron"), to_ron_val(&doc)).unwrap();
    fs::write(folder.join("classes.ron"), raw).unwrap();
}

const RAW: &str = r#"[(name: "wall", base: "prop", props: [])]"#;

impl Ct {
    pub fn new() -> Self {
        let tmp = TempDir::new("contact");
        let roots = [tmp.0.join("ref"), tmp.0.join("src")];
        for root in &roots {
            let folder = root.join("map");
            let m = folder.join("models/m.glb");
            cglb(&m, &FLAT, &[0, 1, 2], Some("OPAQUE"));
            edit_glb(&m, |doc| {
                doc["materials"][0]["name"] = serde_json::json!("noicon")
            });
            fs::create_dir_all(folder.join("textures")).unwrap();
            fs::write(folder.join("textures/noicon.ktx2"), ktx_default()).unwrap();
            cglb(&folder.join("collision/c.glb"), &FLAT, &[0, 1, 2], None);
            fs::create_dir_all(root.join("common_bf1")).unwrap();
            fs::write(
                root.join("common_bf1/common.ron"),
                "(models: [], textures: [])",
            )
            .unwrap();
            write_side(root, RAW);
        }
        cglb(
            &roots[0].join("map/models/m.glb"),
            &flat(5.),
            &[0, 1, 2],
            None,
        );
        clear_surface_cache();
        let a = Scene::load(&roots[0], "map", true).unwrap();
        let b = Scene::load(&roots[1], "map", false).unwrap();
        Self {
            _tmp: tmp,
            roots,
            a,
            b,
        }
    }

    fn model(&self, side: usize) -> PathBuf {
        self.roots[side].join("map/models/m.glb")
    }

    fn collision(&self, side: usize) -> PathBuf {
        self.roots[side].join("map/collision/c.glb")
    }

    pub fn contact(&mut self) -> Value {
        let path = self.model(1);
        absolute_contact(&mut self.a, &mut self.b, ID, &[path], 0.01, 10000).to_value()
    }

    fn set_prims(scene: &mut Scene, glb: Option<&str>, prims: Value) {
        let entry = &mut scene.collisions.get_mut("g").unwrap().1;
        if glb.is_none() {
            entry.set("glb", Value::Null);
        }
        entry.set("prims", prims);
    }

    fn rotate(scene: &mut Scene, id: (usize, usize), rotation: &str) {
        let mut inst = scene.get_instance(id).unwrap().clone();
        inst.set("rotation", val(rotation));
        scene.set_instance(id, inst);
    }
}

fn status(row: &Value) -> String {
    row.get("status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn contact_surface_extras(path: &Path) {
    edit_glb(path, |doc| {
        doc["meshes"][0]["extras"] = serde_json::json!({"contact_surface": true})
    });
}

fn write_triangles(path: &Path, vertices: &[V3]) {
    let indices: Vec<u32> = (0..vertices.len() as u32).collect();
    cglb(path, vertices, &indices, None);
}

#[test]
fn collision_fit_and_gap_basics() {
    let mut t = Ct::new();
    let receipt = t.contact();
    assert_eq!(
        status(&receipt),
        "pass",
        "{}",
        json::to_string(&receipt, Style::line()).unwrap()
    );
    assert_eq!(contact_problems(&receipt, 0.01), Vec::<String>::new());
    assert_eq!(certificate_problems(&receipt, 0.01), Vec::<String>::new());
    let upper = receipt
        .get("residual_increase_certified_upper_m")
        .and_then(Value::as_f64)
        .unwrap();
    assert!(upper <= 0.01);

    let mut t = Ct::new();
    cglb(&t.model(1), &flat(2.), &[0, 1, 2], None);
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn analytic_proxies_and_axis_frame() {
    assert!(axis_frame(&Transform3 {
        rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    }));
    let (box_tris, box_err) = analytic_proxy("box", [1.0, 1.0, 1.0], 0.001).unwrap();
    assert_eq!(box_tris.len(), 12);
    assert_eq!(box_err, 0.0);
    let (cyl_tris, cyl_err) = analytic_proxy("cylinder", [1.0, 2.0, 1.0], 0.001).unwrap();
    assert!(!cyl_tris.is_empty() && cyl_err <= 0.001);
    let (sph_tris, sph_err) = analytic_proxy("sphere", [1.0, 1.0, 1.0], 0.01).unwrap();
    assert!(!sph_tris.is_empty() && sph_err <= 0.01);
}

#[test]
fn vehicle_mask_body_is_retained_but_not_in_actual_world_contact_union() {
    let mut t = Ct::new();
    let prim = val(r#"[{"name":"vehicle","kind":"box","mask":2,"dims":[3,1,3],
        "rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0,10,0]}]"#);
    for scene in [&mut t.a, &mut t.b] {
        Ct::set_prims(scene, Some("collision/c.glb"), prim.clone());
    }
    let surface = ContactSurface::build(&t.a, ID, true).unwrap();
    assert!(!surface.catalog.last().unwrap().runtime_built());
    assert_eq!(surface.catalog.len(), 2);
    assert!(!surface.patches.is_empty());
    assert!(surface.mesh.is_some());
    cglb(
        &t.model(1),
        &[[-3., 11., -3.], [3., 11., -3.], [-3., 11., 3.]],
        &[0, 1, 2],
        None,
    );
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn missing_binding_and_partial_alpha_fail_closed() {
    let mut t = Ct::new();
    edit_glb(&t.model(1), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("noicon")
    });
    t.b.doc.set("textures", val("[]"));
    assert_eq!(status(&t.contact()), "unmeasured");

    let mut t = Ct::new();
    edit_glb(&t.model(1), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("noicon");
        doc["materials"][0]["alphaMode"] = serde_json::json!("MASK");
    });
    fs::write(
        t.roots[1].join("map/textures/noicon.ktx2"),
        ktx([0, 255, 0, 255], 255, 64),
    )
    .unwrap();
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn camera_fading_lifetime_or_unproved_query_frame_fail_closed() {
    let mut t = Ct::new();
    Ct::rotate(&mut t.b, ID, "[[10,0,-6],[0,1,0],[6,0,10]]");
    assert_eq!(status(&t.contact()), "unmeasured");
    Ct::rotate(&mut t.b, ID, "[[1,0,0],[0,1,0],[0,0,1]]");
    write_side(&t.roots[1], r#"[(name: "other", base: "prop", props: [])]"#);
    t.b = Scene::load(&t.roots[1], "map", false).unwrap();
    assert!(
        !t.b.borrow_lifetime_typed(&t.b.get_instance(ID).unwrap().clone())
            .eligible
    );
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn nontrivial_rigid_placement_can_be_proved_with_interval_query_frames() {
    let mut t = Ct::new();
    for scene in [&mut t.a, &mut t.b] {
        Ct::rotate(scene, ID, "[[0.8,0,-0.6],[0,1,0],[0.6,0,0.8]]");
    }
    let row = t.contact();
    assert_eq!(
        status(&row),
        "pass",
        "{}",
        json::to_string(&row, Style::line()).unwrap()
    );
    assert_eq!(contact_problems(&row, 0.01), Vec::<String>::new());
}

#[test]
fn source_contact_policy_allows_a_small_exact_contact_model() {
    let mut t = Ct::new();
    let small = [[0., 0., 0.], [2., 0., 0.], [0., 0., 2.]];
    for side in 0..2 {
        cglb(&t.model(side), &small, &[0, 1, 2], None);
        cglb(&t.collision(side), &small, &[0, 1, 2], None);
    }
    contact_surface_extras(&t.model(1));
    clear_surface_cache();
    assert_eq!(status(&t.contact()), "pass");
}

#[test]
fn complete_rotated_cylinder_proxy_can_certify_opaque_donor_art() {
    let mut t = Ct::new();
    let prim = val(
        r#"{"name":"pipe","kind":"cylinder","mask":17,"dims":[0.25,1.5,0.0],
        "rotation":[[0.8,0,-0.6],[0,1,0],[0.6,0,0.8]],"translation":[0,0,0]}"#,
    );
    let frame = parse_transform_val(&prim).unwrap();
    for scene in [&mut t.a, &mut t.b] {
        Ct::set_prims(scene, None, Value::Arr(vec![prim.clone()]));
    }
    let (triangles, _error) = analytic_proxy("cylinder", [0.25, 1.5, 0.0], 0.00144).unwrap();
    let vertices: Vec<V3> = triangles
        .iter()
        .flatten()
        .map(|p| placed(*p, &frame))
        .collect();
    write_triangles(&t.model(1), &vertices);
    contact_surface_extras(&t.model(1));
    let row = t.contact();
    assert_eq!(
        status(&row),
        "pass",
        "{}",
        json::to_string(&row, Style::line()).unwrap()
    );
    assert_eq!(contact_problems(&row, 0.01), Vec::<String>::new());
    let error = row
        .get("analytic_proxy_error_m")
        .and_then(Value::as_f64)
        .unwrap();
    assert!(error > 0.0 && error < 0.001, "{error}");
}

#[test]
fn ordnance_only_cage_cannot_supply_player_contact_coverage() {
    let mut t = Ct::new();
    let prim = val(
        r#"[{"name":"bolt_only","kind":"box","mask":16.0,"dims":[3.0,1.0,3.0],
        "rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0.0,10.0,0.0]}]"#,
    );
    for scene in [&mut t.a, &mut t.b] {
        Ct::set_prims(scene, Some("collision/c.glb"), prim.clone());
    }
    let (proxy, _error, _catalog, _frames) = proxy_surface(&t.a, ID, 0.01).unwrap();
    let points: Vec<V3> = proxy.triangles.iter().flatten().copied().collect();
    write_triangles(&t.model(1), &points);
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn every_matching_placement_contributes_to_the_worst_budget() {
    let mut t = Ct::new();
    for scene in [&mut t.a, &mut t.b] {
        let mut inst = scene.get_instance(ID).unwrap().clone();
        inst.set("name", Value::Str("far_instance".into()));
        inst.set("translation", val("[200000.0,0.0,0.0]"));
        scene.set_instance((1, 0), inst);
    }
    let row = t.contact();
    assert_eq!(status(&row), "unmeasured");
    let reason = row
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        reason.contains("consume absolute contact budget"),
        "{reason}"
    );
}

#[test]
fn a_new_model_file_invalidates_a_cached_contact_certificate() {
    let mut t = Ct::new();
    assert_eq!(status(&t.contact()), "pass");
    cglb(&t.model(1), &flat(4.), &[0, 1, 2], None);
    assert_eq!(status(&t.contact()), "unmeasured");
}

#[test]
fn layer_order_and_case_match_actual_runtime() {
    let bodies: Vec<(String, u8)> = [("collisionmesh", 0), ("a", 0), ("b", 2)]
        .iter()
        .map(|(n, m)| (n.to_string(), *m))
        .collect();
    let props = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    };
    assert_eq!(
        layer_bodies(&bodies, &props(&[("soldier", "a")]), "soldier"),
        [false, true, false]
    );
    assert_eq!(
        layer_bodies(&bodies, &props(&[("Soldier", "a")]), "soldier"),
        [true, true, false]
    );
    let three = props(&[
        ("soldier", "a"),
        ("soldier", "clear"),
        ("soldier", "collisionmesh"),
    ]);
    assert_eq!(
        layer_bodies(&bodies, &three, "soldier"),
        [true, false, false]
    );
    assert_eq!(
        layer_bodies(&bodies, &props(&[("vehicle_only", "a")]), "ordnance"),
        [true, false, false]
    );
}

#[test]
fn receipt_cannot_omit_catalog_or_numeric_guard() {
    let mut t = Ct::new();
    let mut row = t.contact();
    row.set("body_catalog", val("[]"));
    assert!(!contact_problems(&row, 0.01).is_empty());
    let mut row = t.contact();
    remove_key_val(&mut row, "numeric_guard_m");
    assert!(!contact_problems(&row, 0.01).is_empty());
}

#[test]
fn contact_group_class_validation_rules() {
    // Unresolved class elsewhere fails the contact group.
    let mut t = Ct::new();
    for scene in [&mut t.a, &mut t.b] {
        let mut inst = scene.get_instance(ID).unwrap().clone();
        inst.set("class", Value::Str("missing_class".into()));
        scene.set_instance((0, 1), inst);
    }
    let row = t.contact();
    assert_eq!(status(&row), "unmeasured");
    assert_eq!(
        row.get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        "unresolved placed class missing_class"
    );

    // Placement without class key is skipped by the contact group.
    let mut t = Ct::new();
    for scene in [&mut t.a, &mut t.b] {
        let mut inst = scene.get_instance(ID).unwrap().clone();
        remove_key_val(&mut inst, "class");
        scene.set_instance((0, 1), inst);
    }
    assert_eq!(status(&t.contact()), "pass");

    // Non-string class elsewhere fails the contact group.
    let mut t = Ct::new();
    for scene in [&mut t.a, &mut t.b] {
        let mut inst = scene.get_instance(ID).unwrap().clone();
        inst.set("class", Value::Int(7));
        scene.set_instance((0, 1), inst);
    }
    let row = t.contact();
    assert_eq!(status(&row), "unmeasured");
    assert_eq!(
        row.get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        "instance class is not a string"
    );
}
