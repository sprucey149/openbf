//! Surface, continuous certificate, CLI scope, and class lifetime tests.

use crate::alignment::class_inputs::{fnv, ClassInputs};
use crate::alignment::collision_check::REQUIRED_MAPS;
use crate::alignment::collision_cli::{certificate_problems, run_check_with};
use crate::alignment::port_fixtures::{s_val, val, TempDir};
use crate::alignment::query_frame::Transform3;
use crate::alignment::scene::merge_named_val;
use crate::alignment::surface::{
    art_certificate_typed, certify_surface_typed, placed, primitive_distance_val,
    primitive_patches_val, primitive_samples_val, require_rigid, triangle_distance2,
    triangle_distance_upper, triangle_patch_val, union_bound_over, ConvexTarget, Patch,
    PatchDomain, Surface, Tri3, Vec3,
};
use crate::json::value::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn surf(v: &[Vec3], ix: &[u32]) -> Surface {
    Surface::new(v, ix).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-8
}

fn prim(kind: &str, dims: &str, translation: &str) -> Value {
    val(&format!(
        r#"{{"kind":"{kind}","dims":{dims},"rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":{translation}}}"#
    ))
}

#[test]
fn default_gate_requires_the_whole_base_game_catalog() {
    assert_eq!(REQUIRED_MAPS.iter().collect::<HashSet<_>>().len(), 40);
    assert!(REQUIRED_MAPS.contains(&"bf2_spa1"));
    assert!(REQUIRED_MAPS.contains(&"bf1_bes2"));
}

#[test]
fn surface_distances_degeneracy_and_bvh() {
    let s = surf(&[[0., 0., 0.], [10., 0., 0.], [0., 0., 10.]], &[0, 1, 2]);
    assert!(close(s.distance([2., 3., 2.]), 3.0));
    assert!(close(s.distance([2., 0., 2.]), 0.0));

    let err = Surface::new(&[[0., 0., f64::NAN]], &[0, 0, 0])
        .unwrap_err()
        .to_string();
    assert!(err.contains("nonfinite"), "{err}");

    let tri: Tri3 = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
    assert!(close(triangle_distance2([1., 3., 0.], &tri), 9.0));
    assert!(close(triangle_distance2([3., 0., 0.], &tri), 1.0));

    // Hole with identical bounds is measured.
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
    assert_eq!(full.distance([1.8, 0., 1.]), 0.0);
    assert!(gap.distance([1.8, 0., 1.]) > 0.5);

    // BVH matches brute force.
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

#[test]
fn primitive_distances_validation_and_domains() {
    let p = prim("cylinder", "[2,6,0]", "[1,2,3]");
    assert_eq!(primitive_distance_val([1., 5., 3.], &p).unwrap(), 0.0);
    assert_eq!(primitive_distance_val([1., 2., 3.], &p).unwrap(), 2.0);
    assert!(close(
        primitive_distance_val([4., 6., 3.], &p).unwrap(),
        2f64.sqrt()
    ));

    let box_prim = prim("box", "[1,1,1]", "[0,0,0]");
    assert_eq!(primitive_patches_val(&box_prim, 0).unwrap().len(), 12);
    assert!((primitive_distance_val([2.0, 0.0, 0.0], &box_prim).unwrap() - 1.0).abs() < 1e-12);

    for (kind, dims) in [("sphere", "[2,-9,-8]"), ("cylinder", "[2,6,-8]")] {
        assert!(!primitive_samples_val(&prim(kind, dims, "[0,0,0]"))
            .unwrap()
            .is_empty());
    }
    let err = primitive_samples_val(&prim("box", "[-2,6,8]", "[0,0,0]"))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("invalid collision primitive dimensions"),
        "{err}"
    );

    for (kind, dims) in [
        ("sphere", "[2,0,0]"),
        ("cylinder", "[2,6,0]"),
        ("box", "[2,3,4]"),
    ] {
        let patches = primitive_patches_val(&prim(kind, dims, "[0,0,0]"), 0).unwrap();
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
                        let pt = param.point(u, v);
                        let d = crate::alignment::fmath_exact::dist(&pt, &patch.centre);
                        assert!(d <= patch.radius + 1e-12, "{kind} {d} {}", patch.radius);
                    }
                }
            }
        }
    }
}

#[test]
fn transform_rigidity_convention_and_named_lookup() {
    let tr = Transform3::from_val(&val(
        r#"{"rotation":[[2,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0]}"#,
    ))
    .unwrap();
    let err = require_rigid(&tr).unwrap_err().to_string();
    assert!(err.contains("nonrigid"), "{err}");

    let tr = Transform3::from_val(&val(
        r#"{"rotation":[[0,0,-1],[0,1,0],[1,0,0]],"translation":[10,20,30]}"#,
    ))
    .unwrap();
    assert_eq!(placed([1., 2., 3.], &tr), [13., 22., 29.]);

    let primary = [
        val(r#"{"name":"Geo","value":1}"#),
        val(r#"{"name":"GEO","value":2}"#),
    ];
    let secondary = [val(r#"{"name":"geo","value":3}"#)];
    let entries = merge_named_val(&primary, &secondary, "name");
    assert_eq!(entries["geo"].get("value").and_then(Value::as_i64), Some(1));
}

#[test]
fn certificate_validation_rejects_missing_lifetime_and_invalid_bounds() {
    let proof = val(
        r#"{"status":"pass","complete":true,"method":"whole_scene_bidirectional_hausdorff",
        "reference_to_source":{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0},
        "source_to_reference":{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0}}"#,
    );
    assert!(!certificate_problems(&proof, 0.01).is_empty());

    let exact = val(
        r#"{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":false}"#,
    );
    assert!(!certificate_problems(&exact, 0.01).is_empty());

    let mut proof = val(
        r#"{"status":"pass","complete":true,"method":"continuous_directed_hausdorff",
        "certified_upper_m":-1.0,"cells":1,"certified_patches":1}"#,
    );
    assert!(!certificate_problems(&proof, 0.01).is_empty());
    proof.set("certified_upper_m", Value::Bool(false));
    assert!(!certificate_problems(&proof, 0.01).is_empty());
}

struct Underreporting(Surface);

impl ConvexTarget for Underreporting {
    fn closest_tri(&self, p: Vec3) -> (f64, Vec3, Tri3) {
        (0.0, p, self.0.triangles[0])
    }
    fn union_bound(&self, tri: &Tri3, tol: f64) -> Option<f64> {
        self.0.triangle_union_bound(tri, tol)
    }
}

fn test_patch(tri: Tri3, i: i64) -> Patch {
    triangle_patch_val(tri, vec![Value::Str("test".into()), Value::Int(i)])
}

type NoWitness = fn(Vec3) -> anyhow::Result<(f64, Vec<(String, Value)>)>;

#[test]
fn continuous_certificates_and_union_bounds() {
    // Art certificate pass and offender thresholds.
    let verts = [
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 0.0, 2.0],
        [0.0, 0.0, 2.0],
    ];
    let idx = [0, 1, 2, 0, 2, 3];
    let s1 = surf(&verts, &idx);
    let verts2: Vec<[f64; 3]> = verts.iter().map(|p| [p[0], p[1] + 0.005, p[2]]).collect();
    let s2 = surf(&verts2, &idx);
    assert_eq!(
        art_certificate_typed(&s1, &s2, 0.01, 2000).unwrap().status,
        "pass"
    );
    assert_eq!(
        art_certificate_typed(&s1, &s2, 0.001, 2000).unwrap().status,
        "offender"
    );

    // Outward bound does not trust an underreported BVH distance.
    let target = Underreporting(surf(
        &[[0., 1., 0.], [2., 1., 0.], [0., 1., 2.]],
        &[0, 1, 2],
    ));
    let domain = surf(&[[0., 0., 0.], [2., 0., 0.], [0., 0., 2.]], &[0, 1, 2]);
    assert_ne!(
        art_certificate_typed(&domain, &target, 0.1, 10000)
            .unwrap()
            .status,
        "pass"
    );

    // Thin large-offset triangle outward upper bound.
    let tri: Tri3 = [[1e12, 0., 0.], [1e12 + 1., 0., 0.], [1e12, 1e-12, 0.]];
    let upper = triangle_distance_upper([1e12 + 0.25, 0.25e-12, 0.001], &tri);
    assert!(upper.is_finite() && (0.001..0.001000001).contains(&upper));

    // Late original face witness precedes difficult prefix subdivision.
    let patches: Vec<_> = [0., 10.]
        .iter()
        .enumerate()
        .map(|(i, &x)| test_patch([[x, 0., 0.], [x + 1., 0., 0.], [x, 0., 1.]], i as i64))
        .collect();
    let value = |p: Vec3| {
        let delta = f64::max(0., (p[0] - 1.) / 9.);
        Ok((delta, delta, Vec::new()))
    };
    let result =
        certify_surface_typed(&patches, value, 2., 0.01, 1, None, None::<NoWitness>).unwrap();
    assert_eq!(result.status, "offender");
    assert_eq!(result.cells, 0);
    assert_eq!(result.prepass_patches, 2);

    // Convex face certificate covers interior without dense samples.
    let big = surf(&[[0., 0., 0.], [100., 0., 0.], [0., 0., 100.]], &[0, 1, 2]);
    let result = art_certificate_typed(&big, &big, 0.1, 1).unwrap();
    assert_eq!(result.status, "pass");
    assert!(result.certified_upper_m.flatten().unwrap() <= 0.1);

    // Opposite quad triangulations prove identical via exact triangle union.
    let points = [
        [0., 0., 0.],
        [100., 0., 0.],
        [100., 0., 100.],
        [0., 0., 100.],
    ];
    let a = surf(&points, &[0, 1, 2, 0, 2, 3]);
    let b = surf(&points, &[0, 1, 3, 1, 2, 3]);
    let result = art_certificate_typed(&a, &b, 0.01, 2).unwrap();
    assert_eq!(result.status, "pass");
    assert!(result.certified_upper_m.flatten().unwrap() < 1e-6);

    // Exact union does not discard a small interior hole or cover a nonplanar gap.
    let hole_pts = [
        [0., 0., 0.],
        [2., 0., 0.],
        [2., 0., 2.],
        [0., 0., 2.],
        [1., 0., 0.999],
        [1., 0., 1.001],
        [1.001, 0., 1.],
    ];
    let target = surf(
        &hole_pts,
        &[
            0, 1, 4, 1, 6, 4, 1, 2, 6, 2, 5, 6, 2, 3, 5, 3, 4, 5, 3, 0, 4,
        ],
    );
    assert!(target
        .triangle_union_bound(&[[0., 0., 0.], [2., 0., 0.], [2., 0., 2.]], 0.01)
        .is_none());

    let lifted = surf(
        &[
            [0., 0.02, 0.],
            [2., 0.02, 0.],
            [2., 0.02, 2.],
            [0., 0.02, 2.],
        ],
        &[0, 1, 3, 1, 2, 3],
    );
    assert!(lifted
        .triangle_union_bound(&[[0., 0., 0.], [2., 0., 0.], [2., 0., 2.]], 0.01)
        .is_none());

    // Budget exhaustion and conservative reverse bound.
    let patches: Vec<_> = (0..2)
        .map(|i| test_patch([[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], i))
        .collect();
    let result = certify_surface_typed(
        &patches,
        |_| Ok((0., 0., Vec::new())),
        2.,
        0.1,
        1,
        None,
        None::<NoWitness>,
    )
    .unwrap();
    assert_eq!(result.status, "unmeasured");
    assert!(!result.complete);

    let patches = [test_patch([[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], 0)];
    let result = certify_surface_typed(
        &patches,
        |_| Ok((2., 0., Vec::new())),
        1.,
        0.1,
        10,
        None,
        None::<NoWitness>,
    )
    .unwrap();
    assert_eq!(result.status, "unmeasured");
    assert_eq!(result.maximum_observed_m, Some(0.0));

    // Scene union bound takes candidate faces in entry order.
    let tri = [[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]];
    let plane = |y: f64| [[-1., y, -1.], [4., y, -1.], [-1., y, 4.]];
    let lifted = union_bound_over(&tri, 0.01, &[plane(0.002), plane(0.0)]).unwrap();
    assert!((lifted - 0.002).abs() < 1e-12, "{lifted}");
    assert_eq!(
        union_bound_over(&tri, 0.01, &[plane(0.0), plane(0.002)]),
        Some(0.0)
    );
}

fn run_cli(extra: &[String], mutate: bool) -> (i32, Value) {
    let tmp = TempDir::new("cli_scope");
    let root = &tmp.0;
    let report = root.join("report.json");
    for name in ["ref", "src"] {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("manifest.ron"), "control").unwrap();
    }
    let clean = val(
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
    (result, Value::parse(&text).unwrap())
}

fn eligible(report: &Value) -> Option<bool> {
    report.get("acceptance_eligible").and_then(Value::as_bool)
}

#[test]
fn cli_scope_acceptance_eligibility_rules() {
    let (result, report) = run_cli(&[], false);
    assert_eq!(result, 0);
    assert_eq!(eligible(&report), Some(true));

    let (result, report) = run_cli(&["--map".into(), "bf1_rhn1".into()], false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));

    let all_args: Vec<String> = REQUIRED_MAPS
        .iter()
        .flat_map(|k| ["--map".to_string(), k.to_string()])
        .collect();
    let (result, report) = run_cli(&all_args, false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));

    let (result, report) = run_cli(&[], true);
    assert_eq!(result, 1);
    assert_eq!(
        s_val(report.get("input_stability").unwrap(), "status"),
        "unmeasured"
    );

    let (result, report) = run_cli(&["--tolerance".into(), ".1".into()], false);
    assert_eq!(result, 1);
    assert_eq!(eligible(&report), Some(false));
}

fn inputs(rows: &str) -> (TempDir, ClassInputs) {
    let tmp = TempDir::new("lifetime");
    let folder = tmp.0.join("map");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("classes.ron"), "[]").unwrap();
    let rows = val(rows);
    let values =
        ClassInputs::load_paths_val(&tmp.0, &[folder.join("classes.ron")], |_| Ok(rows.clone()))
            .unwrap();
    (tmp, values)
}

fn lifetime_eligible(rows: &str, name: &str) -> bool {
    let (_tmp, values) = inputs(rows);
    values.static_lifetime_typed(&[name]).unwrap().eligible
}

#[test]
fn class_inputs_chain_and_lifetime_rules() {
    let rows = r#"[{"name":"wall","base":"wall_base","props":[]},{"name":"wall_base","base":"prop","props":[]}]"#;
    assert!(lifetime_eligible(rows, "wall"));

    assert!(!lifetime_eligible(
        r#"[{"name":"wall","base":"armedbuilding","props":[]}]"#,
        "wall"
    ));

    let health = format!(
        r#"[{{"name":"crate","base":"prop","props":[[{}, "100"]]}}]"#,
        fnv("MaxHealth")
    );
    assert!(!lifetime_eligible(&health, "crate"));

    let destroyed = format!(
        r#"[{{"name":"crate","base":"prop","props":[[{}, "dead_crate"]]}}]"#,
        fnv("DestroyedGeometryName")
    );
    assert!(!lifetime_eligible(&destroyed, "crate"));

    let (_tmp, values) = inputs(
        r#"[{"name":"wall","base":"prop","props":[]},{"name":"wall","base":"armedbuilding","props":[]}]"#,
    );
    let err = values
        .static_lifetime_typed(&["wall"])
        .unwrap_err()
        .to_string();
    assert!(err.contains("ambiguous"), "{err}");

    // Disk-backed load with inheritance chain and missing direct consumers.
    let tmp = TempDir::new("cls_disk");
    fs::create_dir_all(tmp.0.join("classes")).unwrap();
    fs::create_dir_all(tmp.0.join("map1")).unwrap();
    fs::write(
        tmp.0.join("classes/bf1_props.ron"),
        r#"[
            (name: "base_prop", base: "prop", props: []),
            (name: "child_prop", base: "base_prop", props: []),
            (name: "destructible_prop", base: "base_prop", props: [(1956455267, "100")])
        ]"#,
    )
    .unwrap();
    let ci = ClassInputs::load(&tmp.0, &tmp.0.join("map1"), "bf1").unwrap();
    let (chain, _sha) = ci.chain_val("child_prop").unwrap();
    assert_eq!(chain.len(), 2);
    assert!(ci.static_lifetime_typed(&["child_prop"]).unwrap().eligible);
    assert!(
        ci.missing_direct_class_consumers_typed("base_prop")
            .unwrap()
            .skip
    );
}
