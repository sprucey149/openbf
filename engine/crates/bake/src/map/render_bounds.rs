//! Measure the render crop envelopes in
//! manifest/data/gameplay/render-bounds-v1.json.
//!
//! A PS2 map piece is measured when its placed class draws a model that is
//! missing from at least one donor copy's whole LVL inventory. Only the
//! model name and the six vertex box numbers of its modl INFO are kept.
//! `bake render-bounds` writes the table; the bake reads the committed copy.

use anyhow::{anyhow, bail, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// The committed table, as the bake reads it.
pub const COMMITTED: &str = include_str!("../../../manifest/data/gameplay/render-bounds-v1.json");

/// entc PROP GeometryName.
const GEOMETRY_NAME: u32 = 0x47c8_6b4a;

/// One model's vertex box from its PS2 modl INFO.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// One measuring pass: a PS2 data root, its maps and the donor roots.
pub struct Pass {
    pub reference: PathBuf,
    pub maps: Vec<String>,
    pub donors: Vec<PathBuf>,
}

/// The passes that made the committed table, with paths relative to a
/// checkout that holds the extracted discs and the PC installs.
/// BF1: Xbox and PC BF1 donors. BF2: the Xbox BF2 donor (the PC BF2
/// install adds no row).
pub const RECIPE: [(&str, &[&str], &[&str]); 2] = [
    (
        "extracted/bf1/lvl/DATA/_LVL_PS2",
        &["BES/BES2.LVL", "RHN/RHN1.LVL", "RHN/RHN2.LVL"],
        &[
            "extracted/xbox/bf1",
            "PC_swbf1_exe/Star Wars Battlefront (Classic 2004)/GameData/Data/_LVL_PC",
        ],
    ),
    (
        "extracted/bf2/lvl/DATA/_LVL_PS2",
        &["TAT/TAT3.LVL"],
        &["extracted/xbox/bf2"],
    ),
];

/// [`RECIPE`] under `root`.
pub fn recipe(root: &Path) -> Vec<Pass> {
    RECIPE
        .iter()
        .map(|(reference, maps, donors)| Pass {
            reference: root.join(reference),
            maps: maps.iter().map(|m| (*m).to_owned()).collect(),
            donors: donors.iter().map(|d| root.join(d)).collect(),
        })
        .collect()
}

fn content(path: &Path) -> Result<Vec<u8>> {
    crate::safe_names::read_lvl(path).with_context(|| path.display().to_string())
}

fn lower_name(c: &mungefs::Chunk<'_>) -> Option<String> {
    c.child_string(b"NAME").map(|n| n.to_ascii_lowercase())
}

/// Every modl and gmod name in every LVL under `root`, lower case.
pub fn donor_names(root: &Path) -> Result<BTreeSet<String>> {
    if !root.is_dir() {
        bail!("{}: not a directory", root.display());
    }
    let mut paths = Vec::new();
    super::render_recovery::files(root, &mut paths)?;
    let mut names = BTreeSet::new();
    for path in paths {
        let bytes = content(&path)?;
        let items =
            super::render_recovery::chunks(&bytes).with_context(|| path.display().to_string())?;
        names.extend(
            items
                .iter()
                .filter(|c| matches!(&c.tag, b"modl" | b"gmod"))
                .filter_map(lower_name),
        );
    }
    Ok(names)
}

/// The measured rows of one map LVL's bytes, given each donor's names.
pub fn measure_map(
    bytes: &[u8],
    inventories: &[BTreeSet<String>],
) -> Result<Vec<(String, Bounds)>> {
    let items = super::render_recovery::chunks(bytes)?;
    let mut placed = BTreeSet::new();
    let mut classes = BTreeMap::new();
    for c in &items {
        if &c.tag == b"wrld" {
            let world = mungefs::world::World::parse(c).map_err(|e| anyhow!("{e}"))?;
            placed.extend(world.instances.iter().map(|i| i.class.to_ascii_lowercase()));
        } else if &c.tag == b"entc" {
            let class = mungefs::entity::EntityClass::parse(c).map_err(|e| anyhow!("{e}"))?;
            // A later GeometryName wins, as a later class of the same name does.
            for p in class.props.iter().filter(|p| p.key_hash == GEOMETRY_NAME) {
                classes.insert(
                    class.name.to_ascii_lowercase(),
                    p.value.to_ascii_lowercase(),
                );
            }
        }
    }
    let wanted: BTreeSet<&String> = placed
        .iter()
        .filter_map(|n| classes.get(n))
        .filter(|g| inventories.iter().any(|names| !names.contains(*g)))
        .collect();
    let mut rows = Vec::new();
    for c in items.iter().filter(|c| &c.tag == b"modl") {
        let Some(name) = lower_name(c).filter(|n| wanted.contains(n)) else {
            continue;
        };
        let model = mungefs::model::Model::parse(c).map_err(|e| anyhow!("{name}: {e}"))?;
        rows.push((
            name,
            Bounds {
                min: model.vertex_box.min,
                max: model.vertex_box.max,
            },
        ));
    }
    Ok(rows)
}

/// Add rows, refusing a model whose envelope differs between maps.
pub fn insert(out: &mut BTreeMap<String, Bounds>, rows: Vec<(String, Bounds)>) -> Result<()> {
    for (name, bounds) in rows {
        if let Some(old) = out.insert(name.clone(), bounds) {
            if old != bounds {
                bail!("map-dependent render envelope: {name}");
            }
        }
    }
    Ok(())
}

/// Every pass's rows in one table.
pub fn measure(passes: &[Pass]) -> Result<BTreeMap<String, Bounds>> {
    let mut out = BTreeMap::new();
    for pass in passes {
        let inventories = pass
            .donors
            .iter()
            .map(|d| donor_names(d))
            .collect::<Result<Vec<_>>>()?;
        for map in &pass.maps {
            let path = crate::join_ci(&pass.reference, map);
            if !path.is_file() {
                bail!("{}: no map {map}", pass.reference.display());
            }
            let rows = measure_map(&content(&path)?, &inventories)
                .with_context(|| path.display().to_string())?;
            insert(&mut out, rows)?;
        }
    }
    Ok(out)
}

fn split_sci(text: &str) -> Result<(String, i32)> {
    let (mantissa, exp) = text
        .split_once('e')
        .ok_or_else(|| anyhow!("float {text}"))?;
    Ok((mantissa.replace('.', ""), exp.parse()?))
}

/// The shortest round trip digits of a positive `x` and its decimal
/// exponent. Of the strings of that length, the one nearest the exact value,
/// ties to even, as Python picks. Rust's own pick can differ on a tie.
fn shortest_digits(x: f64) -> Result<(String, i32)> {
    let (short, exp) = split_sci(&format!("{x:e}"))?;
    let n = short.len();
    // Every f64 has an exact decimal form of under 800 digits.
    let (exact, exact_exp) = split_sci(&format!("{x:.800e}"))?;
    let (head, tail) = exact.split_at(n);
    let tail = tail.trim_end_matches('0');
    let last_odd = (head.as_bytes()[n - 1] - b'0') % 2 == 1;
    let up = match tail.as_bytes().first() {
        None => false,
        Some(&d) if d > b'5' => true,
        Some(&d) if d < b'5' => false,
        _ => tail.len() > 1 || last_odd,
    };
    let mut digits = head.as_bytes().to_vec();
    let mut exp_out = exact_exp;
    if up {
        let mut i = n;
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                digits.pop();
                exp_out += 1;
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let mut digits = String::from_utf8(digits)?;
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let back: f64 = format!("{}.{}e{exp_out}", &digits[..1], &digits[1..]).parse()?;
    if back != x {
        return Ok((short, exp));
    }
    Ok((digits, exp_out))
}

/// One float as Python's repr writes it: shortest round trip digits, fixed
/// notation for decimal exponents -4 to 15, otherwise d.ddde+XX.
pub fn py_float(x: f64) -> Result<String> {
    if !x.is_finite() {
        bail!("non-finite render bound {x}");
    }
    if x == 0.0 {
        return Ok(if x.is_sign_negative() { "-0.0" } else { "0.0" }.to_owned());
    }
    let (digits, exp) = shortest_digits(x.abs())?;
    let sign = if x < 0.0 { "-" } else { "" };
    let text = if (-4..16).contains(&exp) {
        let point = exp + 1;
        if point <= 0 {
            format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            let (whole, frac) = digits.split_at(point as usize);
            format!("{whole}.{frac}")
        }
    } else {
        let (first, rest) = digits.split_at(1);
        let frac = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{first}{frac}e{esign}{:02}", exp.unsigned_abs())
    };
    Ok(format!("{sign}{text}"))
}

fn triple(v: &[f32; 3]) -> Result<String> {
    let parts = v
        .iter()
        .map(|&x| py_float(f64::from(x)))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("[{}]", parts.join(",")))
}

/// The table as the committed file holds it: sorted keys, no spaces, one
/// trailing newline.
pub fn to_json(rows: &BTreeMap<String, Bounds>) -> Result<String> {
    let mut parts = Vec::new();
    for (name, b) in rows {
        let key = serde_json::to_string(name)?;
        parts.push(format!(
            "{key}:{{\"max\":{},\"min\":{}}}",
            triple(&b.max)?,
            triple(&b.min)?
        ));
    }
    Ok(format!("{{{}}}\n", parts.join(",")))
}

/// `bake render-bounds <out.json> (--reference <PS2 root> (--map <rel>)...
/// (--donor <root>)...)...`, or `--recipe <checkout>` for [`RECIPE`].
pub fn cli(args: &[String]) -> Result<()> {
    let Some((out, rest)) = args.split_first() else {
        bail!("render-bounds needs an output file");
    };
    let mut passes: Vec<Pass> = Vec::new();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or_else(|| anyhow!("{flag} needs a value"))?;
        match flag.as_str() {
            "--recipe" => passes.extend(recipe(Path::new(value))),
            "--reference" => passes.push(Pass {
                reference: value.into(),
                maps: Vec::new(),
                donors: Vec::new(),
            }),
            "--map" | "--donor" => {
                let pass = passes
                    .last_mut()
                    .ok_or_else(|| anyhow!("{flag} before --reference"))?;
                if flag == "--map" {
                    pass.maps.push(value.clone());
                } else {
                    pass.donors.push(value.into());
                }
            }
            _ => bail!("unknown argument {flag}"),
        }
    }
    if passes.is_empty() {
        bail!("render-bounds needs --recipe or --reference");
    }
    let rows = measure(&passes)?;
    std::fs::write(out, to_json(&rows)?).with_context(|| out.clone())?;
    println!("{} measured render crop envelopes -> {out}", rows.len());
    Ok(())
}

#[cfg(test)]
#[path = "render_bounds_tests.rs"]
mod tests;
