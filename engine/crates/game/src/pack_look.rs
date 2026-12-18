//! Visual pack look data at map load (issue #198 step 9,
//! docs/visual-packs.md "Look data"). The launcher installs the merged look
//! of the enabled packs as `visual_stock/look.ron` (and its grade as
//! `visual_stock/grade.cube`) in the game archive; [`for_map`] turns it,
//! with the tier table's own per-map exposure (`map_exposure`), into the
//! renderer's [`render::PackLook`].
//!
//! Draw-only: the renderer reads it only in the High and Ultra tone map
//! and physical bloom. Nothing here reaches the sim, the static digest, the
//! content manifest or the LAN handshake, so peers with different packs
//! still play together.

use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use extensions::look::{self as shared, InstalledLook};

/// The installed look, read once.
#[derive(Clone, Debug, Default)]
pub struct Installed {
    pub look: InstalledLook,
    /// The grade as tone map residuals.
    pub grade: Option<Arc<Vec<[f32; 3]>>>,
}

static INSTALLED: RwLock<Option<Arc<Installed>>> = RwLock::new(None);
static READ: OnceLock<()> = OnceLock::new();

/// Read the installed look through `read` (an archive entry name to its
/// bytes, None when absent). None without a look file. A bad file is an
/// error; the caller draws without it.
pub fn load_from(read: &dyn Fn(&str) -> Option<Vec<u8>>) -> anyhow::Result<Option<Installed>> {
    let Some(raw) = read(shared::LOOK_ENTRY) else {
        return Ok(None);
    };
    let look = InstalledLook::parse(std::str::from_utf8(&raw)?)?;
    let grade = match &look.grade {
        None => None,
        Some(sha) => {
            let raw = read(shared::GRADE_ENTRY)
                .ok_or_else(|| anyhow::anyhow!("{} is missing", shared::GRADE_ENTRY))?;
            anyhow::ensure!(
                extensions::digest::sha256_hex(&raw) == *sha,
                "{} does not match look.ron",
                shared::GRADE_ENTRY
            );
            let cube = shared::parse_cube(std::str::from_utf8(&raw)?)?;
            let display = cube.resample(shared::LUT_SIDE);
            Some(Arc::new(
                render::grade_residuals(&display).expect("resampled to the LUT side"),
            ))
        }
    };
    Ok(Some(Installed { look, grade }))
}

/// Use `installed` from now on (tests, and the first read).
pub fn set_installed(installed: Option<Installed>) {
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = installed.map(Arc::new);
}

/// The installed look: read from the game archive the first time.
pub fn installed() -> Option<Arc<Installed>> {
    READ.get_or_init(|| {
        let read = |entry: &str| pak::read(Path::new(entry)).ok();
        match load_from(&read) {
            Ok(Some(found)) => {
                println!(
                    "pack look: {} grade, exposure for {} maps, bloom scale for {} maps",
                    if found.grade.is_some() { "a" } else { "no" },
                    found.look.exposure.len(),
                    found.look.bloom_scale.len()
                );
                set_installed(Some(found));
            }
            Ok(None) => {}
            Err(e) => eprintln!("pack look: {e:#}; drawing without it"),
        }
    });
    INSTALLED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The pack look for a map (`source_game`, `map` as its manifest names
/// them): the tier table's exposure plus the packs', their bloom scale and
/// grade. The default when neither has anything.
pub fn for_map(source_game: &str, map: &str) -> render::PackLook {
    let key = shared::map_key(source_game, map);
    let shipped = crate::graphics_tier::table()
        .map_exposure
        .get(&key)
        .copied()
        .unwrap_or(0.0);
    look_with(installed().as_deref(), shipped, &key)
}

fn look_with(installed: Option<&Installed>, shipped: f32, key: &str) -> render::PackLook {
    let mut out = render::PackLook {
        exposure_stops: shipped,
        ..Default::default()
    };
    if let Some(i) = installed {
        out.grade = i.grade.clone();
        out.exposure_stops += i.look.exposure.get(key).copied().unwrap_or(0.0);
        out.bloom_scale = i.look.bloom_scale.get(key).copied().unwrap_or(1.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn swap_cube() -> String {
        let mut c = shared::Cube::identity(3);
        for v in &mut c.table {
            v.swap(0, 2);
        }
        c.to_text()
    }

    fn files(look: &InstalledLook, cube: Option<&str>) -> BTreeMap<String, Vec<u8>> {
        let mut m = BTreeMap::from([(shared::LOOK_ENTRY.to_owned(), look.to_text().into_bytes())]);
        if let Some(c) = cube {
            m.insert(shared::GRADE_ENTRY.to_owned(), c.as_bytes().to_vec());
        }
        m
    }

    #[test]
    fn an_installed_look_reads_and_fills_the_map() {
        let cube = swap_cube();
        let mut look = InstalledLook {
            grade: Some(extensions::digest::sha256_hex(cube.as_bytes())),
            ..Default::default()
        };
        look.exposure.insert("bf2_kas2".into(), -0.5);
        look.bloom_scale.insert("bf2_kas2".into(), 2.0);
        let f = files(&look, Some(&cube));
        let got = load_from(&|e: &str| f.get(e).cloned()).unwrap().unwrap();
        let grade = got.grade.as_ref().unwrap();
        assert_eq!(grade.len(), 32 * 32 * 32);
        // Pure red (31, 0, 0) turns blue.
        assert!((grade[31][2] - 1.0).abs() < 1e-5, "{:?}", grade[31]);

        let kas = look_with(Some(&got), 0.25, "bf2_kas2");
        assert_eq!((kas.exposure_stops, kas.bloom_scale), (-0.25, 2.0));
        assert!(kas.grade.is_some());
        let other = look_with(Some(&got), 0.0, "bf1_hot1");
        assert_eq!((other.exposure_stops, other.bloom_scale), (0.0, 1.0));
        assert_eq!(
            look_with(None, 0.0, "bf2_kas2"),
            render::PackLook::default()
        );
    }

    #[test]
    fn a_missing_or_altered_grade_is_refused() {
        assert!(load_from(&|_: &str| None).unwrap().is_none());
        let cube = swap_cube();
        let look = InstalledLook {
            grade: Some(extensions::digest::sha256_hex(cube.as_bytes())),
            ..Default::default()
        };
        let f = files(&look, None);
        assert!(load_from(&|e: &str| f.get(e).cloned()).is_err());
        let f = files(&look, Some("LUT_3D_SIZE 2\n"));
        assert!(load_from(&|e: &str| f.get(e).cloned()).is_err());
    }

    #[test]
    fn the_shipped_map_exposure_is_empty_and_checked() {
        assert!(crate::graphics_tier::TierTable::shipped()
            .map_exposure
            .is_empty());
        let with = crate::graphics_tier::SHIPPED
            .replace("map_exposure: {}", "map_exposure: {\"bf1_hot1\": -0.25}");
        let t = crate::graphics_tier::TierTable::parse(&with).unwrap();
        assert_eq!(t.map_exposure["bf1_hot1"], -0.25);
        for bad in ["{\"hot1\": 0.5}", "{\"bf1_hot1\": 6.0}"] {
            let text = crate::graphics_tier::SHIPPED
                .replace("map_exposure: {}", &format!("map_exposure: {bad}"));
            assert!(
                crate::graphics_tier::TierTable::parse(&text).is_err(),
                "{bad}"
            );
        }
    }
}
