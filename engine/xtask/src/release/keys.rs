//! release keys: read the update signing keys built into the launcher.
//!
//! The launcher trusts only the minisign public keys in
//! EMBEDDED_SIGNING_PUBKEYS (launcher/src/updater/verify.rs). The first is
//! the release key CI signs with; the second is the offline spare. Release
//! tooling uses this to refuse a release whose launcher could never verify
//! an update.
//!
//!     cargo xtask release keys check [--min 2] [--verify-rs PATH]
//!     cargo xtask release keys key --index 0 [--verify-rs PATH]
//!
//! Only public keys are read or printed. Nothing here touches a secret key.

use crate::util::{py_repr, py_splitlines, repo_root, usage, Args};
use anyhow::{bail, Result};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Release key plus spare.
pub const MIN_KEYS: usize = 2;

static LIST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?s)pub\s+const\s+EMBEDDED_SIGNING_PUBKEYS\s*:\s*&\[\s*&str\s*\]\s*=\s*&\[(.*?)\]\s*;",
    )
    .unwrap()
});
static STR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"\\]*)""#).unwrap());

/// verify.rs in this checkout.
pub fn default_verify_rs() -> PathBuf {
    repo_root().join("engine/crates/launcher/src/updater/verify.rs")
}

/// The key strings of EMBEDDED_SIGNING_PUBKEYS in order. Line comments are
/// dropped first, so a commented-out key does not count. Every string must
/// be a well-formed minisign Ed25519 public key.
pub fn parse_pubkeys(text: &str) -> Result<Vec<String>> {
    let Some(m) = LIST.captures(text) else {
        bail!("EMBEDDED_SIGNING_PUBKEYS not found in verify.rs");
    };
    let body: Vec<&str> = py_splitlines(&m[1])
        .into_iter()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect();
    let body = body.join("\n");
    let keys: Vec<String> = STR.captures_iter(&body).map(|c| c[1].to_string()).collect();
    for key in &keys {
        key_id(key)?;
    }
    Ok(keys)
}

/// Read and parse a verify.rs file.
pub fn read_pubkeys(verify_rs: &Path) -> Result<Vec<String>> {
    parse_pubkeys(&std::fs::read_to_string(verify_rs)?)
}

/// Strict standard base64 (no whitespace, padding only at the end).
/// Unused low bits of the last char are ignored, as Python does.
pub(crate) fn b64decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 {
        return None;
    }
    let data = &bytes[..bytes.len() - pad];
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0;
    for &b in data {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // One data char in the last quad cannot hold a byte.
    if data.len() % 4 == 1 {
        return None;
    }
    Some(out)
}

/// The minisign key ID (upper-case hex, as minisign prints it).
pub fn key_id(pubkey: &str) -> Result<String> {
    let Some(raw) = b64decode(pubkey) else {
        bail!("embedded key is not base64: {}", py_repr(pubkey));
    };
    if raw.len() != 42 || &raw[..2] != b"Ed" {
        bail!(
            "embedded key is not a minisign Ed25519 public key: {}",
            py_repr(pubkey)
        );
    }
    Ok(raw[2..10]
        .iter()
        .rev()
        .map(|b| format!("{b:02X}"))
        .collect())
}

/// Refuse fewer than `minimum` keys, or the same key twice.
pub fn require_keys(keys: &[String], minimum: usize) -> Result<()> {
    if keys.len() < minimum {
        bail!(
            "launcher embeds {} update signing key(s), need at least {minimum} \
             (release key first, then the spare): a release now could never be updated",
            keys.len()
        );
    }
    let mut seen = std::collections::HashSet::new();
    if !keys.iter().all(|k| seen.insert(k)) {
        bail!("EMBEDDED_SIGNING_PUBKEYS lists the same key twice");
    }
    Ok(())
}

/// cargo xtask release keys <check|key> ...
pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    let verify_rs = a
        .value("--verify-rs")?
        .map(PathBuf::from)
        .unwrap_or_else(default_verify_rs);
    let min = a.int("--min")?;
    let index = a.int("--index")?;
    let cmd = a.positional(1, "check | key")?.remove(0);
    match cmd.as_str() {
        "check" if index.is_none() => {}
        "key" if min.is_none() && index.is_some() => {}
        "key" if index.is_none() => return usage("key: --index is required"),
        _ => return usage("usage: release keys check [--min N] | key --index N"),
    }
    match keys_cmd(&cmd, &verify_rs, min, index) {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("error: {e}");
            Ok(1)
        }
    }
}

fn keys_cmd(cmd: &str, verify_rs: &Path, min: Option<i64>, index: Option<i64>) -> Result<()> {
    let keys = read_pubkeys(verify_rs)?;
    if cmd == "check" {
        let min = min.unwrap_or(MIN_KEYS as i64).max(0) as usize;
        require_keys(&keys, min)?;
        let ids: Vec<String> = keys.iter().map(|k| key_id(k)).collect::<Result<_>>()?;
        println!(
            "launcher embeds {} update signing keys: {}",
            keys.len(),
            ids.join(", ")
        );
        return Ok(());
    }
    let index = index.unwrap_or(0);
    if index < 0 || index as usize >= keys.len() {
        bail!("no embedded key at index {index} ({} embedded)", keys.len());
    }
    println!("{}", keys[index as usize]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE_KEY: &str = "RWSU6VwSxGL/41MXdM0wyfsbKc4ALZEvFhSExZ4vhLTKTKdFZGAEHiTr";
    const SPARE_KEY: &str = "RWReYprukd9qQ5gpE+OeDOXBN+Msuo9upLToR0F33PXcAo7ibjz17NPf";

    fn verify_rs_text(keys: &[&str], commented: &[&str]) -> String {
        let mut lines: Vec<String> = keys.iter().map(|k| format!("    \"{k}\",")).collect();
        lines.extend(commented.iter().map(|k| format!("    // \"{k}\",")));
        format!(
            "/// Keys.\npub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[\n{}\n];\n\npub fn other() {{}}\n",
            lines.join("\n")
        )
    }

    #[test]
    fn real_verify_rs_embeds_release_key_then_spare() {
        let keys = read_pubkeys(&default_verify_rs()).unwrap();
        require_keys(&keys, MIN_KEYS).unwrap();
        assert_eq!(keys, [RELEASE_KEY, SPARE_KEY]);
        // Key IDs must match docs/release-signing.md.
        assert_eq!(key_id(&keys[0]).unwrap(), "E3FF62C4125CE994");
        assert_eq!(key_id(&keys[1]).unwrap(), "436ADF91EE9A625E");
        let doc = std::fs::read_to_string(repo_root().join("docs/release-signing.md")).unwrap();
        for k in &keys {
            assert!(doc.contains(&key_id(k).unwrap()));
        }
    }

    #[test]
    fn too_few_keys_or_commented_keys_fail() {
        for text in [
            "pub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[];\n".to_string(),
            verify_rs_text(&[RELEASE_KEY], &[]),
            verify_rs_text(&[RELEASE_KEY], &[SPARE_KEY]),
        ] {
            let keys = parse_pubkeys(&text).unwrap();
            let err = require_keys(&keys, MIN_KEYS).unwrap_err().to_string();
            assert!(err.contains("need at least 2"), "{err}");
        }
        let twice = [RELEASE_KEY.to_string(), RELEASE_KEY.to_string()];
        let err = require_keys(&twice, MIN_KEYS).unwrap_err().to_string();
        assert!(err.contains("twice"), "{err}");
    }

    #[test]
    fn malformed_key_or_missing_const_fails() {
        let err = parse_pubkeys("pub const OTHER: &[&str] = &[];\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("not found"), "{err}");
        let err = parse_pubkeys(&verify_rs_text(&[RELEASE_KEY, "RWnotakey"], &[]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not base64: 'RWnotakey'"), "{err}");
        // Valid base64 but the wrong length.
        let err = key_id("RWQAAAAA").unwrap_err().to_string();
        assert!(err.contains("not a minisign"), "{err}");
    }

    #[test]
    fn base64_is_strict() {
        assert_eq!(b64decode("TWFu").unwrap(), b"Man");
        assert_eq!(b64decode("TWE=").unwrap(), b"Ma");
        assert_eq!(b64decode("TQ==").unwrap(), b"M");
        assert_eq!(b64decode("").unwrap(), b"");
        for bad in ["TWF", "TW=u", "T===", "TWF u", "TWFu\n", "TQ=\u{e9}"] {
            assert!(b64decode(bad).is_none(), "{bad:?}");
        }
    }
}
