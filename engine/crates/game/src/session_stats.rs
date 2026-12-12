//! SESSION STATS: one JSON file per round played, for tuning weapons,
//! classes, factions, heroes, awards and the bots from real play.
//! `scripts/session_stats.py` summarises a folder of them.
//!
//! - **On in every build, no flag** (card STAT2, the maintainer
//!   2026-12-11, until a V1 stable release). A round a person plays (the
//!   window: single player, splitscreen, LAN host or guest) records when dev
//!   mode is on ([`crate::dev::DEFAULT_ON`], THE V1 SWITCH: set it to
//!   `false` and this stops with the black box and the match log).
//!   `OPENBF_SESSION_STATS=0` turns only this off; `=1` turns it on even
//!   with dev mode off and for the automated rounds (headless `--seconds`,
//!   `--net-host` / `--net-join`), which record nothing without it so the
//!   sweeps do not fill the folder ([`on_for_play`], [`on_for_automation`]).
//! - **LAN-neutral.** It changes neither the LAN build id
//!   (`netplay::content::build_id`: the commit plus a hash of uncommitted
//!   source, `build.rs`, which reads no cargo feature or environment switch)
//!   nor the lockstep stream: everything here takes the sim by shared
//!   reference, after its tick, and sends nothing. A peer recording plays
//!   with one that is not (`build_id_ignores_cargo_features` below).
//! - **Where.** `session_stats/` beside the profile
//!   ([`crate::profile::data_dir`]; `OPENBF_SESSION_STATS_DIR` overrides it), `<UTC stamp>_<map>_<mode>_<role>_p<slot>_s<seed>.json`.
//!   Files older than [`KEEP_SECS`] (7 days, [`crate::dev::KEEP_SECS`]) are
//!   deleted at launch ([`prune_at_launch`]) and before each write.
//! - **When.** Every round, single player and LAN (host or guest): written
//!   once at the round's outcome, else when the battle is left (`quit`).
//!   The window's tick hook feeds it every stepped tick; the headless
//!   `--headless --seconds N` round does too.
//! - **What.** The round's header (build id, date/time, map, era, mode,
//!   tier, team sizes, XL, awards and cheats, humans and their sides), its
//!   result (duration, winner, how it was decided, starting and final
//!   tickets or points per side), a timeline every [`SAMPLE_SECS`] (score
//!   per side, alive per side, the adaptive-difficulty factor) and one row
//!   per soldier slot, humans and every bot (side, classes, hero turns,
//!   kills, deaths, score, captures, team kills, vehicle kills, damage dealt
//!   and taken, shots, direct hits, accuracy).
//!
//! Field notes:
//! - A row is a unit SLOT (`Sim::units` index), as the stats pages count
//!   it: a bot respawns in its slot.
//! - `kills`, `score`, `captures`, `team_kills`, `vehicle_kills` are the
//!   stats pages' own numbers (`round_stats::UnitRound`, the event feed's
//!   rules). `deaths` is the sim's `Unit::deaths`.
//! - `damage_dealt` is damage to enemy soldiers (`Event::Hit`, self and
//!   allies excluded); `vehicle_damage_dealt` to enemy vehicles and turrets
//!   (`Event::VehicleHit`, `Event::TurretHit`); `damage_taken` is every
//!   `Event::Hit` and `Event::FallDamage` on the slot.
//! - `accuracy` is `hits / shots`, capped at 1, over his weapons that land
//!   one hit a shot (not `multi_hit`, below): `shots` counts `Event::Shot`
//!   (one per trigger shot), `hits` counts direct (bolt) hits on enemy
//!   soldiers and vehicles. `null` with no such shot. The row's own `shots`
//!   and `hits` count every weapon.
//! - `adaptive` in the timeline is the bots' adaptive-difficulty factor
//!   (1.0 = the tier's base skill), read through the
//!   [`SessionStats::adaptive`] probe, core's [`Sim::adaptive_factor`];
//!   `null` while the rule is off for the round (bots only, humans on both
//!   sides).
//!
//! Lives and heroes (schema 2, additive):
//! - `lives`: one row per unit LIFE (a spawn: the unit's generation), humans
//!   and bots: the class played (`hero` when it is a hero class),
//!   `spawn_tick`, `end_tick`, how it ended and the `kills`, `team_kills`,
//!   damage, `shots` and `hits` of that life alone (the slot row's rules,
//!   credited by the shooter's handle, so a grenade landing after its
//!   thrower died counts for the life that threw it). A life's `kills` are
//!   enemy kills only; the slot row's `kills` is the stats page's net count
//!   (a team kill or suicide takes one off).
//! - `end`: `killed` (an enemy's `Event::Kill`), `team_killed`, `suicide`,
//!   `drained` (a hero's time drain: `Event::EnvDeath` with
//!   `HeroExhausted`, or a kill credited to the hero's last attacker on a
//!   tick nothing hit him, his health within two ticks' drain of 0),
//!   `forced` (a fall after a push, credited to its
//!   attacker), `env` (the world; `cause` says how), `despawned` (taken off
//!   with no death: accepting a hero), `removed` (gone without an event)
//!   or `round_end` (alive when the file was written). `killed_by` is the
//!   killer's unit, side and class in the life that killed.
//! - A life's or class total's `deaths` counts the ends that are deaths
//!   (all but `despawned`, `removed` and `round_end`).
//! - Each slot row gains `hero_kills`, `hero_deaths`, `hero_damage_dealt`
//!   and `by_class` (its lives summed per class); `class_totals` sums every
//!   life per team, human or bot, and class (the bots' per-team split).
//! - `heroes`: the hero class per side, each of the hero manager's
//!   `unlocks`, its `offers` to humans, and `lives`: every hero life with
//!   its `unlocked_tick`, `offered_tick` and `accepted_tick` (the manager
//!   making him the owner) when known. Hero Assault has no unlock: every
//!   class is a hero there.
//!
//! Tuning rows (schema 3, additive; card STAT2):
//! - Header: `local_slots` (the human slots played on this machine: the
//!   first, then each splitscreen seat) and `lan` (a lockstep round).
//!   `round_award_winners`: each end-of-round award's unit (the stats
//!   pages' rule: the most, the lower slot on a tie, none at 0).
//! - Each slot row gains `who` (`bot`, `local`: this machine's player or a
//!   splitscreen seat, `lan`: a player of another LAN peer), `local`,
//!   `seat` (0 the machine's first player, 1.. its splitscreen seats; null
//!   otherwise), `time_s` and `hero_time_s` (alive), `human_time_s` (alive
//!   while a person played the slot) and `kind_changed` (a person and a bot
//!   both played it: a LAN player left and a bot took the slot, so the
//!   row's `human` and splits mix the two), and:
//!   - `weapons` / `hero_weapons`: per weapon class name, `shots`,
//!     `throws`, `hits`, `damage_dealt`, `vehicle_damage_dealt`, `kills`,
//!     `team_kills`, `estimated_hits`, `estimated_kills`, `multi_hit`;
//!     `hero_weapons` holds what was done in a hero life, so
//!     dropping it drops the hero turns. A shot or throw is its event's
//!     own weapon. The hit and kill events carry no weapon, so a hit goes
//!     to, in order: the Force or emitter weapon that touched this tick
//!     (exact); for a bolt's direct hit, the weapon of the bolt's own
//!     `Event::Impact`, which the sim pushes just before the hit (exact);
//!     for a blast, the blown-up weapon classes of this tick (`Impact` of a
//!     class with an explosion, the mine, sticky, droid, guided and weapon
//!     blasts) that the shooter's LIFE fired or threw: one is exact, several
//!     take the one whose event came last before the hit (a guess); a
//!     melee weapon in hand for a direct hit on a soldier with no bolt (a
//!     swing, exact). Then, all guesses: his seat's gun when riding (his
//!     life's last fired, else its first gun), a melee weapon in hand, his
//!     life's last fired weapon, else the one in hand. A kill takes the
//!     weapon of its killing hit when the tick has one, else of the hit
//!     this tick on the vehicle the victim rode (a rider dying with his
//!     vehicle), else the rule's. `estimated_hits` / `estimated_kills` count the
//!     damage events and kills of the row booked by a guess. `multi_hit`:
//!     the class can land several hits per shot (beam, fat ray, emitter,
//!     saber, melee, Force, several bolts a shot), so hits / shots is no
//!     accuracy for it.
//!     measure: per-weapon kills against the PS2's own counts once the
//!     events carry the weapon.
//!   - `vehicles`: per vehicle class ridden, `time_s`, `kills`, `deaths`
//!     (died riding it), `damage_dealt`, `vehicle_damage_dealt`.
//!   - `vehicles_destroyed`: per vehicle class, the non-allied vehicles he
//!     destroyed.
//!   - `deaths_by`: his deaths by cause: `enemy`, `enemy_vehicle` (the
//!     killer was riding), `enemy_hero`, `team_kill`, `suicide`, `drained`,
//!     `forced_<cause>` (a push into the world), `env_<cause>` (the world:
//!     `fall`, `boundary`, `water`, `kill_floor`, ...).
//!   - `deaths_by_weapon`: per killer weapon name, his credited deaths.
//!   - `kills_of_humans`, `kills_of_bots`, `deaths_to_humans`,
//!     `deaths_to_bots`: enemy kills split by the other side's kind (the
//!     bots against real players).
//!   - `medals_earned` (a human with a career: each medal's count now less
//!     at his first tick), `awards_activated` (`{tick, award}` each time an
//!     award came on), `awards_held` (on at the end). Bots have none.
//!   - `round_awards`: his counts for the end-of-round awards
//!     (`round_stats::UnitRound::award_counts`).
//! - Each life gains `riding` (the vehicle class he rode on his last tick
//!   alive, null on foot) and `killed_with` / `killer_riding` (the killer's
//!   weapon and vehicle, by the rule above).

use crate::walk::WalkSim;
use core::sim::{DeathCause, Event, Sim, OUTCOME_DRAW};
use core::unit::UnitHandle;
use core::TICK_HZ;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Is a round recorded: `stats` is `OPENBF_SESSION_STATS` (`0` never, `1`
/// always), else a `played` round (a person at the window) follows dev mode
/// (`dev`: `OPENBF_DEV`, [`crate::dev::DEFAULT_ON`] when unset, the V1
/// switch) and an automated one records nothing.
pub fn switch(dev: Option<&str>, stats: Option<&str>, played: bool) -> bool {
    match stats {
        Some("0") => false,
        Some("1") => true,
        _ => played && crate::dev::flag(dev),
    }
}

fn switch_from_env(played: bool) -> bool {
    switch(
        std::env::var("OPENBF_DEV").ok().as_deref(),
        std::env::var("OPENBF_SESSION_STATS").ok().as_deref(),
        played,
    )
}

/// A round a person plays (single player, splitscreen, LAN): [`switch`].
pub fn on_for_play() -> bool {
    switch_from_env(true)
}

/// An automated round (headless `--seconds`, `--net-host` / `--net-join`):
/// only with `OPENBF_SESSION_STATS=1`.
pub fn on_for_automation() -> bool {
    switch_from_env(false)
}

/// The file format; bump when a field changes meaning.
pub const SCHEMA: u32 = 3;
/// Seconds between two timeline samples.
pub const SAMPLE_SECS: u64 = 10;
/// Files older than this are deleted (7 days, [`crate::dev::KEEP_SECS`]).
pub const KEEP_SECS: u64 = crate::dev::KEEP_SECS;

/// Reads the adaptive-difficulty factor from the sim (1.0 = base skill).
/// The default is core's [`Sim::adaptive_factor`]; a test may set
/// [`SessionStats::adaptive`] to its own reader.
pub type AdaptiveProbe = fn(&Sim) -> Option<f32>;

/// The folder the files go to: `session_stats/` beside the profile, or
/// `OPENBF_SESSION_STATS_DIR` when set.
pub fn dir() -> PathBuf {
    std::env::var_os("OPENBF_SESSION_STATS_DIR").map_or_else(
        || crate::profile::data_dir().join("session_stats"),
        PathBuf::from,
    )
}

/// Delete the round files ([`crate::dev::prune`]: `<stamp>_*.json`) in
/// `dir` last modified more than [`KEEP_SECS`] before `now`. Only names the
/// writer makes go, so an `OPENBF_SESSION_STATS_DIR` pointed at a shared
/// folder loses none of its other files. Returns how many went.
pub fn prune(dir: &Path, now: SystemTime) -> usize {
    crate::dev::prune(dir, "json", now)
}

/// [`prune`] of [`dir`] now, when any round would record (the game's
/// launch).
pub fn prune_at_launch() {
    let (play, automation) = (on_for_play(), on_for_automation());
    if play || automation {
        let d = dir();
        let n = prune(&d, SystemTime::now());
        let what = if automation {
            "every round writes"
        } else {
            "rounds played at the window write"
        };
        println!(
            "session stats: on, {what} {} ({n} old files deleted)",
            d.display()
        );
    }
}

/// What the caller knows about the round that the sim does not hold.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RoundInfo {
    pub map: String,
    /// The shell's mode key (`con`, `ctf`, `hunt`, `xl`, ...).
    pub mode: String,
    pub mission: String,
    pub source_game: String,
    pub seed: u32,
    pub xl: bool,
    /// Instant Action's Team Size percentage, when the mode has one.
    pub team_size_pct: Option<u32>,
    /// `single`, `host`, `guest` or `headless`.
    pub role: String,
    /// The local player's slot.
    pub local_slot: u8,
}

#[derive(Clone, Debug, Default)]
struct Tally {
    seen: bool,
    team: u8,
    was_alive: bool,
    classes: BTreeSet<String>,
    hero_turns: u32,
    shots: u64,
    hits: u64,
    damage_dealt: f64,
    vehicle_damage_dealt: f64,
    damage_taken: f64,
    human: bool,
    slot: Option<u8>,
    /// The index in [`SessionStats::lives`] of the slot's latest life.
    life: Option<usize>,
    /// Played on this machine, and its seat (0 first, 1.. splitscreen).
    local: bool,
    seat: Option<u8>,
    /// Per (hero life, weapon class).
    weapons: BTreeMap<(bool, u32), WeaponSum>,
    /// Per vehicle class ridden.
    vehicles: BTreeMap<u32, VehicleSum>,
    /// Non-allied vehicles destroyed, per vehicle class.
    destroyed: BTreeMap<u32, u32>,
    /// Ticks alive while a person played the slot, and while a bot did.
    human_ticks: u64,
    bot_ticks: u64,
    /// A human's medal counts on his first tick, and his award bits.
    medals_start: Option<core::sim::MedalCounts>,
    award_bits: u16,
    /// (tick, medal) each time an award came on.
    awards_on: Vec<(u64, u16)>,
}

/// One weapon's numbers for one slot.
#[derive(Clone, Debug, Default)]
struct WeaponSum {
    shots: u64,
    throws: u64,
    hits: u64,
    damage_dealt: f64,
    vehicle_damage_dealt: f64,
    kills: u32,
    team_kills: u32,
    /// Damage events and kills booked here by a guess (module header).
    estimated_hits: u64,
    estimated_kills: u32,
}

/// A hit's or kill's weapon: the class when known, and whether a guess
/// booked it (the module header's rule).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Attr {
    weapon: Option<u32>,
    guess: bool,
}

/// What a damage event struck ([`SessionStats::weapon_of`]).
#[derive(Clone, Copy, Debug)]
enum Struck {
    Soldier { blast: bool },
    Vehicle(core::vehicle::VehicleHandle),
    Other,
}

/// One ridden vehicle class's numbers for one slot.
#[derive(Clone, Debug, Default)]
struct VehicleSum {
    ticks: u64,
    kills: u32,
    damage_dealt: f64,
    vehicle_damage_dealt: f64,
}

/// How a life ended.
#[derive(Clone, Debug)]
struct LifeEnd {
    tick: u64,
    how: &'static str,
    cause: Option<DeathCause>,
    /// The killer's handle and life ([`SessionStats::lives`] index).
    by: Option<(UnitHandle, Option<usize>)>,
    /// The killer's weapon and the vehicle class he rode.
    weapon: Option<u32>,
    killer_riding: Option<u32>,
}

impl LifeEnd {
    fn death(&self) -> bool {
        !matches!(self.how, "despawned" | "removed" | "round_end")
    }
}

/// One unit life: a spawn of a slot, until its death or removal.
#[derive(Clone, Debug)]
struct Life {
    unit: u32,
    gen: u32,
    human: bool,
    slot: Option<u8>,
    team: u8,
    class: String,
    hero: bool,
    spawn_tick: u64,
    end: Option<LifeEnd>,
    kills: u32,
    team_kills: u32,
    shots: u64,
    hits: u64,
    damage_dealt: f64,
    vehicle_damage_dealt: f64,
    damage_taken: f64,
    unlocked_tick: Option<u64>,
    offered_tick: Option<u64>,
    accepted_tick: Option<u64>,
    /// Health on the last tick seen alive (tells a drain's death).
    last_health: f32,
    /// The vehicle class ridden on the last tick seen alive, and the
    /// vehicle.
    riding: Option<u32>,
    riding_vh: Option<core::vehicle::VehicleHandle>,
    /// Every weapon class this life shot, threw or placed, and the last.
    fired: BTreeSet<u32>,
    last_fired: Option<u32>,
}

/// Lives summed per class.
#[derive(Clone, Debug, Default)]
struct ClassSum {
    hero: bool,
    lives: u32,
    kills: u32,
    team_kills: u32,
    deaths: u32,
    damage_dealt: f64,
    vehicle_damage_dealt: f64,
    damage_taken: f64,
    shots: u64,
    hits: u64,
    alive_s: f64,
}

impl ClassSum {
    fn add(&mut self, l: &Life, end_tick: u64) {
        self.hero |= l.hero;
        self.lives += 1;
        self.kills += l.kills;
        self.team_kills += l.team_kills;
        self.deaths += u32::from(l.end.as_ref().is_some_and(LifeEnd::death));
        self.damage_dealt += l.damage_dealt;
        self.vehicle_damage_dealt += l.vehicle_damage_dealt;
        self.damage_taken += l.damage_taken;
        self.shots += l.shots;
        self.hits += l.hits;
        let end = l.end.as_ref().map_or(end_tick, |e| e.tick);
        self.alive_s += end.saturating_sub(l.spawn_tick) as f64 / f64::from(TICK_HZ);
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "hero": self.hero,
            "lives": self.lives,
            "kills": self.kills,
            "team_kills": self.team_kills,
            "deaths": self.deaths,
            "damage_dealt": round1(self.damage_dealt),
            "vehicle_damage_dealt": round1(self.vehicle_damage_dealt),
            "damage_taken": round1(self.damage_taken),
            "shots": self.shots,
            "hits": self.hits,
            "alive_s": round1(self.alive_s),
        })
    }
}

/// The hero manager's moments, as seen tick by tick.
#[derive(Clone, Debug, Default)]
struct HeroLog {
    was_unlocked: [bool; 2],
    owner: [Option<u32>; 2],
    /// (team, tick) of each unlock.
    unlocks: Vec<(u8, u64)>,
    /// (tick, unit, team) of each offer.
    offers: Vec<(u64, UnitHandle, u8)>,
    /// (team, member, tick) of each new owner.
    accepts: Vec<(u8, u32, u64)>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Sample {
    /// Seconds of sim clock.
    pub t: u64,
    /// Tickets or points per side (as `score_kind`).
    pub score: [i64; 2],
    pub alive: [u32; 2],
    pub adaptive: Option<f32>,
}

/// One round's collector. Read-only on the sim: see the module header.
pub struct SessionStats {
    info: RoundInfo,
    factions: [String; 2],
    started_unix: u64,
    start_score: [i64; 2],
    score_kind: &'static str,
    timeline: Vec<Sample>,
    next_sample: u64,
    units: Vec<Tally>,
    /// Every unit life, in spawn order.
    lives: Vec<Life>,
    /// (unit index, generation) -> [`Self::lives`] index.
    life_of: HashMap<(u32, u32), usize>,
    hero_log: HeroLog,
    /// Every cheat id ON at any tick, session-wide or for a human's slot.
    cheats_ever: BTreeSet<&'static str>,
    decided: Option<(u64, &'static str)>,
    /// This tick's Force and emitter touches, blown-up weapon classes
    /// (with their event's index) and hits with their weapon
    /// ([`SessionStats::weapon_of`]).
    tick_exact: Vec<(UnitHandle, u32)>,
    tick_blasts: Vec<(usize, u32)>,
    tick_hits: Vec<(UnitHandle, UnitHandle, Attr)>,
    /// This tick's hits on enemy vehicles with their weapon (a rider's
    /// death in a vehicle destroyed under him takes its killing hit's).
    tick_vehicle_hits: Vec<(UnitHandle, core::vehicle::VehicleHandle, Attr)>,
    dir: PathBuf,
    written: bool,
    /// The last write's size and its time on the calling thread.
    write_cost: Option<(usize, Duration)>,
    /// The adaptive-difficulty reader ([`AdaptiveProbe`]).
    pub adaptive: AdaptiveProbe,
}

/// The score the round is decided on, per side: `points` (Hunt, Hero
/// Assault, XL by points, space assault), `flags` (CTF), else `tickets`.
pub fn side_score(sim: &Sim) -> (&'static str, [i64; 2]) {
    if let Some(sa) = &sim.space_assault {
        ("points", sa.points.map(i64::from))
    } else if let Some(ctf) = &sim.ctf {
        ("flags", ctf.team_points.map(i64::from))
    } else if let Some((p, _)) = sim.team_points() {
        ("points", p.map(i64::from))
    } else {
        (
            "tickets",
            [0, 1].map(|t| i64::from(sim.battle.teams[t].tickets())),
        )
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl SessionStats {
    /// A collector for `walk`'s round, writing into `dir`.
    pub fn start(info: RoundInfo, walk: &WalkSim, dir: PathBuf) -> SessionStats {
        let (score_kind, start_score) = side_score(&walk.sim);
        let mut s = SessionStats {
            info,
            factions: [0u8, 1].map(|t| walk.team_template(t).faction.clone()),
            started_unix: unix_now(),
            start_score,
            score_kind,
            timeline: Vec::with_capacity(256),
            next_sample: walk.sim.tick,
            units: Vec::new(),
            lives: Vec::new(),
            life_of: HashMap::new(),
            hero_log: HeroLog::default(),
            cheats_ever: BTreeSet::new(),
            decided: None,
            tick_exact: Vec::new(),
            tick_blasts: Vec::new(),
            tick_hits: Vec::new(),
            tick_vehicle_hits: Vec::new(),
            dir,
            written: false,
            write_cost: None,
            adaptive: Sim::adaptive_factor,
        };
        s.observe_heroes(&walk.sim);
        s.observe_units(walk);
        s
    }

    pub fn written(&self) -> bool {
        self.written
    }

    pub fn info(&self) -> &RoundInfo {
        &self.info
    }

    /// Unit `i`'s row, grown to it: only for an index of `Sim::units`
    /// ([`Self::observe_units`], which runs first each tick, so every unit
    /// has a row before its events are read).
    fn grow(&mut self, i: usize) -> &mut Tally {
        if self.units.len() <= i {
            self.units.resize(i + 1, Tally::default());
        }
        &mut self.units[i]
    }

    /// Unit `i`'s row, `None` when `i` is no unit: an event's handle may be
    /// none (a building's or capital ship's own gun fires and hits as
    /// unit index `u32::MAX`, `core::sim::guns`), and must never grow the
    /// rows.
    fn tally(&mut self, i: usize) -> Option<&mut Tally> {
        self.units.get_mut(i)
    }

    fn observe_units(&mut self, walk: &WalkSim) {
        let sim = &walk.sim;
        for (i, u) in sim.units.iter().enumerate() {
            let alive = u.alive;
            let spawned = alive && !self.units.get(i).is_some_and(|t| t.was_alive);
            let hero = spawned && sim.hero_unit(u);
            let class =
                spawned.then(|| walk.team_template(u.team).class(u.spec.class).name.clone());
            let human = u.is_player && u.proxy_human.is_none();
            let open = self.units.get(i).and_then(|t| t.life);
            if alive && open.is_none_or(|l| self.lives[l].gen != u.gen) {
                if let Some(l) = open {
                    self.end_life(l, sim.tick, "removed", None, None);
                }
                let l = self.new_life(walk, i);
                self.grow(i).life = Some(l);
            }
            let riding = u
                .mount
                .and_then(|m| sim.vehicle(m.vehicle))
                .map(|v| v.class);
            if let Some(l) = self.units.get(i).and_then(|t| t.life).filter(|_| alive) {
                self.lives[l].last_health = u.health.cur;
                self.lives[l].riding = riding;
                self.lives[l].riding_vh = u.mount.map(|m| m.vehicle).filter(|_| riding.is_some());
            }
            let counting = self.decided.is_none();
            let t = self.grow(i);
            t.was_alive = alive;
            if alive || !t.seen {
                t.team = u.team;
            }
            t.seen = true;
            t.human |= human;
            if human {
                t.slot = u.spec.player_slot;
                if let Some(slot) = u.spec.player_slot {
                    let seat = if slot == walk.local_slot {
                        Some(0)
                    } else {
                        walk.locals
                            .iter()
                            .position(|l| l.slot == slot)
                            .map(|k| k as u8 + 1)
                    };
                    if seat.is_some() {
                        t.local = true;
                        t.seat = seat;
                    }
                    if t.medals_start.is_none() {
                        t.medals_start = sim.slot_medal_counts(usize::from(slot));
                    }
                }
                let bits = sim.award_bits(u);
                let new = bits & !t.award_bits;
                for m in (0..16u16).filter(|m| new & (1 << m) != 0) {
                    t.awards_on.push((sim.tick, m));
                }
                t.award_bits = bits;
            }
            if alive && counting {
                if human {
                    t.human_ticks += 1;
                } else {
                    t.bot_ticks += 1;
                }
            }
            if let Some(c) = riding.filter(|_| alive && counting) {
                t.vehicles.entry(c).or_default().ticks += 1;
            }
            if let Some(c) = class {
                t.classes.insert(c);
            }
            if hero {
                t.hero_turns += 1;
            }
        }
    }

    /// Open a life for unit `i`'s current spawn.
    fn new_life(&mut self, walk: &WalkSim, i: usize) -> usize {
        let sim = &walk.sim;
        let u = &sim.units[i];
        let team = u.team;
        let hero = sim.hero_unit(u);
        let log = &self.hero_log;
        let unlocked_tick = log
            .unlocks
            .iter()
            .rev()
            .find(|(t, _)| *t == team)
            .map(|(_, k)| *k)
            .filter(|_| hero);
        let offered_tick = log
            .offers
            .iter()
            .rev()
            .find(|(k, h, _)| h.index as usize == i && unlocked_tick.is_none_or(|un| *k >= un))
            .map(|(k, _, _)| *k)
            .filter(|_| hero);
        let accepted_tick = log
            .accepts
            .iter()
            .rev()
            .find(|(t, m, _)| *t == team && *m as usize == i)
            .map(|(_, _, k)| *k)
            .filter(|_| hero);
        let l = self.lives.len();
        self.lives.push(Life {
            unit: i as u32,
            gen: u.gen,
            human: u.is_player && u.proxy_human.is_none(),
            slot: u.spec.player_slot,
            team,
            class: walk.team_template(team).class(u.spec.class).name.clone(),
            hero,
            spawn_tick: sim.tick,
            end: None,
            kills: 0,
            team_kills: 0,
            shots: 0,
            hits: 0,
            damage_dealt: 0.0,
            vehicle_damage_dealt: 0.0,
            damage_taken: 0.0,
            unlocked_tick,
            offered_tick,
            accepted_tick,
            last_health: u.health.cur,
            riding: None,
            riding_vh: None,
            fired: BTreeSet::new(),
            last_fired: None,
        });
        self.life_of.insert((i as u32, u.gen), l);
        l
    }

    /// End life `l`, unless an event already ended it (a tentative
    /// `removed` gives way to the event that says why).
    fn end_life(
        &mut self,
        l: usize,
        tick: u64,
        how: &'static str,
        cause: Option<DeathCause>,
        by: Option<(UnitHandle, Option<usize>)>,
    ) {
        let life = &mut self.lives[l];
        if life.end.as_ref().is_none_or(|e| e.how == "removed") {
            life.end = Some(LifeEnd {
                tick,
                how,
                cause,
                by,
                weapon: None,
                killer_riding: None,
            });
        }
    }

    fn life(&mut self, h: UnitHandle) -> Option<&mut Life> {
        let l = *self.life_of.get(&(h.index, h.gen))?;
        Some(&mut self.lives[l])
    }

    /// The hero manager's unlocks, offers and new owners this tick.
    fn observe_heroes(&mut self, sim: &Sim) {
        let log = &mut self.hero_log;
        if let Some(h) = &sim.heroes {
            for (team, st) in h.teams.iter().enumerate() {
                if st.unlocked && !log.was_unlocked[team] {
                    log.unlocks.push((team as u8, sim.tick));
                }
                log.was_unlocked[team] = st.unlocked;
                if let Some(m) = st.owner.filter(|m| log.owner[team] != Some(*m)) {
                    log.accepts.push((team as u8, m, sim.tick));
                }
                log.owner[team] = st.owner;
            }
        }
        for e in &sim.events {
            if let Event::HeroOffered { unit, .. } = *e {
                let team = sim.units.get(unit.index as usize).map_or(0, |u| u.team);
                log.offers.push((sim.tick, unit, team));
            }
        }
    }

    /// The lives that ended this tick: the kill and death events, then any
    /// open life whose soldier is gone without one.
    fn observe_ends(&mut self, sim: &Sim) {
        // A tick's drain: a hero this close to 0 with nothing hitting him
        // died of it, though the kill goes to his last attacker.
        let drain_step = sim
            .heroes
            .as_ref()
            .map_or(0.0, |h| h.rules.health.time_drain_per_second)
            / TICK_HZ as f32;
        let hit_now: BTreeSet<(u32, u32)> = sim
            .events
            .iter()
            .filter_map(|e| match *e {
                Event::Hit { victim, .. } => Some((victim.index, victim.gen)),
                _ => None,
            })
            .collect();
        for (at, e) in sim.events.iter().enumerate() {
            match *e {
                Event::Kill { shooter, victim } => {
                    let Some(&v) = self.life_of.get(&(victim.index, victim.gen)) else {
                        continue;
                    };
                    let k = self.life_of.get(&(shooter.index, shooter.gen)).copied();
                    let vteam = self.lives[v].team;
                    let kteam = k
                        .map(|k| self.lives[k].team)
                        .or_else(|| sim.units.get(shooter.index as usize).map(|u| u.team));
                    let how = if shooter == victim {
                        "suicide"
                    } else if kteam.is_some_and(|t| sim.allied(t, vteam)) {
                        "team_killed"
                    } else if self.lives[v].hero
                        && drain_step > 0.0
                        && self.lives[v].last_health <= 2.0 * drain_step
                        && !hit_now.contains(&(victim.index, victim.gen))
                    {
                        "drained"
                    } else {
                        "killed"
                    };
                    // His killing hit's weapon, or the hit's on the vehicle
                    // he rode, else the rule's.
                    let vh = self.lives[v].riding_vh;
                    let a = self
                        .tick_hits
                        .iter()
                        .rev()
                        .find(|(s, d, _)| *s == shooter && *d == victim)
                        .map(|h| h.2)
                        .or_else(|| {
                            self.tick_vehicle_hits
                                .iter()
                                .rev()
                                .find(|(s, h, _)| *s == shooter && Some(*h) == vh)
                                .map(|h| h.2)
                        })
                        .unwrap_or_else(|| self.weapon_of(sim, at, shooter, Struck::Other));
                    let weapon = a.weapon;
                    let riding = k.and_then(|k| self.lives[k].riding);
                    if shooter != victim {
                        let hero = self.hero_life(shooter);
                        let s = shooter.index as usize;
                        if let Some(k) = k {
                            if how == "team_killed" {
                                self.lives[k].team_kills += 1;
                            } else {
                                self.lives[k].kills += 1;
                            }
                        }
                        if let Some(w) = self.weapon(s, hero, weapon) {
                            if how == "team_killed" {
                                w.team_kills += 1;
                            } else {
                                w.kills += 1;
                            }
                            w.estimated_kills += u32::from(a.guess);
                        }
                        if how != "team_killed" {
                            if let Some(vs) = self.vehicle(s, riding) {
                                vs.kills += 1;
                            }
                        }
                    }
                    self.end_life(v, sim.tick, how, None, Some((shooter, k)));
                    if let Some(end) = self.lives[v].end.as_mut() {
                        if end.tick == sim.tick && end.by.is_some_and(|b| b.0 == shooter) {
                            end.weapon = weapon.filter(|_| shooter != victim);
                            end.killer_riding = riding.filter(|_| shooter != victim);
                        }
                    }
                }
                Event::ForcedDeath { unit, cause } => {
                    if let Some(&v) = self.life_of.get(&(unit.index, unit.gen)) {
                        if let Some(end) = self.lives[v].end.as_mut() {
                            if matches!(end.how, "killed" | "drained") {
                                end.how = "forced";
                            }
                            end.cause = Some(cause);
                        }
                    }
                }
                Event::EnvDeath { unit, cause } => {
                    if let Some(&v) = self.life_of.get(&(unit.index, unit.gen)) {
                        let how = if cause == DeathCause::HeroExhausted {
                            "drained"
                        } else {
                            "env"
                        };
                        self.end_life(v, sim.tick, how, Some(cause), None);
                    }
                }
                Event::Despawn { unit } => {
                    if let Some(&v) = self.life_of.get(&(unit.index, unit.gen)) {
                        self.end_life(v, sim.tick, "despawned", None, None);
                    }
                }
                _ => {}
            }
        }
        for t in &self.units {
            let Some(l) = t.life else { continue };
            let life = &mut self.lives[l];
            let gone = sim
                .units
                .get(life.unit as usize)
                .is_none_or(|u| !u.alive || u.gen != life.gen);
            if life.end.is_none() && gone {
                life.end = Some(LifeEnd {
                    tick: sim.tick,
                    how: "removed",
                    cause: None,
                    by: None,
                    weapon: None,
                    killer_riding: None,
                });
            }
        }
    }

    fn enemy_unit(sim: &Sim, team: u8, i: usize) -> bool {
        sim.units.get(i).is_some_and(|v| !sim.allied(team, v.team))
    }

    /// Was the life of handle `h` a hero's.
    fn hero_life(&self, h: UnitHandle) -> bool {
        self.life_of
            .get(&(h.index, h.gen))
            .is_some_and(|&l| self.lives[l].hero)
    }

    /// The vehicle class the life of handle `h` rode on its last tick alive.
    fn riding(&self, h: UnitHandle) -> Option<u32> {
        let l = *self.life_of.get(&(h.index, h.gen))?;
        self.lives[l].riding
    }

    /// The weapon of `shooter`'s damage event at `at` in this tick's
    /// events, which struck `struck`: the module header's rule, exact or a
    /// guess.
    fn weapon_of(&self, sim: &Sim, at: usize, shooter: UnitHandle, struck: Struck) -> Attr {
        let exact = |w: u32| Attr {
            weapon: Some(w),
            guess: false,
        };
        if let Some(&(_, w)) = self.tick_exact.iter().find(|(h, _)| *h == shooter) {
            return exact(w);
        }
        // A bolt's direct hit: its Impact is the event just before
        // (`Sim::push_impact`, then the damage).
        if let Some(&Event::Impact {
            weapon_class,
            surface,
            vehicle,
            ..
        }) = at.checked_sub(1).and_then(|k| sim.events.get(k))
        {
            let own = match struck {
                Struck::Soldier { blast: false } => {
                    surface == core::impact::Surface::Soldier && vehicle.is_none()
                }
                Struck::Vehicle(vh) => vehicle == Some(vh),
                _ => false,
            };
            if own {
                return exact(weapon_class);
            }
        }
        let life = self
            .life_of
            .get(&(shooter.index, shooter.gen))
            .map(|&l| &self.lives[l]);
        // A blast: this tick's blown-up classes that his life fired.
        if !matches!(struck, Struck::Soldier { blast: false }) {
            if let Some(l) = life {
                let mine = || self.tick_blasts.iter().filter(|(_, w)| l.fired.contains(w));
                if let Some(&(_, first)) = mine().next() {
                    if mine().all(|&(_, w)| w == first) {
                        return exact(first);
                    }
                    let w = mine()
                        .filter(|(k, _)| *k < at)
                        .next_back()
                        .map_or(first, |x| x.1);
                    return Attr {
                        weapon: Some(w),
                        guess: true,
                    };
                }
            }
        }
        let last = life.and_then(|l| l.last_fired);
        let guess = |w: Option<u32>| Attr {
            weapon: w,
            guess: true,
        };
        let u = sim
            .units
            .get(shooter.index as usize)
            .filter(|u| u.alive && u.gen == shooter.gen);
        if let Some(u) = u {
            if let Some(m) = u.mount {
                let guns = sim
                    .vehicle(m.vehicle)
                    .and_then(|v| sim.seat_setup.get(v.class as usize)?.as_ref())
                    .and_then(|s| s.guns.get(usize::from(m.seat))?.as_ref());
                if let Some(g) = guns {
                    let seat = |w: u32| g.weapons.iter().any(|x| x.class as u32 == w);
                    return guess(
                        last.filter(|w| seat(*w))
                            .or_else(|| g.weapons.first().map(|x| x.class as u32)),
                    );
                }
            }
            // A melee weapon in hand: exact for a direct hit on a soldier
            // with no bolt (a swing), a guess otherwise.
            if sim
                .weapon_classes
                .get(u.weapon_class)
                .is_some_and(|c| c.melee_class || c.saber.is_some())
            {
                return Attr {
                    weapon: Some(u.weapon_class as u32),
                    guess: !matches!(struck, Struck::Soldier { blast: false }),
                };
            }
        }
        guess(last.or(u.map(|u| u.weapon_class as u32)))
    }

    /// Slot `s`'s numbers for weapon `w` (when known) in a hero life or not.
    fn weapon(&mut self, s: usize, hero: bool, w: Option<u32>) -> Option<&mut WeaponSum> {
        let w = w?;
        Some(self.tally(s)?.weapons.entry((hero, w)).or_default())
    }

    /// Slot `s`'s numbers for vehicle class `c` (when riding).
    fn vehicle(&mut self, s: usize, c: Option<u32>) -> Option<&mut VehicleSum> {
        let c = c?;
        Some(self.tally(s)?.vehicles.entry(c).or_default())
    }

    /// This tick's weapons known exactly: the Force and emitter touches by
    /// unit, and the weapon classes that blew up (a bolt's Impact only when
    /// its class has an explosion), with their event's index.
    fn observe_tick_weapons(&mut self, sim: &Sim) {
        self.tick_exact.clear();
        self.tick_blasts.clear();
        self.tick_hits.clear();
        self.tick_vehicle_hits.clear();
        for (k, e) in sim.events.iter().enumerate() {
            match *e {
                Event::ForceHit {
                    owner,
                    weapon_class,
                    ..
                } => self.tick_exact.push((owner, weapon_class)),
                Event::Emitter {
                    unit, weapon_class, ..
                } => self.tick_exact.push((unit, weapon_class)),
                Event::Impact { weapon_class, .. } => {
                    let explodes = sim
                        .weapon_classes
                        .get(weapon_class as usize)
                        .is_some_and(|c| c.ordnance.explosion.is_some());
                    if explodes {
                        self.tick_blasts.push((k, weapon_class));
                    }
                }
                Event::MineBlast { weapon_class, .. }
                | Event::StickyBlast { weapon_class, .. }
                | Event::WeaponBlast { weapon_class, .. }
                | Event::DroidCharge { weapon_class, .. }
                | Event::OrdnanceExpired { weapon_class, .. }
                | Event::GuidedGone { weapon_class, .. }
                | Event::DroidGone { weapon_class, .. } => {
                    self.tick_blasts.push((k, weapon_class));
                }
                _ => {}
            }
        }
    }

    /// A shot or throw of `unit`'s: his life fired `w`.
    fn fired(&mut self, unit: UnitHandle, w: u32, throw: bool) {
        let hero = self.hero_life(unit);
        let i = unit.index as usize;
        if let Some(t) = self.tally(i) {
            t.shots += u64::from(!throw);
        }
        if let Some(sum) = self.weapon(i, hero, Some(w)) {
            if throw {
                sum.throws += 1;
            } else {
                sum.shots += 1;
            }
        }
        if let Some(l) = self.life(unit) {
            l.shots += u64::from(!throw);
            l.fired.insert(w);
            l.last_fired = Some(w);
        }
    }

    fn observe_events(&mut self, sim: &Sim) {
        self.observe_tick_weapons(sim);
        for (at, e) in sim.events.iter().enumerate() {
            match *e {
                // A building's or capital ship's own gun shoots as no unit
                // (`tally` keeps it out of the rows).
                Event::Shot {
                    unit, weapon_class, ..
                } => self.fired(unit, weapon_class, false),
                Event::Throw {
                    unit, weapon_class, ..
                } => self.fired(unit, weapon_class, true),
                Event::Hit {
                    direct,
                    shooter,
                    victim,
                    damage,
                    age,
                    ..
                } => {
                    let (s, v) = (shooter.index as usize, victim.index as usize);
                    if let Some(t) = self.tally(v) {
                        t.damage_taken += f64::from(damage);
                    }
                    if let Some(l) = self.life(victim) {
                        l.damage_taken += f64::from(damage);
                    }
                    if s == v {
                        continue;
                    }
                    let blast = age == core::sim::BLAST_AGE;
                    let a = self.weapon_of(sim, at, shooter, Struck::Soldier { blast });
                    self.tick_hits.push((shooter, victim, a));
                    let team = sim.units.get(s).map(|u| u.team);
                    if team.is_some_and(|t| Self::enemy_unit(sim, t, v)) {
                        let (hero, riding) = (self.hero_life(shooter), self.riding(shooter));
                        if let Some(t) = self.tally(s) {
                            t.damage_dealt += f64::from(damage);
                            t.hits += u64::from(direct);
                        }
                        if let Some(w) = self.weapon(s, hero, a.weapon) {
                            w.damage_dealt += f64::from(damage);
                            w.hits += u64::from(direct);
                            w.estimated_hits += u64::from(a.guess);
                        }
                        if let Some(vs) = self.vehicle(s, riding) {
                            vs.damage_dealt += f64::from(damage);
                        }
                        if let Some(l) = self.life(shooter) {
                            l.damage_dealt += f64::from(damage);
                            l.hits += u64::from(direct);
                        }
                    }
                }
                Event::FallDamage { victim, damage, .. } => {
                    if let Some(t) = self.tally(victim.index as usize) {
                        t.damage_taken += f64::from(damage);
                    }
                    if let Some(l) = self.life(victim) {
                        l.damage_taken += f64::from(damage);
                    }
                }
                Event::VehicleHit {
                    shooter: Some(shooter),
                    vehicle,
                    damage,
                    dir,
                } => {
                    let s = shooter.index as usize;
                    let team = sim.units.get(s).map(|u| u.team);
                    let vteam = sim
                        .vehicles
                        .get(vehicle.index as usize)
                        .and_then(|v| v.team);
                    let enemy = match (team, vteam) {
                        (Some(a), Some(b)) => !sim.allied(a, b),
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if enemy {
                        // A bolt or blast; a direct one has a direction.
                        let hit = u64::from(dir.is_some() && damage > 0.0);
                        let a = self.weapon_of(sim, at, shooter, Struck::Vehicle(vehicle));
                        self.tick_vehicle_hits.push((shooter, vehicle, a));
                        let (hero, riding) = (self.hero_life(shooter), self.riding(shooter));
                        if let Some(t) = self.tally(s) {
                            t.vehicle_damage_dealt += f64::from(damage);
                            t.hits += hit;
                        }
                        if let Some(w) = self.weapon(s, hero, a.weapon) {
                            w.vehicle_damage_dealt += f64::from(damage);
                            w.hits += hit;
                            w.estimated_hits += u64::from(a.guess);
                        }
                        if let Some(vs) = self.vehicle(s, riding) {
                            vs.vehicle_damage_dealt += f64::from(damage);
                        }
                        if let Some(l) = self.life(shooter) {
                            l.vehicle_damage_dealt += f64::from(damage);
                            l.hits += hit;
                        }
                    }
                }
                Event::TurretHit {
                    shooter,
                    team,
                    damage,
                    ..
                } => {
                    let s = shooter.index as usize;
                    if sim.units.get(s).is_some_and(|u| !sim.allied(u.team, team)) {
                        let a = self.weapon_of(sim, at, shooter, Struck::Other);
                        let (hero, riding) = (self.hero_life(shooter), self.riding(shooter));
                        if let Some(t) = self.tally(s) {
                            t.vehicle_damage_dealt += f64::from(damage);
                        }
                        if let Some(w) = self.weapon(s, hero, a.weapon) {
                            w.vehicle_damage_dealt += f64::from(damage);
                            w.estimated_hits += u64::from(a.guess);
                        }
                        if let Some(vs) = self.vehicle(s, riding) {
                            vs.vehicle_damage_dealt += f64::from(damage);
                        }
                        if let Some(l) = self.life(shooter) {
                            l.vehicle_damage_dealt += f64::from(damage);
                        }
                    }
                }
                Event::VehicleDestroyed {
                    vehicle,
                    class,
                    killer: Some(killer),
                    ..
                } => {
                    let k = killer.index as usize;
                    let vteam = sim
                        .vehicles
                        .get(vehicle.index as usize)
                        .and_then(|v| v.team);
                    let enemy = sim
                        .units
                        .get(k)
                        .is_some_and(|u| vteam.is_none_or(|t| !sim.allied(u.team, t)));
                    if enemy {
                        if let Some(t) = self.tally(k) {
                            *t.destroyed.entry(class).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn observe_cheats(&mut self, sim: &Sim) {
        for (id, _, on) in sim.cheats.entries() {
            if on {
                self.cheats_ever.insert(id);
            }
        }
        for slot in self.units.iter().filter(|t| t.human).filter_map(|t| t.slot) {
            for (id, _, on) in sim.cheats_for_slot(usize::from(slot)).entries() {
                if on {
                    self.cheats_ever.insert(id);
                }
            }
        }
    }

    fn sample(&self, sim: &Sim) -> Sample {
        Sample {
            t: sim.tick / u64::from(TICK_HZ),
            score: side_score(sim).1,
            alive: [0, 1].map(|t| sim.battle.teams[t].alive()),
            adaptive: (self.adaptive)(sim),
        }
    }

    /// One stepped tick: after `Sim::step`, while its events are there.
    pub fn tick(&mut self, walk: &WalkSim) {
        let sim = &walk.sim;
        self.observe_heroes(sim);
        self.observe_units(walk);
        self.observe_events(sim);
        self.observe_ends(sim);
        self.observe_cheats(sim);
        if self.decided.is_none() && sim.outcome.is_some() {
            self.decided = Some((sim.tick, how_decided(sim)));
        }
        if self.decided.is_none() && sim.tick >= self.next_sample {
            let s = self.sample(sim);
            self.timeline.push(s);
            let every = SAMPLE_SECS * u64::from(TICK_HZ);
            self.next_sample = (sim.tick / every + 1) * every;
        }
    }

    /// The file's JSON: `reason` is `outcome` or `quit`.
    pub fn json(
        &self,
        walk: &WalkSim,
        round: &crate::round_stats::RoundStats,
        names: Option<&crate::event_feed::EventFeed>,
        reason: &str,
    ) -> serde_json::Value {
        let sim = &walk.sim;
        let end_tick = self.decided.map_or(sim.tick, |(t, _)| t);
        let mut timeline = self.timeline.clone();
        let last = self.sample(sim);
        if timeline.last().is_none_or(|s| s.t != last.t) {
            timeline.push(last);
        }
        let (_, final_score) = side_score(sim);
        let side = |team: u8| -> serde_json::Value {
            match team {
                0 | 1 => serde_json::json!(self.factions[usize::from(team)]),
                t => serde_json::json!(format!("team{t}")),
            }
        };
        let name_of = |i: usize| names.map(|f| f.unit_name(sim, sim.handle(i)));
        let weapon_name = |w: u32| weapon_name(sim, w);
        let vehicle_name = |c: u32| vehicle_name(walk, c);
        let life_row = |l: &Life| -> serde_json::Value {
            let end = l.end.as_ref();
            let killed_by = end.and_then(|e| e.by).map(|(h, k)| match k {
                Some(k) => {
                    let kl = &self.lives[k];
                    serde_json::json!({
                        "unit": kl.unit,
                        "human": kl.human,
                        "slot": kl.slot,
                        "team": kl.team,
                        "side": side(kl.team),
                        "class": kl.class,
                        "hero": kl.hero,
                    })
                }
                None => serde_json::json!({ "unit": h.index }),
            });
            serde_json::json!({
                "unit": l.unit,
                "human": l.human,
                "slot": l.slot,
                "team": l.team,
                "side": side(l.team),
                "class": l.class,
                "hero": l.hero,
                "spawn_tick": l.spawn_tick,
                "end_tick": end.map_or(end_tick.max(l.spawn_tick), |e| e.tick),
                "end": end.map_or("round_end", |e| e.how),
                "cause": end.and_then(|e| e.cause).map(|c| format!("{c:?}")),
                "killed_by": killed_by,
                "kills": l.kills,
                "team_kills": l.team_kills,
                "damage_dealt": round1(l.damage_dealt),
                "vehicle_damage_dealt": round1(l.vehicle_damage_dealt),
                "damage_taken": round1(l.damage_taken),
                "shots": l.shots,
                "hits": l.hits,
                "riding": l.riding.map(vehicle_name),
                "killed_with": end.and_then(|e| e.weapon).map(weapon_name),
                "killer_riding": end.and_then(|e| e.killer_riding).map(vehicle_name),
            })
        };
        let lives: Vec<_> = self.lives.iter().map(&life_row).collect();
        // Per slot and class, and per (team, human, class).
        let mut slot_classes: BTreeMap<u32, BTreeMap<&str, ClassSum>> = BTreeMap::new();
        let mut totals: BTreeMap<(u8, bool, &str), ClassSum> = BTreeMap::new();
        for l in &self.lives {
            slot_classes
                .entry(l.unit)
                .or_default()
                .entry(&l.class)
                .or_default()
                .add(l, end_tick);
            totals
                .entry((l.team, l.human, &l.class))
                .or_default()
                .add(l, end_tick);
        }
        let class_totals: Vec<_> = totals
            .iter()
            .map(|((team, human, class), sum)| {
                let mut v = sum.json();
                v["team"] = serde_json::json!(team);
                v["side"] = side(*team);
                v["human"] = serde_json::json!(human);
                v["class"] = serde_json::json!(class);
                v
            })
            .collect();
        let hero_lives: Vec<_> = self
            .lives
            .iter()
            .filter(|l| l.hero)
            .map(|l| {
                let mut v = life_row(l);
                v["name"] = serde_json::json!(name_of(l.unit as usize));
                v["unlocked_tick"] = serde_json::json!(l.unlocked_tick);
                v["offered_tick"] = serde_json::json!(l.offered_tick);
                v["accepted_tick"] = serde_json::json!(l.accepted_tick);
                v
            })
            .collect();
        let hero_classes = [0u8, 1].map(|t| {
            sim.hero_class(t)
                .map(|c| walk.team_template(t).class(c).name.clone())
        });
        let heroes = serde_json::json!({
            "hero_assault": sim.hero_assault(),
            "classes": hero_classes,
            "unlocks": self.hero_log.unlocks.iter().map(|(team, tick)| serde_json::json!({
                "team": team, "side": side(*team), "tick": tick,
            })).collect::<Vec<_>>(),
            "offers": self.hero_log.offers.iter().map(|(tick, h, team)| serde_json::json!({
                "tick": tick,
                "unit": h.index,
                "slot": sim.units.get(h.index as usize).and_then(|u| u.spec.player_slot),
                "team": team,
            })).collect::<Vec<_>>(),
            "lives": hero_lives,
        });
        // Per unit, from the lives: deaths by cause and killer weapon, the
        // vehicles died in, enemy kills and deaths split by human or bot.
        #[derive(Default)]
        struct FromLives {
            deaths_by: BTreeMap<String, u32>,
            deaths_by_weapon: BTreeMap<String, u32>,
            vehicle_deaths: BTreeMap<u32, u32>,
            kills_of: [u32; 2],
            deaths_to: [u32; 2],
        }
        let mut from_lives: BTreeMap<u32, FromLives> = BTreeMap::new();
        for l in &self.lives {
            let Some(e) = l.end.as_ref().filter(|e| e.death()) else {
                continue;
            };
            let killer = e.by.and_then(|(_, k)| k).map(|k| &self.lives[k]);
            let cause = |c: Option<DeathCause>| c.map_or_else(|| "unknown".to_owned(), snake);
            let key = match e.how {
                "killed" if killer.is_some_and(|k| k.hero) => "enemy_hero".to_owned(),
                "killed" if e.killer_riding.is_some() => "enemy_vehicle".to_owned(),
                "killed" => "enemy".to_owned(),
                "team_killed" => "team_kill".to_owned(),
                "forced" => format!("forced_{}", cause(e.cause)),
                "env" => format!("env_{}", cause(e.cause)),
                how => how.to_owned(),
            };
            let enemy = matches!(e.how, "killed" | "forced" | "drained");
            let mine = from_lives.entry(l.unit).or_default();
            *mine.deaths_by.entry(key).or_default() += 1;
            if let Some(c) = l.riding {
                *mine.vehicle_deaths.entry(c).or_default() += 1;
            }
            if let Some(w) = e.weapon.filter(|_| enemy) {
                *mine.deaths_by_weapon.entry(weapon_name(w)).or_default() += 1;
            }
            if let Some(k) = killer.filter(|_| enemy) {
                mine.deaths_to[usize::from(!k.human)] += 1;
                from_lives.entry(k.unit).or_default().kills_of[usize::from(!l.human)] += 1;
            }
        }
        let weapons_json = |t: &Tally, hero: bool| -> serde_json::Map<String, serde_json::Value> {
            let mut out = serde_json::Map::new();
            for (&(_, w), sum) in t.weapons.iter().filter(|((h, _), _)| *h == hero) {
                out.insert(
                    weapon_name(w),
                    serde_json::json!({
                        "shots": sum.shots,
                        "throws": sum.throws,
                        "hits": sum.hits,
                        "damage_dealt": round1(sum.damage_dealt),
                        "vehicle_damage_dealt": round1(sum.vehicle_damage_dealt),
                        "kills": sum.kills,
                        "team_kills": sum.team_kills,
                        "estimated_hits": sum.estimated_hits,
                        "estimated_kills": sum.estimated_kills,
                        "multi_hit": multi_hit(sim, w),
                    }),
                );
            }
            out
        };
        // The end-of-round awards' winners: the most, the lower unit on a
        // tie, none at 0 (`round_stats::screens`).
        let award_of = |i: usize| -> Vec<(&'static str, u32)> {
            let mut v: Vec<_> = round
                .units
                .get(i)
                .map(|r| r.award_counts().to_vec())
                .unwrap_or_default();
            v.push(("bantha_fodder", sim.units.get(i).map_or(0, |u| u.deaths)));
            v
        };
        let mut award_winners: BTreeMap<&'static str, (usize, u32)> = BTreeMap::new();
        for i in (0..sim.units.len()).filter(|&i| sim.units[i].gen > 0) {
            for (key, n) in award_of(i) {
                if n > 0 && award_winners.get(key).is_none_or(|(_, m)| n > *m) {
                    award_winners.insert(key, (i, n));
                }
            }
        }
        let round_award_winners: serde_json::Map<String, serde_json::Value> = award_winners
            .iter()
            .map(|(k, (i, n))| {
                (
                    (*k).to_owned(),
                    serde_json::json!({ "unit": i, "count": n }),
                )
            })
            .collect();
        let mut sizes = [0u32; 2];
        let mut human_sides = BTreeSet::new();
        let mut players = Vec::new();
        let mut humans = Vec::new();
        for (i, t) in self.units.iter().enumerate().filter(|(_, t)| t.seen) {
            if t.team < 2 {
                sizes[usize::from(t.team)] += 1;
            }
            let u = sim.units.get(i);
            let r = round.units.get(i).cloned().unwrap_or_default();
            let name = names.map(|f| f.unit_name(sim, sim.handle(i)));
            if t.human {
                human_sides.insert(t.team);
                humans.push(serde_json::json!({
                    "unit": i,
                    "slot": t.slot,
                    "name": name,
                    "team": t.team,
                    "side": side(t.team),
                    "who": if t.local { "local" } else { "lan" },
                    "seat": t.seat,
                    "award_bits": u.map(|u| sim.award_bits(u)),
                }));
            }
            // Over the weapons that land one hit a shot ([`multi_hit`]).
            let (hits, shots) = t
                .weapons
                .iter()
                .filter(|((_, w), _)| !multi_hit(sim, *w))
                .fold((0, 0), |(h, n), (_, w)| (h + w.hits, n + w.shots));
            let accuracy = (shots > 0).then(|| hits.min(shots) as f64 / shots as f64);
            let by_class = slot_classes.get(&(i as u32));
            let hero_sum = |f: fn(&ClassSum) -> f64| -> f64 {
                by_class.map_or(0.0, |m| m.values().filter(|c| c.hero).map(f).sum())
            };
            let by_class_json: serde_json::Map<String, serde_json::Value> = by_class
                .into_iter()
                .flatten()
                .map(|(c, sum)| ((*c).to_owned(), sum.json()))
                .collect();
            let none = FromLives::default();
            let fl = from_lives.get(&(i as u32)).unwrap_or(&none);
            let mut vehicle_classes: BTreeSet<u32> = t.vehicles.keys().copied().collect();
            vehicle_classes.extend(fl.vehicle_deaths.keys());
            let vehicles: serde_json::Map<String, serde_json::Value> = vehicle_classes
                .into_iter()
                .map(|c| {
                    let sum = t.vehicles.get(&c).cloned().unwrap_or_default();
                    (
                        vehicle_name(c),
                        serde_json::json!({
                            "time_s": round1(sum.ticks as f64 / f64::from(TICK_HZ)),
                            "kills": sum.kills,
                            "deaths": fl.vehicle_deaths.get(&c).copied().unwrap_or(0),
                            "damage_dealt": round1(sum.damage_dealt),
                            "vehicle_damage_dealt": round1(sum.vehicle_damage_dealt),
                        }),
                    )
                })
                .collect();
            let destroyed: serde_json::Map<String, serde_json::Value> = t
                .destroyed
                .iter()
                .map(|(c, n)| (vehicle_name(*c), serde_json::json!(n)))
                .collect();
            let medals_earned: Option<serde_json::Map<String, serde_json::Value>> = t
                .medals_start
                .zip(t.slot.and_then(|s| sim.slot_medal_counts(usize::from(s))))
                .map(|(start, now)| {
                    crate::round_stats::MEDAL_NAMES
                        .iter()
                        .enumerate()
                        .filter_map(|(id, (key, _))| {
                            let n = now[id].saturating_sub(start[id]);
                            (n > 0).then(|| ((*key).to_owned(), serde_json::json!(n)))
                        })
                        .collect()
                });
            let award_name = |m: u16| {
                crate::round_stats::MEDAL_NAMES
                    .get(usize::from(m))
                    .map_or_else(|| format!("award{m}"), |(k, _)| (*k).to_owned())
            };
            let awards_activated: Vec<_> = t
                .awards_on
                .iter()
                .map(|(tick, m)| serde_json::json!({ "tick": tick, "award": award_name(*m) }))
                .collect();
            let awards_held: Vec<_> = (0..16u16)
                .filter(|m| t.award_bits & (1 << m) != 0)
                .map(award_name)
                .collect();
            let round_awards: serde_json::Map<String, serde_json::Value> = award_of(i)
                .into_iter()
                .map(|(k, n)| (k.to_owned(), serde_json::json!(n)))
                .collect();
            let alive_s = |hero: bool| -> f64 {
                by_class.map_or(0.0, |m| {
                    m.values()
                        .filter(|c| c.hero == hero)
                        .map(|c| c.alive_s)
                        .sum()
                })
            };
            // Schema 3's fields, merged into the row below (one `json!` of
            // them all passes the macro's recursion limit).
            let tuning = serde_json::json!({
                "who": if !t.human { "bot" } else if t.local { "local" } else { "lan" },
                "local": t.local,
                "seat": t.seat,
                "time_s": round1(alive_s(false) + alive_s(true)),
                "hero_time_s": round1(alive_s(true)),
                "human_time_s": round1(t.human_ticks as f64 / f64::from(TICK_HZ)),
                "kind_changed": t.human_ticks > 0 && t.bot_ticks > 0,
                "weapons": weapons_json(t, false),
                "hero_weapons": weapons_json(t, true),
                "vehicles": vehicles,
                "vehicles_destroyed": destroyed,
                "deaths_by": fl.deaths_by,
                "deaths_by_weapon": fl.deaths_by_weapon,
                "kills_of_humans": fl.kills_of[0],
                "kills_of_bots": fl.kills_of[1],
                "deaths_to_humans": fl.deaths_to[0],
                "deaths_to_bots": fl.deaths_to[1],
                "medals_earned": medals_earned,
                "awards_activated": awards_activated,
                "awards_held": awards_held,
                "round_awards": round_awards,
            });
            let mut row = serde_json::json!({
                "hero_kills": hero_sum(|c| f64::from(c.kills)) as u32,
                "hero_deaths": hero_sum(|c| f64::from(c.deaths)) as u32,
                "hero_damage_dealt": round1(hero_sum(|c| c.damage_dealt)),
                "by_class": by_class_json,
                "unit": i,
                "human": t.human,
                "slot": t.slot,
                "name": name,
                "team": t.team,
                "side": side(t.team),
                "classes": t.classes,
                "hero_turns": t.hero_turns,
                "kills": r.kills,
                "deaths": u.map_or(0, |u| u.deaths),
                "score": r.points,
                "hero_score": r.hero_points,
                "captures": r.posts,
                "team_kills": r.team_kills,
                "vehicle_kills": r.vehicles,
                "damage_dealt": round1(t.damage_dealt),
                "vehicle_damage_dealt": round1(t.vehicle_damage_dealt),
                "damage_taken": round1(t.damage_taken),
                "shots": t.shots,
                "hits": t.hits,
                "accuracy": accuracy.map(|a| (a * 1000.0).round() / 1000.0),
            });
            if let (Some(row), serde_json::Value::Object(more)) = (row.as_object_mut(), tuning) {
                row.extend(more);
            }
            players.push(row);
        }
        let winner = sim.outcome.map(|w| match w {
            OUTCOME_DRAW => serde_json::json!("draw"),
            t => side(t),
        });
        let humans_team = (human_sides.len() == 1).then(|| *human_sides.first().unwrap());
        let humans_won = match (sim.outcome, humans_team) {
            (Some(OUTCOME_DRAW), _) | (None, _) | (_, None) => None,
            (Some(w), Some(h)) => Some(w == h),
        };
        let now = unix_now();
        let mut out = serde_json::json!({
            "schema": SCHEMA,
            "reason": reason,
            "build_id": crate::netplay::content::build_id(),
            "target": crate::netplay::content::target(),
            "started_unix": self.started_unix,
            "started_utc": crate::matchlog::stamp(self.started_unix),
            "written_utc": crate::matchlog::stamp(now),
            "map": self.info.map,
            "mission": self.info.mission,
            "source_game": self.info.source_game,
            "era": era(&self.factions),
            "mode": self.info.mode,
            "tier": sim.difficulty.label(),
            "seed": self.info.seed,
            "role": self.info.role,
            "local_slot": self.info.local_slot,
            "xl": self.info.xl,
            "team_size_pct": self.info.team_size_pct,
            "team_combatants": sim.team_combatants,
            "team_sizes": sizes,
            "factions": self.factions,
            "awards_all": sim.cheats.all_awards,
            "cheats": self.cheats_ever,
            "humans": humans,
            "humans_team": humans_team,
            "duration_s": end_tick as f64 / f64::from(TICK_HZ),
            "tick_hz": TICK_HZ,
            "winner": winner,
            "winner_team": sim.outcome,
            "humans_won": humans_won,
            "decided_by": self.decided.map_or("unfinished", |(_, how)| how),
            "score_kind": self.score_kind,
            "start_score": self.start_score,
            "final_score": final_score,
            "time_limit_s": sim.time_limit,
            "timeline": timeline,
            "players": players,
            "class_totals": class_totals,
            "heroes": heroes,
            "lives": lives,
        });
        // Schema 3's header fields (one `json!` of them all passes the
        // macro's recursion limit).
        let local_slots: BTreeSet<u8> = std::iter::once(walk.local_slot)
            .chain(walk.locals.iter().map(|l| l.slot))
            .collect();
        if let Some(o) = out.as_object_mut() {
            o.insert("local_slots".into(), serde_json::json!(local_slots));
            o.insert("lan".into(), serde_json::json!(walk.netplay.active));
            o.insert(
                "round_award_winners".into(),
                serde_json::Value::Object(round_award_winners),
            );
        }
        out
    }

    /// Write the file once (prunes the folder first). `None` when already
    /// written or the write failed (said on stderr).
    pub fn write(
        &mut self,
        walk: &WalkSim,
        round: &crate::round_stats::RoundStats,
        names: Option<&crate::event_feed::EventFeed>,
        reason: &str,
    ) -> Option<PathBuf> {
        if self.written {
            return None;
        }
        self.written = true;
        let t0 = std::time::Instant::now();
        let value = self.json(walk, round, names, reason);
        if let Err(e) = std::fs::create_dir_all(&self.dir) {
            eprintln!("session stats: {}: {e}", self.dir.display());
            return None;
        }
        prune(&self.dir, SystemTime::now());
        let name = format!(
            "{}_{}_{}_{}_p{}_s{}.json",
            crate::matchlog::stamp(self.started_unix),
            safe(&self.info.map),
            safe(&self.info.mode),
            safe(&self.info.role),
            self.info.local_slot,
            self.info.seed
        );
        let path = self.dir.join(name);
        // Compact, and through a temporary file renamed into place, so a
        // full disk or a kill mid-write leaves no truncated round.
        let text = serde_json::to_vec(&value).unwrap_or_default();
        let tmp = path.with_extension("json.tmp");
        let done = std::fs::write(&tmp, &text).and_then(|()| std::fs::rename(&tmp, &path));
        self.write_cost = Some((text.len(), t0.elapsed()));
        match done {
            Ok(()) => Some(path),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                eprintln!("session stats: {}: {e}", path.display());
                None
            }
        }
    }

    /// The log line for a written file: its path, size and write time.
    pub fn wrote_line(&self, path: &Path) -> String {
        match self.write_cost {
            Some((bytes, t)) => format!(
                "session stats: wrote {} ({} KB in {:.1} ms)",
                path.display(),
                bytes / 1024,
                t.as_secs_f64() * 1000.0
            ),
            None => format!("session stats: wrote {}", path.display()),
        }
    }

    /// The last [`Self::write`]'s bytes and its time on the calling thread
    /// (the JSON built, serialised and written), for the log line.
    pub fn write_cost(&self) -> Option<(usize, Duration)> {
        self.write_cost
    }
}

/// Can weapon class `w` land several hits per shot (a beam, fat ray,
/// emitter, saber, melee or Force weapon, or several bolts a shot): its
/// hits / shots is no accuracy.
fn multi_hit(sim: &Sim, w: u32) -> bool {
    sim.weapon_classes.get(w as usize).is_some_and(|c| {
        c.ordnance.beam.is_some()
            || c.ordnance.fat_ray.is_some()
            || c.emitter.is_some()
            || c.saber.is_some()
            || c.melee_class
            || c.force.is_some()
            || c.shots_per_salvo > 1
            || c.salvo_count > 1
    })
}

/// Weapon class `w`'s name (`weapon<w>` when the sim has none).
fn weapon_name(sim: &Sim, w: u32) -> String {
    sim.weapon_classes
        .get(w as usize)
        .map(|c| c.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("weapon{w}"))
}

/// Vehicle class `c`'s ODF name (`vehicle<c>` when the walk has none).
fn vehicle_name(walk: &WalkSim, c: u32) -> String {
    walk.vehicle_classes
        .get(c as usize)
        .filter(|n| !n.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("vehicle{c}"))
}

/// A death cause as a snake_case key (`KillFloor` -> `kill_floor`).
fn snake(c: DeathCause) -> String {
    let mut out = String::new();
    for (i, ch) in format!("{c:?}").chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `cw` for a Clone Wars pair, else `gcw`.
pub fn era(factions: &[String; 2]) -> &'static str {
    if factions.iter().any(|f| f == "rep" || f == "cis") {
        "cw"
    } else {
        "gcw"
    }
}

/// How the round just decided was decided (read on the tick its outcome
/// appeared): the time limit, flags, points, tickets or domination.
pub fn how_decided(sim: &Sim) -> &'static str {
    if sim.events.iter().any(|e| matches!(e, Event::TimeUp { .. })) {
        return "time_limit";
    }
    if sim.space_assault.is_some() {
        return "points";
    }
    if sim.ctf.is_some() {
        return "flags";
    }
    if sim.team_points().is_some() {
        return "points";
    }
    match sim.outcome {
        Some(w) if w < 2 => {
            let loser = 1 - usize::from(w);
            if sim.battle.teams[loser].tickets() == 0 {
                "tickets"
            } else if sim.domination.is_some() {
                "domination"
            } else {
                "other"
            }
        }
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_deletes_only_old_round_files() {
        let dir = std::env::temp_dir().join(format!("openbf_session_stats_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (
            "20261211-205426_bf2_kas2_con_single_p0_s42.json",
            "20261211-205433_tat2_eli_host_p0_s1.json",
        );
        for n in [a, b, "c.txt", "notes.json", "20261211-205426_tat2.jsonl"] {
            std::fs::write(dir.join(n), b"{}").unwrap();
        }
        // Now, and six days on: nothing is older than 7 days.
        assert_eq!(KEEP_SECS, 7 * 24 * 3600);
        assert_eq!(prune(&dir, SystemTime::now()), 0);
        let six = SystemTime::now() + Duration::from_secs(6 * 24 * 3600);
        assert_eq!(prune(&dir, six), 0);
        // Eight days on: both round files go; another JSON, the text file
        // and a match log stay (the writer's names only).
        let later = SystemTime::now() + Duration::from_secs(8 * 24 * 3600);
        assert_eq!(prune(&dir, later), 2);
        assert!(!dir.join(a).exists() && !dir.join(b).exists());
        for n in ["c.txt", "notes.json", "20261211-205426_tat2.jsonl"] {
            assert!(dir.join(n).exists(), "{n}");
        }
        assert_eq!(crate::dev::prune(&dir, "jsonl", later), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The LAN build id (`build.rs`) is the commit and a hash of the
    /// uncommitted source: no cargo feature or recording switch can change
    /// it, so a peer recording session stats plays LAN with one that is not.
    #[test]
    fn build_id_ignores_cargo_features() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        for f in ["build.rs", "build_rules.rs"] {
            let src = std::fs::read_to_string(Path::new(manifest).join(f)).unwrap();
            assert!(
                !src.contains("CARGO_FEATURE") && !src.contains("CARGO_CFG_FEATURE"),
                "{f} must not read cargo features: the LAN build id would split flagged builds"
            );
            for switch in ["OPENBF_SESSION_STATS", "OPENBF_DEV", "OPENBF_MATCHLOG"] {
                assert!(
                    !src.contains(switch),
                    "{f} must not read {switch}: the LAN build id would split recording peers"
                );
            }
        }
        // No `session-stats` feature is left to split a build.
        let toml = std::fs::read_to_string(Path::new(manifest).join("Cargo.toml")).unwrap();
        assert!(!toml.contains("session-stats"));
        let id = crate::netplay::content::build_id();
        assert!(!id.contains("session"), "{id}");
    }

    /// Two identical rounds, one with the collector: the same sim hash every
    /// tick (it observes, never steps or writes the sim), and the file holds
    /// the round's header, a timeline and a row per slot.
    #[test]
    fn collector_leaves_the_sim_alone_and_writes_a_round() {
        let mut plain = WalkSim::new(7, glam::Vec3::ZERO, None);
        let mut watched = WalkSim::new(7, glam::Vec3::ZERO, None);
        let dir =
            std::env::temp_dir().join(format!("openbf_session_rounds_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let info = RoundInfo {
            map: "test".into(),
            mode: "con".into(),
            role: "single".into(),
            seed: 7,
            ..Default::default()
        };
        let mut stats = SessionStats::start(info, &watched, dir.clone());
        stats.adaptive = |_| Some(1.0);
        let idle = [core::sim::PadState::default()];
        let ticks = 25 * u64::from(TICK_HZ);
        for _ in 0..ticks {
            plain.step_tick(&idle);
            watched.step_tick(&idle);
            stats.tick(&watched);
            assert_eq!(
                plain.sim.hash(),
                watched.sim.hash(),
                "tick {}",
                plain.sim.tick
            );
        }
        let round = crate::round_stats::RoundStats::default();
        let path = stats
            .write(&watched, &round, None, "quit")
            .expect("written");
        assert!(
            stats.write(&watched, &round, None, "quit").is_none(),
            "once"
        );
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["schema"], SCHEMA);
        assert_eq!(v["map"], "test");
        assert!(!path.with_extension("json.tmp").exists());
        assert!(crate::dev::recorded_name(
            path.file_name().unwrap().to_str().unwrap(),
            "json"
        ));
        assert_eq!(v["reason"], "quit");
        assert_eq!(v["decided_by"], "unfinished");
        assert_eq!(v["build_id"], crate::netplay::content::build_id());
        let timeline = v["timeline"].as_array().unwrap();
        // t = 0, 10, 20 and the closing sample at 25.
        let t: Vec<u64> = timeline.iter().map(|s| s["t"].as_u64().unwrap()).collect();
        assert_eq!(t, [0, 10, 20, 25]);
        assert_eq!(timeline[0]["adaptive"], 1.0);
        let players = v["players"].as_array().unwrap();
        assert_eq!(players.len(), watched.sim.units.len());
        assert!(players.iter().any(|p| p["human"] == true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A round where the human and a bot each play the hero: both get a
    /// hero life (accepted tick, class, end) beside their ordinary life,
    /// the human's kill of the bot hero is a hero kill, and the class
    /// totals split hero from ordinary classes.
    #[test]
    fn hero_lives_and_class_totals() {
        let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
        let p = walk.player;
        let u = &walk.sim.units[p.index as usize];
        let class = core::unit::UnitClass {
            consts: u.spec.consts,
            max_health: u.health.max,
            health_type: u.spec.health_type,
            weapon_class: u.weapon_class,
            total_clips: 6,
            weapon_slot: u.weapon_slot,
            slots: u.spec.slots.clone(),
            jet: false,
            capture_posts: true,
            drops: Default::default(),
            chunk: None,
            droideka: None,
            min: 1,
            max: None,
            unlock_points: 0,
        };
        for team in 0..2 {
            walk.sim.classes[team] = vec![class.clone(), class.clone()];
            let mut hero = walk.teams[team].classes[0].clone();
            hero.name = format!("hero{team}");
            walk.teams[team].classes.truncate(1);
            walk.teams[team].classes.push(hero);
        }
        walk.sim.heroes = Some(core::sim::heroes::Heroes::new([Some(1), Some(1)]));
        // A post per side to respawn the heroes at.
        for (team, x) in [(0u8, 0.0f32), (1, 60.0)] {
            let pos = glam::Vec3::new(x, 0.0, 0.0);
            let (capture_time, neutralize_time) = core::cp::CpDef::class_times(true);
            walk.sim.add_cp(
                core::cp::CpDef {
                    name: format!("cp{team}"),
                    pos,
                    capture: core::region::Region::sphere(pos, 8.0),
                    control: None,
                    value_bleed: 10,
                    value_atk: [10; 2],
                    value_def: [10; 2],
                    spawn_nodes: vec![(pos, 0.0)],
                    capture_time,
                    neutralize_time,
                },
                Some(team),
            );
        }
        let spec = walk.teams[1].spec(
            1,
            glam::Vec3::new(30.0, 0.0, 0.0),
            0.0,
            core::unit::Controller::Ai,
            0,
        );
        let bot = walk.sim.spawn(&spec).expect("an enemy bot").index as usize;
        let dir =
            std::env::temp_dir().join(format!("openbf_session_heroes_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let info = RoundInfo {
            map: "test".into(),
            mode: "con".into(),
            role: "single".into(),
            ..Default::default()
        };
        let mut stats = SessionStats::start(info, &walk, dir.clone());
        let idle = [core::sim::PadState::default()];
        let run = |walk: &mut WalkSim, stats: &mut SessionStats, n: u64| {
            for _ in 0..n {
                walk.step_tick(&idle);
                stats.tick(walk);
            }
        };
        run(&mut walk, &mut stats, 2 * u64::from(TICK_HZ));
        let accepted = walk.sim.tick;
        walk.sim.events.clear();
        assert!(walk.sim.accept_scripted_hero(p.index));
        assert!(walk.sim.accept_scripted_hero(bot as u32));
        stats.tick(&walk);
        run(&mut walk, &mut stats, u64::from(TICK_HZ));
        let hero_p = walk.sim.handle(p.index as usize);
        let hero_b = walk.sim.handle(bot);
        assert!(walk.sim.is_hero(hero_p) && walk.sim.is_hero(hero_b));
        let killed = walk.sim.tick;
        walk.sim.events.clear();
        walk.sim.kill_unit_by(hero_b, Some(hero_p));
        stats.tick(&walk);
        run(&mut walk, &mut stats, u64::from(TICK_HZ));
        let round = crate::round_stats::RoundStats::default();
        let v = stats.json(&walk, &round, None, "quit");
        assert_eq!(v["schema"], SCHEMA);
        let heroes = &v["heroes"];
        assert_eq!(heroes["classes"], serde_json::json!(["hero0", "hero1"]));
        let hl = heroes["lives"].as_array().unwrap();
        assert_eq!(hl.len(), 2, "{hl:#?}");
        let human = hl.iter().find(|l| l["human"] == true).unwrap();
        let botl = hl.iter().find(|l| l["human"] == false).unwrap();
        assert_eq!(human["unit"], p.index);
        assert_eq!(human["class"], format!("hero{}", human["team"]));
        assert_eq!(human["accepted_tick"], accepted);
        assert_eq!(human["spawn_tick"], accepted);
        assert_eq!(human["kills"], 1);
        assert_eq!(human["end"], "round_end");
        assert_eq!(botl["unit"], bot);
        assert_eq!(botl["accepted_tick"], accepted);
        assert_eq!(botl["end"], "killed");
        assert_eq!(botl["end_tick"], killed);
        assert_eq!(botl["killed_by"]["unit"], p.index);
        assert_eq!(botl["killed_by"]["hero"], true);
        assert_eq!(botl["killed_by"]["human"], true);
        // Their ordinary lives before: ended by the accept, no death.
        let lives = v["lives"].as_array().unwrap();
        for unit in [u64::from(p.index), bot as u64] {
            let first = lives.iter().find(|l| l["unit"] == unit).unwrap();
            assert_eq!(first["hero"], false);
            assert_eq!(first["end"], "despawned");
            assert_eq!(first["end_tick"], accepted);
        }
        // The human's row: one hero kill, split by class.
        let row = v["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["unit"] == p.index)
            .unwrap();
        assert_eq!(row["hero_kills"], 1);
        assert_eq!(row["hero_deaths"], 0);
        // Schema 3: the hero's kill is in his hero weapons, not his own.
        let hw = row["hero_weapons"].as_object().unwrap();
        assert_eq!(
            hw.values()
                .map(|w| w["kills"].as_u64().unwrap())
                .sum::<u64>(),
            1
        );
        assert!(row["weapons"]
            .as_object()
            .unwrap()
            .values()
            .all(|w| w["kills"] == 0));
        assert!(row["hero_time_s"].as_f64().unwrap() > 0.0);
        let bot_row = v["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["unit"] == bot)
            .unwrap();
        assert_eq!(bot_row["deaths_by"]["enemy_hero"], 1);
        let hero_name = human["class"].as_str().unwrap();
        assert_eq!(row["by_class"][hero_name]["hero"], true);
        assert_eq!(row["by_class"][hero_name]["kills"], 1);
        let totals = v["class_totals"].as_array().unwrap();
        let bot_hero = totals
            .iter()
            .find(|t| t["human"] == false && t["hero"] == true)
            .unwrap();
        assert_eq!(
            (bot_hero["lives"].clone(), bot_hero["deaths"].clone()),
            (1.into(), 1.into())
        );
        assert!(totals
            .iter()
            .any(|t| t["human"] == false && t["hero"] == false && t["team"] == botl["team"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Schema 3: a bot's shot, hit and kill of the human land on the bot's
    /// weapon; the human's death is an enemy death by that weapon to a
    /// bot; the bot's boundary death is `env_boundary`; the human is this
    /// machine's first seat.
    #[test]
    fn weapons_deaths_by_cause_and_who() {
        let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
        let p = walk.player;
        let spec = walk.teams[1].spec(
            1,
            glam::Vec3::new(30.0, 0.0, 0.0),
            0.0,
            core::unit::Controller::Ai,
            0,
        );
        let bot = walk.sim.spawn(&spec).expect("an enemy bot");
        let w = walk.sim.units[bot.index as usize].weapon_class as u32;
        let wname = weapon_name(&walk.sim, w);
        let mut stats = SessionStats::start(RoundInfo::default(), &walk, std::env::temp_dir());
        let idle = [core::sim::PadState::default()];
        walk.step_tick(&idle);
        stats.tick(&walk);
        let p = walk.sim.handle(p.index as usize);
        let bot = walk.sim.handle(bot.index as usize);
        walk.sim.events.clear();
        walk.sim.events.push(Event::Shot {
            unit: bot,
            weapon_class: w,
            origin: glam::Vec3::ZERO,
            dir: glam::Vec3::X,
        });
        walk.sim.events.push(Event::Hit {
            direct: true,
            shooter: bot,
            victim: p,
            damage: 30.0,
            age: 0.1,
            health_left: 70.0,
            dir: glam::Vec3::X,
            dealt: 1.0,
            taken: 1.0,
        });
        stats.tick(&walk);
        walk.sim.events.clear();
        walk.sim.kill_unit_by(p, Some(bot));
        stats.tick(&walk);
        walk.sim.events.clear();
        walk.sim.kill_environment(bot, DeathCause::Boundary);
        stats.tick(&walk);
        let round = crate::round_stats::RoundStats::default();
        let v = stats.json(&walk, &round, None, "quit");
        assert_eq!(v["schema"], 3);
        assert_eq!(v["local_slots"], serde_json::json!([walk.local_slot]));
        assert_eq!(v["lan"], false);
        let row = |unit: u32| {
            v["players"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["unit"] == unit)
                .unwrap()
                .clone()
        };
        let b = row(bot.index);
        assert_eq!(b["who"], "bot");
        let bw = &b["weapons"][&wname];
        assert_eq!(
            (&bw["shots"], &bw["hits"], &bw["kills"]),
            (&1.into(), &1.into(), &1.into()),
            "{b:#}"
        );
        assert_eq!(bw["damage_dealt"], 30.0);
        assert_eq!(b["hero_weapons"], serde_json::json!({}));
        assert_eq!(b["kills_of_humans"], 1);
        assert_eq!(b["deaths_by"]["env_boundary"], 1);
        let h = row(p.index);
        assert_eq!(
            (&h["who"], &h["local"], &h["seat"]),
            (&"local".into(), &true.into(), &0.into())
        );
        assert_eq!(h["deaths_by"]["enemy"], 1);
        assert_eq!(h["deaths_by_weapon"][&wname], 1);
        assert_eq!(h["deaths_to_bots"], 1);
        assert!(h["round_awards"]["bantha_fodder"].as_u64().is_some());
        let life = v["lives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["unit"] == p.index && l["end"] == "killed")
            .unwrap();
        assert_eq!(life["killed_with"], wname.as_str());
        assert_eq!(life["riding"], serde_json::Value::Null);
        assert_eq!(v["round_award_winners"]["bantha_fodder"]["count"], 1);
    }

    /// Round with the human (`p`) and one enemy bot, stepped once; the
    /// collector and both handles.
    fn duel() -> (WalkSim, SessionStats, UnitHandle, UnitHandle) {
        let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
        let p = walk.player;
        let spec = walk.teams[1].spec(
            1,
            glam::Vec3::new(30.0, 0.0, 0.0),
            0.0,
            core::unit::Controller::Ai,
            0,
        );
        let bot = walk.sim.spawn(&spec).expect("an enemy bot");
        let mut stats = SessionStats::start(RoundInfo::default(), &walk, std::env::temp_dir());
        walk.step_tick(&[core::sim::PadState::default()]);
        stats.tick(&walk);
        let p = walk.sim.handle(p.index as usize);
        let bot = walk.sim.handle(bot.index as usize);
        (walk, stats, p, bot)
    }

    /// One collector tick over exactly `events` (no sim step).
    fn feed(walk: &mut WalkSim, stats: &mut SessionStats, events: Vec<Event>) {
        walk.sim.events = events;
        stats.tick(walk);
    }

    fn row(v: &serde_json::Value, unit: u32) -> serde_json::Value {
        v["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["unit"] == unit)
            .unwrap()
            .clone()
    }

    fn hit(shooter: UnitHandle, victim: UnitHandle, age: f32, direct: bool) -> Event {
        Event::Hit {
            direct,
            shooter,
            victim,
            damage: 10.0,
            age,
            health_left: 90.0,
            dir: glam::Vec3::X,
            dealt: 1.0,
            taken: 1.0,
        }
    }

    /// A building's or capital ship's own gun shoots, hits and kills as
    /// unit index `u32::MAX` (`core::sim::guns`): no row, no crash (it
    /// once grew the rows to 4e9 and aborted every space battle).
    #[test]
    fn a_gun_with_no_unit_makes_no_row() {
        let (mut walk, mut stats, p, _) = duel();
        let gun = UnitHandle {
            index: u32::MAX,
            gen: 3,
        };
        let w = walk.sim.units[p.index as usize].weapon_class as u32;
        feed(
            &mut walk,
            &mut stats,
            vec![
                Event::Shot {
                    unit: gun,
                    weapon_class: w,
                    origin: glam::Vec3::ZERO,
                    dir: glam::Vec3::X,
                },
                Event::Throw {
                    unit: gun,
                    weapon_class: w,
                    origin: glam::Vec3::ZERO,
                },
                hit(gun, p, 0.0, true),
                Event::TurretHit {
                    shooter: gun,
                    turret: 0,
                    team: 0,
                    damage: 5.0,
                    health_left: 0.0,
                },
                Event::Kill {
                    shooter: gun,
                    victim: p,
                },
            ],
        );
        assert_eq!(stats.units.len(), walk.sim.units.len());
        let v = stats.json(
            &walk,
            &crate::round_stats::RoundStats::default(),
            None,
            "quit",
        );
        assert_eq!(v["players"].as_array().unwrap().len(), walk.sim.units.len());
        assert_eq!(row(&v, p.index)["damage_taken"], 10.0);
    }

    /// The bolt's own Impact names a direct hit's weapon: a rocket fired,
    /// then the rifle, then the rocket lands: the rocket's hit and kill.
    /// A blast goes to the blown-up class his LIFE fired, so a grenade he
    /// threw in an earlier life (and an ally's of that class going off
    /// now) takes nothing from his rocket's blast.
    #[test]
    fn hits_take_the_bolts_weapon_and_blasts_the_lifes() {
        let (mut walk, mut stats, p, bot) = duel();
        let base = walk.sim.weapon_classes.len() as u32;
        let named = |name: &str| core::weapon::WeaponClass {
            name: name.into(),
            ..core::weapon::WeaponClass::bf2_rifle()
        };
        let mut rocket = named("t_rocket");
        rocket.ordnance.explosion = Some(Default::default());
        // The grenade first: the lower class, which a set's order tried first.
        walk.sim.weapon_classes.push(named("t_grenade"));
        walk.sim.weapon_classes.push(rocket);
        walk.sim.weapon_classes.push(named("t_rifle"));
        let (grenade, rocket, rifle) = (base, base + 1, base + 2);
        let shot = |unit, weapon_class| Event::Shot {
            unit,
            weapon_class,
            origin: glam::Vec3::ZERO,
            dir: glam::Vec3::X,
        };
        let impact = |weapon_class, surface| Event::Impact {
            pos: glam::Vec3::ZERO,
            dir: glam::Vec3::X,
            weapon_class,
            surface,
            vehicle: None,
        };
        use core::impact::Surface;
        // Life 1: a grenade thrown; then the bot dies and respawns.
        feed(
            &mut walk,
            &mut stats,
            vec![Event::Throw {
                unit: bot,
                weapon_class: grenade,
                origin: glam::Vec3::ZERO,
            }],
        );
        feed(&mut walk, &mut stats, vec![]);
        {
            let u = &mut walk.sim.units[bot.index as usize];
            u.gen += 1;
        }
        let bot = walk.sim.handle(bot.index as usize);
        feed(&mut walk, &mut stats, vec![]);
        // Life 2: rocket, then rifle; the rocket lands on the human.
        feed(&mut walk, &mut stats, vec![shot(bot, rocket)]);
        feed(&mut walk, &mut stats, vec![shot(bot, rifle)]);
        feed(
            &mut walk,
            &mut stats,
            vec![impact(rocket, Surface::Soldier), hit(bot, p, 0.4, true)],
        );
        // An ally's grenade and the rocket's blast on one tick.
        feed(
            &mut walk,
            &mut stats,
            vec![
                Event::StickyBlast {
                    pos: glam::Vec3::ZERO,
                    weapon_class: grenade,
                },
                impact(rocket, Surface::Terrain),
                hit(bot, p, core::sim::BLAST_AGE, false),
            ],
        );
        let v = stats.json(
            &walk,
            &crate::round_stats::RoundStats::default(),
            None,
            "quit",
        );
        let b = row(&v, bot.index);
        let w = &b["weapons"];
        assert_eq!(w["t_rocket"]["hits"], 1, "{w:#}");
        assert_eq!(w["t_rocket"]["damage_dealt"], 20.0, "{w:#}");
        assert_eq!(w["t_rocket"]["estimated_hits"], 0, "{w:#}");
        assert_eq!(w["t_rifle"]["damage_dealt"], 0.0, "{w:#}");
        assert_eq!(w["t_grenade"]["damage_dealt"], 0.0, "{w:#}");
        assert_eq!(w["t_grenade"]["throws"], 1, "{w:#}");
    }

    /// Both fired this life and both blew up this tick: the blast takes
    /// the one whose event came last before the hit, booked as a guess.
    #[test]
    fn two_blasts_of_one_life_are_a_guess() {
        let (mut walk, mut stats, p, bot) = duel();
        let base = walk.sim.weapon_classes.len() as u32;
        let mut a = core::weapon::WeaponClass {
            name: "t_mortar".into(),
            ..core::weapon::WeaponClass::bf2_rifle()
        };
        a.ordnance.explosion = Some(Default::default());
        walk.sim.weapon_classes.push(a);
        let mortar = base;
        let grenade = walk.sim.units[bot.index as usize].weapon_class as u32;
        feed(
            &mut walk,
            &mut stats,
            vec![
                Event::Throw {
                    unit: bot,
                    weapon_class: grenade,
                    origin: glam::Vec3::ZERO,
                },
                Event::Shot {
                    unit: bot,
                    weapon_class: mortar,
                    origin: glam::Vec3::ZERO,
                    dir: glam::Vec3::X,
                },
            ],
        );
        feed(
            &mut walk,
            &mut stats,
            vec![
                Event::StickyBlast {
                    pos: glam::Vec3::ZERO,
                    weapon_class: grenade,
                },
                Event::Impact {
                    pos: glam::Vec3::ZERO,
                    dir: glam::Vec3::X,
                    weapon_class: mortar,
                    surface: core::impact::Surface::Terrain,
                    vehicle: None,
                },
                hit(bot, p, core::sim::BLAST_AGE, false),
            ],
        );
        let v = stats.json(
            &walk,
            &crate::round_stats::RoundStats::default(),
            None,
            "quit",
        );
        let w = &row(&v, bot.index)["weapons"]["t_mortar"];
        assert_eq!(
            (&w["damage_dealt"], &w["estimated_hits"]),
            (&10.0.into(), &1.into()),
            "{w:#}"
        );
    }

    /// The vehicle rows: the human rides a hover tank, shoots the bot's
    /// tank to pieces and the bot with it; the bot's death takes the
    /// weapon of the hit that destroyed his tank (exact).
    #[test]
    fn vehicle_rows() {
        use core::vehicle::{SeatKind, VehicleKind, VehicleSpec};
        let (mut walk, mut stats, p, bot) = duel();
        let my_team = walk.sim.units[p.index as usize].team;
        let spec = |team: u8| VehicleSpec {
            kind: VehicleKind::Hover,
            class: 0,
            home_team: Some(team),
            neutral_when_empty: false,
            spawn_pad: None,
            pos: glam::Vec3::new(if team == my_team { 5.0 } else { 28.0 }, 0.0, 0.0),
            yaw: 0.0,
            max_health: 1000.0,
            health_type: core::weapon::HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        };
        let mine = walk.sim.spawn_vehicle(&spec(my_team));
        let theirs = walk.sim.spawn_vehicle(&spec(1 - my_team));
        assert!(walk.sim.enter_vehicle(p, mine, 0));
        assert!(walk.sim.enter_vehicle(bot, theirs, 0));
        let cannon = walk.sim.weapon_classes.len() as u32;
        walk.sim.weapon_classes.push(core::weapon::WeaponClass {
            name: "t_cannon".into(),
            ..core::weapon::WeaponClass::bf2_rifle()
        });
        for _ in 0..TICK_HZ {
            feed(&mut walk, &mut stats, vec![]);
        }
        walk.sim.events = vec![
            Event::Impact {
                pos: glam::Vec3::ZERO,
                dir: glam::Vec3::X,
                weapon_class: cannon,
                surface: core::impact::Surface::Vehicle,
                vehicle: Some(theirs),
            },
            Event::VehicleHit {
                shooter: Some(p),
                vehicle: theirs,
                damage: 100.0,
                dir: Some(glam::Vec3::X),
            },
            Event::VehicleDestroyed {
                vehicle: theirs,
                class: 0,
                pos: glam::Vec3::ZERO,
                vel: glam::Vec3::ZERO,
                killer: Some(p),
            },
        ];
        walk.sim.kill_unit_by(bot, Some(p));
        assert!(walk
            .sim
            .events
            .iter()
            .any(|e| matches!(e, Event::Kill { .. })));
        stats.tick(&walk);
        let v = stats.json(
            &walk,
            &crate::round_stats::RoundStats::default(),
            None,
            "quit",
        );
        let h = row(&v, p.index);
        let ride = &h["vehicles"]["vehicle0"];
        assert!(ride["time_s"].as_f64().unwrap() >= 1.0, "{h:#}");
        assert_eq!(
            (&ride["kills"], &ride["vehicle_damage_dealt"]),
            (&1.into(), &100.0.into()),
            "{h:#}"
        );
        assert_eq!(h["vehicles_destroyed"]["vehicle0"], 1, "{h:#}");
        assert_eq!(h["vehicle_damage_dealt"], 100.0);
        let b = row(&v, bot.index);
        assert_eq!(b["deaths_by"]["enemy_vehicle"], 1, "{b:#}");
        let life = v["lives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["unit"] == bot.index && l["end"] == "killed")
            .unwrap();
        assert_eq!(life["killer_riding"], "vehicle0");
        assert_eq!(life["killed_with"], "t_cannon");
        assert_eq!(life["riding"], "vehicle0");
        let w = &h["weapons"]["t_cannon"];
        assert_eq!(
            (&w["kills"], &w["estimated_kills"], &w["estimated_hits"]),
            (&1.into(), &0.into(), &0.into()),
            "{h:#}"
        );
        let mine_life = v["lives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["unit"] == p.index)
            .unwrap();
        assert_eq!(mine_life["riding"], "vehicle0");
    }

    /// A splitscreen seat is `local` with its seat; a LAN peer's human is
    /// `lan`; a slot a person and then a bot (a proxy) played says so.
    #[test]
    fn seats_lan_peers_and_kind_changes() {
        let (mut walk, mut stats, p, _) = duel();
        let second = walk.add_local_player(1, None).expect("a second seat");
        let peer = walk.sim.join_human(2, None).expect("a LAN human");
        feed(&mut walk, &mut stats, vec![]);
        walk.sim.units[p.index as usize].proxy_human =
            Some(core::ai::proxy::Strength::Good.profile());
        feed(&mut walk, &mut stats, vec![]);
        let v = stats.json(
            &walk,
            &crate::round_stats::RoundStats::default(),
            None,
            "quit",
        );
        assert_eq!(v["local_slots"], serde_json::json!([0, 1]));
        let s = row(&v, second.index);
        assert_eq!(
            (&s["who"], &s["local"], &s["seat"]),
            (&"local".into(), &true.into(), &1.into()),
            "{s:#}"
        );
        let l = row(&v, peer.index);
        assert_eq!(
            (&l["who"], &l["local"], &l["seat"]),
            (&"lan".into(), &false.into(), &serde_json::Value::Null),
            "{l:#}"
        );
        let h = row(&v, p.index);
        assert_eq!(h["kind_changed"], true, "{h:#}");
        assert!(h["human_time_s"].as_f64().unwrap() > 0.0);
        assert_eq!(l["kind_changed"], false);
    }

    /// On for a played round in every build while dev mode is on; the env
    /// switch turns it off, or on for automated rounds too.
    #[test]
    fn the_switch_follows_dev_mode_and_the_env() {
        assert_eq!(switch(None, None, true), crate::dev::DEFAULT_ON);
        assert!(!switch(None, None, false), "automated rounds: opt in");
        assert!(!switch(None, Some("0"), true));
        assert!(!switch(Some("1"), Some("0"), true));
        assert!(switch(Some("0"), Some("1"), false));
        assert!(!switch(Some("0"), None, true), "dev mode off: off");
        assert!(switch(Some("1"), Some(""), true));
    }

    #[test]
    fn death_causes_are_snake_case() {
        assert_eq!(snake(DeathCause::KillFloor), "kill_floor");
        assert_eq!(snake(DeathCause::Boundary), "boundary");
        assert_eq!(snake(DeathCause::HeroExhausted), "hero_exhausted");
    }

    #[test]
    fn era_and_safe_names() {
        assert_eq!(era(&["rep".into(), "cis".into()]), "cw");
        assert_eq!(era(&["all".into(), "imp".into()]), "gcw");
        assert_eq!(safe("tat2/con x"), "tat2_con_x");
    }
}
