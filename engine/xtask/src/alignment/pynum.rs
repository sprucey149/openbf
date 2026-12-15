//! CPython float behaviour the alignment port must reproduce bit for bit:
//! compensated sum(), math.dist / math.hypot, and Fraction to float.

use num_bigint::{BigInt, Sign};
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use std::fs;
use std::path::{Path, PathBuf};

pub use crate::util::py_sum;

pub type Q = BigRational;

/// sum(x * y for x, y in zip(a, b)) for 3-vectors.
pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    py_sum([a[0] * b[0], a[1] * b[1], a[2] * b[2]])
}

fn dl_mul(x: f64, y: f64) -> (f64, f64) {
    let hi = x * y;
    (hi, x.mul_add(y, -hi))
}

fn dl_fast_sum(a: f64, b: f64) -> (f64, f64) {
    let hi = a + b;
    (hi, (a - hi) + b)
}

/// mathmodule.c vector_norm (3.12+), for finite, non-negative inputs.
fn vector_norm(vec: &mut [f64], max: f64, found_nan: bool) -> f64 {
    if max.is_infinite() {
        return max;
    }
    if found_nan {
        return f64::NAN;
    }
    if max == 0.0 || vec.len() <= 1 {
        return max;
    }
    let max_e = frexp_exp(max);
    if max_e < -1023 {
        for v in vec.iter_mut() {
            *v /= f64::MIN_POSITIVE;
        }
        return f64::MIN_POSITIVE * vector_norm(vec, max / f64::MIN_POSITIVE, found_nan);
    }
    let scale = ldexp1(-max_e);
    let (mut csum, mut frac1, mut frac2) = (1.0f64, 0.0f64, 0.0f64);
    for &x0 in vec.iter() {
        let x = x0 * scale;
        let pr = dl_mul(x, x);
        let sm = dl_fast_sum(csum, pr.0);
        csum = sm.0;
        frac1 += pr.1;
        frac2 += sm.1;
    }
    let mut h = (csum - 1.0 + (frac1 + frac2)).sqrt();
    let pr = dl_mul(-h, h);
    let sm = dl_fast_sum(csum, pr.0);
    csum = sm.0;
    frac1 += pr.1;
    frac2 += sm.1;
    let x = csum - 1.0 + (frac1 + frac2);
    h += x / (2.0 * h);
    h / scale
}

/// Exponent e of frexp: v = m * 2^e with 0.5 <= m < 1 (v > 0, finite).
fn frexp_exp(v: f64) -> i32 {
    let bits = v.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 {
        // Subnormal: normalise first.
        let m = bits & ((1u64 << 52) - 1);
        let lz = m.leading_zeros() as i32 - 12;
        return -1022 - lz;
    }
    exp - 1022
}

/// 2.0 ** e for the exponents vector_norm needs.
fn ldexp1(e: i32) -> f64 {
    if e > 1023 {
        return f64::INFINITY;
    }
    if e >= -1022 {
        return f64::from_bits(((e + 1023) as u64) << 52);
    }
    f64::from_bits(1u64 << (e + 1074))
}

/// math.dist(p, q).
pub fn dist(p: &[f64], q: &[f64]) -> f64 {
    let mut diffs: Vec<f64> = Vec::with_capacity(p.len());
    let (mut max, mut nan) = (0.0f64, false);
    for (a, b) in p.iter().zip(q) {
        let x = (a - b).abs();
        nan |= x.is_nan();
        if x > max {
            max = x;
        }
        diffs.push(x);
    }
    vector_norm(&mut diffs, max, nan)
}

/// math.hypot(*coords).
pub fn hypot(coords: &[f64]) -> f64 {
    let mut v: Vec<f64> = coords.iter().map(|x| x.abs()).collect();
    let (mut max, mut nan) = (0.0f64, false);
    for &x in &v {
        nan |= x.is_nan();
        if x > max {
            max = x;
        }
    }
    vector_norm(&mut v, max, nan)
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

/// Python str() of a decoded JSON value (missing reads as None).
pub fn py_str(v: Option<&crate::version::py_json::PyJson>) -> String {
    match v {
        Some(crate::version::py_json::PyJson::Str(s)) => s.clone(),
        Some(other) => py_repr(other),
        None => "None".into(),
    }
}

/// Python repr() of a decoded JSON value (dict, list, str, int, float).
pub fn py_repr(v: &crate::version::py_json::PyJson) -> String {
    use crate::version::py_json::{py_float_repr, PyJson};
    match v {
        PyJson::Null => "None".into(),
        PyJson::Bool(b) => if *b { "True" } else { "False" }.into(),
        PyJson::Int(n) => n.to_string(),
        PyJson::BigInt(s) => s.clone(),
        PyJson::Float(f) => {
            if f.is_nan() {
                "nan".into()
            } else if f.is_infinite() {
                if *f > 0.0 { "inf" } else { "-inf" }.into()
            } else {
                py_float_repr(*f)
            }
        }
        PyJson::Str(s) => crate::util::py_repr(s),
        PyJson::Arr(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        PyJson::Obj(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{}: {}", crate::util::py_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        PyJson::ObjOrd(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, v)| format!("{}: {}", crate::util::py_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Python Path(p).resolve() (os.path.realpath, strict=False): missing parts are
/// kept, symlinks resolved as far as they exist, loops left unresolved.
#[cfg(unix)]
pub fn py_resolve(p: &Path) -> PathBuf {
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
pub fn py_resolve(p: &Path) -> PathBuf {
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
