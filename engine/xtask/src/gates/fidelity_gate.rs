//! The fidelity group of a gates run (card FIDL): run or reuse an 8-seed
//! sweep, compare with gates.toml [fidelity], confirm noisy failures on a
//! second seed block.

use super::fidelity::{self as fid, FidValues, Item, MetricJson};
use super::groups::Gates;
use super::toml::Tv;
use crate::json::{self, Style};
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Serialize)]
struct ConfirmReceipt {
    seeds: String,
    values: BTreeMap<String, MetricJson>,
}

fn sweep_cmd(cfg: &Tv, out: &std::path::Path, seeds: &str, target: &std::path::Path) -> String {
    let g = |k: &str, d: &str| cfg.get(k).map(Tv::as_text).unwrap_or_else(|| d.to_string());
    [
        "cargo".to_string(),
        "xtask".into(),
        "fidelity".into(),
        "sweep-seeds".into(),
        "--out".into(),
        out.display().to_string(),
        "--seeds".into(),
        seeds.to_string(),
        "--ticks".into(),
        g("ticks", "60000"),
        "--target".into(),
        target.display().to_string(),
        "--botq".into(),
        "--jobs".into(),
        g("jobs", "8"),
    ]
    .join(" ")
}

fn fmt_items(items: &[Item]) -> String {
    let n = 6;
    let t: Vec<String> = items
        .iter()
        .take(n)
        .map(|(m, k, b, v)| {
            let at = if k.is_empty() {
                String::new()
            } else {
                format!("@{k}")
            };
            format!("{m}{at} {b:.2}->{v:.2}")
        })
        .collect();
    let more = if items.len() > n {
        format!(" +{} more", items.len() - n)
    } else {
        String::new()
    };
    t.join(", ") + &more
}

impl Gates {
    fn measure(&mut self, d: &std::path::Path) -> Result<FidValues> {
        (self.hooks.measure)(d)
    }

    pub fn g_fidelity(&mut self) -> Result<()> {
        if self.fid_done {
            return Ok(());
        }
        self.fid_done = true;
        let cfg = self.exp.get("fidelity").filter(|c| c.truthy()).cloned();
        let Some(cfg) = cfg.filter(|c| c.get("enabled").map(Tv::truthy).unwrap_or(true)) else {
            self.row(
                "fidelity",
                "gates.toml [fidelity]",
                0,
                "not checked: fidelity disabled or unconfigured",
                "",
                "PASS",
            );
            return Ok(());
        };
        let seeds = cfg
            .get("seeds")
            .map(Tv::as_text)
            .unwrap_or_else(|| "1-8".into());
        let confirm = cfg
            .get("confirm_seeds")
            .filter(|c| c.truthy())
            .map(Tv::as_text);
        let eng = self.tree.join("engine");
        let d: PathBuf = match &self.fidelity_dir {
            Some(d) => d.clone(),
            None => {
                let d = self.p("fidelity");
                if self.build_release(&["round_to_outcome"], "build")? != 0 {
                    return Ok(());
                }
                let cmd = sweep_cmd(&cfg, &d, &seeds, &self.target.clone());
                let env = self.env.clone();
                let rc = self.exec.run_split(
                    &cmd,
                    &eng,
                    &env,
                    &self.p("fidelity_run.txt"),
                    &self.p("fidelity_run.err"),
                )?;
                if rc != 0 {
                    self.row(
                        "fidelity",
                        "cargo xtask fidelity sweep-seeds --botq",
                        rc,
                        "the sweep FAILED - see fidelity_run.txt / .err",
                        "",
                        "FAIL",
                    );
                    return Ok(());
                }
                d
            }
        };
        let new = match self.measure(&d) {
            Ok(n) => n,
            Err(e) => {
                self.row(
                    "fidelity",
                    "fidelity_measure",
                    1,
                    &format!("could not read {}: {e:#}", d.display()),
                    "",
                    "FAIL",
                );
                return Ok(());
            }
        };
        std::fs::create_dir_all(self.p("fidelity"))?;
        std::fs::write(
            self.out.join("fidelity").join("fidelity_new.json"),
            json::to_string(
                &fid::values_json(&new),
                Style::indent(1).sorted().allow_nan(),
            )?,
        )?;
        let missing = fid::fidelity_missing(&cfg, &new);
        if !missing.is_empty() {
            self.row(
                "fidelity",
                "fidelity_measure",
                1,
                &format!(
                    "missing or nonfinite required values: {}",
                    missing.join(", ")
                ),
                "all configured non-track baseline values measured",
                "FAIL",
            );
            return Ok(());
        }
        if self.fidelity_both && self.fidelity_dir.is_none() {
            if let Some(cs) = &confirm {
                // A baseline run: main on the confirm seeds too.
                let d2 = self.p("fidelity_confirm");
                let cmd2 = sweep_cmd(&cfg, &d2, cs, &self.target.clone());
                let receipt = self.out.join("fidelity").join("fidelity_confirm_new.json");
                if receipt.exists() {
                    // A failed requested block must not keep a prior receipt.
                    std::fs::remove_file(&receipt)?;
                }
                let env = self.env.clone();
                let rc = self.exec.run_split(
                    &cmd2,
                    &eng,
                    &env,
                    &self.p("fidelity_confirm_run.txt"),
                    &self.p("fidelity_confirm_run.err"),
                );
                let rc = match rc {
                    Ok(rc) => rc,
                    Err(e) => {
                        self.row(
                            "fidelity",
                            "required confirm block",
                            1,
                            &format!("could not execute/read {}: {e:#}", d2.display()),
                            "",
                            "FAIL",
                        );
                        return Ok(());
                    }
                };
                if rc != 0 {
                    self.row(
                        "fidelity",
                        "cargo xtask fidelity sweep-seeds --botq (required confirm block)",
                        rc,
                        "the requested confirm sweep FAILED - see fidelity_confirm_run.txt / .err",
                        "",
                        "FAIL",
                    );
                    return Ok(());
                }
                let new2 = match self.measure(&d2) {
                    Ok(n) => n,
                    Err(e) => {
                        self.row(
                            "fidelity",
                            "required confirm block",
                            1,
                            &format!("could not execute/read {}: {e:#}", d2.display()),
                            "",
                            "FAIL",
                        );
                        return Ok(());
                    }
                };
                let missing = fid::fidelity_missing(&cfg, &new2);
                if !missing.is_empty() {
                    self.row(
                        "fidelity",
                        "fidelity_measure (required confirm block)",
                        1,
                        &format!(
                            "missing or nonfinite required confirm values: {}",
                            missing.join(", ")
                        ),
                        "all configured non-track baseline values measured",
                        "FAIL",
                    );
                    return Ok(());
                }
                let body = ConfirmReceipt {
                    seeds: cs.clone(),
                    values: fid::values_json(&new2),
                };
                std::fs::write(
                    &receipt,
                    json::to_string(&body, Style::indent(1).sorted().allow_nan())?,
                )?;
            }
        }
        let allow: BTreeSet<String> = match &self.fidelity_allow {
            Some(a) => a.clone(),
            None => {
                let tree = self.tree.clone();
                let card = (self.hooks.card_allow)(&tree);
                let exposes = (self.hooks.card_exposes)(&tree);
                let (kept, void) = fid::exposed_filter(&cfg, &card, &exposes);
                for t in void {
                    println!(
                        "[gates] fidelity: the approval of {t} is void - it is marked `exposes`, and main's own baseline there is 0 \
                         (a fault main does not show was not exposed, it was caused)"
                    );
                }
                kept
            }
        };
        let mut res = fid::fidelity_compare(&cfg, &new, &allow);
        let mut dropped = Vec::new();
        if !res.regress.is_empty()
            && confirm.is_some()
            && (self.fidelity_dir.is_none() || self.fidelity_confirm_dir.is_some())
        {
            // Per-map counts and sums are noisy: look again on other seeds.
            let d2 = self
                .fidelity_confirm_dir
                .clone()
                .unwrap_or_else(|| self.p("fidelity_confirm"));
            let ready = if self.fidelity_confirm_dir.is_some() {
                true
            } else {
                let cmd2 = sweep_cmd(
                    &cfg,
                    &d2,
                    confirm.as_deref().unwrap_or(""),
                    &self.target.clone(),
                );
                let env = self.env.clone();
                self.exec.run_split(
                    &cmd2,
                    &eng,
                    &env,
                    &self.p("fidelity_confirm_run.txt"),
                    &self.p("fidelity_confirm_run.err"),
                )? == 0
            };
            if ready {
                // No usable second block: the first verdict stands.
                if let Ok(new2) = self.measure(&d2) {
                    if fid::fidelity_missing(&cfg, &new2).is_empty() {
                        let base2 = (self.hooks.confirm_base)(&cfg);
                        let (kept, dr) = fid::fidelity_confirm(&cfg, &res, &new2, base2.as_ref());
                        res.regress = kept;
                        dropped = dr;
                    }
                }
            }
        }
        std::fs::write(
            self.out.join("fidelity").join("fidelity.md"),
            fid::fidelity_report(&res, &cfg) + &fid::fidelity_dropped_note(&dropped, &cfg),
        )?;
        let exp = format!(
            "no metric worse than its baseline past tolerance{}",
            if allow.is_empty() {
                String::new()
            } else {
                format!(
                    " (declared: {})",
                    allow.iter().cloned().collect::<Vec<_>>().join(",")
                )
            }
        );
        let source = cfg
            .get("source")
            .map(Tv::as_text)
            .unwrap_or_else(|| "?".into());
        let mut val = if res.checked > 0 {
            format!("{} values vs baseline ({source})", res.checked)
        } else {
            "not checked: no configured non-track baseline values".into()
        };
        if !res.regress.is_empty() {
            val += &format!("; WORSE undeclared: {}", fmt_items(&res.regress));
        }
        if !res.declared.is_empty() {
            val += &format!("; worse, declared: {}", fmt_items(&res.declared));
        }
        if !res.better.is_empty() {
            val += &format!("; better: {}", res.better.len());
        }
        if !dropped.is_empty() {
            val += &format!(
                "; worse on seeds {seeds} but NOT on {} (noise, not failed): {}",
                confirm.as_deref().unwrap_or("None"),
                dropped.len()
            );
        }
        let bad = !res.regress.is_empty();
        let verdict = if bad {
            "FAIL"
        } else if !res.declared.is_empty() {
            "MOVED"
        } else {
            "PASS"
        };
        self.row(
            "fidelity",
            "cargo xtask fidelity sweep-seeds --botq + gates.toml [fidelity]",
            i32::from(bad),
            &format!("{val} - fidelity/fidelity.md"),
            &exp,
            verdict,
        );
        Ok(())
    }
}
