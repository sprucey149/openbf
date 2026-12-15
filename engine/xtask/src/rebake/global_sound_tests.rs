//! The old scripts/tests/test_global_sound_cache.py cases that do not test
//! the dropped cache: the recipe, publication and the guards.

use super::global_sound::*;
use super::testing::*;
use std::path::{Path, PathBuf};

fn roots(t: &Temp) -> (PathBuf, PathBuf) {
    let mut out = Vec::new();
    for (game, names) in [
        ("bf1", &["CW", "GCW", "TEST", "NAB"][..]),
        ("bf2", &["GLOBAL", "NAB"][..]),
    ] {
        let root = t.path().join(game);
        for name in names {
            write(&root.join(format!("sound/{name}.LvL")), name.as_bytes());
        }
        out.push(root);
    }
    (out[0].clone(), out[1].clone())
}

// Exact on Linux. On a case-insensitive filesystem (Windows, macOS) the asked
// name resolves as is, so the path keeps that spelling: compare upper case.
fn names(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .map(|n| {
            if cfg!(target_os = "linux") {
                n
            } else {
                n.to_ascii_uppercase()
            }
        })
        .collect()
}

fn expect(want: &[&str]) -> Vec<String> {
    want.iter()
        .map(|n| {
            if cfg!(target_os = "linux") {
                n.to_string()
            } else {
                n.to_ascii_uppercase()
            }
        })
        .collect()
}

#[test]
fn recipe_streams_and_references_by_name_in_any_case() {
    let t = Temp::new("gs_recipe");
    let (bf1, bf2) = roots(&t);
    write(&bf1.join("sound/ABC.lvl"), b"abc");
    write(&bf1.join("sound/notes.txt"), b"x");
    let (sources, refs) = recipe("bf1", &bf1).unwrap();
    assert_eq!(names(&sources), expect(&["CW.LvL", "GCW.LvL"]));
    assert_eq!(names(&refs), expect(&["ABC.lvl", "NAB.LvL"]));
    let (sources, refs) = recipe("bf2", &bf2).unwrap();
    assert_eq!(names(&sources), expect(&["GLOBAL.LvL"]));
    assert_eq!(names(&refs), expect(&["NAB.LvL"]));
}

#[test]
fn a_comma_in_an_input_path_is_refused() {
    let t = Temp::new("gs_comma");
    let (bf1, _) = roots(&t);
    write(&bf1.join("sound/bad,name.lvl"), b"");
    assert!(recipe("bf1", &bf1)
        .unwrap_err()
        .to_string()
        .contains("comma"));
}

#[test]
fn a_failed_replace_restores_the_previous_tree() {
    let t = Temp::new("gs_replace");
    let old = t.path().join("destination");
    write(&old.join("kept"), b"");
    assert!(replace_tree(&t.path().join("absent"), &old).is_err());
    assert!(old.join("kept").is_file());
    assert!(!t.path().join("destination.previous").exists());
}

#[test]
fn a_tree_without_its_index_is_incomplete() {
    let t = Temp::new("gs_complete");
    let tree = t.path().join("tree");
    std::fs::create_dir(&tree).unwrap();
    assert!(!complete(&tree).unwrap());
    write(&tree.join("nested/voice.ogg"), b"voice");
    assert!(!complete(&tree).unwrap());
    write(&tree.join("global.ron"), b"[]");
    assert!(complete(&tree).unwrap());
}

#[cfg(unix)]
mod bake {
    use super::*;

    /// A stub bake writing the base names it was given as its index, or
    /// failing when `fail` exists.
    fn stub(dir: &Path) -> PathBuf {
        let script = format!(
            "#!/bin/sh\n[ -f '{fail}' ] && exit 1\n\
             [ -z \"$(ls -A \"$3\")\" ] || exit 3\n\
             echo \"$2|$4\" | tr ',|' '\\n\\n' | sed 's|.*/||' > \"$3/global.ron\"\n\
             mkdir \"$3/nested\" && echo voice > \"$3/nested/voice.ogg\"\n",
            fail = dir.join("fail").display()
        );
        let bake = write(&dir.join("stub bake"), script.as_bytes());
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bake, std::fs::Permissions::from_mode(0o755)).unwrap();
        bake
    }

    /// The index, upper-cased where the filesystem ignores case.
    fn index(tree: &Path) -> String {
        expect(&[std::fs::read_to_string(tree.join("global.ron"))
            .unwrap()
            .as_str()])
        .concat()
    }

    #[test]
    fn built_through_staging_beside_the_tree_and_replaced_whole() {
        let t = Temp::new("gs_build");
        let (bf1, _) = roots(&t);
        let bake = stub(t.path());
        let out = t.path().join("assets/audio/global_bf1");
        let staging = t.path().join("assets");
        std::fs::create_dir_all(&staging).unwrap();
        build("bf1", &bf1, &out, &bake, &staging).unwrap();
        assert_eq!(
            index(&out),
            expect(&["CW.LvL\nGCW.LvL\nNAB.LvL\n"]).concat()
        );
        write(&out.join("stale.ogg"), b"old");
        std::fs::remove_file(bf1.join("sound/NAB.LvL")).unwrap();
        build("bf1", &bf1, &out, &bake, &staging).unwrap();
        assert_eq!(index(&out), expect(&["CW.LvL\nGCW.LvL\n\n"]).concat());
        assert!(!out.join("stale.ogg").exists());
        let left: Vec<_> = std::fs::read_dir(&staging)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            left,
            [std::ffi::OsString::from("audio")],
            "no staging left behind"
        );
    }

    #[test]
    fn a_failed_bake_does_not_publish() {
        let t = Temp::new("gs_fail");
        let (_, bf2) = roots(&t);
        let bake = stub(t.path());
        let out = t.path().join("audio/global_bf2");
        build("bf2", &bf2, &out, &bake, t.path()).unwrap();
        write(&t.path().join("fail"), b"");
        assert!(build("bf2", &bf2, &out, &bake, t.path()).is_err());
        assert_eq!(
            index(&out),
            expect(&["GLOBAL.LvL\nNAB.LvL\n"]).concat(),
            "earlier result whole"
        );
        std::fs::remove_file(t.path().join("fail")).unwrap();
        std::fs::remove_dir_all(&out).unwrap();
        write(&t.path().join("fail"), b"");
        assert!(build("bf2", &bf2, &out, &bake, t.path()).is_err());
        assert!(!out.exists());
    }

    #[test]
    fn a_linked_output_is_refused() {
        let t = Temp::new("gs_link");
        let (_, bf2) = roots(&t);
        let bake = stub(t.path());
        std::fs::create_dir(t.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(t.path().join("elsewhere"), t.path().join("audio")).unwrap();
        let err = build(
            "bf2",
            &bf2,
            &t.path().join("audio/global_bf2"),
            &bake,
            t.path(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("symlink"));
        let tree = t.path().join("tree");
        write(&tree.join("global.ron"), b"[]");
        std::os::unix::fs::symlink(t.path(), tree.join("link")).unwrap();
        assert!(complete(&tree).is_err());
    }

    #[test]
    fn a_second_writer_is_refused() {
        let t = Temp::new("gs_lock");
        let (_, bf2) = roots(&t);
        let out = t.path().join("out");
        let lock = std::fs::File::create(t.path().join("out.global-sound.lock")).unwrap();
        lock.lock().unwrap();
        let err = run(&stub(t.path()), None, &bf2, &out).unwrap_err();
        assert!(err.to_string().contains("another build"), "{err}");
    }
}
