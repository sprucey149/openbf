//! Ports of SurfaceTests, ContinuousTests, CliScopeTests and LifetimeTests in
//! scripts/tests/test_render_collision_check.py, one test per Python case
//! (SceneTests are in scene_tests.rs).

use crate::alignment::class_inputs::{fnv, ClassInputs};
use crate::alignment::collision_check::REQUIRED_MAPS;
use crate::alignment::collision_cli::{certificate_problems, run_check_with};
use crate::alignment::port_fixtures::{pj, s, TempDir};
use crate::alignment::query_frame::Transform3;
use crate::alignment::scene::merge_named;
use crate::alignment::surface::{
    art_certificate, certify_surface, placed, primitive_distance, primitive_patches,
    primitive_samples, require_rigid, triangle_distance2, triangle_distance_upper, triangle_patch,
    ConvexTarget, PatchDomain, Surface, Tri3, Vec3,
};
use crate::version::py_json::PyJson;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn surf(v: &[Vec3], ix: &[u32]) -> Surface {
    Surface::new(v, ix).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-8
}

fn status(v: &PyJson) -> String {
    s(v, "status")
}

// test_default_gate_requires_the_whole_base_game_catalog
#[test]
fn default_gate_requires_the_whole_base_game_catalog() {
    assert_eq!(REQUIRED_MAPS.iter().collect::<HashSet<_>>().len(), 40);
    assert!(REQUIRED_MAPS.contains(&"bf2_spa1"));
    assert!(REQUIRED_MAPS.contains(&"bf1_bes2"));
}

// test_face_interior_is_not_vertex_distance
#[test]
fn face_interior_is_not_vertex_distance() {
    let s = surf(&[[0., 0., 0.], [10., 0., 0.], [0., 0., 10.]], &[0, 1, 2]);
    assert!(close(s.distance([2., 3., 2.]), 3.0));
    assert!(close(s.distance([2., 0., 2.]), 0.0));
}

// test_nonfinite_geometry_is_rejected
#[test]
fn nonfinite_geometry_is_rejected() {
    let err = Surface::new(&[[0., 0., f64::NAN]], &[0, 0, 0])
        .unwrap_err()
        .to_string();
    assert!(err.contains("nonfinite"), "{err}");
}

// test_degenerate_triangle_and_edge
#[test]
fn degenerate_triangle_and_edge() {
    let tri: Tri3 = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
    assert!(close(triangle_distance2([1., 3., 0.], &tri), 9.0));
    assert!(close(triangle_distance2([3., 0., 0.], &tri), 1.0));
}

// test_hole_with_identical_bounds_is_measured
#[test]
fn hole_with_identical_bounds_is_measured() {
    // A panel has a centre triangle removed; an AABB-only test cannot see it.
    let v = [
        [0., 0., 0.],
        [2., 0., 0.],
        [2., 0., 2.],
        [0., 0., 2.],
        [1., 0., 1.],
    ];
    let full = surf(&v, &[0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4]);
    let gap = surf(&v, &[0, 1, 4, 2, 3, 4, 3, 0, 4]);
    assert_eq!(full.bounds, gap.bounds);
    let p = [1.8, 0., 1.];
    assert_eq!(full.distance(p), 0.0);
    assert!(gap.distance(p) > 0.5);
}

// test_bvh_matches_brute_force
#[test]
fn bvh_matches_brute_force() {
    let v: Vec<Vec3> = (0..120)
        .map(|i| [f64::from(i % 7), f64::from((i * 3) % 5), f64::from(i / 7)])
        .collect();
    let ix: Vec<u32> = (0..120).collect();
    let s = surf(&v, &ix);
    for p in [[0.3, 0.7, 0.5], [9., 4., 9.], [-1., 5., 0.]] {
        let expected = s
            .triangles
            .iter()
            .map(|t| triangle_distance2(p, t))
            .fold(f64::INFINITY, f64::min)
            .sqrt();
        assert!(close(s.distance(p), expected));
    }
}

fn prim(kind: &str, dims: &str, translation: &str) -> PyJson {
    pj(&format!(
        r#"{{"kind":"{kind}","dims":{dims},"rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":{translation}}}"#
    ))
}

// test_primitive_surface_distances_use_full_cylinder_height
#[test]
fn primitive_surface_distances_use_full_cylinder_height() {
    let p = prim("cylinder", "[2,6,0]", "[1,2,3]");
    assert_eq!(primitive_distance([1., 5., 3.], &p).unwrap(), 0.0);
    assert_eq!(primitive_distance([1., 2., 3.], &p).unwrap(), 2.0);
    assert!(close(
        primitive_distance([4., 6., 3.], &p).unwrap(),
        2f64.sqrt()
    ));
}

// test_only_runtime_used_primitive_dimensions_are_validated
#[test]
fn only_runtime_used_primitive_dimensions_are_validated() {
    for (kind, dims) in [("sphere", "[2,-9,-8]"), ("cylinder", "[2,6,-8]")] {
        assert!(!primitive_samples(&prim(kind, dims, "[0,0,0]"))
            .unwrap()
            .is_empty());
    }
    let err = primitive_samples(&prim("box", "[-2,6,8]", "[0,0,0]"))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("invalid collision primitive dimensions"),
        "{err}"
    );
}

// test_nonrigid_transform_is_unmeasured_instead_of_wrong_metres
#[test]
fn nonrigid_transform_is_unmeasured_instead_of_wrong_metres() {
    let tr = Transform3::from_json(&pj(
        r#"{"rotation":[[2,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0]}"#,
    ))
    .unwrap();
    let err = require_rigid(&tr).unwrap_err().to_string();
    assert!(err.contains("nonrigid"), "{err}");
}

// test_named_lookup_matches_runtime_first_definition_wins
#[test]
fn named_lookup_matches_runtime_first_definition_wins() {
    let primary = [
        pj(r#"{"name":"Geo","value":1}"#),
        pj(r#"{"name":"GEO","value":2}"#),
    ];
    let secondary = [pj(r#"{"name":"geo","value":3}"#)];
    let entries = merge_named(&primary, &secondary, "name");
    assert_eq!(
        entries["geo"].get("value").and_then(PyJson::as_i64),
        Some(1)
    );
}

// test_transform_column_convention
#[test]
fn transform_column_convention() {
    let tr = Transform3::from_json(&pj(
        r#"{"rotation":[[0,0,-1],[0,1,0],[1,0,0]],"translation":[10,20,30]}"#,
    ))
    .unwrap();
    assert_eq!(placed([1., 2., 3.], &tr), [13., 22., 29.]);
}

// test_scene_borrowing_certificate_requires_lifetime_evidence
#[test]
fn scene_borrowing_certificate_requires_lifetime_evidence() {
    let proof = pj(
        r#"{"status":"pass","complete":true,"method":"whole_scene_bidirectional_hausdorff",
        "reference_to_source":{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0},
        "source_to_reference":{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0}}"#,
    );
    assert!(!certificate_problems(&proof, 0.01).is_empty());
}

// test_boolean_or_negative_distance_cannot_be_a_hausdorff_bound
#[test]
fn boolean_or_negative_distance_cannot_be_a_hausdorff_bound() {
    let exact = pj(
        r#"{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":false}"#,
    );
    assert!(!certificate_problems(&exact, 0.01).is_empty());
    let mut proof = pj(
        r#"{"status":"pass","complete":true,"method":"continuous_directed_hausdorff",
        "certified_upper_m":-1.0,"cells":1,"certified_patches":1}"#,
    );
    assert!(!certificate_problems(&proof, 0.01).is_empty());
    proof.set("certified_upper_m", PyJson::Bool(false));
    assert!(!certificate_problems(&proof, 0.01).is_empty());
}

/// Python patched target.distance to 0 and closest_triangle to (0, p, face 0).
struct Underreporting(Surface);

impl ConvexTarget for Underreporting {
    fn closest_tri(&self, p: Vec3) -> (f64, Vec3, Tri3) {
        (0.0, p, self.0.triangles[0])
    }
    fn union_bound(&self, tri: &Tri3, tol: f64) -> Option<f64> {
        self.0.triangle_union_bound(tri, tol)
    }
}

// test_outward_bound_does_not_trust_an_underreported_bvh_distance
#[test]
fn outward_bound_does_not_trust_an_underreported_bvh_distance() {
    let target = Underreporting(surf(
        &[[0., 1., 0.], [2., 1., 0.], [0., 1., 2.]],
        &[0, 1, 2],
    ));
    let domain = surf(&[[0., 0., 0.], [2., 0., 0.], [0., 0., 2.]], &[0, 1, 2]);
    // A wrong scalar from an ill-conditioned distance calculation cannot
    // become a proof: the selected target face is still one metre away.
    let result = art_certificate(&domain, &target, 0.1, 10000).unwrap();
    assert_ne!(status(&result), "pass");
}

// test_outward_distance_handles_thin_large_offset_triangle
#[test]
fn outward_distance_handles_thin_large_offset_triangle() {
    let tri: Tri3 = [[1e12, 0., 0.], [1e12 + 1., 0., 0.], [1e12, 1e-12, 0.]];
    let upper = triangle_distance_upper([1e12 + 0.25, 0.25e-12, 0.001], &tri);
    assert!(upper.is_finite());
    assert!(upper >= 0.001);
    assert!(upper < 0.001000001);
}

fn test_patch(tri: Tri3, i: i64) -> crate::alignment::surface::Patch {
    triangle_patch(tri, vec![PyJson::Str("test".into()), PyJson::Int(i)])
}

type NoWitness = fn(Vec3) -> anyhow::Result<(f64, Vec<(String, PyJson)>)>;

// test_late_original_face_witness_precedes_difficult_prefix_subdivision
#[test]
fn late_original_face_witness_precedes_difficult_prefix_subdivision() {
    let patches: Vec<_> = [0., 10.]
        .iter()
        .enumerate()
        .map(|(i, &x)| test_patch([[x, 0., 0.], [x + 1., 0., 0.], [x, 0., 1.]], i as i64))
        .collect();
    let value = |p: Vec3| {
        let delta = f64::max(0., (p[0] - 1.) / 9.);
        Ok((delta, delta, Vec::new()))
    };
    let result = certify_surface(&patches, value, 2., 0.01, 1, None, None::<NoWitness>).unwrap();
    assert_eq!(status(&result), "offender");
    assert_eq!(result.get("cells").and_then(PyJson::as_i64), Some(0));
    assert_eq!(
        result.get("prepass_patches").and_then(PyJson::as_i64),
        Some(2)
    );
}

// test_convex_face_certificate_covers_interior_without_dense_samples
#[test]
fn convex_face_certificate_covers_interior_without_dense_samples() {
    let target = surf(&[[0., 0., 0.], [100., 0., 0.], [0., 0., 100.]], &[0, 1, 2]);
    let result = art_certificate(&target, &target, 0.1, 1).unwrap();
    assert_eq!(status(&result), "pass");
    assert!(
        result
            .get("certified_upper_m")
            .and_then(PyJson::as_f64)
            .unwrap()
            <= 0.1
    );
}

// test_exact_triangle_union_proves_opposite_quad_triangulations
#[test]
fn exact_triangle_union_proves_opposite_quad_triangulations() {
    let points = [
        [0., 0., 0.],
        [100., 0., 0.],
        [100., 0., 100.],
        [0., 0., 100.],
    ];
    let a = surf(&points, &[0, 1, 2, 0, 2, 3]);
    let b = surf(&points, &[0, 1, 3, 1, 2, 3]);
    let result = art_certificate(&a, &b, 0.01, 2).unwrap();
    assert_eq!(status(&result), "pass");
    assert!(
        result
            .get("certified_upper_m")
            .and_then(PyJson::as_f64)
            .unwrap()
            < 1e-6
    );
}

// test_exact_union_does_not_discard_a_small_interior_hole
#[test]
fn exact_union_does_not_discard_a_small_interior_hole() {
    let points = [
        [0., 0., 0.],
        [2., 0., 0.],
        [2., 0., 2.],
        [0., 0., 2.],
        [1., 0., 0.999],
        [1., 0., 1.001],
        [1.001, 0., 1.],
    ];
    // Several target faces cover a square except a small true triangle.
    let target = surf(
        &points,
        &[
            0, 1, 4, 1, 6, 4, 1, 2, 6, 2, 5, 6, 2, 3, 5, 3, 4, 5, 3, 0, 4,
        ],
    );
    assert!(target
        .triangle_union_bound(&[[0., 0., 0.], [2., 0., 0.], [2., 0., 2.]], 0.01)
        .is_none());
}

// test_exact_union_does_not_cover_a_nonplanar_gap
#[test]
fn exact_union_does_not_cover_a_nonplanar_gap() {
    let points = [
        [0., 0.02, 0.],
        [2., 0.02, 0.],
        [2., 0.02, 2.],
        [0., 0.02, 2.],
    ];
    let target = surf(&points, &[0, 1, 3, 1, 2, 3]);
    assert!(target
        .triangle_union_bound(&[[0., 0., 0.], [2., 0., 0.], [2., 0., 2.]], 0.01)
        .is_none());
}

// test_budget_exhaustion_cannot_pass
#[test]
fn budget_exhaustion_cannot_pass() {
    let patches: Vec<_> = (0..2)
        .map(|i| test_patch([[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], i))
        .collect();
    let result = certify_surface(
        &patches,
        |_| Ok((0., 0., Vec::new())),
        2.,
        0.1,
        1,
        None,
        None::<NoWitness>,
    )
    .unwrap();
    assert_eq!(status(&result), "unmeasured");
    assert_eq!(
        result.get("complete").and_then(PyJson::as_bool),
        Some(false)
    );
}

// test_conservative_reverse_bound_does_not_invent_a_physical_offender
#[test]
fn conservative_reverse_bound_does_not_invent_a_physical_offender() {
    let patches = [test_patch([[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], 0)];
    let result = certify_surface(
        &patches,
        |_| Ok((2., 0., Vec::new())),
        1.,
        0.1,
        10,
        None,
        None::<NoWitness>,
    )
    .unwrap();
    assert_eq!(status(&result), "unmeasured");
    assert_eq!(
        result.get("maximum_observed_m").and_then(PyJson::as_f64),
        Some(0.0)
    );
}

// test_primitive_domains_cover_sphere_poles_and_cylinder_caps
#[test]
fn primitive_domains_cover_sphere_poles_and_cylinder_caps() {
    for (kind, dims) in [
        ("sphere", "[2,0,0]"),
        ("cylinder", "[2,6,0]"),
        ("box", "[2,3,4]"),
    ] {
        let patches = primitive_patches(&prim(kind, dims, "[0,0,0]"), 0).unwrap();
        assert!(!patches.is_empty());
        for patch in &patches {
            assert!(patch.radius >= 0.0);
            if let PatchDomain::Param {
                kind: param,
                limits,
                ..
            } = &patch.domain
            {
                let [u0, u1, v0, v1] = *limits;
                for u in [u0, (u0 + u1) / 2., u1] {
                    for v in [v0, (v0 + v1) / 2., v1] {
                        let p = param.point(u, v);
                        let d = crate::alignment::pynum::dist(&p, &patch.centre);
                        assert!(d <= patch.radius + 1e-12, "{kind} {d} {}", patch.radius);
                    }
                }
            }
        }
    }
}

/// CliScopeTests.run_cli: compare_map is replaced by a clean row.
fn run_cli(extra: &[String], mutate: bool) -> (i32, PyJson) {
    let tmp = TempDir::new("cli_scope");
    let root = &tmp.0;
    let report = root.join("report.json");
    for name in ["ref", "src"] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("manifest.ron"), "control").unwrap();
    }
    let clean = pj(
        r#"{"source":"source","map":"map","counts":{"pass":1},"placements":1,"extra_source_placements":0,
        "terrain":{"status":"pass","complete":true},"attachment":{"status":"pass","complete":true}}"#,
    );
    let mut args: Vec<String> = vec![
        "--reference".into(),
        root.join("ref").display().to_string(),
        "--case".into(),
        format!("source={}", root.join("src").display()),
        "--out".into(),
        report.display().to_string(),
    ];
    args.extend(extra.iter().cloned());
    let src_manifest = root.join("src/manifest.ron");
    let mut compare = |_: &Path, _: &Path, _: &str, _: &str, _: f64, _: usize, _: usize| {
        if mutate {
            fs::write(&src_manifest, "changed").unwrap();
        }
        Ok(clean.clone())
    };
    let result = run_check_with(args, &mut compare).unwrap();
    let text = fs::read_to_string(&report).unwrap();
    (result, PyJson::parse_ordered(&text).unwrap())
}

fn eligible(report: &PyJson) -> Option<bool> {
    report.get("acceptance_eligible").and_then(PyJson::as_bool)
}

// test_clean_full_catalog_is_eligible
#[test]
fn clean_full_catalog_is_eligible() {
    let (result, report) = run_cli(&[], false);
    assert_eq!(result, 0);
    assert_eq!(eligible(&report), Some(true));
}

// test_clean_scoped_map_cannot_return_acceptance_success
#[test]
fn clean_scoped_map_cannot_return_acceptance_success() {
    let (result, report) = run_cli(&["--map".into(), "bf1_rhn1".into()], false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));
}

// test_explicit_map_selection_is_diagnostic_even_when_it_lists_the_catalog
#[test]
fn explicit_map_selection_is_diagnostic_even_when_it_lists_the_catalog() {
    let args: Vec<String> = REQUIRED_MAPS
        .iter()
        .flat_map(|k| ["--map".to_string(), k.to_string()])
        .collect();
    let (result, report) = run_cli(&args, false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));
}

// test_rebake_during_measurement_cannot_return_acceptance_success
#[test]
fn rebake_during_measurement_cannot_return_acceptance_success() {
    let (result, report) = run_cli(&[], true);
    assert_eq!(result, 1);
    assert_eq!(
        s(report.get("input_stability").unwrap(), "status"),
        "unmeasured"
    );
}

// test_old_margin_diagnostic_cannot_return_acceptance_success
#[test]
fn old_margin_diagnostic_cannot_return_acceptance_success() {
    let (result, report) = run_cli(&["--tolerance".into(), ".1".into()], false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));
}

/// LifetimeTests.inputs: a ClassInputs whose reader answers rows for every file.
fn inputs(rows: &str) -> (TempDir, ClassInputs) {
    let tmp = TempDir::new("lifetime");
    let folder = tmp.0.join("map");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("classes.ron"), "[]").unwrap();
    let rows = pj(rows);
    let values =
        ClassInputs::load_paths(&tmp.0, &[folder.join("classes.ron")], |_| Ok(rows.clone()))
            .unwrap();
    (tmp, values)
}

fn lifetime_eligible(rows: &str, name: &str) -> Option<bool> {
    let (_tmp, values) = inputs(rows);
    values
        .static_lifetime(&[name])
        .unwrap()
        .get("eligible")
        .and_then(PyJson::as_bool)
}

// test_complete_static_class_chain_can_supply_coverage
#[test]
fn complete_static_class_chain_can_supply_coverage() {
    let rows = r#"[{"name":"wall","base":"wall_base","props":[]},{"name":"wall_base","base":"prop","props":[]}]"#;
    assert_eq!(lifetime_eligible(rows, "wall"), Some(true));
}

// test_runtime_turret_alias_cannot_be_borrowed_as_a_static_prop
#[test]
fn runtime_turret_alias_cannot_be_borrowed_as_a_static_prop() {
    assert_eq!(
        lifetime_eligible(
            r#"[{"name":"wall","base":"armedbuilding","props":[]}]"#,
            "wall"
        ),
        Some(false)
    );
}

// test_authored_health_needs_a_lifetime_proof
#[test]
fn authored_health_needs_a_lifetime_proof() {
    let rows = format!(
        r#"[{{"name":"crate","base":"prop","props":[[{}, "100"]]}}]"#,
        fnv("MaxHealth")
    );
    assert_eq!(lifetime_eligible(&rows, "crate"), Some(false));
}

// test_destroyed_geometry_dependency_cannot_be_assumed_static
#[test]
fn destroyed_geometry_dependency_cannot_be_assumed_static() {
    let rows = format!(
        r#"[{{"name":"crate","base":"prop","props":[[{}, "dead_crate"]]}}]"#,
        fnv("DestroyedGeometryName")
    );
    assert_eq!(lifetime_eligible(&rows, "crate"), Some(false));
}

// test_ambiguous_class_stack_cannot_supply_a_static_proof
#[test]
fn ambiguous_class_stack_cannot_supply_a_static_proof() {
    let (_tmp, values) = inputs(
        r#"[{"name":"wall","base":"prop","props":[]},{"name":"wall","base":"armedbuilding","props":[]}]"#,
    );
    let err = values.static_lifetime(&["wall"]).unwrap_err().to_string();
    assert!(err.contains("ambiguous"), "{err}");
}

// The scene union bound takes candidate faces in entry order, as Python's
// CandidateSurface did; the faces used before full coverage set the bound.
#[test]
fn union_bound_uses_candidate_order() {
    use crate::alignment::surface::union_bound_over;
    let tri = [[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]];
    let big = |y: f64| [[-1., y, -1.], [4., y, -1.], [-1., y, 4.]];
    let lifted = union_bound_over(&tri, 0.01, &[big(0.002), big(0.0)]).unwrap();
    assert!((lifted - 0.002).abs() < 1e-12, "{lifted}");
    assert_eq!(
        union_bound_over(&tri, 0.01, &[big(0.0), big(0.002)]),
        Some(0.0)
    );
}
