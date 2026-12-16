//! Rules of docs/visual-packs.md, ported from scripts/tests/test_visual_packs.py,
//! plus the launcher's archive round trip.

use super::apply::{self, PakStock};
use super::formats::{compatible_mesh, compatible_texture, glb, ktx2, KTX_MAGIC};
use super::*;
use serde_json::json;
use std::sync::atomic::AtomicBool;

fn texture_with(w: u32, h: u32, color: u8, alpha: u8) -> Vec<u8> {
    let levels = 32 - w.max(h).leading_zeros();
    let mut dfd = Vec::new();
    for v in [92u32, 0] {
        dfd.extend(v.to_le_bytes());
    }
    dfd.extend(2u16.to_le_bytes());
    dfd.extend(88u16.to_le_bytes());
    dfd.extend([1, 1, 2, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0]);
    for (i, c) in [0u8, 1, 2, 15].into_iter().enumerate() {
        dfd.extend(((i * 8) as u16).to_le_bytes());
        dfd.extend([7, c, 0, 0, 0, 0]);
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(255u32.to_le_bytes());
    }
    let offset = 80 + 24 * levels as u64;
    let mut out = KTX_MAGIC.to_vec();
    for v in [43u32, 1, w, h, 0, 0, 1, levels, 0] {
        out.extend(v.to_le_bytes());
    }
    for v in [
        offset as u32,
        dfd.len() as u32,
        (offset + dfd.len() as u64) as u32,
        0,
    ] {
        out.extend(v.to_le_bytes());
    }
    for v in [0u64, 0] {
        out.extend(v.to_le_bytes());
    }
    let mut data = Vec::new();
    let mut index = Vec::new();
    for i in 0..levels {
        let n = (w >> i).max(1) as usize * (h >> i).max(1) as usize;
        let pixels: Vec<u8> = [color, color, color, alpha].repeat(n);
        let at = offset + dfd.len() as u64 + data.len() as u64;
        for v in [at, pixels.len() as u64, pixels.len() as u64] {
            index.extend(v.to_le_bytes());
        }
        data.extend(pixels);
    }
    out.extend(index);
    out.extend(dfd);
    out.extend(data);
    out
}

fn texture() -> Vec<u8> {
    texture_with(2, 2, 60, 255)
}

fn mesh_with(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut binary = Vec::new();
    for f in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        binary.extend(f.to_le_bytes());
    }
    for f in [0f32, 0., 1.].repeat(3) {
        binary.extend(f.to_le_bytes());
    }
    for f in [0f32, 0., 1., 0., 0., 1.] {
        binary.extend(f.to_le_bytes());
    }
    for i in [0u32, 1, 2] {
        binary.extend(i.to_le_bytes());
    }
    let mut doc = json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": binary.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 36},
            {"buffer": 0, "byteOffset": 36, "byteLength": 36},
            {"buffer": 0, "byteOffset": 72, "byteLength": 24},
            {"buffer": 0, "byteOffset": 96, "byteLength": 12}],
        "accessors": [
            {"bufferView": 0, "count": 3, "type": "VEC3", "componentType": 5126},
            {"bufferView": 1, "count": 3, "type": "VEC3", "componentType": 5126},
            {"bufferView": 2, "count": 3, "type": "VEC2", "componentType": 5126},
            {"bufferView": 3, "count": 3, "type": "SCALAR", "componentType": 5125}],
        "materials": [{"name": "wall", "alphaMode": "OPAQUE", "extras": {"light": "lit", "flags": 1}}],
        "meshes": [{"name": "wall", "extras": {"sphere": [0, 0, 0, 2]},
            "primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3, "material": 0}]}],
        "nodes": [{"mesh": 0, "name": "wall"}], "scenes": [{"nodes": [0]}], "scene": 0
    });
    edit(&mut doc);
    let mut text = serde_json::to_vec(&doc).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 28 + text.len() + binary.len();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((binary.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(binary);
    out
}

type Edit = Box<dyn Fn(&mut Value)>;

fn mesh() -> Vec<u8> {
    mesh_with(|_| {})
}

fn sha(raw: &[u8]) -> String {
    digest_bytes(raw)
}

const NAME: &str = "bf1_rhn2/textures/wall.ktx2";

/// A lookup with one pack replacing one stock texture, as the Python tests set up.
struct Fixture {
    root: PathBuf,
    lookup: PathBuf,
    baked: PathBuf,
    folder: PathBuf,
    manifest: Value,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "openbf_visual_packs_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let lookup = root.join("packs");
        let baked = root.join("assets");
        let folder = lookup.join("prepared pack");
        std::fs::create_dir_all(baked.join("bf1_rhn2/textures")).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(baked.join(NAME), texture()).unwrap();
        std::fs::write(folder.join("wall.ktx2"), texture_with(2, 2, 90, 255)).unwrap();
        let manifest = json!({"version": 1, "replacements": [
            {"file": "wall.ktx2", "targets": [{"path": NAME, "sha256": [sha(&texture())]}]}]});
        let f = Self {
            root,
            lookup,
            baked,
            folder,
            manifest,
        };
        f.write_manifest();
        f
    }

    fn write_manifest(&self) {
        std::fs::write(
            self.folder.join("pack.json"),
            serde_json::to_vec(&self.manifest).unwrap(),
        )
        .unwrap();
    }

    fn discover(&self) -> Result<(Vec<Pack>, Report)> {
        discover(&self.lookup, true, &|_| false)
    }

    fn resolve(&self) -> Result<(Mapping, Report)> {
        let (packs, mut report) = self.discover()?;
        let m = resolve(&packs, &mut report, &DirStock(self.baked.clone()), true)?;
        Ok((m, report))
    }

    fn target(&mut self) -> &mut Value {
        &mut self.manifest["replacements"][0]["targets"][0]
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A cancel flag that stays clear.
pub(super) fn no() -> AtomicBool {
    AtomicBool::new(false)
}

fn err_text<T>(r: Result<T>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn named_original_hashed_once_for_variants_with_counts() {
    let mut f = Fixture::new("once");
    let t = f.manifest["replacements"][0]["targets"]
        .as_array_mut()
        .unwrap();
    t.push(json!({"path": NAME, "sha256": ["f".repeat(64)]}));
    t.push(json!({"path": "bf2_uta1/textures/missing.ktx2", "sha256": ["e".repeat(64)]}));
    f.write_manifest();
    let (mapping, report) = f.resolve().unwrap();
    assert_eq!(mapping.len(), 1);
    assert_eq!(mapping[0].0, format!("assets_baked/{NAME}"));
    let c = &report.counts;
    assert_eq!(
        (
            c.packs,
            c.installed,
            c.missing,
            c.hash_mismatch,
            c.originals_hashed,
            c.ignored
        ),
        (1, 1, 1, 1, 1, 0)
    );
    assert_eq!(
        report.targets[0].stock_sha256.as_deref(),
        Some(&*sha(&texture()))
    );
    assert_eq!(
        report.targets[0].replacement_sha256,
        sha(&texture_with(2, 2, 90, 255))
    );
}

#[test]
fn absent_and_empty_lookup_give_the_stock_game() {
    let f = Fixture::new("absent");
    for (path, make) in [(f.root.join("absent"), false), (f.root.join("empty"), true)] {
        if make {
            std::fs::create_dir(&path).unwrap();
        }
        let (packs, mut report) = discover(&path, false, &|_| false).unwrap();
        let mapping = resolve(&packs, &mut report, &DirStock(f.baked.clone()), true).unwrap();
        assert!(mapping.is_empty());
        assert_eq!(report.counts.installed, 0);
    }
    assert!(
        err_text(discover(&f.root.join("absent"), true, &|_| false)).contains("folder is missing")
    );
}

#[test]
fn bad_hashes_unknown_fields_and_bad_manifests_fail() {
    let mut f = Fixture::new("hashes");
    for hashes in [
        json!([]),
        json!(["short"]),
        json!(["g".repeat(64)]),
        json!("f".repeat(64)),
    ] {
        f.target()["sha256"] = hashes;
        f.write_manifest();
        assert!(f.discover().is_err());
    }
    f.target()["sha256"] = json!([sha(&texture())]);
    f.manifest["unexpected"] = json!(true);
    f.write_manifest();
    assert!(f.discover().is_err());
    for raw in [
        "",
        "{}",
        "{",
        r#"{"version":1,"version":1,"replacements":[]}"#,
        r#"{"version":true,"replacements":[]}"#,
        r#"{"version":1.0,"replacements":[{"file":"wall.ktx2","targets":[]}]}"#,
        r#"{"version":1,"replacements":[]}"#,
        "\u{feff}{\"version\":1,\"replacements\":[]}",
        r#"{"version":1,"replacements":[{"file":"wall.ktx2","targets":[{"path":"bf1_rhn2/textures/wall.ktx2","sha256":[NaN]}]}]}"#,
    ] {
        std::fs::write(f.folder.join("pack.json"), raw).unwrap();
        let e = err_text(f.discover());
        assert!(e.contains("prepared pack/pack.json"), "{raw}: {e}");
    }
}

#[test]
fn unsafe_paths_and_gameplay_files_fail() {
    let mut f = Fixture::new("unsafe");
    for path in [
        "../wall.ktx2",
        "/wall.ktx2",
        "C:/wall.ktx2",
        "x\\wall.ktx2",
        "x//wall.ktx2",
        "x/./wall.ktx2",
        "x/NUL.ktx2",
        "x/com1.ktx2",
        "x/wall.ktx2.",
        "x/wall .ktx2/a",
        "x/a?b/textures/a.ktx2",
        "bf1_rhn2/manifest.ron",
        "bf1_rhn2/collision/a.glb",
        "side_bf2/soldiers/a.glb",
        "bf1_rhn2/terrain_a.glb",
        "menu/a.png",
    ] {
        f.target()["path"] = json!(path);
        f.write_manifest();
        assert!(f.discover().is_err(), "{path}");
    }
    // Map load screens and any textures folder are allowed.
    for path in ["bf2_uta1/load/screen.ktx2", "side/a/textures/b/c.ktx2"] {
        assert_eq!(target_kind(path).unwrap(), Kind::Ktx2);
    }
    assert!(target_kind("bf2_uta1/x/load/screen.ktx2").is_err());
}

#[cfg(unix)]
#[test]
fn escaping_links_and_directory_payloads_fail() {
    let f = Fixture::new("links");
    let outside = f.root.join("external.ktx2");
    std::fs::write(&outside, texture()).unwrap();
    let source = f.folder.join("wall.ktx2");
    std::fs::remove_file(&source).unwrap();
    std::os::unix::fs::symlink(&outside, &source).unwrap();
    assert!(err_text(f.discover()).contains("escapes"));
    std::fs::remove_file(&source).unwrap();
    std::fs::create_dir(&source).unwrap();
    assert!(err_text(f.discover()).contains("regular file"));
    // A stock original linked out of the bake fails too.
    std::fs::remove_dir(&source).unwrap();
    std::fs::write(&source, texture_with(2, 2, 90, 255)).unwrap();
    let stock = f.baked.join(NAME);
    std::fs::remove_file(&stock).unwrap();
    std::os::unix::fs::symlink(&source, &stock).unwrap();
    assert!(err_text(f.resolve()).contains("escapes"));
}

#[test]
fn duplicate_matching_targets_fail_and_survey_marks_them() {
    let mut f = Fixture::new("dup");
    let row = f.manifest["replacements"][0].clone();
    f.manifest["replacements"].as_array_mut().unwrap().push(row);
    f.write_manifest();
    assert!(err_text(f.resolve()).contains("duplicate matching target"));

    // Across packs.
    let f = Fixture::new("dup2");
    let other = f.lookup.join("other pack");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("wall.ktx2"), texture()).unwrap();
    std::fs::write(
        other.join("pack.json"),
        serde_json::to_vec(&f.manifest).unwrap(),
    )
    .unwrap();
    let e = err_text(f.resolve());
    assert!(e.contains("other pack and prepared pack"), "{e}");
    let (packs, mut report) = f.discover().unwrap();
    resolve(&packs, &mut report, &DirStock(f.baked.clone()), false).unwrap();
    assert_eq!((report.counts.installed, report.counts.duplicate), (1, 1));

    // Two baked files differing only by case are one target on Windows and macOS.
    let mut f = Fixture::new("dup3");
    let upper = "bf1_rhn2/textures/WALL.ktx2";
    std::fs::write(f.baked.join(upper), texture()).unwrap();
    let row =
        json!({"file": "wall.ktx2", "targets": [{"path": upper, "sha256": [sha(&texture())]}]});
    f.manifest["replacements"].as_array_mut().unwrap().push(row);
    f.write_manifest();
    assert!(err_text(f.resolve()).contains("duplicate matching target"));
}

#[test]
fn no_match_warns_and_an_unused_invalid_payload_still_fails() {
    let mut f = Fixture::new("nomatch");
    f.target()["sha256"] = json!(["f".repeat(64)]);
    f.write_manifest();
    let (mapping, report) = f.resolve().unwrap();
    assert!(mapping.is_empty());
    assert_eq!(report.warnings.len(), 1);
    std::fs::write(f.folder.join("wall.ktx2"), b"broken").unwrap();
    assert!(err_text(f.resolve()).contains("KTX2"));
}

#[test]
fn ignored_material_and_manifest_owned_subtrees() {
    let f = Fixture::new("ignored");
    std::fs::write(f.lookup.join("preview.zip"), b"zip").unwrap();
    std::fs::create_dir(f.lookup.join("tools")).unwrap();
    std::fs::write(f.folder.join("preview.png"), b"p").unwrap();
    // A pack.json below a pack root is payload, never another pack.
    std::fs::create_dir(f.folder.join("inner")).unwrap();
    std::fs::write(f.folder.join("inner/pack.json"), b"{broken").unwrap();
    let (packs, report) = f.discover().unwrap();
    assert_eq!(packs.len(), 1);
    let ignored: Vec<&str> = report.ignored.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(
        ignored,
        [
            "prepared pack/preview.png",
            "prepared pack/inner/pack.json",
            "preview.zip",
            "tools"
        ]
    );
}

#[test]
fn nested_bundles_name_packs_by_relative_path() {
    let f = Fixture::new("nested");
    let bundle = f.lookup.join("upscaled_textures");
    std::fs::create_dir(&bundle).unwrap();
    std::fs::rename(&f.folder, bundle.join("endor")).unwrap();
    std::fs::create_dir_all(bundle.join("empty/deeper")).unwrap();
    let (packs, report) = f.discover().unwrap();
    assert_eq!(packs[0].name, "upscaled_textures/endor");
    assert_eq!(
        report.ignored,
        [Ignored {
            path: "upscaled_textures/empty".into(),
            reason: "no pack.json found; not installed".into()
        }]
    );
    // A directly selected pack uses its own folder name.
    let (packs, _) = discover(&bundle.join("endor"), true, &|_| false).unwrap();
    assert_eq!(packs[0].name, "endor");
}

#[test]
fn disabled_packs_are_listed_and_never_read() {
    let f = Fixture::new("disabled");
    std::fs::write(f.folder.join("pack.json"), b"{broken").unwrap();
    assert!(f.discover().is_err());
    let (packs, report) = discover(&f.lookup, true, &|n| n == "prepared pack").unwrap();
    assert!(packs.is_empty());
    assert_eq!(report.disabled, ["prepared pack"]);
    assert!(report.ignored.is_empty());
}

#[cfg(unix)]
#[test]
fn symlink_directories_are_not_followed() {
    let f = Fixture::new("symdir");
    std::os::unix::fs::symlink(&f.folder, f.lookup.join("loop")).unwrap();
    std::os::unix::fs::symlink(&f.root, f.folder.join("up")).unwrap();
    let (packs, report) = f.discover().unwrap();
    assert_eq!(packs.len(), 1);
    let ignored: Vec<&str> = report.ignored.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(ignored, ["loop", "prepared pack/up"]);
}

#[test]
fn ktx2_alpha_size_rule_and_upscale() {
    let stock = ktx2(&texture()).unwrap();
    compatible_texture(&stock, &ktx2(&texture_with(4, 4, 60, 255)).unwrap()).unwrap();
    // Aspect ratio change and opaque stock vs alpha payload.
    for raw in [texture_with(4, 2, 60, 255), texture_with(2, 2, 60, 0)] {
        assert!(compatible_texture(&stock, &ktx2(&raw).unwrap()).is_err());
    }
    // Alpha textures may change color but keep size and every alpha sample.
    let alpha = ktx2(&texture_with(2, 2, 60, 0)).unwrap();
    compatible_texture(&alpha, &ktx2(&texture_with(2, 2, 90, 0)).unwrap()).unwrap();
    let e = compatible_texture(&alpha, &ktx2(&texture_with(4, 4, 60, 0)).unwrap()).unwrap_err();
    assert!(e.to_string().contains("alpha"));
    assert!(compatible_texture(&alpha, &ktx2(&texture_with(2, 2, 60, 1)).unwrap()).is_err());
}

#[test]
fn ktx2_mips_format_size_and_layout() {
    let good = texture();
    ktx2(&good).unwrap();
    assert!(ktx2(&good[..good.len() - 1]).is_err());
    assert!(ktx2(b"not ktx2").is_err());
    let patch = |off: usize, bytes: &[u8]| {
        let mut d = good.clone();
        d[off..off + bytes.len()].copy_from_slice(bytes);
        d
    };
    let too_big = patch(20, &8193u32.to_le_bytes());
    assert!(err_text(ktx2(&too_big)).contains("8192 pixels"));
    for bad in [
        patch(12, &37u32.to_le_bytes()),       // not RGBA8 sRGB
        patch(44, &1u32.to_le_bytes()),        // supercompressed
        patch(40, &1u32.to_le_bytes()),        // incomplete mip chain
        patch(80, &0u64.to_le_bytes()),        // mip overlaps the header
        patch(80 + 24, &220u64.to_le_bytes()), // overlapping mips
        patch(80 + 8, &15u64.to_le_bytes()),   // wrong mip size
    ] {
        assert!(ktx2(&bad).is_err());
    }
    // A wrong channel descriptor (straight alpha / sRGB interpretation).
    let doff = u32::from_le_bytes(good[48..52].try_into().unwrap()) as usize;
    assert!(ktx2(&patch(doff + 14, &[1])).is_err());
    assert!(ktx2(&patch(doff + 28 + 3, &[3])).is_err());
}

#[test]
fn glb_preserves_bindings_extras_and_bounds() {
    compatible_mesh(&glb(&mesh()).unwrap(), &glb(&mesh()).unwrap()).unwrap();
    // Python equality: 2 and 2.0 match.
    let float_sphere = mesh_with(|d| d["meshes"][0]["extras"]["sphere"] = json!([0.0, 0, 0, 2.0]));
    compatible_mesh(&glb(&mesh()).unwrap(), &glb(&float_sphere).unwrap()).unwrap();
    let edits: Vec<Edit> = vec![
        Box::new(|d| d["materials"][0]["name"] = json!("wrong")),
        Box::new(|d| d["meshes"][0]["extras"]["sphere"] = json!([0, 0, 0, 3])),
        Box::new(|d| d["nodes"][0]["translation"] = json!([0, 0, 1])),
    ];
    for edit in edits {
        assert!(compatible_mesh(&glb(&mesh()).unwrap(), &glb(&mesh_with(edit)).unwrap()).is_err());
    }
}

#[test]
fn glb_rejects_external_buffers_skins_images_bad_views_and_indices() {
    let edits: Vec<Edit> = vec![
        Box::new(|d| d["buffers"][0]["uri"] = json!("../outside.bin")),
        Box::new(|d| d["skins"] = json!([{}])),
        Box::new(|d| d["animations"] = json!([{}])),
        Box::new(|d| d["meshes"][0]["primitives"][0]["targets"] = json!([{"POSITION": 0}])),
        Box::new(|d| d["images"] = json!([{"uri": "../outside.png"}])),
        Box::new(|d| d["bufferViews"][0]["byteLength"] = json!(4)),
        Box::new(|d| d["accessors"][0]["count"] = json!(400)),
        Box::new(|d| d["meshes"][0]["primitives"][0]["indices"] = json!(40)),
        Box::new(|d| d["materials"][0]["alphaMode"] = json!("MASK")),
        Box::new(|d| d["asset"]["version"] = json!("1.0")),
        Box::new(|d| d["accessors"][2]["type"] = json!("VEC3")),
    ];
    for edit in edits {
        assert!(glb(&mesh_with(edit)).is_err());
    }
    let m = mesh();
    assert!(glb(&m[..m.len() - 1]).is_err());
    // Empty extension lists are allowed, as in Python.
    glb(&mesh_with(|d| d["extensionsUsed"] = json!([]))).unwrap();
}

#[test]
fn companion_model_needs_both_stock_and_placement_hashes() {
    let mut f = Fixture::new("companion");
    let stock_name = "bf1_end1/models/end_prop_rocks.glb";
    let companion = stock_name.replace("/models/", "/presentation/models/");
    let original = f.baked.join(stock_name);
    std::fs::create_dir_all(original.parent().unwrap()).unwrap();
    std::fs::write(&original, mesh()).unwrap();
    let placement = f.baked.join("bf1_end1/manifest.ron");
    std::fs::write(&placement, "stock placement").unwrap();
    std::fs::write(f.folder.join("rock.glb"), mesh()).unwrap();
    f.manifest["replacements"] = json!([{"file": "rock.glb", "targets": [{"path": companion,
        "sha256": [sha(&mesh())], "placement_sha256": [sha(b"stock placement")]}]}]);
    f.write_manifest();
    let (mapping, report) = f.resolve().unwrap();
    assert_eq!(
        mapping,
        [(
            format!("assets_baked/{companion}"),
            resolve_path(&f.folder.join("rock.glb"))
        )]
    );
    assert_eq!(report.targets[0].stock_path.as_deref(), Some(stock_name));
    assert_eq!(
        report.targets[0]
            .placement
            .as_ref()
            .unwrap()
            .stock_sha256
            .as_deref(),
        Some(&*sha(b"stock placement"))
    );
    for invalid in [json!([]), json!(["bad"]), json!("f".repeat(64))] {
        f.target()["placement_sha256"] = invalid;
        f.write_manifest();
        assert!(f.discover().is_err());
    }
    f.target()
        .as_object_mut()
        .unwrap()
        .remove("placement_sha256");
    f.write_manifest();
    assert!(f.discover().is_err());
    f.target()["placement_sha256"] = json!([sha(b"stock placement")]);
    f.write_manifest();
    for name in [
        stock_name.to_owned(),
        companion.replace("end_prop_rocks", "anything"),
        companion.replace("bf1_end1", "bf1_other"),
    ] {
        assert!(target_kind(&name).is_err());
    }
    assert_eq!(target_kind(STATIC_MODELS[0]).unwrap(), Kind::Glb);
    std::fs::write(&placement, "moved stock placement").unwrap();
    let (mapping, report) = f.resolve().unwrap();
    assert!(mapping.is_empty());
    assert!(report.targets[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("placement"));
    std::fs::write(&placement, "stock placement").unwrap();
    std::fs::write(
        &original,
        mesh_with(|d| d["meshes"][0]["extras"]["sphere"] = json!([1, 2, 3, 4])),
    )
    .unwrap();
    let (mapping, report) = f.resolve().unwrap();
    assert!(mapping.is_empty());
    assert_eq!(report.counts.hash_mismatch, 1);
}

// ---------- the built game ----------

pub(super) fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    pak::collect(dir, "x")
        .unwrap()
        .into_iter()
        .map(|(n, p)| (n, std::fs::read(p).unwrap()))
        .collect()
}

/// What `game --write-pack` does for textures: mounts plus replacements.
pub(super) fn write_game(
    stub: &Path,
    out: &Path,
    mounts: &[(String, PathBuf)],
    list: Option<&Path>,
) {
    let mut entries = Vec::new();
    for (name, dir) in mounts {
        entries.extend(pak::collect(dir, name).unwrap());
    }
    if let Some(list) = list {
        pak::replace_sources(&mut entries, list).unwrap();
    }
    pak::write_pack_at(stub, out, &out.with_file_name(pak::PAK_NAME), &entries, 0).unwrap();
}

#[test]
fn archive_round_trip_restores_the_byte_identical_stock_game() {
    let f = Fixture::new("archive");
    std::fs::create_dir_all(f.root.join("missions")).unwrap();
    std::fs::write(f.root.join("missions/a.ron"), b"mission").unwrap();
    std::fs::write(f.baked.join("bf1_rhn2/other.ron"), b"other").unwrap();
    let stub = f.root.join("stub");
    std::fs::write(&stub, b"exe").unwrap();
    let stock_mounts = vec![
        ("assets_baked".to_owned(), f.baked.clone()),
        ("missions".to_owned(), f.root.join("missions")),
    ];
    let game = f.root.join("game").join("openbf");
    std::fs::create_dir_all(game.parent().unwrap()).unwrap();
    write_game(&stub, &game, &stock_mounts, None);
    let pak_path = game.with_file_name(pak::PAK_NAME);
    let stock_pak = std::fs::read(&pak_path).unwrap();

    // With no packs, setup adds nothing at all.
    let (packs, mut report) = discover(&f.root.join("none"), false, &|_| false).unwrap();
    let none = resolve(&packs, &mut report, &DirStock(f.baked.clone()), true).unwrap();
    let extras = apply::stage(
        &none,
        &report,
        &f.baked,
        &f.root.join("t0"),
        &f.root.join("c"),
        &|_| {},
        &no(),
    )
    .unwrap();
    assert!(extras.replacements.is_none() && extras.mounts.is_empty());

    // Apply the pack: the stock original rides along under visual_stock/.
    let (mapping, report) = f.resolve().unwrap();
    let temp = f.root.join("t1");
    std::fs::create_dir_all(&temp).unwrap();
    let extras = apply::stage(
        &mapping,
        &report,
        &f.baked,
        &temp,
        &f.root.join("c"),
        &|_| {},
        &no(),
    )
    .unwrap();
    let mut mounts = stock_mounts.clone();
    mounts.extend(extras.mounts);
    write_game(&stub, &game, &mounts, extras.replacements.as_deref());
    let stock = PakStock::new(pak::find_archive(&game).unwrap());
    assert_eq!(
        stock
            .archive()
            .read_entry(&format!("assets_baked/{NAME}"))
            .unwrap(),
        texture_with(2, 2, 90, 255)
    );
    assert_eq!(
        apply::applied(stock.archive()).unwrap(),
        apply::planned(&report)
    );
    // Matching against the built game sees the stock original.
    let (packs, mut again) = f.discover().unwrap();
    let from_pak = resolve(&packs, &mut again, &stock, true).unwrap();
    assert_eq!(apply::planned(&again), apply::planned(&report));
    assert_eq!(from_pak.len(), 1);

    // Unpacking gives back the stock folders exactly; packing them gives the stock archive.
    let unpacked = f.root.join("unpacked");
    let tops = apply::extract_stock(&stock, &unpacked, &AtomicBool::new(false)).unwrap();
    assert_eq!(tops, ["assets_baked", "missions"]);
    assert_eq!(files(&unpacked.join("assets_baked")), files(&f.baked));
    assert_eq!(
        files(&unpacked.join("missions")),
        files(&f.root.join("missions"))
    );
    drop(stock);
    let mounts: Vec<(String, PathBuf)> =
        tops.iter().map(|t| (t.clone(), unpacked.join(t))).collect();
    write_game(&stub, &game, &mounts, None);
    assert_eq!(std::fs::read(&pak_path).unwrap(), stock_pak);
}

#[test]
fn survey_reports_counts_toggles_and_pending_changes() {
    let f = Fixture::new("survey");
    let exe_dir = f.root.join("install");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let paths = crate::paths::LauncherPaths::from_exe(&exe_dir.join("openbf-launcher"), None);
    let packs = apply::packs_dir(&paths);
    std::fs::create_dir_all(packs.parent().unwrap()).unwrap();
    std::fs::rename(&f.lookup, &packs).unwrap();
    let none = BTreeSet::new();

    let s = apply::survey(&paths, &none);
    assert!(!s.game_built && !s.needs_apply);
    assert_eq!(s.rows.len(), 1);

    let stub = f.root.join("stub");
    std::fs::write(&stub, b"exe").unwrap();
    write_game(
        &stub,
        &paths.game_out,
        &[("assets_baked".to_owned(), f.baked.clone())],
        None,
    );
    let s = apply::survey(&paths, &none);
    assert!(s.game_built && s.needs_apply && !s.blocked);
    assert_eq!(
        (s.rows[0].installed, s.rows[0].missing, s.rows[0].mismatch),
        (1, 0, 0)
    );
    assert_eq!(s.applied_files, 0);

    let off = BTreeSet::from(["prepared pack".to_owned()]);
    let s = apply::survey(&paths, &off);
    assert!(!s.needs_apply);
    assert!(!s.rows[0].enabled);

    std::fs::write(packs.join("prepared pack/pack.json"), b"{").unwrap();
    let s = apply::survey(&paths, &none);
    assert!(s.blocked && s.error.is_none());
    assert!(s.rows[0].enabled && s.rows[0].error.as_deref().unwrap().contains("pack.json"));
}

#[test]
fn a_bad_manifest_keeps_every_pack_listed_and_can_be_switched_off() {
    let f = Fixture::new("survey_bad");
    let exe_dir = f.root.join("install");
    std::fs::create_dir_all(&exe_dir).unwrap();
    let paths = crate::paths::LauncherPaths::from_exe(&exe_dir.join("openbf-launcher"), None);
    let packs = apply::packs_dir(&paths);
    std::fs::create_dir_all(packs.parent().unwrap()).unwrap();
    std::fs::rename(&f.lookup, &packs).unwrap();
    // A second pack whose manifest repeats a key, beside the good one.
    let bad = packs.join("broken pack");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("wall.ktx2"), texture_with(2, 2, 40, 255)).unwrap();
    std::fs::write(bad.join("extra.txt"), b"notes").unwrap();
    std::fs::write(
        bad.join("pack.json"),
        r#"{"version":1,"version":1,"replacements":[]}"#,
    )
    .unwrap();
    let stub = f.root.join("stub");
    std::fs::write(&stub, b"exe").unwrap();
    write_game(
        &stub,
        &paths.game_out,
        &[("assets_baked".to_owned(), f.baked.clone())],
        None,
    );

    // Apply and setup stay strict.
    assert!(discover(&packs, false, &|_| false).is_err());

    let s = apply::survey(&paths, &BTreeSet::new());
    let names: Vec<_> = s.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["broken pack", "prepared pack"]);
    assert!(s.error.is_none() && s.blocked && !s.needs_apply);
    assert!(s.rows[0].enabled);
    let e = s.rows[0].error.as_deref().unwrap();
    assert!(e.contains("broken pack/pack.json"), "{e}");
    assert!(s.rows[1].error.is_none() && s.rows[1].installed == 1);
    assert_eq!(s.ignored, 0, "a failed pack reports no half-read extras");

    let off = BTreeSet::from(["broken pack".to_owned()]);
    let s = apply::survey(&paths, &off);
    assert!(!s.blocked && s.needs_apply);
    assert!(!s.rows[0].enabled && s.rows[0].error.is_none());
    assert!(discover(&packs, false, &|n| off.contains(n)).is_ok());
}

#[test]
fn applying_packs_keeps_the_build_stamp() {
    let f = Fixture::new("stamp");
    let game = f.root.join("game/openbf");
    std::fs::create_dir_all(game.parent().unwrap()).unwrap();
    let stamp = game.with_file_name(apply::BUILD_STAMP);
    std::fs::write(&stamp, b"{\"data_key\":\"k\"}").unwrap();
    // The game writer drops the stamp while it swaps files.
    let drop_stamp = || Ok(std::fs::remove_file(&stamp)?);
    apply::keep_build_stamp(&game, drop_stamp).unwrap();
    assert_eq!(std::fs::read(&stamp).unwrap(), b"{\"data_key\":\"k\"}");
    // A failed re-pack leaves no stamp, so the game reads as needing a rebuild.
    let fail = || -> Result<()> {
        std::fs::remove_file(&stamp)?;
        anyhow::bail!("writer failed")
    };
    assert!(apply::keep_build_stamp(&game, fail).is_err());
    assert!(!stamp.exists());
    // No stamp before (a source checkout): none after.
    apply::keep_build_stamp(&game, || Ok(())).unwrap();
    assert!(!stamp.exists());
}

#[test]
fn strict_json_matches_python() {
    use formats::{json_bytes, json_text, py_eq, truthy};
    assert!(json_text(r#"{"a":1,"a":2}"#).is_err());
    assert!(json_text("NaN").is_err());
    assert!(json_text("\u{feff}{}").is_err());
    assert!(json_bytes(b"\xef\xbb\xbf{}").is_ok());
    assert!(py_eq(&json!(1), &json!(1.0)));
    assert!(py_eq(&json!(true), &json!(1)));
    assert!(!py_eq(&json!("1"), &json!(1)));
    assert!(py_eq(&json!({"a": [1, 2.0]}), &json!({"a": [1.0, 2]})));
    assert!(!truthy(&json!(0.0)) && !truthy(&json!([])) && truthy(&json!("x")));
}

/// Parity with the old scripts/visual_packs.py over a real pack folder and bake.
/// Run with OPENBF_PACK_PARITY="<lookup>|<assets_baked>|<out.json>" and --ignored.
#[test]
#[ignore]
fn parity_with_python_over_real_packs() {
    let spec = std::env::var("OPENBF_PACK_PARITY").expect("OPENBF_PACK_PARITY");
    let parts: Vec<&str> = spec.split('|').collect();
    let started = std::time::Instant::now();
    let mut out = serde_json::Map::new();
    match discover(Path::new(parts[0]), true, &|_| false) {
        Err(e) => {
            out.insert("error".into(), json!(format!("{e:#}")));
        }
        Ok((packs, mut report)) => {
            out.insert(
                "packs".into(),
                json!(packs.iter().map(|p| &p.name).collect::<Vec<_>>()),
            );
            let r = resolve(
                &packs,
                &mut report,
                &DirStock(PathBuf::from(parts[1])),
                true,
            );
            out.insert("error".into(), json!(r.err().map(|e| format!("{e:#}"))));
            let targets: Vec<Value> = report
                .targets
                .iter()
                .map(
                    |t| json!({"pack": t.pack, "file": t.file, "path": t.path, "status": t.status}),
                )
                .collect();
            out.insert("targets".into(), json!(targets));
            out.insert("ignored".into(), json!(report.ignored));
            out.insert("warnings".into(), json!(report.warnings));
            out.insert("counts".into(), json!(report.counts));
        }
    }
    out.insert("seconds".into(), json!(started.elapsed().as_secs_f64()));
    std::fs::write(parts[2], serde_json::to_vec_pretty(&out).unwrap()).unwrap();
}

struct PrintSink;
impl crate::pipeline::ProgressSink for PrintSink {
    fn on_step(&self, _index: u8, _total: u8, _label: &str) {}
    fn on_line(&self, line: &str) {
        println!("{line}");
    }
}

/// The Apply packs job with the real game writer: stock build, apply, no-op
/// re-apply, then every pack off gives back the byte-identical stock archive.
/// Run with OPENBF_PACK_E2E="<game binary>|<assets_baked>|<packs>|<work dir>" and --ignored.
#[cfg(unix)]
#[test]
#[ignore]
fn apply_end_to_end_with_the_game_writer() {
    use std::sync::{Arc, Mutex};
    let spec = std::env::var("OPENBF_PACK_E2E").expect("OPENBF_PACK_E2E");
    let p: Vec<PathBuf> = spec.split('|').map(PathBuf::from).collect();
    let (game, bake, packs, work) = (&p[0], &p[1], &p[2], &p[3]);
    let _ = std::fs::remove_dir_all(work);
    let exe_dir = work.join("install");
    std::fs::create_dir_all(&exe_dir).unwrap();
    std::fs::copy(game, exe_dir.join("game")).unwrap();
    let paths = crate::paths::LauncherPaths::from_exe(&exe_dir.join("openbf-launcher"), None);
    std::fs::create_dir_all(&paths.data_dir).unwrap();
    std::os::unix::fs::symlink(packs, apply::packs_dir(&paths)).unwrap();
    let sink: Arc<dyn crate::pipeline::ProgressSink> = Arc::new(PrintSink);
    let job = || {
        (
            Arc::new(AtomicBool::new(false)),
            Arc::new(Mutex::new(Vec::new())) as crate::pipeline::ActiveChildren,
        )
    };
    let pak_path = paths.game_out.with_file_name(pak::PAK_NAME);
    let pak_sha = || digest_file(&pak_path).unwrap();

    // The stock game, as setup writes it with no packs.
    let (cancel, children) = job();
    let ctx = crate::pipeline::ExecCtx::for_job(cancel, children, Arc::clone(&sink), 1);
    let tmp = work.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    crate::pipeline::pack_split_game(
        &ctx,
        &exe_dir.join("game"),
        &paths.game_out,
        &[("assets_baked".to_owned(), bake.clone())],
        None,
        &tmp,
    )
    .unwrap();
    let stock_sha = pak_sha();
    let mut config = crate::config::LauncherConfig::default();
    let s = apply::survey(&paths, &config.disabled_visual_packs);
    println!(
        "survey before: needs_apply {} blocked {} rows {}",
        s.needs_apply,
        s.blocked,
        s.rows.len()
    );
    assert!(s.needs_apply && !s.blocked);

    let (cancel, children) = job();
    apply::run_apply(&paths, &config, cancel, children, Arc::clone(&sink)).unwrap();
    let applied_sha = pak_sha();
    assert_ne!(applied_sha, stock_sha);
    let archive = pak::find_archive(&paths.game_out).unwrap();
    let applied = apply::applied(&archive).unwrap();
    assert!(!applied.is_empty());
    for (name, payload) in &applied {
        let entry = archive.read_entry(name).unwrap();
        if entry.get(12..16) == Some(&super::hd::VK_BC7_SRGB.to_le_bytes()[..]) {
            // An HD replacement, stored as BC7: still a valid pack texture.
            ktx2(&entry).unwrap();
        } else {
            assert_eq!(&digest_bytes(&entry), payload, "{name}");
        }
        if let Some(rel) = name.strip_prefix("assets_baked/") {
            if !presentation_models().contains_key(rel) {
                let original = archive.read_entry(&format!("visual_stock/{name}")).unwrap();
                assert_eq!(original, std::fs::read(bake.join(rel)).unwrap(), "{name}");
            }
        }
    }
    drop(archive);
    let s = apply::survey(&paths, &config.disabled_visual_packs);
    println!(
        "survey after: needs_apply {} applied_files {}",
        s.needs_apply, s.applied_files
    );
    assert!(!s.needs_apply && s.applied_files == applied.len());

    // Applying again changes nothing.
    let (cancel, children) = job();
    apply::run_apply(&paths, &config, cancel, children, Arc::clone(&sink)).unwrap();
    assert_eq!(pak_sha(), applied_sha);

    // Every pack off: the stock archive, byte for byte.
    config.disabled_visual_packs = s.rows.iter().map(|r| r.name.clone()).collect();
    let (cancel, children) = job();
    apply::run_apply(&paths, &config, cancel, children, Arc::clone(&sink)).unwrap();
    assert_eq!(pak_sha(), stock_sha);
    println!("stock archive restored byte-identical: {stock_sha}");
    println!("applied files: {}", applied.len());
}
