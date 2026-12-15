//! A stand-in audio restoration worker for the bake's tests, speaking the
//! `openbf-launcher --audio-restore-worker <kind>` protocol: per request an
//! 8-byte little-endian (rate, size) header and `size` bytes of i16 PCM in,
//! the same number of bytes out.
//!
//! The tests copy this binary under a name that picks what it does; it logs
//! to `<its path>.log`:
//! - `negate*`: every sample negated (saturating).
//! - `plus7*`: every sample plus 7 (saturating).
//! - `...-exit<N>`: serve until EOF, then exit with N.
//! - `exit<N>`: exit with N before reading anything.
//! - `truncate`: read 12 bytes, answer one byte, close stdout, sleep 30 s
//!   (writes its pid to `<its path>.pid`).

use std::io::{Read, Write};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let me = PathBuf::from(&args[0]);
    let name = me.file_stem().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        args.get(1).map(String::as_str),
        Some("--audio-restore-worker")
    );
    let kind = args.get(2).cloned().unwrap_or_default();
    let log_path = me.with_extension("log");
    let log = |line: &str| {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        // One write per line: workers run side by side on one log.
        let text = format!("{} {kind} {line}\n", std::process::id());
        f.write_all(text.as_bytes()).unwrap();
    };
    let code = |s: &str| s.parse::<i32>().unwrap();
    if let Some(n) = name.strip_prefix("exit") {
        std::process::exit(code(n));
    }
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    if name == "truncate" {
        std::fs::write(me.with_extension("pid"), std::process::id().to_string()).unwrap();
        let mut head = [0u8; 12];
        let _ = stdin.read_exact(&mut head);
        stdout.write_all(b"x").unwrap();
        stdout.flush().unwrap();
        drop(stdout);
        // Close fd 1 for real, so the reader sees the pipe end.
        #[cfg(unix)]
        unsafe {
            extern "C" {
                fn close(fd: i32) -> i32;
            }
            close(1);
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
        return;
    }
    let change: fn(i16) -> i16 = if name.starts_with("plus7") {
        |s| s.saturating_add(7)
    } else {
        |s| s.saturating_neg()
    };
    log("start");
    loop {
        let mut header = [0u8; 8];
        match stdin.read(&mut header[..1]) {
            Ok(0) => break,
            Ok(_) => stdin.read_exact(&mut header[1..]).unwrap(),
            Err(e) => panic!("{e}"),
        }
        let rate = u32::from_le_bytes(header[..4].try_into().unwrap());
        let size = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let mut payload = vec![0u8; size];
        stdin.read_exact(&mut payload).unwrap();
        log(&format!("{rate} {size}"));
        let out: Vec<u8> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|b| change(i16::from_le_bytes(*b)).to_le_bytes())
            .collect();
        stdout.write_all(&out).unwrap();
        stdout.flush().unwrap();
    }
    log("eof");
    if let Some((_, n)) = name.split_once("-exit") {
        std::process::exit(code(n));
    }
}
