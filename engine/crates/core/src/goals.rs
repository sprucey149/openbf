//! The mission script's AI goals: BF2's `AddAIGoal` / `DeleteAIGoal` /
//! `ClearAIGoals` and the goal manager they fill
//! (`analysis/re-conquest-goal.md` §1).
//!
//! A mission can add weighted goals, remove one goal, or clear a team's
//! goals. Unassigned bots join the least filled goal relative to its
//! weight, with registration order breaking ties. Bots reconsider their
//! assignments after respawning. A bot whose goal was removed waits for
//! another assignment. See `FUN_002e79a8`, `FUN_00191ce8`, `FUN_002e7c58`,
//! `FUN_002e7cf8`, `FUN_002e7580`, and `FUN_002e7708`.
//!
//! Deathmatch bots roam. CTF offense bots recover a flag, escort its
//! carrier, or chase it down. Defenders stay near their target and look
//! for a free hint or cover when it stays put. They resume defending
//! after a fight and move with a target that leaves the area. See
//! `FUN_002e9458`, `FUN_002e8be8`, and `FUN_002d2f98`
//! (`SWBFRNT2.ELF-decomp.c` lines 246552-246615).
//!
//! The commander handles Conquest and supplies orders before the mission
//! adds any scripted goals. OURS: Destroy, CTFDefense, and Follow also
//! use the commander. replace: trace the agents for those orders, starting
//! with Destroy in `FUN_002e9948`.
//! trace: goal enablement in the callers of `FUN_002e71f0`.

use crate::sim::Sim;
use crate::unit::{Controller, UnitHandle};
use glam::Vec3;

/// Maximum number of active goal assignments (`FUN_002e79a8`).
pub const SLOTS: usize = 20;
/// `FUN_002e7cf8`: the manager's period, 1.0 s.
pub const TICK: u64 = crate::TICK_HZ as u64;
/// `FUN_002c53c8` state 1: a friendly carrier within this (m, 2500.0
/// squared) is escorted.
pub const ESCORT_NEAR: f32 = 50.0;
/// A soldier normally has four escort slots (`FUN_00249f30`).
/// PROVISIONAL: four slots for every carrier. trace: the campaign player
/// override in `FUN_00360120`.
pub const ESCORT_SLOTS: usize = 4;
/// `FUN_002e0610` kind 3: a follower's place in the carrier's frame, to the
/// side by 0.75 (left for an even slot, right for an odd one), back by
/// slot / 2 + 0.25, each axis moved by 0.2 of a draw in [-1, 1); the draw's
/// seed changes every 8 s (time × 0.125). `FUN_002c5a88` state 4 doubles
/// the place.
pub const ESCORT_SIDE: f32 = 0.75;
pub const ESCORT_ROW: f32 = 0.25;
pub const ESCORT_JITTER: f32 = 0.2;
pub const ESCORT_SCALE: f32 = 2.0;
pub const ESCORT_RESEED: u64 = 8 * TICK;
/// `FUN_002d2f98`: the first hint search once the target has stayed this
/// long (10.0 s) within [`HINT_ANCHOR`] of the anchor.
pub const HINT_WAIT: u64 = 10 * TICK;
/// `FUN_002d2f98`: after a search the clock is set to 8.0 s, so the next
/// search is 2 s on.
pub const HINT_RETRY: u64 = 2 * TICK;
/// `FUN_002ade38`: a hint is taken while the clock is under its last stamp
/// plus 2.0 s (10.0 s for a Mine hint, which no Defend query returns).
pub const HINT_KEEP: u64 = 2 * TICK;
/// `FUN_002d31a8` states 5 and 6: a walk that ends within this (m, 25.0
/// squared) of the hint stands at it (state 3); farther, the helper walks to
/// the target again (state 2).
pub const HINT_NEAR: f32 = 5.0;
/// `FUN_002d31a8` state 3: at its hint the helper steps out (state 6) when
/// `FUN_002a3f08(0, 100)` draws over 0x5a.
pub const SHUFFLE_OVER: u32 = 90;
/// `FUN_002d2168` state 6: the clear test's radius (`FUN_002eea68`, 5.0) for
/// a barrier to step round.
pub const SHUFFLE_BARRIER: f32 = 5.0;
/// `FUN_002d2168` state 6: the random step is ±0.5 × 2 × 15.0 m on X and Z.
pub const SHUFFLE_REACH: f32 = 15.0;
/// `FUN_002d2168` state 6: the type "7" query around the step's point
/// (`FUN_002dfcf8` with 0x14 and at most 10 hints).
pub const SHUFFLE_BOX: f32 = 20.0;
/// `FUN_002d2110`: the agent's think factor in the defend helper's states
/// 3, 5 and 8, and in its others (`FUN_002c70b8`; 0.8 in the combat
/// helper, which is the port's fight).
pub const THINK_STAND: f32 = 2.0;
pub const THINK_WALK: f32 = 1.5;
/// `FUN_002c70b8`: the think factor while the combat helper runs, here its
/// walk to a noise and its look round.
pub const THINK_FIGHT: f32 = 0.8;
/// `FUN_002de708`: a unit that fired since its last pass is heard out to
/// 100.0 m, cut to 30.0 m.
pub const NOISE_SHOT: f32 = 30.0;
/// `FUN_002de708`: an unfired soldier is heard out to 5.0 × its speed,
/// clamped to 0-50.0 m, cut to [`NOISE_SHOT`] and raised to 8.0 m.
pub const NOISE_SPEED: f32 = 5.0;
pub const NOISE_SPEED_MAX: f32 = 50.0;
pub const NOISE_FLOOR: f32 = 8.0;
/// `FUN_002de708`: a listener whose way to the emitter is within 0.87 of
/// straight up or down (`DAT_0073d8a0` = (0, 1, 0), set at decomp 657090)
/// hears it only under 3.5 m (12.25 squared).
pub const NOISE_UP: f32 = 0.87;
pub const NOISE_UP_NEAR: f32 = 3.5;
/// `FUN_002de708`: within 3.0 m (9.0 squared) the pass sends message 5, a
/// sighting; farther, message 6, the noise.
pub const NOISE_SEEN: f32 = 3.0;
/// `FUN_002af788`: a human's noise pass runs every 15 steps; a bot's runs at
/// its think.
pub const NOISE_HUMAN: u64 = 15;
/// `FUN_002cf458` state 4: the walk to a noise gives up after 10.0 s.
pub const NOISE_WALK: u64 = 10 * TICK;
/// `FUN_002cef98`: the first look turns U(30°, 75°) one way or the other.
pub const LOOK_MIN: f32 = 30.0;
pub const LOOK_MAX: f32 = 75.0;
/// `FUN_002cf458` state 3: faced once the level cosine to the look point is
/// over 0.939, held 0.4 s, and two looks are taken (state 100 after).
pub const LOOK_FACED: f32 = 0.939;
pub const LOOK_HOLD: f32 = 0.4;
pub const LOOK_TURNS: u8 = 2;
/// `FUN_002cef98`: the look point is 100.0 m along the turned facing.
pub const LOOK_REACH: f32 = 100.0;
/// `FUN_002d2f98` / `FUN_002d3118`: a target farther than this (m) from the
/// anchor moves the anchor and starts the clock again (625.0 squared).
pub const HINT_ANCHOR: f32 = 25.0;
/// `FUN_002d2f98`: the hint query's half-size (m) per axis around the
/// target (`FUN_002df6c0`'s box, 0x32).
pub const HINT_BOX: f32 = 50.0;
/// `FUN_002dfcf8`: the first query's mask 0x40, hint TYPE "7"
/// (`analysis/re-soldier-ai.md` 3).
pub const HINT_DEFEND: u8 = 7;
/// `FUN_002df9a8`: the second query's mask 4, hint TYPE "2" Cover.
pub const HINT_COVER: u8 = 2;

/// `AddAIGoal`'s name hashes (B2:36558-36690), in the manager's type order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalKind {
    Conquest = 1,
    Destroy = 2,
    Defend = 3,
    Deathmatch = 4,
    CtfOffense = 5,
    CtfDefense = 6,
    Follow = 7,
}

impl GoalKind {
    /// The script's goal name, as `AddAIGoal` hashes it (FNV-1a over
    /// `byte | 0x20`, so case does not matter).
    pub fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "conquest" => Self::Conquest,
            "destroy" => Self::Destroy,
            "defend" => Self::Defend,
            "deathmatch" => Self::Deathmatch,
            "ctfoffense" => Self::CtfOffense,
            "ctfdefense" => Self::CtfDefense,
            "follow" => Self::Follow,
            _ => return None,
        })
    }

    /// `FUN_002e79a8`: Destroy and Defend need a target (type nonzero),
    /// Follow a player or an object one (type 2 or 3).
    fn needs_target(self) -> bool {
        matches!(self, Self::Destroy | Self::Defend | Self::Follow)
    }
}

/// The object `AddAIGoal`'s fourth argument resolved to: a player record
/// (type 2) or an object (type 3, here a post or a placed object's point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GoalTarget {
    Post(u32),
    Unit(UnitHandle),
    Point(Vec3),
    Station(u16),
    /// A CTFOffense goal (`FUN_002e8ab8`): its capture region's centre
    /// (+0x30) and its flag (+0x20, an index into `CtfState::flags`).
    /// PROVISIONAL: with no flag the ctor takes the first entity not on the
    /// goal's team; the port takes none, and the members stand.
    /// trace: `FUN_002e8ab8`'s fallback scan.
    Ctf {
        region: Vec3,
        flag: Option<u16>,
    },
    /// A flag of `CtfState::flags`, where it is now.
    Flag(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    /// The handle the script keeps (the PS2's goal pointer).
    pub id: u32,
    pub kind: GoalKind,
    /// Goal +0x19, a sim team.
    pub team: u8,
    /// Goal +0x14.
    pub weight: f32,
    pub target: Option<GoalTarget>,
}

/// What a member of a goal is told to do. `None` from [`AiGoals::steer`]
/// leaves the bot to the commander.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steer {
    Deathmatch,
    Defend(GoalTarget),
    Destroy(GoalTarget),
    /// A walk to the target (`FUN_002bc378`): the CTF offense agent's
    /// states 2, 3 and 5.
    Go(GoalTarget),
    /// The CTF offense agent's state 4: the walk after a friendly carrier to
    /// `offset` in his frame (`FUN_002bc800`).
    Escort {
        carrier: UnitHandle,
        offset: Vec3,
    },
    /// No order: the bot stays where it is. PROVISIONAL (ours): it fights
    /// what it sees, as the wait agent (state 1) a deleted goal leaves does;
    /// a new life that never had an order has no agent to take the message
    /// (`FUN_002b7e58`). trace: a controller with no agent on a sighting.
    Stand,
}

/// A CTF offense bot picks a job based on who has the flag and whether it
/// can pick it up. Escorts stay near a friendly carrier when a follower
/// slot is available. A bot reconsiders its job when the flag changes
/// hands or it can no longer help. See `FUN_002c53c8` and `FUN_002c5a88`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtfStep {
    /// State 2: the walk to the flag; it ends when the flag is taken or the
    /// walk is done (`FUN_002bc2b8`).
    Fetch = 2,
    /// State 3: the walk to the goal's region while the bot carries.
    Carry = 3,
    /// State 4: the walk after the carrier, while a friend carries.
    Escort = 4,
    /// State 5: after a carrier that is no friend.
    Chase = 5,
    /// State 6: the defend helper (`FUN_002d20a0`) on the flag (order
    /// target type 3), until a friend carries it.
    Guard = 6,
    /// State 7: the defend helper on the flag's home region (+0x458,
    /// `HomeRegion`) or, with none, on the flag (type 1, a point), while
    /// another carries it.
    Cover = 7,
    /// OURS (card GCTF): a ground 1-flag member past the fetch or chase
    /// slots ([`ONE_FLAG_FETCH_SLOTS`] / [`ONE_FLAG_CHASE_SLOTS`]) holds a
    /// point on the way from the flag's home to the region he carries to
    /// ([`ONE_FLAG_HOLD_OUT`], kept in the member's `offset`), walking on
    /// past enemies to it ([`ONE_FLAG_HOLD_WALK`]).
    Hold = 9,
}

/// A CTFOffense member's agent: its goal, its life, its state and, while it
/// escorts, the carrier and its place behind him (`offset`, in his frame).
/// A ground 1-flag Hold member's `offset` is the point he holds (world).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CtfMember {
    pub goal: u32,
    pub life: u32,
    pub step: CtfStep,
    pub carrier: Option<UnitHandle>,
    pub offset: Vec3,
}

/// The defend helper's state (`FUN_002d2168`, `FUN_002d31a8`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldState {
    /// State 2, walking to the target, and state 3 at it with no hint: both
    /// search.
    Walk,
    /// State 5, walking to the hint.
    ToHint,
    /// State 3 with a hint.
    AtHint,
    /// State 6, the step out to another hint.
    Shuffle,
    /// The combat helper runs (`FUN_002c7308`); the defend helper waits and
    /// walks again when it is done (`FUN_002c7218`).
    Fight,
    /// The combat helper's state 4 after a noise (message 6, order type 3):
    /// the walk to where the noise was.
    Noise,
    /// The combat helper's state 3 after that walk: it stops and looks one
    /// way, then the other.
    Look,
}

/// Tracks where a defender last settled and which hint it has reserved
/// (`FUN_002d1fa8`).
///
/// PROVISIONAL. Defenders use ordinary combat cover. replace: trace the
/// defender's sniper stance, nearby head turns, and cover peeks in
/// `FUN_002d7c30`, `FUN_002d3aa8`, and `FUN_002d0608`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DefendHold {
    /// The goal and the life this helper belongs to.
    pub goal: u32,
    pub life: u32,
    pub state: HoldState,
    pub anchor: Vec3,
    /// Ticks the target has stayed by the anchor ([`HINT_WAIT`] to search);
    /// `u64::MAX` after a state 2 entry.
    pub clock: u64,
    /// Index into `NavGraph::hints`.
    pub hint: Option<u32>,
    /// The tick `hint` was last stamped.
    pub stamp: u64,
    /// A step's point (state 6) until it is reached, then its end.
    pub via: Option<Vec3>,
    pub end: Vec3,
    /// The ticks of the helper's last and next update.
    pub last: u64,
    pub next: u64,
    /// [`HoldState::Noise`]: the walk's end (+0x150) and its start (+0x14c);
    /// [`HoldState::Look`]: where the bot stopped.
    pub noise: Vec3,
    pub since: u64,
    /// [`HoldState::Look`]: the look point, its turn (rad), the looks taken
    /// (+0x16c) and the tick the hold on it ends.
    pub gaze: Vec3,
    pub turn: f32,
    pub turns: u8,
    pub until: Option<u64>,
}

/// The goal manager `DAT_005fe7a8`. SIM STATE: hashed once a goal is made.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiGoals {
    pub slots: [Option<Goal>; SLOTS],
    /// Per unit slot, the goal it is in and the life it joined in.
    pub member: Vec<Option<(u32, u32)>>,
    /// Per unit slot, a Defend member's hint search.
    pub hold: Vec<Option<DefendHold>>,
    /// Per unit slot, a CTFOffense member's agent.
    pub ctf: Vec<Option<CtfMember>>,
    pub next_tick: u64,
    pub next_id: u32,
}

impl AiGoals {
    /// No goal has ever been made: the manager has nothing to do.
    pub fn idle(&self) -> bool {
        self.next_id == 0
    }

    /// `FUN_002e79a8`: the new goal's handle, or `None` (the script's 0).
    pub fn add(
        &mut self,
        team: u8,
        kind: GoalKind,
        weight: f32,
        target: Option<GoalTarget>,
    ) -> Option<u32> {
        if weight <= 0.0 || (kind.needs_target() && target.is_none()) {
            return None;
        }
        let slot = self.slots.iter_mut().find(|s| s.is_none())?;
        self.next_id += 1;
        let id = self.next_id;
        *slot = Some(Goal {
            id,
            kind,
            team,
            weight,
            target,
        });
        Some(id)
    }

    /// `FUN_00191ce8`: the members leave, the slot frees.
    pub fn delete(&mut self, id: u32) {
        if let Some(s) = self
            .slots
            .iter_mut()
            .find(|s| s.is_some_and(|g| g.id == id))
        {
            *s = None;
            self.leave_all(id);
        }
    }

    /// `FUN_002e7c58`: every goal of `team`.
    pub fn clear(&mut self, team: u8) {
        for s in &mut self.slots {
            if let Some(g) = s.filter(|g| g.team == team) {
                *s = None;
                for m in &mut self.member {
                    if m.is_some_and(|(id, _)| id == g.id) {
                        *m = None;
                    }
                }
            }
        }
    }

    fn leave_all(&mut self, id: u32) {
        for m in &mut self.member {
            if m.is_some_and(|(g, _)| g == id) {
                *m = None;
            }
        }
    }

    fn goal(&self, id: u32) -> Option<&Goal> {
        self.slots.iter().flatten().find(|g| g.id == id)
    }

    fn members(&self, id: u32) -> usize {
        self.member
            .iter()
            .filter(|m| m.is_some_and(|(g, _)| g == id))
            .count()
    }

    /// The goal unit slot `i` is in during life `gen`, if any.
    pub fn of(&self, i: usize, gen: u32) -> Option<&Goal> {
        let (id, life) = (*self.member.get(i)?)?;
        if life != gen {
            return None;
        }
        self.goal(id)
    }

    /// What unit `h`'s goal tells it to do.
    pub fn steer(&self, h: UnitHandle) -> Option<Steer> {
        let Some(g) = self.of(h.index as usize, h.gen) else {
            return (!self.idle()).then_some(Steer::Stand);
        };
        match g.kind {
            GoalKind::Deathmatch => Some(Steer::Deathmatch),
            GoalKind::Destroy => g.target.map(Steer::Destroy),
            GoalKind::Defend => g.target.map(Steer::Defend),
            GoalKind::CtfOffense | GoalKind::CtfDefense => Some(self.ctf_steer(h, g)),
            _ => None,
        }
    }

    /// Unit `h`'s CTF agent, while it is a member of a CTFOffense or CtfDefense
    /// goal.
    pub fn ctf_of(&self, h: UnitHandle) -> Option<CtfMember> {
        let g = self.of(h.index as usize, h.gen)?;
        let m = (*self.ctf.get(h.index as usize)?)?;
        (matches!(g.kind, GoalKind::CtfOffense | GoalKind::CtfDefense)
            && m.goal == g.id
            && m.life == h.gen)
            .then_some(m)
    }

    fn ctf_steer(&self, h: UnitHandle, g: &Goal) -> Steer {
        let Some(m) = self.ctf_of(h) else {
            return Steer::Stand;
        };
        let (region, flag) = match g.target {
            Some(GoalTarget::Ctf {
                region,
                flag: Some(f),
            }) => (region, f),
            Some(GoalTarget::Flag(f)) => (Vec3::ZERO, f),
            _ => return Steer::Stand,
        };
        match (m.step, m.carrier) {
            (CtfStep::Fetch, _) => Steer::Go(GoalTarget::Flag(flag)),
            (CtfStep::Carry, _) => Steer::Go(GoalTarget::Point(region)),
            (CtfStep::Escort, Some(c)) => Steer::Escort {
                carrier: c,
                offset: m.offset,
            },
            (CtfStep::Chase, Some(c)) => Steer::Go(GoalTarget::Unit(c)),
            (CtfStep::Guard | CtfStep::Cover, _) => Steer::Defend(GoalTarget::Flag(flag)),
            (CtfStep::Hold, _) if m.offset != Vec3::ZERO => {
                Steer::Defend(GoalTarget::Point(m.offset))
            }
            (CtfStep::Hold, _) => Steer::Defend(GoalTarget::Point(region)),
            (CtfStep::Escort | CtfStep::Chase, None) => Steer::Stand,
        }
    }

    /// Unit `h`'s defend helper, while it is a member of a Defend goal or a
    /// CTF member guards or covers its flag.
    pub fn hold_of(&self, h: UnitHandle) -> Option<DefendHold> {
        let g = self.of(h.index as usize, h.gen)?;
        let hold = (*self.hold.get(h.index as usize)?)?;
        let defends = match g.kind {
            GoalKind::Defend => true,
            GoalKind::CtfOffense | GoalKind::CtfDefense => self
                .ctf_of(h)
                .is_some_and(|m| matches!(m.step, CtfStep::Guard | CtfStep::Cover | CtfStep::Hold)),
            _ => false,
        };
        (defends && hold.goal == g.id && hold.life == h.gen).then_some(hold)
    }

    /// The hint unit `h` holds for its Defend goal, if it has found one.
    pub fn hint_of(&self, h: UnitHandle) -> Option<u32> {
        self.hold_of(h)?.hint
    }

    /// [`Self::pick_from`] over all the team's goals.
    #[cfg(test)]
    fn pick(&self, team: u8) -> Option<u32> {
        self.pick_from(team, &[])
    }

    /// `FUN_002e7580`: the goal of `team` with the fewest members for its
    /// share of the weight, over the team's goals other than `skip` (card
    /// GCTF: [`down_object_goals`]; empty outside ground CTF).
    fn pick_from(&self, team: u8, skip: &[u32]) -> Option<u32> {
        let goals = || {
            self.slots
                .iter()
                .flatten()
                .filter(|g| g.team == team && !skip.contains(&g.id))
        };
        let sum: f32 = goals().map(|g| g.weight).sum();
        if sum == 0.0 {
            return None;
        }
        let mut best = (1e11_f32, None);
        for g in goals() {
            let score = self.members(g.id) as f32 / (g.weight / sum);
            if score < best.0 {
                best = (score, Some(g.id));
            }
        }
        best.1
    }

    pub fn hash_into(&self, eat: &mut impl FnMut(&[u8])) {
        eat(b"GOAL");
        eat(&self.next_tick.to_le_bytes());
        eat(&self.next_id.to_le_bytes());
        for s in &self.slots {
            match s {
                Some(g) => {
                    eat(&[1, g.kind as u8, g.team]);
                    eat(&g.id.to_le_bytes());
                    eat(&g.weight.to_bits().to_le_bytes());
                    match g.target {
                        None => eat(&[0]),
                        Some(GoalTarget::Post(c)) => {
                            eat(&[1]);
                            eat(&c.to_le_bytes());
                        }
                        Some(GoalTarget::Unit(h)) => {
                            eat(&[2]);
                            eat(&h.index.to_le_bytes());
                            eat(&h.gen.to_le_bytes());
                        }
                        Some(GoalTarget::Point(p)) => {
                            eat(&[3]);
                            for c in p.to_array() {
                                eat(&c.to_bits().to_le_bytes());
                            }
                        }
                        Some(GoalTarget::Station(s)) => {
                            eat(&[4]);
                            eat(&s.to_le_bytes());
                        }
                        Some(GoalTarget::Ctf { region, flag }) => {
                            eat(&[5]);
                            for c in region.to_array() {
                                eat(&c.to_bits().to_le_bytes());
                            }
                            eat(&flag.unwrap_or(u16::MAX).to_le_bytes());
                        }
                        Some(GoalTarget::Flag(f)) => {
                            eat(&[6]);
                            eat(&f.to_le_bytes());
                        }
                    }
                }
                None => eat(&[0]),
            }
        }
        eat(&(self.member.len() as u32).to_le_bytes());
        for m in &self.member {
            match m {
                Some((g, life)) => {
                    eat(&[1]);
                    eat(&g.to_le_bytes());
                    eat(&life.to_le_bytes());
                }
                None => eat(&[0]),
            }
        }
        eat(&(self.hold.len() as u32).to_le_bytes());
        for h in &self.hold {
            match h {
                Some(h) => {
                    eat(&[1, h.state as u8]);
                    eat(&h.goal.to_le_bytes());
                    eat(&h.life.to_le_bytes());
                    for c in h.anchor.to_array() {
                        eat(&c.to_bits().to_le_bytes());
                    }
                    eat(&h.clock.to_le_bytes());
                    eat(&h.hint.unwrap_or(u32::MAX).to_le_bytes());
                    eat(&h.stamp.to_le_bytes());
                    for c in h.via.unwrap_or(Vec3::NAN).to_array() {
                        eat(&c.to_bits().to_le_bytes());
                    }
                    for c in h.end.to_array() {
                        eat(&c.to_bits().to_le_bytes());
                    }
                    eat(&h.last.to_le_bytes());
                    eat(&h.next.to_le_bytes());
                    for c in h.noise.to_array().into_iter().chain(h.gaze.to_array()) {
                        eat(&c.to_bits().to_le_bytes());
                    }
                    eat(&h.since.to_le_bytes());
                    eat(&h.turn.to_bits().to_le_bytes());
                    eat(&[h.turns]);
                    eat(&h.until.unwrap_or(u64::MAX).to_le_bytes());
                }
                None => eat(&[0]),
            }
        }
        if self.ctf.iter().any(Option::is_some) {
            eat(b"CTFO");
            eat(&(self.ctf.len() as u32).to_le_bytes());
            for m in &self.ctf {
                match m {
                    Some(m) => {
                        eat(&[1, m.step as u8]);
                        eat(&m.goal.to_le_bytes());
                        eat(&m.life.to_le_bytes());
                        let (ci, cg) = m.carrier.map_or((u32::MAX, u32::MAX), |c| (c.index, c.gen));
                        eat(&ci.to_le_bytes());
                        eat(&cg.to_le_bytes());
                        for c in m.offset.to_array() {
                            eat(&c.to_bits().to_le_bytes());
                        }
                    }
                    None => eat(&[0]),
                }
            }
        }
    }
}

/// The manager's step, before the commander plans: a new life is re-filed
/// at once, and on the 1 s tick every AI record in no goal of its team is.
pub fn step(sim: &mut Sim) {
    if sim.ai_goals.idle() {
        return;
    }
    let n = sim.units.len();
    let tick = sim.tick >= sim.ai_goals.next_tick;
    if tick {
        sim.ai_goals.next_tick = sim.tick + TICK;
    }
    let down = down_object_goals(sim);
    let goals = &mut sim.ai_goals;
    goals.member.resize(n, None);
    for (i, u) in sim.units.iter().enumerate() {
        if u.controller != Controller::Ai {
            goals.member[i] = None;
            continue;
        }
        let filed = goals.member[i].and_then(|(id, life)| {
            let g = goals.goal(id)?;
            (g.team == u.team && !down.contains(&id)).then_some(life)
        });
        let refile = match filed {
            Some(life) => life != u.gen,
            None => tick,
        };
        if refile {
            goals.member[i] = None;
            goals.member[i] = goals.pick_from(u.team, &down).map(|id| (id, u.gen));
        }
    }
    ctf_agents(sim);
    defend_hints(sim);
}

/// OURS (card GCTF): in a ground CTF round, the script's Destroy and Defend
/// goals whose station is down. Their members are re-filed on the 1 s tick
/// into the team's other goals, and none is filed into them until the
/// station stands again (an engineer's rebuild). Without it, each member of
/// such a goal hunted the nearest enemy for the rest of the round
/// (`ai::route::retarget`, no target): on BF2 Kashyyyk CTF (CW) the
/// script's wooden-wall goals, 30 of each side's 160, turned that share of
/// both teams into roaming hunters once the walls fell (1.5-15 min), and the
/// carriers they met seldom got home. measure: kas2 2-flag CW minutes to
/// the target (card GCTF); trace: what the original's agent does when its
/// Destroy or Defend target is destroyed.
fn down_object_goals(sim: &Sim) -> Vec<u32> {
    if !ground_ctf(sim) {
        return Vec::new();
    }
    sim.ai_goals
        .slots
        .iter()
        .flatten()
        .filter(|g| matches!(g.kind, GoalKind::Destroy | GoalKind::Defend))
        .filter(|g| match g.target {
            Some(GoalTarget::Station(s)) => {
                sim.stations.get(usize::from(s)).is_none_or(|s| s.destroyed)
            }
            _ => false,
        })
        .map(|g| g.id)
        .collect()
}

mod ctf;
mod defend;

use ctf::ctf_agents;
pub use ctf::{
    ctf_fetch_target, ctf_keeps_walking, ground_ctf, CTF_FETCH_IGNORE, ONE_FLAG_CHASE_SLOTS,
    ONE_FLAG_FETCH_SLOTS, ONE_FLAG_HOLD_OUT, ONE_FLAG_HOLD_SPREAD, ONE_FLAG_HOLD_WALK,
};
use defend::defend_hints;
pub use defend::{defend_look, defend_walk, target_pos};

#[cfg(test)]
mod tests;
