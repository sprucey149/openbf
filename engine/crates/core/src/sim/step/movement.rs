//! Step 3 of [`Sim::step`] for one unit: its seat, droideka or soldier
//! update, the wall pass (3a) and the floor under its new feet (3a').

use super::super::input::{buttons, PadState};
use super::super::state::{DeathCause, Sim};
use crate::collision::{AIR_STEP, STEP_HEIGHT};
use crate::soldier::{GroundRules, Stance};
use crate::unit::Controller;
use glam::Vec3;

/// The Endurance award on a soldier's constants for this tick: every
/// refill rate x1.5, a drain as it was (B2:160231 multiplies only a rate of
/// 0 or more; the sprint drain is negative there).
fn endurance(c: &mut crate::soldier::SoldierConstants) {
    let up = super::super::awards::endurance_rate;
    c.energy_restore = up(c.energy_restore);
    c.energy_restore_idle = up(c.energy_restore_idle);
    c.energy_override = c.energy_override.map(up);
}

/// Scale positive stamina refill rates by `scale` (`energy_boost` team bonus);
/// negative drains (sprint) stay untouched.
fn scale_energy_restore(c: &mut crate::soldier::SoldierConstants, scale: f32) {
    let up = |rate: f32| if rate >= 0.0 { rate * scale } else { rate };
    c.energy_restore = up(c.energy_restore);
    c.energy_restore_idle = up(c.energy_restore_idle);
    c.energy_override = c.energy_override.map(up);
}

impl Sim {
    /// Step 3 for unit `i` with its pad `pad_i`, in unit order.
    pub(super) fn move_unit(
        &mut self,
        i: usize,
        pad_i: &mut PadState,
        floor_seam: Option<crate::nav::FloorSeam>,
        dt: f32,
    ) {
        if let Some(floor) = self.embedded_floor(&self.units[i]) {
            let u = &mut self.units[i];
            u.soldier.pos = floor;
            u.ai.lost = None;
            if let Some(stall) = &mut u.ai.stall {
                stall.ticks = 0;
                stall.fails = 0;
            }
            u.ai.mv.round.end();
            u.ai.slide = 0;
        }
        // The contact accumulator is per TICK, so it is cleared for every
        // unit — dead ones included — before anything can set it, and the
        // wall pass below is the only writer.
        self.units[i].wall_push = Vec3::ZERO;
        if !self.units[i].alive || self.units[i].mount.is_some() {
            // Death and a seat end the zoom (`re-zoom.md` §4).
            self.units[i].zoom = None;
            self.units[i].first_person = false;
        }
        // Card KNOCK (re-knockback §3): a dead unit's body still moves -
        // the death block first, then the soldier's own update with no
        // stick, the wall pass and the floor.
        let corpse = !self.units[i].alive && self.units[i].body;
        if self.units[i].deck.is_some()
            && (!self.units[i].alive
                || self.units[i].mount.is_some()
                || self.units[i].droideka.is_some())
        {
            self.leave_deck(i);
        }
        if !self.units[i].alive && !corpse {
            return;
        }
        if corpse {
            self.death_block(i);
            // A droid's burst took the body out of the world (DROIDDEATH).
            if !self.units[i].body {
                return;
            }
        }
        if self.units[i].mount.is_some() {
            self.ride(i, pad_i);
            return;
        }
        if self.units[i].droideka.is_some() {
            if self.units[i].alive {
                self.step_droideka(i, pad_i, dt);
            }
            return;
        }
        // Where the tick's move starts: the wall pass tests the move, not
        // only its end (card WPSH).
        let from = self.units[i].capsule();
        let carried = self.units[i].deck.is_some();
        if self.units[i].alive {
            self.carry_on_deck(i);
        }
        // Some(was_grounded) when the soldier stepped: his floor contact
        // resolves AFTER the wall pass (card STHOP).
        let mut stepped: Option<bool> = None;
        // A choke caught him off the floor: the hold keeps him still in
        // the air (no gravity, no floor) until it lets go (issue #173).
        let air_hold = self.units[i]
            .choked
            .and_then(|c| c.hold)
            .or_else(|| self.prop_hold(i))
            .filter(|_| self.units[i].alive);
        match self.units[i].controller {
            _ if corpse => {
                stepped = Some(self.units[i].soldier.grounded);
                let mut consts = self.units[i].consts;
                consts.hero = self.hero_class(self.units[i].team) == Some(self.units[i].spec.class);
                let rules = self.ground_rules;
                self.units[i]
                    .soldier
                    .step(dt, &PadState::default(), &consts, rules);
            }
            _ if air_hold.is_some() => {
                let u = &mut self.units[i];
                u.soldier.pos = air_hold.unwrap_or(u.soldier.pos);
                u.soldier.vel = Vec3::ZERO;
            }
            Controller::Pacer { vel, period } => {
                let next = self.units[i].soldier.pos + vel * dt;
                let g = self.ground_under(next, false);
                let reverse = period > 0 && self.tick % u64::from(period) == u64::from(period) - 1;
                let u = &mut self.units[i];
                u.soldier.vel = vel;
                u.soldier.pos = Vec3::new(next.x, g, next.z);
                if reverse {
                    u.controller = Controller::Pacer { vel: -vel, period };
                }
            }
            _ => {
                // Firearms cancel sprint. The human melee combo owns
                // its attack's movement and input locks.
                let human_saber = self.units[i].is_player
                    && self.weapon_classes[self.units[i].weapon_class]
                        .saber
                        .is_some();
                if pad_i.pressed(buttons::FIRE) && !human_saber {
                    pad_i.buttons &= !buttons::SPRINT;
                }
                let stamina_cheat = self.unit_cheats(i).infinite_stamina;
                let mut consts = self.units[i].consts;
                consts.hero = self.hero_class(self.units[i].team) == Some(self.units[i].spec.class);
                self.saber_constants(i, &mut consts);
                self.force_constants(i, &mut consts);
                if self.medal_effect(&self.units[i], super::super::awards::ENDURANCE_MEDAL) {
                    endurance(&mut consts);
                }
                if let Some(scale) = self.team_bonuses.stamina_regen_scale(self.units[i].team) {
                    scale_energy_restore(&mut consts, scale);
                }
                // The zoom press and its cancels, then the turn: zoomed,
                // the yaw and pitch rates are divided by the weapon's
                // turn divisor (`re-zoom.md` §4, §6).
                // A melee weapon holds the view in third person; tracked
                // VR, which has no third person, is exempt [ours].
                self.units[i].first_person =
                    matches!(self.units[i].controller, Controller::Player { .. })
                        && pad_i.pressed(buttons::FIRST_PERSON)
                        && (pad_i.tracked_combat.is_some() || !self.holds_melee(i));
                self.tick_zoom(i, pad_i);
                // Issue #226: a zoom pressed out of a sprint holds SPRINT off
                // until the key is let go, so a held key does not sprint again.
                let lockout = &mut self.units[i].soldier.sprint_lockout;
                if !pad_i.pressed(buttons::SPRINT) {
                    *lockout = false;
                } else if *lockout {
                    pad_i.buttons &= !buttons::SPRINT;
                }
                if let Some(z) = self.units[i].zoom {
                    consts.max_turn_speed /= z.divisor;
                    consts.max_pitch_speed /= z.divisor;
                }
                stepped = Some(self.units[i].soldier.grounded);
                let rules = self.ground_rules;
                let look = self.units[i].look_scale();
                // Human taps and the AI mover have separate jet commands.
                let env = crate::soldier::AirEnv {
                    ceiling: self.fly_ceiling,
                    human: self.units[i].is_player,
                    bot_jet: self.units[i].ai.jet.command(),
                    no_jet: self.carries_flag(self.handle(i)),
                };
                self.saber_gravity(i);
                let before = self.units[i].soldier.stance_snap();
                let prone_allowed = !self.prone_off;
                self.units[i].soldier.step_looking_with_prone(
                    dt,
                    pad_i,
                    &consts,
                    rules,
                    look,
                    env,
                    prone_allowed,
                );
                // Issue #182 B1: no growing into a stance with no room.
                self.keep_headroom(i, &before, dt);
                let u = &mut self.units[i];
                if stamina_cheat && u.is_player {
                    u.soldier.energy = consts.energy_bar;
                    u.soldier.energy_depleted = false;
                }
                // The stamina cheat also keeps a player's jet tank full - a
                // class with a jet only, so it gives no rifleman a jet.
                if stamina_cheat && u.is_player && consts.has_jet() {
                    u.soldier.fuel = 1.0;
                }
            }
        }
        // 3a. Wall pass (PROVISIONAL, ours — core::collision): push the
        // capsule out of anything it walked into. The push is horizontal,
        // so it never fights the floor contact. EVERY alive unit, player or
        // AI (Phase A design decision 5): the AI follows the authored
        // corridors now, so it no longer needs to walk through buildings
        // to get anywhere.
        //
        // The capsule asked is the STEPPED one (`Capsule::stepped`, A.4) —
        // the very shape the AI's forward probe uses. A kerb lower than
        // STEP_HEIGHT is something a soldier walks up, so the pass must
        // not push him off it: he walks his feet into the riser and the
        // ground query (3a', below) puts him on top, which is what climbing a
        // step IS. A wall whose top is above STEP_HEIGHT is untouched.
        // A LEDGE (the stepped capsule's floor-like contact with something
        // taller than the step) is a wall too: `push_out_soldier`, card JWAL.
        // The pass runs along the tick's move from `from`, in sub-steps of
        // half a radius, and never pushes a soldier to the far side of a
        // mesh face he came at from the near one (`push_out_soldier_from`,
        // card WPSH): a BF2 sprint-jump no longer tunnels a sheet.
        //
        // The push then takes the velocity's INTO-wall part off and keeps
        // the along-wall part. The PS2 does exactly that on a wall contact
        // (`analysis/re-soldier-walls.md` §5.1, PCSX2 BF1 KAS2: −8.50 → 0.00
        // m/s in one frame, and a slide along a curved wall). So a jump
        // pressed against a wall goes straight up, as on the PS2, instead
        // of carrying the run's speed into it.
        //
        // In the AIR (the jump and fall stances, off the floor) this
        // pass's step is `AIR_STEP` (card JARC): the capsule is asked
        // that much lower, so the stepped one's bottom is `AIR_STEP` over
        // the feet. With the whole step a jump mantled a ledge 0.6 m over
        // its apex.
        let s0 = &self.units[i].soldier;
        // (The jets too, card JETP: `Stance::airborne`.)
        let in_air = !s0.grounded && s0.stance.airborne();
        let to = self.units[i].capsule();
        self.vehicle_impacts(i, &to);
        self.units[i].wall_push = super::resolve_soldier_walls(
            &self.collision,
            &mut self.units[i].soldier,
            from,
            to,
            in_air,
        );
        self.keep_jet_landing_side(i, from);
        self.keep_solid_approach_side(i, from);
        if let Some(seam) = floor_seam.filter(|_| stepped == Some(true)) {
            self.keep_floor_seam_side(i, from, seam);
        }
        if carried && self.units[i].alive {
            self.hold_at_walls(i, &from);
        }
        self.push_turrets(i, from);
        // Issue #182 B2: no axis through a face (`sim/axis_clamp.rs`).
        if stepped.is_some() && !corpse {
            self.keep_axis_side(i, &from);
        }
        // 3a'. The floor under the NEW feet, where the wall pass left them
        // (card STHOP, analysis/re-soldier-ground.md §3: the PS2 finds the
        // contact after the move; resolving before the wall pass judged a
        // soldier pressed on an edge railing at his pre-push position,
        // over the pit, and he sank through the edge). The impact speed
        // is read before it resolves. `rising` = a JUMP going up:
        // plane-following gives a walking soldier vel.y > 0 uphill, and
        // probing from the feet then misses the ramp above them.
        if let Some(was_grounded) = stepped {
            let s1 = &self.units[i].soldier;
            // A jet going up rises too (card JETP): a hover over a deck
            // does not snap onto it while it climbs.
            let rising = matches!(
                s1.stance,
                crate::soldier::Stance::Jump
                    | crate::soldier::Stance::Jet
                    | crate::soldier::Stance::Hover
            ) && s1.vel.y > 0.0;
            // The ground query keeps the whole step in the air (a
            // floor the feet dipped under within the tick's move is
            // still found), except for a face too steep to stand on
            // over the air's step: the wall pass has just called it
            // a wall, and lifting him onto it hangs him there.
            let (mut fy, mut fnrm, mut floor_owner) =
                self.ground_contact(s1.pos, rising, from.base.y, STEP_HEIGHT);
            if in_air
                && !rising
                && fnrm.y <= crate::soldier::FLOOR_MIN_NY
                && fy > s1.pos.y + AIR_STEP
            {
                (fy, fnrm, floor_owner) = self.ground_contact(s1.pos, false, from.base.y, AIR_STEP);
            }
            let velocity_before = s1.vel;
            let vy_before = velocity_before.y;
            let rules = self.ground_rules;
            let before = self.units[i].soldier.stance_snap();
            self.units[i]
                .soldier
                .resolve_ground(dt, fy, fnrm, from.base.y, rules);
            // Issue #182 B1: the air's stance changes grow him too.
            self.keep_headroom_on_ground(i, &before);
            // Issue #182 B2: no axis up through a deck (`sim/axis_clamp.rs`).
            if !corpse {
                self.keep_head_under(i, &from);
            }
            if self.units[i].soldier.grounded {
                self.units[i].stood_on = floor_owner;
            }
            if rules == GroundRules::Bf2
                && self.units[i].alive
                && (carried || floor_owner.is_some())
            {
                self.touch_deck(i, floor_owner);
            }
            let landed = self.units[i].alive && !was_grounded && self.units[i].soldier.grounded;
            if landed && self.lands_under_the_map(self.units[i].soldier.pos, vy_before) {
                let h = self.handle(i);
                self.kill_environment(h, DeathCause::UnderMap);
            } else if landed {
                self.landing_damage(i, velocity_before, fnrm);
            }
        }
        if corpse {
            // BF2's get-up ends straight in the dead state (no standing
            // update, §4); a corpse leaves the world after its 4 s.
            if self.ground_rules == GroundRules::Bf2 {
                self.death_block(i);
            }
            let s = &self.units[i].soldier;
            if s.stance == Stance::Dead && s.time_in_stance > crate::soldier::CORPSE_SECS {
                self.units[i].body = false;
            }
        }
    }
}
