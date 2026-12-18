//! Draw-only look data from visual packs (issue #198 step 9,
//! docs/visual-packs.md "Look data"): a colour grade (.cube file), a
//! per-map exposure offset in stops and a per-map scale on the physical
//! bloom's weight.
//!
//! The launcher validates a pack's look section, merges every enabled
//! pack's into one [`InstalledLook`] and writes it, with the grade, under
//! `visual_stock/` in the game archive. The game reads it at map load and
//! hands it to the renderer's tone map, which only runs at High and Ultra.
//! Nothing here reaches the sim, the content digest or the LAN handshake:
//! the files sit beside the game data, not in `assets_baked/` or
//! `missions/`.

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Archive entry holding the merged look ([`InstalledLook`], RON).
pub const LOOK_ENTRY: &str = "visual_stock/look.ron";
/// Archive entry holding the grade, the pack's .cube file as it was.
pub const GRADE_ENTRY: &str = "visual_stock/grade.cube";
/// The side of the LUT the tone map samples.
pub const LUT_SIDE: usize = 32;
/// The smallest and largest .cube side accepted.
pub const CUBE_SIDES: std::ops::RangeInclusive<usize> = 2..=64;
/// The largest exposure offset either way, in stops.
pub const MAX_STOPS: f32 = 4.0;
/// The largest bloom scale.
pub const MAX_BLOOM_SCALE: f32 = 4.0;

/// The merged look of every enabled pack, as installed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledLook {
    /// SHA256 of [`GRADE_ENTRY`] when a pack gives a grade.
    #[serde(default)]
    pub grade: Option<String>,
    /// Stops added to the map's exposure, by map folder name (`bf2_kas2`).
    #[serde(default)]
    pub exposure: BTreeMap<String, f32>,
    /// Times the physical bloom's weight, by map folder name.
    #[serde(default)]
    pub bloom_scale: BTreeMap<String, f32>,
}

impl InstalledLook {
    /// The RON text written to [`LOOK_ENTRY`].
    pub fn to_text(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("a look serializes")
    }

    /// Parse and check [`LOOK_ENTRY`].
    pub fn parse(text: &str) -> Result<Self> {
        let look: Self = ron::from_str(text).context("look.ron")?;
        for (map, v) in &look.exposure {
            check_map(map)?;
            check_stops(*v).with_context(|| format!("exposure for {map}"))?;
        }
        for (map, v) in &look.bloom_scale {
            check_map(map)?;
            check_bloom_scale(*v).with_context(|| format!("bloom_scale for {map}"))?;
        }
        Ok(look)
    }
}

/// The map's key in look tables: `<source game>_<map>`, as its baked folder.
pub fn map_key(source_game: &str, map: &str) -> String {
    format!("{source_game}_{map}").to_ascii_lowercase()
}

/// A map key: a baked map folder name such as `bf2_kas2` (lowercase
/// letters and digits, one underscore after the game).
pub fn check_map(key: &str) -> Result<()> {
    let ok = key.split_once('_').is_some_and(|(game, map)| {
        (game == "bf1" || game == "bf2")
            && !map.is_empty()
            && map
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    });
    ensure!(ok, "{key:?} is not a map folder name such as bf2_kas2");
    Ok(())
}

/// An exposure offset: finite, within [`MAX_STOPS`] either way.
pub fn check_stops(v: f32) -> Result<()> {
    ensure!(
        v.is_finite() && v.abs() <= MAX_STOPS,
        "exposure must be a number of stops from -{MAX_STOPS} to {MAX_STOPS}"
    );
    Ok(())
}

/// A bloom scale: finite, from 0 to [`MAX_BLOOM_SCALE`].
pub fn check_bloom_scale(v: f32) -> Result<()> {
    ensure!(
        v.is_finite() && (0.0..=MAX_BLOOM_SCALE).contains(&v),
        "bloom_scale must be a number from 0 to {MAX_BLOOM_SCALE}"
    );
    Ok(())
}

/// A 3D LUT read from a .cube file: `size`^3 output colours, red fastest,
/// then green, then blue, over display (sRGB encoded) values 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Cube {
    pub size: usize,
    pub table: Vec<[f32; 3]>,
}

impl Cube {
    /// The identity LUT of side `size`.
    pub fn identity(size: usize) -> Self {
        let step = |i: usize| i as f32 / (size - 1) as f32;
        let mut table = Vec::with_capacity(size * size * size);
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    table.push([step(r), step(g), step(b)]);
                }
            }
        }
        Self { size, table }
    }

    /// The LUT as .cube text that [`parse_cube`] reads back exactly.
    pub fn to_text(&self) -> String {
        let mut s = format!("LUT_3D_SIZE {}\n", self.size);
        for c in &self.table {
            s.push_str(&format!("{} {} {}\n", c[0], c[1], c[2]));
        }
        s
    }

    /// The output for display colour `d` (each 0..1), trilinear.
    pub fn sample(&self, d: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let mut lo = [0usize; 3];
        let mut t = [0f32; 3];
        for k in 0..3 {
            let x = d[k].clamp(0.0, 1.0) * (n - 1) as f32;
            lo[k] = (x.floor() as usize).min(n - 2);
            t[k] = x - lo[k] as f32;
        }
        let at = |r: usize, g: usize, b: usize| self.table[(b * n + g) * n + r];
        let mut out = [0f32; 3];
        for (corner, w) in (0..8).map(|c| {
            let pick = |k: usize| (c >> k) & 1;
            let w = (0..3)
                .map(|k| if pick(k) == 1 { t[k] } else { 1.0 - t[k] })
                .product::<f32>();
            ([lo[0] + pick(0), lo[1] + pick(1), lo[2] + pick(2)], w)
        }) {
            if w == 0.0 {
                continue;
            }
            let c = at(corner[0], corner[1], corner[2]);
            for k in 0..3 {
                out[k] += w * c[k];
            }
        }
        out
    }

    /// The LUT resampled to side `side`, red fastest, outputs clamped to 0..1.
    pub fn resample(&self, side: usize) -> Vec<[f32; 3]> {
        let step = |i: usize| i as f32 / (side - 1) as f32;
        let mut out = Vec::with_capacity(side * side * side);
        for b in 0..side {
            for g in 0..side {
                for r in 0..side {
                    let c = self.sample([step(r), step(g), step(b)]);
                    out.push(c.map(|v| v.clamp(0.0, 1.0)));
                }
            }
        }
        out
    }
}

/// Read a .cube file strictly: a 3D LUT of side 2 to 64, the keywords
/// before the data, exactly side^3 rows of three finite numbers. TITLE and a
/// DOMAIN_MIN of 0 0 0 and DOMAIN_MAX of 1 1 1 are accepted; 1D LUTs, other
/// domains and any other keyword are refused. `#` starts a comment line.
pub fn parse_cube(text: &str) -> Result<Cube> {
    let mut size: Option<usize> = None;
    let mut title = false;
    let mut domain = [false; 2];
    let mut table: Vec<[f32; 3]> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let first = line.split_ascii_whitespace().next().unwrap_or_default();
        let is_data = first
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_digit() || b == b'-' || b == b'+' || b == b'.');
        if !is_data {
            ensure!(
                table.is_empty(),
                "line {line_no}: {first} after the data rows"
            );
        }
        let mut words = line.split_ascii_whitespace();
        let word = words.next().unwrap_or_default();
        let rest: Vec<&str> = words.collect();
        match word {
            "TITLE" => {
                ensure!(!title, "line {line_no}: a second TITLE");
                ensure!(
                    line.len() > 6 && line[5..].trim().starts_with('"') && line.ends_with('"'),
                    "line {line_no}: TITLE needs a quoted name"
                );
                title = true;
            }
            "LUT_3D_SIZE" => {
                ensure!(size.is_none(), "line {line_no}: a second LUT_3D_SIZE");
                let [n] = rest[..] else {
                    bail!("line {line_no}: LUT_3D_SIZE needs one whole number");
                };
                let n: usize = n
                    .parse()
                    .ok()
                    .filter(|_| n.bytes().all(|b| b.is_ascii_digit()))
                    .with_context(|| format!("line {line_no}: LUT_3D_SIZE {n:?}"))?;
                ensure!(
                    CUBE_SIDES.contains(&n),
                    "line {line_no}: LUT_3D_SIZE {n} is outside {} to {}",
                    CUBE_SIDES.start(),
                    CUBE_SIDES.end()
                );
                size = Some(n);
            }
            "DOMAIN_MIN" | "DOMAIN_MAX" => {
                let max = word == "DOMAIN_MAX";
                ensure!(!domain[usize::from(max)], "line {line_no}: a second {word}");
                let want = if max { 1.0 } else { 0.0 };
                let v = numbers(&rest).with_context(|| format!("line {line_no}: {word}"))?;
                ensure!(
                    v == [want; 3],
                    "line {line_no}: only a 0 to 1 domain is supported"
                );
                domain[usize::from(max)] = true;
            }
            "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => {
                bail!("line {line_no}: a 1D LUT is not a colour grade; give a 3D LUT")
            }
            _ if is_data => {
                ensure!(size.is_some(), "line {line_no}: data before LUT_3D_SIZE");
                let mut all = vec![word];
                all.extend(&rest);
                let v = numbers(&all).with_context(|| format!("line {line_no}"))?;
                table.push(v);
            }
            other => bail!("line {line_no}: unknown keyword {other}"),
        }
    }
    let size = size.context("no LUT_3D_SIZE line")?;
    let want = size * size * size;
    ensure!(
        table.len() == want,
        "LUT_3D_SIZE {size} needs {want} data rows, found {}",
        table.len()
    );
    Ok(Cube { size, table })
}

/// Exactly three finite numbers.
fn numbers(words: &[&str]) -> Result<[f32; 3]> {
    let [a, b, c] = words[..] else {
        bail!("expected three numbers, found {}", words.len());
    };
    let mut out = [0f32; 3];
    for (o, w) in out.iter_mut().zip([a, b, c]) {
        let v: f32 = w
            .parse()
            .ok()
            .with_context(|| format!("{w:?} is not a number"))?;
        ensure!(v.is_finite(), "{w:?} is not a finite number");
        *o = v;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grade that swaps red and blue.
    fn swap(size: usize) -> Cube {
        let mut c = Cube::identity(size);
        for v in &mut c.table {
            v.swap(0, 2);
        }
        c
    }

    #[test]
    fn a_cube_round_trips_exactly() {
        for size in [2, 5, 17] {
            let mut c = swap(size);
            c.table[1] = [0.123_456_79, 1e-7, 0.999_999_9];
            let back = parse_cube(&c.to_text()).unwrap();
            assert_eq!(back, c);
        }
    }

    #[test]
    fn keywords_comments_and_domain_are_read() {
        let text = "# made by hand\nTITLE \"swap\"\n\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1.0 1 1\nLUT_3D_SIZE 2\n\
            0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let c = parse_cube(text).unwrap();
        assert_eq!(c, Cube::identity(2));
    }

    #[test]
    fn bad_cubes_are_refused() {
        let rows8 = "0 0 0\n".repeat(8);
        let cases = [
            ("LUT_3D_SIZE 1\n0 0 0\n".to_owned(), "outside 2 to 64"),
            (format!("LUT_3D_SIZE 65\n{rows8}"), "outside 2 to 64"),
            (format!("LUT_3D_SIZE 2.5\n{rows8}"), "LUT_3D_SIZE"),
            (format!("LUT_3D_SIZE 2 2\n{rows8}"), "one whole number"),
            // A missing data row.
            (format!("LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(7)), "found 7"),
            (format!("LUT_3D_SIZE 2\n{}", "0 0 0\n".repeat(9)), "found 9"),
            (
                format!("LUT_3D_SIZE 2\n{}0 0\n", "0 0 0\n".repeat(7)),
                "three numbers",
            ),
            (
                format!("LUT_3D_SIZE 2\n{}0 0 NaN\n", "0 0 0\n".repeat(7)),
                "line 9",
            ),
            (
                format!("LUT_3D_SIZE 2\n{}0 0 inf\n", "0 0 0\n".repeat(7)),
                "line 9",
            ),
            (
                format!("LUT_3D_SIZE 2\n{}0 0 x\n", "0 0 0\n".repeat(7)),
                "line 9",
            ),
            (format!("{rows8}LUT_3D_SIZE 2\n"), "data before"),
            (
                format!("LUT_3D_SIZE 2\n{rows8}TITLE \"x\"\n"),
                "after the data",
            ),
            (format!("LUT_1D_SIZE 2\n{rows8}"), "1D LUT"),
            (
                format!("LUT_3D_SIZE 2\nLUT_3D_SIZE 2\n{rows8}"),
                "second LUT_3D_SIZE",
            ),
            (
                format!("DOMAIN_MAX 2 2 2\nLUT_3D_SIZE 2\n{rows8}"),
                "0 to 1 domain",
            ),
            (
                format!("LUT_3D_INPUT_RANGE 0 1\nLUT_3D_SIZE 2\n{rows8}"),
                "unknown keyword",
            ),
            (format!("TITLE swap\nLUT_3D_SIZE 2\n{rows8}"), "quoted"),
            (rows8.clone(), "data before"),
            (String::new(), "no LUT_3D_SIZE"),
        ];
        for (text, want) in cases {
            let e = format!("{:#}", parse_cube(&text).unwrap_err());
            assert!(e.contains(want), "{text:?}: {e}");
        }
    }

    #[test]
    fn resampling_keeps_a_linear_grade_exact() {
        // Identity and a channel swap are linear: the 32 side reproduces them.
        for size in [2, 3, 33, 64] {
            for (cube, f) in [
                (
                    Cube::identity(size),
                    (|d: [f32; 3]| d) as fn([f32; 3]) -> [f32; 3],
                ),
                (swap(size), |d: [f32; 3]| [d[2], d[1], d[0]]),
            ] {
                let t = cube.resample(LUT_SIDE);
                assert_eq!(t.len(), LUT_SIDE.pow(3));
                for (i, out) in t.iter().enumerate() {
                    let d = [i % 32, (i / 32) % 32, i / 1024].map(|k| k as f32 / 31.0);
                    let want = f(d);
                    for k in 0..3 {
                        assert!((out[k] - want[k]).abs() < 1e-5, "{size} {i}: {out:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn resampling_interpolates_between_nodes() {
        // A side-2 LUT that maps every red to 1 - red.
        let mut c = Cube::identity(2);
        for v in &mut c.table {
            v[0] = 1.0 - v[0];
        }
        let out = c.sample([0.25, 0.5, 0.75]);
        assert!((out[0] - 0.75).abs() < 1e-6 && (out[1] - 0.5).abs() < 1e-6);
        assert!((out[2] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn installed_look_round_trips_and_checks_its_values() {
        let mut look = InstalledLook {
            grade: Some("ab".repeat(32)),
            ..Default::default()
        };
        look.exposure.insert("bf2_kas2".into(), -0.5);
        look.bloom_scale.insert("bf1_hot1".into(), 1.5);
        assert_eq!(InstalledLook::parse(&look.to_text()).unwrap(), look);
        assert_eq!(
            InstalledLook::parse("()").unwrap(),
            InstalledLook::default()
        );
        for bad in [
            "(exposure: {\"kas2\": 1.0})",
            "(exposure: {\"bf2_kas2\": 9.0})",
            "(bloom_scale: {\"bf2_kas2\": -1.0})",
            "(contrast: 1.0)",
        ] {
            assert!(InstalledLook::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(map_key("BF2", "Kas2"), "bf2_kas2");
        for good in ["bf1_hot1", "bf2_spa1", "bf2_kas2_x"] {
            check_map(good).unwrap();
        }
        for bad in [
            "kas2",
            "bf3_kas2",
            "bf2_",
            "bf2_KAS2",
            "bf2_kas-2",
            "../bf2_kas2",
        ] {
            assert!(check_map(bad).is_err(), "{bad}");
        }
    }
}
