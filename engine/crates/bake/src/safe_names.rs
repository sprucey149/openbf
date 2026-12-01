//! Names read out of an LVL become output file names (`models/{name}.glb`,
//! `textures/{name}.ktx2`, `soldiers/{geometry}.combos.ron`, ...). A mod's
//! LVL can carry any bytes there, so every LVL the bake reads passes through
//! [`read_lvl`] (or [`scrub`] for bytes already in memory): a content chunk
//! whose name is not one plain file name (`extensions::mods::is_safe_rel_token`)
//! is dropped before any baker sees it, with one log line. The stock games'
//! names are all plain, so their bytes come back untouched.

use std::borrow::Cow;
use std::path::Path;

use mungefs::Chunk;

/// [`std::fs::read`] for an LVL, with its unsafely named content dropped.
pub fn read_lvl(path: impl AsRef<Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    let bytes = std::fs::read(path)?;
    Ok(scrub_owned(bytes, &path.display().to_string()))
}

/// [`scrub`] for owned bytes: the same buffer back when nothing is dropped.
pub fn scrub_owned(bytes: Vec<u8>, label: &str) -> Vec<u8> {
    match scrub(&bytes, label) {
        Cow::Borrowed(_) => bytes,
        Cow::Owned(kept) => kept,
    }
}

/// The LVL `buf` (a whole `ucfb` file) without the content chunks whose
/// names would leave the folder they are written into. Content is found
/// wherever any baker looks for it: top-level chunks, the children of a
/// `lvl_`, the children of every non-`wrld` chunk inside it (hashed
/// sub-level or not), and a `lvl_` nested in a sub-level. Anything that
/// is not a well-formed `ucfb` file comes back as it is: no baker reads a
/// name out of it either.
pub fn scrub<'a>(buf: &'a [u8], label: &str) -> Cow<'a, [u8]> {
    let Ok(inner) = mungefs::open(buf) else {
        return Cow::Borrowed(buf);
    };
    let mut dropped = Vec::new();
    let top = level(inner, Depth::Top, &mut dropped);
    if dropped.is_empty() {
        return Cow::Borrowed(buf);
    }
    for (tag, name) in &dropped {
        eprintln!(
            "{label}: skipping {} {name:?}: not a plain file name",
            String::from_utf8_lossy(tag)
        );
    }
    let mut out = Vec::with_capacity(buf.len());
    out.extend_from_slice(b"ucfb");
    out.extend_from_slice(&(top.len() as u32).to_le_bytes());
    out.extend_from_slice(&top);
    // Whatever followed the `ucfb` payload stays where it was.
    out.extend_from_slice(&buf[8 + inner.len()..]);
    Cow::Owned(out)
}

#[derive(Clone, Copy)]
enum Depth {
    /// The `ucfb` payload: `lvl_` wrappers and content.
    Top,
    /// A `lvl_`'s children: content, or a hashed sub-level.
    Wrapper,
    /// A hashed sub-level's children: content.
    Sublevel,
}

/// The chunks of `buf` at `depth`, re-serialised without the unsafely named
/// content (recorded in `dropped`). A truncated tail ends the list where
/// `mungefs::chunks` ends it.
fn level(buf: &[u8], depth: Depth, dropped: &mut Vec<([u8; 4], String)>) -> Vec<u8> {
    let mut out = Vec::with_capacity(buf.len());
    for chunk in mungefs::chunks(buf) {
        let Ok(chunk) = chunk else { break };
        let payload: Cow<'_, [u8]> = match depth {
            Depth::Top if &chunk.tag == b"lvl_" => {
                Cow::Owned(level(chunk.payload, Depth::Wrapper, dropped))
            }
            Depth::Wrapper if !mungefs::CONTENT_TAGS.contains(&&chunk.tag) => {
                Cow::Owned(level(chunk.payload, Depth::Sublevel, dropped))
            }
            // The map bake (`map::content::bake_content`) and the side class
            // pull read every non-`wrld` child of a `lvl_` as a container and
            // bake its children as content, whatever the child's own tag. A
            // content chunk there is kept only when its own names and its
            // children's names are all plain.
            Depth::Wrapper if &chunk.tag != b"wrld" => {
                let bad = unsafe_name(&chunk).or_else(|| {
                    chunk
                        .children()
                        .map_while(Result::ok)
                        .find_map(|c| unsafe_name(&c))
                });
                if let Some(name) = bad {
                    dropped.push((chunk.tag, name));
                    continue;
                }
                Cow::Borrowed(chunk.payload)
            }
            // A `lvl_` inside a sub-level: a mod world load that is not the
            // primary hoists a sub-level's children to the top, where this
            // one is walked as a wrapper again.
            Depth::Sublevel if &chunk.tag == b"lvl_" => {
                Cow::Owned(level(chunk.payload, Depth::Wrapper, dropped))
            }
            _ => {
                if let Some(name) = unsafe_name(&chunk) {
                    dropped.push((chunk.tag, name));
                    continue;
                }
                Cow::Borrowed(chunk.payload)
            }
        };
        out.extend_from_slice(&chunk.tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    out
}

/// The first name of one content chunk that a baker could make a file of and
/// that is not a plain file name. An empty name names no folder outside the
/// output and is left to the bakers, as it always was.
fn unsafe_name(chunk: &Chunk<'_>) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    match &chunk.tag {
        // Class name and the geometry (`soldiers/{geometry}.*`) it draws.
        b"entc" | b"wpnc" | b"ordc" | b"expc" => {
            if let Ok(class) = mungefs::entity::EntityClass::parse(chunk) {
                names.extend(class.geometry_name().map(str::to_owned));
                names.push(class.name);
            }
        }
        // The skeleton's name is INFO's first string; NAME holds its bones.
        b"skel" => {
            if let Some(info) = chunk.child(b"INFO") {
                names.extend(info.as_str().map(str::to_owned));
            }
        }
        // The geometry and the models (and cloths) its LODs draw.
        b"gmod" => {
            if let Ok(g) = mungefs::entity::GeomModel::parse(chunk) {
                names.push(g.name);
                names.extend(g.lods.into_iter().map(|l| l.model));
                names.extend(g.cloths);
            }
        }
        _ => {
            names.extend(chunk.child_string(b"NAME"));
            if &chunk.tag == b"shdw" {
                names.extend(chunk.child_string(b"BNAM"));
            }
            // A font's page sheets are textures of their own.
            if &chunk.tag == b"font" {
                if let Some(ftex) = chunk.child(b"FTEX") {
                    names.extend(
                        ftex.children_tagged(b"tex_")
                            .filter_map(|t| t.child_string(b"NAME")),
                    );
                }
            }
        }
    }
    names
        .into_iter()
        .find(|n| !n.is_empty() && !extensions::mods::is_safe_rel_token(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = tag.to_vec();
        v.extend((payload.len() as u32).to_le_bytes());
        v.extend(payload);
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    fn named(tag: &[u8; 4], name: &str) -> Vec<u8> {
        let mut z = name.as_bytes().to_vec();
        z.push(0);
        let mut body = chunk(b"NAME", &z);
        body.extend(chunk(b"INFO", &[1, 2, 3, 4]));
        chunk(tag, &body)
    }

    #[test]
    fn plain_names_come_back_untouched() {
        let mut lvl_body = named(b"modl", "rep_inf_trooper");
        lvl_body.extend(chunk(
            b"\x12\x34\x56\x78",
            &named(b"tex_", "rep_inf_trooper_dtl"),
        ));
        let mut body = named(b"tex_", "tat1_sand");
        body.extend(chunk(b"lvl_", &lvl_body));
        let file = chunk(b"ucfb", &body);
        assert!(matches!(scrub(&file, "t"), Cow::Borrowed(_)));
    }

    #[test]
    fn unsafe_names_are_dropped_at_every_content_depth() {
        let mut sub = named(b"tex_", "a/b");
        sub.extend(named(b"tex_", "kept_sub"));
        let mut lvl_body = named(b"modl", "..\\x");
        lvl_body.extend(chunk(b"\x12\x34\x56\x78", &sub));
        let mut body = named(b"modl", "../x");
        body.extend(named(b"modl", "kept_top"));
        body.extend(chunk(b"lvl_", &lvl_body));
        let file = chunk(b"ucfb", &body);
        let kept = scrub(&file, "t");
        let inner = mungefs::open(&kept).unwrap();
        let names: Vec<String> = mungefs::content_chunks(inner)
            .unwrap()
            .iter()
            .filter_map(|c| c.child_string(b"NAME"))
            .collect();
        assert_eq!(names, ["kept_top", "kept_sub"]);
    }

    /// Names the map bake reads as content (children of every non-`wrld`
    /// child of `lvl_`, and a `lvl_` a non-primary world load hoists out of
    /// a sub-level) are checked too.
    #[test]
    fn unsafe_names_nested_where_the_map_bake_reads_them_are_dropped() {
        // lvl_ > tex_ (no NAME) > modl "../x"
        let hidden = chunk(b"tex_", &named(b"modl", "../x"));
        // lvl_ > modl "a" > modl "a/b"
        let mut outer = Vec::new();
        let mut z = b"a".to_vec();
        z.push(0);
        outer.extend(chunk(b"NAME", &z));
        outer.extend(named(b"modl", "a/b"));
        let shadowed = chunk(b"modl", &outer);
        // lvl_ > H > lvl_ > H2 > modl "../y"
        let deep = chunk(
            b"lvl_",
            &chunk(b"\x9a\xbc\xde\xf0", &named(b"modl", "../y")),
        );
        let mut sub = deep;
        sub.extend(named(b"modl", "kept_sub"));
        let mut lvl_body = hidden;
        lvl_body.extend(shadowed);
        lvl_body.extend(chunk(b"\x12\x34\x56\x78", &sub));
        lvl_body.extend(named(b"tex_", "kept_tex"));
        let file = chunk(b"ucfb", &chunk(b"lvl_", &lvl_body));
        let kept = scrub(&file, "t");
        assert!(matches!(kept, Cow::Owned(_)));
        let mut names = Vec::new();
        fn walk(buf: &[u8], out: &mut Vec<String>) {
            for c in mungefs::chunks(buf).flatten() {
                out.extend(c.child_string(b"NAME"));
                if !matches!(&c.tag, b"NAME" | b"INFO") {
                    walk(c.payload, out);
                }
            }
        }
        walk(mungefs::open(&kept).unwrap(), &mut names);
        assert_eq!(names, ["kept_sub", "kept_tex"]);
    }

    /// `chunk` again with its NAME replaced by `name`.
    fn renamed(c: &Chunk<'_>, name: &str) -> Vec<u8> {
        let mut body = Vec::new();
        for child in c.children().flatten() {
            if &child.tag == b"NAME" {
                let mut z = name.as_bytes().to_vec();
                z.push(0);
                body.extend(chunk(b"NAME", &z));
            } else {
                body.extend(chunk(&child.tag, child.payload));
            }
        }
        chunk(&c.tag, &body)
    }

    fn stock(rel: &str) -> Option<Vec<u8>> {
        let p = format!(
            "{}/../../../extracted/bf2/lvl/DATA/_LVL_PS2/{rel}",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&p).ok();
        if bytes.is_none() {
            eprintln!("SKIP: extracted {rel} not present");
        }
        bytes
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openbf-safe-names-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Every file below `dir`, relative to it, `/`-separated.
    fn files(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p
                        .strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push(rel);
                }
            }
        }
        out.sort();
        out
    }

    /// A mod's load screen LVL whose textures are named `../x` and `a/b`
    /// writes only its plainly named texture, and only below the output.
    #[test]
    fn a_mod_texture_named_out_of_the_folder_is_not_written() {
        let Some(bytes) = stock("LOAD/TAT2.LVL") else {
            return;
        };
        let inner = mungefs::open(&bytes).unwrap();
        let texes: Vec<_> = mungefs::content_chunks(inner)
            .unwrap()
            .into_iter()
            .filter(|c| &c.tag == b"tex_")
            .collect();
        assert!(texes.len() >= 3);
        let mut body = renamed(&texes[0], "../x");
        body.extend(renamed(&texes[1], "a/b"));
        body.extend(renamed(&texes[2], "plain_load_1"));
        let root = temp("load");
        let lvl = root.join("mod/LOAD.LVL");
        std::fs::create_dir_all(lvl.parent().unwrap()).unwrap();
        std::fs::write(&lvl, chunk(b"ucfb", &body)).unwrap();
        crate::gameplay::exempt_addon(&lvl);
        let out = root.join("out/map");
        let ls = crate::loadscreen::bake_loadscreen(lvl.to_str().unwrap(), out.to_str().unwrap())
            .unwrap();
        assert_eq!(ls.sequence, ["plain_load_1"]);
        assert_eq!(
            files(&root.join("out")),
            ["map/load/load.ron", "map/load/plain_load_1.ktx2"]
        );
        assert_eq!(files(&root.join("mod")), ["LOAD.LVL"]);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A mod's SIDE LVL whose models are named `../x` and `a/b`: a map that
    /// wants them by those names gets neither, and nothing is written
    /// outside its output; the same model under a plain name is written.
    #[test]
    fn a_mod_model_named_out_of_the_folder_is_not_written() {
        let Some(bytes) = stock("SIDE/REP.LVL") else {
            return;
        };
        let inner = mungefs::open(&bytes).unwrap();
        let content = mungefs::content_chunks(inner).unwrap();
        let modl = content
            .iter()
            .find(|c| &c.tag == b"modl" && mungefs::model::Model::parse(c).is_ok())
            .unwrap();
        let mut body = renamed(modl, "../x");
        body.extend(renamed(modl, "a/b"));
        body.extend(renamed(modl, "plain_x"));
        let root = temp("modl");
        let side = root.join("mod/_LVL_PS2/SIDE/MOD.LVL");
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, chunk(b"ucfb", &body)).unwrap();
        let map = root.join("mod/_LVL_PS2/MOD/MOD1.LVL");
        std::fs::create_dir_all(map.parent().unwrap()).unwrap();
        std::fs::write(&map, chunk(b"ucfb", &[])).unwrap();
        crate::gameplay::exempt_addon(&map);
        let out = root.join("out/map");
        std::fs::create_dir_all(out.join("models")).unwrap();
        let wanted: Vec<String> = ["../x", "a/b", "plain_x"].map(String::from).to_vec();
        let found = crate::map::pull_side_models(
            map.to_str().unwrap(),
            &wanted,
            &out,
            &mut Vec::new(),
            &mut crate::alpha::AlphaUsage::default(),
        )
        .unwrap();
        assert_eq!(found, ["plain_x"]);
        let written = files(&root.join("out"));
        assert!(
            written.contains(&"map/models/plain_x.glb".to_owned()),
            "{written:?}"
        );
        assert!(
            written
                .iter()
                .all(|f| f.starts_with("map/") && !f.contains("/a/") && !f.ends_with("/x.glb")),
            "{written:?}"
        );
        assert_eq!(
            files(&root.join("mod")),
            ["_LVL_PS2/MOD/MOD1.LVL", "_LVL_PS2/SIDE/MOD.LVL"]
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The stock games' names are all plain: every LVL below the folders in
    /// `OPENBF_SAFE_NAMES_SCAN` (`:`-separated; default the extracted discs)
    /// comes back untouched, so the stock bake reads the bytes it always did.
    #[test]
    #[ignore = "reads every stock LVL"]
    fn every_stock_lvl_comes_back_untouched() {
        let roots = std::env::var("OPENBF_SAFE_NAMES_SCAN")
            .unwrap_or_else(|_| format!("{}/../../../extracted", env!("CARGO_MANIFEST_DIR")));
        let (mut seen, mut changed) = (0usize, Vec::new());
        for root in roots.split(':') {
            let mut stack = vec![std::path::PathBuf::from(root)];
            while let Some(d) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&d) else {
                    continue;
                };
                for e in entries.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lvl")) {
                        let bytes = std::fs::read(&p).unwrap();
                        seen += 1;
                        if matches!(scrub(&bytes, &p.display().to_string()), Cow::Owned(_)) {
                            changed.push(p.display().to_string());
                        }
                    }
                }
            }
        }
        eprintln!("{seen} stock LVLs scanned");
        assert!(seen > 0);
        assert!(changed.is_empty(), "{changed:?}");
    }
}
