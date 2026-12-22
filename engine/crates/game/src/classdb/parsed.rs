//! Class and vehicle files parsed once per battle load. A load builds about a
//! dozen [`super::ClassDb`]s (the roster, the pads, the effects, the models)
//! and reads the sides' vehicles several times, each from the same few files,
//! and the RON parse was most of each one's cost.
//!
//! The file is still read every time and its text compared, so an overlay or
//! a changed bake is never served the old rows. The rows are kept only while
//! a [`Keep`] lives (a loading holds one, however it ends); with none, a
//! reader parses its file and nothing stays behind.

use anyhow::Result;
use manifest::{ClassDef, VehicleManifest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

type Rows<T> = BTreeMap<PathBuf, (String, Arc<T>)>;

/// One kind of file by path: the text it was parsed from and the result.
struct Table<T>(Mutex<Rows<T>>);

static CLASSES: Table<Vec<ClassDef>> = Table::new();
static VEHICLES: Table<VehicleManifest> = Table::new();

impl<T: serde::de::DeserializeOwned> Table<T> {
    const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    fn rows(&self) -> MutexGuard<'_, Rows<T>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `text`'s rows; kept for the next reader while `keeps` is not 0.
    fn get(&self, path: &Path, text: String, keeps: &AtomicUsize) -> Result<Arc<T>> {
        if let Some((had, rows)) = self.rows().get(path) {
            if *had == text {
                return Ok(rows.clone());
            }
        }
        // Parsed outside the lock: two threads may both parse a file, once.
        let rows: Arc<T> = Arc::new(ron::from_str(&text)?);
        // Counted under the lock: the last [`Keep`] counts down, then clears.
        let mut kept = self.rows();
        if keeps.load(Ordering::SeqCst) > 0 {
            kept.insert(path.to_owned(), (text, rows.clone()));
        }
        Ok(rows)
    }
}

/// The classes of the `classes.ron` at `path`, whose text is `text`.
pub(super) fn classes(path: &Path, text: String) -> Result<Arc<Vec<ClassDef>>> {
    CLASSES.get(path, text, &KEEPS)
}

/// The vehicles of the `vehicles.ron` at `path`, whose text is `text`.
pub(crate) fn vehicles(path: &Path, text: String) -> Result<Arc<VehicleManifest>> {
    VEHICLES.get(path, text, &KEEPS)
}

/// The [`Keep`]s alive.
static KEEPS: AtomicUsize = AtomicUsize::new(0);

/// Parsed files are kept while one of these lives; the last one dropped
/// drops them all.
pub struct Keep(());

/// Keep the files parsed from now on ([`Keep`]).
pub fn keep() -> Keep {
    KEEPS.fetch_add(1, Ordering::SeqCst);
    Keep(())
}

impl Drop for Keep {
    fn drop(&mut self) {
        if KEEPS.fetch_sub(1, Ordering::SeqCst) == 1 {
            CLASSES.rows().clear();
            VEHICLES.rows().clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str) -> String {
        format!(r#"[(name: "{name}", base: "soldier", props: [])]"#)
    }

    #[test]
    fn a_changed_text_is_parsed_again() {
        let (table, keeps) = (Table::<Vec<ClassDef>>::new(), AtomicUsize::new(1));
        let path = Path::new("classes.ron");
        let get = |text: String| table.get(path, text, &keeps);
        let a = get(text("a")).unwrap();
        assert!(Arc::ptr_eq(&a, &get(text("a")).unwrap()));
        assert_eq!(get(text("b")).unwrap()[0].name, "b");
        assert!(get("not ron".into()).is_err());
    }

    /// Outside a load (a menu, a running battle) nothing is kept.
    #[test]
    fn nothing_is_kept_outside_a_load() {
        let (table, keeps) = (Table::<Vec<ClassDef>>::new(), AtomicUsize::new(0));
        table
            .get(Path::new("classes.ron"), text("a"), &keeps)
            .unwrap();
        assert!(table.rows().is_empty());
    }
}
