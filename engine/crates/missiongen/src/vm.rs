//! Shared abstract-interpretation values, insertion-ordered Lua tables,
//! and reconstructed engine calls used by both Lua 4.0 and Lua 5.0 readers.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// Key in an insertion-ordered Lua table (preserving Python dict iteration order).
#[derive(Debug, Clone)]
pub enum TableKey {
    Str(String),
    Num(f64),
}

impl PartialEq for TableKey {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Num(a), Self::Num(b)) => a.to_bits() == b.to_bits() || (*a == *b),
            _ => false,
        }
    }
}

impl Eq for TableKey {}

/// Insertion-ordered Lua table mirroring Python dict semantics.
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub entries: Vec<(TableKey, Val)>,
}

impl Table {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn insert(&mut self, key: TableKey, val: Val) {
        if let Some((_, slot)) = self.entries.iter_mut().find(|(k, _)| k == &key) {
            *slot = val;
        } else {
            self.entries.push((key, val));
        }
    }

    pub fn get(&self, key: &TableKey) -> Option<&Val> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_str(&self, key: &str) -> Option<&Val> {
        self.entries.iter().find_map(|(k, v)| match k {
            TableKey::Str(s) if s == key => Some(v),
            _ => None,
        })
    }

    pub fn get_num(&self, key: f64) -> Option<&Val> {
        self.entries.iter().find_map(|(k, v)| match k {
            TableKey::Num(n) if *n == key => Some(v),
            _ => None,
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = (&TableKey, &Val)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    /// Return array-part values ordered by numeric key (matching _tbl_list).
    pub fn numeric_list(&self) -> Vec<Val> {
        let mut pairs: Vec<(f64, Val)> = self
            .entries
            .iter()
            .filter_map(|(k, v)| match k {
                TableKey::Num(n) => Some((*n, v.clone())),
                _ => None,
            })
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        pairs.into_iter().map(|(_, v)| v).collect()
    }
}

/// Shared mutable reference to a Lua table (matching Python dict aliasing).
pub type TableRef = Rc<RefCell<Table>>;

pub fn new_table() -> TableRef {
    Rc::new(RefCell::new(Table::new()))
}

/// Deep-clone a table graph inside globals and upvalues while preserving
/// shared table aliasing and keeping closure/unknown values untouched.
pub fn snapshot_tables(
    globs: &std::collections::BTreeMap<String, Val>,
    ups: &[Val],
) -> (std::collections::BTreeMap<String, Val>, Vec<Val>) {
    let mut memo: std::collections::BTreeMap<usize, TableRef> = std::collections::BTreeMap::new();
    let new_globs = globs
        .iter()
        .map(|(k, v)| (k.clone(), snapshot_val(v, &mut memo)))
        .collect();
    let new_ups = ups.iter().map(|v| snapshot_val(v, &mut memo)).collect();
    (new_globs, new_ups)
}

fn snapshot_val(val: &Val, memo: &mut std::collections::BTreeMap<usize, TableRef>) -> Val {
    match val {
        Val::Table(t) => {
            let key = Rc::as_ptr(t) as usize;
            if let Some(existing) = memo.get(&key) {
                return Val::Table(Rc::clone(existing));
            }
            let copy = new_table();
            memo.insert(key, Rc::clone(&copy));
            let entries: Vec<(TableKey, Val)> = t
                .borrow()
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), snapshot_val(v, memo)))
                .collect();
            copy.borrow_mut().entries = entries;
            Val::Table(copy)
        }
        other => other.clone(),
    }
}

/// Abstract value tracked during straight-line bytecode interpretation.
#[derive(Debug, Clone)]
pub enum Val {
    Nil,
    Bool(bool),
    Num(f64),
    Str(String),
    Table(TableRef),
    /// Closure pointing to a prototype ID within the active chunk tree.
    Closure(usize),
    /// Unresolved symbolic value (e.g. "global:SetUnitCount", "r0", "ret").
    Unknown(String),
}

impl Val {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Num(n) if n.is_finite() && n.fract() == 0.0 => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_table(&self) -> Option<&TableRef> {
        match self {
            Self::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_closure(&self) -> Option<usize> {
        match self {
            Self::Closure(id) => Some(*id),
            _ => None,
        }
    }

    pub fn global_name(&self) -> Option<&str> {
        match self {
            Self::Unknown(s) => s.strip_prefix("global:"),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Self::Nil => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::Table(t) => !t.borrow().entries.is_empty(),
            Self::Closure(_) | Self::Unknown(_) => true,
        }
    }

    pub fn to_table_key(&self) -> Option<TableKey> {
        match self {
            Self::Str(s) => Some(TableKey::Str(s.clone())),
            Self::Num(n) => Some(TableKey::Num(*n)),
            _ => None,
        }
    }

    /// Matching Python _tbl_list: numeric entries in sorted key order, else [self].
    pub fn tbl_list(&self) -> Vec<Val> {
        match self {
            Self::Table(t) => t.borrow().numeric_list(),
            other => vec![other.clone()],
        }
    }
}

impl fmt::Display for Val {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nil => write!(f, "None"),
            Self::Bool(true) => write!(f, "True"),
            Self::Bool(false) => write!(f, "False"),
            Self::Num(n) => write!(f, "{n}"),
            Self::Str(s) => write!(f, "{s:?}"),
            Self::Table(t) => {
                let tbl = t.borrow();
                write!(f, "{{")?;
                for (i, (k, v)) in tbl.entries.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    match k {
                        TableKey::Str(s) => write!(f, "{s:?}: {v}")?,
                        TableKey::Num(n) => write!(f, "{n}: {v}")?,
                    }
                }
                write!(f, "}}")
            }
            Self::Closure(_) => write!(f, "<closure>"),
            Self::Unknown(w) => write!(f, "<{w}>"),
        }
    }
}

/// Reconstructed `name(arg, ...)` call emitted by abstract interpretation.
#[derive(Debug, Clone)]
pub struct Call {
    pub name: String,
    pub args: Vec<Val>,
    /// Globally unique prototype ID within the active chunk(s).
    pub proto_id: usize,
}

impl fmt::Display for Call {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(", self.name)?;
        for (i, a) in self.args.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{a}")?;
        }
        write!(f, ")")
    }
}
