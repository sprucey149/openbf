//! The commander's voice-overs, fed from the sim (card ANNC): the mission's
//! lines and the posts' `VO_*` tables go into `core::announcer`'s rules, this
//! frame's requests onto its voice queue, and whatever the queue starts is
//! played through the caller's `SoundLib` (`main/windowed.rs`). Presentation
//! only: nothing here writes to the sim. RE: `analysis/re-announcer.md`.
//!
//! Post events are read off the OWNER changes between two frames, not off
//! `Sim::events`: a frame that runs several ticks keeps only the last tick's
//! events, and a capture must not be missed.

use crate::layout::MapLayout;
use crate::mission::{MissionDef, VoiceDef};
use crate::walk::WalkSim;
use core::announcer::{
    faction_index, Announcer, BattleLines, Line, PostEvent, PostLines, ScriptBleed, VoiceQueue,
};
use core::fmath::FloatExt;
use core::sim::Sim;
use core::unit::UnitHandle;

/// `name` as `faction`'s commander says it: the mission's line names lead
/// with the speaker's faction (`cis_off_com_report_enemy_losing`), so another
/// army's line of the same role differs in that prefix alone. None when the
/// name has no faction prefix to replace.
fn line_for(name: &str, faction: &str) -> Option<String> {
    let (head, rest) = name.split_once('_')?;
    faction_index(head)?;
    Some(format!("{faction}_{rest}"))
}

/// Issue #202: a destroyable post's Info line's re-ask lock when the bank gives the line
/// no `PlayInterval`: the original's shield generator, shield bunker and techno union Info
/// sounds author 90 s with no deviation.
pub const INFO_LOCK_SECS: f32 = 90.0;

/// The leaving line's re-ask lock when the bank gives the line no `PlayInterval`: the
/// original's `allleaving` sound authors 10 s.
pub const LEAVING_LOCK_SECS: f32 = 10.0;

/// What `listener`'s commander says when he leaves the boundary: the script's
/// `SetOutOfBoundsVoiceOver` for the team of his army (`re-boundary.md` T1b). An army
/// the mission does not have takes the line of its slot, in its own commander's name.
///
/// OURS (fill): an army (all, imp, rep, cis) whose script sets no line for its team gets
/// `<faction>leaving`, so the warning is heard on every map (the original says nothing
/// there: bf1_nab2_hunt's CIS side, bf1_rhn1_con_cw, bf1_yav2_con, and the AI side of
/// the bf2_kam1c and bf2_mus1c campaign scripts). A native side (tusken, jawa, ewok,
/// gungan) has no commander and stays silent: the HUD text alone. A line the bank has
/// no take of is silence (`VoiceQueue::step`). A deliberate difference, kept; measure:
/// listen in a window on each filled map that the bank has the filled take.
pub fn leaving_line(
    voice: &VoiceDef,
    mission_factions: [&str; 2],
    factions: [&str; 2],
    listener: usize,
) -> Option<String> {
    let side = *factions.get(listener)?;
    faction_index(side)?;
    let line_of = |team: usize| {
        voice
            .out_of_bounds
            .iter()
            .find(|(t, _)| usize::from(*t) == team + 1)
            .map(|(_, line)| line.clone())
    };
    let fill = || format!("{}leaving", side.to_ascii_lowercase());
    let line = match mission_factions.iter().position(|f| *f == side) {
        Some(team) => line_of(team),
        None => line_of(listener).map(|_| fill()),
    };
    Some(line.unwrap_or_else(fill))
}

/// The mission's setters as the rules read them, for the two armies that are
/// really in the battle (card ANNC2). A script's lines are keyed by its own
/// team numbers (Lua team n is `mission_factions[n - 1]`), but the shell can
/// seat any army in either slot, and the PS2's listener hears HIS army's
/// commander. So port team p hears the lines the script gives the team of
/// p's faction, about its own team (the script's listener = team entries)
/// and about the other one; an army the mission does not have (an era mix)
/// hears the same roles of the script team in its slot with its own
/// commander's prefix — a line the map's sound library has no take of is
/// silence (`VoiceQueue::step`). A team with no commander (the built-in
/// troopers) hears nothing. `tickets` are the teams' start counts (the
/// low-reinforcement threshold is a fraction of the listener team's count at
/// the call).
pub fn battle_lines(
    voice: &VoiceDef,
    mission_factions: [&str; 2],
    factions: [&str; 2],
    tickets: [u32; 2],
) -> BattleLines {
    let team = |t: u8| matches!(t, 1 | 2).then(|| usize::from(t) - 1);
    let mut out = BattleLines::default();
    for p in 0..2 {
        let side = factions[p];
        if faction_index(side).is_none() {
            continue;
        }
        // The script team whose lines this army hears, and whether they are
        // its own commander's as written.
        let (m, own) = match mission_factions.iter().position(|f| *f == side) {
            Some(m) => (m, true),
            None => (p, false),
        };
        let said = |name: &str| {
            if own {
                Some(name.to_owned())
            } else {
                line_for(name, side)
            }
        };
        // The script's subject team as a port team: its own, or the other.
        let subject = |t: usize| if t == m { p } else { 1 - p };
        for (l, t, name, flag) in &voice.bleeding {
            // A 4th argument of 0 fills the PS2's second table, which no retail
            // script does and nothing here plays.
            if let (Some(l), Some(t), true) = (team(*l), team(*t), *flag) {
                if l == m {
                    out.bleeding[p][subject(t)] = said(name);
                }
            }
        }
        for (l, t, name, x, flag) in &voice.low_reinforcements {
            if let (Some(l), Some(t)) = (team(*l), team(*t)) {
                if l == m {
                    out.set_low(p, subject(t), "", *x, *flag, tickets[p]);
                    out.low[p][subject(t)] = said(name);
                }
            }
        }
    }
    out
}

/// The bleeding and low-reinforcement lines a round keeps. Ground CTF keeps
/// none: its tickets never run down, and the lines end1g, hot1g, tat3 and
/// dag1g set never play in the original (checked against the original game;
/// card GCTF). Space 1-flag keeps its lines as before.
pub fn round_lines(lines: BattleLines, ground_ctf: bool) -> BattleLines {
    if ground_ctf {
        BattleLines::default()
    } else {
        lines
    }
}

/// Whether a battle asks T7 ([`Commander::no_posts`]): only a BF1 battle
/// fought by its own mission's armies. The original plays the T5 line it
/// repeats only where the script set one, and none of BF1's Clone Wars
/// scripts does (re-announcer.md 2.3), so a BF1 Clone Wars battle never says
/// it. A cross-era battle (Clone Wars armies on a map's Galactic Civil War
/// mission, as Galactic Conquest runs one) has translated T5 lines but no
/// original to follow, so it stays silent too. BF2 has no such call.
pub fn no_post_line_applies(
    source_game: &str,
    mission_factions: [&str; 2],
    factions: [&str; 2],
) -> bool {
    source_game == "bf1" && mission_factions == factions
}

/// The voice slots a battle's own script opens (re-announcer.md 1.7): each
/// stream mapped to the slot it is appended to, and the slot every commander
/// line and the unit chatter share. BF2 conquest scripts open one slow slot
/// with both sides' `<side>_unit_vo_slow` and `global_vo_slow` (the native
/// armies' slow streams join it the same way) and one quick slot with the
/// `*_unit_vo_quick` streams and `global_vo_quick`; BF1 opens `cw_vo` or
/// `gcw_vo` (commander lines and chatter) and `cw_tac_vo` or `gcw_tac_vo`
/// (squad talk). Both eras' names are mapped, so an era-mixed battle shares
/// one slot too. A campaign script names its own
/// ([`Commander::route_streams`]); a stream in neither list (a planet's
/// `*_objective_vo_slow`, a map's own) keeps a slot of its own.
pub fn battle_slots(source_game: &str) -> (std::collections::BTreeMap<u32, u32>, u32) {
    use crate::classdb::fnv1a_lowercase as h;
    let mut slots = std::collections::BTreeMap::new();
    let mut join = |slot: &str, streams: &[&str]| {
        for s in streams {
            slots.insert(h(s), h(slot));
        }
    };
    if source_game.eq_ignore_ascii_case("bf1") {
        join("cw_vo", &["cw_vo", "gcw_vo"]);
        join("cw_tac_vo", &["cw_tac_vo", "gcw_tac_vo"]);
        return (slots, h("cw_vo"));
    }
    join(
        "global_vo_slow",
        &[
            "global_vo_slow",
            "all_unit_vo_slow",
            "imp_unit_vo_slow",
            "rep_unit_vo_slow",
            "cis_unit_vo_slow",
            "wok_unit_vo_slow",
            "des_unit_vo_slow",
            "gam_unit_vo_slow",
            "gun_unit_vo_slow",
        ],
    );
    join(
        "global_vo_quick",
        &[
            "global_vo_quick",
            "all_unit_vo_quick",
            "imp_unit_vo_quick",
            "rep_unit_vo_quick",
            "cis_unit_vo_quick",
        ],
    );
    (slots, h("global_vo_slow"))
}

/// Takes a squad answer is drawn among (re-squad-orders.md section 3: three
/// for each of the four armies' `ai_<s>_inf_com_chatter_tac_yes`). A line
/// with fewer takes wraps the draw (`SoundLib::line_take`).
pub const ANSWER_TAKES: u8 = 3;

/// `objectivectf.luac`'s `gSoundEventsCTF_src`: per faction, the line for
/// each 2-flag event, `_att` for the team that does not own the flag and
/// `_def` for the flag's own team (`soundevent_ctf.luac`
/// `SoundEvent_BroadcastVO(event, enemy, owner)` broadcasts
/// `[enemy][event.."_att"]` to the enemy and `[owner][event.."_def"]` to the
/// owner). The script keys only these four factions.
const TWO_FLAG_LINES: [(&str, [(&str, &str); 8]); 4] = [
    (
        "all",
        [
            ("taken_att", "all_impFlag_take_all"),
            ("dropped_att", "all_impFlag_drop_all"),
            ("taken_def", "all_allFlag_take_imp"),
            ("dropped_def", "all_allFlag_drop_imp"),
            ("returned_att", "all_allFlag_returned"),
            ("returned_def", "all_impFlag_returned"),
            ("captured_att", "all_allFlag_score"),
            ("captured_def", "all_impFlag_score"),
        ],
    ),
    (
        "imp",
        [
            ("taken_att", "imp_allFlag_take_imp"),
            ("dropped_att", "imp_allFlag_drop_imp"),
            ("taken_def", "imp_impFlag_take_all"),
            ("dropped_def", "imp_impFlag_drop_all"),
            ("returned_att", "imp_impFlag_returned"),
            ("returned_def", "imp_allFlag_returned"),
            ("captured_att", "imp_impFlag_score"),
            ("captured_def", "imp_allFlag_score"),
        ],
    ),
    (
        "rep",
        [
            ("taken_att", "rep_cisFlag_take_rep"),
            ("dropped_att", "rep_cisFlag_drop_rep"),
            ("taken_def", "rep_repFlag_take_cis"),
            ("dropped_def", "rep_repFlag_drop_cis"),
            ("returned_att", "rep_repFlag_returned"),
            ("returned_def", "rep_cisFlag_returned"),
            ("captured_att", "rep_repFlag_score"),
            ("captured_def", "rep_cisFlag_score"),
        ],
    ),
    (
        "cis",
        [
            ("taken_att", "cis_repFlag_take_cis"),
            ("dropped_att", "cis_repFlag_drop_cis"),
            ("taken_def", "cis_cisFlag_take_rep"),
            ("dropped_def", "cis_cisFlag_drop_rep"),
            ("returned_att", "cis_cisFlag_returned"),
            ("returned_def", "cis_repFlag_returned"),
            ("captured_att", "cis_cisFlag_score"),
            ("captured_def", "cis_repFlag_score"),
        ],
    ),
];

/// The 2-flag line `faction` hears for `event` (`taken`, `dropped`,
/// `returned`, `captured`) on a flag it owns (`own`) or not.
pub fn two_flag_line(faction: &str, event: &str, own: bool) -> Option<&'static str> {
    let key = format!("{event}_{}", if own { "def" } else { "att" });
    TWO_FLAG_LINES
        .iter()
        .find(|(f, _)| *f == faction)?
        .1
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, name)| *name)
}

/// Seconds a take of a squad answer `name` cannot be drawn again (RE
/// section 3, gate 1; the BF1 banks' take locks): `ai_all` / `ai_imp` /
/// `ai_gar` 2.0 s, the other armies' 1.0 s, the single-take Wookiee line
/// none.
pub fn answer_lock_secs(name: &str) -> f32 {
    let side = name.strip_prefix("ai_").unwrap_or(name);
    match side.get(..3) {
        Some("all" | "imp" | "gar") if name.starts_with("ai_") => 2.0,
        Some("wok") => 0.0,
        _ => 1.0,
    }
}

/// A unit chatter line's 3-D level `dist` metres from the ears (the answer's
/// template: MinDistance 7 m, RollOff 3, mute at 150 m).
pub fn chatter_level(dist: f32) -> f32 {
    if dist >= 150.0 {
        0.0
    } else {
        7.0 / (7.0 + 3.0 * (dist - 7.0).fmax(0.0))
    }
}

/// The squad's answers to an order (card SQACK): every unit that takes one
/// asks for its side's "yes"; the request draws one of the line's takes, and
/// a take drawn inside its lock is silent — so an order is answered by one to
/// three lines.
#[derive(Debug, Clone, Default)]
pub struct Answers {
    seed: u32,
    /// (line, take, the second its lock ends).
    locks: Vec<(String, u8, f32)>,
}

impl Answers {
    /// One request for `name` at `now` seconds: the take that will be heard,
    /// or None when the draw fell on a locked one.
    pub fn draw(&mut self, name: &str, lock: f32, now: f32) -> Option<u8> {
        self.seed = self
            .seed
            .wrapping_mul(0x0019_660D)
            .wrapping_add(0x3C6E_F35F);
        let take = ((self.seed >> 8) % u32::from(ANSWER_TAKES)) as u8;
        self.locks.retain(|(_, _, until)| now < *until);
        if self.locks.iter().any(|(n, t, _)| n == name && *t == take) {
            return None;
        }
        self.locks.push((name.to_owned(), take, now + lock));
        Some(take)
    }
}

/// The unclamped bleed rule over the sim's posts, as BF2's script computes
/// it at a post event.
fn script_rates(sim: &Sim) -> [f32; 2] {
    [0, 1].map(|t| core::cp::bf2_bleed_rate(&sim.cps, t))
}

pub struct Commander {
    pub announcer: Announcer,
    pub queue: VoiceQueue,
    queue_stream: Option<u32>,
    stream_queues: std::collections::BTreeMap<u32, VoiceQueue>,
    /// The two teams' faction keys (`rep`, `cis`, ...).
    factions: [String; 2],
    pub answers: Answers,
    /// Each sim post's line table, by `Sim::cps` index.
    posts: Vec<PostLines>,
    /// The posts' owners as of the last frame.
    owners: Vec<Option<u8>>,
    /// The lines the last [`Commander::frame`] asked for (a log's view; the
    /// queue already holds them).
    pub asked: Vec<Line>,
    /// BF2 maps: the conquest script's bleed rate, which is what the PS2's
    /// manager hears (card ANNC2). None on a BF1 map, whose engine rate is
    /// the sim's `bleed_per_sec`.
    pub script_bleed: Option<ScriptBleed>,
    /// The units' combat calls asked since the last
    /// [`Commander::gate_calls`] (card UCALL).
    pub calls_asked: Vec<CallAsk>,
    /// A campaign script's `ScriptCB_SndPlaySound` names, held for
    /// [`Commander::gate_script_sounds`].
    pub script_sounds: Vec<String>,
    /// A sound bank gates the calls: until one does (a headless round, a
    /// sweep) each tick's asks replace the last's.
    gating: bool,
    /// Card UVO2: the battle's unit voice (`crate::vo`). Built on every
    /// map: on a BF1 map only the BF2 classes openbf adds (the port heroes)
    /// author `VOSound` lines, so only they speak through it.
    pub vo: Option<crate::vo::Vo>,
    /// A BF2 map: its trackers ask no `AcquiredTargetSound` and a locked
    /// take steps to the next (card UVO2). False on a BF1 map.
    pub bf2_map: bool,
    /// Each team's line for leaving the boundary, set for the battle: the followed player's
    /// team picks it (splitscreen: the first awake player may be on either side).
    leaving_lines: [Option<String>; 2],
    /// The unit [`Commander::leaving`] followed last: a new one (a respawn, or splitscreen's
    /// voice moving to another player) starts with no excursion.
    leaving_unit: Option<UnitHandle>,
    /// The followed player was counting down (on foot, seated, or flying a droid) at the
    /// last [`Commander::leaving`].
    was_leaving: bool,
    /// Each team's leaving line's re-ask lock in seconds: the bank's `PlayInterval` for the
    /// line, else [`LEAVING_LOCK_SECS`]. Read once from the bank by [`Commander::gate_calls`].
    leaving_lock_secs: [f32; 2],
    leaving_lock_read: bool,
    /// The sim tick each leaving line was last asked at, by name.
    leaving_asked: Vec<(String, u64)>,
    /// The sim tick of the last [`Commander::frame`]: a leaving line's lock counts
    /// from the tick a slot starts it.
    frame_tick: u64,
    pub space_round: Option<std::sync::Arc<crate::space_assault::SpaceRound>>,
    speaker_asks: Vec<SpeakerAsk>,
    first_reinforcements: Option<[f32; 2]>,
    last_flag_voice: Option<u64>,
    /// A campaign script's stream slots
    /// ([`crate::campaign_runtime::World::stream_slots`]); empty elsewhere,
    /// where each stream is its own slot.
    stream_slots: std::collections::BTreeMap<u32, u32>,
    /// The slot [`Commander::queue`] stands for once a script names its
    /// slots: the one holding `global_vo_slow`, where every commander line
    /// and unit chatter line of a BF2 battle plays (re-announcer.md §1.7).
    main_slot: Option<u32>,
    /// A campaign script's `ScriptCB_EnableCommandPostVO`
    /// ([`crate::campaign_runtime::World::command_post_vo`]): while clear,
    /// an owner change asks for no post line.
    post_vo: bool,
    /// A BF1 battle: a team's no-post countdown asks T7
    /// ([`Announcer::no_posts`]); BF2 has no such call.
    no_post_line: bool,
    /// The team holding every post as of the last frame (the other team's
    /// countdown is running).
    dominant: Option<u8>,
    /// Each line name's voice stream, as the sound bank said it
    /// ([`Commander::say`]).
    streams_of: std::collections::HashMap<String, Option<u32>>,
    /// Lines asked before the bank has named their stream: routed to their
    /// slot at the next [`Commander::gate_calls`].
    unrouted: Vec<Line>,
    /// Unit lines that passed the bank's gates but are sample-bank sounds,
    /// not stream lines: the caller plays each as a positional one-shot at
    /// its speaker, outside every voice slot (see [`Commander::gate_calls`]).
    pub shots: Vec<Line>,
    /// Every line a slot started in the last [`Commander::frame`], with the
    /// slot's id (the main slot's is its stream hash, 0 without a layout).
    pub started: Vec<(u32, Line)>,
    /// Issue #202: which posts are destroyable ([`core::cp::CommandPost::destroyable`]),
    /// by `Sim::cps` index, and which were killed at the last frame.
    destroyable: Vec<bool>,
    killed: Vec<bool>,
    /// The sim tick each destroyable post's Info line was last asked at, by line name:
    /// posts that name the same line share it ([`Commander::observe_posts`]).
    info_asked: Vec<(String, u64)>,
    /// Each Info line's re-ask lock in seconds, by name: the bank's `PlayInterval` for the
    /// line, read once by [`Commander::gate_calls`]; a line not in it takes
    /// [`INFO_LOCK_SECS`].
    info_locks: Vec<(String, f32)>,
    info_locks_read: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SpeakerAsk {
    unit: u32,
    region: u32,
    center: glam::Vec3,
    reinforcements: f32,
    side: usize,
}

/// One unit's combat call (card UCALL): its class's property for it (None:
/// the class authors none) and where it is said.
#[derive(Debug, Clone, PartialEq)]
pub struct CallAsk {
    pub unit: u32,
    pub call: core::sim::Call,
    pub name: Option<String>,
    pub pos: glam::Vec3,
    /// Card UVO2: the speaker is the event's subject - the line is played
    /// 2-D, at the ears (B2 `FUN_002e6180` 272041-272079).
    pub own: bool,
}

impl Commander {
    /// `posts[i]` and `owners[i]` describe post i; `factions` are the two
    /// teams' mission faction keys; the listener is `listener`'s team.
    pub fn new(
        lines: BattleLines,
        factions: [&str; 2],
        listener: usize,
        posts: Vec<PostLines>,
        owners: Vec<Option<u8>>,
    ) -> Commander {
        Commander {
            announcer: Announcer::new(lines, listener, factions.map(faction_index)),
            queue: VoiceQueue::default(),
            queue_stream: None,
            stream_queues: std::collections::BTreeMap::new(),
            factions: factions.map(str::to_owned),
            answers: Answers::default(),
            posts,
            owners,
            asked: Vec::new(),
            script_bleed: None,
            calls_asked: Vec::new(),
            script_sounds: Vec::new(),
            gating: false,
            vo: None,
            bf2_map: false,
            leaving_lines: [None, None],
            leaving_unit: None,
            was_leaving: false,
            leaving_lock_secs: [LEAVING_LOCK_SECS; 2],
            leaving_lock_read: false,
            leaving_asked: Vec::new(),
            frame_tick: 0,
            space_round: None,
            speaker_asks: Vec::new(),
            first_reinforcements: None,
            last_flag_voice: None,
            stream_slots: std::collections::BTreeMap::new(),
            post_vo: true,
            main_slot: None,
            no_post_line: false,
            dominant: None,
            streams_of: std::collections::HashMap::new(),
            unrouted: Vec::new(),
            shots: Vec::new(),
            started: Vec::new(),
            destroyable: Vec::new(),
            killed: Vec::new(),
            info_asked: Vec::new(),
            info_locks: Vec::new(),
            info_locks_read: false,
        }
    }

    /// The commander of a battle set up from `mission` over `layout`
    /// (`WalkSim::setup_conquest` has run: the sim's posts and tickets are in
    /// place). The listener is the local player's team.
    pub fn for_battle(mission: &MissionDef, layout: &MapLayout, walk: &WalkSim) -> Commander {
        let sim = &walk.sim;
        let tickets = [0, 1].map(|t| sim.battle.teams[t].tickets());
        let posts = sim
            .cps
            .iter()
            .map(|c| {
                layout
                    .cps
                    .iter()
                    .find(|d| d.name == c.def.name)
                    .map(|d| d.vo.clone())
                    .unwrap_or_default()
            })
            .collect();
        let factions = [0, 1].map(|t| walk.teams[t].faction.as_str());
        let mission_factions = [0, 1].map(|t| mission.teams[t].faction.as_str());
        let ground_ctf = sim.ctf.as_ref().is_some_and(|c| !c.is_space());
        let mut c = Commander::new(
            round_lines(
                battle_lines(&mission.voice, mission_factions, factions, tickets),
                ground_ctf,
            ),
            factions,
            usize::from(walk.player_team()),
            posts,
            sim.cps.iter().map(|c| c.owner).collect(),
        );
        c.space_round = walk.space_round.clone();
        c.no_post_line = no_post_line_applies(&mission.source_game, mission_factions, factions);
        c.dominant = sim.domination.map(|(t, _)| t);
        if mission.source_game == "bf2" {
            c.script_bleed = Some(ScriptBleed::new(script_rates(sim)));
            c.bf2_map = true;
        }
        c.vo = Some(crate::vo::Vo::new(0x5d0_u32 ^ sim.tick as u32));
        c.leaving_lines =
            [0, 1].map(|team| leaving_line(&mission.voice, mission_factions, factions, team));
        c.use_battle_slots(&mission.source_game);
        c.destroyable = sim.cps.iter().map(|p| p.destroyable).collect();
        c.killed = sim.cps.iter().map(|p| p.killed).collect();
        c
    }

    /// Each sim post's line table, by `Sim::cps` index.
    pub fn post_lines(&self) -> &[PostLines] {
        &self.posts
    }

    /// Issue #202: mark post `cp` destroyable (tests and callers that build the commander
    /// by hand; [`Commander::for_battle`] reads the sim's posts).
    pub fn set_destroyable(&mut self, cp: usize, killed: bool) {
        if self.destroyable.len() <= cp {
            self.destroyable.resize(cp + 1, false);
            self.killed.resize(cp + 1, false);
        }
        self.destroyable[cp] = true;
        self.killed[cp] = killed;
    }

    /// Issue #202: the destroyable posts' lines of one frame, the post tick's part (it runs
    /// before the manager's update). `killed` and `owners` are each post's now; `tick` is
    /// the sim's.
    ///
    /// - Info: every frame, for a standing destroyable post with an owner, the owner
    ///   faction's `VO_<listener>_<owner>Info` is asked (B1 `FUN_0029edd0(cp, owner, 4, 0)`
    ///   at 228756, gated only on the building being alive; B2 352886): the owner's side
    ///   hears "defend", the attackers "destroy". The PS2 asks it every frame and the
    ///   sound's `PlayInterval` (90 s, no deviation) refuses the repeats; here the ask
    ///   itself is gated by that interval, keyed by the line's name, so posts that name the
    ///   same line share one gate (the three techno unions give one line every 90 s at
    ///   most). measure: the gap from ask to start when the voice is busy (the PS2 times
    ///   the interval from the start).
    /// - Lost: the building's fall (the post keeps its team, so the owner-change path of
    ///   [`Commander::observe`] never sees it) asks `VO_<listener>_<owner>Lost`, event 5 with
    ///   the owner's team (B1 `FUN_0029cc00`, B2 `FUN_00354e10`).
    ///
    /// A rebuild says nothing: the Info line comes back with the post. Read off the posts'
    /// state between two frames, as the owner changes are. Splitscreen: the one listener
    /// of [`Announcer::listener`].
    pub fn observe_posts(
        &mut self,
        killed: &[bool],
        owners: &[Option<u8>],
        tick: u64,
    ) -> Vec<Line> {
        let mut asked: Vec<Line> = Vec::new();
        for (i, &now) in killed.iter().enumerate() {
            if !self.destroyable.get(i).copied().unwrap_or(false) {
                continue;
            }
            let was = self.killed.get(i).copied().unwrap_or(now);
            let (Some(post), Some(owner)) = (self.posts.get(i), owners.get(i).copied().flatten())
            else {
                continue;
            };
            if !self.post_vo {
                continue;
            }
            let owner = usize::from(owner);
            if now && !was {
                // Posts that fall together and share a line say it once.
                if let Some(l) = self.announcer.post(post, PostEvent::Lost, owner) {
                    if !asked.iter().any(|a| a.name == l.name) {
                        asked.push(l);
                    }
                }
                continue;
            }
            if now {
                continue;
            }
            let Some(line) = self.announcer.post(post, PostEvent::Info, owner) else {
                continue;
            };
            let lock = self
                .info_locks
                .iter()
                .find(|(n, _)| *n == line.name)
                .map_or(INFO_LOCK_SECS, |(_, s)| *s);
            let lock = (lock * core::TICK_HZ as f32).ceil() as u64;
            let locked = self
                .info_asked
                .iter()
                .any(|(n, at)| *n == line.name && tick < at.saturating_add(lock));
            if locked
                || self.waiting_anywhere(&line.name)
                || asked.iter().any(|l| l.name == line.name)
            {
                continue;
            }
            self.info_asked.retain(|(n, _)| *n != line.name);
            self.info_asked.push((line.name.clone(), tick));
            asked.push(line);
        }
        self.killed = killed.to_vec();
        for l in &asked {
            self.say(l.clone());
        }
        asked
    }

    /// The Info lines' locks from the bank's `PlayInterval`, read once (the first gated
    /// frame); a line the bank lacks or gives no interval keeps [`INFO_LOCK_SECS`].
    pub fn read_info_locks(&mut self, sounds: &crate::sounds::SoundLib) {
        if self.info_locks_read {
            return;
        }
        self.info_locks_read = true;
        for (i, post) in self.posts.iter().enumerate() {
            if !self.destroyable.get(i).copied().unwrap_or(false) {
                continue;
            }
            for (_, _, event, name) in post.iter() {
                if event != PostEvent::Info || self.info_locks.iter().any(|(n, _)| n == name) {
                    continue;
                }
                if let Some(secs) = sounds.play_interval(name) {
                    self.info_locks.push((name.to_owned(), secs));
                }
            }
        }
    }

    /// Lay the voice slots out as a `source_game` battle's script does
    /// ([`battle_slots`]); a campaign script's own replace them
    /// ([`Commander::route_streams`]).
    pub fn use_battle_slots(&mut self, source_game: &str) {
        let (slots, main) = battle_slots(source_game);
        self.stream_slots = slots;
        self.main_slot = Some(main);
    }

    /// Ask for `line` on its stream's slot: the main queue for a line on the
    /// main slot (or on no stream), a side slot's queue otherwise. Before a
    /// sound bank gates the battle (a headless round, a sweep) every line
    /// is the main queue's. A name the bank has not been asked about waits
    /// for the next [`Commander::gate_calls`], which has the bank.
    fn say(&mut self, line: Line) {
        if !self.gating {
            self.queue.ask(line);
            return;
        }
        match self.streams_of.get(&line.name).copied() {
            Some(stream) => self.queue_for_stream(stream).ask(line),
            None => self.unrouted.push(line),
        }
    }

    /// The lines [`Commander::say`] held, each to its stream's slot.
    fn route_unrouted(&mut self, sounds: &crate::sounds::SoundLib) {
        for line in std::mem::take(&mut self.unrouted) {
            let stream = *self
                .streams_of
                .entry(line.name.clone())
                .or_insert_with(|| sounds.stream_id(&line.name));
            self.queue_for_stream(stream).ask(line);
        }
    }

    /// Whether a line of this name waits on any slot (or for its slot).
    fn waiting_anywhere(&self, name: &str) -> bool {
        self.queue.waiting(name)
            || self.stream_queues.values().any(|q| q.waiting(name))
            || self.unrouted.iter().any(|l| l.name == name)
    }

    /// One frame of the battle's state: the post lines of every owner change
    /// since the last call, then the manager's update (the PS2's order — a
    /// capture that starts a bleed says the capture first, re-announcer.md §4
    /// row 11). The lines asked for are queued, and returned for the log.
    pub fn observe(
        &mut self,
        dt: f32,
        owners: &[Option<u8>],
        bleed: [f32; 2],
        tickets: [u32; 2],
        spawned: bool,
        over: bool,
    ) -> Vec<Line> {
        if spawned {
            self.announcer.player_spawned();
        }
        if over {
            self.announcer.battle_over();
        }
        let mut asked = Vec::new();
        for (i, &now) in owners.iter().enumerate() {
            let was = self.owners.get(i).copied().flatten();
            if was == now {
                continue;
            }
            let Some(post) = self.posts.get(i) else {
                continue;
            };
            if !self.post_vo {
                continue;
            }
            let a = &self.announcer;
            asked.extend(was.and_then(|o| a.post(post, PostEvent::Lost, usize::from(o))));
            asked.extend(now.and_then(|o| a.post(post, PostEvent::Capture, usize::from(o))));
        }
        self.owners = owners.to_vec();
        asked.extend(self.announcer.update(dt, bleed, tickets));
        for l in &asked {
            self.say(l.clone());
        }
        asked
    }

    /// T7 on a BF1 map: `dominant` holds every post; when it starts to, the
    /// other team's no-post countdown begins and [`Announcer::no_posts`]
    /// may ask its line. Returns the line queued.
    pub fn no_posts(&mut self, dominant: Option<u8>) -> Option<Line> {
        let was = std::mem::replace(&mut self.dominant, dominant);
        if !self.no_post_line || dominant == was {
            return None;
        }
        let team = 1 - usize::from(dominant?.min(1));
        let line = self.announcer.no_posts(team)?;
        self.say(line.clone());
        Some(line)
    }

    /// The squad's answers of the tick the sim just stepped (card SQACK,
    /// re-squad-orders.md section 3): each unit that took an order asks for
    /// its own CLASS's `AISCResponseYesSirSound` (`yes` gives it, None: the
    /// class names none - the female marksman - and stays silent) at its own
    /// position, on the battle's voice - queued behind what is playing, a
    /// commander line ahead of it, a far unit's behind a near one's. The
    /// PS2 plays only that handle on taking an order (B1 `FUN_00253118`
    /// 171544): the class's `AISCResponseNoSirSound` and its hold line are
    /// never answered. BF2 battles answer with `VOSound` events instead
    /// (`crate::vo::Vo::orders`), so this asks nothing there. Returns the
    /// lines queued. Once per stepped tick (`WalkSim::step_tick`).
    pub fn orders(
        &mut self,
        sim: &Sim,
        player: UnitHandle,
        yes: impl Fn(&core::unit::Unit) -> Option<String>,
    ) -> Vec<Line> {
        if self.bf2_map {
            return Vec::new();
        }
        let ears = sim.units.get(player.index as usize).map(|u| u.soldier.pos);
        let now = sim.tick as f32 * core::TICK_DT;
        let mut asked = Vec::new();
        for e in &sim.events {
            let core::sim::Event::OrderTaken { unit, .. } = e else {
                continue;
            };
            let Some(u) = sim.unit(*unit) else { continue };
            let Some(name) = yes(u) else { continue };
            let Some(take) = self.answers.draw(&name, answer_lock_secs(&name), now) else {
                continue;
            };
            let dist = ears.map_or(0.0, |p| (u.soldier.pos - p).length());
            asked.push(Line {
                name,
                // PROVISIONAL: the chatter template's Bias / Priority were
                // not read; half the level keeps a commander line ahead.
                key: 0.5 * chatter_level(dist),
                mode_3d: true,
                take: Some(take),
                at: Some(u.soldier.pos),
            });
        }
        for l in &asked {
            self.say(l.clone());
        }
        asked
    }

    /// Say the player's leaving line when his countdown starts (on foot, seated, or flying
    /// a droid; `Sim::is_leaving`): once an excursion, to him alone (`re-boundary.md` T1,
    /// T5), and never within the line's lock of the last time it was asked. Returns it when
    /// asked. Once per stepped tick (`WalkSim::step_tick`); time is the sim's tick.
    /// Splitscreen: `player` is the first awake local player, and the line is his team's.
    pub fn leaving(&mut self, sim: &Sim, player: UnitHandle) -> Option<Line> {
        self.follow_leaving(player);
        let team = sim
            .units
            .get(player.index as usize)
            .map_or(0, |u| usize::from(u.team.min(1)));
        self.leaving_now(sim.is_leaving(player), team, sim.tick)
    }

    /// The leaving lines' locks from the bank's `PlayInterval`, read once (the first
    /// gated frame); a line the bank lacks or gives no interval keeps
    /// [`LEAVING_LOCK_SECS`].
    fn read_leaving_locks(&mut self, sounds: &crate::sounds::SoundLib) {
        if self.leaving_lock_read {
            return;
        }
        self.leaving_lock_read = true;
        for team in 0..2 {
            if let Some(secs) = self.leaving_lines[team]
                .as_deref()
                .and_then(|n| sounds.play_interval(n))
            {
                self.leaving_lock_secs[team] = secs;
            }
        }
    }

    /// A leaving line has started to play at sim tick `tick`: its lock counts from
    /// here, as the original's `PlayInterval` counts from the last play. Until it
    /// plays, the ask holds the lock (and a waiting line is not asked twice).
    fn leaving_played(&mut self, name: &str, tick: u64) {
        if let Some(at) = self
            .leaving_asked
            .iter_mut()
            .find_map(|(l, at)| (l == name).then_some(at))
        {
            *at = (*at).max(tick);
        }
    }

    fn follow_leaving(&mut self, player: UnitHandle) {
        if self.leaving_unit != Some(player) {
            self.leaving_unit = Some(player);
            self.was_leaving = false;
        }
    }

    fn leaving_now(&mut self, now: bool, team: usize, tick: u64) -> Option<Line> {
        let started = now && !self.was_leaving;
        self.was_leaving = now;
        let team = team.min(1);
        // The line's `PlayInterval` (10 s for the original's `allleaving`) keeps it from
        // repeating: an excursion that starts within it of the last play (or of an ask
        // still waiting) says nothing, and it is not asked later in the same excursion:
        // the original asks only when the timer starts (T1, T5).
        // Ticks, not wall time, so every machine and replay agrees.
        let lock = (self.leaving_lock_secs[team] * core::TICK_HZ as f32).ceil() as u64;
        let name = self.leaving_lines[team].as_deref().filter(|n| {
            started
                && !self
                    .leaving_asked
                    .iter()
                    .any(|(l, at)| l == n && tick < at.saturating_add(lock))
                && !self.waiting_anywhere(n)
        })?;
        let line = Line::commander(name);
        self.leaving_asked.retain(|(l, _)| l != name);
        self.leaving_asked.push((name.to_owned(), tick));
        self.say(line.clone());
        Some(line)
    }

    fn space_calls(&mut self, sim: &Sim) {
        let Some(round) = self.space_round.clone() else {
            return;
        };
        let listener = self.announcer.listener();
        for e in &sim.events {
            match *e {
                core::sim::Event::SpaceObjectiveDown { objective, owner } => {
                    let Some(o) = round.objectives.get(usize::from(objective)) else {
                        continue;
                    };
                    let name = if usize::from(owner) == listener {
                        &o.def_vo
                    } else {
                        &o.att_vo
                    };
                    self.say(Line::commander(name));
                }
                core::sim::Event::SpaceLinkChanged { kind, index, up } => {
                    let Some(event) = round.scripted(kind, index, up) else {
                        continue;
                    };
                    for (name, team) in &event.vos {
                        if usize::from(*team) == listener {
                            self.say(Line::commander(name));
                        }
                    }
                }
                // The original says them at the score limit, 4 s before the
                // round ends (`SpaceScoreReached`), not with the end banner.
                core::sim::Event::SpaceScoreReached { team } => {
                    let name = if usize::from(team) == listener {
                        round.win_vo.get(listener)
                    } else {
                        round.lose_vo.get(listener)
                    };
                    if let Some(name) = name.filter(|n| !n.is_empty()) {
                        self.say(Line::commander(name));
                    }
                }
                _ => {}
            }
        }
    }

    fn flag_calls(&mut self, sim: &Sim) {
        let Some(ctf) = sim.ctf.as_ref() else {
            return;
        };
        if ctf.mode == core::sim::CtfMode::TwoFlag {
            self.two_flag_calls(sim, ctf);
            return;
        }
        let listener = self.announcer.listener();
        let Some(speaker) = self.factions.get(listener).cloned() else {
            return;
        };
        for event in &sim.events {
            let (team, action) = match *event {
                core::sim::Event::FlagPickedUp { team, .. } => (team, "take"),
                core::sim::Event::FlagDropped { team, .. } => (team, "drop"),
                core::sim::Event::FlagCaptured { team, .. } => (team, "score"),
                _ => continue,
            };
            let Some(subject) = self.factions.get(usize::from(team)) else {
                continue;
            };
            if faction_index(&speaker).is_none() || faction_index(subject).is_none() {
                continue;
            }
            if self
                .last_flag_voice
                .is_some_and(|tick| sim.tick.saturating_sub(tick) <= 3 * u64::from(core::TICK_HZ))
            {
                continue;
            }
            let name = if action == "score" {
                format!("{speaker}_{subject}Flag_score")
            } else {
                format!("{speaker}_1Flag_{action}_{subject}")
            };
            self.say(Line::commander(&name));
            self.last_flag_voice = Some(sim.tick);
        }
    }

    /// `objectivectf.luac` proto 9.1, run for pickup (`taken`), drop
    /// (`dropped`) and capture (`captured`): with more than 3 s of mission
    /// time since the last (`lastVOPlayTime`, first -10000), broadcast
    /// [`two_flag_line`] to each team and restart the gate. The script's
    /// `returned` needs the owner to carry its flag, which `AllowTeamPickup`
    /// 0 forbids, and a timed reset (`OnFlagReset`, proto 9.5) asks for
    /// none. OURS: the script also needs the mission's `multiplayerRules`,
    /// which every shipped CTF mission sets; the port does not read it.
    /// replace: the mission's `multiplayerRules`.
    fn two_flag_calls(&mut self, sim: &Sim, ctf: &core::sim::CtfState) {
        let listener = self.announcer.listener();
        let Some(faction) = self.factions.get(listener).cloned() else {
            return;
        };
        for event in &sim.events {
            let (flag, name) = match *event {
                core::sim::Event::FlagPickedUp { flag, .. } => (flag, "taken"),
                core::sim::Event::FlagDropped { flag, .. } => (flag, "dropped"),
                core::sim::Event::FlagCaptured { flag, .. } => (flag, "captured"),
                _ => continue,
            };
            let Some(flag) = ctf.flags.get(usize::from(flag)) else {
                continue;
            };
            if self
                .last_flag_voice
                .is_some_and(|tick| sim.tick.saturating_sub(tick) <= 3 * u64::from(core::TICK_HZ))
            {
                continue;
            }
            self.last_flag_voice = Some(sim.tick);
            let own = usize::from(flag.team) == listener;
            if let Some(line) = two_flag_line(&faction, name, own) {
                self.say(Line::commander(line));
            }
        }
    }

    /// The combat calls of the tick the sim just stepped (card UCALL,
    /// `core::sim::Event::Call`): each asks its unit's class's property, at
    /// the unit. Held for [`Commander::gate_calls`]: the gates are the
    /// sound bank's. Once per stepped tick (`WalkSim::step_tick`).
    /// `rosters` gives every unit its own class (a native's included);
    /// `locals` are the players played on this machine who are not away,
    /// as (slot, unit): the unit voice's subjects.
    ///
    /// `vehicles` are the vehicle classes' sound blocks by the sim's class:
    /// their `VOUnitType` names a vehicle in the unit voice.
    pub fn calls(
        &mut self,
        sim: &Sim,
        rosters: crate::walk::Rosters,
        locals: &[(u8, UnitHandle)],
        vehicles: &[crate::vehicle_class::VehicleSoundClass],
    ) {
        if !self.gating {
            self.calls_asked.clear();
            self.speaker_asks.clear();
        }
        // Hero manager lines use the same 2-D voice queue as the commander.
        for event in &sim.events {
            use core::sim::Event;
            let (unit, class, phase) = match *event {
                Event::HeroOffered { unit, class } => (unit, Some(class), 0),
                Event::Respawn { unit } => (unit, None, 1),
                Event::Kill { victim, .. } | Event::EnvDeath { unit: victim, .. } => {
                    (victim, None, 2)
                }
                _ => continue,
            };
            let Some(u) = sim
                .units
                .get(unit.index as usize)
                .filter(|u| u.gen == unit.gen)
            else {
                continue;
            };
            let class = class.unwrap_or(u.spec.class);
            let hero = &rosters.of(u.team).class(class).cries.hero;
            // OURS (maintainer, 2026-11-05: Hero Assault is better with its
            // heroes' voices; `tat2g_eli` switches hero VO off): in Hero
            // Assault every hero says its own spawn and defeat line where it
            // stands, as the hero manager says the spawn line at the hero
            // (re-announcer.md 2.6); the player's own line is 2-D.
            if sim.hero_assault() {
                let (name, call) = match phase {
                    1 => (&hero.spawned, core::sim::Call::HeroSpawned),
                    2 => (&hero.defeated, core::sim::Call::HeroDefeated),
                    _ => continue,
                };
                if let Some(name) = name {
                    self.calls_asked.push(CallAsk {
                        unit: unit.index,
                        call,
                        name: Some(name.clone()),
                        pos: u.soldier.pos,
                        own: u.is_player,
                    });
                }
                continue;
            }
            if sim.hero_class(u.team) != Some(class) {
                continue;
            }
            // The hero manager says the spawn and defeat lines at the hero
            // (PS2 `FUN_003825c8` / `FUN_00382880`, the hero unit's
            // position): positional, through the bank's gates (their
            // `PlayInterval` and take lock). The offer has no authored
            // line on the disc; it stays the commander's 2-D line.
            let (name, call) = match phase {
                0 => {
                    if let Some(name) = &hero.offer {
                        self.say(Line::commander(name));
                    }
                    continue;
                }
                1 => (&hero.spawned, core::sim::Call::HeroSpawned),
                _ => (&hero.defeated, core::sim::Call::HeroDefeated),
            };
            if let Some(name) = name {
                self.calls_asked.push(CallAsk {
                    unit: unit.index,
                    call,
                    name: Some(name.clone()),
                    pos: u.soldier.pos,
                    own: false,
                });
            }
        }
        self.space_calls(sim);
        self.flag_calls(sim);
        for e in &sim.events {
            let core::sim::Event::Call { unit, call } = *e else {
                continue;
            };
            let Some(u) = sim.unit(unit) else { continue };
            // A BF2 tracker asks no AcquiredTargetSound: its take is the
            // VOSound event's (card UVO2, re-unit-chatter.md 3.7); BF2's
            // grenade warning also asks the class's FleeSound, which only a
            // few locals author - a class without one asks nothing. On a
            // BF1 map only a class with VOSound lines (a port hero) leaves
            // its AcquiredTarget to the unit voice.
            let class = rosters.of(u.team).class(u.spec.class);
            let name = class.cries.call(call).map(str::to_owned);
            let acquired = call == core::sim::Call::Acquired;
            let skip = if self.bf2_map {
                acquired || name.is_none()
            } else {
                acquired && self.vo.is_some() && !class.cries.vo.entries.is_empty()
            };
            if skip {
                continue;
            }
            self.calls_asked.push(CallAsk {
                unit: unit.index,
                call,
                name,
                pos: u.soldier.pos,
                own: false,
            });
        }
        if let Some(vo) = self.vo.as_mut() {
            let vehicle_types: Vec<u8> = vehicles.iter().map(|v| v.vo_unit_type).collect();
            let who: Vec<crate::vo::Who> = sim
                .units
                .iter()
                .map(|u| {
                    let class = rosters.of(u.team).class(u.spec.class);
                    crate::vo::Who {
                        alive: u.alive,
                        team: u.team,
                        body: vo_body(sim, u, class.cries.vo.unit_type, &vehicle_types),
                        lines: &class.cries.vo,
                    }
                })
                .collect();
            let locals: Vec<crate::vo::Local> = locals
                .iter()
                .filter(|(_, h)| sim.unit(*h).is_some())
                .map(|&(slot, h)| crate::vo::Local {
                    slot,
                    unit: h.index as usize,
                })
                .collect();
            for said in vo.tick(sim, &who, &locals, &vehicle_types) {
                let pos = sim.units[said.speaker].soldier.pos;
                self.calls_asked.push(CallAsk {
                    unit: said.speaker as u32,
                    call: core::sim::Call::Vo(said.event),
                    name: Some(said.sound),
                    pos,
                    own: said.own,
                });
            }
            // Squad orders (finding 7): the issuer's own line is 2-D only to
            // a player on this machine; another issuer is heard where he
            // stands. BF1 maps answer orders with the class's yes line
            // instead (`Commander::orders`).
            let players: Vec<usize> = locals.iter().map(|l| l.unit).collect();
            let orders = if self.bf2_map {
                vo.orders(sim, &who, &players)
            } else {
                Vec::new()
            };
            for said in orders {
                let pos = sim.units[said.speaker].soldier.pos;
                self.calls_asked.push(CallAsk {
                    unit: said.speaker as u32,
                    call: core::sim::Call::Vo(said.event),
                    name: Some(said.sound),
                    pos,
                    own: said.own,
                });
            }
        }
        // Card UTALK, the low-health voice (re-unit-chatter.md 2.8): it is
        // not the voice slots'. Each unit says it on its own sound handle
        // (`event_sounds::hero_sample_asks`, `SoundLib::hero_samples`).
    }

    pub fn cockpit(
        &mut self,
        sim: &Sim,
        player: UnitHandle,
        sounds: &[crate::vehicle_class::VehicleSoundClass],
    ) {
        let Some(u) = sim.unit(player) else { return };
        let Some(m) = u.mount.filter(|m| m.seat == 0) else {
            return;
        };
        let Some(v) = sim.vehicle(m.vehicle).filter(|v| v.alive) else {
            return;
        };
        let name = sounds
            .get(v.class as usize)
            .and_then(|s| s.cockpit_sound.clone());
        if name.is_some() {
            self.calls_asked.push(CallAsk {
                unit: player.index,
                call: core::sim::Call::Cockpit,
                name,
                pos: v.pos,
                own: true,
            });
        }
    }

    /// The hangar loudspeakers round each local player (`locals`, as
    /// (slot, unit)): a region asks once a tick, for the first local player
    /// inside it.
    pub fn loudspeakers(
        &mut self,
        sim: &Sim,
        locals: &[(u8, UnitHandle)],
        regions: &[crate::ambience::SoundTrigger],
        rosters: crate::walk::Rosters,
    ) {
        let first = *self
            .first_reinforcements
            .get_or_insert([0, 1].map(|t| sim.battle.teams[t].reinforcements));
        for &(_, player) in locals {
            let Some(u) = sim.unit(player) else { continue };
            let team = usize::from(u.team).min(1);
            let Some(side) = crate::ambience::trigger_side(&rosters.of(u.team).faction) else {
                continue;
            };
            let pos = u
                .mount
                .and_then(|m| sim.vehicle(m.vehicle))
                .map_or(u.soldier.pos, |v| v.pos);
            let reinforcements = if first[team] > 0.0 {
                sim.battle.teams[team].reinforcements / first[team]
            } else {
                1.0
            };
            for r in regions.iter().filter(|r| r.region.contains(pos)) {
                if self.speaker_asks.iter().any(|a| a.region == r.name) {
                    continue;
                }
                self.speaker_asks.push(SpeakerAsk {
                    unit: player.index,
                    region: r.name,
                    center: r.region.center,
                    reinforcements,
                    side,
                });
            }
        }
    }

    /// The calls asked since the last call, through the sound bank's gates
    /// (`SoundLib::ask_line`: the take's lock, the property's interval and
    /// chance, the level at the ear of `ears` nearest the caller): a stream
    /// line that passes joins its stream's voice slot; a sample-bank one (a
    /// Wookiee's or a native's call) is a 3-D one-shot at its speaker, held
    /// in [`Commander::shots`] for the caller to play - the PS2 starts a
    /// non-stream property as any positional sound, never on a voice slot
    /// (B2 `FUN_005519c8` queues only a stream property's segment).
    /// Lines asked by the commander since the last call are routed to their
    /// slot first. Returns every ask with its outcome (a log's view).
    pub fn gate_calls(
        &mut self,
        sounds: &mut crate::sounds::SoundLib,
        ears: impl crate::sounds::Ears,
    ) -> Vec<(CallAsk, Result<Line, crate::sounds::Refused>)> {
        self.gating = true;
        self.read_leaving_locks(sounds);
        self.route_unrouted(sounds);
        let mut asks = std::mem::take(&mut self.calls_asked);
        for s in std::mem::take(&mut self.speaker_asks) {
            let Some(sound) = sounds.trigger_sound(s.region, s.reinforcements, s.side) else {
                continue;
            };
            let name = format!("#{sound:08x}");
            // BF2 FUN_0043f138 (B2:488202-488205): a streamed trigger sound
            // only starts when its own stream slot (e.g. `voiceSlow`) is idle.
            let stream = sounds.stream_id(&name);
            let q = self.queue_for_stream(stream);
            if !q.is_idle() || !q.pending().is_empty() {
                continue;
            }
            asks.push(CallAsk {
                unit: s.unit,
                call: core::sim::Call::Loudspeaker,
                name: Some(name),
                pos: s.center,
                own: false,
            });
        }
        self.read_info_locks(sounds);
        let mut out = Vec::with_capacity(asks.len());
        for a in asks {
            // BF2 steps past a locked take (card UVO2); its subject's own
            // line is 2-D at his ears (the ear nearest him: splitscreen's
            // second player hears his own at his own).
            let at = if a.own { ears.ear(a.pos) } else { a.pos };
            let r = match &a.name {
                Some(n) => sounds.ask_line_with(n, at, ears, self.bf2_map),
                None => Err(crate::sounds::Refused::Unknown),
            };
            if let Ok(l) = &r {
                let mut l = l.clone();
                l.mode_3d = !a.own;
                match a.name.as_deref().and_then(|n| sounds.stream_id(n)) {
                    Some(stream) => self.queue_for_stream(Some(stream)).ask(l),
                    None => self.shots.push(l),
                }
            }
            out.push((a, r));
        }
        out
    }

    /// The sounds a campaign script played this tick. Held like the calls:
    /// without a sound bank each tick's replace the last's.
    pub fn ask_script_sounds(&mut self, names: Vec<String>) {
        if !self.gating {
            self.script_sounds.clear();
        }
        self.script_sounds.extend(names);
    }

    /// Follow the script's `ScriptCB_EnableCommandPostVO` flag.
    pub fn enable_post_vo(&mut self, on: bool) {
        self.post_vo = on;
    }

    /// Take a campaign script's stream slots: a stream appended to a slot
    /// queues on that slot's line, behind or ahead of the others by key, and
    /// never sounds over it (B2 `FUN_005519c8` / `FUN_00550528`,
    /// re-announcer.md §1 steps 2-4). The Naboo campaign appends
    /// `global_vo_slow` and both sides' `*_unit_vo_slow` to the slot it opens
    /// with `nab_objective_vo_slow`, so an objective line waits for a capture
    /// line already sounding instead of playing over it.
    pub fn route_streams(&mut self, slots: &std::collections::BTreeMap<u32, u32>) {
        if slots.is_empty() || *slots == self.stream_slots {
            return;
        }
        self.stream_slots = slots.clone();
        self.main_slot = slots
            .get(&crate::classdb::fnv1a_lowercase("global_vo_slow"))
            .copied();
    }

    /// Select the per-stream voice slot queue matching PS2 stream allocation (`FUN_005519c8`).
    fn queue_for_stream(&mut self, stream: Option<u32>) -> &mut VoiceQueue {
        let stream = stream.map(|s| self.stream_slots.get(&s).copied().unwrap_or(s));
        if let Some(main) = self.main_slot {
            return match stream {
                Some(s) if s != main => self.stream_queues.entry(s).or_default(),
                _ => &mut self.queue,
            };
        }
        if let Some(s) = stream {
            if self
                .stream_queues
                .get(&s)
                .is_some_and(|q| !q.is_idle() || !q.pending().is_empty())
            {
                return self.stream_queues.entry(s).or_default();
            }
        }
        if self.queue.is_idle() && self.queue.pending().is_empty() {
            self.queue_stream = stream;
        }
        match stream {
            Some(s) if self.queue_stream != Some(s) => self.stream_queues.entry(s).or_default(),
            _ => {
                if self.queue_stream.is_none() {
                    self.queue_stream = stream;
                }
                &mut self.queue
            }
        }
    }

    /// The held script sounds by kind (B2 `FUN_0043ceb0` with the queue
    /// flag): a stream property joins the voice queue for its stream slot,
    /// as `BroadcastVoiceOver`'s do; the rest are returned to play 2-D now.
    /// [H] the objective lines' Priority and Bias are not read: their key
    /// is the commander's. trace: the `<planet>_obj_*` templates' Bias.
    pub fn gate_script_sounds(&mut self, sounds: &crate::sounds::SoundLib) -> Vec<String> {
        self.gating = true;
        self.route_unrouted(sounds);
        let mut now = Vec::new();
        for name in std::mem::take(&mut self.script_sounds) {
            if let Some(stream) = sounds.stream_id(&name) {
                self.queue_for_stream(Some(stream))
                    .ask(Line::commander(&name));
            } else {
                now.push(name);
            }
        }
        now
    }

    /// Whether any voice slot is sounding a line now.
    /// The faction key (`rep`, `imp`, ...) of mission team `team`.
    pub fn faction(&self, team: usize) -> Option<&str> {
        self.factions.get(team).map(String::as_str)
    }

    pub fn voice_playing(&self) -> bool {
        !self.queue.is_idle() || self.stream_queues.values().any(|q| !q.is_idle())
    }

    /// [`Commander::observe`] from the sim, then every voice slot's frame
    /// ([`Commander::step_slots`]): `play` starts a line and returns its
    /// length in seconds (None = no take). Returns the line the main slot
    /// started this frame; [`Commander::started`] has every slot's.
    pub fn frame(
        &mut self,
        sim: &Sim,
        player: Option<UnitHandle>,
        dt: f32,
        play: impl FnMut(&Line) -> Option<f32>,
    ) -> Option<Line> {
        // `None` (splitscreen, every local player away): the last listener's side is kept.
        let me = player.and_then(|p| sim.unit(p));
        if let Some(u) = me {
            self.announcer.set_listener(usize::from(u.team));
        }
        let owners: Vec<Option<u8>> = sim.cps.iter().map(|c| c.owner).collect();
        let bleed = match &mut self.script_bleed {
            Some(b) => {
                if owners != self.owners {
                    b.post_event(script_rates(sim));
                }
                b.step(
                    dt,
                    [0, 1].map(|t| sim.battle.teams[t].alive()),
                    [0, 1].map(|t| sim.battle.teams[t].tickets()),
                )
            }
            None => [0, 1].map(|t| sim.battle.teams[t].bleed_per_sec),
        };
        let killed: Vec<bool> = sim.cps.iter().map(|c| c.killed).collect();
        let mut asked = self.observe_posts(&killed, &owners, sim.tick);
        asked.extend(self.observe(
            dt,
            &owners,
            bleed,
            [0, 1].map(|t| sim.battle.teams[t].tickets()),
            me.is_some(),
            sim.outcome.is_some(),
        ));
        asked.extend(self.no_posts(sim.domination.map(|(t, _)| t)));
        self.asked = asked;
        self.frame_tick = sim.tick;
        self.step_slots(dt, play)
    }

    /// Every voice slot's frame: each slot's playing line runs down by `dt`
    /// and an idle slot starts its head (`play` as for
    /// [`Commander::frame`]). [`Commander::started`] lists what each slot
    /// started; the main slot's line is returned.
    pub fn step_slots(
        &mut self,
        dt: f32,
        mut play: impl FnMut(&Line) -> Option<f32>,
    ) -> Option<Line> {
        self.started.clear();
        let started = self.queue.step(dt, |l| play(l));
        if let Some(l) = &started {
            self.started.push((self.main_slot.unwrap_or(0), l.clone()));
        }
        for (slot, q) in self.stream_queues.iter_mut() {
            if let Some(l) = q.step(dt, |l| play(l)) {
                self.started.push((*slot, l));
            }
        }
        self.stream_queues
            .retain(|_, q| !q.is_idle() || !q.pending().is_empty());
        if self.queue.is_idle() && self.queue.pending().is_empty() {
            self.queue_stream = None;
        }
        let tick = self.frame_tick;
        for i in 0..self.started.len() {
            let name = self.started[i].1.name.clone();
            self.leaving_played(&name, tick);
        }
        started
    }
}

/// What BF2's context reads of a unit (card UVO2): where it stands and
/// faces, what it is or sits in - a vehicle's kind, a soldier holding a
/// scoped rifle a sniper (PROVISIONAL [H]: the PS2's test is a class slot
/// not read, `FUN_002a8e88`) - and its `VOUnitType`: a rider's is his
/// vehicle class's (`vehicle_types`, by the sim's class; finding 8: the
/// original's target is the vehicle object, PC 0x00671c80), a soldier's his
/// own class's. The subject's type is never read, so his seat kind stays.
fn vo_body(
    sim: &Sim,
    u: &core::unit::Unit,
    unit_type: u8,
    vehicle_types: &[u8],
) -> crate::vo::Body {
    use core::vehicle::VehicleKind;
    let vehicle = u.mount.and_then(|m| sim.vehicle(m.vehicle));
    let seat = vehicle.map(|v| v.kind);
    let kind = match seat {
        Some(VehicleKind::Flyer) => crate::vo::KIND_FLYER,
        Some(VehicleKind::Hover) => crate::vo::KIND_HOVER,
        Some(VehicleKind::Walker) => crate::vo::KIND_WALKER,
        Some(VehicleKind::Turret) => crate::vo::KIND_TURRET,
        None if core::ai::snipe::is_sniper(sim, u) => crate::vo::KIND_SNIPER,
        None => 0,
    };
    crate::vo::Body {
        pos: u.soldier.pos,
        yaw: u.soldier.yaw,
        kind,
        unit_type: match vehicle {
            Some(v) => vehicle_types.get(v.class as usize).copied().unwrap_or(0),
            None => unit_type,
        },
    }
}

#[cfg(test)]
mod leaving_tests {
    use super::*;

    fn voice() -> VoiceDef {
        VoiceDef {
            out_of_bounds: vec![(2, "Allleaving".into()), (1, "Impleaving".into())],
            ..Default::default()
        }
    }

    #[test]
    fn the_leaving_line_is_the_one_the_script_gives_the_listeners_army() {
        let v = voice();
        let line = |f, l| leaving_line(&v, ["imp", "all"], f, l);
        assert_eq!(line(["imp", "all"], 0).as_deref(), Some("Impleaving"));
        assert_eq!(line(["imp", "all"], 1).as_deref(), Some("Allleaving"));
        // The shell can seat the armies either way round.
        assert_eq!(line(["all", "imp"], 0).as_deref(), Some("Allleaving"));
        // An army the mission lacks takes its slot's, in its commander's name.
        assert_eq!(line(["rep", "all"], 0).as_deref(), Some("repleaving"));
    }

    /// One second of sim ticks.
    const SEC: u64 = core::TICK_HZ as u64;

    #[test]
    fn the_line_is_asked_once_an_excursion() {
        let lines = BattleLines::default();
        let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
        assert_eq!(
            c.leaving_now(true, 0, 0),
            None,
            "a side with no line (a native one)"
        );
        c.leaving_now(false, 0, 1);
        c.leaving_lines[0] = Some("Impleaving".into());
        let said = [true, true, true, false, false]
            .into_iter()
            .zip(2..)
            .map(|(now, t)| c.leaving_now(now, 0, t).is_some())
            .collect::<Vec<_>>();
        assert_eq!(said, [true, false, false, false, false]);
        c.queue.step(0.0, |_| Some(1.0));
        assert!(
            c.leaving_now(true, 0, 2 + 10 * SEC).is_some(),
            "the next excursion, 10 s on"
        );
        assert_eq!(c.leaving_now(false, 0, 3 + 10 * SEC), None);
    }

    /// A soldier on foot runs out of the battlefield: his own countdown starts the line,
    /// once, however long he stays out.
    #[test]
    fn an_on_foot_excursion_asks_the_line_once() {
        let mut sim = Sim::empty(1);
        let p = sim
            .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
            .unwrap();
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        assert!(sim.units[p.index as usize].mount.is_none(), "on foot");
        assert_eq!(c.leaving(&sim, p), None, "inside");
        let mut asked = 0;
        for t in 1..=6 * SEC {
            sim.tick = t;
            sim.units[p.index as usize].leaving = Some(6.5 - t as f32 / SEC as f32);
            asked += usize::from(c.leaving(&sim, p).is_some());
        }
        assert_eq!(asked, 1);
        assert!(c.queue.waiting("Impleaving"));
    }

    /// Out, back in and out again inside the line's 10 s: nothing more is asked, even once
    /// the first ask has played. After 10 s a new excursion asks again.
    #[test]
    fn re_crossing_within_ten_seconds_asks_nothing_and_after_ten_asks_again() {
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        assert!(c.leaving_now(true, 0, 100).is_some());
        c.queue.step(0.0, |_| Some(1.0));
        assert!(!c.queue.waiting("Impleaving"), "it has started");
        c.leaving_now(false, 0, 100 + SEC);
        assert_eq!(c.leaving_now(true, 0, 100 + 2 * SEC), None, "2 s on");
        c.leaving_now(false, 0, 100 + 3 * SEC);
        assert_eq!(
            c.leaving_now(true, 0, 100 + 10 * SEC - 1),
            None,
            "a tick short of 10 s"
        );
        c.leaving_now(false, 0, 100 + 10 * SEC);
        assert!(
            c.leaving_now(true, 0, 100 + 10 * SEC + 1).is_some(),
            "past 10 s"
        );
    }

    /// The lock counts from the line's play, not its ask: a line that waits behind
    /// another starts its 10 s when it plays.
    #[test]
    fn the_lock_counts_from_the_play() {
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        assert!(c.leaving_now(true, 0, 0).is_some());
        // It waits 3 s behind another line, then plays.
        let started = c.queue.step(0.0, |_| Some(1.0)).unwrap();
        c.leaving_played(&started.name, 3 * SEC);
        c.leaving_now(false, 0, 4 * SEC);
        assert_eq!(c.leaving_now(true, 0, 11 * SEC), None, "8 s after its play");
        c.leaving_now(false, 0, 12 * SEC);
        assert!(
            c.leaving_now(true, 0, 13 * SEC + 1).is_some(),
            "past 10 s from the play"
        );
    }

    /// An excursion that starts inside the lock asks nothing, and nothing later while it
    /// lasts, even past the lock: the original asks only when the countdown starts.
    #[test]
    fn an_excursion_starting_inside_the_lock_stays_silent() {
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        assert!(c.leaving_now(true, 0, 0).is_some());
        c.queue.step(0.0, |_| Some(1.0));
        c.leaving_now(false, 0, SEC);
        let said = (2 * SEC..=20 * SEC).filter(|&t| c.leaving_now(true, 0, t).is_some());
        assert_eq!(said.count(), 0);
    }

    /// The invincibility cheat: a spared player's countdown runs below 0 and starts again
    /// (`Sim::tick_boundary`); each restart is a new excursion, asked again once the line's
    /// 10 s from its last play are over. BF2: asked at 0, not at 6.5 s, again at 13 s.
    #[test]
    fn a_spared_players_restarting_countdown_asks_again_after_the_lock() {
        let mut sim = Sim::empty(1);
        let p = sim
            .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
            .unwrap();
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        let period = 196;
        let mut asked = Vec::new();
        for t in 1..=3 * period {
            sim.tick = t;
            // 6.5 s less each update, below 0 on the period's last update, then full again.
            let k = (t - 1) % period + 1;
            sim.units[p.index as usize].leaving = Some(6.5 - k as f32 / SEC as f32);
            if c.leaving(&sim, p).is_some() {
                asked.push(t);
                if let Some(l) = c.queue.step(0.0, |_| Some(1.0)) {
                    c.leaving_played(&l.name, t);
                }
                c.queue.step(10.0, |_| None);
            }
        }
        assert_eq!(asked, [1, 2 * period + 1]);
    }

    /// The bank's `PlayInterval` for the line sets the lock when it gives one.
    #[test]
    fn the_lock_is_the_lines_own_interval() {
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.leaving_lines[0] = Some("Impleaving".into());
        c.leaving_lock_secs[0] = 4.0;
        assert!(c.leaving_now(true, 0, 0).is_some());
        c.queue.step(0.0, |_| Some(1.0));
        c.leaving_now(false, 0, 1);
        assert_eq!(c.leaving_now(true, 0, 4 * SEC - 1), None);
        c.leaving_now(false, 0, 4 * SEC);
        assert!(c.leaving_now(true, 0, 4 * SEC + 1).is_some());
    }

    #[test]
    fn crossing_the_edge_again_and_again_queues_the_line_once() {
        let lines = BattleLines::default();
        let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
        c.leaving_lines[0] = Some("Impleaving".into());
        let said = [true, false, true, false, true].map(|now| c.leaving_now(now, 0, 0).is_some());
        assert_eq!(said, [true, false, false, false, false]);
        // It has started and its lock has run out, so the next crossing may say it again.
        c.queue.step(0.0, |_| Some(1.0));
        c.leaving_now(false, 0, 10 * SEC);
        assert!(c.leaving_now(true, 0, 10 * SEC).is_some());
    }

    /// Issue #194 B12: the voice's followed unit changes (splitscreen's first awake player, or
    /// a respawn): the new one starts with no excursion, and his team's line is said.
    #[test]
    fn a_new_followed_unit_starts_its_own_excursion() {
        let lines = BattleLines::default();
        let mut c = Commander::new(lines, ["imp", "all"], 0, Vec::new(), Vec::new());
        c.leaving_lines = [Some("Impleaving".into()), Some("Allleaving".into())];
        let p1 = UnitHandle { index: 1, gen: 0 };
        let p2 = UnitHandle { index: 2, gen: 0 };
        c.follow_leaving(p1);
        assert_eq!(
            c.leaving_now(true, 0, 0).map(|l| l.name),
            Some("Impleaving".into())
        );
        // P1 drops mid-excursion; P2, outside on the other side, leads: his line, not swallowed.
        c.follow_leaving(p2);
        assert_eq!(
            c.leaving_now(true, 1, 0).map(|l| l.name),
            Some("Allleaving".into())
        );
        // Back to P1, still outside once his line's 10 s lock is over: no stale edge from
        // P2's excursion either way.
        c.queue.step(0.0, |_| Some(1.0));
        c.follow_leaving(p1);
        assert!(c.leaving_now(true, 0, 10 * SEC).is_some());
        assert_eq!(
            c.leaving_now(true, 0, 10 * SEC + 1),
            None,
            "once an excursion"
        );
    }

    /// OURS: a script with no line for an army's team gets `<faction>leaving`; a native
    /// side has no commander and stays silent.
    #[test]
    fn a_script_with_no_line_fills_an_army_and_leaves_natives_silent() {
        let v = VoiceDef::default();
        let line = |m, f, l| leaving_line(&v, m, f, l);
        assert_eq!(
            line(["imp", "all"], ["imp", "all"], 0).as_deref(),
            Some("impleaving")
        );
        assert_eq!(
            line(["imp", "all"], ["rep", "all"], 0).as_deref(),
            Some("repleaving")
        );
        // bf1_rhn1_con_cw sets none for either army.
        assert_eq!(
            line(["rep", "cis"], ["rep", "cis"], 1).as_deref(),
            Some("cisleaving")
        );
        // bf1_nab2_hunt: the CIS army is filled, the Gungans stay silent.
        assert_eq!(
            line(["cis", "gar"], ["cis", "gar"], 0).as_deref(),
            Some("cisleaving")
        );
        assert_eq!(line(["cis", "gar"], ["cis", "gar"], 1), None);
        for native in ["tusken", "jawa", "ewok", "gungan"] {
            assert_eq!(line(["imp", native], ["imp", native], 1), None, "{native}");
        }
        // A script line for one team fills only the other army.
        let one = VoiceDef {
            out_of_bounds: vec![(1, "Impleaving".into())],
            ..Default::default()
        };
        let line = |l| leaving_line(&one, ["imp", "all"], ["imp", "all"], l);
        assert_eq!(line(0).as_deref(), Some("Impleaving"));
        assert_eq!(line(1).as_deref(), Some("allleaving"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_flag_voice_uses_listener_and_event_team_with_cooldown() {
        let mut sim = Sim::empty(1);
        sim.ctf = Some(core::sim::CtfState::new_space_one_flag(
            5,
            glam::Vec3::ZERO,
            glam::Vec3::X,
            glam::Vec3::Z,
        ));
        let carrier = sim
            .spawn(&core::unit::UnitSpec::trooper(1, glam::Vec3::ZERO))
            .unwrap();
        let mut commander =
            Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        sim.events.push(core::sim::Event::FlagPickedUp {
            flag: 0,
            unit: carrier,
            team: 1,
        });
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("imp_1Flag_take_all"));
        sim.events.clear();
        sim.events.push(core::sim::Event::FlagDropped {
            flag: 0,
            unit: carrier,
            team: 1,
            pos: glam::Vec3::ZERO,
        });
        commander.flag_calls(&sim);
        assert!(!commander.queue.waiting("imp_1Flag_drop_all"));
        sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("imp_1Flag_drop_all"));
        sim.events.clear();
        sim.events.push(core::sim::Event::FlagCaptured {
            flag: 0,
            unit: carrier,
            team: 0,
        });
        sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("imp_impFlag_score"));
    }

    /// 2-flag CTF voices each event from the listener's side of the flag:
    /// the enemy flag taken is `_att`, our own flag dropped is `_def`, the
    /// 3 s gate holds a second event, and a capture of the enemy flag is the
    /// capturing side's `captured_att`.
    #[test]
    fn two_flag_voice_follows_the_flag_owner_with_cooldown() {
        let mut sim = Sim::empty(1);
        let (a, b) = (glam::Vec3::X * -50.0, glam::Vec3::X * 50.0);
        sim.ctf = Some(core::sim::CtfState::new_two_flag(3, a, b, b, a));
        let carrier = sim
            .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
            .unwrap();
        let mut commander =
            Commander::new(BattleLines::default(), ["rep", "cis"], 0, vec![], vec![]);
        sim.events.push(core::sim::Event::FlagPickedUp {
            flag: 1,
            unit: carrier,
            team: 0,
        });
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("rep_cisFlag_take_rep"));
        sim.events.clear();
        sim.events.push(core::sim::Event::FlagDropped {
            flag: 0,
            unit: carrier,
            team: 1,
            pos: glam::Vec3::ZERO,
        });
        commander.flag_calls(&sim);
        assert!(!commander.queue.waiting("rep_repFlag_drop_cis"));
        sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("rep_repFlag_drop_cis"));
        sim.events.clear();
        sim.events.push(core::sim::Event::FlagCaptured {
            flag: 1,
            unit: carrier,
            team: 0,
        });
        sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
        commander.flag_calls(&sim);
        assert!(commander.queue.waiting("rep_repFlag_score"));
    }

    /// Ground CTF plays no bleeding or low-reinforcement line (tat3's 1-flag
    /// script sets all eight); space 1-flag keeps them.
    #[test]
    fn ground_ctf_drops_the_ticket_lines() {
        let lines = battle_lines(
            &voice("rep", "cis"),
            ["rep", "cis"],
            ["rep", "cis"],
            [999_999; 2],
        );
        assert!(lines.low[0][0].is_some() && lines.bleeding[0][1].is_some());
        assert_eq!(round_lines(lines.clone(), true), BattleLines::default());
        assert_eq!(round_lines(lines.clone(), false), lines);
    }

    /// A script's four bleeding and four low-reinforcement calls: team 1 is
    /// `a`, team 2 is `b`.
    fn voice(a: &str, b: &str) -> VoiceDef {
        let mut v = VoiceDef::default();
        for (l, side) in [(1u8, a), (2, b)] {
            for t in [1u8, 2] {
                let (bl, low) = if l == t {
                    ("us_overwhelmed", "defeat_im")
                } else {
                    ("enemy_losing", "victory_im")
                };
                v.bleeding
                    .push((l, t, format!("{side}_off_com_report_{bl}"), true));
                v.low_reinforcements
                    .push((l, t, format!("{side}_off_{low}"), 0.1, true));
            }
        }
        v
    }

    fn name(l: &Option<String>) -> &str {
        l.as_deref().unwrap_or("-")
    }

    /// Card ANNC2, acceptance 1: the lines follow the listener's FACTION.
    #[test]
    fn factions() {
        let v = voice("cis", "rep");
        // The mission as written: the script's team numbers are the port's.
        let same = battle_lines(&v, ["cis", "rep"], ["cis", "rep"], [150, 200]);
        assert_eq!(
            name(&same.bleeding[0][0]),
            "cis_off_com_report_us_overwhelmed"
        );
        assert_eq!(
            name(&same.bleeding[0][1]),
            "cis_off_com_report_enemy_losing"
        );
        assert_eq!(
            name(&same.bleeding[1][1]),
            "rep_off_com_report_us_overwhelmed"
        );
        assert_eq!(name(&same.low[1][0]), "rep_off_victory_im");
        assert_eq!(same.low_threshold, [15, 20]);
        // The other side: the Republic sits in team 0's slot.
        let swap = battle_lines(&v, ["cis", "rep"], ["rep", "cis"], [150, 200]);
        assert_eq!(
            name(&swap.bleeding[0][0]),
            "rep_off_com_report_us_overwhelmed"
        );
        assert_eq!(
            name(&swap.bleeding[0][1]),
            "rep_off_com_report_enemy_losing"
        );
        assert_eq!(name(&swap.low[0][0]), "rep_off_defeat_im");
        assert_eq!(name(&swap.low[0][1]), "rep_off_victory_im");
        assert_eq!(
            name(&swap.bleeding[1][1]),
            "cis_off_com_report_us_overwhelmed"
        );
        assert_eq!(
            name(&swap.bleeding[1][0]),
            "cis_off_com_report_enemy_losing"
        );
        assert_eq!(name(&swap.low[1][1]), "cis_off_defeat_im");
        assert_eq!(name(&swap.low[1][0]), "cis_off_victory_im");
        // The threshold is a fraction of the listener team's own tickets.
        assert_eq!(swap.low_threshold, [15, 20]);
        // An era mix: an army the mission does not have hears its own
        // commander say the same roles; the army it does have, its own.
        let mix = battle_lines(&v, ["cis", "rep"], ["imp", "rep"], [150, 200]);
        assert_eq!(
            name(&mix.bleeding[0][0]),
            "imp_off_com_report_us_overwhelmed"
        );
        assert_eq!(name(&mix.bleeding[0][1]), "imp_off_com_report_enemy_losing");
        assert_eq!(name(&mix.low[0][0]), "imp_off_defeat_im");
        assert_eq!(name(&mix.low[0][1]), "imp_off_victory_im");
        assert_eq!(
            name(&mix.bleeding[1][1]),
            "rep_off_com_report_us_overwhelmed"
        );
        assert_eq!(name(&mix.bleeding[1][0]), "rep_off_com_report_enemy_losing");
        let gcw = battle_lines(&v, ["cis", "rep"], ["all", "imp"], [150, 200]);
        for l in 0..2 {
            for t in 0..2 {
                let side = ["all", "imp"][l];
                assert!(name(&gcw.bleeding[l][t]).starts_with(side));
                assert!(name(&gcw.low[l][t]).starts_with(side));
            }
        }
        // No commander (the built-in troopers): nothing.
        let none = battle_lines(&v, ["cis", "rep"], ["team", "team"], [150, 200]);
        assert_eq!(none.bleeding, BattleLines::default().bleeding);
        assert_eq!(none.low, BattleLines::default().low);
        // A line with no faction prefix cannot be another army's.
        assert_eq!(line_for("Allleaving", "rep"), None);
        assert_eq!(
            line_for("all_off_victory_im", "rep").as_deref(),
            Some("rep_off_victory_im")
        );
    }

    /// The whole path: through the manager, a Republic player on the script's
    /// CIS slot hears the Republic's commander for both teams' events.
    #[test]
    fn a_bf2_take_asks_the_vo_line_for_the_targets_unit_type() {
        use core::sim::{Call, Event};
        use core::unit::{Controller, UnitSpec};
        let mut w = crate::walk::WalkSim::new(1, glam::Vec3::ZERO, None);
        let me = w.player.index as usize;
        let mine = w.sim.units[me].team;
        let lines = |v: &[&str], unit_type: u8| {
            std::sync::Arc::new(crate::vo::VoLines {
                entries: v.iter().filter_map(|e| crate::vo::parse_entry(e)).collect(),
                unit_type,
                radius: crate::vo::VO_RADIUS,
            })
        };
        for (t, team) in w.teams.iter_mut().enumerate() {
            for c in &mut team.classes {
                c.cries.acquired = Some("bf1_acquired".into());
                c.cries.vo = if t == usize::from(mine) {
                    lines(
                        &["plain AcquiredTarget", "t7 AcquiredTarget +VOUnitNum7"],
                        3,
                    )
                } else {
                    lines(&[], 7)
                };
            }
        }
        let spawn = |w: &mut crate::walk::WalkSim, team: u8, x: f32| {
            let spec = UnitSpec {
                controller: Controller::Ai,
                ..UnitSpec::trooper(team, glam::Vec3::new(x, 0.0, 0.0))
            };
            w.sim.spawn(&spec).expect("spawn")
        };
        let ally = spawn(&mut w, mine, 10.0);
        let enemy = spawn(&mut w, 1 - mine, 30.0);
        w.sim.units[ally.index as usize].ai.target = Some(enemy.into());
        let mut v = Commander::new(
            BattleLines::default(),
            ["rep", "cis"],
            0,
            Vec::new(),
            Vec::new(),
        );
        v.vo = Some(crate::vo::Vo::new(9));
        v.bf2_map = true;
        let mut said = Vec::new();
        for _ in 0..20 {
            w.sim.events = vec![Event::Call {
                unit: ally,
                call: Call::Acquired,
            }];
            v.calls(
                &w.sim,
                w.rosters(),
                &[(w.local_slot, w.player)],
                &w.vehicle_sounds,
            );
            said.extend(std::mem::take(&mut v.calls_asked));
        }
        // Kept 71 in 101; never BF1's AcquiredTargetSound.
        assert!(said.len() > 5 && said.len() < 20, "{said:?}");
        for a in &said {
            assert_eq!(
                (a.unit, a.call, a.name.as_deref(), a.own),
                (
                    ally.index,
                    Call::Vo(crate::vo::ACQUIRED_TARGET),
                    Some("t7"),
                    false
                )
            );
        }
        // The ally 60 m from the player: silent.
        w.sim.units[ally.index as usize].soldier.pos.x = 60.0;
        w.sim.events = vec![Event::Call {
            unit: ally,
            call: Call::Acquired,
        }];
        for _ in 0..10 {
            v.calls(
                &w.sim,
                w.rosters(),
                &[(w.local_slot, w.player)],
                &w.vehicle_sounds,
            );
        }
        assert!(v.calls_asked.is_empty(), "{:?}", v.calls_asked);
        // A second local player (splitscreen, or a LAN peer's own) beside
        // the ally: the ally speaks with him as the subject.
        let p2 = spawn(&mut w, mine, 62.0);
        let mut near_p2 = 0;
        for _ in 0..20 {
            v.calls(
                &w.sim,
                w.rosters(),
                &[(w.local_slot, w.player), (1, p2)],
                &w.vehicle_sounds,
            );
            near_p2 += std::mem::take(&mut v.calls_asked)
                .iter()
                .filter(|a| a.unit == ally.index && a.name.as_deref() == Some("t7"))
                .count();
        }
        assert!(near_p2 > 5, "{near_p2}");
        // A BF1 map: a class with VOSound lines (a port hero) leaves its
        // take to the unit voice; a class without asks its own
        // AcquiredTargetSound.
        v.bf2_map = false;
        w.sim.units[ally.index as usize].soldier.pos.x = 10.0;
        w.sim.units[enemy.index as usize].ai.target = Some(ally.into());
        let (mut voiced, mut bf1) = (0, 0);
        for _ in 0..20 {
            w.sim.events = [ally, enemy]
                .map(|unit| Event::Call {
                    unit,
                    call: Call::Acquired,
                })
                .to_vec();
            v.calls(
                &w.sim,
                w.rosters(),
                &[(w.local_slot, w.player)],
                &w.vehicle_sounds,
            );
            for a in std::mem::take(&mut v.calls_asked) {
                match (a.unit == ally.index, a.call, a.name.as_deref()) {
                    (true, Call::Vo(crate::vo::ACQUIRED_TARGET), Some("t7")) => voiced += 1,
                    (false, Call::Acquired, Some("bf1_acquired")) if a.unit == enemy.index => {
                        bf1 += 1
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        assert!(voiced > 5, "{voiced}");
        assert_eq!(bf1, 20);
    }

    /// Voice is presentation: a battle stepped with the commander, its unit
    /// voice and every local player's hooks ends on the same sim as one
    /// stepped without (LAN lockstep and the replay pins hold).
    #[test]
    fn the_voice_never_moves_the_sim() {
        use core::unit::{Controller, UnitSpec};
        let run = |voiced: bool| {
            let mut w = crate::walk::WalkSim::new(3, glam::Vec3::ZERO, None);
            for (team, x) in [(0, 8.0), (0, -8.0), (1, 25.0), (1, -25.0), (1, 40.0)] {
                let spec = UnitSpec {
                    controller: Controller::Ai,
                    ..UnitSpec::trooper(team, glam::Vec3::new(x, 0.0, -20.0))
                };
                w.sim.spawn(&spec).expect("spawn");
            }
            if voiced {
                let mut v = Commander::new(
                    BattleLines::default(),
                    ["rep", "cis"],
                    0,
                    Vec::new(),
                    Vec::new(),
                );
                v.vo = Some(crate::vo::Vo::new(5));
                v.bf2_map = true;
                w.voice = Some(v);
            }
            let mut hashes = Vec::new();
            for t in 0..1200 {
                w.step_tick(&[core::sim::PadState::default()]);
                if t % 300 == 299 {
                    hashes.push(w.sim.hash());
                }
            }
            hashes
        };
        assert_eq!(run(false), run(true));
    }

    #[test]
    fn a_script_that_mutes_the_posts_hears_no_post_line() {
        let mut lines = PostLines::default();
        let imp = core::announcer::faction_index("imp").unwrap();
        lines.set(
            imp,
            imp,
            PostEvent::Capture,
            "imp_off_com_report_captured_commandpost",
        );
        let mut c = Commander::new(
            BattleLines::default(),
            ["imp", "all"],
            0,
            vec![lines],
            vec![None],
        );
        let dt = 1.0 / 30.0;
        c.enable_post_vo(false);
        let said = c.observe(dt, &[Some(0)], [0.0; 2], [150; 2], true, false);
        assert!(said.is_empty(), "{said:?}");
        c.enable_post_vo(true);
        c.observe(dt, &[None], [0.0; 2], [150; 2], true, false);
        let said = c.observe(dt, &[Some(0)], [0.0; 2], [150; 2], true, false);
        let names: Vec<&str> = said.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["imp_off_com_report_captured_commandpost"]);
    }

    #[test]
    fn the_other_side_hears_its_own_commander() {
        let lines = battle_lines(
            &voice("cis", "rep"),
            ["cis", "rep"],
            ["rep", "cis"],
            [150; 2],
        );
        let mut c = Commander::new(lines, ["rep", "cis"], 0, Vec::new(), Vec::new());
        let third = 1.0 / 3.0;
        let dt = 1.0 / 30.0;
        let mut said = Vec::new();
        said.extend(c.observe(dt, &[], [third, 0.0], [150; 2], true, false));
        said.extend(c.observe(dt, &[], [0.0, 0.0], [150; 2], true, false));
        said.extend(c.observe(dt, &[], [0.0, third], [150; 2], true, false));
        said.extend(c.observe(dt, &[], [0.0, third], [150, 15], true, false));
        let names: Vec<&str> = said.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "rep_off_com_report_us_overwhelmed",
                "rep_off_com_report_enemy_losing",
                "rep_off_victory_im"
            ]
        );
    }

    fn baked() -> std::path::PathBuf {
        crate::assets::baked_root()
    }

    fn real_mission(file: &str) -> Option<MissionDef> {
        let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"))
            .join(file);
        if !path.exists() {
            eprintln!("SKIP: no {}", path.display());
            return None;
        }
        Some(MissionDef::load(&path).unwrap())
    }

    /// `name` plays a take of `map`'s real baked bank.
    fn resolves(map: &str, name: &str) -> bool {
        crate::sounds::SoundLib::load(&baked().join(map))
            .and_then(|mut sl| sl.voice_take(name))
            .is_some()
    }

    /// Finding 18: Space Assault's win and lose lines are asked when a team
    /// reaches the score limit (`SpaceScoreReached`), 4 s before the round
    /// ends, not on the round-end event.
    #[test]
    fn space_assault_says_win_and_lose_at_the_score_limit() {
        let Some(m) = real_mission("bf2_spa8_ass.ron") else {
            return;
        };
        let round = crate::space_assault::SpaceRound::new(m.space_assault.as_ref().unwrap());
        let (win, lose) = (round.win_vo[0].clone(), round.lose_vo[0].clone());
        assert_eq!(
            (win.as_str(), lose.as_str()),
            ("IOSMP_obj_24", "IOSMP_obj_25")
        );
        let mut sim = Sim::empty(1);
        let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c.space_round = Some(std::sync::Arc::new(round));
        sim.events.push(core::sim::Event::TeamDefeated { team: 1 });
        c.space_calls(&sim);
        assert!(c.queue.pending().is_empty(), "the round's end says nothing");
        sim.events = vec![core::sim::Event::SpaceScoreReached { team: 0 }];
        c.space_calls(&sim);
        assert!(c.queue.waiting(&win));
        let mut c2 = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
        c2.space_round = c.space_round.clone();
        sim.events = vec![core::sim::Event::SpaceScoreReached { team: 1 }];
        c2.space_calls(&sim);
        assert!(c2.queue.waiting(&lose));
        if baked().join("bf2_spa8").exists() {
            assert!(resolves("bf2_spa8", &win) && resolves("bf2_spa8", &lose));
        }
    }

    /// Finding 26 (T7): on a BF1 GCW map, the first frame of a team's
    /// no-post countdown repeats the low-reinforcement line about it, with no
    /// latch, and only for Lua team 1 (port team 0).
    #[test]
    fn bf1_no_post_countdown_repeats_the_low_line_for_lua_team_one() {
        let Some(m) = real_mission("bf1_nab1_con.ron") else {
            return;
        };
        let factions = [0, 1].map(|t| m.teams[t].faction.as_str());
        assert_eq!(factions, ["imp", "all"]);
        let lines = |listener| {
            let l = battle_lines(&m.voice, factions, factions, m.tickets());
            let mut c = Commander::new(l, factions, listener, vec![], vec![]);
            c.no_post_line = true;
            c.announcer.player_spawned();
            c
        };
        for (listener, want) in [(0, "imp_off_defeat_im"), (1, "all_off_victory_im")] {
            let mut c = lines(listener);
            // Team 1 holds every post: team 0's countdown starts.
            let said = c.no_posts(Some(1)).map(|l| l.name);
            assert_eq!(said.as_deref(), Some(want));
            assert_eq!(c.no_posts(Some(1)), None, "first frame only");
            c.no_posts(None);
            assert!(c.no_posts(Some(1)).is_some(), "no latch: again next time");
            c.no_posts(None);
            assert_eq!(c.no_posts(Some(0)), None, "team 1's countdown: silent");
            if baked().join("bf1_nab1").exists() {
                assert!(resolves("bf1_nab1", want), "{want}");
            }
        }
        // BF2 has no such call.
        let mut c = lines(0);
        c.no_post_line = false;
        assert_eq!(c.no_posts(Some(1)), None);
        assert!(no_post_line_applies("bf1", factions, factions));
        assert!(!no_post_line_applies("bf2", factions, factions));
        // Clone Wars armies on this Galactic Civil War mission (a cross-era
        // battle): the original has no such battle, and none of its Clone
        // Wars scripts sets a T5 line, so T7 stays off.
        assert!(!no_post_line_applies("bf1", factions, ["rep", "cis"]));
        // The map's own Clone Wars mission sets no T5 line: nothing to say.
        if let Some(cw) = real_mission("bf1_nab1_con_cw.ron") {
            let f = [0, 1].map(|t| cw.teams[t].faction.as_str());
            for listener in 0..2 {
                let l = battle_lines(&cw.voice, f, f, cw.tickets());
                let mut c = Commander::new(l, f, listener, vec![], vec![]);
                c.no_post_line = no_post_line_applies("bf1", f, f);
                c.announcer.player_spawned();
                assert_eq!(c.no_posts(Some(1)), None);
                c.no_posts(None);
                assert_eq!(c.no_posts(Some(0)), None);
            }
        }
    }

    /// Finding 18, review: the win and lose lines start on the frame of the
    /// score limit even while a ship's loudspeaker take plays, so the take
    /// never holds them back past the round's end (4 s later). They are on
    /// the map's objective stream, a slot of its own; the loudspeakers are on
    /// the armies' slow unit streams (re-ambience-music.md, sound trigger
    /// regions) or, as baked today, one-shots outside every slot.
    #[test]
    fn space_win_line_does_not_wait_behind_a_loudspeaker_take() {
        use crate::classdb::fnv1a_lowercase as h;
        const DT: f32 = 1.0 / 30.0;
        let mut checked = 0;
        for map in [
            "bf2_spa1", "bf2_spa3", "bf2_spa6", "bf2_spa7", "bf2_spa8", "bf2_spa9",
        ] {
            let Some(m) = real_mission(&format!("{map}_ass.ron")) else {
                continue;
            };
            let Some(mut lib) = crate::sounds::SoundLib::load(&baked().join(map)) else {
                eprintln!("SKIP: {map} sounds are not baked");
                continue;
            };
            let def = m.space_assault.as_ref().unwrap();
            let round = crate::space_assault::SpaceRound::new(def);
            // Every stream a loudspeaker take can hold: the baked trigger
            // sounds' own, and the slow unit streams the records name.
            let mut streams: Vec<u32> = lib
                .trigger_sounds()
                .iter()
                .filter_map(|s| lib.stream_id(&format!("#{s:08x}")))
                .collect();
            streams.extend([h("imp_unit_vo_slow"), h("all_unit_vo_slow")]);
            streams.sort_unstable();
            streams.dedup();
            for (team, want) in [
                (0u8, round.win_vo[0].clone()),
                (1, round.lose_vo[0].clone()),
            ] {
                assert!(
                    lib.stream_id(&want).is_some(),
                    "{map}: {want} is a stream line"
                );
                for &stream in &streams {
                    let mut c =
                        Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
                    c.use_battle_slots("bf2");
                    c.space_round = Some(std::sync::Arc::new(
                        crate::space_assault::SpaceRound::new(def),
                    ));
                    let _ = c.gate_calls(&mut lib, glam::Vec3::ZERO);
                    // A loudspeaker take starts on that stream and runs 10 s.
                    c.queue_for_stream(Some(stream))
                        .ask(Line::commander("#loudspeaker"));
                    c.step_slots(DT, |_| Some(10.0));
                    assert!(c.voice_playing());
                    let mut sim = Sim::empty(1);
                    sim.events = vec![core::sim::Event::SpaceScoreReached { team }];
                    c.space_calls(&sim);
                    let _ = c.gate_calls(&mut lib, glam::Vec3::ZERO);
                    c.step_slots(DT, |_| Some(3.0));
                    assert!(
                        c.started.iter().any(|(_, l)| l.name == want),
                        "{map}: {want} waits behind a take on stream {stream:08x}"
                    );
                    checked += 1;
                }
            }
        }
        eprintln!("{checked} map/line/loudspeaker cases");
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;
    use crate::classdb::fnv1a_lowercase as h;
    use glam::Vec3;

    fn bank(map: &str) -> Option<crate::sounds::SoundLib> {
        let dir = crate::assets::baked_root().join(map);
        if !dir.join("sounds/sounds.ron").is_file() {
            eprintln!("SKIP: {map} sounds are not baked");
            return None;
        }
        crate::sounds::SoundLib::load(&dir)
    }

    fn commander() -> Commander {
        Commander::new(
            BattleLines::default(),
            ["rep", "cis"],
            0,
            Vec::new(),
            Vec::new(),
        )
    }

    /// Finding 5 (re-announcer.md 1.7): on BF2 Kashyyyk the Republic's
    /// commander line is on `rep_unit_vo_slow` and a droid's chatter on
    /// `cis_unit_vo_slow`, two streams of the battle's one slow slot. A
    /// droid line asked while the commander speaks waits for him and starts
    /// once his take and the slot's gap are over; nothing else sounds
    /// meanwhile.
    #[test]
    fn chatter_asked_during_a_commander_line_waits_for_it() {
        let Some(mut lib) = bank("bf2_kas2") else {
            return;
        };
        let said = "rep_off_com_report_captured_commandpost";
        let chatter = "cis1_inf_chatter_AcquiredTarget";
        assert_eq!(lib.stream_id(said), Some(h("rep_unit_vo_slow")));
        assert_eq!(lib.stream_id(chatter), Some(h("cis_unit_vo_slow")));
        let mut c = commander();
        c.use_battle_slots("bf2");
        let ears = Vec3::ZERO;
        let _ = c.gate_calls(&mut lib, ears);
        c.say(Line::commander(said));
        let _ = c.gate_calls(&mut lib, ears);
        const DT: f32 = 1.0 / 30.0;
        let mut secs = None;
        c.step_slots(DT, |l| {
            secs = lib.line_secs(l);
            secs
        });
        let secs = secs.expect("the commander line has a take");
        assert_eq!(c.started.len(), 1);
        assert_eq!(c.started[0], (h("global_vo_slow"), Line::commander(said)));
        // The droid's call, through the bank's gates, while he speaks.
        // The slot's clock does not run here: only the bank's (its interval).
        let mut asked = false;
        for _ in 0..6000 {
            c.calls_asked.push(CallAsk {
                unit: 7,
                call: core::sim::Call::Acquired,
                name: Some(chatter.into()),
                pos: Vec3::new(0.0, 0.0, 10.0),
                own: false,
            });
            if c.gate_calls(&mut lib, ears).iter().any(|(_, r)| r.is_ok()) {
                asked = true;
                break;
            }
            lib.tick(DT, ears, &mut Vec::new());
        }
        assert!(asked, "the droid's line passed its gates");
        assert!(c.shots.is_empty(), "a stream line is a slot's");
        let mut t = DT;
        let mut started_at = None;
        while t < secs + 5.0 {
            c.step_slots(DT, |l| lib.line_secs(l));
            t += DT;
            if let Some((slot, l)) = c.started.first() {
                assert_eq!(l.name, chatter);
                assert_eq!(*slot, h("global_vo_slow"), "the same slot");
                started_at = Some(t);
                break;
            }
        }
        let at = started_at.expect("the droid's line starts");
        let free = secs + core::announcer::VOICE_GAP_SECS;
        assert!(
            at >= free - 1e-3 && at <= free + 2.0 * DT,
            "{at} s, the commander's slot is free at {free} s"
        );
    }

    /// BF1 Naboo: the commander and the unit chatter share `cw_vo`'s slot;
    /// the squad talk (`*_tac_vo`) has a slot of its own.
    #[test]
    fn bf1_commander_and_chatter_share_a_slot_and_squad_talk_has_its_own() {
        let Some(lib) = bank("bf1_nab1") else {
            return;
        };
        let mut c = commander();
        c.use_battle_slots("bf1");
        let slot = |c: &mut Commander, name: &str| {
            let stream = lib.stream_id(name);
            assert!(stream.is_some(), "{name} is a stream line");
            let q: *const VoiceQueue = c.queue_for_stream(stream);
            if std::ptr::eq(q, &c.queue) {
                "main"
            } else {
                "side"
            }
        };
        assert_eq!(slot(&mut c, "rep_off_com_report_us_overwhelmed"), "main");
        assert_eq!(slot(&mut c, "cis_inf_com_chatter_acquired"), "main");
        assert_eq!(slot(&mut c, "rep_inf_com_chatter_tac_follow"), "side");
    }
}

/// Issue #202: a destroyable post's Info and Lost lines.
#[cfg(test)]
mod destroyable_info_tests {
    use super::*;

    const SEC: u64 = core::TICK_HZ as u64;

    /// Two destroyable posts of the Alliance (team 1) that name the same lines, as the
    /// techno unions do, and a capture post; the listener on `listener`'s team.
    fn commander(listener: usize) -> Commander {
        let all = faction_index("all").unwrap();
        let imp = faction_index("imp").unwrap();
        let mut gen = PostLines::default();
        gen.set(all, all, PostEvent::Info, "all_alldefend_shieldgenerator");
        gen.set(imp, all, PostEvent::Info, "imp_impdestroy_shieldgenerator");
        gen.set(all, all, PostEvent::Lost, "all_alllost_shieldgenerator");
        gen.set(
            imp,
            all,
            PostEvent::Lost,
            "imp_impdestroyed_shieldgenerator",
        );
        let posts = vec![PostLines::default(), gen.clone(), gen];
        let mut c = Commander::new(
            BattleLines::default(),
            ["imp", "all"],
            listener,
            posts,
            vec![Some(0), Some(1), Some(1)],
        );
        c.set_destroyable(1, false);
        c.set_destroyable(2, false);
        c.announcer.player_spawned();
        c
    }

    fn names(l: &[Line]) -> Vec<&str> {
        l.iter().map(|l| l.name.as_str()).collect()
    }

    const OWNERS: [Option<u8>; 3] = [Some(0), Some(1), Some(1)];

    #[test]
    fn destroyable_info_is_asked_for_the_owner_while_the_post_stands() {
        let mut def = commander(1);
        let mut att = commander(0);
        let up = [false; 3];
        assert_eq!(
            names(&def.observe_posts(&up, &OWNERS, 1)),
            ["all_alldefend_shieldgenerator"]
        );
        assert_eq!(
            names(&att.observe_posts(&up, &OWNERS, 1)),
            ["imp_impdestroy_shieldgenerator"]
        );
    }

    #[test]
    fn destroyable_info_is_gated_to_one_line_every_90_s_per_shared_name() {
        let mut c = commander(1);
        let up = [false; 3];
        let mut asked = Vec::new();
        for t in 1..=200 * SEC {
            for l in c.observe_posts(&up, &OWNERS, t) {
                asked.push((t, l.name));
            }
            // The line plays at once.
            c.queue.step(core::TICK_DT, |_| Some(3.0));
        }
        let ticks: Vec<u64> = asked.iter().map(|(t, _)| *t).collect();
        assert_eq!(ticks, [1, 1 + 90 * SEC, 1 + 180 * SEC], "{asked:?}");
    }

    #[test]
    fn destroyable_info_reads_the_lines_own_interval() {
        let mut c = commander(1);
        c.info_locks
            .push(("all_alldefend_shieldgenerator".into(), 30.0));
        let up = [false; 3];
        let mut n = 0;
        for t in 1..=61 * SEC {
            n += c.observe_posts(&up, &OWNERS, t).len();
            c.queue.step(core::TICK_DT, |_| Some(1.0));
        }
        assert_eq!(n, 3);
    }

    #[test]
    fn destroyable_info_stops_on_the_kill_lost_is_asked_and_info_resumes_after_a_rebuild() {
        let mut c = commander(0);
        let up = [false; 3];
        assert_eq!(c.observe_posts(&up, &OWNERS, 1).len(), 1);
        c.queue.step(core::TICK_DT, |_| Some(1.0));
        // Both posts fall on one tick: one Lost line (the same name).
        let down = [false, true, true];
        assert_eq!(
            names(&c.observe_posts(&down, &OWNERS, 2)),
            ["imp_impdestroyed_shieldgenerator"]
        );
        c.queue.step(core::TICK_DT, |_| Some(1.0));
        for t in 3..=200 * SEC {
            assert!(
                c.observe_posts(&down, &OWNERS, t).is_empty(),
                "silent while down"
            );
            c.queue.step(core::TICK_DT, |_| Some(1.0));
        }
        // Rebuilt: Info again (its 90 s are long over).
        let t = 200 * SEC + 1;
        assert_eq!(
            names(&c.observe_posts(&[false, true, false], &OWNERS, t)),
            ["imp_impdestroy_shieldgenerator"]
        );
    }

    #[test]
    fn a_capture_post_and_a_muted_script_say_nothing() {
        let mut c = commander(1);
        c.enable_post_vo(false);
        assert!(c.observe_posts(&[false; 3], &OWNERS, 1).is_empty());
        let mut plain = Commander::new(
            BattleLines::default(),
            ["imp", "all"],
            1,
            vec![PostLines::default()],
            vec![Some(1)],
        );
        plain.announcer.player_spawned();
        assert!(plain.observe_posts(&[true], &[Some(1)], 1).is_empty());
    }
}
