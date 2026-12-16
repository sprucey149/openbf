//! Tests for world GPU roundoff envelopes and scene bounds receipts.

use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::fingerprint::digest_val;
use crate::alignment::gpu_identity::{
    bounds_problems_val, envelope_problems_val, scene_bounds_problems_val,
};
use crate::alignment::port_fixtures::{arr_mut_val, at_mut_val, remove_key_val, val};
use crate::json::value::Value;

fn up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1)
}

fn envelope() -> Value {
    val(&format!(
        r#"{{"local_coordinate_extent_m":6.0,"translation_extent_m":10.0,"matrix_row_sum":1.0,"error_m":{:?}}}"#,
        up(32.0 * 2f64.powi(-23) * 17.0)
    ))
}

fn receipt() -> Value {
    let row = Value::obj([
        ("identity", val("[0,0]")),
        ("reference", envelope()),
        ("source", envelope()),
        ("stretch_upper", Value::Float(1.000001)),
    ]);
    let err = row
        .get("reference")
        .unwrap()
        .get("error_m")
        .unwrap()
        .clone();
    let rows = Value::Arr(vec![row]);
    Value::obj([
        ("schema", Value::Int(1)),
        ("status", Value::Str("pass".into())),
        ("complete", Value::Bool(true)),
        (
            "method",
            Value::Str("all_static_placement_roundoff_envelopes".into()),
        ),
        ("reference_error_m", err.clone()),
        ("source_error_m", err),
        ("stretch_upper", Value::Float(1.000001)),
        ("placement_ids", val("[[0,0]]")),
        ("inputs_sha256", Value::Str(digest_val(&rows).unwrap())),
        ("placements", rows),
    ])
}

pub(crate) fn certificate_val() -> Value {
    let exact = || {
        val(
            r#"{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0}"#,
        )
    };
    Value::obj([
        ("status", Value::Str("pass".into())),
        ("complete", Value::Bool(true)),
        (
            "method",
            Value::Str("placed_object_bidirectional_hausdorff".into()),
        ),
        ("stretch_upper", Value::Float(1.000001)),
        ("reference_to_source", exact()),
        ("source_to_reference", exact()),
        ("world_gpu_bounds", receipt()),
    ])
}

fn cert_problems(v: &Value, tol: f64) -> Vec<String> {
    certificate_problems(v, tol)
}

#[test]
fn complete_world_bounds_and_child_budget() {
    let mut value = certificate_val();
    assert_eq!(cert_problems(&value, 0.01), Vec::<String>::new());
    let child = val(
        r#"{"status":"pass","complete":true,"method":"continuous_directed_hausdorff",
        "maximum_observed_m":0.0099,"certified_upper_m":0.0099,"cells":1}"#,
    );
    value.set("reference_to_source", child);
    assert!(!cert_problems(&value, 0.01).is_empty());
}

#[test]
fn missing_bound_and_understated_stretch_fail() {
    let mut value = certificate_val();
    remove_key_val(&mut value, "world_gpu_bounds");
    assert!(!cert_problems(&value, 0.01).is_empty());
    let mut value = certificate_val();
    value.set("stretch_upper", Value::Float(1.0));
    assert!(!cert_problems(&value, 0.01).is_empty());
}

#[test]
fn nonfinite_or_bool_and_underreported_maxima_fail() {
    for key in ["reference_error_m", "source_error_m", "stretch_upper"] {
        for value in [
            Value::Float(f64::NAN),
            Value::Float(f64::INFINITY),
            Value::Bool(true),
        ] {
            let mut r = receipt();
            r.set(key, value);
            assert!(!bounds_problems_val(&r, 0.01).is_empty(), "{key}");
        }
    }
    for key in ["reference_error_m", "stretch_upper"] {
        let mut r = receipt();
        r.set(
            key,
            Value::Float(if key == "stretch_upper" { 1.0 } else { 0.0 }),
        );
        assert!(!bounds_problems_val(&r, 0.01).is_empty(), "{key}");
    }
}

#[test]
fn placement_identity_must_be_nonempty_unique_and_typed() {
    for ids in [
        "[]",
        "[[0,0],[0,0]]",
        "[[true,0]]",
        "[[0,-1]]",
        r#"[[0,"0"]]"#,
    ] {
        let mut r = receipt();
        r.set("placement_ids", val(ids));
        assert!(!bounds_problems_val(&r, 0.01).is_empty(), "{ids}");
    }
}

#[test]
fn rehashed_underreported_envelope_still_fails() {
    let mut r = receipt();
    at_mut_val(&mut arr_mut_val(&mut r, &["placements"])[0], &["source"])
        .set("error_m", Value::Float(0.0));
    let rows = r.get("placements").unwrap().clone();
    r.set("inputs_sha256", Value::Str(digest_val(&rows).unwrap()));
    assert!(!bounds_problems_val(&r, 0.01).is_empty());
}

#[test]
fn overflowing_envelope_fails_closed() {
    let mut data = envelope();
    data.set("matrix_row_sum", Value::Float(2f64.powi(120)));
    data.set("local_coordinate_extent_m", Value::Float(32.0));
    data.set("error_m", Value::Float(2f64.powi(127)));
    assert!(!envelope_problems_val(&data).is_empty());
}

#[test]
fn scene_bound_checks_every_candidate_and_sum() {
    let mut value = Value::obj([
        ("schema", Value::Int(1)),
        ("status", Value::Str("pass".into())),
        ("complete", Value::Bool(true)),
        (
            "method",
            Value::Str("eligible_scene_candidate_envelopes".into()),
        ),
        ("reference_own", envelope()),
        ("source_own", envelope()),
        ("reference_targets", Value::Arr(vec![envelope()])),
        ("source_targets", Value::Arr(vec![envelope(), envelope()])),
    ]);
    {
        let t = &mut arr_mut_val(&mut value, &["source_targets"])[1];
        t.set("translation_extent_m", Value::Float(100.0));
        t.set("error_m", Value::Float(up(32.0 * 2f64.powi(-23) * 107.0)));
    }
    let num = |v: &mut Value, keys: &[&str]| match at_mut_val(v, keys) {
        Value::Float(x) => *x,
        _ => panic!("not a float"),
    };
    let own = num(&mut value, &["reference_own", "error_m"]);
    let tgt = num(
        &mut arr_mut_val(&mut value, &["source_targets"])[1],
        &["error_m"],
    );
    let src_own = num(&mut value, &["source_own", "error_m"]);
    let ref_tgt = num(
        &mut arr_mut_val(&mut value, &["reference_targets"])[0],
        &["error_m"],
    );
    value.set("forward_error_m", Value::Float(own + tgt));
    value.set("reverse_error_m", Value::Float(src_own + ref_tgt));
    assert_eq!(scene_bounds_problems_val(&value), Vec::<String>::new());
    value.set("forward_error_m", Value::Float(2.0 * own));
    assert!(!scene_bounds_problems_val(&value).is_empty());
}

// Restored from commit3_tests.rs (dropped in 057b4c46c): one mini bake run
// end to end through camera, GPU bounds, contact, compare_map, probe and sweep.
#[test]
fn gpu_bounds_camera_contact_and_compare_map_pass() {
    use crate::alignment::collision_check::{
        compare_map, continuous_alignment, DEFAULT_TOLERANCE_M,
    };
    use crate::alignment::contact::{
        absolute_contact, contact_problems, layer_bodies, ContactSurface,
    };
    use crate::alignment::gpu_identity::{draw_envelope_typed, group_bounds_typed};
    use crate::alignment::input_stability::to_value;
    use crate::alignment::port_fixtures::{build_mini_bake, TempDir};
    use crate::alignment::probe::measure_map;
    use crate::alignment::scene::{load_surface, Scene};
    use crate::alignment::scene_surface::{
        camera_descriptor_typed, camera_problems_val, camera_visibility_certificate_typed,
    };
    use crate::alignment::sweep::{sweep_objects, sweep_terrain};

    let tmp = TempDir::new("c3_pass");
    let ref_root = tmp.0.join("ref");
    let src_root = tmp.0.join("src");
    build_mini_bake(&ref_root, 3.0, 0.0, false);
    build_mini_bake(&src_root, 3.0, 0.0, false);

    let mut ref_scene = Scene::load(&ref_root, "m1", true).unwrap();
    let mut src_scene = Scene::load(&src_root, "m1", false).unwrap();

    // Camera visibility (a 6 m box does not fade).
    let cam_desc = camera_descriptor_typed(&ref_scene, &ref_scene.instances[0].1).unwrap();
    assert!(!cam_desc.can_fade);
    let cam_cert = camera_visibility_certificate_typed(&ref_scene, &src_scene, (0, 0)).unwrap();
    assert!(camera_problems_val(&to_value(&cam_cert)).is_empty());

    // GPU draw envelope and group bounds.
    let model_path = ref_root.join("m1/models/wall.glb");
    let src_model = src_root.join("m1/models/wall.glb");
    let env =
        draw_envelope_typed(std::slice::from_ref(&model_path), &ref_scene.instances[0].1).unwrap();
    assert!(envelope_problems_val(&to_value(&env)).is_empty());
    let gb = group_bounds_typed(
        &mut ref_scene,
        &mut src_scene,
        (0, 0),
        std::slice::from_ref(&model_path),
        std::slice::from_ref(&src_model),
    )
    .unwrap();
    assert!(bounds_problems_val(&to_value(&gb), DEFAULT_TOLERANCE_M).is_empty());

    // Layer bodies, contact surface and absolute contact
    // (analytic_proxy and axis_frame are covered in contact_tests).
    assert_eq!(
        layer_bodies(&[("a".into(), 1), ("b".into(), 16)], &[], "soldier"),
        vec![true, false]
    );
    let cs = ContactSurface::build(&ref_scene, (0, 0), true).unwrap();
    assert_eq!(cs.catalog.len(), 1);
    assert_eq!(cs.patches.len(), 12);
    assert!(cs.mesh.is_some());

    let abs = absolute_contact(
        &mut ref_scene,
        &mut src_scene,
        (0, 0),
        std::slice::from_ref(&src_model),
        DEFAULT_TOLERANCE_M,
        5000,
    );
    assert_eq!(abs.status(), "pass");
    let abs = abs.to_value();
    assert!(contact_problems(&abs, DEFAULT_TOLERANCE_M).is_empty());
    assert!(certificate_problems(&abs, DEFAULT_TOLERANCE_M).is_empty());

    // compare_map full pass.
    let row = compare_map(
        &ref_root,
        &src_root,
        "m1",
        "src",
        DEFAULT_TOLERANCE_M,
        32,
        5000,
        None,
    )
    .unwrap();
    assert_eq!(row.counts.get("pass"), Some(&1));
    assert_eq!(row.terrain.status, "pass");
    assert_eq!(row.attachment.status, "pass");

    // Source art shifted by 0.20 m: continuous_alignment finds the offender.
    build_mini_bake(&src_root, 3.0, 0.20, false);
    let r_surf = load_surface(&model_path).unwrap();
    let s_surf = load_surface(&src_model).unwrap();
    let ca = continuous_alignment(
        &ref_scene,
        "wall",
        &r_surf,
        &s_surf,
        DEFAULT_TOLERANCE_M,
        5000,
        true,
    )
    .unwrap();
    assert_eq!(ca.status, "offender");

    // Probe and sweep see the shifted offender.
    let probe_row = measure_map(&ref_root, &src_root, "m1", "src", 32, &[]).unwrap();
    assert_eq!(probe_row.counts.get("offender"), Some(&1));
    let mut rs2 = Scene::load(&ref_root, "m1", true).unwrap();
    let mut ss2 = Scene::load(&src_root, "m1", false).unwrap();
    let sw = sweep_objects(&mut rs2, &mut ss2, 32).unwrap();
    assert!(!sw.witnesses.is_empty());
    let st = sweep_terrain(&ref_root, &src_root, "m1");
    assert_eq!(st.status, "pass");
}
