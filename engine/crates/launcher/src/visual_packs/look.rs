//! A pack's look section (issue #198 step 9, docs/visual-packs.md "Look
//! data"): a colour grade, per-map exposure offsets and per-map bloom
//! scales. Draw-only: the game uses it only in the High and Ultra tone map.
//!
//! Every enabled pack's look is merged into one `visual_stock/look.ron`
//! (and `visual_stock/grade.cube`) in the game archive. They sit with the
//! pack record, outside `assets_baked/` and `missions/`, so nothing the
//! sim, the content digest or the LAN handshake reads changes. Switching
//! the packs off removes them on the next apply, like the pack record.

use super::{child, digest_bytes, relative, Pack, Report};
use anyhow::{anyhow, bail, ensure, Context, Result};
use extensions::look::{self as shared, InstalledLook};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The grade a pack names.
#[derive(Clone, Debug)]
pub struct Grade {
    pub file: String,
    pub source: PathBuf,
    pub sha256: String,
}

/// One pack's look section, validated.
#[derive(Clone, Debug, Default)]
pub struct PackLook {
    pub grade: Option<Grade>,
    pub exposure: BTreeMap<String, f32>,
    pub bloom_scale: BTreeMap<String, f32>,
}

/// Validate `look` from `folder`'s pack.json: an object with at least one of
/// grade, exposure and bloom_scale, and nothing else.
pub fn read_section(folder: &Path, look: &Value) -> Result<PackLook> {
    const KEYS: [&str; 3] = ["grade", "exposure", "bloom_scale"];
    let obj = look
        .as_object()
        .filter(|o| !o.is_empty() && o.keys().all(|k| KEYS.contains(&k.as_str())))
        .ok_or_else(|| anyhow!("look: expected an object with grade, exposure or bloom_scale"))?;
    let mut out = PackLook::default();
    if let Some(v) = obj.get("grade") {
        let file = relative(v).context("look.grade")?.to_owned();
        ensure!(
            file.ends_with(".cube"),
            "look.grade: {file} must be a .cube file"
        );
        let source = child(folder, &file, false)
            .context("look.grade")?
            .expect("a required file");
        let raw = std::fs::read(&source).with_context(|| source.display().to_string())?;
        super::formats::cube(&raw).with_context(|| format!("look.grade: {file}"))?;
        out.grade = Some(Grade {
            file,
            source,
            sha256: digest_bytes(&raw),
        });
    }
    out.exposure = per_map(obj.get("exposure"), "exposure", shared::check_stops)?;
    out.bloom_scale = per_map(
        obj.get("bloom_scale"),
        "bloom_scale",
        shared::check_bloom_scale,
    )?;
    Ok(out)
}

/// A nonempty object of map folder name -> number.
fn per_map(
    v: Option<&Value>,
    key: &str,
    check: fn(f32) -> Result<()>,
) -> Result<BTreeMap<String, f32>> {
    let Some(v) = v else {
        return Ok(BTreeMap::new());
    };
    let obj = v
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or_else(|| anyhow!("look.{key}: expected an object of map name to number"))?;
    let mut out = BTreeMap::new();
    for (map, n) in obj {
        shared::check_map(map).with_context(|| format!("look.{key}"))?;
        let n = n
            .as_f64()
            .filter(|_| !n.is_boolean())
            .ok_or_else(|| anyhow!("look.{key}.{map}: expected a number"))?;
        check(n as f32).with_context(|| format!("look.{key}.{map}"))?;
        out.insert(map.clone(), n as f32);
    }
    Ok(out)
}

/// The merged look to install, and which pack gave each part.
#[derive(Clone, Debug, Serialize)]
pub struct LookPlan {
    /// The pack whose grade is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grade_pack: Option<String>,
    #[serde(skip)]
    pub grade_source: Option<PathBuf>,
    /// map -> (pack, stops).
    pub exposure: BTreeMap<String, (String, f32)>,
    /// map -> (pack, scale).
    pub bloom_scale: BTreeMap<String, (String, f32)>,
    /// SHA256 of the look.ron written, which names the grade's SHA256.
    pub sha256: String,
    #[serde(skip)]
    pub installed: InstalledLook,
}

/// Merge every pack's look into `report.look`. Two packs giving the grade,
/// or a value for the same map, conflict: strict stops; a survey names the
/// later pack in `report.errors` and leaves its look out.
pub fn merge(packs: &[Pack], report: &mut Report, strict: bool) -> Result<()> {
    let mut plan = LookPlan {
        grade_pack: None,
        grade_source: None,
        exposure: BTreeMap::new(),
        bloom_scale: BTreeMap::new(),
        sha256: String::new(),
        installed: InstalledLook::default(),
    };
    let mut any = false;
    for pack in packs {
        let Some(look) = &pack.look else {
            continue;
        };
        let clash = conflict(&plan, look);
        if let Some(what) = clash {
            let msg = format!(
                "{}: look {what} is also set by another pack; switch one off",
                pack.name
            );
            if strict {
                bail!("visual packs: {msg}");
            }
            report.errors.push((pack.name.clone(), msg));
            continue;
        }
        any = true;
        if let Some(g) = &look.grade {
            plan.grade_pack = Some(pack.name.clone());
            plan.grade_source = Some(g.source.clone());
            plan.installed.grade = Some(g.sha256.clone());
        }
        for (map, v) in &look.exposure {
            plan.exposure.insert(map.clone(), (pack.name.clone(), *v));
            plan.installed.exposure.insert(map.clone(), *v);
        }
        for (map, v) in &look.bloom_scale {
            plan.bloom_scale
                .insert(map.clone(), (pack.name.clone(), *v));
            plan.installed.bloom_scale.insert(map.clone(), *v);
        }
    }
    if any {
        plan.sha256 = digest_bytes(plan.installed.to_text().as_bytes());
        report.look = Some(plan);
    }
    Ok(())
}

fn conflict(plan: &LookPlan, look: &PackLook) -> Option<String> {
    if look.grade.is_some() && plan.grade_pack.is_some() {
        return Some("grade".into());
    }
    let map = look
        .exposure
        .keys()
        .find(|m| plan.exposure.contains_key(*m))
        .map(|m| format!("exposure for {m}"));
    map.or_else(|| {
        look.bloom_scale
            .keys()
            .find(|m| plan.bloom_scale.contains_key(*m))
            .map(|m| format!("bloom_scale for {m}"))
    })
}

/// Write the planned look into `stock_root` (the `visual_stock/` mount).
pub fn stage(plan: &LookPlan, stock_root: &Path) -> Result<()> {
    let text = plan.installed.to_text();
    if digest_bytes(text.as_bytes()) != plan.sha256 {
        bail!("look data changed while packs were applied");
    }
    let rel = |entry: &str| {
        entry
            .strip_prefix("visual_stock/")
            .expect("look entries live in visual_stock")
            .to_owned()
    };
    std::fs::write(stock_root.join(rel(shared::LOOK_ENTRY)), text)?;
    if let (Some(source), Some(sha)) = (&plan.grade_source, &plan.installed.grade) {
        let raw = std::fs::read(source).with_context(|| source.display().to_string())?;
        if digest_bytes(&raw) != *sha {
            bail!("{} changed while packs were applied", source.display());
        }
        std::fs::write(stock_root.join(rel(shared::GRADE_ENTRY)), raw)?;
    }
    Ok(())
}
