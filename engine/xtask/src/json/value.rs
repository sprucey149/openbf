//! Exact JSON parser, dynamic Value for open data, and serde Deserializer.
//!
//! Uses str::parse::<f64> for exact round-trip float parsing without enabling
//! serde_json's float_roundtrip workspace feature.

use super::num::f64_to_exact_int_str;
use super::write::{self, Keys, Style};
use anyhow::{anyhow, bail, Result};
use serde::de::{
    self, DeserializeOwned, Deserializer, EnumAccess, IntoDeserializer, MapAccess, SeqAccess,
    VariantAccess, Visitor,
};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Dynamic JSON value with insertion-ordered objects, arbitrary-size decimal
/// integers, and exact f64 values.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    /// Exact decimal integer outside i64 range (e.g. u64 > i64::MAX or 1e37).
    BigInt(String),
    Float(f64),
    Str(String),
    Arr(Vec<Value>),
    /// Insertion-ordered JSON object; duplicate keys keep first position, last value wins.
    Obj(Vec<(String, Value)>),
}

impl PartialEq for Value {
    /// Numeric equality: Int 1 equals Float 1.0, BigInt equals integral Float
    /// with the same exact decimal digits, and object equality ignores key order.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::BigInt(a), Value::BigInt(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::Int(a), Value::Float(b)) => (*a as f64) == *b,
            (Value::Float(a), Value::Int(b)) => *a == (*b as f64),
            (Value::BigInt(a), Value::Float(b)) | (Value::Float(b), Value::BigInt(a)) => {
                b.is_finite() && b.fract() == 0.0 && f64_to_exact_int_str(*b) == *a
            }
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Arr(a), Value::Arr(b)) => a == b,
            (Value::Obj(a), Value::Obj(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                let ma: BTreeMap<&str, &Value> = a.iter().map(|(k, v)| (k.as_str(), v)).collect();
                let mb: BTreeMap<&str, &Value> = b.iter().map(|(k, v)| (k.as_str(), v)).collect();
                ma == mb
            }
            _ => false,
        }
    }
}

impl Value {
    #[allow(dead_code)]
    pub fn obj(entries: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Self {
        let mut vec = Vec::new();
        for (k, v) in entries {
            let key = k.into();
            if let Some((_, slot)) = vec.iter_mut().find(|(ek, _)| ek == &key) {
                *slot = v;
            } else {
                vec.push((key, v));
            }
        }
        Value::Obj(vec)
    }

    /// Convert a finite integral f64 to Value::Int (if in i64) or Value::BigInt.
    pub fn int_from_f64(n: f64) -> Self {
        if n >= (i64::MIN as f64) && n < 9223372036854775808.0 {
            Value::Int(n as i64)
        } else {
            Value::BigInt(f64_to_exact_int_str(n))
        }
    }

    /// Parse JSON text exactly into a Value with insertion-ordered objects.
    pub fn parse(input: &str) -> Result<Self> {
        let mut p = Parser::new(input);
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            bail!("trailing JSON bytes at {}", p.pos);
        }
        Ok(val)
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::BigInt(s) => s.parse::<f64>().ok(),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_arr(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_obj(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Obj(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    #[allow(dead_code)]
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self {
            Value::Obj(v) => v.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn set(&mut self, key: &str, value: Value) {
        if let Value::Obj(v) = self {
            if let Some((_, slot)) = v.iter_mut().find(|(k, _)| k == key) {
                *slot = value;
            } else {
                v.push((key.to_string(), value));
            }
        }
    }

    /// View of this value with every object's keys sorted (numeric order when
    /// every key is float text, else code-point order).
    pub fn sorted(&self) -> SortedValue<'_> {
        SortedValue(self, true)
    }

    /// Format this value as JSON text in the given Style.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn text(&self, style: Style) -> Result<String> {
        if style.keys == Keys::Sorted {
            write::to_string(&self.sorted(), style)
        } else {
            write::to_string(self, style)
        }
    }

    fn write_with<S: Serializer>(&self, s: S, sort: bool) -> std::result::Result<S::Ok, S::Error> {
        let child = |v| SortedValue(v, sort);
        match self {
            Value::Null => s.serialize_unit(),
            Value::Bool(b) => s.serialize_bool(*b),
            Value::Int(n) => s.serialize_i64(*n),
            Value::BigInt(d) => write::digits(d, s),
            Value::Float(f) => write::f64(f, s),
            Value::Str(t) => s.serialize_str(t),
            Value::Arr(items) => s.collect_seq(items.iter().map(child)),
            Value::Obj(entries) => {
                let mut refs: Vec<(&str, &Value)> =
                    entries.iter().map(|(k, v)| (k.as_str(), v)).collect();
                if sort {
                    refs.sort_by(|a, b| a.0.cmp(b.0));
                }
                s.collect_map(refs.into_iter().map(|(k, v)| (k, child(v))))
            }
        }
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.write_with(s, false)
    }
}

/// A Value whose objects serialize with sorted keys.
pub struct SortedValue<'a>(&'a Value, bool);

impl Serialize for SortedValue<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.0.write_with(s, self.1)
    }
}

/// Parse JSON text exactly and deserialize into a typed serde value.
#[cfg_attr(not(test), allow(dead_code))]
pub fn from_str<T: DeserializeOwned>(input: &str) -> Result<T> {
    let val = Value::parse(input)?;
    from_value(val)
}

/// Deserialize a typed serde value from an already-parsed json::Value.
#[cfg_attr(not(test), allow(dead_code))]
pub fn from_value<T: DeserializeOwned>(val: Value) -> Result<T> {
    T::deserialize(val).map_err(|e| anyhow!("{e}"))
}

/// Serde error produced when deserializing from json::Value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeError(String);

impl fmt::Display for DeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeError {}

impl de::Error for DeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        DeError(msg.to_string())
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct ValueVisitor;

        impl<'de> Visitor<'de> for ValueVisitor {
            type Value = Value;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_none<E: de::Error>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_some<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> std::result::Result<Value, D::Error> {
                Value::deserialize(deserializer)
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Value, E> {
                Ok(Value::Bool(v))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Value, E> {
                Ok(Value::Int(v))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Value, E> {
                if let Ok(i) = i64::try_from(v) {
                    Ok(Value::Int(i))
                } else {
                    Ok(Value::BigInt(v.to_string()))
                }
            }

            fn visit_i128<E: de::Error>(self, v: i128) -> std::result::Result<Value, E> {
                if let Ok(i) = i64::try_from(v) {
                    Ok(Value::Int(i))
                } else {
                    Ok(Value::BigInt(v.to_string()))
                }
            }

            fn visit_u128<E: de::Error>(self, v: u128) -> std::result::Result<Value, E> {
                if let Ok(i) = i64::try_from(v) {
                    Ok(Value::Int(i))
                } else {
                    Ok(Value::BigInt(v.to_string()))
                }
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
                Ok(Value::Float(v))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Value, E> {
                Ok(Value::Str(v.to_string()))
            }

            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Value, E> {
                Ok(Value::Str(v))
            }

            fn visit_newtype_struct<D: Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> std::result::Result<Value, D::Error> {
                // BigInt values outside i128/u128 are delivered through a newtype string.
                let digits = String::deserialize(deserializer)?;
                Ok(Value::BigInt(digits))
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut out = Vec::new();
                while let Some(elem) = seq.next_element()? {
                    out.push(elem);
                }
                Ok(Value::Arr(out))
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut out: Vec<(String, Value)> = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, Value>()? {
                    if let Some((_, slot)) = out.iter_mut().find(|(ek, _)| *ek == k) {
                        *slot = v;
                    } else {
                        out.push((k, v));
                    }
                }
                Ok(Value::Obj(out))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

struct BigIntStrDe(String);

impl<'de> Deserializer<'de> for BigIntStrDe {
    type Error = DeError;

    fn deserialize_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        visitor.visit_string(self.0)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

macro_rules! de_int {
    ($method:ident, $ty:ty, $visit:ident) => {
        fn $method<V: Visitor<'de>>(self, visitor: V) -> std::result::Result<V::Value, DeError> {
            match self {
                Value::Int(n) => {
                    let v = <$ty>::try_from(n).map_err(|_| {
                        DeError(format!("integer {n} out of range for {}", stringify!($ty)))
                    })?;
                    visitor.$visit(v)
                }
                Value::BigInt(s) => {
                    let v = s.parse::<$ty>().map_err(|_| {
                        DeError(format!("integer {s} out of range for {}", stringify!($ty)))
                    })?;
                    visitor.$visit(v)
                }
                other => Err(DeError(format!(
                    "expected {}, got {}",
                    stringify!($ty),
                    other.kind_name()
                ))),
            }
        }
    };
}

impl Value {
    fn kind_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) | Value::BigInt(_) => "integer",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::Arr(_) => "array",
            Value::Obj(_) => "object",
        }
    }
}

impl<'de> Deserializer<'de> for Value {
    type Error = DeError;

    fn deserialize_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        match self {
            Value::Null => visitor.visit_unit(),
            Value::Bool(b) => visitor.visit_bool(b),
            Value::Int(n) => visitor.visit_i64(n),
            Value::BigInt(s) => {
                if let Ok(u) = s.parse::<u64>() {
                    visitor.visit_u64(u)
                } else if let Ok(i) = s.parse::<i128>() {
                    visitor.visit_i128(i)
                } else if let Ok(u) = s.parse::<u128>() {
                    visitor.visit_u128(u)
                } else {
                    visitor.visit_newtype_struct(BigIntStrDe(s))
                }
            }
            Value::Float(f) => visitor.visit_f64(f),
            Value::Str(s) => visitor.visit_string(s),
            Value::Arr(items) => visitor.visit_seq(SeqDe(items.into_iter())),
            Value::Obj(entries) => visitor.visit_map(MapDe {
                iter: entries.into_iter(),
                value: None,
            }),
        }
    }

    de_int!(deserialize_i8, i8, visit_i8);
    de_int!(deserialize_i16, i16, visit_i16);
    de_int!(deserialize_i32, i32, visit_i32);
    de_int!(deserialize_i64, i64, visit_i64);
    de_int!(deserialize_i128, i128, visit_i128);
    de_int!(deserialize_u8, u8, visit_u8);
    de_int!(deserialize_u16, u16, visit_u16);
    de_int!(deserialize_u32, u32, visit_u32);
    de_int!(deserialize_u64, u64, visit_u64);
    de_int!(deserialize_u128, u128, visit_u128);

    fn deserialize_f32<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        match self {
            Value::Float(f) => visitor.visit_f32(f as f32),
            Value::Int(n) => visitor.visit_f32(n as f32),
            Value::BigInt(s) => {
                let f = s
                    .parse::<f32>()
                    .map_err(|_| DeError(format!("invalid f32: {s}")))?;
                visitor.visit_f32(f)
            }
            other => Err(DeError(format!("expected f32, got {}", other.kind_name()))),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        match self {
            Value::Float(f) => visitor.visit_f64(f),
            Value::Int(n) => visitor.visit_f64(n as f64),
            Value::BigInt(s) => {
                let f = s
                    .parse::<f64>()
                    .map_err(|_| DeError(format!("invalid f64: {s}")))?;
                visitor.visit_f64(f)
            }
            other => Err(DeError(format!("expected f64, got {}", other.kind_name()))),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        match self {
            Value::Null => visitor.visit_none(),
            other => visitor.visit_some(other),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        match self {
            Value::Str(s) => visitor.visit_enum(EnumDe {
                variant: s,
                value: None,
            }),
            Value::Obj(mut entries) => {
                if entries.len() != 1 {
                    return Err(DeError(format!(
                        "expected single-key object for enum, got {} keys",
                        entries.len()
                    )));
                }
                let (variant, val) = entries.pop().unwrap();
                visitor.visit_enum(EnumDe {
                    variant,
                    value: Some(val),
                })
            }
            other => Err(DeError(format!(
                "expected string or object for enum, got {}",
                other.kind_name()
            ))),
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(
        self,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool char str string bytes byte_buf unit unit_struct seq tuple
        tuple_struct map struct identifier
    }
}

impl<'de> IntoDeserializer<'de, DeError> for Value {
    type Deserializer = Value;

    fn into_deserializer(self) -> Value {
        self
    }
}

struct SeqDe(std::vec::IntoIter<Value>);

impl<'de> SeqAccess<'de> for SeqDe {
    type Error = DeError;

    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> std::result::Result<Option<T::Value>, DeError> {
        match self.0.next() {
            Some(v) => seed.deserialize(v).map(Some),
            None => Ok(None),
        }
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.0.len())
    }
}

struct MapDe {
    iter: std::vec::IntoIter<(String, Value)>,
    value: Option<Value>,
}

impl<'de> MapAccess<'de> for MapDe {
    type Error = DeError;

    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> std::result::Result<Option<K::Value>, DeError> {
        match self.iter.next() {
            Some((k, v)) => {
                self.value = Some(v);
                seed.deserialize(Value::Str(k)).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> std::result::Result<V::Value, DeError> {
        let v = self
            .value
            .take()
            .ok_or_else(|| DeError("map value requested before key".into()))?;
        seed.deserialize(v)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.iter.len())
    }
}

struct EnumDe {
    variant: String,
    value: Option<Value>,
}

impl<'de> EnumAccess<'de> for EnumDe {
    type Error = DeError;
    type Variant = VariantDe;

    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> std::result::Result<(V::Value, Self::Variant), DeError> {
        let v = seed.deserialize(Value::Str(self.variant))?;
        Ok((v, VariantDe(self.value)))
    }
}

struct VariantDe(Option<Value>);

impl<'de> VariantAccess<'de> for VariantDe {
    type Error = DeError;

    fn unit_variant(self) -> std::result::Result<(), DeError> {
        match self.0 {
            None => Ok(()),
            Some(Value::Null) => Ok(()),
            Some(other) => Err(DeError(format!(
                "expected unit variant, got {}",
                other.kind_name()
            ))),
        }
    }

    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> std::result::Result<T::Value, DeError> {
        let v = self
            .0
            .ok_or_else(|| DeError("expected newtype variant value".into()))?;
        seed.deserialize(v)
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        let v = self
            .0
            .ok_or_else(|| DeError("expected tuple variant value".into()))?;
        v.deserialize_seq(visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> std::result::Result<V::Value, DeError> {
        let v = self
            .0
            .ok_or_else(|| DeError("expected struct variant value".into()))?;
        v.deserialize_map(visitor)
    }
}

/// Serde helper for Vec<(String, T)> fields serialized and deserialized as
/// insertion-ordered JSON objects (no indexmap dependency needed).
#[cfg_attr(not(test), allow(dead_code))]
pub mod ordered_map {
    use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
    use serde::ser::{Serialize, SerializeMap, Serializer};
    use std::fmt;
    use std::marker::PhantomData;

    pub fn serialize<T: Serialize, S: Serializer>(
        entries: &[(String, T)],
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(entries.len()))?;
        for (k, v) in entries {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Vec<(String, T)>, D::Error> {
        struct OrderedVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for OrderedVisitor<T> {
            type Value = Vec<(String, T)>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Vec<(String, T)>, A::Error> {
                let mut out: Vec<(String, T)> = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, T>()? {
                    if let Some((_, slot)) = out.iter_mut().find(|(ek, _)| *ek == k) {
                        *slot = v;
                    } else {
                        out.push((k, v));
                    }
                }
                Ok(out)
            }
        }

        d.deserialize_map(OrderedVisitor(PhantomData))
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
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

    fn parse_value(&mut self) -> Result<Value> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            bail!("unexpected end of JSON");
        }
        match self.bytes[self.pos] {
            b'n' => {
                self.expect(b"null")?;
                Ok(Value::Null)
            }
            b't' => {
                self.expect(b"true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.expect(b"false")?;
                Ok(Value::Bool(false))
            }
            b'N' => {
                self.expect(b"NaN")?;
                Ok(Value::Float(f64::NAN))
            }
            b'I' => {
                self.expect(b"Infinity")?;
                Ok(Value::Float(f64::INFINITY))
            }
            b'"' => Ok(Value::Str(self.parse_string()?)),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b'-' => {
                if self.bytes[self.pos..].starts_with(b"-Infinity") {
                    self.pos += b"-Infinity".len();
                    Ok(Value::Float(f64::NEG_INFINITY))
                } else {
                    self.parse_number()
                }
            }
            b'0'..=b'9' => self.parse_number(),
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
                                .ok_or_else(|| anyhow!("invalid surrogate pair"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(u32::from(u1))
                                .ok_or_else(|| anyhow!("invalid unicode escape"))?;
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

    fn parse_number(&mut self) -> Result<Value> {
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
            Ok(Value::Float(f))
        } else if let Ok(i) = raw.parse::<i64>() {
            Ok(Value::Int(i))
        } else {
            Ok(Value::BigInt(raw.to_string()))
        }
    }

    fn parse_array(&mut self) -> Result<Value> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
            self.pos += 1;
            return Ok(Value::Arr(items));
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
                    return Ok(Value::Arr(items));
                }
                c => bail!("expected ',' or ']' in array, got {}", c as char),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Value> {
        self.pos += 1; // '{'
        let mut entries: Vec<(String, Value)> = Vec::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
            self.pos += 1;
            return Ok(Value::Obj(entries));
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
                    return Ok(Value::Obj(entries));
                }
                c => bail!("expected ',' or '}}' in object, got {}", c as char),
            }
        }
    }
}
