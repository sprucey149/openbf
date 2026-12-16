//! Ports of scripts/tests/test_render_query_frame.py, one test per Python case.

use crate::alignment::contact::analytic_proxy;
use crate::alignment::query_frame::{iv, normalize, query_frame, square, sum_all, Transform3};
use crate::util::repo_root;
use std::collections::HashMap;

fn frame(rotation: [[f64; 3]; 3], translation: [f64; 3]) -> Transform3 {
    Transform3 {
        rotation,
        translation,
    }
}

// test_actual_query_library_versions_and_normalization_chain_are_pinned
#[test]
fn actual_query_library_versions_and_normalization_chain_are_pinned() {
    let root = repo_root();
    let lock = std::fs::read_to_string(root.join("engine/Cargo.lock")).unwrap();
    let mut versions = HashMap::new();
    let mut name = String::new();
    for line in lock.lines() {
        if let Some(v) = line.strip_prefix("name = ") {
            name = v.trim_matches('"').to_owned();
        } else if let Some(v) = line.strip_prefix("version = ") {
            if name == "glam" || name == "nalgebra" {
                assert!(versions
                    .insert(name.clone(), v.trim_matches('"').to_owned())
                    .is_none());
            }
        }
    }
    assert_eq!(versions.get("glam").map(String::as_str), Some("0.30.10"));
    assert_eq!(versions.get("nalgebra").map(String::as_str), Some("0.33.3"));
    assert_eq!(versions.len(), 2);
    let text =
        std::fs::read_to_string(root.join("engine/crates/core/src/collision/shape.rs")).unwrap();
    let body = text.split_once("pub(super) fn isometry_of(").unwrap().1;
    let body = body.split_once("/// Axis-aligned box").unwrap().0;
    for needle in [
        "b.x_axis.normalize_or(Vec3::X)",
        "b.y_axis.normalize_or(Vec3::Y)",
        "b.z_axis.normalize_or(Vec3::Z)",
        "Quat::from_mat3",
        ".normalize();",
        "UnitQuaternion::from_quaternion",
    ] {
        assert!(body.contains(needle), "{needle}");
    }
}

// test_interval_arithmetic_covers_cancellation_and_every_sum_order
#[test]
fn interval_arithmetic_covers_cancellation_and_every_sum_order() {
    let values = [
        iv(1e10).unwrap(),
        iv(1.0).unwrap(),
        iv(-1e10).unwrap(),
        iv(2.0).unwrap(),
    ];
    let interval = sum_all(&values).unwrap();
    assert!(interval.0 <= 0.0);
    assert!(interval.1 >= 3.0);
}

// test_crossing_zero_normalization_squares_outward_and_keeps_zero_lower
#[test]
fn crossing_zero_normalization_squares_outward_and_keeps_zero_lower() {
    let interval = square((-1e-4, 2e-4)).unwrap();
    assert_eq!(interval.0, 0.0);
    assert!(interval.1 >= 2e-4f64.powi(2));
    let normalized = normalize(&[(-1e-4, 2e-4), iv(1.0).unwrap(), iv(0.0).unwrap()]).unwrap();
    assert!(normalized[0].0 < 0.0);
    assert!(normalized[0].1 > 0.0);
    for x in [-1e-4f64, 0.0, 2e-4] {
        let expected = x / (1.0 + x * x).sqrt();
        assert!(normalized[0].0 <= expected);
        assert!(normalized[0].1 >= expected);
    }
}

// test_unsupported_ill_conditioned_query_frames_fail_closed
#[test]
fn unsupported_ill_conditioned_query_frames_fail_closed() {
    let f = frame(
        [[1e-5, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [0.0; 3],
    );
    let err = query_frame(&f, None).unwrap_err().to_string();
    assert!(err.contains("ill-conditioned"), "{err}");
}

// test_identity_and_rotated_frame_bounds_are_small_but_outward
#[test]
fn identity_and_rotated_frame_bounds_are_small_but_outward() {
    for angle in [
        0.0,
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    ] {
        let (c, s) = (f64::cos(angle), f64::sin(angle));
        let f = frame(
            [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]],
            [1.0, 2.0, 3.0],
        );
        let r = query_frame(&f, None).unwrap();
        assert!(r.rotation_error_per_unit > 0.0);
        assert!(r.rotation_error_per_unit < 0.0002);
    }
}

// test_reflection_is_not_mislabelled_as_a_rigid_query_frame
#[test]
fn reflection_is_not_mislabelled_as_a_rigid_query_frame() {
    let f = frame(
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        [0.0; 3],
    );
    assert!(query_frame(&f, None).unwrap().rotation_error_per_unit > 1.0);
}

// test_cylinder_proxy_has_complete_caps_and_proved_radial_error
#[test]
fn cylinder_proxy_has_complete_caps_and_proved_radial_error() {
    let (triangles, error) = analytic_proxy("cylinder", [2.0, 6.0, 0.0], 0.001).unwrap();
    assert!(error <= 0.00101);
    assert!(triangles.iter().any(|t| t.iter().all(|p| p[1] == 3.0)));
    assert!(triangles.iter().any(|t| t.iter().all(|p| p[1] == -3.0)));
    assert_eq!(triangles.len() % 4, 0);
    for t in &triangles {
        for p in t {
            assert!(p[0].hypot(p[2]) <= 2.0 + 1e-12);
        }
    }
}

// test_sphere_proxy_is_closed_and_covers_every_radial_direction
#[test]
fn sphere_proxy_is_closed_and_covers_every_radial_direction() {
    let (triangles, error) = analytic_proxy("sphere", [1.0, 0.0, 0.0], 0.004).unwrap();
    let mut edges: HashMap<[[u64; 3]; 2], usize> = HashMap::new();
    let key = |p: &[f64; 3]| p.map(|v| (v + 0.0).to_bits());
    for t in &triangles {
        for i in 0..3 {
            let (a, b) = (key(&t[i]), key(&t[(i + 1) % 3]));
            let e = if a <= b { [a, b] } else { [b, a] };
            *edges.entry(e).or_default() += 1;
        }
    }
    assert!(edges.values().all(|&n| n == 2));
    assert!(error <= 0.004);
    for t in &triangles {
        for p in t {
            let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!((n - 1.0).abs() < 1e-12);
        }
    }
}

#[test]
fn query_frame_and_ray_frame_bounds() {
    assert_eq!(
        crate::alignment::query_frame::f32_checked(1.5).unwrap(),
        1.5
    );
    assert!(crate::alignment::query_frame::f32_checked(f64::NAN).is_err());

    let inst = Transform3 {
        rotation: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        translation: [10.0, 2.0, -5.0],
    };
    let qf = query_frame(&inst, None).unwrap();
    assert!((qf.rotation_error_per_unit - 3.064397648406898e-5).abs() < 1e-12);
    assert!((qf.translation_error_m - 0.00010200915916070938).abs() < 1e-12);
    assert!(qf.to_receipt().ray_frame_included);

    let bad = Transform3 {
        rotation: [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    };
    assert!(query_frame(&bad, None).is_err());
    assert!(crate::alignment::surface::require_rigid(&bad).is_err());
}
