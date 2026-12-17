//! Step 4 of [`Sim::step`]: each unit's weapons fire, in unit order (a
//! rider fires its seat's guns), with a bot's skill spread and the fairness
//! rule; then 4', the lag compensation of the new bolts.

use super::super::input::{buttons, PadState};
use super::super::state::{Event, Sim};
use crate::fmath::FloatExt;
use crate::soldier::Stance;
use crate::unit::Controller;
use crate::weapon::FireInput;

/// A fire edge fired part way into its turn: the unit, its aim before the
/// turn (in a seat, its gun's look), the turn drawn before it if the edge
/// changed the turn, and whether the unit was seated.
pub(super) type LaggedPress = (usize, (f32, f32), Option<(f32, f32)>, bool);

impl Sim {
    /// Step 4 with this tick's pads; `lagged` holds each lagged fire edge
    /// ([`LaggedPress`]), `drawn_picks` each slot's reticle pick as the
    /// window drew it (before this tick's acquisition).
    pub(super) fn fire_pass(
        &mut self,
        unit_pads: &[PadState],
        lagged: &[LaggedPress],
        drawn_picks: &[Option<(super::super::input::AimTarget, i8)>],
        dt: f32,
    ) {
        // 4. Weapons → bolts. Each player's view lag first (issue #168).
        self.take_view_lags(unit_pads);
        let first_bolt = self.bolts.len();
        let mut shots = Vec::new();
        // A lagged press: its unit and the turned aim, put back after it fires.
        let mut turned: Option<(usize, (f32, f32))> = None;
        // A lagged edge on foot: its slot and this tick's pick, put back
        // after it fires.
        let mut picked: Option<(usize, Option<(super::super::input::AimTarget, i8)>)> = None;
        // The teams' tiers for the AI spread below, read once: nothing in
        // this loop changes a team, a slot or a proxy.
        let skill_rows = self.skill_rows();
        for (i, &p) in unit_pads.iter().enumerate() {
            if let Some((j, aim)) = turned.take() {
                self.put_aim(j, aim);
            }
            if let Some((k, pick)) = picked.take() {
                self.reticle_pick[k] = pick;
            }
            let lag = lagged.iter().find(|(j, ..)| *j == i);
            let seated = self.units[i].mount.is_some();
            let seat_lag = lag
                .filter(|l| l.3 && seated)
                .map(|&(_, from, drawn, _)| (from, drawn, p.fire_share()));
            if let Some(&(_, from, drawn, _)) = lag.filter(|l| !l.3 && !seated) {
                // Turn the share drawn of the turn drawn, fire, then put the
                // tick's own turn back.
                let s = &self.units[i].soldier;
                let to = (s.yaw, s.pitch);
                let (dy, dp) = drawn.unwrap_or(to);
                let k = p.fire_share();
                self.put_aim(i, (from.0 + (dy - from.0) * k, from.1 + (dp - from.1) * k));
                turned = Some((i, to));
                // The shot converges on the pick the reticle was drawn with
                // (`Sim::aim_hit`): firing widens the pick's cone, so an
                // edge can gain or lose one in its own tick.
                let h = self.handle(i);
                if let Some(k) = self.players.iter().position(|p| *p == Some(h)) {
                    if let Some(&drawn) = drawn_picks.get(k) {
                        picked = Some((k, std::mem::replace(&mut self.reticle_pick[k], drawn)));
                    }
                }
            }
            if !self.units[i].alive || matches!(self.units[i].controller, Controller::Pacer { .. })
            {
                continue;
            }
            // A rider fires its seat's guns, not its own weapon (card VTUR).
            if self.units[i].mount.is_some() {
                self.seat_gun_with(i, &p, &skill_rows, seat_lag);
                continue;
            }
            // Both channels lose their triggers below the fire point, including
            // a latched salvo or charge. Seat guns keep their own rules.
            let submerged = self.water_blocks_fire(i);
            let mut p = p;
            if submerged {
                p.buttons &= !(buttons::FIRE | buttons::SECONDARY_FIRE);
                // WeaponState's blocked gate prevents a new cycle, but an
                // already latched salvo can still emit. Discard those shots.
                self.units[i].weapon.salvo_counter = 0;
                for w in &mut self.units[i].held {
                    w.state.salvo_counter = 0;
                }
            }
            let move_mag = PadState::axis(p.ly).abs().fmax(PadState::axis(p.lx).abs());
            let stance_idx = match self.units[i].soldier.stance {
                Stance::Stand => 0,
                Stance::Crouch => 1,
                Stance::Prone => 2,
                _ => 0,
            };
            // BF1 skips fire processing in the roll states (re-stance-roll
            // §3.4); BF2 rolls believed to block too. A throw, its tumble and
            // get-up and the lock after it hold the trigger off too (card
            // KNOCK, re-knockback §2: the PS2 zeroes the trigger bytes;
            // PROVISIONAL: the port skips the fire processing, so a held
            // charge is neither fired nor lost). So does a jump: B1
            // FUN_00205cc8 sends states 4-6 (jump, thrown, fall) through
            // 0x532980 to 0x207980, which zeroes both channels' trigger
            // bytes; B2 FUN_00240bf8 cases 4 / 8 / 9 likewise. (The fall
            // state is not blocked here yet.)
            let blocked = submerged
                || matches!(self.units[i].soldier.stance, Stance::Roll | Stance::Jump)
                || self.units[i].soldier.no_fire()
                || self.units[i].choked.is_some()
                || self.prop_hold(i).is_some()
                || self.units[i].droideka.as_ref().is_some_and(|d| d.no_fire());
            // A soldier with more slots than the one in its hands (GREN):
            // the channels decide whether FIRE reaches the primary.
            let mut fire_held = if self.units[i].held.is_empty() {
                p.pressed(buttons::FIRE)
            } else {
                self.held_weapons(i, &p, blocked, dt)
            };
            // Card RKSLF (OURS): a bot's exploding shot that this update
            // could release - a salvo latched in the cycle, a held trigger,
            // or a charge weapon's trigger coming up (it fires on the
            // release, `fire_predicate`) - whose blast would come back on its
            // own side is not let go: the salvo is cancelled as the PS2's
            // put-away cancels one, and the trigger stays as it was before
            // the shot (up, or a charge still held).
            if self.units[i].controller == Controller::Ai {
                let w = &self.units[i].weapon;
                let charge = self.weapon_classes[self.units[i].weapon_class].max_pressed_time > 0.0;
                let releasing = w.salvo_counter >= 1
                    || if charge {
                        !fire_held && w.fire_cmd > 0
                    } else {
                        fire_held
                    };
                if releasing && crate::ai::release_blasts_own_side(self, i) {
                    fire_held = charge && self.units[i].weapon.fire_cmd > 0;
                    self.units[i].weapon.salvo_counter = 0;
                    self.nav_stats.blast_holds += 1;
                }
            }
            let remote = self.remote_input(i, None, fire_held, blocked);
            fire_held &= !remote;
            if self.weapon_classes[self.units[i].weapon_class]
                .saber
                .is_some()
            {
                continue;
            }
            if self.force_input(i, None, fire_held, blocked) {
                continue;
            }
            if self.tick_repair_weapon(i, None, fire_held, blocked, dt) {
                continue;
            }
            if self.cloak_input(i, None, fire_held, blocked) {
                continue;
            }
            let (infinite_ammo, no_reload) = self.ammo_cheats(i);
            let input = FireInput {
                held: fire_held,
                blocked,
                infinite_ammo,
                no_reload,
                // Phase C D9: the AI sniper distance table's yaw term, chosen
                // by this unit's own `think` this tick from its range to its
                // target (`analysis/re-ai-sniper.md` §2). A player's is
                // always `None` — nothing writes `AiState` for one.
                ai_dispersion: self.units[i].ai.dispersion,
            };
            let wc_idx = self.units[i].weapon_class;
            shots.clear();
            // Phase C D9: the skill's SPREAD multiplier is the PS2's
            // `weapon+0x134`, written by the AI every aim tick (RE §4.2 step
            // 2). Ours is written once per fire tick, which has the same
            // effect — `spread_mult` is only read when a shot adds spread
            // (`weapon.rs`, `spread_per_shot`). A player keeps 1.0.
            let ai_spread_mult = (self.units[i].controller == Controller::Ai)
                .then(|| self.skill_with(&self.units[i], &skill_rows).spread_mult);
            // An eased Hunt bot's weapon that needs no aim runs slower
            // (`Sim::hunt_weapon_dt`); everyone else's keeps `dt`.
            let wdt = self.hunt_weapon_dt(&self.units[i], &self.weapon_classes[wc_idx], dt);
            let fire_empty;
            let reload_started = {
                let wc = &self.weapon_classes[wc_idx];
                let u = &mut self.units[i];
                if let Some(m) = ai_spread_mult {
                    u.weapon.spread_mult = m;
                }
                u.weapon
                    .set_posture(wc, stance_idx, move_mag, u.zoom.is_some());
                let was_reloading = u.weapon.reloading();
                if p.pressed(buttons::RELOAD) {
                    u.weapon.start_reload_as(wc, infinite_ammo);
                }
                u.weapon.update(wdt, wc, input, &mut self.lcg, &mut shots);
                // The empty click: a human's trigger press on a weapon that
                // refuses it (PS2: the owner's player index >= 0,
                // re-weapon-sounds.md §7.3).
                fire_empty = u.is_player && u.weapon.press_clicks(wc, input, !shots.is_empty());
                !was_reloading && u.weapon.reloading()
            };
            if fire_empty {
                self.push_fire_empty(i, wc_idx);
            }
            if reload_started {
                let h = self.handle(i);
                self.events.push(Event::Reload {
                    unit: h,
                    weapon_class: wc_idx as u32,
                });
            }
            if shots.is_empty() {
                continue;
            }
            // Design decision 2's fairness rule, asserted where the shot is
            // made: an AI unit may only fire at a contact its own perception
            // holds. The think of this same tick has already written `ai`
            // back, so the record is this tick's.
            let ai_shooter = self.units[i].controller == Controller::Ai;
            let perceived = !ai_shooter || {
                let st = &self.units[i].ai;
                st.target
                    .is_some_and(|t| st.contacts.iter().flatten().any(|c| c.handle == t))
            };
            for _ in &shots {
                if ai_shooter {
                    self.nav_stats.ai_shots += 1;
                    // The rule is about the AI's DECISION, so it is checked
                    // where the decision is: the tick's own FIRE press. A
                    // weapon whose cycle is already running emits its last
                    // bolt after the trigger comes up (`WeaponState::update`
                    // stays in `FireState::Firing` until `cycle_finished`),
                    // and MEASURED over the 32-map sweep that is the only way
                    // a shot ever leaves an AI with no target: 1-7 per map,
                    // every one of them `fire_pressed false, target None,
                    // contacts 0, state Firing` (the probe is in the phase-c2
                    // report). Those are counted apart, not asserted on.
                    if p.pressed(buttons::FIRE) {
                        debug_assert!(
                            perceived,
                            "AI unit {i} fired at an unperceived target at tick {}",
                            self.tick
                        );
                        if !perceived {
                            self.nav_stats.unperceived_shots += 1;
                        }
                    } else {
                        self.nav_stats.carry_shots += 1;
                    }
                }
            }
            self.soldier_shots(i, None, &shots, p.tracked_shots[0]);
        }

        if let Some((j, aim)) = turned.take() {
            self.put_aim(j, aim);
        }
        if let Some((k, pick)) = picked.take() {
            self.reticle_pick[k] = pick;
        }
        // 4'. Lag compensation (issue #168): a lagged player's new bolts fly
        //     their first ticks through the volumes he saw. No lag: nothing.
        self.compensate_new_bolts(first_bolt, dt);
    }
}
