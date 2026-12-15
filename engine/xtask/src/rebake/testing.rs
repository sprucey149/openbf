//! Synthetic inputs for the rebake tests: real disc and LVL structure, no
//! game data (the old scripts/tests/test_input_scan.py fixtures).

use std::path::{Path, PathBuf};

pub const SECTOR: usize = 2048;

/// A folder under the system temp dir, empty, removed when dropped.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("xtask_rebake_{name}_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // macOS temp lives under /var, a symlink to /private/var; the output
        // guards refuse symlinked ancestors, so use the real path.
        Self(std::fs::canonicalize(&dir).unwrap_or(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out.resize(out.len() + (4 - body.len() % 4) % 4, 0);
    out
}

pub fn ucfb(children: &[Vec<u8>]) -> Vec<u8> {
    chunk(b"ucfb", &children.concat())
}

/// One model and one texture, in the structure each platform really has.
pub fn lvl(platform: &str) -> Vec<u8> {
    let texture: &[&[u8; 4]] = match platform {
        "ps2" => &[b"INFO", b"pal_", b"BODY"],
        "xbox" => &[b"INFO", b"BODY"],
        _ => &[b"INFO", b"FMT_"],
    };
    let segment: &[u8; 4] = if platform == "ps2" { b"_PS2" } else { b"VBUF" };
    let tex: Vec<u8> = texture.iter().flat_map(|t| chunk(t, &[0; 4])).collect();
    ucfb(&[
        chunk(b"tex_", &tex),
        chunk(b"modl", &chunk(b"segm", &chunk(segment, &[0; 4]))),
    ])
}

/// Write an executable script at `path`. A child cp writes it, so this
/// process never holds it open for writing. Otherwise a fork by another
/// test thread can inherit that handle, and running the script then fails
/// with "text file busy" (ETXTBSY).
#[cfg(unix)]
pub fn write_exe(path: &Path, data: &[u8]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let name = path.file_name().unwrap().to_string_lossy();
    let src = write(&path.with_file_name(format!(".{name}.src")), data);
    let ok = std::process::Command::new("cp")
        .arg(&src)
        .arg(path)
        .status()
        .unwrap()
        .success();
    assert!(ok, "cp {}", path.display());
    std::fs::remove_file(&src).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

/// Write `data` at `path`, making its folders.
pub fn write(path: &Path, data: &[u8]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
    path.to_path_buf()
}

/// A whole game's LVLs at the top of `root` (MISSION.LVL as every real copy
/// has it).
pub fn tree(root: &Path, game: &str, platform: &str) -> PathBuf {
    write(&root.join("CORE.LVL"), &ucfb(&[]));
    write(&root.join("MISSION.LVL"), &ucfb(&[]));
    let file = if game == "bf1" {
        "COMMON/ENG/COMMON.LVL"
    } else {
        "INGAME.LVL"
    };
    write(&root.join(file), &lvl(platform));
    if game == "bf2" {
        write(&root.join("SHELL.LVL"), &ucfb(&[]));
    }
    root.to_path_buf()
}

fn iso_record(name: &str, lba: u32, size: u32, directory: bool) -> Vec<u8> {
    let name = name.as_bytes();
    let len = 33 + name.len() + usize::from(name.len().is_multiple_of(2));
    let mut data = vec![0u8; len];
    data[0] = len as u8;
    data[2..6].copy_from_slice(&lba.to_le_bytes());
    data[10..14].copy_from_slice(&size.to_le_bytes());
    data[25] = if directory { 2 } else { 0 };
    data[32] = name.len() as u8;
    data[33..33 + name.len()].copy_from_slice(name);
    data
}

/// A real ISO9660 directory: system ID, ELF and data tree of the game.
pub fn iso_image(path: &Path, game: &str, system: &str) -> PathBuf {
    let elf = if game == "bf1" {
        "SWBFRONT.ELF"
    } else {
        "SWBFRNT2.ELF"
    };
    let mut data = vec![0u8; 26 * SECTOR];
    let pvd = 16 * SECTOR;
    data[pvd..pvd + 7].copy_from_slice(b"\x01CD001\x01");
    let mut id = [b' '; 32];
    id[..system.len()].copy_from_slice(system.as_bytes());
    data[pvd + 8..pvd + 40].copy_from_slice(&id);
    data[pvd + 158..pvd + 162].copy_from_slice(&20u32.to_le_bytes());
    data[pvd + 166..pvd + 170].copy_from_slice(&(SECTOR as u32).to_le_bytes());
    let mut put = |lba: usize, records: Vec<Vec<u8>>| {
        let blob = records.concat();
        data[lba * SECTOR..lba * SECTOR + blob.len()].copy_from_slice(&blob);
    };
    put(
        20,
        vec![
            iso_record("DATA", 21, 2048, true),
            iso_record("SYSTEM.CNF;1", 25, 1, false),
            iso_record(&format!("{elf};1"), 25, 1, false),
        ],
    );
    put(21, vec![iso_record("_LVL_PS2", 22, 2048, true)]);
    if game == "bf2" {
        put(
            22,
            ["CORE.LVL", "INGAME.LVL", "SHELL.LVL"]
                .iter()
                .map(|n| iso_record(&format!("{n};1"), 25, 1, false))
                .collect(),
        );
    } else {
        put(
            22,
            vec![
                iso_record("COMMON", 23, 2048, true),
                iso_record("CORE.LVL;1", 25, 1, false),
            ],
        );
        put(23, vec![iso_record("ENG", 24, 2048, true)]);
        put(24, vec![iso_record("COMMON.LVL;1", 25, 1, false)]);
    }
    write(path, &data)
}

/// Entries as a right-leaning XDVDFS tree: (name, sector, size, directory).
fn xdvdfs_table(entries: &[(&str, u32, u32, bool)]) -> Vec<u8> {
    let mut table = Vec::new();
    for (index, (name, sector, size, directory)) in entries.iter().enumerate() {
        let mut record = Vec::new();
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&sector.to_le_bytes());
        record.extend_from_slice(&size.to_le_bytes());
        record.push(if *directory { 0x10 } else { 0x20 });
        record.push(name.len() as u8);
        record.extend_from_slice(name.as_bytes());
        record.resize(record.len() + (4 - record.len() % 4) % 4, 0xff);
        if index + 1 < entries.len() {
            let right = ((table.len() + record.len()) / 4) as u16;
            record[2..4].copy_from_slice(&right.to_le_bytes());
        }
        table.extend(record);
    }
    table
}

/// A real XDVDFS volume, trimmed (as a .xiso is), after an ISO9660
/// descriptor with an empty system ID.
pub fn xbox_image(path: &Path, game: &str) -> PathBuf {
    let root = xdvdfs_table(&[("Data", 301, 2048, true), ("default.xbe", 400, 4, false)]);
    let data_dir = xdvdfs_table(&[("_LVL_XBOX", 302, 2048, true)]);
    let mut parts: Vec<(usize, Vec<u8>)> = Vec::new();
    if game == "bf2" {
        parts.push((
            302,
            xdvdfs_table(&[("core.lvl", 400, 4, false), ("ingame.lvl", 400, 4, false)]),
        ));
    } else {
        parts.push((
            302,
            xdvdfs_table(&[("core.lvl", 400, 4, false), ("Common", 303, 2048, true)]),
        ));
        parts.push((303, xdvdfs_table(&[("ENG", 304, 2048, true)])));
        parts.push((304, xdvdfs_table(&[("common.lvl", 400, 4, false)])));
    }
    let mut data = vec![0u8; 401 * SECTOR];
    let mut put = |at: usize, blob: &[u8]| data[at..at + blob.len()].copy_from_slice(blob);
    let mut pvd = b"\x01CD001\x01".to_vec();
    pvd.resize(2048, 0);
    put(16 * SECTOR, &pvd);
    let mut head = b"MICROSOFT*XBOX*MEDIA".to_vec();
    head.extend_from_slice(&300u32.to_le_bytes());
    head.extend_from_slice(&(root.len() as u32).to_le_bytes());
    put(32 * SECTOR, &head);
    put(300 * SECTOR, &root);
    put(301 * SECTOR, &data_dir);
    for (sector, blob) in &parts {
        put(sector * SECTOR, blob);
    }
    put(400 * SECTOR, b"data");
    write(path, &data)
}

/// A PE header: enough to tell the 32-bit original releases from a 64-bit one.
pub fn windows_program(path: &Path, machine: u16) -> PathBuf {
    let mut data = vec![0u8; 512];
    data[..2].copy_from_slice(b"MZ");
    data[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    data[0x80..0x84].copy_from_slice(b"PE\0\0");
    data[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    write(path, &data)
}

/// A PC install with its program and movies; returns its _LVL_PC folder.
pub fn pc_install(root: &Path, game: &str) -> PathBuf {
    let lvl = tree(&root.join("GameData/Data/_LVL_PC"), game, "pc");
    windows_program(&root.join("GameData/game.exe"), 0x14c);
    write(&root.join("Movies/huge.bik"), b"movie");
    lvl
}

fn entity(name: &str) -> Vec<u8> {
    let mut ty = name.as_bytes().to_vec();
    ty.push(0);
    chunk(
        b"entc",
        &[chunk(b"BASE", b"soldier\0"), chunk(b"TYPE", &ty)].concat(),
    )
}

/// A DLC heroes' side LVL with `geometry` (`VBUF` for PC, `_PS2`).
pub fn hero_lvl(heroes: &[&str], geometry: &[u8; 4]) -> Vec<u8> {
    let model = chunk(b"modl", &chunk(b"segm", &chunk(geometry, &[0; 4])));
    let mut level = vec![0u8; 8];
    for hero in heroes {
        level.extend(entity(hero));
    }
    level.extend(model);
    ucfb(&[
        chunk(b"tex_", &chunk(b"INFO", &[0; 4])),
        chunk(b"lvl_", &level),
    ])
}

pub const HEROES: [&str; 2] = ["dlc_hero_fisto", "dlc_hero_ventress"];

/// The layout that really ships: an addon script over a _LVL_PC folder
/// with its own core.lvl, the side file named so that its name tells
/// nothing.
pub fn dlc_folder(root: &Path, heroes: &[&str], geometry: &[u8; 4]) -> PathBuf {
    let script = ucfb(&[chunk(
        b"scr_",
        &[chunk(b"NAME", b"addme\0"), chunk(b"INFO", b"\0")].concat(),
    )]);
    write(&root.join("addme.script"), &script);
    let data = root.join("data/_LVL_PC");
    write(&data.join("core.lvl"), &ucfb(&[]));
    write(&data.join("SIDE/x.lvl"), &hero_lvl(heroes, geometry));
    root.to_path_buf()
}

/// The PS2 sides' LVL names a map and side bake reads.
pub fn donors(root: &Path) {
    write(&root.join("bes/bes1.lvl"), b"");
    write(&root.join("mus/mus1.lvl"), b"");
    for side in ["all", "imp", "rep", "cis"] {
        write(&root.join(format!("side/{side}.lvl")), b"");
    }
}
