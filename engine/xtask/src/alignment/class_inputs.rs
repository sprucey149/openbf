//! Read the class inputs governing a placed model's lifetime and other consumers
//! (port of scripts/render_class_inputs.py).

use crate::alignment::fingerprint::{digest_val, read_ron_value};
use crate::json::Value;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const HEALTH_LIFETIME_NAMES: &[&str] = &[
    "MaxHealth",
    "LifeSpan",
    "LifeTime",
    "RespawnTime",
    "SpawnDelay",
    "IsDestructible",
    "Destructible",
];

const VISIBILITY_NAMES: &[&str] = &[
    "DestroyedGeometryName",
    "DamagedGeometryName",
    "DamageGeometryName",
    "DeadGeometryName",
    "UnbuiltGeometryName",
    "AnimationName",
    "Animation",
    "AnimationBank",
    "AnimationTrigger",
    "IdleAnimation",
    "DamageAnimation",
    "DeathAnimation",
    "DestroyAnimation",
];

pub fn fnv(name: &str) -> u32 {
    fnv1a_lowercase(name)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaticLifetimeProof {
    pub eligible: bool,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_inputs_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_files: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissingDirectConsumers {
    pub skip: bool,
    pub engine_base: Option<String>,
    pub class_chain_sha256: String,
    pub class_inputs_sha256: String,
    pub class_files: i64,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct ClassInputs {
    pub definitions: HashMap<String, Vec<Value>>,
    pub sha256: String,
    pub files: usize,
}

impl ClassInputs {
    pub fn load(assets: &Path, folder: &Path, game: &str) -> Result<Self> {
        let mut paths: Vec<PathBuf> = vec![folder.join("classes.ron")];
        let classes_dir = assets.join("classes");
        if classes_dir.is_dir() {
            let prefix = format!("{game}_");
            let mut extra = Vec::new();
            for entry in fs::read_dir(&classes_dir)? {
                let p = entry?.path();
                if p.is_file() {
                    let nm = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if nm.starts_with(&prefix) && nm.ends_with(".ron") {
                        extra.push(p);
                    }
                }
            }
            extra.sort();
            paths.extend(extra);
        }
        Self::load_paths_val(assets, &paths, read_ron_value)
    }

    pub fn load_paths_val<F>(assets: &Path, paths: &[PathBuf], mut reader: F) -> Result<Self>
    where
        F: FnMut(&Path) -> Result<Value>,
    {
        let mut definitions: HashMap<String, Vec<Value>> = HashMap::new();
        let mut records: Vec<Value> = Vec::new();
        for path in paths {
            if !path.is_file() {
                continue;
            }
            let rows = reader(path)?;
            let Some(list) = rows.as_arr() else {
                bail!("invalid class dependency file: {}", path.display());
            };
            let rel =
                crate::alignment::fmath_exact::slash(path.strip_prefix(assets).unwrap_or(path));
            records.push(Value::Arr(vec![Value::Str(rel), rows.clone()]));
            for row in list {
                let name = row.get("name").and_then(Value::as_str);
                let base = row.get("base").and_then(Value::as_str);
                let (Some(name), Some(_)) = (name, base) else {
                    bail!("invalid class dependency row: {}", path.display());
                };
                definitions
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(row.clone());
            }
        }
        if records.is_empty() {
            bail!("no raw class dependency inventory");
        }
        let files = records.len();
        let sha256 = digest_val(&Value::Arr(records))?;
        Ok(Self {
            definitions,
            sha256,
            files,
        })
    }

    pub fn chain_val(&self, name: &str) -> Result<(Vec<Value>, String)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut cur = name.to_ascii_lowercase();
        while let Some(candidates) = self.definitions.get(&cur) {
            if seen.contains(&cur) || out.len() >= 16 {
                bail!("cyclic or overlong class dependency chain");
            }
            seen.insert(cur.clone());
            let mut sigs = HashSet::new();
            for val in candidates {
                sigs.insert(digest_val(val)?);
            }
            if sigs.len() != 1 {
                bail!("ambiguous class dependency definition: {cur}");
            }
            let row = &candidates[0];
            out.push(row.clone());
            cur = row
                .get("base")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
        }
        Ok((out, cur))
    }

    pub fn static_lifetime_typed(&self, names: &[&str]) -> Result<StaticLifetimeProof> {
        let health_keys: HashMap<u32, &str> =
            HEALTH_LIFETIME_NAMES.iter().map(|&n| (fnv(n), n)).collect();
        let vis_keys: HashMap<u32, &str> = VISIBILITY_NAMES.iter().map(|&n| (fnv(n), n)).collect();
        let deny = |reason: String| StaticLifetimeProof {
            eligible: false,
            reason,
            class_inputs_sha256: None,
            class_files: None,
        };

        let mut seen = HashSet::new();
        let mut chains = Vec::new();
        for &raw in names {
            let low = raw.to_ascii_lowercase();
            if !seen.insert(low.clone()) {
                continue;
            }
            let (chain, engine_base) = self.chain_val(&low)?;
            if chain.is_empty() {
                return Ok(deny(format!("raw class missing: {low}")));
            }
            chains.extend(chain);
            if engine_base != "prop" && engine_base != "building" {
                return Ok(deny(format!(
                    "runtime engine base is {engine_base}, not a static prop/building"
                )));
            }
        }
        for row in &chains {
            for prop in row.get("props").and_then(Value::as_arr).unwrap_or(&[]) {
                let Some(pair) = prop.as_arr() else { continue };
                if pair.len() != 2 {
                    continue;
                }
                let key = pair[0].as_f64().unwrap_or(0.0) as u32;
                let text = pair[1].as_str().unwrap_or("").trim();
                if let Some(&kname) = health_keys.get(&key) {
                    let Ok(num) = text.parse::<f64>() else {
                        return Ok(deny(format!("unresolved {kname} visibility dependency")));
                    };
                    if !num.is_finite() || num > 0.0 {
                        return Ok(deny(format!(
                            "authored {kname} requires lifetime/visibility proof"
                        )));
                    }
                }
                if let Some(&kname) = vis_keys.get(&key) {
                    let low = text.to_ascii_lowercase();
                    if !matches!(low.as_str(), "" | "none" | "clear") {
                        return Ok(deny(format!(
                            "authored {kname} requires lifetime/visibility proof"
                        )));
                    }
                }
            }
        }
        Ok(StaticLifetimeProof {
            eligible: true,
            reason: "complete unambiguous static class chain; no authored lifetime/animation replacement"
                .into(),
            class_inputs_sha256: Some(self.sha256.clone()),
            class_files: Some(self.files as i64),
        })
    }

    pub fn missing_direct_class_consumers_typed(
        &self,
        name: &str,
    ) -> Result<MissingDirectConsumers> {
        let (chain, base) = self.chain_val(name)?;
        let skipped =
            chain.is_empty() || matches!(base.as_str(), "prop" | "building" | "commandpost");
        let engine_base = (!chain.is_empty()).then_some(base);
        let chain_sha = digest_val(&Value::Arr(chain))?;
        Ok(MissingDirectConsumers {
            skip: skipped,
            engine_base,
            class_chain_sha256: chain_sha,
            class_inputs_sha256: self.sha256.clone(),
            class_files: self.files as i64,
            reason: if skipped {
                "no raw class or static/post engine base; station/turret raw-class consumers skip"
            } else {
                "raw class has a dynamic consumer requiring its own alignment proof"
            }
            .into(),
        })
    }
}
