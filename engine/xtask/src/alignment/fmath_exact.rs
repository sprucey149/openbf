//! Float and path kernels for alignment checks: vector dot/norm/dist,
//! exact rational-to-f64 conversion, value formatting, and symlink-resolving paths.

use num_bigint::{BigInt, Sign};
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use std::fs;
use std::path::{Path, PathBuf};

pub type Q = BigRational;

/// Dot product for 3-vectors.
pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scaled_norm(coords: impl Iterator<Item = f64>) -> f64 {
    let vals: Vec<f64> = coords.map(f64::abs).collect();
    if vals.iter().any(|x| x.is_infinite()) {
        return f64::INFINITY;
    }
    if vals.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    let max = vals.iter().copied().fold(0.0_f64, f64::max);
    if max == 0.0 || vals.len() <= 1 {
        return max;
    }
    let sum_sq: f64 = vals.iter().map(|&x| (x / max).powi(2)).sum();
    max * sum_sq.sqrt()
}

/// Euclidean distance between two coordinate slices.
pub fn dist(p: &[f64], q: &[f64]) -> f64 {
    scaled_norm(p.iter().zip(q).map(|(a, b)| a - b))
}

/// Euclidean norm of a coordinate slice.
pub fn hypot(coords: &[f64]) -> f64 {
    scaled_norm(coords.iter().copied())
}

/// Fraction(float): exact.
pub fn q(v: f64) -> Q {
    BigRational::from_float(v).expect("finite float")
}

/// float(Fraction): correctly rounded, half to even (normal range).
pub fn q_to_f64(v: &Q) -> f64 {
    let n = v.numer();
    let d = v.denom();
    if n.is_zero() {
        return 0.0;
    }
    let neg = n.sign() == Sign::Minus;
    let a = n.abs();
    let b = d.abs();
    let shift: i64 = 55 - (a.bits() as i64 - b.bits() as i64);
    let (num, den) = if shift >= 0 {
        (a << (shift as u64), b)
    } else {
        (a, b << ((-shift) as u64))
    };
    let qt: BigInt = &num / &den;
    let rem: BigInt = &num - &qt * &den;
    // qt has 55 or 56 bits; keep 53 with round half to even.
    let qbits = qt.bits() as i64;
    let drop = qbits - 53;
    let mask = (BigInt::from(1) << (drop as u64)) - 1;
    let low = &qt & &mask;
    let mut top = &qt >> (drop as u64);
    let half = BigInt::from(1) << ((drop - 1) as u64);
    let sticky = !rem.is_zero();
    if low > half || (low == half && (sticky || (&top & BigInt::from(1)) == BigInt::from(1))) {
        top += 1;
    }
    let mut mant: u64 = top.try_into().expect("53-bit mantissa");
    let mut exp = drop - shift;
    if mant == (1u64 << 53) {
        mant >>= 1;
        exp += 1;
    }
    let value = (mant as f64) * 2f64.powi(exp as i32);
    if neg {
        -value
    } else {
        value
    }
}

/// os.stat().st_mtime_ns, portable.
pub fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
        },
        Err(_) => 0,
    }
}

/// Repr-style text of a decoded json::Value (dict, list, str, int, float).
pub fn value_repr(v: &crate::json::Value) -> String {
    use crate::json::num::float_text;
    use crate::json::Value;
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Int(n) => n.to_string(),
        Value::BigInt(s) => s.clone(),
        Value::Float(f) => {
            if f.is_nan() {
                "nan".into()
            } else if f.is_infinite() {
                if *f > 0.0 { "inf" } else { "-inf" }.into()
            } else {
                float_text(*f)
            }
        }
        Value::Str(s) => crate::util::quote_repr(s),
        Value::Arr(a) => format!(
            "[{}]",
            a.iter().map(value_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Obj(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{}: {}", crate::util::quote_repr(k), value_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Resolve symlinks as far as they exist (missing parts kept, loops left unresolved).
#[cfg(unix)]
pub fn resolve_path(p: &Path) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    enum Part {
        Name(Vec<u8>),
        Done(Vec<u8>),
    }
    let raw = p.as_os_str().as_bytes();
    let split = |b: &[u8]| -> Vec<Part> {
        b.split(|&c| c == b'/')
            .rev()
            .map(|x| Part::Name(x.to_vec()))
            .collect()
    };
    let mut rest = split(raw);
    let mut part_count = rest.len();
    let mut path: Vec<u8> = if raw.starts_with(b"/") {
        b"/".to_vec()
    } else {
        std::env::current_dir()
            .map(|d| d.as_os_str().as_bytes().to_vec())
            .unwrap_or_else(|_| b"/".to_vec())
    };
    let mut seen: std::collections::HashMap<Vec<u8>, Option<Vec<u8>>> = Default::default();
    let os = |b: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(b));
    while part_count > 0 {
        let Some(part) = rest.pop() else { break };
        let name = match part {
            Part::Done(link) => {
                seen.insert(link, Some(path.clone()));
                continue;
            }
            Part::Name(n) => n,
        };
        part_count -= 1;
        if name.is_empty() || name == b"." {
            continue;
        }
        if name == b".." {
            let cut = path.iter().rposition(|&c| c == b'/').unwrap_or(0);
            path.truncate(cut);
            if path.is_empty() {
                path.push(b'/');
            }
            continue;
        }
        let mut newpath = path.clone();
        if newpath != b"/" {
            newpath.push(b'/');
        }
        newpath.extend_from_slice(&name);
        let target = match fs::symlink_metadata(os(&newpath)) {
            Ok(m) if !m.file_type().is_symlink() => {
                path = newpath;
                continue;
            }
            Ok(_) => {
                if let Some(cached) = seen.get(&newpath) {
                    path = cached.clone().unwrap_or(newpath);
                    continue;
                }
                fs::read_link(os(&newpath)).ok()
            }
            Err(_) => None,
        };
        let Some(target) = target else {
            path = newpath;
            continue;
        };
        let target = target.as_os_str().as_bytes().to_vec();
        if target.starts_with(b"/") {
            path = b"/".to_vec();
        }
        seen.insert(newpath.clone(), None);
        rest.push(Part::Done(newpath));
        let parts = split(&target);
        part_count += parts.len();
        rest.extend(parts);
    }
    os(&path)
}

/// Non-unix: absolute path, canonical when it exists (no \\?\ prefix).
#[cfg(not(unix))]
pub fn resolve_path(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    match fs::canonicalize(&abs) {
        Ok(c) => {
            let s = c.to_string_lossy();
            match s.strip_prefix(r"\\?\") {
                Some(t) if !t.starts_with("UNC\\") => PathBuf::from(t),
                _ => c,
            }
        }
        Err(_) => abs,
    }
}

/// A relative path as the receipts spell it: '/' between parts on every
/// platform, as Python wrote them on Linux.
pub fn slash(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
