//! Ports of the receipt-content cases of scripts/tests/test_gates_alignment.py
//! (AlignmentReceipt, before the gate moved to validate-report). The gate verdict
//! is: no report_problems and a clean receipt, as gates.py g_alignment decides.
//! Companion validators are stubbed as the Python test did; they have their own tests.

use crate::alignment::collision_check::{MARGIN_REASON, METHOD, REQUIRED_MAPS, SCHEMA};
use crate::alignment::collision_cli::{report_problems_with, Companions};
use crate::alignment::contact_tests::Ct;
use crate::alignment::fingerprint::digest;
use crate::alignment::port_fixtures::{arr_mut, at_mut, pj, remove_key, TempDir};
use crate::alignment::{gpu_bounds_tests, identity_tests};
use crate::version::py_json::PyJson;
use std::path::{Path, PathBuf};

struct Gate {
    tmp: TempDir,
    receipt: PyJson,
}

fn object() -> PyJson {
    let exact = r#"{"status":"pass","complete":true,"method":"identical_indexed_surface","maximum_observed_m":0.0}"#;
    let opacity = r#"{"status":"pass","reference_sha256":[],"source_sha256":[]}"#;
    let camera = format!(
        r#"{{"can_fade":false,"footprint_m":6.0,"geometry_sha256":"{}","contact_surface":false}}"#,
        "a".repeat(64)
    );
    let model = |tiers: &[&str]| {
        let records: Vec<String> = tiers
            .iter()
            .map(|t| {
                format!(
                    r#"{{"tier":"{t}","primitive":0,"material":"gray","route":"lookup_failed_gray","coverage":"full",
                    "mode":"OPAQUE","light":"lit","texture":null,"min_vertex_alpha":255,"max_vertex_alpha":255,
                    "shape_sha256":"{}","scroll":[0.0,0.0]}}"#,
                    "a".repeat(64)
                )
            })
            .collect();
        let tiers: Vec<String> = tiers.iter().map(|t| format!("\"{t}\"")).collect();
        format!(
            r#"{{"schema":1,"complete":true,"status":"pass","tiers":[{}],"records":[{}],"model_registered":true,
            "all_surfaces_covered":true,"borrow_opaque":true,"indexed_geometry_sha256":"{}",
            "visibility_signatures":[null],"opacity_signature":null}}"#,
            tiers.join(","),
            records.join(","),
            "b".repeat(64)
        )
    };
    let draw = format!(
        r#"{{"schema":1,"status":"pass","complete":true,"reference":[{}],"source":[{}]}}"#,
        model(&["ps2"]),
        model(&["ps2", "pc"])
    );
    pj(&format!(
        r#"{{"status":"pass","layer_ordinal":0,"index":0,"surface_certificate":{exact},
        "render_state_certificates":{{"model":{exact},"lowd":{exact}}},
        "scene_surface_certificates":{{"model":{exact},"lowd":{exact}}},
        "opacity_certificates":{{"model":{opacity},"lowd":{opacity}}},"lod_switch_identical":true,
        "collision_identical":true,"class_collision_identical":true,"camera_visibility_identical":true,
        "camera_visibility_certificate":{{"status":"pass","complete":true,"method":"source_visibility_superset",
            "reference":{camera},"source":{camera}}},
        "world_draw_dependencies":{{"model":{draw},"lowd":{draw}}}}}"#
    ))
}

impl Gate {
    fn new() -> Self {
        let tmp = TempDir::new("gate");
        let source = tmp.0.join("source").to_string_lossy().into_owned();
        let maps: Vec<PyJson> = REQUIRED_MAPS
            .iter()
            .map(|key| {
                let mut row = pj(r#"{"source":"xbox","placements":1,"extra_source_placements":0,"counts":{"pass":1},
                    "terrain":{"status":"pass","complete":true},"attachment":{"status":"pass","complete":true}}"#);
                row.set("map", PyJson::Str((*key).into()));
                row.set("objects", PyJson::Arr(vec![object()]));
                row
            })
            .collect();
        let receipt = PyJson::obj_ord([
            ("schema", PyJson::Int(SCHEMA)),
            ("complete", PyJson::Bool(true)),
            ("method", PyJson::Str(METHOD.into())),
            ("tolerance_m", PyJson::Float(0.01)),
            ("margin_reason", PyJson::Str(MARGIN_REASON.into())),
            (
                "input_stability",
                pj(r#"{"status":"pass","complete":true}"#),
            ),
            (
                "reference",
                PyJson::Str(tmp.0.join("reference").to_string_lossy().into_owned()),
            ),
            (
                "source_paths",
                PyJson::obj_ord([("xbox", PyJson::Str(source))]),
            ),
            ("maps", PyJson::Arr(maps)),
        ]);
        Self { tmp, receipt }
    }

    fn reference(&self) -> PathBuf {
        self.tmp.0.join("reference")
    }

    /// AlignmentReceipt.execute: PASS only for a valid and clean receipt.
    fn execute(&self) -> &'static str {
        if gate_problems(&self.receipt, &self.reference(), &self.tmp.0.join("source")).is_empty()
            && clean(&self.receipt)
        {
            "PASS"
        } else {
            "FAIL"
        }
    }

    fn row0(&mut self) -> &mut PyJson {
        &mut arr_mut(&mut self.receipt, &["maps"])[0]
    }

    fn obj0(&mut self) -> &mut PyJson {
        &mut arr_mut(self.row0(), &["objects"])[0]
    }

    /// AlignmentReceipt.contact_fixture.
    fn contact_fixture(&mut self) {
        let cert = Ct::new().contact();
        assert_eq!(cert.get("status").and_then(PyJson::as_str), Some("pass"));
        self.obj0().set(
            "scene_surface_certificates",
            PyJson::obj_ord([("model", cert.clone()), ("lowd", cert)]),
        );
    }

    fn certs(&mut self) -> Vec<&mut PyJson> {
        match at_mut(self.obj0(), &["scene_surface_certificates"]) {
            PyJson::ObjOrd(m) => m.iter_mut().map(|(_, v)| v).collect(),
            PyJson::Obj(m) => m.values_mut().collect(),
            _ => panic!("not an object"),
        }
    }
}

fn ancillary(value: &PyJson) -> Vec<String> {
    let ok = matches!(
        value.get("status").and_then(PyJson::as_str),
        Some("pass" | "offender" | "unmeasured")
    ) && matches!(value.get("complete"), Some(PyJson::Bool(_)));
    if ok {
        Vec::new()
    } else {
        vec!["invalid companion receipt".into()]
    }
}

fn gate_problems(report: &PyJson, reference: &Path, source: &Path) -> Vec<String> {
    let input = |value: &PyJson, _: &Path, _: &[(String, PathBuf)]| {
        if *value == pj(r#"{"status":"pass","complete":true}"#) {
            Vec::new()
        } else {
            vec!["missing stable inputs".to_string()]
        }
    };
    let companions = Companions {
        input: &input,
        terrain: &ancillary,
        attachment: &ancillary,
    };
    let cases = [format!("xbox={}", source.display())];
    report_problems_with(report, reference, &cases, 0.01, &companions)
}

/// gates.py g_alignment after a valid receipt: no offender, unmeasured, extra,
/// terrain or attachment gap and no map error.
fn clean(report: &PyJson) -> bool {
    let Some(rows) = report.get("maps").and_then(PyJson::as_arr) else {
        return false;
    };
    rows.iter().all(|row| {
        let count = |k: &str| {
            row.get("counts")
                .and_then(|c| c.get(k))
                .and_then(PyJson::as_i64)
                .unwrap_or(0)
        };
        let complete = |k: &str| {
            row.get(k).and_then(|v| v.get("complete")) == Some(&PyJson::Bool(true))
                && row
                    .get(k)
                    .and_then(|v| v.get("status"))
                    .and_then(PyJson::as_str)
                    == Some("pass")
        };
        count("offender") == 0
            && count("unmeasured") == 0
            && row.get("extra_source_placements").and_then(PyJson::as_i64) == Some(0)
            && complete("terrain")
            && complete("attachment")
            && row
                .get("error")
                .is_none_or(|e| matches!(e, PyJson::Null | PyJson::Bool(false)) || *e == pj("\"\""))
    })
}

#[test]
fn missing_or_incomplete_input_stability_cannot_pass() {
    let mut g = Gate::new();
    remove_key(&mut g.receipt, "input_stability");
    assert_eq!(g.execute(), "FAIL");
    g.receipt.set(
        "input_stability",
        pj(r#"{"status":"pass","complete":"true"}"#),
    );
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn partial_report_fails() {
    let mut g = Gate::new();
    g.receipt.set("complete", PyJson::Bool(false));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn missing_camera_certificate_or_forged_superset_fails() {
    let mut g = Gate::new();
    let mut saved = g
        .obj0()
        .get("camera_visibility_certificate")
        .unwrap()
        .clone();
    remove_key(g.obj0(), "camera_visibility_certificate");
    assert_eq!(g.execute(), "FAIL");
    at_mut(&mut saved, &["source"]).set("footprint_m", PyJson::Float(2.0));
    at_mut(&mut saved, &["source"]).set("can_fade", PyJson::Bool(true));
    g.obj0().set("camera_visibility_certificate", saved);
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn absolute_contact_receipt_passes_and_rejects_different_query_domains() {
    let mut g = Gate::new();
    g.contact_fixture();
    assert_eq!(g.execute(), "PASS");
    for cert in g.certs() {
        cert.set("query_domains_identical", PyJson::Bool(false));
    }
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn edited_body_membership_cannot_hide_behind_an_identity_flag() {
    let mut g = Gate::new();
    g.contact_fixture();
    for cert in g.certs() {
        arr_mut(cert, &["body_catalog"])[0].set("ordnance", PyJson::Bool(false));
        let catalog = cert.get("body_catalog").unwrap().clone();
        cert.set(
            "body_catalog_sha256",
            PyJson::Str(digest(&catalog).unwrap()),
        );
    }
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn absolute_contact_must_cover_this_placed_object() {
    let mut g = Gate::new();
    g.contact_fixture();
    g.obj0().set("index", PyJson::Int(1));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn world_gpu_certificate_is_required_and_covers_this_placement() {
    let mut g = Gate::new();
    let cert = gpu_bounds_tests::certificate();
    g.obj0().set(
        "scene_surface_certificates",
        PyJson::obj_ord([("model", cert.clone()), ("lowd", cert)]),
    );
    assert_eq!(g.execute(), "PASS");
    g.obj0().set("index", PyJson::Int(1));
    assert_eq!(g.execute(), "FAIL");
    g.obj0().set("index", PyJson::Int(0));
    for value in g.certs() {
        remove_key(value, "world_gpu_bounds");
    }
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn separate_root_native_identity_passes_but_cannot_cover_another_object() {
    let mut g = Gate::new();
    let a = identity_tests::Fx::new(&g.tmp.0.join("native-a"));
    let b = identity_tests::Fx::new(&g.tmp.0.join("native-b"));
    let mut baseline = identity_tests::identity(&a, &b, identity_tests::BOX).unwrap();
    g.obj0().set("index", PyJson::Int(1));
    arr_mut(g.row0(), &["objects"]).push(baseline.clone());
    g.row0().set("placements", PyJson::Int(2));
    g.row0()
        .set("counts", pj(r#"{"pass":1,"baseline_input_identity":1}"#));
    assert_eq!(g.execute(), "PASS");
    baseline.set("index", PyJson::Int(1));
    arr_mut(g.row0(), &["objects"])[1] = baseline;
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn duplicate_object_cannot_replace_a_missing_object() {
    let mut g = Gate::new();
    let copy = g.obj0().clone();
    arr_mut(g.row0(), &["objects"]).push(copy);
    g.row0().set("placements", PyJson::Int(2));
    g.row0().set("counts", pj(r#"{"pass":2}"#));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn missing_world_draw_dependencies_fails() {
    let mut g = Gate::new();
    remove_key(g.obj0(), "world_draw_dependencies");
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn missing_world_draw_tier_fails() {
    let mut g = Gate::new();
    arr_mut(
        &mut arr_mut(g.obj0(), &["world_draw_dependencies", "model", "source"])[0],
        &["records"],
    )
    .pop();
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn missing_camera_visibility_correspondence_fails() {
    let mut g = Gate::new();
    remove_key(g.obj0(), "camera_visibility_identical");
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn empty_report_fails() {
    let mut g = Gate::new();
    g.receipt.set("maps", pj("[]"));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn missing_map_fails() {
    let mut g = Gate::new();
    arr_mut(&mut g.receipt, &["maps"]).pop();
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn duplicate_map_fails() {
    let mut g = Gate::new();
    let maps = arr_mut(&mut g.receipt, &["maps"]);
    let first = maps[0].clone();
    *maps.last_mut().unwrap() = first;
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn extra_placements_fail() {
    let mut g = Gate::new();
    g.row0().set("extra_source_placements", PyJson::Int(1));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn offender_unmeasured_and_visual_only_rows_fail() {
    // test_offender_fails_even_with_zero_exit, test_unmeasured_fails_even_with_zero_exit,
    // test_visual_only_map_cannot_substitute_for_a_surface_measurement
    for status in ["offender", "unmeasured", "no_render_geometry"] {
        let mut g = Gate::new();
        g.row0().set("counts", pj(&format!(r#"{{"{status}":1}}"#)));
        g.row0()
            .set("objects", pj(&format!(r#"[{{"status":"{status}"}}]"#)));
        assert_eq!(g.execute(), "FAIL", "{status}");
    }
}

#[test]
fn inconsistent_counts_fail() {
    let mut g = Gate::new();
    g.obj0().set("status", PyJson::Str("offender".into()));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn legacy_sampled_raised_margin_or_stale_source_cannot_pass() {
    // test_legacy_sampled_report_cannot_pass, test_sampled_method_cannot_pass_even_with_new_schema,
    // test_raised_margin_cannot_pass_build_gate, test_wrong_source_directory_cannot_pass
    let edits: Vec<fn(&mut PyJson)> = vec![
        |r| r.set("schema", PyJson::Int(1)),
        |r| {
            r.set(
                "method",
                PyJson::Str("sampled_bidirectional_render_collision_differential".into()),
            )
        },
        |r| r.set("tolerance_m", PyJson::Float(0.1)),
        |r| {
            let paths = at_mut(r, &["source_paths"]);
            let stale = format!(
                "{}-stale",
                paths.get("xbox").and_then(PyJson::as_str).unwrap()
            );
            paths.set("xbox", PyJson::Str(stale));
        },
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(&mut g.receipt);
        assert_eq!(g.execute(), "FAIL", "edit {n}");
    }
}

#[test]
fn missing_object_certificates_cannot_pass() {
    // test_missing_continuous_certificate_cannot_pass, test_missing_collision_policy_identity_cannot_pass,
    // test_missing_lowd_certificate_cannot_pass
    let edits: Vec<fn(&mut PyJson)> = vec![
        |o| remove_key(o, "scene_surface_certificates"),
        |o| remove_key(o, "class_collision_identical"),
        |o| remove_key(at_mut(o, &["scene_surface_certificates"]), "lowd"),
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(g.obj0());
        assert_eq!(g.execute(), "FAIL", "edit {n}");
    }
}

#[test]
fn missing_or_unmeasured_terrain_and_attachment_cannot_pass() {
    // test_missing_terrain_certificate_cannot_pass, test_missing_attachment_certificate_cannot_pass,
    // test_unmeasured_attachment_cannot_pass
    let edits: Vec<fn(&mut PyJson)> = vec![
        |r| remove_key(r, "terrain"),
        |r| remove_key(r, "attachment"),
        |r| {
            let a = at_mut(r, &["attachment"]);
            a.set("status", PyJson::Str("unmeasured".into()));
            a.set("complete", PyJson::Bool(false));
        },
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(g.row0());
        assert_eq!(g.execute(), "FAIL", "edit {n}");
    }
}

#[test]
fn complete_clean_report_passes() {
    assert_eq!(Gate::new().execute(), "PASS");
}
