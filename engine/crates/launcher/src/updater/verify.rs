//! Minisign Ed25519 signature verification, SHA-256 streaming checksums, and
//! manifest tag-binding validation.

use super::ReleaseManifest;
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Embedded minisign Ed25519 public keys trusted to sign `SHA256SUMS.txt`.
///
/// The first is the release key the release workflow signs with. The second is a
/// spare kept offline: if the release key is ever lost or leaked, releases are
/// signed with the spare and the release key is removed here. When the list is
/// empty, update verification fails closed so unsigned releases are never accepted.
pub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[
    // Release key, minisign key ID E3FF62C4125CE994.
    "RWSU6VwSxGL/41MXdM0wyfsbKc4ALZEvFhSExZ4vhLTKTKdFZGAEHiTr",
    // Spare key, minisign key ID 436ADF91EE9A625E.
    "RWReYprukd9qQ5gpE+OeDOXBN+Msuo9upLToR0F33PXcAo7ibjz17NPf",
];

/// Parse a `SHA256SUMS.txt` file and return the expected lowercase hex digest for `filename`.
pub fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let clean_name = name.trim_start_matches('*').trim_start_matches("./");
        if clean_name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Compute lowercase hex SHA-256 of a file on disk by streaming in 64 KiB chunks.
pub fn sha256_file(path: &Path) -> Result<String> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Parse `release-manifest.json` text and verify its `version` exact-matches
/// `expected_tag` (no SemVer coercion so prereleases cannot masquerade as finals).
pub fn parse_and_verify_manifest(raw: &str, expected_tag: &str) -> Result<ReleaseManifest> {
    let manifest: ReleaseManifest =
        serde_json::from_str(raw).context("parsing release-manifest.json")?;
    if manifest.version.trim() != expected_tag.trim() {
        bail!(
            "manifest version '{}' does not match release tag '{}'",
            manifest.version,
            expected_tag
        );
    }
    Ok(manifest)
}

/// Verify a minisign signature over `payload` using [`EMBEDDED_SIGNING_PUBKEYS`].
/// Fails closed if no signing keys are embedded.
pub fn verify_minisign(payload: &[u8], sig_text: &str) -> Result<String> {
    if EMBEDDED_SIGNING_PUBKEYS.is_empty() {
        bail!("release signing key is not configured in this build");
    }
    verify_minisign_with_keys(payload, sig_text, EMBEDDED_SIGNING_PUBKEYS)
}

/// Verify a minisign signature over `payload` and confirm the signed trusted
/// comment binds the exact `expected_tag` (e.g. `tag:v0.2.0`) to prevent replay.
pub fn verify_minisign_for_tag(payload: &[u8], sig_text: &str, expected_tag: &str) -> Result<()> {
    if EMBEDDED_SIGNING_PUBKEYS.is_empty() {
        bail!("release signing key is not configured in this build");
    }
    verify_minisign_with_keys_for_tag(payload, sig_text, EMBEDDED_SIGNING_PUBKEYS, expected_tag)
}

/// Verify a minisign signature against `pubkeys` and confirm its signed trusted
/// comment exact-matches `expected_tag` (so `tag:v0.2.0-rc1` is rejected for `v0.2.0`).
pub fn verify_minisign_with_keys_for_tag(
    payload: &[u8],
    sig_text: &str,
    pubkeys: &[&str],
    expected_tag: &str,
) -> Result<()> {
    let trusted_comment = verify_minisign_with_keys(payload, sig_text, pubkeys)?;
    let expected = expected_tag.trim();
    if expected.is_empty() {
        bail!("empty expected release tag");
    }
    let signed_tag = trusted_comment.split_whitespace().find_map(|tok| {
        tok.strip_prefix("tag:")
            .or_else(|| tok.strip_prefix("release:"))
    });
    let Some(signed_tag) = signed_tag else {
        bail!("signed trusted comment does not bind a release tag");
    };
    if signed_tag != expected {
        bail!("signed release tag '{signed_tag}' does not match expected '{expected}'");
    }
    Ok(())
}

/// Verify a minisign `.minisig` document over `payload` against one or more
/// minisign public keys (either 1-line base64 or 2-line `.pub` format) and
/// return the verified trusted comment text.
pub fn verify_minisign_with_keys(
    payload: &[u8],
    sig_text: &str,
    pubkeys: &[&str],
) -> Result<String> {
    let lines: Vec<&str> = sig_text.lines().map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() < 4 {
        bail!("invalid minisign signature: expected at least 4 lines");
    }
    if !lines[0].starts_with("untrusted comment:") {
        bail!("invalid minisign signature: missing untrusted comment");
    }
    let sig_bin = base64::engine::general_purpose::STANDARD
        .decode(lines[1].trim())
        .context("decoding minisign signature block")?;
    if sig_bin.len() != 74 {
        bail!(
            "invalid minisign signature length: expected 74 bytes, got {}",
            sig_bin.len()
        );
    }
    let alg = &sig_bin[0..2];
    let prehashed = match alg {
        b"Ed" => false,
        b"ED" => true,
        _ => bail!("unsupported minisign algorithm"),
    };
    let sig_key_id = &sig_bin[2..10];
    let primary_sig =
        Signature::from_slice(&sig_bin[10..74]).context("parsing primary Ed25519 signature")?;

    let trusted_comment = lines[2]
        .strip_prefix("trusted comment: ")
        .ok_or_else(|| anyhow!("invalid minisign signature: missing trusted comment"))?;
    let global_sig_bin = base64::engine::general_purpose::STANDARD
        .decode(lines[3].trim())
        .context("decoding minisign global signature")?;
    let global_sig =
        Signature::from_slice(&global_sig_bin).context("parsing global Ed25519 signature")?;

    let mut global_msg = Vec::with_capacity(64 + trusted_comment.len());
    global_msg.extend_from_slice(&sig_bin[10..74]);
    global_msg.extend_from_slice(trusted_comment.as_bytes());

    let digest;
    let signed_payload: &[u8] = if prehashed {
        digest = blake2b_512(payload);
        &digest
    } else {
        payload
    };

    for raw_pk in pubkeys {
        let (pk_id, vk) = parse_minisign_pubkey(raw_pk)?;
        if pk_id != sig_key_id {
            continue;
        }
        vk.verify(signed_payload, &primary_sig)
            .context("minisign payload signature verification failed")?;
        vk.verify(&global_msg, &global_sig)
            .context("minisign trusted-comment signature verification failed")?;
        return Ok(trusted_comment.to_owned());
    }

    bail!("minisign signature key ID does not match any trusted public key")
}

fn parse_minisign_pubkey(raw: &str) -> Result<([u8; 8], VerifyingKey)> {
    let b64 = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
        .ok_or_else(|| anyhow!("empty minisign public key"))?;
    let bin = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .context("decoding minisign public key")?;
    if bin.len() != 42 || &bin[0..2] != b"Ed" {
        bail!("invalid minisign public key format");
    }
    let mut key_id = [0u8; 8];
    key_id.copy_from_slice(&bin[2..10]);
    let mut pk_bytes = [0u8; 32];
    pk_bytes.copy_from_slice(&bin[10..42]);
    let vk = VerifyingKey::from_bytes(&pk_bytes).context("invalid Ed25519 public key")?;
    Ok((key_id, vk))
}

/// Pure-Rust unkeyed BLAKE2b-512 (RFC 7693) for minisign `ED` prehashed mode.
fn blake2b_512(input: &[u8]) -> [u8; 64] {
    const IV: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    const SIGMA: [[usize; 16]; 12] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    ];

    fn g(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }

    fn compress(h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool) {
        let mut m = [0u64; 16];
        for (i, &chunk) in block.as_chunks::<8>().0.iter().enumerate() {
            m[i] = u64::from_le_bytes(chunk);
        }
        let mut v = [0u64; 16];
        v[..8].copy_from_slice(h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= t as u64;
        v[13] ^= (t >> 64) as u64;
        if last {
            v[14] = !v[14];
        }
        for s in &SIGMA {
            g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
            g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
            g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
            g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
            g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
            g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
            g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
            g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
        }
        for i in 0..8 {
            h[i] ^= v[i] ^ v[i + 8];
        }
    }

    let mut h = IV;
    h[0] ^= 0x0101_0000 ^ 64;

    let mut offset = 0usize;
    let mut t: u128 = 0;
    while input.len().saturating_sub(offset) > 128 {
        let mut block = [0u8; 128];
        block.copy_from_slice(&input[offset..offset + 128]);
        offset += 128;
        t += 128;
        compress(&mut h, &block, t, false);
    }

    let rem = &input[offset..];
    let mut last_block = [0u8; 128];
    last_block[..rem.len()].copy_from_slice(rem);
    t += rem.len() as u128;
    compress(&mut h, &last_block, t, true);

    let mut out = [0u8; 64];
    for (i, word) in h.iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&word.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    // Made with the real minisign 0.12 CLI and a throwaway key (secret key not
    // kept): -G -W, then -S (prehashed ED) and -S -l (legacy Ed), trusted
    // comment "timestamp:...<TAB>file:SHA256SUMS.txt<TAB>tag:v0.2.0".
    const FIXTURE_PUB: &str = r#"untrusted comment: minisign public key 925FAFB91DCB067A
RWR6Bssdua9fkjeO1PVLEkTjp07ODiGRDHOMXbngjZSBaTqmI8pG1XND
"#;
    const FIXTURE_SUMS: &[u8] = br#"aaaa  openbf-linux-x64.tar.gz
bbbb  release-manifest.json
"#;
    const FIXTURE_SIG_ED: &str = r#"untrusted comment: signature from minisign secret key
RUR6Bssdua9fkoaZjUsOtOsKvXoQB7Di/4TADPW4XIaK3R09lojAVunM3i5z1hACyos5XM/TB0r0ItMP6jDkInSWwrHSv+56hQ4=
trusted comment: timestamp:1765400000	file:SHA256SUMS.txt	tag:v0.2.0
kFm+xxseMwp5VDd8Zkt7X5OkdPv9lRd8nvvJeGtQLepXouAsLRMV3s/uKGYpo0qdW41UBGrZDh5UILGxU7eGAw==
"#;
    const FIXTURE_SIG_LEGACY: &str = r#"untrusted comment: signature from minisign secret key
RWR6Bssdua9fkl06wW2Q8difFeFsUy/1y1OkDo61NXJhuKPmsML9jnsJqYnLl1SEw+2fgeRbtuY8sBlul+2dTUZE2lCwHsIaGwE=
trusted comment: timestamp:1765400000	file:SHA256SUMS.txt	tag:v0.2.0
TRwwAB11wDthTvQcNb0iLTtuTiLGwdo46FKeO59VU8xMzIwvJHZDk6NsQ7njhz30OH/eMfPDk9+u2vdgEgYADw==
"#;

    #[test]
    fn real_minisign_cli_signatures_verify_and_bind_the_tag() {
        for sig in [FIXTURE_SIG_ED, FIXTURE_SIG_LEGACY] {
            verify_minisign_with_keys_for_tag(FIXTURE_SUMS, sig, &[FIXTURE_PUB], "v0.2.0")
                .expect("real minisign signature must verify");
            assert!(
                verify_minisign_with_keys_for_tag(FIXTURE_SUMS, sig, &[FIXTURE_PUB], "v0.2.1")
                    .is_err()
            );
            let mut tampered = FIXTURE_SUMS.to_vec();
            tampered[0] ^= 1;
            assert!(verify_minisign_with_keys(&tampered, sig, &[FIXTURE_PUB]).is_err());
        }
    }

    pub(crate) fn make_minisign_test_pair(
        seed: [u8; 32],
        key_id: [u8; 8],
        payload: &[u8],
        trusted_comment: &str,
        prehashed: bool,
    ) -> (String, String) {
        let sk = SigningKey::from_bytes(&seed);
        let vk = sk.verifying_key();

        let mut pk_bin = Vec::with_capacity(42);
        pk_bin.extend_from_slice(b"Ed");
        pk_bin.extend_from_slice(&key_id);
        pk_bin.extend_from_slice(vk.as_bytes());
        let pk_b64 = base64::engine::general_purpose::STANDARD.encode(pk_bin);
        let pubkey_file = format!("untrusted comment: test pubkey\n{pk_b64}\n");

        let alg: &[u8; 2] = if prehashed { b"ED" } else { b"Ed" };
        let digest;
        let to_sign: &[u8] = if prehashed {
            digest = blake2b_512(payload);
            &digest
        } else {
            payload
        };
        let primary_sig = sk.sign(to_sign);

        let mut sig_bin = Vec::with_capacity(74);
        sig_bin.extend_from_slice(alg);
        sig_bin.extend_from_slice(&key_id);
        sig_bin.extend_from_slice(&primary_sig.to_bytes());
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig_bin);

        let mut global_msg = Vec::new();
        global_msg.extend_from_slice(&primary_sig.to_bytes());
        global_msg.extend_from_slice(trusted_comment.as_bytes());
        let global_sig = sk.sign(&global_msg);
        let global_b64 = base64::engine::general_purpose::STANDARD.encode(global_sig.to_bytes());

        let sig_file = format!(
            "untrusted comment: signature from test key\n{sig_b64}\ntrusted comment: {trusted_comment}\n{global_b64}\n"
        );
        (pubkey_file, sig_file)
    }

    #[test]
    fn blake2b_512_matches_rfc7693_vector() {
        let digest = blake2b_512(b"abc");
        let expected: [u64; 8] = [
            0xba80_a53f_981c_4d0d,
            0x6a27_97b6_9f12_f6e9,
            0x4c21_2f14_685a_c4b7,
            0x4b12_bb6f_dbff_a2d1,
            0x7d87_c539_2aab_792d,
            0xc252_d5de_4533_cc95,
            0x18d3_8aa8_dbf1_925a,
            0xb923_86ed_d400_9923,
        ];
        let mut expected_bytes = [0u8; 64];
        for (i, word) in expected.iter().enumerate() {
            expected_bytes[i * 8..(i + 1) * 8].copy_from_slice(&word.to_be_bytes());
        }
        assert_eq!(digest, expected_bytes);
    }

    #[test]
    fn minisign_verifies_ed_prehashed_key_id_rotation_and_exact_tag() {
        let payload = b"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  openbf-linux-x64.tar.gz\n";
        let seed = [7u8; 32];
        let key_id = [1, 2, 3, 4, 5, 6, 7, 8];

        for prehashed in [false, true] {
            let (pk, sig) = make_minisign_test_pair(
                seed,
                key_id,
                payload,
                "timestamp:1700000000\tfile:SHA256SUMS.txt\ttag:v0.2.0 ",
                prehashed,
            );
            // Preserves trailing space in trusted comment and exact-matches tag:v0.2.0.
            verify_minisign_with_keys_for_tag(payload, &sig, &[&pk], "v0.2.0")
                .expect("valid signature");

            // Prerelease tag mismatch must fail (exact tag comparison, no SemVer coercion).
            let (rc_pk, rc_sig) = make_minisign_test_pair(
                seed,
                key_id,
                payload,
                "timestamp:1700000000\tfile:SHA256SUMS.txt\ttag:v0.2.0-rc1",
                prehashed,
            );
            assert!(
                verify_minisign_with_keys_for_tag(payload, &rc_sig, &[&rc_pk], "v0.2.0").is_err(),
                "prerelease tag:v0.2.0-rc1 must not satisfy v0.2.0"
            );

            // Tampered payload and tampered trusted comment must fail.
            assert!(verify_minisign_with_keys(b"tampered", &sig, &[&pk]).is_err());
            let bad_comment = sig.replace("SHA256SUMS.txt", "EVIL.txt");
            assert!(verify_minisign_with_keys(payload, &bad_comment, &[&pk]).is_err());

            // Same keypair with a DIFFERENT key ID must fail (S6).
            let (same_key_wrong_id_pk, _) =
                make_minisign_test_pair(seed, [9, 9, 9, 9, 9, 9, 9, 9], payload, "x", prehashed);
            assert!(verify_minisign_with_keys(payload, &sig, &[&same_key_wrong_id_pk]).is_err());

            // Key rotation (S6): list [primary_pk, spare_pk], verify signature from spare_pk.
            let (spare_pk, spare_sig) = make_minisign_test_pair(
                [42u8; 32],
                [8, 7, 6, 5, 4, 3, 2, 1],
                payload,
                "timestamp:1700000000\tfile:SHA256SUMS.txt\ttag:v0.2.0",
                prehashed,
            );
            verify_minisign_with_keys_for_tag(payload, &spare_sig, &[&pk, &spare_pk], "v0.2.0")
                .expect("spare rotation key must verify");
        }

        // A signature from a key that is not embedded must fail.
        let (_, sig) = make_minisign_test_pair(seed, key_id, payload, "tag:v0.2.0", true);
        assert!(verify_minisign(payload, &sig).is_err());
        assert!(verify_minisign_for_tag(payload, &sig, "v0.2.0").is_err());
    }

    #[test]
    fn parse_and_verify_manifest_rejects_mismatched_version() {
        let raw = r#"{"version":"v0.1.0","platforms":{}}"#;
        assert!(parse_and_verify_manifest(raw, "v0.1.0").is_ok());
        assert!(
            parse_and_verify_manifest(raw, "v0.2.0").is_err(),
            "manifest version v0.1.0 must be rejected when expecting v0.2.0"
        );
        let rc_raw = r#"{"version":"v0.2.0-rc1","platforms":{}}"#;
        assert!(
            parse_and_verify_manifest(rc_raw, "v0.2.0").is_err(),
            "prerelease manifest version must be rejected when expecting v0.2.0"
        );
    }

    #[test]
    fn parses_sha256sums_and_hashes_file() {
        let sums = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  openbf-linux-x64.tar.gz\n\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *openbf-windows-x64.zip\n";
        assert_eq!(
            parse_sha256sums(sums, "openbf-linux-x64.tar.gz").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256sums(sums, "openbf-windows-x64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256sums(sums, "missing.tar.gz"), None);

        let path = std::env::temp_dir().join(format!("openbf_sha_test_{}", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = std::fs::remove_file(&path);
    }

    // Signed with the real release and spare secret keys (minisign 0.12 CLI).
    const EMBEDDED_CHECK_SUMS: &[u8] =
        b"aaaa  openbf-linux-x64.tar.gz\nbbbb  release-manifest.json\n";
    const EMBEDDED_CHECK_SIG_RELEASE: &str = r#"untrusted comment: signature from minisign secret key
RUSU6VwSxGL/455jAhO8ew4bJ0MPzXyPy1+rlTv3O75Qq31upe3VbB9tKURTtP49VHk0oU5OQee9zx2Iu8U+VBvDwAxySPUQ+ww=
trusted comment: timestamp:1765400000	file:SHA256SUMS.txt	tag:v0.0.0-keycheck
M9jBOqTAd3XhLzJTZGJB3Sm78Zd8SUtf6V9dOp7PSla8ENflwy+p2CUfhRweIZpocLPhRaPOyE0OEJLzDf44CQ==
"#;
    const EMBEDDED_CHECK_SIG_SPARE: &str = r#"untrusted comment: signature from minisign secret key
RUReYprukd9qQ6yJ2/wGYzhu9CJMgMYqEc8slmVEnH65nbTir1aTaVhP4WxcnY7KINTEaYh9nZLGQ5MHQlwSgYz8ZRjTZg007wA=
trusted comment: timestamp:1765400000	file:SHA256SUMS.txt	tag:v0.0.0-keycheck
oYZdpYUUbRw7oaex8jS3XAc3Kxd89FKfhbsXMs/leRtC1+4uP4/gbwl+u0K/prHytlViXl6jg2NSxHDmj5eGCg==
"#;

    #[test]
    fn embedded_release_and_spare_keys_verify_their_signatures() {
        assert_eq!(EMBEDDED_SIGNING_PUBKEYS.len(), 2);
        for sig in [EMBEDDED_CHECK_SIG_RELEASE, EMBEDDED_CHECK_SIG_SPARE] {
            verify_minisign_for_tag(EMBEDDED_CHECK_SUMS, sig, "v0.0.0-keycheck")
                .expect("embedded key must verify its own signature");
            assert!(verify_minisign_for_tag(EMBEDDED_CHECK_SUMS, sig, "v0.0.1").is_err());
            assert!(verify_minisign(b"tampered", sig).is_err());
        }
        // Each signature verifies against its own key only.
        let sums = EMBEDDED_CHECK_SUMS;
        let release = &[EMBEDDED_SIGNING_PUBKEYS[0]];
        let spare = &[EMBEDDED_SIGNING_PUBKEYS[1]];
        assert!(verify_minisign_with_keys(sums, EMBEDDED_CHECK_SIG_RELEASE, release).is_ok());
        assert!(verify_minisign_with_keys(sums, EMBEDDED_CHECK_SIG_RELEASE, spare).is_err());
        assert!(verify_minisign_with_keys(sums, EMBEDDED_CHECK_SIG_SPARE, spare).is_ok());
        assert!(verify_minisign_with_keys(sums, EMBEDDED_CHECK_SIG_SPARE, release).is_err());
    }
}
