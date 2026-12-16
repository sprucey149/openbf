//! Minimal JSON helper kept only for off-limits oracle_guard.rs (and truthy).
//! All other gates modules use typed serde structs and crate::json directly.

use crate::json::Style;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn s(v: impl Into<String>) -> J {
        J::Str(v.into())
    }

    pub fn strs<S: AsRef<str>>(items: &[S]) -> J {
        J::Arr(items.iter().map(|s| J::s(s.as_ref())).collect())
    }

    /// Write via crate::json (kept for oracle_guard.rs).
    pub fn dumps(&self, indent: Option<usize>, _sort_keys: bool) -> String {
        let style = Style {
            indent,
            ..Style::line()
        }
        .allow_nan();
        crate::json::to_string(self, style).expect("a J value always writes")
    }
}

impl serde::Serialize for J {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            J::Str(t) => s.serialize_str(t),
            J::Arr(items) => s.collect_seq(items),
            J::Obj(items) => s.collect_map(items.iter().map(|(k, v)| (k, v))),
        }
    }
}

/// Python truthiness of a parsed JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
