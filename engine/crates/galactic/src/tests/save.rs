use crate::{
    decode_save, encode_save, list_saves, load_galaxy_def, new_game, read_save, write_save,
    GcDifficulty, GcSetup, GcSetupKind, SaveError, VictoryRule,
};

use super::{all_maps, baked_galaxy_path, synthetic_def};

#[test]
fn save_round_trip_and_determinism() {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 77,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    let state = new_game(&def, &maps, setup, "test-build").expect("new_game");
    let bytes1 = encode_save(&state).expect("encode 1");
    let bytes2 = encode_save(&state).expect("encode 2");
    assert_eq!(bytes1, bytes2);
    let decoded = decode_save(&bytes1).expect("decode");
    assert_eq!(state, decoded);
}

#[test]
fn save_refuses_corrupt_version_truncated_and_bad_magic() {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 77,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    let state = new_game(&def, &maps, setup, "test").expect("new_game");
    let bytes = encode_save(&state).expect("encode");

    // Flip a payload byte -> CRC mismatch.
    let mut flipped = bytes.clone();
    flipped[12] ^= 0x01;
    assert!(matches!(
        decode_save(&flipped),
        Err(SaveError::ChecksumMismatch { .. })
    ));

    // Wrong format version.
    let mut bad_ver = bytes.clone();
    bad_ver[4] = 99;
    assert!(matches!(
        decode_save(&bad_ver),
        Err(SaveError::UnsupportedVersion { found: 99, .. })
    ));

    // Bad magic.
    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    assert_eq!(decode_save(&bad_magic), Err(SaveError::BadMagic));

    // Truncated.
    assert_eq!(
        decode_save(&bytes[..bytes.len() - 5]),
        Err(SaveError::Truncated)
    );
    assert_eq!(decode_save(&bytes[..4]), Err(SaveError::Truncated));

    // Trailing garbage.
    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(decode_save(&extra), Err(SaveError::Truncated));
}

#[test]
fn atomic_write_and_list_ignores_tmp() {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 5,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    let state = new_game(&def, &maps, setup, "test").expect("new_game");

    let dir = std::env::temp_dir().join("openbf_gc_save_test_dir");
    let _ = std::fs::remove_dir_all(&dir);
    let save_path = dir.join("campaign_01.gcs");
    write_save(&save_path, &state).expect("write_save");
    // Drop a leftover .tmp file beside it.
    std::fs::write(dir.join("campaign_01.gcs.tmp"), b"partial").unwrap();

    let listed = list_saves(&dir).expect("list_saves");
    assert_eq!(listed, vec![save_path.clone()]);

    let loaded = read_save(&save_path).expect("read_save");
    assert_eq!(loaded, state);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn full_18_body_baked_galaxy_save_under_16kb() {
    let path = baked_galaxy_path();
    if !path.exists() {
        return;
    }
    let def = load_galaxy_def(&path).expect("baked galaxy.ron");
    let maps = all_maps(&def);
    for scen_id in def.scenarios.keys() {
        let setup = GcSetup {
            kind: GcSetupKind::Scenario(scen_id.clone()),
            victory: VictoryRule::TotalConquest,
            difficulty: GcDifficulty::Normal,
            seed: 99,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        };
        let state = new_game(&def, &maps, setup, "test").expect("new_game");
        let bytes = encode_save(&state).expect("encode");
        assert!(
            bytes.len() < 16 * 1024,
            "scenario {scen_id} save is {} bytes (budget < 16384)",
            bytes.len()
        );
        let decoded = decode_save(&bytes).expect("decode");
        assert_eq!(decoded, state);
    }
}

fn small_state() -> crate::GcState {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 3,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    new_game(&def, &maps, setup, "test").expect("new_game")
}

#[test]
fn save_refuses_out_of_range_sides() {
    let mut bad_active = small_state();
    bad_active.active_side = 2;
    let bytes = encode_save(&bad_active).expect("encode");
    assert!(matches!(decode_save(&bytes), Err(SaveError::Invalid(_))));

    let mut bad_owner = small_state();
    let site = bad_owner.sites.keys().next().unwrap().clone();
    bad_owner.sites.get_mut(&site).unwrap().owner = crate::SiteOwner::Side(7);
    let bytes = encode_save(&bad_owner).expect("encode");
    assert!(matches!(decode_save(&bytes), Err(SaveError::Invalid(_))));

    let mut bad_winner = small_state();
    bad_winner.winner = Some(255);
    let bytes = encode_save(&bad_winner).expect("encode");
    assert!(matches!(decode_save(&bytes), Err(SaveError::Invalid(_))));
}

#[test]
fn save_refuses_galaxy_digest_mismatch() {
    // Header names another galaxy.
    let mut wrong_header = small_state();
    wrong_header.header.galaxy_digest = "0".repeat(64);
    let bytes = encode_save(&wrong_header).expect("encode");
    assert!(matches!(
        decode_save(&bytes),
        Err(SaveError::GalaxyDigestMismatch { .. })
    ));

    // Galaxy edited after the digest was taken.
    let mut edited = small_state();
    edited.galaxy.economy.start_credits += 1;
    let bytes = encode_save(&edited).expect("encode");
    assert!(matches!(
        decode_save(&bytes),
        Err(SaveError::GalaxyDigestMismatch { .. })
    ));
}

#[test]
fn apply_mutable_refuses_out_of_range_sides_and_leaves_state_alone() {
    let mut state = small_state();
    let before = state.clone();

    let mut m = state.to_mutable();
    m.active_side = 2;
    assert!(state.apply_mutable(m).is_err());
    assert_eq!(state, before);

    let mut m = state.to_mutable();
    let site = m.sites.keys().next().unwrap().clone();
    m.sites.get_mut(&site).unwrap().owner = crate::SiteOwner::Side(2);
    assert!(state.apply_mutable(m).is_err());
    assert_eq!(state, before);

    // A sound snapshot still applies.
    let mut m = state.to_mutable();
    m.turn += 1;
    state.apply_mutable(m).expect("valid snapshot");
    assert_eq!(state.turn, before.turn + 1);
}
