//! Offline bake tool: ISO/LVL -> glTF/KTX2/OGG/RON.
//!
//! `map`, `common`, `soldier`, `weapon` and `vehicle` take an optional trailing PC-format
//! LVL: eligible larger PC textures become optional tier-2 siblings beside
//! the PS2 base (see `bake::tier`). Omit it and the bake is PS2-only.
//!
//! Run `bake` with no arguments for the full usage table (tex-dump, pc-tex,
//! xbox, xbox-prints, map, common, classes, loadscreen, sounds, sound-names, global-sound, beep,
//! specular, omniproj, pc-spec-cube, soldier, weapon, vehicle, effects, locl, fonts). scripts/rebake.sh runs all of them
//! over the extracted discs; `extract-iso` makes those (the launcher's setup). `format-versions` prints the version of
//! each output group (`bake::versions`), which the launcher's setup keys its bake reuse on.

use anyhow::{bail, Context, Result};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

/// Every file under the disc's `DATA/_LVL_PS2/` but its FMV (`MOVIES/`, 1-1.2
/// GB a disc) to `<out>/DATA/_LVL_PS2/...` (card PACK: the user's own ISO is
/// the only input) - save [`KEPT_MOVIES`], which the shell bake reads - and the
/// game's executable to `<out>/`. A file already there at the same size is left
/// alone, so a second run writes nothing.
/// The movies the port plays: BF2's shell background (card BSHLA, 260 MB;
/// `bake shell`).
const KEPT_MOVIES: [&str; 1] = ["DATA/_LVL_PS2/MOVIES/SHELL.MVS"];

/// The disc files `extract-iso` writes: the data tree, and the game's executable,
/// which `bake::foliage::elf_for` looks for above the tree.
fn extracted_from_disc(path: &str) -> bool {
    bake::foliage::is_game_elf(path)
        || (path.starts_with("DATA/_LVL_PS2/")
            && (!path.starts_with("DATA/_LVL_PS2/MOVIES/")
                || KEPT_MOVIES.iter().any(|m| path.eq_ignore_ascii_case(m))))
}

fn extract_iso(iso: &str, out: &str) -> Result<()> {
    let f = std::fs::File::open(iso).with_context(|| iso.to_string())?;
    let mut disc = mungefs::iso::Iso::open(std::io::BufReader::new(f))
        .map_err(|e| anyhow::anyhow!("{iso}: not an ISO9660 image ({e})"))?;
    let want: Vec<usize> = (0..disc.files.len())
        .filter(|&i| extracted_from_disc(&disc.files[i].path))
        .collect();
    if !want
        .iter()
        .any(|&i| disc.files[i].path.starts_with("DATA/_LVL_PS2/"))
    {
        bail!("{iso}: no DATA/_LVL_PS2 directory (not a PS2 Battlefront disc?)");
    }
    let (mut wrote, mut kept, mut bytes) = (0, 0, 0u64);
    for i in want {
        let rel = disc.files[i].path.clone();
        if rel
            .split('/')
            .any(|c| c.is_empty() || c == "." || c == "..")
        {
            bail!("{iso}: refusing the path {rel:?}");
        }
        let dst = Path::new(out).join(&rel);
        let size = disc.files[i].size as u64;
        if std::fs::metadata(&dst).is_ok_and(|m| m.len() == size) {
            kept += 1;
            continue;
        }
        let entry = mungefs::iso::IsoFile {
            path: rel.clone(),
            lba: disc.files[i].lba,
            size: disc.files[i].size,
        };
        let data = disc
            .read_file(&entry)
            .map_err(|e| anyhow::anyhow!("{rel}: {e}"))?;
        std::fs::create_dir_all(dst.parent().unwrap())?;
        std::fs::write(&dst, &data).with_context(|| dst.display().to_string())?;
        wrote += 1;
        bytes += size;
    }
    println!(
        "extract-iso {iso}: {wrote} files written ({} MB), {kept} already there -> {out}",
        bytes >> 20
    );
    Ok(())
}

fn extract_xiso(iso: &str, out: &str) -> Result<()> {
    let (wrote, kept, bytes) = bake::xbox::extract(Path::new(iso), Path::new(out))?;
    println!(
        "extract-xiso {iso}: {wrote} files written ({} MB), {kept} already there -> {out}",
        bytes >> 20
    );
    Ok(())
}

/// `bake xbox <disc.iso|data root> <outdir> [--ps2 <data root>] [--maps a,b]
/// [--allow-gameplay-drift]`.
fn xbox(args: &[String]) -> Result<()> {
    let mut options = bake::xbox::Options {
        source: ci(&args[0]).into(),
        out: args[1].clone().into(),
        ps2: None,
        only: None,
        allow_gameplay_drift: false,
    };
    let mut rest = args[2..].iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--ps2" => {
                let v = rest.next().context("--ps2 needs a data root")?;
                options.ps2 = Some(ci(v).into());
            }
            "--maps" => {
                let v = rest.next().context("--maps needs a comma list")?;
                options.only = Some(v.split(',').map(str::to_owned).collect());
            }
            "--allow-gameplay-drift" => options.allow_gameplay_drift = true,
            other => bail!("bake xbox: unknown option {other:?}"),
        }
    }
    let report = bake::xbox::bake_xbox(&options)?;
    for m in &report.maps {
        println!(
            "xbox {}: gameplay from {}, drift {:?}, {} textures, {} with a larger copy",
            m.key, m.gameplay, m.drift, m.textures, m.tier2
        );
    }
    Ok(())
}

/// `bake check-foliage <assets_baked> [--warn <bf1|bf2>]...`: fail a bake that lost its
/// terrain foliage. `--warn` names a game whose gameplay is not the PS2's: what it lost
/// is reported, and passes. The other game is still held to the counts.
fn check_foliage(args: &[String]) -> Result<()> {
    let excuse = foliage_excuses(&args[1..])?;
    let report = bake::xbox::check_foliage(Path::new(&args[0]), &excuse)?;
    println!("{}", report.summary());
    for line in &report.differ {
        println!("WARNING: foliage differs from the PS2's on {line}");
    }
    for line in &report.excused {
        println!("WARNING: foliage lost on {line}");
    }
    for line in &report.lost {
        println!("ERROR: foliage lost on {line}");
    }
    if !report.lost.is_empty() {
        bail!(
            "{} map(s) lost their terrain foliage. The bake could not place it: extract the disc again \
             (`bake extract-iso`) and bake those maps again",
            report.lost.len()
        );
    }
    Ok(())
}

fn foliage_excuses(args: &[String]) -> Result<Vec<String>> {
    let mut excuse = Vec::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match (flag.as_str(), rest.next().map(String::as_str)) {
            ("--warn", Some(game @ ("bf1" | "bf2"))) => excuse.push(game.to_owned()),
            _ => bail!("bake check-foliage: expected `--warn bf1` or `--warn bf2`, not {flag:?}"),
        }
    }
    Ok(excuse)
}

/// Split a `--only a,b` pair off a subcommand's trailing arguments: the
/// classes `bake classes` and `bake vehicle` keep, with what they reach
/// (`bake::classes::class_closure`).
fn only_classes(args: &[String]) -> Result<(Vec<String>, Option<Vec<String>>)> {
    let mut rest = Vec::new();
    let mut only = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--only" {
            let list = it
                .next()
                .ok_or_else(|| anyhow::anyhow!("--only needs a comma-separated class list"))?;
            let names: Vec<String> = list
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .collect();
            if names.is_empty() || only.is_some() {
                return Err(anyhow::anyhow!("--only needs one non-empty class list"));
            }
            only = Some(names);
        } else {
            rest.push(a.clone());
        }
    }
    Ok((rest, only))
}

fn ci(s: &str) -> String {
    bake::resolve_ci(s)
}

fn ci_csv(s: &str) -> String {
    s.split(',')
        .map(bake::resolve_ci)
        .collect::<Vec<_>>()
        .join(",")
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("dlc-heroes") if args.len() == 5 || args.len() == 6 => {
            let pc = args.get(5).map(|s| ci(s));
            let result = bake::dlc::bake(
                Path::new(&ci(&args[2])),
                Path::new(&ci(&args[3])),
                Path::new(&args[4]),
                pc.as_deref().map(Path::new),
            )?;
            println!("baked {} optional DLC heroes", result.heroes.len());
            Ok(())
        }
        Some("dlc-sounds") if args.len() == 5 => {
            let sounds = bake::dlc::bake_sounds(
                Path::new(&ci(&args[2])),
                Path::new(&ci(&args[3])),
                Path::new(&args[4]),
            )?;
            println!("baked {sounds} DLC hero sounds");
            Ok(())
        }
        Some(extensions::mods::BAKE_CONVERTER_ID_ARG) if args.len() == 2 => {
            println!("{}", extensions::mods::MOD_CONVERTER_ID);
            Ok(())
        }
        Some("format-versions") if args.len() == 2 => {
            println!("{}", bake::versions::format_versions_json());
            Ok(())
        }
        Some("extract-iso") if args.len() == 4 => extract_iso(&ci(&args[2]), &args[3]),
        Some("extract-xiso") if args.len() == 4 => extract_xiso(&ci(&args[2]), &args[3]),
        Some("xbox") if args.len() >= 4 => xbox(&args[2..]),
        Some("check-foliage") if args.len() >= 3 => check_foliage(&args[2..]),
        Some("xbox-prints") if args.len() >= 5 => {
            let roots: Vec<std::path::PathBuf> = args[2..args.len() - 2]
                .iter()
                .map(|r| ci(r).into())
                .collect();
            bake::xbox::write_prints(
                &roots,
                Path::new(&args[args.len() - 2]),
                Path::new(&args[args.len() - 1]),
            )
        }
        Some("heroes") if args.len() == 4 => {
            let p2 = ci(&args[2]);
            let result = bake::heroes::bake_heroes(Path::new(&p2), Path::new(&args[3]))?;
            println!(
                "baked {} BF2 hero classes: {} bodies, {} weapon/HUD models, {} extra textures",
                result.heroes.len(),
                result.soldiers.len(),
                result.weapons.len(),
                result.textures.len()
            );
            Ok(())
        }
        Some("combos") if args.len() == 4 => {
            bake::combo::bake_combos(&ci(&args[2]), &args[3])?;
            Ok(())
        }
        Some("tex-dump") if args.len() == 4 => tex_dump(&ci(&args[2]), &args[3]),
        Some("pc-tex") if args.len() == 4 => pc_tex(&ci(&args[2]), &args[3]),
        Some("soldier") if (5..=7).contains(&args.len()) => {
            let lvl = ci(&args[2]);
            let anims = args.get(5).map(|s| ci(s));
            let pc = args.get(6).map(|s| ci(s));
            for model in args[3].split(',') {
                let b = bake::soldier::bake_soldier_anims(
                    &lvl,
                    model,
                    anims.as_deref(),
                    &args[4],
                    pc.as_deref(),
                )?;
                println!(
                    "baked soldier {}: {} bones, {} verts, {} tris, {} clips (missing {:?}), textures {:?}, cloths {:?}, extents {:?}..{:?} -> {}/soldiers",
                    b.name, b.bones, b.vertices, b.triangles, b.clips, b.missing_clips, b.textures, b.cloths, b.aabb.0, b.aabb.1, args[4]
                );
            }
            Ok(())
        }
        Some("droid-chunks")
            if args.get(2).is_some_and(|a| a == "--bf2-only") && matches!(args.len(), 5 | 6) =>
        {
            let pc = args.get(5).map(|s| ci(s));
            bake::droid_chunks::bake_bf2_only(&ci(&args[3]), Path::new(&args[4]), pc.as_deref())
        }
        Some("droid-chunks") if args.len() == 6 || args.len() == 7 => {
            let pc = args.get(6).map(|s| ci(s));
            bake::droid_chunks::bake(
                &ci(&args[2]),
                &ci(&args[3]),
                &ci(&args[4]),
                Path::new(&args[5]),
                pc.as_deref(),
            )
        }
        Some("fpm") if args.len() >= 5 => {
            // `--donor <root>`, each before the LVLs: another copy's data root.
            let mut rest = args[4..].iter();
            let mut donors = Vec::new();
            let mut lvls = Vec::new();
            while let Some(arg) = rest.next() {
                if arg == "--donor" {
                    donors.push(ci(rest.next().context("--donor needs a data root")?));
                } else {
                    lvls.push(ci(arg));
                }
            }
            bake::fpm::bake_fpms(&lvls, &ci(&args[2]), &args[3], &donors)
        }
        Some("weapon") if args.len() == 5 || args.len() == 6 => {
            let lvl = ci_csv(&args[2]);
            let pc = args.get(5).map(|s| ci(s));
            for model in args[3].split(',') {
                let w = bake::soldier::bake_weapon(&lvl, model, &args[4], pc.as_deref())?;
                println!(
                    "baked weapon {}: {} verts, {} tris, {} skel nodes, textures {:?} -> {}/weapons",
                    w.name, w.vertices, w.triangles, w.nodes, w.textures, args[4]
                );
            }
            Ok(())
        }
        Some("pc-first-person") if args.len() == 4 => {
            let count =
                bake::fpm::bake_pc_first_person_weapons(Path::new(&ci(&args[2])), &args[3])?;
            println!("baked {count} PC first-person weapon models -> {}", args[3]);
            Ok(())
        }
        Some("shadows") if args.len() == 4 => {
            let count = bake::shadow::bake(Path::new(&ci(&args[2])), Path::new(&args[3]))?;
            println!("baked {count} BF1 shadow models -> {}", args[3]);
            Ok(())
        }
        Some("vehicle") if (4..=7).contains(&args.len()) => {
            let (rest, only) = only_classes(&args[4..])?;
            if rest.len() > 1 {
                return Err(anyhow::anyhow!("bake vehicle: one PC side LVL at most"));
            }
            let pc = rest.first().map(|s| ci(s));
            let v = bake::vehicle::bake_vehicles_only(
                &ci(&args[2]),
                &args[3],
                pc.as_deref(),
                only.as_deref(),
            )?;
            println!(
                "baked vehicles '{}': {} classes, {} geometries, {} models, {} textures, {} collision rows -> {}",
                v.source,
                v.vehicles.len(),
                v.geometries.len(),
                v.models.len(),
                v.textures.len(),
                v.collision.len(),
                args[3]
            );
            Ok(())
        }
        Some("beep") if args.len() == 4 => {
            let p2 = ci(&args[2]);
            let core = std::fs::read(&p2).with_context(|| args[2].clone())?;
            let b = bake::beep::bake_beep_with_path(Some(Path::new(&p2)), &core, &args[3])?;
            println!(
                "baked {} beep renders to {} (ogg: {})",
                b.outputs.len(),
                args[3],
                b.ogg_written
            );
            Ok(())
        }
        Some("common") if args.len() == 4 || args.len() == 5 => {
            let pc = args.get(4).map(|s| ci(s));
            let c = bake::map::bake_common(&ci(&args[2]), &args[3], pc.as_deref())?;
            println!(
                "baked common '{}': {} models, {} textures, {} classes -> {}",
                c.source,
                c.models.len(),
                c.textures.len(),
                c.classes.len(),
                args[3]
            );
            Ok(())
        }
        Some("effects")
            if (args.len() == 5 || (args.len() == 6 && args[5] == "--shields"))
                && matches!(args[4].as_str(), "bf1" | "bf2") =>
        {
            let set = if args.len() == 6 {
                bake::effects::bake_side_shielded(&ci(&args[2]), &args[3], &args[4])?
            } else {
                bake::effects::bake_side(&ci(&args[2]), &args[3], &args[4])?
            };
            println!(
                "baked side effects '{}': {} effect(s) -> {}",
                args[2],
                set.map_or(0, |s| s.effects.len()),
                args[3]
            );
            Ok(())
        }
        Some("map-icons") if args.len() >= 4 => {
            let sides: Vec<std::path::PathBuf> = args[3..].iter().map(|p| ci(p).into()).collect();
            let icons = bake::map_icons::bake(&sides, Path::new(&args[2]))?;
            println!(
                "baked {} side minimap sheets -> {}/textures",
                icons.len(),
                args[2]
            );
            Ok(())
        }
        Some("xbox-icons") if args.len() == 4 => {
            let n = bake::xbox_icons::bake_xbox_icons(&ci(&args[2]), &args[3])?;
            println!("baked {n} Xbox button icon(s) -> {}/textures", args[3]);
            Ok(())
        }
        Some("ui-art") if args.len() >= 4 => {
            let donors: Vec<std::path::PathBuf> = args[4..].iter().map(|p| ci(p).into()).collect();
            let count = bake::hud::bake_native_art(
                std::path::Path::new(&ci(&args[2])),
                std::path::Path::new(&args[3]),
                &donors,
            )?;
            println!("baked {count} native UI sheets -> {}", args[3]);
            Ok(())
        }
        Some("fonts") if args.len() >= 5 => {
            let p2 = ci(&args[2]);
            let mut donors = Vec::new();
            let mut menu_core = None;
            let mut rest = args[5..].iter();
            while let Some(arg) = rest.next() {
                if arg == "--menu-font-core" {
                    anyhow::ensure!(menu_core.is_none(), "--menu-font-core specified twice");
                    menu_core = Some(std::path::PathBuf::from(ci(rest
                        .next()
                        .context("--menu-font-core needs a local PS2 BF2 CORE.LVL")?)));
                } else {
                    donors.push(std::path::PathBuf::from(ci(arg)));
                }
            }
            let fonts = bake::hud::bake_fonts_with_menu_source(
                std::path::Path::new(&p2),
                std::path::Path::new(&args[3]),
                &args[4],
                &donors,
                menu_core.as_deref(),
            )?;
            println!("baked {} font(s) -> {}/fonts", fonts.len(), args[3]);
            Ok(())
        }
        Some("locl") if args.len() == 4 => {
            let l = bake::hud::bake_locl(&ci(&args[2]), &args[3])?;
            println!(
                "baked {} {} text entries -> {}/locl",
                l.entries.len(),
                l.language,
                args[3]
            );
            Ok(())
        }
        Some("specular") if args.len() == 4 => {
            bake::spec::bake_table(&ci(&args[2]), &args[3])?;
            println!("baked the specular table -> {}/specular.ktx2", args[3]);
            Ok(())
        }
        Some("omniproj") if args.len() == 4 => {
            let name = bake::spec::OMNIPROJ_NAME;
            bake::spec::bake_core_texture(&ci(&args[2]), name, &args[3])?;
            println!("baked the terrain light texture -> {}/{name}.ktx2", args[3]);
            Ok(())
        }
        Some("pc-spec-cube") if args.len() == 4 => {
            let out = Path::new(&args[3]).join(bake::bump::CUBE_FILE);
            if args[2].is_empty() {
                match std::fs::remove_file(&out) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
                println!("no PC core.lvl: the PC bump specular pass draws nothing");
            } else {
                bake::bump::bake_cube(&ci(&args[2]), &args[3])?;
                println!("baked the PC specular cube's +Y face -> {}", out.display());
            }
            Ok(())
        }
        Some("shell") if args.len() == 7 || (args.len() >= 10 && args[7] == "--campaign") => {
            // <SHELL.LVL> <MOVIES/SHELL.MVS> <SOUND/SHELL.LVL> <CORE.LVL> <out>
            // [--campaign <INSHELL.LVL> <MOVIE_OR_DISC>...]
            let (inshell, ingame) = if args.len() >= 10 {
                let sources: Vec<String> = args[9..].iter().map(|a| ci(a)).collect();
                (Some(ci(&args[8])), Some(sources))
            } else {
                (None, None)
            };
            let s = bake::shell::bake_shell_with_campaign(
                &ci(&args[2]),
                &ci(&args[3]),
                &ci(&args[4]),
                &ci(&args[5]),
                &args[6],
                inshell.as_deref(),
                ingame.as_deref(),
            )?;
            println!(
                "baked shell: {} movies ({} segments), textures {:?}, music {} -> {}/shell",
                s.movies.len(),
                s.movies.iter().map(|m| m.segments.len()).sum::<usize>(),
                s.textures,
                s.music,
                args[6]
            );
            Ok(())
        }
        Some("sounds") if (4..=7).contains(&args.len()) => {
            // <sound lvl> <mapdir> [the game's CORE.LVL: the Inherit templates]
            // [--donor-bnk <another edition's common.bnk>: real takes for the disc's aliases]
            let mut rest: Vec<&String> = args[4..].iter().collect();
            let donor = match rest.iter().position(|a| *a == "--donor-bnk") {
                Some(i) if i + 1 < rest.len() => {
                    let d = ci(rest[i + 1]);
                    rest.drain(i..=i + 1);
                    Some(d)
                }
                Some(_) => bail!("--donor-bnk needs a file"),
                None => None,
            };
            anyhow::ensure!(
                rest.len() <= 1,
                "bake sounds: unexpected arguments {rest:?}"
            );
            let core = rest.first().map(|s| ci(s));
            let r = bake::sounds::bake_sounds_with_donor(
                &ci(&args[2]),
                &args[3],
                core.as_deref(),
                donor.as_deref().map(Path::new),
            )?;
            println!(
                "baked sounds '{}': {} banks, {} samples, {} properties \
                 ({} odd frequency) -> {}/sounds",
                r.source,
                r.banks.len(),
                r.samples.len(),
                r.props.len(),
                r.odd_frequency,
                args[3]
            );
            Ok(())
        }
        Some("sound-names") if args.len() >= 4 => {
            // <classes dir> <lua root[,lua root]> <mapdir>...
            let luas: Vec<&Path> = args[3].split(',').map(Path::new).collect();
            let dict = bake::sound_names::build_dictionary(Path::new(&args[2]), &luas)?;
            for mapdir in &args[4..] {
                let (named, total) = bake::sound_names::write_names(mapdir, &dict)?;
                println!(
                    "sound-names {mapdir}: {named}/{total} hashes named \
                     ({} candidates)",
                    dict.len()
                );
            }
            Ok(())
        }
        Some("global-sound") if args.len() == 4 || args.len() == 5 => {
            let sources: Vec<String> = ci_csv(&args[2]).split(',').map(str::to_string).collect();
            let refs: Vec<String> = args
                .get(4)
                .map(|r| ci_csv(r).split(',').map(str::to_string).collect())
                .unwrap_or_default();
            let opts = bake::global_sound::Options::default();
            let g = bake::global_sound::bake_global_sound(&sources, &args[3], &refs, &opts)?;
            let music = g.streams.iter().filter(|s| !s.baked).count();
            let segs: usize = g.streams.iter().map(|s| s.segments.len()).sum();
            println!(
                "baked global-sound {:?}: {} streams ({music} music, ADPCM bodies copied), \
                 {segs} segments, {} OGG written ({} referenced, {} unreferenced) -> {}",
                g.sources,
                g.streams.len(),
                g.files.len(),
                g.referenced,
                g.unreferenced,
                args[3]
            );
            Ok(())
        }
        Some("load-layout") if args.len() == 4 => {
            bake::loadscreen::bake_loading_layout(&ci(&args[2]), &args[3])
        }
        Some("galactic") if args.len() == 5 || (args.len() == 6 && args[5] == "--pc-lvl-dir") => {
            // <SHELL.LVL> <baked bf2_gal1 dir> <out dir> [--pc-lvl-dir]: never fails the
            // rebake; a reason is printed when no galaxy is written.
            let source = if args.len() == 6 {
                bake::galactic::Source::PcLvlDir
            } else {
                bake::galactic::Source::Console
            };
            bake::galactic::bake(
                Path::new(&ci(&args[2])),
                Path::new(&args[3]),
                Path::new(&args[4]),
                source,
            );
            Ok(())
        }
        Some("load-orbits") if args.len() == 4 => {
            bake::loadscreen::bake_loading_orbits(&ci(&args[2]), &args[3])
        }
        Some("loadscreen") if args.len() == 4 => {
            let ls = bake::loadscreen::bake_loadscreen(&ci(&args[2]), &args[3])?;
            println!(
                "baked load screen: {} steps + {} extras -> {}/load",
                ls.sequence.len(),
                ls.extras.len(),
                args[3]
            );
            Ok(())
        }
        Some("world-anims") if args.len() == 4 => {
            let groups = bake::world_anims::bake(&ci(&args[2]), &args[3])?;
            println!("baked {groups} world animation groups -> {}", args[3]);
            Ok(())
        }
        Some("classes") if args.len() == 4 || args.len() == 6 => {
            let (rest, only) = only_classes(&args[4..])?;
            if !rest.is_empty() {
                return Err(anyhow::anyhow!("bake classes: unexpected {rest:?}"));
            }
            let c = bake::classes::bake_classes_only(&ci(&args[2]), &args[3], only.as_deref())?;
            println!("baked {} classes -> {}", c.len(), args[3]);
            Ok(())
        }
        Some("donor-hints") if args.len() == 3 => {
            for r in bake::donor::donate_all(std::path::Path::new(&args[2]))? {
                println!(
                    "donor hints {} <- {}: hubs {}/{} matched; cover offered {} -> added {} \
                     (in a barrier {}, off the graph {}, on its own {}); its own cover {}",
                    r.target,
                    r.donor,
                    r.hubs_matched,
                    r.hubs,
                    r.offered,
                    r.added,
                    r.in_barrier,
                    r.off_graph,
                    r.same,
                    r.own
                );
            }
            Ok(())
        }
        Some("map") if matches!(args.len(), 4 | 5 | 7 | 8) => {
            let sky_at = args.iter().position(|a| a == "--sky-sublevel");
            let pc = args.get(4).filter(|_| sky_at != Some(4)).map(|s| ci(s));
            let sky_lvl = sky_at.map(|i| ci(&args[i + 1]));
            let sky = sky_lvl.as_deref().zip(sky_at.map(|i| args[i + 2].as_str()));
            let m = bake::map::bake_map_with_sky(&ci(&args[2]), &args[3], pc.as_deref(), sky)?;
            // Since item 11 (`two-tier-ktx2`) every base texture is the PS2
            // disc's own, and `texture_tiers` lists only the textures that
            // ALSO got a `<name>.tier2.ktx2` — so this counts classic-plus
            // overrides written beside the PS2 pixels, not textures that
            // replaced them (`bake::tier`, manifest `texture_tiers`).
            let tier2 = m.texture_tiers.len();
            println!(
                "baked map '{}': {} models, {} textures ({tier2} with a tier 2), \
                 {} instances, {} regions -> {}",
                m.map,
                m.models.len(),
                m.textures.len(),
                m.instances.len(),
                m.regions.len(),
                args[3]
            );
            Ok(())
        }
        Some("mod-inspect") if args.len() >= 3 => mod_inspect(&args[2..]),
        Some("mod-convert") if args.len() >= 4 => mod_convert(&args[2..]),
        Some("stock-catalog") if args.len() == 6 => stock_catalog(&args[2..]),
        Some("stock-record") if args.len() >= 5 => stock_record(&args[2..]),
        Some("render-bounds") if args.len() >= 4 => bake::map::render_bounds::cli(&args[2..]),
        Some("lvl-inventory") if args.len() == 3 => {
            let f = mungefs::inventory::scan_file(Path::new(&ci(&args[2])))?;
            println!("{}", ron::ser::to_string_pretty(&f, bake::pretty())?);
            Ok(())
        }
        _ => {
            eprintln!(
                "usage:\n\
                 \x20 bake extract-iso <disc.iso>  <outdir>       the disc's DATA/_LVL_PS2 tree, as files\n\
                 \x20 bake extract-xiso <disc.iso> <outdir>       an Xbox disc's Data/_LVL_XBOX tree, shell movie only\n\
                 \x20 bake format-versions                         each output group's version, as JSON (the setup's bake reuse)\n\
                 \x20 bake mod-converter-id                        the mod cache converter id it writes\n\
                 \x20 bake xbox <disc.iso|root> <outdir> [--ps2 <root>] [--maps a,b] [--allow-gameplay-drift]\n\
                 \x20                                               an Xbox disc's maps, keeping the PS2's gameplay\n\
                 \x20 bake xbox-prints <ps2 root>... <work> <file>  the PS2 gameplay hashes `bake xbox` compares with\n\
                 \x20 bake map        <map.lvl>    <outdir> [pc.lvl] [--sky-sublevel <sky.lvl> <name>]  models/textures/world manifest\n\
                 \x20 bake donor-hints <assets_baked>             BF2 cover hints onto the BF1 maps of bake::donor::DONORS\n\
                 \x20 bake common     <common.lvl> <outdir> [pc.lvl]  shared models/textures/classes\n\
                 \x20 bake classes    <file.lvl>   <out.ron> [--only a,b]  entc/wpnc/ordc/expc props\n\
                 \x20 bake world-anims <map.lvl>  <mapdir>       world animations and groups\n\
                 \x20 bake loadscreen <load.lvl>   <mapdir>       load screen sequence/pool\n\
                 \x20 bake galactic <SHELL.LVL> <bf2_gal1-dir> <out-dir> [--pc-lvl-dir]   Galactic Conquest galaxy.ron\n\
                 \x20 bake load-orbits <gal1.lvl>  <common-dir>   BF2 loading orbit views\n\
                 \x20 bake load-layout <load.lvl>  <common-dir>   BF1 loading layout and sprites\n\
                 \x20 bake sounds     <sound.lvl>  <mapdir> [CORE.LVL] [--donor-bnk <bnk>]  sample banks + snd_ props\n\
                 \x20 bake map-icons  <outdir> <side.lvl>...      class-authored minimap sheets\n\
                 \x20 bake xbox-icons <xbox common.lvl> <outdir>  the original Xbox pad's button icons\n\
                 \x20 bake shell     <SHELL.LVL> <SHELL.MVS> <SOUND/SHELL.LVL> <CORE.LVL> <outdir>  BF2 shell logo, menu movie, music\n\
                 \x20 bake sound-names <classes dir> <lua roots> <mapdir>...  names.ron\n\
                 \x20 bake global-sound <lvl[,lvl]> <outdir> [ref.lvl,...]  stream VO to OGG\n\
                 \x20 bake beep       <core.lvl>   <outdir>       BF1 loading beep renders\n\
                 \x20 bake specular   <core.lvl>   <outdir>       the specular pass's lookup table\n\
                 \x20 bake omniproj   <core.lvl>   <outdir>       BF2's terrain light texture\n\
                 \x20 bake pc-spec-cube <PC core.lvl|empty> <outdir> the PC bump specular cube (+Y face)\n\
                 \x20 bake locl       <core.lvl>   <outdir>       the English text table\n\
                 \x20 bake fonts      <core.lvl>   <outdir> <prefix> [donor-core ...] [--menu-font-core PS2-CORE.LVL]  native HUD + local BF2 Light menu\n\
                 \x20 bake ui-art     <core.lvl>   <outdir> [donor-core ...]  largest same-art UI sheets\n\
                 \x20 bake tex-dump   <file.lvl>   <outdir>       every tex_ to PNG (mip 0)\n\
                 \x20 bake pc-tex     <file.lvl|-> <outdir>       PC-format textures to KTX2\n\
                 \x20 bake soldier    <side.lvl> <model[,model]> <outdir> [anim.lvl] [pc.lvl]\n\
                 \x20 bake heroes     <BF2 DATA/_LVL_PS2> <side_bf2 outdir>\n\
                 \x20 bake dlc-heroes <detected side.lvl> <PS2 ingame.lvl> <asset root> [pc side.lvl]\n\
                 \x20 bake dlc-sounds <hero sound.lvl> <CORE.LVL> <asset root>\n\
                 \x20 bake combos     <side.lvl> <out.ron>\n\
                 \x20 bake weapon     <side.lvl[,lvl]> <model[,model]> <outdir> [pc.lvl]\n\
                 \x20 bake fpm        <anim.lvl> <outdir> <fpm.lvl>...\n\
                 \x20 bake droid-chunks <bf1-cis.lvl> <bf2-cis.lvl> <bf1-common.lvl> <outroot> [pc-cis.lvl]\n\
                 \x20 bake droid-chunks --bf2-only <bf2-cis.lvl> <outroot> [pc-cis.lvl]\n\
                 \x20 bake vehicle    <side.lvl> <outdir> [pc.lvl] [--only a,b]  every vehicle class: models, chunks, collision\n\
                 \x20 bake shadows    <file.lvl> <outdir>            BF1 shadow sidecars only\n\
                 \x20 bake effects    <side.lvl> <outdir> bf1|bf2 [--shields]  fx__ particle effects + their textures/models\n\
                 \x20 bake mod-inspect <mod_dir> [env]              discover legacy mod metadata and stock replacements (RON)\n\
                 \x20 bake mod-convert <mod_dir> <cache_dir> [--mod-id <id>] [--namespace <ns>] [env]  convert a mod into its cache\n\
                 \x20     env: [--data-dir <openbf_data>] [--stock-assets <assets_baked|openbf.pak|exe>] [--stock-source game:platform=path]...\n\
                 \x20 bake stock-catalog <bf1|bf2> <pc|ps2|xbox> <lvl root> <assets_baked>  stock resource catalog\n\
                 \x20 bake stock-record <assets_baked> gameplay <bf1|bf2> <platform>       record the gameplay source\n\
                 \x20 bake stock-record <assets_baked> dep <role> <game> <platform> <lvl root> <rel>  record a stock input\n\
                 \x20 bake lvl-inventory <file.lvl>                  one LVL's resources, game and platform (RON)\n\
                 \x20 bake render-bounds <out.json> --recipe <checkout> | (--reference <PS2 root> (--map <rel>)... (--donor <root>)...)...\n\
                 \x20                                               the render crop table (manifest render-bounds-v1.json)\n\
                 \nscripts/rebake.sh runs all of these over the extracted discs."
            );
            bail!("bad arguments");
        }
    }
}

/// Dump a PC (`_LVL_PC`) LVL's textures to KTX2 — an inspection dumper only.
/// The shipped override path is `bake::tier` (PC stock where larger AND the
/// same art), applied by `bake map/common/soldier/weapon`; see `bake::tier`'s
/// header. Reads stdin when `lvl_path` is `-`, so a mod archive member can be
/// streamed:
///   unzip -p pack.zip BS1/data/_LVL_PC/SIDE/bes.lvl | bake pc-tex - out/pc_bes
fn pc_tex(lvl_path: &str, outdir: &str) -> Result<()> {
    use std::io::Read;
    let buf = if lvl_path == "-" {
        let mut v = Vec::new();
        std::io::stdin().read_to_end(&mut v)?;
        v
    } else {
        std::fs::read(lvl_path).with_context(|| lvl_path.to_string())?
    };
    let inner = mungefs::open(&buf).map_err(|e| anyhow::anyhow!("{e}"))?;
    let dir = Path::new(outdir).join("textures");
    std::fs::create_dir_all(&dir)?;

    let mut index = String::from(
        "// bake pc-tex: PC LVL textures decoded to KTX2 — an inspection dumper;\n\
         // the shipped override path is bake::tier (PC stock where larger AND\n\
         // the same art), applied by bake map/common/soldier/weapon. `wrote` is\n\
         // the surface picked by Texture::best() (closest to the source art),\n\
         // which is not always the one the PC game renders\n\
         // (Texture::preferred()).\n\
         // Everything lands in the KTX2 sRGB colour format, so `_bump` normal\n\
         // maps here are for looking at, not for shading.\n[\n",
    );
    let (mut written, mut skipped) = (0usize, 0usize);
    for t in mungefs::texture_pc::find_textures(inner) {
        let Some(s) = t.best() else {
            skipped += 1;
            continue;
        };
        let Some(face) = s.faces.first() else {
            skipped += 1;
            continue;
        };
        let name = t.name.to_ascii_lowercase();
        // Only mips whose size matches the RGBA8 chain the writer expects.
        let mips: Vec<Vec<u8>> = face
            .mips
            .iter()
            .enumerate()
            .take_while(|(i, m)| {
                let (w, h) = s.mip_dims(*i);
                m.rgba.len() == (w * h * 4) as usize
            })
            .map(|(_, m)| m.rgba.clone())
            .collect();
        if mips.is_empty() {
            skipped += 1;
            continue;
        }
        std::fs::write(
            dir.join(format!("{name}.ktx2")),
            bake::ktx2w::write_rgba8(s.width, s.height, &mips),
        )?;
        let formats: Vec<&str> = t.surfaces.iter().map(|x| x.format.name()).collect();
        index.push_str(&format!(
            "    (name: \"{name}\", w: {}, h: {}, mips: {}, wrote: \"{}\", formats: {formats:?}, cube: {}),\n",
            s.width,
            s.height,
            mips.len(),
            s.format.name(),
            s.is_cube()
        ));
        written += 1;
    }
    index.push_str("]\n");
    std::fs::write(Path::new(outdir).join("pc_textures.ron"), index)?;
    println!("pc-tex: {written} textures -> {outdir}/textures ({skipped} skipped)");
    Ok(())
}

fn tex_dump(lvl_path: &str, outdir: &str) -> Result<()> {
    let buf = std::fs::read(lvl_path).with_context(|| lvl_path.to_string())?;
    let inner = mungefs::open(&buf).map_err(|e| anyhow::anyhow!("{e}"))?;
    std::fs::create_dir_all(outdir)?;
    let mut n = 0;
    // content_chunks descends lvl_ sublevels (SIDE/*.LVL keep textures there).
    for c in mungefs::content_chunks(inner).map_err(|e| anyhow::anyhow!("{e}"))? {
        if &c.tag != b"tex_" {
            continue;
        }
        let tex = match mungefs::texture::Texture::parse(&c) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("skip tex_ at 0x{:X}: {e}", c.offset);
                continue;
            }
        };
        let (w, h) = tex.mip_dims(0);
        println!(
            "{:32} {:>4}x{:<4} {:>2}bpp mips {} detail {}",
            tex.name, w, h, tex.info.bpp, tex.info.mip_count, tex.info.detail_compressed
        );
        let rgba = tex.rgba8(0);
        let out = Path::new(outdir).join(format!("{}.png", tex.name));
        let file = std::fs::File::create(&out)?;
        let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&rgba)?;
        n += 1;
    }
    println!("wrote {n} textures to {outdir}");
    Ok(())
}

/// `--data-dir`, `--stock-assets` and `--stock-source` of `mod-inspect` and
/// `mod-convert`; every other flag is handed back.
struct EnvFlags {
    data_dir: Option<PathBuf>,
    stock_assets: Option<PathBuf>,
    sources: Vec<String>,
}

impl EnvFlags {
    fn take(flag: &str, rest: &mut std::slice::Iter<'_, String>, into: &mut Self) -> Result<bool> {
        let mut value = || {
            rest.next()
                .cloned()
                .with_context(|| format!("{flag} needs a value"))
        };
        match flag {
            "--data-dir" => into.data_dir = Some(PathBuf::from(value()?)),
            "--stock-assets" => into.stock_assets = Some(PathBuf::from(value()?)),
            "--stock-source" => into.sources.push(value()?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn env(&self) -> Result<bake::mods::ModEnv> {
        bake::mods::ModEnv::open(
            self.data_dir.as_deref(),
            self.stock_assets.as_deref(),
            &self.sources,
        )
    }
}

fn mod_inspect(args: &[String]) -> Result<()> {
    let path = Path::new(&args[0]);
    let mut flags = EnvFlags {
        data_dir: None,
        stock_assets: None,
        sources: Vec::new(),
    };
    let mut rest = args[1..].iter();
    while let Some(flag) = rest.next() {
        if !EnvFlags::take(flag, &mut rest, &mut flags)? {
            bail!("bake mod-inspect: unknown option {flag:?}");
        }
    }
    let env = flags.env()?;
    let folder = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mod")
        .to_owned();
    let id = extensions::mods::stable_mod_id(&folder, std::slice::from_ref(&folder), None);
    let ns = extensions::mods::namespace_prefix(&id);
    let (discovered, _) = bake::mods::inspect_mod_folder(path, &id, &ns, &env);
    println!(
        "{}",
        ron::ser::to_string_pretty(&discovered, bake::pretty())?
    );
    Ok(())
}

fn parse_game_platform(
    g: &str,
    p: &str,
) -> Result<(
    extensions::mods::catalog::SourceGame,
    extensions::mods::catalog::SourcePlatform,
)> {
    use extensions::mods::catalog::{SourceGame, SourcePlatform};
    Ok((
        SourceGame::parse(g).with_context(|| format!("unknown game {g:?}"))?,
        SourcePlatform::parse(p).with_context(|| format!("unknown platform {p:?}"))?,
    ))
}

fn stock_catalog(args: &[String]) -> Result<()> {
    let (game, platform) = parse_game_platform(&args[0], &args[1])?;
    let root = ci(&args[2]);
    let n = bake::stock::write_catalog(game, platform, Path::new(&root), Path::new(&args[3]))?;
    println!("stock catalog {} {}: {n} LVLs", game.key(), platform.key());
    Ok(())
}

fn stock_record(args: &[String]) -> Result<()> {
    let assets = Path::new(&args[0]);
    match (args[1].as_str(), args.len()) {
        ("gameplay", 4) => {
            let (game, platform) = parse_game_platform(&args[2], &args[3])?;
            bake::stock::record_gameplay(assets, game, platform)
        }
        ("dep", 7) => {
            let (game, platform) = parse_game_platform(&args[3], &args[4])?;
            bake::stock::record_dependency(
                assets,
                &args[2],
                game,
                platform,
                Path::new(&ci(&args[5])),
                &args[6],
            )
        }
        _ => bail!(
            "bake stock-record: expected `gameplay <game> <platform>` or \
             `dep <role> <game> <platform> <lvl root> <rel>`"
        ),
    }
}

fn mod_convert(args: &[String]) -> Result<()> {
    let mod_dir = Path::new(&args[0]);
    let cache_dir = Path::new(&args[1]);
    let folder = mod_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mod")
        .to_owned();
    let mut mod_id = extensions::mods::stable_mod_id(&folder, std::slice::from_ref(&folder), None);
    let mut namespace = extensions::mods::namespace_prefix(&mod_id);
    let mut flags = EnvFlags {
        data_dir: None,
        stock_assets: None,
        sources: Vec::new(),
    };
    let mut rest = args[2..].iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--mod-id" => {
                mod_id = rest.next().context("--mod-id needs a value")?.clone();
            }
            "--namespace" => {
                namespace = rest.next().context("--namespace needs a value")?.clone();
            }
            other => {
                if !EnvFlags::take(other, &mut rest, &mut flags)? {
                    bail!("bake mod-convert: unknown option {other:?}");
                }
            }
        }
    }
    let env = flags.env()?;
    let report = bake::mods::convert_mod_to_cache(&bake::mods::ConvertOptions {
        mod_dir,
        cache_dir,
        mod_id,
        namespace,
        emit_progress: true,
        env: &env,
    })?;
    println!(
        "mod-convert `{}`: {} map(s), {} mission(s) -> {}",
        report.meta.display_name,
        report.maps_baked,
        report.missions_written,
        cache_dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{extracted_from_disc, foliage_excuses};

    #[test]
    fn check_foliage_excuses_only_a_named_game() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(foliage_excuses(&[]).unwrap().is_empty());
        assert_eq!(foliage_excuses(&args(&["--warn", "bf2"])).unwrap(), ["bf2"]);
        assert!(foliage_excuses(&args(&["--warn"])).is_err());
        assert!(foliage_excuses(&args(&["--warn", "all"])).is_err());
    }

    /// A disc build's foliage reads the executable: it must come out with the data.
    #[test]
    fn extract_iso_keeps_the_executable_and_leaves_the_rest_of_the_root() {
        for keep in [
            "SWBFRONT.ELF",
            "SWBFRNT2.ELF",
            "DATA/_LVL_PS2/CORE.LVL",
            "DATA/_LVL_PS2/MOVIES/SHELL.MVS",
        ] {
            assert!(extracted_from_disc(keep), "{keep}");
        }
        for skip in [
            "SYSTEM.CNF",
            "NTGUI.ELF",
            "DATA/SWBFRONT.ELF",
            "DATA/_LVL_PS2/MOVIES/CRAWL.MVS",
        ] {
            assert!(!extracted_from_disc(skip), "{skip}");
        }
    }
}
