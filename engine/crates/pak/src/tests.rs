use super::*;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pak_test_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A fake "executable" plus three files, packed; returns (dir, packed file).
fn packed(tag: &str) -> (PathBuf, PathBuf) {
    let d = scratch(tag);
    std::fs::write(d.join("exe"), b"\x7fELF not really an executable").unwrap();
    std::fs::write(d.join("a"), b"alpha").unwrap();
    std::fs::write(d.join("b"), b"").unwrap();
    std::fs::write(d.join("c"), (0..=255u8).collect::<Vec<_>>()).unwrap();
    let entries = vec![
        ("assets_baked/m1/manifest.ron".to_string(), d.join("a")),
        ("assets_baked/m1/sounds/empty.ogg".to_string(), d.join("b")),
        ("assets_baked/audio/x.bin".to_string(), d.join("c")),
    ];
    write_pack(&d.join("exe"), &d.join("packed"), &entries).unwrap();
    let p = d.join("packed");
    (d, p)
}

#[test]
fn round_trip() {
    let (d, p) = packed("rt");
    let a = Archive::open(&p).unwrap().expect("a pack");
    assert_eq!(a.len(), 3);
    assert_eq!(a.start(), std::fs::metadata(d.join("exe")).unwrap().len());
    let (off, len) = a.get("assets_baked/m1/manifest.ron").unwrap();
    assert_eq!(a.read(off, len).unwrap(), b"alpha");
    assert_eq!(a.get("assets_baked/m1/sounds/empty.ogg").unwrap().1, 0);
    assert!(
        a.has_dir("assets_baked/m1") && a.has_dir("assets_baked") && !a.has_dir("assets_baked/m")
    );
    assert_eq!(a.children("assets_baked"), ["audio", "m1"]);
    assert_eq!(a.children("assets_baked/m1"), ["manifest.ron", "sounds"]);
    // The executable proper comes back byte for byte.
    let bytes = std::fs::read(&p).unwrap();
    assert_eq!(
        &bytes[..a.start() as usize],
        &std::fs::read(d.join("exe")).unwrap()[..]
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn repack_keeps_only_the_executable() {
    let (d, p) = packed("repack");
    std::fs::write(d.join("z"), b"zulu").unwrap();
    write_pack(
        &p,
        &d.join("again"),
        &[("missions/z.ron".to_string(), d.join("z"))],
    )
    .unwrap();
    let a = Archive::open(&d.join("again")).unwrap().unwrap();
    assert_eq!(a.names().collect::<Vec<_>>(), ["missions/z.ron"]);
    assert_eq!(a.start(), std::fs::metadata(d.join("exe")).unwrap().len());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_plain_file_has_no_pack_and_a_bad_footer_is_an_error() {
    let (d, p) = packed("plain");
    assert!(Archive::open(&d.join("exe")).unwrap().is_none());
    let mut bytes = std::fs::read(&p).unwrap();
    bytes.insert(10, 0); // every offset is now one off
    std::fs::write(d.join("broken"), bytes).unwrap();
    assert!(Archive::open(&d.join("broken")).is_err());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn reader_seeks_inside_one_entry() {
    let (d, p) = packed("reader");
    let a = Archive::open(&p).unwrap().unwrap();
    let (start, len) = a.get("assets_baked/audio/x.bin").unwrap();
    let mut r = Reader::Pak {
        file: File::open(&p).unwrap(),
        start,
        len,
        pos: 0,
    };
    let mut b = [0u8; 4];
    r.seek(SeekFrom::Start(100)).unwrap();
    r.read_exact(&mut b).unwrap();
    assert_eq!(b, [100, 101, 102, 103]);
    r.seek(SeekFrom::End(-2)).unwrap();
    let mut rest = Vec::new();
    r.read_to_end(&mut rest).unwrap();
    assert_eq!(
        rest,
        [254, 255],
        "a read stops at the entry's end, not the file's"
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn reader_keeps_the_mounted_archive_after_path_replacement() {
    const ENTRY: &str = "assets_baked/audio/x.bin";
    let (d, path) = packed("replaced");
    let original = Archive::open(&path).unwrap().unwrap();
    let replacement = d.join("replacement");
    std::fs::write(d.join("changed_exe"), [0xff; 512]).unwrap();
    write_pack(
        &d.join("changed_exe"),
        &replacement,
        &[(ENTRY.to_owned(), d.join("c"))],
    )
    .unwrap();
    std::fs::rename(replacement, &path).unwrap();
    let current = Archive::open(&path).unwrap().unwrap();
    assert_ne!(original.get(ENTRY), current.get(ENTRY));

    let mut first = original.open_entry(ENTRY).unwrap();
    let mut second = original.open_entry(ENTRY).unwrap();
    let mut block = [0; 4];
    first.seek(SeekFrom::Start(12)).unwrap();
    second.seek(SeekFrom::End(-4)).unwrap();
    first.read_exact(&mut block).unwrap();
    assert_eq!(block, [12, 13, 14, 15]);
    second.read_exact(&mut block).unwrap();
    assert_eq!(block, [252, 253, 254, 255]);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn normalize_is_lexical() {
    assert_eq!(
        normalize(Path::new("assets_baked/bf1_kam1/../missions/./x")),
        Path::new("assets_baked/missions/x")
    );
    assert_eq!(
        normalize(Path::new("assets_baked/../missions")),
        Path::new("missions")
    );
    assert_eq!(normalize(Path::new("../a")), Path::new("../a"));
}

#[test]
fn unmounted_paths_read_the_disk() {
    let d = scratch("disk");
    std::fs::create_dir_all(d.join("q/r")).unwrap();
    std::fs::write(d.join("q/b.txt"), "b").unwrap();
    std::fs::write(d.join("q/a.txt"), "a").unwrap();
    assert_eq!(read_to_string(d.join("q/a.txt")).unwrap(), "a");
    assert!(is_dir(d.join("q")) && is_file(d.join("q/a.txt")) && !exists(d.join("q/none")));
    assert_eq!(
        read_dir(d.join("q")).unwrap(),
        [d.join("q/a.txt"), d.join("q/b.txt"), d.join("q/r")]
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn identical_files_are_stored_once() {
    let d = scratch("dedupe");
    std::fs::write(d.join("exe"), b"exe").unwrap();
    std::fs::write(d.join("m1"), vec![7u8; 5000]).unwrap();
    std::fs::write(d.join("m2"), vec![7u8; 5000]).unwrap();
    let mut other = vec![7u8; 5000];
    other[4999] = 8;
    std::fs::write(d.join("m3"), other).unwrap();
    let entries = vec![
        ("a/kas1/music.bin".to_string(), d.join("m1")),
        ("a/kas2/music.bin".to_string(), d.join("m2")),
        ("a/x/music.bin".to_string(), d.join("m3")),
    ];
    write_pack(&d.join("exe"), &d.join("p"), &entries).unwrap();
    let a = Archive::open(&d.join("p")).unwrap().unwrap();
    assert_eq!(a.get("a/kas1/music.bin"), a.get("a/kas2/music.bin"));
    assert_ne!(
        a.get("a/kas1/music.bin").unwrap().0,
        a.get("a/x/music.bin").unwrap().0
    );
    let (off, len) = a.get("a/x/music.bin").unwrap();
    assert_eq!(a.read(off, len).unwrap()[4999], 8);
    // exe + two bodies + index + footer: the copy was not written.
    let index = 4 + 3 * (2 + 8 + 8) + entries.iter().map(|e| e.0.len()).sum::<usize>();
    assert_eq!(
        std::fs::metadata(d.join("p")).unwrap().len() as usize,
        3 + 2 * 5000 + index + 32
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn hostile_ranges_are_invalid_data() {
    let d = scratch("hostile_ranges");
    let path = d.join("pack");
    let footer = |start: u64, at: u64, len: u64| {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(start.to_le_bytes());
        bytes.extend(at.to_le_bytes());
        bytes.extend(len.to_le_bytes());
        bytes
    };
    for (at, len) in [(u64::MAX, 1), (0, u64::MAX)] {
        std::fs::write(&path, footer(0, at, len)).unwrap();
        assert_eq!(
            Archive::open(&path).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
    }
    for (off, len) in [(u64::MAX, 1u64), (0, 1)] {
        let mut bytes = 1u32.to_le_bytes().to_vec();
        bytes.extend(1u16.to_le_bytes());
        bytes.push(b'a');
        bytes.extend(off.to_le_bytes());
        bytes.extend(len.to_le_bytes());
        bytes.extend(footer(0, 0, 23));
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(
            Archive::open(&path).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
    }
    // Empty entries may sit exactly at the index boundary.
    let mut bytes = 1u32.to_le_bytes().to_vec();
    bytes.extend(1u16.to_le_bytes());
    bytes.push(b'a');
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(footer(0, 0, 23));
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(
        Archive::open(&path).unwrap().unwrap().get("a"),
        Some((0, 0))
    );
    bytes.remove(22);
    bytes.truncate(22);
    bytes.extend(footer(0, 0, 22));
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        Archive::open(&path).err().unwrap().kind(),
        io::ErrorKind::InvalidData
    );
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn reader_seek_overflow_retains_position() {
    let (d, p) = packed("seek_overflow");
    let mut r = Reader::Pak {
        file: File::open(p).unwrap(),
        start: 0,
        len: 1,
        pos: 0,
    };
    assert_eq!(r.seek(SeekFrom::Start(u64::MAX)).unwrap(), u64::MAX);
    assert_eq!(
        r.seek(SeekFrom::Current(1)).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(r.stream_position().unwrap(), u64::MAX);
    assert_eq!(r.seek(SeekFrom::Current(-1)).unwrap(), u64::MAX - 1);
    assert_eq!(r.read(&mut [0; 1]).unwrap(), 0);
    r.seek(SeekFrom::Start(0)).unwrap();
    assert_eq!(
        r.seek(SeekFrom::Current(-1)).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(r.stream_position().unwrap(), 0);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn compressible_entries_shrink_and_round_trip_identically() {
    let d = scratch("compress");
    std::fs::write(d.join("exe"), b"exe").unwrap();
    let raw: Vec<u8> = (0..8192u32).flat_map(|i| (i % 7).to_le_bytes()).collect();
    std::fs::write(d.join("tex.ktx2"), &raw).unwrap();
    let entries = vec![(
        "assets_baked/m/textures/t.ktx2".to_string(),
        d.join("tex.ktx2"),
    )];
    write_pack(&d.join("exe"), &d.join("p"), &entries).unwrap();
    let packed_len = std::fs::metadata(d.join("p")).unwrap().len() as usize;
    assert!(packed_len < raw.len() / 2);
    let a = Archive::open(&d.join("p")).unwrap().unwrap();
    let (off, len) = a.get("assets_baked/m/textures/t.ktx2").unwrap();
    assert_ne!(len & COMPRESSED_FLAG, 0);
    assert_ne!(len & ZSTD_FLAG, 0);
    assert_eq!(a.read(off, len).unwrap(), raw);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn incompressible_entries_stay_raw() {
    let d = scratch("incompressible");
    let mut state = 0x1234_5678u32;
    let raw: Vec<u8> = (0..4096)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    std::fs::write(d.join("random.ktx2"), &raw).unwrap();
    assert!(
        maybe_compress("random.ktx2", &d.join("random.ktx2"), raw.len() as u64)
            .unwrap()
            .is_none()
    );
    std::fs::write(d.join("exe"), b"exe").unwrap();
    write_pack(
        &d.join("exe"),
        &d.join("p"),
        &[("random.ktx2".to_string(), d.join("random.ktx2"))],
    )
    .unwrap();
    let archive = Archive::open(&d.join("p")).unwrap().unwrap();
    let (off, len) = archive.get("random.ktx2").unwrap();
    assert_eq!(len, raw.len() as u64);
    assert_eq!(archive.read(off, len).unwrap(), raw);
    let _ = std::fs::remove_dir_all(d);
}

fn fixture_archive(d: &Path, body: &[u8], flags: u64) -> Archive {
    let mut bytes = body.to_vec();
    let at = bytes.len() as u64;
    let mut index = 1u32.to_le_bytes().to_vec();
    index.extend(1u16.to_le_bytes());
    index.push(b'a');
    index.extend(0u64.to_le_bytes());
    index.extend((at | flags).to_le_bytes());
    bytes.extend(&index);
    bytes.extend(MAGIC);
    bytes.extend(0u64.to_le_bytes());
    bytes.extend(at.to_le_bytes());
    bytes.extend((index.len() as u64).to_le_bytes());
    let path = d.join("fixture");
    std::fs::write(&path, bytes).unwrap();
    Archive::open(&path).unwrap().unwrap()
}

#[test]
fn uncompressed_archives_read_and_non_zstd_compression_is_refused() {
    let d = scratch("legacy");
    let raw = vec![b'a'; 200_000];
    let plain = fixture_archive(&d, &raw, 0);
    let (off, len) = plain.get("a").unwrap();
    assert_eq!(plain.read(off, len).unwrap(), raw);
    // An older pack's raw-Deflate entry: compressed, without the zstd bit. The
    // body is a real raw Deflate stream of "aaaa" (zlib, wbits -15), which the
    // old reader decoded; it is now refused.
    let mut body = 4u32.to_le_bytes().to_vec();
    body.extend([0x4b, 0x4c, 0x4c, 0x4c, 0x04, 0x00]);
    let old = fixture_archive(&d, &body, COMPRESSED_FLAG);
    let (off, len) = old.get("a").unwrap();
    let err = old.read(off, len).unwrap_err();
    assert!(err.to_string().contains("without zstd"), "{err}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn malformed_compressed_bodies_are_bounded_and_rejected() {
    let d = scratch("compressed_bad");
    let raw = vec![42; 200_000];
    let mut body = (raw.len() as u32).to_le_bytes().to_vec();
    zstd::stream::copy_encode(raw.as_slice(), &mut body, 3).unwrap();
    let flags = COMPRESSED_FLAG | ZSTD_FLAG;
    for end in 5..body.len() {
        let archive = fixture_archive(&d, &body[..end], flags);
        let (off, len) = archive.get("a").unwrap();
        assert!(
            archive.read(off, len).is_err(),
            "accepted truncated body {end}"
        );
    }
    let mut trailing = body.clone();
    trailing.push(0);
    let archive = fixture_archive(&d, &trailing, flags);
    let (off, len) = archive.get("a").unwrap();
    assert!(archive.read(off, len).is_err(), "accepted trailing byte");
    // Declared-size bombs do not reserve the advertised 4 GiB before reading a tiny stream.
    let tiny = vec![7];
    let mut huge = u32::MAX.to_le_bytes().to_vec();
    zstd::stream::copy_encode(tiny.as_slice(), &mut huge, 3).unwrap();
    let archive = fixture_archive(&d, &huge, flags);
    let (off, len) = archive.get("a").unwrap();
    assert!(archive.read(off, len).is_err());
    body[..4].copy_from_slice(&0u32.to_le_bytes());
    let archive = fixture_archive(&d, &body, flags);
    let (off, len) = archive.get("a").unwrap();
    assert!(
        archive.read(off, len).is_err(),
        "expanded beyond advertised size"
    );
    let _ = std::fs::remove_dir_all(d);
}

fn fixture_entries(d: &Path) -> Vec<(String, PathBuf)> {
    std::fs::create_dir_all(d.join("a")).unwrap();
    std::fs::write(d.join("exe"), b"PRETEND EXECUTABLE").unwrap();
    std::fs::write(d.join("a/x.ron"), "(hello: \"world\")\n".repeat(200)).unwrap();
    std::fs::write(d.join("a/y.bin"), b"raw stream").unwrap();
    collect(&d.join("a"), "assets").unwrap()
}

fn assert_fixture(archive: &Archive) {
    assert_eq!(
        archive.read_entry("assets/x.ron").unwrap(),
        "(hello: \"world\")\n".repeat(200).into_bytes()
    );
    assert_eq!(archive.read_entry("assets/y.bin").unwrap(), b"raw stream");
    assert_eq!(archive.names().count(), 2);
}

#[test]
fn a_build_below_the_limit_stays_one_file() {
    let d = scratch("layout_single");
    let entries = fixture_entries(&d);
    let (out, pak) = (d.join("out"), d.join(PAK_NAME));
    let layout = write_pack_at(&d.join("exe"), &out, &pak, &entries, 1 << 20).unwrap();
    assert_eq!(layout, PackLayout::SingleFile);
    assert!(!pak.exists());
    let archive = find_archive(&out).unwrap();
    assert_eq!(archive.start(), 18);
    assert_fixture(&archive);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_build_at_the_limit_writes_a_small_executable_and_an_archive_beside_it() {
    let d = scratch("layout_beside");
    let entries = fixture_entries(&d);
    let (out, pak) = (d.join("out"), d.join(PAK_NAME));
    // Find the exact one-file size: one byte below it splits, exactly at it splits, one above stays one file.
    write_pack_at(&d.join("exe"), &out, &pak, &entries, WINDOWS_EXE_LIMIT).unwrap();
    let size = std::fs::metadata(&out).unwrap().len();
    let one = write_pack_at(&d.join("exe"), &out, &pak, &entries, size + 1).unwrap();
    assert_eq!(one, PackLayout::SingleFile);
    let split = write_pack_at(&d.join("exe"), &out, &pak, &entries, size).unwrap();
    assert_eq!(split, PackLayout::Beside);
    assert_eq!(std::fs::read(&out).unwrap(), b"PRETEND EXECUTABLE");
    let inside = Archive::open(&pak).unwrap().unwrap();
    assert_eq!(inside.start(), 0);
    assert_fixture(&inside);
    assert!(Archive::open(&out).unwrap().is_none());
    let found = find_archive(&out).unwrap();
    assert_eq!(found.start(), 0);
    assert_fixture(&found);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_loader_prefers_the_executable_and_reports_no_archive_when_neither_exists() {
    let d = scratch("layout_order");
    let entries = fixture_entries(&d);
    let (out, pak) = (d.join("out"), d.join(PAK_NAME));
    write_pack_at(&d.join("exe"), &out, &pak, &entries, 1 << 20).unwrap();
    // A stale archive of something else beside it changes nothing.
    std::fs::write(d.join("other"), b"other").unwrap();
    let other = vec![("assets/stale".to_string(), d.join("other"))];
    write_pack_at(&d.join("exe"), &d.join("out2"), &pak, &other, 1).unwrap();
    assert!(pak.is_file());
    assert_fixture(&find_archive(&out).unwrap());
    // The small executable finds it, and finds nothing once it is gone.
    assert_eq!(find_archive(&d.join("out2")).unwrap().names().count(), 1);
    std::fs::remove_file(&pak).unwrap();
    assert!(find_archive(&d.join("out2")).is_none());
    // A file of that name that is no archive is refused, not read.
    std::fs::write(&pak, vec![0u8; 64]).unwrap();
    assert!(find_archive(&d.join("out2")).is_none());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_split_failure_leaves_no_partial_output() {
    let d = scratch("layout_fail");
    let entries = fixture_entries(&d);
    let (out, pak) = (d.join("out"), d.join("missing_folder").join(PAK_NAME));
    assert!(write_pack_at(&d.join("exe"), &out, &pak, &entries, 1).is_err());
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_single_file_cannot_be_allowed_past_the_windows_limit() {
    let d = scratch("layout_limit");
    let entries = fixture_entries(&d);
    let (out, pak) = (d.join("out"), d.join(PAK_NAME));
    assert!(
        write_pack_at(&d.join("exe"), &out, &pak, &entries, WINDOWS_EXE_LIMIT + 1)
            .unwrap_err()
            .to_string()
            .contains("4 GiB")
    );
    const { assert!(SINGLE_FILE_LIMIT < WINDOWS_EXE_LIMIT) };
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn replacement_sources_validate_before_mutation() {
    let d = scratch("replacements");
    let stock = d.join("stock");
    let replacement = d.join("replacement");
    std::fs::write(&stock, b"stock").unwrap();
    std::fs::write(&replacement, b"replacement").unwrap();
    let original = vec![("assets_baked/a.ktx2".to_string(), stock.clone())];
    let mapping = d.join("mapping.json");
    for names in [
        vec!["assets_baked/a.ktx2", "missing"],
        vec!["assets_baked/a.ktx2", "assets_baked/a.ktx2"],
        vec!["assets_baked/../a.ktx2"],
    ] {
        let rows: Vec<_> = names.iter().map(|name| (name, &replacement)).collect();
        std::fs::write(&mapping, serde_json::to_vec(&rows).unwrap()).unwrap();
        let mut entries = original.clone();
        assert!(replace_sources(&mut entries, &mapping).is_err());
        assert_eq!(entries, original);
    }
    std::fs::write(
        &mapping,
        serde_json::to_vec(&vec![("assets_baked/a.ktx2", &replacement)]).unwrap(),
    )
    .unwrap();
    let mut entries = original;
    replace_sources(&mut entries, &mapping).unwrap();
    assert_eq!(entries[0].1, replacement);
    assert_eq!(std::fs::read(stock).unwrap(), b"stock");
    let _ = std::fs::remove_dir_all(d);
}

static OVERLAY_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn overlays_isolate_namespaces_and_respect_priority_on_disk_and_archive() {
    let _guard = OVERLAY_TEST_LOCK.lock().unwrap();
    clear_overlays();

    let d = scratch("overlay_layers");
    let stock_dir = d.join("stock_assets");
    let mod_a_ns = d.join("mod_a_ns");
    let mod_b_ns = d.join("mod_b_ns");
    let mod_hi_ov = d.join("mod_hi_ov");
    let mod_lo_ov = d.join("mod_lo_ov");
    let missions_cache = d.join("missions_cache");
    std::fs::create_dir_all(stock_dir.join("common_bf2")).unwrap();
    std::fs::write(stock_dir.join("common_bf2/shared.ron"), b"stock-shared").unwrap();
    std::fs::write(stock_dir.join("common_bf2/stock_only.ron"), b"stock-only").unwrap();
    std::fs::create_dir_all(&mod_a_ns).unwrap();
    std::fs::create_dir_all(&mod_b_ns).unwrap();
    std::fs::write(mod_a_ns.join("data.txt"), b"from-mod-a").unwrap();
    std::fs::write(mod_b_ns.join("data.txt"), b"from-mod-b").unwrap();
    std::fs::create_dir_all(mod_hi_ov.join("common_bf2")).unwrap();
    std::fs::create_dir_all(mod_lo_ov.join("common_bf2")).unwrap();
    std::fs::write(mod_hi_ov.join("common_bf2/shared.ron"), b"hi-win").unwrap();
    std::fs::write(mod_lo_ov.join("common_bf2/shared.ron"), b"lo-win").unwrap();
    std::fs::write(mod_lo_ov.join("common_bf2/unrelated.ron"), b"unlisted").unwrap();
    std::fs::create_dir_all(&missions_cache).unwrap();
    std::fs::write(missions_cache.join("mod_a__abr_con.ron"), b"mission-a").unwrap();

    // Test both Disk-backed mount AND Archive-backed mount!
    let pak_dir = d.join("packed_mount");
    std::fs::create_dir_all(&pak_dir).unwrap();
    std::fs::write(pak_dir.join("exe"), b"EXE").unwrap();
    write_pack(
        &pak_dir.join("exe"),
        &pak_dir.join("out"),
        &[
            (
                "assets_baked/common_bf2/shared.ron".into(),
                stock_dir.join("common_bf2/shared.ron"),
            ),
            (
                "assets_baked/common_bf2/stock_only.ron".into(),
                stock_dir.join("common_bf2/stock_only.ron"),
            ),
        ],
    )
    .unwrap();
    let arch = Arc::new(Archive::open(&pak_dir.join("out")).unwrap().unwrap());

    let mount_disk = d.join("mount_disk_assets");
    std::fs::create_dir_all(&mount_disk).unwrap();
    std::fs::create_dir_all(mount_disk.join("common_bf2")).unwrap();
    std::fs::write(mount_disk.join("common_bf2/shared.ron"), b"stock-shared").unwrap();
    std::fs::write(mount_disk.join("common_bf2/stock_only.ron"), b"stock-only").unwrap();
    let mount_missions = d.join("mount_missions");
    std::fs::create_dir_all(&mount_missions).unwrap();
    std::fs::write(mount_missions.join("stock_tat2_con.ron"), b"stock-mission").unwrap();

    mount(&mount_disk, "assets_baked");
    mount(&mount_missions, "missions");

    let make_layers = |hi_first: bool| {
        let hi = OverlayLayer {
            id: "hi".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::Overrides {
                entries: BTreeMap::from([(
                    "common_bf2/shared.ron".into(),
                    Some(mod_hi_ov.join("common_bf2/shared.ron")),
                )]),
                scope: None,
            },
        };
        let lo = OverlayLayer {
            id: "lo".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::Overrides {
                entries: BTreeMap::from([(
                    "common_bf2/shared.ron".into(),
                    Some(mod_lo_ov.join("common_bf2/shared.ron")),
                )]),
                scope: None,
            },
        };
        let mut layers = if hi_first { vec![hi, lo] } else { vec![lo, hi] };
        layers.push(OverlayLayer {
            id: "ns_a".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::NamespaceDir {
                prefix: "mod_a__abr".into(),
                disk_dir: mod_a_ns.clone(),
            },
        });
        layers.push(OverlayLayer {
            id: "ns_b".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::NamespaceDir {
                prefix: "mod_b__abr".into(),
                disk_dir: mod_b_ns.clone(),
            },
        });
        layers.push(OverlayLayer {
            id: "missions_a".into(),
            mount_name: "missions".into(),
            rule: OverlayRule::NamespacePrefix {
                prefix: "mod_a__".into(),
                disk_dir: missions_cache.clone(),
            },
        });
        layers
    };

    for is_archive in [false, true] {
        if is_archive {
            unmount_for_test(&mount_disk);
            mount_archive_for_test(&mount_disk, "assets_baked", Arc::clone(&arch));
        }

        set_overlays(make_layers(true));
        // Namespace isolation: identical filename `data.txt` stays private per mod.
        assert_eq!(
            read(mount_disk.join("mod_a__abr/data.txt")).unwrap(),
            b"from-mod-a"
        );
        assert_eq!(
            read(mount_disk.join("mod_b__abr/data.txt")).unwrap(),
            b"from-mod-b"
        );
        assert_eq!(
            read(mount_missions.join("mod_a__abr_con.ron")).unwrap(),
            b"mission-a"
        );
        assert_eq!(
            read(mount_missions.join("stock_tat2_con.ron")).unwrap(),
            b"stock-mission"
        );

        // Higher override wins; unlisted file does not shadow stock; stock_only intact.
        assert_eq!(
            read(mount_disk.join("common_bf2/shared.ron")).unwrap(),
            b"hi-win"
        );
        assert_eq!(
            read(mount_disk.join("common_bf2/stock_only.ron")).unwrap(),
            b"stock-only"
        );
        assert!(!is_file(mount_disk.join("common_bf2/unrelated.ron")));
        // Traversal rejected cleanly.
        assert!(!is_file(mount_disk.join("mod_a__abr/../../etc/passwd")));

        // Flip priority -> lower wins!
        set_overlays(make_layers(false));
        assert_eq!(
            read(mount_disk.join("common_bf2/shared.ron")).unwrap(),
            b"lo-win"
        );

        // read_dir merges stock + namespaces sorted deterministically.
        let top_entries = read_dir(&mount_disk).unwrap();
        let top_names: Vec<_> = top_entries
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(top_names, ["common_bf2", "mod_a__abr", "mod_b__abr"]);

        // Clearing overlays removes mod entries and restores stock immediately.
        clear_overlays();
        assert_eq!(
            read(mount_disk.join("common_bf2/shared.ron")).unwrap(),
            b"stock-shared"
        );
        assert!(!is_file(mount_disk.join("mod_a__abr/data.txt")));
    }

    unmount_for_test(&mount_disk);
    unmount_for_test(&mount_missions);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn overlay_canonical_keys_handle_mixed_case_removals_and_patch_stack() {
    let _guard = OVERLAY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let d = std::env::temp_dir().join(format!("openbf_pak_ov_case_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let stock_dir = d.join("stock");
    let hi_dir = d.join("hi");
    let lo_dir = d.join("lo");
    std::fs::create_dir_all(stock_dir.join("side_bf2/textures")).unwrap();
    std::fs::create_dir_all(hi_dir.join("side_bf2/textures")).unwrap();
    std::fs::create_dir_all(hi_dir.join("classes")).unwrap();
    std::fs::create_dir_all(lo_dir.join("classes")).unwrap();

    std::fs::write(
        stock_dir.join("side_bf2/textures/trooper.ktx2"),
        b"stock-tex",
    )
    .unwrap();
    std::fs::write(
        stock_dir.join("side_bf2/textures/cloth.ktx2"),
        b"stock-cloth",
    )
    .unwrap();
    std::fs::write(
        stock_dir.join("side_bf2/textures/fallback.ktx2"),
        b"stock-fb",
    )
    .unwrap();
    std::fs::write(hi_dir.join("side_bf2/textures/trooper.ktx2"), b"hi-tex").unwrap();
    std::fs::write(hi_dir.join("classes/bf2_imp.patch.ron"), "hi-patch").unwrap();
    std::fs::write(lo_dir.join("classes/bf2_imp.patch.ron"), "lo-patch").unwrap();

    mount(&stock_dir, "assets_baked");
    set_overlays(vec![
        OverlayLayer {
            id: "hi".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::Overrides {
                entries: BTreeMap::from([
                    (
                        "side_bf2/textures/trooper.ktx2".into(),
                        Some(hi_dir.join("side_bf2/textures/trooper.ktx2")),
                    ),
                    ("side_bf2/textures/cloth.ktx2".into(), None),
                    (
                        "classes/bf2_imp.patch.ron".into(),
                        Some(hi_dir.join("classes/bf2_imp.patch.ron")),
                    ),
                ]),
                scope: Some("bf2".into()),
            },
        },
        OverlayLayer {
            id: "lo".into(),
            mount_name: "assets_baked".into(),
            rule: OverlayRule::Overrides {
                entries: BTreeMap::from([(
                    "classes/bf2_imp.patch.ron".into(),
                    Some(lo_dir.join("classes/bf2_imp.patch.ron")),
                )]),
                scope: Some("bf2".into()),
            },
        },
    ]);

    set_overlay_scope(Some("bf2"));
    assert_eq!(
        read(stock_dir.join("SIDE_BF2/Textures/Trooper.KTX2")).unwrap(),
        b"hi-tex"
    );
    assert!(!is_file(stock_dir.join("side_bf2/textures/cloth.ktx2")));
    assert_eq!(
        read(stock_dir.join("side_bf2/textures/fallback.ktx2")).unwrap(),
        b"stock-fb"
    );
    assert_eq!(
        read_override_stack(stock_dir.join("CLASSES/BF2_IMP.PATCH.RON")).unwrap(),
        vec!["hi-patch".to_owned(), "lo-patch".to_owned()]
    );

    set_overlay_scope(Some("bf1"));
    assert_eq!(
        read(stock_dir.join("side_bf2/textures/trooper.ktx2")).unwrap(),
        b"stock-tex"
    );
    assert!(is_file(stock_dir.join("side_bf2/textures/cloth.ktx2")));
    assert!(
        read_override_stack(stock_dir.join("classes/bf2_imp.patch.ron"))
            .unwrap()
            .is_empty()
    );

    set_overlay_scope(None);
    assert_eq!(
        read(stock_dir.join("side_bf2/textures/trooper.ktx2")).unwrap(),
        b"hi-tex"
    );

    clear_overlays();
    set_overlay_scope(None);
    unmount_for_test(&stock_dir);
    let _ = std::fs::remove_dir_all(&d);
}
