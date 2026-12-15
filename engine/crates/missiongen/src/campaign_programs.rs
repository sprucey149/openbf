//! Apply campaign programs to rebuild canonical PS2 campaign translations and
//! startup mission fields from PC or Xbox copies, ported from
//! scripts/campaign_programs.py.

use crate::build::Mission;
use crate::campaign_ir::{Expr, FnIr, ScriptIr, Stmt};
use crate::census::sha256_hex;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

const SCHEMA: i64 = 1;
const REFERENCE: &str = "ps2-v1";

fn canon_expr(e: &Expr) -> Value {
    match e {
        Expr::Nil => json!(["T", "Nil"]),
        Expr::Bool(b) => json!(["T", "Bool", *b]),
        Expr::Num(n) => json!(["T", "Num", *n]),
        Expr::Str(s) => json!(["T", "Str", s]),
        Expr::Local(r) => json!(["T", "Local", *r]),
        Expr::Upval(i) => json!(["T", "Upval", *i]),
        Expr::Global(s) => json!(["T", "Global", s]),
        Expr::Index(a, b) => json!(["T", "Index", canon_expr(a), canon_expr(b)]),
        Expr::Call(f, args) => {
            let mut list = vec![Value::String("L".to_owned())];
            list.extend(args.iter().map(canon_expr));
            json!(["T", "Call", canon_expr(f), Value::Array(list)])
        }
        Expr::Method(o, name, args) => {
            let mut list = vec![Value::String("L".to_owned())];
            list.extend(args.iter().map(canon_expr));
            json!(["T", "Method", canon_expr(o), name, Value::Array(list)])
        }
        Expr::Bin(op, a, b) => json!(["T", "Bin", op, canon_expr(a), canon_expr(b)]),
        Expr::Not(x) => json!(["T", "Not", canon_expr(x)]),
        Expr::Neg(x) => json!(["T", "Neg", canon_expr(x)]),
        Expr::Closure(fid, caps) => {
            let mut list = vec![Value::String("L".to_owned())];
            list.extend(caps.iter().map(canon_expr));
            json!(["T", "Closure", *fid, Value::Array(list)])
        }
        Expr::Table(items) => {
            let mut list = vec![Value::String("L".to_owned())];
            for (k, v) in items {
                list.push(json!(["T", canon_expr(k), canon_expr(v)]));
            }
            json!(["T", "Table", Value::Array(list)])
        }
        Expr::SelfFn(a, b) => json!(["T", "SelfFn", canon_expr(a), canon_expr(b)]),
        Expr::Iter(k, c) => json!(["T", "Iter", k, canon_expr(c)]),
    }
}

fn canon_stmts(stmts: &[Stmt]) -> Value {
    let mut list = vec![Value::String("L".to_owned())];
    for s in stmts {
        list.push(match s {
            Stmt::Do(e) => json!(["T", "Do", canon_expr(e)]),
            Stmt::SetLocal(r, e) => json!(["T", "SetLocal", *r, canon_expr(e)]),
            Stmt::SetLocals(rs, e) => {
                let mut rl = vec![Value::String("L".to_owned())];
                rl.extend(rs.iter().map(|&r| json!(r)));
                json!(["T", "SetLocals", Value::Array(rl), canon_expr(e)])
            }
            Stmt::SetGlobal(n, e) => json!(["T", "SetGlobal", n, canon_expr(e)]),
            Stmt::SetUpval(i, e) => json!(["T", "SetUpval", *i, canon_expr(e)]),
            Stmt::SetIndex(a, b, c) => {
                json!(["T", "SetIndex", canon_expr(a), canon_expr(b), canon_expr(c)])
            }
            Stmt::Return(xs) => {
                let mut rl = vec![Value::String("L".to_owned())];
                rl.extend(xs.iter().map(canon_expr));
                json!(["T", "Return", Value::Array(rl)])
            }
            Stmt::Close(a) => json!(["T", "Close", *a]),
            Stmt::If(c, a, b) => json!(["T", "If", canon_expr(c), canon_stmts(a), canon_stmts(b)]),
            Stmt::ForNum(r, a, b, c, body) => json!([
                "T",
                "ForNum",
                *r,
                canon_expr(a),
                canon_expr(b),
                canon_expr(c),
                canon_stmts(body)
            ]),
            Stmt::ForIn(kind, coll, vars, body) => {
                let mut vl = vec![Value::String("L".to_owned())];
                vl.extend(vars.iter().map(|&r| json!(r)));
                json!([
                    "T",
                    "ForIn",
                    kind,
                    canon_expr(coll),
                    Value::Array(vl),
                    canon_stmts(body)
                ])
            }
        });
    }
    Value::Array(list)
}

/// Convert a ScriptIr into the canonical JSON tree used by campaign_programs.py.
pub fn canon(script: &ScriptIr) -> Value {
    let mut fns_list = vec![Value::String("L".to_owned())];
    for f in &script.fns {
        fns_list.push(json!([
            "F",
            f.name,
            f.params,
            f.vararg,
            f.locals,
            canon_stmts(&f.body)
        ]));
    }
    json!(["S", script.main, Value::Array(fns_list)])
}

fn decanon_expr(v: &Value) -> Result<Expr> {
    let arr = v
        .as_array()
        .ok_or_else(|| anyhow!("campaign program: expected array for expr"))?;
    if arr.first().and_then(Value::as_str) != Some("T") {
        bail!("campaign program: expected T node for expr");
    }
    let tag = arr
        .get(1)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("campaign program: missing expr tag"))?;
    Ok(match tag {
        "Nil" => Expr::Nil,
        "Bool" => Expr::Bool(arr[2].as_bool().ok_or_else(|| anyhow!("expected bool"))?),
        "Num" => Expr::Num(f64::from(
            arr[2].as_f64().ok_or_else(|| anyhow!("expected num"))? as f32,
        )),
        "Str" => Expr::Str(
            arr[2]
                .as_str()
                .ok_or_else(|| anyhow!("expected str"))?
                .to_owned(),
        ),
        "Local" => Expr::Local(arr[2].as_u64().ok_or_else(|| anyhow!("expected u64"))? as usize),
        "Upval" => Expr::Upval(arr[2].as_u64().ok_or_else(|| anyhow!("expected u64"))? as usize),
        "Global" => Expr::Global(
            arr[2]
                .as_str()
                .ok_or_else(|| anyhow!("expected str"))?
                .to_owned(),
        ),
        "Index" => Expr::Index(
            Box::new(decanon_expr(&arr[2])?),
            Box::new(decanon_expr(&arr[3])?),
        ),
        "Call" => Expr::Call(
            Box::new(decanon_expr(&arr[2])?),
            decanon_expr_list(&arr[3])?,
        ),
        "Method" => Expr::Method(
            Box::new(decanon_expr(&arr[2])?),
            arr[3]
                .as_str()
                .ok_or_else(|| anyhow!("expected method str"))?
                .to_owned(),
            decanon_expr_list(&arr[4])?,
        ),
        "Bin" => Expr::Bin(
            arr[2]
                .as_str()
                .ok_or_else(|| anyhow!("expected binop str"))?
                .to_owned(),
            Box::new(decanon_expr(&arr[3])?),
            Box::new(decanon_expr(&arr[4])?),
        ),
        "Not" => Expr::Not(Box::new(decanon_expr(&arr[2])?)),
        "Neg" => Expr::Neg(Box::new(decanon_expr(&arr[2])?)),
        "Closure" => Expr::Closure(
            arr[2].as_u64().ok_or_else(|| anyhow!("expected fid"))? as usize,
            decanon_expr_list(&arr[3])?,
        ),
        "Table" => {
            let list = arr[2]
                .as_array()
                .ok_or_else(|| anyhow!("expected table list"))?;
            let mut items = Vec::with_capacity(list.len().saturating_sub(1));
            for item in list.iter().skip(1) {
                let pair = item
                    .as_array()
                    .ok_or_else(|| anyhow!("expected table pair"))?;
                items.push((decanon_expr(&pair[1])?, decanon_expr(&pair[2])?));
            }
            Expr::Table(items)
        }
        other => bail!("campaign program: unknown expr tag {other}"),
    })
}

fn decanon_expr_list(v: &Value) -> Result<Vec<Expr>> {
    let arr = v
        .as_array()
        .ok_or_else(|| anyhow!("campaign program: expected L list"))?;
    if arr.first().and_then(Value::as_str) != Some("L") {
        bail!("campaign program: expected L tag");
    }
    arr.iter().skip(1).map(decanon_expr).collect()
}

fn decanon_usize_list(v: &Value) -> Result<Vec<usize>> {
    let arr = v
        .as_array()
        .ok_or_else(|| anyhow!("campaign program: expected L list"))?;
    arr.iter()
        .skip(1)
        .map(|x| {
            x.as_u64()
                .map(|n| n as usize)
                .ok_or_else(|| anyhow!("expected usize"))
        })
        .collect()
}

fn decanon_stmts(v: &Value) -> Result<Vec<Stmt>> {
    let arr = v
        .as_array()
        .ok_or_else(|| anyhow!("campaign program: expected L stmt list"))?;
    if arr.first().and_then(Value::as_str) != Some("L") {
        bail!("campaign program: expected L stmt tag");
    }
    let mut out = Vec::with_capacity(arr.len().saturating_sub(1));
    for item in arr.iter().skip(1) {
        let s = item
            .as_array()
            .ok_or_else(|| anyhow!("campaign program: expected T stmt"))?;
        let tag = s
            .get(1)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("campaign program: missing stmt tag"))?;
        out.push(match tag {
            "Do" => Stmt::Do(decanon_expr(&s[2])?),
            "SetLocal" => Stmt::SetLocal(
                s[2].as_u64().ok_or_else(|| anyhow!("expected reg"))? as usize,
                decanon_expr(&s[3])?,
            ),
            "SetLocals" => Stmt::SetLocals(decanon_usize_list(&s[2])?, decanon_expr(&s[3])?),
            "SetGlobal" => Stmt::SetGlobal(
                s[2].as_str()
                    .ok_or_else(|| anyhow!("expected str"))?
                    .to_owned(),
                decanon_expr(&s[3])?,
            ),
            "SetUpval" => Stmt::SetUpval(
                s[2].as_u64().ok_or_else(|| anyhow!("expected upval"))? as usize,
                decanon_expr(&s[3])?,
            ),
            "SetIndex" => Stmt::SetIndex(
                decanon_expr(&s[2])?,
                decanon_expr(&s[3])?,
                decanon_expr(&s[4])?,
            ),
            "Return" => Stmt::Return(decanon_expr_list(&s[2])?),
            "Close" => Stmt::Close(s[2].as_u64().ok_or_else(|| anyhow!("expected reg"))? as usize),
            "If" => Stmt::If(
                decanon_expr(&s[2])?,
                decanon_stmts(&s[3])?,
                decanon_stmts(&s[4])?,
            ),
            "ForNum" => Stmt::ForNum(
                s[2].as_u64().ok_or_else(|| anyhow!("expected reg"))? as usize,
                decanon_expr(&s[3])?,
                decanon_expr(&s[4])?,
                decanon_expr(&s[5])?,
                decanon_stmts(&s[6])?,
            ),
            "ForIn" => Stmt::ForIn(
                s[2].as_str()
                    .ok_or_else(|| anyhow!("expected iter kind"))?
                    .to_owned(),
                decanon_expr(&s[3])?,
                decanon_usize_list(&s[4])?,
                decanon_stmts(&s[5])?,
            ),
            other => bail!("campaign program: unknown stmt tag {other}"),
        });
    }
    Ok(out)
}

pub fn decanon(v: &Value) -> Result<ScriptIr> {
    let arr = v
        .as_array()
        .ok_or_else(|| anyhow!("campaign program: expected S root"))?;
    if arr.first().and_then(Value::as_str) != Some("S") {
        bail!("campaign program: expected S tag");
    }
    let main = arr[1].as_u64().ok_or_else(|| anyhow!("expected main"))? as usize;
    let fns_arr = arr[2]
        .as_array()
        .ok_or_else(|| anyhow!("expected fns L array"))?;
    let mut fns = Vec::with_capacity(fns_arr.len().saturating_sub(1));
    for fnode in fns_arr.iter().skip(1) {
        let f = fnode
            .as_array()
            .ok_or_else(|| anyhow!("expected F array"))?;
        fns.push(FnIr {
            name: f[1]
                .as_str()
                .ok_or_else(|| anyhow!("expected fn name"))?
                .to_owned(),
            params: f[2].as_u64().ok_or_else(|| anyhow!("expected params"))? as usize,
            vararg: f[3].as_bool().ok_or_else(|| anyhow!("expected vararg"))?,
            locals: f[4].as_u64().ok_or_else(|| anyhow!("expected locals"))? as usize,
            body: decanon_stmts(&f[5])?,
        });
    }
    Ok(ScriptIr { main, fns })
}

/// Format an f64 identically to Python's repr(float) / json.dumps(float):
/// shortest round-trip decimal digits (from Rust {:e}), using scientific
/// notation with e+XX / e-XX iff exp >= 16 or exp < -4, else fixed with .0.
fn py_repr_f64(f: f64) -> String {
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".to_owned()
        } else {
            "0.0".to_owned()
        };
    }
    let neg = f.is_sign_negative();
    let abs = f.abs();
    let raw_sci = format!("{abs:e}");
    let (raw_mant, _) = raw_sci.split_once('e').unwrap();
    let sig_len = raw_mant.bytes().filter(|&b| b != b'.').count();
    // Exact round-half-to-even at the shortest round-trip length matches
    // Python's David Gay dtoa (closest decimal, ties to even).
    let sci = format!("{abs:.prec$e}", prec = sig_len.saturating_sub(1));
    let (mant, exp_str) = sci.split_once('e').unwrap();
    let exp: i32 = exp_str.parse().unwrap();
    let digits_all: String = mant.chars().filter(|&c| c != '.').collect();
    let digits = digits_all.trim_end_matches('0').to_owned();

    let mut body = if !(-4..16).contains(&exp) {
        let m = if digits.len() <= 1 {
            digits
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        let sign = if exp < 0 { '-' } else { '+' };
        let abs_exp = exp.unsigned_abs();
        format!("{m}e{sign}{abs_exp:02}")
    } else if exp < 0 {
        let zeros = (-exp - 1) as usize;
        format!("0.{}{}", "0".repeat(zeros), digits)
    } else {
        let int_len = (exp + 1) as usize;
        if int_len >= digits.len() {
            format!("{}{}.0", digits, "0".repeat(int_len - digits.len()))
        } else {
            format!("{}.{}", &digits[..int_len], &digits[int_len..])
        }
    };
    if neg {
        body.insert(0, '-');
    }
    body
}

/// Format JSON matching Python's `json.dumps(x, separators=(",", ":"), sort_keys=True)`
/// (including ASCII escaping of non-ASCII chars and Python float formatting).
fn py_json_text(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                out.push_str(&py_repr_f64(f));
            }
        }
        Value::String(s) => {
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\x08' => out.push_str("\\b"),
                    '\x0c' => out.push_str("\\f"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => {
                        use std::fmt::Write as _;
                        let _ = write!(out, "\\u{:04x}", c as u32);
                    }
                    c if c.is_ascii() => out.push(c),
                    c => {
                        let mut buf = [0u16; 2];
                        for unit in c.encode_utf16(&mut buf) {
                            use std::fmt::Write as _;
                            let _ = write!(out, "\\u{:04x}", unit);
                        }
                    }
                }
            }
            out.push('"');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                py_json_text(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            for (i, (k, val)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                py_json_text(&Value::String(k.clone()), out);
                out.push(':');
                py_json_text(val, out);
            }
            out.push('}');
        }
    }
}

pub fn digest(script: &ScriptIr) -> String {
    let mut s = String::new();
    py_json_text(&canon(script), &mut s);
    sha256_hex(s.as_bytes())
}

pub fn apply_program(
    program: &Value,
    donor: &ScriptIr,
    donor_sha: &str,
    result_sha: &str,
    context: &str,
) -> Result<ScriptIr> {
    if digest(donor) != donor_sha {
        bail!("{context}: the copy's campaign script is not the one this program was made for");
    }
    let tree = canon(donor);

    fn build(step: &Value, tree: &Value, context: &str) -> Result<Value> {
        let map = step
            .as_object()
            .ok_or_else(|| anyhow!("{context}: program step is not an object"))?;
        if map.len() != 1 {
            bail!("{context}: program step must have exactly one key");
        }
        let (kind, value) = map.iter().next().unwrap();
        match kind.as_str() {
            "a" => Ok(value.clone()),
            "d" => {
                let path = value
                    .as_array()
                    .ok_or_else(|| anyhow!("{context}: d step must be an array"))?;
                let mut node = tree;
                for idx in path {
                    let i = idx
                        .as_u64()
                        .ok_or_else(|| anyhow!("{context}: non-integer path index"))?
                        as usize;
                    node = node
                        .get(i)
                        .ok_or_else(|| anyhow!("{context}: path index {i} out of bounds"))?;
                }
                Ok(node.clone())
            }
            "T" | "L" | "S" | "F" => {
                let children = value
                    .as_array()
                    .ok_or_else(|| anyhow!("{context}: {kind} step must be an array"))?;
                let mut out = Vec::with_capacity(1 + children.len());
                out.push(Value::String(kind.clone()));
                for child in children {
                    out.push(build(child, tree, context)?);
                }
                Ok(Value::Array(out))
            }
            other => bail!("{context}: unknown program step {other:?}"),
        }
    }

    let rebuilt_val = build(program, &tree, context)?;
    let out = decanon(&rebuilt_val)?;
    if digest(&out) != result_sha {
        bail!("{context}: the campaign program does not reproduce the canonical script");
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct CampaignProgramTable {
    pub game: String,
    pub mission_lvl: String,
    pub scripts: BTreeMap<String, Value>,
}

pub fn load_table(
    table_path: &Path,
    expected_mission_lvl: &str,
    game: &str,
) -> Result<CampaignProgramTable> {
    let stem = table_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow!("invalid correction table path: {}", table_path.display()))?;
    let path = table_path.with_file_name(format!("{stem}-campaign.json"));
    let raw = std::fs::read(&path)
        .with_context(|| format!("reading campaign programs {}", path.display()))?;
    let doc: Value = serde_json::from_slice(&raw)
        .with_context(|| format!("parsing campaign programs {}", path.display()))?;
    if doc.get("schema").and_then(Value::as_i64) != Some(SCHEMA)
        || doc.get("reference").and_then(Value::as_str) != Some(REFERENCE)
    {
        bail!("unsupported campaign program revision: {}", path.display());
    }
    let doc_game = doc.get("game").and_then(Value::as_str).unwrap_or_default();
    let doc_lvl = doc
        .get("mission_lvl")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if doc_lvl != expected_mission_lvl || doc_game != game {
        bail!(
            "{}: made for another MISSION.LVL than {}",
            path.display(),
            table_path.display()
        );
    }
    let scripts_obj = doc
        .get("scripts")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("{}: missing scripts map", path.display()))?;
    let scripts = scripts_obj
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(CampaignProgramTable {
        game: doc_game.to_owned(),
        mission_lvl: doc_lvl.to_owned(),
        scripts,
    })
}

pub fn canonical_script(
    table: &CampaignProgramTable,
    name: &str,
    donor: ScriptIr,
    context: &str,
) -> Result<ScriptIr> {
    let row = table
        .scripts
        .get(&name.to_ascii_lowercase())
        .ok_or_else(|| anyhow!("{context}: no campaign program record for {name}"))?;
    let result_sha = row
        .get("result")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("{context}: missing result sha"))?;
    match row.get("program") {
        None | Some(Value::Null) => {
            if digest(&donor) != result_sha {
                bail!("{context}: the copy's campaign script is not the canonical one");
            }
            Ok(donor)
        }
        Some(program) => {
            let donor_sha = row
                .get("donor")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("{context}: missing donor sha"))?;
            apply_program(program, &donor, donor_sha, result_sha, context)
        }
    }
}

/// Strip canonical ["T", ...] / ["L", ...] wrappers into plain JSON arrays.
fn decanon_plain(v: &Value) -> Value {
    match v {
        Value::Array(arr) => {
            if let Some(tag) = arr.first().and_then(Value::as_str) {
                if tag == "T" || tag == "L" {
                    return Value::Array(arr.iter().skip(1).map(decanon_plain).collect());
                }
            }
            Value::Array(arr.iter().map(decanon_plain).collect())
        }
        other => other.clone(),
    }
}

fn plain_i64(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
}

/// Apply mission-level canonical field overrides from a campaign program row
/// (matching campaign_programs.apply_fields).
pub fn apply_fields(m: &mut Mission, table: &CampaignProgramTable, name: &str) -> Result<()> {
    let Some(row) = table.scripts.get(&name.to_ascii_lowercase()) else {
        return Ok(());
    };
    let Some(fields) = row.get("mission").and_then(Value::as_object) else {
        return Ok(());
    };
    for (key, raw_val) in fields {
        let val = decanon_plain(raw_val);
        match key.as_str() {
            "door_locks" => {
                m.door_locks = parse_str_bool_vec(&val);
            }
            "arc_blocks" => {
                m.arc_blocks = parse_str_bool_vec(&val);
            }
            "barriers" => {
                m.barriers = parse_str_bool_vec(&val);
            }
            "killed" => {
                m.killed = parse_str_vec(&val);
            }
            "posts" => {
                m.posts = parse_str_vec(&val);
            }
            "death_regions" => {
                m.death_regions = parse_str_vec(&val);
            }
            "layers" => {
                m.layers = parse_str_vec(&val);
            }
            "landing_regions" => {
                m.landing_regions = parse_str_vec(&val);
            }
            "cps" => {
                m.cps = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let pair = row.as_array()?;
                                Some((pair.first()?.as_str()?.to_owned(), plain_i64(pair.get(1)?)?))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "allow_ai_spawn" => {
                m.allow_ai_spawn = val
                    .as_array()
                    .map(|arr| arr.iter().map(Value::as_bool).collect())
                    .unwrap_or_default();
            }
            "class_whitelist" => {
                m.class_whitelist = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|item| {
                                if item.is_null() {
                                    None
                                } else {
                                    Some(parse_str_vec(item))
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "classes" => {
                m.classes = val
                    .as_array()
                    .map(|teams| {
                        teams
                            .iter()
                            .map(|tlist| {
                                tlist
                                    .as_array()
                                    .map(|rows| {
                                        rows.iter()
                                            .filter_map(|row| {
                                                let items = row.as_array()?;
                                                Some((
                                                    items.first()?.as_str()?.to_owned(),
                                                    plain_i64(items.get(1)?)?,
                                                    items.get(2).and_then(plain_i64),
                                                ))
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "teams" => {
                m.teams = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    items.first()?.as_str()?.to_owned(),
                                    plain_i64(items.get(1)?)?,
                                    plain_i64(items.get(2)?)?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "heroes" => {
                m.heroes = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "class_load_order" => {
                m.class_load_order = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    items.first()?.as_str()?.to_owned(),
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "sound" => {
                m.sound = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    items.first()?.as_str()?.to_owned(),
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "cap" => {
                if let Some(n) = plain_i64(&val) {
                    m.cap = n;
                }
            }
            "attacking" => {
                m.attacking = plain_i64(&val);
            }
            "checked" => {
                if let Some(b) = val.as_bool() {
                    m.checked = b;
                }
            }
            "ai_view" => m.ai_view = val.as_f64(),
            "ai_snipe" => m.ai_snipe = val.as_f64(),
            "ai_aggr" => {
                m.ai_aggr = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((plain_i64(items.first()?)?, items.get(1)?.as_f64()?))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "ai_no_capture" => {
                m.ai_no_capture = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    items.first()?.as_str()?.to_owned(),
                                    plain_i64(items.get(1)?)?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "fly" => m.fly = val.as_f64(),
            "fly_min" => m.fly_min = val.as_f64(),
            "fly_ai_max" => m.fly_ai_max = val.as_f64(),
            "fly_ai_min" => m.fly_ai_min = val.as_f64(),
            "particle_lod_bias" => m.particle_lod_bias = val.as_f64(),
            "shots" => {
                m.shots = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                if items.len() < 7 {
                                    return None;
                                }
                                Some([
                                    items[0].as_f64()?,
                                    items[1].as_f64()?,
                                    items[2].as_f64()?,
                                    items[3].as_f64()?,
                                    items[4].as_f64()?,
                                    items[5].as_f64()?,
                                    items[6].as_f64()?,
                                ])
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "vo_bleed" => {
                m.vo_bleed = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    plain_i64(items.get(1)?)?,
                                    items.get(2)?.as_str()?.to_owned(),
                                    items.get(3)?.as_bool()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "vo_low" => {
                m.vo_low = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    plain_i64(items.get(1)?)?,
                                    items.get(2)?.as_str()?.to_owned(),
                                    items.get(3)?.as_f64()?,
                                    items.get(4)?.as_bool()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "vo_oob" => {
                m.vo_oob = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "mus_amb" => {
                m.mus_amb = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    items.get(1)?.as_f64()?,
                                    items.get(2)?.as_str()?.to_owned(),
                                    plain_i64(items.get(3)?)?,
                                    items.get(4)?.as_bool()?,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "mus_vic" => {
                m.mus_vic = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "mus_def" => {
                m.mus_def = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                Some((
                                    plain_i64(items.first()?)?,
                                    items.get(1)?.as_str()?.to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "local_teams" => {
                m.local_teams = val
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|row| {
                                let items = row.as_array()?;
                                let classes = items
                                    .get(2)?
                                    .as_array()?
                                    .iter()
                                    .filter_map(|c| {
                                        let ci = c.as_array()?;
                                        Some((
                                            ci.first()?.as_str()?.to_owned(),
                                            plain_i64(ci.get(1)?)?,
                                            ci.get(2).and_then(plain_i64),
                                        ))
                                    })
                                    .collect();
                                Some((
                                    plain_i64(items.first()?)?,
                                    plain_i64(items.get(1)?)?,
                                    classes,
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "campaign" => {
                if let Some(camp) = m.campaign.as_mut() {
                    if let Some(obj) = val.as_object() {
                        if let Some(v) = obj.get("intro_movie") {
                            camp.intro_movie = v.as_str().map(str::to_owned);
                        }
                        if let Some(v) = obj.get("outro_movie") {
                            camp.outro_movie = v.as_str().map(str::to_owned);
                        }
                        if let Some(v) = obj.get("mid_movies") {
                            camp.mid_movies = parse_str_vec(v);
                        }
                        if let Some(v) = obj.get("infinite_tickets").and_then(Value::as_array) {
                            if v.len() >= 2 {
                                camp.infinite_tickets = (
                                    v[0].as_bool().unwrap_or(false),
                                    v[1].as_bool().unwrap_or(false),
                                );
                            }
                        }
                    }
                }
            }
            other => {
                bail!(
                    "campaign_programs::apply_fields: unsupported mission field override {other}"
                );
            }
        }
    }
    Ok(())
}

fn parse_str_vec(val: &Value) -> Vec<String> {
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_str_bool_vec(val: &Value) -> Vec<(String, bool)> {
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|row| {
                    let pair = row.as_array()?;
                    Some((pair.first()?.as_str()?.to_owned(), pair.get(1)?.as_bool()?))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_repr_f64_matches_python_dtoa_ties_and_thresholds() {
        assert_eq!(py_repr_f64(0.0), "0.0");
        assert_eq!(py_repr_f64(1.0), "1.0");
        assert_eq!(py_repr_f64(10_000_000_000.0), "10000000000.0");
        assert_eq!(py_repr_f64(1e16), "1e+16");
        assert_eq!(py_repr_f64(1e-4), "0.0001");
        assert_eq!(py_repr_f64(1e-5), "1e-05");
        // Exact halfway tie in f64 from f32 201.71109: tie-to-even selects ...62.
        assert_eq!(py_repr_f64(f64::from(201.71109_f32)), "201.71109008789062");
        assert_eq!(py_repr_f64(f64::from(1e37_f32)), "9.999999933815813e+36");
    }

    #[test]
    fn canon_decanon_and_apply_program_round_trip() {
        let donor = ScriptIr {
            main: 0,
            fns: vec![FnIr {
                name: "main".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![Stmt::SetGlobal("X".to_owned(), Expr::Num(1.0))],
            }],
        };
        let target = ScriptIr {
            main: 0,
            fns: vec![FnIr {
                name: "main".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![Stmt::SetGlobal("X".to_owned(), Expr::Num(2.0))],
            }],
        };
        let prog = json!({
            "S": [
                {"a": 0},
                {"L": [
                    {"F": [
                        {"a": "main"}, {"a": 0}, {"a": false}, {"a": 2},
                        {"L": [
                            {"T": [{"a": "SetGlobal"}, {"a": "X"}, {"T": [{"a": "Num"}, {"a": 2.0}]}]}
                        ]}
                    ]}
                ]}
            ]
        });
        let rebuilt =
            apply_program(&prog, &donor, &digest(&donor), &digest(&target), "test").unwrap();
        assert_eq!(rebuilt, target);
    }
}
