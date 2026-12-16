use super::*;
use galactic::{
    GcDifficulty, GcHeader, GcRng, GcSetup, GcSetupKind, GcState, SideController, SideState,
    SiteState, VictoryRule, STATE_FORMAT_VERSION,
};
use manifest::galactic::{
    AiTuning, Economy, EraDef, MapRef, SideDef, Site, SiteValues, DEFAULT_SKY_WORLD,
};
use std::collections::BTreeSet;

pub(super) fn sample_state() -> (GcState, BTreeMap<String, Vec3>, BTreeMap<String, Vec3>) {
    let mut bodies = BTreeMap::new();
    let make_site = |code: &str, role: SiteRole, marker: SiteMarker| Site {
        map: MapRef {
            game: "bf2".into(),
            code: code.into(),
        },
        role,
        marker,
        values: None,
        tags: Vec::new(),
        links: None,
    };

    let mut tat_sites = BTreeMap::new();
    tat_sites.insert(
        "bf2.tat2".into(),
        make_site("tat2", SiteRole::Ground, SiteMarker::Ring),
    );
    tat_sites.insert(
        "bf2.tat3".into(),
        make_site("tat3", SiteRole::Ground, SiteMarker::Ring),
    );
    tat_sites.insert(
        "bf2.tan1".into(),
        make_site(
            "tan1",
            SiteRole::Orbital,
            SiteMarker::Entity("tantive".into()),
        ),
    );
    bodies.insert(
        "tat".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Tatooine".into(),
            name_key: None,
            anchor: Anchor::Entity("tat".into()),
            model: Some("gal_prp_tatooine".into()),
            sky_world: "tat".into(),
            retired_hold_bonus: Default::default(),
            sites: tat_sites,
        },
    );

    let mut nab_sites = BTreeMap::new();
    nab_sites.insert(
        "bf2.nab2".into(),
        make_site("nab2", SiteRole::Ground, SiteMarker::Ring),
    );
    bodies.insert(
        "nab".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Naboo".into(),
            name_key: None,
            anchor: Anchor::Entity("nab".into()),
            model: Some("gal_prp_naboo".into()),
            sky_world: "nab".into(),
            retired_hold_bonus: Default::default(),
            sites: nab_sites,
        },
    );

    let mut bes_sites = BTreeMap::new();
    bes_sites.insert(
        "bf1.bes1".into(),
        make_site("bes1", SiteRole::Ground, SiteMarker::Ring),
    );
    bodies.insert(
        "bes".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Bespin".into(),
            name_key: None,
            anchor: Anchor::Slot("star01".into()),
            model: None,
            sky_world: DEFAULT_SKY_WORLD.into(),
            retired_hold_bonus: Default::default(),
            sites: bes_sites,
        },
    );

    let mut side_defs = BTreeMap::new();
    side_defs.insert(
        "all".into(),
        SideDef {
            name_key: "common.sides.all.name".into(),
            fleet_name_key: "ifs.freeform.all.fleet".into(),
            base_name_key: "ifs.freeform.all.base".into(),
            fleet_class: "gal_prp_moncalamaricruiser".into(),
            fleet_icon: "all_fleet".into(),
            fleet_stroke: "all_stroke".into(),
            fleet_explosion: "exp".into(),
        },
    );
    side_defs.insert(
        "imp".into(),
        SideDef {
            name_key: "common.sides.imp.name".into(),
            fleet_name_key: "ifs.freeform.imp.fleet".into(),
            base_name_key: "ifs.freeform.imp.base".into(),
            fleet_class: "gal_prp_stardestroyer".into(),
            fleet_icon: "imp_fleet".into(),
            fleet_stroke: "imp_stroke".into(),
            fleet_explosion: "exp".into(),
        },
    );

    let galaxy = galactic::Galaxy {
        scene: "bf2_gal1".into(),
        era_id: "gcw".into(),
        era: EraDef {
            sides: ["all".into(), "imp".into()],
            side_defs,
            bases: BTreeMap::new(),
            starts: BTreeMap::new(),
            site_values: BTreeMap::new(),
        },
        bodies,
        lanes: vec![("bes".into(), "nab".into()), ("nab".into(), "tat".into())],
        economy: Economy {
            start_credits: 100,
            fleet_cost_step: 100,
            units: BTreeMap::new(),
            cards: BTreeMap::new(),
            card_slots: 3,
            site_values: SiteValues {
                victory: 50,
                defeat: 20,
                turn: 2,
            },
            base_values: SiteValues {
                victory: 100,
                defeat: 35,
                turn: 6,
            },
            space_values: SiteValues {
                victory: 30,
                defeat: 10,
                turn: 0,
            },
            retired_hold_bonus: Default::default(),
            retired_base_hold_bonus: Default::default(),
        },
        bonuses: BTreeMap::new(),
        ai: AiTuning {
            turn_count: 5,
            fleet_score: 15,
            enemy_value_scale_permille: 500,
            threat_scale_permille: 500,
            aggression_permille: 1000,
        },
        space_pool: Vec::new(),
        digest: "test_digest".into(),
    };

    let mut sites = BTreeMap::new();
    sites.insert(
        "bf2.tat2".into(),
        SiteState {
            owner: SiteOwner::Side(0),
            dormant: false,
        },
    );
    sites.insert(
        "bf2.tat3".into(),
        SiteState {
            owner: SiteOwner::Side(1),
            dormant: false,
        },
    );
    sites.insert(
        "bf2.tan1".into(),
        SiteState {
            owner: SiteOwner::Side(0),
            dormant: true,
        },
    );
    sites.insert(
        "bf2.nab2".into(),
        SiteState {
            owner: SiteOwner::Side(0),
            dormant: false,
        },
    );
    sites.insert(
        "bf1.bes1".into(),
        SiteState {
            owner: SiteOwner::Neutral,
            dormant: false,
        },
    );

    let mut state = GcState {
        header: GcHeader {
            format: STATE_FORMAT_VERSION,
            build_id: "test".into(),
            galaxy_digest: "test_digest".into(),
        },
        galaxy,
        setup: GcSetup {
            kind: GcSetupKind::Scenario("all".into()),
            victory: VictoryRule::TotalConquest,
            difficulty: GcDifficulty::Normal,
            seed: 1,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        },
        rng: GcRng::from_seed(1),
        turn: 1,
        active_side: 0,
        sides: [
            SideState {
                code: "all".into(),
                controller: SideController::Local(vec![0]),
                credits: 100,
                owned_units: BTreeSet::new(),
                cards: [None, None, None],
                recent_battles: Vec::new(),
            },
            SideState {
                code: "imp".into(),
                controller: SideController::Ai,
                credits: 100,
                owned_units: BTreeSet::new(),
                cards: [None, None, None],
                recent_battles: Vec::new(),
            },
        ],
        sites,
        fleets: BTreeMap::new(),
        space_recent: Vec::new(),
        pending: None,
        winner: None,
        log: Vec::new(),
        seats: BTreeMap::new(),
    };
    state.set_fleet("nab", 0, true);

    let mut positions = BTreeMap::new();
    positions.insert("bes".into(), Vec3::new(-40.0, 0.0, 0.0));
    positions.insert("nab".into(), Vec3::new(0.0, 0.0, 0.0));
    positions.insert("tat".into(), Vec3::new(40.0, 0.0, 0.0));

    let mut orbitals = BTreeMap::new();
    orbitals.insert("tantive".into(), Vec3::new(45.0, 0.0, 0.0));

    (state, positions, orbitals)
}

#[test]
fn project_world_to_screen_center_offset_and_behind_camera() {
    let cam = Camera::default();
    let vp = [1280.0, 720.0];

    let center = project_world_to_screen(&cam, Vec3::new(0.0, 0.0, -10.0), vp).unwrap();
    assert!((center[0] - 640.0).abs() < 1e-3);
    assert!((center[1] - 360.0).abs() < 1e-3);

    let right_up = project_world_to_screen(&cam, Vec3::new(2.0, 2.0, -10.0), vp).unwrap();
    assert!(right_up[0] > 640.0, "positive X projects right of center");
    assert!(right_up[1] < 360.0, "positive Y projects above center");

    assert!(
        project_world_to_screen(&cam, Vec3::new(0.0, 0.0, 10.0), vp).is_none(),
        "point behind camera must not project"
    );
}

#[test]
fn pick_body_at_selects_nearest_within_radius_and_rejects_outside() {
    let (state, positions, _) = sample_state();
    let cam = camera_looking_at(Vec3::new(0.0, 0.0, 120.0), Vec3::ZERO, PS2_GAL_FOV_Y_RAD);
    let vp = [1280.0, 720.0];
    let projected = project_bodies_with_positions(&cam, &state, &positions, vp);
    assert_eq!(projected.len(), 3);

    let nab = projected.iter().find(|b| b.body_id == "nab").unwrap();
    let hit = pick_nearest_body(
        &projected,
        [nab.screen_pos[0] + 6.0, nab.screen_pos[1] - 4.0],
        DEFAULT_BODY_HIT_RADIUS_PX,
    );
    assert_eq!(hit.as_deref(), Some("nab"));

    let miss = pick_nearest_body(&projected, [10.0, 10.0], DEFAULT_BODY_HIT_RADIUS_PX);
    assert_eq!(miss, None);

    let lanes = project_lanes_with_positions(&cam, &state, &positions, vp);
    assert_eq!(lanes.len(), 2);
}

#[test]
fn pick_site_at_selects_beacon_and_maps_owner_and_dormant_visuals() {
    let (state, positions, orbitals) = sample_state();
    let cam = camera_looking_at(
        Vec3::new(40.0, 0.0, 60.0),
        Vec3::new(40.0, 0.0, 0.0),
        PS2_GAL_FOV_Y_RAD,
    );
    let vp = [1280.0, 720.0];
    let beacons =
        project_beacons_with_positions(&cam, &state, "tat", &positions, &orbitals, 72.0, vp);
    assert_eq!(beacons.len(), 3);

    let tat2 = beacons.iter().find(|b| b.site_id == "bf2.tat2").unwrap();
    let tat3 = beacons.iter().find(|b| b.site_id == "bf2.tat3").unwrap();
    let tan1 = beacons.iter().find(|b| b.site_id == "bf2.tan1").unwrap();
    assert_eq!(tat2.visual, BeaconVisual::Side(0));
    assert_eq!(tat3.visual, BeaconVisual::Side(1));
    assert_eq!(tan1.visual, BeaconVisual::Dormant);
    assert!(tan1.is_orbital);

    let picked = pick_nearest_site(
        &beacons,
        [tat3.screen_pos[0] + 3.0, tat3.screen_pos[1]],
        DEFAULT_SITE_HIT_RADIUS_PX,
    );
    assert_eq!(picked.as_deref(), Some("bf2.tat3"));
    assert_eq!(
        pick_nearest_site(&beacons, [0.0, 0.0], DEFAULT_SITE_HIT_RADIUS_PX),
        None
    );
}

#[test]
fn stick_nav_press_and_release_hysteresis() {
    let mut nav = StickNav::new();
    let cur = [640.0, 360.0];
    let neighbours = [("east", [800.0, 360.0]), ("west", [480.0, 360.0])];

    assert_eq!(nav.step([0.63, 0.0], cur, &neighbours), None);
    assert!(nav.is_armed());

    assert_eq!(
        nav.step([0.64, 0.0], cur, &neighbours).as_deref(),
        Some("east")
    );
    assert!(!nav.is_armed());

    assert_eq!(nav.step([0.90, 0.0], cur, &neighbours), None);
    assert_eq!(nav.step([0.11, 0.0], cur, &neighbours), None);
    assert!(!nav.is_armed());

    assert_eq!(nav.step([0.10, 0.0], cur, &neighbours), None);
    assert!(nav.is_armed());

    assert_eq!(
        nav.step([-0.80, 0.0], cur, &neighbours).as_deref(),
        Some("west")
    );
    assert!(!nav.is_armed());
}

#[test]
fn stick_nav_picks_best_matching_lane_neighbour_by_screen_direction() {
    let mut nav = StickNav::new();
    let cur = [640.0, 360.0];
    let neighbours = [
        ("north", [640.0, 200.0]),
        ("east", [820.0, 360.0]),
        ("south", [640.0, 520.0]),
        ("west", [460.0, 360.0]),
    ];

    assert_eq!(
        nav.step([0.0, 0.9], cur, &neighbours).as_deref(),
        Some("north")
    );
    nav.reset();

    assert_eq!(
        nav.step([0.85, -0.25], cur, &neighbours).as_deref(),
        Some("east")
    );
    nav.reset();
    assert_eq!(
        nav.step([0.20, -0.90], cur, &neighbours).as_deref(),
        Some("south")
    );
    nav.reset();

    let east_only = [("east", [820.0, 360.0])];
    assert_eq!(nav.step([-1.0, 0.0], cur, &east_only), None);
}

#[test]
fn camera_lerp_and_fallback_body_camera_frame_target() {
    let a = camera_looking_at(Vec3::new(0.0, 100.0, 100.0), Vec3::ZERO, PS2_GAL_FOV_Y_RAD);
    let b = camera_looking_at(Vec3::new(20.0, 10.0, 30.0), Vec3::new(20.0, 0.0, 0.0), 0.8);
    let mid = lerp_camera(a, b, 0.5);
    assert!((mid.position.x - 10.0).abs() < 1e-4);
    assert!((mid.position.y - 55.0).abs() < 1e-4);
    assert!((mid.fov_y - (PS2_GAL_FOV_Y_RAD + 0.8) * 0.5).abs() < 1e-4);

    let pos = Vec3::new(-145.0, 6.0, -51.0);
    let fallback = camera_looking_at(pos + Vec3::new(0.0, 3.0, 12.0), pos, PS2_GAL_FOV_Y_RAD);
    let projected = project_world_to_screen(&fallback, pos, [1280.0, 720.0]).unwrap();
    assert!((projected[0] - 640.0).abs() < 1.0);
    assert!((projected[1] - 360.0).abs() < 1.0);
}

#[test]
fn pad_only_navigation_sequence_move_select_fleet_move_and_open_body() {
    let (mut state, positions, _) = sample_state();
    let cam = camera_looking_at(Vec3::new(0.0, 0.0, 120.0), Vec3::ZERO, PS2_GAL_FOV_Y_RAD);
    let vp = [1280.0, 720.0];
    let mut nav = GalaxyNavState::new("bes");

    let proj = project_bodies_with_positions(&cam, &state, &positions, vp);
    let ev = nav.step(
        GalaxyNavInput {
            stick: [0.95, 0.0],
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::CursorMoved("nab".into())));

    assert_eq!(nav.step(GalaxyNavInput::default(), &state, &proj), None);

    let ev = nav.step(
        GalaxyNavInput {
            confirm: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::FleetSelected("nab".into())));

    let ev = nav.step(
        GalaxyNavInput {
            stick: [0.95, 0.0],
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::CursorMoved("tat".into())));

    let ev = nav.step(
        GalaxyNavInput {
            confirm: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(
        ev,
        Some(GalaxyNavEvent::MoveFleet {
            from: "nab".into(),
            to: "tat".into(),
        })
    );
    state.set_fleet("nab", 0, false);
    state.set_fleet("tat", 0, true);

    let proj = project_bodies_with_positions(&cam, &state, &positions, vp);
    assert_eq!(
        nav.step(
            GalaxyNavInput {
                confirm: true,
                ..Default::default()
            },
            &state,
            &proj,
        ),
        Some(GalaxyNavEvent::FleetSelected("tat".into()))
    );
    let ev = nav.step(
        GalaxyNavInput {
            confirm: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::OpenedBody("tat".into())));
    assert_eq!(nav.camera_mode, GalaxyCameraMode::Body("tat".into()));

    let ev = nav.step(
        GalaxyNavInput {
            back: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::ClosedBody));
    assert_eq!(nav.camera_mode, GalaxyCameraMode::Overview);
}

#[test]
fn keyboard_only_navigation_sequence_move_select_fleet_move_and_open_body() {
    let (mut state, positions, _) = sample_state();
    let cam = camera_looking_at(Vec3::new(0.0, 0.0, 120.0), Vec3::ZERO, PS2_GAL_FOV_Y_RAD);
    let vp = [1280.0, 720.0];
    let mut nav = GalaxyNavState::new("tat");

    let proj = project_bodies_with_positions(&cam, &state, &positions, vp);
    let ev = nav.step(
        GalaxyNavInput {
            cycle_fleet_next: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::FleetSelected("nab".into())));
    assert_eq!(nav.cursor_body, "nab");

    let ev = nav.step(
        GalaxyNavInput {
            stick: [-1.0, 0.0],
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(ev, Some(GalaxyNavEvent::CursorMoved("bes".into())));

    let ev = nav.step(
        GalaxyNavInput {
            confirm: true,
            ..Default::default()
        },
        &state,
        &proj,
    );
    assert_eq!(
        ev,
        Some(GalaxyNavEvent::MoveFleet {
            from: "nab".into(),
            to: "bes".into(),
        })
    );
    state.set_fleet("nab", 0, false);
    state.set_fleet("bes", 0, true);

    let proj = project_bodies_with_positions(&cam, &state, &positions, vp);
    assert_eq!(
        nav.step(
            GalaxyNavInput {
                confirm: true,
                ..Default::default()
            },
            &state,
            &proj,
        ),
        Some(GalaxyNavEvent::FleetSelected("bes".into()))
    );
    assert_eq!(
        nav.step(
            GalaxyNavInput {
                confirm: true,
                ..Default::default()
            },
            &state,
            &proj,
        ),
        Some(GalaxyNavEvent::OpenedBody("bes".into()))
    );
    assert_eq!(nav.camera_mode, GalaxyCameraMode::Body("bes".into()));
}

#[test]
#[ignore = "requires GPU adapter and baked bf2_gal1"]
fn galaxy_view_renders_overview_and_body_zoom() {
    let root = game::assets::baked_root();
    let mut r = Renderer::new_headless(640, 480).expect("headless GPU");
    let mut view = GalaxyView::load(&root, &mut r).expect("bf2_gal1 loads");
    let (state, _, _) = sample_state();

    let overview = view.advance_and_build(&state, 0.0);
    assert!(!overview.draws.is_empty(), "overview should emit draws");
    r.set_point_lights(overview.lights);
    r.set_particles(overview.particles);
    r.render(&overview.camera, &overview.draws, [0.0, 0.0, 0.0, 1.0])
        .expect("render overview");

    view.set_camera_mode(GalaxyCameraMode::Body("tat".into()));
    view.snap_camera(&state);
    let body = view.advance_and_build(&state, 0.1);
    assert!(!body.draws.is_empty(), "body view should emit draws");
    r.set_point_lights(body.lights);
    r.set_particles(body.particles);
    r.render(&body.camera, &body.draws, [0.0, 0.0, 0.0, 1.0])
        .expect("render body view");
}

/// The body view frames its globe whole and centred in the space the site
/// list leaves, at 4:3, 16:9 and 21:9, from any line of sight.
#[test]
fn the_body_camera_frames_the_globe_in_the_free_area() {
    let centre = Vec3::new(-145.0, 6.0, -51.0);
    let radius = 7.5;
    for viewport in [
        [1440.0, 1080.0],
        [1920.0, 1080.0],
        [2560.0, 1080.0],
        [1280.0, 720.0],
    ] {
        let area = ui::shell_ps2::galactic::body_globe_area(viewport);
        for dir in [
            Vec3::new(0.3, -0.4, -1.0),
            Vec3::new(-1.0, 0.1, 0.2),
            Vec3::NEG_Z,
        ] {
            let cam = frame_globe(dir, centre, radius, PS2_GAL_FOV_Y_RAD, viewport, area, 0.86);
            // Every point of the sphere lands inside the area, and the disc
            // spans most of it, centred.
            let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for i in 0..48 {
                for j in 1..24 {
                    let (a, e) = (TAU * i as f32 / 48.0, PI * j as f32 / 24.0);
                    let n = Vec3::new(e.sin() * a.cos(), e.cos(), e.sin() * a.sin());
                    let p = project_world_to_screen(&cam, centre + n * radius, viewport).unwrap();
                    b = [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ];
                }
            }
            let tag = format!("{viewport:?} {dir:?}: {b:?} in {area:?}");
            assert!(b[0] >= area[0] && b[1] >= area[1], "{tag}");
            assert!(b[2] <= area[2] && b[3] <= area[3], "{tag}");
            let mid = [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
            let want = [(area[0] + area[2]) * 0.5, (area[1] + area[3]) * 0.5];
            assert!(
                (mid[0] - want[0]).abs() < 4.0 && (mid[1] - want[1]).abs() < 4.0,
                "{tag}"
            );
            let fit =
                ((b[2] - b[0]) / (area[2] - area[0])).max((b[3] - b[1]) / (area[3] - area[1]));
            assert!(fit > 0.8, "{tag}: the globe fills its area");
        }
    }
}

#[test]
fn zoom1_tracks_selected_planet_and_mode_for_ui_maps_zoom_toggle() {
    let (_, anchors, _) = sample_state();
    let tat = anchors["tat"];
    // The camera target_camera builds for Zoom 1, and the overview's.
    let z1 = zoom_camera(tat, ZOOM1_OFFSET, ZOOM1_PITCH_ADD);
    let z0 = zoom_camera(OVERVIEW_TARGET, ZOOM0_OFFSET, ZOOM0_PITCH_ADD);
    assert!((z0.position - (OVERVIEW_TARGET + Vec3::new(0.0, 200.0, 480.0))).length() < 0.01);
    // Each looks down its offset's slope plus the extra pitch.
    assert!(
        (z0.pitch - (-(200.0f32).atan2(480.0) - 0.05)).abs() < 1e-4,
        "{}",
        z0.pitch
    );
    assert!(
        (z1.pitch - (-(100.0f32).atan2(150.0) - 0.025)).abs() < 1e-4,
        "{}",
        z1.pitch
    );
    let expected_z1 = tat + Vec3::new(0.0, 100.0, 150.0);
    assert!(
        (z1.position - expected_z1).length() < 0.01,
        "Zoom 1 camera should offset (0, 100, 150) from selected planet: got {:?}",
        z1.position
    );
    assert!(
        z1.pitch < 0.0,
        "Zoom 1 camera should pitch downward onto the galaxy plane: got {}",
        z1.pitch
    );

    let mut gc = ui::shell_ps2::galactic::GcUiState {
        screen: ui::shell_ps2::galactic::GcScreen::GalaxyOverview,
        bodies: vec![ui::shell_ps2::galactic::GcBodySummary {
            id: "tat".into(),
            name: "Tatooine".into(),
            kind: "Planet".into(),
            owner_side: Some(0),
            owner_label: "Rebels".into(),
            held_by: Some(0),
            has_own_fleet: true,
            has_enemy_fleet: false,
            can_move_here: false,
            can_build_fleet: false,
            neighbors: Vec::new(),
            sites: Vec::new(),
            description: String::new(),
        }],
        selected_body: 0,
        galaxy_zoom_out: false,
        ..Default::default()
    };
    assert_eq!(
        GalaxyView::mode_for_ui(&gc),
        GalaxyCameraMode::Zoom1("tat".into())
    );
    gc.galaxy_zoom_out = true;
    assert_eq!(GalaxyView::mode_for_ui(&gc), GalaxyCameraMode::Overview);
    gc.screen = ui::shell_ps2::galactic::GcScreen::BodyView;
    assert_eq!(
        GalaxyView::mode_for_ui(&gc),
        GalaxyCameraMode::Body("tat".into())
    );
}

/// The fleet markers: none without fleets, none behind the camera, one per
/// side present otherwise, sized by distance; the moving side's fleets
/// pulse, the picked one brightens, and its target gets a ghost stroke. A
/// sheet the bake lacks comes back empty.
#[test]
fn fleet_markers_cull_behind_the_camera_and_pulse_only_the_mover() {
    let (mut state, anchors, _) = sample_state();
    let vp = [1280.0, 720.0];
    let anchor = |body: &Body, side: u8| {
        let id = state_body_id(body);
        let x = if side == 0 { -5.0 } else { 5.0 };
        Mat4::from_translation(anchors[id.as_str()] + Vec3::new(x, 0.0, 0.0))
    };
    let all = |name: &str| name.to_owned();
    let cam = zoom_camera(anchors["nab"], ZOOM1_OFFSET, ZOOM1_PITCH_ADD);

    let mut empty = state.clone();
    empty.fleets.clear();
    assert!(fleet_markers(&empty, &cam, vp, anchor, all, None, None).is_empty());

    state.set_fleet("nab", 1, true);
    let m = fleet_markers(&state, &cam, vp, anchor, all, Some("nab"), None);
    assert_eq!(m.len(), 2, "{m:?}");
    let mine = m.iter().find(|f| f.side == 0).unwrap();
    let theirs = m.iter().find(|f| f.side == 1).unwrap();
    assert!(
        mine.pulsing && mine.picked && !theirs.pulsing && !theirs.picked,
        "{m:?}"
    );
    // A picked fleet's target gets the mover's stroke alone.
    let m = fleet_markers(&state, &cam, vp, anchor, all, Some("nab"), Some("tat"));
    let ghost = m.iter().find(|f| f.ghost).expect("a ghost at the target");
    assert!(ghost.body_id == "tat" && ghost.side == 0 && ghost.icon.is_empty());
    assert!(!ghost.stroke.is_empty() && ghost.pulsing);
    let dist = (cam.position - (anchors["nab"] + Vec3::new(-5.0, 0.0, 0.0))).length();
    let focal = 0.5 * vp[1] / (0.5 * cam.fov_y).tan();
    assert!((mine.size_px - focal * FLEET_BILLBOARD_WORLD / dist).abs() < 1e-3);

    // A camera looking away from every fleet draws none.
    let mut away = cam;
    away.yaw += PI;
    assert!(fleet_markers(&state, &away, vp, anchor, all, None, None).is_empty());

    // An older bake without the fleet sheets: empty names, the UI's pip.
    let none = |_: &str| String::new();
    let m = fleet_markers(&state, &cam, vp, anchor, none, None, None);
    assert!(m.iter().all(|f| f.icon.is_empty() && f.stroke.is_empty()));
}

fn state_body_id(body: &Body) -> String {
    match &body.anchor {
        Anchor::Entity(n) | Anchor::Slot(n) => n.clone(),
        Anchor::Pos(_) => String::new(),
    }
}

/// Every GC sheet the screens draw by fixed name is one the bake extracts.
#[test]
fn the_fixed_gc_sheets_are_baked() {
    for name in ui::shell_ps2::galactic::GC_FIXED_SHEETS {
        assert!(bake::shell::GC_SHELL_TEXTURES.contains(&name), "{name}");
    }
}

/// The planet screen's globe framing counts the sites its list shows: a
/// space site never makes a planet a multi-site one.
#[test]
fn a_space_site_does_not_count_toward_the_site_list() {
    let (state, _, _) = sample_state();
    let nab = &state.galaxy.bodies["nab"];
    assert_eq!(listed_sites(nab), 1);
    let mut with_space = nab.clone();
    let mut space = nab.sites.values().next().unwrap().clone();
    space.role = SiteRole::Space;
    with_space.sites.insert("bf2.spa1".into(), space);
    assert_eq!(with_space.sites.len(), 2);
    assert_eq!(
        listed_sites(&with_space),
        1,
        "one ground + one space is single-site"
    );
    // Tatooine: two ground sites and an orbital one, all listed.
    assert_eq!(listed_sites(&state.galaxy.bodies["tat"]), 3);
}

#[test]
fn the_bonus_arc_and_card_rows_sit_at_the_ps2_places() {
    use super::showcase::{bonus_arc, card_pick_row, held_slot, shell_place, SHELL_AXES};
    let [kx, ky] = SHELL_AXES;
    // The selected card on the radius-29 arc in front, its neighbours on
    // radius 25 at 0.25 rad steps, nearest first; cos <= 0 is culled. The
    // arc's container sits at the screen centre: depth 0.01 pushes it back
    // by 4.434.
    let arc = bonus_arc(20, 2);
    assert_eq!(arc[0].index, 2);
    assert!((arc[0].pos - Vec3::new(0.0, -2.0 * ky, -26.0 - 4.434)).length() < 1e-3);
    let next = arc.iter().find(|p| p.index == 3).unwrap();
    let t = Vec3::new(25.0 * 0.25f32.sin(), -2.0, -55.0 + 25.0 * 0.25f32.cos());
    assert!((next.pos - shell_place([0.5, 0.5], Vec3::ZERO, 0.01, t)).length() < 1e-4);
    assert!(arc
        .iter()
        .all(|p| (p.index as f32 - 2.0).abs() * 0.25 < FRAC_PI_2));
    assert_eq!(
        arc.len(),
        9,
        "cards 0..=8: 2 behind, 6 ahead before cos turns <= 0"
    );
    // Held slots: x -8.625 / -2.875 / 2.875, y 4.5, z -35 as translation
    // and as element position, under the top-right container, depth 0.015.
    let t = Vec3::new(-8.625, 4.5, -35.0);
    assert_eq!(held_slot(0), shell_place([1.0, 0.0], t, 0.015, t));
    let step = held_slot(1) - held_slot(0);
    assert!((step - Vec3::new(5.75 * kx * 1.015, 0.0, 0.0)).length() < 1e-4);
    // Card Pick: x = (i - n / 2) * 6 with the script's 1-based i, z -25,
    // straight on the screen (anchor 0, 0); the selected card does not move.
    let xs = |n, sel| {
        card_pick_row(n, sel)
            .iter()
            .map(|p| p.pos.x)
            .collect::<Vec<_>>()
    };
    let at = |x: f32| shell_place([0.0, 0.0], Vec3::ZERO, 0.01, Vec3::new(x, 0.0, -25.0));
    assert_eq!(xs(1, 0), [at(3.0).x]);
    assert_eq!(xs(3, 0), [at(-3.0).x, at(3.0).x, at(9.0).x]);
    assert_eq!(xs(3, 2), xs(3, 0));
    let row = card_pick_row(3, 1);
    assert!(row
        .iter()
        .all(|p| p.pos.y == at(0.0).y && p.pos.z == at(0.0).z));
    let shades: Vec<f32> = row.iter().map(|p| p.shade).collect();
    assert_eq!(shades, [0.5, 1.0, 0.5]);
}

/// The cards' boxes at 640 x 480 against the PS2's frames (PCSX2 frames
/// 06 and 09 for the Bonus screen, 13 for Card Pick; the box of each
/// card's bright frame): centres within 3 pixels. Sizes: the plate's
/// outer rim against the frames' rim (25% of the crop's range), within
/// 5%; on the PS2 Card Pick's rim is lost in the models behind it.
#[test]
fn the_cards_land_where_the_ps2_draws_them() {
    use super::showcase::{bonus_arc, card_pick_row, card_rect, held_slot, CardPlace};
    use super::showcase::{CARD_HALF_FALLBACK, SHELL_FOV_Y};
    let rect =
        |p: &CardPlace| card_rect(SHELL_FOV_Y, [640.0, 480.0], p, CARD_HALF_FALLBACK).unwrap();
    let centre = |p: &CardPlace| {
        let r = rect(p);
        [0.5 * (r[0] + r[2]), 0.5 * (r[1] + r[3])]
    };
    let size = |p: &CardPlace| {
        let r = rect(p);
        [r[2] - r[0], r[3] - r[1]]
    };
    let slot = |i| CardPlace {
        index: i,
        pos: held_slot(i),
        yaw: 0.0,
        shade: 1.0,
    };
    let cases = [
        (centre(&slot(0)), [248.0, 156.5]),
        (centre(&slot(1)), [326.5, 156.5]),
        (centre(&slot(2)), [404.5, 156.5]),
        (centre(&bonus_arc(9, 0)[0]), [320.0, 272.0]),
        (centre(&card_pick_row(1, 0)[0]), [334.5, 208.5]),
    ];
    for (k, (got, ps2)) in cases.iter().enumerate() {
        for a in 0..2 {
            assert!(
                (got[a] - ps2[a]).abs() < 3.0,
                "case {k}: {got:?} vs {ps2:?}"
            );
        }
    }
    let sizes = [
        (size(&slot(1)), [76.0, 70.0]),
        (size(&slot(2)), [76.0, 70.0]),
        (size(&bonus_arc(9, 0)[0]), [104.0, 96.0]),
    ];
    for (k, (got, ps2)) in sizes.iter().enumerate() {
        for a in 0..2 {
            assert!(
                (got[a] / ps2[a] - 1.0).abs() < 0.05,
                "size {k}: {got:?} vs {ps2:?}"
            );
        }
    }
}

#[test]
fn a_cards_pointer_box_is_the_box_it_draws_in() {
    use super::showcase::{
        bonus_arc, card_model, card_pick_row, card_rect, shell_projection, CARD_HALF_FALLBACK,
        SHELL_FOV_Y,
    };
    let half = CARD_HALF_FALLBACK;
    let camera = Camera {
        position: Vec3::new(30.0, 12.0, -40.0),
        yaw: 0.7,
        pitch: -0.2,
        roll: 0.0,
        fov_y: 0.6,
        ..Camera::default()
    };
    // Drawn as push_showcase draws it: the shell pass's projection under the
    // scene camera.
    let cam_world = camera.view().inverse() * shell_projection(camera.fov_y, SHELL_FOV_Y);
    for viewport in [[1280.0, 720.0], [1024.0, 768.0], [2560.0, 1080.0]] {
        for place in bonus_arc(9, 4).into_iter().chain(card_pick_row(3, 1)) {
            // The plate's corners as drawn (on XZ in the mesh), projected
            // through the render camera.
            let model = cam_world * card_model(&place);
            let mut drawn = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for (x, z) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let w = model.transform_point3(Vec3::new(x * half[0], 0.0, z * half[1]));
                let [sx, sy] = project_world_to_screen(&camera, w, viewport).unwrap();
                drawn = [
                    drawn[0].min(sx),
                    drawn[1].min(sy),
                    drawn[2].max(sx),
                    drawn[3].max(sy),
                ];
            }
            let hit = card_rect(SHELL_FOV_Y, viewport, &place, half).unwrap();
            for k in 0..4 {
                assert!(
                    (hit[k] - drawn[k]).abs() < 0.5,
                    "{viewport:?} {place:?}: {hit:?} vs {drawn:?}"
                );
            }
        }
    }
}

/// A fleet icon sits by its node (OneTimeInit's fixed offset), never at the
/// authored model anchor: star17's lies about 36 units off, halfway to
/// Mygeeto (bf2_gal1), which drew a fleet mid-lane.
#[test]
fn fleet_icons_sit_by_their_node() {
    let star17 = Vec3::new(71.0, 2.0, -6.0);
    for side in [0u8, 1] {
        let at = fleet_icon_at(star17, side).w_axis.truncate();
        assert!((at - star17).length() < 14.0, "side {side}: {at}");
    }
    let a = fleet_icon_at(star17, 0).w_axis.truncate();
    let b = fleet_icon_at(star17, 1).w_axis.truncate();
    // The two sides sit either side of the node.
    assert!(a.x > star17.x && b.x < star17.x);
    assert_eq!(a.z, b.z);
}

/// The Bonus screen darkens the scene behind its cards; Card Pick does not.
#[test]
fn only_the_bonus_screen_darkens_the_scene() {
    use super::showcase::{dim_for_cards, CARD_BACKDROP};
    use render::{ParticleDraw, ParticleShape};
    let glow = || {
        vec![ParticleDraw {
            shape: ParticleShape::Cloud {
                pos: Vec3::ZERO,
                half: 1.0,
                angle: 0.0,
                gain: 1.0,
            },
            key: Vec3::ZERO,
            color: [200, 200, 200, 255],
            texture: None,
            additive: true,
        }]
    };
    let bonus = GalaxyShowcase::PurchaseCards {
        cards: vec![],
        selected: 0,
        held: [None, None, None],
    };
    let mut p = glow();
    dim_for_cards(&bonus, &mut [], &mut p);
    let c = (200.0 * CARD_BACKDROP) as u8;
    assert_eq!(p[0].color, [c, c, c, 255]);
    let pick = GalaxyShowcase::BattleCardPick {
        cards: vec![],
        selected: 0,
    };
    let mut p = glow();
    dim_for_cards(&pick, &mut [], &mut p);
    assert_eq!(p[0].color, [200, 200, 200, 255]);
}

/// Zoom 2 (body focus, Card Pick, Battle, Results) hides the galaxy disc,
/// every system ring set and every planet but the selected one, as the
/// original's per-frame zoom fade does; Zoom 0 and 1 hide nothing.
#[test]
fn zoom2_shows_only_the_selected_planet() {
    let (state, _, _) = sample_state();
    let ids: Vec<&String> = state.galaxy.bodies.keys().collect();
    assert!(ids.len() >= 3);
    for sel in &ids {
        let mode = GalaxyCameraMode::Body((*sel).clone());
        assert!(!scene::galaxy_shown(&mode));
        let shown: Vec<&&String> = ids.iter().filter(|b| scene::body_shown(&mode, b)).collect();
        assert_eq!(shown, vec![sel], "Zoom 2 on {sel}");
    }
    for mode in [
        GalaxyCameraMode::Overview,
        GalaxyCameraMode::Zoom1("tat".into()),
    ] {
        assert!(scene::galaxy_shown(&mode));
        assert!(ids.iter().all(|b| scene::body_shown(&mode, b)), "{mode:?}");
    }
}

/// The same rule on the baked scene: at Zoom 2 on Tatooine only Tatooine's
/// globe and orbital prop draw; the overview adds the disc, the rings and
/// the other globes. Yavin 4 keeps its gas giant, which the original never
/// hides.
#[test]
#[ignore = "requires GPU adapter and baked bf2_gal1"]
fn zoom2_scene_draws_only_the_selected_globe() {
    let root = game::assets::baked_root();
    let mut r = Renderer::new_headless(64, 48).expect("headless GPU");
    let mut view = GalaxyView::load(&root, &mut r).expect("bf2_gal1 loads");
    let (state, _, _) = sample_state();
    let tat = view.planets.get("tat").expect("tat globe").draws.len();
    let nab = view.planets.get("nab").expect("nab globe").draws.len();
    // Tatooine's space site flies the Tantive IV model.
    let tantive = view
        .orbital_props
        .get("tantive")
        .map_or(0, |g| g.draws.len());
    assert!(tat > 0 && nab > 0);

    view.set_camera_mode(GalaxyCameraMode::Body("tat".into()));
    let mut zoom2 = Vec::new();
    view.push_scene(&state, &mut zoom2);
    assert_eq!(
        zoom2.len(),
        tat + tantive,
        "Zoom 2 draws only the selected body"
    );

    view.set_camera_mode(GalaxyCameraMode::Overview);
    let mut overview = Vec::new();
    view.push_scene(&state, &mut overview);
    let gal = view.galaxy.as_ref().map_or(0, |g| g.draws.len());
    let rings: usize = view.systems.values().map(|g| g.draws.len()).sum();
    assert!(gal > 0 && rings > 0);
    assert!(
        overview.len() >= gal + rings + tat + nab,
        "{}",
        overview.len()
    );

    let mut state = state;
    let mut yav = state.galaxy.bodies["nab"].clone();
    yav.anchor = Anchor::Entity("yav".into());
    yav.sites.clear();
    state.galaxy.bodies.insert("yav".into(), yav);
    let globe = |k: &str| view.planets.get(k).map_or(0, |g| g.draws.len());
    let (moon, giant) = (globe("yav"), globe("yav_giant"));
    assert!(moon > 0 && giant > 0);
    view.set_camera_mode(GalaxyCameraMode::Body("yav".into()));
    let mut zoom2 = Vec::new();
    view.push_scene(&state, &mut zoom2);
    assert_eq!(zoom2.len(), moon + giant, "Yavin 4 keeps its gas giant");
}
