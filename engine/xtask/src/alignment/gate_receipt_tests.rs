//! Receipt-content gate validation tests for alignment check reports.

use crate::alignment::collision_check::{MARGIN_REASON, METHOD, REQUIRED_MAPS, SCHEMA};
use crate::alignment::collision_cli::{report_problems, report_problems_with, Companions};
use crate::alignment::contact_tests::Ct;
use crate::alignment::fingerprint::digest_val;
use crate::alignment::port_fixtures::{arr_mut_val, at_mut_val, remove_key_val, val, TempDir};
use crate::alignment::{gpu_bounds_tests, identity_tests};
use crate::json::value::Value;
use std::path::{Path, PathBuf};

struct Gate {
    tmp: TempDir,
    receipt: Value,
}

fn object() -> Value {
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
    val(&format!(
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
        let maps: Vec<Value> = REQUIRED_MAPS
            .iter()
            .map(|key| {
                let mut row = val(r#"{"source":"xbox","placements":1,"extra_source_placements":0,"counts":{"pass":1},
                    "terrain":{"status":"pass","complete":true},"attachment":{"status":"pass","complete":true}}"#);
                row.set("map", Value::Str((*key).into()));
                row.set("objects", Value::Arr(vec![object()]));
                row
            })
            .collect();
        let receipt = Value::obj([
            ("schema", Value::Int(SCHEMA)),
            ("complete", Value::Bool(true)),
            ("method", Value::Str(METHOD.into())),
            ("tolerance_m", Value::Float(0.01)),
            ("margin_reason", Value::Str(MARGIN_REASON.into())),
            (
                "input_stability",
                val(r#"{"status":"pass","complete":true}"#),
            ),
            (
                "reference",
                Value::Str(tmp.0.join("reference").to_string_lossy().into_owned()),
            ),
            ("source_paths", Value::obj([("xbox", Value::Str(source))])),
            ("maps", Value::Arr(maps)),
        ]);
        Self { tmp, receipt }
    }

    fn reference(&self) -> PathBuf {
        self.tmp.0.join("reference")
    }

    fn execute(&self) -> &'static str {
        if gate_problems(&self.receipt, &self.reference(), &self.tmp.0.join("source")).is_empty()
            && clean(&self.receipt)
        {
            "PASS"
        } else {
            "FAIL"
        }
    }

    fn row0(&mut self) -> &mut Value {
        &mut arr_mut_val(&mut self.receipt, &["maps"])[0]
    }

    fn obj0(&mut self) -> &mut Value {
        &mut arr_mut_val(self.row0(), &["objects"])[0]
    }

    fn contact_fixture(&mut self) {
        let cert = Ct::new().contact();
        assert_eq!(cert.get("status").and_then(Value::as_str), Some("pass"));
        self.obj0().set(
            "scene_surface_certificates",
            Value::obj([("model", cert.clone()), ("lowd", cert)]),
        );
    }

    fn certs(&mut self) -> Vec<&mut Value> {
        match at_mut_val(self.obj0(), &["scene_surface_certificates"]) {
            Value::Obj(m) => m.iter_mut().map(|(_, v)| v).collect(),
            _ => panic!("not an object"),
        }
    }
}

fn ancillary(value: &Value) -> Vec<String> {
    let ok = matches!(
        value.get("status").and_then(Value::as_str),
        Some("pass" | "offender" | "unmeasured")
    ) && matches!(value.get("complete"), Some(Value::Bool(_)));
    if ok {
        Vec::new()
    } else {
        vec!["invalid companion receipt".into()]
    }
}

fn gate_problems(report: &Value, reference: &Path, source: &Path) -> Vec<String> {
    let input = |value: &Value, _: &Path, _: &[(String, PathBuf)]| {
        if *value == val(r#"{"status":"pass","complete":true}"#) {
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

fn clean(report: &Value) -> bool {
    let Some(rows) = report.get("maps").and_then(Value::as_arr) else {
        return false;
    };
    rows.iter().all(|row| {
        let count = |k: &str| {
            row.get("counts")
                .and_then(|c| c.get(k))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        let complete = |k: &str| {
            row.get(k).and_then(|v| v.get("complete")) == Some(&Value::Bool(true))
                && row
                    .get(k)
                    .and_then(|v| v.get("status"))
                    .and_then(Value::as_str)
                    == Some("pass")
        };
        count("offender") == 0
            && count("unmeasured") == 0
            && row.get("extra_source_placements").and_then(Value::as_i64) == Some(0)
            && complete("terrain")
            && complete("attachment")
            && row
                .get("error")
                .is_none_or(|e| matches!(e, Value::Null | Value::Bool(false)) || *e == val("\"\""))
    })
}

#[test]
fn top_level_report_completeness_and_stability() {
    let mut g = Gate::new();
    assert_eq!(g.execute(), "PASS");

    remove_key_val(&mut g.receipt, "input_stability");
    assert_eq!(g.execute(), "FAIL");
    g.receipt.set(
        "input_stability",
        val(r#"{"status":"pass","complete":"true"}"#),
    );
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.receipt.set("complete", Value::Bool(false));
    assert_eq!(g.execute(), "FAIL");

    let tmp = TempDir::new("tampered");
    let fake_report = Value::obj([
        ("schema", Value::Int(SCHEMA)),
        ("complete", Value::Bool(true)),
        ("method", Value::Str(METHOD.to_string())),
        ("tolerance_m", Value::Float(0.01)),
        ("margin_reason", Value::Str(MARGIN_REASON.to_string())),
        (
            "reference",
            Value::Str(tmp.0.to_string_lossy().into_owned()),
        ),
        ("maps", Value::Arr(Vec::new())),
    ]);
    assert!(!report_problems(
        &fake_report,
        &tmp.0,
        &[format!("src={}", tmp.0.display())],
        0.01
    )
    .is_empty());
}

#[test]
fn camera_and_world_draw_receipt_requirements() {
    let mut g = Gate::new();
    let mut saved = g
        .obj0()
        .get("camera_visibility_certificate")
        .unwrap()
        .clone();
    remove_key_val(g.obj0(), "camera_visibility_certificate");
    assert_eq!(g.execute(), "FAIL");
    at_mut_val(&mut saved, &["source"]).set("footprint_m", Value::Float(2.0));
    at_mut_val(&mut saved, &["source"]).set("can_fade", Value::Bool(true));
    g.obj0().set("camera_visibility_certificate", saved);
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    remove_key_val(g.obj0(), "camera_visibility_identical");
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    remove_key_val(g.obj0(), "world_draw_dependencies");
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    arr_mut_val(
        &mut arr_mut_val(g.obj0(), &["world_draw_dependencies", "model", "source"])[0],
        &["records"],
    )
    .pop();
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn absolute_contact_receipt_domain_and_placement_checks() {
    let mut g = Gate::new();
    g.contact_fixture();
    assert_eq!(g.execute(), "PASS");
    for cert in g.certs() {
        cert.set("query_domains_identical", Value::Bool(false));
    }
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.contact_fixture();
    for cert in g.certs() {
        arr_mut_val(cert, &["body_catalog"])[0].set("ordnance", Value::Bool(false));
        let catalog = cert.get("body_catalog").unwrap().clone();
        cert.set(
            "body_catalog_sha256",
            Value::Str(digest_val(&catalog).unwrap()),
        );
    }
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.contact_fixture();
    g.obj0().set("index", Value::Int(1));
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn world_gpu_and_native_identity_placement_coverage() {
    let mut g = Gate::new();
    let cert = gpu_bounds_tests::certificate_val();
    g.obj0().set(
        "scene_surface_certificates",
        Value::obj([("model", cert.clone()), ("lowd", cert)]),
    );
    assert_eq!(g.execute(), "PASS");
    g.obj0().set("index", Value::Int(1));
    assert_eq!(g.execute(), "FAIL");
    g.obj0().set("index", Value::Int(0));
    for value in g.certs() {
        remove_key_val(value, "world_gpu_bounds");
    }
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    let a = identity_tests::Fx::new(&g.tmp.0.join("native-a"));
    let b = identity_tests::Fx::new(&g.tmp.0.join("native-b"));
    let mut baseline = identity_tests::identity_val(&a, &b, identity_tests::BOX).unwrap();
    g.obj0().set("index", Value::Int(1));
    arr_mut_val(g.row0(), &["objects"]).push(baseline.clone());
    g.row0().set("placements", Value::Int(2));
    g.row0()
        .set("counts", val(r#"{"pass":1,"baseline_input_identity":1}"#));
    assert_eq!(g.execute(), "PASS");
    baseline.set("index", Value::Int(1));
    arr_mut_val(g.row0(), &["objects"])[1] = baseline;
    assert_eq!(g.execute(), "FAIL");
}

#[test]
fn map_catalog_and_object_count_integrity() {
    let mut g = Gate::new();
    let copy = g.obj0().clone();
    arr_mut_val(g.row0(), &["objects"]).push(copy);
    g.row0().set("placements", Value::Int(2));
    g.row0().set("counts", val(r#"{"pass":2}"#));
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.receipt.set("maps", val("[]"));
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    arr_mut_val(&mut g.receipt, &["maps"]).pop();
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    let maps = arr_mut_val(&mut g.receipt, &["maps"]);
    let first = maps[0].clone();
    *maps.last_mut().unwrap() = first;
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.row0().set("extra_source_placements", Value::Int(1));
    assert_eq!(g.execute(), "FAIL");

    let mut g = Gate::new();
    g.obj0().set("status", Value::Str("offender".into()));
    assert_eq!(g.execute(), "FAIL");

    for status in ["offender", "unmeasured", "no_render_geometry"] {
        let mut g = Gate::new();
        g.row0().set("counts", val(&format!(r#"{{"{status}":1}}"#)));
        g.row0()
            .set("objects", val(&format!(r#"[{{"status":"{status}"}}]"#)));
        assert_eq!(g.execute(), "FAIL", "{status}");
    }
}

#[test]
fn legacy_method_missing_certs_and_companion_failures() {
    let receipt_edits: Vec<fn(&mut Value)> = vec![
        |r| r.set("schema", Value::Int(1)),
        |r| {
            r.set(
                "method",
                Value::Str("sampled_bidirectional_render_collision_differential".into()),
            )
        },
        |r| r.set("tolerance_m", Value::Float(0.1)),
        |r| {
            let paths = at_mut_val(r, &["source_paths"]);
            let stale = format!(
                "{}-stale",
                paths.get("xbox").and_then(Value::as_str).unwrap()
            );
            paths.set("xbox", Value::Str(stale));
        },
    ];
    for (n, edit) in receipt_edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(&mut g.receipt);
        assert_eq!(g.execute(), "FAIL", "receipt edit {n}");
    }

    let obj_edits: Vec<fn(&mut Value)> = vec![
        |o| remove_key_val(o, "scene_surface_certificates"),
        |o| remove_key_val(o, "class_collision_identical"),
        |o| remove_key_val(at_mut_val(o, &["scene_surface_certificates"]), "lowd"),
    ];
    for (n, edit) in obj_edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(g.obj0());
        assert_eq!(g.execute(), "FAIL", "obj edit {n}");
    }

    let row_edits: Vec<fn(&mut Value)> = vec![
        |r| remove_key_val(r, "terrain"),
        |r| remove_key_val(r, "attachment"),
        |r| {
            let a = at_mut_val(r, &["attachment"]);
            a.set("status", Value::Str("unmeasured".into()));
            a.set("complete", Value::Bool(false));
        },
    ];
    for (n, edit) in row_edits.into_iter().enumerate() {
        let mut g = Gate::new();
        edit(g.row0());
        assert_eq!(g.execute(), "FAIL", "row edit {n}");
    }
}
