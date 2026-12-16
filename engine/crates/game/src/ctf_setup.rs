//! The CTF round setup every runner shares: the battle builder and the
//! sweep build a ground or space CTF round's state, its AI goals and its
//! per-side targets here (card GCTF).

use crate::walk::WalkSim;

/// The capture region each sim team must carry the flag into.
///
/// Every retail One-Flag script names mission team 1 the attacker and team 2
/// the defender (`teamATT = 1`, `teamDEF = 2`, or the `IMP`/`ALL`/`REP`/`CIS`
/// globals that resolve to those numbers). `Start` activates
/// `captureRegionATT` for the attacker and `captureRegionDEF` for the
/// defender, and the two `OnEnterRegion` handlers accept only a carrier whose
/// team matches (`objectiveoneflagctf.luac` proto 5's registrations, protos
/// 14 and 15). The sim's team order can differ from the mission's when
/// `--teams` overrides the pair, so match the mission team by faction.
pub fn ctf_capture_goals(
    mission_factions: [&str; 2],
    sim_factions: [&str; 2],
    att: glam::Vec3,
    def: glam::Vec3,
) -> [glam::Vec3; 2] {
    ctf_mission_slots(mission_factions, sim_factions).map(|r| [att, def][r])
}

/// Each sim team's mission team (0 = mission team 1, the 1-flag attacker;
/// 1 = mission team 2), matched by faction. Always one each: when only one
/// sim team's faction is in the mission (a partial `--teams` override), the
/// other takes the remaining mission team; when neither is, the slots stay
/// in order. The capture region's position, radius and authored area all
/// follow this one mapping.
pub fn ctf_mission_slots(mission_factions: [&str; 2], sim_factions: [&str; 2]) -> [usize; 2] {
    let found = sim_factions.map(|faction| {
        mission_factions
            .iter()
            .position(|f| f.eq_ignore_ascii_case(faction))
    });
    match found {
        [Some(a), Some(b)] if a != b => [a, b],
        [Some(a), _] => [a, 1 - a],
        [None, Some(b)] => [1 - b, b],
        [None, None] => [0, 1],
    }
}

/// The CTF AI goal weight of each team's offense in a ground 1-flag round:
/// `objectiveoneflagctf.luac` gives every team CTFOffense 100 (checked
/// against the original game; card GCTF). Space keeps 80.
pub const GROUND_ONE_FLAG_OFFENSE: f32 = 100.0;

/// A CTF round on a space map: a `_spa` key or a placed space flag icon.
pub fn ctf_space_map(
    m: &crate::mission::MissionDef,
    instances: &[manifest::ManifestInstance],
) -> bool {
    m.map.contains("_spa")
        || instances
            .iter()
            .any(|i| i.class.eq_ignore_ascii_case("com_icon_spaceflag"))
}

/// Where a 1-flag round's flag starts and resets: on a ground map the placed
/// flag instance, else (no such instance, or space) its home region's centre.
pub fn one_flag_home(
    flag: &str,
    instances: &[manifest::ManifestInstance],
    space: bool,
    home_region: glam::Vec3,
) -> glam::Vec3 {
    if space || flag.is_empty() {
        return home_region;
    }
    instances
        .iter()
        .find(|i| i.name.eq_ignore_ascii_case(flag))
        .map_or(home_region, |i| glam::Vec3::from(i.translation))
}

/// The placed `Team` property (1 or 2) of the first instance named `name`.
fn placed_flag_team(instances: &[manifest::ManifestInstance], name: &str) -> Option<u8> {
    let key = crate::classdb::fnv1a_lowercase("Team");
    instances
        .iter()
        .find(|i| i.name.eq_ignore_ascii_case(name))?
        .props
        .iter()
        .rev()
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| v.trim().parse::<u8>().ok())
        .filter(|t| (1..=2).contains(t))
}

/// A 2-flag mission's flags in mission team order (team 1's flag first),
/// before any faction swap. A flag belongs to the team its placed instance's
/// `Team` property names, not to its place in the script: kas2 and mus1 add
/// team 2's flag first (checked against the original game; the mod bake
/// orders by the same property). Script order when the placed teams do not
/// say otherwise, and always on space maps. A 1-flag mission's list as is.
pub fn ordered_ctf_flags<'a>(
    ctf: &'a crate::mission::CtfDef,
    instances: &[manifest::ManifestInstance],
    space: bool,
) -> Vec<&'a crate::mission::CtfFlagDef> {
    let mut flags: Vec<&crate::mission::CtfFlagDef> = ctf.flags.iter().collect();
    if !space && flags.len() >= 2 {
        let teams = [0, 1].map(|i| placed_flag_team(instances, &flags[i].name));
        if matches!(
            teams,
            [Some(2), Some(1)] | [Some(2), None] | [None, Some(1)]
        ) {
            flags.swap(0, 1);
        }
    }
    flags
}

/// The authored region named `name`, as the sim's region shape.
pub fn capture_area(
    manifest: &crate::assets::Manifest,
    name: &str,
) -> Option<core::region::Region> {
    if name.is_empty() {
        return None;
    }
    let r = manifest
        .regions
        .iter()
        .find(|r| r.name.eq_ignore_ascii_case(name))?;
    core::region::Region::from_rows(&r.shape, r.rotation, r.translation, r.size)
}

/// Where a ground carrier walks to capture in `area`: the floor under the
/// region's centre, found from the region's top down by `floor` (the floor
/// height under a point, probing from a height), when a soldier standing
/// there touches the region. An authored base's centre stands metres above
/// its floor (kas2 9 m, tan1 11 m), and a walk to a point in the air
/// locates its goal by height as well. `None` keeps the centre.
pub fn carry_point(
    area: &core::region::Region,
    floor: impl Fn(glam::Vec3, f32) -> Option<f32>,
) -> Option<glam::Vec3> {
    use core::fmath::FloatExt;
    let c = area.center;
    let top = c.y + area.size.y.fmax(area.w);
    let y = floor(glam::Vec3::new(c.x, top, c.z), top)?;
    let p = glam::Vec3::new(c.x, y, c.z);
    let (lift, radius) = core::sim::soldier_blast_sphere(core::soldier::Stance::Stand);
    area.touches_sphere(p + glam::Vec3::Y * lift, radius)
        .then_some(p)
}

/// The 2-flag CTFOffense weight of each sim team: the original's 70
/// (`objectivectf.luac`, CTFOffense 70 / CTFDefense 30, checked against the
/// original game), or the mission's per-team weights (card GCTF), each
/// clamped to 0..=100. The defense takes the rest of 100.
pub fn two_flag_offense(weights: Option<(u32, u32)>, swapped: bool) -> [f32; 2] {
    ctf_offense(weights, swapped, 70.0)
}

/// Each sim team's CTF offense weight: the mission's per-team weights (card
/// GCTF), each clamped to 0..=100 and swap-aware, or `default` for both.
fn ctf_offense(weights: Option<(u32, u32)>, swapped: bool, default: f32) -> [f32; 2] {
    let Some((a, b)) = weights else {
        return [default, default];
    };
    let w = [a.min(100) as f32, b.min(100) as f32];
    if swapped {
        [w[1], w[0]]
    } else {
        w
    }
}

/// Install `ctf_def`'s round on `walk`: flags, capture regions, per-side
/// targets, hidden posts and the AI goals. Called after the opening wave.
pub fn install(
    walk: &mut WalkSim,
    scene: &crate::assets::Scene,
    m: &crate::mission::MissionDef,
    ctf_def: &crate::mission::CtfDef,
    classes_dir: &std::path::Path,
) -> anyhow::Result<()> {
    let score_limit = ctf_def
        .score_limit
        .unwrap_or(core::sim::DEFAULT_CTF_SCORE_LIMIT);
    let find_region = |name: &str| -> (glam::Vec3, Option<f32>) {
        if let Some(r) = scene
            .manifest
            .regions
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(name))
        {
            let r_obj =
                core::region::Region::from_rows(&r.shape, r.rotation, r.translation, r.size);
            let radius = r_obj.map(|reg| match reg.shape {
                core::region::Shape::Sphere => reg.w,
                core::region::Shape::Cylinder => reg.size.x,
                core::region::Shape::Box => core::fmath::FloatExt::fmax(reg.size.x, reg.size.z),
            });
            return (
                glam::Vec3::from(r.translation),
                radius.map(|rad| rad.clamp(2.5, 25.0)),
            );
        }
        let pos = scene
            .manifest
            .instances
            .iter()
            .find(|i| i.name.eq_ignore_ascii_case(name))
            .map(|i| glam::Vec3::from(i.translation))
            .unwrap_or(glam::Vec3::ZERO);
        (pos, None)
    };
    let mission_factions = [m.teams[0].faction.as_str(), m.teams[1].faction.as_str()];
    let sim_factions = [
        walk.teams[0].faction.as_str(),
        walk.teams[1].faction.as_str(),
    ];
    let find_instance = |name: &str| -> Option<glam::Vec3> {
        (!name.is_empty())
            .then(|| {
                scene
                    .manifest
                    .instances
                    .iter()
                    .find(|i| i.name.eq_ignore_ascii_case(name))
                    .map(|i| glam::Vec3::from(i.translation))
            })
            .flatten()
    };
    // Sim team 0 plays mission team 2 (a `--teams` override, full or
    // partial): every per-team part of the round follows the same mapping.
    let swapped = ctf_mission_slots(mission_factions, sim_factions) == [1, 0];
    let space_map = ctf_space_map(m, &scene.manifest.instances);
    let is_two_flag = ctf_def.two_flag || ctf_def.flags.len() >= 2;
    let team_flags = ordered_ctf_flags(ctf_def, &scene.manifest.instances, space_map);
    // Each sim team's capture region by name, for the ground capture test.
    let area_names: [&str; 2];
    let mut ctf_state = if is_two_flag && team_flags.len() >= 2 {
        let (f0, f1) = if swapped {
            (team_flags[1], team_flags[0])
        } else {
            (team_flags[0], team_flags[1])
        };
        let home0 = find_instance(&f0.name).unwrap_or_else(|| find_region(&f0.home_region).0);
        let home1 = find_instance(&f1.name).unwrap_or_else(|| find_region(&f1.home_region).0);
        let (goal0, r0) = find_region(&f1.capture_region);
        let (goal1, r1) = find_region(&f0.capture_region);
        let goal0 = if f1.capture_region.is_empty() {
            home0
        } else {
            goal0
        };
        let goal1 = if f0.capture_region.is_empty() {
            home1
        } else {
            goal1
        };
        area_names = [f1.capture_region.as_str(), f0.capture_region.as_str()];
        let mut st = core::sim::CtfState::new_two_flag(score_limit, home0, goal0, home1, goal1);
        if let Some(rad) = r0 {
            st.capture_regions[0].radius = rad;
        }
        if let Some(rad) = r1 {
            st.capture_regions[1].radius = rad;
        }
        st
    } else {
        // A ground flag starts, and resets, where the map places
        // it; fel1's home region is not where its flag sits
        // (checked against the original game; card GCTF).
        let home_pos = one_flag_home(
            &ctf_def.flag,
            &scene.manifest.instances,
            space_map,
            find_region(&ctf_def.home_region).0,
        );
        let (att_pos, att_r) = find_region(&ctf_def.capture_region_att);
        let (def_pos, def_r) = find_region(&ctf_def.capture_region_def);
        let slots = ctf_mission_slots(mission_factions, sim_factions);
        let goals = slots.map(|r| [att_pos, def_pos][r]);
        let radii = slots.map(|r| [att_r, def_r][r]);
        let names = [
            ctf_def.capture_region_att.as_str(),
            ctf_def.capture_region_def.as_str(),
        ];
        area_names = slots.map(|r| names[r]);
        let mut st = if space_map {
            core::sim::CtfState::new_space_one_flag(score_limit, home_pos, goals[0], goals[1])
        } else {
            core::sim::CtfState::new_ground_one_flag(score_limit, home_pos, goals[0], goals[1])
        };
        for (region, rad) in st.capture_regions.iter_mut().zip(radii) {
            if let Some(rad) = rad {
                region.radius = rad;
            }
        }
        st
    };
    let flag_names: Vec<&str> = if ctf_state.mode == core::sim::CtfMode::TwoFlag {
        let names = [team_flags[0].name.as_str(), team_flags[1].name.as_str()];
        if swapped {
            vec![names[1], names[0]]
        } else {
            names.to_vec()
        }
    } else {
        vec![ctf_def.flag.as_str()]
    };
    // FUN_0035d2f8 (B2:343280-343287, PC 0x57e7b7) starts a homed
    // flag's return timer at its class Lifespan.
    let flag_classes =
        crate::walk::hunt_post_classes(classes_dir, &scene.dir, &scene.manifest.source_game)?;
    for (flag, name) in ctf_state.flags.iter_mut().zip(flag_names) {
        let lifespan = scene
            .manifest
            .instances
            .iter()
            .find(|i| i.name.eq_ignore_ascii_case(name))
            .and_then(|i| flag_classes.prop_f32(&i.class, "Lifespan"));
        if let Some(lifespan) = lifespan {
            flag.drop_timeout = lifespan;
        }
    }
    let space_ctf = ctf_state.is_space();
    // Ground flags follow the ground rules (card GCTF): on-foot
    // pickup, the 1-flag carry limit, the capture settle, the
    // drop lift and the carrier locks. Space flags keep theirs.
    if !space_ctf {
        ctf_state.enable_ground_rules();
        // A ground capture is entering the authored region (card GCTF).
        for (region, name) in ctf_state.capture_regions.iter_mut().zip(area_names) {
            region.area = capture_area(&scene.manifest, name);
        }
    }
    hide_posts(walk, ctf_def.hide_cps, space_ctf);
    // Each team's carry walk ends on the floor inside its capture region.
    let goal_of = |r: &core::sim::ctf::CaptureRegion| {
        r.area
            .as_ref()
            .and_then(|a| {
                carry_point(a, |p, from| {
                    walk.sim.ground_point_hit_under_n(p, from).map(|(y, _)| y)
                })
            })
            .unwrap_or(r.pos)
    };
    let goals = [
        goal_of(&ctf_state.capture_regions[0]),
        goal_of(&ctf_state.capture_regions[1]),
    ];
    if !space_ctf && walk.sim.ai_goals.idle() {
        if ctf_state.mode == core::sim::CtfMode::TwoFlag {
            let [g0, g1] = goals;
            let [o0, o1] = two_flag_offense(ctf_def.goal_weights, swapped);
            walk.sim.ai_goals.add(
                0,
                core::goals::GoalKind::CtfOffense,
                o0,
                Some(core::goals::GoalTarget::Ctf {
                    region: g0,
                    flag: Some(1),
                }),
            );
            walk.sim.ai_goals.add(
                0,
                core::goals::GoalKind::CtfDefense,
                100.0 - o0,
                Some(core::goals::GoalTarget::Flag(0)),
            );
            walk.sim.ai_goals.add(
                1,
                core::goals::GoalKind::CtfOffense,
                o1,
                Some(core::goals::GoalTarget::Ctf {
                    region: g1,
                    flag: Some(0),
                }),
            );
            walk.sim.ai_goals.add(
                1,
                core::goals::GoalKind::CtfDefense,
                100.0 - o1,
                Some(core::goals::GoalTarget::Flag(1)),
            );
        } else {
            let [g0, g1] = goals;
            let off = ctf_offense(ctf_def.goal_weights, swapped, GROUND_ONE_FLAG_OFFENSE);
            for (team, (mine, theirs)) in [(g0, g1), (g1, g0)].into_iter().enumerate() {
                let team = team as u8;
                walk.sim.ai_goals.add(
                    team,
                    core::goals::GoalKind::CtfOffense,
                    off[usize::from(team)],
                    Some(core::goals::GoalTarget::Ctf {
                        region: mine,
                        flag: Some(0),
                    }),
                );
                // OURS: the rest of 100 defends the capture region the
                // other side carries to. AI goal data, an openbf map fix
                // within the parity rules (card GCTF): with every bot on
                // the one flag, carriers died in seconds on the long maps.
                // measure: the mission's 32-seed share on held-out seeds
                // after any sim, AI or map change; replace: a route, spawn
                // or region fix measured to even the map on its own, then
                // drop the mission's goal_weights row.
                if off[usize::from(team)] < 100.0 {
                    walk.sim.ai_goals.add(
                        team,
                        core::goals::GoalKind::Defend,
                        100.0 - off[usize::from(team)],
                        Some(core::goals::GoalTarget::Point(theirs)),
                    );
                }
            }
        }
    }
    // Drop ground flags straight onto settled floors at round start.
    if !space_ctf {
        for flag in &mut ctf_state.flags {
            if let Some((floor, _)) = walk
                .sim
                .ground_point_hit_under_n(flag.home_pos, flag.home_pos.y + 0.5)
            {
                let settled_y = floor + core::sim::ctf::GROUND_FLAG_CLEARANCE;
                flag.home_pos.y = settled_y;
                flag.current_pos.y = settled_y;
                flag.landed = true;
            }
        }
    }
    // Each side's own target (card GCTF), in sim team order.
    if let Some(sides) = ctf_def.score_limit_sides {
        let sides = if swapped {
            [sides.1, sides.0]
        } else {
            [sides.0, sides.1]
        };
        let limits = core::sim::ctf::scaled_side_limits(sides, ctf_state.score_limit);
        ctf_state.set_side_limits(limits);
    }
    // A script's timed death regions (dea1's 1-flag trash compactor).
    walk.sim.timed_death_regions = ctf_def
        .timed_death_regions
        .iter()
        .filter_map(|(name, first, on, off)| {
            Some(core::sim::TimedDeathRegion::new(
                capture_area(&scene.manifest, name)?,
                walk.sim.tick,
                *first,
                *on,
                *off,
            ))
        })
        .collect();
    walk.sim.install_ctf(ctf_state);
    walk.sim.flyer_bots = space_ctf;
    Ok(())
}

/// A CTF script's hideCPs. On a ground map it only hides the posts from the
/// map: the base objective's Start calls `MapHideCommandPosts` when it is
/// set and its Complete shows them again (objective.luac), and that binding
/// only turns each team's map post display off (B2:34338). The posts stay
/// capturable; the minimap hides them (`minimap::posts_hidden`) and the
/// spawn map keeps them.
/// OURS: a space round keeps its old rule (posts frozen, shown on the map),
/// so space CTF does not move. trace: whether a space CTF post can be taken
/// in the original, then hide space posts the same way.
pub fn hide_posts(walk: &mut WalkSim, hide_cps: bool, space: bool) {
    if space {
        if hide_cps {
            for cp in &mut walk.sim.cps {
                cp.capturable = false;
            }
        }
        return;
    }
    walk.posts_hidden = hide_cps;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// hideCPs on the ground only hides the posts from the map; space keeps
    /// its freeze.
    #[test]
    fn hide_cps_on_the_ground_only_hides_the_posts_from_the_map() {
        let post = || {
            let (capture_time, neutralize_time) = core::cp::CpDef::class_times(false);
            core::cp::CommandPost::new(
                core::cp::CpDef {
                    name: "cp1".into(),
                    pos: glam::Vec3::ZERO,
                    capture: core::region::Region::sphere(glam::Vec3::ZERO, 8.0),
                    control: None,
                    value_bleed: 10,
                    value_atk: [100, 100],
                    value_def: [100, 100],
                    spawn_nodes: Vec::new(),
                    capture_time,
                    neutralize_time,
                },
                Some(0),
            )
        };
        let mut ground = WalkSim::new(3, glam::Vec3::ZERO, None);
        ground.sim.cps.push(post());
        hide_posts(&mut ground, true, false);
        assert!(ground.sim.cps[0].capturable, "still capturable");
        assert!(ground.posts_hidden, "hidden from the map");
        assert!(crate::minimap::posts_hidden(&ground));
        let mut shown = WalkSim::new(3, glam::Vec3::ZERO, None);
        shown.sim.cps.push(post());
        hide_posts(&mut shown, false, false);
        assert!(shown.sim.cps[0].capturable && !shown.posts_hidden);
        // Space keeps its old rule.
        let mut space = WalkSim::new(3, glam::Vec3::ZERO, None);
        space.sim.cps.push(post());
        hide_posts(&mut space, true, true);
        assert!(!space.sim.cps[0].capturable && !space.posts_hidden);
    }

    /// The 2-flag goal weights: the original's 70 each without a mission
    /// entry, else the mission's per team, following a faction swap.
    #[test]
    fn two_flag_offense_follows_the_mission_and_the_swap() {
        assert_eq!(two_flag_offense(None, false), [70.0, 70.0]);
        assert_eq!(two_flag_offense(Some((100, 85)), false), [100.0, 85.0]);
        assert_eq!(two_flag_offense(Some((100, 85)), true), [85.0, 100.0]);
        assert_eq!(two_flag_offense(Some((120, 0)), false), [100.0, 0.0]);
    }

    #[test]
    fn one_flag_offense_defaults_to_the_original_hundred() {
        assert_eq!(
            ctf_offense(None, false, GROUND_ONE_FLAG_OFFENSE),
            [100.0, 100.0]
        );
        assert_eq!(
            ctf_offense(Some((60, 100)), true, GROUND_ONE_FLAG_OFFENSE),
            [100.0, 60.0]
        );
    }

    fn flag_instance(name: &str, team: &str, at: [f32; 3]) -> manifest::ManifestInstance {
        manifest::ManifestInstance {
            class: "com_item_flag".into(),
            name: name.into(),
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: at,
            props: vec![(crate::classdb::fnv1a_lowercase("Team"), team.into())],
        }
    }

    fn two_flag_def(names: [&str; 2]) -> crate::mission::CtfDef {
        let flag = |name: &str, home: &str, capture: &str| crate::mission::CtfFlagDef {
            name: name.into(),
            home_region: home.into(),
            capture_region: capture.into(),
            geometry: None,
            carried_geometry: None,
        };
        crate::mission::CtfDef {
            flag: names[0].into(),
            home_region: "flag1_home".into(),
            capture_region_att: "flag1_home".into(),
            capture_region_def: "flag2_home".into(),
            cap_region_dummy_att: None,
            cap_region_dummy_def: None,
            hide_cps: true,
            score_limit: Some(5),
            score_limit_sides: None,
            goal_weights: None,
            timed_death_regions: Vec::new(),
            two_flag: true,
            flags: vec![
                flag(names[0], "flag1_home", "flag2_home"),
                flag(names[1], "flag2_home", "flag1_home"),
            ],
        }
    }

    /// kas2 adds `flag1` first, but its placed instance is Team 2's: sim
    /// team 0 (mission team 1) owns `flag2`. Space maps keep script order.
    #[test]
    fn two_flag_order_follows_the_placed_team() {
        let ctf = two_flag_def(["flag1", "flag2"]);
        let kas2 = [
            flag_instance("flag1", "2", [178.873, 12.153, 184.121]),
            flag_instance("flag2", "1", [116.82, 32.483, -175.205]),
        ];
        let names = |space| -> Vec<String> {
            ordered_ctf_flags(&ctf, &kas2, space)
                .iter()
                .map(|f| f.name.clone())
                .collect()
        };
        assert_eq!(names(false), ["flag2", "flag1"]);
        assert_eq!(names(true), ["flag1", "flag2"]);
        // cor1's flags sit in script order; no placed team keeps it too.
        let cor1 = [
            flag_instance("flag1", "1", [2.0, 5.131, -160.0]),
            flag_instance("flag2", "2", [1.724, 9.0, -8.99]),
        ];
        let order: Vec<&str> = ordered_ctf_flags(&ctf, &cor1, false)
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(order, ["flag1", "flag2"]);
        assert_eq!(ordered_ctf_flags(&ctf, &[], false)[0].name, "flag1");
    }

    /// fel1's 1-flag starts at the placed flag, not its home region's centre.
    #[test]
    fn ground_one_flag_home_is_the_placed_flag() {
        let region = glam::Vec3::new(43.559536, 15.414223, 12.066981);
        let fel1 = [flag_instance("flag", "0", [60.0, 10.774, -79.0])];
        assert_eq!(
            one_flag_home("flag", &fel1, false, region),
            glam::Vec3::new(60.0, 10.774, -79.0)
        );
        assert_eq!(one_flag_home("flag", &fel1, true, region), region);
        assert_eq!(one_flag_home("missing", &fel1, false, region), region);
    }

    #[test]
    fn a_carry_walk_ends_on_the_floor_inside_a_raised_region() {
        let cyl = |centre: [f32; 3], half: f32| {
            core::region::Region::from_rows(
                "cylinder",
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                centre,
                [1.8, half, 1.8],
            )
            .unwrap()
        };
        // kas2's base: the centre 9 m above the floor, the cylinder 10 m tall
        // each way: the walk ends on the floor, which a soldier there touches.
        let base = cyl([117.0, 40.0, -175.0], 10.0);
        let p = carry_point(&base, |_, _| Some(31.0)).unwrap();
        assert_eq!(p, glam::Vec3::new(117.0, 31.0, -175.0));
        // A floor far under a short region: no point, the centre stays.
        let ledge = cyl([0.0, 13.5, 0.0], 2.5);
        assert_eq!(carry_point(&ledge, |_, _| Some(2.0)), None);
        assert_eq!(carry_point(&ledge, |_, _| None), None);
    }

    #[test]
    fn ctf_capture_regions_follow_the_mission_faction_not_the_slot() {
        let (att, def) = (glam::Vec3::X, glam::Vec3::Z);
        // The mission's first team is the attacker on every retail script.
        assert_eq!(
            ctf_capture_goals(["imp", "all"], ["imp", "all"], att, def),
            [att, def]
        );
        // A `--teams` override can put the armies the other way round.
        assert_eq!(
            ctf_capture_goals(["imp", "all"], ["all", "imp"], att, def),
            [def, att]
        );
        // Armies the mission does not name keep the mission's slot order.
        assert_eq!(
            ctf_capture_goals(["imp", "all"], ["rep", "cis"], att, def),
            [att, def]
        );
        assert_eq!(
            ctf_capture_goals(["rep", "cis"], ["CIS", "REP"], att, def),
            [def, att]
        );
        // A partial override: one army matches, the other takes the
        // remaining mission team, so the sides never share a base.
        assert_eq!(ctf_mission_slots(["imp", "all"], ["all", "rep"]), [1, 0]);
        assert_eq!(ctf_mission_slots(["imp", "all"], ["cis", "imp"]), [1, 0]);
        assert_eq!(ctf_mission_slots(["imp", "all"], ["imp", "rep"]), [0, 1]);
        assert_eq!(
            ctf_capture_goals(["imp", "all"], ["all", "rep"], att, def),
            [def, att]
        );
    }

    /// A mission's per-side pair reads from its CTF block; without one the
    /// round plays to the one shared limit.
    #[test]
    fn a_mission_names_its_per_side_capture_targets() {
        let text = |extra: &str| {
            format!(
                "(flag: \"flag\", home_region: \"home\", capture_region_att: \"a\", \
                 capture_region_def: \"d\"{extra})"
            )
        };
        let plain: crate::mission::CtfDef = ron::from_str(&text("")).unwrap();
        assert_eq!(plain.score_limit_sides, None);
        let sides: crate::mission::CtfDef =
            ron::from_str(&text(", score_limit_sides: Some((5, 4))")).unwrap();
        assert_eq!(sides.score_limit_sides, Some((5, 4)));
    }
}
