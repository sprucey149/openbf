//! Developer helper tools: pure-move-check, xkey, and mix
//! (ports of scripts/tools/{pure_move_check,xkey,mix}.py).

use anyhow::{bail, Result};
use regex::Regex;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;

// ---------------------------------------------------------------------------
// pure_move_check
// ---------------------------------------------------------------------------

const LONE: &[&str] = &["{", "}", "};", "},", ")", ");", "]", "];", "],"];

fn read_old(spec: &str) -> Result<String> {
    if let Ok(s) = fs::read_to_string(spec) {
        return Ok(s);
    }
    let out = Command::new("git").args(["show", spec]).output()?;
    if !out.status.success() {
        bail!(
            "git show {spec} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8(out.stdout)?)
}

fn meaningful(text: &str) -> Vec<String> {
    let use_re = Regex::new(r"^(pub(\([^)]*\))?\s+)?use\s").unwrap();
    let ignore_res = [
        Regex::new(r"^(pub(\([^)]*\))?\s+)?mod\s+\w+;$").unwrap(),
        Regex::new(r"^(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{$").unwrap(),
        Regex::new(r"^#\[cfg\(test\)\]$").unwrap(),
        Regex::new(r"^impl\b.*\{$").unwrap(),
        Regex::new(r"^#!\[").unwrap(),
        Regex::new(r"^//!").unwrap(),
    ];
    let mut out = Vec::new();
    let mut in_use = false;
    for raw in text.split('\n') {
        let s = raw.trim();
        if s.is_empty() {
            continue;
        }
        if in_use {
            in_use = !s.ends_with(';');
            continue;
        }
        if use_re.is_match(s) {
            in_use = !s.ends_with(';');
            continue;
        }
        if LONE.contains(&s) || ignore_res.iter().any(|r| r.is_match(s)) {
            continue;
        }
        out.push(s.to_string());
    }
    out
}

fn ordered_counter(lines: &[String]) -> (Vec<String>, HashMap<String, usize>) {
    let mut order = Vec::new();
    let mut map = HashMap::new();
    for line in lines {
        let e = map.entry(line.clone()).or_insert_with(|| {
            order.push(line.clone());
            0
        });
        *e += 1;
    }
    (order, map)
}

pub fn run_pure_move_check(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 || matches!(args[0].as_str(), "-h" | "--help") {
        eprintln!("usage: cargo xtask re pure-move-check <old> <new-file> [<new-file> ...]");
        return Ok(
            if args.first().is_some_and(|a| a == "-h" || a == "--help") {
                0
            } else {
                1
            },
        );
    }
    let old_lines = meaningful(&read_old(&args[0])?);
    let mut new_lines = Vec::new();
    for p in &args[1..] {
        new_lines.extend(meaningful(&fs::read_to_string(p)?));
    }
    let (old_order, old_c) = ordered_counter(&old_lines);
    let (new_order, new_c) = ordered_counter(&new_lines);

    let mut missing_order = Vec::new();
    let mut missing: HashMap<String, usize> = HashMap::new();
    for k in &old_order {
        let o = old_c[k];
        let n = *new_c.get(k).unwrap_or(&0);
        if o > n {
            missing_order.push(k.clone());
            missing.insert(k.clone(), o - n);
        }
    }
    let mut extra_order = Vec::new();
    let mut extra: HashMap<String, usize> = HashMap::new();
    for k in &new_order {
        let n = new_c[k];
        let o = *old_c.get(k).unwrap_or(&0);
        if n > o {
            extra_order.push(k.clone());
            extra.insert(k.clone(), n - o);
        }
    }

    let vis_re = Regex::new(r"^pub(\([^)]*\))?\s+").unwrap();
    let mut extra_by_key: HashMap<String, usize> = HashMap::new();
    for k in &extra_order {
        let stripped = vis_re.replace(k, "").into_owned();
        *extra_by_key.entry(stripped).or_insert(0) += extra[k];
    }
    let mut vis_changed: Vec<(String, usize)> = Vec::new();
    for k in &missing_order {
        let n = missing[k];
        let key = vis_re.replace(k, "").into_owned();
        let avail = *extra_by_key.get(&key).unwrap_or(&0);
        let take = n.min(avail);
        if take > 0 {
            *extra_by_key.get_mut(&key).unwrap() -= take;
            vis_changed.push((k.clone(), take));
            *missing.get_mut(k).unwrap() -= take;
        }
    }
    missing.retain(|_, v| *v > 0);
    missing_order.retain(|k| missing.contains_key(k));

    println!(
        "old meaningful lines: {}   new: {}",
        old_lines.len(),
        new_lines.len()
    );
    let vis_total: usize = vis_changed.iter().map(|(_, n)| *n).sum();
    println!("visibility-only changes: {vis_total}");
    for (line, n) in vis_changed.iter().take(20) {
        let clip: String = line.chars().take(110).collect();
        println!("    vis  x{n}  {clip}");
    }
    let leftover_extra: usize = extra_by_key.values().sum();
    println!("new-only lines (docs, glue, moved-impl headers): {leftover_extra}");
    if !missing.is_empty() {
        let total: usize = missing.values().sum();
        println!("LOST OR EDITED: {total} old line(s) absent from the new files:");
        for line in missing_order.iter().take(60) {
            let n = missing[line];
            let clip: String = line.chars().take(140).collect();
            println!("    x{n}  {clip}");
        }
        return Ok(1);
    }
    println!("PURE MOVE: every old line is present in the new files.");
    Ok(0)
}

// ---------------------------------------------------------------------------
// xkey (raw X11 XTEST helper on Unix domain sockets)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod x11 {
    use anyhow::{bail, Result};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    pub struct XConn {
        s: UnixStream,
        min_kc: u8,
        max_kc: u8,
        pub root: u32,
    }

    impl XConn {
        pub fn connect(display: i32) -> Result<Self> {
            let mut s = UnixStream::connect(format!("/tmp/.X11-unix/X{display}"))?;
            let mut setup = [0u8; 12];
            setup[0] = b'l';
            setup[2..4].copy_from_slice(&11u16.to_le_bytes());
            s.write_all(&setup)?;
            let head = read_exact_vec(&mut s, 8)?;
            let extra_words = u16::from_le_bytes([head[6], head[7]]) as usize;
            if head[0] != 1 {
                let reason = read_exact_vec(&mut s, extra_words * 4)?;
                bail!("X setup refused: {reason:?}");
            }
            let extra = read_exact_vec(&mut s, extra_words * 4)?;
            let vendor_len = u16::from_le_bytes([extra[16], extra[17]]) as usize;
            let nformats = extra[21] as usize;
            let min_kc = extra[26];
            let max_kc = extra[27];
            let at = 32 + vendor_len.div_ceil(4) * 4 + 8 * nformats;
            let root = u32::from_le_bytes(extra[at..at + 4].try_into().unwrap());
            Ok(Self {
                s,
                min_kc,
                max_kc,
                root,
            })
        }

        fn reply(&mut self) -> Result<Vec<u8>> {
            loop {
                let mut h = read_exact_vec(&mut self.s, 32)?;
                if h[0] == 1 {
                    let extra_words = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
                    let mut rest = read_exact_vec(&mut self.s, extra_words * 4)?;
                    h.append(&mut rest);
                    return Ok(h);
                }
                if h[0] == 0 {
                    bail!("X error code {} for opcode {}", h[1], h[10]);
                }
            }
        }

        fn req(&mut self, op: u8, data_byte: u8, body: &[u8]) -> Result<()> {
            let pad = (4 - (body.len() % 4)) % 4;
            let words = (1 + (body.len() + pad) / 4) as u16;
            let mut buf = Vec::with_capacity(4 + body.len() + pad);
            buf.push(op);
            buf.push(data_byte);
            buf.extend_from_slice(&words.to_le_bytes());
            buf.extend_from_slice(body);
            buf.resize(buf.len() + pad, 0);
            self.s.write_all(&buf)?;
            Ok(())
        }

        fn sync(&mut self) -> Result<Vec<u8>> {
            self.req(43, 0, &[])?;
            self.reply()
        }

        fn children(&mut self, w: u32) -> Result<Vec<u32>> {
            self.req(15, 0, &w.to_le_bytes())?;
            let r = self.reply()?;
            let n = u16::from_le_bytes([r[16], r[17]]) as usize;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let off = 32 + 4 * i;
                out.push(u32::from_le_bytes(r[off..off + 4].try_into().unwrap()));
            }
            Ok(out)
        }

        pub fn geometry(&mut self, w: u32) -> Result<(u16, u16)> {
            self.req(14, 0, &w.to_le_bytes())?;
            let r = self.reply()?;
            Ok((
                u16::from_le_bytes([r[16], r[17]]),
                u16::from_le_bytes([r[18], r[19]]),
            ))
        }

        fn mapped(&mut self, w: u32) -> Result<bool> {
            self.req(3, 0, &w.to_le_bytes())?;
            Ok(self.reply()?[26] == 2)
        }

        pub fn window(&mut self) -> Result<Option<u32>> {
            let mut best = None;
            let mut area = 0u32;
            for w in self.children(self.root)? {
                if !self.mapped(w)? {
                    continue;
                }
                let (gw, gh) = self.geometry(w)?;
                let a = u32::from(gw) * u32::from(gh);
                if a > area {
                    best = Some(w);
                    area = a;
                }
            }
            Ok(best)
        }

        fn atom(&mut self, name: &str) -> Result<u32> {
            let b = name.as_bytes();
            let mut body = Vec::with_capacity(4 + b.len());
            body.extend_from_slice(&(b.len() as u16).to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(b);
            self.req(16, 0, &body)?;
            let r = self.reply()?;
            Ok(u32::from_le_bytes(r[8..12].try_into().unwrap()))
        }

        fn keycode(&mut self, keysym: u32) -> Result<u8> {
            let count = self.max_kc - self.min_kc + 1;
            self.req(101, 0, &[self.min_kc, count, 0, 0])?;
            let r = self.reply()?;
            let per = r[1] as usize;
            let count_usize = count as usize;
            for k in 0..count_usize {
                for j in 0..per {
                    let off = 32 + 4 * (k * per + j);
                    let sym = u32::from_le_bytes(r[off..off + 4].try_into().unwrap());
                    if sym == keysym {
                        return Ok(self.min_kc + k as u8);
                    }
                }
            }
            bail!("no keycode for keysym 0x{keysym:x}");
        }

        fn xtest(&mut self) -> Result<u8> {
            let name = b"XTEST";
            let mut body = Vec::with_capacity(4 + name.len());
            body.extend_from_slice(&(name.len() as u16).to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(name);
            self.req(98, 0, &body)?;
            let r = self.reply()?;
            if r[8] == 0 {
                bail!("no XTEST extension");
            }
            Ok(r[9])
        }

        pub fn focus(&mut self, w: u32) -> Result<()> {
            let mut body = [0u8; 8];
            body[0..4].copy_from_slice(&w.to_le_bytes());
            self.req(42, 2, &body)?;
            self.sync()?;
            Ok(())
        }

        pub fn key(&mut self, keysym: u32) -> Result<()> {
            let major = self.xtest()?;
            let kc = self.keycode(keysym)?;
            for kind in [2u8, 3u8] {
                let mut pkt = [0u8; 36];
                pkt[0] = major;
                pkt[1] = 2;
                pkt[2..4].copy_from_slice(&9u16.to_le_bytes());
                pkt[4] = kind;
                pkt[5] = kc;
                self.s.write_all(&pkt)?;
                self.sync()?;
            }
            Ok(())
        }

        pub fn close(&mut self, w: u32) -> Result<()> {
            let protocols = self.atom("WM_PROTOCOLS")?;
            let delete = self.atom("WM_DELETE_WINDOW")?;
            let mut body = Vec::with_capacity(40);
            body.extend_from_slice(&w.to_le_bytes());
            body.extend_from_slice(&0u32.to_le_bytes());
            // ClientMessage event (32 bytes)
            body.push(33);
            body.push(32);
            body.extend_from_slice(&0u16.to_le_bytes());
            body.extend_from_slice(&w.to_le_bytes());
            body.extend_from_slice(&protocols.to_le_bytes());
            body.extend_from_slice(&delete.to_le_bytes());
            for _ in 0..4 {
                body.extend_from_slice(&0u32.to_le_bytes());
            }
            self.req(25, 0, &body)?;
            self.sync()?;
            Ok(())
        }
    }

    fn read_exact_vec(s: &mut UnixStream, n: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; n];
        s.read_exact(&mut buf)?;
        Ok(buf)
    }
}

pub fn run_xkey(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 || matches!(args[0].as_str(), "-h" | "--help") {
        println!("Usage: cargo xtask re xkey <display-number> key <KeysymHex> | close | list");
        return Ok(
            if args.first().is_some_and(|a| a == "-h" || a == "--help") {
                0
            } else {
                1
            },
        );
    }
    #[cfg(not(unix))]
    {
        bail!("xkey is only supported on Unix systems with X11 sockets");
    }
    #[cfg(unix)]
    {
        let display: i32 = args[0].parse()?;
        let mut x = x11::XConn::connect(display)?;
        let w = x.window()?;
        if args[1] == "list" {
            match w {
                Some(win) => {
                    let (gw, gh) = x.geometry(win)?;
                    println!("root 0x{:x} window 0x{:x} ({gw}, {gh})", x.root, win);
                }
                None => println!("root 0x{:x} window None None", x.root),
            }
            return Ok(0);
        }
        let Some(win) = w else {
            eprintln!("no mapped window");
            return Ok(1);
        };
        match args[1].as_str() {
            "key" => {
                let sym_s = args
                    .get(2)
                    .ok_or_else(|| anyhow::anyhow!("missing KeysymHex"))?
                    .trim_start_matches("0x")
                    .trim_start_matches("0X");
                let sym = u32::from_str_radix(sym_s, 16)?;
                x.focus(win)?;
                x.key(sym)?;
            }
            "close" => x.close(win)?,
            other => bail!("unknown xkey command: {other}"),
        }
        println!("ok {} 0x{:x}", args[1], win);
        Ok(0)
    }
}

// ---------------------------------------------------------------------------
// mix (offline audio mix & limiter analysis, port of scripts/tools/mix.py)
// ---------------------------------------------------------------------------

const OUT_HZ: usize = 48_000;
const TICK: f64 = 1.0 / 30.0;

fn read_wav_take(
    path: &Path,
    cache: &mut HashMap<String, (usize, Vec<f32>)>,
) -> Result<(usize, Vec<f32>)> {
    let key = path.to_string_lossy().into_owned();
    if let Some(cached) = cache.get(&key) {
        return Ok(cached.clone());
    }
    let data = fs::read(path)?;
    let entry = if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        parse_pcm_wav(&data)?
    } else {
        let out = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-i",
                &key,
                "-f",
                "s16le",
                "-ac",
                "1",
                "-ar",
                &OUT_HZ.to_string(),
                "-",
            ])
            .output()?;
        if !out.status.success() {
            bail!(
                "ffmpeg failed on {key}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let samples: Vec<f32> = out
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
            .collect();
        (OUT_HZ, samples)
    };
    cache.insert(key, entry.clone());
    Ok(entry)
}

fn parse_pcm_wav(data: &[u8]) -> Result<(usize, Vec<f32>)> {
    let mut pos = 12usize;
    let mut sample_rate = OUT_HZ;
    let mut pcm_slice: Option<&[u8]> = None;
    while pos + 8 <= data.len() {
        let tag = &data[pos..pos + 4];
        let sz = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        let end = body.saturating_add(sz).min(data.len());
        if tag == b"fmt " && end - body >= 16 {
            sample_rate = u32::from_le_bytes(data[body + 4..body + 8].try_into().unwrap()) as usize;
        } else if tag == b"data" {
            pcm_slice = Some(&data[body..end]);
            break;
        }
        pos = body + sz + (sz & 1);
    }
    let Some(bytes) = pcm_slice else {
        bail!("WAV file has no data chunk");
    };
    let samples: Vec<f32> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect();
    Ok((sample_rate, samples))
}

fn write_pcm_wav(path: &str, channels: usize, mix: &[Vec<f32>]) -> Result<()> {
    let frames = mix[0].len();
    let data_bytes = (frames * channels * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = (OUT_HZ * channels * 2) as u32;
    let block_align = (channels * 2) as u16;
    let mut f = std::io::BufWriter::new(fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&(channels as u16).to_le_bytes())?;
    f.write_all(&(OUT_HZ as u32).to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    for i in 0..frames {
        for ch in mix.iter().take(channels) {
            let s = (ch[i].clamp(-1.0, 1.0) * 32767.0) as i16;
            f.write_all(&s.to_le_bytes())?;
        }
    }
    f.flush()?;
    Ok(())
}

/// Sliding-window minimum limiter matching audio::limiter::Limiter.
fn apply_limiter(mix: &mut [Vec<f32>]) {
    let frames = mix[0].len();
    let sr = OUT_HZ as f64;
    let n = (0.002_f64 * sr).round() as usize + 1;
    let mut need = vec![1.0_f64; frames + n - 1];
    for i in 0..frames {
        let mut pk = 0.0_f64;
        for ch in mix.iter() {
            let v = f64::from(ch[i].abs());
            if v > pk {
                pk = v;
            }
        }
        if pk > 1.0 {
            need[i] = 1.0 / pk.max(1e-12);
        }
    }
    // O(N) sliding window min over need[i..i+n]
    let mut target = vec![1.0_f64; frames];
    let mut dq: VecDeque<usize> = VecDeque::with_capacity(n);
    for j in 0..need.len() {
        while let Some(&back) = dq.back() {
            if need[back] >= need[j] {
                dq.pop_back();
            } else {
                break;
            }
        }
        dq.push_back(j);
        if j + 1 >= n {
            let i = j + 1 - n;
            if dq.front().copied() == Some(i.wrapping_sub(1)) {
                dq.pop_front();
            }
            while let Some(&front) = dq.front() {
                if front < i {
                    dq.pop_front();
                } else {
                    break;
                }
            }
            target[i] = need[*dq.front().unwrap()];
        }
    }

    let rel = (-1.0_f64 / (0.08 * sr)).exp();
    let mut g = vec![1.0_f64; frames];
    let idx: Vec<usize> = target
        .iter()
        .enumerate()
        .filter(|(_, &t)| t < 1.0)
        .map(|(i, _)| i)
        .collect();
    let mut cur = 1.0_f64;
    let mut i = idx.first().copied().unwrap_or(frames);
    while i < frames {
        let t = target[i];
        cur = t.min((1.0 - rel) * t + rel * cur);
        g[i] = cur;
        i += 1;
        if cur > 1.0 - 1e-6 && t == 1.0 {
            let nxt = idx.partition_point(|&x| x < i);
            if nxt >= idx.len() {
                break;
            }
            i = idx[nxt];
            cur = 1.0;
        }
    }
    let db1 = 10.0_f64.powf(-1.0 / 20.0);
    let db3 = 10.0_f64.powf(-3.0 / 20.0);
    let mut down = 0usize;
    let mut u1 = 0usize;
    let mut u3 = 0usize;
    let mut g_min = 1.0_f64;
    for &gv in &g {
        if gv < 1.0 {
            down += 1;
        }
        if gv < db1 {
            u1 += 1;
        }
        if gv < db3 {
            u3 += 1;
        }
        if gv < g_min {
            g_min = gv;
        }
    }
    let flen = frames.max(1) as f64;
    println!(
        "limiter: turned down {:.3} % of the time ({:.2} s), under -1 dB {:.3} %, under -3 dB {:.4} %, deepest {:.1} dB",
        100.0 * (down as f64) / flen,
        (down as f64) / sr,
        100.0 * (u1 as f64) / flen,
        100.0 * (u3 as f64) / flen,
        20.0 * g_min.log10()
    );
    for ch in mix.iter_mut() {
        for (s, &gv) in ch.iter_mut().zip(g.iter()) {
            *s = (f64::from(*s) * gv) as f32;
        }
    }
}

struct MixRow {
    tick: i64,
    src: String,
    name: String,
}

fn parse_csv_rows(path: &str) -> Result<Vec<MixRow>> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    let Some(header) = lines.next() else {
        return Ok(Vec::new());
    };
    let cols: Vec<&str> = header.split(',').collect();
    let tick_i = cols.iter().position(|&c| c == "tick").unwrap_or(0);
    let src_i = cols.iter().position(|&c| c == "src").unwrap_or(1);
    let name_i = cols.iter().position(|&c| c == "name").unwrap_or(2);
    let mut rows = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() <= tick_i.max(src_i).max(name_i) {
            continue;
        }
        rows.push(MixRow {
            tick: fields[tick_i].parse()?,
            src: fields[src_i].to_string(),
            name: fields[name_i].to_string(),
        });
    }
    Ok(rows)
}

/// Python-compatible Mersenne Twister (MT19937) seeded with u32 for --stack parity.
struct PyRandom {
    mt: [u32; 624],
    index: usize,
}

impl PyRandom {
    fn seed(s: u32) -> Self {
        let mut r = Self {
            mt: [0; 624],
            index: 624,
        };
        r.init_by_array(&[s]);
        r
    }

    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            self.mt[i] = 1_812_433_253u32
                .wrapping_mul(self.mt[i - 1] ^ (self.mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        self.index = 624;
    }

    fn init_by_array(&mut self, key: &[u32]) {
        self.init_genrand(19_650_218);
        let mut i = 1usize;
        let mut j = 0usize;
        let k_max = 624usize.max(key.len());
        for _ in 0..k_max {
            self.mt[i] = (self.mt[i]
                ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1_664_525))
            .wrapping_add(key[j])
            .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            self.mt[i] = (self.mt[i]
                ^ (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1_566_083_941))
            .wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
        }
        self.mt[0] = 0x8000_0000;
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            for kk in 0..624 {
                let y = (self.mt[kk] & 0x8000_0000) | (self.mt[(kk + 1) % 624] & 0x7fff_ffff);
                self.mt[kk] = self.mt[(kk + 397) % 624]
                    ^ (y >> 1)
                    ^ if (y & 1) != 0 { 0x9908_b0df } else { 0 };
            }
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    fn random(&mut self) -> f64 {
        let a = f64::from(self.next_u32() >> 5);
        let b = f64::from(self.next_u32() >> 6);
        (a * 67_108_864.0 + b) * (1.0 / 9_007_199_254_740_992.0)
    }

    fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.random()
    }
}

pub fn run_mix(args: Vec<String>) -> Result<i32> {
    if args.len() < 2 || matches!(args[0].as_str(), "-h" | "--help") {
        println!(
            "Usage: cargo xtask re mix <SOUND_LOG csv | snapshot.json> <baked root> [--stack name=n] [--wav out.wav] [--law new|old|mono] [--limit]"
        );
        return Ok(
            if args.first().is_some_and(|a| a == "-h" || a == "--help") {
                0
            } else {
                1
            },
        );
    }
    let log = &args[0];
    let root = Path::new(&args[1]);
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut out_wav: Option<String> = None;
    let mut law: Option<String> = None;
    let mut limit = false;

    let mut i = 2usize;
    while i < args.len() {
        match args[i].as_str() {
            "--stack" => {
                i += 1;
                let (k, v) = args[i]
                    .split_once('=')
                    .ok_or_else(|| anyhow::anyhow!("--stack expects name=count"))?;
                stack.push((k.to_string(), v.parse()?));
            }
            "--wav" => {
                i += 1;
                out_wav = Some(args[i].clone());
            }
            "--law" => {
                i += 1;
                law = Some(args[i].clone());
            }
            "--limit" => limit = true,
            other => bail!("unknown mix argument: {other}"),
        }
        i += 1;
    }

    let rows: Vec<MixRow> = if log.ends_with(".json") {
        let snap: serde_json::Value = serde_json::from_str(&fs::read_to_string(log)?)?;
        let sounds = snap["sounds"].as_array().cloned().unwrap_or_default();
        let nm_sounds = snap["names"]["sounds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let nm_takes = snap["names"]["takes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let t0 = sounds
            .iter()
            .filter_map(|r| r["tick"].as_i64())
            .min()
            .unwrap_or(0);
        let mut out = Vec::new();
        for r in &sounds {
            let tick = r["tick"].as_i64().unwrap_or(0) - t0;
            let s_idx = r["name"].as_u64().unwrap_or(0) as usize;
            let t_idx = r["take"].as_u64().unwrap_or(0) as usize;
            let sname = nm_sounds
                .get(s_idx)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tname = nm_takes.get(t_idx).and_then(|v| v.as_str()).unwrap_or("");
            out.push(MixRow {
                tick,
                src: "start".to_string(),
                name: sname,
            });
            let ears = r
                .get("ears")
                .and_then(|e| e.as_array())
                .filter(|a| a.len() == 2);
            let tail = match ears {
                Some(e) if e.iter().any(|v| v.as_f64().unwrap_or(0.0) != 0.0) => {
                    format!("|{}|{}", e[0], e[1])
                }
                _ => String::new(),
            };
            out.push(MixRow {
                tick,
                src: "take".to_string(),
                name: format!("{tname}|{}|{}{tail}", r["gain"], r["pitch"]),
            });
        }
        println!(
            "snapshot {log}: {} sound rows, tick {t0}..{} (second 0 of the mix is tick {t0})",
            sounds.len(),
            snap["header"]["tick"].as_i64().unwrap_or(0)
        );
        if out.is_empty() {
            eprintln!("no sound rows in this snapshot");
            return Ok(1);
        }
        out
    } else {
        parse_csv_rows(log)?
    };

    let last = rows.iter().map(|r| r.tick).max().unwrap_or(0);
    let has_ears = rows
        .iter()
        .any(|r| r.src == "take" && r.name.matches('|').count() == 4);
    let law_s = law.unwrap_or_else(|| {
        if has_ears {
            "new".to_string()
        } else {
            "mono".to_string()
        }
    });
    if law_s != "mono" && !has_ears {
        eprintln!("--law {law_s} needs take rows with ears (card MIXH)");
        return Ok(1);
    }
    println!("law: {law_s}");

    let mix_len = (((last as f64) * TICK + 12.0) * (OUT_HZ as f64)) as usize;
    let mut mix: Vec<Vec<f32>> = vec![vec![0.0_f32; mix_len], vec![0.0_f32; mix_len]];
    let mut rng = PyRandom::seed(1);
    let mut starts: Vec<(i64, Option<String>, f64)> = Vec::new();
    let mut wav_cache = HashMap::new();
    let mut n = 0usize;
    let mut name: Option<String> = None;

    for r in &rows {
        if r.src == "start" {
            name = Some(r.name.clone());
            continue;
        }
        if r.src != "take" {
            continue;
        }
        let parts: Vec<&str> = r.name.split('|').collect();
        let gain: f64 = parts[1].parse()?;
        let pitch: f64 = parts[2].parse()?;
        let ears = if law_s == "mono" {
            (gain, 0.0)
        } else {
            let le: f64 = parts[3].parse()?;
            let ri: f64 = parts[4].parse()?;
            if law_s == "new" {
                (le, ri)
            } else {
                let sd = if ri + le > 0.0 {
                    (ri - le) / (ri + le)
                } else {
                    0.0
                };
                let m = (0.7 * sd + 1.0) * 0.5;
                (gain * (2.0 * (1.0 - m)).sqrt(), gain * (2.0 * m).sqrt())
            }
        };
        let fname = parts[0];
        let mut reps = 1usize;
        for (k, v) in &stack {
            if name.as_deref().unwrap_or("").contains(k.as_str()) {
                reps = *v;
            }
        }
        for rep in 0..reps {
            let p = if rep == 0 {
                pitch
            } else {
                pitch * rng.uniform(0.95, 1.05)
            };
            let (hz, pcm) = read_wav_take(&root.join(fname), &mut wav_cache)?;
            let step = (hz as f64) * p.max(0.05) / (OUT_HZ as f64);
            let m = ((pcm.len() as f64) / step) as usize;
            if m <= 1 {
                continue;
            }
            let at = ((r.tick as f64) * TICK * (OUT_HZ as f64)) as usize;
            if at >= mix_len {
                n += 1;
                continue;
            }
            let count = m.min(mix_len - at);
            let last_idx = pcm.len() - 1;
            for k in 0..count {
                let x = (k as f64) * step;
                let sample = if x >= last_idx as f64 {
                    f64::from(pcm[last_idx])
                } else {
                    let lo = x.floor() as usize;
                    let frac = x - (lo as f64);
                    f64::from(pcm[lo]) + frac * (f64::from(pcm[lo + 1]) - f64::from(pcm[lo]))
                };
                mix[0][at + k] += (sample * ears.0) as f32;
                mix[1][at + k] += (sample * ears.1) as f32;
            }
            n += 1;
        }
        starts.push((r.tick, name.clone(), gain));
    }

    if law_s == "mono" {
        mix.truncate(1);
    }
    if limit {
        apply_limiter(&mut mix);
    }

    let mut over_count = 0usize;
    let mut ear_over = vec![0usize; mix.len()];
    let mut ear_pk = vec![0.0_f32; mix.len()];
    let mut secs: Vec<usize> = Vec::new();
    for i in 0..mix_len {
        let mut any_over = false;
        for (c, ch) in mix.iter().enumerate() {
            let a = ch[i].abs();
            if a > ear_pk[c] {
                ear_pk[c] = a;
            }
            if a > 1.0 {
                ear_over[c] += 1;
                any_over = true;
            }
        }
        if any_over {
            over_count += 1;
            let s = i / OUT_HZ;
            if secs.last().copied() != Some(s) {
                secs.push(s);
            }
        }
    }
    let pk = ear_pk.iter().copied().fold(0.0_f32, f32::max);
    let flen = mix_len.max(1) as f64;
    println!(
        "takes mixed {n}   peak {:.2} x full scale ({:.1} dB)   frames over full scale {over_count} ({:.4} % of {} s)   seconds holding an overload {}",
        pk,
        20.0 * f64::from(pk).max(1e-9).log10(),
        100.0 * (over_count as f64) / flen,
        mix_len / OUT_HZ,
        secs.len()
    );
    if law_s != "mono" {
        println!(
            "  per ear: left peak {:.2} over {:.4} %   right peak {:.2} over {:.4} %   (either ear: {:.4} %)",
            ear_pk[0],
            100.0 * (ear_over[0] as f64) / flen,
            ear_pk[1],
            100.0 * (ear_over[1] as f64) / flen,
            100.0 * (over_count as f64) / flen
        );
    }

    let mut who_order: Vec<Option<String>> = Vec::new();
    let mut who: HashMap<Option<String>, usize> = HashMap::new();
    let mut alone: HashMap<Option<String>, usize> = HashMap::new();
    for &s in &secs {
        let t0 = (s as f64 - 0.25) / TICK;
        let t1 = (s as f64 + 1.0) / TICK;
        let mut names_in_sec: HashMap<Option<String>, usize> = HashMap::new();
        let mut names_order: Vec<Option<String>> = Vec::new();
        for (t, nm, _) in &starts {
            let tf = *t as f64;
            if tf >= t0 && tf < t1 {
                let e = names_in_sec.entry(nm.clone()).or_insert_with(|| {
                    names_order.push(nm.clone());
                    0
                });
                *e += 1;
            }
        }
        for nm in &names_order {
            let e = who.entry(nm.clone()).or_insert_with(|| {
                who_order.push(nm.clone());
                0
            });
            *e += 1;
        }
        if names_order.len() == 1 {
            *alone.entry(names_order[0].clone()).or_insert(0) += 1;
        }
    }
    let mut top: Vec<(Option<String>, usize)> =
        who_order.iter().map(|k| (k.clone(), who[k])).collect();
    top.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (nm, c) in top.into_iter().take(12) {
        let a = *alone.get(&nm).unwrap_or(&0);
        let nm_disp = nm.as_deref().unwrap_or("None");
        println!(
            "  {c:4} overloaded seconds hold a start of {nm_disp} ({a} of them hold no other name)"
        );
    }

    let mut solo_order: Vec<Option<String>> = Vec::new();
    let mut solo: HashMap<Option<String>, usize> = HashMap::new();
    for (_, nm, g) in &starts {
        if *g > 1.0 {
            let e = solo.entry(nm.clone()).or_insert_with(|| {
                solo_order.push(nm.clone());
                0
            });
            *e += 1;
        }
    }
    let solo_items: Vec<String> = solo_order
        .iter()
        .map(|k| {
            let ks = match k {
                Some(s) => format!("'{s}'"),
                None => "None".to_string(),
            };
            format!("{ks}: {}", solo[k])
        })
        .collect();
    println!("  starts with gain > 1: {{{}}}", solo_items.join(", "));

    if let Some(wav_path) = out_wav {
        write_pcm_wav(&wav_path, mix.len(), &mix)?;
    }
    Ok(0)
}
