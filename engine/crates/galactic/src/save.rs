//! Binary save format for Galactic Conquest (§4.4).
//!
//! Layout:
//!   [0..4]   magic `b"OBGC"`
//!   [4..6]   format version (`u16` LE, `STATE_FORMAT_VERSION`)
//!   [6..10]  payload length (`u32` LE)
//!   [10..10+len] zstd-compressed canonical RON payload
//!   [10+len..14+len] CRC-32 (`u32` LE) over the compressed payload
//!
//! Atomic write: temp file -> flush & sync -> rename.
//! No migration: any version mismatch or checksum error is refused cleanly.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::state::{GcState, STATE_FORMAT_VERSION};

pub const SAVE_MAGIC: [u8; 4] = *b"OBGC";
pub const SAVE_EXTENSION: &str = "gcs";
const HEADER_LEN: usize = 4 + 2 + 4;
const TRAILER_LEN: usize = 4;
const ZSTD_LEVEL: i32 = 3;
/// Cap decompressed payload size to guard against malformed inputs.
const MAX_DECOMPRESSED_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    Io(String),
    BadMagic,
    UnsupportedVersion {
        found: u16,
        expected: u16,
    },
    Truncated,
    ChecksumMismatch {
        expected: u32,
        actual: u32,
    },
    Codec(String),
    /// The header's galaxy digest, the stored galaxy digest and the digest of the stored
    /// galaxy do not all agree.
    GalaxyDigestMismatch {
        header: String,
        galaxy: String,
    },
    /// The decoded state holds a value the rules cannot use (such as side 2).
    Invalid(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(s) => write!(f, "I/O error: {s}"),
            Self::BadMagic => write!(f, "not an openbf Galactic Conquest save (bad magic)"),
            Self::UnsupportedVersion { found, expected } => {
                write!(f, "unsupported save version {found} (expected {expected})")
            }
            Self::Truncated => write!(f, "save file is truncated or has trailing garbage"),
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "save checksum mismatch (expected {expected:#010x}, got {actual:#010x})"
            ),
            Self::Codec(s) => write!(f, "save decode error: {s}"),
            Self::GalaxyDigestMismatch { header, galaxy } => write!(
                f,
                "save galaxy digest mismatch (header {header}, galaxy {galaxy})"
            ),
            Self::Invalid(s) => write!(f, "save holds an invalid state: {s}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Encode `GcState` into the deterministic binary save format.
pub fn encode_save(state: &GcState) -> Result<Vec<u8>, SaveError> {
    let ron_str = ron::to_string(state).map_err(|e| SaveError::Codec(e.to_string()))?;
    let payload = zstd::bulk::compress(ron_str.as_bytes(), ZSTD_LEVEL)
        .map_err(|e| SaveError::Codec(e.to_string()))?;
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| SaveError::Codec("payload exceeds u32".into()))?;
    let crc = crc32fast::hash(&payload);

    let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + TRAILER_LEN);
    out.extend_from_slice(&SAVE_MAGIC);
    out.extend_from_slice(&STATE_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&payload);
    out.extend_from_slice(&crc.to_le_bytes());
    Ok(out)
}

/// Decode and verify a binary save buffer.
pub fn decode_save(bytes: &[u8]) -> Result<GcState, SaveError> {
    if bytes.len() < HEADER_LEN + TRAILER_LEN {
        return Err(SaveError::Truncated);
    }
    if bytes[0..4] != SAVE_MAGIC {
        return Err(SaveError::BadMagic);
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != STATE_FORMAT_VERSION {
        return Err(SaveError::UnsupportedVersion {
            found: version,
            expected: STATE_FORMAT_VERSION,
        });
    }
    let payload_len = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
    let expected_total = HEADER_LEN
        .checked_add(payload_len)
        .and_then(|n| n.checked_add(TRAILER_LEN))
        .ok_or(SaveError::Truncated)?;
    if bytes.len() != expected_total {
        return Err(SaveError::Truncated);
    }

    let payload = &bytes[HEADER_LEN..HEADER_LEN + payload_len];
    let crc_offset = HEADER_LEN + payload_len;
    let stored_crc = u32::from_le_bytes([
        bytes[crc_offset],
        bytes[crc_offset + 1],
        bytes[crc_offset + 2],
        bytes[crc_offset + 3],
    ]);
    let actual_crc = crc32fast::hash(payload);
    if stored_crc != actual_crc {
        return Err(SaveError::ChecksumMismatch {
            expected: stored_crc,
            actual: actual_crc,
        });
    }

    let decompressed = zstd::bulk::decompress(payload, MAX_DECOMPRESSED_BYTES)
        .map_err(|e| SaveError::Codec(e.to_string()))?;
    let ron_str =
        std::str::from_utf8(&decompressed).map_err(|e| SaveError::Codec(e.to_string()))?;
    let state: GcState = ron::from_str(ron_str).map_err(|e| SaveError::Codec(e.to_string()))?;
    if state.header.format != STATE_FORMAT_VERSION {
        return Err(SaveError::UnsupportedVersion {
            found: state.header.format,
            expected: STATE_FORMAT_VERSION,
        });
    }
    // The frozen galaxy must be the one the header names, unedited.
    let computed = state.galaxy.compute_digest().map_err(SaveError::Codec)?;
    if state.header.galaxy_digest != state.galaxy.digest || computed != state.galaxy.digest {
        return Err(SaveError::GalaxyDigestMismatch {
            header: state.header.galaxy_digest,
            galaxy: computed,
        });
    }
    state.check_side_indices().map_err(SaveError::Invalid)?;
    Ok(state)
}

/// Atomically write `state` to `path` via a sibling `.tmp` file.
pub fn write_save(path: &Path, state: &GcState) -> Result<usize, SaveError> {
    let bytes = encode_save(state)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| SaveError::Io(e.to_string()))?;
    }
    let tmp_path = temp_path_for(path);
    {
        let mut file =
            std::fs::File::create(&tmp_path).map_err(|e| SaveError::Io(e.to_string()))?;
        file.write_all(&bytes)
            .map_err(|e| SaveError::Io(e.to_string()))?;
        file.sync_all().map_err(|e| SaveError::Io(e.to_string()))?;
    }
    std::fs::rename(&tmp_path, path).map_err(|e| SaveError::Io(e.to_string()))?;
    Ok(bytes.len())
}

/// Read and validate a save file from `path`.
pub fn read_save(path: &Path) -> Result<GcState, SaveError> {
    let bytes = std::fs::read(path).map_err(|e| SaveError::Io(e.to_string()))?;
    decode_save(&bytes)
}

/// List `.gcs` save files in `dir` (sorted), ignoring leftover `.tmp` or other files.
pub fn list_saves(dir: &Path) -> Result<Vec<PathBuf>, SaveError> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| SaveError::Io(e.to_string()))? {
        let entry = entry.map_err(|e| SaveError::Io(e.to_string()))?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some(SAVE_EXTENSION) {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}
