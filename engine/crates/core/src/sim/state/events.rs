//! What the sim tells the game: `Event`, `Call` and `DeathCause`.

use super::*;

/// Things that happened during a tick (drained by the game layer for HUD,
/// audio, traces and Tier-4 artifacts).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// A Space Assault team reached the score limit: its win line and the
    /// other side's lose line play now, and the round ends
    /// [`SPACE_END_TICKS`](crate::sim::SPACE_END_TICKS) later.
    SpaceScoreReached {
        team: u8,
    },
    SpaceLinkChanged {
        kind: u8,
        index: u16,
        up: bool,
    },
    SpaceObjectiveDown {
        objective: u16,
        owner: u8,
    },
    FlagPickedUp {
        flag: u8,
        unit: UnitHandle,
        team: u8,
    },
    FlagDropped {
        flag: u8,
        unit: UnitHandle,
        team: u8,
        pos: Vec3,
    },
    FlagCaptured {
        flag: u8,
        unit: UnitHandle,
        team: u8,
    },
    FlagReturned {
        flag: u8,
        team: u8,
    },
    FlagReset {
        flag: u8,
    },
    /// A ground 1-flag carry ran past its limit ([`crate::sim::ctf::ONE_FLAG_CARRY_LIMIT`]);
    /// a [`Event::FlagReset`] for the same flag follows.
    FlagCarryTimeout {
        flag: u8,
    },
    MineBlast {
        pos: Vec3,
        weapon_class: u32,
        cause: crate::mine::Detonation,
    },
    MineTick {
        pos: Vec3,
        weapon_class: u32,
    },
    Cloak {
        unit: UnitHandle,
        weapon_class: u32,
        pos: Vec3,
    },
    DroidCharge {
        pos: Vec3,
        weapon_class: u32,
    },
    GuidedGone {
        pos: Vec3,
        weapon_class: u32,
        end: crate::guided::GuidedEnd,
    },
    DroidGone {
        pos: Vec3,
        weapon_class: u32,
        end: crate::remote::DroidEnd,
    },
    TurretGone {
        pos: Vec3,
        weapon_class: u32,
        end: crate::autoturret::TurretEnd,
    },
    /// An immediate emitter contact, using its actual chain origin.
    ForceHit {
        owner: UnitHandle,
        target: crate::projectile::Target,
        from: Vec3,
        pos: Vec3,
        weapon_class: u32,
        blocked: bool,
        charge: f32,
    },
    /// A weapon-owned explosion; damage has already run through Sim::explode.
    WeaponBlast {
        pos: Vec3,
        weapon_class: u32,
    },
    /// A round or blast hurt an auto-turret: what the attacker's hit flash
    /// reads (B2 `FUN_001e0580`'s `FUN_0035fd50`, any victim of enemy relation).
    TurretHit {
        shooter: UnitHandle,
        turret: u64,
        team: u8,
        damage: f32,
        health_left: f32,
    },
    Ability {
        unit: UnitHandle,
        weapon_class: u32,
        pos: Vec3,
        charge: f32,
    },
    /// A paid cutter pulse for presentation. Slicing has amount=0: it
    /// changes the slice meter, never health or repair-score credit.
    Repair {
        unit: UnitHandle,
        weapon_class: u32,
        target: crate::projectile::Target,
        pos: Vec3,
        /// Health actually restored, zero for a slice pulse.
        amount: f32,
    },
    /// A seat switch would remove a gunner holding a live tow cable.
    TowSeatLocked {
        unit: UnitHandle,
    },
    /// `[ours]` (2026-11-19): a hero pressed use at a command post, where
    /// he may not change class ([`Sim::hero_locked`]).
    HeroClassLocked {
        unit: UnitHandle,
    },
    Shot {
        unit: UnitHandle,
        /// The weapon class that fired: the unit's own on foot, the seat
        /// gun's for a rider (card VSND - its `FireSound` is the gun's).
        weapon_class: u32,
        origin: Vec3,
        dir: Vec3,
    },
    /// An emitter shot's lightning link (card UORDE,
    /// `analysis/re-ordnance-kinds.md` §8): the instant query drew an arc
    /// from `from` to `to`. Render-only; the damage is already in
    /// [`Event::Hit`] / [`Event::VehicleHit`]. `weapon_class` indexes
    /// [`Sim::weapon_classes`] (its emitter's `LightningEffect` names the
    /// arc).
    Emitter {
        unit: UnitHandle,
        weapon_class: u32,
        from: Vec3,
        to: Vec3,
    },
    FallDamage {
        victim: UnitHandle,
        damage: f32,
        health_left: f32,
    },
    Hit {
        /// Presentation metadata only: a direct contact that plays the hit
        /// pose and sets the death side: a round (including a zero-damage
        /// shield contact), a saber swing or throw, or Force choke. Splash,
        /// fat rays, emitters (Force push, pull, lightning) and burns are
        /// not. Never hashed or read to drive gameplay.
        direct: bool,
        shooter: UnitHandle,
        victim: UnitHandle,
        /// The health the hit took (after the shield and the scales; 0 for
        /// a hit the shield swallowed).
        damage: f32,
        /// Bolt age at impact (seconds) — distance = age × velocity; 0 for
        /// a bolt that struck in its first update, [`BLAST_AGE`] for a
        /// blast.
        age: f32,
        /// The victim's health after the hit (0 or less: it killed). The hurt
        /// cry's 2 % test reads it (card UCRY, `analysis/re-unit-chatter.md`
        /// 2.7: B1 `FUN_001bc190` 64387).
        health_left: f32,
        /// The way the shot travelled, unit length (card HATK: the HUD's
        /// hit-direction chevrons, `analysis/re-hud-attacker.md` §3): a
        /// bolt's velocity; a blast's victim centre less the blast centre
        /// (PROVISIONAL, §10), zero when they coincide.
        dir: Vec3,
        /// The shooter's damage-dealt and the victim's damage-taken buff
        /// multipliers (the two factors of `Sim::buff_scale`: War Hero 1.5,
        /// Guardian 0.5, a power-up) at the moment of the hit, so a reader
        /// sees them even when the hit killed and the same tick's
        /// `tick_buffs` then reset the corpse's buffs, a timer ran out or a
        /// cheat was switched (#173 black box). `damage` already includes
        /// them. Presentation only: never hashed, never read by the sim.
        dealt: f32,
        taken: f32,
    },
    Kill {
        shooter: UnitHandle,
        victim: UnitHandle,
    },
    /// A bolt's hit on a prim with a HitLocation factor over 1 that took
    /// health: a soldier's head (beside its [`Event::Hit`]) or a vehicle's
    /// weak part, x2 or x4 on a ground map (beside its [`Event::VehicleHit`]).
    /// The PS2's critical hit, which lights BF2's `hitCritical` reticle
    /// flash for its shooter (`analysis/re-target-hud.md` §12: B2
    /// `FUN_001dfb38` hands the factor to the shooter's hit timer
    /// `FUN_00350558`). `victim` is a [`Target::Unit`] or a
    /// [`Target::Vehicle`]; `weapon_class` indexes [`Sim::weapon_classes`].
    /// The HUD keeps the flash to a sniper rifle on a head and a rocket
    /// launcher on a vehicle (hitmark, the maintainer 2026-10-28).
    ///
    /// [`Target::Unit`]: crate::projectile::Target::Unit
    /// [`Target::Vehicle`]: crate::projectile::Target::Vehicle
    CriticalHit {
        shooter: UnitHandle,
        victim: crate::projectile::Target,
        weapon_class: usize,
    },
    /// Card DROIDDEATH (`analysis/re-droid-death.md`): a dead droid took the
    /// chunk death at its death block - after the [`Event::Kill`] (or
    /// [`Event::EnvDeath`]) of the same death, which the PS2 decides at the
    /// damage. The game draws the class's `ExplosionName` effect at `pos`
    /// (the body's sphere centre) and stops drawing the body; the item drop
    /// follows as on any death. `team` / `class` index [`Sim::classes`];
    /// `scale` is the chunks' launch scale ([`crate::unit::chunk_scale`]).
    DroidBurst {
        unit: UnitHandle,
        pos: Vec3,
        team: u8,
        class: u8,
        scale: f32,
    },
    Droideka {
        unit: UnitHandle,
        pos: Vec3,
        cue: crate::droideka::Cue,
    },
    /// Authored ExplosionExpire at the final flight position; effects and sound
    /// resolve this class separately from its impact explosion.
    OrdnanceExpired {
        pos: Vec3,
        weapon_class: u32,
    },
    BoltExpired {
        pos: Vec3,
        /// The bolt STRUCK something at `pos` — the terrain sheet, a world
        /// model or a hull — rather than running out of life in the air. The fx puff and
        /// the impact sound key off this, and neither cares which it was.
        struck: bool,
    },
    /// A bolt struck `surface` at `pos` (card FXP3): the fx layer spawns the
    /// ordnance's impact effect and its explosion's (`analysis/re-fx.md` §7,
    /// B1 FUN_00276810). Alongside [`Event::BoltExpired`] or [`Event::Hit`],
    /// never instead; the sim never reads it. `dir` is the bolt's unit
    /// direction, `weapon_class` indexes [`Sim::weapon_classes`], and a
    /// struck hull names its `vehicle` (the effect rides it).
    Impact {
        pos: Vec3,
        dir: Vec3,
        weapon_class: u32,
        surface: crate::impact::Surface,
        vehicle: Option<crate::vehicle::VehicleHandle>,
    },
    /// AI shed by the no-overspawn rule when a player took the last slots
    /// (or bleed dropped the pool below the live count).
    Despawn {
        unit: UnitHandle,
    },
    Respawn {
        unit: UnitHandle,
    },
    /// A reload started (ReloadSound hook).
    Reload {
        unit: UnitHandle,
        weapon_class: u32,
    },
    /// `unit` selected the weapon `weapon_class` with a switch input (its
    /// `WeaponChangeSound`, re-weapon-sounds.md §7.1).
    WeaponSelect {
        unit: UnitHandle,
        weapon_class: u32,
    },
    /// A human pressed the trigger on a weapon that refused it
    /// ([`crate::weapon::WeaponState::press_clicks`]): `weapon_class`'s
    /// `FireEmptySound` at `pos`, the shooter or the droid it flies (§7.3).
    FireEmpty {
        unit: UnitHandle,
        weapon_class: u32,
        pos: Vec3,
    },
    /// A grenade left `unit`'s hand (card GREN): the weapon's FireSound and
    /// the drawn throw. `weapon_class` indexes [`Sim::weapon_classes`].
    Throw {
        unit: UnitHandle,
        weapon_class: u32,
        origin: Vec3,
    },
    /// A thrown grenade touched something and bounced, stuck or came to rest
    /// (its `CollisionOtherSound`); `water` for the water's surface.
    StickyContact {
        pos: Vec3,
        weapon_class: u32,
        water: bool,
    },
    /// A thrown grenade's fuse ran out at `pos`: its `ExplosionExpire` class
    /// went off there (the damage is already dealt, [`Sim::explode`]).
    StickyBlast {
        pos: Vec3,
        weapon_class: u32,
    },
    /// A player slot gave a squad order (card SQACK). `kind` is
    /// [`crate::squad::Order`]'s byte (0 follow, 1 hold, 2 at ease, 3 move
    /// out, 4 pile in, 5 everyone out); `units` is how many bots are in its reach — pushed even when
    /// that is 0: the player's line plays whether or not anyone hears it.
    Command {
        slot: u8,
        kind: u8,
        units: u8,
    },
    /// `unit` took slot `slot`'s order at its think and answers "yes" —
    /// whatever the order then makes it do. `did`: the order changed what
    /// the unit does (it now follows or holds, or was released by it) — the
    /// HUD's count (card SQHUD).
    OrderTaken {
        unit: crate::unit::UnitHandle,
        slot: u8,
        did: bool,
    },
    /// Card UCALL: a bot asks for one of BF1's combat calls (its class's
    /// `AcquiredTargetSound`, `FleeSound`, `HeardEnemySound`;
    /// re-unit-chatter.md 2.2-2.4). On a BF2 map only the tracker's take
    /// and the grenade warning, which ask BF2's `VOSound` lines (card UVO2).
    Call {
        unit: crate::unit::UnitHandle,
        call: Call,
    },
    /// An authored saber combo, hit or deflect sound at its unit.
    ComboSound {
        unit: UnitHandle,
        weapon_class: u32,
        sound_hash: u32,
    },
    /// A saber blade touched something at `pos`: the fx layer spawns the
    /// saber class's `HitEffect`, or its `DeflectEffect` for a block. The sim
    /// never reads it.
    SaberContact {
        pos: Vec3,
        weapon_class: u32,
        deflect: bool,
    },
    /// Confirmed contact for the attacking VR controller's haptics.
    SaberHandContact {
        attacker: UnitHandle,
        hand: u8,
        pos: Vec3,
        blocked: bool,
    },
    /// The thrown saber's `HitSound`, which the PS2 plays at the first victim
    /// of the update (B2 FUN_0031d688), not at the thrower.
    SaberThrowHit {
        pos: Vec3,
        weapon_class: u32,
    },
    HeroOffered {
        unit: UnitHandle,
        class: u8,
    },
    Captured {
        cp: u32,
        team: u8,
    },
    Neutralized {
        cp: u32,
        by: u8,
    },
    /// Owner units recovered a post being neutralized.
    Saved {
        cp: u32,
        team: u8,
    },
    /// BF2 rule: tickets hit 0 (or domination timer expired) → round over.
    TeamDefeated {
        team: u8,
    },
    /// The round's time limit ran out ([`Sim::time_limit`]): `winner` is the
    /// team with more reinforcements, or [`OUTCOME_DRAW`] when they are equal.
    TimeUp {
        winner: u8,
    },
    /// The world killed a unit: a mission death region, the kill floor, a
    /// lethal landing and the like, with no attacker to credit. See
    /// [`Sim::kill_environment`]: a fall-type death after a forced move is
    /// an [`Event::Kill`] followed by an [`Event::ForcedDeath`] instead.
    EnvDeath {
        unit: UnitHandle,
        cause: DeathCause,
    },
    /// Issue #173 [ours]: a fall-type death credited to the attacker of a
    /// forced move (`sim/fall_credit.rs`), right after its [`Event::Kill`].
    /// It keeps the world's `cause` (a fall, the kill floor, a death region,
    /// a landing under the map) for the black box; it is not a second death,
    /// so a consumer that counts deaths counts the kill only.
    ForcedDeath {
        unit: UnitHandle,
        cause: DeathCause,
    },
    /// Card UNSN: a stalled bot moved on where no human saw it, in place of
    /// its recycle (`crate::ai::unseen`): a defect, listed by the sweep.
    Relocated {
        unit: UnitHandle,
        from: Vec3,
        to: Vec3,
    },
    /// Issue #182 B4 (ours): a unit found inside a solid or under the
    /// ground, put back on the last spot he stood clear (`sim/rescue.rs`).
    Rescued {
        unit: UnitHandle,
        from: Vec3,
        to: Vec3,
    },
    /// Damage reached a vehicle's hull pool (card VDMG): a bolt (`shooter`
    /// set) or a collision (`None`). `damage` is what left the pool.
    VehicleHit {
        shooter: Option<UnitHandle>,
        vehicle: crate::vehicle::VehicleHandle,
        damage: f32,
        /// The way the bolt or blast travelled, as [`Event::Hit`]'s `dir`;
        /// `None` for a collision.
        dir: Option<Vec3>,
    },
    /// Card FAMB-3: a direct hit on the fambaa's dome took `damage` of its
    /// shield points (`shield_left` after it); `shooter` `None` for a round
    /// with no unit behind it. Only the shield takes it, never the fambaa.
    DomeHit {
        shooter: Option<UnitHandle>,
        fambaa: crate::vehicle::VehicleHandle,
        damage: f32,
        shield_left: f32,
    },
    /// A vehicle's hull pool ran out and it is gone this tick, no wreck
    /// (re-vehicles §6, [`Sim::destroy_vehicle`]); a walker is gone when its
    /// death clip ends (`Sim::finish_walker_death`). The game layer reads the
    /// chunks from `class` (the blast is [`Event::VehicleExplosion`]); `pos` / `vel` are the
    /// hull's at death (the chunks inherit `vel`).
    VehicleDestroyed {
        vehicle: crate::vehicle::VehicleHandle,
        class: u32,
        pos: Vec3,
        vel: Vec3,
        killer: Option<UnitHandle>,
    },
    /// A dying vehicle's death blast went off at `pos`: the class's
    /// `ExplosionName`, or with `last` a walker's second blast at the end of
    /// its death clip (`FinalExplosion`, else `ExplosionName` again;
    /// `core::vehicle::walker::WalkerDeath`). The game layer draws and plays
    /// the explosion from this.
    VehicleExplosion {
        vehicle: crate::vehicle::VehicleHandle,
        class: u32,
        pos: Vec3,
        last: bool,
    },
    /// A flyer met a surface, obstacle or other craft (SWBFRNT2.ELF-decomp.c lines 121808-121845, 121913-121930).
    /// Emitted for impact sound, sparks, camera jolt and controller feedback on non-lethal scrape or lethal crash.
    FlyerImpact {
        vehicle: crate::vehicle::VehicleHandle,
        pos: Vec3,
        normal: Vec3,
        speed: f32,
        damage: f32,
        lethal: bool,
    },
    /// A hover's or walker's contact that plays its class's
    /// `VehicleCollisionSound` at `pos`, the vehicle's position
    /// (`FUN_00366858`, B1:354138; re-vehicle-sounds §9 item 2). A hover
    /// emits it when a contact's collision damage comes out positive, before
    /// the damage is dealt (B1 FUN_001ee3e0, B1:99722-99762). A walker emits
    /// it on any closing contact with another vehicle, before the damage
    /// threshold (B1 FUN_00217d50, B1:128782-128856). Flyers have
    /// [`Event::FlyerImpact`].
    VehicleCollision {
        vehicle: crate::vehicle::VehicleHandle,
        pos: Vec3,
    },
    HitLanded {
        shooter: UnitHandle,
        team: Option<u8>,
    },
    StationDestroyed {
        station: u16,
        class: u8,
        pos: Vec3,
        killer: Option<UnitHandle>,
    },
    /// A destroyable post's building fell (issue #202): post `cp` is
    /// unscheduled and keeps its team `owner`, its Lost event (B1
    /// `FUN_00298310` -> `FUN_0029cc00`, B2 `FUN_00351208` -> `FUN_00354e10`).
    /// `killer` is the building's killer, if any; the game layer credits a
    /// post award only to an enemy of `owner`.
    PostDestroyed {
        cp: u32,
        owner: Option<u8>,
        killer: Option<UnitHandle>,
    },
    /// A destroyed destroyable post's building was rebuilt to full health and
    /// the post is back (issue #202, D2); `by` the repairer when known.
    PostRebuilt {
        cp: u32,
        by: Option<UnitHandle>,
    },
    /// A dead soldier dropped an item (card PWUP); `item` indexes
    /// [`Sim::item_classes`].
    ItemDropped {
        item: u8,
        pos: Vec3,
    },
    /// An item came to rest (BF1's `CollisionOtherSound`).
    ItemLanded {
        item: u8,
        pos: Vec3,
    },
    /// `unit` took the item at `pos`: its `PowerupSound`, and the taker's
    /// gain effect for what it gave (`re-powerups.md` §5.6).
    ItemTaken {
        unit: UnitHandle,
        item: u8,
        pos: Vec3,
        health: bool,
        ammo: bool,
        energy: bool,
    },
    /// A station served a unit or a vehicle (card PWST): its `PowerupSound`
    /// at `pos` (the station's), and the unit's gain effect for what it
    /// gave. `station` indexes [`Sim::stations`].
    StationServed {
        station: u16,
        unit: Option<UnitHandle>,
        vehicle: Option<crate::vehicle::VehicleHandle>,
        pos: Vec3,
        health: bool,
        ammo: bool,
        /// BF2 energy: no disc station class gives any (§2.2), always
        /// false today.
        energy: bool,
    },
    /// A station's health or shield pool lost points to an attack.
    StationDamaged {
        station: u16,
        attacker: Option<UnitHandle>,
    },
    /// A shielded vehicle lost shield points without hull damage (`Event::VehicleHit` had `damage == 0.0`).
    VehicleShieldDamaged {
        shooter: Option<UnitHandle>,
        vehicle: crate::vehicle::VehicleHandle,
    },
    /// A door's trigger was entered: its `OpenSound` plays (queue DRV,
    /// [`crate::door::Door::edge`]). `door` indexes [`Sim::doors`].
    DoorOpened {
        door: u32,
    },
    /// A door's trigger emptied: its `CloseSound` plays.
    DoorClosed {
        door: u32,
    },
    /// A soldier approached a locked door after its sound had rearmed.
    DoorLocked {
        door: u32,
    },
    /// An animated prop started a one-shot clip (`crate::animated_prop`):
    /// `prop` indexes [`Sim::props`].
    PropTriggered {
        prop: u32,
        clip: u8,
    },
    /// An animated prop's held soldier died at its clip's end: its
    /// `KillSoldierSound` plays at the prop.
    PropKill {
        prop: u32,
    },
}

/// One of BF1's combat calls ([`Event::Call`]); on a BF2 map only
/// [`Call::Acquired`] and [`Call::Flee`] are issued, the triggers of BF2's
/// AcquiredTarget and Grenade lines (card UVO2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// The tracker took a target ("there he is").
    Acquired,
    /// The first AI soldier within [`HAZARD_RADIUS`] of a live grenade
    /// ("grenade!").
    Flee,
    /// Hearing turned the unit to a heard enemy.
    Heard,
    /// Card UTALK: a trooper sets out for a post it is not at - "follow me"
    /// (its class's `AISCFieldFollowSound`; re-squad-orders.md 5).
    Follow,
    /// Card UTALK: a trooper has reached its post - "move out" (its class's
    /// `AISCFieldMoveOutSound`).
    MoveOut,
    /// Card UTALK: an AI that took a vehicle's pilot seat with a free gun
    /// seat calls for a gunner (its class's `AISCDriverGetInSound`).
    NeedGunner,
    /// Card UTALK: an AI soldier on foot within [`ORDER_REACH`] of a
    /// [`Call::NeedGunner`] answers "yes" (its class's
    /// `AISCResponseYesSirSound`).
    ///
    /// [`ORDER_REACH`]: crate::squad::ORDER_REACH
    Yes,
    /// Card UTALK: the class's `LowHealthSound`. Never in the sim's events
    /// and never a voice-slot call: each unit says it on its own sound
    /// handle (`game::event_sounds::hero_sample_asks`).
    LowHealth,
    Cockpit,
    Loudspeaker,
    /// Card UVO2: a BF2 `VOSound` line for the event of this index in the
    /// PS2's table (`game::vo::EVENTS`). Never in the sim's events: the
    /// sound side picks it from them (`game::vo::Vo::tick`).
    Vo(u8),
    /// A Hero Assault hero's own `SndHeroSpawned` / `SndHeroDefeated` line,
    /// said where it stands. Never in the sim's events: the sound side asks
    /// it on a respawn or a death (`game::announce::Commander::calls`).
    HeroSpawned,
    HeroDefeated,
}

/// What the world killed a unit with ([`Event::EnvDeath`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathCause {
    /// Inside one of the mission's `AddDeathRegion` volumes.
    DeathRegion,
    Fall,
    /// Riding a vehicle destroyed by no attacker (a crash into the world,
    /// [`Sim::destroy_vehicle`]); a destroyer's riders are his kills.
    VehicleDestroyed,
    /// An explosion with no attacker (an empty vehicle's death blast,
    /// [`Sim::explode`]).
    Blast,
    /// Below the map's kill floor ([`Sim::kill_floor`]).
    KillFloor,
    /// A hard landing under the map ([`Sim::lands_under_the_map`]).
    UnderMap,
    /// A bot off the playable level that found no way back
    /// (`crate::ai` `LOST_RECYCLE`): the last resort.
    Lost,
    /// A bot on the level with somewhere to go that made no net progress
    /// for `crate::ai` `RECYCLE_AFTER` (card RCYC): the last resort, and
    /// every use is a defect to close.
    Stalled,
    /// Confirmed pause-menu Respawn (analysis/re-spawn-flow §7).
    Suicide,
    /// A BF2 hero's time drain exhausted its health without a credited attacker.
    HeroExhausted,
    Water,
    /// Worn down inside an authored damage region (Mustafar's lava).
    DamageRegion,
    /// Issue #182 B4 (ours): found inside a solid or under the ground, with
    /// no safe spot to put him back on (`sim/rescue.rs`). One ticket, like
    /// a fall.
    Embedded,
    /// Outside the map's boundary past the countdown (`Sim::tick_boundary`,
    /// `analysis/re-boundary.md` T1, T2): no killer, one ticket, no score.
    Boundary,
}

impl DeathCause {
    /// Does the `invincible` cheat spare the player from this? The PS2's
    /// death regions and its world floor kill past the cheat (the kill's
    /// third argument is 0 — `analysis/re-kill-floor.md`), and so does a
    /// destroyed vehicle's (re-vehicle-death 10.1 item 4); its landing damage
    /// and blasts are ordinary damage, which the cheat stops. The boundary's
    /// kill runs the invincibility test (`re-boundary.md` T1: its third
    /// argument is 1), so the cheat spares a player outside.
    pub fn cheat_spares(self) -> bool {
        matches!(
            self,
            DeathCause::Fall
                | DeathCause::Blast
                | DeathCause::Water
                | DeathCause::DamageRegion
                | DeathCause::Boundary
        )
    }
}
