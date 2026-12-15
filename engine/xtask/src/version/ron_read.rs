//! Minimal RON reader for baked map manifests (split from version/terrain_play.rs).

use anyhow::{bail, Result};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

// ---- small RON reader for baked manifests ----

#[derive(Clone, Debug)]
pub enum RonVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Seq(Vec<RonVal>),
    Map(BTreeMap<String, RonVal>),
}

impl RonVal {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            RonVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            RonVal::Num(n) => Some(*n),
            _ => None,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            RonVal::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_seq(&self) -> Option<&[RonVal]> {
        match self {
            RonVal::Seq(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&BTreeMap<String, RonVal>> {
        match self {
            RonVal::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&RonVal> {
        self.as_map()?.get(key)
    }

    fn key_string(&self) -> String {
        match self {
            RonVal::Str(s) => s.clone(),
            RonVal::Num(n) => n.to_string(),
            RonVal::Bool(b) => b.to_string(),
            RonVal::Null => "None".into(),
            _ => String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Str(String),
    Punct(char),
    Ident(String),
    Num(f64),
}

fn ron_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"\A\s*(?:(//[^\n]*)|("(?:[^"\\]|\\.)*")|([()\[\]{},:])|([-+]?(?:[0-9][0-9_]*(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?|inf\b)|NaN\b)|([A-Za-z_][A-Za-z0-9_]*))"#,
        )
        .unwrap()
    })
}

pub fn parse_ron(text: &str) -> Result<RonVal> {
    let re = ron_token_re();
    let mut tokens = Vec::new();
    let mut at = 0usize;
    while at < text.len() {
        let rest = &text[at..];
        let Some(caps) = re.captures(rest) else {
            if rest.trim().is_empty() {
                break;
            }
            bail!("RON: unexpected text at {at}");
        };
        let m = caps.get(0).unwrap();
        if m.end() == 0 {
            bail!("RON: unexpected text at {at}");
        }
        at += m.end();
        if caps.get(1).is_some() {
            continue;
        }
        if let Some(s) = caps.get(2) {
            let raw = s.as_str();
            tokens.push(Tok::Str(raw[1..raw.len() - 1].to_owned()));
        } else if let Some(p) = caps.get(3) {
            tokens.push(Tok::Punct(p.as_str().chars().next().unwrap()));
        } else if let Some(n) = caps.get(4) {
            let cleaned = n.as_str().replace('_', "");
            let val: f64 = match cleaned.as_str() {
                "inf" | "+inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                "NaN" => f64::NAN,
                other => other
                    .parse::<f64>()
                    .map_err(|e| anyhow::anyhow!("RON number {other}: {e}"))?,
            };
            tokens.push(Tok::Num(val));
        } else if let Some(id) = caps.get(5) {
            tokens.push(Tok::Ident(id.as_str().to_owned()));
        }
    }
    let mut pos = 0usize;
    parse_ron_value(&tokens, &mut pos)
}

fn parse_ron_value(tokens: &[Tok], pos: &mut usize) -> Result<RonVal> {
    if *pos >= tokens.len() {
        bail!("RON: unexpected end of input");
    }
    let tok = tokens[*pos].clone();
    *pos += 1;
    match tok {
        Tok::Str(s) => Ok(RonVal::Str(s)),
        Tok::Num(n) => Ok(RonVal::Num(n)),
        Tok::Ident(v) => {
            if v == "true" {
                return Ok(RonVal::Bool(true));
            }
            if v == "false" {
                return Ok(RonVal::Bool(false));
            }
            if v == "None" {
                return Ok(RonVal::Null);
            }
            if tokens.get(*pos) == Some(&Tok::Punct('(')) {
                *pos += 1;
                let body = parse_ron_seq(tokens, pos, ')')?;
                if v == "Some" {
                    if let RonVal::Seq(mut items) = body {
                        if items.len() == 1 {
                            return Ok(items.pop().unwrap());
                        }
                        return Ok(RonVal::Map(BTreeMap::from([(v, RonVal::Seq(items))])));
                    }
                }
                return Ok(RonVal::Map(BTreeMap::from([(v, body)])));
            }
            Ok(RonVal::Str(v))
        }
        Tok::Punct(ch) => {
            let end = match ch {
                '[' => ']',
                '(' => ')',
                '{' => '}',
                _ => bail!("RON: unexpected punctuation {ch}"),
            };
            parse_ron_seq(tokens, pos, end)
        }
    }
}

fn parse_ron_seq(tokens: &[Tok], pos: &mut usize, end: char) -> Result<RonVal> {
    let mut items = Vec::new();
    let mut fields = BTreeMap::new();
    while tokens.get(*pos) != Some(&Tok::Punct(end)) {
        if *pos >= tokens.len() {
            bail!("RON: unterminated sequence waiting for {end}");
        }
        let is_ident_colon = matches!(tokens.get(*pos), Some(Tok::Ident(_)))
            && tokens.get(*pos + 1) == Some(&Tok::Punct(':'));
        if is_ident_colon {
            let Tok::Ident(key) = tokens[*pos].clone() else {
                unreachable!()
            };
            *pos += 2;
            let val = parse_ron_value(tokens, pos)?;
            fields.insert(key, val);
        } else {
            let item = parse_ron_value(tokens, pos)?;
            if tokens.get(*pos) == Some(&Tok::Punct(':')) {
                *pos += 1;
                let val = parse_ron_value(tokens, pos)?;
                fields.insert(item.key_string(), val);
            } else {
                items.push(item);
            }
        }
        if tokens.get(*pos) == Some(&Tok::Punct(',')) {
            *pos += 1;
        }
    }
    *pos += 1;
    if !fields.is_empty() {
        Ok(RonVal::Map(fields))
    } else {
        Ok(RonVal::Seq(items))
    }
}
