//! In-process HTTPS client with pinned-host redirect validation, per-read idle
//! stall timeout, cancellation, size caps, and streaming SHA-256.

use super::verify::hex_encode;
use super::CURRENT_VERSION;
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Hosts allowed for GitHub Releases API and asset downloads when
/// `OPENBF_UPDATE_URL` is not overridden.
const ALLOWED_RELEASE_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "codeload.github.com",
];

pub(crate) const MAX_REDIRECT_HOPS: usize = 3;
pub(crate) const MAX_METADATA_BYTES: u64 = 10 * 1024 * 1024;
pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const DOWNLOAD_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn allow_custom_update_host() -> bool {
    std::env::var("OPENBF_UPDATE_URL")
        .ok()
        .is_some_and(|s| !s.is_empty())
}

/// Validate that `url` uses `https://` and (unless `allow_custom_host` is set)
/// targets one of the pinned GitHub Release hosts.
pub fn validate_release_url(url: &str, allow_custom_host: bool) -> Result<()> {
    let Some(rest) = url.strip_prefix("https://") else {
        bail!("refusing non-HTTPS update URL: {url}");
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty() {
        bail!("invalid update URL host: {url}");
    }
    if !allow_custom_host && !ALLOWED_RELEASE_HOSTS.iter().any(|h| *h == host) {
        bail!("refusing update URL on untrusted host '{host}'");
    }
    Ok(())
}

/// Resolve a redirect `Location` header relative to `current_url` and enforce
/// HTTPS + pinned release hosts on EVERY hop (S4).
pub fn resolve_redirect_url(
    current_url: &str,
    location: &str,
    allow_custom_host: bool,
) -> Result<String> {
    let loc = location.trim();
    let resolved = if loc.starts_with("https://") || loc.starts_with("http://") {
        loc.to_owned()
    } else if let Some(rest) = loc.strip_prefix("//") {
        format!("https://{rest}")
    } else if loc.starts_with('/') {
        let without_scheme = current_url
            .strip_prefix("https://")
            .ok_or_else(|| anyhow!("non-HTTPS base URL: {current_url}"))?;
        let authority = without_scheme.split('/').next().unwrap_or("");
        format!("https://{authority}{loc}")
    } else {
        bail!("unsupported relative redirect location '{loc}'");
    };
    validate_release_url(&resolved, allow_custom_host)?;
    Ok(resolved)
}

fn build_http_agent(global_timeout: Option<Duration>) -> ureq::Agent {
    let mut builder = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_send_request(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(format!("OpenBF-Launcher/{CURRENT_VERSION}"));
    if let Some(t) = global_timeout {
        builder = builder.timeout_global(Some(t));
    }
    builder.build().into()
}

fn http_get_following_pinned_redirects(
    url: &str,
    accept: Option<&str>,
    global_timeout: Option<Duration>,
    allow_custom: bool,
) -> Result<ureq::http::Response<ureq::Body>> {
    let mut current = url.to_owned();
    validate_release_url(&current, allow_custom)?;
    let agent = build_http_agent(global_timeout);

    for _hop in 0..=MAX_REDIRECT_HOPS {
        let mut req = agent.get(&current);
        if let Some(acc) = accept {
            req = req.header("Accept", acc);
        }
        let resp = req
            .call()
            .with_context(|| format!("requesting {current}"))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| anyhow!("redirect ({status}) without Location header"))?;
            current = resolve_redirect_url(&current, loc, allow_custom)?;
            continue;
        }
        if !(200..300).contains(&status) {
            bail!("HTTP {status} from {current}");
        }
        return Ok(resp);
    }
    bail!("too many redirects (max {MAX_REDIRECT_HOPS}) fetching {url}")
}

pub(crate) fn http_get_string(url: &str, allow_custom: bool) -> Result<String> {
    let mut resp = http_get_following_pinned_redirects(
        url,
        Some("application/vnd.github+json"),
        Some(Duration::from_secs(30)),
        allow_custom,
    )?;
    resp.body_mut()
        .with_config()
        .limit(MAX_METADATA_BYTES)
        .read_to_string()
        .with_context(|| format!("reading response from {url}"))
}

/// Stream `url` directly into `dest` over HTTPS (validating every redirect hop,
/// enforcing `max_bytes`, per-read idle stall timeout, and `cancel`) and return
/// its lowercase hex SHA-256. Does NOT impose a short whole-file timeout so slow
/// but steady links succeed (N3).
pub(crate) fn http_download(
    url: &str,
    dest: &Path,
    allow_custom: bool,
    max_bytes: u64,
    cancel: &AtomicBool,
) -> Result<String> {
    let resp = http_get_following_pinned_redirects(url, None, None, allow_custom)?;
    let reader = resp.into_body().into_reader();
    stream_reader_to_file(reader, dest, max_bytes, DOWNLOAD_IDLE_TIMEOUT, cancel)
        .with_context(|| format!("downloading {url}"))
}

/// Stream chunks from `reader` into `dest`, computing SHA-256 on the fly and
/// aborting if no bytes arrive for `idle_timeout` (per-read stall timeout, N3),
/// if `max_bytes` is exceeded, or if `cancel` becomes true.
pub(crate) fn stream_reader_to_file<R: Read + Send + 'static>(
    mut reader: R,
    dest: &Path,
    max_bytes: u64,
    idle_timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String> {
    let (tx, rx) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(4);
    // After a stall or cancel this thread may stay blocked in read() until the
    // peer or the OS closes the socket (ureq 3 has no per-read timeout). That
    // is one thread and one socket per failed attempt, freed at exit.
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(Ok(buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });

    let mut file = File::create(dest).with_context(|| format!("creating {}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut last_progress = Instant::now();
    let poll_step = Duration::from_millis(25).min(idle_timeout.max(Duration::from_millis(5)));

    loop {
        if cancel.load(Ordering::SeqCst) {
            bail!("download cancelled");
        }
        match rx.recv_timeout(poll_step) {
            Ok(Ok(chunk)) => {
                last_progress = Instant::now();
                total = total.saturating_add(chunk.len() as u64);
                if total > max_bytes {
                    bail!("download exceeded size limit ({max_bytes} bytes)");
                }
                file.write_all(&chunk)
                    .with_context(|| format!("writing {}", dest.display()))?;
                hasher.update(&chunk);
            }
            Ok(Err(e)) => return Err(e).context("reading download stream"),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                if last_progress.elapsed() >= idle_timeout {
                    bail!(
                        "download stalled (no data received for {}s)",
                        idle_timeout.as_secs().max(1)
                    );
                }
            }
        }
    }
    file.sync_all()
        .with_context(|| format!("syncing {}", dest.display()))?;
    Ok(hex_encode(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::DEFAULT_RELEASE_API_URL;

    struct PacedReader {
        chunks: Vec<(Duration, Vec<u8>)>,
        idx: usize,
    }

    impl Read for PacedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.idx >= self.chunks.len() {
                return Ok(0);
            }
            let (delay, data) = &self.chunks[self.idx];
            if !delay.is_zero() {
                std::thread::sleep(*delay);
            }
            let n = data.len().min(buf.len());
            buf[..n].copy_from_slice(&data[..n]);
            self.idx += 1;
            Ok(n)
        }
    }

    #[test]
    fn validate_release_url_enforces_https_and_pinned_hosts() {
        assert!(validate_release_url(DEFAULT_RELEASE_API_URL, false).is_ok());
        assert!(
            validate_release_url(
                "https://objects.githubusercontent.com/some/release.tar.gz",
                false
            )
            .is_ok()
        );
        assert!(validate_release_url("http://github.com/sprucey149/openbf", false).is_err());
        assert!(validate_release_url("https://evil.example.org/payload.zip", false).is_err());
        assert!(validate_release_url("https://custom.local/release.json", true).is_ok());
        assert!(validate_release_url("http://custom.local/release.json", true).is_err());
    }

    #[test]
    fn resolve_redirect_url_enforces_https_and_pinned_hosts_on_every_hop() {
        let base = "https://github.com/sprucey149/openbf/releases/download/v0.2.0/openbf-linux-x64.tar.gz";
        assert_eq!(
            resolve_redirect_url(
                base,
                "https://objects.githubusercontent.com/assets/file.tar.gz",
                false
            )
            .unwrap(),
            "https://objects.githubusercontent.com/assets/file.tar.gz"
        );
        assert_eq!(
            resolve_redirect_url(base, "/sprucey149/openbf/other", false).unwrap(),
            "https://github.com/sprucey149/openbf/other"
        );
        assert!(
            resolve_redirect_url(base, "https://evil.example.org/payload.tar.gz", false).is_err()
        );
        assert!(
            resolve_redirect_url(base, "http://objects.githubusercontent.com/a", false).is_err()
        );
    }

    #[test]
    fn stream_reader_aborts_on_stall_but_allows_slow_steady_transfer() {
        let dir = std::env::temp_dir().join(format!("openbf_stream_n3_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cancel = AtomicBool::new(false);

        // Slow-but-steady transfer: 5 chunks spaced 100ms apart (total 500ms > 400ms
        // idle timeout). The 300ms of slack per chunk absorbs sleep overshoot on
        // loaded CI runners, where a short sleep can run long.
        let steady = PacedReader {
            chunks: vec![
                (Duration::from_millis(100), b"aa".to_vec()),
                (Duration::from_millis(100), b"bb".to_vec()),
                (Duration::from_millis(100), b"cc".to_vec()),
                (Duration::from_millis(100), b"dd".to_vec()),
                (Duration::from_millis(100), b"ee".to_vec()),
            ],
            idx: 0,
        };
        let steady_path = dir.join("steady.bin");
        let sha = stream_reader_to_file(
            steady,
            &steady_path,
            1024,
            Duration::from_millis(400),
            &cancel,
        )
        .expect("slow but steady transfer exceeding idle_timeout total duration must succeed");
        assert_eq!(std::fs::read(&steady_path).unwrap(), b"aabbccddee");
        assert_eq!(sha, hex_encode(&Sha256::digest(b"aabbccddee")));

        // Stalled transfer: blocks for 5s with a 100ms idle timeout -> must abort
        // long before the data would arrive.
        let stalled = PacedReader {
            chunks: vec![(Duration::from_secs(5), b"too-late".to_vec())],
            idx: 0,
        };
        let start = Instant::now();
        let err = stream_reader_to_file(
            stalled,
            &dir.join("stalled.bin"),
            1024,
            Duration::from_millis(100),
            &cancel,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("stalled"));
        assert!(start.elapsed() < Duration::from_secs(2));

        // Oversized transfer must fail.
        let big = PacedReader {
            chunks: vec![(Duration::ZERO, vec![1u8; 200])],
            idx: 0,
        };
        let err = stream_reader_to_file(
            big,
            &dir.join("big.bin"),
            100,
            Duration::from_secs(1),
            &cancel,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("size limit"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
