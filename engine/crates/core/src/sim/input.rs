//! What drives a unit, and the log that replays it: the pad ([`PadState`] and
//! its [`buttons`]), the input log ([`InputLog`]) and [`Sim::run_log`]; and
//! step 2 of the tick, BF1's aim assist, which bends a player slot's sticks
//! toward the unit or vehicle its acquisition picked ([`AimTarget`],
//! `acquire_magnet`, `apply_assist`, [`Sim::magnet_at`]). The replay, pad-slot and aim-assist tests live here.

use super::state::Sim;
use crate::aim_assist::{self, AssistEnv, AssistState, Lead, Sticks};
use crate::collision::lead_point;
use crate::fmath::FloatExt;
use crate::perception;
use crate::unit::{SpawnPost, UnitHandle};
use crate::vehicle::VehicleHandle;
use crate::weapon::TARGET_SOLDIER_KINDS;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Button bits for [`PadState::buttons`], named for the locked control design
/// (PLAN §Movement & feel): one contextual ROLL_STANCE button (moving = roll,
/// stationary = stance cycle), BF2-style SPRINT, BF1 passive aim assist (no
/// lock-on button). Physical mapping lives in the `input` crate; the sim only
/// sees these bits.
pub mod buttons {
    pub const FIRE: u32 = 1 << 0;
    pub const JUMP: u32 = 1 << 1;
    /// Contextual: roll while moving; stationary, a stand crouches, a crouch
    /// goes prone on a double tap and stands otherwise, a prone stands
    /// (`Soldier::stance_tap_target`).
    pub const ROLL_STANCE: u32 = 1 << 2;
    pub const SPRINT: u32 = 1 << 3;
    pub const ZOOM: u32 = 1 << 4;
    pub const RELOAD: u32 = 1 << 5;
    pub const ACTION: u32 = 1 << 6; // enter vehicle / interact
    pub const SWITCH_WEAPON: u32 = 1 << 7;
    pub const SECONDARY_FIRE: u32 = 1 << 8;
    /// Squad order FOLLOW ME (`core::squad`, card SQACK) — EDGE-TRIGGERED,
    /// read in `Sim::step` phase 0b.
    pub const SQUAD_FOLLOW: u32 = 1 << 9;
    /// Squad order HOLD POSITION.
    pub const SQUAD_HOLD: u32 = 1 << 10;
    /// Squad order AT EASE: releases the units this slot ordered.
    pub const SQUAD_AT_EASE: u32 = 1 << 11;
    /// Squad order MOVE OUT: the same release.
    pub const SQUAD_MOVE_OUT: u32 = 1 << 12;
    /// Spawn screen: next soldier class. Read ONLY while the player is dead
    /// (`Sim::step` phase 0a); an alive player's press does nothing.
    pub const SPAWN_CLASS_NEXT: u32 = 1 << 13;
    /// Spawn screen: previous soldier class.
    pub const SPAWN_CLASS_PREV: u32 = 1 << 14;
    /// Step channel 1's weapon slot (the PS2's "change secondary",
    /// `analysis/re-grenades.md` §2.4); [`SWITCH_WEAPON`] steps channel 0's.
    /// Both are edge-triggered, on foot (`Sim::step` phase 4).
    pub const SWITCH_SECONDARY: u32 = 1 << 15;
    /// Spawn map (card SPSEL): push the chosen POST toward screen-up on the
    /// map (world −z). Read ONLY while the player is dead (`Sim::step` phase
    /// 0a, `Sim::spawn_select`); the four arms combine into one push.
    pub const SPAWN_POST_UP: u32 = 1 << 16;
    /// Spawn map: push toward screen-down (world +z).
    pub const SPAWN_POST_DOWN: u32 = 1 << 17;
    /// Spawn map: push toward screen-left (world −x).
    pub const SPAWN_POST_LEFT: u32 = 1 << 18;
    /// Spawn map: push toward screen-right (world +x).
    pub const SPAWN_POST_RIGHT: u32 = 1 << 19;
    /// The spawn screens' accept (card SSELA; the PS2's X, re-spawn-flow §1):
    /// side -> spawn map -> class -> spawn. EDGE-TRIGGERED, read only while
    /// the slot is not on the field and `Sim::spawn_screens` is on.
    pub const SPAWN_ACCEPT: u32 = 1 << 20;
    /// The spawn screens' back (the PS2's Triangle): class -> spawn map;
    /// nothing on the spawn map (offline) or on the side screen. On the class
    /// screen a live soldier opened at a friendly post (issue #28, opened by
    /// `ACTION`), back to play.
    pub const SPAWN_BACK: u32 = 1 << 21;
    /// One-tick command from the confirmed pause-menu Respawn action (BUGX).
    /// Recorded/replayed with the other pad bits; no physical button maps to it.
    pub const RESPAWN: u32 = 1 << 22;
    /// The pad is aimed by the mouse (`mx`/`my`): aim assist leaves it alone.
    pub const MOUSE_AIM: u32 = 1 << 23;
    /// The current hero offer; mapped separately from movement/navigation.
    pub const HERO_ACCEPT: u32 = 1 << 24;
    pub const HERO_DECLINE: u32 = 1 << 25;
    pub const FIRST_PERSON: u32 = 1 << 26;
    pub const VIEW_TOGGLE: u32 = 1 << 27;
    /// Dedicated starfighter reversal, consumed in a flyer's pilot seat.
    pub const FLYER_REVERSE: u32 = 1 << 28;
    /// Dedicated keyboard equivalent of the controller's contextual stunt button.
    pub const FLYER_TRICK: u32 = 1 << 29;
}

pub const LOOK_UNIT: f32 = 1.0 / 65536.0;

/// The right stick's scale before quantization (the `input` crate applies
/// it): the player's aim turns at this share of the class's turn rate at
/// full stick. Ours (the maintainer, 2026-10-04, FEEL_NOTES: the camera was too
/// sensitive); bots do not come through here. The aim assist's weight
/// reads the push before it (`aim_assist::AssistEnv::look_scale`).
pub const LOOK_SCALE: f32 = 0.80;

fn zero(v: &i32) -> bool {
    *v == 0
}

fn zero_u8(v: &u8) -> bool {
    *v == 0
}

/// One controller's state for one tick. Extend as input needs grow (axes are
/// quantized to i16 to keep the log bit-exact across platforms).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadState {
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub buttons: u32,
    #[serde(default, skip_serializing_if = "zero")]
    pub mx: i32,
    #[serde(default, skip_serializing_if = "zero")]
    pub my: i32,
    /// [ours] (the maintainer, 2026-10-29): on a FIRE press, the share of
    /// the tick's stick turn still to come when the shot leaves, in 1/255
    /// (the window draws a controller's aim part way into the next tick's
    /// turn). 0: the shot leaves after the whole turn (bots, the mouse, old
    /// logs). See `Sim::step` phase 4.
    #[serde(default, skip_serializing_if = "zero_u8")]
    pub fire_lag: u8,
    /// [ours] (PR #102): a pointer pick on the spawn screens, applied by
    /// [`Sim::spawn_select`] before this pad's accept. `None` for a pad, a
    /// bot and every log written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<ScreenPick>,
    /// [ours] (issue #168, `analysis/plan/LAN_MULTIPLAYER.md` §6, lag
    /// compensation): how many ticks behind the confirmed sim this pad's
    /// player was looking when he made it, stamped by the LAN host as it
    /// closes the tick (`net::scheduler`), at most
    /// [`crate::sim::lag_comp::VIEW_LAG_CAP`]. A shot from it is tested
    /// against the hit volumes that many ticks back
    /// ([`crate::sim::lag_comp`]). 0: no compensation - single player, a
    /// bot, every log written before it - and exactly the old path. Not a
    /// once-only field: a repeated pad keeps it.
    #[serde(default, skip_serializing_if = "zero_u8")]
    pub view_lag: u8,
    /// Offline VR aim for the two infantry weapon channels. A repeated tick
    /// keeps the tracked pose and offline input logs record it.
    #[serde(default, skip_serializing_if = "tracked_shots_empty")]
    pub tracked_shots: [Option<TrackedShot>; 2],
    /// Offline VR melee poses and a one-tick grenade release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked_combat: Option<TrackedCombat>,
}

fn tracked_shots_empty(shots: &[Option<TrackedShot>; 2]) -> bool {
    *shots == [None; 2]
}

fn millimetres(offset: glam::Vec3) -> [i16; 3] {
    offset.to_array().map(|v| {
        (v * 1000.0)
            .round()
            .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
    })
}

fn metres(offset: [i16; 3]) -> glam::Vec3 {
    glam::Vec3::from_array(offset.map(f32::from)) / 1000.0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedCombat {
    pub hands: [Option<TrackedHand>; 2],
    #[serde(default, skip_serializing_if = "tracked_hands_empty")]
    pub waypoints: [Option<TrackedHand>; 2],
    pub motion_epoch: u16,
    pub grenade: Option<TrackedThrow>,
}

fn tracked_hands_empty(hands: &[Option<TrackedHand>; 2]) -> bool {
    *hands == [None; 2]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedHand {
    offset: [i16; 3],
    rotation: [i16; 4],
}

impl TrackedHand {
    pub fn new(offset: glam::Vec3, rotation: glam::Quat) -> Self {
        Self {
            offset: millimetres(offset),
            rotation: rotation.to_array().map(PadState::quantize),
        }
    }

    pub(crate) fn pose(self) -> Option<(glam::Vec3, glam::Quat)> {
        let q = glam::Quat::from_array(self.rotation.map(f32::from));
        (q.length_squared() > 0.0).then(|| (metres(self.offset), q.normalize()))
    }

    pub(crate) fn hash_into(self, eat: &mut impl FnMut(&[u8])) {
        for value in self.offset.into_iter().chain(self.rotation) {
            eat(&value.to_le_bytes());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedThrow {
    pub weapon_class: u32,
    pub slot: u8,
    origin: [i16; 3],
    velocity: [i16; 3],
}

impl TrackedThrow {
    pub fn new(weapon_class: u32, slot: u8, origin: glam::Vec3, velocity: glam::Vec3) -> Self {
        Self {
            weapon_class,
            slot,
            origin: millimetres(origin),
            velocity: millimetres(velocity),
        }
    }

    pub(super) fn release(self, feet: glam::Vec3) -> (glam::Vec3, glam::Vec3) {
        (feet + metres(self.origin), metres(self.velocity))
    }
}

/// A sampled gun pose carried by tick inputs and replays. Offsets are in
/// millimetres from the soldier's feet in world axes, so locomotion moves
/// the muzzle with the player even on a frame that steps several ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedShot {
    pub grip: [i16; 3],
    pub muzzle: [i16; 3],
    pub forward: [i16; 3],
}

impl TrackedShot {
    pub fn new(grip: glam::Vec3, muzzle: glam::Vec3, forward: glam::Vec3) -> Self {
        let millimetres = |offset: glam::Vec3| {
            offset.to_array().map(|v| {
                (v * 1000.0)
                    .round()
                    .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
            })
        };
        Self {
            grip: millimetres(grip),
            muzzle: millimetres(muzzle),
            forward: forward.to_array().map(PadState::quantize),
        }
    }

    pub(super) fn grip(self, feet: glam::Vec3) -> glam::Vec3 {
        feet + glam::Vec3::from_array(self.grip.map(f32::from)) / 1000.0
    }

    pub(super) fn ray(self, feet: glam::Vec3) -> Option<(glam::Vec3, glam::Vec3)> {
        let f = glam::Vec3::from_array(self.forward.map(f32::from));
        (f != glam::Vec3::ZERO).then(|| {
            (
                feet + glam::Vec3::from_array(self.muzzle.map(f32::from)) / 1000.0,
                f.normalize(),
            )
        })
    }
}

/// A mouse click's choice on a spawn screen, carried in the pad so a replay
/// or a lockstep peer applies it on the same tick ([`PadState::pick`]). The
/// sim takes it only on the screen it belongs to, and a post only while it
/// is one of the slot's team's spawn posts that tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenPick {
    /// The side screen's row: 0 team 1, 1 team 2, anything else Auto Assign.
    Side(u8),
    /// A command post by index ([`SpawnPost::Post`]).
    Post(u16),
    /// A command walker's post ([`SpawnPost::Walker`]).
    Walker { index: u32, gen: u32 },
    /// Issue #128: a class screen's soldier, by the team's raw class index
    /// (the line-up's [`crate::sim::Sim::spawn_class_indices`] entry).
    Class(u8),
}

impl ScreenPick {
    /// The pick of a spawn-map post.
    pub fn post(post: SpawnPost) -> Self {
        match post {
            SpawnPost::Post(i) => ScreenPick::Post(i),
            SpawnPost::Walker(h) => ScreenPick::Walker {
                index: h.index,
                gen: h.gen,
            },
        }
    }

    /// The spawn-map post picked, `None` for a side row.
    pub fn spawn_post(self) -> Option<SpawnPost> {
        match self {
            ScreenPick::Side(_) | ScreenPick::Class(_) => None,
            ScreenPick::Post(i) => Some(SpawnPost::Post(i)),
            ScreenPick::Walker { index, gen } => {
                Some(SpawnPost::Walker(VehicleHandle { index, gen }))
            }
        }
    }

    /// The side row picked, `None` for a post or a class.
    pub fn side(self) -> Option<super::spawn::SideChoice> {
        use super::spawn::SideChoice;
        match self {
            ScreenPick::Side(0) => Some(SideChoice::Team1),
            ScreenPick::Side(1) => Some(SideChoice::Team2),
            ScreenPick::Side(_) => Some(SideChoice::Auto),
            ScreenPick::Post(_) | ScreenPick::Walker { .. } | ScreenPick::Class(_) => None,
        }
    }
}

impl PadState {
    pub fn pressed(&self, bit: u32) -> bool {
        self.buttons & bit != 0
    }

    /// Axis as f32 in [-1, 1] (i16::MIN maps to -1.0 exactly via the /32767
    /// convention with a final clamp).
    pub fn axis(v: i16) -> f32 {
        (f32::from(v) / 32767.0).clamp(-1.0, 1.0)
    }

    /// Quantize an f32 axis in [-1, 1] to the log-exact i16 form.
    pub fn quantize(v: f32) -> i16 {
        (v.clamp(-1.0, 1.0) * 32767.0) as i16
    }

    /// Left-stick axes for a level heading in the body's local frame.
    pub(crate) fn walk_axes(yaw: f32, heading: glam::Vec3) -> (i16, i16) {
        let (sy, cy) = crate::fmath::sin_cos(yaw);
        (
            Self::quantize(heading.dot(glam::Vec3::new(cy, 0.0, -sy))),
            Self::quantize(heading.dot(glam::Vec3::new(-sy, 0.0, -cy))),
        )
    }

    pub fn look(&self) -> (f32, f32) {
        (self.mx as f32 * LOOK_UNIT, self.my as f32 * LOOK_UNIT)
    }

    pub fn has_look(&self) -> bool {
        self.mx != 0 || self.my != 0
    }

    pub fn mouse_aim(&self) -> bool {
        self.pressed(buttons::MOUSE_AIM)
    }

    pub fn quantize_look(rad: f64) -> i32 {
        (rad / f64::from(LOOK_UNIT))
            .round()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    }

    pub fn clear_look(&mut self) {
        self.mx = 0;
        self.my = 0;
    }

    /// The fields a frame's pad gives only its first tick: the mouse look,
    /// the fire lag and the screen pick.
    pub fn clear_once(&mut self) {
        self.clear_look();
        self.fire_lag = 0;
        self.pick = None;
        if let Some(combat) = self.tracked_combat.as_mut() {
            combat.waypoints = [None; 2];
            combat.grenade = None;
        }
    }

    /// Whether [`PadState::clear_once`] would change anything.
    pub fn has_once(&self) -> bool {
        self.has_look()
            || self.fire_lag != 0
            || self.pick.is_some()
            || self.tracked_combat.is_some_and(|combat| {
                combat.grenade.is_some() || !tracked_hands_empty(&combat.waypoints)
            })
    }

    /// The fire lag of a press drawn `drawn` (0..1) of the way into the
    /// next tick's turn.
    pub fn lag_of(drawn: f32) -> u8 {
        ((1.0 - drawn.clamp(0.0, 1.0)) * 255.0).round() as u8
    }

    /// The share of the tick's turn taken before the shot (1 at lag 0).
    pub fn fire_share(&self) -> f32 {
        Self::lag_share(self.fire_lag)
    }

    /// The share of the turn a fire lag stands for. A reticle drawn at
    /// `lag_share(lag_of(s))` is drawn where its press fires, to the bit.
    pub fn lag_share(lag: u8) -> f32 {
        1.0 - f32::from(lag) / 255.0
    }
}

/// Button bits a menu or prompt has taken: they are kept from play until
/// they are released, so the press that answered the menu is not also the
/// next reader's press (BF1 issues a held order once, re-squad-orders §1).
/// [`HeldEat::eat`] may name more bits than are held; the next
/// [`HeldEat::filter`] keeps only those still down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldEat(pub u32);

impl HeldEat {
    pub fn eat(&mut self, bits: u32) {
        self.0 |= bits;
    }

    /// The held bits play may see: a released bit leaves the mask for good.
    pub fn filter(&mut self, held: u32) -> u32 {
        self.0 &= held;
        held & !self.0
    }

    pub fn is_clear(&self) -> bool {
        self.0 == 0
    }
}

/// Deterministic input log: seed + per-tick pad states.
///
/// FLAT layout: `ticks` holds `slots` pads per tick back to back, so tick `t`
/// slot `s` is `ticks[t * slots + s]`. `slots` defaults to 1 on load, which is
/// exactly what the pre-P9 single-player logs on disk (no `slots` field) mean.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputLog {
    pub seed: u32,
    /// Player slots recorded per tick (>= 1).
    #[serde(default = "InputLog::one_slot")]
    pub slots: u8,
    pub ticks: Vec<PadState>,
}

impl Default for InputLog {
    fn default() -> Self {
        Self {
            seed: 0,
            slots: 1,
            ticks: Vec::new(),
        }
    }
}

impl InputLog {
    fn one_slot() -> u8 {
        1
    }

    /// Slots per tick, never 0 (a log claiming 0 slots is read as 1).
    pub fn slot_count(&self) -> usize {
        usize::from(self.slots).max(1)
    }

    /// Recorded ticks (a trailing partial tick is dropped).
    pub fn tick_count(&self) -> usize {
        self.ticks.len() / self.slot_count()
    }

    /// One slice of pads per tick, ready for [`Sim::step`].
    pub fn frames(&self) -> impl Iterator<Item = &[PadState]> {
        self.ticks.chunks_exact(self.slot_count())
    }
}

/// What a player's acquisition can pick (card HTGT, `analysis/re-target-hud.md`
/// §2 [O]): a soldier, or a vehicle or building turret — the PS2's candidates
/// are every collision object that is alive (or a building) with health.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AimTarget {
    Unit(UnitHandle),
    Vehicle(VehicleHandle),
    /// A dispensed auto-turret by its id: a building to the PS2's acquisition
    /// (`re-portable-turret.md` 10).
    Turret(u64),
    /// A remote droid by its id. Only ever the reticle's pick (its name,
    /// health and colour; the maintainer: "don't aim assist remote droids"):
    /// it has no [`Candidate`], so no magnet can hold it.
    Droid(u64),
    Station(u16),
}

impl AimTarget {
    /// The unit, when the target is one.
    pub fn unit(self) -> Option<UnitHandle> {
        match self {
            AimTarget::Unit(h) => Some(h),
            AimTarget::Vehicle(_)
            | AimTarget::Turret(_)
            | AimTarget::Droid(_)
            | AimTarget::Station(_) => None,
        }
    }

    /// The vehicle or turret, when the target is one.
    pub fn vehicle(self) -> Option<VehicleHandle> {
        match self {
            AimTarget::Vehicle(h) => Some(h),
            AimTarget::Unit(_)
            | AimTarget::Turret(_)
            | AimTarget::Droid(_)
            | AimTarget::Station(_) => None,
        }
    }

    pub(crate) fn hash_into(self, eat: &mut impl FnMut(&[u8])) {
        let (tag, i, g) = match self {
            AimTarget::Unit(h) => (0x55, h.index, h.gen),
            AimTarget::Vehicle(h) => (0x56, h.index, h.gen),
            AimTarget::Turret(id) => (0x54, id as u32, (id >> 32) as u32),
            AimTarget::Droid(id) => (0x44, id as u32, (id >> 32) as u32),
            AimTarget::Station(i) => (0x53, u32::from(i), 0),
        };
        eat(&[tag]);
        eat(&i.to_le_bytes());
        eat(&g.to_le_bytes());
    }
}

/// What the acquisition and the assist read of a candidate.
pub(super) struct Candidate {
    /// The PS2's team nibble: `None` = team 0 (an empty vehicle, an unowned
    /// turret).
    pub(super) team: Option<u8>,
    /// The object kind the weapon's `target_kind` tests ([`HealthType`]).
    pub(super) kind: u32,
    /// The acquisition's bounds: centre and radius.
    pub(super) ctr: Vec3,
    pub(super) r: f32,
    /// Where the LOS ray aims.
    pub(super) aim: Vec3,
    pub(super) vel: Vec3,
    /// The assist's target radius (a soldier's capsule, a vehicle's bounds).
    assist_r: f32,
    /// The assist's target centre.
    pub(super) assist_ctr: Vec3,
    /// A vehicle's hull and a turret's building, which the LOS ray passes.
    pub(super) hull: Option<VehicleHandle>,
    pub(super) building: Option<u32>,
}

/// The sticky target's cone widening while FIRE is held, π/4 (0x3f490fdb
/// @0x25f4a8, `analysis/re-aim-assist.md` §3.3).
const STICKY_WIDEN: f32 = std::f32::consts::FRAC_PI_4;

/// OURS (the maintainer, fourth playtest 2026-11-21): the kinds a sniper
/// rifle's magnet never takes, HealthType Vehicle (every ground vehicle,
/// walker and flyer of that type). The discs' snipers author
/// `TargetVehicle 0` and no magnet at all; the port's sniper magnet
/// (`WeaponClass::give_sniper_assist`) is an addition. Mounts that author
/// HealthType Animal or Droid (tauntaun, kaadu, droideka) keep the
/// disc's soldier kinds.
pub const SNIPER_NO_MAGNET_KINDS: u32 = 1 << crate::weapon::HealthType::Vehicle as u32;

/// OURS, PROVISIONAL: the aim stick's deflection toward a challenger, past
/// which the player is steering to it ([`Sim::acquire_magnet_steering`]).
pub const MAGNET_STEER: f32 = 0.2;
/// OURS, PROVISIONAL: how long (s) a held magnet out of sight is kept.
pub const MAGNET_LOS_GRACE: f32 = 0.25;

/// How the player moves the aim this tick, for the magnet's hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steer {
    /// The aim stick, (right, up) in -1..1.
    Stick(glam::Vec2),
    /// The mouse (no assist; the PS2's tournament every tick).
    Mouse,
    /// A tracked weapon points directly from its muzzle.
    Tracked(TrackedShot),
}

impl Steer {
    /// The pad's steer.
    pub fn of(pad: &PadState) -> Self {
        if let Some(shot) = pad.tracked_shots[0] {
            Steer::Tracked(shot)
        } else if pad.mouse_aim() {
            Steer::Mouse
        } else {
            Steer::Stick(glam::Vec2::new(
                PadState::axis(pad.rx),
                PadState::axis(pad.ry),
            ))
        }
    }
}

/// FUN_00241b98 in its 3-D mode (`re-aim-assist.md` §3.4): `t + 16·d²` for a
/// target of radius `r` centred `ctr`, seen from `pos` along the unit `dir`
/// — `t` its distance along the axis (0 to `maxd + r`), `d` its distance
/// off it, inside the cone of radius `r + t·slope` — else −1. Lower is
/// better.
/// What [`Sim::assisted`] returns: the assisted pad, the slot's timer after
/// it and its lead (`None`: the lead is off).
pub(super) type Assisted = (PadState, AssistState, Option<(AimTarget, Lead)>);

/// What [`Sim::assist_lead_point`] returns: the point the pull aims at, the
/// velocity term 1 matches while the pull is live, the lead to keep.
pub(super) type LeadPoint = (Option<Vec3>, Option<Vec3>, Option<(AimTarget, Lead)>);

/// What [`Sim::assist_lead_point`] reads.
pub(super) struct LeadAsk<'a> {
    pub(super) slot: usize,
    pub(super) m: AimTarget,
    /// The target's assist centre and velocity.
    pub(super) center: Vec3,
    pub(super) vel: Vec3,
    /// Where the round leaves (the lead's flight starts there) and the
    /// aim ray's eye (the PS2's lead's origin).
    pub(super) from: Vec3,
    pub(super) eye: Vec3,
    pub(super) ord: &'a crate::weapon::OrdnanceClass,
    pub(super) lead_on: bool,
    /// A sniper rifle: a fast round's lead is cleared at once.
    pub(super) sniper: bool,
}

/// OURS (issue #164): the speed the assist leads a round of `ord` by. A
/// beam crosses its whole `Range` in the one tick it is cast (`Sim`'s beam
/// casting fires a bolt of `range / dt`), and its sweep rewinds the soldiers
/// by that speed (`unit::human_meet_lag`), so its lead is that speed's, not
/// the ordnance's `Velocity` (unauthored on BF2's award beam: 150 m/s,
/// which led a crossing runner metres ahead); a bolt's is its `Velocity`.
pub(super) fn lead_speed(ord: &crate::weapon::OrdnanceClass) -> f32 {
    match &ord.beam {
        Some(b) => b.range / crate::TICK_DT,
        None => ord.velocity,
    }
}

pub(crate) fn cone_score(r: f32, slope: f32, maxd: f32, pos: Vec3, dir: Vec3, ctr: Vec3) -> f32 {
    let v = ctr - pos;
    let t = v.dot(dir);
    if t < 0.0 || t > maxd + r {
        return -1.0;
    }
    let d2 = (v - dir * t).length_squared();
    let rr = r + t * slope;
    if d2 > rr * rr {
        return -1.0;
    }
    t + 16.0 * d2
}

impl Sim {
    /// The tick's pads with each slot's [`Sim::held_eaten`] buttons taken
    /// out; `None` (no copy) while no slot holds one. A slot with no pad
    /// this tick has released everything.
    pub(super) fn eat_held_pads(&mut self, pads: &[PadState]) -> Option<Vec<PadState>> {
        if self.held_eaten.iter().all(HeldEat::is_clear) {
            return None;
        }
        let mut out = pads.to_vec();
        for (slot, held) in self.held_eaten.iter_mut().enumerate() {
            match out.get_mut(slot) {
                Some(p) => p.buttons = held.filter(p.buttons),
                None => *held = HeldEat::default(),
            }
        }
        Some(out)
    }

    /// What the acquisition reads of `t`, `None` when it is gone. A
    /// vehicle's bounds are its `aim_sphere` (a building turret's building),
    /// else its blast sphere (card VDTH; PROVISIONAL: the PS2 takes the
    /// object's bounds box), centred in its frame.
    pub(super) fn aim_candidate(&self, t: AimTarget) -> Option<Candidate> {
        match t {
            AimTarget::Unit(h) => {
                let u = self.unit(h).filter(|u| u.cloak.visible())?;
                let (ctr, r) = u.aim_bounds();
                let cap = u.capsule();
                Some(Candidate {
                    team: Some(u.team),
                    kind: u.kind(),
                    ctr,
                    r,
                    aim: u.aim_point(),
                    vel: u.soldier.vel,
                    assist_r: cap.radius,
                    assist_ctr: cap.center(),
                    hull: None,
                    building: None,
                })
            }
            AimTarget::Vehicle(h) => {
                let v = self.vehicle(h).filter(|v| v.health.alive())?;
                let (c, r) = match (v.aim_sphere, self.blast_setup.get(v.class as usize)) {
                    (Some(s), _) => s,
                    (None, Some(Some(b))) => (b.sphere_centre, b.sphere_radius),
                    _ => (Vec3::ZERO, 0.0),
                };
                let ctr = v.pos + v.rot * c;
                Some(Candidate {
                    team: v.team,
                    kind: v.health.health_type as u32,
                    ctr,
                    r,
                    aim: ctr,
                    vel: v.vel,
                    assist_r: r,
                    assist_ctr: ctr,
                    hull: Some(h),
                    building: v.instance,
                })
            }
            AimTarget::Droid(_) => None,
            AimTarget::Station(i) => {
                let s = self
                    .stations
                    .get(usize::from(i))
                    .filter(|s| !s.destroyed && s.health.max > 0.0 && s.health.alive())?;
                Some(Candidate {
                    team: s.team,
                    kind: s.health.health_type as u32,
                    ctr: s.sphere_centre,
                    r: s.sphere_radius,
                    aim: s.sphere_centre,
                    vel: Vec3::ZERO,
                    assist_r: s.sphere_radius,
                    assist_ctr: s.sphere_centre,
                    hull: None,
                    building: s.instance,
                })
            }
            AimTarget::Turret(id) => {
                let t = self.live_turret(id)?;
                let ctr = t.centre();
                let r = crate::autoturret::RADIUS;
                Some(Candidate {
                    team: Some(t.team),
                    kind: self.turret_class(t)?.health_type as u32,
                    ctr,
                    r,
                    aim: ctr,
                    vel: t.vel,
                    assist_r: r,
                    assist_ctr: ctr,
                    hull: None,
                    building: None,
                })
            }
        }
    }

    /// BF1's soldier acquisition, the PlayerController's FUN_0025e098
    /// (`analysis/re-aim-assist.md` §3.3, channel 0): keep the sticky
    /// magnet while it stays in the cone (widened by π/4 while FIRE is held)
    /// with a clear line; otherwise run the tournament over the units and
    /// vehicles in the query box — the lowest [`cone_score`] with a clear
    /// line wins, and once a filter-passing target is held only
    /// filter-passing candidates may replace it. The winner is the magnet
    /// only when it passes the weapon's Target* bits and lies within
    /// LockOnRange + r; it is the reticle's pick either way
    /// (`Sim::reticle_pick`), which the HUD's target readout shows
    /// (`analysis/re-target-hud.md` §2 [O], card HTGT).
    ///
    /// The candidates are alive units on foot, alive vehicles and building
    /// turrets but the shooter's own vehicle, and dispensed auto-turrets
    /// (BF2 B2:236430-236440:
    /// alive or a building; a rider is out of the collision world, so its
    /// vehicle stands for it). Port choices: units first in `alive_units()`
    /// order, then vehicles in index order (the PS2's collision-list order
    /// is [H]); the relation is same team = friend, team 0 = 0 (an empty
    /// vehicle, an unowned turret), else enemy (the PS2's default table for
    /// two armies); a destroyed turret is no candidate (the PS2 keeps a dead
    /// building; the port removes it); the query box is tested against each
    /// candidate's bounds sphere and has no 300 cap; the PS2's LockOffAngle
    /// hold (launchers only) and channel 1 are not ported.
    ///
    /// OURS (issue #39 and the maintainer, 2026-10-29: "another bot walks
    /// near the bot I was aiming at and the aim assist just flips over"):
    /// on the PS2 a challenger that scores lower than the held magnet takes
    /// it. Here a held magnet is kept while it is alive, in the held cone
    /// and in sight (out of sight up to [`MAGNET_LOS_GRACE`]), whatever a
    /// challenger scores; on the stick it changes hands only when the stick
    /// pushes past [`MAGNET_STEER`] toward the challenger (the tournament
    /// then over the enemies on that side). A mouse keeps the PS2's rule.
    /// (The tests' entry: the tick calls [`Sim::acquire_magnet_steering`].)
    #[cfg(test)]
    pub(super) fn acquire_magnet(&mut self, slot: usize, ph: UnitHandle, fire_held: bool) {
        self.acquire_magnet_steering(slot, ph, fire_held, Steer::Stick(glam::Vec2::ZERO));
    }

    /// [`Sim::acquire_magnet`] with how the player steers the aim.
    pub(super) fn acquire_magnet_steering(
        &mut self,
        slot: usize,
        ph: UnitHandle,
        fire_held: bool,
        steer: Steer,
    ) {
        let hidden_before = self.magnet_hidden.get(slot).copied().unwrap_or(0);
        if let Some(h) = self.magnet_hidden.get_mut(slot) {
            *h = 0;
        }
        let Some(p) = self.unit(ph) else {
            self.magnet[slot] = None;
            self.reticle_pick[slot] = None;
            return;
        };
        // A player flying a remote droid aims with it: the pick (the
        // reticle's colour) is the droid's, from its muzzle along its aim
        // with its blaster's ranges; it pulls no magnet, so the idle body
        // is never turned.
        let droid = self
            .controlled_droid(ph)
            .map(|d| (d.muzzle(), d.aim_frame().0, d.weapon_class));
        // OURS (issue #164): a human gunner in a building turret takes his
        // magnet along the seat's camera ray with the seat's first weapon,
        // on the turret magnet's own reach, cone and kinds (`seat_magnet`;
        // the weapon's authored Target* bits are left as they are).
        let seat = droid.is_none().then(|| self.gunner_turret(ph)).flatten();
        let class = match (droid, seat) {
            (Some(d), _) => d.2,
            (None, Some(s)) => s.class,
            (None, None) => p.weapon_class,
        };
        let c = &self.weapon_classes[class];
        let (er, lor, angle, kind_bits, team_bits) = match seat {
            Some(_) => {
                let s = super::seat_assist::seat_magnet(c);
                (c.extreme_range.fmax(s.reach), s.reach, s.angle, s.kinds, 1)
            }
            None => {
                // A heavy launcher may help aim an unguided shot at infantry
                // at half strength. Keep its authored guidance kinds
                // separate: only this passive magnet gains soldier kinds
                // (issue #164).
                let kind_bits = if p.mount.is_none() && c.rocket_launcher() {
                    c.target_kind | TARGET_SOLDIER_KINDS
                } else if c.is_sniper_rifle() {
                    // OURS (the maintainer, fourth playtest 2026-11-21): a
                    // sniper rifle's magnet never takes a vehicle or an
                    // aircraft (HealthType Vehicle), whatever its class
                    // authors; the reticle's pick still reads it.
                    c.target_kind & !SNIPER_NO_MAGNET_KINDS
                } else {
                    c.target_kind
                };
                (
                    c.extreme_range,
                    c.magnet_reach(),
                    c.lock_on_angle,
                    kind_bits,
                    c.target_team,
                )
            }
        };
        // The cone is centred on the reticle's ray (`re-aim-assist.md`
        // §10.5), not on the view's centre.
        let (pos, dir) = match (droid, seat) {
            (Some((muzzle, aim, _)), _) => (muzzle, aim),
            (None, Some(s)) => (s.eye, s.view),
            (None, None) => match steer {
                Steer::Tracked(shot) if p.mount.is_none() => shot
                    .ray(p.soldier.pos)
                    .unwrap_or_else(|| p.aim_ray(self.ground_rules, self.views())),
                _ => p.aim_ray(self.ground_rules, self.views()),
            },
        };
        let own = p.mount.map(|m| m.vehicle);
        let own_building = own.and_then(|h| self.vehicle(h)).and_then(|v| v.instance);
        let rel = |c: &Candidate| -> i8 {
            match c.team {
                Some(t) if self.allied(p.team, t) => 1,
                Some(t) if self.hostile(p.team, t) => -1,
                _ => 0,
            }
        };
        let passes =
            |c: &Candidate| (team_bits >> (rel(c) + 1)) & 1 != 0 && (kind_bits >> c.kind) & 1 != 0;
        // The LOS ray stops r short of the aim point, on the shooter's side,
        // and passes the shooter's own vehicle and the target's hull.
        let clear = |c: &Candidate| {
            perception::los_seat(
                self,
                pos,
                c.aim + (pos - c.aim).normalize_or_zero() * c.r,
                crate::collision::HullFilter::Except([own, c.hull]),
                [own_building, c.building],
            )
        };
        let live = |t: AimTarget| match t {
            AimTarget::Unit(h) => self.unit(h).is_some_and(|u| u.mount.is_none()),
            AimTarget::Vehicle(h) => self.vehicle(h).is_some() && Some(h) != own,
            AimTarget::Turret(id) => self.live_turret(id).is_some(),
            AimTarget::Droid(_) | AimTarget::Station(_) => false,
        };

        let mut target = self.magnet[slot].filter(|&t| self.aim_candidate(t).is_some());
        let mut valid = target.is_some();
        let mut best = f32::MAX;
        let mut hidden = 0u8;
        // The stick's push toward a challenger (ours): only enemies on that
        // side of the held one may take it.
        let mut toward: Option<(Vec3, glam::Vec2)> = None;
        let right = dir.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(dir);
        if let Some((t, u)) = target.and_then(|t| Some((t, self.aim_candidate(t)?))) {
            let cone = angle + if fire_held { STICKY_WIDEN } else { 0.0 };
            // OURS (the assist's lead): the held magnet is kept while its
            // lead point is in the cone, where the reticle tracking it is.
            let lead = match self.assist_lead.get(slot).copied().flatten() {
                Some((held, l)) if held == t => l.offset,
                _ => Vec3::ZERO,
            };
            let s = cone_score(u.r, cone, er, pos, dir, u.ctr + lead);
            if s >= 0.0 && live(t) && !clear(&u) {
                hidden = hidden_before.saturating_add(1);
            }
            let grace = f32::from(hidden) * crate::TICK_DT <= MAGNET_LOS_GRACE;
            if s >= 0.0 && live(t) && grace {
                valid = passes(&u) && (u.ctr - pos).length() <= lor + u.r;
                best = match steer {
                    Steer::Mouse | Steer::Tracked(_) => s,
                    Steer::Stick(v) if v.length() > MAGNET_STEER => {
                        toward = Some((u.ctr, v));
                        s
                    }
                    Steer::Stick(_) => 0.0,
                };
            } else {
                target = None;
                valid = false;
                hidden = 0;
            }
        }
        if 0.0 < best {
            let mid = pos + dir * (er * 0.5);
            let units = self.alive_units().map(|(h, _)| AimTarget::Unit(h));
            let vehicles = self.alive_vehicles().map(|(h, _)| AimTarget::Vehicle(h));
            let turrets = self.turrets.iter().map(|t| AimTarget::Turret(t.id));
            for t in units.chain(vehicles).chain(turrets) {
                if t == AimTarget::Unit(ph) || !live(t) {
                    continue;
                }
                let Some(u) = self.aim_candidate(t) else {
                    continue;
                };
                let pass = passes(&u);
                if valid && !pass {
                    continue;
                }
                if (u.ctr - mid).abs().cmpgt(Vec3::splat(er + u.r)).any()
                    || (droid.is_none() && seat.is_none() && p.in_aim_box(u.ctr))
                {
                    continue;
                }
                if let Some((held, v)) = toward {
                    let off = u.ctr - held;
                    let side = glam::Vec2::new(off.dot(right), off.dot(up));
                    if v.dot(side.normalize_or_zero()) <= MAGNET_STEER {
                        continue;
                    }
                }
                let s = cone_score(u.r, angle, er, pos, dir, u.ctr);
                if 0.0 <= s && s < best && clear(&u) {
                    best = s;
                    target = Some(t);
                    valid = pass && (u.ctr - pos).length() <= lor + u.r;
                }
            }
        }
        let mut pick = target.and_then(|t| self.aim_candidate(t).map(|u| (t, rel(&u))));
        // [ours] The maintainer: a remote droid under the reticle shows its
        // name, health and colour and gets no aim assist. So it is read here,
        // past the magnet's choice, and only ever into the pick; the same
        // cone and score the other targets' picks use.
        let mut near = target
            .and_then(|t| self.aim_candidate(t))
            .map(|u| cone_score(u.r, angle, er, pos, dir, u.ctr))
            .filter(|&s| s >= 0.0)
            .unwrap_or(f32::MAX);
        for d in &self.droids {
            if !d.alive() || (d.owner == ph && d.controlled) {
                continue;
            }
            let r = crate::remote::RADIUS;
            let s = cone_score(r, angle, er, pos, dir, d.pos);
            if s < 0.0 || s >= near {
                continue;
            }
            let c = Candidate {
                team: Some(d.team),
                kind: 0,
                ctr: d.pos,
                r,
                aim: d.pos,
                vel: d.vel,
                assist_r: r,
                assist_ctr: d.pos,
                hull: None,
                building: None,
            };
            if clear(&c) {
                near = s;
                pick = Some((AimTarget::Droid(d.id), rel(&c)));
            }
        }
        // Finite-health buildings share the readout and relation color
        // (B2 FUN_003b3398:410036-410060, re-target-hud §2). Retain the
        // existing station readout's policy of not pulling infantry aim.
        for i in 0..self.stations.len() {
            if self
                .station_classes
                .get(usize::from(self.stations[i].class))
                .is_some_and(|sc| sc.hide_health_bar)
            {
                continue;
            }
            let t = AimTarget::Station(i as u16);
            let Some(c) = self.aim_candidate(t) else {
                continue;
            };
            let score = cone_score(c.r, angle, er, pos, dir, c.ctr);
            if score >= 0.0 && score < near && clear(&c) {
                near = score;
                pick = Some((t, rel(&c)));
            }
        }
        self.magnet[slot] = if valid && droid.is_none() {
            target
        } else {
            None
        };
        self.reticle_pick[slot] = pick;
        if let Some(h) = self.magnet_hidden.get_mut(slot) {
            *h = hidden;
        }
    }

    /// Apply core::aim_assist to slot `slot`'s pad against magnet `m`.
    pub(super) fn apply_assist(
        &mut self,
        slot: usize,
        ph: UnitHandle,
        m: AimTarget,
        pad: &PadState,
        dt: f32,
    ) -> PadState {
        let Some((out, st, lead)) = self.assisted(slot, ph, m, pad, dt) else {
            return *pad;
        };
        self.assist[slot] = st;
        if let Some(l) = lead {
            self.assist_lead[slot] = Some(l);
        }
        out
    }

    /// [`Sim::apply_assist`] without keeping its state ([`Assisted`]).
    /// `None` when the player or the magnet is gone (the pad as it is).
    pub(super) fn assisted(
        &self,
        slot: usize,
        ph: UnitHandle,
        m: AimTarget,
        pad: &PadState,
        dt: f32,
    ) -> Option<Assisted> {
        let (Some(p), Some(t)) = (self.unit(ph), self.aim_candidate(m)) else {
            return None;
        };
        // The pull steers the reticle's ray (card AIMA), not the chest's.
        let (_, lat, _) = p.aim_frame();
        let (eye, fwd) = p.aim_ray(self.ground_rules, self.views());
        let cap = p.capsule();
        let center = t.assist_ctr;
        let weapon = &self.weapon_classes[p.weapon_class];
        let sniper = weapon.is_sniper_rifle();
        let profile = self.assist_profile(slot);
        // The lead-on lead leaves where the round does (the fire point, the
        // scope point scoped); the PS2's from the eye.
        let from = if p.scope_path() {
            p.scope_point(self.ground_rules)
        } else {
            p.fire_point()
        };
        let (lead, lead_vel, kept) = self.assist_lead_point(
            &LeadAsk {
                slot,
                m,
                center,
                vel: t.vel,
                from,
                eye,
                ord: &weapon.ordnance,
                lead_on: profile.lead_on,
                sniper,
            },
            dt,
        );
        // Sign bridge: aim_assist yaw stick is POSITIVE-LEFT (BF1 f2
        // semantics); our rx is positive-right.
        let mut sticks = Sticks {
            move_mag: glam::Vec2::new(PadState::axis(pad.lx), PadState::axis(pad.ly))
                .length()
                .fmin(1.0),
            yaw: -PadState::axis(pad.rx),
            pitch: PadState::axis(pad.ry),
        };
        let env = AssistEnv {
            self_pos: eye,
            self_vel: p.soldier.vel,
            self_radius: cap.radius,
            aim_fwd: fwd,
            lat,
            target_center: center,
            target_vel: t.vel,
            target_radius: t.assist_r,
            lead_point: lead,
            turn_rate: p.consts.max_turn_speed,
            // Zoomed, the assist's rate is divided as the turn is
            // (`re-zoom.md` §6).
            zoom_factor: p.zoom.map(|z| z.divisor),
            lock_on_range: weapon.lock_on_range,
            // OURS (issue #164): a sniper rifle's terms all fade on its one
            // curve below, not the pull on the PS2's as well.
            range_falloff: !sniper,
            fire_held: pad.pressed(buttons::FIRE),
            armed: profile.armed,
            lead_vel,
            // OURS (C5): a scoped sniper rifle follows a share of its magnet
            // before the press (`aim_assist::SNIPER_FOLLOW`).
            follow: match sniper && p.scoped() {
                true => aim_assist::SNIPER_FOLLOW,
                false => 0.0,
            },
            // A full push, after the pad's sensitivity, as far as the
            // stick can go.
            look_scale: (LOOK_SCALE * profile.pad_look_sensitivity).fmin(1.0),
        };
        let mut st = self.assist.get(slot).copied().unwrap_or_default();
        let mut intensity = profile.intensity;
        if p.mount.is_none() && weapon.rocket_launcher() && matches!(m, AimTarget::Unit(_)) {
            intensity *= 0.5;
        }
        // A sniper rifle's curve (issue #164) and a lengthened blaster's
        // (`WeaponClass::give_bolt_assist`); 1 for any other weapon.
        intensity *= weapon.assist_range_scale((center - eye).length());
        aim_assist::apply(dt, &mut sticks, &env, &mut st, intensity);
        let out = if intensity <= 0.0 {
            *pad
        } else {
            PadState {
                rx: PadState::quantize(-sticks.yaw),
                ry: PadState::quantize(sticks.pitch),
                ..*pad
            }
        };
        Some((out, st, kept))
    }

    /// The point the assist's pull aims at for `ask` (the lead), the
    /// velocity term 1 matches while the pull is live (`None`: the PS2's
    /// term 1), and the slot's lead to keep (`None`: the lead is off).
    /// Shared by the soldier's assist and a building turret gunner's
    /// (`Sim::seat_assisted`).
    pub(super) fn assist_lead_point(&self, ask: &LeadAsk, dt: f32) -> LeadPoint {
        let ord = ask.ord;
        let speed = lead_speed(ord);
        let mut kept = None;
        let instant_sniper =
            ask.sniper && matches!(ask.m, AimTarget::Unit(_)) && crate::unit::fast_round(speed);
        let (lead, lead_vel) = if ask.lead_on && instant_sniper {
            // The beam sweeps its full range on the shot tick, and fast
            // rounds meet the soldier where he was at the press. Aim at
            // the interpolated body, clearing flight lead from the last gun.
            let offset = ask.vel * -crate::unit::HUMAN_SHOT_LAG;
            kept = Some((
                ask.m,
                Lead {
                    vel: ask.vel,
                    offset,
                },
            ));
            (Some(ask.center + offset), Some(ask.vel))
        } else if ask.lead_on {
            // OURS (`core::aim_assist`'s lead): the low-passed velocity times
            // the round's flight from where it leaves (the fire point, the
            // scope point scoped), plus the drop a falling round makes up.
            // The sweep meets the target where a tick left it: the flight's
            // last tick is met where it began, on average half a tick short
            // of the flight (term 1 carries the reticle along with the
            // target through the tick's move); a soldier is met
            // `HUMAN_SHOT_LAG` back, where the human sees him.
            let ahead = -0.5 * crate::TICK_DT
                - match ask.m {
                    AimTarget::Unit(_) => crate::unit::HUMAN_SHOT_LAG,
                    AimTarget::Vehicle(_)
                    | AimTarget::Turret(_)
                    | AimTarget::Droid(_)
                    | AimTarget::Station(_) => 0.0,
                };
            let fall = if ord.kind == crate::weapon::OrdKind::Shell {
                ord.gravity * crate::weapon::SHELL_G
            } else {
                0.0
            };
            let mut l = match self.assist_lead.get(ask.slot).copied().flatten() {
                Some((held, l)) if held == ask.m => l,
                _ => Lead::start(ask.vel),
            };
            // A fast round meets a soldier where he was at the press
            // (`unit::human_meet_lag`): no flight to lead.
            let instant = matches!(ask.m, AimTarget::Unit(_)) && crate::unit::fast_round(speed);
            let eased = l.step(dt, ask.vel, |v| {
                if instant {
                    return v * -crate::unit::HUMAN_SHOT_LAG;
                }
                lead_point(ask.center - ask.from, v, speed).map_or(Vec3::ZERO, |rel| {
                    let secs = rel.length() / speed.fmax(1e-3);
                    rel - (ask.center - ask.from) + v * ahead + Vec3::Y * (0.5 * fall * secs * secs)
                })
            });
            kept = Some((ask.m, l));
            (Some(ask.center + l.offset), Some(ask.vel + eased))
        } else {
            // Ballistic lead (FUN_0026d3f0, flat-fire branch — bolts have no
            // gravity). OURS (issue #164): a beam by `lead_speed` here too,
            // not by its ordnance `Velocity`. No shipped beam authors one
            // (the 150 m/s is the port's default, no PS2 value), and by it
            // the award beam's still stick hit 1 of 60 at 80 m, the reticle
            // dragged off the runner (60 of 60 by `lead_speed`). A bolt's
            // lead is the PS2's exactly.
            let lead = lead_point(ask.center - ask.eye, ask.vel, speed).map(|rel| ask.eye + rel);
            (lead, None)
        };
        (lead, lead_vel, kept)
    }

    /// The buttons unit `unit` pressed this tick (held now, not last tick);
    /// 0 for a bot or no such unit. Read by the black box.
    pub fn press_edges_of(&self, unit: usize) -> u32 {
        self.press_edges.get(unit).copied().unwrap_or(0)
    }

    /// The aim magnet of player slot `slot` (`None` when that slot has no
    /// target, or no such slot). The HUD reads slot 0.
    pub fn magnet_at(&self, slot: usize) -> Option<AimTarget> {
        self.magnet.get(slot).copied().flatten()
    }

    /// Run a whole input log from scratch; returns the final hash.
    pub fn run_log(log: &InputLog) -> u64 {
        let mut sim = Sim::new(log.seed);
        for pads in log.frames() {
            sim.step(pads);
        }
        sim.hash()
    }
}

#[cfg(test)]
mod tests;
