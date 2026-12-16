//! `game --net-soak` (issue #168, LAN §9): several lockstep peers in one
//! process on a real baked map, in virtual time over `net::LinkSim`, with a
//! scripted round of joins, a cut link, a reconnect and cheat traffic. Every
//! peer's `Sim::hash` is checked at every tick it steps; the run prints a
//! JSON summary and exits non-zero on any failed check.
//!
//! Flags (defaults in brackets):
//!   --map KEY [bf1_tat2]  --mode M [con]  --teams a,b [by game]
//!   --assets DIR [assets_baked]  --missions DIR [missions]
//!   --ticks N [3000]  --seed S [1]  --peers N [4: host + 3]
//!   --latency MS [40]  --jitter MS [10]  --loss F [0.03]
//!   --join-at T [600]  --cheat-at T [900]  --request-at T [1000]
//!   --deny-at T [1100]  --cut-at T [1200]  --rejoin-at T [1700]
//!   --budget N [300]: a joiner's steps per frame while catching up
//!   --out FILE: also write the summary there
//!   --predict: every peer also runs the local prediction each frame (as
//!     the window does) and the summary reports its cost and depth
//!   --draw: with --predict, every peer also draws each frame as the window
//!     does (render blend, predicted local pose swapped in and out) and
//!     its sim's hash must be unchanged by it (`draw.changed`)
//!   --heroes: heroes unlock after 1 s, any human may get the offer and it
//!     comes back at once; the scripted pads accept it and swing and
//!     block (`scripted_hero_pad`), and some human must have swung or
//!     blocked as a hero (`hero_frames`, `melee_frames` per peer)
//!   --peer-assets A,B,..  --peer-missions M,N,..: each peer loads its own
//!     copy of the game (node 0 = the host takes the first entry, guest i
//!     the i-th; guests past the list cycle through entries 1..), e.g. a
//!     PS2 host with PC and Xbox guests; unset, every peer uses --assets
//!     and --missions
//!   --report-dir DIR [the black box's desync/]: where desync reports go
//!   --locals N [1]: guest 1's machine seats N players (splitscreen B20): its
//!     further players join with it and play their own scripted pads; its
//!     second player's pad goes away at --away-at T [1300] and comes back at
//!     --back-at T [1500] (the window's lost-pad path, `Peer::set_local_away`),
//!     and must come back on its old side. With 1 nothing differs.
//!   --perturb-at T: the instrument check; at host tick T guest 1's sim is
//!     nudged (a unit moved 1 cm), so the run must report mismatches and a
//!     desync (and that guest rejoins); exits non-zero like any failure
//!   --perturb-host T: at host tick T the host's own sim is nudged the same
//!     way: the host's self-check must find its game parted and correct it
//!     (`host_corrections` 1), no guest may be told of a desync, rejoin or
//!     leave for the lobby, and no hash may differ after the correction
//!     (mismatches before it are the nudge's and expected)
//!   --check-thread: the host's self-check runs as the window's does (a
//!     worker thread: from its checkpoint, or loading the map again,
//!     `round_setup::rebuilder`, without one) instead of inline; the run
//!     then depends on wall time. `host_check` in the summary gives each
//!     check's wall time and where its replay started
//!   --gc: the round is a LAN Galactic Conquest battle: a campaign of the
//!     baked galaxy (`--assets`/galactic) runs AI against AI until its first
//!     ground battle, which replaces --map / --mode and is played as the
//!     host launches one (`RoundSetup::gc`, the host on side 0, every guest on
//!     side 1, teams only from the seats). Afterwards the host and guest 1
//!     each apply the outcome their own sim reached to their own copy of the
//!     campaign, and the two must agree (`gc` in the summary)
//! Events are at host ticks; a time past --ticks is skipped. The last
//! guest joins mid-round, guest 1 asks for cheats, guest 2 is cut and
//! reconnects (with 2 or fewer guests the roles fold onto the ones there).

use anyhow::{bail, Context, Result};
use core::fmath::FloatExt;
use game::netplay::virtual_net::{Builder, VirtualNet};
use game::netplay::{cheat_index, GameCommand, GameRequest, HumanSeat, PlayerProfile, RoundSetup};
use net::{LinkParams, Micros};
use std::path::PathBuf;
use std::rc::Rc;

/// The soak's knobs.
#[derive(Clone, Debug)]
pub(super) struct SoakArgs {
    pub map: String,
    pub mode: String,
    pub teams: Option<[String; 2]>,
    pub assets: PathBuf,
    pub missions: PathBuf,
    pub ticks: u32,
    pub seed: u64,
    pub peers: usize,
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub loss: f64,
    pub join_at: u32,
    pub cheat_at: u32,
    pub request_at: u32,
    pub deny_at: u32,
    pub cut_at: u32,
    pub rejoin_at: u32,
    pub budget: usize,
    pub out: Option<PathBuf>,
    pub perturb_at: Option<u32>,
    pub perturb_host: Option<u32>,
    pub check_thread: bool,
    pub predict: bool,
    pub draw: bool,
    pub heroes: bool,
    pub peer_assets: Vec<PathBuf>,
    pub peer_missions: Vec<PathBuf>,
    pub report_dir: Option<PathBuf>,
    pub locals: usize,
    pub gc: bool,
    pub away_at: u32,
    pub back_at: u32,
}

impl Default for SoakArgs {
    fn default() -> Self {
        Self {
            map: "bf1_tat2".into(),
            mode: "con".into(),
            teams: None,
            assets: "assets_baked".into(),
            missions: "missions".into(),
            ticks: 3000,
            seed: 1,
            peers: 4,
            latency_ms: 40.0,
            jitter_ms: 10.0,
            loss: 0.03,
            join_at: 600,
            cheat_at: 900,
            request_at: 1000,
            deny_at: 1100,
            cut_at: 1200,
            rejoin_at: 1700,
            budget: 300,
            out: None,
            perturb_at: None,
            perturb_host: None,
            check_thread: false,
            predict: false,
            draw: false,
            heroes: false,
            peer_assets: Vec::new(),
            peer_missions: Vec::new(),
            report_dir: None,
            locals: 1,
            gc: false,
            away_at: 1300,
            back_at: 1500,
        }
    }
}

impl SoakArgs {
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut a = Self::default();
        let mut it = args.iter();
        while let Some(f) = it.next() {
            let mut val = || it.next().with_context(|| format!("{f} <value>"));
            match f.as_str() {
                "--map" => a.map = val()?.clone(),
                "--mode" => a.mode = val()?.clone(),
                "--teams" => {
                    let v = val()?;
                    let (x, y) = v.split_once(',').context("--teams a,b")?;
                    a.teams = Some([x.trim().into(), y.trim().into()]);
                }
                "--assets" => a.assets = val()?.into(),
                "--missions" => a.missions = val()?.into(),
                "--ticks" => a.ticks = val()?.parse()?,
                "--seed" => a.seed = val()?.parse()?,
                "--peers" => a.peers = val()?.parse()?,
                "--latency" => a.latency_ms = val()?.parse()?,
                "--jitter" => a.jitter_ms = val()?.parse()?,
                "--loss" => a.loss = val()?.parse()?,
                "--join-at" => a.join_at = val()?.parse()?,
                "--cheat-at" => a.cheat_at = val()?.parse()?,
                "--request-at" => a.request_at = val()?.parse()?,
                "--deny-at" => a.deny_at = val()?.parse()?,
                "--cut-at" => a.cut_at = val()?.parse()?,
                "--rejoin-at" => a.rejoin_at = val()?.parse()?,
                "--budget" => a.budget = val()?.parse()?,
                "--out" => a.out = Some(val()?.into()),
                "--perturb-at" => a.perturb_at = Some(val()?.parse()?),
                "--perturb-host" => a.perturb_host = Some(val()?.parse()?),
                "--check-thread" => a.check_thread = true,
                "--predict" => a.predict = true,
                "--draw" => a.draw = true,
                "--heroes" => a.heroes = true,
                "--peer-assets" => a.peer_assets = val()?.split(',').map(PathBuf::from).collect(),
                "--peer-missions" => {
                    a.peer_missions = val()?.split(',').map(PathBuf::from).collect()
                }
                "--report-dir" => a.report_dir = Some(val()?.into()),
                "--locals" => a.locals = val()?.parse()?,
                "--away-at" => a.away_at = val()?.parse()?,
                "--back-at" => a.back_at = val()?.parse()?,
                "--gc" => a.gc = true,
                other => bail!("unknown --net-soak flag: {other}"),
            }
        }
        anyhow::ensure!((2..=16).contains(&a.peers), "--peers wants 2..=16");
        anyhow::ensure!(!a.draw || a.predict, "--draw wants --predict");
        anyhow::ensure!(
            (1..=net::MAX_LOCALS).contains(&a.locals),
            "--locals wants 1..={}",
            net::MAX_LOCALS
        );
        anyhow::ensure!(
            a.peer_missions.is_empty() || a.peer_missions.len() == a.peer_assets.len(),
            "--peer-missions wants one entry per --peer-assets entry"
        );
        if let Some(first) = a.peer_assets.first() {
            a.assets = first.clone();
        }
        if let Some(first) = a.peer_missions.first() {
            a.missions = first.clone();
        }
        Ok(a)
    }
}

/// The default armies of a map's game: the Galactic Civil War on BF1, the
/// Clone Wars on BF2.
pub(super) fn default_armies(source_game: &str) -> [String; 2] {
    if source_game.eq_ignore_ascii_case("bf1") {
        ["all".into(), "imp".into()]
    } else {
        ["rep".into(), "cis".into()]
    }
}

/// A scripted player's profile: a few medals and unlock kills varied by
/// slot, so per-slot profile inputs differ between humans.
pub(super) fn scripted_profile(slot: u8) -> PlayerProfile {
    let k = u32::from(slot);
    let mut p = PlayerProfile {
        name: format!("Peer{slot}"),
        ..PlayerProfile::default()
    };
    p.medals[0] = k;
    p.unlock_kills = std::array::from_fn(|i| (i as u32 * 13 + k * 31) % 120);
    p.assist.intensity = 0.5 + 0.1 * (k % 5) as f32;
    p
}

/// The builder every peer of a run uses: the map loaded once, each round
/// built from its setup through `round_setup::build_round`.
pub(super) fn builder(
    scene: Rc<game::assets::Scene>,
    assets: PathBuf,
    missions: PathBuf,
) -> Builder {
    Box::new(move |setup: &RoundSetup, local: u8, _node: usize| {
        let walk = super::round_setup::build_round(&scene, setup, &missions, &assets, local)?;
        let feed =
            game::event_feed::EventFeed::for_walk(&assets, &scene.manifest.source_game, &walk);
        Ok((walk, Some(feed)))
    })
}

/// The copy of the game node `node` loads: the host the first entry, guest
/// i the i-th, later guests cycling through the guests' entries.
pub(super) fn copy_of(node: usize, copies: usize) -> usize {
    if node < copies || copies <= 1 {
        node.min(copies.saturating_sub(1))
    } else {
        1 + (node - 1) % (copies - 1)
    }
}

/// A builder whose peers load different copies of the game (`--peer-assets`):
/// each copy's map scene is loaded once, on the first peer that needs it.
fn mixed_builder(
    map: String,
    mode: String,
    first: Rc<game::assets::Scene>,
    copies: Vec<(PathBuf, PathBuf)>,
) -> Builder {
    let mut scenes: Vec<Option<Rc<game::assets::Scene>>> = vec![None; copies.len()];
    scenes[0] = Some(first);
    Box::new(move |setup: &RoundSetup, local: u8, node: usize| {
        let c = copy_of(node, copies.len());
        let (assets, missions) = &copies[c];
        if scenes[c].is_none() {
            let scene = super::round_setup::load_round_scene(
                assets,
                missions,
                &map,
                &mode,
                Some(&setup.armies),
                setup.era.as_deref(),
            )?;
            scenes[c] = Some(Rc::new(scene));
        }
        let scene = scenes[c].as_ref().expect("loaded");
        let walk = super::round_setup::build_round(scene, setup, missions, assets, local)?;
        let feed =
            game::event_feed::EventFeed::for_walk(assets, &scene.manifest.source_game, &walk);
        Ok((walk, Some(feed)))
    })
}

fn stats_ms(v: &[f64]) -> serde_json::Value {
    if v.is_empty() {
        return serde_json::json!({ "count": 0 });
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let pct = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    serde_json::json!({
        "count": s.len(),
        "mean": (mean * 10.0).round() / 10.0,
        "p50": pct(0.5),
        "p95": pct(0.95),
        "max": s[s.len() - 1],
    })
}

pub(super) fn run(args: &[String]) -> Result<()> {
    let mut a = SoakArgs::parse(args)?;
    let perturbed = a.perturb_at;
    let host_perturbed = a.perturb_host;
    let mut host_nudged: Option<u32> = None;
    let wall = std::time::Instant::now();
    // `--gc`: the campaign's first ground battle is the round.
    let gc = if a.gc {
        let (state, battle) = gc_campaign_battle(&a)?;
        a.map = game::gc_battle::catalog_key_for_map(&a.assets, &battle.map);
        a.mode = "con".to_owned();
        a.teams = Some(battle.era_sides.clone());
        Some((state, battle))
    } else {
        None
    };
    let armies = a.teams.clone().unwrap_or_else(|| {
        default_armies(&game::assets::map_source_game(&a.assets.join(&a.map)).unwrap_or_default())
    });
    // The mission's world layers, as the game and the host's self-check
    // load them (a ground CTF round's flags and bases live in them).
    let era = gc.as_ref().map(|(_, b)| b.era_id.clone());
    let scene = super::round_setup::load_round_scene(
        &a.assets,
        &a.missions,
        &a.map,
        &a.mode,
        Some(&armies),
        era.as_deref(),
    )?;
    let scene = Rc::new(scene);
    let load_ms = wall.elapsed().as_secs_f64() * 1e3;
    let link = LinkParams {
        latency: Micros((a.latency_ms * 1000.0) as u64),
        jitter: Micros((a.jitter_ms * 1000.0) as u64),
        loss: a.loss,
        duplicate: 0.0,
        reorder: 0.0,
    };
    let build = game::netplay::build_id();
    let mut vnet = VirtualNet::new(
        a.seed,
        link,
        &build,
        scripted_profile(0).encode(),
        if a.peer_assets.len() > 1 {
            let copies = a
                .peer_assets
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let m = a.peer_missions.get(i).unwrap_or(&a.missions);
                    (p.clone(), m.clone())
                })
                .collect();
            mixed_builder(a.map.clone(), a.mode.clone(), scene.clone(), copies)
        } else {
            builder(scene.clone(), a.assets.clone(), a.missions.clone())
        },
    );
    vnet.predict = a.predict;
    if a.check_thread {
        vnet.set_host_rebuild(Some(super::round_setup::rebuilder(
            a.assets.clone(),
            a.missions.clone(),
        )));
    }
    vnet.draw = a.draw;
    vnet.heroes = a.heroes;
    let guests = a.peers - 1;
    let late = guests; // node index of the mid-round joiner
    let starters = if guests >= 2 { guests - 1 } else { guests };
    for i in 1..=starters {
        if i == 1 && a.locals > 1 {
            // Guest 1's further players (splitscreen B20), seats 1.. of its machine.
            let locals = (1..a.locals)
                .map(|k| net::LocalHello {
                    seat: k as u8,
                    name: format!("Peer1_{k}"),
                    profile: scripted_profile(10 + k as u8).encode(),
                })
                .collect();
            vnet.join_locals(
                "Peer1",
                101,
                scripted_profile(1).encode(),
                16.7 + 1.3,
                locals,
            );
            continue;
        }
        vnet.join(
            &format!("Peer{i}"),
            100 + i as u64,
            scripted_profile(i as u8).encode(),
            16.7 + i as f64 * 1.3,
        );
    }
    anyhow::ensure!(
        vnet.run_until(20_000, |v| v.nodes[1..]
            .iter()
            .all(|n| n.peer.local_slot != 0)),
        "guests were not welcomed"
    );
    let mut session = ui::shell::SessionOptions::default();
    if a.heroes {
        // Unlock by timer after 1 s, any eligible human, offered again at
        // once after the hero is gone.
        session.heroes = true;
        session.hero_unlock = 5;
        session.hero_unlock_val = 1;
        session.hero_assign = 7;
        session.hero_respawn = 0;
    }
    let mut setup = RoundSetup::instant_action(
        &a.map,
        &a.mode,
        armies.clone(),
        &session,
        &game::profile::Profile::default(),
    );
    let stamina = u32::from(cheat_index("stamina").expect("stamina"));
    let clip = u32::from(cheat_index("clip").expect("clip"));
    setup.cheat_policy = 1 << stamina | 1 << clip;
    if a.locals > 1 {
        // Every starter machine's players, each by the slot the host gave it.
        for n in &vnet.nodes[..=starters] {
            for (k, slot) in n.peer.local_slots().into_iter().enumerate() {
                let (name, profile) = match k {
                    0 => (format!("Peer{slot}"), scripted_profile(slot)),
                    _ => (format!("Peer1_{k}"), scripted_profile(10 + k as u8)),
                };
                setup.humans.push(HumanSeat {
                    slot,
                    name,
                    team: None,
                    cheats: 0,
                    profile,
                });
            }
        }
        setup.humans.sort_by_key(|h| h.slot);
    } else {
        for slot in 0..=starters as u8 {
            setup.humans.push(HumanSeat {
                slot,
                name: format!("Peer{slot}"),
                team: None,
                cheats: 0,
                profile: scripted_profile(slot),
            });
        }
    }
    // `--gc`: the battle rides on the round, each human on its seat's side.
    let gc_side_for_team = match &gc {
        Some((_, battle)) => {
            let (_, preview) = super::round_setup::gc_setup(&a.missions, &a.assets, battle, true)?;
            let map = preview.gc.as_ref().map_or([0, 1], |g| g.gc_side_for_team);
            setup.era = Some(battle.era_id.clone());
            setup.seed = battle.seed as u32;
            setup.difficulty = game::gc_battle::difficulty_to_core(battle.difficulty);
            setup.gc = Some(battle.clone());
            let team_of = |side: u8| u8::from(map[0] != side);
            for h in &mut setup.humans {
                h.team = Some(team_of(u8::from(h.slot != 0)));
            }
            Some(map)
        }
        None => None,
    };
    vnet.host_load(&setup);
    let report_dir = a
        .report_dir
        .clone()
        .unwrap_or_else(game::netplay::desync::default_dir);
    for n in &mut vnet.nodes {
        n.peer.catch_up_budget = a.budget;
        n.peer.report_dir = Some(report_dir.clone());
    }
    let invincible = u32::from(cheat_index("invincible").expect("invincible"));
    let ammo = u32::from(cheat_index("ammo").expect("ammo"));
    let classes = cheat_index("classes").expect("classes");
    let asker = 1usize;
    let cut = if guests >= 2 { 2usize } else { 1 };
    let mut done = [false; 6];
    // Guest 1's second player's away and back (`--locals`): the host's view of
    // its slot's side when it went, and whether it went and came back.
    let mut away = LocalsAway::default();
    let mut joiner_pos: Option<(glam::Vec3, f32)> = None;
    let mut joiner_alive_ticks = 0u32;
    // Slot 1's and the asker's cheats once both requests had time to land.
    let mut cheat_sample: Option<(u32, u32)> = None;
    // The guest tick the perturbation's nudge first shows in.
    let mut nudged_tick: Option<u32> = None;
    let target = a.ticks;
    // The host's self-checks' wall time (ms), as they finish.
    let mut check_started: Option<std::time::Instant> = None;
    let mut check_wall_ms: Vec<f64> = Vec::new();
    let limit_ms = u64::from(target) * 34 + 120_000;
    let mut ms = 0u64;
    while vnet.host_tick() < target && ms < limit_ms {
        let t = vnet.host_tick();
        if !done[0] && t >= a.join_at && guests >= 2 {
            done[0] = true;
            vnet.join("Late", 999, scripted_profile(late as u8).encode(), 15.0);
            for n in &mut vnet.nodes {
                n.peer.catch_up_budget = a.budget;
                n.peer.report_dir = Some(report_dir.clone());
            }
        }
        if !done[1] && t >= a.cheat_at {
            done[1] = true;
            vnet.host_command(&GameCommand::SetSlotCheats {
                slot: 1,
                bits: 1 << invincible | 1 << ammo,
            });
        }
        if !done[2] && t >= a.request_at {
            done[2] = true;
            vnet.request(
                asker,
                &GameRequest::CheatToggle {
                    slot: vnet.nodes[asker].peer.local_slot,
                    id: stamina as u8,
                    on: true,
                },
            );
        }
        if !done[3] && t >= a.deny_at {
            done[3] = true;
            vnet.request(
                asker,
                &GameRequest::CheatToggle {
                    slot: vnet.nodes[asker].peer.local_slot,
                    id: classes,
                    on: true,
                },
            );
        }
        if !done[4] && t >= a.cut_at {
            done[4] = true;
            vnet.cut(cut, true);
        }
        if a.perturb_at.is_some_and(|p| t >= p) {
            if let Some(w) = vnet.nodes[1].walk.as_mut() {
                if let Some(u) = w.sim.units.iter_mut().find(|u| u.alive) {
                    u.soldier.pos.x += 0.01;
                    a.perturb_at = None;
                    nudged_tick = Some(vnet.nodes[1].peer.next_tick());
                }
            }
        }
        if a.perturb_host.is_some_and(|p| t >= p) {
            if let Some(w) = vnet.nodes[0].walk.as_mut() {
                if let Some(u) = w.sim.units.iter_mut().find(|u| u.alive) {
                    u.soldier.pos.x += 0.01;
                    a.perturb_host = None;
                    host_nudged = Some(vnet.nodes[0].peer.next_tick());
                }
            }
        }
        if a.locals > 1 {
            away.step(&a, &mut vnet, t);
        }
        if !done[5] && t >= a.rejoin_at {
            done[5] = true;
            vnet.reconnect(cut, scripted_profile(cut as u8).encode());
            vnet.nodes[cut].peer.report_dir = Some(report_dir.clone());
        }
        vnet.step();
        ms += 1;
        match (vnet.nodes[0].peer.checking(), check_started) {
            (true, None) => check_started = Some(std::time::Instant::now()),
            (false, Some(t)) => {
                check_wall_ms.push((t.elapsed().as_secs_f64() * 1e4).round() / 10.0);
                check_started = None;
            }
            _ => {}
        }
        if ms.is_multiple_of(33) {
            if let Some(w) = vnet.nodes[0].walk.as_ref() {
                if cheat_sample.is_none() && vnet.host_tick() >= a.deny_at.max(a.request_at) + 30 {
                    let slot = usize::from(vnet.nodes[asker].peer.local_slot);
                    cheat_sample = Some((
                        game::netplay::cheat_bits(&w.sim.cheats_for_slot(1)),
                        game::netplay::cheat_bits(&w.sim.cheats_for_slot(slot)),
                    ));
                }
                let slot = vnet.nodes.get(late).map(|n| n.peer.local_slot);
                if let Some(u) = slot
                    .filter(|_| done[0])
                    .and_then(|s| w.sim.players.get(usize::from(s)).copied().flatten())
                    .and_then(|h| w.sim.unit(h))
                {
                    joiner_alive_ticks += 1;
                    let p = u.soldier.pos;
                    joiner_pos = Some(match joiner_pos {
                        None => (p, 0.0),
                        Some((first, d)) => (first, d.fmax(first.distance(p))),
                    });
                }
            }
            if vnet.nodes[0].peer.mode() == game::netplay::Mode::Ended
                || vnet.nodes[0]
                    .walk
                    .as_ref()
                    .is_some_and(|w| w.sim.outcome.is_some())
            {
                break;
            }
        }
    }
    // Let the guests step what the host closed.
    let last = vnet.host_tick();
    vnet.run_until(3_000, |v| {
        v.nodes[1..]
            .iter()
            .filter(|n| n.walk.is_some() && n.peer.mode() == game::netplay::Mode::Playing)
            .all(|n| n.peer.next_tick() >= last)
    });
    a.perturb_at = perturbed;
    a.perturb_host = host_perturbed;
    // Desync rows' cost (`netplay::desync::row_of`, every stepped tick of a
    // lockstep round): 300 rows of the host's final state.
    let row_us = vnet.nodes[0].walk.as_ref().map(|w| {
        let t = std::time::Instant::now();
        let mut x = 0u64;
        for _ in 0..300 {
            x ^= std::hint::black_box(game::netplay::desync::row_of(&w.sim))[1];
        }
        std::hint::black_box(x);
        t.elapsed().as_secs_f64() * 1e6 / 300.0
    });
    summarize(
        &a,
        &vnet,
        &scene.manifest.source_game,
        load_ms,
        wall,
        joiner_pos,
        joiner_alive_ticks,
        late,
        cut,
        asker,
        cheat_sample,
        (row_us, nudged_tick, host_nudged),
        &check_wall_ms,
        &away,
        gc.as_ref()
            .zip(gc_side_for_team)
            .map(|((state, _), map)| gc_agreement(&vnet, state, map)),
    )
}

/// `--gc`: a campaign of the baked galaxy, AI against AI, up to its first
/// ground battle (space battles on the way are given to their attacker),
/// with both sides' cards picked.
fn gc_campaign_battle(a: &SoakArgs) -> Result<(galactic::GcState, galactic::GcBattle)> {
    use galactic::{GcAction, GcOutcome, SideController};
    let def = galactic::load_galaxy_def(&a.assets.join("galactic/galaxy.ron"))
        .map_err(|e| anyhow::anyhow!(e))?;
    let installed: std::collections::BTreeSet<manifest::galactic::MapRef> =
        game::assets::discover_maps(&a.assets)
            .into_iter()
            .filter_map(|(key, _, _)| {
                let (game, code) = match key.as_str() {
                    "tat1" => ("bf1", "tat1"),
                    "tat2" => ("bf2", "tat2"),
                    k => k
                        .strip_prefix("bf1_")
                        .map(|c| ("bf1", c))
                        .or_else(|| k.strip_prefix("bf2_").map(|c| ("bf2", c)))?,
                };
                Some(manifest::galactic::MapRef {
                    game: game.into(),
                    code: code.into(),
                })
            })
            .collect();
    let scenario = def
        .scenarios
        .keys()
        .next()
        .cloned()
        .context("the baked galaxy has no scenario")?;
    let setup = galactic::GcSetup {
        kind: galactic::GcSetupKind::Scenario(scenario),
        victory: galactic::VictoryRule::TotalConquest,
        difficulty: galactic::GcDifficulty::Normal,
        seed: a.seed,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    let mut state = galactic::new_game(&def, &installed, setup, env!("CARGO_PKG_VERSION"))
        .map_err(|e| anyhow::anyhow!(e))?;
    for side in &mut state.sides {
        side.controller = SideController::Ai;
    }
    for _ in 0..400 {
        if state.winner.is_some() {
            break;
        }
        match state.pending.as_ref().map(|p| (p.kind, p.attacker)) {
            None => {
                galactic::ai_turn(&mut state).map_err(|e| anyhow::anyhow!(e))?;
            }
            Some((galactic::BattleKind::Space, attacker)) => {
                galactic::apply_outcome(&mut state, GcOutcome { winner: attacker })
                    .map_err(|e| anyhow::anyhow!(e))?;
            }
            Some((galactic::BattleKind::Ground, _)) => {
                for side in [0, 1] {
                    let slot = galactic::choose_battle_card(&mut state, side);
                    galactic::apply(&mut state, GcAction::PlayCard { side, slot })
                        .map_err(|e| anyhow::anyhow!(e))?;
                }
                let battle = galactic::next_battle(&state).context("no battle")?;
                return Ok((state, battle));
            }
        }
    }
    bail!("the campaign reached no ground battle")
}

/// `--gc`: the host and guest 1 each turn the outcome their own sim reached
/// into the campaign's next state; both must be the same.
fn gc_agreement(
    vnet: &VirtualNet,
    state: &galactic::GcState,
    gc_side_for_team: [u8; 2],
) -> (serde_json::Value, Vec<String>) {
    let mut failures = Vec::new();
    let mut seen = Vec::new();
    for node in [0usize, 1] {
        let outcome = vnet
            .nodes
            .get(node)
            .and_then(|n| n.walk.as_ref())
            .and_then(|w| w.sim.outcome);
        // A round left undecided is the host's side's loss, as the window has it.
        let winner = game::netplay::gc::lan_battle_winner(outcome, gc_side_for_team, Some(0));
        let mut s = state.clone();
        match galactic::apply_outcome(&mut s, galactic::GcOutcome { winner }) {
            Ok(res) => {
                let (m, tally) = game::netplay::gc::wire_state(&s);
                let text = serde_json::to_string(&m).unwrap_or_default();
                seen.push((outcome, winner, res.body.clone(), tally.battles, text));
            }
            Err(e) => failures.push(format!("node {node}: GC outcome refused: {e}")),
        }
    }
    let agree = seen.len() == 2 && seen[0] == seen[1];
    if !agree {
        failures.push("the host and guest 1 disagree on the Galactic Conquest result".to_owned());
    }
    let report = serde_json::json!({
        "gc_side_for_team": gc_side_for_team,
        "body": seen.first().map(|s| s.2.clone()),
        "outcomes": seen.iter().map(|s| s.0).collect::<Vec<_>>(),
        "winners": seen.iter().map(|s| s.1).collect::<Vec<_>>(),
        "battles": seen.first().map(|s| s.3),
        "agree": agree,
    });
    (report, failures)
}

/// `--locals`: guest 1's second player's pad goes and comes back (module
/// header), as the window's lost-pad path asks it.
#[derive(Default)]
struct LocalsAway {
    slot: Option<u8>,
    /// The slot's side on the host when its pad went, and after it came back.
    team_before: Option<u8>,
    team_after: Option<u8>,
    sent_away: bool,
    sent_back: bool,
}

impl LocalsAway {
    fn team(vnet: &VirtualNet, slot: u8) -> Option<u8> {
        let w = vnet.nodes[0].walk.as_ref()?;
        let h = w.sim.players.get(usize::from(slot)).copied().flatten()?;
        Some(w.sim.units[h.index as usize].team)
    }

    fn step(&mut self, a: &SoakArgs, vnet: &mut VirtualNet, t: u32) {
        if self.slot.is_none() {
            self.slot = vnet.nodes[1].peer.local_slot_of(1);
        }
        let Some(slot) = self.slot else {
            return;
        };
        if !self.sent_away && t >= a.away_at {
            self.sent_away = true;
            self.team_before = Self::team(vnet, slot);
            vnet.set_local_away(1, 1, true);
        }
        if self.sent_away && !self.sent_back && t >= a.back_at {
            self.sent_back = true;
            vnet.set_local_away(1, 1, false);
        }
        if self.sent_back && self.team_after.is_none() {
            self.team_after = Self::team(vnet, slot);
        }
    }

    /// What the summary says of it, and its failures.
    fn report(
        &self,
        a: &SoakArgs,
        host: &game::netplay::virtual_net::Node,
        ran: impl Fn(u32) -> bool,
        failures: &mut Vec<String>,
    ) -> serde_json::Value {
        let slot = self.slot;
        let left = host.applied.iter().any(|(t, ap)| {
            matches!(ap, game::netplay::Applied::Left { slot: s, .. } if Some(*s) == slot)
                && *t >= a.away_at
        });
        let back = host.applied.iter().any(|(t, ap)| {
            matches!(ap, game::netplay::Applied::Joined { slot: s, ok: true } if Some(*s) == slot)
                && *t >= a.back_at
        });
        if ran(a.away_at + 300) && !left {
            failures.push("guest 1's second player was not taken out".to_owned());
        }
        if ran(a.back_at + 300) {
            if !back {
                failures.push("guest 1's second player was not seated again".to_owned());
            } else if self.team_after != self.team_before {
                failures.push(format!(
                    "guest 1's second player came back on side {:?}, left on {:?}",
                    self.team_after, self.team_before
                ));
            }
        }
        serde_json::json!({
            "count": a.locals,
            "away_slot": slot,
            "taken_out": left,
            "seated_again": back,
            "team_before": self.team_before,
            "team_after": self.team_after,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn summarize(
    a: &SoakArgs,
    vnet: &VirtualNet,
    game_name: &str,
    load_ms: f64,
    wall: std::time::Instant,
    joiner: Option<(glam::Vec3, f32)>,
    joiner_alive_samples: u32,
    late: usize,
    cut_node: usize,
    asker_node: usize,
    cheat_sample: Option<(u32, u32)>,
    (row_us, nudged_tick, host_nudged): (Option<f64>, Option<u32>, Option<u32>),
    check_wall_ms: &[f64],
    away: &LocalsAway,
    gc: Option<(serde_json::Value, Vec<String>)>,
) -> Result<()> {
    let cut = usize::from(vnet.nodes[cut_node].peer.local_slot);
    let asker = vnet.nodes[asker_node].peer.local_slot;
    let secs = vnet.now.as_secs_f64().fmax(1e-3);
    let host = &vnet.nodes[0];
    let host_walk = host
        .walk
        .as_ref()
        .context("the host never built its round")?;
    let host_digest = host.builds.first().map(|b| b.0);
    let digests_equal = vnet
        .nodes
        .iter()
        .flat_map(|n| n.builds.iter())
        .all(|b| Some(b.0) == host_digest);
    let desyncs: u32 = vnet.nodes.iter().map(|n| n.peer.stats.desyncs).sum();
    let leave = host.applied.iter().find_map(|(t, ap)| match ap {
        game::netplay::Applied::Left { slot, bot } if usize::from(*slot) == cut => {
            Some((*t, bot.is_some()))
        }
        _ => None,
    });
    let joins: Vec<(u32, u8)> = host
        .applied
        .iter()
        .filter_map(|(t, ap)| match ap {
            game::netplay::Applied::Joined { slot, ok: true } => Some((*t, *slot)),
            _ => None,
        })
        .collect();
    let bits = |ids: &[&str]| -> u32 {
        ids.iter()
            .filter_map(|id| cheat_index(id))
            .fold(0, |b, i| b | 1 << i)
    };
    let (cheats1, cheats_asker) = cheat_sample.unwrap_or_default();
    let (want1, want_asker) = if asker == 1 {
        let b = bits(&["invincible", "ammo", "stamina"]);
        (b, b)
    } else {
        (bits(&["invincible", "ammo"]), bits(&["stamina"]))
    };
    let peers: Vec<serde_json::Value> = vnet
        .nodes
        .iter()
        .map(|n| {
            let cu: Vec<serde_json::Value> = n
                .catch_up
                .iter()
                .map(|(start, end, wall)| {
                    serde_json::json!({
                        "connect_to_caught_up_ms": end.map(|e| e.saturating_sub(n.connected_at).as_millis_f64()),
                        "load_to_caught_up_ms": end.map(|e| e.saturating_sub(*start).as_millis_f64()),
                        "step_wall_ms": (wall * 10.0).round() / 10.0,
                    })
                })
                .collect();
            serde_json::json!({
                "name": n.name,
                "slot": n.peer.local_slot,
                "mode": format!("{:?}", n.peer.mode()),
                "next_tick": n.peer.next_tick(),
                "builds": n.builds.len(),
                "build_wall_ms": n.build_ms.iter().map(|m| m.round()).collect::<Vec<_>>(),
                "build_error": n.build_error,
                "copy": (!a.peer_assets.is_empty()).then(|| {
                    let i = vnet.nodes.iter().position(|m| std::ptr::eq(m, n)).unwrap_or(0);
                    a.peer_assets[copy_of(i, a.peer_assets.len())].display().to_string()
                }),
                "static_digests": n.builds.iter().map(|b| format!("{:016x}", b.0)).collect::<Vec<_>>(),
                "input_latency_ms": stats_ms(&n.latencies_ms),
                "predict_ms": stats_ms(&n.predict_ms),
                "predict_depth": stats_ms(&n.predict_depth.iter().map(|d| f64::from(*d)).collect::<Vec<_>>()),
                "predict_off_frames": n.predict_off,
                "predict_corrections": n.view.as_ref().map_or(0, |v| v.predictor.stats.corrections),
                "hero_frames": n.hero_frames,
                "melee_frames": n.melee_frames,
                "catch_up": cu,
                "bytes_out_per_s": (n.bytes_out as f64 / secs).round(),
                "bytes_in_per_s": (n.bytes_in as f64 / secs).round(),
                "stats": n.peer.stats,
                // Card GCTF: this peer's own capture count, at its own tick.
                "ctf_team_points": n.walk.as_ref().and_then(|w| w.sim.ctf.as_ref()).map(|c| c.team_points),
            })
        })
        .collect();
    let refused = host.peer.stats.refused;
    let checks = &vnet.checker;
    let joiner_moved = joiner.map_or(0.0, |j| j.1);
    let mut failures = Vec::new();
    let corrected_from = host.peer.trusted_from();
    let lobby_moves = vnet
        .nodes
        .iter()
        .flat_map(|n| n.log.iter())
        .filter(|(_, l)| l.contains("DesyncAgain") || l.contains("LeftRound"))
        .count();
    let guest_builds: usize = vnet.nodes[1..].iter().map(|n| n.builds.len()).sum();
    if a.perturb_host.is_some() {
        // The nudge's own mismatches come before the correction.
        if host.peer.stats.host_divergences != 1 || host.peer.corrections() != 1 {
            failures.push(format!(
                "{} host corrections, want 1",
                host.peer.stats.host_divergences
            ));
        }
        if checks
            .last_mismatch_tick
            .is_some_and(|t| t >= corrected_from)
        {
            failures.push(format!(
                "a hash mismatch at tick {:?}, after the correction at {corrected_from}",
                checks.last_mismatch_tick
            ));
        }
        if lobby_moves > 0 {
            failures.push(format!("{lobby_moves} lobby moves"));
        }
        if host.peer.stats.host_check_failures > 0 {
            failures.push(format!(
                "{} self-checks without a verdict",
                host.peer.stats.host_check_failures
            ));
        }
    } else if checks.mismatch_count > 0 {
        failures.push(format!("{} hash mismatches", checks.mismatch_count));
    }
    if desyncs > 0 {
        failures.push(format!("{desyncs} desync events"));
    }
    let draws = &vnet.draws;
    if draws.changed > 0 {
        failures.push(format!(
            "{} drawn frames changed the sim's hash",
            draws.changed
        ));
    }
    if a.draw && draws.swapped == 0 {
        failures.push("no frame drew the predicted local pose".to_owned());
    }
    let melee_frames: u64 = vnet.nodes.iter().map(|n| n.melee_frames).sum();
    if a.heroes && melee_frames == 0 {
        failures.push("no human hero swung or blocked".to_owned());
    }
    if !digests_equal {
        failures.push("static digests differ".to_owned());
    }
    if vnet.nodes.iter().any(|n| n.build_error.is_some()) {
        failures.push("a peer failed to build".to_owned());
    }
    if vnet.nodes.iter().any(|n| n.peer.stats.out_of_order > 0) {
        failures.push("bundles out of order".to_owned());
    }
    let ran = |t: u32| t < host_walk.sim.tick as u32;
    if ran(a.cut_at + 400) && leave.is_none() {
        failures.push("the cut guest was never removed".to_owned());
    }
    if cheat_sample.is_some() && cheats1 != want1 {
        failures.push(format!("slot 1 cheats {cheats1:#x}, want {want1:#x}"));
    }
    if cheat_sample.is_some() && cheats_asker != want_asker {
        failures.push(format!(
            "slot {asker} cheats {cheats_asker:#x}, want {want_asker:#x}"
        ));
    }
    if ran(a.deny_at + 30) && refused != 1 {
        failures.push(format!("{refused} requests refused, want 1"));
    }
    if a.peers >= 3 && ran(a.join_at + 900) && joiner_moved < 1.0 {
        failures.push(format!(
            "the joiner did not spawn and move ({joiner_moved:.1} m)"
        ));
    }
    if a.peers >= 3 && ran(a.rejoin_at + 900) {
        let back = joins
            .iter()
            .any(|(t, s)| usize::from(*s) == cut && *t > a.rejoin_at);
        if !back {
            failures.push("the reconnected guest was not added back".to_owned());
        }
    }
    let locals = (a.locals > 1).then(|| away.report(a, host, ran, &mut failures));
    let gc_report = gc.map(|(report, gc_failures)| {
        failures.extend(gc_failures);
        report
    });
    let mut summary = serde_json::json!({
        "map": a.map,
        "game": game_name,
        "mode": a.mode,
        "build": game::netplay::build_id(),
        "target": game::netplay::target(),
        "ticks": host_walk.sim.tick,
        "outcome": host_walk.sim.outcome,
        // Card GCTF: the host's capture count per team (null outside CTF),
        // so a soak shows directly whether captures happened.
        "ctf": host_walk.sim.ctf.as_ref().map(|c| serde_json::json!({ "team_points": c.team_points })),
        "virtual_s": (secs * 10.0).round() / 10.0,
        "wall_s": (wall.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        "map_load_ms": load_ms.round(),
        "perturbed_at": a.perturb_at,
        "link": { "latency_ms": a.latency_ms, "jitter_ms": a.jitter_ms, "loss": a.loss },
        "peers": vnet.nodes.len(),
        "hash_checks": checks.checks,
        "mismatches": checks.mismatch_count,
        "first_mismatches": checks.mismatches,
        "desync_events": desyncs,
        "host_divergences": vnet.nodes[0].peer.stats.host_divergences,
        "host_check": {
            "checks": host.peer.stats.host_checks,
            "corrections": host.peer.corrections(),
            "corrected_from": corrected_from,
            "last_mismatch_tick": checks.last_mismatch_tick,
            "lobby_moves": lobby_moves,
            "guest_builds": guest_builds,
            "perturbed_host": a.perturb_host,
            "perturbed_host_tick": host_nudged,
            "failures": host.peer.stats.host_check_failures,
            "checkpoints": host.peer.stats.checkpoints,
            "checkpoint_tick": host.peer.checkpoint_tick(),
            "last_check_tick": host.peer.stats.last_check_tick,
            "last_check_from": host.peer.stats.last_check_from,
            "last_check_ticks": host.peer.stats.last_check_ticks,
            "check_wall_ms": check_wall_ms,
        },
        "draw": { "frames": draws.frames, "swapped": draws.swapped, "changed": draws.changed, "first_changed": draws.first_changed },
        "heroes": a.heroes,
        "melee_frames": melee_frames,
        "static_digest": host_digest.map(|d| format!("{d:016x}")),
        "static_digests_equal": digests_equal,
        "joins": joins,
        "leave": leave.map(|(t, bot)| serde_json::json!({"tick": t, "bot_took_over": bot})),
        "joiner": { "node": late, "alive_samples": joiner_alive_samples, "moved_m": (joiner_moved * 10.0).round() / 10.0 },
        "slot1_cheats": format!("{cheats1:#x}"),
        "asker_slot": asker,
        "asker_cheats": format!("{cheats_asker:#x}"),
        "cut_slot": cut,
        "requests_refused": refused,
        "net": { "sent": vnet.sim.sent, "lost": vnet.sim.lost, "delivered": vnet.sim.delivered },
        "desync_reports": vnet.nodes.iter().flat_map(|n| n.peer.desync_reports.iter().map(|p| p.display().to_string())).collect::<Vec<_>>(),
        "perturbed_guest_tick": nudged_tick,
        "desync_row_us": row_us.map(|u| (u * 10.0).round() / 10.0),
        "per_peer": peers,
        "failures": failures,
    });
    if let Some(l) = locals {
        summary["locals"] = l;
    }
    if let Some(report) = gc_report {
        summary["gc"] = report;
    }
    let text = serde_json::to_string_pretty(&summary)?;
    println!("{text}");
    if let Some(out) = &a.out {
        std::fs::write(out, &text).with_context(|| out.display().to_string())?;
    }
    if !failures.is_empty() {
        bail!("net soak failed: {}", failures.join("; "));
    }
    Ok(())
}
