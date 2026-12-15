//! JSON representation and parser matching Python json.dumps(value, indent=2,
//! sort_keys=True, allow_nan=False) byte for byte, including arbitrary-size
//! integers, exact f64 round-trip parsing, and Python dtoa round-half-to-even
//! float formatting.

use anyhow::{bail, Result};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum PyJson {
    Null,
    Bool(bool),
    Int(i64),
    /// Exact decimal integer outside i64 range (e.g. Python int(1e37)).
    BigInt(String),
    Float(f64),
    Str(String),
    Arr(Vec<PyJson>),
    Obj(BTreeMap<String, PyJson>),
    /// Insertion-ordered JSON object (for Python json.dumps without sort_keys=True).
    ObjOrd(Vec<(String, PyJson)>),
}

impl PartialEq for PyJson {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (PyJson::Null, PyJson::Null) => true,
            (PyJson::Bool(a), PyJson::Bool(b)) => a == b,
            (PyJson::Int(a), PyJson::Int(b)) => a == b,
            (PyJson::BigInt(a), PyJson::BigInt(b)) => a == b,
            (PyJson::Float(a), PyJson::Float(b)) => a == b,
            (PyJson::Int(a), PyJson::Float(b)) => (*a as f64) == *b,
            (PyJson::Float(a), PyJson::Int(b)) => *a == (*b as f64),
            (PyJson::BigInt(a), PyJson::Float(b)) | (PyJson::Float(b), PyJson::BigInt(a)) => {
                b.is_finite() && b.fract() == 0.0 && f64_to_exact_int_str(*b) == *a
            }
            (PyJson::Str(a), PyJson::Str(b)) => a == b,
            (PyJson::Arr(a), PyJson::Arr(b)) => a == b,
            (PyJson::Obj(a), PyJson::Obj(b)) => a == b,
            (PyJson::ObjOrd(a), PyJson::ObjOrd(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                let ma: BTreeMap<&str, &PyJson> = a.iter().map(|(k, v)| (k.as_str(), v)).collect();
                let mb: BTreeMap<&str, &PyJson> = b.iter().map(|(k, v)| (k.as_str(), v)).collect();
                ma == mb
            }
            (PyJson::Obj(a), PyJson::ObjOrd(b)) | (PyJson::ObjOrd(b), PyJson::Obj(a)) => {
                if a.len() != b.len() {
                    return false;
                }
                b.iter().all(|(k, v)| a.get(k) == Some(v))
            }
            _ => false,
        }
    }
}

impl PyJson {
    pub fn obj(entries: impl IntoIterator<Item = (impl Into<String>, PyJson)>) -> Self {
        let mut map = BTreeMap::new();
        for (k, v) in entries {
            map.insert(k.into(), v);
        }
        PyJson::Obj(map)
    }

    pub fn obj_ord(entries: impl IntoIterator<Item = (impl Into<String>, PyJson)>) -> Self {
        let mut vec = Vec::new();
        for (k, v) in entries {
            let key = k.into();
            if let Some((_, slot)) = vec.iter_mut().find(|(ek, _)| ek == &key) {
                *slot = v;
            } else {
                vec.push((key, v));
            }
        }
        PyJson::ObjOrd(vec)
    }

    /// Convert a finite integral f64 to PyJson::Int (if in i64) or PyJson::BigInt,
    /// matching Python's int(n).
    pub fn int_from_f64(n: f64) -> Self {
        if n >= (i64::MIN as f64) && n < 9223372036854775808.0 {
            PyJson::Int(n as i64)
        } else {
            PyJson::BigInt(f64_to_exact_int_str(n))
        }
    }

    /// Like json.loads: objects keep their key order (ObjOrd).
    pub fn parse_ordered(input: &str) -> Result<Self> {
        let mut p = Parser::new(input);
        p.ordered = true;
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            bail!("trailing JSON bytes at {}", p.pos);
        }
        Ok(val)
    }

    pub fn parse(input: &str) -> Result<Self> {
        let mut p = Parser::new(input);
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            bail!("trailing JSON bytes at {}", p.pos);
        }
        Ok(val)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            PyJson::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            PyJson::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            PyJson::Int(i) => Some(*i as f64),
            PyJson::BigInt(s) => s.parse::<f64>().ok(),
            PyJson::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[PyJson]> {
        match self {
            PyJson::Arr(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PyJson::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&BTreeMap<String, PyJson>> {
        match self {
            PyJson::Obj(m) => Some(m),
            _ => None,
        }
    }

    /// Python d[key] = value: replaces in place or appends.
    pub fn set(&mut self, key: &str, value: PyJson) {
        match self {
            PyJson::Obj(m) => {
                m.insert(key.to_string(), value);
            }
            PyJson::ObjOrd(v) => {
                if let Some((_, slot)) = v.iter_mut().find(|(k, _)| k == key) {
                    *slot = value;
                } else {
                    v.push((key.to_string(), value));
                }
            }
            _ => {}
        }
    }

    pub fn get(&self, key: &str) -> Option<&PyJson> {
        match self {
            PyJson::Obj(m) => m.get(key),
            PyJson::ObjOrd(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Format matching Python json.dumps(value, indent=2, sort_keys=True, allow_nan=False).
    pub fn dumps_sorted_indent2(&self) -> Result<String> {
        self.dumps_sorted_indent(2)
    }

    /// Format matching Python json.dumps(value, indent=n, sort_keys=True, allow_nan=False).
    pub fn dumps_sorted_indent(&self, indent: usize) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, Some(indent), true, ": ", ", ", false)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value, indent=n, allow_nan=False) preserving ObjOrd order.
    pub fn dumps_indent(&self, indent: usize) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, Some(indent), false, ": ", ", ", false)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value, indent=n) with its default
    /// allow_nan=True: NaN, Infinity and -Infinity are written as Python does.
    pub fn dumps_indent_allow_nan(&self, indent: usize) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, Some(indent), false, ": ", ", ", true)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value, separators=(",", ":"), allow_nan=False).
    pub fn dumps_compact(&self) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, None, false, ":", ",", false)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False).
    pub fn dumps_sorted_compact(&self) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, None, true, ":", ",", false)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value) preserving ObjOrd order.
    pub fn dumps_default(&self) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, None, false, ": ", ", ", false)?;
        Ok(out)
    }

    /// Format matching Python json.dumps(value, sort_keys=True, allow_nan=False).
    pub fn dumps_sorted_default(&self) -> Result<String> {
        let mut out = String::new();
        self.write_fmt(&mut out, 0, None, true, ": ", ", ", false)?;
        Ok(out)
    }

    #[allow(clippy::too_many_arguments)] // one flag per json.dumps option
    fn write_fmt(
        &self,
        out: &mut String,
        depth: usize,
        indent: Option<usize>,
        sort_keys: bool,
        key_sep: &str,
        item_sep: &str,
        allow_nan: bool,
    ) -> Result<()> {
        match self {
            PyJson::Null => out.push_str("null"),
            PyJson::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            PyJson::Int(n) => out.push_str(&n.to_string()),
            PyJson::BigInt(s) => out.push_str(s),
            PyJson::Float(f) => {
                if f.is_nan() && allow_nan {
                    out.push_str("NaN");
                } else if f.is_infinite() && allow_nan {
                    out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" });
                } else if !f.is_finite() {
                    bail!("out of range float values are not JSON compliant");
                } else {
                    out.push_str(&py_float_repr(*f));
                }
            }
            PyJson::Str(s) => write_json_str(out, s),
            PyJson::Arr(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return Ok(());
                }
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        if indent.is_some() {
                            out.push(',');
                        } else {
                            out.push_str(item_sep);
                        }
                    }
                    if let Some(w) = indent {
                        push_indent_w(out, depth + 1, w);
                    }
                    item.write_fmt(
                        out,
                        depth + 1,
                        indent,
                        sort_keys,
                        key_sep,
                        item_sep,
                        allow_nan,
                    )?;
                }
                if let Some(w) = indent {
                    push_indent_w(out, depth, w);
                }
                out.push(']');
            }
            PyJson::Obj(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return Ok(());
                }
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        if indent.is_some() {
                            out.push(',');
                        } else {
                            out.push_str(item_sep);
                        }
                    }
                    if let Some(w) = indent {
                        push_indent_w(out, depth + 1, w);
                    }
                    write_json_str(out, k);
                    out.push_str(key_sep);
                    v.write_fmt(
                        out,
                        depth + 1,
                        indent,
                        sort_keys,
                        key_sep,
                        item_sep,
                        allow_nan,
                    )?;
                }
                if let Some(w) = indent {
                    push_indent_w(out, depth, w);
                }
                out.push('}');
            }
            PyJson::ObjOrd(entries) => {
                if entries.is_empty() {
                    out.push_str("{}");
                    return Ok(());
                }
                out.push('{');
                if sort_keys {
                    let mut sorted: Vec<(&str, &PyJson)> =
                        entries.iter().map(|(k, v)| (k.as_str(), v)).collect();
                    let all_float_keys = !sorted.is_empty()
                        && sorted
                            .iter()
                            .all(|(k, _)| k.contains('.') && k.parse::<f64>().is_ok());
                    if all_float_keys {
                        sorted.sort_by(|a, b| {
                            a.0.parse::<f64>()
                                .unwrap()
                                .total_cmp(&b.0.parse::<f64>().unwrap())
                        });
                    } else {
                        sorted.sort_by(|a, b| a.0.cmp(b.0));
                    }
                    for (i, (k, v)) in sorted.iter().enumerate() {
                        if i > 0 {
                            if indent.is_some() {
                                out.push(',');
                            } else {
                                out.push_str(item_sep);
                            }
                        }
                        if let Some(w) = indent {
                            push_indent_w(out, depth + 1, w);
                        }
                        write_json_str(out, k);
                        out.push_str(key_sep);
                        v.write_fmt(
                            out,
                            depth + 1,
                            indent,
                            sort_keys,
                            key_sep,
                            item_sep,
                            allow_nan,
                        )?;
                    }
                } else {
                    for (i, (k, v)) in entries.iter().enumerate() {
                        if i > 0 {
                            if indent.is_some() {
                                out.push(',');
                            } else {
                                out.push_str(item_sep);
                            }
                        }
                        if let Some(w) = indent {
                            push_indent_w(out, depth + 1, w);
                        }
                        write_json_str(out, k);
                        out.push_str(key_sep);
                        v.write_fmt(
                            out,
                            depth + 1,
                            indent,
                            sort_keys,
                            key_sep,
                            item_sep,
                            allow_nan,
                        )?;
                    }
                }
                if let Some(w) = indent {
                    push_indent_w(out, depth, w);
                }
                out.push('}');
            }
        }
        Ok(())
    }
}

/// Exact Python round(x, ndigits) using round-half-to-even on the exact binary value.
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse::<f64>().unwrap_or(x)
}

/// Exact decimal integer representation of a finite integral IEEE-754 f64.
pub fn f64_to_exact_int_str(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    let neg = n.is_sign_negative();
    let bits = n.abs().to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let mant = (1u64 << 52) | (bits & 0x000f_ffff_ffff_ffff);
    let shift = raw_exp - 1023 - 52;
    if shift <= 0 {
        let val = mant >> (-shift);
        return if neg {
            format!("-{val}")
        } else {
            val.to_string()
        };
    }
    // Base 10^9 limbs for exact mant * 2^shift.
    const BASE: u64 = 1_000_000_000;
    let mut limbs: Vec<u32> = vec![(mant % BASE) as u32, (mant / BASE) as u32];
    while limbs.len() > 1 && *limbs.last().unwrap() == 0 {
        limbs.pop();
    }
    for _ in 0..shift {
        let mut carry = 0u64;
        for limb in &mut limbs {
            let v = u64::from(*limb) * 2 + carry;
            *limb = (v % BASE) as u32;
            carry = v / BASE;
        }
        if carry > 0 {
            limbs.push(carry as u32);
        }
    }
    let mut s = if neg {
        String::from("-")
    } else {
        String::new()
    };
    let last = limbs.len() - 1;
    s.push_str(&limbs[last].to_string());
    for i in (0..last).rev() {
        s.push_str(&format!("{:09}", limbs[i]));
    }
    s
}

fn push_indent_w(out: &mut String, depth: usize, width: usize) {
    out.push('\n');
    for _ in 0..(depth * width) {
        out.push(' ');
    }
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// Exact rational check: does positive finite f64 abs equal dec * 10^exp10?
fn f64_equals_dec(abs: f64, dec: u128, exp10: i32) -> bool {
    let bits = abs.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let (mut m, mut e2) = if raw_exp == 0 {
        (bits & 0x000f_ffff_ffff_ffff, 1 - 1023 - 52)
    } else {
        (
            (1u64 << 52) | (bits & 0x000f_ffff_ffff_ffff),
            raw_exp - 1023 - 52,
        )
    };
    let tz_m = m.trailing_zeros();
    m >>= tz_m;
    e2 += tz_m as i32;

    if dec == 0 {
        return false;
    }
    let tz_d = dec.trailing_zeros();
    let d = dec >> tz_d;
    let e2_d = exp10 + tz_d as i32;
    if e2 != e2_d {
        return false;
    }
    if exp10 >= 0 {
        let mut rhs = d;
        for _ in 0..exp10 {
            let Some(next) = rhs.checked_mul(5) else {
                return false;
            };
            rhs = next;
        }
        u128::from(m) == rhs
    } else {
        let mut lhs = u128::from(m);
        for _ in 0..(-exp10) {
            let Some(next) = lhs.checked_mul(5) else {
                return false;
            };
            lhs = next;
        }
        lhs == d
    }
}

/// Format a finite f64 identically to Python's repr(float) / json.dumps,
/// matching David Gay's dtoa shortest round-trip with round-half-to-even ties.
pub fn py_float_repr(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    let neg = x.is_sign_negative();
    let abs = x.abs();
    let sign = if neg { "-" } else { "" };

    // Extract shortest decimal digits and base-10 exponent from stdlib Dragon4.
    let sci = format!("{abs:e}");
    let (mant_str, exp_str) = sci.split_once('e').unwrap();
    let exp10: i32 = exp_str.parse().unwrap();
    let mut digits: Vec<u8> = mant_str
        .bytes()
        .filter(|&b| b != b'.')
        .map(|b| b - b'0')
        .collect();

    // Break exact halfway ties to even (matching Python's dtoa).
    if digits.len() >= 2 && digits[digits.len() - 1] % 2 == 1 {
        let mut val = 0u128;
        for &d in &digits {
            val = val * 10 + u128::from(d);
        }
        let digit_exp = exp10 - (digits.len() as i32 - 1);
        let mid_lo = (val - 1) * 10 + 5;
        let mid_hi = val * 10 + 5;
        let check_roundtrip = |d: &[u8]| -> bool {
            let mut s = String::with_capacity(d.len() + 8);
            s.push((b'0' + d[0]) as char);
            if d.len() > 1 {
                s.push('.');
                for &x in &d[1..] {
                    s.push((b'0' + x) as char);
                }
            }
            s.push_str(&format!("e{exp10}"));
            s.parse::<f64>() == Ok(abs)
        };
        if f64_equals_dec(abs, mid_lo, digit_exp - 1) {
            let mut cand = digits.clone();
            let last = cand.len() - 1;
            cand[last] -= 1;
            while cand.len() > 1 && *cand.last().unwrap() == 0 {
                cand.pop();
            }
            if check_roundtrip(&cand) {
                digits = cand;
            }
        } else if f64_equals_dec(abs, mid_hi, digit_exp - 1) {
            let mut cand = digits.clone();
            let last = cand.len() - 1;
            cand[last] += 1;
            if check_roundtrip(&cand) {
                digits = cand;
            }
        }
    }

    let digit_str: String = digits.iter().map(|&d| (b'0' + d) as char).collect();

    if (-4..16).contains(&exp10) {
        let k = digits.len() as i32;
        if exp10 >= k - 1 {
            let mut s = format!("{sign}{digit_str}");
            for _ in 0..(exp10 - (k - 1)) {
                s.push('0');
            }
            s.push_str(".0");
            s
        } else if exp10 >= 0 {
            let split = (exp10 + 1) as usize;
            format!("{sign}{}.{}", &digit_str[..split], &digit_str[split..])
        } else {
            let zeros = (-exp10 - 1) as usize;
            let mut s = format!("{sign}0.");
            for _ in 0..zeros {
                s.push('0');
            }
            s.push_str(&digit_str);
            s
        }
    } else {
        let mant = if digit_str.len() == 1 {
            digit_str
        } else {
            format!("{}.{}", &digit_str[..1], &digit_str[1..])
        };
        if exp10 < 0 {
            format!("{sign}{mant}e-{:02}", -exp10)
        } else {
            format!("{sign}{mant}e+{exp10:02}")
        }
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    ordered: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            ordered: false,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn parse_value(&mut self) -> Result<PyJson> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            bail!("unexpected end of JSON");
        }
        match self.bytes[self.pos] {
            b'n' => {
                self.expect(b"null")?;
                Ok(PyJson::Null)
            }
            b't' => {
                self.expect(b"true")?;
                Ok(PyJson::Bool(true))
            }
            b'f' => {
                self.expect(b"false")?;
                Ok(PyJson::Bool(false))
            }
            b'"' => Ok(PyJson::Str(self.parse_string()?)),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            c => bail!("unexpected byte {} at {}", c as char, self.pos),
        }
    }

    fn expect(&mut self, lit: &[u8]) -> Result<()> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            bail!("unexpected token at {}", self.pos)
        }
    }

    fn parse_string(&mut self) -> Result<String> {
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    bail!("unterminated string escape");
                }
                match self.bytes[self.pos] {
                    b'"' => {
                        out.push('"');
                        self.pos += 1;
                    }
                    b'\\' => {
                        out.push('\\');
                        self.pos += 1;
                    }
                    b'/' => {
                        out.push('/');
                        self.pos += 1;
                    }
                    b'b' => {
                        out.push('\u{8}');
                        self.pos += 1;
                    }
                    b'f' => {
                        out.push('\u{c}');
                        self.pos += 1;
                    }
                    b'n' => {
                        out.push('\n');
                        self.pos += 1;
                    }
                    b'r' => {
                        out.push('\r');
                        self.pos += 1;
                    }
                    b't' => {
                        out.push('\t');
                        self.pos += 1;
                    }
                    b'u' => {
                        self.pos += 1;
                        let u1 = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&u1) {
                            self.expect(b"\\u")?;
                            let u2 = self.parse_hex4()?;
                            let cp = 0x10000
                                + (((u32::from(u1) - 0xD800) << 10) | (u32::from(u2) - 0xDC00));
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| anyhow::anyhow!("invalid surrogate pair"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(u32::from(u1))
                                .ok_or_else(|| anyhow::anyhow!("invalid unicode escape"))?;
                            out.push(ch);
                        }
                    }
                    other => bail!("invalid escape \\{}", other as char),
                }
            } else {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'"'
                    && self.bytes[self.pos] != b'\\'
                {
                    self.pos += 1;
                }
                out.push_str(&self.src[start..self.pos]);
            }
        }
        bail!("unterminated string")
    }

    fn parse_hex4(&mut self) -> Result<u16> {
        if self.pos + 4 > self.bytes.len() {
            bail!("truncated \\u escape");
        }
        let s = &self.src[self.pos..self.pos + 4];
        self.pos += 4;
        Ok(u16::from_str_radix(s, 16)?)
    }

    fn parse_number(&mut self) -> Result<PyJson> {
        let start = self.pos;
        if self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        let mut is_float = false;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'0'..=b'9' => self.pos += 1,
                b'.' | b'e' | b'E' => {
                    is_float = true;
                    self.pos += 1;
                    if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
        let raw = &self.src[start..self.pos];
        if is_float {
            let f: f64 = raw.parse()?;
            Ok(PyJson::Float(f))
        } else if let Ok(i) = raw.parse::<i64>() {
            Ok(PyJson::Int(i))
        } else {
            Ok(PyJson::BigInt(raw.to_string()))
        }
    }

    fn parse_array(&mut self) -> Result<PyJson> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
            self.pos += 1;
            return Ok(PyJson::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                bail!("unterminated array");
            }
            match self.bytes[self.pos] {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Ok(PyJson::Arr(items));
                }
                c => bail!("expected ',' or ']' in array, got {}", c as char),
            }
        }
    }

    fn parse_object(&mut self) -> Result<PyJson> {
        if self.ordered {
            return self.parse_object_ordered();
        }
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
            self.pos += 1;
            return Ok(PyJson::Obj(map));
        }
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
                bail!("expected object key string at {}", self.pos);
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                bail!("expected ':' at {}", self.pos);
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                bail!("unterminated object");
            }
            match self.bytes[self.pos] {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Ok(PyJson::Obj(map));
                }
                c => bail!("expected ',' or '}}' in object, got {}", c as char),
            }
        }
    }

    fn parse_object_ordered(&mut self) -> Result<PyJson> {
        self.pos += 1; // '{'
        let mut entries: Vec<(String, PyJson)> = Vec::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
            self.pos += 1;
            return Ok(PyJson::ObjOrd(entries));
        }
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
                bail!("expected object key string at {}", self.pos);
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                bail!("expected ':' at {}", self.pos);
            }
            self.pos += 1;
            let val = self.parse_value()?;
            // A repeated key keeps its first place and its last value.
            if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| *k == key) {
                *slot = val;
            } else {
                entries.push((key, val));
            }
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                bail!("unterminated object");
            }
            match self.bytes[self.pos] {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Ok(PyJson::ObjOrd(entries));
                }
                c => bail!("expected ',' or '}}' in object, got {}", c as char),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_repr_matches_python_edges() {
        assert_eq!(py_float_repr(0.0), "0.0");
        assert_eq!(py_float_repr(-0.0), "-0.0");
        assert_eq!(py_float_repr(1.0), "1.0");
        assert_eq!(py_float_repr(0.0001), "0.0001");
        assert_eq!(py_float_repr(1e-5), "1e-05");
        assert_eq!(py_float_repr(-2.5e-5), "-2.5e-05");
        assert_eq!(py_float_repr(1e16), "1e+16");
        assert_eq!(py_float_repr(2.0 / 30.0), "0.06666666666666667");
        assert_eq!(py_float_repr(f64::from(0.75f32)), "0.75");
        // Exact halfway ties round to even, matching Python dtoa.
        assert_eq!(py_float_repr(f64::from(-18.86f32)), "-18.860000610351562");
        let dyadic = -379.0 * 2.0f64.powi(-20);
        assert_eq!(py_float_repr(dyadic), "-0.00036144256591796875");
        let tie = f64::from(-0.00023126602f32);
        assert_eq!(py_float_repr(tie), "-0.00023126602172851562");
        // Exact power of two: lower rounding boundary is 0.25 ULP, so ...062 would not round-trip.
        assert_eq!(py_float_repr(2.0f64.powi(-24)), "5.960464477539063e-08");
        assert_eq!(
            f64_to_exact_int_str(1e37),
            "9999999999999999538762658202121142272"
        );
    }

    #[test]
    fn parser_roundtrips_exact_floats_and_bigints() {
        let src = r#"{"a": -0.00023126602172851562, "b": 9999999999999999538762658202121142272}"#;
        let parsed = PyJson::parse(src).unwrap();
        assert_eq!(
            parsed.get("a").unwrap().as_f64().unwrap(),
            f64::from(-0.00023126602f32)
        );
        assert_eq!(
            parsed.get("b"),
            Some(&PyJson::BigInt(
                "9999999999999999538762658202121142272".into()
            ))
        );
    }
}
