//! A small vector rasterizer for the launcher logo.
//!
//! It reads SVG path data (absolute M, L, H, V, Q, C and Z), flattens the
//! curves to lines, turns strokes into filled pieces and computes the exact
//! horizontal coverage of each pixel on 15 sub-rows (as cairo does, which
//! is what rsvg-convert draws with), with the nonzero rule.
//! It uses only add, multiply, divide and square root on f64, so every OS
//! gives the same bytes. The build script includes this file too.

/// A point (x, y), y down.
pub type Pt = (f64, f64);

/// Sub-rows sampled in each pixel row.
const SUB: usize = 15;

/// How a stroke joins its segments.
#[derive(Clone, Copy)]
pub enum Join {
    Round,
    /// Miter with its limit (ratio of miter length to stroke width).
    Miter(f64),
}

/// Parse SVG path data into flattened subpaths, each with its closed flag.
/// `map` places a point in pixels; `tol` is the flattening error in pixels.
pub fn parse_path(d: &str, map: &dyn Fn(Pt) -> Pt, tol: f64) -> Vec<(Vec<Pt>, bool)> {
    let mut out: Vec<(Vec<Pt>, bool)> = Vec::new();
    let mut cur: Vec<Pt> = Vec::new();
    let mut pen: Pt = (0.0, 0.0);
    let mut start: Pt = (0.0, 0.0);
    let mut cmd = 'M';
    let mut tokens = Tokens::new(d);
    while let Some(tok) = tokens.next_cmd_or_number() {
        if let Tok::Cmd(c) = tok {
            cmd = c;
            if c == 'Z' {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), true));
                }
                pen = start;
                continue;
            }
        } else {
            tokens.unread();
        }
        match cmd {
            'M' | 'L' => {
                let p = (tokens.num(), tokens.num());
                if cmd == 'M' {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), false));
                    }
                    start = p;
                    cur.push(map(p));
                    // Extra pairs after M are lines.
                    cmd = 'L';
                } else {
                    push(&mut cur, map(p));
                }
                pen = p;
            }
            'H' => {
                pen = (tokens.num(), pen.1);
                push(&mut cur, map(pen));
            }
            'V' => {
                pen = (pen.0, tokens.num());
                push(&mut cur, map(pen));
            }
            'Q' => {
                let c1 = (tokens.num(), tokens.num());
                let p = (tokens.num(), tokens.num());
                let pts = [map(pen), map(c1), map(p)];
                flatten(&mut cur, &pts, tol);
                pen = p;
            }
            'C' => {
                let c1 = (tokens.num(), tokens.num());
                let c2 = (tokens.num(), tokens.num());
                let p = (tokens.num(), tokens.num());
                let pts = [map(pen), map(c1), map(c2), map(p)];
                flatten(&mut cur, &pts, tol);
                pen = p;
            }
            other => panic!("unsupported path command {other}"),
        }
    }
    if !cur.is_empty() {
        out.push((cur, false));
    }
    out
}

fn push(poly: &mut Vec<Pt>, p: Pt) {
    if poly.last() != Some(&p) {
        poly.push(p);
    }
}

/// Append a quadratic (3 points) or cubic (4 points) curve as lines.
fn flatten(poly: &mut Vec<Pt>, c: &[Pt], tol: f64) {
    // The control polygon's largest second difference bounds the error of
    // uniform steps: n = sqrt(dd / (8 tol)) steps keep it under tol.
    let mut dd: f64 = 0.0;
    for w in c.windows(3) {
        let x = w[0].0 - 2.0 * w[1].0 + w[2].0;
        let y = w[0].1 - 2.0 * w[1].1 + w[2].1;
        dd = dd.max((x * x + y * y).sqrt());
    }
    let order = (c.len() - 1) as f64;
    let n = ((order * (order - 1.0) * dd / (8.0 * tol)).sqrt().ceil() as usize).clamp(1, 256);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        let p = if c.len() == 3 {
            let (a, b, d) = (u * u, 2.0 * u * t, t * t);
            (
                a * c[0].0 + b * c[1].0 + d * c[2].0,
                a * c[0].1 + b * c[1].1 + d * c[2].1,
            )
        } else {
            let (a, b, d, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * c[0].0 + b * c[1].0 + d * c[2].0 + e * c[3].0,
                a * c[0].1 + b * c[1].1 + d * c[2].1 + e * c[3].1,
            )
        };
        push(poly, p);
    }
}

enum Tok {
    Cmd(char),
    Num(f64),
}

struct Tokens<'a> {
    s: &'a [u8],
    at: usize,
    last: usize,
}

impl<'a> Tokens<'a> {
    fn new(d: &'a str) -> Self {
        Tokens {
            s: d.as_bytes(),
            at: 0,
            last: 0,
        }
    }

    fn next_cmd_or_number(&mut self) -> Option<Tok> {
        while self.at < self.s.len() && matches!(self.s[self.at], b' ' | b',' | b'\n' | b'\t') {
            self.at += 1;
        }
        self.last = self.at;
        let c = *self.s.get(self.at)?;
        if c.is_ascii_alphabetic() {
            self.at += 1;
            return Some(Tok::Cmd(c as char));
        }
        let begin = self.at;
        self.at += 1;
        while self.at < self.s.len() && matches!(self.s[self.at], b'0'..=b'9' | b'.') {
            self.at += 1;
        }
        let text = std::str::from_utf8(&self.s[begin..self.at]).expect("ascii");
        Some(Tok::Num(text.parse().expect("path number")))
    }

    fn unread(&mut self) {
        self.at = self.last;
    }

    fn num(&mut self) -> f64 {
        match self.next_cmd_or_number() {
            Some(Tok::Num(v)) => v,
            _ => panic!("path number expected"),
        }
    }
}

/// Signed area, positive for clockwise on screen (y down).
fn area(poly: &[Pt]) -> f64 {
    let mut a = 0.0;
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        a += p.0 * q.1 - q.0 * p.1;
    }
    a * 0.5
}

/// Orient a piece clockwise so pieces add under the nonzero rule.
fn oriented(mut poly: Vec<Pt>) -> Vec<Pt> {
    if area(&poly) < 0.0 {
        poly.reverse();
    }
    poly
}

/// A circle of radius r as a polygon, from half-angle steps (no sin or cos).
pub fn circle(c: Pt, r: f64, tol: f64) -> Vec<Pt> {
    // Quarter steps halved until the chord error r (1 - cos) is under tol.
    let (mut cs, mut sn) = (0.0f64, 1.0f64);
    let mut quarter = 1usize;
    while r * (1.0 - cs) > tol && quarter < 64 {
        let half_cos = ((1.0 + cs) * 0.5).sqrt();
        sn /= 2.0 * half_cos;
        cs = half_cos;
        quarter *= 2;
    }
    let mut out = Vec::with_capacity(4 * quarter);
    let (mut x, mut y) = (1.0f64, 0.0f64);
    for _ in 0..4 * quarter {
        out.push((c.0 + r * x, c.1 + r * y));
        (x, y) = (x * cs - y * sn, x * sn + y * cs);
    }
    out
}

/// Stroke flattened subpaths into filled pieces (butt caps on open ones).
pub fn stroke(subpaths: &[(Vec<Pt>, bool)], width: f64, join: Join, tol: f64) -> Vec<Vec<Pt>> {
    let h = width * 0.5;
    let mut out = Vec::new();
    for (poly, closed) in subpaths {
        let mut pts = poly.clone();
        if *closed && pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        let n = pts.len();
        if n < 2 {
            continue;
        }
        let segs = if *closed { n } else { n - 1 };
        let normal = |i: usize| -> Option<Pt> {
            let (a, b) = (pts[i % n], pts[(i + 1) % n]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = (dx * dx + dy * dy).sqrt();
            (len > 0.0).then(|| (-dy / len * h, dx / len * h))
        };
        for i in 0..segs {
            let Some(nm) = normal(i) else { continue };
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            out.push(oriented(vec![
                (a.0 + nm.0, a.1 + nm.1),
                (b.0 + nm.0, b.1 + nm.1),
                (b.0 - nm.0, b.1 - nm.1),
                (a.0 - nm.0, a.1 - nm.1),
            ]));
        }
        let joints: Vec<usize> = if *closed {
            (0..n).collect()
        } else {
            (1..n - 1).collect()
        };
        for j in joints {
            let p = pts[j];
            match join {
                Join::Round => out.push(circle(p, h, tol)),
                Join::Miter(limit) => {
                    let (Some(n0), Some(n1)) = (normal((j + n - 1) % n), normal(j)) else {
                        continue;
                    };
                    let cross = n0.0 * n1.1 - n0.1 * n1.0;
                    if cross == 0.0 {
                        continue;
                    }
                    // The outer side is where the offsets spread apart.
                    let s = if cross > 0.0 { -1.0 } else { 1.0 };
                    let a = (p.0 + s * n0.0, p.1 + s * n0.1);
                    let b = (p.0 + s * n1.0, p.1 + s * n1.1);
                    let (mx, my) = (n0.0 + n1.0, n0.1 + n1.1);
                    let m2 = mx * mx + my * my;
                    // Miter ratio is 1 / cos(theta / 2) = 2 h / |n0 + n1|.
                    let ratio = 2.0 * h / m2.sqrt();
                    if ratio <= limit {
                        let k = 2.0 * h * h / m2;
                        let tip = (p.0 + s * mx * k, p.1 + s * my * k);
                        out.push(oriented(vec![p, a, tip, b]));
                    } else {
                        out.push(oriented(vec![p, a, b]));
                    }
                }
            }
        }
    }
    out
}

/// Pixel coverage (0 to 1) of polygons in pixel units on an n by n grid,
/// nonzero rule.
pub fn coverage(polys: &[Vec<Pt>], n: usize) -> Vec<f64> {
    // Edges as (y0, y1, x0, slope, direction) with y0 < y1.
    let mut edges: Vec<(f64, f64, f64, f64, i32)> = Vec::new();
    for poly in polys {
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if a.1 == b.1 {
                continue;
            }
            let (lo, hi, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
            edges.push((lo.1, hi.1, lo.0, (hi.0 - lo.0) / (hi.1 - lo.1), dir));
        }
    }
    edges.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut cov = vec![0.0f64; n * n];
    let mut row = vec![0.0f64; n + 1];
    let mut full = vec![0.0f64; n + 1];
    let (mut active, mut next) = (Vec::<usize>::new(), 0usize);
    let mut xs: Vec<(f64, i32)> = Vec::new();
    let w = 1.0 / SUB as f64;
    let right = n as f64;
    for py in 0..n {
        row.iter_mut().for_each(|v| *v = 0.0);
        full.iter_mut().for_each(|v| *v = 0.0);
        for k in 0..SUB {
            let y = py as f64 + (k as f64 + 0.5) * w;
            while next < edges.len() && edges[next].0 <= y {
                active.push(next);
                next += 1;
            }
            active.retain(|&e| edges[e].1 > y);
            xs.clear();
            for &e in &active {
                let (y0, _, x0, slope, dir) = edges[e];
                xs.push((x0 + (y - y0) * slope, dir));
            }
            xs.sort_by(|p, q| p.0.total_cmp(&q.0));
            let (mut wind, mut from) = (0i32, 0.0f64);
            for &(x, dir) in &xs {
                let before = wind;
                wind += dir;
                if before == 0 && wind != 0 {
                    from = x;
                } else if before != 0 && wind == 0 {
                    add_span(&mut row, &mut full, from.max(0.0), x.min(right));
                }
            }
        }
        let mut run = 0.0;
        for px in 0..n {
            run += full[px];
            cov[py * n + px] = ((row[px] + run) / SUB as f64).min(1.0);
        }
    }
    cov
}

/// Add the span [a, b) of one sub-row: partial pixels to `row`, whole pixels
/// as a difference run in `full`. Sums are in sub-rows, divided at the end.
fn add_span(row: &mut [f64], full: &mut [f64], a: f64, b: f64) {
    if b <= a {
        return;
    }
    let (ca, cb) = (a.floor() as usize, b.floor() as usize);
    if ca == cb {
        row[ca] += b - a;
        return;
    }
    row[ca] += ca as f64 + 1.0 - a;
    if cb < row.len() - 1 {
        row[cb] += b - cb as f64;
    }
    if ca + 1 < cb {
        full[ca + 1] += 1.0;
        full[cb] -= 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(p: Pt) -> Pt {
        p
    }

    #[test]
    fn a_part_pixel_rectangle_covers_its_area() {
        // 0.6 high is 9 of the 15 sub-rows.
        let sq = parse_path("M0 0 H0.5 V0.6 H0 Z", &ident, 0.01);
        let polys: Vec<Vec<Pt>> = sq.into_iter().map(|(p, _)| p).collect();
        let c = coverage(&polys, 2);
        assert!((c[0] - 0.3).abs() < 1e-12, "{}", c[0]);
        assert_eq!(&c[1..], &[0.0, 0.0, 0.0]);
    }

    #[test]
    fn overlaps_add_once_and_reversed_holes_cut() {
        // Two overlapping squares the same way round, and a hole drawn the
        // other way round inside the first.
        let d = "M0 0 H3 V3 H0 Z M1 1 H4 V4 H1 Z M0.5 0.6 V1 H1 V0.6 Z";
        let polys: Vec<Vec<Pt>> = parse_path(d, &ident, 0.01)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        let c = coverage(&polys, 4);
        // The hole is 0.5 wide on 6 of 15 sub-rows.
        assert!((c[0] - 0.8).abs() < 1e-12, "{}", c[0]);
        assert_eq!(c[5], 1.0);
        assert_eq!(c[15], 1.0);
        assert_eq!(c[3], 0.0);
    }

    #[test]
    fn circle_area_is_close_to_pi_r_squared() {
        let c = circle((8.0, 8.0), 5.0, 0.01);
        let a = area(&c);
        assert!((a - std::f64::consts::PI * 25.0).abs() < 0.2, "{a}");
    }

    #[test]
    fn a_stroked_line_covers_its_width() {
        let line = parse_path("M1 4 L7 4", &ident, 0.01);
        let polys = stroke(&line, 2.0, Join::Round, 0.01);
        let c = coverage(&polys, 8);
        // Rows 3 and 4 are fully covered between x 1 and 7.
        assert_eq!(c[3 * 8 + 3], 1.0);
        assert_eq!(c[4 * 8 + 6], 1.0);
        assert_eq!(c[2 * 8 + 3], 0.0);
        assert_eq!(c[3 * 8], 0.0);
    }
}
