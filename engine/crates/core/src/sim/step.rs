//! [`Sim::step`] itself — one fixed tick, in the order `sim.rs`'s module
//! header lists — and `separate_units`, its step 3b. The helpers the other
//! stages call live with the feature they serve (`spawn`, `input`, `combat`,
//! `round`). The tick's larger phases are in sibling files, called in the
//! same order: the thinks and their write-back (`step/think.rs`; WGCAL/WGOUT
//! publish BF1 wait-start and departure calls after all AI write-backs), each
//! unit's movement and wall pass (`step/movement.rs`), and the fire with the
//! AI's spread multiplier and the fairness rule (`step/fire.rs`). A human's
//! shot (card AIMA, `re-aim-assist.md` §10.2: from the fire point at what the
//! aim ray hits, `Sim::aim_hit`) is in `step/aim.rs`. Their tests are in
//! `step/tests.rs` and `step/tests/`.

use super::input::{buttons, PadState};
use super::state::{Call, DeathCause, Event, Sim};
use crate::ai;
use crate::collision::{Capsule, AIR_STEP, STEP_HEIGHT};
use crate::fmath::FloatExt;
use crate::soldier::Stance;
use crate::unit::Controller;
use crate::{TICK_DT, TICK_HZ};
use glam::Vec3;

mod aim;
mod fire;
mod footprints;
mod movement;
mod think;
#[cfg(test)]
pub use aim::SCOPE_AIM_LENGTH;
pub(super) use think::TickScratch;

const FLYER_OWN_DECAY: f32 = 0.5;

fn resolve_soldier_walls(
    collision: &crate::collision::CollisionWorld,
    soldier: &mut crate::soldier::Soldier,
    from: Capsule,
    mut to: Capsule,
    in_air: bool,
) -> Vec3 {
    if collision.is_empty() {
        return Vec3::ZERO;
    }
    if let Some((t, normal)) = collision.ceiling_sweep(&from, &to) {
        let delta = to.base - from.base;
        let rest = delta * (1.0 - t);
        let slide = rest - normal * rest.dot(normal).fmin(0.0);
        soldier.pos = from.base + delta * t + slide;
        let into = soldier.vel.dot(normal);
        soldier.vel -= normal * into.fmin(0.0);
        to.base = soldier.pos;
    }
    // A jump rising into a slope can cross it before the downward floor
    // probe has risen above it. Use the approach segment to distinguish a
    // ramp in the way from an already overhead deck. OURS: a foot ray
    // approximates the original lower sphere contact (BF1 FUN_00163658).
    // trace: the original BF1 Bespin tunnel-to-platform jump.
    if in_air && soldier.stance == Stance::Jump && soldier.vel.y > 0.0 {
        let delta = to.base - from.base;
        let length = delta.length();
        if delta.x != 0.0 || delta.z != 0.0 {
            let start = from.base + Vec3::Y * crate::soldier::FLOOR_CONTACT_GAP;
            if let Some(hit) = collision.ray_with(
                start,
                delta / length,
                length,
                crate::collision::Layers::SOLDIER,
                crate::collision::HullFilter::Static,
            ) {
                let n = hit.normal;
                let approach = soldier.vel.dot(n);
                if n.y > crate::soldier::FLOOR_MIN_NY && n.y < 1.0 && approach < 0.0 {
                    let t = hit.t / length;
                    let rest = delta * (1.0 - t);
                    soldier.pos = start + delta * t + rest - n * rest.dot(n).fmin(0.0);
                    soldier.vel -= n * approach;
                    to.base = soldier.pos;
                }
            }
        }
    }
    let drop = if in_air { STEP_HEIGHT - AIR_STEP } else { 0.0 };
    let low = |c: Capsule| Capsule {
        base: c.base - Vec3::Y * drop,
        height: c.height + drop,
        ..c
    };
    let push = collision.push_out_soldier_from(&low(from), &low(to));
    soldier.pos += push;
    let len = (push.x * push.x + push.z * push.z).sqrt();
    if len > 0.0 {
        let (nx, nz) = (push.x / len, push.z / len);
        let v = &mut soldier.vel;
        let into = v.x * nx + v.z * nz;
        if into < 0.0 {
            v.x -= into * nx;
            v.z -= into * nz;
        }
    }
    push
}

impl Sim {
    /// OURS: recover a pinned soldier whose standing capsule straddles an
    /// authored floor overlay while its feet are on the uncut terrain beneath.
    /// measure: original BF2 Yavin Bazaar floor and pinned recovery (#108).
    fn embedded_floor(&self, u: &crate::unit::Unit) -> Option<Vec3> {
        let s = &u.soldier;
        let pos = s.pos;
        if !u.ai.lost.is_some_and(|l| l.pinned && l.since == self.tick)
            || u.controller != Controller::Ai
            || !u.alive
            || u.mount.is_some()
            || u.droideka.is_some()
            || !s.grounded
            || s.stance != Stance::Stand
            || u.wall_push.length_squared() <= ai::HULL_PUSH_MIN * ai::HULL_PUSH_MIN
            || self.collision.is_cut(pos)
        {
            return None;
        }
        let terrain = self.heightfield.as_ref()?.height_at(pos.x, pos.z);
        if (terrain - pos.y).abs() > STEP_HEIGHT {
            return None;
        }
        let mut cap = u.capsule();
        let head_centre = pos + Vec3::Y * (cap.height - cap.radius);
        let (y, normal) = self.collision.ray_down_with(
            head_centre,
            head_centre.y - pos.y - STEP_HEIGHT,
            crate::collision::HullFilter::Static,
        )?;
        if normal.y < self.ground_rules.climb_min_ny() {
            return None;
        }
        cap.base.y = y;
        let p = cap.base;
        let above = Capsule {
            base: p + Vec3::Y * STEP_HEIGHT,
            ..cap
        };
        if self.level_at(p) != super::Level::On
            || self.death_regions.iter().any(|r| r.contains(p))
            || self.shut_in_solid(cap.center()).is_some()
            || self.collision.ceiling_sweep(&cap, &above).is_some()
            || self
                .collision
                .push_out_soldier_from(&cap, &cap)
                .length_squared()
                > ai::HULL_PUSH_MIN * ai::HULL_PUSH_MIN
        {
            return None;
        }
        Some(p)
    }

    /// OURS: retain the approach side if the wall pass pushes a descending
    /// jet bot inside the marked hall. The floor pass still resolves the fall.
    /// measure: the Coruscant hall landing and subsequent H12 route (#108).
    fn keep_jet_landing_side(&mut self, i: usize, from: Capsule) {
        let Some(instance) = self.nav.as_ref().and_then(|g| g.jet_landing_wall) else {
            return;
        };
        let u = &self.units[i];
        let s = &u.soldier;
        if !u.alive
            || u.controller != Controller::Ai
            || !matches!(s.stance, Stance::Jet | Stance::Hover)
            || s.grounded
            || s.vel.y >= 0.0
            || u.wall_push.length_squared() <= from.radius * from.radius
        {
            return;
        }
        let closed = |p| self.shut_in_solid(p + Vec3::Y * ai::SHUT_PROBE_UP);
        let Some(body) = closed(s.pos) else { return };
        let approach = from.base.with_y(s.pos.y);
        if self.collision.bodies()[body].instance != Some(instance) || closed(approach).is_some() {
            return;
        }
        self.keep_approach_side(i, approach);
    }

    /// OURS: retain the approach side if the wall pass pushes a foot bot into
    /// a marked prop. measure: BF2 Docks and BF1 Endor phase replays (#108).
    fn keep_solid_approach_side(&mut self, i: usize, from: Capsule) {
        let Some(g) = self
            .nav
            .as_ref()
            .filter(|g| !g.wall_approach_props.is_empty())
        else {
            return;
        };
        let u = &self.units[i];
        let s = &u.soldier;
        if !u.alive
            || u.controller != Controller::Ai
            || u.droideka.is_some()
            || u.wall_push.length_squared() < crate::fmath::square(ai::HULL_PUSH_MIN)
        {
            return;
        }
        let closed = |p| self.shut_in_solid(p + Vec3::Y * ai::SHUT_PROBE_UP);
        let Some(body) = closed(s.pos) else { return };
        let approach = from.base.with_y(s.pos.y);
        if !self.collision.bodies()[body]
            .instance
            .is_some_and(|id| g.wall_approach_props.contains(&id))
            || closed(approach).is_some()
        {
            return;
        }
        self.keep_approach_side(i, approach);
    }

    fn keep_approach_side(&mut self, i: usize, approach: Vec3) {
        let u = &mut self.units[i];
        let push = approach - u.soldier.pos;
        u.soldier.pos = approach;
        u.wall_push += push;
        let normal = push.normalize_or_zero();
        u.soldier.vel -= normal * u.soldier.vel.dot(normal).fmin(0.0);
    }

    fn keep_floor_seam_side(&mut self, i: usize, from: Capsule, seam: crate::nav::FloorSeam) {
        let unit = &self.units[i];
        let to = unit.soldier.pos;
        let across = (to - from.base).dot(seam.inward);
        if unit.controller != Controller::Ai
            || unit.soldier.stance != Stance::Stand
            || across >= 0.0
            || !seam.bounds.min.cmple(from.base).all()
            || !from.base.cmple(seam.bounds.max).all()
        {
            return;
        }
        let low = from.base.y - STEP_HEIGHT;
        if self.ground_point_under(to, false) >= low || self.ground_under(from.base, false) < low {
            return;
        }
        let along = to - seam.inward * across;
        let step = (along - from.base).with_y(0.0);
        let safe = self.ground_point_under(along, false) >= low
            && self
                .collision
                .wall_sweep(&from.stepped(), step, step.length())
                .is_none();
        let feet = if safe { along } else { from.base.with_y(to.y) };
        self.keep_approach_side(i, feet);
    }

    /// Preview a walking approach and its first substantial landing. The
    /// real bot will still walk and fall with the ordinary movement rules.
    pub(crate) fn recovery_descent(&self, u: &crate::unit::Unit, dir: Vec3) -> Option<Vec3> {
        self.preview_recovery_walk(u, dir, true, None, None)
    }

    pub(crate) fn preview_recovery_walk(
        &self,
        u: &crate::unit::Unit,
        dir: Vec3,
        descent: bool,
        exit: Option<Vec3>,
        jump_at: Option<u16>,
    ) -> Option<Vec3> {
        let mut s = u.soldier.clone();
        let start = s.pos;
        let mut last_floor = start.y;
        let (sy, cy) = crate::fmath::sin_cos(s.yaw);
        let mut pad = PadState {
            lx: PadState::quantize(dir.x * cy - dir.z * sy),
            ly: PadState::quantize(-dir.x * sy - dir.z * cy),
            ..PadState::default()
        };
        let capsule = |s: &crate::soldier::Soldier| Capsule {
            base: s.pos,
            height: crate::unit::capsule_height(s.stance),
            radius: crate::unit::SOLDIER_RADIUS,
        };
        // OURS: use the existing recovery window to bound each preview.
        // measure: shelf descents and worst preview cost in the recovery sweep.
        let ticks = if exit.is_some() {
            // OURS: allow the marked walk to finish past the first clear floor.
            // measure: Theed's lower street and the Harbor shelf descent (#108).
            3 * ai::STUCK_WINDOW
        } else if descent {
            ai::STUCK_WINDOW
        } else {
            // The under-deck support takes longer to pass than a shelf edge.
            2 * ai::STUCK_WINDOW
        };
        for tick in 0..ticks {
            let grounded = s.grounded;
            if grounded {
                last_floor = s.pos.y;
            }
            let from = capsule(&s);
            pad.buttons = if jump_at == Some(tick) {
                super::buttons::JUMP
            } else {
                0
            };
            s.step(TICK_DT, &pad, &u.consts, self.ground_rules);
            let in_air = !s.grounded && s.stance.airborne();
            let to = capsule(&s);
            resolve_soldier_walls(&self.collision, &mut s, from, to, in_air);
            let rising = jump_at.is_some() && s.stance == Stance::Jump && s.vel.y > 0.0;
            let (mut fy, mut n) = self.ground_under_n(s.pos, rising, from.base.y);
            if in_air && n.y <= crate::soldier::FLOOR_MIN_NY && fy > s.pos.y + AIR_STEP {
                (fy, n) = self.ground_under_falling(s.pos, from.base.y);
            }
            let vy = s.vel.y;
            let landing_damage = super::landing::damage(&u.consts, s.vel, n, s.yaw);
            s.resolve_ground(TICK_DT, fy, n, from.base.y, self.ground_rules);
            let (lift, radius) = super::soldier_blast_sphere(s.stance);
            let centre = s.pos + Vec3::Y * lift;
            if (!grounded && s.grounded && landing_damage >= u.health.cur)
                || self.kill_floor.is_some_and(|floor| s.pos.y < floor)
                || self.death_regions.iter().any(|r| r.contains(s.pos))
                || self
                    .damage_regions
                    .iter()
                    .any(|r| r.region.touches_sphere(centre, radius))
            {
                return None;
            }
            // Measure a brief loss of contact from the latest floor on a slope.
            if !descent
                && jump_at.is_none()
                && !s.grounded
                && (s.pos.y - last_floor).abs() > STEP_HEIGHT
            {
                return None;
            }
            if descent
                && !grounded
                && s.grounded
                && start.y - s.pos.y > super::bounds::RETURN_STEP_DOWN
            {
                if self.lands_under_the_map(s.pos, vy)
                    || self.level_at(s.pos) != super::Level::On
                    || n.y < self.ground_rules.climb_min_ny()
                {
                    return None;
                }
                if exit.is_none() {
                    return Some(s.pos);
                }
            }
            if exit.is_some_and(|p| {
                p.distance_squared(s.pos) <= crate::fmath::square(ai::RETURN_ARRIVE)
            }) && s.grounded
                && self.level_at(s.pos) == super::Level::On
                && self.soldier_clear(s.pos)
            {
                return Some(s.pos);
            }
        }
        (exit.is_none()
            && !descent
            && s.grounded
            && s.pos.distance_squared(start) > crate::fmath::square(ai::PIN_WALKED)
            && self.level_at(s.pos) == super::Level::On
            && self.soldier_clear(s.pos))
        .then_some(s.pos)
    }

    /// Push overlapping alive units apart in XZ (see step 3b). Deterministic:
    /// pairs visited in index order, a coincident pair separates along +X.
    fn separate_units(&mut self) {
        let separation_wall = self.nav.as_ref().and_then(|g| g.separation_wall);
        let separation_sweep = self.nav.as_ref().and_then(|g| g.separation_sweep);
        // The pushable units in index order, read once: (index, position,
        // radius, unpushed). A push writes its position here and to the unit.
        let mut near: Vec<(usize, Vec3, f32, bool)> = self
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.alive && u.mount.is_none())
            .map(|(i, u)| (i, u.soldier.pos, u.separation_radius(), u.unpushed()))
            .collect();
        let mut prints = std::mem::take(&mut self.scratch.prints);
        prints.refill(&near);
        for a in 0..near.len() {
            let mut b = a;
            while let Some(next) = prints.next_near(a, b) {
                b = next;
                let (i, pi, ri, bi) = near[a];
                let (j, pj, rj, bj) = near[b];
                let min_d = ri + rj;
                let d = Vec3::new(pj.x - pi.x, 0.0, pj.z - pi.z);
                let len = d.length();
                if len >= min_d {
                    continue;
                }
                let axis = if len > 1e-4 { d / len } else { Vec3::X };
                let (si, sj) = match (bi, bj) {
                    (true, false) => (0.0, 1.0),
                    (false, true) => (1.0, 0.0),
                    _ => (0.5, 0.5),
                };
                let gap = min_d - len;
                let ni = pi - axis * (gap * si);
                let nj = pj + axis * (gap * sj);
                // A grounded unit follows the ground under its new footprint
                // only within a STEP of where it stands; a push over a
                // platform edge leaves its y alone so it FALLS next tick
                // (`Soldier::resolve_ground` finds no floor) instead of being
                // teleported straight down — measured on BF2 COR1: sixteen
                // AI spawned on one node pushed each other off the platform
                // and every one went 15 -> -300 in a single tick, grounded,
                // never landing, so no fall could ever kill it. Airborne
                // units keep their y as before.
                for (slot, k, n) in [(a, i, ni), (b, j, nj)] {
                    // OURS: clip a separation push that crosses the marked wall.
                    // measure: BF2 Yavin courtyard at tick 3377 (#108).
                    if let Some(instance) = separation_wall {
                        let u = &self.units[k];
                        let closed = |p| self.shut_in_solid(p + Vec3::Y * ai::SHUT_PROBE_UP);
                        if u.controller == Controller::Ai
                            && closed(n).is_some_and(|body| {
                                self.collision.bodies()[body].instance == Some(instance)
                            })
                            && closed(u.soldier.pos).is_none()
                        {
                            continue;
                        }
                    }
                    if separation_sweep
                        .is_some_and(|sweep| self.separation_crosses_wall(&self.units[k], n, sweep))
                    {
                        continue;
                    }
                    let mut y = n.y;
                    if self.units[k].soldier.grounded {
                        let g = self.ground_under(n, false);
                        if (g - n.y).abs() <= STEP_HEIGHT {
                            y = g;
                        }
                    }
                    let to = Vec3::new(n.x, y, n.z);
                    self.units[k].soldier.pos = to;
                    near[slot].1 = to;
                    prints.set(slot, to);
                }
            }
        }
        self.scratch.prints = prints;
    }

    fn separation_crosses_wall(
        &self,
        unit: &crate::unit::Unit,
        to: Vec3,
        sweep: crate::nav::SeparationSweep,
    ) -> bool {
        let from = unit.soldier.pos;
        if unit.controller != Controller::Ai
            || !unit.soldier.grounded
            || !sweep.origin.min.cmple(from).all()
            || !from.cmple(sweep.origin.max).all()
        {
            return false;
        }
        let offset = to - from;
        let distance = offset.length();
        // OURS: restrict the sweep to pushes crossing this face from the hall.
        // measure: Tantive IV corridor contact directions on both eras (#108).
        if distance == 0.0 || offset.dot(sweep.direction) / distance < 0.95 {
            return false;
        }
        let cap = unit.capsule().stepped();
        self.collision
            .wall_sweep_body(&cap, offset, distance)
            .is_some_and(|(t, normal, body)| {
                let contact = from + offset * (t / distance);
                body.instance == Some(sweep.instance)
                    && offset.dot(normal) < 0.0
                    && sweep.contact.min.cmple(contact).all()
                    && contact.cmple(sweep.contact.max).all()
            })
    }

    /// BF2: think each living unit's [`crate::unit::AimBlock`] - a bot's
    /// every 5th tick, phased by its index, a human's every tick (card
    /// CLSE2, `analysis/re-soldier-ai.md` 18.1). The decay and the floor are
    /// the skill of who shoots at the unit: the other side's bots' (OURS: the
    /// PS2 keeps a skill per team and moves it by auto-balance), its per-team
    /// tier (card ARVS) or its DTEAM row (`Sim::enemy_skill_of`).
    fn aim_blocks(&mut self) {
        if self.ground_rules != crate::soldier::GroundRules::Bf2 {
            return;
        }
        let skills = [0u8, 1, 2].map(|t| self.enemy_skill_of(t));
        let tick = self.tick;
        let space = self.space_assault.is_some();
        for (i, u) in self.units.iter_mut().enumerate() {
            let period = if u.is_human() {
                1
            } else {
                crate::unit::AimBlock::PERIOD
            };
            if !u.alive || !(tick + i as u64).is_multiple_of(period) {
                continue;
            }
            let draw = |k: u32| {
                let salt = ai::SALT_ERR_AXIS.wrapping_add(k);
                2.0 * ai::unit_unit(i as u32, tick, u.gen, salt) - 1.0
            };
            let jolt = Vec3::new(draw(0), draw(0x51ED_2701), draw(0xA3DA_4E03));
            let skill = &skills[usize::from(u.team.min(2))];
            let flown = u
                .mount
                .filter(|_| space)
                .and_then(|m| self.vehicles.get(m.vehicle.index as usize))
                .filter(|v| v.kind == crate::vehicle::VehicleKind::Flyer)
                .and_then(|v| {
                    self.flyer_params
                        .get(v.class as usize)
                        .and_then(Option::as_ref)
                        .filter(|p| p.bf2)
                        .map(|p| (v.vel, p.max_speed))
                });
            let (vel, top, own) = match flown {
                Some((vel, top)) => (vel, top, FLYER_OWN_DECAY),
                None => (u.soldier.vel, u.consts.max_speed, 1.0),
            };
            u.aim.think_scaled(
                period as f32 * TICK_DT,
                vel,
                top,
                skill.err_decay,
                own,
                skill.err_floor,
                jolt,
            );
        }
    }

    /// Advance one fixed tick. `pads` is indexed by PLAYER SLOT: the unit in
    /// slot `s` is driven by `pads[s]`. A slot past the end of the slice gets
    /// `PadState::default()` — a slot without a pad this tick simply idles,
    /// which is not an error (a splitscreen player who has not joined, a net
    /// peer whose packet has not arrived).
    pub fn step(&mut self, pads: &[PadState]) {
        self.step_with(pads, false);
    }

    /// Issue #168 (LAN prediction, `analysis/plan/LAN_MULTIPLAYER.md` §6):
    /// [`Sim::step`] with the bots' AI not run. PRESENTATION ONLY: a peer
    /// steps a clone of its confirmed sim over its own pending inputs with
    /// this, to draw its own soldier ahead of the round trip. It is never
    /// called on a confirmed sim — the lockstep sim, the replay and every
    /// hash run [`Sim::step`] — and nothing it produces feeds back.
    ///
    /// The difference: no commander plan, no turret offers, no team board,
    /// no hit tokens and no bot `think`; each live AI unit replays the pad
    /// its last think made (`Sim::ai_pads`), and its AI state stays as that
    /// think left it. No wall clock is read (`ai_wall_ms`, the census and the
    /// slow-frame think cost keep their last values). Everything else - the
    /// humans' pads, movement, weapons, bolts, damage, posts - runs exactly
    /// as in `step`, so the local player's own soldier moves as the confirmed
    /// step will move him whenever the bots leave him alone.
    pub fn step_predicted(&mut self, pads: &[PadState]) {
        self.step_with(pads, true);
    }

    fn step_with(&mut self, pads: &[PadState], predicted: bool) {
        // A pass that panicked never cleared its held rows.
        self.team_rows_cache = None;
        let dt = TICK_DT;
        // The rays since the last step were not the sim's (the chase camera's).
        crate::collision::cost::take();
        self.events.clear();
        self.shot_flights.clear();
        // The hulls where their vehicles are (card VHULL): a caller may have
        // moved one, or installed a new world, since the last tick.
        self.sync_hulls();
        self.sync_dying_walkers();
        // Existing hero lives drain before this tick's replacements/spawns.
        self.tick_hero_health(dt);
        // A press a prompt answered stays out of play until released.
        let eaten = self.eat_held_pads(pads);
        let pads = eaten.as_deref().unwrap_or(pads);
        let hero_pads = self.step_heroes(pads);
        let pads = hero_pads.as_deref().unwrap_or(pads);

        // Confirmed pause-menu Respawn runs inside the tick so its death
        // event reaches every normal observer (re-spawn-flow §7/§6).
        if self.outcome.is_none() {
            for (slot, pad) in pads.iter().enumerate() {
                if pad.pressed(buttons::RESPAWN) {
                    if let Some(Some(h)) = self.players.get(slot) {
                        self.kill_environment(*h, DeathCause::Suicide);
                    }
                }
            }
        }

        // 0a. The spawn screen's CLASS choice, before the respawn loop below
        //     can act on it.
        self.spawn_select(pads);
        if let Some(counts) = self.team_combatants {
            // A human may have switched teams on the spawn screens.
            self.set_combatants(counts);
        }

        // 0a'. Issue #28: a live human's use press at a friendly post opens
        //      the class screen; while it is up his soldier gets no pad.
        self.class_change_open(pads);
        let screen_pads = self.class_screen_pads(pads);
        let pads = screen_pads.as_deref().unwrap_or(pads);

        // 0. Respawns (respawn timer expired, then the team's spawn wave for
        //    a bot - a human skips it, card SSELA; AI additionally capped by the alive-AI cap: BF2 FUN_0034cea8
        //    waits 5 s when NumBots is reached).
        for w in &mut self.waves {
            w.tick(dt);
        }
        self.tick_native_waves(dt);
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.alive || u.respawn_at.is_none_or(|t| t > self.tick) {
                continue;
            }
            if u.team >= 2 {
                self.respawn_native(i);
                continue;
            }
            // A HUMAN waits for no spawn wave (BF2 `FUN_0034cea8` skips the
            // wave tests for a human, `B2:344186-344192`, card SSELA). Behind
            // the spawn screens its timer running out opens the spawn map
            // (when its team still has tickets, `B2:392963`), and the class
            // accept is what spawns it (`Sim::spawn_screen_input`).
            if u.is_player {
                match u.spec.player_slot.map(usize::from) {
                    Some(s) if self.spawn_screens => {
                        let team = u.team;
                        if self.spawn_stage.get(s) == Some(&super::spawn::SpawnStage::Accepted)
                            && self.battle.teams[usize::from(team.min(1))].tickets() > 0
                        {
                            self.open_spawn_map(s, team);
                        }
                    }
                    _ => self.respawn_slot(i),
                }
                continue;
            }
            // An opening bot enters where the opening wave put it
            // (`Sim::stagger_opening_ai`).
            if self.units[i].opening_entry.is_some() && self.enter_at_opening_post(i) {
                continue;
            }
            // A bot asks for its post when the timer runs out and keeps the
            // answer through the waits below (card BSPN).
            self.keep_or_draw_spawn_post(i);
            let u = &self.units[i];
            if let Some(slot) = u.spawn_slot {
                if !self.waves[usize::from(u.team).min(1)].ready(slot) {
                    continue;
                }
            }
            if self.ai_at_cap(u.team) {
                self.units[i].respawn_at = Some(self.tick + 5 * u64::from(TICK_HZ));
                continue;
            }
            self.respawn_slot(i);
        }

        self.populate_native_teams();

        // 0b. SQUAD ORDERS (`squad`): one edge per player slot in slot order,
        //     then each unit whose think is due takes the order it was
        //     given. Before the commander, so a bot that just left the pool
        //     is not given an objective this same tick.
        self.squad_pass(pads);

        // Card HITCH: the AI's wall time (the frame recorder's; no sim input).
        // A predicted step reads no clock.
        let ai_t0 = (!predicted).then(std::time::Instant::now);
        // 1. The COMMANDER (Phase B), before anyone thinks, so the think loop
        //    below reads the plan made this same tick. One team per tick at
        //    most: team t plans when the tick reaches its `next_plan_tick`,
        //    which starts at t and advances by `PLAN_PERIOD`.
        //    The script's goal manager files its members first (`goals`).
        if !predicted {
            crate::goals::step(self);
        }
        for t in 0..2u8 {
            if !predicted && self.tick >= self.commander[usize::from(t)].next_plan_tick {
                crate::commander::plan(self, t);
            }
        }
        // 1a'. Card TURR: the turret offers (`ai::man`), after the plan and
        //      before the thinks, so a bot handed one walks to it this tick.
        if !predicted && !self.vehicles.is_empty() {
            crate::ai::man::offer_pass(self);
        }

        // 1b. Controllers → per-unit pads (AI think reads the sim, writes back
        //    its scratch state afterwards).
        let mut unit_pads = std::mem::take(&mut self.scratch.unit_pads);
        unit_pads.clear();
        unit_pads.extend(self.units.iter().map(|u| match u.controller {
            Controller::Player { slot } => pads.get(usize::from(slot)).copied().unwrap_or_default(),
            _ => PadState::default(),
        }));
        // Steps 1a and 1b (`step/think.rs`).
        let replayed = self.think_pass(&mut unit_pads, predicted, ai_t0);

        self.force_locks(&mut unit_pads);
        self.prop_locks(&mut unit_pads);
        let guided_pads = self.guided_pads(&mut unit_pads);
        let droid_pads = if self.droids.is_empty() {
            Vec::new()
        } else {
            self.droid_pads(&mut unit_pads)
        };

        // 1c. The use input (VSEAT, `seats`): an ACTION edge enters what the
        //     soldier looks at, or exits. No bot presses it: a bot's enter /
        //     exit is the request its think left (card VAI), served after.
        if !self.vehicles.is_empty() {
            self.use_pass(&unit_pads);
            self.switch_pass(&unit_pads);
            self.ai_use_pass();
        }
        self.drop_reseated_pads(&mut unit_pads, replayed);

        // 2. BF1 aim assist on each player slot's sticks (FUN_0025fea8 via
        //    core::aim_assist) toward LAST tick's magnet, then this tick's
        //    acquisition (FUN_0025e098), in the PS2's order
        //    (`analysis/re-aim-assist.md` §3.1). A slot whose player is dead
        //    keeps its last magnet (nothing re-acquires until it respawns).
        self.sync_slot_tables();
        // A fire edge's drawn turn per unit (`Sim::drawn_turn`), and the
        // reticle picks the window drew (last tick's, before this tick's
        // acquisition below).
        let mut drawn_turns: Vec<(usize, (f32, f32))> = Vec::new();
        let drawn_picks = self.reticle_pick.clone();
        for slot in 0..self.players.len() {
            let Some(ph) = self.players[slot] else {
                continue;
            };
            if self.controlled_guided(ph).is_some() {
                self.magnet[slot] = None;
                self.reticle_pick[slot] = None;
                continue;
            }
            if self.unit(ph).is_none() {
                self.acquire_flyer_pick(slot, ph);
                continue;
            }
            if self.unit(ph).is_some_and(|u| u.mount.is_some()) {
                // OURS (issue #164): a building turret's gunner has the
                // turret's own assist toward last tick's magnet, then this
                // tick's acquisition (`seat_assist`). Any other seat holds
                // no magnet: the one kept from on foot is dropped on
                // mounting, and a seat that is no flyer's keeps no stale
                // reticle pick either (a flyer's is written next).
                if self.gunner_turret(ph).is_some() {
                    let p = unit_pads[ph.index as usize];
                    if let Some(m) = self.magnet[slot].filter(|_| !p.mouse_aim()) {
                        if let Some(to) = self.drawn_turn(ph, &p) {
                            drawn_turns.push((ph.index as usize, to));
                        }
                        unit_pads[ph.index as usize] = self.apply_seat_assist(slot, ph, m, &p, dt);
                    } else {
                        self.assist_lead[slot] = None;
                    }
                    let steer = super::input::Steer::of(&p);
                    self.acquire_magnet_steering(slot, ph, p.pressed(buttons::FIRE), steer);
                    continue;
                }
                self.magnet[slot] = None;
                self.assist_lead[slot] = None;
                if let Some(h) = self.magnet_hidden.get_mut(slot) {
                    *h = 0;
                }
                self.reticle_pick[slot] = None;
                self.acquire_flyer_pick(slot, ph);
                continue;
            }
            let p = unit_pads[ph.index as usize];
            let flying = self.controlled_droid(ph).is_some();
            if let Some(m) = self.magnet[slot].filter(|_| !p.mouse_aim() && !flying) {
                if let Some(to) = self.drawn_turn(ph, &p) {
                    drawn_turns.push((ph.index as usize, to));
                }
                unit_pads[ph.index as usize] = self.apply_assist(slot, ph, m, &p, dt);
            } else {
                self.assist_lead[slot] = None;
            }
            let steer = super::input::Steer::of(&p);
            self.acquire_magnet_steering(slot, ph, p.pressed(buttons::FIRE), steer);
        }
        // 2a. The launchers' dwell locks (card UORD §5): a human's on-foot
        //     lock (`foot_lock`), the magnet target in space, a bot's
        //     combat target, counted against LockTime.
        self.tick_lock_on(&unit_pads, dt);
        self.tick_foot_lock(&mut unit_pads, dt);
        self.tick_locks(dt);

        // 2b. DOORS (DR2): open or close by who stands in their triggers
        //     now, before anyone moves against their boxes (`crate::door`;
        //     the placement in the tick is PROVISIONAL).
        self.tick_doors(dt);
        // 2b''. The animated props (`crate::animated_prop`): their triggers,
        //     catches and kills, and the bodies their bones move.
        self.tick_props(dt);
        // 2b'. Card TCOL: a building turret's prims on its gun's nodes,
        //     placed at the gun's pose (`BuildingTurret::posed`).
        self.pose_building_turrets();

        // [ours] A fire edge (`Sim::fire_edge`: a press, or a charge
        // weapon's release) with a fire lag (`PadState::fire_lag`) or a drawn
        // turn: the aim before the turn (a seat's gun look) and the turn
        // drawn, so phase 4 fires part way into the drawn turn.
        let lagged: Vec<fire::LaggedPress> = unit_pads
            .iter()
            .enumerate()
            .filter(|&(i, p)| {
                (p.fire_lag != 0 || drawn_turns.iter().any(|(j, _)| *j == i))
                    && self.fire_edge(i, p)
            })
            .filter_map(|(i, _)| {
                let to = drawn_turns.iter().find(|(j, _)| *j == i).map(|(_, t)| *t);
                let seated = self.units[i].mount.is_some();
                Some((i, self.lag_from(i)?, to, seated))
            })
            .collect();

        self.press_edges.clear();
        self.press_edges
            .extend(unit_pads.iter().enumerate().map(|(i, p)| {
                let u = &self.units[i];
                if u.is_player {
                    // A droideka never runs the soldier's step: its own are the
                    // previous buttons.
                    let prev = u
                        .droideka
                        .as_ref()
                        .map_or(u.soldier.prev_buttons(), |d| d.prev_buttons);
                    p.buttons & !prev
                } else {
                    0
                }
            }));
        self.saber_inputs(&mut unit_pads);
        // 3. Movement.
        let tracked_targets = self.saber_target_starts(pads);
        let floor_seam = self.nav.as_ref().and_then(|g| g.floor_seam);
        // Each unit's update, wall pass and floor (`step/movement.rs`).
        for (i, pad_i) in unit_pads.iter_mut().enumerate() {
            self.move_unit(i, pad_i, floor_seam, dt);
        }

        // 3a, after the soldiers' wall pass. Hovers (HOVR): drive, springs,
        // contacts, one vehicle at a time in slot order; then the walkers
        // (WALK): input and locomotion, probes, legs, contacts.
        self.clear_driverless();
        self.tick_hovers(dt);
        self.tick_walkers(dt);
        self.tick_flyers(dt);
        self.sync_hulls();
        self.carry_riders();

        // 3b. Unit-vs-unit separation (PROVISIONAL, no RE: soldiers must not
        // share a footprint). One pass over index-ordered pairs, equal push
        // along the XZ offset, capsule radius each; re-grounded afterwards.
        self.separate_units();

        // 3c. Death regions: the mission's `AddDeathRegion` volumes, tested on
        // the entity ORIGIN — the same point `update_cps` uses
        // (analysis/re-cp-capture.md §4). Units in index order, regions in the
        // mission's call order, first region wins; every region kills the same
        // way, so nothing is compared.
        // The kill floor first (card KFLR): below it nothing is playable.
        if let Some(floor) = self.kill_floor {
            for i in 0..self.units.len() {
                if self.units[i].alive && self.units[i].soldier.pos.y < floor {
                    // Aboard a flyer he is in the air: the floor is a soldier's
                    // and a fallen craft's, 15 m under the lowest post. On BF1
                    // Bespin that is 24 m under the decks, and the mission lets
                    // a pilot fly to y -200.
                    let flying = self.units[i]
                        .mount
                        .and_then(|m| self.vehicle(m.vehicle))
                        .is_some_and(|v| {
                            v.kind == crate::vehicle::VehicleKind::Flyer && v.has_pilot()
                        });
                    if flying {
                        continue;
                    }
                    let h = self.handle(i);
                    self.kill_environment(h, DeathCause::KillFloor);
                }
            }
            // A craft that went over the edge (BF2 Mygeeto's decks) would fall
            // forever, alive, and its pad would never make another. A piloted
            // flyer is flying, not falling; one with only a gunner aboard is
            // falling. OURS (PROVISIONAL), as the kill floor is.
            let fallen: Vec<_> = self
                .alive_vehicles()
                .filter(|(_, v)| {
                    v.pos.y < floor
                        && (v.kind != crate::vehicle::VehicleKind::Flyer || !v.has_pilot())
                })
                .map(|(h, _)| h)
                .collect();
            for h in fallen {
                self.destroy_vehicle(h, None);
            }
        }
        self.tick_timed_death_regions();
        if !self.death_regions.is_empty() {
            for i in 0..self.units.len() {
                if !self.units[i].alive {
                    continue;
                }
                let p = self.units[i].soldier.pos;
                if self.death_regions.iter().any(|r| r.contains(p)) {
                    let h = self.handle(i);
                    self.kill_environment(h, DeathCause::DeathRegion);
                }
            }
        }

        // 3c'. The map's edge (card BNDY, `sim/boundary.rs`): every alive
        // unit's countdown outside the boundary, on foot or seated.
        self.tick_boundary(dt);

        // Issue #182 B4: a unit inside a solid or under the ground goes
        // back to his last clear spot, or dies (`sim/rescue.rs`).
        self.rescue_embedded();
        self.tick_soldier_water();
        self.tick_damage_regions();
        // Issue #173 [ours]: after this tick's fall, kill-floor and region
        // deaths, the forced moves that no longer count are dropped.
        self.expire_forced_moves();
        self.saber_hits_with(&unit_pads, &tracked_targets);
        // 4. Weapons → bolts, then their lag compensation (`step/fire.rs`).
        self.fire_pass(&unit_pads, &lagged, &drawn_picks, dt);

        // Regenerate station shields before combat so linked shields zeroing this tick reach HUD and script dispatch intact.
        self.tick_station_shields(dt);
        // The fambaas' dome (card FAMB-3): drain, pulse, shot. Nothing
        // without fambaas.
        self.tick_fambaa_shield(dt);

        // 5. Bolt flight + impacts (in spawn order): first what each bolt
        //    passes through on this tick's flight (issue #41).
        self.tick_cloaks(dt);
        self.tick_saber_throws();
        self.fly_missiles(dt);
        self.fly_shells(dt);
        self.fly_bolts(dt);
        self.fly_tow_cables(dt);

        // 5b. The thrown grenades (GREN).
        self.tick_stickies(dt);
        self.tick_mines(dt);
        self.tick_droids(dt, &droid_pads);
        self.tick_turrets(dt);
        self.tick_self_turrets();
        self.tick_pilot_threats();
        self.tick_guided(&guided_pads, dt);

        // 5c. The pickups (PWUP): flight, life, the touch.
        self.tick_buffs(dt);
        self.tick_burns(dt);
        self.tick_pickups(dt);

        // 5c'. The health / ammo droids (PWST): each station's clock and pass.
        self.tick_stations(dt);
        self.tick_team_bonuses(dt);

        // 6. Command posts → bleed → domination → outcome.
        self.tick_space_assault(dt);
        self.tick_space_links();
        self.tick_space_balance();
        self.tick_ctf(dt);
        self.tick_target_hints();
        self.tick_flyer_seek(dt);
        self.update_cps(dt);
        self.step_deathmatch();
        self.tick_adaptive();

        // 7. Vehicle pads: follow the posts just updated, decay, spawn.
        self.tick_vehicle_pads(dt);

        // The grenades that have gone off are gone (card HOLD).
        if !self.hazards.is_empty() {
            let now = self.tick;
            self.hazards.retain(|z| z.until > now);
        }
        // ...and the ones still live warn the bots near them (card UCALL;
        // on BF2 the same rule asks the Grenade line, card UVO2:
        // `FUN_002a89b8` B2:229141 - its delay PROVISIONAL, BF1's).
        self.grenade_calls();
        self.tick_cost.rays = crate::collision::cost::take();
        self.tick += 1;
        // Issue #168: this tick's hit volumes, for lag compensation (not
        // hashed; read by no step without a lagged pad).
        self.record_hit_frame();
        self.scratch.unit_pads = unit_pads;
    }
}

impl Sim {
    /// Card UCALL, BF1's "grenade!" (B1 `FUN_00236be8` 150870-150939,
    /// re-unit-chatter.md 2.3): a live grenade, after the reaction delay
    /// ([`super::state::GRENADE_WARN_DELAY`], drawn per grenade) and then
    /// once a second, lists the units within [`super::HAZARD_RADIUS`]; the
    /// FIRST of them that is an AI soldier says its `FleeSound`. A human's
    /// soldier never does; a rider is its vehicle, not a soldier; the
    /// thrower is not warned of its own (card GRAI's reading of the PS2).
    /// PROVISIONAL [H]: "first" is the lowest unit slot - the PS2's order is
    /// its collision query's.
    fn grenade_calls(&mut self) {
        let (lo, hi) = super::state::GRENADE_WARN_DELAY;
        let hz = crate::TICK_HZ as f32;
        let mut calls = Vec::new();
        for z in &self.hazards {
            let draw =
                crate::ai::unit_unit(z.since as u32, z.since, 0, crate::ai::SALT_GRENADE ^ 2);
            let first = z.since + ((lo + (hi - lo) * draw) * hz).round() as u64;
            if self.tick < first || !(self.tick - first).is_multiple_of(u64::from(crate::TICK_HZ)) {
                continue;
            }
            let speaker = self.units.iter().enumerate().find(|(i, u)| {
                u.alive
                    && u.controller == crate::unit::Controller::Ai
                    && u.mount.is_none()
                    && z.owner != Some(self.handle(*i))
                    && (u.soldier.pos - z.pos).length() < super::HAZARD_RADIUS
            });
            if let Some((i, _)) = speaker {
                calls.push(self.handle(i));
            }
        }
        for unit in calls {
            self.events.push(Event::Call {
                unit,
                call: Call::Flee,
            });
        }
    }
}

impl Sim {
    /// Card UNSN: put the bots the think moved on unseen
    /// ([`crate::ai::unseen`]) on their spots, in unit order, each with an
    /// [`Event::Relocated`]. Two picked one spot this tick: the later is
    /// recycled as before (and counted so).
    fn relocate_unseen(&mut self, moves: Vec<(usize, Vec3)>) {
        let mut taken: Vec<Vec3> = Vec::new();
        for (i, to) in moves {
            let h = self.handle(i);
            let clash = taken.iter().any(|t| {
                crate::nav::xz_dist(*t, to) < ai::unseen::CLEAR_XZ
                    && (t.y - to.y).abs() < ai::unseen::CLEAR_DY
            });
            if clash {
                let fails = &mut self.nav_stats.fails;
                for (w, d) in [
                    (ai::why::Why::Relocated, -1i64),
                    (ai::why::Why::Recycled, 1),
                ] {
                    if let Some(n) = w.fail_index().and_then(|k| fails.get_mut(k)) {
                        *n = n.saturating_add_signed(d);
                    }
                }
                self.kill_environment(h, DeathCause::Stalled);
                continue;
            }
            taken.push(to);
            let u = &mut self.units[i];
            let from = u.soldier.pos;
            u.soldier.pos = to;
            u.soldier.vel = Vec3::ZERO;
            u.soldier.air_time = 0.0;
            u.wall_push = Vec3::ZERO;
            self.events.push(Event::Relocated { unit: h, from, to });
        }
    }
}

#[cfg(test)]
mod tests;
