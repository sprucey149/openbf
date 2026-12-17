//! Spawn-screen input, class carousel, spawn costs and post selection pushes.

use crate::sim::input::{buttons, PadState, ScreenPick};
use crate::sim::spawn::{ClassRefusal, SideChoice, SpawnStage, CAROUSEL, CLASS_SLIDE_TICKS};
use crate::sim::state::Sim;
use crate::unit::SpawnPost;
use glam::{Vec2, Vec3};

impl Sim {
    /// Step each DEAD player's class choice from its pad (D5). Runs at the
    /// top of `step`, before the respawn loop, so a press this tick reaches
    /// the respawn this tick.
    ///
    /// Edges come from `prev_spawn_bits` rather than `Soldier::prev_buttons`
    /// because a dead soldier does not step, so its own button history goes
    /// stale. The bits are recorded for EVERY slot with a pad, alive or dead,
    /// so a press held across a death does not fire the moment the player
    /// dies. At most one step per tick; `NEXT` wins if both rise. An alive
    /// player's press is ignored outright.
    ///
    /// A slot with no unit at all takes team 0's table — the only team a
    /// fresh sim's first slot can belong to.
    ///
    /// The POST bits (`SPAWN_POST_*`, card SPSEL) move the slot's
    /// `spawn_post_choice` the same way, edge-triggered: the arms held this
    /// tick combine into one push (Right +x, Down +z on the map — BF2 Hoth's
    /// spawn map, `lead_tmp/spsel/fit_dir.py`: every map angle within −12° to
    /// +26° of that fits the live presses; the PS2 turns the push by the map's
    /// angle, `FUN_003a8bb0`, not read: 0 is PROVISIONAL), taken from the
    /// selected post by [`Sim::pick_spawn_post`]. A slot that never picked
    /// pushes from the post nearest its body, and takes that post when none
    /// is ahead.
    ///
    /// With [`Sim::spawn_screens`] on (card SSELA) the bits go to the screen
    /// the slot has up instead ([`Sim::spawn_screen_input`]), and
    /// `SPAWN_ACCEPT` / `SPAWN_BACK` join the edge mask.
    pub(in crate::sim) fn spawn_select(&mut self, pads: &[PadState]) {
        if self.spawn_choice.len() != self.players.len()
            || self.spawn_post_choice.len() != self.players.len()
            || self.spawn_stage.len() != self.players.len()
            || self.class_carousel.len() != self.players.len()
        {
            self.sync_slot_tables();
        }
        const CLASS: u32 = buttons::SPAWN_CLASS_NEXT | buttons::SPAWN_CLASS_PREV;
        const POST: u32 = buttons::SPAWN_POST_UP
            | buttons::SPAWN_POST_DOWN
            | buttons::SPAWN_POST_LEFT
            | buttons::SPAWN_POST_RIGHT;
        const SCREEN: u32 = buttons::SPAWN_ACCEPT | buttons::SPAWN_BACK;
        // Issue #28: a live slot's class screen reads the screen bits too.
        let mask = if self.spawn_screens || self.spawn_stage.contains(&SpawnStage::Alive) {
            CLASS | POST | SCREEN
        } else {
            CLASS | POST
        };
        for s in 0..self.players.len() {
            // A pointer pick lands before this pad's accept reads it.
            if let Some(pick) = pads.get(s).and_then(|p| p.pick) {
                self.spawn_screen_pick(s, pick);
            }
            let held = pads.get(s).map_or(0, |p| p.buttons);
            let bits = held & mask;
            let rose = bits & !self.prev_spawn_bits[s];
            self.prev_spawn_bits[s] = bits;
            let alive_screen = self.spawn_stage[s] == SpawnStage::Alive;
            let carousel =
                alive_screen || (self.spawn_screens && self.spawn_stage[s] == SpawnStage::Class);
            if rose == 0 && !carousel {
                continue;
            }
            let unit = self.players[s].and_then(|h| self.units.get(h.index as usize));
            match unit {
                // Alive: no spawn screen is up, so the bits do nothing -
                // unless the slot opened the class screen at a post (#28).
                Some(u) if u.alive && !alive_screen => continue,
                _ => {}
            }
            let team = unit.map_or(0, |u| u.team);
            let body = unit.map(|u| u.soldier.pos);
            if carousel {
                // The step runs every update on the HELD push, before the
                // accept (`FUN_00398000` B2:393025-393027, then its X).
                self.class_carousel_step(s, team, bits);
                if rose == 0 {
                    continue;
                }
            }
            if self.spawn_screens || alive_screen {
                self.spawn_screen_input(s, team, body, bits, rose, held);
                continue;
            }
            if rose & POST != 0 {
                self.spawn_post_push(s, team, body, bits);
            }
            if rose & CLASS != 0 {
                self.move_spawn_class(s, team, rose & buttons::SPAWN_CLASS_NEXT != 0);
            }
        }
    }

    /// PR #102's mouse pick for slot `s` ([`PadState::pick`]): a side row on
    /// the side screen, a post on the spawn map that is one of the slot's
    /// team's spawn posts this tick, or (issue #128) a class the class screen
    /// shows the slot. Elsewhere it does nothing. The pick selects only; the
    /// click that spawns adds the pad's `SPAWN_ACCEPT`.
    fn spawn_screen_pick(&mut self, s: usize, pick: ScreenPick) {
        match self.spawn_stage[s] {
            SpawnStage::Side => {
                if let Some(side) = pick.side() {
                    self.side_choice[s] = side;
                }
            }
            SpawnStage::Map => {
                let Some(post) = pick.spawn_post() else {
                    return;
                };
                let team = self.players[s]
                    .and_then(|h| self.units.get(h.index as usize))
                    .map_or(0, |u| u.team);
                if self.player_spawn_posts(team).iter().any(|q| q.0 == post) {
                    self.spawn_post_choice[s] = Some(post);
                }
            }
            SpawnStage::Class | SpawnStage::Alive => {
                let ScreenPick::Class(class) = pick else {
                    return;
                };
                let team = self.players[s]
                    .and_then(|h| self.units.get(h.index as usize))
                    .map_or(0, |u| u.team);
                if self.spawn_class_available(s, team, usize::from(class)) {
                    self.spawn_choice[s] = class;
                }
            }
            SpawnStage::Accepted => {}
        }
    }

    /// Card SSELA: one tick's rising bits `rose` (held: `bits`, the whole pad
    /// `held`) on the screen slot `s` has up, the PS2's table
    /// (re-spawn-flow §1-§4): X accepts (side -> map; map -> class only with
    /// a post selected; class -> the spawn, this same tick), Triangle backs
    /// only on the class screen, and only while X is not rising. Side: Up /
    /// Down over team 1, team 2, Auto Assign. Map: the post push. Class:
    /// D-pad Left = next class, Right = previous (the PS2's carousel), and
    /// `SPAWN_CLASS_NEXT` / `PREV` as before.
    fn spawn_screen_input(
        &mut self,
        s: usize,
        team: u8,
        body: Option<Vec3>,
        bits: u32,
        rose: u32,
        held: u32,
    ) {
        let accept = rose & buttons::SPAWN_ACCEPT != 0;
        let back = rose & buttons::SPAWN_BACK != 0;
        match self.spawn_stage[s] {
            SpawnStage::Side if accept => {
                // Named deviation (re-spawn-flow §9, reversible): the PS2
                // offline keeps team 1 on Auto Assign; the port flips the
                // PS2's own coin (`FUN_0036fc40`: `((LCG >> 16) & 1) + 1`)
                // on the sim's LCG, as the maintainer asked for "a side (or random)".
                let team = match self.side_choice[s] {
                    SideChoice::Team1 => 0,
                    SideChoice::Team2 => 1,
                    SideChoice::Auto => ((self.lcg.step() >> 16) & 1) as u8,
                };
                if let Some(h) = self.players[s] {
                    let u = &mut self.units[h.index as usize];
                    u.team = team;
                    u.spec.team = team;
                }
                self.open_spawn_map(s, team);
            }
            SpawnStage::Side => {
                let step = i32::from(rose & buttons::SPAWN_POST_DOWN != 0)
                    - i32::from(rose & buttons::SPAWN_POST_UP != 0);
                self.side_choice[s] = self.side_choice[s].moved(step);
            }
            SpawnStage::Map if accept => {
                if self.spawn_post_selected(s).is_some() {
                    self.spawn_stage[s] = SpawnStage::Class;
                    // The hero's owner finds the hero chosen (FUN_00396a00
                    // selects its row on entry). The PS2 leaves any class
                    // his to pick; `[ours]` (2026-11-19) the hero is his only
                    // row ([`Sim::hero_locked`]) once he accepted - an owner
                    // who died during the offer still sees every class.
                    if let Some(hero) = self.owned_hero_class(s, team) {
                        self.spawn_choice[s] = hero;
                    }
                    // The arm is shared with the map's push (`SD+0x25`,
                    // `FUN_0039a058`): a push held into the class screen
                    // steps only after it is let go.
                    self.class_carousel[s].armed = bits & CAROUSEL != 0;
                }
            }
            SpawnStage::Map => {
                const POST: u32 = buttons::SPAWN_POST_UP
                    | buttons::SPAWN_POST_DOWN
                    | buttons::SPAWN_POST_LEFT
                    | buttons::SPAWN_POST_RIGHT;
                if rose & POST != 0 {
                    self.spawn_post_push(s, team, body, bits);
                }
            }
            SpawnStage::Class if accept => {
                let Some(h) = self.players[s] else {
                    return;
                };
                // A refused class plays the back sound and stays
                // (`FUN_00398000`, B2:393070-393077).
                let n = self.classes[usize::from(team.min(1))].len();
                let c = usize::from(self.spawn_choice[s]).min(n.saturating_sub(1));
                if self.class_refusal(s, team, c).is_some() {
                    return;
                }
                let i = h.index as usize;
                self.respawn_slot(i);
                if self.units[i].alive {
                    self.spawn_stage[s] = SpawnStage::Accepted;
                    // The X that spawned it is not the new soldier's jump.
                    self.units[i].soldier.set_prev_buttons(held);
                }
            }
            SpawnStage::Class if back => {
                if !self.battle.script_rules || self.player_spawn_posts(team).len() > 1 {
                    self.spawn_stage[s] = SpawnStage::Map;
                }
            }
            // The carousel steps in `class_carousel_step`, every tick.
            SpawnStage::Class => {}
            // Issue #28, the PS2's state 4: X accepts as on the class screen
            // (`B2:393063-393132`), Triangle goes back to play (`B2:393175`).
            SpawnStage::Alive if accept => self.class_change_accept(s, team, held),
            SpawnStage::Alive if back => self.class_change_close(s, held),
            SpawnStage::Alive => {}
            SpawnStage::Accepted => {}
        }
    }

    /// Card SSELB: one update of slot `s`'s class carousel on the class
    /// screen, `bits` held (the PS2's `FUN_00399dd8`, re-spawn-flow §4.1):
    /// D-pad Left / `SPAWN_CLASS_NEXT` = the next class, Right / `PREV` = the
    /// previous, wrapping; a push steps once (re-armed when let go), never
    /// while the line-up slides, and a push held through the slide steps
    /// again as it ends. Then the slide advances (`FUN_0039a980`, run only
    /// on the class screen, so a slide left by Back resumes on return).
    fn class_carousel_step(&mut self, s: usize, team: u8, bits: u32) {
        let next = bits & (buttons::SPAWN_CLASS_NEXT | buttons::SPAWN_POST_LEFT) != 0;
        let prev = bits & CAROUSEL != 0 && !next;
        if let Some(class) = self.spawn_class_choice(s, team) {
            self.spawn_choice[s] = class as u8;
        }
        let mut k = self.class_carousel[s];
        if k.armed {
            // Let go: re-armed (B2:393680-393682).
            if !(next || prev) {
                k.armed = false;
            }
        } else if (next || prev) && k.slide == 0 {
            self.move_spawn_class(s, team, next);
            k.armed = true;
            k.slide = CLASS_SLIDE_TICKS;
        }
        k.slide = k.slide.saturating_sub(1);
        self.class_carousel[s] = k;
    }

    /// Classes shown to this member. BF2 0x0039a888/0x00399dd8 exposes
    /// the hero row only to the team's current hero owner.
    pub fn spawn_class_indices(&self, s: usize, team: u8) -> Vec<usize> {
        (0..self.classes[usize::from(team.min(1))].len())
            .filter(|&class| self.spawn_class_available(s, team, class))
            .collect()
    }

    /// Class membership, shared by the carousel, UI and unforced respawn.
    /// Ordinary unlock costs remain the separate confirmation refusal.
    pub fn is_class_enabled(&self, team: u8, class: usize) -> bool {
        let t = usize::from(team.min(1));
        if class >= self.classes[t].len() {
            return false;
        }
        self.class_enabled[t].get(class).copied().unwrap_or(true)
    }

    pub fn set_class_enabled(&mut self, team: u8, class: usize, enabled: bool) {
        let t = usize::from(team.min(1));
        if class >= self.classes[t].len() {
            return;
        }
        if self.class_enabled[t].len() < self.classes[t].len() {
            self.class_enabled[t].resize(self.classes[t].len(), true);
        }
        self.class_enabled[t][class] = enabled;
    }

    pub fn set_ai_spawn_allowed(&mut self, team: u8, allow: bool) {
        self.ai_spawn_allowed[usize::from(team.min(1))] = allow;
    }

    pub fn spawn_class_available(&self, s: usize, team: u8, class: usize) -> bool {
        if let Some((len, hero)) = self.test_rosters[usize::from(team.min(1))] {
            if class >= len
                || (hero.map(usize::from) == Some(class)
                    && self.hero_class(team).map(usize::from) != Some(class))
            {
                return false;
            }
        }
        if class >= self.classes[usize::from(team.min(1))].len()
            || !self.is_class_enabled(team, class)
        {
            return false;
        }
        if self.hero_class(team).map(usize::from) != Some(class) {
            // `[ours]` (2026-11-19): the hero's owner plays only the hero.
            return self.locked_hero_class(s, team).is_none();
        }
        let Some(member) = self.players.get(s).copied().flatten() else {
            return false;
        };
        self.units
            .get(member.index as usize)
            .is_some_and(|u| u.gen == member.gen && u.team == team)
            && self.heroes.as_ref().is_some_and(|heroes| {
                let state = &heroes.teams[usize::from(team)];
                state.unlocked && state.owner == Some(member.index)
            })
    }

    /// The selected raw class index, falling back to the first visible row
    /// if the old hero reservation ended or a mission's table shrank.
    pub fn spawn_class_choice(&self, s: usize, team: u8) -> Option<usize> {
        let n = self.classes[usize::from(team.min(1))].len();
        let c =
            usize::from(self.spawn_choice.get(s).copied().unwrap_or(0)).min(n.saturating_sub(1));
        if self.spawn_class_available(s, team, c) {
            Some(c)
        } else {
            (0..n).find(|&class| self.spawn_class_available(s, team, class))
        }
    }

    fn move_spawn_class(&mut self, s: usize, team: u8, next: bool) {
        let classes = self.spawn_class_indices(s, team);
        if classes.is_empty() {
            return;
        }
        let selected = self.spawn_class_choice(s, team);
        let c = classes
            .iter()
            .position(|&c| Some(c) == selected)
            .unwrap_or(0);
        let pick = if next {
            (c + 1) % classes.len()
        } else {
            (c + classes.len() - 1) % classes.len()
        };
        self.spawn_choice[s] = classes[pick] as u8;
    }

    /// Card SSELB: player slot `s`'s points ([`Sim::spawn_points`]).
    pub fn set_spawn_points(&mut self, s: usize, points: i32) {
        if self.spawn_points.len() <= s {
            self.spawn_points.resize(s + 1, 0);
        }
        self.spawn_points[s] = points;
    }

    /// Card UNLK3: player slot `s`'s cost of each of `team`'s classes
    /// ([`Sim::spawn_costs`]).
    pub fn set_spawn_costs(&mut self, s: usize, team: u8, costs: Vec<u32>) {
        if self.spawn_costs.len() <= s {
            self.spawn_costs.resize(s + 1, Default::default());
        }
        self.spawn_costs[s][usize::from(team.min(1))] = costs;
    }

    /// Player slot `s`'s cost of `team`'s class `class`: its career's
    /// ([`Sim::spawn_costs`]), else the class's `unlock_points`.
    pub fn spawn_cost(&self, s: usize, team: u8, class: usize) -> u32 {
        let own = self.classes[usize::from(team.min(1))]
            .get(class)
            .map_or(0, |c| c.unlock_points);
        self.spawn_costs
            .get(s)
            .and_then(|t| t[usize::from(team.min(1))].get(class))
            .copied()
            .unwrap_or(own)
    }

    /// How many of `team`'s units are on the field in class `class` (the
    /// panel's "Unit Count", `FUN_0036f538`: members with a live unit).
    pub fn class_count(&self, team: u8, class: usize) -> u32 {
        self.units
            .iter()
            .filter(|u| u.alive && u.team == team && usize::from(u.spec.class) == class)
            .count() as u32
    }

    /// Card SSELB: whether the class screen refuses player slot `s` class
    /// `class` of `team`, as the PS2's `FUN_00364290` does
    /// (`analysis/re-spawn-flow.md` §4.3): under the class's
    /// `PointsToUnlock` with the slot's [`Sim::spawn_points`]. Bots never ask
    /// (the PS2 checks a human only). `[ours]` (card UNLK3): the points test
    /// reads the slot's career cost ([`Sim::spawn_cost`]). `[ours]`
    /// (2026-10-29): no "too many" test - the PS2 refuses an unlock class
    /// whose team fields its max. Conquest retains that deviation here;
    /// Hero Assault separately enforces bot class maxima in `assault_class`.
    pub fn class_refusal(&self, s: usize, team: u8, class: usize) -> Option<ClassRefusal> {
        let hero = self.hero_class(team).map(usize::from) == Some(class);
        if !self.spawn_class_available(s, team, class) {
            if hero {
                return Some(ClassRefusal::HeroUnavailable);
            }
            if self.locked_hero_class(s, team).is_some() {
                return Some(ClassRefusal::HeroLocked);
            }
        }
        // The owned hero is never refused for points: the offer is its
        // unlock (and the lock, once on, leaves him no other row).
        if hero && self.owned_hero_class(s, team).is_some() {
            return None;
        }
        let cost = i64::from(self.spawn_cost(s, team, class));
        let points = i64::from(self.spawn_points.get(s).copied().unwrap_or(0));
        (cost != 0 && points < cost).then(|| ClassRefusal::Points((cost - points) as u32))
    }

    /// One spawn-map push for slot `s` of `team` from the arms held in
    /// `bits` (see [`Sim::spawn_select`]).
    fn spawn_post_push(&mut self, s: usize, team: u8, body: Option<Vec3>, bits: u32) {
        let arm = |b: u32| if bits & b != 0 { 1.0 } else { 0.0 };
        let dir = Vec2::new(
            arm(buttons::SPAWN_POST_RIGHT) - arm(buttons::SPAWN_POST_LEFT),
            arm(buttons::SPAWN_POST_DOWN) - arm(buttons::SPAWN_POST_UP),
        );
        let posts = self.player_spawn_posts(team);
        let current = match self.spawn_post_choice[s] {
            Some(c) => self.keep_or_nearest_post(team, c),
            None => body.and_then(|at| nearest_post(&posts, at)),
        };
        let Some(current) = current.or_else(|| posts.first().map(|q| q.0)) else {
            return;
        };
        let Some(origin) = posts.iter().find(|q| q.0 == current).map(|q| q.1) else {
            return;
        };
        let pick = Self::pick_spawn_post(&posts, Some(current), origin, dir);
        self.spawn_post_choice[s] = Some(pick.unwrap_or(current));
    }
}

/// The post in `posts` nearest to `at` (the first on a tie).
pub(super) fn nearest_post(posts: &[(SpawnPost, Vec3)], at: Vec3) -> Option<SpawnPost> {
    posts
        .iter()
        .min_by(|a, b| {
            a.1.distance_squared(at)
                .total_cmp(&b.1.distance_squared(at))
        })
        .map(|q| q.0)
}
