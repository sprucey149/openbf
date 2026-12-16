use super::*;

#[test]
fn space_flag_announcements_resolve_to_audible_takes() {
    let root = crate::assets::baked_root();
    let map = root.join("bf2_spa8");
    if !map.join("sounds/sounds.ron").is_file() {
        assert!(
            std::env::var_os("OPENBF_REQUIRE_SPACE_ASSETS").is_none(),
            "missing SPA8 sound bank"
        );
        return;
    }
    let mut lib = SoundLib::load(&map).expect("space sound bank");
    for listener in ["imp", "all"] {
        for subject in ["imp", "all"] {
            for name in [
                format!("{listener}_1Flag_take_{subject}"),
                format!("{listener}_1Flag_drop_{subject}"),
                format!("{listener}_{subject}Flag_score"),
            ] {
                let take = lib
                    .prepare_voice(&name)
                    .unwrap_or_else(|| panic!("missing {name}"));
                assert!(
                    take.path.is_file() && take.secs > 0.0 && take.gain > 0.0,
                    "{name}"
                );
            }
        }
    }
}

/// Every line 2-flag CTF can ask on a Clone Wars ground map
/// (`crate::announce::two_flag_line`, `objectivectf.luac`'s
/// `gSoundEventsCTF_src`) is in the map's bank.
#[test]
fn two_flag_announcements_resolve_to_audible_takes() {
    let root = crate::assets::baked_root();
    let map = root.join("bf2_kas2");
    if !map.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: bf2_kas2 sounds are not baked");
        return;
    }
    let mut lib = SoundLib::load(&map).expect("kas2 sound bank");
    for faction in ["rep", "cis"] {
        for event in ["taken", "dropped", "captured"] {
            for own in [false, true] {
                let name = crate::announce::two_flag_line(faction, event, own)
                    .unwrap_or_else(|| panic!("no {faction} {event} line"));
                let take = lib
                    .prepare_voice(name)
                    .unwrap_or_else(|| panic!("missing {name}"));
                assert!(
                    take.path.is_file() && take.secs > 0.0 && take.gain > 0.0,
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn both_games_resolve_the_cutters_loop_to_an_audible_take() {
    let root = crate::assets::baked_root();
    for map in ["bf1_bes1", "bf2_cor1"] {
        if !root.join(map).join("sounds/sounds.ron").is_file() {
            eprintln!("SKIP: {map} sounds are not baked");
            continue;
        }
        let mut lib = SoundLib::load(&root.join(map)).expect("baked map sound bank");
        let take = lib
            .prepare_voice("com_weap_inf_fusioncutter_fire")
            .expect(map);
        assert!(take.path.is_file(), "{map}: {}", take.path.display());
        assert!(take.secs > 0.0 && take.gain > 0.0, "{map}");
    }
}

#[test]
fn both_games_resolve_the_empty_clicks_to_an_audible_take() {
    let root = crate::assets::baked_root();
    for map in ["bf1_nab1", "bf2_kam1"] {
        if !root.join(map).join("sounds/sounds.ron").is_file() {
            eprintln!("SKIP: {map} sounds are not baked");
            continue;
        }
        let mut lib = SoundLib::load(&root.join(map)).expect("baked map sound bank");
        for name in ["com_weap_inf_ammo_empty", "com_weap_inf_weapon_empty"] {
            let take = lib.prepare_voice(name).expect(name);
            assert!(take.path.is_file(), "{map}: {}", take.path.display());
            assert!(take.secs > 0.0 && take.gain > 0.0, "{map} {name}");
        }
    }
}

fn installed_kth_bank(map: &Path) -> SoundLib {
    let mut lib = SoundLib::load(map).expect("baked KTH bank");
    let core_dir = PathBuf::from(std::env::var_os("OPENBF_KTH_TEST_CORE_SOUNDS").unwrap());
    let core = Bank::load(&core_dir).expect("baked stock CORE sound bank");
    lib.map.resolve_core_templates(&core);
    lib
}

fn installed_kth_ambience(weather: &str) -> (SoundLib, crate::ambience::Ambience) {
    let root = PathBuf::from(std::env::var_os("OPENBF_KTH_TEST_DATA").unwrap());
    let map = root.join(format!("mod_cache/mod_kth/assets/mod_kth__kth_{weather}"));
    let lib = installed_kth_bank(&map);
    let manifest: manifest::Manifest =
        ron::from_str(&std::fs::read_to_string(map.join("manifest.ron")).unwrap()).unwrap();
    let emitters = manifest
        .layers
        .iter()
        .flat_map(|layer| &layer.regions)
        .filter_map(crate::ambience::region_emitter)
        .collect();
    (lib, crate::ambience::Ambience { emitters })
}

#[test]
#[ignore = "requires the prepared KTH cache in OPENBF_KTH_TEST_DATA"]
fn kothlis_pc_ambience_uses_region_distance_and_ambience_bus() {
    let (mut lib, amb) = installed_kth_ambience("dawn");
    let region = |name| amb.emitters.iter().position(|e| e.sound == name).unwrap();
    for (name, expected_gain) in [("kth_amb_dawn", 0.378), ("kth_disco_dawn", 0.2646)] {
        let i = region(name);
        let e = &amb.emitters[i];
        let AmbientTake::Stream(take) = lib.ambient_take(e).unwrap() else {
            panic!("{name}")
        };
        assert_eq!((take.format, take.channels), (5, 2));
        let inside = lib.ambient_heard(&amb, e.pos);
        assert!((inside.iter().find(|h| h.index == i).unwrap().gain - expected_gain).abs() < 1e-5);
        let halfway = (e.min.unwrap() + e.max.unwrap()) * 0.5;
        let middle = lib.ambient_heard(&amb, e.pos + Vec3::X * halfway);
        if e.min != e.max {
            assert!(
                (middle.iter().find(|h| h.index == i).unwrap().gain - expected_gain * 0.5).abs()
                    < 1e-5
            );
        }
        let outside = lib.ambient_heard(&amb, e.pos + Vec3::X * (e.max.unwrap() + 1.0));
        assert_eq!(outside.iter().find(|h| h.index == i).unwrap().gain, 0.0);
        let mut reader = audio::TakeReader::open(take).unwrap();
        assert!(reader
            .next_block()
            .unwrap()
            .iter()
            .any(|p| p[0].abs() > 1e-4));
    }
    // Camera position in the packaged Dawn Hunt playtest, looking into the venue.
    let at_disco = Vec3::new(-117.47, 9.73, 87.99);
    let heard = lib.ambient_heard(&amb, at_disco);
    assert!(
        heard
            .iter()
            .find(|h| h.index == region("kth_disco_dawn"))
            .unwrap()
            .gain
            > 0.16
    );
}

#[test]
#[ignore = "requires the installed KTH cache and an audio device"]
fn kothlis_live_mixer_starts_the_club_track_inside_its_region() {
    let (mut lib, amb) = installed_kth_ambience("night");
    let mut audio = audio::Audio::new().expect("live audio device");
    lib.set_user_volumes(0.001, 1.0);

    let listener = |pos| Listener::new(pos, 0.0);
    let outside = listener(Vec3::new(-74.99, 0.69, 184.27));
    let inside = listener(Vec3::new(-110.0, 9.0, 87.0));
    let allow_start = || std::thread::sleep(std::time::Duration::from_millis(150));
    lib.ambient_voices(&mut audio, &amb, &outside);
    allow_start();
    assert_eq!(lib.ambient_playing(), 1, "surf plays at the spawn camera");
    lib.ambient_voices(&mut audio, &amb, &inside);
    allow_start();
    assert_eq!(lib.ambient_playing(), 2, "venue music joins the surf");
    lib.ambient_voices(&mut audio, &amb, &outside);
    assert_eq!(lib.ambient_playing(), 1, "venue music stops outside");
}

#[test]
#[ignore = "requires the actual addon cache and stock CORE sound bank"]
fn kothlis_fountain_inherits_stock_distance_and_mixer_bus() {
    let root = PathBuf::from(std::env::var_os("OPENBF_KTH_TEST_DATA").unwrap());
    let map = root.join("mod_cache/mod_kth/assets/mod_kth__kth_dusk");
    let mut lib = installed_kth_bank(&map);
    let (prop, _) = lib
        .find_named("fountain")
        .expect("installed fountain property");
    assert_eq!(
        (prop.min_distance, prop.max_distance, prop.rolloff),
        (2.0, 50.0, 2.0)
    );
    assert!(!prop.flat);
    assert!(prop.looping);
    assert_eq!(prop.bus, fnv1a_lowercase("ambience"));
    assert_eq!(prop.gain, 0.7, "addon override");

    let scene = crate::assets::load_scene(&map).unwrap();
    let db = crate::ambience::class_db(&map, &map.join("classes"), "bf2");
    let emitters: Vec<_> = scene
        .manifest
        .layers
        .iter()
        .flat_map(|layer| &layer.instances)
        .filter_map(|instance| crate::ambience::instance_emitter(instance, &db, true))
        .filter(|e| e.hash == prop.name_hash)
        .collect();
    let amb = crate::ambience::Ambience { emitters };
    assert_eq!(amb.emitters.len(), 6);
    let camera = Vec3::new(-74.99, 0.69, 184.27);
    let heard = lib.ambient_heard(&amb, camera);
    assert!(heard.iter().all(|h| h.gain == 0.0));
    let near = lib.ambient_heard(&amb, amb.emitters[0].pos);
    assert!((near[0].gain - 0.2646).abs() < 1e-5);
    let take = lib
        .ambient_take(&amb.emitters[0])
        .expect("authored fountain sample");
    assert!(matches!(take, AmbientTake::File(path) if path.is_file()));
}

#[test]
fn attenuation_and_pan_shapes() {
    // The rifle fire's CORE template on BF1: 5 - 400 m, rolloff 6.
    let mut p = SoundProp {
        name_hash: 1,
        kind: 0,
        gain: 0.7,
        pitch: 1.0,
        min_distance: 5.0,
        max_distance: 400.0,
        rolloff: 6.0,
        priority: 0.85,
        looping: false,
        samples: vec![],
        layers: vec![],
        stream: None,
        segments: vec![],
        mute_distance: None,
        roll_in_distance: None,
        flat: false,
        layer_delays: vec![],
        pitch_dev: None,
        gain_dev: None,
        play_interval: None,
        play_probability: None,
        level: 0,
        bus: 0,
        take_locks: vec![],
    };
    assert_eq!(attenuation(2.0, &p), 1.0);
    assert_eq!(attenuation(5.0, &p), 1.0);
    // (395 - 45) / (45 * 60 + 395) and (395 - 148) / (148 * 60 + 395).
    assert!((attenuation(50.0, &p) - 350.0 / 3095.0).abs() < 1e-6);
    assert!((attenuation(153.0, &p) - 247.0 / 9275.0).abs() < 1e-6);
    assert_eq!(attenuation(400.0, &p), 0.0);
    assert_eq!(attenuation(900.0, &p), 0.0);
    // Falling all the way: a higher rolloff is quieter at every range.
    let mut last = 1.0;
    for d in 6..400 {
        let a = attenuation(d as f32, &p);
        assert!(a < last && a > 0.0, "{d} m: {a}");
        last = a;
    }
    // The mute distance cuts the tail off; the roll-in quietens the near
    // side ((50 - 25 inside) -> 25 / (25 * 60 + 50)); a 2-D sound is flat.
    p.mute_distance = Some(200.0);
    assert!(attenuation(199.0, &p) > 0.0);
    assert_eq!(attenuation(200.0, &p), 0.0);
    (p.min_distance, p.roll_in_distance) = (50.0, Some(50.0));
    assert!((attenuation(25.0, &p) - 25.0 / 1550.0).abs() < 1e-6);
    assert_eq!(attenuation(50.0, &p), 1.0);
    p.flat = true;
    assert_eq!(attenuation(900.0, &p), 1.0);
    let l = Listener {
        pos: Vec3::ZERO,
        yaw: 0.0,
        more: [None; 3],
        vels: None,
    };
    assert_eq!(
        side(&l, Vec3::new(10.0, 0.0, 0.0)),
        1.0,
        "right of a -Z-facing listener"
    );
    assert_eq!(side(&l, Vec3::new(-10.0, 0.0, 0.0)), -1.0);
    assert!(side(&l, Vec3::new(0.0, 0.0, -10.0)).abs() < 1e-6);
    assert!((side(&l, Vec3::new(10.0, 0.0, -10.0)) - 0.5f32.sqrt()).abs() < 1e-6);
}

fn close(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
}

/// Card MIXH: the PS2's per-ear split of a 3-D voice (L + R = the
/// amplitude, centred = half in each ear; analysis/re-mix-headroom.md
/// 1.1 claim 4), and kira's own pan law carrying the pair exactly.
#[test]
fn a_3d_voice_splits_linearly_between_the_ears() {
    // kira 0.10.8 `Frame::panned` on a mono frame of 1 at that volume.
    let kira = |(db, pan): (f32, f32)| {
        let a = 10f32.powf(db / 20.0);
        let m = (pan + 1.0) * 0.5;
        let r2 = std::f32::consts::SQRT_2;
        (a * (1.0 - m).sqrt() * r2, a * m.sqrt() * r2)
    };
    for (s, want) in [
        (0.0, (0.4, 0.4)),
        (1.0, (0.0, 0.8)),
        (-1.0, (0.8, 0.0)),
        (0.5, (0.2, 0.6)),
        (-0.25, (0.5, 0.3)),
    ] {
        let got = ears_3d(0.8, s);
        assert!(close(got, want), "side {s}: {got:?}");
        let heard = kira(mixer_pair(got));
        assert!(close(heard, want), "side {s} through kira: {heard:?}");
    }
    // A 2-D pair is the take at its gain, centred.
    let (db, pan) = mixer_pair((0.5, 0.5));
    assert!((db - level_db(0.5)).abs() < 1e-4 && pan.abs() < 1e-6);
    assert!(close(kira((db, pan)), (0.5, 0.5)));
    // Silence stays silent.
    assert!(kira(mixer_pair((0.0, 0.0))).0 < 1e-2);
}

/// Card MIXH: what a start hands each ear - the gain x the level x its
/// BAKED bus's gain for the map's game, split for a 3-D property, full
/// both ears for a 2-D one. The reference is the PS2's own: BF1 Naboo's
/// blaster, gain 0.7012 at level 0.8603 in front of the listener, read
/// 0x134d in both ears' SPU2 registers (`lead_tmp/mixh/ps2/shot1.p2s`;
/// register = (int)(v x 32767) >> 1, 1.1 claim 1).
#[test]
fn a_start_hands_each_ear_the_ps2s_level() {
    let l = Listener {
        pos: Vec3::ZERO,
        yaw: 0.0,
        more: [None; 3],
        vels: None,
    };
    let bus = fnv1a_lowercase;
    let shot = SoundProp {
        gain: 0.7012 * 0.8603,
        bus: bus("soundfx"),
        ..prop("shot", 1)
    };
    let props = vec![
        shot.clone(),
        SoundProp {
            bus: bus("voiceover"),
            ..prop("line", 2)
        },
        SoundProp {
            bus: bus("voiceover"),
            flat: true,
            ..prop("line_2d", 3)
        },
        SoundProp {
            bus: bus("battlechatter"),
            ..prop("chatter", 4)
        },
        prop("no_bus", 5),
    ];
    let mut sl = lib();
    sl.map.by_level = by_level(&props);
    sl.map.props = merge_props(props);
    let start = |sl: &mut SoundLib, name: &str, pos: Vec3| {
        let mut out = Vec::new();
        sl.start(fnv1a_lowercase(name), pos, l.pos, &mut out);
        out.pop().expect(name).ears(&l)
    };
    let ahead = Vec3::new(0.0, 0.0, -6.0);
    let right = Vec3::new(6.0, 0.0, 0.0);
    let reg = |v: f32| ((v * 32767.0) as i32 & 0xffff) >> 1;
    // BF1: soundfx 1.0, voiceover 0.64.
    let (le, ri) = start(&mut sl, "shot", ahead);
    assert_eq!((reg(le), reg(ri)), (0x134d, 0x134d), "{le} {ri}");
    assert!(close((le, ri), (0.3016, 0.3016)));
    assert!(close(start(&mut sl, "shot", right), (0.0, 0.6032)));
    assert!(close(start(&mut sl, "line", ahead), (0.32, 0.32)));
    assert!(close(start(&mut sl, "line_2d", right), (0.64, 0.64)));
    assert!(close(start(&mut sl, "no_bus", ahead), (0.5, 0.5)));
    // BF2: soundfx 0.63, battlechatter 0.9, voiceover 0.63.
    sl.buses = bus_table("bf2");
    let half = 0.7012 * 0.8603 * 0.63 * 0.5;
    assert!(close(start(&mut sl, "shot", ahead), (half, half)));
    assert!(close(start(&mut sl, "chatter", right), (0.0, 0.9)));
    assert!(close(start(&mut sl, "line_2d", ahead), (0.63, 0.63)));
    // A looping 3-D voice (an engine layer) the same way.
    let voice = |pos| crate::engine_sound::Voice {
        vehicle: 0,
        soldier: false,
        layer: 0,
        record: 0,
        sound: fnv1a_lowercase("shot"),
        pos,
        gain_factor: 1.0,
        pitch_factor: 1.0,
        speed: 0.0,
    };
    let engine = |sl: &SoundLib, pos| sl.engine_level(&voice(pos), &l).expect("in range").0;
    assert!(close(engine(&sl, ahead), (half, half)));
    assert!(close(engine(&sl, -right), (2.0 * half, 0.0)));
}

/// A menu click (bus `shellfx`) plays on the menu bus, which the pause menu
/// leaves running; a battle sound plays on the game bus it pauses.
#[test]
fn a_shellfx_start_plays_on_the_menu_bus() {
    let props = vec![
        SoundProp {
            bus: fnv1a_lowercase("shellfx"),
            ..prop("click", 1)
        },
        SoundProp {
            bus: fnv1a_lowercase("soundfx"),
            ..prop("shot", 2)
        },
    ];
    let mut sl = lib();
    sl.map.by_level = by_level(&props);
    sl.map.props = merge_props(props);
    let menu = |sl: &mut SoundLib, name: &str| {
        let mut out = Vec::new();
        sl.start(fnv1a_lowercase(name), Vec3::ZERO, Vec3::ZERO, &mut out);
        out.pop().expect(name).menu
    };
    assert!(menu(&mut sl, "click"));
    assert!(!menu(&mut sl, "shot"));
}

fn prop(name: &str, sample: u32) -> SoundProp {
    SoundProp {
        name_hash: fnv1a_lowercase(name),
        kind: 0,
        gain: 1.0,
        pitch: 1.0,
        min_distance: 30.0,
        max_distance: 450.0,
        rolloff: 1.0,
        priority: 0.5,
        looping: false,
        samples: if sample == 0 {
            vec![]
        } else {
            vec![(sample, 1.0)]
        },
        layers: vec![],
        stream: None,
        segments: vec![],
        mute_distance: None,
        roll_in_distance: None,
        flat: false,
        layer_delays: vec![],
        pitch_dev: None,
        gain_dev: None,
        play_interval: None,
        play_probability: None,
        level: 0,
        bus: 0,
        take_locks: vec![],
    }
}

fn layered(name: &str, layers: &[(&str, f32, f32)]) -> SoundProp {
    SoundProp {
        layers: layers.iter().map(|l| fnv1a_lowercase(l.0)).collect(),
        layer_delays: layers.iter().map(|l| (l.1, l.2)).collect(),
        ..prop(name, 0)
    }
}

/// The disc's records the card names (BF1 NAB.LVL; `bake::sounds`'
/// `layered_records_keep_what_the_ps2_parser_keeps` pins them there).
fn lib() -> SoundLib {
    let props = vec![
        prop("exp_high", 1),
        prop("exp_low", 2),
        layered(
            "com_weap_inf_ordnance_exp",
            &[
                ("exp_high", 0.0, 0.0),
                ("exp_high", 0.1, 0.0),
                ("exp_high", 0.2, 0.0),
                ("exp_low", 0.0, 0.0),
            ],
        ),
        prop("near", 3),
        prop("distant", 4),
        // The far layer's own gate on the disc.
        SoundProp {
            play_interval: Some((0.5, 0.0)),
            ..prop("far", 5)
        },
        layered(
            "com_weap_obj_med_exp",
            &[
                ("near", 0.0, 0.0),
                ("near", 0.3, 0.1),
                ("distant", 0.3, 0.1),
                ("far", 0.5, 0.1),
            ],
        ),
        SoundProp {
            pitch_dev: Some(0.15),
            gain: 0.5,
            gain_dev: Some(0.2),
            ..prop("com_weap_thermaldetonator_exp", 6)
        },
        SoundProp {
            play_probability: Some(0.25),
            ..prop("rare", 7)
        },
        // Card UCALL's unit lines: a property gate, a roll that always
        // refuses, a take with its own lock.
        SoundProp {
            play_interval: Some((20.0, 0.0)),
            ..prop("call_gated", 8)
        },
        SoundProp {
            play_interval: Some((10.0, 0.0)),
            play_probability: Some(0.0),
            ..prop("call_never", 9)
        },
        SoundProp {
            take_locks: vec![(25.0, 0.0)],
            ..prop("call_locked", 10)
        },
        // Card UVO2: three takes, each locked 10 s once drawn.
        SoundProp {
            samples: vec![(7, 1.0), (8, 1.0), (9, 1.0)],
            take_locks: vec![(10.0, 0.0); 3],
            ..prop("vo_three", 0)
        },
        // Card UTALK's low-health voice: no interval, one take locked 1 s.
        SoundProp {
            take_locks: vec![(1.0, 0.0)],
            stream: Some(1),
            ..prop("low_voice", 10)
        },
    ];
    let samples = (1..=10).map(|i| (i, format!("b/{i}.wav"))).collect();
    SoundLib {
        timers: Vec::new(),
        now: 0.0,
        menu_now: 0.0,
        next_ok: HashMap::new(),
        take_ok: HashMap::new(),
        map: Bank {
            dir: PathBuf::from("sounds"),
            by_level: by_level(&props),
            props: merge_props(props),
            sample_paths: samples,
            engines: HashMap::new(),
            music: HashMap::new(),
            triggers: Vec::new(),
        },
        levels: Vec::new(),
        foreign: Vec::new(),
        donor_records: Default::default(),
        core: None,
        global_dir: PathBuf::new(),
        global_files: HashMap::new(),
        map_streams_dir: PathBuf::new(),
        map_stream_files: HashMap::new(),
        indexed: HashMap::new(),
        music_takes: HashMap::new(),
        cache: HashMap::new(),
        loops: HashMap::new(),
        refused_loops: Default::default(),
        loop_draws: HashMap::new(),
        walker_gains: HashMap::new(),
        turret_whirs: HashMap::new(),
        ambient: HashMap::new(),
        cries: HashMap::new(),
        boosts: HashMap::new(),
        weapon_handles: HashMap::new(),
        station_voices: HashMap::new(),
        hero_voices: HashMap::new(),
        hero_blades: Vec::new(),
        seed: 0x1234_5678,
        played: 0,
        handed: None,
        rate_mul: 1.0,
        buses: bus_table("bf1"),
        effects_volume: 1.0,
        dialogue_volume: 1.0,
    }
}

const DT: f32 = 1.0 / 60.0;

/// Start `name` and run the clock for `secs`: (seconds after the start,
/// what started), the times on the tick grid.
fn play(sl: &mut SoundLib, name: &str, secs: f32) -> Vec<(f32, Start)> {
    let mut starts = Vec::new();
    let mut out = Vec::new();
    sl.start(fnv1a_lowercase(name), Vec3::ZERO, Vec3::ZERO, &mut starts);
    out.extend(starts.drain(..).map(|s| (0.0, s)));
    for k in 0..(secs / DT).round() as u32 {
        sl.tick(DT, Vec3::ZERO, &mut starts);
        out.extend(starts.drain(..).map(|s| (k as f32 * DT, s)));
    }
    out
}

/// Card WSND: a layer of delay 0 starts with the record, any other at its
/// delay (the PS2's grenade explosion: the second layer +0.100 s in 11 of
/// 11, re-weapon-sounds.md §2.5).
#[test]
fn a_layered_sound_starts_each_layer_at_its_delay() {
    let mut sl = lib();
    let got = play(&mut sl, "com_weap_inf_ordnance_exp", 1.0);
    let at: Vec<(u32, &Path)> = got
        .iter()
        .map(|(t, s)| ((t * 60.0).round() as u32, s.path.as_path()))
        .collect();
    assert_eq!(
        at,
        [
            (0, Path::new("sounds/b/1.wav")),
            (0, Path::new("sounds/b/2.wav")),
            (6, Path::new("sounds/b/1.wav")),
            (12, Path::new("sounds/b/1.wav"))
        ]
    );
    assert_eq!(sl.waiting(), 0);
}

/// A delay's deviation: delay + deviation x U(-1, 1), drawn per start
/// (PS2 logs: 0.234 - 0.400 s for 0.3 +- 0.1, 0.467 - 0.600 for 0.5 +-
/// 0.1).
#[test]
fn delayed_layers_fall_inside_their_deviation_and_cover_it() {
    let mut sl = lib();
    // near (delay 0.3), distant, far: the seen range of each.
    let mut seen = [(f32::MAX, f32::MIN); 3];
    for _ in 0..1000 {
        let got = play(&mut sl, "com_weap_obj_med_exp", 1.0);
        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!((got[0].0, got[0].1.hash), (0.0, fnv1a_lowercase("near")));
        for (t, s) in &got[1..] {
            let i = ["near", "distant", "far"]
                .iter()
                .position(|n| fnv1a_lowercase(n) == s.hash)
                .unwrap();
            seen[i] = (seen[i].0.min(*t), seen[i].1.max(*t));
        }
    }
    // On the tick grid: the first update at or after the drawn time.
    for (i, (lo, hi)) in [(0.2, 0.4), (0.2, 0.4), (0.4, 0.6)].into_iter().enumerate() {
        let (a, b) = seen[i];
        assert!(a >= lo - 1e-4 && b <= hi + DT + 1e-4, "{i}: {a}..{b}");
        assert!(a < lo + 0.03 && b > hi - 0.03, "{i}: {a}..{b} covers");
    }
}

/// Every start draws its own pitch and gain: +- `PitchDev` / `GainDev`
/// (the explosions' `PitchDev` 0.15).
#[test]
fn each_start_draws_its_pitch_and_gain() {
    let mut sl = lib();
    let (mut p, mut g) = ((f32::MAX, f32::MIN), (f32::MAX, f32::MIN));
    for _ in 0..1000 {
        let got = play(&mut sl, "com_weap_thermaldetonator_exp", 0.0);
        let s = &got[0].1;
        p = (p.0.min(s.pitch), p.1.max(s.pitch));
        g = (g.0.min(s.gain), g.1.max(s.gain));
    }
    assert!(
        p.0 >= 0.85 && p.0 < 0.86 && p.1 <= 1.15 && p.1 > 1.14,
        "{p:?}"
    );
    assert!(
        g.0 >= 0.3 && g.0 < 0.31 && g.1 <= 0.7 && g.1 > 0.69,
        "{g:?}"
    );
}

/// An aura loop's start draws as a one-shot's does, so the loops one cast
/// puts on many allies on one tick do not share a pitch.
#[test]
fn a_loop_start_draws_its_pitch_and_gain() {
    let mut sl = lib();
    let sound = fnv1a_lowercase("com_weap_thermaldetonator_exp");
    let (p, _) = sl.find(sound).unwrap();
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    let mut pitches = std::collections::HashSet::new();
    for _ in 0..1000 {
        let (gain, pitch) = sl.start_draw(sound);
        let (gain, pitch) = (gain * p.gain, pitch * p.pitch);
        lo = (lo.0.min(gain), lo.1.min(pitch));
        hi = (hi.0.max(gain), hi.1.max(pitch));
        pitches.insert(pitch.to_bits());
    }
    assert!(
        lo.1 >= 0.85 && lo.1 < 0.86 && hi.1 <= 1.15 && hi.1 > 1.14,
        "{lo:?} {hi:?}"
    );
    assert!(
        lo.0 >= 0.3 && lo.0 < 0.31 && hi.0 <= 0.7 && hi.0 > 0.69,
        "{lo:?} {hi:?}"
    );
    assert!(pitches.len() > 900);
}

/// `PlayInterval` refuses a start inside the interval; `PlayProbability`
/// takes its share of the others.
#[test]
fn a_unit_line_is_gated_by_its_take_then_its_property() {
    let mut sl = lib();
    let near = Vec3::new(0.0, 0.0, 40.0);
    let ask = |sl: &mut SoundLib, n: &str, ears: Vec3| sl.ask_line(n, Vec3::ZERO, ears);
    let wait = |sl: &mut SoundLib, secs: f32| sl.tick(secs, Vec3::ZERO, &mut Vec::new());
    // The property's interval: a second ask inside it is silent.
    let line = ask(&mut sl, "call_gated", near).expect("the first ask");
    assert_eq!(
        (line.take, line.at, line.mode_3d),
        (Some(0), Some(Vec3::ZERO), true)
    );
    assert_eq!(ask(&mut sl, "call_gated", near), Err(Refused::Interval));
    wait(&mut sl, 19.0);
    assert_eq!(ask(&mut sl, "call_gated", near), Err(Refused::Interval));
    wait(&mut sl, 1.5);
    assert!(
        ask(&mut sl, "call_gated", near).is_ok(),
        "the interval is over"
    );
    // A refused roll still spends the interval.
    assert_eq!(ask(&mut sl, "call_never", near), Err(Refused::Probability));
    assert_eq!(ask(&mut sl, "call_never", near), Err(Refused::Interval));
    // A take inside its own lock silences the request.
    assert!(ask(&mut sl, "call_locked", near).is_ok());
    assert_eq!(ask(&mut sl, "call_locked", near), Err(Refused::TakeLocked));
    wait(&mut sl, 25.5);
    assert!(
        ask(&mut sl, "call_locked", near).is_ok(),
        "the lock is over"
    );
    // A speaker past the mute distance is not queued - and has spent
    // the gate (the PS2 rolls it before the level).
    wait(&mut sl, 21.0);
    let far = Vec3::new(0.0, 0.0, 460.0);
    assert_eq!(ask(&mut sl, "call_gated", far), Err(Refused::Far));
    assert_eq!(ask(&mut sl, "call_gated", near), Err(Refused::Interval));
    // A line at full level stays under a commander line's key.
    wait(&mut sl, 21.0);
    let l = ask(&mut sl, "call_gated", Vec3::ZERO).expect("at the ears");
    assert!(
        l.key > 0.9 && l.key < core::announcer::COMMANDER_KEY,
        "{}",
        l.key
    );
    assert_eq!(ask(&mut sl, "no_such_line", near), Err(Refused::Unknown));
}

/// Card UVO2, BF2's take rule (B2 `FUN_0055bf60` 693234-693238): a
/// drawn take inside its lock gives way to the next open one, so three
/// asks in a row say the three takes and only the fourth is silent
/// (BF1's one draw: `a_unit_line_is_gated_by_its_take_then_its_property`).
#[test]
fn a_bf2_line_steps_past_a_locked_take() {
    let mut sl = lib();
    let ask =
        |sl: &mut SoundLib, step: bool| sl.ask_line_with("vo_three", Vec3::ZERO, Vec3::ZERO, step);
    let takes: Vec<_> = (0..3)
        .map(|_| ask(&mut sl, true).expect("an open take").take)
        .collect();
    let mut seen = takes.clone();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 3, "{takes:?}");
    assert_eq!(ask(&mut sl, true), Err(Refused::TakeLocked));
}

/// Card UTALK (re-unit-chatter.md 2.8), finding 12: a living unit whose
/// class's `LowHealthThreshold` is 1.1 asks its `LowHealthSound` on its own
/// handle at full health, never on a voice slot; dead, it asks nothing. A
/// class with the default threshold (0.3) is silent above 30 % health and
/// asks under it.
#[test]
fn a_low_health_voice_is_the_units_own_handles_not_a_slots() {
    use crate::announce::Commander;
    use core::sim::Call;
    let mut w = crate::walk::WalkSim::new(1, Vec3::ZERO, None);
    let set = |w: &mut crate::walk::WalkSim, threshold: f32| {
        for t in &mut w.teams {
            for c in &mut t.classes {
                c.cries.low_health = Some("low_voice".into());
                c.cries.low_threshold = threshold;
            }
        }
    };
    set(&mut w, 1.1);
    let me = w.player.index;
    let asked = |w: &crate::walk::WalkSim| {
        crate::event_sounds::hero_sample_asks(w)
            .iter()
            .any(|(h, n, _)| h.index == me && n == "low_voice")
    };
    let mut v = Commander::new(
        core::announcer::BattleLines::default(),
        ["rep", "cis"],
        0,
        Vec::new(),
        Vec::new(),
    );
    v.calls(
        &w.sim,
        w.rosters(),
        &[(w.local_slot, w.player)],
        &w.vehicle_sounds,
    );
    assert!(v.calls_asked.iter().all(|a| a.call != Call::LowHealth));
    assert!(asked(&w), "asked at full health, on its own handle");
    w.sim.units[me as usize].alive = false;
    assert!(!asked(&w), "dead: no ask, its handle is dropped");
    let mut w = crate::walk::WalkSim::new(1, Vec3::ZERO, None);
    set(&mut w, crate::walk::LOW_HEALTH_THRESHOLD);
    assert!(!asked(&w), "full health");
    let h = &mut w.sim.units[me as usize].health;
    h.cur = 0.25 * h.max;
    assert!(asked(&w), "under 30 %");
}

/// Finding 12 on the baked banks: the Ewoks' breathing (a sample, chance
/// 0.25), the Jawas' chatter (a sample, chance 0.01) and the wampa's
/// chatter (a line on `all_unit_vo_slow`, chance 0.001) each start on the unit's own
/// handle, hold it while the take plays (no second start), start again once
/// it has ended, and leave it when the unit's ask ends (its death).
#[test]
fn natives_low_health_voices_play_on_their_own_handle() {
    const DT: f32 = 1.0 / 30.0;
    let root = crate::assets::baked_root();
    let unit = core::unit::UnitHandle { index: 3, gen: 1 };
    for (map, name, streamed) in [
        ("bf1_end1", "end_inf_ewok_breathing", false),
        ("bf2_tat3", "tat_inf_jawa_chatter", false),
        ("bf2_hot1", "wampa_chatter", true),
    ] {
        let dir = root.join(map);
        if !dir.join("sounds/sounds.ron").is_file() {
            eprintln!("SKIP: {map} sounds are not baked");
            continue;
        }
        let mut lib = SoundLib::load(&dir).expect(map);
        assert_eq!(lib.streamed(name), streamed, "{map} {name}");
        let asks = [(unit, name.to_owned(), Vec3::new(0.0, 0.0, 5.0))];
        // Chances 0.25, 0.01 and 0.001 a tick.
        let mut first = None;
        for _ in 0..30_000 {
            let s = lib.hero_samples(&asks, Vec3::ZERO);
            if let Some((_, s)) = s.into_iter().next() {
                first = Some(s);
                break;
            }
            lib.tick(DT, Vec3::ZERO, &mut Vec::new());
        }
        let s = first.unwrap_or_else(|| panic!("{map}: {name} never started"));
        assert!(
            s.path.is_file() && s.gain > 0.0,
            "{map}: {}",
            s.path.display()
        );
        let secs = lib.voice_secs(&s.path).unwrap() / s.pitch.fmax(0.05);
        println!(
            "low_health_take {}",
            serde_json::json!({"map": map, "name": name, "path": s.path, "secs": secs})
        );
        let playing = ((secs / DT) as usize).saturating_sub(1);
        for k in 0..playing {
            lib.tick(DT, Vec3::ZERO, &mut Vec::new());
            assert!(
                lib.hero_samples(&asks, Vec3::ZERO).is_empty(),
                "{map}: tick {k} of {playing}, the handle holds its take"
            );
        }
        let again = (0..30_000).any(|_| {
            lib.tick(DT, Vec3::ZERO, &mut Vec::new());
            !lib.hero_samples(&asks, Vec3::ZERO).is_empty()
        });
        assert!(again, "{map}: asked again once its take ended");
        assert!(lib.hero_samples(&[], Vec3::ZERO).is_empty());
        assert!(
            lib.hero_voices.is_empty(),
            "{map}: the dead unit's handle is dropped"
        );
    }
}

/// Finding 13: a Wookiee's call is a sample-bank sound. Past the bank's
/// gates it is a 3-D one-shot at the Wookiee (`Commander::shots`), never a
/// line on the battle's voice slot.
#[test]
fn a_wookiees_sample_bank_call_is_a_one_shot_not_a_slot_line() {
    use crate::announce::{CallAsk, Commander};
    const DT: f32 = 1.0 / 30.0;
    let dir = crate::assets::baked_root().join("bf1_kas1");
    if !dir.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: bf1_kas1 sounds are not baked");
        return;
    }
    let mut lib = SoundLib::load(&dir).expect("kas1 bank");
    let name = "all_inf_com_chatter_heard_wookie";
    assert!(lib.has(name) && !lib.streamed(name));
    let mut v = Commander::new(
        core::announcer::BattleLines::default(),
        ["all", "imp"],
        0,
        Vec::new(),
        Vec::new(),
    );
    v.use_battle_slots("bf1");
    let at = Vec3::new(0.0, 0.0, 12.0);
    let mut passed = false;
    for _ in 0..3000 {
        v.calls_asked.push(CallAsk {
            unit: 5,
            call: core::sim::Call::Heard,
            name: Some(name.into()),
            pos: at,
            own: false,
        });
        if v.gate_calls(&mut lib, Vec3::ZERO)
            .iter()
            .any(|(_, r)| r.is_ok())
        {
            passed = true;
            break;
        }
        lib.tick(DT, Vec3::ZERO, &mut Vec::new());
    }
    assert!(passed, "the call passed its gates");
    assert!(
        v.queue.pending().is_empty() && !v.voice_playing(),
        "no slot holds it"
    );
    let shot = v.shots.pop().expect("a one-shot to play");
    assert_eq!((shot.at, shot.mode_3d), (Some(at), true));
    let take = lib
        .prepare_take(
            name,
            usize::from(shot.take.unwrap()),
            at,
            &Listener::new(Vec3::ZERO, 0.0),
        )
        .expect("its take");
    assert!(take.path.is_file() && take.gain > 0.0 && take.secs > 0.0);
    println!(
        "wookiee_shot {}",
        serde_json::json!({"name": name, "path": take.path, "secs": take.secs})
    );
}

/// Finding 21: BF1 puts the unit chatter on `soundfx`, but it is speech on
/// `cw_vo`: the Dialogue slider sets its level, the Effects slider does
/// not, and neither moves its queue key.
#[test]
fn bf1_chatter_follows_the_dialogue_slider_and_its_key_ignores_both() {
    let dir = crate::assets::baked_root().join("bf1_nab1");
    if !dir.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: bf1_nab1 sounds are not baked");
        return;
    }
    let name = "cis_inf_com_chatter_acquired";
    let ear = Listener::new(Vec3::ZERO, 0.0);
    let at = Vec3::new(0.0, 0.0, 10.0);
    let mut keys = Vec::new();
    let mut gains = Vec::new();
    for (effects, dialogue) in [(1.0, 1.0), (0.0, 1.0), (1.0, 0.0)] {
        let mut lib = SoundLib::load(&dir).expect("nab1 bank");
        let (p, _) = lib.find_named(name).expect(name);
        assert_eq!(p.stream, Some(fnv1a_lowercase("cw_vo")));
        assert_eq!(p.bus, fnv1a_lowercase("soundfx"));
        lib.set_user_volumes(effects, dialogue);
        gains.push(lib.prepare_take(name, 0, at, &ear).expect("take 0").ears.0);
        let line = (0..3000)
            .find_map(|_| {
                let r = lib.ask_line(name, at, Vec3::ZERO).ok();
                lib.tick(1.0 / 30.0, Vec3::ZERO, &mut Vec::new());
                r
            })
            .expect("the line passes its gates");
        keys.push(line.key);
    }
    assert!(
        gains[0] > 0.0 && (gains[1] - gains[0]).abs() < 1e-6,
        "{gains:?}"
    );
    assert_eq!(gains[2], 0.0, "{gains:?}");
    assert!(keys.iter().all(|k| (k - keys[0]).abs() < 1e-6), "{keys:?}");
}

/// Finding 27: `rep_inf_com_space_chatter` lists 10 takes (weight 5 each)
/// that no PS2 stream holds. The PS2 draws the take when the line is asked
/// (B2 `FUN_005519c8` calls `FUN_0055bf60`, then the property's interval
/// gate) and looks the segment up only when its slot starts it (B2
/// `FUN_00551128` searches the slot's streams for the id and returns 0 when
/// none holds it; `FUN_00551d08` then starts nothing and drops the entry).
/// No re-draw: such a draw is a silent line, as here - the take is drawn,
/// the interval spent, and the slot has no take to start.
#[test]
fn a_drawn_take_with_no_audio_is_silent_as_on_the_ps2() {
    let dir = crate::assets::baked_root().join("bf2_kas2");
    if !dir.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: bf2_kas2 sounds are not baked");
        return;
    }
    let mut lib = SoundLib::load(&dir).expect("kas2 bank");
    let name = "rep_inf_com_space_chatter";
    let (p, _) = lib.find_named(name).expect(name);
    let missing: Vec<usize> = (0..p.segments.len())
        .filter(|&i| lib.take_path(name, i).is_none())
        .collect();
    assert_eq!(missing.len(), 10, "{missing:?}");
    assert!(missing.iter().all(|&i| p.segments[i].1 == 5.0));
    // Draw until a missing take comes up: the ask passes (its interval is
    // spent) and the line has no take to start.
    let mut silent = None;
    for _ in 0..400 {
        if let Ok(line) = lib.ask_line_with(name, Vec3::ZERO, Vec3::ZERO, true) {
            if missing.contains(&usize::from(line.take.unwrap())) {
                silent = Some(line);
                break;
            }
        }
        lib.tick(30.0, Vec3::ZERO, &mut Vec::new());
    }
    let line = silent.expect("a draw of a missing take");
    assert_eq!(
        lib.ask_line_with(name, Vec3::ZERO, Vec3::ZERO, true),
        Err(Refused::Interval)
    );
    assert_eq!(lib.line_secs(&line), None, "no take to start");
}

#[test]
fn the_interval_and_the_probability_gate_a_start() {
    let mut sl = lib();
    // Four starts 0.25 s apart: the 0.5 s interval lets every other in.
    let n: usize = (0..4).map(|_| play(&mut sl, "far", 0.25).len()).sum();
    assert_eq!(n, 2);
    let n: usize = (0..4000).map(|_| play(&mut sl, "rare", 0.0).len()).sum();
    assert!((900..1100).contains(&n), "{n} of 4000 at 0.25");
}

/// The pool holds 78 waiting layers; a full pool drops a new one that
/// outranks none.
#[test]
fn the_timer_pool_is_bounded() {
    let mut sl = lib();
    let mut out = Vec::new();
    for _ in 0..40 {
        let h = fnv1a_lowercase("com_weap_obj_med_exp");
        sl.start(h, Vec3::ZERO, Vec3::ZERO, &mut out);
    }
    assert_eq!(sl.waiting(), LAYER_TIMERS);
}

/// Card SNDE: a name's definition is the battle's own sub-level's, in
/// the order of its sub-levels; a name they do not define falls through
/// to the LVL's last audible one.
#[test]
fn a_name_resolves_in_the_battles_sub_level_first() {
    let at = |name: &str, level: u32, sample: u32| SoundProp {
        level,
        ..prop(name, sample)
    };
    let mut sl = lib();
    let records = vec![
        at("post_line", 10, 1),
        at("post_line", 20, 2),
        at("other_army", 20, 3),
        // Silent in the battle's own sub-level: the PS2 holds only that.
        at("quiet_here", 10, 0),
        at("quiet_here", 20, 4),
    ];
    sl.map.by_level = by_level(&records);
    sl.map.props = merge_props(records);
    let sample = |sl: &SoundLib, name: &str| {
        let (_, _, samples, _) = sl.audio_of(fnv1a_lowercase(name)).expect(name);
        samples
    };
    // No battle: the whole LVL's last audible definition (the old rule).
    assert_eq!(sample(&sl, "post_line"), [2]);
    sl.set_levels(vec![10]);
    assert_eq!(sample(&sl, "post_line"), [1]);
    assert_eq!(sl.level_of("post_line"), Some(10));
    assert_eq!(sample(&sl, "other_army"), [3], "falls through");
    assert_eq!(sample(&sl, "quiet_here"), [] as [u32; 0]);
    sl.set_levels(vec![30, 20, 10]);
    assert_eq!(sample(&sl, "post_line"), [2], "the first that defines it");
    // An army of the other era: its own era's sub-level, by its prefix.
    sl.set_levels(vec![10]);
    sl.foreign = vec![("post_".to_owned(), 20)];
    assert_eq!(sl.level_of("Post_line"), Some(20));
    assert_eq!(sl.level_of("quiet_here"), Some(10));
    let kas2 = Path::new("x/bf1_kas2");
    let named = ["kas2gcw".to_owned()];
    let foreign = crate::foley::foreign_armies(kas2, ["rep", "imp"], &named);
    assert_eq!(foreign, [("rep_".to_owned(), fnv1a_lowercase("kas2cw"))]);
    assert!(crate::foley::foreign_armies(kas2, ["all", "imp"], &named).is_empty());
    assert!(crate::foley::foreign_armies(kas2, ["rep", "imp"], &[]).is_empty());
}

/// A duplicated property whose LAST definition is silent must not silence
/// the sound: the discs define one property per sublevel and 63 properties
/// across the 32 baked maps pair an audible definition with an empty one.
/// A streamed definition counts as audible — it names takes.
#[test]
fn duplicate_props_keep_the_audible_definition() {
    let ron = r#"(
        source: "test",
        banks: [],
        samples: [(1, "aa/bb.wav")],
        props: [
            (name_hash: 7, kind: 0, gain: 1.0, pitch: 1.0, min_distance: 5.0,
             max_distance: 50.0, rolloff: 1.0, priority: 0.5, looping: true,
             samples: [(1, 1.0)], layers: []),
            (name_hash: 7, kind: 0, gain: 1.0, pitch: 1.0, min_distance: 5.0,
             max_distance: 50.0, rolloff: 1.0, priority: 0.5, looping: false,
             samples: [], layers: []),
            (name_hash: 8, kind: 0, gain: 1.0, pitch: 1.0, min_distance: 5.0,
             max_distance: 50.0, rolloff: 1.0, priority: 0.5, looping: false,
             samples: [], layers: [], stream: Some(9), segments: [(3, 1.0)]),
            (name_hash: 8, kind: 0, gain: 1.0, pitch: 1.0, min_distance: 5.0,
             max_distance: 50.0, rolloff: 1.0, priority: 0.5, looping: false,
             samples: [], layers: []),
        ],
    )"#;
    let parsed: SoundsRon = ron::from_str(ron).expect("ron");
    // The merge `Bank::load` runs, not a copy of it.
    let props = merge_props(parsed.props);
    assert_eq!(props[&7].samples.len(), 1, "the silent duplicate won");
    assert_eq!(props[&8].segments.len(), 1, "the silent duplicate won");
    // A pre-item-15 RON (no `stream`/`segments` at all) still parses.
    assert_eq!(props[&7].stream, None);
    assert!(props[&7].segments.is_empty());
}

/// A 1 s silent mono WAV at `path` (a take to time a cry by).
fn one_second_wav(path: &Path) {
    let rate = 8000u32;
    let data = vec![0u8; rate as usize * 2];
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b).unwrap();
}

/// Card UCRY: ONE voice per unit for its cries (B1 entity +0xec, B2
/// +0x25c; `analysis/re-unit-chatter.md` 2.7) - a second hurt cuts the
/// first, death cuts a sounding hurt, another unit's cry cuts nothing, a
/// cry its draw refuses (or a class without the key) still cuts, and a
/// finished cry leaves nothing to cut.
#[test]
fn a_unit_has_one_voice_for_its_cries() {
    let dir = std::env::temp_dir().join(format!("openbf-ucry-{}", std::process::id()));
    let mut l = lib();
    l.map.dir = dir.clone();
    for i in [1, 2, 7] {
        one_second_wav(&dir.join(format!("b/{i}.wav")));
    }
    let (hurt, death, rare) = (
        fnv1a_lowercase("exp_high"),
        fnv1a_lowercase("exp_low"),
        fnv1a_lowercase("rare"),
    );
    let (pos, ears) = (Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO);
    let mut out = Vec::new();
    assert!(!l.cry(3, hurt, pos, ears, &mut out), "nothing to cut yet");
    assert_eq!(out.len(), 1);
    assert!(l.crying(3));
    // Another unit's cry leaves unit 3's sounding.
    assert!(!l.cry(4, hurt, pos, ears, &mut out));
    assert!(l.crying(3) && l.crying(4));
    // Half a second on, a second hurt cuts the first; then death cuts it.
    l.tick(0.5, ears, &mut out);
    assert!(
        l.cry(3, hurt, pos, ears, &mut out),
        "a new hurt cuts the last"
    );
    l.tick(0.5, ears, &mut out);
    assert!(l.cry(3, death, pos, ears, &mut out), "death cuts hurt");
    assert_eq!(out.len(), 4);
    assert!(l.crying(3));
    // The take is 1 s: after it, nothing is cut.
    l.tick(1.01, ears, &mut out);
    assert!(!l.crying(3));
    assert!(!l.cry(3, hurt, pos, ears, &mut out));
    // A class without the key cuts and starts nothing.
    let n = out.len();
    assert!(l.cry(3, 0, pos, ears, &mut out));
    assert_eq!(out.len(), n);
    assert!(!l.crying(3));
    // A refused draw (`rare`: chance 0.25) still cuts the sounding cry.
    let mut refused = 0;
    for _ in 0..40 {
        l.cry(5, hurt, pos, ears, &mut out);
        let n = out.len();
        assert!(
            l.cry(5, rare, pos, ears, &mut out),
            "the cut comes before the draw"
        );
        if out.len() == n {
            refused += 1;
            assert!(!l.crying(5));
        }
    }
    assert!(refused > 10, "{refused}");
    // One tick's asks: per unit only the last one's start (it cut the
    // others as they began); another unit's stands; a last ask with no
    // key leaves its unit silent.
    let asks = [
        (7, hurt, pos),
        (8, hurt, pos),
        (7, hurt, pos),
        (7, death, pos),
        (8, 0, pos),
    ];
    let got = l.cries(&asks, ears);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((got[0].0, got[0].1.hash), (7, death));
    assert!(l.crying(7) && !l.crying(8));
    let got = l.cries(&[(9, hurt, pos), (10, death, pos)], ears);
    assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), vec![9, 10]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The windowed path's mixer: each voice on the handle keeps the shot that
/// cuts it, so a click's cut reaches the sounding take.
#[test]
#[ignore = "requires an explicitly configured audio output, e.g. null ALSA"]
fn weapon_voices_hold_their_mixer_shots_through_a_click() {
    let dir = std::env::temp_dir().join(format!("openbf-empty-mix-{}", std::process::id()));
    let mut l = lib();
    l.map.dir = dir.clone();
    for i in [1, 2] {
        one_second_wav(&dir.join(format!("b/{i}.wav")));
    }
    let mut audio = audio::Audio::new().expect("configured output required; never skip");
    let listener = Listener {
        pos: Vec3::ZERO,
        yaw: 0.0,
        more: [None; 3],
        vels: None,
    };
    let ask = |name: &str, click| WeaponAsk {
        unit: 1,
        weapon_class: 5,
        hash: fnv1a_lowercase(name),
        pos: Vec3::new(10.0, 0.0, 0.0),
        click,
    };
    let held = |l: &SoundLib| {
        let v = &l.weapon_handles[&(1, 5)];
        (v.len(), v.iter().filter(|c| c.shot.is_some()).count())
    };
    l.play_weapon_voices(&mut audio, &[ask("exp_high", false)], &listener);
    assert_eq!(held(&l), (1, 1));
    l.play_weapon_voices(&mut audio, &[ask("exp_high", false)], &listener);
    assert_eq!(held(&l), (2, 2));
    l.play_weapon_voices(&mut audio, &[ask("exp_low", true)], &listener);
    assert_eq!(held(&l), (1, 1), "the click alone is left on the handle");
    assert_eq!(l.played, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_click_cuts_its_weapons_handle_and_mashing_keeps_one_voice() {
    let dir = std::env::temp_dir().join(format!("openbf-empty-{}", std::process::id()));
    let mut l = lib();
    l.map.dir = dir.clone();
    for i in [1, 2, 7, 8] {
        one_second_wav(&dir.join(format!("b/{i}.wav")));
    }
    let ears = Vec3::ZERO;
    let ask = |unit, weapon_class, name: &str, click| WeaponAsk {
        unit,
        weapon_class,
        hash: fnv1a_lowercase(name),
        pos: Vec3::new(10.0, 0.0, 0.0),
        click,
    };
    let starts = |v: &[(Option<(u32, u32)>, Start)]| v.len();
    let fire = ask(1, 5, "exp_high", false);
    let click = ask(1, 5, "exp_low", true);

    // Shots do not cut each other, and another handle's tail is its own.
    assert_eq!(starts(&l.weapon_voices(&[fire, fire], ears)), 2);
    assert_eq!(l.weapon_handle_voices(1, 5), 2);
    assert_eq!(
        starts(&l.weapon_voices(&[ask(2, 5, "exp_high", false)], ears)),
        1
    );

    // A click stops the handle's tail, and only that handle's.
    assert_eq!(starts(&l.weapon_voices(&[click], ears)), 1);
    assert_eq!(l.weapon_handle_voices(1, 5), 1);
    assert_eq!(l.weapon_handle_voices(2, 5), 1);

    // Mashed for a tick at a time: the handle never holds two clicks.
    let mut sink = Vec::new();
    for _ in 0..30 {
        l.weapon_voices(&[click], ears);
        assert_eq!(l.weapon_handle_voices(1, 5), 1);
        l.tick(1.0 / 30.0, ears, &mut sink);
    }

    // A tick's own earlier start on the handle is never heard.
    let got = l.weapon_voices(&[fire, click], ears);
    assert_eq!(got.len(), 1, "the shot before the click is dropped");
    assert_eq!(l.weapon_handle_voices(1, 5), 1);

    // A click its gate refuses starts nothing and so cuts nothing.
    let refused = ask(1, 5, "call_never", true);
    assert_eq!(starts(&l.weapon_voices(&[refused], ears)), 0);
    assert_eq!(l.weapon_handle_voices(1, 5), 1);

    // A finished take leaves nothing on the handle, and a layered sound
    // holds no handle to cut.
    for _ in 0..40 {
        l.tick(1.0 / 30.0, ears, &mut sink);
    }
    assert!(l.weapon_voices(&[], ears).is_empty());
    assert_eq!(l.weapon_handle_voices(1, 5), 0);
    let got = l.weapon_voices(&[ask(1, 5, "com_weap_obj_med_exp", false)], ears);
    assert!(got.iter().all(|(k, _)| k.is_none()), "layered: no handle");
    assert_eq!(l.weapon_handle_voices(1, 5), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Card PWST: a station's `AmbientSound` holds ONE handle (re-ambience-
/// music §5.2) - asked every tick while it is not sounding, through the
/// property's draw; a sounding take blocks every ask of its station until
/// it ends, another station's handle is its own, a listener out of range
/// starts nothing.
#[test]
fn a_flyers_boost_handle_lets_a_rise_replace_and_a_fall_wait() {
    let dir = std::env::temp_dir().join(format!("openbf-boost-{}", std::process::id()));
    let mut l = lib();
    l.map.dir = dir.clone();
    one_second_wav(&dir.join("b/1.wav"));
    let (pos, ears) = (Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO);
    assert!(l.boost(3, "exp_high", true, pos, ears).is_some());
    assert!(l.boost(3, "exp_high", false, pos, ears).is_none());
    assert!(l.boost(4, "exp_high", false, pos, ears).is_some());
    assert!(l.boost(3, "exp_high", true, pos, ears).is_some());
    l.tick(1.01, ears, &mut Vec::new());
    assert!(l.boost(3, "exp_high", false, pos, ears).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_station_has_one_ambient_handle() {
    let dir = std::env::temp_dir().join(format!("openbf-pwst-{}", std::process::id()));
    let mut l = lib();
    l.map.dir = dir.clone();
    for i in [1, 7] {
        one_second_wav(&dir.join(format!("b/{i}.wav")));
    }
    let (sure, rare) = (fnv1a_lowercase("exp_high"), fnv1a_lowercase("rare"));
    let (pos, ears) = (Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO);
    let dt = 1.0 / 30.0;
    let mut sink = Vec::new();
    // A sure draw starts at once, then holds the handle for its 1 s take.
    let mut starts = Vec::new();
    for _ in 0..60 {
        starts.push(
            l.station_ambient(&[(0, sure, pos), (1, sure, pos)], ears)
                .len(),
        );
        l.tick(dt, ears, &mut sink);
    }
    assert_eq!(starts[0], 2, "both stations start on the first ask");
    assert!(starts[1..30].iter().all(|n| *n == 0), "{starts:?}");
    assert_eq!(starts[30..32].iter().sum::<usize>(), 2, "{starts:?}");
    // A 0.25 draw: once the take ends the asks resume, so the gap past
    // the take is about 1 / 0.25 ticks.
    let (mut n, mut ticks) = (0, 0);
    while n < 200 {
        n += l.station_ambient(&[(2, rare, pos)], ears).len();
        l.tick(dt, ears, &mut sink);
        ticks += 1;
    }
    let gap = ticks as f32 / n as f32 - 30.0;
    assert!(
        (2.5..6.0).contains(&gap),
        "ticks per start past the take {gap}"
    );
    // Out of range (the property mutes from 450 m): no start, no hold.
    let far = Vec3::new(500.0, 0.0, 0.0);
    assert!(l.station_ambient(&[(3, sure, far)], ears).is_empty());
    assert_eq!(l.station_ambient(&[(3, sure, pos)], ears).len(), 1);
    // A slowed positional take keeps its station for the actual mixer
    // duration. The rate is fixed when the take starts.
    l.rate_mul = 0.3;
    assert_eq!(l.station_ambient(&[(4, sure, pos)], ears).len(), 1);
    l.tick(1.1, ears, &mut sink);
    assert!(l.station_ambient(&[(4, sure, pos)], ears).is_empty());
    l.tick(2.3, ears, &mut sink);
    assert_eq!(l.station_ambient(&[(4, sure, pos)], ears).len(), 1);
    // At a low base pitch the mixer floors the product, not its factors.
    l.map.props.get_mut(&sure).unwrap().pitch = 0.01;
    assert_eq!(l.station_ambient(&[(5, sure, pos)], ears).len(), 1);
    l.tick(19.9, ears, &mut sink);
    assert!(l.station_ambient(&[(5, sure, pos)], ears).is_empty());
    l.tick(0.2, ears, &mut sink);
    assert_eq!(l.station_ambient(&[(5, sure, pos)], ears).len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

// Generated banks exercise the runtime parser and decoder without game content.
struct VoiceFixture(PathBuf);
impl VoiceFixture {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir()
            .join(format!("openbf-voicep-{}-{tag}", std::process::id()))
            .join("bf1_kas2");
        let mut foreign = SoundProp {
            level: fnv1a_lowercase("kas2cw"),
            pitch: 1.6,
            gain: 0.5,
            bus: fnv1a_lowercase("voiceover"),
            ..prop("rep_test_voice", 2)
        };
        foreign.samples.push((3, 3.0));
        let props = vec![
            SoundProp {
                level: fnv1a_lowercase("kas2gcw"),
                pitch: 0.8,
                gain: 0.9,
                bus: fnv1a_lowercase("soundfx"),
                ..prop("rep_test_voice", 1)
            },
            foreign,
            SoundProp {
                level: fnv1a_lowercase("kas2gcw"),
                ..prop("rep_fallback", 1)
            },
            prop("missing_file", 4),
        ];
        for i in [1, 2, 3] {
            one_second_wav(&dir.join(format!("sounds/b/{i}.wav")));
        }
        let bank = SoundsRon {
            source: "generated VOICEP fixture".into(),
            banks: vec![],
            samples: (1..=4).map(|i| (i, format!("b/{i}.wav"))).collect(),
            props,
            odd_frequency: 0,
            streamed: 0,
            engines: vec![],
            music: vec![],
            triggers: vec![],
        };
        std::fs::write(
            dir.join("sounds/sounds.ron"),
            ron::to_string(&bank).unwrap(),
        )
        .unwrap();
        Self(dir)
    }
    fn load(&self) -> SoundLib {
        let mut sl = SoundLib::load(&self.0).expect("generated bank");
        sl.for_battle(&self.0, ["rep", "imp"], &["kas2gcw".into()]);
        sl.handed = Some(Vec::new());
        sl
    }
}
impl Drop for VoiceFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

#[test]
fn foreign_voice_uses_selected_pitch() {
    let f = VoiceFixture::new("pitch");
    let h = f.load().prepare_voice("ReP_TeSt_VoIcE").unwrap();
    near(h.pitch, 1.6);
    near(h.secs, 0.625);
}
#[test]
fn foreign_voice_uses_selected_bus() {
    let f = VoiceFixture::new("bus");
    let h = f.load().prepare_voice("rep_test_voice").unwrap();
    near(h.gain, 0.5);
    assert!(close(h.ears, (0.32, 0.32)), "{:?}", h.ears);
}
#[test]
fn commander_draws_once_and_keeps_weighted_take_and_duration() {
    let f = VoiceFixture::new("draw");
    let (mut sl, mut reference) = (f.load(), f.load());
    sl.seed = 1;
    reference.seed = 1;
    let mut counts = [0; 2];
    for _ in 0..64 {
        let expected = reference.voice_take("rep_test_voice").unwrap();
        let h = sl.prepare_voice("rep_test_voice").unwrap();
        assert_eq!(h.path, expected.0);
        assert_eq!(sl.seed, reference.seed, "exactly one weighted draw");
        near(h.gain, expected.1);
        near(h.secs, expected.2);
        near(h.secs, sl.cache[&h.path].duration_secs() / h.pitch);
        assert_eq!(h.dist, 0.0);
        if h.path.ends_with("2.wav") {
            counts[0] += 1;
        } else {
            assert!(h.path.ends_with("3.wav"));
            counts[1] += 1;
        }
    }
    assert!(counts[0] > 0 && counts[1] > counts[0], "{counts:?}");
}
#[test]
fn commander_controls_and_fallbacks() {
    let f = VoiceFixture::new("fallbacks");
    let (mut normal, mut slow) = (f.load(), f.load());
    slow.rate_mul = 0.3;
    assert_eq!(
        normal.prepare_voice("rep_test_voice"),
        slow.prepare_voice("rep_test_voice")
    );
    normal.for_battle(&f.0, ["rep", "cis"], &["kas2cw".into()]);
    near(normal.prepare_voice("rep_test_voice").unwrap().pitch, 1.6);
    normal.for_battle(&f.0, ["all", "imp"], &["kas2gcw".into()]);
    let h = normal.prepare_voice("rep_test_voice").unwrap();
    assert!(h.path.ends_with("1.wav"));
    near(h.pitch, 0.8);
    assert!(close(h.ears, (0.9, 0.9)));
    let mut sl = f.load();
    // No foreign definition for this name: use the loaded era's definition.
    assert!(sl
        .prepare_voice("rep_fallback")
        .unwrap()
        .path
        .ends_with("1.wav"));
    assert!(sl.prepare_voice("unknown").is_none());
    assert!(sl.prepare_voice("missing_file").is_none());
    // Resident CORE fallback uses its own bank-relative paths.
    sl.core = Bank::load(&f.0.join("sounds"));
    sl.map.props.clear();
    sl.map.by_level.clear();
    let h = sl.prepare_voice("rep_fallback").unwrap();
    assert_eq!(h.path, f.0.join("sounds/b/1.wav"));
    near(h.secs, 1.0);
}
#[test]
fn positional_rate_and_product_floor() {
    let f = VoiceFixture::new("position");
    let mut sl = f.load();
    let listener = Listener {
        pos: Vec3::ZERO,
        yaw: 0.0,
        more: [None; 3],
        vels: None,
    };
    let hash = fnv1a_lowercase("rep_test_voice");
    let seed = sl.seed;
    for mul in [1.0, 0.3] {
        sl.rate_mul = mul;
        let h = sl
            .prepare_take("ReP_TeSt_VoIcE", 0, Vec3::new(60.0, 0.0, 0.0), &listener)
            .unwrap();
        // Hashed positional lookup remains in kas2gcw, even for a foreign army.
        assert_eq!(h.path, f.0.join("sounds/b/1.wav"));
        near(h.pitch, 0.8 * mul);
        near(h.secs, 1.0 / (0.8 * mul));
        near(h.dist, 60.0);
        let expected_gain = 0.9 * (390.0 / 720.0);
        near(h.gain, expected_gain);
        assert!(close(h.ears, (0.0, expected_gain)), "{:?}", h.ears);
        near(h.secs, sl.cache[&h.path].duration_secs() / h.pitch);
    }
    assert_eq!(seed, sl.seed, "fixed nth must not draw");
    sl.map
        .by_level
        .get_mut(&(fnv1a_lowercase("kas2gcw"), hash))
        .unwrap()
        .pitch = 0.01;
    let h = sl
        .prepare_take("rep_test_voice", 0, Vec3::ZERO, &listener)
        .unwrap();
    near(h.pitch, 0.05);
    near(h.secs, 20.0);
    assert!(sl
        .prepare_take("rep_test_voice", 99, Vec3::ZERO, &listener)
        .is_none());
    assert!(sl
        .prepare_take("unknown", 0, Vec3::ZERO, &listener)
        .is_none());
    assert!(sl
        .prepare_take("missing_file", 0, Vec3::ZERO, &listener)
        .is_none());
    let h = sl
        .prepare_take("rep_test_voice", 0, Vec3::splat(1000.0), &listener)
        .unwrap();
    near(h.gain, 0.0);
    assert_eq!(h.ears, (0.0, 0.0));
    near(h.secs, 20.0);
    let p = sl
        .map
        .by_level
        .get_mut(&(fnv1a_lowercase("kas2gcw"), hash))
        .unwrap();
    p.gain = 0.0;
    let h = sl
        .prepare_take("rep_test_voice", 0, Vec3::ZERO, &listener)
        .unwrap();
    near(h.gain, 0.0);
    near(h.secs, 20.0);
}

/// Supplemental actual mixer callers; invoke explicitly with a null ALSA config.
#[test]
#[ignore = "requires an explicitly configured audio output, e.g. null ALSA"]
fn voicep_public_callers() {
    let f = VoiceFixture::new("public");
    let mut audio = audio::Audio::new().expect("configured output required; never skip");
    let (mut sl, mut reference) = (f.load(), f.load());
    for mul in [1.0, 0.3] {
        sl.rate_mul = mul;
        reference.rate_mul = mul;
        let expected = reference.prepare_voice("rep_test_voice").unwrap();
        let secs = sl.play_voice(&mut audio, "rep_test_voice").unwrap();
        assert_eq!(sl.handed.as_mut().unwrap().pop().unwrap(), expected);
        near(secs, expected.secs);
        assert_eq!(sl.seed, reference.seed);
    }
    let listener = Listener {
        pos: Vec3::ZERO,
        yaw: 0.0,
        more: [None; 3],
        vels: None,
    };
    for mul in [1.0, 0.3] {
        sl.rate_mul = mul;
        reference.rate_mul = mul;
        let pos = Vec3::new(60.0, 0.0, 0.0);
        let expected = reference
            .prepare_take("rep_test_voice", 0, pos, &listener)
            .unwrap();
        let secs = sl
            .play_take(&mut audio, "rep_test_voice", 0, pos, &listener)
            .unwrap();
        assert_eq!(sl.handed.as_mut().unwrap().pop().unwrap(), expected);
        near(secs, expected.secs);
    }
    assert!(sl.play_voice(&mut audio, "unknown").is_none());
    assert!(sl
        .play_take(&mut audio, "rep_test_voice", 99, Vec3::ZERO, &listener)
        .is_none());
    assert!(sl
        .play_take(
            &mut audio,
            "rep_test_voice",
            0,
            Vec3::splat(1000.0),
            &listener
        )
        .is_some());
    assert!(sl.handed.as_ref().unwrap().is_empty());
}

/// A voice line goes to the dedicated voice bus, not the effects bus. The
/// space-round sound flood can fill the game bus, but it must never silence a
/// campaign objective line on the way out (the headless voice-queue test
/// cannot see this: it has no mixer).
#[test]
fn voice_lines_are_played_on_the_voice_bus() {
    let f = VoiceFixture::new("voice_bus");
    let Some(mut audio) = audio::Audio::new() else {
        eprintln!("SKIP: no audio device");
        return;
    };
    let mut sl = f.load();
    let before = audio.voice_num_sounds();
    assert!(sl.play_voice(&mut audio, "rep_test_voice").is_some());
    assert!(audio.voice_num_sounds() > before);
    assert_eq!(audio.num_sounds(), 0);
}

/// Rows supplied by the content census: mission path, faction0, faction1,
/// requested commander property (tab separated). Prints both resolutions and
/// every take; the input inventory must cover all selectable mixed battles.
#[test]
#[ignore = "requires actual mission/bank inputs and a complete commander inventory"]
fn voicep_bank_census() {
    let root = PathBuf::from(std::env::var_os("OPENBF_SOUND_ROOT").expect("baked root"));
    let inventory = std::fs::read_to_string(
        std::env::var_os("VOICEP_CENSUS_TSV").expect("complete battle/name inventory"),
    )
    .unwrap();
    let mut rows = 0;
    for row in inventory
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let fields: Vec<_> = row.split('\t').collect();
        assert_eq!(fields.len(), 4, "mission, faction0, faction1, name: {row}");
        let mission = crate::mission::MissionDef::load(Path::new(fields[0])).unwrap();
        let map_dir = root.join(&mission.map);
        let mut sl = SoundLib::load_for(&map_dir, &mission).expect("actual sound bank");
        sl.for_battle(&map_dir, [fields[1], fields[2]], &mission.sound_levels());
        let name = fields[3];
        let named = sl.find_named(name);
        let hashed = sl.find(fnv1a_lowercase(name));
        println!("RESOLVE\t{row}\tnamed={named:?}\thashed={hashed:?}");
        // Full SoundProp Debug includes level, sample/segment ids and weights,
        // pitch, gain and bus. Preserve absent rows rather than assuming audio.
        if let Some((p, _)) = &named {
            let old_pitch = hashed.as_ref().map_or(1.0, |(p, _)| p.pitch.max(0.05));
            for nth in 0..p.samples.len().max(p.segments.len()) {
                let path = sl.take_path(name, nth).expect("indexed take");
                let decoded = sl.voice_secs(&path).expect("actual decoded take");
                println!(
                    "TAKE\t{row}\t{nth}\t{}\tdecoded={decoded}\told_rate={old_pitch}\told_play_secs={}\told_return_secs={}\tnew_rate={}\tnew_secs={}",
                    path.display(),
                    decoded / old_pitch,
                    decoded / p.pitch.max(0.05),
                    p.pitch.max(0.05),
                    decoded / p.pitch.max(0.05)
                );
            }
        }
        rows += 1;
    }
    assert!(rows > 0, "empty census is not evidence");
    println!("VOICEP census input rows {rows}; inventory completeness requires separate review");
}

#[test]
fn dlc_sounds_join_the_core_bank_only_with_their_bake_and_never_over_retail() {
    let root = std::env::temp_dir().join(format!("openbf_dlc_sounds_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bank = |dir: &str, sample: &str, names: &[&str]| {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let props: Vec<String> = names
            .iter()
            .map(|name| {
                format!(
                    "(name_hash:{},kind:0,gain:1.0,pitch:1.0,min_distance:1.0,max_distance:2.0,\
                     rolloff:1.0,priority:0.5,looping:false,samples:[(7,1.0)],layers:[])",
                    fnv1a_lowercase(name)
                )
            })
            .collect();
        std::fs::write(
            dir.join("sounds.ron"),
            format!(
                "(source:\"x\",banks:[],samples:[(7,\"{sample}\")],props:[{}])",
                props.join(",")
            ),
        )
        .unwrap();
    };
    bank("core_bf2/sounds", "retail.wav", &["shared_name"]);
    bank(
        "side_bf2/dlc_sounds",
        "dlc.wav",
        &["shared_name", "fisto_bubble"],
    );
    let mut core = Bank::load(&root.join("core_bf2/sounds")).unwrap();
    core.import_dlc_sounds(&root);
    assert!(!core.props.contains_key(&fnv1a_lowercase("fisto_bubble")));
    std::fs::write(root.join("side_bf2/dlc_heroes.ron"), "()").unwrap();
    core.import_dlc_sounds(&root);
    let bubble = &core.props[&fnv1a_lowercase("fisto_bubble")];
    let path = core.sample_path(bubble.samples[0].0).unwrap();
    assert!(path.ends_with("dlc.wav"), "{}", path.display());
    let shared = &core.props[&fnv1a_lowercase("shared_name")];
    let path = core.sample_path(shared.samples[0].0).unwrap();
    assert!(path.ends_with("retail.wav"), "{}", path.display());
    std::fs::remove_dir_all(&root).unwrap();
}

/// Fisto's bubble sounds reach a real battle's library, by the map bank's path
/// through the resident bank, and each resolves to a file on disk.
#[test]
#[ignore = "requires OPENBF_DLC_TEST_ROOT with bf2_myg1 and core_bf2 sounds beside the DLC bake"]
fn real_dlc_bubble_sounds_start_in_a_battle() {
    let root = std::path::PathBuf::from(
        std::env::var_os("OPENBF_DLC_TEST_ROOT").expect("DLC test overlay"),
    );
    let lib = SoundLib::load(&root.join("bf2_myg1")).expect("map bank");
    for name in [
        "hero_weap_energyBall_throw",
        "hero_weap_energyBall_stdy",
        "hero_weap_energyBall_explo",
    ] {
        let (prop, in_core) = lib.find_named(name).expect(name);
        assert!(in_core, "{name}: the resident bank's");
        let core = lib.core.as_ref().expect("resident bank");
        let path = core.sample_path(prop.samples[0].0).expect(name);
        assert!(pak::is_file(&path), "{}", path.display());
    }
}

/// A BF1 map's resident bank carries BF2's aura loops and cast sounds,
/// which BF1 has none of; each resolves to a file on disk.
#[test]
fn a_bf1_core_bank_imports_the_buff_sounds() {
    let root = crate::assets::baked_root();
    if !root.join("bf1_nab1/sounds/sounds.ron").exists()
        || !root.join("bf2_nab2/sounds/sounds.ron").exists()
    {
        eprintln!("no baked bf1_nab1 and bf2_nab2 sounds: skipped");
        return;
    }
    let lib = SoundLib::load(&root.join("bf1_nab1")).expect("map bank");
    // No BF2 bank bakes `buff_rally_fire`'s sample: the Rally cast is
    // silent on BF2's maps too, and nothing is imported for it.
    assert!(lib.find_named("buff_rally_fire").is_none());
    for name in BUFF_SOUNDS.into_iter().filter(|n| *n != "buff_rally_fire") {
        let (prop, in_core) = lib.find_named(name).expect(name);
        assert!(in_core, "{name}: the resident bank's");
        let core = lib.core.as_ref().expect("resident bank");
        let path = core.sample_path(prop.samples[0].0).expect(name);
        assert!(pak::is_file(&path), "{}", path.display());
    }
    let (rage, _) = lib.find_named("buff_rage_effect").unwrap();
    assert!(rage.looping && rage.gain == 0.5 && rage.max_distance == 30.0);
}

#[test]
fn pause_click_interval_advances_without_aging_battle_sounds() {
    let mut sl = lib();
    let select = ui::shell_feel::MenuSound::Select.name();
    let props = [
        SoundProp {
            bus: SHELLFX,
            flat: true,
            pitch: 1.5,
            play_interval: Some((0.1, 0.0)),
            ..prop(select, 1)
        },
        SoundProp {
            play_interval: Some((0.1, 0.0)),
            ..prop("test_battle", 1)
        },
    ];
    sl.map.props.extend(merge_props(props.into()));
    let battle = sl.play_2d(None, "test_battle");
    assert_eq!(battle.len(), 1);
    let first = sl.play_2d(None, select);
    assert_eq!(first.len(), 1);
    assert!(first[0].menu);
    assert!(sl.play_2d(None, select).is_empty());

    sl.rate_mul = 0.3;
    assert_eq!(sl.one_shot_pitch(&first[0]), 1.5);
    assert_eq!(sl.one_shot_pitch(&battle[0]), battle[0].pitch * 0.3);

    // In a paused frame only the menu clock advances.
    sl.advance_menu_clock(0.05);
    assert!(sl.play_2d(None, select).is_empty());
    sl.advance_menu_clock(0.2);
    assert_eq!(sl.play_2d(None, select).len(), 1);
    assert!(sl.play_2d(None, "test_battle").is_empty());
}

#[test]
fn pause_click_intervals_from_the_bf2_battle_bank() {
    let root = crate::assets::baked_root();
    if !root.join("bf2_cor1/sounds/sounds.ron").is_file() {
        eprintln!("no baked BF2 Coruscant bank: skipped");
        return;
    }
    let mut sl = SoundLib::load(&root.join("bf2_cor1")).unwrap();
    let select = ui::shell_feel::MenuSound::Select.name();
    let (prop, _) = sl.find_named(select).unwrap();
    let (interval, _) = prop.play_interval.expect("baked navigation click interval");
    assert_eq!(prop.bus, SHELLFX);
    assert!(interval > 0.0);
    assert_eq!(sl.play_2d(None, select).len(), 1);
    sl.advance_menu_clock(interval * 0.5);
    assert!(sl.play_2d(None, select).is_empty());
    for _ in 0..2 {
        sl.advance_menu_clock(interval + 0.05);
        assert_eq!(sl.play_2d(None, select).len(), 1);
    }
    assert_eq!(sl.now, 0.0);
}

/// Splitscreen (plan SPLITSCREEN 18.2 B11): one ear is today's listener to
/// the bit; a second ear hears what is near it at its own level, centred,
/// and a sound beyond every ear is culled.
#[test]
fn a_one_ear_listener_measures_from_pos_to_the_bit() {
    let l = Listener::new(Vec3::new(3.25, -1.5, 7.125), 0.7);
    assert!(!l.shared());
    for at in [
        Vec3::ZERO,
        Vec3::new(10.1, 0.3, -44.9),
        Vec3::new(-1e3, 2.0, 0.5),
    ] {
        assert_eq!(l.ear(at), l.pos);
        assert_eq!(l.dist(at).to_bits(), (at - l.pos).length().to_bits());
        assert_eq!(
            Ears::dist(&l, at).to_bits(),
            Ears::dist(l.pos, at).to_bits()
        );
    }
    // Four ears at most: a fifth is dropped.
    let more = (1..=4).map(|i| Vec3::X * i as f32);
    let l = Listener::new(Vec3::ZERO, 0.0).with_more(more);
    assert_eq!(
        l.more,
        [Some(Vec3::X), Some(Vec3::X * 2.0), Some(Vec3::X * 3.0)]
    );
    assert_eq!(l.ear(Vec3::X * 9.0), Vec3::X * 3.0);
    // A tie keeps the first ear.
    let l = Listener::new(Vec3::X, 0.0).with_more([-Vec3::X]);
    assert_eq!(l.ear(Vec3::ZERO), Vec3::X);
}

#[test]
fn a_second_ear_hears_a_shot_at_its_own_gain_centred() {
    let mut sl = lib();
    let hash = fnv1a_lowercase("exp_high");
    let p1 = Vec3::ZERO;
    let ear2 = Vec3::new(1000.0, 0.0, 0.0);
    let two = Listener::new(p1, 0.0).with_more([ear2]);
    assert!(two.shared());
    // 60 m right of ear 2 (past its 30 m minimum): P1 is 1060 m away, past
    // the 450 m maximum, so only ear 2 can hear it.
    let at = ear2 + Vec3::new(60.0, 0.0, 0.0);
    let mut got = Vec::new();
    sl.start(hash, at, &two, &mut got);
    let mut alone = Vec::new();
    sl.start(hash, at, &Listener::new(ear2, 0.0), &mut alone);
    let (s, a) = (got.pop().expect("ear 2 hears it"), alone.pop().unwrap());
    near(s.gain, a.gain);
    near(s.gain, attenuation(60.0, &prop("exp_high", 1)));
    assert!(s.gain < 1.0, "levelled at ear 2's own 60 m");
    // Alone, ear 2 hears it hard right; shared, it is centred with the same
    // amplitude.
    let full = a.gain * a.bus;
    assert!(close(a.ears(&Listener::new(ear2, 0.0)), (0.0, full)));
    assert!(close(s.ears(&two), (0.5 * full, 0.5 * full)));
    assert_eq!(side(&two, at), 0.0);
    // P1 alone hears nothing there.
    let mut p1_only = Vec::new();
    sl.start(hash, at, &Listener::new(p1, 0.0), &mut p1_only);
    assert!(p1_only.is_empty());
}

#[test]
fn a_sound_beyond_every_ear_is_culled() {
    let mut sl = lib();
    let two = Listener::new(Vec3::ZERO, 0.0).with_more([Vec3::new(1000.0, 0.0, 0.0)]);
    // 500 m from ear 2 and over 1100 m from P1: past both 450 m maxima.
    let at = Vec3::new(1000.0, 0.0, 500.0);
    let mut out = Vec::new();
    sl.start(fnv1a_lowercase("exp_high"), at, &two, &mut out);
    assert!(out.is_empty(), "{out:?}");
    let voice = crate::engine_sound::Voice {
        vehicle: 0,
        soldier: false,
        layer: 0,
        record: 0,
        sound: fnv1a_lowercase("exp_high"),
        pos: at,
        gain_factor: 1.0,
        pitch_factor: 1.0,
        speed: 0.0,
    };
    assert!(sl.engine_level(&voice, &two).is_none());
    // A unit's line is refused as far from every ear, and asked again with
    // ear 2 beside the caller it passes.
    assert!(matches!(
        sl.ask_line("exp_high", at, &two),
        Err(Refused::Far)
    ));
    let near_two = Listener::new(Vec3::ZERO, 0.0).with_more([at + Vec3::X]);
    assert!(sl.ask_line("exp_high", at, &near_two).is_ok());
}

#[test]
fn a_looping_voice_regains_when_the_second_ear_walks_up() {
    let sl = lib();
    let pos = Vec3::new(1000.0, 0.0, 0.0);
    let voice = crate::engine_sound::Voice {
        vehicle: 0,
        soldier: false,
        layer: 0,
        record: 0,
        sound: fnv1a_lowercase("exp_high"),
        pos,
        gain_factor: 1.0,
        pitch_factor: 1.0,
        speed: 0.0,
    };
    // The voice's level is asked every tick (`play_loop_voice`): out of
    // every ear's range it is not played; as ear 2 walks up it comes back
    // and grows, centred, to full inside the minimum distance.
    let mut last = 0.0;
    for z in [600.0, 300.0, 100.0, 20.0] {
        let two = Listener::new(Vec3::ZERO, 0.0).with_more([pos + Vec3::new(0.0, 0.0, z)]);
        let got = sl.engine_level(&voice, &two).map_or(0.0, |((l, r), _)| {
            assert!((l - r).abs() < 1e-6, "centred at {z} m: {l} {r}");
            l + r
        });
        if z > 450.0 {
            assert_eq!(got, 0.0, "{z} m");
        } else {
            assert!(got > last, "{z} m: {got} after {last}");
        }
        last = got;
    }
    near(last, 1.0);
}

/// Issue #194 B12 (`SPLITSCREEN.md` 18.2): `fire` steps a tick with local
/// player `who` holding FIRE, and returns that tick's shot asks of `who`.
fn fire_once(w: &mut crate::walk::WalkSim, who: usize) -> Vec<WeaponAsk> {
    for c in &mut w.sim.weapon_classes {
        c.fire_sound = Some("exp_high".into());
    }
    let mut pads = vec![core::sim::PadState::default(); w.local_count()];
    let unit = w.local_unit(who);
    for _ in 0..30 {
        pads[usize::from(w.local_slot_of(who))].buttons = core::sim::buttons::FIRE;
        w.step_tick(&pads);
        let mut asks = Vec::new();
        crate::event_sounds::weapon_asks(w, |a| {
            if a.unit == unit.index && !a.click {
                asks.push(a);
            }
        });
        if !asks.is_empty() {
            return asks;
        }
    }
    panic!("local player {who} never fired");
}

/// Issue #194 B12 acceptance: on the two-locals walk (P1 at team 0's post,
/// P2 300 m west at team 1's), P2's shot is handed at near-full gain from
/// P2's own ear, centred, where P1's ear alone hears it far quieter.
#[test]
fn p2s_shot_is_handed_at_near_full_gain_from_p2s_ear() {
    let mut w = crate::walk::two_locals_walk();
    crate::walk::spawn_locals(&mut w);
    let asks = fire_once(&mut w, 1);
    let both = crate::event_sounds::listeners(&mut w);
    assert!(both.shared(), "two awake players: two ears");
    assert_eq!(
        both.more[0],
        Some(w.camera_of(1).position - w.camera_of(1).forward() * 2.0)
    );
    let p1_only = crate::event_sounds::listener(&w);
    assert!(!p1_only.shared());
    let mut sl = lib();
    let heard = sl.weapon_voices(&asks, &both);
    let (_, s) = heard.first().expect("P2's shot is handed");
    assert!(both.dist(s.pos) < 30.0, "P2's ear is by the muzzle");
    assert!(s.gain > 0.95, "near-full gain: {}", s.gain);
    assert_eq!(side(&both, s.pos), 0.0, "centred");
    let mut sl = lib();
    let alone = sl.weapon_voices(&asks, &p1_only);
    let quiet = alone.first().map_or(0.0, |(_, s)| s.gain);
    assert!(quiet < 0.5 * s.gain, "P1's ear alone: {quiet}");
}

/// Issue #194 B12: with one local player `listeners` is `listener` to the
/// bit, so every one-player row the mixer is handed stays as it was.
#[test]
fn one_local_listeners_hand_the_same_rows_as_listener() {
    let mut w = crate::walk::posts_walk();
    crate::walk::spawn_locals(&mut w);
    let asks = fire_once(&mut w, 0);
    let old = crate::event_sounds::listener(&w);
    let new = crate::event_sounds::listeners(&mut w);
    assert_eq!(new, old);
    assert_eq!(new.vels, None);
    let rows = |l: &Listener| {
        let mut sl = lib();
        sl.weapon_voices(&asks, l)
            .into_iter()
            .map(|(k, s)| (k, s.hash, s.gain.to_bits(), s.pitch.to_bits(), s.pos))
            .collect::<Vec<_>>()
    };
    let (a, b) = (rows(&old), rows(&new));
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

/// An engine loop the full game bus refused starts once the bus has room
/// (a 4-player XL round fills it); before, it stayed silent until its
/// vehicle left range.
#[test]
fn a_loop_refused_by_a_full_bus_starts_when_there_is_room() {
    let f = VoiceFixture::new("refused_loop");
    let Some(mut audio) = audio::Audio::new() else {
        eprintln!("SKIP: no audio device");
        return;
    };
    let mut sl = f.load();
    let filler = audio::decode(&f.0.join("sounds/b/1.wav")).unwrap();
    for _ in 0..audio::GAME_SOUND_CAPACITY {
        audio.play_oneshot(&filler, -100.0, 4.0, 0.0);
    }
    assert_eq!(audio.num_sounds(), audio::GAME_SOUND_CAPACITY);
    let voice = crate::engine_sound::Voice {
        vehicle: 7,
        soldier: false,
        layer: 0,
        record: 0,
        sound: fnv1a_lowercase("rep_test_voice"),
        pos: Vec3::ZERO,
        gain_factor: 1.0,
        pitch_factor: 1.0,
        speed: 0.0,
    };
    let listener = Listener::new(Vec3::ZERO, 0.0);
    let source = LoopSource::Engine(7, 0);
    sl.loop_voices(&mut audio, std::slice::from_ref(&voice), &listener);
    assert!(matches!(sl.loops.get(&source), Some(None)));
    assert!(sl.refused_loops.contains(&source));
    // Still full: not asked again.
    sl.loop_voices(&mut audio, std::slice::from_ref(&voice), &listener);
    assert!(matches!(sl.loops.get(&source), Some(None)));
    // The one-shots (a quarter second at rate 4) end and free the bus.
    let t = std::time::Instant::now();
    while audio.num_sounds() > 0 {
        assert!(t.elapsed().as_secs() < 5, "{} left", audio.num_sounds());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    sl.loop_voices(&mut audio, std::slice::from_ref(&voice), &listener);
    assert!(matches!(sl.loops.get(&source), Some(Some(_))));
    assert!(!sl.refused_loops.contains(&source));
    assert_eq!(audio.num_sounds(), 1);
}

/// Boundary packet 2: the leaving line's lock reads the bank's `PlayInterval`; a sound with
/// none, or one the bank lacks, gives nothing (the commander keeps its 10 s).
#[test]
fn play_interval_reads_the_banks_interval() {
    let sl = lib();
    assert_eq!(sl.play_interval("call_gated"), Some(20.0));
    assert_eq!(sl.play_interval("rare"), None);
    assert_eq!(sl.play_interval("no_such_sound"), None);
}

/// Cross-era battles (Galactic Conquest, the era mix): every GC site in
/// both eras resolves each army's commander bleed line and its basic
/// acquired-target call, through the map's own era sub-level or one filled
/// from a donor map of the same game (`era_donor`).
#[test]
fn every_gc_site_and_era_resolves_its_armies_voice() {
    let engine = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let assets = engine.join("assets_baked");
    let missions = engine.join("missions");
    let Ok(def) = galactic::load_galaxy_def(&assets.join("galactic/galaxy.ron")) else {
        return;
    };
    let mut checked = 0;
    let mut missing = Vec::new();
    for (era_id, era) in &def.eras {
        let armies = [era.sides[0].as_str(), era.sides[1].as_str()];
        for body in def.bodies.values() {
            for (site_id, site) in &body.sites {
                let space = site.role == manifest::galactic::SiteRole::Space;
                let key = crate::gc_battle::catalog_key_for_map(&assets, &site.map);
                let mode = if space { "ass" } else { "con" };
                let Some(pick) =
                    crate::mission::pick_for_era(&missions, &key, mode, armies, Some(era_id))
                else {
                    continue;
                };
                let dir = assets.join(&key);
                let Some(mut lib) = SoundLib::load_with_fallback(&dir, &pick.mission.sound) else {
                    continue;
                };
                lib.for_battle(&dir, armies, &pick.mission.sound_levels());
                let bf1 = pick.mission.source_game.eq_ignore_ascii_case("bf1");
                for s in armies {
                    let mut names = vec![format!("{s}_off_com_report_us_overwhelmed")];
                    if !space {
                        names.push(if bf1 {
                            format!("{s}_inf_com_chatter_acquired")
                        } else {
                            format!("{s}1_inf_chatter_AcquiredTarget")
                        });
                    }
                    for name in names {
                        if !lib.streamed(&name) {
                            missing.push(format!("{site_id} {key} {era_id}: {name}"));
                        }
                    }
                }
                checked += 1;
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{checked} battles; missing:\n{}",
        missing.join("\n")
    );
}

/// The donor fills only what the map lacks: BF1 Endor with the Clone Wars
/// armies gets their chatter, squad talk, leaving, commander and bonus lines
/// and (named by the classes) their cries; the map's own Endor lines and a
/// BF1 Naboo battle, which has both eras, are untouched.
#[test]
fn a_missing_era_is_filled_from_a_donor_bank() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets_baked");
    let end1 = root.join("bf1_end1");
    let Some(mut lib) = SoundLib::load(&end1) else {
        return;
    };
    let named = ["end1gcw".to_owned()];
    let alias = lib.audio_of_name("rep_off_com_report_captured_commandpost");
    let own = lib.audio_of_name("imp_off_com_report_captured_commandpost");
    assert!(!lib.has("repleaving"));
    let wanted = ["rep_inf_com_chatter_wound", "droid_death"]
        .map(fnv1a_lowercase)
        .into_iter()
        .collect();
    lib.for_battle_with(&end1, ["rep", "cis"], &named, &wanted);
    for name in [
        "repleaving",
        "rep_inf_com_chatter_acquired",
        "ai_cis_inf_com_chatter_tac_yes",
        "rep_off_com_report_us_overwhelmed",
        "rep_bonus_cis_hero",
        "rep_bonus_rep_reserves",
    ] {
        assert!(lib.streamed(name), "{name}");
    }
    for cry in ["rep_inf_com_chatter_wound", "droid_death"] {
        let (prop, core) = lib.find_named(cry).expect(cry);
        assert!(!core && !prop.samples.is_empty(), "{cry}");
        assert!(lib.take_path(cry, 0).is_some_and(|p| p.exists()), "{cry}");
    }
    // The Republic's capture line is now its own take, not the Alliance's
    // alias in end1gcw; the Empire's own line is unchanged.
    assert_ne!(
        lib.audio_of_name("rep_off_com_report_captured_commandpost"),
        alias
    );
    assert_eq!(
        lib.audio_of_name("imp_off_com_report_captured_commandpost"),
        own
    );
    // A second call adds nothing.
    assert_eq!(lib.import_missing_eras(&end1, ["rep", "cis"], &wanted), 0);
    let nab1 = root.join("bf1_nab1");
    if let Some(mut lib) = SoundLib::load(&nab1) {
        assert_eq!(lib.import_missing_eras(&nab1, ["rep", "cis"], &wanted), 0);
    }
}
