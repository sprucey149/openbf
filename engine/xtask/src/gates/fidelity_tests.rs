//! The fidelity comparison on fixtures (port of gates.py --selftest-fidelity).

use super::fidelity::{
    exposed_filter, fidelity_compare, fidelity_confirm, fidelity_dropped_note, fidelity_measure,
    fidelity_rebaseline, FidValues, Metric,
};
use super::toml::{self, Tv};
use std::collections::BTreeSet;

fn cfg(text: &str) -> Tv {
    toml::parse(text).unwrap()
}

/// stuck (down), contact (up), free (track); agg 10, maps 10 / 10.
fn base_cfg() -> Tv {
    let spec = |d: &str| {
        format!("dir = '{d}'\ntol_agg_abs = 1.0\ntol_map_abs = 5.0\nagg = 10.0\nmaps = {{ m1 = 10.0, m2 = 10.0 }}\n")
    };
    cfg(&format!(
        "[metrics.stuck]\n{}[metrics.contact]\n{}[metrics.free]\ndir = 'track'\nagg = 1.0\nmaps = {{ m1 = 1.0 }}\n",
        spec("down"),
        spec("up")
    ))
}

/// (metric, agg, [(map, value)]).
type Row<'a> = (&'a str, f64, &'a [(&'a str, f64)]);

fn new(items: &[Row]) -> FidValues {
    items
        .iter()
        .map(|(k, agg, maps)| {
            let m = Metric {
                maps: maps.iter().map(|(a, b)| (a.to_string(), *b)).collect(),
                agg: Some(*agg),
                int: false,
            };
            (k.to_string(), m)
        })
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn item(m: &str, k: &str, b: f64, v: f64) -> (String, String, f64, f64) {
    (m.into(), k.into(), b, v)
}

fn keys(v: &[(String, String, f64, f64)]) -> Vec<(String, String)> {
    v.iter().map(|x| (x.0.clone(), x.1.clone())).collect()
}

fn none() -> BTreeSet<String> {
    BTreeSet::new()
}

#[test]
fn compare_and_tolerances() {
    let c = base_cfg();
    let r = fidelity_compare(
        &c,
        &new(&[("stuck", 10.5, &[("m1", 10.0), ("m2", 14.0)])]),
        &none(),
    );
    assert!(
        r.regress.is_empty() && r.declared.is_empty(),
        "inside tolerance"
    );
    let r = fidelity_compare(
        &c,
        &new(&[("stuck", 10.5, &[("m1", 10.0), ("m2", 16.0)])]),
        &none(),
    );
    assert_eq!(r.regress, vec![item("stuck", "m2", 10.0, 16.0)]);
    let r = fidelity_compare(
        &c,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 10.0)])]),
        &none(),
    );
    assert_eq!(r.regress, vec![item("stuck", "", 10.0, 12.0)]);
    let r = fidelity_compare(
        &c,
        &new(&[("contact", 8.0, &[("m1", 10.0), ("m2", 10.0)])]),
        &none(),
    );
    assert_eq!(
        r.regress.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        ["contact"]
    );
    let r = fidelity_compare(
        &c,
        &new(&[
            ("stuck", 5.0, &[("m1", 1.0), ("m2", 10.0)]),
            ("contact", 15.0, &[("m1", 10.0), ("m2", 10.0)]),
        ]),
        &none(),
    );
    assert!(r.regress.is_empty() && r.better.len() == 3);
    let r = fidelity_compare(&c, &new(&[("free", 50.0, &[("m1", 50.0)])]), &none());
    assert!(
        r.regress.is_empty() && r.declared.is_empty() && r.checked == 0,
        "track never flags"
    );
    let bad = new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 16.0)])]);
    let cases: [(&[&str], usize, usize); 7] = [
        (&[], 2, 0),
        (&["stuck"], 0, 2),
        (&["stuck@m2"], 1, 1),
        (&["@m2"], 1, 1),
        (&["stuck@agg"], 1, 1),
        (&["all"], 0, 2),
        (&["contact"], 2, 0),
    ];
    for (allow, reg, dec) in cases {
        let r = fidelity_compare(&c, &bad, &set(allow));
        assert_eq!((r.regress.len(), r.declared.len()), (reg, dec), "{allow:?}");
    }
}

#[test]
fn confirmation_on_a_second_block() {
    let c = base_cfg();
    let r = fidelity_compare(
        &c,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 16.0)])]),
        &none(),
    );
    let (kept, dr) = fidelity_confirm(
        &c,
        &r,
        &new(&[("stuck", 11.0, &[("m1", 10.0), ("m2", 11.0)])]),
        None,
    );
    assert!(keys(&kept) == [("stuck".into(), "".into())] && dr.len() == 1);
    let (kept, dr) = fidelity_confirm(
        &c,
        &r,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 17.0)])]),
        None,
    );
    assert!(
        keys(&kept) == [("stuck".into(), "".into()), ("stuck".into(), "m2".into())]
            && dr.is_empty()
    );
    let main2 = new(&[("stuck", 11.0, &[("m1", 10.0), ("m2", 14.0)])]);
    let (kept, dr) = fidelity_confirm(
        &c,
        &r,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 17.0)])]),
        Some(&main2),
    );
    assert!(
        keys(&kept) == [("stuck".into(), "".into())] && dr.len() == 1,
        "main moved too"
    );
    let main2 = new(&[("stuck", 10.0, &[("m1", 10.0), ("m2", 10.5)])]);
    let (kept, dr) = fidelity_confirm(
        &c,
        &r,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 17.0)])]),
        Some(&main2),
    );
    assert!(keys(&kept).contains(&("stuck".into(), "m2".into())) && dr.is_empty());
    let (kept, dr) = fidelity_confirm(&c, &r, &FidValues::new(), None);
    assert!(
        kept.len() == 2 && dr.is_empty(),
        "no second-block value: the failure stands"
    );
}

#[test]
fn all_map_sums_get_the_second_look() {
    let sc = cfg(
        "[metrics.recycled]\ndir = 'down'\ntol_agg_abs = 12.0\ntol_map_abs = 10.0\nagg = 30.0\nmaps = { m1 = 15.0, m2 = 15.0 }\n\
         [metrics.stuck]\ndir = 'down'\ntol_agg_abs = 1.0\ntol_map_abs = 5.0\nagg = 10.0\nmaps = { m1 = 10.0, m2 = 10.0 }\n",
    );
    let main2 = new(&[("recycled", 44.0, &[("m1", 22.0), ("m2", 22.0)])]);
    let r = fidelity_compare(
        &sc,
        &new(&[("recycled", 58.0, &[("m1", 20.0), ("m2", 20.0)])]),
        &none(),
    );
    let (kept, dr) = fidelity_confirm(
        &sc,
        &r,
        &new(&[("recycled", 49.0, &[("m1", 25.0), ("m2", 24.0)])]),
        Some(&main2),
    );
    assert!(
        kept.is_empty() && dr == [("recycled".into(), "".into(), 30.0, 58.0, 49.0)],
        "{kept:?} {dr:?}"
    );
    assert!(fidelity_dropped_note(&dr, &sc).contains("| recycled | (all maps) |"));
    let r = fidelity_compare(
        &sc,
        &new(&[("recycled", 46.0, &[("m1", 23.0), ("m2", 23.0)])]),
        &none(),
    );
    let (kept, dr) = fidelity_confirm(
        &sc,
        &r,
        &new(&[("recycled", 58.0, &[("m1", 29.0), ("m2", 29.0)])]),
        Some(&main2),
    );
    assert!(kept == [item("recycled", "", 30.0, 46.0)] && dr.is_empty());
    let (kept, dr) = fidelity_confirm(&sc, &r, &FidValues::new(), Some(&main2));
    assert!(kept.len() == 1 && dr.is_empty());
    let (kept, dr) = fidelity_confirm(
        &sc,
        &r,
        &new(&[("recycled", 40.0, &[("m1", 20.0), ("m2", 20.0)])]),
        None,
    );
    assert!(
        kept.len() == 1 && dr.is_empty(),
        "never against the seeds 1-8 baseline"
    );
    let r = fidelity_compare(
        &sc,
        &new(&[("stuck", 12.0, &[("m1", 10.0), ("m2", 10.0)])]),
        &none(),
    );
    let ten = new(&[("stuck", 10.0, &[("m1", 10.0), ("m2", 10.0)])]);
    let (kept, dr) = fidelity_confirm(&sc, &r, &ten, Some(&ten));
    assert!(
        kept == [item("stuck", "", 10.0, 12.0)] && dr.is_empty(),
        "an all-map mean is never dropped"
    );
}

#[test]
fn loop20_from_real_samples() {
    let t = tempfile::tempdir().unwrap();
    let bq = t.path().join("botq");
    std::fs::create_dir_all(&bq).unwrap();
    for seed in [1, 2] {
        let rows: String = ["a", "b", "c"]
            .iter()
            .map(|m| format!("{m} team 1 wins at tick 100 stuck_max 0\n"))
            .collect();
        std::fs::write(t.path().join(format!("sweep_s{seed}.txt")), rows).unwrap();
        for (m, count, beh) in [("a", 1, "recover"), ("b", 2, "recover"), ("c", 1, "travel")] {
            let mut s =
                String::from("t,unit,gen,x,y,z,beh,veh,human,team,target,cp,steer,slide\r\n");
            for unit in 0..count {
                for tick in 0..81 {
                    // Exactly 20 seconds, before bot_quality's warm-up cut.
                    s += &format!(
                        "{},{unit},0,0,0,{},{beh},-1,0,0,-1,0,clear,0\r\n",
                        crate::json::num::float_repr(f64::from(tick) / 4.0),
                        unit * 10
                    );
                }
            }
            std::fs::write(bq.join(format!("{m}_s{seed}.csv")), s).unwrap();
        }
    }
    let measured = fidelity_measure(t.path()).unwrap();
    let l = &measured["loop20"];
    assert_eq!(
        l.maps,
        vec![
            ("a".to_string(), 2.0),
            ("b".to_string(), 4.0),
            ("c".to_string(), 0.0)
        ]
    );
    assert_eq!(l.agg, Some(6.0));
    let lc = cfg("[metrics.loop20]\ndir = 'down'\nagg = 0\nmaps = { a = 0, b = 0, c = 0 }\n");
    assert!(fidelity_compare(&lc, &measured, &none())
        .regress
        .contains(&item("loop20", "", 0.0, 6.0)));
    let eq = cfg("[metrics.loop20]\ndir = 'down'\nagg = 6\nmaps = { a = 2, b = 4, c = 0 }\n");
    assert!(fidelity_compare(&eq, &measured, &none()).regress.is_empty());
}

#[test]
fn exposed_approvals() {
    let xc = cfg("[metrics.stuck]\ndir = 'down'\nmaps = { m1 = 0.0, m2 = 0.4 }\n[metrics.contact]\ndir = 'up'\nmaps = { m1 = 5.0 }\n");
    assert_eq!(
        exposed_filter(&xc, &set(&["stuck@m2", "stuck@m1"]), "BUG"),
        (set(&["stuck@m2"]), vec!["stuck@m1".to_string()])
    );
    assert!(exposed_filter(
        &xc,
        &set(&["stuck", "@m2", "all", "stuck@agg", "contact@m1"]),
        "BUG"
    )
    .0
    .is_empty());
    assert_eq!(
        exposed_filter(&xc, &set(&["stuck", "stuck@m1"]), ""),
        (set(&["stuck", "stuck@m1"]), vec![])
    );
}

#[test]
fn rebaseline_round_trip() {
    let t = tempfile::tempdir().unwrap();
    let tp = t.path().join("g.toml");
    let head = "[ci]\npassed  = 5\n\n";
    std::fs::write(&tp, head).unwrap();
    let nj = t.path().join("n.json");
    std::fs::write(&nj, r#"{"stuck": {"agg": 3.0, "maps": {"m1": 3.0}}}"#).unwrap();
    fidelity_rebaseline(&tp, &nj, None, "fixture", "2026-10-08").unwrap();
    fidelity_rebaseline(&tp, &nj, Some(&set(&["stuck"])), "fixture2", "2026-10-09").unwrap();
    let txt = std::fs::read_to_string(&tp).unwrap();
    assert!(
        txt.starts_with(head) && txt.matches("[fidelity]").count() == 1,
        "{txt}"
    );
    let d = cfg(&txt);
    let f = d.get("fidelity").unwrap();
    assert_eq!(
        f.get("metrics")
            .and_then(|m| m.get("stuck"))
            .and_then(|s| s.get("maps"))
            .and_then(|m| m.get("m1"))
            .and_then(Tv::as_f64),
        Some(3.0)
    );
    assert_eq!(f.get("source").and_then(Tv::as_str), Some("fixture2"));
}

#[test]
fn protect_sees_classes() {
    use super::oracle_guard::{changed_by_class, oracle_declared};
    let r = super::plan_tests::Repo::new();
    r.write("engine/goldens/a.png", "1");
    r.write("engine/artifacts/loop/gates.toml", "1");
    r.write("x.rs", "1");
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "base"]);
    r.git(&["checkout", "-qb", "br"]);
    r.write("x.rs", "2");
    r.git(&["commit", "-qam", "code"]);
    assert!(changed_by_class(&r.dir, "main").unwrap().is_empty());
    r.write("engine/goldens/a.png", "2");
    r.write("engine/artifacts/loop/gates.toml", "2");
    r.git(&["commit", "-qam", "oracle"]);
    let ch: BTreeSet<String> = changed_by_class(&r.dir, "main")
        .unwrap()
        .into_keys()
        .collect();
    assert_eq!(ch, set(&["baselines", "goldens"]));
    assert_eq!(
        ch.difference(&oracle_declared("sweep"))
            .cloned()
            .collect::<BTreeSet<_>>(),
        ch
    );
    assert!(ch
        .difference(&oracle_declared("oracle=goldens,baselines"))
        .next()
        .is_none());
    assert!(ch
        .difference(&oracle_declared("oracle=any"))
        .next()
        .is_none());
}
