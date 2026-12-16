//! Plain Rust JSON text writer for xtask: serde_json's Serializer with
//! standard UTF-8 string escaping and ryu floats, optional indent/compact
//! separators, optional allow_nan, and checked Sorted key order.

use anyhow::{anyhow, Result};
use serde::{Serialize, Serializer};
use serde_json::ser::{CharEscape, CompactFormatter, Formatter};
use std::cell::RefCell;
use std::io::{self, Write};

/// Object key order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    /// Keys must already arrive sorted; out of order is an error, never a
    /// silent reorder. Typed structs declare fields in sorted order or use
    /// BTreeMap.
    Sorted,
    /// Keys are written as they arrive.
    AsGiven,
}

/// Item and key separators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seps {
    /// ", " and ": " (with an indent the item separator is ",").
    Default,
    /// "," and ":".
    Compact,
}

/// How to write. Strings are raw UTF-8; only quote, backslash and control
/// characters are escaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub indent: Option<usize>,
    pub seps: Seps,
    /// Write NaN, Infinity and -Infinity; otherwise they are an error.
    pub allow_nan: bool,
    pub keys: Keys,
}

impl Style {
    /// One line with ", " and ": ".
    pub const fn line() -> Style {
        Style {
            indent: None,
            seps: Seps::Default,
            allow_nan: false,
            keys: Keys::AsGiven,
        }
    }

    /// One line with "," and ":".
    pub const fn compact() -> Style {
        Style {
            seps: Seps::Compact,
            ..Style::line()
        }
    }

    /// Indented by n spaces per level.
    pub const fn indent(n: usize) -> Style {
        Style {
            indent: Some(n),
            ..Style::line()
        }
    }

    pub const fn sorted(self) -> Style {
        Style {
            keys: Keys::Sorted,
            ..self
        }
    }

    pub const fn allow_nan(self) -> Style {
        Style {
            allow_nan: true,
            ..self
        }
    }
}

/// Text serde_json cannot carry: it writes NaN and Infinity as null and has
/// no raw numbers without extra features. A value hands it to the Formatter
/// here, then serializes a unit; the Formatter's null writes it instead.
enum Raw {
    NonFinite(f64),
    Digits(String),
}

thread_local! {
    static RAW: RefCell<Option<Raw>> = const { RefCell::new(None) };
}

const NAN_ERROR: &str = "out of range float values are not JSON compliant";

/// Serialize an f64; NaN and infinities follow the Style's allow_nan.
/// to_string routes every plain f32 and f64 here too (json/finite.rs), so
/// no non-finite float is written as null.
pub fn f64<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.is_finite() {
        s.serialize_f64(*v)
    } else {
        RAW.with(|r| *r.borrow_mut() = Some(Raw::NonFinite(*v)));
        s.serialize_unit()
    }
}

/// Serialize an exact decimal integer of any size as its digits.
pub fn digits<S: Serializer>(text: &str, s: S) -> Result<S::Ok, S::Error> {
    if let Ok(n) = text.parse::<i128>() {
        return s.serialize_i128(n);
    }
    RAW.with(|r| *r.borrow_mut() = Some(Raw::Digits(text.to_string())));
    s.serialize_unit()
}

/// Write a value as JSON text in the given Style.
pub fn to_string<T: Serialize + ?Sized>(value: &T, style: Style) -> Result<String> {
    RAW.with(|r| r.borrow_mut().take());
    let mut buf = Vec::new();
    let fmt = Fmt {
        style,
        depth: 0,
        has_value: false,
        prev_keys: Vec::new(),
        key: None,
    };
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    value
        .serialize(super::finite::Fin(&mut ser))
        .map_err(|e| anyhow!("{e}"))?;
    Ok(String::from_utf8(buf)?)
}

/// One JSON string in the writer's format.
pub fn quote(s: &str) -> String {
    to_string(s, Style::line()).expect("a string always writes")
}

struct Fmt {
    style: Style,
    depth: usize,
    has_value: bool,
    /// Last key of each open object, for the sorted check.
    prev_keys: Vec<Option<String>>,
    /// The key being written, unescaped.
    key: Option<String>,
}

impl Fmt {
    fn newline<W: ?Sized + Write>(&self, w: &mut W) -> io::Result<()> {
        if let Some(n) = self.style.indent {
            w.write_all(b"\n")?;
            for _ in 0..self.depth * n {
                w.write_all(b" ")?;
            }
        }
        Ok(())
    }

    fn item_sep<W: ?Sized + Write>(&self, w: &mut W, first: bool) -> io::Result<()> {
        if !first {
            let sep: &[u8] = match (self.style.indent, self.style.seps) {
                (Some(_), _) | (None, Seps::Compact) => b",",
                (None, Seps::Default) => b", ",
            };
            w.write_all(sep)?;
        }
        self.newline(w)
    }

    /// Plain text that also belongs to the key being written.
    fn text<W: ?Sized + Write>(&mut self, w: &mut W, s: &str) -> io::Result<()> {
        if let Some(k) = &mut self.key {
            k.push_str(s);
        }
        w.write_all(s.as_bytes())
    }

    fn close<W: ?Sized + Write>(&mut self, w: &mut W, end: &[u8]) -> io::Result<()> {
        self.depth -= 1;
        if self.has_value {
            self.newline(w)?;
        }
        self.has_value = true;
        w.write_all(end)
    }
}

/// Plain lexicographical key order check.
fn in_order(prev: &str, cur: &str) -> bool {
    prev <= cur
}

macro_rules! ints {
    ($($name:ident: $t:ty),*) => {$(
        fn $name<W: ?Sized + Write>(&mut self, w: &mut W, v: $t) -> io::Result<()> {
            self.text(w, &v.to_string())
        }
    )*};
}

impl Formatter for Fmt {
    fn write_null<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        match RAW.with(|r| r.borrow_mut().take()) {
            None => w.write_all(b"null"),
            Some(Raw::Digits(d)) => self.text(w, &d),
            Some(Raw::NonFinite(f)) => {
                if !self.style.allow_nan {
                    return Err(io::Error::other(NAN_ERROR));
                }
                let t = if f.is_nan() {
                    "NaN"
                } else if f > 0.0 {
                    "Infinity"
                } else {
                    "-Infinity"
                };
                self.text(w, t)
            }
        }
    }

    ints!(write_i8: i8, write_i16: i16, write_i32: i32, write_i64: i64, write_i128: i128,
        write_u8: u8, write_u16: u16, write_u32: u32, write_u64: u64, write_u128: u128);

    fn write_f32<W: ?Sized + Write>(&mut self, w: &mut W, v: f32) -> io::Result<()> {
        // Widened first, so a reader that parses f64 gets the f32 value exactly.
        CompactFormatter.write_f64(w, f64::from(v))
    }

    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, v: f64) -> io::Result<()> {
        CompactFormatter.write_f64(w, v)
    }

    fn write_number_str<W: ?Sized + Write>(&mut self, w: &mut W, v: &str) -> io::Result<()> {
        self.text(w, v)
    }

    fn write_string_fragment<W: ?Sized + Write>(&mut self, w: &mut W, s: &str) -> io::Result<()> {
        if let Some(k) = &mut self.key {
            k.push_str(s);
        }
        w.write_all(s.as_bytes())
    }

    fn write_char_escape<W: ?Sized + Write>(&mut self, w: &mut W, e: CharEscape) -> io::Result<()> {
        let (text, c): (&[u8], char) = match e {
            CharEscape::Quote => (b"\\\"", '"'),
            CharEscape::ReverseSolidus => (b"\\\\", '\\'),
            CharEscape::Solidus => (b"/", '/'),
            CharEscape::Backspace => (b"\\b", '\u{8}'),
            CharEscape::FormFeed => (b"\\f", '\u{c}'),
            CharEscape::LineFeed => (b"\\n", '\n'),
            CharEscape::CarriageReturn => (b"\\r", '\r'),
            CharEscape::Tab => (b"\\t", '\t'),
            CharEscape::AsciiControl(b) => {
                if let Some(k) = &mut self.key {
                    k.push(char::from(b));
                }
                return write!(w, "\\u{:04x}", b);
            }
        };
        if let Some(k) = &mut self.key {
            k.push(c);
        }
        w.write_all(text)
    }

    fn write_byte_array<W: ?Sized + Write>(&mut self, w: &mut W, v: &[u8]) -> io::Result<()> {
        self.begin_array(w)?;
        for (i, b) in v.iter().enumerate() {
            self.begin_array_value(w, i == 0)?;
            self.write_u8(w, *b)?;
            self.end_array_value(w)?;
        }
        self.end_array(w)
    }

    fn begin_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.depth += 1;
        self.has_value = false;
        w.write_all(b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.close(w, b"]")
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        self.item_sep(w, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.depth += 1;
        self.has_value = false;
        self.prev_keys.push(None);
        w.write_all(b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.prev_keys.pop();
        self.close(w, b"}")
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        if self.style.keys == Keys::Sorted {
            self.key = Some(String::new());
        }
        self.item_sep(w, first)
    }

    fn end_object_key<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        let Some(key) = self.key.take() else {
            return Ok(());
        };
        let slot = self
            .prev_keys
            .last_mut()
            .expect("a key is inside an object");
        if let Some(prev) = slot {
            if !in_order(prev, &key) {
                return Err(io::Error::other(format!(
                    "json: key {key:?} after {prev:?} is out of sorted order"
                )));
            }
        }
        *slot = Some(key);
        Ok(())
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, w: &mut W) -> io::Result<()> {
        let sep: &[u8] = match self.style.seps {
            Seps::Default => b": ",
            Seps::Compact => b":",
        };
        w.write_all(sep)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, _w: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }
}
