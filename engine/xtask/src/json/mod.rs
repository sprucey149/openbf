//! JSON text and exact reading for xtask outputs. Values are serde types; the
//! text rules (plain serde_json text with checked key order) live here.
//!
//! Rule: json::Value is only for genuinely open data (props bags, pass-through
//! blocks with unknown keys). Anything with a known shape becomes a
//! derive(Serialize, Deserialize) struct read through json::from_str. Never read
//! an input whose floats reach an output with serde_json::from_str.

mod finite;
pub mod num;
#[cfg(test)]
mod tests;
pub mod value;
pub mod write;

#[allow(unused_imports)]
pub use value::{from_str, from_value, ordered_map, Value};
pub use write::{quote, to_string, Style};
