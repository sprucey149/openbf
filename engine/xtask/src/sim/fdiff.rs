//! Compare openbf-trace 1 streams (ported from scripts/fdiff.py).
//! Exit 0: match, 1: divergence, 2: bad input.

use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

pub const GROUPS: [&str; 5] = ["units", "rng", "score", "posts", "timers"];

pub const ENCODING: &str = "fnv1a64 little-endian round-nearest-ties-away none_u8=255 \
none_u32=4294967295 none_u64=18446744073709551615";

pub fn schema_for(group: &str) -> &'static str {
    match group {
        "units" => "count:u32 (id:u32 gen:u32 x:i32 y:i32 z:i32 health:i32 team:u8 alive:u8)*",
        "rng" => "lcg:u32",
        "score" => "(tickets:u32 kills:u64 casualties:u64)*2 teams=0,1",
        "posts" => "count:u32 (id:u32 owner:u8 capture_team:u8 capture:i32 neutral:i32)*",
        "timers" => "elapsed_ticks:u64 limit_seconds:u32 outcome:u8 domination_team:u8 domination:i32 wave0:i32 wave1:i32 count:u32 (id:u32 gen:u32 respawn_at_tick:u64)*",
        _ => "",
    }
}

fn quantum_of(field: &str) -> Option<&'static str> {
    match field {
        "x" | "y" | "z" => Some("position"),
        "health" => Some("health"),
        "capture" | "neutral" => Some("capture"),
        "domination" | "wave0" | "wave1" => Some("timer"),
        _ => None,
    }
}

fn is_float_field(group: &str, field: &str) -> bool {
    matches!(
        (group, field),
        ("units", "x" | "y" | "z" | "health")
            | ("posts", "capture" | "neutral")
            | ("timers", "domination" | "wave0" | "wave1")
    )
}

fn is_known_tol_field(spec: &str) -> bool {
    if quantum_of(spec).is_some() {
        return true;
    }
    if let Some((g, f)) = spec.split_once('.') {
        return is_float_field(g, f);
    }
    false
}

/// Exact base-10 decimal: value = mant * 10^(-scale).
#[derive(Clone, Copy, Debug)]
pub struct Dec {
    pub mant: i128,
    pub scale: i32,
}

fn pow10_i128(exp: u32) -> i128 {
    let mut r = 1i128;
    for _ in 0..exp {
        r *= 10;
    }
    r
}

impl Dec {
    pub fn zero() -> Self {
        Self { mant: 0, scale: 0 }
    }

    pub fn parse_positive(text: &str, allow_zero: bool) -> Result<Self> {
        let s = text.trim();
        if s.is_empty() {
            bail!("invalid decimal: {text}");
        }
        let lower = s.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "nan"
                | "+nan"
                | "-nan"
                | "snan"
                | "inf"
                | "+inf"
                | "-inf"
                | "infinity"
                | "+infinity"
                | "-infinity"
        ) {
            bail!(
                "invalid {} decimal: {text}",
                if allow_zero {
                    "nonnegative"
                } else {
                    "positive"
                }
            );
        }
        let (neg, body) = if let Some(rest) = s.strip_prefix('-') {
            (true, rest)
        } else if let Some(rest) = s.strip_prefix('+') {
            (false, rest)
        } else {
            (false, s)
        };
        let (mant_part, exp_part) = match body.find(['e', 'E']) {
            Some(i) => (&body[..i], Some(&body[i + 1..])),
            None => (body, None),
        };
        let exp: i32 = match exp_part {
            Some(e) => {
                if e.is_empty() {
                    bail!("invalid decimal: {text}");
                }
                e.parse::<i32>()
                    .map_err(|_| anyhow::anyhow!("invalid decimal: {text}"))?
            }
            None => 0,
        };
        let (int_part, frac_part) = match mant_part.split_once('.') {
            Some((a, b)) => {
                if b.contains('.') {
                    bail!("invalid decimal: {text}");
                }
                (a, b)
            }
            None => (mant_part, ""),
        };
        if int_part.is_empty() && frac_part.is_empty() {
            bail!("invalid decimal: {text}");
        }
        if !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            bail!("invalid decimal: {text}");
        }
        let all_digits: String = format!("{int_part}{frac_part}");
        let significant = all_digits.trim_start_matches('0');
        let digit_count = if significant.is_empty() {
            1
        } else {
            significant.len()
        };
        let raw_scale = frac_part.len() as i32 - exp;
        let adjusted = if significant.is_empty() {
            -raw_scale
        } else {
            (significant.len() as i32) - 1 - raw_scale
        };
        let mant_abs: i128 = if significant.is_empty() {
            0
        } else {
            if digit_count > 12 {
                bail!("decimal precision/range exceeds trace support: {text}");
            }
            significant
                .parse::<i128>()
                .map_err(|_| anyhow::anyhow!("invalid decimal: {text}"))?
        };
        if neg && mant_abs > 0 {
            bail!(
                "invalid {} decimal: {text}",
                if allow_zero {
                    "nonnegative"
                } else {
                    "positive"
                }
            );
        }
        if !allow_zero && mant_abs == 0 {
            bail!("invalid positive decimal: {text}");
        }
        if adjusted.abs() > 12 || digit_count > 12 {
            bail!("decimal precision/range exceeds trace support: {text}");
        }
        Ok(Self {
            mant: if neg { -mant_abs } else { mant_abs },
            scale: raw_scale,
        })
    }

    pub fn mul_int(self, n: i128) -> Self {
        Self {
            mant: self.mant * n,
            scale: self.scale,
        }
    }

    fn align(a: Self, b: Self) -> (i128, i128, i32) {
        if a.scale == b.scale {
            (a.mant, b.mant, a.scale)
        } else if a.scale > b.scale {
            let diff = (a.scale - b.scale) as u32;
            (a.mant, b.mant * pow10_i128(diff), a.scale)
        } else {
            let diff = (b.scale - a.scale) as u32;
            (a.mant * pow10_i128(diff), b.mant, b.scale)
        }
    }

    pub fn cmp_val(self, other: Self) -> std::cmp::Ordering {
        let (am, bm, _) = Self::align(self, other);
        am.cmp(&bm)
    }

    pub fn eq_val(self, other: Self) -> bool {
        self.cmp_val(other) == std::cmp::Ordering::Equal
    }

    pub fn max_val(self, other: Self) -> Self {
        if self.cmp_val(other) == std::cmp::Ordering::Less {
            other
        } else {
            self
        }
    }

    /// (self / q).to_integral_value(ROUND_HALF_UP) * q  (ties away from zero).
    pub fn quantize_half_away(self, q: Self) -> Self {
        let (num, den) = if q.scale >= self.scale {
            let diff = (q.scale - self.scale) as u32;
            (self.mant * pow10_i128(diff), q.mant)
        } else {
            let diff = (self.scale - q.scale) as u32;
            (self.mant, q.mant * pow10_i128(diff))
        };
        let sign = if num < 0 { -1i128 } else { 1i128 };
        let abs_n = num.unsigned_abs();
        let abs_d = den.unsigned_abs();
        let quot = abs_n / abs_d;
        let rem = abs_n % abs_d;
        let rounded = if rem * 2 >= abs_d { quot + 1 } else { quot };
        let k = sign * (rounded as i128);
        Self {
            mant: k * q.mant,
            scale: q.scale,
        }
    }

    pub fn abs_diff_le(self, other: Self, eps: Self) -> bool {
        let (am, bm, s) = Self::align(self, other);
        let diff = Self {
            mant: (am - bm).abs(),
            scale: s,
        };
        diff.cmp_val(eps) != std::cmp::Ordering::Greater
    }

    pub fn format_py(self) -> String {
        let neg = self.mant < 0;
        let digits = self.mant.unsigned_abs().to_string();
        let sign = if neg { "-" } else { "" };
        if self.scale == 0 {
            return format!("{sign}{digits}");
        }
        if self.scale < 0 {
            let mut s = format!("{sign}{digits}");
            for _ in 0..(-self.scale) {
                s.push('0');
            }
            return s;
        }
        let sc = self.scale as usize;
        if digits.len() <= sc {
            let mut s = format!("{sign}0.");
            for _ in 0..(sc - digits.len()) {
                s.push('0');
            }
            s.push_str(&digits);
            s
        } else {
            let split = digits.len() - sc;
            format!("{sign}{}.{}", &digits[..split], &digits[split..])
        }
    }
}

#[derive(Clone, Debug)]
pub struct Field {
    pub entity: String,
    pub name: String,
    pub value: i128,
    pub kind: &'static str,
}

fn check_bounds(group: &str, name: &str, value: i128, kind: &str) -> Result<()> {
    let signed = kind.starts_with('i');
    let bits: u32 = kind[1..].parse()?;
    let (low, high) = if signed {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0i128, (1i128 << bits) - 1)
    };
    if value < low || value > high {
        bail!("{group}.{name} outside {kind}");
    }
    Ok(())
}

pub fn decode(group: &str, values: &[i128]) -> Result<Vec<Field>> {
    let mut fields = Vec::new();
    let mut pos = 0usize;
    let take = |fields: &mut Vec<Field>,
                pos: &mut usize,
                name: &str,
                kind: &'static str,
                entity: &str|
     -> Result<i128> {
        if *pos == values.len() {
            bail!("truncated {group} tuple at {name}");
        }
        let val = values[*pos];
        *pos += 1;
        check_bounds(group, name, val, kind)?;
        fields.push(Field {
            entity: entity.to_owned(),
            name: name.to_owned(),
            value: val,
            kind,
        });
        Ok(val)
    };

    match group {
        "units" | "posts" => {
            let count = take(&mut fields, &mut pos, "count", "u32", "-")? as usize;
            let width = if group == "units" { 8 } else { 5 };
            if count.checked_mul(width) != Some(values.len() - pos) {
                bail!("{group} count does not match tuple length");
            }
            let mut previous: i128 = -1;
            for _ in 0..count {
                let ident = take(&mut fields, &mut pos, "id", "u32", "-")?;
                if ident <= previous {
                    bail!("{group} ids must be strictly increasing");
                }
                previous = ident;
                let entity = if group == "units" {
                    format!("unit 0x{ident:x}")
                } else {
                    format!("post {ident}")
                };
                fields.last_mut().unwrap().entity = entity.clone();
                if group == "units" {
                    for (n, k) in [
                        ("gen", "u32"),
                        ("x", "i32"),
                        ("y", "i32"),
                        ("z", "i32"),
                        ("health", "i32"),
                        ("team", "u8"),
                        ("alive", "u8"),
                    ] {
                        take(&mut fields, &mut pos, n, k, &entity)?;
                    }
                } else {
                    for (n, k) in [
                        ("owner", "u8"),
                        ("capture_team", "u8"),
                        ("capture", "i32"),
                        ("neutral", "i32"),
                    ] {
                        take(&mut fields, &mut pos, n, k, &entity)?;
                    }
                }
            }
        }
        "rng" => {
            take(&mut fields, &mut pos, "lcg", "u32", "-")?;
        }
        "score" => {
            for team in 0..2 {
                let entity = format!("team {team}");
                for (n, k) in [("tickets", "u32"), ("kills", "u64"), ("casualties", "u64")] {
                    take(&mut fields, &mut pos, n, k, &entity)?;
                }
            }
        }
        "timers" => {
            for (n, k) in [
                ("elapsed_ticks", "u64"),
                ("limit_seconds", "u32"),
                ("outcome", "u8"),
                ("domination_team", "u8"),
                ("domination", "i32"),
                ("wave0", "i32"),
                ("wave1", "i32"),
            ] {
                take(&mut fields, &mut pos, n, k, "-")?;
            }
            let count = take(&mut fields, &mut pos, "count", "u32", "-")? as usize;
            if count.checked_mul(3) != Some(values.len() - pos) {
                bail!("timers count does not match tuple length");
            }
            let mut previous: i128 = -1;
            for _ in 0..count {
                let ident = take(&mut fields, &mut pos, "id", "u32", "-")?;
                if ident <= previous {
                    bail!("timers ids must be strictly increasing");
                }
                previous = ident;
                let entity = format!("unit 0x{ident:x}");
                fields.last_mut().unwrap().entity = entity.clone();
                take(&mut fields, &mut pos, "gen", "u32", &entity)?;
                take(&mut fields, &mut pos, "respawn_at_tick", "u64", &entity)?;
            }
        }
        _ => bail!("unknown group {group}"),
    }
    if pos != values.len() {
        bail!("extra values in {group} tuple");
    }
    Ok(fields)
}

pub fn tuple_hash(fields: &[Field]) -> String {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for field in fields {
        let bytes: [u8; 8];
        let slice = match field.kind {
            "u8" => {
                bytes = [field.value as u8, 0, 0, 0, 0, 0, 0, 0];
                &bytes[..1]
            }
            "u32" => {
                let b = (field.value as u32).to_le_bytes();
                bytes = [b[0], b[1], b[2], b[3], 0, 0, 0, 0];
                &bytes[..4]
            }
            "i32" => {
                let b = (field.value as i32).to_le_bytes();
                bytes = [b[0], b[1], b[2], b[3], 0, 0, 0, 0];
                &bytes[..4]
            }
            "u64" => {
                bytes = (field.value as u64).to_le_bytes();
                &bytes[..8]
            }
            _ => &[],
        };
        for &byte in slice {
            value = (value ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{value:016x}")
}

fn is_hex16_or_na(s: &str) -> bool {
    s == "n/a" || (s.len() == 16 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn is_signed_int(s: &str) -> bool {
    let rest = s.strip_prefix('-').unwrap_or(s);
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

pub struct TraceRecord {
    pub tick: u64,
    pub hashes: BTreeMap<String, String>,
    pub raw: BTreeMap<String, Vec<Field>>,
}

pub struct Trace<R: BufRead> {
    reader: R,
    line_no: usize,
    pending: Option<String>,
    pub header: BTreeMap<String, String>,
    pub quanta: BTreeMap<String, Dec>,
    previous_tick: Option<u64>,
}

impl<R: BufRead> Trace<R> {
    pub fn open(reader: R) -> Result<Self> {
        let mut t = Self {
            reader,
            line_no: 0,
            pending: None,
            header: BTreeMap::new(),
            quanta: BTreeMap::new(),
            previous_tick: None,
        };
        loop {
            let Some(line) = t.read_nonempty()? else {
                break;
            };
            if let Some(rest) = line.strip_prefix("# ") {
                let Some((k, v)) = rest.split_once(' ') else {
                    bail!("malformed or duplicate header");
                };
                if t.header.contains_key(k) {
                    bail!("malformed or duplicate header");
                }
                t.header.insert(k.to_owned(), v.to_owned());
            } else {
                t.pending = Some(line);
                break;
            }
        }
        let mut expected: Vec<(&str, String)> = GROUPS
            .iter()
            .map(|&g| (g, schema_for(g).to_owned()))
            .collect();
        expected.push(("openbf-trace", "1".into()));
        expected.push(("encoding", ENCODING.into()));
        expected.push(("columns", format!("t {}", GROUPS.join(" "))));
        for (key, value) in expected {
            if t.header.get(key).map(String::as_str) != Some(value.as_str()) {
                bail!("unsupported/missing header {key}");
            }
        }
        for key in ["map", "seed", "tick_hz", "quanta", "full"] {
            if !t.header.contains_key(key) {
                bail!("missing header {key}");
            }
        }
        let full = t.header["full"].as_str();
        if !matches!(full, "true" | "false") {
            bail!("full must be true or false");
        }
        let seed_s = &t.header["seed"];
        if seed_s.is_empty()
            || !seed_s.bytes().all(|b| b.is_ascii_digit())
            || seed_s.parse::<u32>().is_err()
        {
            bail!("invalid seed");
        }
        let hz_s = &t.header["tick_hz"];
        if hz_s.is_empty() || hz_s.starts_with('0') || !hz_s.bytes().all(|b| b.is_ascii_digit()) {
            bail!("invalid tick_hz");
        }
        let tokens: Vec<&str> = t.header["quanta"].split_whitespace().collect();
        if tokens.len() != 4 {
            bail!("invalid quanta");
        }
        for tok in tokens {
            let Some((k, v)) = tok.split_once('=') else {
                bail!("invalid quanta");
            };
            if v.contains('=') {
                bail!("invalid quanta");
            }
            if t.quanta.contains_key(k) {
                bail!("missing/duplicate/unknown quantum");
            }
            t.quanta
                .insert(k.to_owned(), Dec::parse_positive(v, false)?);
        }
        let expected_q: BTreeSet<&str> = ["position", "health", "capture", "timer"].into();
        let got_q: BTreeSet<&str> = t.quanta.keys().map(String::as_str).collect();
        if got_q != expected_q {
            bail!("missing/duplicate/unknown quantum");
        }
        Ok(t)
    }

    fn read_nonempty(&mut self) -> Result<Option<String>> {
        let mut buf = String::new();
        loop {
            buf.clear();
            let n = self.reader.read_line(&mut buf)?;
            self.line_no += 1;
            if n == 0 {
                return Ok(None);
            }
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_owned()));
            }
        }
    }

    pub fn next_record(&mut self) -> Result<Option<TraceRecord>> {
        let Some(line) = self.pending.take() else {
            return Ok(None);
        };
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 6 || parts[0].is_empty() || !parts[0].bytes().all(|b| b.is_ascii_digit())
        {
            bail!("invalid tick record at line {}", self.line_no);
        }
        let tick: u64 = parts[0]
            .parse()
            .map_err(|_| anyhow::anyhow!("ticks must be strictly increasing u64"))?;
        if let Some(prev) = self.previous_tick {
            if tick <= prev {
                bail!("ticks must be strictly increasing u64");
            }
        }
        self.previous_tick = Some(tick);
        let mut hashes = BTreeMap::new();
        for (&g, &h) in GROUPS.iter().zip(parts[1..].iter()) {
            if !is_hex16_or_na(h) {
                bail!("invalid hash at tick {tick}");
            }
            hashes.insert(g.to_owned(), h.to_owned());
        }
        let mut raw = BTreeMap::new();
        let tick_s = tick.to_string();
        loop {
            let Some(next) = self.read_nonempty()? else {
                break;
            };
            if !next.starts_with("# full ") {
                self.pending = Some(next);
                break;
            }
            let row: Vec<&str> = next.split_whitespace().collect();
            if row.len() < 5
                || row[2] != tick_s
                || !GROUPS.contains(&row[3])
                || raw.contains_key(row[3])
            {
                bail!("invalid/duplicate full row at tick {tick}");
            }
            let group = row[3];
            let mut vals = Vec::with_capacity(row.len() - 4);
            for &tok in &row[4..] {
                if !is_signed_int(tok) {
                    bail!("non-integer tuple");
                }
                let v: i128 = tok
                    .parse()
                    .map_err(|_| anyhow::anyhow!("integer out of range in {group} tuple"))?;
                vals.push(v);
            }
            let fields = decode(group, &vals)?;
            if tuple_hash(&fields) != hashes[group] {
                bail!("full tuple/hash mismatch at tick {tick} group {group}");
            }
            raw.insert(group.to_owned(), fields);
        }
        if self.header["full"] == "true" {
            let need: BTreeSet<&str> = GROUPS
                .iter()
                .copied()
                .filter(|&g| hashes[g] != "n/a")
                .collect();
            let have: BTreeSet<&str> = raw.keys().map(String::as_str).collect();
            if have != need {
                bail!("missing full tuple at tick {tick}");
            }
        }
        Ok(Some(TraceRecord { tick, hashes, raw }))
    }
}

fn difference(
    group: &str,
    left: &[Field],
    right: &[Field],
    qa: &BTreeMap<String, Dec>,
    qb: &BTreeMap<String, Dec>,
    tolerances: &BTreeMap<String, Dec>,
    coarser: bool,
) -> Option<(String, String, String, String)> {
    let max_len = left.len().max(right.len());
    for i in 0..max_len {
        let (Some(a), Some(b)) = (left.get(i), right.get(i)) else {
            return Some((
                "-".into(),
                "tuple_length".into(),
                left.len().to_string(),
                right.len().to_string(),
            ));
        };
        if a.name != b.name {
            return Some((
                a.entity.clone(),
                "field_layout".into(),
                a.name.clone(),
                b.name.clone(),
            ));
        }
        if a.entity != b.entity && a.name != "id" {
            return Some((
                a.entity.clone(),
                "identity".into(),
                a.entity.clone(),
                b.entity.clone(),
            ));
        }
        if is_float_field(group, &a.name) {
            let qname = quantum_of(&a.name).unwrap();
            let mut av = qa[qname].mul_int(a.value);
            let mut bv = qb[qname].mul_int(b.value);
            if coarser {
                let q = qa[qname].max_val(qb[qname]);
                av = av.quantize_half_away(q);
                bv = bv.quantize_half_away(q);
            }
            let qual = format!("{group}.{}", a.name);
            let eps = tolerances
                .get(&qual)
                .or_else(|| tolerances.get(&a.name))
                .copied()
                .unwrap_or_else(Dec::zero);
            if av.abs_diff_le(bv, eps) {
                continue;
            }
            return Some((
                a.entity.clone(),
                a.name.clone(),
                av.format_py(),
                bv.format_py(),
            ));
        } else if a.value == b.value {
            continue;
        } else {
            return Some((
                a.entity.clone(),
                a.name.clone(),
                a.value.to_string(),
                b.value.to_string(),
            ));
        }
    }
    None
}

fn quanta_equal(a: &BTreeMap<String, Dec>, b: &BTreeMap<String, Dec>) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(k, v)| b.get(k).is_some_and(|o| v.eq_val(*o)))
}

pub fn compare<R1: BufRead, R2: BufRead, W: Write>(
    a: &mut Trace<R1>,
    b: &mut Trace<R2>,
    groups: &[&str],
    tolerances: &BTreeMap<String, Dec>,
    coarser: bool,
    out: &mut W,
) -> Result<i32> {
    for key in ["map", "seed", "tick_hz"] {
        if a.header[key] != b.header[key] {
            bail!(
                "header mismatch {key}: A={} B={}",
                a.header[key],
                b.header[key]
            );
        }
    }
    let same_q = quanta_equal(&a.quanta, &b.quanta);
    if !same_q && !coarser {
        bail!("quanta mismatch; use --coarser-quanta with full traces");
    }
    let raw_mode = !tolerances.is_empty() || (coarser && !same_q);
    let mut first: Option<(u64, String, String, String, String, String)> = None;
    let mut last: Option<u64> = None;
    let mut matched = 0u64;
    let mut total = 0u64;
    let mut skipped: BTreeSet<String> = BTreeSet::new();

    loop {
        let left = a.next_record()?;
        let right = b.next_record()?;
        if left.is_none() && right.is_none() {
            break;
        }
        total += 1;
        let tick = match (&left, &right) {
            (Some(l), Some(r)) => l.tick.min(r.tick),
            (Some(l), None) => l.tick,
            (None, Some(r)) => r.tick,
            (None, None) => unreachable!(),
        };
        let mut diff: Option<(String, String, String, String, String)> = None;
        match (&left, &right) {
            (Some(l), Some(r)) if l.tick == r.tick => {
                for &group in groups {
                    let ha = &l.hashes[group];
                    let hb = &r.hashes[group];
                    if ha == "n/a" || hb == "n/a" {
                        skipped.insert(group.to_owned());
                        continue;
                    }
                    if raw_mode && (!l.raw.contains_key(group) || !r.raw.contains_key(group)) {
                        bail!(
                            "tick {tick} group {group}: raw comparison requires --trace-full on both inputs"
                        );
                    }
                    let detail = if raw_mode {
                        difference(
                            group,
                            &l.raw[group],
                            &r.raw[group],
                            &a.quanta,
                            &b.quanta,
                            tolerances,
                            coarser,
                        )
                    } else if ha != hb {
                        let d = if let (Some(lr), Some(rr)) = (l.raw.get(group), r.raw.get(group)) {
                            difference(group, lr, rr, &a.quanta, &b.quanta, &BTreeMap::new(), false)
                        } else {
                            None
                        };
                        Some(
                            d.unwrap_or_else(|| {
                                ("-".into(), "hash".into(), ha.clone(), hb.clone())
                            }),
                        )
                    } else {
                        None
                    };
                    if let Some((ent, fld, av, bv)) = detail {
                        if diff.is_none() {
                            diff = Some((group.to_owned(), ent, fld, av, bv));
                        }
                    }
                }
                if groups
                    .iter()
                    .all(|&g| l.hashes[g] == "n/a" || r.hashes[g] == "n/a")
                {
                    bail!("no comparable selected groups at tick {tick}");
                }
            }
            _ => {
                let ls = left
                    .as_ref()
                    .map_or_else(|| "<end>".into(), |l| l.tick.to_string());
                let rs = right
                    .as_ref()
                    .map_or_else(|| "<end>".into(), |r| r.tick.to_string());
                diff = Some(("trace".into(), "-".into(), "tick".into(), ls, rs));
            }
        }
        if first.is_none() {
            if let Some((g, ent, fld, av, bv)) = diff {
                first = Some((tick, g, ent, fld, av, bv));
            } else {
                matched += 1;
                last = Some(tick);
            }
        }
    }

    if total == 0 {
        bail!("empty traces have no comparable ticks");
    }
    if !skipped.is_empty() {
        let joined = skipped.into_iter().collect::<Vec<_>>().join(",");
        writeln!(out, "fdiff: skipped unavailable groups {joined}")?;
    }
    if let Some((tick, group, entity, field, av, bv)) = first {
        let prev = match last {
            Some(t) => t.to_string(),
            None => "none".into(),
        };
        writeln!(
            out,
            "first mismatch: tick {tick}, group {group}, {entity}, field {field}: A={av} B={bv}; previous matching tick {prev}"
        )?;
        if field == "hash" {
            writeln!(
                out,
                "Re-run both producers with --trace-full to identify the unit and field."
            )?;
        }
        writeln!(
            out,
            "fdiff: matched {matched} of {total} ticks first_divergence tick {tick} group {group} field {field}"
        )?;
        return Ok(1);
    }
    writeln!(
        out,
        "fdiff: matched {matched} of {total} ticks first_divergence none"
    )?;
    Ok(0)
}

pub fn run_with_writers<W1: Write, W2: Write>(
    args: Vec<String>,
    stdout: &mut W1,
    stderr: &mut W2,
) -> i32 {
    match run_inner(args, stdout) {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(stderr, "fdiff: unusable input: {e}");
            2
        }
    }
}

fn run_inner<W: Write>(args: Vec<String>, out: &mut W) -> Result<i32> {
    let mut pos: Vec<String> = Vec::new();
    let mut groups_arg = GROUPS.join(",");
    let mut tols: Vec<String> = Vec::new();
    let mut coarser = false;
    let mut self_test = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--groups" => {
                i += 1;
                if i >= args.len() {
                    bail!("--groups requires a value");
                }
                groups_arg = args[i].clone();
                i += 1;
            }
            "--tol" => {
                i += 1;
                if i >= args.len() {
                    bail!("--tol requires a value");
                }
                tols.push(args[i].clone());
                i += 1;
            }
            "--coarser-quanta" => {
                coarser = true;
                i += 1;
            }
            "--self-test" => {
                self_test = true;
                i += 1;
            }
            "-h" | "--help" => {
                writeln!(
                    out,
                    "usage: cargo xtask sim fdiff A B [--groups ...] [--tol FIELD=EPS ...] [--coarser-quanta] [--self-test]"
                )?;
                return Ok(0);
            }
            s if s.starts_with('-') => bail!("unknown flag {s}"),
            other => {
                pos.push(other.to_owned());
                i += 1;
            }
        }
    }

    if self_test {
        let status = std::process::Command::new("cargo")
            .args(["test", "--locked", "-p", "xtask", "sim::tests::fdiff_"])
            .current_dir(crate::util::repo_root().join("engine"))
            .status()?;
        return Ok(if status.success() { 0 } else { 1 });
    }

    if pos.len() != 2 {
        bail!("A and B are required");
    }

    let req_groups: Vec<&str> = groups_arg.split(',').collect();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for &g in &req_groups {
        if !GROUPS.contains(&g) || !seen.insert(g) {
            bail!("groups must be distinct names from {}", GROUPS.join(","));
        }
    }
    let groups: Vec<&str> = GROUPS
        .iter()
        .copied()
        .filter(|g| seen.contains(g))
        .collect();

    let mut tolerances: BTreeMap<String, Dec> = BTreeMap::new();
    for spec in &tols {
        let Some((field, value)) = spec.split_once('=') else {
            bail!("invalid/duplicate tolerance field: {spec}");
        };
        if tolerances.contains_key(field) || !is_known_tol_field(field) {
            bail!("invalid/duplicate tolerance field: {field}");
        }
        tolerances.insert(field.to_owned(), Dec::parse_positive(value, true)?);
    }

    let fa = File::open(Path::new(&pos[0]))?;
    let fb = File::open(Path::new(&pos[1]))?;
    let mut ta = Trace::open(BufReader::new(fa))?;
    let mut tb = Trace::open(BufReader::new(fb))?;
    compare(&mut ta, &mut tb, &groups, &tolerances, coarser, out)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut so = std::io::stdout().lock();
    let mut se = std::io::stderr().lock();
    Ok(run_with_writers(args, &mut so, &mut se))
}
