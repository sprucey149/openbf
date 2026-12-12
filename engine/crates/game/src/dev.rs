//! The hidden dev mode (card SQMK): it turns on what normal play hides —
//! today the in-world squad markers (`squad_vis::markers_on`) and the
//! playtest black box (card BLKB), later the debug overlays. It is in no menu.
//!
//! The maintainer, 2026-10-02: dev mode is ON BY DEFAULT while the game is unfinished;
//! `OPENBF_DEV=0` turns it off. When the game is nearly done, flip
//! [`DEFAULT_ON`] to `false` (then `OPENBF_DEV=1` turns it on again).
//! The maintainer, 2026-10-21: a packed build (card PACK: the player's game) is in dev
//! mode too while the game is unfinished, so its bug reports carry a black box.
//!
//! THE V1 SWITCH for gameplay recording (card STAT2, the maintainer
//! 2026-12-11: record every game in every build until a V1 stable release,
//! no build flag). [`DEFAULT_ON`] turns on, in every build with no flag:
//! the black box (`crate::blackbox`), the match log (`crate::matchlog`) and
//! the session stats (`crate::session_stats`, one JSON per round played).
//! At V1 set [`DEFAULT_ON`] to `false` and all three stop together.
//! Retention: session stats files are deleted after [`KEEP_SECS`] (7 days);
//! the black box keeps its last snapshots by count (`blackbox::rotating`).
//! Match logs are deleted after [`KEEP_SECS`] too when they go to the
//! player's profile folder (a packed build, `matchlog::prune_at_launch`);
//! a source checkout's `engine/artifacts/playtest/matches/` and an
//! `OPENBF_BLACKBOX_DIR` folder keep theirs (the human proxy's calibration
//! reads the maintainer's history there).

/// What dev mode is when `OPENBF_DEV` is unset or empty. Flip to `false`
/// at V1: see the module header.
pub const DEFAULT_ON: bool = true;

/// How long the recorded gameplay files that age out are kept: 7 days
/// (the maintainer, 2026-12-11; was 3).
pub const KEEP_SECS: u64 = 7 * 24 * 3600;

/// Is `name` a recorded file's: `<YYYYmmdd-HHMMSS>_...<.ext>`
/// (`matchlog::stamp`, then the writer's own fields).
pub fn recorded_name(name: &str, ext: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 16
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'_'
        && name
            .strip_suffix(ext)
            .is_some_and(|stem| stem.len() > 17 && stem.ends_with('.'))
}

/// Delete the recorded files (`recorded_name` with `ext`) in `dir` last
/// modified more than [`KEEP_SECS`] before `now`; returns how many went.
/// Not recursive; a link is removed, never followed; a missing or
/// unreadable folder deletes nothing; a file from the future stays.
pub fn prune(dir: &std::path::Path, ext: &str, now: std::time::SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let keep = std::time::Duration::from_secs(KEEP_SECS);
    let mut gone = 0;
    for e in entries.flatten() {
        if !e
            .file_name()
            .to_str()
            .is_some_and(|n| recorded_name(n, ext))
        {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > keep);
        if old && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

/// Whether `OPENBF_DEV`'s value asks for dev mode: `1` does, `0` does not,
/// unset or empty or anything else is [`DEFAULT_ON`].
pub fn flag(value: Option<&str>) -> bool {
    match value {
        Some("1") => true,
        Some("0") => false,
        _ => DEFAULT_ON,
    }
}

/// Dev mode, from the environment.
pub fn on() -> bool {
    flag(std::env::var("OPENBF_DEV").ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_mode_follows_the_default_and_the_env() {
        assert_eq!(flag(None), DEFAULT_ON);
        assert_eq!(flag(Some("")), DEFAULT_ON);
        assert!(!flag(Some("0")));
        assert!(flag(Some("1")));
    }

    #[test]
    fn recorded_names_are_the_writers() {
        assert!(recorded_name(
            "20261211-205426_bf2_kas2_con_single_p0_s42.json",
            "json"
        ));
        assert!(recorded_name("20261211-205426_tat2.jsonl", "jsonl"));
        assert!(!recorded_name("20261211-205426_tat2.jsonl", "json"));
        assert!(!recorded_name("20261211-205426_.json", "json"));
        assert!(!recorded_name("notes.json", "json"));
        assert!(!recorded_name("2026121-2054260_x.json", "json"));
        assert!(!recorded_name("20261211-205426_x.json.tmp", "json"));
    }
}
