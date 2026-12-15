//! Ports of scripts/tests/test_render_gpu_bounds.py, one test per Python case.

use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::fingerprint::digest;
use crate::alignment::gpu_identity::{bounds_problems, envelope_problems, scene_bounds_problems};
use crate::alignment::port_fixtures::{arr_mut, at_mut, pj, remove_key};
use crate::version::py_json::PyJson;

fn up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1) // math.nextafter(x, inf) for positive finite x
}

fn f(x: f64) -> String {
    format!("{x:?}")
}

fn envelope() -> PyJson {
    pj(&format!(
        r#"{{"local_coordinate_extent_m":6.0,"translation_extent_m":10.0,"matrix_row_sum":1.0,"error_m":{}}}"#,
        f(up(32.0 * 2f64.powi(-23) * 17.0))
    ))
}

fn receipt() -> PyJson {
    let row = PyJson::obj_ord([
        ("identity", pj("[0,0]")),
        ("reference", envelope()),
        ("source", envelope()),
        ("stretch_upper", PyJson::Float(1.000001)),
    ]);
    let err = row
        .get("reference")
        .unwrap()
        .get("error_m")
        .unwrap()
        .clone();
    let rows = PyJson::Arr(vec![row]);
    PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str("pass".into())),
        ("complete", PyJson::Bool(true)),
        (
            "method",
            PyJson::Str("all_static_placement_roundoff_envelopes".into()),
        ),
        ("reference_error_m", err.clone()),
        ("source_error_m", err),
        ("stretch_upper", PyJson::Float(1.000001)),
        ("placement_ids", pj("[[0,0]]")),
        ("inputs_sha256", PyJson::Str(digest(&rows).unwrap())),
        ("placements", rows),
    ])
}

pub(crate) fn certificate() -> PyJson {
    let exact = || {
        pj(
            r#"{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0}"#,
        )
    };
    PyJson::obj_ord([
        ("status", PyJson::Str("pass".into())),
        ("complete", PyJson::Bool(true)),
        (
            "method",
            PyJson::Str("placed_object_bidirectional_hausdorff".into()),
        ),
        ("stretch_upper", PyJson::Float(1.000001)),
        ("reference_to_source", exact()),
        ("source_to_reference", exact()),
        ("world_gpu_bounds", receipt()),
    ])
}

// test_complete_world_bounds_and_child_budget
#[test]
fn complete_world_bounds_and_child_budget() {
    let mut value = certificate();
    assert_eq!(certificate_problems(&value, 0.01), Vec::<String>::new());
    let child = pj(
        r#"{"status":"pass","complete":true,"method":"continuous_directed_hausdorff",
        "maximum_observed_m":0.0099,"certified_upper_m":0.0099,"cells":1}"#,
    );
    value.set("reference_to_source", child);
    assert!(!certificate_problems(&value, 0.01).is_empty());
}

// test_missing_bound_and_understated_stretch_fail
#[test]
fn missing_bound_and_understated_stretch_fail() {
    let mut value = certificate();
    remove_key(&mut value, "world_gpu_bounds");
    assert!(!certificate_problems(&value, 0.01).is_empty());
    let mut value = certificate();
    value.set("stretch_upper", PyJson::Float(1.0));
    assert!(!certificate_problems(&value, 0.01).is_empty());
}

// test_nonfinite_or_bool_and_underreported_maxima_fail
#[test]
fn nonfinite_or_bool_and_underreported_maxima_fail() {
    for key in ["reference_error_m", "source_error_m", "stretch_upper"] {
        for value in [
            PyJson::Float(f64::NAN),
            PyJson::Float(f64::INFINITY),
            PyJson::Bool(true),
        ] {
            let mut r = receipt();
            r.set(key, value);
            assert!(!bounds_problems(&r, 0.01).is_empty(), "{key}");
        }
    }
    for key in ["reference_error_m", "stretch_upper"] {
        let mut r = receipt();
        r.set(
            key,
            PyJson::Float(if key == "stretch_upper" { 1.0 } else { 0.0 }),
        );
        assert!(!bounds_problems(&r, 0.01).is_empty(), "{key}");
    }
}

// test_placement_identity_must_be_nonempty_unique_and_typed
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
        r.set("placement_ids", pj(ids));
        assert!(!bounds_problems(&r, 0.01).is_empty(), "{ids}");
    }
}

// test_rehashed_underreported_envelope_still_fails
#[test]
fn rehashed_underreported_envelope_still_fails() {
    let mut r = receipt();
    at_mut(&mut arr_mut(&mut r, &["placements"])[0], &["source"])
        .set("error_m", PyJson::Float(0.0));
    let rows = r.get("placements").unwrap().clone();
    r.set("inputs_sha256", PyJson::Str(digest(&rows).unwrap()));
    assert!(!bounds_problems(&r, 0.01).is_empty());
}

// test_overflowing_envelope_fails_closed
#[test]
fn overflowing_envelope_fails_closed() {
    let mut data = envelope();
    data.set("matrix_row_sum", PyJson::Float(2f64.powi(120)));
    data.set("local_coordinate_extent_m", PyJson::Float(32.0));
    data.set("error_m", PyJson::Float(2f64.powi(127)));
    assert!(!envelope_problems(&data).is_empty());
}

// test_scene_bound_checks_every_candidate_and_sum
#[test]
fn scene_bound_checks_every_candidate_and_sum() {
    let mut value = PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str("pass".into())),
        ("complete", PyJson::Bool(true)),
        (
            "method",
            PyJson::Str("eligible_scene_candidate_envelopes".into()),
        ),
        ("reference_own", envelope()),
        ("source_own", envelope()),
        ("reference_targets", PyJson::Arr(vec![envelope()])),
        ("source_targets", PyJson::Arr(vec![envelope(), envelope()])),
    ]);
    {
        let t = &mut arr_mut(&mut value, &["source_targets"])[1];
        t.set("translation_extent_m", PyJson::Float(100.0));
        t.set("error_m", PyJson::Float(up(32.0 * 2f64.powi(-23) * 107.0)));
    }
    let num = |v: &mut PyJson, keys: &[&str]| match at_mut(v, keys) {
        PyJson::Float(x) => *x,
        _ => panic!("not a float"),
    };
    let own = num(&mut value, &["reference_own", "error_m"]);
    let tgt = num(
        &mut arr_mut(&mut value, &["source_targets"])[1],
        &["error_m"],
    );
    let src_own = num(&mut value, &["source_own", "error_m"]);
    let ref_tgt = num(
        &mut arr_mut(&mut value, &["reference_targets"])[0],
        &["error_m"],
    );
    value.set("forward_error_m", PyJson::Float(own + tgt));
    value.set("reverse_error_m", PyJson::Float(src_own + ref_tgt));
    assert_eq!(scene_bounds_problems(&value), Vec::<String>::new());
    value.set("forward_error_m", PyJson::Float(2.0 * own));
    assert!(!scene_bounds_problems(&value).is_empty());
}
