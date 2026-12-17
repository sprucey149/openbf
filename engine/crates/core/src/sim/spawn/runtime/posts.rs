//! Spawn ground settling, node discovery, command walkers and spawn-post selection.

use super::screen::nearest_post;
use super::RespawnNode;
use crate::fmath::FloatExt;
use crate::sim::spawn::{walker_point, PEN_CELLS, SEAT_REACH, SPAWN_LIFT};
use crate::sim::state::Sim;
use crate::unit::{Controller, SpawnPost, Unit};
use glam::{Vec2, Vec3};

impl Sim {
    /// The floor a unit spawned at `node` stands on: the ground under the
    /// node's own height, and when there is none — a node authored under its
    /// floor (TAT1's `(-257.9, 10.6, -11.2)` is 2.06 m under the street, past
    /// the terrain's bury rule) — the ground under [`SPAWN_LIFT`] over it.
    /// Without this such a unit stood on the no-ground floor at -300 for the
    /// round (and now dies at the kill floor every time it spawns).
    ///
    /// The same when the ground under the node is another floor, OFF the
    /// playable level ([`Sim::level_at`], card LVLF): BF2 Utapau's
    /// `(-46.0, 0.0, 225.2)` is 1.01 m under its landing and 74.8 m over the
    /// sinkhole's floor, where every unit that drew the node spawned and was
    /// given up as lost 45 s later (61 of the map's 80 lost deaths in 8
    /// rounds). PROVISIONAL (ours): how the PS2 seats a spawn is not read.
    ///
    /// A post's node whose floor is a PEN stands on its seat instead
    /// ([`Sim::resolve_spawn_seats`], card LLEG).
    pub fn spawn_ground(&self, node: Vec3) -> f32 {
        match self
            .spawn_seats
            .iter()
            .find(|(n, _)| n.x == node.x && n.z == node.z)
        {
            Some(&(_, y)) => y,
            None => self.node_floor(node),
        }
    }

    pub(super) fn spawn_ground_hit(&self, node: Vec3) -> Option<f32> {
        match self
            .spawn_seats
            .iter()
            .find(|(n, _)| n.x == node.x && n.z == node.z)
        {
            Some(&(_, y)) => Some(y),
            None => self.node_floor_hit(node),
        }
    }

    /// OURS: on an authored command-post node with no walkable exit, a
    /// regular bot uses the nearest standable, connected node of that post.
    /// Preserve the original draw and retain it if no alternate is proven.
    /// trace: compare Endor Path6's chosen spawn and departure in BF2 PS2 RAM.
    pub(super) fn settle_spawn(&self, unit: &mut Unit, selected: Option<SpawnPost>) {
        let node = unit.spec.pos;
        unit.soldier.pos.y = self.spawn_ground(node);
        if unit.is_player
            || unit.controller != Controller::Ai
            || unit.team >= 2
            || unit.spec.jet
            || unit.proxy_human.is_some()
            || !self.nav_trapped.iter().any(|&trapped| trapped)
        {
            return;
        }
        if let Some((point, yaw, floor)) = self.connected_spawn_node(unit, selected) {
            unit.spec.pos = point;
            unit.spec.yaw = yaw;
            unit.soldier.pos = Vec3::new(point.x, floor, point.z);
            unit.soldier.yaw = yaw;
        }
    }

    fn connected_spawn_node(
        &self,
        unit: &Unit,
        selected: Option<SpawnPost>,
    ) -> Option<(Vec3, f32, f32)> {
        let graph = self.nav.as_ref()?;
        let mover = crate::nav::Mover::SOLDIER;
        let hub_at = |pos| crate::ai::unit_goal_hub(self, graph, mover, pos);
        let hub = hub_at(unit.soldier.pos)?;
        if !self.hub_trapped(hub) {
            return None;
        }
        let links = |hub| {
            graph.arcs.iter().enumerate().filter(move |(_, arc)| {
                arc.allows(mover) && arc.touches(hub) && graph.hub(arc.other(hub)).is_some()
            })
        };
        let walkable = |hub| links(hub).any(|(arc, _)| !self.arc_unwalkable(arc as u16, hub));
        if links(hub).next().is_none() || walkable(hub) {
            return None;
        }
        let chosen = (unit.spec.pos, unit.spec.yaw);
        let has_node = |cp: &&crate::cp::CommandPost| {
            cp.spawnable_by(unit.team) && cp.def.spawn_nodes.contains(&chosen)
        };
        let post = match selected {
            Some(SpawnPost::Post(index)) => self.cps.get(usize::from(index)).filter(has_node)?,
            Some(SpawnPost::Walker(_)) => return None,
            None => {
                // The opening wave has a flat list. Keep its pick if we
                // cannot identify a unique static post as the source.
                if self.walker_spawn_points(unit.team).contains(&chosen)
                    || self.pad_walker_spawn_points(unit.team).contains(&chosen)
                {
                    return None;
                }
                let mut posts = self.cps.iter().filter(has_node);
                let post = posts.next()?;
                if posts.next().is_some() {
                    return None;
                }
                post
            }
        };
        let mut alternatives: Vec<_> = post
            .def
            .spawn_nodes
            .iter()
            .copied()
            .filter(|&(point, _)| point != chosen.0)
            .collect();
        alternatives.sort_by(|a, b| {
            a.0.distance_squared(chosen.0)
                .total_cmp(&b.0.distance_squared(chosen.0))
        });
        alternatives.into_iter().find_map(|(point, yaw)| {
            let floor = self.spawn_ground_hit(point)?;
            let feet = Vec3::new(point.x, floor, point.z);
            let hub = hub_at(feet)?;
            let goal = graph.hub(hub)?.xz();
            let goal_floor = self.nav_floor(hub)?;
            (self.kill_floor.is_none_or(|minimum| floor >= minimum)
                && !self
                    .death_regions
                    .iter()
                    .any(|region| region.contains(feet))
                && !self.hub_trapped(hub)
                && walkable(hub)
                && self.soldier_clear(feet)
                && self.floor_path(
                    feet,
                    goal,
                    goal_floor,
                    crate::ai::ARRIVE_MIN_RADIUS,
                    crate::collision::STEP_HEIGHT,
                    crate::sim::bounds::WALL_BAND,
                    crate::sim::bounds::WALL_CELLS,
                ) == Some(true))
            .then_some((point, yaw, floor))
        })
    }

    /// Card LLEG: derive [`Sim::spawn_seats`] — for every post's spawn node
    /// whose floor is a PEN ([`Sim::floor_reach`] under [`PEN_CELLS`]: the
    /// node is inside a solid body), the lowest floor over it, within
    /// [`SEAT_REACH`], that is none. Asked when a post is added, with no
    /// vehicle on the field yet.
    ///
    /// BF1 Naboo Plains' cp3 node `(-107.2, -108.5, 63.2)` lies inside a
    /// fallen column 3 m thick: the PS2's soldier spawns ON it, at y -104.24,
    /// stands 1.5 s, walks off its end and drops to the ground (live RAM, one
    /// spawn in 464 s, `lead_tmp/lleg/ps2/nab1_soldiers.csv`); the port's
    /// stood on the ground inside the mesh and walked its walls until it was
    /// given up (384 of the map's 415 stalled windows in 8 rounds, 12 % of
    /// all 32 maps'). BF2 Mustafar's `(-66.2, 66.7, 23.1)` is inside a crate
    /// (not measured on the PS2); no other node of the 32 maps moves.
    /// PROVISIONAL (ours): the pen test and the reach — how the PS2 seats a
    /// spawn is not read.
    pub fn resolve_spawn_seats(&mut self) {
        let seats = self
            .cps
            .iter()
            .flat_map(|c| c.def.spawn_nodes.iter())
            .filter_map(|&(n, _)| self.pen_seat(n).map(|y| (n, y)))
            .collect();
        self.spawn_seats = seats;
    }

    fn pen_seat(&self, node: Vec3) -> Option<f32> {
        let y = self.node_floor(node);
        let at = |y: f32| Vec3::new(node.x, y, node.z);
        let mut over = (1..=SEAT_REACH)
            .map(|k| self.ground_under(node + Vec3::Y * k as f32, false))
            .filter(|&f| f > y + crate::collision::STEP_HEIGHT)
            .peekable();
        if over.peek().is_none() || self.floor_reach(at(y), PEN_CELLS) >= PEN_CELLS {
            return None;
        }
        let mut last = y;
        over.find(|&f| {
            let new = f > last;
            last = last.fmax(f);
            new && self.floor_reach(at(f), PEN_CELLS) >= PEN_CELLS
        })
    }

    fn node_floor(&self, node: Vec3) -> f32 {
        self.node_floor_hit(node)
            .unwrap_or(crate::collision::NO_GROUND)
    }

    fn node_floor_hit(&self, node: Vec3) -> Option<f32> {
        let lifted = || self.ground_hit_under(node + Vec3::Y * SPAWN_LIFT, false);
        let y = self.ground_hit_under(node, false).or_else(lifted)?;
        if self.level_at(Vec3::new(node.x, y, node.z)).is_off() {
            if let Some(up) = lifted() {
                if up > y && !self.level_at(Vec3::new(node.x, up, node.z)).is_off() {
                    return Some(up);
                }
            }
        }
        Some(y)
    }

    /// Where `team` may spawn: the spawn nodes of the posts it may spawn at,
    /// in post order, then the points of its live command walkers
    /// ([`Sim::walker_spawn_points`]).
    pub fn spawn_points(&self, team: u8) -> Vec<(Vec3, f32)> {
        self.team_spawn_nodes(team)
            .map(|(point, _)| point)
            .collect()
    }

    pub(super) fn team_spawn_nodes(&self, team: u8) -> impl Iterator<Item = RespawnNode> + '_ {
        self.cps
            .iter()
            .filter(move |c| c.spawnable_by(team))
            .flat_map(|c| c.def.spawn_nodes.iter().copied())
            .map(|point| (point, None))
            .chain(self.walker_spawn_nodes(team))
    }

    /// The live command vehicles `team` may spawn at, in vehicle order: a
    /// command walker or landed command flyer whose class authors spawn points
    /// and whose team is `team` — its pad's, from the spawn to the kill
    /// (re-command-walker-post §3 [O]: no ally, no capture; BF2 CommandFlyer
    /// FUN_00352cf8 / FUN_00352ee0 / FUN_00352ef0 enables its post iff
    /// `FlightPhase::Landed`). Destroyed, it is gone from here at once; the
    /// pad's next vehicle is here again.
    pub fn command_walkers(
        &self,
        team: u8,
    ) -> impl Iterator<Item = (crate::vehicle::VehicleHandle, &crate::vehicle::Vehicle)> {
        self.alive_vehicles()
            .filter(move |(_, v)| v.team == Some(team) && self.vehicle_can_spawn(v))
    }

    /// True when `v` is currently acting as a live team spawn post (a command
    /// walker or a landed command flyer with authored spawn points).
    pub fn is_command_spawn_vehicle(&self, v: &crate::vehicle::Vehicle) -> bool {
        v.alive && v.team.is_some_and(|t| t < 2) && self.vehicle_can_spawn(v)
    }

    fn vehicle_can_spawn(&self, v: &crate::vehicle::Vehicle) -> bool {
        v.health.alive()
            && !self.class_spawn_points(v.class).is_empty()
            && (v.kind != crate::vehicle::VehicleKind::Flyer
                || v.flyer.phase == crate::vehicle::flyer::FlightPhase::Landed)
    }

    /// Vehicle class `class`'s spawn points (a command walker's
    /// `WalkerParams::spawn_points` or a command flyer's
    /// `FlyerParams::spawn_points`; empty for anything else).
    pub(super) fn class_spawn_points(&self, class: u32) -> &[(Vec3, f32)] {
        if let Some(pts) = self
            .walker_params
            .get(class as usize)
            .and_then(Option::as_ref)
            .map(|p| p.spawn_points.as_slice())
            .filter(|pts| !pts.is_empty())
        {
            return pts;
        }
        self.flyer_params
            .get(class as usize)
            .and_then(Option::as_ref)
            .map_or(&[], |p| p.spawn_points.as_slice())
    }

    pub(super) fn class_spawn_sphere_centre(&self, class: u32) -> Option<Vec3> {
        self.walker_params
            .get(class as usize)
            .and_then(Option::as_ref)
            .and_then(|p| p.spawn_sphere_centre)
            .or_else(|| {
                self.flyer_params
                    .get(class as usize)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.spawn_sphere_centre)
            })
    }

    /// The spawn points of `team`'s live command walkers (card CWSP,
    /// re-command-walker-post §4 [O]): each class point through the walker's
    /// LIVE frame ([`walker_point`]). Not a `CommandPost`: nothing captures
    /// it, and BF2's bleed and all-posts rule — the port's on every map —
    /// leave it out (§7).
    pub fn walker_spawn_points(&self, team: u8) -> Vec<(Vec3, f32)> {
        self.walker_spawn_nodes(team)
            .map(|(point, _)| point)
            .collect()
    }

    fn walker_spawn_nodes(&self, team: u8) -> impl Iterator<Item = RespawnNode> + '_ {
        self.command_walkers(team).flat_map(move |(handle, v)| {
            self.class_spawn_points(v.class)
                .iter()
                .map(move |&point| (walker_point(v.pos, v.rot, point), Some(handle)))
        })
    }

    pub(super) fn respawn_post_nodes(&self, team: u8, post: Option<SpawnPost>) -> Vec<RespawnNode> {
        post.map_or_else(Vec::new, |p| {
            let walker = match p {
                SpawnPost::Walker(handle) => Some(handle),
                SpawnPost::Post(_) => None,
            };
            self.spawn_post_nodes(team, p)
                .into_iter()
                .map(|point| (point, walker))
                .collect()
        })
    }

    /// The points of the command walkers `team`'s pads are about to build —
    /// a pad of the team with no vehicle yet and a command-walker class —
    /// in the pad's own pose. For the OPENING wave only: the PS2's walker
    /// stands on its pad before the first unit spawns (BF2: the walker at
    /// 0.06 s, units from 0.9 s; §10.3), where the port's pads build on the
    /// first tick, after the wave is placed.
    pub fn pad_walker_spawn_points(&self, team: u8) -> Vec<(Vec3, f32)> {
        self.vehicle_pads
            .iter()
            .filter(|p| p.team == Some(team) && p.vehicles.is_empty() && p.wants_spawn())
            .flat_map(|p| {
                let class_def = p.def.class_for(p.team);
                let class = class_def.map_or(u32::MAX, |c| c.spec.class);
                let rot = crate::vehicle::hover::quat_y(-p.def.yaw);
                let pos = match class_def.and_then(|c| c.landed_height) {
                    Some(lh) => self.pad_flyer_spawn_pos(p.def.pos, lh),
                    None => p.def.pos,
                };
                self.class_spawn_points(class)
                    .iter()
                    .map(move |&pt| walker_point(pos, rot, pt))
            })
            .collect()
    }

    /// The posts `team` may spawn at, each with its weight in a bot's draw
    /// (card BSPN): its command posts in post order, then its live command
    /// walkers in vehicle order — to the PS2 a walker's post is a post like
    /// any other, constructed with the default weight
    /// (re-command-walker-post §2, §6 [O]).
    pub fn spawn_posts(&self, team: u8) -> Vec<(SpawnPost, f32)> {
        let mut posts: Vec<(SpawnPost, f32)> = self
            .cps
            .iter()
            .enumerate()
            .filter(|(_, c)| c.spawnable_by(team))
            .map(|(i, c)| (SpawnPost::Post(i as u16), c.ai_spawn_weight))
            .collect();
        posts.extend(
            self.command_walkers(team)
                .map(|(h, _)| (SpawnPost::Walker(h), crate::cp::AI_SPAWN_WEIGHT_DEFAULT)),
        );
        posts
    }

    /// Post `post`'s spawn nodes for `team`: a command post's own, or a live
    /// command walker's class points through its live frame. Empty when the
    /// team may not (or no longer) spawn there.
    pub fn spawn_post_nodes(&self, team: u8, post: SpawnPost) -> Vec<(Vec3, f32)> {
        match post {
            SpawnPost::Post(i) => self
                .cps
                .get(usize::from(i))
                .filter(|c| c.spawnable_by(team))
                .map_or_else(Vec::new, |c| c.def.spawn_nodes.clone()),
            SpawnPost::Walker(h) => self
                .command_walkers(team)
                .find(|(w, _)| *w == h)
                .map_or_else(Vec::new, |(_, v)| {
                    self.class_spawn_points(v.class)
                        .iter()
                        .map(|&p| walker_point(v.pos, v.rot, p))
                        .collect()
                }),
        }
    }

    /// One draw of a post for a bot of `team`, as BF2's `FUN_002e7240`
    /// (re-command-walker-post §6 [O]): with S the sum of the eligible
    /// posts' weights, `r = uniform(0, S − 1)` and the first post in list
    /// order at which the running subtraction of the weights reaches ≤ 0.
    /// `None` when the team has no post or every weight is 0. BF1's draw
    /// (`FUN_00261e80`) is uniform over the same list; with BF1's equal
    /// weights this rule is that to within 1 part in S − 1, and like BF1's
    /// it takes no draw when there is one post. OURS #171 parity rows
    /// (`game::layout::CONQUEST_PARITY` `SpawnWeight`) set unequal weights on
    /// some BF1 maps, so the draw is weighted there.
    pub fn draw_spawn_post(&mut self, team: u8) -> Option<SpawnPost> {
        let posts = self.spawn_posts(team);
        let total: f32 = posts.iter().map(|p| p.1).sum();
        if total <= 0.0 {
            return None;
        }
        if let [(only, _)] = posts[..] {
            return Some(only);
        }
        let mut r = self.lcg.uniform(0.0, total - 1.0);
        for &(post, w) in &posts {
            r -= w;
            if r <= 0.0 {
                return Some(post);
            }
        }
        posts.iter().rev().find(|p| p.1 > 0.0).map(|p| p.0)
    }

    /// Dead bot `i`'s post for its next life (card BSPN;
    /// re-command-walker-post §6 [O]): the one it already drew while its
    /// team may still spawn there (the post not captured, the walker alive),
    /// else a fresh draw. Called from the respawn loop once the unit's timer
    /// has run out, so the draw falls where the PS2's does — at the end of
    /// the respawn delay — and is kept through the wave and alive-cap waits.
    pub(in crate::sim) fn keep_or_draw_spawn_post(&mut self, i: usize) -> Option<SpawnPost> {
        let team = self.units[i].team;
        let kept = self.units[i]
            .spawn_post
            .filter(|&p| self.spawn_posts(team).iter().any(|q| q.0 == p));
        let post = kept.or_else(|| self.draw_spawn_post(team));
        self.units[i].spawn_post = post;
        post
    }

    /// The posts a HUMAN of `team` may take on the spawn map, with where each
    /// is now (card SPSEL): [`Sim::spawn_posts`]' list, in its order, less a
    /// post with no spawn node for the team — the PS2's `CanTeamSpawnAt` needs
    /// a SpawnPath or class spawn points (re-command-walker-post §3 [O]), and
    /// BF2 Hoth's spawn map skips the one team post without either
    /// (`lead_tmp/spsel/fit_dir.py`). A walker's position is its live one.
    pub fn player_spawn_posts(&self, team: u8) -> Vec<(SpawnPost, Vec3)> {
        let all: Vec<(SpawnPost, Vec3)> = self
            .spawn_posts(team)
            .into_iter()
            .filter(|&(p, _)| !self.spawn_post_nodes(team, p).is_empty())
            .filter_map(|(p, _)| Some((p, self.spawn_post_pos(p)?)))
            .collect();
        let visible: Vec<(SpawnPost, Vec3)> = all
            .iter()
            .copied()
            .filter(|&(p, _)| match p {
                SpawnPost::Post(i) => self
                    .cps
                    .get(usize::from(i))
                    .is_some_and(|cp| !cp.killed && cp.visible),
                SpawnPost::Walker(_) => true,
            })
            .collect();
        if visible.is_empty() {
            all
        } else {
            visible
        }
    }

    /// Where post `post` is: a command post's own position, a command
    /// walker's live one (its slot's last while the slot is not yet re-used,
    /// so a walker that just died still has a place to be nearest to).
    pub fn spawn_post_pos(&self, post: SpawnPost) -> Option<Vec3> {
        match post {
            SpawnPost::Post(i) => self.cps.get(usize::from(i)).map(|c| c.def.pos),
            SpawnPost::Walker(h) => self
                .vehicles
                .get(h.index as usize)
                .filter(|v| v.gen == h.gen)
                .map(|v| v.pos),
        }
    }

    /// The spawn map's pick, both games (B2 `FUN_0039a058`, B1
    /// `FUN_002e03b0`; re-command-walker-post §5 [O]): from post `from` at
    /// `origin`, over every other post in `posts`, a candidate needs a
    /// positive projection `along` on the push `dir` (a world xz direction,
    /// normalised here); the lowest `along + 0.25 × perp²` wins. `None` when
    /// no post is ahead: the caller keeps its selection.
    pub fn pick_spawn_post(
        posts: &[(SpawnPost, Vec3)],
        from: Option<SpawnPost>,
        origin: Vec3,
        dir: Vec2,
    ) -> Option<SpawnPost> {
        let d = dir.normalize_or_zero();
        if d == Vec2::ZERO {
            return None;
        }
        let mut best = None;
        let mut best_v = f32::INFINITY;
        for &(p, pos) in posts {
            if Some(p) == from {
                continue;
            }
            let off = Vec2::new(pos.x - origin.x, pos.z - origin.z);
            let along = off.dot(d);
            if along <= 0.0 {
                continue;
            }
            let v = along + 0.25 * (off - d * along).length_squared();
            if v < best_v {
                best_v = v;
                best = Some(p);
            }
        }
        best
    }

    /// A human's post for the next life (B2 `FUN_0036ca08`, B1
    /// `FUN_002ac6f0`; re-command-walker-post §6 [O]): `chosen` while the team
    /// may still spawn there, else the eligible post nearest to where
    /// `chosen` is (a captured post's own place, a dead walker's last). With
    /// no place for `chosen` at all, the list's first post — the PS2 takes its
    /// own default pick there (`FUN_0035b6f8`, not traced: PROVISIONAL).
    /// `None` when the team has no post.
    pub fn keep_or_nearest_post(&self, team: u8, chosen: SpawnPost) -> Option<SpawnPost> {
        let posts = self.player_spawn_posts(team);
        if posts.iter().any(|q| q.0 == chosen) {
            return Some(chosen);
        }
        let Some(at) = self.spawn_post_pos(chosen) else {
            return posts.first().map(|q| q.0);
        };
        nearest_post(&posts, at)
    }

    /// Slot `slot`'s spawn-map selection as the next respawn would take it:
    /// its pick through keep-or-nearest; `None` while it has never picked
    /// (the respawn then draws from every post's nodes).
    pub fn spawn_post_selected(&self, slot: usize) -> Option<SpawnPost> {
        let chosen = self.spawn_post_choice.get(slot).copied().flatten()?;
        let team = self.players.get(slot).copied().flatten().map_or(0, |h| {
            self.units.get(h.index as usize).map_or(0, |u| u.team)
        });
        self.keep_or_nearest_post(team, chosen)
    }
}
