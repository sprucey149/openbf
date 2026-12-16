//! Plain Rust numeric helpers shared across xtask (no Python float spelling
//! or Neumaier sum emulation).

/// Plain f64 sum. A non-finite total is the same as the old compensated
/// sum gave: it kept this same running total and added its compensation
/// only when that was finite.
pub fn fsum(vals: impl IntoIterator<Item = f64>) -> f64 {
    vals.into_iter().sum()
}

/// Plain f64 sum for geometry_compare and heights. Their old compensated sum
/// added the compensation with no finite check, so inf or overflow input gave
/// NaN where fsum gives inf. A non-finite total keeps that old result.
pub fn fsum_unguarded(vals: impl IntoIterator<Item = f64>) -> f64 {
    let vals: Vec<f64> = vals.into_iter().collect();
    let plain = fsum(vals.iter().copied());
    if plain.is_finite() {
        return plain;
    }
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for x in vals {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    s + c
}

/// Standard serde_json float text (ryu shortest round-trip) for finite f64.
pub fn float_text(x: f64) -> String {
    serde_json::to_string(&x).unwrap_or_else(|_| format!("{x}"))
}

/// Plain Rust float text with lowercase nan/inf/-inf for CSVs and text reports.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    float_plain(f)
}

/// Plain Rust Display with '.0' appended on finite integral values.
pub fn float_plain(v: f64) -> String {
    let s = format!("{v}");
    if v.is_finite() && !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{s}.0")
    } else {
        s
    }
}

/// JSON-style non-finite spelling (NaN, Infinity, -Infinity) with float_plain
/// for finite values.
pub fn float_json_plain(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f.is_sign_positive() {
            "Infinity".into()
        } else {
            "-Infinity".into()
        }
    } else {
        float_plain(f)
    }
}

/// General format with 6 significant digits for compact tables.
pub fn fmt_g6(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let neg = value < 0.0;
    let abs = value.abs();
    let exp_str = format!("{abs:.5e}");
    let (mant, exp_part) = exp_str.split_once('e').unwrap();
    let exp: i32 = exp_part.parse().unwrap();
    let sign = if neg { "-" } else { "" };
    if (-4..6).contains(&exp) {
        let digits: String = mant.chars().filter(|&c| c != '.').collect();
        let trimmed = digits.trim_end_matches('0');
        let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
        let k = trimmed.len() as i32;
        if exp + 1 >= k {
            let mut s = format!("{sign}{trimmed}");
            for _ in 0..(exp + 1 - k) {
                s.push('0');
            }
            s
        } else if exp >= 0 {
            let split = (exp + 1) as usize;
            format!("{sign}{}.{}", &trimmed[..split], &trimmed[split..])
        } else {
            let zeros = (-exp - 1) as usize;
            let mut s = format!("{sign}0.");
            for _ in 0..zeros {
                s.push('0');
            }
            s.push_str(trimmed);
            s
        }
    } else {
        let m_trim = mant.trim_end_matches('0').trim_end_matches('.');
        format!("{sign}{m_trim}e{exp}")
    }
}

/// Round an f64 to the given number of significant digits.
pub fn round_sigfigs(value: f64, digits: usize) -> f64 {
    if value == 0.0 {
        return value;
    }
    let prec = digits.saturating_sub(1);
    let s = format!("{:.prec$e}", value.abs());
    let mut short: f64 = s.parse().unwrap_or(value.abs());
    if value.is_sign_negative() {
        short = -short;
    }
    short
}

/// Round to ndigits decimal places using Rust format rounding.
pub fn round_half_even(x: f64, ndigits: usize) -> f64 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_int_text_of_big_floats() {
        assert_eq!(
            f64_to_exact_int_str(1e37),
            "9999999999999999538762658202121142272"
        );
    }

    #[test]
    fn plain_rust_float_formats_and_sums() {
        assert_eq!(float_text(0.0), "0.0");
        assert_eq!(float_text(-0.0), "-0.0");
        assert_eq!(float_text(1.0), "1.0");
        assert_eq!(float_text(1e-5), "0.00001");
        assert_eq!(float_text(1e16), "1e+16");
        assert_eq!(float_repr(f64::NAN), "nan");
        assert_eq!(float_repr(f64::INFINITY), "inf");
        assert_eq!(float_repr(f64::NEG_INFINITY), "-inf");
        assert_eq!(float_repr(42.0), "42.0");
        assert_eq!(fmt_g6(0.0), "0");
        assert_eq!(fmt_g6(12.3456789), "12.3457");
        assert_eq!(fmt_g6(1e6), "1e6");
        assert!((fsum([1.0, 2.5, -0.5]) - 3.0).abs() < 1e-12);
    }

    #[test]
    fn float_repr_and_fmt_g6_edges() {
        assert_eq!(float_repr(0.0), "0.0");
        assert_eq!(float_repr(-0.0), "-0.0");
        assert_eq!(float_repr(42.0), "42.0");
        assert_eq!(float_repr(1e-5), "0.00001");
        assert_eq!(float_repr(1e16), "10000000000000000.0");
        // Display and the JSON writer break this exact halfway tie differently.
        let tie = f64::from(-18.86f32);
        assert_eq!(float_repr(tie), "-18.860000610351563");
        assert_eq!(float_text(tie), "-18.860000610351562");
        assert_eq!(float_json_plain(f64::NAN), "NaN");
        assert_eq!(float_json_plain(f64::NEG_INFINITY), "-Infinity");
        assert_eq!(float_json_plain(2.0), "2.0");

        assert_eq!(fmt_g6(0.0), "0");
        assert_eq!(fmt_g6(-0.0), "-0");
        assert_eq!(fmt_g6(1.5), "1.5");
        assert_eq!(fmt_g6(100000.0), "100000");
        assert_eq!(fmt_g6(123456.7), "123457");
        assert_eq!(fmt_g6(1e6), "1e6");
        assert_eq!(fmt_g6(0.0001), "0.0001");
        assert_eq!(fmt_g6(1e-5), "1e-5");
        assert_eq!(fmt_g6(-2.5e-7), "-2.5e-7");
        assert_eq!(fmt_g6(12.3456789), "12.3457");
    }

    #[test]
    fn float_plain_equivalence_corpus_1m() {
        // float_plain against the two bodies it replaced, on 1M values.
        fn old_util_float_str(v: f64) -> String {
            let s = format!("{v}");
            if v.is_finite() && !s.contains('.') {
                format!("{s}.0")
            } else {
                s
            }
        }
        fn old_session_float_str(f: f64) -> String {
            let s = format!("{f}");
            if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                format!("{s}.0")
            } else {
                s
            }
        }
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_u64 = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let specials = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            1e-5,
            1e16,
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            f64::MAX,
            0.1 + 0.2,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        let corpus = (0..1_000_000usize).map(|i| match i % 5 {
            0 => f64::from_bits(next_u64()),
            1 => (next_u64() as i64 % 10_000_000) as f64,
            2 => ((next_u64() as i64 % 1_000_000) as f64) + 0.5,
            3 => f64::from_bits((next_u64() & 0x000f_ffff_ffff_ffff) | (1u64 << 52)),
            _ => ((next_u64() & 0xffff) as f64) * 1e200,
        });
        for v in specials.into_iter().chain(corpus) {
            let got = float_plain(v);
            assert_eq!(got, old_util_float_str(v));
            if v.is_finite() {
                assert_eq!(got, old_session_float_str(v));
            }
        }
    }

    // The two old compensated sums, kept here to pin the non-finite results.
    fn old_sum(vals: &[f64], guarded: bool) -> f64 {
        let (mut s, mut c) = (0.0f64, 0.0f64);
        for &x in vals {
            let t = s + x;
            if s.abs() >= x.abs() {
                c += (s - t) + x;
            } else {
                c += (x - t) + s;
            }
            s = t;
        }
        if !guarded || (c != 0.0 && c.is_finite()) {
            s += c;
        }
        s
    }

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    #[test]
    fn non_finite_sums_match_the_old_sums() {
        let edge = [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::MAX,
            -f64::MAX,
            1e308,
            -1e308,
            1.0,
            -0.0,
            0.5,
        ];
        assert!(fsum_unguarded([f64::INFINITY, 1.0]).is_nan());
        assert!(fsum_unguarded([1e308, 1e308]).is_nan());
        assert_eq!(fsum([f64::INFINITY, 1.0]), f64::INFINITY);
        assert_eq!(fsum([1e308, 1e308]), f64::INFINITY);
        // Every list of up to 4 edge values: wherever the plain total is not
        // finite, fsum equals the guarded old sum and fsum_unguarded the
        // unguarded one; a finite total is the plain sum for both.
        let n = edge.len();
        let mut non_finite = 0;
        for len in 1..=4u32 {
            for code in 0..n.pow(len) {
                let mut k = code;
                let vals: Vec<f64> = (0..len)
                    .map(|_| {
                        let v = edge[k % n];
                        k /= n;
                        v
                    })
                    .collect();
                let plain: f64 = vals.iter().sum();
                let (a, b) = (fsum(vals.clone()), fsum_unguarded(vals.clone()));
                if plain.is_finite() {
                    assert!(same(a, plain) && same(b, plain), "{vals:?}");
                } else {
                    non_finite += 1;
                    assert!(same(a, old_sum(&vals, true)), "fsum {vals:?}");
                    assert!(same(b, old_sum(&vals, false)), "unguarded {vals:?}");
                }
            }
        }
        assert!(non_finite > 1000, "{non_finite}");
    }
}
