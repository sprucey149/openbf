//! Native Rust Lua script extraction and shell-credits baking.
//!
//! Runs Step 3 Lua extraction and shell credits baking directly in Rust with
//! zero Python subprocesses (`scripts/extract_lua.py` stays embedded for
//! Python mission scripts that import it).

use anyhow::{bail, Context, Result};
use mungefs::lua50::{self, LuaKey, LuaVal};
use serde::Serialize;
use std::path::Path;

const LUA_MAGIC: &[u8; 4] = b"\x1bLua";
const LUA50_MAGIC: &[u8; 5] = b"\x1bLua\x50";
/// Matches `mungefs::lua50::MAX_UCFB_DEPTH` so malformed nested containers cannot overflow the stack.
const MAX_UCFB_DEPTH: usize = 8;

/// One extracted chunk from a `ucfb` LVL container (`scr_` or `mcfg`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractedChunk {
    Script {
        name: String,
        body: Vec<u8>,
    },
    Config {
        name_hash: Option<u32>,
        body: Vec<u8>,
    },
}

/// Summary returned by [`extract_lvl_scripts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractReport {
    pub scripts: usize,
    pub configs: usize,
    pub warnings: Vec<String>,
}

fn tag_ok(raw: &[u8; 4]) -> bool {
    raw.iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b' ' | b'.' | b'-'))
}

fn read_cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn iter_chunks(buf: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        if pos + 8 > buf.len() {
            return None;
        }
        let tag: [u8; 4] = buf[pos..pos + 4].try_into().ok()?;
        let size = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body_start = pos + 8;
        let body_end = body_start.checked_add(size)?;
        if !tag_ok(&tag) || body_end > buf.len() {
            return None;
        }
        let pad = (4 - (size % 4)) % 4;
        pos = body_end.saturating_add(pad);
        Some((tag, &buf[body_start..body_end]))
    })
}

/// Recursively collect `scr_` and `mcfg` chunks from a `ucfb` buffer (bounded by `MAX_UCFB_DEPTH`).
///
/// Mirrors `scripts/extract_lua.py::collect_scripts`: `lvl_` payloads carry an
/// 8-byte `[u32 hash][u32 inner_size]` prefix before their child chunk stream.
pub fn collect_scripts(buf: &[u8], out: &mut Vec<ExtractedChunk>) {
    let mut warnings = Vec::new();
    collect_scripts_with_warnings(buf, out, &mut warnings);
}

fn collect_scripts_with_warnings(
    buf: &[u8],
    out: &mut Vec<ExtractedChunk>,
    warnings: &mut Vec<String>,
) {
    collect_scripts_bounded(buf, 0, out, warnings);
}

fn collect_scripts_bounded(
    buf: &[u8],
    depth: usize,
    out: &mut Vec<ExtractedChunk>,
    warnings: &mut Vec<String>,
) {
    if depth > MAX_UCFB_DEPTH {
        warnings.push(format!(
            "extract_lua: skipped nested ucfb/lvl_ chunk past max depth ({MAX_UCFB_DEPTH})"
        ));
        return;
    }
    for (tag, payload) in iter_chunks(buf) {
        match &tag {
            b"ucfb" => collect_scripts_bounded(payload, depth + 1, out, warnings),
            b"lvl_" if payload.len() >= 8 => {
                let inner = u32::from_le_bytes(payload[4..8].try_into().unwrap()) as usize;
                if inner <= payload.len() - 8 {
                    collect_scripts_bounded(&payload[8..8 + inner], depth + 1, out, warnings);
                }
            }
            b"scr_" => {
                let mut name = String::new();
                let mut body = Vec::new();
                for (ctag, cpayload) in iter_chunks(payload) {
                    match &ctag {
                        b"NAME" => name = read_cstr(cpayload),
                        b"BODY" => body = cpayload.to_vec(),
                        _ => {}
                    }
                }
                out.push(ExtractedChunk::Script { name, body });
            }
            b"mcfg" => {
                let mut name_hash = None;
                for (ctag, cpayload) in iter_chunks(payload) {
                    if &ctag == b"NAME" && cpayload.len() == 4 {
                        name_hash = Some(u32::from_le_bytes(cpayload.try_into().unwrap()));
                        break;
                    }
                }
                out.push(ExtractedChunk::Config {
                    name_hash,
                    body: payload.to_vec(),
                });
            }
            _ => {}
        }
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_script_stem(raw: &str) -> Result<String> {
    if raw.is_empty() {
        return Ok("unnamed".to_owned());
    }
    if raw.contains("..")
        || raw.starts_with('.')
        || raw.ends_with('.')
        || raw.ends_with(' ')
        || raw.contains('/')
        || raw.contains('\\')
        || is_windows_reserved_stem(raw)
    {
        bail!("unsafe script chunk name '{raw}'");
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        bail!("invalid characters in script chunk name '{raw}'");
    }
    Ok(raw.to_owned())
}

/// Extract all `scr_` and `mcfg` chunks from `lvl_path` into `out_dir`.
///
/// Produces identical filenames and bytes to `scripts/extract_lua.py --out`:
/// - `scr_` with `\x1bLua` header -> `<name>.luac`
/// - `scr_` without `\x1bLua` header -> `<name>.lua`
/// - `mcfg` -> `mcfg_<hash8>.bin` (or `mcfg_nohash.bin`)
pub fn extract_lvl_scripts(lvl_path: &Path, out_dir: &Path) -> Result<ExtractReport> {
    let buf = std::fs::read(lvl_path).with_context(|| format!("reading {}", lvl_path.display()))?;
    if !buf.starts_with(b"ucfb") {
        return Ok(ExtractReport::default());
    }

    let mut found = Vec::new();
    let mut report = ExtractReport::default();
    collect_scripts_with_warnings(&buf, &mut found, &mut report.warnings);

    if found.is_empty() {
        return Ok(report);
    }
    std::fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;

    for chunk in found {
        let (filename, body) = match chunk {
            ExtractedChunk::Script { name, body } => {
                let base = match sanitize_script_stem(&name) {
                    Ok(b) => b,
                    Err(err) => {
                        report.warnings.push(format!(
                            "extract_lua: skipped script chunk in {}: {err}",
                            lvl_path.display()
                        ));
                        continue;
                    }
                };
                report.scripts += 1;
                let ext = if body.starts_with(LUA_MAGIC) {
                    ".luac"
                } else {
                    ".lua"
                };
                (format!("{base}{ext}"), body)
            }
            ExtractedChunk::Config { name_hash, body } => {
                report.configs += 1;
                let base = match name_hash {
                    Some(h) => format!("mcfg_{h:08x}"),
                    None => "mcfg_nohash".to_owned(),
                };
                (format!("{base}.bin"), body)
            }
        };
        let dest = out_dir.join(&filename);
        std::fs::write(&dest, &body).with_context(|| format!("writing {}", dest.display()))?;
    }
    Ok(report)
}

#[derive(Serialize)]
struct CreditRow {
    text: String,
    heading: bool,
}

/// Bake the `CreditLines` table from BF2 `SHELL.LVL` (`ifs_credits`) into JSON.
///
/// Matches `scripts/gen_missions.py --shell-credits` using `mungefs::lua50`.
pub fn write_shell_credits(shell_lvl: &Path, destination: &Path) -> Result<usize> {
    let data =
        std::fs::read(shell_lvl).with_context(|| format!("reading {}", shell_lvl.display()))?;
    let mut chunks = Vec::new();
    collect_scripts(&data, &mut chunks);

    let body = chunks.into_iter().find_map(|c| match c {
        ExtractedChunk::Script { name, body }
            if name.eq_ignore_ascii_case("ifs_credits") && body.starts_with(LUA50_MAGIC) =>
        {
            Some(body)
        }
        _ => None,
    });

    let Some(body) = body else {
        let _ = std::fs::remove_file(destination);
        return Ok(0);
    };

    let proto = lua50::undump(&body).map_err(|e| anyhow::anyhow!("undumping ifs_credits: {e}"))?;
    let env = lua50::evaluate_toplevel(proto);
    if let Some(reason) = &env.stopped {
        bail!("ifs_credits evaluation stopped early: {reason}");
    }

    let Some(LuaVal::Table(table_id)) = env.globals.get("CreditLines") else {
        bail!("Invalid shell credits table: missing CreditLines global");
    };
    let Some(lines_table) = env.tables.get(*table_id) else {
        bail!("Invalid shell credits table: invalid table id");
    };
    if lines_table.entries.is_empty() {
        bail!("Invalid shell credits table: empty CreditLines");
    }

    let mut ordered: Vec<(i64, usize)> = Vec::with_capacity(lines_table.entries.len());
    for (k, v) in &lines_table.entries {
        let LuaVal::Table(row_id) = v else {
            bail!("Invalid shell credits table: non-table entry");
        };
        let idx = match k {
            LuaKey::Int(i) => *i,
            _ => bail!("Invalid shell credits table: non-integer row key"),
        };
        ordered.push((idx, *row_id));
    }
    ordered.sort_by_key(|(idx, _)| *idx);

    let mut rows = Vec::with_capacity(ordered.len());
    for (_, row_id) in ordered {
        let Some(row) = env.tables.get(row_id) else {
            bail!("Invalid shell credits table: missing row table");
        };
        let no_ps2 = row
            .get_str("bNoPS2")
            .and_then(LuaVal::is_truthy)
            .unwrap_or(false);
        if no_ps2 {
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
        rows.push(CreditRow { text, heading });
    }

    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let json = serde_json::to_string(&rows).context("serializing shell credits")?;
    std::fs::write(destination, json)
        .with_context(|| format!("writing {}", destination.display()))?;
    Ok(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len() + 3);
        out.extend_from_slice(tag);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "openbf_extract_lua_{label}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extracts_nested_lvl_scripts_and_mcfg() {
        let scr_payload = [
            chunk(b"NAME", b"tat2g_con\0"),
            chunk(b"INFO", &[1]),
            chunk(b"BODY", b"\x1bLua\x50dummy_bytecode"),
        ]
        .concat();
        let plain_scr = [
            chunk(b"NAME", b"plain_script\0"),
            chunk(b"BODY", b"-- lua source\n"),
        ]
        .concat();
        let mcfg_payload = chunk(b"NAME", &0x1234_5678u32.to_le_bytes());

        let inner = [chunk(b"scr_", &scr_payload), chunk(b"mcfg", &mcfg_payload)].concat();
        let mut lvl_payload = Vec::new();
        lvl_payload.extend_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        lvl_payload.extend_from_slice(&(inner.len() as u32).to_le_bytes());
        lvl_payload.extend_from_slice(&inner);

        let ucfb_body = [chunk(b"lvl_", &lvl_payload), chunk(b"scr_", &plain_scr)].concat();
        let lvl_bytes = chunk(b"ucfb", &ucfb_body);

        let dir = temp_dir("nested");
        let lvl_path = dir.join("MISSION.LVL");
        let out_dir = dir.join("out");
        std::fs::write(&lvl_path, &lvl_bytes).unwrap();

        let report = extract_lvl_scripts(&lvl_path, &out_dir).unwrap();
        assert_eq!(
            report,
            ExtractReport {
                scripts: 2,
                configs: 1,
                warnings: Vec::new(),
            }
        );
        assert_eq!(
            std::fs::read(out_dir.join("tat2g_con.luac")).unwrap(),
            b"\x1bLua\x50dummy_bytecode"
        );
        assert_eq!(
            std::fs::read(out_dir.join("plain_script.lua")).unwrap(),
            b"-- lua source\n"
        );
        assert_eq!(
            std::fs::read(out_dir.join("mcfg_12345678.bin")).unwrap(),
            mcfg_payload
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skips_non_ucfb_file_cleanly() {
        let dir = temp_dir("non_ucfb");
        let lvl_path = dir.join("NOT_A_LVL.LVL");
        let out_dir = dir.join("out");
        std::fs::write(&lvl_path, b"not a ucfb file").unwrap();

        let report = extract_lvl_scripts(&lvl_path, &out_dir).unwrap();
        assert_eq!(report, ExtractReport::default());
        assert!(!out_dir.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_traversal_script_names_and_bounds_ucfb_depth() {
        assert!(sanitize_script_stem("../escape").is_err());
        assert!(sanitize_script_stem("/abs").is_err());
        assert!(sanitize_script_stem("sub\\file").is_err());
        assert!(sanitize_script_stem(".hidden").is_err());
        assert!(sanitize_script_stem("trailing.").is_err());
        assert!(sanitize_script_stem("CON").is_err());
        assert!(sanitize_script_stem("nul.lua").is_err());
        assert!(sanitize_script_stem("COM1").is_err());
        assert!(sanitize_script_stem("lpt9").is_err());
        assert_eq!(sanitize_script_stem("tat2g_con").unwrap(), "tat2g_con");

        // Odd/unsafe script names must be skipped with a warning rather than
        // aborting extraction of valid sibling scripts (S10).
        let odd_scr = chunk(
            b"scr_",
            &[chunk(b"NAME", b"weird:name\0"), chunk(b"BODY", b"-- odd\n")].concat(),
        );
        let good_scr = chunk(
            b"scr_",
            &[chunk(b"NAME", b"valid_scr\0"), chunk(b"BODY", b"-- ok\n")].concat(),
        );
        let dir = temp_dir("skip_odd");
        let lvl_path = dir.join("MIXED.LVL");
        let out_dir = dir.join("out");
        std::fs::write(&lvl_path, chunk(b"ucfb", &[odd_scr, good_scr].concat())).unwrap();
        let report = extract_lvl_scripts(&lvl_path, &out_dir).unwrap();
        assert_eq!(report.scripts, 1);
        assert_eq!(report.warnings.len(), 1);
        assert!(out_dir.join("valid_scr.lua").is_file());
        let _ = std::fs::remove_dir_all(&dir);

        // Deeply nested ucfb containers beyond MAX_UCFB_DEPTH must not stack overflow.
        let inner_scr = chunk(
            b"scr_",
            &[chunk(b"NAME", b"deep\0"), chunk(b"BODY", b"-- deep\n")].concat(),
        );
        let mut nested = inner_scr;
        for _ in 0..(MAX_UCFB_DEPTH + 4) {
            nested = chunk(b"ucfb", &nested);
        }
        let mut found = Vec::new();
        collect_scripts(&nested, &mut found);
        assert!(found.is_empty());
    }

    #[test]
    fn writes_shell_credits_for_real_scale_table_and_filters_rows() {
        use mungefs::lua50::{LuaConst, Op50};

        fn push_str(buf: &mut Vec<u8>, s: &str) {
            buf.extend(((s.len() + 1) as u32).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
            buf.push(0);
        }
        fn ins_abc(op: Op50, a: u32, b: u32, c: u32) -> u32 {
            (op as u32) | ((c & 0x1FF) << 6) | ((b & 0x1FF) << 15) | ((a & 0xFF) << 24)
        }
        fn ins_abx(op: Op50, a: u32, bx: u32) -> u32 {
            (op as u32) | ((bx & 0x3FFFF) << 6) | ((a & 0xFF) << 24)
        }

        // Build an 850-row CreditLines Lua 5.0 chunk matching BF2 SHELL.LVL scale:
        // rows 0..850 with every 10th row a heading (ColorB = 0.0) and every 50th
        // row marked bNoPS2 = true (filtered out -> 833 emitted rows).
        const TOTAL_ROWS: usize = 850;
        let mut consts = vec![
            LuaConst::Str("CreditLines".into()), // 0
            LuaConst::Str("str".into()),         // 1
            LuaConst::Str("ColorB".into()),      // 2
            LuaConst::Str("bNoPS2".into()),      // 3
            LuaConst::Num(0.0),                  // 4
            LuaConst::Bool(true),                // 5
            LuaConst::Str("Heading".into()),     // 6
            LuaConst::Str("Member".into()),      // 7
        ];
        let mut code = Vec::new();
        // R[0] = {} (CreditLines)
        code.push(ins_abc(Op50::NewTable, 0, 0, 0));
        for i in 0..TOTAL_ROWS {
            let idx_k = consts.len() as u32;
            consts.push(LuaConst::Num((i + 1) as f64));
            // R[1] = {} (row)
            code.push(ins_abc(Op50::NewTable, 1, 0, 0));
            // R[2] = "str"; R[3] = heading or member
            code.push(ins_abx(Op50::LoadK, 2, 1));
            code.push(ins_abx(Op50::LoadK, 3, if i % 10 == 0 { 6 } else { 7 }));
            code.push(ins_abc(Op50::SetTable, 1, 2, 3));
            if i % 10 == 0 {
                // row["ColorB"] = 0.0
                code.push(ins_abx(Op50::LoadK, 2, 2));
                code.push(ins_abx(Op50::LoadK, 3, 4));
                code.push(ins_abc(Op50::SetTable, 1, 2, 3));
            }
            if i % 50 == 0 {
                // row["bNoPS2"] = true
                code.push(ins_abx(Op50::LoadK, 2, 3));
                code.push(ins_abx(Op50::LoadK, 3, 5));
                code.push(ins_abc(Op50::SetTable, 1, 2, 3));
            }
            // R[2] = i + 1; CreditLines[R[2]] = R[1]
            code.push(ins_abx(Op50::LoadK, 2, idx_k));
            code.push(ins_abc(Op50::SetTable, 0, 2, 1));
        }
        code.push(ins_abx(Op50::SetGlobal, 0, 0));
        code.push(ins_abc(Op50::Return, 0, 1, 0));

        let mut luac = Vec::new();
        luac.extend_from_slice(b"\x1bLua\x50\x01\x04\x04\x04\x06\x08\x09\x09\x04");
        #[allow(clippy::approx_constant)]
        luac.extend(3.1415926f32.to_le_bytes());
        push_str(&mut luac, "@ifs_credits");
        luac.extend(0u32.to_le_bytes());
        luac.extend([0u8, 0, 0, 16]);
        luac.extend(0u32.to_le_bytes());
        luac.extend(0u32.to_le_bytes());
        luac.extend(0u32.to_le_bytes());
        luac.extend((consts.len() as u32).to_le_bytes());
        for c in &consts {
            match c {
                LuaConst::Nil => luac.push(0),
                LuaConst::Bool(b) => {
                    luac.push(1);
                    luac.push(u8::from(*b));
                }
                LuaConst::Num(n) => {
                    luac.push(3);
                    luac.extend((*n as f32).to_le_bytes());
                }
                LuaConst::Str(s) => {
                    luac.push(4);
                    push_str(&mut luac, s);
                }
            }
        }
        luac.extend(0u32.to_le_bytes()); // protos
        luac.extend((code.len() as u32).to_le_bytes());
        for ins in &code {
            luac.extend(ins.to_le_bytes());
        }

        let scr = chunk(
            b"scr_",
            &[chunk(b"NAME", b"ifs_credits\0"), chunk(b"BODY", &luac)].concat(),
        );
        let shell_lvl_bytes = chunk(b"ucfb", &scr);

        let dir = temp_dir("shell_credits");
        let shell_lvl = dir.join("SHELL.LVL");
        let out_json = dir.join("credits.json");
        std::fs::write(&shell_lvl, &shell_lvl_bytes).unwrap();

        let count = write_shell_credits(&shell_lvl, &out_json).unwrap();
        let expected_filtered = TOTAL_ROWS.div_ceil(50);
        assert_eq!(count, TOTAL_ROWS - expected_filtered);

        let parsed: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
        assert_eq!(parsed.len(), count);
        // Row 0 (i=0) was filtered out by bNoPS2; first remaining row is i=1 (Member).
        assert_eq!(parsed[0]["text"], "Member");
        assert_eq!(parsed[0]["heading"], false);
        // Row i=10 (index 9 in filtered list) is a Heading.
        assert_eq!(parsed[9]["text"], "Heading");
        assert_eq!(parsed[9]["heading"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires OPENBF_TEST_SHELL_LVL pointing to a real BF2 SHELL.LVL"]
    fn real_shell_lvl_credits_succeed_without_hitting_eval_stop() {
        let shell_lvl = std::path::PathBuf::from(
            std::env::var("OPENBF_TEST_SHELL_LVL").expect("OPENBF_TEST_SHELL_LVL env var"),
        );
        let dir = temp_dir("real_shell");
        let out_json = dir.join("credits.json");
        let count = write_shell_credits(&shell_lvl, &out_json)
            .expect("real SHELL.LVL write_shell_credits must succeed without env.stopped");
        let rust_rows: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
        println!(
            "Rust write_shell_credits({}): {count} rows, first={}, last={}",
            shell_lvl.display(),
            rust_rows.first().unwrap(),
            rust_rows.last().unwrap()
        );
        assert!(count > 500, "expected >500 credit rows, got {count}");
        assert_eq!(rust_rows.len(), count);
        // Optional parity with the Python writer:
        // gen_missions.py --shell-credits SHELL.LVL expected.json
        if let Ok(expected) = std::env::var("OPENBF_TEST_SHELL_CREDITS_EXPECTED") {
            let py_rows: Vec<serde_json::Value> =
                serde_json::from_str(&std::fs::read_to_string(expected).unwrap()).unwrap();
            assert_eq!(rust_rows, py_rows, "Rust and Python credits differ");
            println!("parity with Python: {} rows identical", py_rows.len());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Parity with scripts/extract_lua.py on a real LVL:
    /// python3 scripts/extract_lua.py LVL --out EXPECTED, then run this with
    /// OPENBF_TEST_LVL=LVL OPENBF_TEST_LVL_EXPECTED_DIR=EXPECTED.
    #[test]
    #[ignore = "requires OPENBF_TEST_LVL and OPENBF_TEST_LVL_EXPECTED_DIR"]
    fn real_lvl_extraction_matches_python() {
        let lvl = std::path::PathBuf::from(std::env::var("OPENBF_TEST_LVL").unwrap());
        let expected =
            std::path::PathBuf::from(std::env::var("OPENBF_TEST_LVL_EXPECTED_DIR").unwrap());
        let dir = temp_dir("real_lvl");
        extract_lvl_scripts(&lvl, &dir).expect("extract real LVL");
        fn files(root: &Path) -> Vec<(String, Vec<u8>)> {
            let mut out = Vec::new();
            let mut stack = vec![root.to_path_buf()];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else {
                        let rel = p
                            .strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/");
                        out.push((rel, std::fs::read(&p).unwrap()));
                    }
                }
            }
            out.sort();
            out
        }
        let (rust, py) = (files(&dir), files(&expected));
        let names = |v: &[(String, Vec<u8>)]| v.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(names(&rust), names(&py), "file lists differ");
        for ((n, a), (_, b)) in rust.iter().zip(&py) {
            assert!(a == b, "{n} differs");
        }
        println!("parity with Python: {} files identical", rust.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
