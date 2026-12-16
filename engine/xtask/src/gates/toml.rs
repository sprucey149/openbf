//! gates.toml, deps.toml and leak_deps.toml read in file order, as tomllib
//! gave them to the old gates.py (key order matters to the fidelity rewrite).

use anyhow::{Context, Result};
use std::path::Path;

/// A TOML value with tables kept in file order.
#[derive(Clone, Debug, PartialEq)]
pub enum Tv {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Arr(Vec<Tv>),
    Table(Vec<(String, Tv)>),
}

impl Tv {
    pub fn empty() -> Tv {
        Tv::Table(Vec::new())
    }

    pub fn get(&self, key: &str) -> Option<&Tv> {
        match self {
            Tv::Table(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Tv> {
        match self {
            Tv::Table(items) => items.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Set a key, keeping its place when it exists (a dict assignment).
    pub fn set(&mut self, key: &str, value: Tv) {
        if let Tv::Table(items) = self {
            if let Some(slot) = items.iter_mut().find(|(k, _)| k == key) {
                slot.1 = value;
            } else {
                items.push((key.to_string(), value));
            }
        }
    }

    /// dict.setdefault: the value under key, inserted when missing.
    pub fn entry(&mut self, key: &str, default: Tv) -> &mut Tv {
        if self.get(key).is_none() {
            self.set(key, default);
        }
        self.get_mut(key).expect("just set")
    }

    pub fn items(&self) -> &[(String, Tv)] {
        match self {
            Tv::Table(items) => items,
            _ => &[],
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tv::Str(s) => Some(s),
            _ => None,
        }
    }

    /// A number (int or float) as f64.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Tv::Int(n) => Some(*n as f64),
            Tv::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn is_table(&self) -> bool {
        matches!(self, Tv::Table(_))
    }

    /// d.get(key, []) as strings (non-strings dropped).
    pub fn str_list(&self, key: &str) -> Vec<String> {
        match self.get(key) {
            Some(Tv::Arr(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Python truthiness (an empty string, table or list and 0 are false).
    pub fn truthy(&self) -> bool {
        match self {
            Tv::Str(s) => !s.is_empty(),
            Tv::Int(n) => *n != 0,
            Tv::Float(f) => *f != 0.0,
            Tv::Bool(b) => *b,
            Tv::Arr(a) => !a.is_empty(),
            Tv::Table(t) => !t.is_empty(),
        }
    }

    /// Text form of a scalar TOML value.
    pub fn as_text(&self) -> String {
        match self {
            Tv::Str(s) => s.clone(),
            Tv::Int(n) => n.to_string(),
            Tv::Float(f) => crate::json::num::float_repr(*f),
            Tv::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Tv::Arr(_) | Tv::Table(_) => format!("{self:?}"),
        }
    }

    // Compatibility shim kept only for off-limits gates/oracle_guard.rs.
    pub fn py_str(&self) -> String {
        self.as_text()
    }
}

fn conv_value(v: &toml_edit::Value) -> Tv {
    use toml_edit::Value;
    match v {
        Value::String(s) => Tv::Str(s.value().clone()),
        Value::Integer(n) => Tv::Int(*n.value()),
        Value::Float(f) => Tv::Float(*f.value()),
        Value::Boolean(b) => Tv::Bool(*b.value()),
        Value::Datetime(d) => Tv::Str(d.value().to_string()),
        Value::Array(a) => Tv::Arr(a.iter().map(conv_value).collect()),
        Value::InlineTable(t) => Tv::Table(
            t.iter()
                .map(|(k, v)| (k.to_string(), conv_value(v)))
                .collect(),
        ),
    }
}

fn conv_item(item: &toml_edit::Item) -> Option<Tv> {
    use toml_edit::Item;
    match item {
        Item::None => None,
        Item::Value(v) => Some(conv_value(v)),
        Item::Table(t) => Some(conv_table(t)),
        Item::ArrayOfTables(a) => Some(Tv::Arr(a.iter().map(conv_table).collect())),
    }
}

fn conv_table(t: &toml_edit::Table) -> Tv {
    Tv::Table(
        t.iter()
            .filter_map(|(k, v)| conv_item(v).map(|v| (k.to_string(), v)))
            .collect(),
    )
}

/// Parse TOML text.
pub fn parse(text: &str) -> Result<Tv> {
    let doc: toml_edit::DocumentMut = text.parse().context("parsing TOML")?;
    Ok(conv_table(doc.as_table()))
}

/// Read and parse a TOML file.
pub fn load(path: &Path) -> Result<Tv> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}
