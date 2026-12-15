//! BF2's shell credits as presentation data: the `CreditLines` table of
//! SHELL.LVL's `ifs_credits` script, as `common_bf2/shell/credits.json`.
//!
//! The JSON is written as the old `gen_missions.py --shell-credits` wrote it
//! (Python's json.dumps: ", " and ": " separators, non-ASCII kept), so a
//! rebake gives the same bytes as before.

use anyhow::{bail, Context, Result};
use mungefs::lua50::{self, LuaKey, LuaVal};
use std::path::Path;

const LUA50_MAGIC: &[u8] = b"\x1bLua\x50";

/// One credits line: its text, and whether it is a heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditLine {
    pub text: String,
    pub heading: bool,
}

/// The credit lines of a BF2 SHELL.LVL, or None when it has no Lua 5.0
/// `ifs_credits` script.
pub fn read(shell_lvl: &[u8]) -> Result<Option<Vec<CreditLine>>> {
    let scripts = lua50::extract_scripts(shell_lvl)
        .map_err(|e| anyhow::anyhow!("reading SHELL.LVL scripts: {e}"))?;
    let Some(body) = scripts
        .into_iter()
        .find(|s| s.name.eq_ignore_ascii_case("ifs_credits") && s.body.starts_with(LUA50_MAGIC))
        .map(|s| s.body)
    else {
        return Ok(None);
    };
    let proto = lua50::undump(&body).map_err(|e| anyhow::anyhow!("undumping ifs_credits: {e}"))?;
    let env = lua50::evaluate_toplevel(proto);
    if let Some(reason) = &env.stopped {
        bail!("ifs_credits evaluation stopped early: {reason}");
    }
    let lines = match env.globals.get("CreditLines") {
        Some(LuaVal::Table(id)) => env.tables.get(*id),
        _ => None,
    };
    let Some(lines) = lines.filter(|t| !t.entries.is_empty()) else {
        bail!("Invalid PS2 credits table");
    };
    let mut ordered = Vec::with_capacity(lines.entries.len());
    for (key, value) in &lines.entries {
        let (LuaKey::Int(index), LuaVal::Table(row)) = (key, value) else {
            bail!("Invalid PS2 credits table");
        };
        ordered.push((*index, *row));
    }
    ordered.sort_by_key(|(index, _)| *index);
    let mut out = Vec::with_capacity(ordered.len());
    for (_, row) in ordered {
        let row = env.tables.get(row).context("Invalid PS2 credits table")?;
        if row
            .get_str("bNoPS2")
            .and_then(LuaVal::is_truthy)
            .unwrap_or(false)
        {
            continue;
        }
        let text = row
            .get_str("str")
            .and_then(LuaVal::as_str)
            .unwrap_or("")
            .to_owned();
        let heading = row
            .get_str("ColorB")
            .and_then(LuaVal::as_f64)
            .is_some_and(|v| v == 0.0);
        out.push(CreditLine { text, heading });
    }
    Ok(Some(out))
}

/// The lines as Python's `json.dumps(rows, ensure_ascii=False)` writes them.
pub fn to_json(lines: &[CreditLine]) -> String {
    let rows: Vec<String> = lines
        .iter()
        .map(|l| {
            let text = serde_json::to_string(&l.text).unwrap_or_else(|_| "\"\"".into());
            format!("{{\"text\": {text}, \"heading\": {}}}", l.heading)
        })
        .collect();
    format!("[{}]", rows.join(", "))
}

/// Write `destination` from `shell_lvl` and return the line count. A
/// SHELL.LVL without the script removes an older file and writes none.
pub fn write(shell_lvl: &Path, destination: &Path) -> Result<usize> {
    let data =
        std::fs::read(shell_lvl).with_context(|| format!("reading {}", shell_lvl.display()))?;
    let Some(lines) = read(&data)? else {
        match std::fs::remove_file(destination) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("removing {}", destination.display()))
            }
            _ => return Ok(0),
        }
    };
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(destination, to_json(&lines))
        .with_context(|| format!("writing {}", destination.display()))?;
    Ok(lines.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_matches_python_json_dumps() {
        let lines = [
            CreditLine {
                text: String::new(),
                heading: false,
            },
            CreditLine {
                text: "STAR WARS".into(),
                heading: true,
            },
            CreditLine {
                text: "a \"q\" \\ \u{1b}\n\u{e9}".into(),
                heading: false,
            },
        ];
        // python3 -c 'import json; print(json.dumps([...], ensure_ascii=False))'
        let want =
            "[{\"text\": \"\", \"heading\": false}, {\"text\": \"STAR WARS\", \"heading\": true}, \
                    {\"text\": \"a \\\"q\\\" \\\\ \\u001b\\n\u{e9}\", \"heading\": false}]";
        assert_eq!(to_json(&lines), want);
        assert_eq!(to_json(&[]), "[]");
    }

    #[test]
    fn a_shell_without_the_script_writes_nothing_and_removes_an_old_file() {
        let dir = std::env::temp_dir().join(format!("missiongen_credits_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shell = dir.join("SHELL.LVL");
        std::fs::write(&shell, b"ucfb\0\0\0\0").unwrap();
        let out = dir.join("shell/credits.json");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&out, b"old").unwrap();
        assert_eq!(write(&shell, &out).unwrap(), 0);
        assert!(!out.exists());
        assert_eq!(write(&shell, &out).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
