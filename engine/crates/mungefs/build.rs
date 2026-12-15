//! Packs the gameplay correction tables (manifest/data/gameplay/corrections-v1)
//! into one zstd frame for src/corrections.rs. Identical files are stored once.
//! The launcher and bake embed this frame instead of the plain JSON.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const LEVEL: i32 = 19;

fn main() {
    // Read the crate path at run time: a build folder shared by several
    // checkouts may reuse this script compiled in another one.
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../manifest/data/gameplay/corrections-v1");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dir.display());

    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("reading {}: {e}", dir.display()))
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .into_string()
                .expect("utf-8 name")
        })
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    assert!(
        !names.is_empty(),
        "no correction tables in {}",
        dir.display()
    );

    // Concatenate unique bodies; each name maps to a byte range.
    let mut text: Vec<u8> = Vec::new();
    let mut stored: Vec<(Vec<u8>, usize, usize)> = Vec::new();
    let mut index = String::from("pub(crate) const FILES: &[(&str, usize, usize)] = &[\n");
    for name in &names {
        let body = std::fs::read(dir.join(name)).expect("reading table");
        std::str::from_utf8(&body).unwrap_or_else(|e| panic!("{name} is not utf-8: {e}"));
        let (start, end) = match stored.iter().find(|(seen, _, _)| *seen == body) {
            Some((_, start, end)) => (*start, *end),
            None => {
                let start = text.len();
                text.extend_from_slice(&body);
                stored.push((body, start, text.len()));
                (start, text.len())
            }
        };
        writeln!(index, "    ({name:?}, {start}, {end}),").unwrap();
    }
    index.push_str("];\n");
    writeln!(index, "pub(crate) const TEXT_LEN: usize = {};", text.len()).unwrap();

    let packed = zstd::bulk::compress(&text, LEVEL).expect("zstd compress");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out.join("corrections.zst"), packed).expect("writing frame");
    std::fs::write(out.join("corrections_index.rs"), index).expect("writing index");
}
