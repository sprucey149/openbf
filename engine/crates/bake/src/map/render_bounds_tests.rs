use super::*;

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = tag.to_vec();
    v.extend((payload.len() as u32).to_le_bytes());
    v.extend(payload);
    while !v.len().is_multiple_of(4) {
        v.push(0);
    }
    v
}

fn cstr(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn lvl(items: &[Vec<u8>]) -> Vec<u8> {
    chunk(b"ucfb", &items.concat())
}

fn entc(class: &str, geometry: &str) -> Vec<u8> {
    let mut prop = GEOMETRY_NAME.to_le_bytes().to_vec();
    prop.extend(cstr(geometry));
    [chunk(b"TYPE", &cstr(class)), chunk(b"PROP", &prop)].concat()
}

fn wrld(classes: &[&str]) -> Vec<u8> {
    let mut body = chunk(b"NAME", &cstr("w"));
    for class in classes {
        let info = [
            chunk(b"TYPE", &cstr(class)),
            chunk(b"NAME", &cstr("i")),
            chunk(b"XFRM", &[0u8; 48]),
        ]
        .concat();
        body.extend(chunk(b"inst", &chunk(b"INFO", &info)));
    }
    chunk(b"wrld", &body)
}

/// A modl with an INFO of `len` bytes whose vertex box starts at the
/// layout's offset (12 for 68 bytes, 16 for 72 bytes).
fn modl(name: &str, len: usize, min: [f32; 3], max: [f32; 3]) -> Vec<u8> {
    let mut info = vec![0u8; len];
    let at = if len >= 72 { 16 } else { 12 };
    for (i, v) in min.iter().chain(&max).enumerate() {
        info[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    let body = [chunk(b"NAME", &cstr(name)), chunk(b"INFO", &info)].concat();
    chunk(b"modl", &body)
}

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn reference() -> Vec<u8> {
    lvl(&[
        chunk(b"entc", &entc("Piece", "Piece_Model")),
        chunk(b"entc", &entc("shared", "shared_model")),
        chunk(b"entc", &entc("unplaced", "unplaced_model")),
        wrld(&["piece", "shared"]),
        modl("piece_model", 68, [-1.5, 0.0, -2.0], [1.5, 3.0, 2.0]),
        modl("shared_model", 68, [0.0; 3], [1.0; 3]),
        modl("unplaced_model", 68, [0.0; 3], [1.0; 3]),
    ])
}

#[test]
fn measures_only_placed_models_missing_from_some_donor() {
    let full = names(&["piece_model", "shared_model", "unplaced_model"]);
    let partial = names(&["shared_model"]);
    let rows = measure_map(&reference(), &[full.clone(), partial]).unwrap();
    assert_eq!(
        rows,
        vec![(
            "piece_model".to_owned(),
            Bounds {
                min: [-1.5, 0.0, -2.0],
                max: [1.5, 3.0, 2.0],
            }
        )]
    );
    // Present in every donor, or no donor at all: nothing to measure.
    assert!(measure_map(&reference(), &[full]).unwrap().is_empty());
    assert!(measure_map(&reference(), &[]).unwrap().is_empty());
}

#[test]
fn reads_the_bf2_info_layout() {
    let bytes = lvl(&[
        chunk(b"entc", &entc("p", "m")),
        wrld(&["p"]),
        modl("m", 72, [-4.0, -5.0, -6.0], [7.0, 8.0, 9.0]),
    ]);
    let rows = measure_map(&bytes, &[names(&[])]).unwrap();
    assert_eq!(rows[0].1.min, [-4.0, -5.0, -6.0]);
    assert_eq!(rows[0].1.max, [7.0, 8.0, 9.0]);
}

#[test]
fn refuses_a_map_dependent_envelope() {
    let a = Bounds {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    let b = Bounds {
        min: [0.0; 3],
        max: [2.0; 3],
    };
    let mut out = BTreeMap::new();
    insert(&mut out, vec![("m".into(), a)]).unwrap();
    insert(&mut out, vec![("m".into(), a)]).unwrap();
    let err = insert(&mut out, vec![("m".into(), b)]).unwrap_err();
    assert!(err.to_string().contains("map-dependent"), "{err}");
}

#[test]
fn floats_match_python_repr() {
    // Each right-hand side is Python's repr of the same f32 widened to f64.
    let cases: [(f32, &str); 11] = [
        (19.0, "19.0"),
        (-0.0, "-0.0"),
        (0.0, "0.0"),
        (19.459_572, "19.459571838378906"),
        (-0.002_670_920_2, "-0.0026709202211350203"),
        (0.0001, "9.999999747378752e-05"),
        (1.0e-5, "9.999999747378752e-06"),
        (1.0e16, "1.0000000272564224e+16"),
        (65_536.0, "65536.0"),
        // A tie at 17 digits: Python keeps the even digit.
        (20.842_545, "20.842544555664062"),
        (1.0e20, "1.0000000200408773e+20"),
    ];
    for (x, want) in cases {
        assert_eq!(py_float(f64::from(x)).unwrap(), want, "{x}");
    }
    assert_eq!(py_float(1e-5).unwrap(), "1e-05");
    assert_eq!(py_float(1e22).unwrap(), "1e+22");
    assert_eq!(py_float(1e16).unwrap(), "1e+16");
    assert_eq!(py_float(1e15).unwrap(), "1000000000000000.0");
    assert_eq!(py_float(0.0001).unwrap(), "0.0001");
    assert_eq!(py_float(123.25).unwrap(), "123.25");
    assert!(py_float(f64::NAN).is_err());
    assert!(py_float(f64::INFINITY).is_err());
}

#[test]
fn json_layout_matches_the_committed_file() {
    let mut rows = BTreeMap::new();
    rows.insert(
        "b".to_owned(),
        Bounds {
            min: [-1.0, 0.5, 2.0],
            max: [3.0, 4.0, 5.0],
        },
    );
    rows.insert(
        "a".to_owned(),
        Bounds {
            min: [0.0; 3],
            max: [1.0; 3],
        },
    );
    assert_eq!(
        to_json(&rows).unwrap(),
        "{\"a\":{\"max\":[1.0,1.0,1.0],\"min\":[0.0,0.0,0.0]},\
         \"b\":{\"max\":[3.0,4.0,5.0],\"min\":[-1.0,0.5,2.0]}}\n"
    );
    // The committed table parses back and rewrites to the same bytes.
    #[derive(serde::Deserialize)]
    struct Row {
        min: [f32; 3],
        max: [f32; 3],
    }
    let parsed: BTreeMap<String, Row> = serde_json::from_str(COMMITTED).unwrap();
    let rows = parsed
        .into_iter()
        .map(|(k, r)| {
            (
                k,
                Bounds {
                    min: r.min,
                    max: r.max,
                },
            )
        })
        .collect();
    assert_eq!(to_json(&rows).unwrap(), COMMITTED);
}

#[test]
fn donor_names_walks_every_lvl_below_the_root() {
    let dir = std::env::temp_dir().join(format!("openbf-render-bounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Sub")).unwrap();
    std::fs::write(
        dir.join("a.lvl"),
        lvl(&[modl("One", 68, [0.0; 3], [1.0; 3])]),
    )
    .unwrap();
    let gmod = chunk(b"gmod", &chunk(b"NAME", &cstr("Two")));
    std::fs::write(dir.join("Sub/B.LVL"), lvl(&[gmod])).unwrap();
    std::fs::write(
        dir.join("c.txt"),
        lvl(&[modl("three", 68, [0.0; 3], [1.0; 3])]),
    )
    .unwrap();
    let found = donor_names(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found, names(&["one", "two"]));
}

/// Data-gated: the recipe over the local discs and installs rebuilds the
/// committed table byte for byte.
#[test]
fn recipe_rebuilds_the_committed_table() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let passes = recipe(&root);
    for pass in &passes {
        for dir in std::iter::once(&pass.reference).chain(&pass.donors) {
            if !dir.is_dir() {
                eprintln!("SKIP: {} not present", dir.display());
                return;
            }
        }
    }
    let rows = measure(&passes).unwrap();
    assert_eq!(rows.len(), 41);
    assert_eq!(to_json(&rows).unwrap(), COMMITTED);
}
