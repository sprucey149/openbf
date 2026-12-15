//! Sweep Markdown tables, recycle/shares sections, and seed-42 check.

use super::sweep_seeds::{
    ctf_band, lower_median, parse_ctf, parse_stdout, read_lines_lossy, CtfRow, MapStats,
    RecycleEntry, SeedRun, SharesEntry, StandSummary, StderrData, StdoutRow, CELL, DEATH_CAUSES,
    NCAUSE,
};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

pub(super) fn ctf_table(out_dir: &Path, seeds: &[i64]) -> Result<Vec<String>> {
    let mut order: Vec<String> = Vec::new();
    let mut per: HashMap<String, Vec<CtfRow>> = HashMap::new();
    for &s in seeds {
        let path = out_dir.join(format!("sweep_s{s}.txt"));
        if path.exists() {
            for (k, r) in parse_ctf(&path)? {
                if !per.contains_key(&k) {
                    order.push(k.clone());
                }
                per.entry(k).or_default().push(r);
            }
        }
    }
    if per.is_empty() {
        return Ok(Vec::new());
    }
    let mut lines = vec![
        "| map | rounds | t0 / t1 / draw | t0 share | band | decisive (by points) | limits | captures t0/t1 | captures/round | pickups t0/t1 |".into(),
        "|---|---|---|---|---|---|---|---|---|---|".into(),
    ];
    for k in order {
        let rs = &per[&k];
        let n = rs.len();
        let w0 = rs.iter().filter(|r| r.winner == Some(0)).count();
        let w1 = rs.iter().filter(|r| r.winner == Some(1)).count();
        let d = n - w0 - w1;
        let share = (w0 as f64 + d as f64 / 2.0) / n as f64;
        let dec = w0 + w1;
        let dbp = rs
            .iter()
            .filter(|r| r.winner.is_some() && r.by_points)
            .count();
        let lim: BTreeSet<(i64, i64)> = rs.iter().map(|r| r.limits).collect();
        let lim_s: Vec<String> = lim.iter().map(|(a, b)| format!("{a}/{b}")).collect();
        let p0: i64 = rs.iter().map(|r| r.points.0).sum();
        let p1: i64 = rs.iter().map(|r| r.points.1).sum();
        let pk0: i64 = rs.iter().map(|r| r.pickups.0).sum();
        let pk1: i64 = rs.iter().map(|r| r.pickups.1).sum();
        lines.push(format!(
            "| {k} | {n} | {w0} / {w1} / {d} | {:.0} % | {} | {dec} ({dbp}) | {} | {p0}/{p1} | {:.1} | {pk0}/{pk1} |",
            100.0 * share,
            ctf_band(rs),
            lim_s.join(", "),
            (p0 + p1) as f64 / n as f64
        ));
    }
    Ok(lines)
}

pub fn per_map(run: &BTreeMap<i64, SeedRun>) -> Vec<(String, MapStats)> {
    let mut order: Vec<String> = Vec::new();
    for (stdout, _) in run.values() {
        for (k, _) in stdout {
            if !order.contains(k) {
                order.push(k.clone());
            }
        }
    }
    let mut out = Vec::new();
    for k in order {
        let mut rows: Vec<&StdoutRow> = Vec::new();
        let mut extra: Vec<Option<&StderrData>> = Vec::new();
        for (stdout, stderr) in run.values() {
            if let Some((_, row)) = stdout.iter().find(|(mk, _)| mk == &k) {
                rows.push(row);
                extra.push(stderr.get(&k));
            }
        }
        let sm: Vec<i64> = rows.iter().filter_map(|r| r.stuck_max).collect();
        let ticks: Vec<i64> = rows
            .iter()
            .filter(|r| r.finished)
            .filter_map(|r| r.tick)
            .collect();
        let np: Vec<i64> = extra.iter().filter_map(|e| (*e)?.noprog).collect();
        let dl: Vec<[i64; NCAUSE]> = extra.iter().filter_map(|e| (*e)?.deaths).collect();
        let mut rc = Vec::new();
        let mut storey = Vec::new();
        let mut sh = Vec::new();
        let mut has_rec_data = false;
        for e in extra.into_iter().flatten() {
            if e.deaths.is_some() || !e.recycles.is_empty() {
                has_rec_data = true;
            }
            rc.extend(e.recycles.iter().cloned());
            storey.extend(e.storey.iter().copied());
            if let Some(s) = &e.shares {
                sh.push(s.clone());
            }
        }
        let deaths = if !dl.is_empty() {
            let mut sums = [0i64; NCAUSE];
            for d in &dl {
                for i in 0..NCAUSE {
                    sums[i] += d[i];
                }
            }
            Some(sums)
        } else {
            None
        };
        let stats = MapStats {
            recycled: if has_rec_data { Some(rc.len()) } else { None },
            recycles: rc,
            storey,
            shares: sh,
            n: rows.len(),
            fin: rows.iter().filter(|r| r.finished).count(),
            w0: rows.iter().filter(|r| r.winner == Some(0)).count(),
            w1: rows.iter().filter(|r| r.winner == Some(1)).count(),
            tick: lower_median(&ticks),
            sm_med: lower_median(&sm),
            sm,
            noprog: if !np.is_empty() {
                Some(np.iter().sum())
            } else {
                None
            },
            deaths,
        };
        out.push((k, stats));
    }
    out
}

pub fn fmt_deaths(d: Option<&[i64; NCAUSE]>) -> (String, String, String) {
    let Some(d) = d else {
        return ("-".into(), "-".into(), "-".into());
    };
    let env: i64 = d[1..].iter().sum();
    let tot = d[0] + env;
    let parts: Vec<String> = d[1..]
        .iter()
        .zip(&DEATH_CAUSES[1..])
        .filter(|(&n, _)| n != 0)
        .map(|(&n, &lab)| format!("{n} {lab}"))
        .collect();
    let env_s = if parts.is_empty() {
        format!("{env}")
    } else {
        format!("{env} ({})", parts.join(", "))
    };
    let pct_s = if tot != 0 {
        format!("{:.0} %", 100.0 * env as f64 / tot as f64)
    } else {
        "-".into()
    };
    (d[0].to_string(), env_s, pct_s)
}

pub(super) fn table(
    stats: &[(String, MapStats)],
    nseeds: usize,
    base: Option<&HashMap<String, &MapStats>>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut hdr = "| map | finished | wins t0/t1 | median finish tick | stuck_max min / med / max | noprog at end | recycled | kills | world deaths | world % |".to_string();
    if base.is_some() {
        hdr.push_str(" \u{0394} finished | \u{0394} stuck_max med |");
    }
    let sep_count = hdr.matches('|').count() - 1;
    lines.push(hdr);
    lines.push(format!("|{}", "---|".repeat(sep_count)));

    for (k, st) in stats {
        let (kills, env, pct) = fmt_deaths(st.deaths.as_ref());
        let tick_s = st.tick.map(|t| t.to_string()).unwrap_or_else(|| "-".into());
        let sm_s = if !st.sm.is_empty() {
            format!(
                "{} / {} / {}",
                st.sm.iter().min().unwrap(),
                st.sm_med.unwrap(),
                st.sm.iter().max().unwrap()
            )
        } else {
            "- / - / -".into()
        };
        let np_s = st
            .noprog
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".into());
        let rec_s = st
            .recycled
            .map(|v| v.to_string())
            .unwrap_or_else(|| "-".into());
        let mut row = format!(
            "| {k} | {}/{} | {}/{} | {tick_s} | {sm_s} | {np_s} | {rec_s} | {kills} | {env} | {pct} |",
            st.fin, st.n, st.w0, st.w1
        );
        if let Some(bm) = base {
            if let Some(b) = bm.get(k) {
                let df = st.fin as i64 - b.fin as i64;
                let dm = match (st.sm_med, b.sm_med) {
                    (Some(a), Some(bv)) => Some(a - bv),
                    _ => None,
                };
                let dm_s = dm.map(|v| format!("{v:+}")).unwrap_or_else(|| "-".into());
                let bsm_s = b
                    .sm_med
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "None".into());
                row.push_str(&format!(
                    " {df:+} (was {}/{}) | {dm_s} (was {bsm_s}) |",
                    b.fin, b.n
                ));
            } else {
                row.push_str(" new | new |");
            }
        }
        lines.push(row);
    }
    let n = stats.len();
    let fin_all: usize = stats.iter().map(|(_, st)| st.fin).sum();
    let rounds: usize = stats.iter().map(|(_, st)| st.n).sum();
    let good = stats
        .iter()
        .filter(|(_, st)| st.fin * 8 >= 7 * st.n)
        .count();
    let over: Vec<&str> = stats
        .iter()
        .filter(|(_, st)| st.sm.iter().any(|&v| v >= 10_000))
        .map(|(k, _)| k.as_str())
        .collect();
    let rec_vals: Vec<usize> = stats.iter().filter_map(|(_, st)| st.recycled).collect();
    let rec_tot = if !rec_vals.is_empty() {
        rec_vals.iter().sum::<usize>().to_string()
    } else {
        "-".into()
    };
    lines.push(String::new());
    lines.push(format!(
        "**seeds: {nseeds}  maps finishing >= 7/8 of their seeds {good}/{n}  maps with any stuck_max >= 10k {} ({})  rounds finished {fin_all}/{rounds}  recycled {rec_tot}**",
        over.len(),
        if over.is_empty() {
            "-".to_string()
        } else {
            over.join(" ")
        }
    ));
    lines
}

fn cell_of(pos: [f64; 3]) -> (i64, i64, i64) {
    (
        (pos[0] / CELL).round_ties_even() as i64 * CELL as i64,
        (pos[1] / 3.0).round_ties_even() as i64 * 3,
        (pos[2] / CELL).round_ties_even() as i64 * CELL as i64,
    )
}

fn most_str<'a>(values: impl Iterator<Item = &'a str>, k: usize) -> String {
    let mut c: HashMap<&'a str, usize> = HashMap::new();
    for v in values {
        *c.entry(v).or_insert(0) += 1;
    }
    let mut pairs: Vec<(&'a str, usize)> = c.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    pairs
        .into_iter()
        .take(k)
        .map(|(v, n)| format!("{v} x{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn most_i64(values: impl Iterator<Item = i64>, k: usize) -> String {
    let mut c: HashMap<i64, usize> = HashMap::new();
    for v in values {
        *c.entry(v).or_insert(0) += 1;
    }
    let mut pairs: Vec<(i64, usize)> = c.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    pairs
        .into_iter()
        .take(k)
        .map(|(v, n)| format!("{v} x{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn recycle_section(stats: &[(String, MapStats)]) -> Vec<String> {
    if stats.iter().all(|(_, st)| st.recycled.is_none()) {
        return vec!["(no recycle data: these runs predate card RCYC)".into()];
    }
    type Cell = (i64, i64, i64);
    type Spot<'a> = (&'a str, Cell, Vec<&'a RecycleEntry>);
    type CellItems<'a> = (Cell, Vec<&'a RecycleEntry>);
    let mut spots: Vec<Spot<'_>> = Vec::new();
    for (k, st) in stats {
        let mut cells: HashMap<Cell, Vec<&RecycleEntry>> = HashMap::new();
        for r in &st.recycles {
            cells.entry(cell_of(r.pos)).or_default().push(r);
        }
        let mut items: Vec<CellItems<'_>> = cells.into_iter().collect();
        items.sort_by(|a, b| {
            let sa = a.1.iter().map(|r| r.seed).collect::<HashSet<_>>().len();
            let sb = b.1.iter().map(|r| r.seed).collect::<HashSet<_>>().len();
            sb.cmp(&sa)
                .then_with(|| b.1.len().cmp(&a.1.len()))
                .then_with(|| a.0.cmp(&b.0))
        });
        for (c, rs) in items {
            spots.push((k.as_str(), c, rs));
        }
    }
    let total: usize = stats.iter().map(|(_, st)| st.recycles.len()).sum();
    let maps_with = stats
        .iter()
        .filter(|(_, st)| !st.recycles.is_empty())
        .count();
    let rep = spots
        .iter()
        .filter(|(_, _, rs)| rs.iter().map(|r| r.seed).collect::<HashSet<_>>().len() >= 2)
        .count();
    let mut lines = vec![
        format!(
            "**{total} recycles at {} spots on {maps_with} maps; {rep} spots on 2 or more seeds (each a DEFECT for the card that owns it).** A recycle is the last resort (`core::ai` RECYCLE_AFTER): a bot that wanted to walk and made no net progress. The target is 0.",
            spots.len()
        ),
        String::new(),
    ];
    let mut storey: BTreeMap<&str, &[(i64, i64, i64, i64)]> = BTreeMap::new();
    for (k, st) in stats {
        if !st.storey.is_empty() {
            storey.insert(k.as_str(), st.storey.as_slice());
        }
    }
    let storey_tot: usize = storey.values().map(|v| v.len()).sum();
    let storey_suffix = if storey.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = storey
            .iter()
            .map(|(k, v)| {
                let hubs: BTreeSet<i64> = v.iter().map(|r| r.3).collect();
                let hs: Vec<String> = hubs.iter().map(|h| h.to_string()).collect();
                format!(
                    "{k} {} (hub{} {})",
                    v.len(),
                    if hubs.len() > 1 { "s" } else { "" },
                    hs.join(" ")
                )
            })
            .collect();
        format!(": {}", parts.join(", "))
    };
    lines.push(format!(
        "**On another storey than the leg's hub: {storey_tot}** (at the hub \u{2014} within its radius, 6 to 10 m \u{2014} and more than 3 m off its resolved floor; card STLVL){storey_suffix}."
    ));
    lines.push(String::new());
    if spots.is_empty() {
        return lines;
    }
    lines.push("| map | spot (cell: 6 m x, 3 m y, 6 m z) | recycles | seeds | teams | leg from->to dest | locus | floor dy | steer | objective |".into());
    lines.push("|---|---|---|---|---|---|---|---|---|---|".into());
    for (k, c, rs) in spots {
        let seeds: BTreeSet<i64> = rs.iter().map(|r| r.seed).collect();
        let seeds_s: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
        let mut dys: Vec<f64> = rs
            .iter()
            .filter(|r| !matches!(r.floor_dy.as_str(), "NaN" | "nan"))
            .filter_map(|r| r.floor_dy.parse::<f64>().ok())
            .collect();
        dys.sort_by(|a, b| a.total_cmp(b));
        let dy = if dys.is_empty() {
            "-".to_string()
        } else if dys[0] == dys[dys.len() - 1] {
            format!("{:+.1}", dys[0])
        } else {
            format!("{:+.1}..{:+.1}", dys[0], dys[dys.len() - 1])
        };
        let bold = if seeds.len() >= 2 { "**" } else { "" };
        lines.push(format!(
            "| {k} | ({}, {}, {}) | {} | {bold}{}{bold} ({}) | {} | {} | {} | {dy} | {} | {} |",
            c.0,
            c.1,
            c.2,
            rs.len(),
            seeds.len(),
            seeds_s.join(" "),
            most_i64(rs.iter().map(|r| r.team), 2),
            most_str(rs.iter().map(|r| r.leg.as_str()), 2),
            most_str(rs.iter().map(|r| r.locus.as_str()), 2),
            most_str(rs.iter().map(|r| r.steer.as_str()), 2),
            most_str(rs.iter().map(|r| r.objective.as_str()), 2),
        ));
    }
    lines
}

pub(super) fn shares_section(stats: &[(String, MapStats)]) -> Vec<String> {
    let rows: Vec<(&str, &[SharesEntry])> = stats
        .iter()
        .filter(|(_, st)| !st.shares.is_empty())
        .map(|(k, st)| (k.as_str(), st.shares.as_slice()))
        .collect();
    if rows.is_empty() {
        return vec!["(no shares data: these runs predate card RCYC)".into()];
    }
    let mut lines = vec![
        "| map | walking in place % | off graph (N) % of foot | seated % | slide % | ledge % | slide within N % | rim % (unit-s; level test says on; longest stay s) | enemy within 20 m % | on-foot unit-s per target change | B9 unexplained standing % of foot time (by behaviour, unit-s) | top walking-in-place cells (team(x,y,z):unit-s, summed) |".into(),
        "|---|---|---|---|---|---|---|---|---|---|---|---|".into(),
    ];
    for (k, sh) in rows {
        let n_sum: i64 = sh.iter().map(|x| x.n).sum();
        let n = if n_sum != 0 { n_sum as f64 } else { 1.0 };
        let foot_sum: i64 = sh.iter().map(|x| x.foot).sum();
        let foot = if foot_sum != 0 { foot_sum as f64 } else { 1.0 };
        let seats: Vec<i64> = sh.iter().filter_map(|x| x.seated).collect();
        let seated = if !seats.is_empty() {
            format!("{:.1}", 100.0 * seats.iter().sum::<i64>() as f64 / n)
        } else {
            "-".into()
        };
        let mut tops: HashMap<&str, i64> = HashMap::new();
        for x in sh {
            for (c, &v) in &x.tops {
                *tops.entry(c.as_str()).or_insert(0) += v;
            }
        }
        let mut top_pairs: Vec<(&str, i64)> = tops.into_iter().collect();
        top_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let top = if top_pairs.is_empty() {
            "-".to_string()
        } else {
            top_pairs
                .into_iter()
                .take(3)
                .map(|(c, v)| format!("{c}:{v}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let rims: Vec<(i64, i64, i64)> = sh.iter().filter_map(|x| x.rim).collect();
        let rim = if !rims.is_empty() {
            let r: i64 = rims.iter().map(|v| v.0).sum();
            let onl: i64 = rims.iter().map(|v| v.1).sum();
            let lng: i64 = rims.iter().map(|v| v.2).max().unwrap_or(0);
            format!("{:.2} ({r}; {onl}; {lng})", 100.0 * r as f64 / n)
        } else {
            "-".into()
        };
        let conts: Vec<((f64, i64, i64), i64)> =
            sh.iter().filter_map(|x| x.cont.map(|c| (c, x.n))).collect();
        let (c20, per) = if !conts.is_empty() {
            let m_sum: i64 = conts.iter().map(|(_, m)| *m).sum();
            let denom = if m_sum != 0 { m_sum as f64 } else { 1.0 };
            let c20_v = conts.iter().map(|(c, m)| c.0 * *m as f64).sum::<f64>() / denom;
            let ch: i64 = conts.iter().map(|(c, _)| c.1).sum();
            let fs: i64 = conts.iter().map(|(c, _)| c.2).sum();
            (
                format!("{c20_v:.1}"),
                if ch != 0 {
                    format!("{:.0} ({ch})", fs as f64 / ch as f64)
                } else {
                    "- (0)".into()
                },
            )
        } else {
            ("-".into(), "-".into())
        };
        let stands: Vec<&StandSummary> = sh.iter().filter_map(|x| x.stand.as_ref()).collect();
        let b9 = if !stands.is_empty() {
            let mut order: Vec<String> = Vec::new();
            let mut by: HashMap<String, i64> = HashMap::new();
            for v in &stands {
                for (b, c) in &v.2 {
                    if !by.contains_key(b) {
                        order.push(b.clone());
                    }
                    *by.entry(b.clone()).or_insert(0) += *c;
                }
            }
            let mut items: Vec<(String, i64)> = order
                .into_iter()
                .map(|b| {
                    let c = by[&b];
                    (b, c)
                })
                .collect();
            items.sort_by_key(|a| std::cmp::Reverse(a.1));
            let split = if items.is_empty() {
                "-".to_string()
            } else {
                items
                    .into_iter()
                    .map(|(b, c)| format!("{b} {c}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let s0: i64 = stands.iter().map(|v| v.0).sum();
            let s1: i64 = stands.iter().map(|v| v.1).sum();
            let denom = if s1 != 0 { s1 as f64 } else { 1.0 };
            format!("{:.2} ({split})", 100.0 * s0 as f64 / denom)
        } else {
            "-".into()
        };
        let wip_pct = 100.0 * sh.iter().map(|x| x.wip).sum::<i64>() as f64 / n;
        let off_n = sh.iter().map(|x| x.n_pct * x.foot as f64).sum::<f64>() / foot;
        let slide = sh.iter().map(|x| x.slide * x.n as f64).sum::<f64>() / n;
        let ledge = sh.iter().map(|x| x.ledge * x.n as f64).sum::<f64>() / n;
        let slide_in_n = sh.iter().map(|x| x.slide_in_n * x.n as f64).sum::<f64>() / n;
        lines.push(format!(
            "| {k} | {wip_pct:.1} | {off_n:.1} | {seated} | {slide:.1} | {ledge:.1} | {slide_in_n:.1} | {rim} | {c20} | {per} | {b9} | {top} |"
        ));
    }
    lines
}

pub(super) fn check_42(out_dir: &Path, check: &Path, subset: bool) -> Result<(bool, Vec<String>)> {
    let s42 = out_dir.join("sweep_s42.txt");
    let got = read_lines_lossy(&s42)?;
    let want = read_lines_lossy(check)?;
    let rows_g: HashMap<String, String> = parse_stdout(&s42)?
        .into_iter()
        .map(|(k, r)| (k, r.line))
        .collect();
    let rows_w: HashMap<String, String> = parse_stdout(check)?
        .into_iter()
        .filter(|(k, _)| !subset || rows_g.contains_key(k))
        .map(|(k, r)| (k, r.line))
        .collect();
    let mut keys: BTreeSet<&String> = BTreeSet::new();
    keys.extend(rows_w.keys());
    keys.extend(rows_g.keys());
    let diff: Vec<String> = keys
        .into_iter()
        .filter(|k| rows_w.get(*k) != rows_g.get(*k))
        .cloned()
        .collect();
    let whole = if !subset {
        got == want
    } else {
        diff.is_empty()
    };
    let identical = rows_w.len() - diff.iter().filter(|k| rows_w.contains_key(*k)).count();
    let mut lines = vec![format!(
        "seed 42 vs `{}`: {}; {identical}/{} rows identical",
        check.display(),
        if whole {
            if !subset {
                "byte-identical"
            } else {
                "rows identical"
            }
        } else {
            "DIFFERS"
        },
        rows_w.len()
    )];
    for k in &diff {
        let g = rows_g.get(k).map(|s| s.as_str()).unwrap_or("None");
        let w = rows_w.get(k).map(|s| s.as_str()).unwrap_or("None");
        lines.push(format!("  moved: {k}: `{g}` (was `{w}`)"));
    }
    Ok((whole, lines))
}
