//! Gate declarations and verdict helpers (port of scripts/gate_policy.py):
//! a card's `declares:` line and which gate moves it leaves undeclared.

#[cfg(test)]
use super::Row;
use std::collections::BTreeSet;

/// `rebake=maps` also declares the groups maps implies.
const REBAKE_EXPAND: &[(&str, &[&str])] = &[("maps", &["tat1", "tat2"])];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Declares {
    pub goldens: BTreeSet<String>,
    pub rebake: Vec<String>,
    pub sweep: bool,
    pub arena: bool,
    pub sim: bool,
    pub leak: bool,
    pub parity: Vec<String>,
}

/// Python str.strip().
pub fn strip(s: &str) -> &str {
    s.trim_matches(crate::util::is_space_any)
}

/// Python str.split() with no argument.
pub fn split_ws(s: &str) -> Vec<String> {
    s.split(crate::util::is_space_any)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

/// Parse a card's `declares:` value.
pub fn parse_declares(s: &str) -> Declares {
    let mut d = Declares::default();
    for part in s.split(';').map(strip).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        match strip(k) {
            "goldens" => {
                d.goldens = v
                    .split(',')
                    .map(strip)
                    .filter(|x| !x.is_empty())
                    .map(|x| {
                        if x.starts_with("engine/goldens/") || x == "any" {
                            x.to_string()
                        } else {
                            format!("engine/goldens/{x}")
                        }
                    })
                    .collect();
            }
            "rebake" => {
                for x in split_ws(&v.replace(',', " ")) {
                    let extra = REBAKE_EXPAND
                        .iter()
                        .find(|(k, _)| *k == x)
                        .map(|(_, e)| *e)
                        .unwrap_or(&[]);
                    for g in std::iter::once(x.as_str()).chain(extra.iter().copied()) {
                        if !d.rebake.iter().any(|r| r == g) {
                            d.rebake.push(g.to_string());
                        }
                    }
                }
            }
            "parity" => d.parity = split_ws(&v.replace(',', " ")),
            "sweep" => d.sweep = true,
            "arena" => d.arena = true,
            "sim" => d.sim = true,
            "leak" => d.leak = true,
            _ => {}
        }
    }
    d
}

/// Keep every acceptance group selected by the branch's automatic audit.
#[cfg(test)]
pub fn landing_gate_groups(groups: &[&str]) -> Vec<String> {
    [
        "ci",
        "gpu",
        "parity",
        "sim",
        "sweep",
        "arena",
        "leak",
        "bake",
        "map",
        "alignment",
    ]
    .iter()
    .filter(|g| groups.contains(g))
    .map(|g| g.to_string())
    .collect()
}

/// The refusals: failed rows, and moved rows the card did not declare.
#[cfg(test)]
pub fn undeclared(rows: &[Row], dec: &Declares, moved_goldens: &[String]) -> Vec<String> {
    let mut bad = Vec::new();
    for r in rows {
        match r.verdict.as_str() {
            "ADAPTER LOST" => bad.push(format!("{} {}", r.gate, r.value)),
            "FAIL" => bad.push(format!("{} FAILED: {}", r.gate, r.value)),
            "MOVED" => {
                let g = r.gate.as_str();
                if g == "ci" {
                    continue;
                }
                if g == "gpu" {
                    if dec.goldens.contains("engine/goldens/any") || dec.goldens.contains("any") {
                        continue;
                    }
                    // Statistics of the images: declared whenever any image is.
                    let derived = "engine/goldens/walkabout_stats.ron";
                    let extra: Vec<&str> = moved_goldens
                        .iter()
                        .filter(|m| {
                            !dec.goldens.contains(*m)
                                && !(m.as_str() == derived && !dec.goldens.is_empty())
                        })
                        .map(String::as_str)
                        .collect();
                    if !extra.is_empty() {
                        bad.push(format!("undeclared golden moves: {}", extra.join(", ")));
                    }
                } else if g == "bake" && dec.rebake.is_empty() {
                    bad.push(format!("bake moved but no rebake= declared: {}", r.value));
                } else if g == "sweep" && !dec.sweep {
                    bad.push("sweep moved but `sweep` not declared".into());
                } else if g.starts_with("arena") && !dec.arena {
                    bad.push(format!("{g} moved but `arena` not declared"));
                } else if g == "leak" && !dec.leak {
                    bad.push(
                        "leak moved but `leak` not declared (the collision census, game/examples/leak_census.rs)"
                            .into(),
                    );
                } else if (g == "sim" || g == "simhash") && !dec.sim {
                    bad.push(format!("{g} moved but `sim` not declared: {}", r.value));
                } else if g == "parity" && dec.parity.is_empty() {
                    bad.push(format!("parity moved but no parity= declared: {}", r.value));
                }
            }
            _ => {}
        }
    }
    bad
}
