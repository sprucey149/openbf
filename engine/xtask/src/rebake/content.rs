//! What a folder of LVLs is, from the LVLs' own structure (the old
//! scripts/console_input.py). rebake.sh asks these before it bakes.

use launcher::pipeline::scan::ci_path;
use std::path::Path;

/// What rebake.sh prints when PC input has no console BF2 beside it.
pub const MISSING_CONSOLE_BF2: &str =
    "PC input requires a console Battlefront II disc: add a PS2 BF2 disc with \
--iso2 (or extract it under extracted/bf2/lvl). Xbox BF2 support is not available yet.";

/// What rebake.sh prints when a PC BF1 build has no PS2 BF1 data.
pub const MISSING_BF1_REFERENCE: &str =
    "This PC BF1 build needs verified BF1 PS2 gameplay input for missions, \
classes and collision. Add its disc with --iso1 or extract it under extracted/bf1/lvl.";

const MAX_LVL: u64 = 128 << 20;
const MAX_CHUNKS: usize = 65536;

/// The chunks of `data`, in order. An item is Err where one runs past the
/// end, and nothing follows it.
fn chunks(data: &[u8]) -> impl Iterator<Item = Result<([u8; 4], &[u8]), ()>> {
    let mut off = 0usize;
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed || off >= data.len() {
            return None;
        }
        let item = (|| {
            if data.len() - off < 8 {
                return Err(());
            }
            let tag: [u8; 4] = data[off..off + 4].try_into().map_err(|_| ())?;
            let size =
                u32::from_le_bytes(data[off + 4..off + 8].try_into().map_err(|_| ())?) as usize;
            let end = (off + 8).checked_add(size).ok_or(())?;
            if end > data.len() {
                return Err(());
            }
            let body = &data[off + 8..end];
            off = (end + 3) & !3;
            Ok((tag, body))
        })();
        failed = item.is_err();
        Some(item)
    })
}

/// "ps2", "pc", "xbox" or None, from an LVL's structure.
///
/// Geometry splits PS2 (`_PS2`) from the rest (`VBUF`/`VDAT`). The Xbox
/// shares that geometry, so a texture decides between the two: PC `tex_`
/// holds `FMT_` chunks, Xbox `tex_` a bare `BODY`, PS2 `tex_` a `pal_` and a
/// `BODY`. Only structural chunks count: text inside a payload is no evidence.
pub fn geometry_platform(path: &Path) -> Option<&'static str> {
    if std::fs::metadata(path).ok()?.len() > MAX_LVL {
        return None;
    }
    let blob = std::fs::read(path).ok()?;
    if blob.len() < 8
        || &blob[..4] != b"ucfb"
        || u32::from_le_bytes(blob[4..8].try_into().ok()?) as usize != blob.len() - 8
    {
        return None;
    }
    let mut pending: Vec<([u8; 4], &[u8])> = vec![(*b"ucfb", &blob[8..])];
    let mut count = 0usize;
    let (mut vertex_buffers, mut xbox_texture, mut pc_texture) = (false, false, false);
    'outer: while let Some((parent, data)) = pending.pop() {
        for item in chunks(data) {
            let (tag, body) = item.ok()?;
            count += 1;
            if count > MAX_CHUNKS {
                break 'outer;
            }
            if &parent == b"segm" && &tag == b"_PS2" {
                return Some("ps2");
            }
            if &parent == b"segm" && (&tag == b"VBUF" || &tag == b"VDAT") {
                vertex_buffers = true;
            }
            if &tag == b"tex_" && !(xbox_texture || pc_texture) {
                let inner: Vec<[u8; 4]> = chunks(body)
                    .map(|c| c.map(|(t, _)| t))
                    .collect::<Result<_, _>>()
                    .ok()?;
                let has = |t: &[u8; 4]| inner.contains(t);
                pc_texture = has(b"FMT_");
                xbox_texture = has(b"BODY") && !has(b"pal_") && !pc_texture;
            }
            if vertex_buffers && (pc_texture || xbox_texture) {
                return Some(if xbox_texture { "xbox" } else { "pc" });
            }
            if &tag == b"lvl_" && body.len() >= 8 {
                pending.push((tag, &body[8..]));
            } else if matches!(&tag, b"ucfb" | b"modl" | b"segm") {
                pending.push((tag, body));
            }
        }
    }
    vertex_buffers.then_some("pc")
}

/// True for an LVL with PS2 geometry.
pub fn is_ps2_lvl(path: &Path) -> bool {
    geometry_platform(path) == Some("ps2")
}

/// "bf1" or "bf2" when `root` holds that game's PC LVLs at its top.
pub fn pc_game(root: &Path) -> Option<&'static str> {
    if !ci_path(root, "CORE.LVL").is_file() {
        return None;
    }
    [("bf2", "INGAME.LVL"), ("bf1", "COMMON/ENG/COMMON.LVL")]
        .into_iter()
        .find(|(_, name)| geometry_platform(&ci_path(root, name)) == Some("pc"))
        .map(|(game, _)| game)
}

/// True when `root` is a PS2 BF2 data tree (CORE, INGAME and SHELL, with
/// PS2 geometry in INGAME).
pub fn is_ps2_bf2_tree(root: &Path) -> bool {
    ["CORE.LVL", "INGAME.LVL", "SHELL.LVL"]
        .iter()
        .all(|name| ci_path(root, name).is_file())
        && is_ps2_lvl(&ci_path(root, "INGAME.LVL"))
}

/// True when `root` holds BF1's PS2 COMMON.LVL, the gameplay reference a PC
/// BF1 build needs.
pub fn has_ps2_bf1_reference(root: &Path) -> bool {
    is_ps2_lvl(&ci_path(root, "COMMON/ENG/COMMON.LVL"))
}
