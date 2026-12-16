//! The planet screen's text from the game's tables: each body's description
//! (`ifs.freeform.planetdesc.<id>`, BF2's table, active mods first). The
//! table is read once per bake folder and mod set, not on every refresh.

use game::event_feed::Texts;
use manifest::galactic::BodyKind;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

type Cached = (PathBuf, BTreeSet<String>, Arc<Texts>);

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// BF2's table (with the active mods' over it) for `assets_dir`, loaded the
/// first time and again only when the folder or the mods change.
pub(super) fn texts(assets_dir: &Path, mods: &BTreeSet<String>) -> Arc<Texts> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((dir, ids, texts)) = cache.as_ref() {
        if dir == assets_dir && ids == mods {
            return texts.clone();
        }
    }
    let texts = Arc::new(Texts::load(assets_dir, "bf2"));
    *cache = Some((assets_dir.to_path_buf(), mods.clone(), texts.clone()));
    texts
}

/// A body's description, or empty (Bespin, Rhen Var, junctions, a mod body
/// with no text of its own).
pub(super) fn description(texts: &Texts, body_id: &str) -> String {
    ui::shell_ps2::galactic::planet_description(body_id, &|key| {
        texts.bf2_text(key).map(str::to_owned)
    })
}

/// The body kind's label in the UI snapshot.
pub(super) fn kind_label(kind: BodyKind) -> &'static str {
    match kind {
        BodyKind::Planet => "Planet",
        BodyKind::Station => "Station",
        BodyKind::Star => "Star",
    }
}
