//! Put texture packs into the built game, and take them out again.
//!
//! The built archive is the record. A game built with packs also carries the
//! stock original of every entry a pack replaced, under `visual_stock/`, and
//! `visual_stock/applied.json` (archive name -> payload SHA256). HD pack
//! textures go in as BC7 copies kept in `visual_hd_cache`;
//! `visual_stock/encoder.txt` names the encoder that made them. Pack look
//! data (look.rs) goes in as `visual_stock/look.ron` and
//! `visual_stock/grade.cube`. So the stock game can always be rebuilt from
//! the archive without baking again: applying packs unpacks the archive,
//! puts the stock originals back, matches the enabled packs and writes the
//! archive again. A game built without packs
//! carries none of this and is byte-identical to a build without this code.

use super::{
    discover, discover_lenient, presentation_models, resolve, summary, DirStock, Mapping, Report,
    Status, StockSource,
};
use crate::config::LauncherConfig;
use crate::paths::LauncherPaths;
use crate::pipeline::{self, ActiveChildren, ExecCtx, ProgressSink};
use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Archive folder holding the stock originals of replaced entries.
pub const STOCK_DIR: &str = "visual_stock";
/// Archive entry listing what packs replaced: archive name -> payload SHA256.
pub const APPLIED: &str = "visual_stock/applied.json";
/// Steps [`run_apply`] reports.
pub const APPLY_STEPS: u8 = 4;

/// The folder players drop packs into.
pub fn packs_dir(paths: &LauncherPaths) -> PathBuf {
    paths.data_dir.join("visual_packs")
}

/// Where the last match report goes.
pub fn report_path(paths: &LauncherPaths) -> PathBuf {
    paths.logs_dir.join("visual_packs.json")
}

fn write_report(paths: &LauncherPaths, report: &Report) {
    let path = report_path(paths);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(report) {
        let _ = std::fs::write(path, text);
    }
}

/// The enabled packs in the player's folder.
fn discover_enabled(
    paths: &LauncherPaths,
    disabled: &BTreeSet<String>,
) -> Result<(Vec<super::Pack>, Report)> {
    discover(&packs_dir(paths), false, &|name| disabled.contains(name))
}

/// What a resolved report installs: archive name -> payload SHA256.
pub fn planned(report: &Report) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = report
        .targets
        .iter()
        .filter(|t| t.status == Status::Installed)
        .map(|t| {
            (
                format!("assets_baked/{}", t.path),
                t.replacement_sha256.clone(),
            )
        })
        .collect();
    if let Some(look) = &report.look {
        out.insert(extensions::look::LOOK_ENTRY.to_owned(), look.sha256.clone());
    }
    out
}

/// What the built archive says packs replaced (empty for a stock build).
pub fn applied(archive: &pak::Archive) -> Result<BTreeMap<String, String>> {
    if !archive.names().any(|n| n == APPLIED) {
        return Ok(BTreeMap::new());
    }
    let raw = archive.read_entry(APPLIED)?;
    serde_json::from_slice(&raw).context("reading the texture pack record in the game archive")
}

/// The stock game as the built archive holds it: stock originals from
/// `visual_stock/` first, pack companions hidden.
pub struct PakStock {
    archive: pak::Archive,
    names: BTreeSet<String>,
}

impl PakStock {
    pub fn new(archive: pak::Archive) -> Self {
        let names = archive.names().map(str::to_owned).collect();
        Self { archive, names }
    }

    pub fn archive(&self) -> &pak::Archive {
        &self.archive
    }

    fn entry(&self, name: &str) -> Option<String> {
        if presentation_models().contains_key(name) {
            return None;
        }
        [
            format!("{STOCK_DIR}/assets_baked/{name}"),
            format!("assets_baked/{name}"),
        ]
        .into_iter()
        .find(|n| self.names.contains(n))
    }
}

impl StockSource for PakStock {
    fn digest(&self, name: &str) -> Result<Option<String>> {
        self.entry(name)
            .map(|e| Ok(super::digest_bytes(&self.archive.read_entry(&e)?)))
            .transpose()
    }
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        let entry = self
            .entry(name)
            .ok_or_else(|| anyhow!("{name}: not in the game archive"))?;
        Ok(self.archive.read_entry(&entry)?)
    }
}

fn safe_entry(name: &str) -> bool {
    !name.contains(['\\', ':', '\0'])
        && name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// Unpack the stock game from `stock` into `dest/<top>/...`. Returns the
/// top-level folders written (the archive's mounts).
pub fn extract_stock(stock: &PakStock, dest: &Path, cancel: &AtomicBool) -> Result<Vec<String>> {
    let models = presentation_models();
    let mut tops = BTreeSet::new();
    for (i, name) in stock.names.iter().enumerate() {
        if i % 256 == 0 && cancel.load(std::sync::atomic::Ordering::SeqCst) {
            bail!("cancelled");
        }
        if name.starts_with(&format!("{STOCK_DIR}/")) {
            continue;
        }
        if name
            .strip_prefix("assets_baked/")
            .is_some_and(|rest| models.contains_key(rest))
        {
            continue;
        }
        if !safe_entry(name) || !name.contains('/') {
            bail!("unsafe archive entry {name:?}");
        }
        let original = format!("{STOCK_DIR}/{name}");
        let from = if stock.names.contains(&original) {
            &original
        } else {
            name
        };
        let bytes = stock.archive.read_entry(from)?;
        let path = dest.join(name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, bytes).with_context(|| path.display().to_string())?;
        tops.insert(name.split('/').next().unwrap().to_owned());
    }
    Ok(tops.into_iter().collect())
}

/// Extra `--write-pack` inputs for a build with packs.
#[derive(Debug, Default)]
pub struct PackExtras {
    pub replacements: Option<PathBuf>,
    pub mounts: Vec<(String, PathBuf)>,
}

/// Stage the stock originals and the replacement list for `mapping`, which
/// was resolved against the stock bake in `baked`. Nothing for no packs.
/// A replacement texture larger than its stock original is stored as BC7
/// (see hd.rs), its copy kept in `cache`; `log` reports that work.
pub fn stage(
    mapping: &Mapping,
    report: &Report,
    baked: &Path,
    temp: &Path,
    cache: &Path,
    log: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<PackExtras> {
    if mapping.is_empty() && report.look.is_none() {
        prune(cache, &BTreeSet::new());
        return Ok(PackExtras::default());
    }
    let models = presentation_models();
    let stock_root = temp.join(STOCK_DIR);
    let _ = std::fs::remove_dir_all(&stock_root);
    for (name, _) in mapping {
        let rel = name
            .strip_prefix("assets_baked/")
            .ok_or_else(|| anyhow!("unexpected replacement {name}"))?;
        if models.contains_key(rel) {
            continue; // an added companion: the stock model stays as it is
        }
        let from = baked.join(rel);
        let to = stock_root.join("assets_baked").join(rel);
        std::fs::create_dir_all(to.parent().unwrap())?;
        if std::fs::hard_link(&from, &to).is_err() {
            std::fs::copy(&from, &to).with_context(|| from.display().to_string())?;
        }
    }
    std::fs::create_dir_all(&stock_root)?;
    let hashes = planned(report);
    std::fs::write(
        stock_root.join("applied.json"),
        serde_json::to_vec_pretty(&hashes)?,
    )?;
    std::fs::write(stock_root.join("encoder.txt"), super::hd::ENCODER)?;
    if let Some(look) = &report.look {
        super::look::stage(look, &stock_root)?;
    }
    let mapping = compress_hd(mapping, &hashes, &stock_root, cache, log, cancel)?;
    let list = temp.join("visual_replacements.json");
    std::fs::write(&list, serde_json::to_vec(&mapping)?)?;
    Ok(PackExtras {
        replacements: Some(list),
        mounts: vec![(STOCK_DIR.to_owned(), stock_root)],
    })
}

/// Player cache of BC7 copies of HD pack textures, so Apply packs and setup
/// encode each pack file only once.
pub fn hd_cache_dir(paths: &LauncherPaths) -> PathBuf {
    paths.data_dir.join("visual_hd_cache")
}

/// Archive entry naming the BC7 encoder that built the game's pack textures.
/// A game with packs but an older (or no) encoder name is rebuilt on apply.
pub const ENCODER_ENTRY: &str = "visual_stock/encoder.txt";

/// Cache entries unused this long are removed when packs are staged.
const CACHE_KEEP: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// The encoder name the built archive records (None for a stock build or a
/// game built before BC7).
pub fn encoder(archive: &pak::Archive) -> Option<String> {
    if !archive.names().any(|n| n == ENCODER_ENTRY) {
        return None;
    }
    let raw = archive.read_entry(ENCODER_ENTRY).ok()?;
    Some(String::from_utf8_lossy(&raw).trim().to_owned())
}

/// Whether the built game already holds exactly `want`, made by this encoder.
pub fn up_to_date(
    want: &BTreeMap<String, String>,
    current: &BTreeMap<String, String>,
    encoder_now: Option<&str>,
) -> bool {
    want == current && (want.is_empty() || encoder_now == Some(super::hd::ENCODER))
}

/// Reading a KTX2 header: the first 80 bytes.
fn ktx2_head(path: &Path) -> Result<Vec<u8>> {
    read_prefix(path, 80)
}

/// Up to the first `n` bytes of `path`.
fn read_prefix(path: &Path, n: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .with_context(|| path.display().to_string())?
        .take(n)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// A cached BC7 copy that is whole: a BC7 header, and a level index whose
/// sizes match the dimensions and end exactly at the end of the file, as
/// write_ktx2 lays it out. A cut or partly written copy is a miss.
fn cached(path: &Path) -> bool {
    let Ok(size) = std::fs::metadata(path).map(|m| m.len()) else {
        return false;
    };
    let Ok(head) = ktx2_head(path) else {
        return false;
    };
    if head.len() != 80
        || head[..12] != super::formats::KTX_MAGIC[..]
        || head[12..16] != super::hd::VK_BC7_SRGB.to_le_bytes()
    {
        return false;
    }
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let (w, h, levels) = (word(&head, 20), word(&head, 24), word(&head, 40));
    if w == 0 || h == 0 || levels == 0 || levels > 32 {
        return false;
    }
    let Ok(index) = read_prefix(path, 80 + 24 * levels as u64) else {
        return false;
    };
    if index.len() != 80 + 24 * levels as usize {
        return false;
    }
    let long = |at: usize| u64::from_le_bytes(index[at..at + 8].try_into().unwrap());
    let mut end = 0u64;
    for level in 0..levels {
        let at = 80 + level as usize * 24;
        let (off, len) = (long(at), long(at + 8));
        let want = super::hd::level_bytes((w >> level).max(1), (h >> level).max(1));
        if len != want || long(at + 16) != want || off.checked_add(len).is_none_or(|e| e > size) {
            return false;
        }
        end = end.max(off + len);
    }
    end == size
}

/// Write `data` to `path` and flush it to disk, so a rename after it never
/// leaves a cut file behind a power loss.
fn write_synced(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Mark `path` as used now, so pruning keeps it.
fn touch(path: &Path) {
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Remove cache files not in `used` and untouched for [`CACHE_KEEP`], and
/// any half-written ones.
fn prune(cache: &Path, used: &BTreeSet<PathBuf>) {
    let Ok(dir) = std::fs::read_dir(cache) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in dir.flatten() {
        let path = entry.path();
        if used.contains(&path) {
            continue;
        }
        let partial = path.extension().is_some_and(|e| e == "part");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).unwrap_or_default() > CACHE_KEEP);
        if partial || old {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// `mapping` with every HD replacement texture (larger than the staged
/// stock original) pointed at its BC7 copy in `cache`, keyed by the pack
/// file's SHA256 and the encoder. Each pack file is encoded once, ever,
/// however many targets it has.
fn compress_hd(
    mapping: &Mapping,
    hashes: &BTreeMap<String, String>,
    stock_root: &Path,
    cache: &Path,
    log: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<Mapping> {
    let mut todo: Vec<(usize, String)> = Vec::new();
    for (i, (name, source)) in mapping.iter().enumerate() {
        let stock = stock_root.join(name);
        if !name.ends_with(".ktx2") || !stock.is_file() {
            continue;
        }
        if super::hd::wants_bc7(&ktx2_head(&stock)?, &ktx2_head(source)?) {
            let sha = hashes
                .get(name)
                .ok_or_else(|| anyhow!("{name}: no pack hash"))?;
            todo.push((i, sha.clone()));
        }
    }
    let mut mapping = mapping.clone();
    if todo.is_empty() {
        prune(cache, &BTreeSet::new());
        return Ok(mapping);
    }
    std::fs::create_dir_all(cache).with_context(|| cache.display().to_string())?;
    let key = |sha: &str| {
        let id = super::digest_bytes(format!("{}\n{sha}", super::hd::ENCODER).as_bytes());
        cache.join(format!("{id}.ktx2"))
    };
    let unique: BTreeMap<&str, PathBuf> = todo.iter().map(|(_, s)| (s.as_str(), key(s))).collect();
    let total = unique.len();
    let fresh = unique.values().filter(|p| !cached(p)).count();
    log(&format!(
        "HD pack textures stored as BC7 (a quarter of the video memory): {total}, {} from the cache, {fresh} to compress.",
        total - fresh
    ));
    let started = std::time::Instant::now();
    let mut last = started;
    let mut encoded = 0;
    for (sha, path) in &unique {
        if cached(path) {
            touch(path);
            continue;
        }
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            bail!("cancelled");
        }
        let (_, source) = &mapping[todo.iter().find(|(_, s)| s == sha).unwrap().0];
        let raw = std::fs::read(source).with_context(|| source.display().to_string())?;
        if super::digest_bytes(&raw) != *sha {
            bail!("{} changed while packs were applied", source.display());
        }
        let bc7 = super::hd::encode_ktx2(&raw)
            .with_context(|| format!("compressing {}", source.display()))?;
        let part = path.with_extension("part");
        write_synced(&part, &bc7).with_context(|| part.display().to_string())?;
        std::fs::rename(&part, path).with_context(|| path.display().to_string())?;
        encoded += 1;
        let now = std::time::Instant::now();
        if encoded == fresh || now.duration_since(last).as_secs_f64() >= 2.0 {
            last = now;
            log(&format!(
                "  BC7: {encoded} of {fresh} done, {:.1} s",
                now.duration_since(started).as_secs_f64()
            ));
        }
    }
    for (i, sha) in &todo {
        mapping[*i].1 = unique[sha.as_str()].clone();
    }
    prune(cache, &unique.into_values().collect());
    Ok(mapping)
}

/// For setup: match the enabled packs against the fresh stock bake and stage
/// them. A pack problem never fails setup: the game is built without packs
/// and the problem is logged.
/// `lookup` names another packs folder (or one pack) instead of
/// `openbf_data/visual_packs`; it must exist.
pub fn for_setup(
    paths: &LauncherPaths,
    config: &LauncherConfig,
    lookup: Option<&Path>,
    baked: &Path,
    temp: &Path,
    log: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> PackExtras {
    let result = (|| {
        let disabled = &config.disabled_visual_packs;
        let (packs, mut report) = match lookup {
            Some(dir) => discover(dir, true, &|name| disabled.contains(name))?,
            None => discover_enabled(paths, disabled)?,
        };
        if packs.is_empty() && report.disabled.is_empty() && report.ignored.is_empty() {
            prune(&hd_cache_dir(paths), &BTreeSet::new());
            return Ok(PackExtras::default());
        }
        let mapping = resolve(&packs, &mut report, &DirStock(baked.to_path_buf()), true);
        write_report(paths, &report);
        let mapping = mapping?;
        for line in summary(&report) {
            log(&line);
        }
        stage(
            &mapping,
            &report,
            baked,
            temp,
            &hd_cache_dir(paths),
            log,
            cancel,
        )
    })();
    result.unwrap_or_else(|e| {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            log("Texture packs: cancelled.");
        } else {
            log(&format!(
                "Texture packs were not applied: {e:#}. The game is built without them; fix or remove the pack, then use Apply packs."
            ));
        }
        let _ = std::fs::remove_dir_all(temp.join(STOCK_DIR));
        PackExtras::default()
    })
}

/// Apply the enabled packs to the built game, rewriting only the archive (no
/// bake). Does nothing when the game already holds exactly these packs.
pub fn run_apply(
    paths: &LauncherPaths,
    config: &LauncherConfig,
    cancel: Arc<AtomicBool>,
    children: ActiveChildren,
    sink: Arc<dyn ProgressSink>,
) -> Result<()> {
    let ctx = ExecCtx::for_job(cancel, children, sink, APPLY_STEPS);
    ctx.step(1, "checking texture packs");
    let base_game = paths
        .base_game_bin()
        .ok_or_else(|| anyhow!("game program not found; reinstall OpenBF"))?;
    let archive = pak::find_archive(&paths.game_out)
        .ok_or_else(|| anyhow!("the game is not built yet; run Setup first"))?;
    let stock = PakStock::new(archive);
    let (packs, mut report) = discover_enabled(paths, &config.disabled_visual_packs)?;
    let checked = resolve(&packs, &mut report, &stock, true);
    write_report(paths, &report);
    checked?;
    for line in summary(&report) {
        ctx.log(&line);
    }
    let want = planned(&report);
    let current = applied(stock.archive())?;
    if up_to_date(&want, &current, encoder(stock.archive()).as_deref()) {
        ctx.log("The game already has exactly these texture packs; nothing to rebuild.");
        return Ok(());
    }

    ctx.step(2, "unpacking the built game");
    let temp = pipeline::TempWorkspace::create(&paths.data_dir)?;
    let unpacked = temp.dir.join("game");
    let tops = extract_stock(&stock, &unpacked, &ctx.cancel)?;
    drop(stock);
    ctx.check_cancelled()?;

    ctx.step(3, "matching texture packs");
    let baked = unpacked.join("assets_baked");
    let mut report = Report {
        lookup: report.lookup,
        disabled: report.disabled,
        ignored: report.ignored,
        packs: report.packs,
        ..Report::default()
    };
    let mapping = resolve(&packs, &mut report, &DirStock(baked.clone()), true);
    write_report(paths, &report);
    let mapping = mapping?;

    ctx.step(4, "packing game archive");
    let log = |line: &str| ctx.log(line);
    let cache = hd_cache_dir(paths);
    let extras = stage(
        &mapping,
        &report,
        &baked,
        &temp.dir,
        &cache,
        &log,
        &ctx.cancel,
    )?;
    let mut mounts: Vec<(String, PathBuf)> =
        tops.iter().map(|t| (t.clone(), unpacked.join(t))).collect();
    mounts.extend(extras.mounts);
    keep_build_stamp(&paths.game_out, || {
        pipeline::pack_split_game(
            &ctx,
            &base_game,
            &paths.game_out,
            &mounts,
            extras.replacements.as_deref(),
            &temp.dir,
        )
    })?;
    drop(temp);
    ctx.log(&format!(
        "Texture packs applied: {} files replaced, {} pack(s) switched on.",
        report.counts.installed, report.counts.packs
    ));
    Ok(())
}

/// Setup's record of what built the game, beside it.
pub const BUILD_STAMP: &str = crate::build_stamp::STAMP_FILE;

/// Run `repack` and then put the build stamp back as it was. Applying packs
/// re-packs the same bake with the same tools, so the stamp stays true, but
/// the game writer may drop it while it swaps files. On an error the stamp
/// is not restored: a half-written game must read as needing a rebuild.
pub fn keep_build_stamp(game_out: &Path, repack: impl FnOnce() -> Result<()>) -> Result<()> {
    let path = game_out.with_file_name(BUILD_STAMP);
    let saved = match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).context("reading the build stamp"),
    };
    repack()?;
    if let Some(bytes) = saved {
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::rename(&tmp, &path))
            .context("restoring the build stamp")?;
    }
    Ok(())
}

/// One pack in the launcher's list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackRow {
    pub name: String,
    pub enabled: bool,
    pub installed: usize,
    pub missing: usize,
    pub mismatch: usize,
    pub duplicate: usize,
    pub invalid: usize,
    /// The pack carries look data (a grade, exposure or bloom scale).
    pub look: bool,
    pub error: Option<String>,
}

/// What the launcher shows about the player's packs.
#[derive(Clone, Debug, Default)]
pub struct Survey {
    pub rows: Vec<PackRow>,
    pub ignored: usize,
    /// A problem that stops every pack (an unreadable folder or archive).
    pub error: Option<String>,
    pub game_built: bool,
    /// Files packs replaced in the built game now.
    pub applied_files: usize,
    /// The built game differs from what applying would produce.
    pub needs_apply: bool,
    /// Some pack has an error or conflict, so applying would stop.
    pub blocked: bool,
}

/// Survey the player's packs against the built game without changing anything.
pub fn survey(paths: &LauncherPaths, disabled: &BTreeSet<String>) -> Survey {
    let mut out = Survey::default();
    // Lenient: one bad pack.json must not hide the other packs or its own toggle.
    let found = discover_lenient(&packs_dir(paths), false, &|name| disabled.contains(name));
    let (packs, mut report) = match found {
        Ok(found) => found,
        Err(e) => {
            out.error = Some(format!("{e:#}"));
            out.blocked = true;
            return out;
        }
    };
    out.ignored = report.ignored.len();
    let archive = pak::find_archive(&paths.game_out);
    out.game_built = archive.is_some();
    let mut current = BTreeMap::new();
    let mut made_by = None;
    if let Some(archive) = archive {
        let stock = PakStock::new(archive);
        match applied(stock.archive()) {
            Ok(map) => current = map,
            Err(e) => out.error = Some(format!("{e:#}")),
        }
        made_by = encoder(stock.archive());
        if let Err(e) = resolve(&packs, &mut report, &stock, false) {
            out.error = Some(format!("{e:#}"));
        }
    }
    out.applied_files = current.len();
    for pack in &packs {
        let mut row = PackRow {
            name: pack.name.clone(),
            enabled: true,
            look: pack.look.is_some(),
            ..PackRow::default()
        };
        for t in report.targets.iter().filter(|t| t.pack == pack.name) {
            match t.status {
                Status::Installed => row.installed += 1,
                Status::Missing => row.missing += 1,
                Status::HashMismatch => row.mismatch += 1,
                Status::Duplicate => {
                    row.duplicate += 1;
                    row.error
                        .get_or_insert_with(|| t.reason.clone().unwrap_or_default());
                }
                Status::Invalid => {
                    row.invalid += 1;
                    row.error
                        .get_or_insert_with(|| t.reason.clone().unwrap_or_default());
                }
            }
        }
        if let Some((_, msg)) = report.errors.iter().find(|(p, _)| p == &pack.name) {
            row.error = Some(msg.clone());
        }
        out.rows.push(row);
    }
    // Packs discovery could not read: on, with their error, so they can be switched off.
    for (name, msg) in &report.errors {
        if !out.rows.iter().any(|r| &r.name == name) {
            out.rows.push(PackRow {
                name: name.clone(),
                enabled: true,
                error: Some(msg.clone()),
                ..PackRow::default()
            });
        }
    }
    for name in &report.disabled {
        out.rows.push(PackRow {
            name: name.clone(),
            enabled: false,
            ..PackRow::default()
        });
    }
    out.rows.sort_by(|a, b| a.name.cmp(&b.name));
    out.blocked = out.error.is_some() || out.rows.iter().any(|r| r.error.is_some());
    out.needs_apply = out.game_built
        && !out.blocked
        && !up_to_date(&planned(&report), &current, made_by.as_deref());
    out
}
