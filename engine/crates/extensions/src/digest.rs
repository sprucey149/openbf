//! SHA-256 as lower-case hex, the one copy the launcher, bake and tools use.

use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{self, Read};
use std::path::Path;

/// Read size for streamed digests.
const BUF_BYTES: usize = 1 << 20;

/// Bytes as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// SHA-256 of bytes, lower-case hex.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// SHA-256 of everything a reader yields, lower-case hex.
pub fn sha256_read(mut r: impl Read) -> io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; BUF_BYTES];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// SHA-256 of a file, streamed, lower-case hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    sha256_read(std::fs::File::open(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn bytes_reader_and_file_agree() {
        assert_eq!(sha256_hex(b"abc"), ABC);
        assert_eq!(sha256_read(&b"abc"[..]).unwrap(), ABC);
        let dir = std::env::temp_dir().join(format!("openbf-digest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("abc");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), ABC);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(hex(&[0x00, 0xab]), "00ab");
    }
}
