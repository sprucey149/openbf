//! Unit admission, AI class weights, opening spawns and respawning.

use crate::aim_assist::AssistState;
use crate::battle::SpawnOutcome;
use crate::collision::{ray_terrain_ps2, HullFilter, Layers};
use crate::fmath::FloatExt;
use crate::sim::spawn::{
    class_share, walker_point, Carousel, SideChoice, SpawnStage, CAROUSEL, CLASS_FLOOR,
    OPENING_NODE_REACH, OPENING_STAGGER_TICKS,
};
use crate::sim::state::{Event, Sim};
use crate::unit::{Controller, OpeningEntry, SpawnPost, UnitHandle, UnitSpec};
use crate::vehicle::VehicleHandle;
use glam::Vec3;

impl Sim {
    /// Remove `n` alive AI of `team` from the field (no-overspawn shedding).
    pub(in crate::sim) fn shed_ai(&mut self, team: u8, n: u32) {
        let mut left = n;
        for i in 0..self.units.len() {
            if left == 0 {
                break;
            }
            let u = &mut self.units[i];
            if u.alive && !u.is_player && u.team == team {
                u.alive = false;
                u.respawn_at = None;
                let h = UnitHandle {
                    index: i as u32,
                    gen: u.gen,
                };
                self.events.push(Event::Despawn { unit: h });
                self.retire_saber_flights(i);
                self.unseat_unit(h);
                // Phase D: a bot the no-overspawn rule sheds must not come back
                // carrying the order it had (it comes back from its `UnitSpec`).
                crate::squad::on_unit_died(self, h);
                left -= 1;
            }
        }
    }

    /// Battle admission for a (re)spawn: ticket gate + shedding.
    fn admit(&mut self, team: u8, is_player: bool) -> bool {
        if team >= 2 {
            return !is_player && self.native_team_index(team).is_some() && self.admit_native(team);
        }
        if !is_player {
            let t = usize::from(team);
            if !self.ai_spawn_allowed[t] {
                return false;
            }
            if !self.classes[t].is_empty()
                && !(0..self.classes[t].len()).any(|c| self.is_class_enabled(team, c))
            {
                return false;
            }
        }
        match self.battle.try_spawn(team as usize, is_player) {
            SpawnOutcome::Refused => false,
            SpawnOutcome::Spawned { despawned_ai } => {
                if despawned_ai > 0 {
                    self.shed_ai(team, despawned_ai);
                }
                true
            }
        }
    }

    /// Spawn through the battle's reinforcement gate (death consumes the
    /// ticket, spawn only bumps the alive count; AI refused while tickets <=
    /// alive; a PLAYER taking the last slots sheds AI — core::battle). Feet
    /// snapped to the terrain. Returns None if refused.
    pub fn spawn(&mut self, spec: &UnitSpec) -> Option<UnitHandle> {
        self.spawn_with_slot_policy(spec, false, false)
    }

    /// Add a roster slot without taking a dead unit's pending respawn slot.
    pub fn spawn_roster_slot(&mut self, spec: &UnitSpec) -> Option<UnitHandle> {
        self.spawn_with_slot_policy(spec, true, false)
    }

    /// [`Sim::spawn_roster_slot`] for a native member a mission script
    /// places itself (`SpawnCharacter`): no spawn post's capacity gates it.
    pub(crate) fn spawn_scripted_slot(&mut self, spec: &UnitSpec) -> Option<UnitHandle> {
        self.spawn_with_slot_policy(spec, true, spec.team >= 2)
    }

    fn spawn_with_slot_policy(
        &mut self,
        spec: &UnitSpec,
        preserve_respawns: bool,
        scripted: bool,
    ) -> Option<UnitHandle> {
        if spec.controller == Controller::Ai && (spec.team as usize) < 2 {
            let t = usize::from(spec.team);
            if !self.classes[t].is_empty()
                && !self.is_class_enabled(spec.team, usize::from(spec.class))
            {
                return None;
            }
        }
        if !scripted && !self.admit(spec.team, spec.is_player()) {
            return None;
        }
        // A dead unit a player slot still holds is that player's (its next
        // life, or the spawn screens' held soldier, card SSELA): not free.
        let held = |i: usize| self.players.iter().flatten().any(|p| p.index as usize == i);
        let slot = (0..self.units.len()).find(|&i| {
            !self.units[i].alive
                && !held(i)
                && (self.units[i].respawn_at.is_none()
                    || (!preserve_respawns && self.units[i].team < 2))
        });
        let gen = match slot {
            Some(i) => self.units[i].gen + 1,
            None => 1,
        };
        let mut unit = spec.build(gen, &self.weapon_classes);
        self.apply_soldier_spawn_bonuses(&mut unit);
        if self.weapon_classes[unit.weapon_class].saber.is_some()
            || unit
                .held
                .iter()
                .any(|held| self.weapon_classes[held.class].saber.is_some())
        {
            self.melee_lcg_active = true;
        }
        // D2: "every bot receives the tier's skill at spawn" — enforced HERE
        // so it holds for every spawn path (the class table's `spawn_ai`, the
        // team template's, a test's hand-built spec), and mirrored into the
        // spec so a respawn from it starts from the same place. Players and
        // dummies keep 0: `Unit.skill` is a BOT's number.
        unit.skill = crate::skill_for(spec.controller, self.bot_skill(spec.team));
        unit.spec.skill = unit.skill;
        // The probe starts from the AUTHORED node y: spawn nodes are authored
        // ON the platforms (BF1 KAM1 `CP4SpawnPath` nodes sit at y ~ 61.4-62.3
        // for a post at y = 61), so the model floor under them is what grounds
        // the unit, not the terrain far below.
        self.hunt_clear_spawn(&mut unit, None);
        self.settle_spawn(&mut unit, None);
        self.hunt_spread(&mut unit);
        let index = match slot {
            Some(i) => {
                self.units[i] = unit;
                i
            }
            None => {
                self.units.push(unit);
                self.units.len() - 1
            }
        };
        let h = UnitHandle {
            index: index as u32,
            gen,
        };
        if let Some(slot) = spec.player_slot {
            let slot = usize::from(slot);
            self.reserve_slot(slot);
            if self.players[slot].is_none() {
                self.players[slot] = Some(h);
            }
        }
        Some(h)
    }

    /// Take player slot `slot`'s live unit OFF the field and free the slot,
    /// without charging the team a reinforcement. Returns where it stood
    /// (`pos`, `yaw`) so the caller can put an ordinary bot in its place;
    /// `None` when the slot holds no live unit.
    ///
    /// This is a HEADLESS-REFEREE hook (queue S0), not a game mechanic. The
    /// referees (`game/examples/round_to_outcome.rs`, `game/examples/arena.rs`)
    /// build their sim through `WalkSim`, which always seats a player in slot
    /// 0, and then never press a button. An idle human is not a unit either
    /// disc's round contains, and it is not neutral: `Battle::try_spawn` lets
    /// a player displace AI to take the last reinforcement slots, `alive()`
    /// counts it against the `alive < tickets` ticket rule for the whole
    /// round because it never dies, and [`Sim::apply_team_handicap`] reads
    /// `is_player` over `units` to decide which side is the human's. The game
    /// binary calls it only through [`Sim::leave_human`] (issue #168, a
    /// multiplayer leave).
    ///
    /// Not a death: `Battle::on_death` spends a reinforcement and this does
    /// not — the unit is being un-spawned, so only the live count moves. The
    /// battle invariant can only relax (`alive()` drops with
    /// `alive_players`), so nothing is shed.
    pub fn vacate_player_slot(&mut self, slot: usize) -> Option<(Vec3, f32)> {
        let h = (*self.players.get(slot)?)?;
        let u = self.unit(h)?;
        let (pos, yaw, team) = (u.soldier.pos, u.soldier.yaw, u.team);
        let i = h.index as usize;
        self.units[i].alive = false;
        // A vacated unit must not come back: the respawn loop takes any dead
        // unit whose `respawn_at` is due, exactly as `shed_ai` guards.
        self.units[i].respawn_at = None;
        let t = &mut self.battle.teams[usize::from(team.min(1))];
        t.alive_players = t.alive_players.saturating_sub(1);
        debug_assert!(t.invariant_holds());
        self.events.push(Event::Despawn { unit: h });
        self.retire_saber_flights(i);
        self.unseat_unit(h);
        self.class_change_life_ended(h);
        // Phase D: the orders this slot gave go with it (`on_unit_died` reads
        // the still-set `spec.player_slot`), so clear before freeing the slot.
        crate::squad::on_unit_died(self, h);
        self.players[slot] = None;
        Some((pos, yaw))
    }

    /// Grow the per-slot tables (`players`, `assist`, `magnet`,
    /// `reticle_pick`, `spawn_choice`, `prev_spawn_bits`, `held_eaten`,
    /// `spawn_post_choice`, `target_hints`)
    /// so `slot` is addressable. They are
    /// kept the same length so a slot index is valid in all of them.
    pub(in crate::sim) fn reserve_slot(&mut self, slot: usize) {
        if self.players.len() <= slot {
            self.players.resize(slot + 1, None);
        }
        self.sync_slot_tables();
    }

    /// Re-align `assist`/`magnet`/`reticle_pick`/`spawn_choice`/`prev_spawn_bits`/
    /// `held_eaten`/`spawn_post_choice` with
    /// `players` (callers may assign into `players` directly — it is a public
    /// field).
    pub fn sync_slot_tables(&mut self) {
        let n = self.players.len();
        self.assist.resize(n, AssistState::default());
        self.assist_lead.resize(n, None);
        self.magnet.resize(n, None);
        self.magnet_hidden.resize(n, 0);
        self.reticle_pick.resize(n, None);
        self.spawn_choice.resize(n, 0);
        self.prev_spawn_bits.resize(n, 0);
        self.held_eaten.resize(n, Default::default());
        self.spawn_post_choice.resize(n, None);
        self.spawn_stage.resize(n, SpawnStage::Accepted);
        self.side_choice.resize(n, SideChoice::Team1);
        self.class_carousel.resize(n, Carousel::default());
        self.class_ammo.resize(n, Vec::new());
        if self.target_hints.len() < n {
            self.target_hints.resize_with(n, Default::default);
        }
    }

    /// Card SSELA: put human slot `slot` behind the spawn screens - the game
    /// binary's level start. Turns [`Sim::spawn_screens`] on and takes the
    /// slot's live unit OFF the field without spending a reinforcement (as
    /// [`Sim::vacate_player_slot`] does), but the slot keeps it: the held
    /// dead unit is what the class accept brings to life
    /// ([`Sim::respawn_slot`]), so the slot is never without a unit to point
    /// at. The screens open on the side select when `side_choice` (the PS2's
    /// "can switch sides": Instant Action), else on the spawn map (the
    /// campaign, `B2:392469-392471`). `false` when the slot has no live unit.
    pub fn open_spawn_screens(&mut self, slot: usize, side_choice: bool) -> bool {
        let Some(h) = self.players.get(slot).copied().flatten() else {
            return false;
        };
        let Some(u) = self.unit(h) else {
            return false;
        };
        let team = u.team;
        let i = h.index as usize;
        self.units[i].alive = false;
        self.units[i].respawn_at = None;
        self.units[i].spawn_slot = None;
        let t = &mut self.battle.teams[usize::from(team.min(1))];
        t.alive_players = t.alive_players.saturating_sub(1);
        self.events.push(Event::Despawn { unit: h });
        self.retire_saber_flights(i);
        self.unseat_unit(h);
        self.class_change_life_ended(h);
        crate::squad::on_unit_died(self, h);
        self.spawn_screens = true;
        self.sync_slot_tables();
        self.side_choice[slot] = SideChoice::Team1;
        if side_choice {
            self.spawn_stage[slot] = SpawnStage::Side;
        } else {
            self.open_spawn_map(slot, team);
        }
        true
    }

    /// Open slot `s`'s spawn map for `team`: its post is the one it chose
    /// while that is still the team's, else the nearest (the PS2 copies the
    /// member's chosen post, keep-or-nearest `FUN_0036ca08`, re-spawn-flow
    /// §1 / §3), else the team's first spawn post - the PS2's default pick
    /// `FUN_0036cca0` is not read (PROVISIONAL).
    pub(in crate::sim) fn open_spawn_map(&mut self, s: usize, team: u8) {
        let posts = self.player_spawn_posts(team);
        let post = self.spawn_post_choice[s]
            .and_then(|c| self.keep_or_nearest_post(team, c))
            .or_else(|| posts.first().map(|q| q.0));
        self.spawn_post_choice[s] = post;
        // [ours] A mod mission's script (`script_rules`) with one post
        // skips the map screen; stock modes and Rise of the Empire keep it.
        if posts.len() == 1 && self.battle.script_rules {
            self.spawn_stage[s] = SpawnStage::Class;
            if let Some(hero) = self.owned_hero_class(s, team) {
                self.spawn_choice[s] = hero;
            }
            // As the map's accept arms it: a push held into the class
            // screen steps only after it is let go.
            let bits = self.prev_spawn_bits.get(s).copied().unwrap_or(0);
            if let Some(k) = self.class_carousel.get_mut(s) {
                k.armed = bits & CAROUSEL != 0;
            }
        } else {
            self.spawn_stage[s] = SpawnStage::Map;
        }
    }

    /// How likely each class of `team` is to be the next AI spawn (the maintainer,
    /// 2026-10-01 — ours, replacing the walk of the `AddUnitClass` minimums;
    /// the PS2's own rule is untraced, card AICLS).
    ///
    /// The team's alive-AI cap is shared out by [`class_share`]: the default
    /// class 4 parts, a standard class 2, a special class 1 — on a BF2 team
    /// of 16 that is 5.3 riflemen, 2.7 of each standard class and 1.3 of each
    /// special one; on a BF1 team of 32, 11.6 / 5.8 / 2.9. A class's weight
    /// is the part of its share not yet alive, plus a small floor
    /// ([`CLASS_FLOOR`] of an EVEN share, the same for every class): each one
    /// alive takes one unit off its class's weight; a class at or past its
    /// share keeps only the floor, so sixteen riflemen or sixteen droidekas
    /// can happen and almost never do. [ours] (the maintainer 2026-10-29) a
    /// class's authored `max` (BF2 `SetupTeams`, the droideka's 4) caps
    /// neither AI rolls nor human selection. Human refusal checks points only.
    pub fn ai_class_weights(&self, team: u8) -> Vec<f32> {
        let table = &self.classes[usize::from(team.min(1))];
        let cap = self.ai_limit(team).max(1) as f32;
        let hero = self.hero_class(team).map(usize::from);
        let (len, hero) = self.test_rosters[usize::from(team.min(1))]
            .map_or((table.len(), hero), |(len, hero)| {
                (len, hero.map(usize::from))
            });
        let ordinary = len - usize::from(hero.is_some());
        let parts: f32 = (0..len).filter(|c| Some(*c) != hero).map(class_share).sum();
        let floor = CLASS_FLOOR * cap / ordinary.max(1) as f32;
        (0..table.len())
            .map(|c| {
                if c >= len || Some(c) == hero || !self.is_class_enabled(team, c) {
                    return 0.0;
                }
                let alive = self
                    .units
                    .iter()
                    .filter(|u| {
                        u.alive && !u.is_player && u.team == team && usize::from(u.spec.class) == c
                    })
                    .count() as u32;
                let share = cap * class_share(c) / parts;
                (share - alive as f32).fmax(0.0) + floor
            })
            .collect()
    }

    /// Which class the team's NEXT AI spawn takes: one draw of the sim's LCG
    /// over [`Sim::ai_class_weights`]. Class 0 only for an empty or zero-weight table.
    pub fn ai_class(&mut self, team: u8) -> u8 {
        let w = self.ai_class_weights(team);
        let total: f32 = w.iter().sum();
        if total <= 0.0 {
            return 0;
        }
        let mut r = self.lcg.unit() * total;
        let mut last = 0;
        for (c, &wc) in w.iter().enumerate() {
            if wc <= 0.0 {
                continue;
            }
            last = c;
            if r < wc {
                return c as u8;
            }
            r -= wc;
        }
        last as u8
    }

    /// Spawn one AI of the team's next class at `pos`/`yaw`. `None` (and no
    /// cursor advance) when the battle refuses the spawn.
    pub fn spawn_ai(&mut self, team: u8, pos: Vec3, yaw: f32) -> Option<UnitHandle> {
        self.spawn_ai_with_slot_policy(team, pos, yaw, false)
    }

    /// Spawn one AI member for main team `team < 2` from a mission script
    /// (`SpawnCharacter` / `Ambush`, B2 `FUN_001916e8`). Bypasses the
    /// reinforcement-count gate (scripts may set a team's reinforcement count
    /// to 0 as a custom counter) while still respecting `ai_spawn_allowed`,
    /// enabled classes, and the team's `ai_limit`.
    pub fn spawn_scripted_ai(&mut self, team: u8, pos: Vec3, yaw: f32) -> Option<UnitHandle> {
        let t = usize::from(team);
        if t >= 2 || self.classes.get(t).is_none_or(Vec::is_empty) {
            return None;
        }
        if !self.ai_spawn_allowed[t]
            || !(0..self.classes[t].len()).any(|c| self.is_class_enabled(team, c))
        {
            return None;
        }
        if self.battle.teams[t].alive_ai >= self.ai_limit(team) {
            return None;
        }
        let c = if self.hero_assault() {
            self.assault_class(team, None)?
        } else {
            self.ai_class(team)
        };
        let spec = self.classes[t][usize::from(c)].spec(
            team,
            pos,
            yaw,
            Controller::Ai,
            c,
            self.bot_skill(team),
        );
        let h = self.spawn_with_slot_policy(&spec, false, true)?;
        self.battle.teams[t].alive_ai += 1;
        self.ai_spawned[t] += 1;
        Some(h)
    }

    /// Grow a team's roster while preserving every pending respawn and its wave.
    pub fn spawn_ai_roster_slot(&mut self, team: u8, pos: Vec3, yaw: f32) -> Option<UnitHandle> {
        self.spawn_ai_with_slot_policy(team, pos, yaw, true)
    }

    /// Spawn one AI member for `team` at a post drawn by `AISpawnWeight`
    /// (`SWBFRNT2.ELF` `FUN_002e7240`, lines 260573–260620), spreading opening
    /// slots across that post's spawn nodes via `slot_index`.
    pub fn spawn_ai_at_drawn_post(&mut self, team: u8, slot_index: usize) -> Option<UnitHandle> {
        let post = self.draw_spawn_post(team)?;
        let nodes = self.spawn_post_nodes(team, post);
        let (pos, yaw) = if !nodes.is_empty() {
            nodes[slot_index % nodes.len()]
        } else {
            (self.spawn_post_pos(post)?, 0.0)
        };
        self.spawn_ai(team, pos, yaw)
    }

    /// Enqueue one unspawned AI member for `team` onto its `SpawnWaves` queue
    /// (`SWBFRNT2.ELF` `FUN_0036c750`, lines 353853–353875) so `step` draws its
    /// post via `AISpawnWeight` (`FUN_002e7240`) and releases it on the team's
    /// wave schedule rather than materializing the entire army on one tick.
    pub fn queue_ai_for_wave(&mut self, team: u8) -> Option<UnitHandle> {
        let t = usize::from(team);
        if t >= 2 || self.classes.get(t).is_none_or(Vec::is_empty) {
            return None;
        }
        if !self.ai_spawn_allowed[t]
            || !(0..self.classes[t].len()).any(|c| self.is_class_enabled(team, c))
        {
            return None;
        }
        let c = self.ai_class(team);
        let spec = self.classes[t][usize::from(c)].spec(
            team,
            Vec3::ZERO,
            0.0,
            Controller::Ai,
            c,
            self.bot_skill(team),
        );
        let h = self.spawn_roster_slot(&spec)?;
        let i = h.index as usize;
        self.units[i].alive = false;
        self.units[i].respawn_at = Some(self.tick);
        self.units[i].spawn_slot = Some(self.waves[t].assign());
        self.units[i].spawn_post = None;
        let bt = &mut self.battle.teams[t];
        bt.alive_ai = bt.alive_ai.saturating_sub(1);
        Some(h)
    }

    /// The round-start entrance (OURS, the fourth playtest's product default):
    /// every bot of teams 0 and 1 the opening wave has just put on the field
    /// leaves it again and comes back within [`OPENING_STAGGER_TICKS`],
    /// no ticket spent. The disc spawns the whole opening army on one tick
    /// (`FUN_002e7240`); `analysis/plan/FEATURE_SET.md` names this.
    ///
    /// The entrance only spreads the opening over time; it does not change
    /// who reaches which post first:
    /// - a bot comes back at the node the opening wave gave it, as the class
    ///   it drew there ([`Sim::enter_at_opening_post`]), not through a fresh
    ///   `AISpawnWeight` post draw, which spreads a team evenly over its
    ///   posts where the wave fills them node by node (ISSUE-171: the draw
    ///   put a third of a side on its forward post on tat2, rhn1, dea1);
    /// - both teams enter on the same schedule: a team's k-th of n bots at
    ///   `k * window / (n - 1)` ticks, the order a seeded shuffle per team
    ///   (n - 1 draws of the sim's LCG, team 0 then team 1);
    /// - the commander plans a held bot from where it stands, from the first
    ///   tick (`commander::plan`), and it enters as the same life (its
    ///   generation kept), so the objective it was drawn then still stands:
    ///   the opening army's split over the posts is the one it would have had
    ///   on the first tick. (The commander's per-unit draw hashes unit, tick
    ///   and generation; re-drawn at each bot's own entry tick, the opening
    ///   split changed with every entrance, ISSUE-171.)
    ///
    /// Humans and proxies (a stand-in human) are left where they are. Every
    /// peer runs it on the same tick with the same seed, so a LAN round's
    /// entrance is the same everywhere. Returns how many bots wait.
    ///
    /// measure: the opening's first contact time and the 30 s destination
    /// spread (`round_to_outcome`'s `OPENING_CENSUS`) against a playtest.
    pub fn stagger_opening_ai(&mut self) -> u32 {
        let mut held = 0;
        for team in 0..2u8 {
            let mut order: Vec<usize> = (0..self.units.len())
                .filter(|&i| {
                    let u = &self.units[i];
                    u.alive
                        && !u.is_player
                        && u.team == team
                        && u.controller == Controller::Ai
                        && u.proxy_human.is_none()
                        && u.mount.is_none()
                })
                .collect();
            let n = order.len();
            for k in (1..n).rev() {
                let j = self.lcg.index(k as u32 + 1) as usize;
                order.swap(k, j);
            }
            for (rank, &i) in order.iter().enumerate() {
                let delay = match n {
                    0 | 1 => 0,
                    _ => rank as u64 * OPENING_STAGGER_TICKS / (n as u64 - 1),
                };
                let entry = self.opening_entry(team, self.units[i].spec.pos);
                let u = &mut self.units[i];
                u.alive = false;
                u.respawn_at = Some(self.tick + delay);
                u.spawn_slot = None;
                u.spawn_post = None;
                u.opening_entry = Some(entry);
                let bt = &mut self.battle.teams[usize::from(team)];
                bt.alive_ai = bt.alive_ai.saturating_sub(1);
                held += 1;
            }
        }
        held
    }

    /// Where the opening wave put a bot of `team` standing at `pos`: the
    /// post whose spawn node is nearest (within [`OPENING_NODE_REACH`]), or
    /// a point of a command walker its pad is about to build
    /// ([`Sim::pad_walker_spawn_points`]); neither near, `pos` itself.
    fn opening_entry(&self, team: u8, pos: Vec3) -> OpeningEntry {
        let reach = OPENING_NODE_REACH * OPENING_NODE_REACH;
        let mut best: Option<(f32, OpeningEntry)> = None;
        let mut take = |d: f32, e: OpeningEntry| {
            if d <= reach && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, e));
            }
        };
        for (i, c) in self.cps.iter().enumerate() {
            if c.spawnable_by(team) {
                for &(node, _) in &c.def.spawn_nodes {
                    take((node - pos).length_squared(), OpeningEntry::Post(i as u16));
                }
            }
        }
        for (point, _) in self.pad_walker_spawn_points(team) {
            take((point - pos).length_squared(), OpeningEntry::Walker);
        }
        best.map_or(OpeningEntry::Here, |(_, e)| e)
    }

    /// An opening bot's entrance ([`Sim::stagger_opening_ai`]): where the
    /// opening wave put it, as the class it drew there, through the
    /// reinforcement gate (refused, it waits like any respawn). At a post's
    /// node while its team still holds the post; at a walker's point, the
    /// nearest point of the team's live command walkers (built on its pad
    /// since); else at the wave's own point. Returns false when the post or
    /// walker is gone; the bot then takes the ordinary respawn.
    pub(in crate::sim) fn enter_at_opening_post(&mut self, i: usize) -> bool {
        let Some(entry) = self.units[i].opening_entry else {
            return false;
        };
        let team = self.units[i].team;
        let mut spec = self.units[i].spec.clone();
        let (post, placement) = match entry {
            OpeningEntry::Post(p) => {
                let held = self
                    .cps
                    .get(usize::from(p))
                    .is_some_and(|c| c.spawnable_by(team));
                (held.then_some(Some(SpawnPost::Post(p))), None)
            }
            OpeningEntry::Here => (Some(None), None),
            OpeningEntry::Walker => {
                let mut best: Option<(f32, VehicleHandle, (Vec3, f32))> = None;
                for (h, v) in self.command_walkers(team) {
                    for &pt in self.class_spawn_points(v.class) {
                        let at = walker_point(v.pos, v.rot, pt);
                        let d = (at.0 - spec.pos).length_squared();
                        if best.is_none_or(|(b, ..)| d < b) {
                            best = Some((d, h, at));
                        }
                    }
                }
                match best {
                    Some((_, h, (pos, yaw))) => {
                        spec.pos = pos;
                        spec.yaw = yaw;
                        (
                            Some(Some(SpawnPost::Walker(h))),
                            self.walker_respawn_point(h, pos),
                        )
                    }
                    // The pad builds its walker later this tick: wait.
                    None if !self.pad_walker_spawn_points(team).is_empty() => return true,
                    None => (None, None),
                }
            }
        };
        let Some(post) = post else {
            self.units[i].opening_entry = None;
            return false;
        };
        // The alive-AI cap, as for any bot respawn: a human who changed team
        // on the spawn screen during the entrance lowers it, and the held
        // bots are not live, so `set_combatants` could not shed them.
        if self.ai_at_cap(team) {
            self.units[i].respawn_at = Some(self.tick + 5 * u64::from(crate::TICK_HZ));
            return true;
        }
        if !self.admit(team, false) {
            return true;
        }
        self.units[i].spawn_post = post;
        // The same generation: it never died, and the commander planned it
        // where it stood (`commander::plan`).
        let gen = self.units[i].gen;
        self.replace_unit_life(i, spec, placement, gen);
        true
    }

    fn spawn_ai_with_slot_policy(
        &mut self,
        team: u8,
        pos: Vec3,
        yaw: f32,
        preserve_respawns: bool,
    ) -> Option<UnitHandle> {
        let t = usize::from(team);
        if self.classes.get(t).is_none_or(Vec::is_empty) {
            return None;
        }
        if t < 2
            && (!self.ai_spawn_allowed[t]
                || !(0..self.classes[t].len()).any(|c| self.is_class_enabled(team, c)))
        {
            return None;
        }
        let c = if self.hero_assault() {
            self.assault_class(team, None)?
        } else {
            self.ai_class(team)
        };
        let spec = self.classes[t][usize::from(c)].spec(
            team,
            pos,
            yaw,
            Controller::Ai,
            c,
            self.bot_skill(team),
        );
        let h = self.spawn_with_slot_policy(&spec, preserve_respawns, false)?;
        self.ai_spawned[t] += 1;
        Some(h)
    }

    /// Rebuild dead slot `i` at a friendly spawn node (new generation).
    ///
    /// A BOT spawns at one node of the post it drew
    /// ([`Sim::keep_or_draw_spawn_post`], card BSPN): post first, then node,
    /// so a post's share of the spawns does not grow with its node count.
    /// A HUMAN spawns at a node of the post the spawn map selected for the
    /// slot, through keep-or-nearest (card SPSEL, [`Sim::keep_or_nearest_post`]);
    /// one who never picked still draws a node from the flat list of every
    /// post's ([`Sim::spawn_points`]).
    pub(crate) fn respawn_slot(&mut self, i: usize) {
        self.respawn_slot_with_class(i, None);
    }

    pub(in crate::sim) fn respawn_slot_with_class(&mut self, i: usize, forced: Option<u8>) {
        let team = self.units[i].team;
        let is_player = self.units[i].is_player;
        let slot = self.units[i].spec.player_slot.map(usize::from);
        let forced =
            forced.filter(|c| usize::from(*c) < self.classes[usize::from(team.min(1))].len());
        let player_class = if let Some(s) =
            slot.filter(|_| forced.is_none() && !self.classes[usize::from(team.min(1))].is_empty())
        {
            let Some(class) = self.spawn_class_choice(s, team) else {
                return;
            };
            self.spawn_choice[s] = class as u8;
            Some(class)
        } else {
            None
        };
        let assault_class = if slot.is_none() && forced.is_none() && self.hero_assault() {
            let picked = self
                .assault_class(team, None)
                .or_else(|| self.assault_class(team, Some(i)));
            let Some(class) = picked else {
                return;
            };
            Some(class)
        } else {
            None
        };
        let chosen = slot.and_then(|s| self.spawn_post_choice.get(s).copied().flatten());
        let points = if let (Some(s), Some(chosen)) = (slot, chosen) {
            // The PS2 writes the kept-or-nearest post back to the member.
            let post = self.keep_or_nearest_post(team, chosen);
            self.spawn_post_choice[s] = post;
            self.respawn_post_nodes(team, post)
        } else if is_player {
            self.team_spawn_nodes(team).collect()
        } else {
            let post = self.keep_or_draw_spawn_post(i);
            self.respawn_post_nodes(team, post)
        };
        if points.is_empty() {
            return;
        }
        if !self.admit(team, is_player) {
            return;
        }
        // Uniform node pick via the inline LCG (BF1 FUN_0029df70 / BF2
        // FUN_00356998 draw). Keep a live walker's identity for placement.
        let ((pos, yaw), walker) = points[self.lcg.index(points.len() as u32) as usize];
        let old = self.units[i].spec.clone();
        // A PLAYER comes back as the class their spawn screen chose (D5). A
        // choice past the end of the table clamps to the last class, so a
        // table that shrank between missions cannot index out of bounds.
        // An AI re-rolls its class by the same weights (the maintainer, 2026-10-01); it
        // is dead here, so it does not count against its old class.
        let ai_class = (old.player_slot.is_none()
            && old.controller == Controller::Ai
            && !self.classes[usize::from(old.team.min(1))].is_empty())
        .then(|| assault_class.unwrap_or_else(|| self.ai_class(old.team)));
        let base = self.bot_skill(old.team);
        let table = &self.classes[usize::from(old.team.min(1))];
        let spec = if let Some(class) = forced.filter(|c| usize::from(*c) < table.len()) {
            table[usize::from(class)].spec(old.team, pos, yaw, old.controller, class, base)
        } else {
            match old.player_slot.filter(|_| !table.is_empty()) {
                Some(_) => {
                    let c = player_class.expect("unforced player class resolved before admission");
                    table[c].spec(old.team, pos, yaw, old.controller, c as u8, base)
                }
                None => match ai_class {
                    // [ours] A proxy with a class picks it, as a player does (the
                    // draw above is still spent).
                    Some(c) => {
                        let c = self.units[i]
                            .proxy_human
                            .and_then(|p| p.class)
                            .filter(|&k| {
                                usize::from(k) < table.len() && Some(k) != self.hero_class(old.team)
                            })
                            .unwrap_or(c);
                        table[usize::from(c)].spec(old.team, pos, yaw, old.controller, c, base)
                    }
                    None => UnitSpec { pos, yaw, ..old },
                },
            }
        };
        let placement = walker.and_then(|owner| self.walker_respawn_point(owner, pos));
        self.replace_respawned_unit(i, spec, placement);
    }

    fn walker_respawn_point(&self, owner: VehicleHandle, node: Vec3) -> Option<Vec3> {
        let v = self.vehicle(owner)?;
        let centre = self.class_spawn_sphere_centre(v.class)?;
        if !centre.is_finite() {
            return None;
        }
        let from = v.pos + v.rot * centre;
        let delta = node - from;
        let length = delta.length();
        if !length.is_finite() {
            return None;
        }
        if length == 0.0 {
            return Some(node);
        }
        // CWSP §4: BF1 0x48 / BF2 0x90 with flag 1 sees terrain and the
        // building ordnance subset. Live hulls, including the owner, are
        // outside that mask. A building must beat the terrain hit strictly.
        let terrain = if let Some(hf) = &self.heightfield {
            // OURS invalid-data guard. measure: the segment span of any
            // supported command walker whose cast approaches the map size.
            // Terrain subdivides the whole segment into short pieces.
            let diagonal = hf.size.saturating_sub(1) as f32 * hf.unit * std::f32::consts::SQRT_2;
            if !diagonal.is_finite() || length > diagonal {
                return None;
            }
            ray_terrain_ps2(hf, &self.collision.cutters, from, node).unwrap_or(1.0)
        } else {
            1.0
        };
        let reach = terrain * length;
        let hit = self.collision.ray_with(
            from,
            delta / length,
            reach,
            Layers::ORDNANCE,
            HullFilter::Static,
        );
        let fraction = hit
            .filter(|hit| hit.t < reach)
            .map_or(terrain, |hit| hit.t / length);
        Some(if fraction < 1.0 {
            from + delta * fraction
        } else {
            node
        })
    }

    pub(in crate::sim) fn replace_respawned_unit(
        &mut self,
        i: usize,
        spec: UnitSpec,
        placement: Option<Vec3>,
    ) {
        let gen = self.handle(i).gen + 1;
        self.replace_unit_life(i, spec, placement, gen);
    }

    /// [`Sim::replace_respawned_unit`] with the life's generation given: an
    /// opening bot's entrance keeps its own ([`Sim::enter_at_opening_post`]),
    /// so the commander's draw for it on the first tick still stands.
    fn replace_unit_life(&mut self, i: usize, spec: UnitSpec, placement: Option<Vec3>, gen: u32) {
        let old = self.handle(i);
        let mut unit = spec.build(gen, &self.weapon_classes);
        self.apply_soldier_spawn_bonuses(&mut unit);
        // An AI respawn re-derives the tier's skill (D2): a difficulty change
        // between deaths reaches the bot at its next life, and a bot never
        // comes back with a stale level.
        unit.skill = crate::skill_for(spec.controller, self.bot_skill(spec.team));
        unit.spec.skill = unit.skill;
        unit.kills = self.units[i].kills;
        unit.deaths = self.units[i].deaths;
        // Card DPRX: a proxy comes back a proxy.
        unit.proxy_human = self.units[i].proxy_human;
        if let Some(pos) = placement {
            // The live walker segment already resolved its final point.
            unit.soldier.pos = pos;
        } else {
            self.hunt_clear_spawn(&mut unit, self.units[i].spawn_post);
            self.settle_spawn(&mut unit, self.units[i].spawn_post);
            self.hunt_spread(&mut unit);
        }
        crate::ai::proxy::hand_weapons(&mut unit);
        self.units[i] = unit;
        let h = UnitHandle {
            index: i as u32,
            gen,
        };
        self.respawn_medals(old, h);
        // The respawned unit keeps its player slot.
        if let Some(slot) = self.units[i].spec.player_slot {
            let slot = usize::from(slot);
            if self.players.get(slot).copied().flatten().map(|p| p.index) == Some(i as u32) {
                self.players[slot] = Some(h);
            }
        }
        self.events.push(Event::Respawn { unit: h });
    }
}
