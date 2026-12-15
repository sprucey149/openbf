//! The gameplay correction tables (manifest/data/gameplay/corrections-v1),
//! embedded once as one zstd frame packed by build.rs. The launcher and bake
//! read them here. Text is unpacked on first use and kept for the process.

use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/corrections_index.rs"));

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corrections.zst"));

fn text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let bytes = zstd::bulk::decompress(PACKED, TEXT_LEN).expect("unpacking corrections");
        assert_eq!(bytes.len(), TEXT_LEN, "corrections length");
        String::from_utf8(bytes).expect("corrections are utf-8")
    })
}

/// The table file with this name (for example "bf2-pc.json"), byte for byte.
pub fn file(name: &str) -> Option<&'static str> {
    let (_, start, end) = FILES.iter().find(|(n, _, _)| *n == name)?;
    Some(&text()[*start..*end])
}

/// Every embedded file name, sorted.
pub fn names() -> impl Iterator<Item = &'static str> {
    FILES.iter().map(|(name, _, _)| *name)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../manifest/data/gameplay/corrections-v1")
    }

    #[test]
    fn every_file_unpacks_byte_identical() {
        let mut on_disk: Vec<String> = std::fs::read_dir(dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".json"))
            .collect();
        on_disk.sort();
        let embedded: Vec<&str> = super::names().collect();
        assert_eq!(embedded, on_disk, "embedded names match the folder");
        for name in on_disk {
            let disk = std::fs::read(dir().join(&name)).unwrap();
            let body = super::file(&name).expect("embedded");
            assert!(
                body.as_bytes() == disk.as_slice(),
                "{name} differs from disk"
            );
        }
    }

    #[test]
    fn unknown_name_is_none() {
        assert!(super::file("bf3-pc.json").is_none());
    }
}
