//! `cargo xtask rebake scan`: what a checkout's iso/ and PC folders hold, and
//! the copies a hand-run scripts/rebake.sh bakes from, as SCAN_* shell
//! variables (the old scripts/input_scan.py --shell).
//!
//! The copies are found by the launcher's own scan (launcher::sources), as a
//! player's setup finds them. The choice keeps the old rules: per game the
//! PS2 data first (a disc, else an earlier extraction under extracted/), then
//! the Xbox disc, then a PC install; every other copy lends textures. A PC
//! BF2 install is BF2's data only with a PC BF1 beside it or no BF1 at all.

use anyhow::{bail, Result};
use launcher::config::Platform;
use launcher::pipeline::scan::{ci_path, detect_dlc, GameId};
use launcher::sources::{scan_path, CopyKind, EntryScan};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What supplies a game's data or lends it textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ps2Disc,
    /// PS2 data extracted earlier under extracted/<game>/lvl.
    Ps2Extracted,
    XboxDisc,
    PcInstall,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Ps2Disc => "PS2 disc",
            Kind::Ps2Extracted => "PS2 data extracted earlier",
            Kind::XboxDisc => "Xbox disc",
            Kind::PcInstall => "PC install",
        }
    }
}

/// One chosen copy. `tree` is where an Xbox disc's LVLs are extracted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub kind: Kind,
    pub path: PathBuf,
    pub tree: Option<PathBuf>,
}

/// One game's choice: the data it plays, and the copies lending textures.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GamePlan {
    pub gameplay: Option<Pick>,
    pub visual: Vec<Pick>,
}

/// What a hand-run rebake bakes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub bf1: GamePlan,
    pub bf2: GamePlan,
    /// The DLC heroes' folder, and a PC copy lending its larger textures.
    pub dlc: Option<PathBuf>,
    pub dlc_donor: Option<PathBuf>,
}

/// The copies the scan found, in scan order.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub games: Vec<(GameId, Platform, PathBuf)>,
    /// DLC folders or images, with the platform of their heroes' geometry.
    pub dlc: Vec<(PathBuf, &'static str)>,
}

const GAMES: [GameId; 2] = [GameId::Bf1, GameId::Bf2];

fn short(game: GameId) -> &'static str {
    match game {
        GameId::Bf1 => "BF1",
        GameId::Bf2 => "BF2",
    }
}

/// Where `bake extract-xiso` puts a chosen Xbox disc's LVLs.
pub fn xbox_tree(extracted: &Path, game: GameId) -> PathBuf {
    extracted
        .join("xbox")
        .join(game.as_str())
        .join("Data")
        .join("_LVL_XBOX")
}

/// An earlier PS2 extraction of `game`, when it holds a CORE.LVL.
pub fn extracted_tree(extracted: &Path, game: GameId) -> Option<PathBuf> {
    let tree = extracted
        .join(game.as_str())
        .join("lvl")
        .join("DATA")
        .join("_LVL_PS2");
    ci_path(&tree, "CORE.LVL").is_file().then_some(tree)
}

/// Choose from what the scan found. `trees` are the usable PS2 extractions
/// (BF1, BF2).
pub fn plan(found: &Found, trees: [Option<PathBuf>; 2], extracted: &Path) -> Plan {
    let of = |game: GameId, platform: Platform| -> Vec<&PathBuf> {
        found
            .games
            .iter()
            .filter(|(g, p, _)| *g == game && *p == platform)
            .map(|(_, _, path)| path)
            .collect()
    };
    let pc1 = !of(GameId::Bf1, Platform::Pc).is_empty();
    let pc2 = !of(GameId::Bf2, Platform::Pc).is_empty();
    let has_bf1_input = !of(GameId::Bf1, Platform::Ps2).is_empty()
        || !of(GameId::Bf1, Platform::Xbox).is_empty()
        || trees[0].is_some()
        || pc1;
    let combined_pc = pc1 && pc2;
    let pc_bf2_only = pc2 && !has_bf1_input;
    let discs = found.games.iter().any(|(_, p, _)| *p != Platform::Pc);
    // An earlier extraction is no input to a build of two PC installs alone.
    let trees = if (combined_pc || pc_bf2_only) && !discs {
        [None, None]
    } else {
        trees
    };
    let mut out = Plan::default();
    for (index, game) in GAMES.into_iter().enumerate() {
        let (ps2, xbox, pc) = (
            of(game, Platform::Ps2),
            of(game, Platform::Xbox),
            of(game, Platform::Pc),
        );
        let gameplay = if let Some(disc) = ps2.first() {
            Some(Pick {
                kind: Kind::Ps2Disc,
                path: (*disc).clone(),
                tree: None,
            })
        } else if let Some(tree) = &trees[index] {
            Some(Pick {
                kind: Kind::Ps2Extracted,
                path: tree.clone(),
                tree: None,
            })
        } else if let Some(disc) = xbox.first() {
            Some(Pick {
                kind: Kind::XboxDisc,
                path: (*disc).clone(),
                tree: Some(xbox_tree(extracted, game)),
            })
        } else {
            pc.first()
                .filter(|_| game == GameId::Bf1 || combined_pc || pc_bf2_only)
                .map(|install| Pick {
                    kind: Kind::PcInstall,
                    path: (*install).clone(),
                    tree: None,
                })
        };
        let mut visual = Vec::new();
        let primary = |kind: Kind| gameplay.as_ref().is_some_and(|g| g.kind == kind);
        // The first PC copy that is not the data itself lends its textures.
        let data_path = gameplay.as_ref().map(|g| &g.path);
        if let Some(install) = pc
            .iter()
            .find(|p| !(primary(Kind::PcInstall) && data_path == Some(**p)))
        {
            visual.push(Pick {
                kind: Kind::PcInstall,
                path: (*install).clone(),
                tree: None,
            });
        }
        if let Some(disc) = xbox.first().filter(|_| !primary(Kind::XboxDisc)) {
            visual.push(Pick {
                kind: Kind::XboxDisc,
                path: (*disc).clone(),
                tree: Some(xbox_tree(extracted, game)),
            });
        }
        let chosen = GamePlan { gameplay, visual };
        match game {
            GameId::Bf1 => out.bf1 = chosen,
            GameId::Bf2 => out.bf2 = chosen,
        }
    }
    // PS2 geometry first, as everywhere; a PC copy beside it can still lend
    // the heroes its larger textures.
    let mut copies: Vec<&(PathBuf, &str)> = found.dlc.iter().collect();
    copies.sort_by_key(|(_, platform)| *platform != "ps2");
    if let Some((path, platform)) = copies.first() {
        out.dlc = Some(path.clone());
        if *platform == "ps2" {
            out.dlc_donor = copies
                .iter()
                .find(|(_, p)| *p == "pc")
                .map(|(path, _)| path.clone());
        }
    }
    out
}

impl Plan {
    fn game(&self, game: GameId) -> &GamePlan {
        match game {
            GameId::Bf1 => &self.bf1,
            GameId::Bf2 => &self.bf2,
        }
    }

    /// Both games' data from PC installs alone.
    pub fn pc_only(&self) -> bool {
        let active: Vec<&Pick> = GAMES
            .iter()
            .filter_map(|g| self.game(*g).gameplay.as_ref())
            .collect();
        self.bf2.gameplay.is_some() && active.iter().all(|p| p.kind == Kind::PcInstall)
    }

    /// What the bake is told, in order: (name, value). Nothing for what was
    /// not chosen, so the bake's default is the PS2 alone.
    pub fn bake_env(&self) -> Vec<(String, PathBuf)> {
        let mut env: Vec<(String, PathBuf)> = Vec::new();
        if self.pc_only() {
            env.push(("OPENBF_PC_ONLY".into(), "1".into()));
        }
        if self.bf1.gameplay.is_none() && self.bf2.gameplay.is_some() {
            env.push(("OPENBF_HAS_BF1".into(), "0".into()));
        }
        for game in GAMES {
            let n = &game.as_str()[2..];
            let chosen = self.game(game);
            match &chosen.gameplay {
                Some(Pick {
                    kind: Kind::XboxDisc,
                    tree: Some(tree),
                    ..
                }) => env.push((format!("OPENBF_BF{n}_TREE"), tree.clone())),
                Some(Pick {
                    kind: Kind::PcInstall,
                    path,
                    ..
                }) => env.push((format!("OPENBF_BF{n}_TREE"), path.clone())),
                _ => {}
            }
            for donor in &chosen.visual {
                match (donor.kind, &donor.tree) {
                    (Kind::PcInstall, _) => env.push((format!("PC{n}"), donor.path.clone())),
                    (_, Some(tree)) => env.push((format!("XB{n}"), tree.clone())),
                    _ => {}
                }
            }
            match &chosen.gameplay {
                Some(p) if game == GameId::Bf2 && p.kind == Kind::Ps2Disc => {
                    env.push(("BF2_CONSOLE_ISO".into(), p.path.clone()))
                }
                Some(p) if game == GameId::Bf2 && p.kind == Kind::XboxDisc => {
                    env.push(("BF2_XBOX_DISC".into(), p.path.clone()))
                }
                _ => {}
            }
        }
        if let Some(dlc) = &self.dlc {
            env.push(("OPENBF_DLC_DIR".into(), dlc.clone()));
            if let Some(donor) = &self.dlc_donor {
                env.push(("OPENBF_DLC_DONOR".into(), donor.clone()));
            }
        }
        env
    }
}

/// The bytes of a path, '\' made '/' as the bake reads it under Git Bash.
pub fn shell_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    bytes
        .into_iter()
        .map(|b| if b == b'\\' { b'/' } else { b })
        .collect()
}

/// `value` quoted for the shell as Python's shlex.quote does.
pub fn shell_quote(value: &[u8]) -> Vec<u8> {
    let safe = |b: &u8| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(b);
    if !value.is_empty() && value.iter().all(safe) {
        return value.to_vec();
    }
    let mut out = vec![b'\''];
    for &b in value {
        if b == b'\'' {
            out.extend_from_slice(b"'\"'\"'");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// The SCAN_* lines rebake.sh evals. An Xbox donor tree that was never
/// extracted is left out.
pub fn shell_lines(plan: &Plan) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in plan.bake_env() {
        if (name == "XB1" || name == "XB2") && !value.is_dir() {
            continue;
        }
        out.extend_from_slice(format!("SCAN_{name}=").as_bytes());
        out.extend(shell_quote(&shell_bytes(&value)));
        out.push(b'\n');
    }
    out
}

/// iso/, or the main checkout's in a worktree without one; and the
/// development PC install folders.
pub fn default_roots(root: &Path) -> Vec<PathBuf> {
    let mut iso = root.join("iso");
    if !iso.is_dir() {
        let common = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .output();
        if let Ok(out) = common {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if out.status.success() && !text.is_empty() {
                if let Some(parent) = Path::new(&text).parent() {
                    iso = parent.join("iso");
                }
            }
        }
    }
    vec![iso, root.join("PC_swbf1_exe"), root.join("PC_swbf2_exe")]
}

/// The copies under `scans`, each real path once, in scan order.
pub fn found_in(scans: &[EntryScan]) -> Found {
    let mut found = Found::default();
    let mut seen = HashSet::new();
    for copy in scans.iter().flat_map(|s| s.copies.iter()) {
        let real = std::fs::canonicalize(&copy.path).unwrap_or_else(|_| copy.path.clone());
        if !seen.insert(real) {
            continue;
        }
        match copy.kind {
            CopyKind::Game(game, platform) => found.games.push((game, platform, copy.path.clone())),
            CopyKind::Dlc => {
                if let Some(platform) = dlc_platform(&copy.path) {
                    found.dlc.push((copy.path.clone(), platform));
                }
            }
        }
    }
    for dir in scans.iter().flat_map(loose_dlc) {
        let real = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen.insert(real) {
            continue;
        }
        if let Some(platform) = dlc_platform(&dir) {
            found.dlc.push((dir, platform));
        }
    }
    found
}

/// The platform of the DLC heroes' geometry under `path`; PS2 first.
fn dlc_platform(path: &Path) -> Option<&'static str> {
    let platforms: Vec<&'static str> = detect_dlc(path).iter().map(|s| s.platform).collect();
    if platforms.contains(&"ps2") {
        Some("ps2")
    } else {
        platforms.first().copied()
    }
}

/// Top-level folders of a scanned root that hold no copy or refusal: the
/// heroes' side file alone is still them, with no addme.script (the old
/// input_scan.py fallback). The launcher's scan needs the script.
pub fn loose_dlc(scan: &EntryScan) -> Vec<PathBuf> {
    let named: Vec<&Path> = scan
        .copies
        .iter()
        .map(|c| c.path.as_path())
        .chain(scan.skipped.iter().map(|s| s.path.as_path()))
        .collect();
    if !scan.root.is_dir() || named.contains(&scan.root.as_path()) {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(&scan.root) else {
        return Vec::new();
    };
    let mut tops: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    tops.sort();
    tops.into_iter()
        .filter(|top| top.is_dir() && !is_hidden(top))
        .filter(|top| !named.iter().any(|n| n.starts_with(top)))
        .filter(|top| dlc_platform(top).is_some())
        .collect()
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'))
}

/// Large files right under a scanned root that are no copy and no
/// refusal: a disc with a name the scan does not look at (.bin, none).
pub fn ignored_at_root(scan: &EntryScan) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(&scan.root) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.len() >= 17 * 2048)
        })
        .filter(|p| {
            !scan.copies.iter().any(|c| &c.path == p) && !scan.skipped.iter().any(|s| &s.path == p)
        })
        .collect();
    files.sort();
    files
}

/// The summary a person reads: what each game is built from, and every
/// copy and refusal the scan saw.
pub fn summary(plan: &Plan, scans: &[EntryScan]) -> Vec<String> {
    let mut lines = vec!["Inputs (recognized by content):".to_owned()];
    if plan.pc_only() {
        let which = if plan.bf1.gameplay.is_some() {
            "both games"
        } else {
            "BF2 only (BF1 omitted)"
        };
        lines.push(format!(
            "  PC-only: {which}; canonical mission tables; BF2 UI and shell audio from PC BF2; no console donors"
        ));
    } else if plan.bf2.gameplay.is_some() && plan.bf1.gameplay.is_none() {
        lines
            .push("  BF2-only: BF1 omitted (BF2 maps, campaign, and shell; prone disabled)".into());
    }
    for game in GAMES {
        let chosen = plan.game(game);
        match &chosen.gameplay {
            Some(p) => lines.push(format!(
                "  {} gameplay: {} {}",
                short(game),
                p.kind.label(),
                p.path.display()
            )),
            None => lines.push(format!("  {} gameplay: NONE", short(game))),
        }
        let donors: Vec<String> = chosen
            .visual
            .iter()
            .map(|p| format!("{} {}", p.kind.label(), p.path.display()))
            .collect();
        let donors = if donors.is_empty() {
            "none".to_owned()
        } else {
            donors.join(", ")
        };
        lines.push(format!("  {} texture donors: {donors}", short(game)));
    }
    match &plan.dlc {
        Some(dlc) => lines.push(format!(
            "  DLC: {} (Kit Fisto and Asajj Ventress used in Hero Assault)",
            dlc.display()
        )),
        None => lines.push("  DLC: absent (optional)".into()),
    }
    lines.push("Everything found:".into());
    let mut any = false;
    for scan in scans {
        for copy in &scan.copies {
            any = true;
            lines.push(format!(
                "  {:?}: {} - {}",
                copy.used,
                copy.path.display(),
                copy.title()
            ));
        }
        for skip in &scan.skipped {
            any = true;
            lines.push(format!("  refused: {} - {}", skip.path.display(), skip.why));
        }
        for file in ignored_at_root(scan) {
            any = true;
            lines.push(format!(
                "  ignored: {} - not looked at (a disc image needs a .iso, .xiso or .img name)",
                file.display()
            ));
        }
        if scan.cut_short {
            lines.push(format!(
                "  {}: stopped early at the scan limit",
                scan.root.display()
            ));
        }
    }
    if !any {
        lines.push("  nothing".into());
    }
    lines
}

/// Scan `roots` and choose, with `extracted` holding earlier extractions.
pub fn scan(roots: &[PathBuf], extracted: &Path) -> (Plan, Vec<EntryScan>) {
    let mut scans: Vec<EntryScan> = roots
        .iter()
        .filter(|r| r.is_dir())
        .map(|r| scan_path(r))
        .collect();
    launcher::sources::select(&mut scans);
    let found = found_in(&scans);
    let trees = [
        extracted_tree(extracted, GameId::Bf1),
        extracted_tree(extracted, GameId::Bf2),
    ];
    (plan(&found, trees, extracted), scans)
}

/// `rebake scan [--root DIR] [--iso-dir DIR]`: the summary on stderr and
/// the SCAN_* lines on stdout.
pub fn run(root: Option<String>, iso_dir: Option<String>) -> Result<i32> {
    use std::io::Write;
    let root = std::path::absolute(
        root.map(PathBuf::from)
            .unwrap_or_else(crate::util::repo_root),
    )?;
    let roots = match iso_dir {
        Some(dir) => {
            let dir = std::path::absolute(dir)?;
            if !dir.is_dir() {
                bail!("--iso-dir {}: no such folder", dir.display());
            }
            vec![dir]
        }
        None => default_roots(&root),
    };
    let (plan, scans) = scan(&roots, &root.join("extracted"));
    for line in summary(&plan, &scans) {
        eprintln!("{line}");
    }
    std::io::stdout().write_all(&shell_lines(&plan))?;
    Ok(0)
}
