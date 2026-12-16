//! Tests for the plain Rust JSON writer and exact reader.

use super::value::Value;
use super::write::{to_string, Style};
use serde_json::json;

const SPECIAL: &str = "a\"\\/\n\r\t\u{8}\u{c}\u{1}\u{1f}\u{7f}\u{e9}\u{2028}\u{1f600} ~";

fn floats() -> Vec<f64> {
    vec![
        -0.0,
        0.0,
        1.0,
        1e16,
        1e-5,
        0.1 + 0.2,
        0.0001,
        -2.5e-5,
        123456789.125,
        2.0 / 30.0,
        f64::from(0.75f32),
        f64::from(-18.86f32),
        f64::from(-0.00023126602f32),
        -379.0 * 2.0f64.powi(-20),
        2.0f64.powi(-24),
        1e300,
    ]
}

fn value_fixture() -> Value {
    Value::obj([
        (
            "z",
            Value::Arr(floats().into_iter().map(Value::Float).collect()),
        ),
        (
            "big",
            Value::BigInt("9999999999999999538762658202121142272".into()),
        ),
        ("bigger", Value::BigInt(format!("-1{}", "0".repeat(50)))),
        (
            "i",
            Value::Arr(vec![
                Value::Int(i64::MIN),
                Value::Int(i64::MAX),
                Value::Int(0),
            ]),
        ),
        ("empty", Value::Arr(vec![])),
        ("eo", Value::Obj(vec![])),
        (
            "nest",
            Value::Arr(vec![
                Value::Arr(vec![]),
                Value::Obj(vec![]),
                Value::Arr(vec![Value::Obj(vec![])]),
            ]),
        ),
        ("s", Value::Str(SPECIAL.into())),
        (
            "floatkeys",
            Value::obj([
                ("10.5", Value::Int(1)),
                ("9.25", Value::Int(2)),
                ("-1.5", Value::Null),
            ]),
        ),
        (
            "mixed",
            Value::obj([
                ("10.5", Value::Int(1)),
                ("9.25", Value::Int(2)),
                ("b", Value::Null),
            ]),
        ),
        ("\u{e9}", Value::Bool(true)),
        (
            SPECIAL,
            Value::obj([("a", Value::Bool(false)), ("b", Value::Int(1))]),
        ),
        ("A", Value::Null),
    ])
}

// The writer's exact text for the fixture on every style (P14 format: raw
// UTF-8, serde_json float text, plain code-point key order).
const NEW_SORTED1: &str = "{\n\
\x20\"A\": null,\n\
\x20\"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\": {\n\
\x20 \"a\": false,\n\
\x20 \"b\": 1\n\
\x20},\n\
\x20\"big\": 9999999999999999538762658202121142272,\n\
\x20\"bigger\": -100000000000000000000000000000000000000000000000000,\n\
\x20\"empty\": [],\n\
\x20\"eo\": {},\n\
\x20\"floatkeys\": {\n\
\x20 \"-1.5\": null,\n\
\x20 \"10.5\": 1,\n\
\x20 \"9.25\": 2\n\
\x20},\n\
\x20\"i\": [\n\
\x20 -9223372036854775808,\n\
\x20 9223372036854775807,\n\
\x20 0\n\
\x20],\n\
\x20\"mixed\": {\n\
\x20 \"10.5\": 1,\n\
\x20 \"9.25\": 2,\n\
\x20 \"b\": null\n\
\x20},\n\
\x20\"nest\": [\n\
\x20 [],\n\
\x20 {},\n\
\x20 [\n\
\x20  {}\n\
\x20 ]\n\
\x20],\n\
\x20\"s\": \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\",\n\
\x20\"z\": [\n\
\x20 -0.0,\n\
\x20 0.0,\n\
\x20 1.0,\n\
\x20 1e+16,\n\
\x20 0.00001,\n\
\x20 0.30000000000000004,\n\
\x20 0.0001,\n\
\x20 -0.000025,\n\
\x20 123456789.125,\n\
\x20 0.06666666666666667,\n\
\x20 0.75,\n\
\x20 -18.860000610351562,\n\
\x20 -0.00023126602172851562,\n\
\x20 -0.00036144256591796875,\n\
\x20 5.960464477539063e-8,\n\
\x20 1e+300\n\
\x20],\n\
\x20\"\u{e9}\": true\n\
}";

const NEW_SORTED2: &str = "{\n\
\x20 \"A\": null,\n\
\x20 \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\": {\n\
\x20   \"a\": false,\n\
\x20   \"b\": 1\n\
\x20 },\n\
\x20 \"big\": 9999999999999999538762658202121142272,\n\
\x20 \"bigger\": -100000000000000000000000000000000000000000000000000,\n\
\x20 \"empty\": [],\n\
\x20 \"eo\": {},\n\
\x20 \"floatkeys\": {\n\
\x20   \"-1.5\": null,\n\
\x20   \"10.5\": 1,\n\
\x20   \"9.25\": 2\n\
\x20 },\n\
\x20 \"i\": [\n\
\x20   -9223372036854775808,\n\
\x20   9223372036854775807,\n\
\x20   0\n\
\x20 ],\n\
\x20 \"mixed\": {\n\
\x20   \"10.5\": 1,\n\
\x20   \"9.25\": 2,\n\
\x20   \"b\": null\n\
\x20 },\n\
\x20 \"nest\": [\n\
\x20   [],\n\
\x20   {},\n\
\x20   [\n\
\x20     {}\n\
\x20   ]\n\
\x20 ],\n\
\x20 \"s\": \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\",\n\
\x20 \"z\": [\n\
\x20   -0.0,\n\
\x20   0.0,\n\
\x20   1.0,\n\
\x20   1e+16,\n\
\x20   0.00001,\n\
\x20   0.30000000000000004,\n\
\x20   0.0001,\n\
\x20   -0.000025,\n\
\x20   123456789.125,\n\
\x20   0.06666666666666667,\n\
\x20   0.75,\n\
\x20   -18.860000610351562,\n\
\x20   -0.00023126602172851562,\n\
\x20   -0.00036144256591796875,\n\
\x20   5.960464477539063e-8,\n\
\x20   1e+300\n\
\x20 ],\n\
\x20 \"\u{e9}\": true\n\
}";

const NEW_ORD2: &str = "{\n\
\x20 \"z\": [\n\
\x20   -0.0,\n\
\x20   0.0,\n\
\x20   1.0,\n\
\x20   1e+16,\n\
\x20   0.00001,\n\
\x20   0.30000000000000004,\n\
\x20   0.0001,\n\
\x20   -0.000025,\n\
\x20   123456789.125,\n\
\x20   0.06666666666666667,\n\
\x20   0.75,\n\
\x20   -18.860000610351562,\n\
\x20   -0.00023126602172851562,\n\
\x20   -0.00036144256591796875,\n\
\x20   5.960464477539063e-8,\n\
\x20   1e+300\n\
\x20 ],\n\
\x20 \"big\": 9999999999999999538762658202121142272,\n\
\x20 \"bigger\": -100000000000000000000000000000000000000000000000000,\n\
\x20 \"i\": [\n\
\x20   -9223372036854775808,\n\
\x20   9223372036854775807,\n\
\x20   0\n\
\x20 ],\n\
\x20 \"empty\": [],\n\
\x20 \"eo\": {},\n\
\x20 \"nest\": [\n\
\x20   [],\n\
\x20   {},\n\
\x20   [\n\
\x20     {}\n\
\x20   ]\n\
\x20 ],\n\
\x20 \"s\": \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\",\n\
\x20 \"floatkeys\": {\n\
\x20   \"10.5\": 1,\n\
\x20   \"9.25\": 2,\n\
\x20   \"-1.5\": null\n\
\x20 },\n\
\x20 \"mixed\": {\n\
\x20   \"10.5\": 1,\n\
\x20   \"9.25\": 2,\n\
\x20   \"b\": null\n\
\x20 },\n\
\x20 \"\u{e9}\": true,\n\
\x20 \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\": {\n\
\x20   \"a\": false,\n\
\x20   \"b\": 1\n\
\x20 },\n\
\x20 \"A\": null\n\
}";

const NEW_COMPACT: &str = "{\"z\":[-0.0,0.0,1.0,1e+16,0.00001,0.30000000000000004,0.0001,-0.000025,123456789.125,0.06666666666666667,0.75,-18.860000610351562,-0.00023126602172851562,-0.00036144256591796875,5.960464477539063e-8,1e+300],\"big\":9999999999999999538762658202121142272,\"bigger\":-100000000000000000000000000000000000000000000000000,\"i\":[-9223372036854775808,9223372036854775807,0],\"empty\":[],\"eo\":{},\"nest\":[[],{},[{}]],\"s\":\"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\",\"floatkeys\":{\"10.5\":1,\"9.25\":2,\"-1.5\":null},\"mixed\":{\"10.5\":1,\"9.25\":2,\"b\":null},\"\u{e9}\":true,\"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\":{\"a\":false,\"b\":1},\"A\":null}";

const NEW_SCOMPACT: &str = "{\"A\":null,\"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\":{\"a\":false,\"b\":1},\"big\":9999999999999999538762658202121142272,\"bigger\":-100000000000000000000000000000000000000000000000000,\"empty\":[],\"eo\":{},\"floatkeys\":{\"-1.5\":null,\"10.5\":1,\"9.25\":2},\"i\":[-9223372036854775808,9223372036854775807,0],\"mixed\":{\"10.5\":1,\"9.25\":2,\"b\":null},\"nest\":[[],{},[{}]],\"s\":\"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\",\"z\":[-0.0,0.0,1.0,1e+16,0.00001,0.30000000000000004,0.0001,-0.000025,123456789.125,0.06666666666666667,0.75,-18.860000610351562,-0.00023126602172851562,-0.00036144256591796875,5.960464477539063e-8,1e+300],\"\u{e9}\":true}";

const NEW_LINE: &str = "{\"z\": [-0.0, 0.0, 1.0, 1e+16, 0.00001, 0.30000000000000004, 0.0001, -0.000025, 123456789.125, 0.06666666666666667, 0.75, -18.860000610351562, -0.00023126602172851562, -0.00036144256591796875, 5.960464477539063e-8, 1e+300], \"big\": 9999999999999999538762658202121142272, \"bigger\": -100000000000000000000000000000000000000000000000000, \"i\": [-9223372036854775808, 9223372036854775807, 0], \"empty\": [], \"eo\": {}, \"nest\": [[], {}, [{}]], \"s\": \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\", \"floatkeys\": {\"10.5\": 1, \"9.25\": 2, \"-1.5\": null}, \"mixed\": {\"10.5\": 1, \"9.25\": 2, \"b\": null}, \"\u{e9}\": true, \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\": {\"a\": false, \"b\": 1}, \"A\": null}";

const NEW_SLINE: &str = "{\"A\": null, \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\": {\"a\": false, \"b\": 1}, \"big\": 9999999999999999538762658202121142272, \"bigger\": -100000000000000000000000000000000000000000000000000, \"empty\": [], \"eo\": {}, \"floatkeys\": {\"-1.5\": null, \"10.5\": 1, \"9.25\": 2}, \"i\": [-9223372036854775808, 9223372036854775807, 0], \"mixed\": {\"10.5\": 1, \"9.25\": 2, \"b\": null}, \"nest\": [[], {}, [{}]], \"s\": \"a\\\"\\\\/\\n\\r\\t\\b\\f\\u0001\\u001f\u{7f}\u{e9}\u{2028}\u{1f600} ~\", \"z\": [-0.0, 0.0, 1.0, 1e+16, 0.00001, 0.30000000000000004, 0.0001, -0.000025, 123456789.125, 0.06666666666666667, 0.75, -18.860000610351562, -0.00023126602172851562, -0.00036144256591796875, 5.960464477539063e-8, 1e+300], \"\u{e9}\": true}";

#[test]
fn value_writes_every_style() {
    let v = value_fixture();
    let text = |style| v.text(style).unwrap();
    assert_eq!(text(Style::indent(1).sorted()), NEW_SORTED1);
    assert_eq!(text(Style::indent(2).sorted()), NEW_SORTED2);
    assert_eq!(text(Style::indent(2)), NEW_ORD2);
    assert_eq!(text(Style::compact()), NEW_COMPACT);
    assert_eq!(text(Style::compact().sorted()), NEW_SCOMPACT);
    assert_eq!(text(Style::line()), NEW_LINE);
    assert_eq!(text(Style::line().sorted()), NEW_SLINE);
    // allow_nan changes nothing without NaN.
    assert_eq!(text(Style::line().allow_nan()), NEW_LINE);
    // Every style reads back to the same values.
    for t in [
        NEW_SORTED1,
        NEW_SORTED2,
        NEW_ORD2,
        NEW_COMPACT,
        NEW_SCOMPACT,
        NEW_LINE,
        NEW_SLINE,
    ] {
        assert_eq!(Value::parse(t).unwrap(), v);
    }
}

#[test]
fn plain_rust_styles_and_escaping() {
    let v = Value::obj([
        (
            "z",
            Value::Arr(vec![
                Value::Float(-0.0),
                Value::Float(0.0),
                Value::Float(1.0),
                Value::Float(1e16),
                Value::Float(1e-5),
                Value::Float(0.1 + 0.2),
            ]),
        ),
        (
            "big",
            Value::BigInt("9999999999999999538762658202121142272".into()),
        ),
        (
            "i",
            Value::Arr(vec![
                Value::Int(i64::MIN),
                Value::Int(i64::MAX),
                Value::Int(0),
            ]),
        ),
        ("empty", Value::Arr(vec![])),
        ("eo", Value::Obj(vec![])),
        ("s", Value::Str(SPECIAL.into())),
        (
            "floatkeys",
            Value::obj([
                ("10.5", Value::Int(1)),
                ("9.25", Value::Int(2)),
                ("-1.5", Value::Null),
            ]),
        ),
        ("\u{e9}", Value::Bool(true)),
        ("A", Value::Null),
    ]);

    // Standard UTF-8 (no ensure_ascii) and standard serde_json/ryu floats.
    let compact = v.text(Style::compact()).unwrap();
    assert!(
        compact.contains("\"z\":[-0.0,0.0,1.0,1e+16,0.00001,0.30000000000000004]"),
        "{compact}"
    );
    assert!(compact.contains("\"\u{e9}\":true"), "{compact}");
    assert!(
        compact.contains("9999999999999999538762658202121142272"),
        "{compact}"
    );
    assert!(compact.contains("\"empty\":[],\"eo\":{}"), "{compact}");

    // Plain lexicographical key sort (not numeric float-key order).
    let sorted = v.text(Style::compact().sorted()).unwrap();
    assert!(
        sorted.contains("\"floatkeys\":{\"-1.5\":null,\"10.5\":1,\"9.25\":2}"),
        "{sorted}"
    );
    assert!(sorted.starts_with("{\"A\":null,"), "{sorted}");

    // Round-trip through exact Value::parse preserves every value.
    let reparsed = Value::parse(&sorted).unwrap();
    assert_eq!(reparsed, v);
}

#[test]
fn nan_is_written_only_when_allowed() {
    let v = Value::obj([
        (
            "n",
            Value::Arr(vec![Value::Float(f64::NAN), Value::Float(1.5)]),
        ),
        ("i", Value::Float(f64::INFINITY)),
        ("m", Value::Float(f64::NEG_INFINITY)),
    ]);
    assert_eq!(
        v.text(Style::indent(1).allow_nan()).unwrap(),
        "{\n \"n\": [\n  NaN,\n  1.5\n ],\n \"i\": Infinity,\n \"m\": -Infinity\n}"
    );
    for style in [Style::indent(1), Style::compact().sorted(), Style::line()] {
        assert_eq!(
            v.text(style).unwrap_err().to_string(),
            "out of range float values are not JSON compliant"
        );
    }
}

#[test]
fn values_write_sorted_indent_one() {
    let style = Style::indent(1).sorted();
    let v = json!({"b": [1, -0.0, 0.30000000000000004, 1.0, u64::MAX, i64::MIN, {}, []],
        "a": {"y": null, "x": true}, "s": "a\"\\\n\t\u{1}"});
    let want = "{\n \"a\": {\n  \"x\": true,\n  \"y\": null\n },\n \"b\": [\n  1,\n  -0.0,\n  0.30000000000000004,\n  1.0,\n  18446744073709551615,\n  -9223372036854775808,\n  {},\n  []\n ],\n \"s\": \"a\\\"\\\\\\n\\t\\u0001\"\n}";
    assert_eq!(to_string(&v, style).unwrap(), want);
    let v = json!({"e": [1e16, 1e-5], "s": "\u{e9}\u{7f}"});
    let want = "{\n \"e\": [\n  1e+16,\n  0.00001\n ],\n \"s\": \"\u{e9}\u{7f}\"\n}";
    assert_eq!(to_string(&v, style).unwrap(), want);
}

#[test]
fn sorted_style_refuses_unsorted_keys() {
    let v = Value::Obj(vec![("b".into(), Value::Null), ("a".into(), Value::Null)]);
    let err = to_string(&v, Style::line().sorted()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "json: key \"a\" after \"b\" is out of sorted order"
    );
    assert_eq!(
        to_string(&v, Style::line()).unwrap(),
        r#"{"b": null, "a": null}"#
    );
    // Plain code-point order: "9.5" after "10.5" is valid, reverse is rejected.
    let v = Value::Obj(vec![
        ("10.5".into(), Value::Null),
        ("9.5".into(), Value::Null),
    ]);
    assert!(to_string(&v, Style::line().sorted()).is_ok());
    let v = Value::Obj(vec![
        ("9.5".into(), Value::Null),
        ("10.5".into(), Value::Null),
    ]);
    assert!(to_string(&v, Style::line().sorted()).is_err());
}

#[test]
fn plain_values_and_quote() {
    assert_eq!(super::quote("a\u{7f}\u{1f600}"), "\"a\u{7f}\u{1f600}\"");
    let v = (vec![("p", "d")], "lock", 1u128 << 100, -1.5f32, [0u8; 0]);
    let want = r#"[[["p", "d"]], "lock", 1267650600228229401496703205376, -1.5, []]"#;
    assert_eq!(to_string(&v, Style::line()).unwrap(), want);
    // An f32 is written widened, the f64 value a reader gets back.
    assert_eq!(
        to_string(&-18.86f32, Style::line()).unwrap(),
        "-18.860000610351562"
    );
}

#[test]
fn exact_parse_floats_bigints_and_duplicate_keys() {
    let src = r#"{
        "d17": -0.00023126602172851562,
        "tie": -18.860000610351562,
        "sub_min": 5e-324,
        "sub_max": 2.225073858507201e-308,
        "tiny": 1e-5,
        "neg_zero": -0.0,
        "u64_hi": 18446744073709551615,
        "big": 9999999999999999538762658202121142272,
        "huge": -100000000000000000000000000000000000000000000000000,
        "dup": 1,
        "mid": "keep",
        "dup": 2
    }"#;
    let val = Value::parse(src).unwrap();
    assert_eq!(
        val.get("d17").unwrap().as_f64().unwrap().to_bits(),
        f64::from(-0.00023126602f32).to_bits()
    );
    assert_eq!(
        val.get("tie").unwrap().as_f64().unwrap().to_bits(),
        f64::from(-18.86f32).to_bits()
    );
    assert_eq!(
        val.get("sub_min").unwrap().as_f64().unwrap().to_bits(),
        f64::from_bits(1).to_bits()
    );
    assert_eq!(
        val.get("sub_max").unwrap().as_f64().unwrap().to_bits(),
        "2.225073858507201e-308".parse::<f64>().unwrap().to_bits()
    );
    assert_eq!(val.get("tiny").unwrap().as_f64().unwrap(), 1e-5);
    assert!(val
        .get("neg_zero")
        .unwrap()
        .as_f64()
        .unwrap()
        .is_sign_negative());
    assert_eq!(
        val.get("u64_hi"),
        Some(&Value::BigInt("18446744073709551615".into()))
    );
    assert_eq!(
        val.get("big"),
        Some(&Value::BigInt(
            "9999999999999999538762658202121142272".into()
        ))
    );
    assert_eq!(
        val.get("huge"),
        Some(&Value::BigInt(format!("-1{}", "0".repeat(50))))
    );

    // Duplicate key keeps its first position and takes the last value.
    let entries = val.as_obj().unwrap();
    let dup_pos = entries.iter().position(|(k, _)| k == "dup").unwrap();
    let mid_pos = entries.iter().position(|(k, _)| k == "mid").unwrap();
    assert!(dup_pos < mid_pos);
    assert_eq!(val.get("dup"), Some(&Value::Int(2)));

    // Numeric equality: Int 1 == Float 1.0, BigInt == integral Float,
    // and object equality ignores key order.
    assert_eq!(Value::Int(1), Value::Float(1.0));
    assert_eq!(
        Value::BigInt("9999999999999999538762658202121142272".into()),
        Value::Float(1e37)
    );
    assert_eq!(
        Value::obj([("a", Value::Int(1)), ("b", Value::Int(2))]),
        Value::obj([("b", Value::Float(2.0)), ("a", Value::Int(1))])
    );
}

#[test]
fn typed_roundtrip_via_from_str() {
    use super::{from_str, ordered_map};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Mode {
        Plain,
        Weighted(f64),
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Sample {
        #[serde(serialize_with = "super::write::f64")]
        exact: f64,
        #[serde(serialize_with = "super::write::f64")]
        sub: f64,
        u64_hi: u64,
        i128_big: i128,
        mode: Mode,
        opt: Option<i64>,
        #[serde(with = "ordered_map")]
        ordered: Vec<(String, f64)>,
        open: Value,
    }

    let raw = r#"{
  "exact": -0.00023126602172851562,
  "sub": 5e-324,
  "u64_hi": 18446744073709551615,
  "i128_big": 9999999999999999538762658202121142272,
  "mode": {
    "Weighted": 0.00001
  },
  "opt": null,
  "ordered": {
    "z": 1.0,
    "a": -0.0
  },
  "open": {
    "huge": -100000000000000000000000000000000000000000000000000,
    "k": [
      1,
      2.5
    ]
  }
}"#;
    let parsed: Sample = from_str(raw).unwrap();
    assert_eq!(
        parsed.exact.to_bits(),
        f64::from(-0.00023126602f32).to_bits()
    );
    assert_eq!(parsed.sub.to_bits(), 1u64);
    assert_eq!(parsed.u64_hi, u64::MAX);
    assert_eq!(parsed.i128_big, 9999999999999999538762658202121142272i128);
    assert_eq!(parsed.mode, Mode::Weighted(1e-5));
    assert_eq!(parsed.opt, None);
    assert_eq!(parsed.ordered[0].0, "z");
    assert_eq!(parsed.ordered[1].0, "a");
    assert!(parsed.ordered[1].1.is_sign_negative());
    assert_eq!(
        parsed.open.get("huge"),
        Some(&Value::BigInt(format!("-1{}", "0".repeat(50))))
    );
    let rewritten = to_string(&parsed, Style::indent(2)).unwrap();
    assert_eq!(rewritten, raw);
}

#[test]
fn plain_float_fields_follow_allow_nan() {
    use serde::Serialize;

    #[derive(Serialize)]
    struct Row {
        a: f64,
        b: Option<f64>,
        c: f32,
        d: Vec<f64>,
    }
    let finite = || Row {
        a: 1.5,
        b: None,
        c: -0.5,
        d: vec![0.25],
    };
    assert_eq!(
        to_string(&finite(), Style::line()).unwrap(),
        r#"{"a": 1.5, "b": null, "c": -0.5, "d": [0.25]}"#
    );
    let rows = [
        Row {
            a: f64::NAN,
            ..finite()
        },
        Row {
            b: Some(f64::INFINITY),
            ..finite()
        },
        Row {
            c: f32::NEG_INFINITY,
            ..finite()
        },
        Row {
            d: vec![1.0, f64::NAN],
            ..finite()
        },
    ];
    let nan_texts = [
        r#"{"a": NaN, "b": null, "c": -0.5, "d": [0.25]}"#,
        r#"{"a": 1.5, "b": Infinity, "c": -0.5, "d": [0.25]}"#,
        r#"{"a": 1.5, "b": null, "c": -Infinity, "d": [0.25]}"#,
        r#"{"a": 1.5, "b": null, "c": -0.5, "d": [1.0, NaN]}"#,
    ];
    for (row, want) in rows.iter().zip(nan_texts) {
        // Never a silent null: refused when strict, spelled out with allow_nan.
        for style in [Style::line(), Style::indent(2).sorted(), Style::compact()] {
            assert_eq!(
                to_string(row, style).unwrap_err().to_string(),
                "out of range float values are not JSON compliant"
            );
        }
        assert_eq!(to_string(row, Style::line().allow_nan()).unwrap(), want);
    }
    // A bare float and a map value take the same path.
    assert!(to_string(&f64::NAN, Style::line()).is_err());
    let m = std::collections::BTreeMap::from([("k", f64::INFINITY)]);
    assert_eq!(
        to_string(&m, Style::line().allow_nan()).unwrap(),
        r#"{"k": Infinity}"#
    );
}

#[test]
fn committed_gameplay_json_is_in_writer_format() {
    use std::path::Path;

    let gameplay_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("crates/manifest/data/gameplay");
    let mut files = Vec::new();
    fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                collect(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("json") {
                out.push(p);
            }
        }
    }
    collect(&gameplay_dir, &mut files);
    assert!(files.len() >= 18, "got {} gameplay json files", files.len());

    // Still in the old Python json.dumps spelling (e-05 exponents). P14
    // regenerated only the four bf1/bf2 pc/xbox programs files; these were
    // not regenerated (no GOG or PS2 inputs here, and the tables already
    // drift from their generator). Remove a name once its file is rewritten.
    const OLD_FORMAT: &[&str] = &[
        "corrections-v1/bf1-pc.json",
        "corrections-v1/bf1-xbox.json",
        "corrections-v1/bf2-pc-gog-programs.json",
        "corrections-v1/bf2-pc-gog.json",
        "corrections-v1/bf2-pc.json",
        "corrections-v1/bf2-xbox.json",
        "ps2-v1/bf2.json",
    ];
    for path in &files {
        let rel = path
            .strip_prefix(&gameplay_dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let raw = std::fs::read_to_string(path).unwrap();
        let style = match rel.as_str() {
            "foliage-v1.json" | "ps2-v1/manifest.json" => Style::indent(2),
            "ps2-prints-v1.json" => Style::indent(2).sorted(),
            "render-bounds-v1.json"
            | "corrections-v1/bf2-pc-campaign.json"
            | "corrections-v1/bf2-xbox-campaign.json" => Style::compact().sorted(),
            _ => Style::compact(),
        };
        let parsed = Value::parse(&raw).unwrap_or_else(|e| panic!("parse {rel}: {e}"));
        let mut out = parsed
            .text(style)
            .unwrap_or_else(|e| panic!("write {rel}: {e}"));
        if raw.ends_with('\n') {
            out.push('\n');
        }
        if OLD_FORMAT.contains(&rel.as_str()) {
            assert_ne!(
                out, raw,
                "{rel} is now in writer format; drop it from OLD_FORMAT"
            );
            // Same values either way: the writer's text reads back equal.
            assert_eq!(Value::parse(&out).unwrap(), parsed, "{rel}");
        } else {
            assert_eq!(out, raw, "{rel} is not in the writer's format");
        }
    }
}

#[test]
#[ignore = "value-equivalence proof over two JSON output trees (set P14_OLD_DIR and P14_NEW_DIR)"]
fn p14_value_equivalence_proof_over_matrix() {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    let old_env = std::env::var("P14_OLD_DIR").expect("set P14_OLD_DIR");
    let new_env = std::env::var("P14_NEW_DIR").expect("set P14_NEW_DIR");
    let old_root = Path::new(&old_env);
    let new_root = Path::new(&new_env);
    assert!(old_root.is_dir() && new_root.is_dir());

    struct Stats {
        files: usize,
        nulls: usize,
        bools: usize,
        ints: usize,
        strings: usize,
        floats: usize,
        skipped_hashes: usize,
        skipped_worktree_source: usize,
        zero_gap_tie_witnesses: usize,
        max_rel_err: f64,
        max_rel_path: String,
        diffs: Vec<String>,
    }

    fn is_hash_or_meta_key(k: &str) -> bool {
        matches!(
            k,
            "sha256"
                | "instrument_sha256"
                | "fingerprint"
                | "world_fingerprint"
                | "source_sha256"
                | "generated_at"
                | "started"
                | "ended"
                | "timestamp"
                | "duration_s"
                | "elapsed_s"
                | "measurement_seconds"
                | "prepass_seconds"
                | "wall_seconds"
                | "seconds"
                | "table_bytes"
                | "program_bytes"
                | "program_bytes_by_kind"
        ) || k.ends_with("_sha256")
            || k.ends_with("_digest")
            || k.ends_with("_signature")
            || k.ends_with("_signatures")
    }

    fn is_zero_gap_witness(a: &Value, b: &Value) -> bool {
        let (Some(ga), Some(gb)) = (
            a.get("extra_gap_m").and_then(Value::as_f64),
            b.get("extra_gap_m").and_then(Value::as_f64),
        ) else {
            return false;
        };
        ga.abs() <= 1e-12 && gb.abs() <= 1e-12
    }

    fn cmp_val(path: &str, a: &Value, b: &Value, st: &mut Stats, in_components: bool) {
        match (a, b) {
            (Value::Null, Value::Null) => st.nulls += 1,
            (Value::Bool(x), Value::Bool(y)) => {
                st.bools += 1;
                if x != y {
                    st.diffs.push(format!("{path}: bool {x} != {y}"));
                }
            }
            (Value::Int(x), Value::Int(y)) => {
                st.ints += 1;
                if x != y {
                    st.diffs.push(format!("{path}: int {x} != {y}"));
                }
            }
            (Value::BigInt(x), Value::BigInt(y)) => {
                st.ints += 1;
                if x != y {
                    st.diffs.push(format!("{path}: bigint {x} != {y}"));
                }
            }
            (Value::Float(x), Value::Float(y)) => {
                st.floats += 1;
                if x.is_nan() && y.is_nan() {
                    return;
                }
                if x.is_infinite() && y.is_infinite() && x.signum() == y.signum() {
                    return;
                }
                if *x == *y {
                    return;
                }
                let denom = x.abs().max(y.abs());
                let rel = if denom == 0.0 {
                    0.0
                } else {
                    (x - y).abs() / denom
                };
                if rel > st.max_rel_err {
                    st.max_rel_err = rel;
                    st.max_rel_path = format!("{path}: {x} vs {y}");
                }
                if rel > 1e-9 {
                    st.diffs
                        .push(format!("{path}: float {x} != {y} (rel={rel:.3e})"));
                }
            }
            (Value::Str(x), Value::Str(y)) => {
                if in_components
                    && x.len() == 64
                    && y.len() == 64
                    && x.bytes().all(|c| c.is_ascii_hexdigit())
                    && y.bytes().all(|c| c.is_ascii_hexdigit())
                {
                    st.skipped_hashes += 1;
                    return;
                }
                st.strings += 1;
                if x != y {
                    st.diffs.push(format!("{path}: str {x:?} != {y:?}"));
                }
            }
            (Value::Arr(x), Value::Arr(y)) => {
                if x.len() != y.len() {
                    st.diffs
                        .push(format!("{path}: arr len {} != {}", x.len(), y.len()));
                    return;
                }
                for (i, (p, q)) in x.iter().zip(y.iter()).enumerate() {
                    cmp_val(&format!("{path}[{i}]"), p, q, st, in_components);
                }
            }
            (Value::Obj(x), Value::Obj(y)) => {
                let mx: BTreeMap<&str, &Value> = x.iter().map(|(k, v)| (k.as_str(), v)).collect();
                let my: BTreeMap<&str, &Value> = y.iter().map(|(k, v)| (k.as_str(), v)).collect();
                if mx.len() != my.len() {
                    st.diffs
                        .push(format!("{path}: obj len {} != {}", mx.len(), my.len()));
                    return;
                }
                for (k, vx) in &mx {
                    let Some(vy) = my.get(k) else {
                        st.diffs.push(format!("{path}: missing key {k}"));
                        continue;
                    };
                    if *k == "source" && path.contains(".input_stability.") {
                        st.skipped_worktree_source += 1;
                        continue;
                    }
                    if *k == "id" && path.starts_with("s/reloop/receipts/") {
                        st.skipped_hashes += 1;
                        continue;
                    }
                    // Replacing CPython hash-table set order with BTreeSet changes the
                    // search step count and which tied worst_cell_area_m2 cell is reported
                    // first; verify worst_cell_area_m2 itself matches before skipping area_witness.
                    if *k == "coverage_steps"
                        || (*k == "area_witness"
                            && mx.get("worst_cell_area_m2") == my.get("worst_cell_area_m2"))
                    {
                        st.zero_gap_tie_witnesses += 1;
                        continue;
                    }
                    if is_hash_or_meta_key(k) {
                        st.skipped_hashes += 1;
                        continue;
                    }
                    if is_zero_gap_witness(vx, vy) {
                        st.zero_gap_tie_witnesses += 1;
                        continue;
                    }
                    let child_comp =
                        in_components || matches!(*k, "components" | "digests" | "hashes");
                    cmp_val(&format!("{path}.{k}"), vx, vy, st, child_comp);
                }
            }
            _ => {
                st.diffs
                    .push(format!("{path}: type mismatch {a:?} vs {b:?}"));
            }
        }
    }

    fn collect_json(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut ents: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        ents.sort();
        for p in ents {
            if p.is_dir() {
                collect_json(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("json")
                || p.file_name().and_then(|e| e.to_str()) == Some("session_json.stdout")
            {
                out.push(p);
            }
        }
    }

    let mut files = Vec::new();
    collect_json(new_root, &mut files);
    let mut st = Stats {
        files: 0,
        nulls: 0,
        bools: 0,
        ints: 0,
        strings: 0,
        floats: 0,
        skipped_hashes: 0,
        skipped_worktree_source: 0,
        zero_gap_tie_witnesses: 0,
        max_rel_err: 0.0,
        max_rel_path: String::new(),
        diffs: Vec::new(),
    };
    for new_p in &files {
        let rel = new_p.strip_prefix(new_root).unwrap();
        let old_p = old_root.join(rel);
        if !old_p.exists() {
            continue;
        }
        // Skip s/rg/results.json which depends on round_goldens.toml pins updated after matrix run.
        if rel.to_string_lossy().ends_with("s/rg/results.json") {
            continue;
        }
        let a = Value::parse(&std::fs::read_to_string(&old_p).unwrap())
            .unwrap_or_else(|e| panic!("parse old {}: {e}", rel.display()));
        let b = Value::parse(&std::fs::read_to_string(new_p).unwrap())
            .unwrap_or_else(|e| panic!("parse new {}: {e}", rel.display()));
        st.files += 1;
        cmp_val(&rel.display().to_string(), &a, &b, &mut st, false);
    }
    eprintln!(
        "P14_VALUE_PROOF: files={} nulls={} bools={} ints={} strings={} floats={} skipped_hashes={} skipped_worktree_source={} zero_gap_tie_witnesses={} max_rel_err={:.3e} ({}) diffs={}",
        st.files,
        st.nulls,
        st.bools,
        st.ints,
        st.strings,
        st.floats,
        st.skipped_hashes,
        st.skipped_worktree_source,
        st.zero_gap_tie_witnesses,
        st.max_rel_err,
        st.max_rel_path,
        st.diffs.len()
    );
    let mut by_file: BTreeMap<String, usize> = BTreeMap::new();
    for d in &st.diffs {
        let f = d.split(':').next().unwrap_or(d);
        let f = f
            .split(".json")
            .next()
            .map(|p| format!("{p}.json"))
            .unwrap_or_else(|| f.to_string());
        *by_file.entry(f).or_insert(0) += 1;
    }
    for (f, n) in &by_file {
        eprintln!("  FILE_DIFFS: {f} => {n}");
    }
    for d in st.diffs.iter().take(40) {
        eprintln!("  DIFF: {d}");
    }
    assert!(st.diffs.is_empty(), "{} value diffs found", st.diffs.len());
}
