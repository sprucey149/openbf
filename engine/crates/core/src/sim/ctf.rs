//! Deterministic opt-in CTF and Space One-Flag simulation rules.
//!
//! Evidence is the PS2 BF2 executable listing (`SWBFRNT2.ELF-decomp.c` `FUN_0035d050`,
//! `FUN_0035d2f8`, `FUN_0035d7c8`, `FUN_0035e058`, `FUN_0035e370`), mission scripts
//! (`objectivectf.luac`, `objectiveoneflagctf.luac`, `spa1g_1flag.luac`), shell options
//! (`ifs_instant_options.luac`), and baked levels (`SPA1.LVL`..`SPA9.LVL`, `INGAME.LVL`).
//!
//! In One-Flag CTF (used on all six space maps `spa1`..`spa9` and nine ground maps):
//! - A single neutral flag spawns at `home_pos`.
//! - Either team can pick it up (on foot or while piloting a flyer in space).
//! - When carried, the flag tracks the carrier (or their vehicle when mounted).
//! - Carrier scores by delivering the flag to its own team's capture region
//!   (`captureRegionATT` / `captureRegionDEF` sit at each side's base).
//! - First team to reach `score_limit` (default 5) wins the round.
//!
//! In Two-Flag CTF (used on nine ground maps):
//! - Each team has a home flag at their base.
//! - Enemy flag carried to home capture region scores 1 point.
//! - A flag's own team never touches it: a dropped team flag waits out its
//!   Lifespan and then resets home. `objectivectf.luac` Start sets every
//!   flag's `AllowTeamPickup` (hash 0xdfdb1d8b, `FUN_0035ec80` -> flag +0x45c)
//!   to 0, and `FUN_0035e370` lets a toucher pick up only when its team
//!   differs or that byte (and +0x45e) is set.

use crate::fmath::FloatExt;
use glam::Vec3;

use super::state::{Event, Sim};
use crate::unit::UnitHandle;
use crate::vehicle::flyer::FlightPhase;

/// Default score limit in session options (SWBFRNT2.ELF FUN_0019e020 line 43828).
pub const DEFAULT_CTF_SCORE_LIMIT: u32 = 5;

/// Each side's captures to win in a round played to `limit`, from a
/// mission's per-side pair set at [`DEFAULT_CTF_SCORE_LIMIT`] (card GCTF:
/// an openbf per-side target). The pair scales with the session's limit,
/// rounded to the nearest whole capture, and neither side ever needs more
/// than 1.5 times the other's (the 60/40 cap). At least 1 each.
pub fn scaled_side_limits(sides: [u32; 2], limit: u32) -> [u32; 2] {
    let base = u64::from(DEFAULT_CTF_SCORE_LIMIT);
    let limit = u64::from(limit.max(1));
    let mut out = sides.map(|s| {
        let s = u64::from(s.max(1));
        // Nearest whole capture: (s * limit / base) rounded half up.
        (((2 * s * limit) + base) / (2 * base)).max(1) as u32
    });
    let (hi, lo) = if out[0] >= out[1] { (0, 1) } else { (1, 0) };
    while 2 * out[hi] > 3 * out[lo] {
        out[hi] -= 1;
    }
    out
}

/// Dropped space flag return timeout in seconds (com_icon_spaceflag ODF Lifespan).
pub const SPACE_FLAG_RETURN_TIMEOUT: f32 = 15.0;

/// Dropped return timeout of a flag with no home, in seconds (SWBFRNT2.ELF
/// FUN_0035d2f8 line 343281: 60.0f; PC BattlefrontII.exe 0x57e7f2).
pub const GROUND_FLAG_RETURN_TIMEOUT: f32 = 60.0;

/// Dropped return timeout of a ground flag with a home, in seconds: the class
/// `Lifespan` (com_item_flag ODF `Lifespan = 15.0`, bf2 INGAME). FUN_0035d2f8
/// lines 343280-343287 (PC 0x57e7b7-0x57e7f2) take the class Lifespan when the
/// flag has a home region, which both CTF scripts set (`HomeRegion`). The
/// battle setup replaces it with the placed flag class's own Lifespan.
pub const GROUND_FLAG_LIFESPAN: f32 = 15.0;

/// Re-pickup delay after drop in seconds (SWBFRNT2.ELF FUN_0035e370 line 343802: 0.5s).
pub const FLAG_REPICKUP_DELAY: f32 = 0.5;

/// Soldier interaction pickup radius in metres (SWBFRNT2.ELF FUN_0035e370 trigger).
pub const SOLDIER_PICKUP_RADIUS: f32 = 2.5;

/// Flyer interaction pickup sphere radius in metres (SPA1.LVL com_icon_spaceflag prim).
pub const FLYER_PICKUP_RADIUS: f32 = 20.0;

/// Flag attachment offset when carried in space (com_icon_spaceflag ODF CarriedOffset).
pub const SPACE_CARRIED_OFFSET: Vec3 = Vec3::new(0.0, 1.5, -1.5);

/// Flag attachment offset when carried on foot (com_item_flag ODF CarriedOffset).
pub const GROUND_CARRIED_OFFSET: Vec3 = Vec3::new(0.0, 1.5, -0.5);

/// Ground 1-flag carry limit in seconds: a flag carried this long resets home
/// with the centre message `game.flag.carriedtoolong` (`FlagItem::Update`, PC
/// 0x524de0; the 1-flag rule set only). Checked against the original game.
pub const ONE_FLAG_CARRY_LIMIT: f32 = 180.0;

/// A ground capture needs more than this many seconds since the carrier last
/// mounted, dismounted or changed seat. Checked against the original game.
pub const CAPTURE_MOUNT_SETTLE: f32 = 0.3;

/// Height above the carrier a ground flag is dropped at (the carrier
/// soldier's position + (0, 1, 0)). Checked against the original game.
pub const GROUND_DROP_LIFT: f32 = 1.0;

/// Default capture region trigger radius in metres.
/// PROVISIONAL: trace: capture zone volume / measure: space hangar trigger sphere / replace: authored regn extent
pub const DEFAULT_CAPTURE_REGION_RADIUS: f32 = 25.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtfMode {
    /// 1-flag CTF: neutral flag carried to the carrier's own capture zone.
    OneFlag,
    /// 2-flag CTF: enemy flag carried to own capture zone.
    TwoFlag,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlagStatus {
    /// At designated home spawn position.
    AtHome,
    /// Carried by a soldier or pilot.
    Carried { carrier: UnitHandle },
    /// Dropped in space or on ground.
    Dropped { timer: f32, pickup_cooldown: f32 },
}

/// Ground clearance above the floor when a ground flag lands.
/// PROVISIONAL: measure: per-flag model bounding-box `-y_min` (`EntityItem`
/// floor contact, SWBFRNT2.ELF FUN_00225578); 0.15 m clears `mus1_icon_bomb`'s
/// 0.12 m lower extent without sinking into the floor.
pub const GROUND_FLAG_CLEARANCE: f32 = 0.15;

#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    /// Team affiliation: 0 for neutral flag in 1-flag, or 0 (team 1 / att) and 1 (team 2 / def) in 2-flag.
    pub team: u8,
    pub home_pos: Vec3,
    pub current_pos: Vec3,
    pub status: FlagStatus,
    pub soldier_pickup_radius: f32,
    pub flyer_pickup_radius: f32,
    pub drop_timeout: f32,
    pub carried_offset: Vec3,
    pub allow_ai_pickup: bool,
    /// Whether gravity settles this flag onto the floor when uncarried
    /// (SWBFRNT2.ELF FUN_0035e058 -> FUN_00225578, EntityItem::Simulate).
    /// False for space flags (`com_icon_spaceflag`).
    pub gravity: bool,
    pub vel: Vec3,
    pub landed: bool,
    /// The ground flag rules (card GCTF), installed by a ground CTF round
    /// ([`CtfState::enable_ground_rules`]). `None` for space flags, campaign
    /// flags and every flag built before them, so their behaviour and hash
    /// stay as they were.
    pub ground: Option<GroundFlag>,
}

/// A ground CTF flag's extra state: on-foot pickup, the 1-flag carry limit,
/// the capture settle after a mount change, the drop lift and the carrier
/// locks ([`Sim::carries_flag`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundFlag {
    /// The carry limit in seconds: [`ONE_FLAG_CARRY_LIMIT`] in 1-flag, none
    /// in 2-flag.
    pub carry_limit: Option<f32>,
    /// Seconds of the carry limit left while carried.
    pub carry_left: f32,
    /// The carrier's seat when last looked at: (vehicle index, seat), `None`
    /// on foot.
    pub seat: Option<(u32, u8)>,
    /// Seconds since that seat last changed, capped at 1 s.
    pub settled: f32,
    /// Whether the carrier touched his capture region at the last tick. A
    /// capture is the outside-to-inside edge, as the original's region entry
    /// (`OnEnterRegion`, fired by the region update `FUN_0034a580`,
    /// B2:342027, for a character whose bit is new in the region's mask).
    /// False while nobody carries the flag.
    pub inside: bool,
}

impl GroundFlag {
    fn new(carry_limit: Option<f32>) -> Self {
        Self {
            carry_limit,
            carry_left: carry_limit.unwrap_or(0.0),
            seat: None,
            settled: SETTLED_CAP,
            inside: false,
        }
    }

    /// A new carry: the limit starts again; the carrier is on foot;
    /// `inside` is his region state ([`Sim::ctf_pickup_inside`]).
    /// OURS: a pickup counts as settled, since a unit's own last mount change
    /// is not kept (adding it to `Unit` would move every pin). measure: the
    /// original's per-character mount-change time at pickup.
    fn picked_up(&mut self, inside: bool) {
        self.carry_left = self.carry_limit.unwrap_or(0.0);
        self.seat = None;
        self.settled = SETTLED_CAP;
        self.inside = inside;
    }
}

/// [`GroundFlag::settled`] stops counting here; anything over
/// [`CAPTURE_MOUNT_SETTLE`] is the same.
const SETTLED_CAP: f32 = 1.0;

impl Flag {
    fn is_falling(&self) -> bool {
        self.gravity && !self.landed && !matches!(self.status, FlagStatus::Carried { .. })
    }

    pub fn new_space_neutral(home_pos: Vec3) -> Self {
        Self {
            team: 0,
            home_pos,
            current_pos: home_pos,
            status: FlagStatus::AtHome,
            soldier_pickup_radius: SOLDIER_PICKUP_RADIUS,
            flyer_pickup_radius: FLYER_PICKUP_RADIUS,
            drop_timeout: SPACE_FLAG_RETURN_TIMEOUT,
            carried_offset: SPACE_CARRIED_OFFSET,
            allow_ai_pickup: true,
            gravity: false,
            vel: Vec3::ZERO,
            landed: true,
            ground: None,
        }
    }

    pub fn new_ground_neutral(home_pos: Vec3) -> Self {
        Self {
            team: 0,
            home_pos,
            current_pos: home_pos,
            status: FlagStatus::AtHome,
            soldier_pickup_radius: SOLDIER_PICKUP_RADIUS,
            flyer_pickup_radius: FLYER_PICKUP_RADIUS,
            drop_timeout: GROUND_FLAG_LIFESPAN,
            carried_offset: GROUND_CARRIED_OFFSET,
            allow_ai_pickup: true,
            gravity: true,
            vel: Vec3::ZERO,
            landed: false,
            ground: None,
        }
    }

    pub fn new_team_flag(team: u8, home_pos: Vec3, drop_timeout: f32) -> Self {
        Self {
            team,
            home_pos,
            current_pos: home_pos,
            status: FlagStatus::AtHome,
            soldier_pickup_radius: SOLDIER_PICKUP_RADIUS,
            flyer_pickup_radius: FLYER_PICKUP_RADIUS,
            drop_timeout,
            carried_offset: GROUND_CARRIED_OFFSET,
            allow_ai_pickup: true,
            gravity: true,
            vel: Vec3::ZERO,
            landed: false,
            ground: None,
        }
    }

    pub fn carrier(&self) -> Option<UnitHandle> {
        match self.status {
            FlagStatus::Carried { carrier } => Some(carrier),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptureRegion {
    pub team: u8,
    pub pos: Vec3,
    pub radius: f32,
    /// The authored region itself, for a ground flag's capture: the
    /// original captures on entering the region (`OnEnterRegion`), and a
    /// ground base's cylinder or box stands several metres above or below
    /// its centre, where a sphere of `radius` around `pos` never reaches the
    /// floor (kas2, tat2; card GCTF). `None` keeps the sphere test (space,
    /// campaign and test-built regions). Not hashed: it is fixed setup.
    pub area: Option<crate::region::Region>,
}

impl CaptureRegion {
    pub fn new(team: u8, pos: Vec3, radius: f32) -> Self {
        Self {
            team,
            pos,
            radius,
            area: None,
        }
    }

    pub fn contains(&self, p: Vec3) -> bool {
        match &self.area {
            Some(area) => area.contains(p),
            None => (self.pos - p).length_squared() <= self.radius * self.radius,
        }
    }

    /// Whether a sphere (centre `c`, radius `r`) touches the region; `r` 0
    /// is [`CaptureRegion::contains`].
    pub fn touches(&self, c: Vec3, r: f32) -> bool {
        if r <= 0.0 {
            return self.contains(c);
        }
        match &self.area {
            Some(area) => area.touches_sphere(c, r),
            None => (self.pos - c).length_squared() <= (self.radius + r) * (self.radius + r),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CtfState {
    pub mode: CtfMode,
    pub score_limit: u32,
    /// Each side's own captures to win, when they differ (card GCTF: an
    /// openbf per-side target within 60/40). `None` = both play to
    /// `score_limit`. Hashed only when set, so a round with equal targets
    /// keeps its hashes. Set through [`CtfState::set_side_limits`].
    pub score_limit_side: Option<[u32; 2]>,
    pub team_points: [u32; 2],
    pub flags: Vec<Flag>,
    /// Scoring zones for each team: capture_regions[t] is the region team `t` must enter to score.
    pub capture_regions: [CaptureRegion; 2],
    /// A networked ground round's human lives as (unit index, life, tick
    /// first seen alive): the original refuses a flag to a human player
    /// still inside his spawn invulnerability in a network game
    /// ([`SPAWN_GUARD_SECS`]). Empty outside LAN rounds, and hashed only
    /// when not empty, so other rounds keep their hashes.
    pub spawn_guard: Vec<(u32, u32, u64)>,
}

/// The original's spawn invulnerability, s (`DAT_005fcbdc`, default 2 s),
/// within which the PS2 PickUp (`FUN_0035d050`, B2:355315-355320) refuses a
/// flag to a human player in a network game (card GCTF).
pub const SPAWN_GUARD_SECS: u64 = 2;

impl CtfState {
    /// A space flag round: its flag carries at the space offset
    /// ([`CtfState::new_space_one_flag`]).
    pub fn is_space(&self) -> bool {
        self.flags
            .iter()
            .any(|f| f.carried_offset == SPACE_CARRIED_OFFSET)
    }

    /// Constructs a Space One-Flag state with neutral flag in space and team hangar capture goals.
    pub fn new_space_one_flag(
        score_limit: u32,
        home_pos: Vec3,
        team0_goal: Vec3,
        team1_goal: Vec3,
    ) -> Self {
        Self {
            mode: CtfMode::OneFlag,
            score_limit,
            score_limit_side: None,
            team_points: [0, 0],
            flags: vec![Flag::new_space_neutral(home_pos)],
            capture_regions: [
                CaptureRegion::new(0, team0_goal, DEFAULT_CAPTURE_REGION_RADIUS),
                CaptureRegion::new(1, team1_goal, DEFAULT_CAPTURE_REGION_RADIUS),
            ],
            spawn_guard: Vec::new(),
        }
    }

    /// Constructs a Ground One-Flag state.
    pub fn new_ground_one_flag(
        score_limit: u32,
        home_pos: Vec3,
        team0_goal: Vec3,
        team1_goal: Vec3,
    ) -> Self {
        Self {
            mode: CtfMode::OneFlag,
            score_limit,
            score_limit_side: None,
            team_points: [0, 0],
            flags: vec![Flag::new_ground_neutral(home_pos)],
            capture_regions: [
                CaptureRegion::new(0, team0_goal, DEFAULT_CAPTURE_REGION_RADIUS),
                CaptureRegion::new(1, team1_goal, DEFAULT_CAPTURE_REGION_RADIUS),
            ],
            spawn_guard: Vec::new(),
        }
    }

    /// Constructs a Two-Flag CTF state.
    pub fn new_two_flag(
        score_limit: u32,
        team0_home: Vec3,
        team0_goal: Vec3,
        team1_home: Vec3,
        team1_goal: Vec3,
    ) -> Self {
        Self {
            mode: CtfMode::TwoFlag,
            score_limit,
            score_limit_side: None,
            team_points: [0, 0],
            flags: vec![
                Flag::new_team_flag(0, team0_home, GROUND_FLAG_LIFESPAN),
                Flag::new_team_flag(1, team1_home, GROUND_FLAG_LIFESPAN),
            ],
            capture_regions: [
                CaptureRegion::new(0, team0_goal, DEFAULT_CAPTURE_REGION_RADIUS),
                CaptureRegion::new(1, team1_goal, DEFAULT_CAPTURE_REGION_RADIUS),
            ],
            spawn_guard: Vec::new(),
        }
    }

    /// The captures team `team` (0 or 1) needs to win.
    pub fn limit(&self, team: usize) -> u32 {
        self.score_limit_side
            .map_or(self.score_limit, |l| l[team.min(1)])
    }

    /// Both sides' targets ([`CtfState::limit`]).
    pub fn limits(&self) -> [u32; 2] {
        [self.limit(0), self.limit(1)]
    }

    /// Give each side its own target. Equal targets are the one shared
    /// `score_limit` (no per-side state, so the hash is unchanged).
    pub fn set_side_limits(&mut self, limits: [u32; 2]) {
        let limits = limits.map(|l| l.max(1));
        if limits[0] == limits[1] {
            self.score_limit = limits[0];
            self.score_limit_side = None;
        } else {
            self.score_limit_side = Some(limits);
        }
    }

    /// Which side leads when the round is judged on points (the time
    /// limit, or a sweep's tick cap): the larger share of its own target,
    /// compared exactly as `points[0] * limit[1]` against
    /// `points[1] * limit[0]`. With equal targets this is the plain points
    /// comparison.
    pub fn points_leader(&self) -> std::cmp::Ordering {
        let [l0, l1] = self.limits().map(u64::from);
        let [p0, p1] = self.team_points.map(u64::from);
        (p0 * l1).cmp(&(p1 * l0))
    }

    /// Turn on the ground flag rules for every gravity flag: on-foot pickup,
    /// the 1-flag carry limit, the capture settle, the drop lift and the
    /// carrier locks. A ground CTF round calls this; space and campaign
    /// flags never do.
    pub fn enable_ground_rules(&mut self) {
        let limit = (self.mode == CtfMode::OneFlag).then_some(ONE_FLAG_CARRY_LIMIT);
        for f in self.flags.iter_mut().filter(|f| f.gravity) {
            f.ground = Some(GroundFlag::new(limit));
        }
    }

    /// Bit-exact hashing of CTF simulation state.
    pub fn hash_into(&self, eat: &mut impl FnMut(&[u8])) {
        eat(&[match self.mode {
            CtfMode::OneFlag => 1,
            CtfMode::TwoFlag => 2,
        }]);
        eat(&self.score_limit.to_le_bytes());
        for p in self.team_points {
            eat(&p.to_le_bytes());
        }
        eat(&(self.flags.len() as u32).to_le_bytes());
        for f in &self.flags {
            eat(&[f.team]);
            for coord in f.current_pos.to_array() {
                eat(&coord.hash_bits().to_le_bytes());
            }
            match f.status {
                FlagStatus::AtHome => eat(&[0]),
                FlagStatus::Carried { carrier } => {
                    eat(&[1]);
                    eat(&carrier.index.to_le_bytes());
                    eat(&carrier.gen.to_le_bytes());
                }
                FlagStatus::Dropped {
                    timer,
                    pickup_cooldown,
                } => {
                    eat(&[2]);
                    eat(&timer.hash_bits().to_le_bytes());
                    eat(&pickup_cooldown.hash_bits().to_le_bytes());
                }
            }
        }
        // Append live campaign controls and active falling motion after the
        // baseline flag records, so ordinary settled flags keep their hashes.
        for (index, f) in self.flags.iter().enumerate() {
            let index = (index as u32).to_le_bytes();
            if !f.allow_ai_pickup {
                eat(b"FLAG_AI_PICKUP_DISABLED");
                eat(&index);
            }
            if f.is_falling() {
                eat(b"FLAG_FALLING");
                eat(&index);
                for coord in f.vel.to_array() {
                    eat(&coord.hash_bits().to_le_bytes());
                }
            }
            // Ground rules only: space and campaign flags keep their hashes.
            if let Some(g) = &f.ground {
                eat(b"FLAG_GROUND");
                eat(&index);
                eat(&g.carry_left.hash_bits().to_le_bytes());
                eat(&g.settled.hash_bits().to_le_bytes());
                match g.seat {
                    None => eat(&[0]),
                    Some((vehicle, seat)) => {
                        eat(&[1, seat]);
                        eat(&vehicle.to_le_bytes());
                    }
                }
                eat(&[u8::from(g.inside)]);
            }
        }
        // Per-side targets only: a round with one shared target keeps its
        // hashes.
        if let Some(sides) = self.score_limit_side {
            eat(b"CTF_SIDE_LIMITS");
            for l in sides {
                eat(&l.to_le_bytes());
            }
        }
        // LAN ground rounds only.
        if !self.spawn_guard.is_empty() {
            eat(b"CTF_SPAWN_GUARD");
            for (i, gen, at) in &self.spawn_guard {
                eat(&i.to_le_bytes());
                eat(&gen.to_le_bytes());
                eat(&at.to_le_bytes());
            }
        }
    }
}

impl Sim {
    /// Opt-in installation of CTF state onto the deterministic Sim.
    pub fn install_ctf(&mut self, ctf: CtfState) {
        self.ctf = Some(ctf);
        self.battle.unlimited_reinforcements = true;
    }

    /// Settle an uncarried ground flag onto the floor under gravity, matching
    /// `EntityFlag::Simulate` -> `EntityItem::Simulate` (SWBFRNT2.ELF
    /// FUN_0035e058 line 343754, FUN_00225578 lines 138440-138455).
    fn settle_flag(&self, flag: &mut Flag, dt: f32) {
        if !flag.is_falling() {
            return;
        }
        let from_y = flag.current_pos.y;
        let Some((floor, _, _)) = self.floor_hit(
            flag.current_pos,
            from_y + crate::collision::STEP_HEIGHT,
            crate::collision::HullFilter::Static,
            false,
        ) else {
            flag.vel = Vec3::ZERO;
            flag.landed = true;
            return;
        };
        let rest_y = floor + GROUND_FLAG_CLEARANCE;
        let half_g = super::pickups::ITEM_GRAVITY * 0.5 * dt;
        flag.vel.y += half_g;
        flag.current_pos += flag.vel * dt;
        flag.vel.y += half_g;
        if flag.current_pos.y <= rest_y {
            flag.current_pos.y = rest_y;
            flag.vel = Vec3::ZERO;
            flag.landed = true;
        }
    }

    /// Ticks the CTF / One-Flag simulation rules for fixed step dt.
    pub(super) fn tick_ctf(&mut self, dt: f32) {
        let Some(mut ctf) = self.ctf.take() else {
            return;
        };

        if self.netplay_rows && ctf.flags.iter().any(|f| f.ground.is_some()) {
            self.note_human_lives(&mut ctf.spawn_guard);
        }
        let guard = std::mem::take(&mut ctf.spawn_guard);
        let num_flags = ctf.flags.len();
        for flag_idx in 0..num_flags {
            let mut flag = ctf.flags[flag_idx].clone();

            match flag.status {
                FlagStatus::AtHome => {
                    self.settle_flag(&mut flag, dt);
                    let only_enemy = matches!(ctf.mode, CtfMode::TwoFlag);
                    if let Some(carrier) = self.ctf_find_pickup(&flag, only_enemy, &guard) {
                        flag.status = FlagStatus::Carried { carrier };
                        let inside = self.ctf_pickup_inside(&ctf, carrier);
                        if let Some(g) = flag.ground.as_mut() {
                            g.picked_up(inside);
                        }
                        let (pos, _) = self.ctf_carrier_pos(carrier, &flag);
                        flag.current_pos = pos;
                        flag.vel = Vec3::ZERO;
                        flag.landed = false;
                        let team = self.unit(carrier).map_or(0, |u| u.team);
                        self.events.push(Event::FlagPickedUp {
                            flag: flag_idx as u8,
                            unit: carrier,
                            team,
                        });
                    }
                }
                FlagStatus::Carried { carrier } => {
                    let (carrier_pos, drop) = self.ctf_carrier_pos(carrier, &flag);

                    let gone = self
                        .units
                        .get(carrier.index as usize)
                        .is_none_or(|u| u.gen != carrier.gen);
                    if flag.ground.is_some() && gone {
                        // The carrier is gone (despawned, or a LAN peer
                        // left): a ground flag goes home, as the original's
                        // update resets a flag whose carrier has no
                        // controllable object (FUN_0035d7c8 from the flag
                        // update, checked against the original game).
                        flag.status = FlagStatus::AtHome;
                        flag.current_pos = flag.home_pos;
                        flag.vel = Vec3::ZERO;
                        flag.landed = !flag.gravity;
                        self.events.push(Event::FlagReset {
                            flag: flag_idx as u8,
                        });
                    } else if drop {
                        // A ground flag drops 1 m above the carrier (or his
                        // vehicle) and falls from there (`settle_flag`).
                        let carrier_pos = if flag.ground.is_some() {
                            carrier_pos + Vec3::Y * GROUND_DROP_LIFT
                        } else {
                            carrier_pos
                        };
                        flag.current_pos = carrier_pos;
                        flag.vel = Vec3::ZERO;
                        flag.landed = !flag.gravity;
                        flag.status = FlagStatus::Dropped {
                            timer: flag.drop_timeout,
                            pickup_cooldown: FLAG_REPICKUP_DELAY,
                        };
                        let team = self
                            .units
                            .get(carrier.index as usize)
                            .filter(|u| u.gen == carrier.gen)
                            .map_or(0, |u| u.team);
                        self.events.push(Event::FlagDropped {
                            flag: flag_idx as u8,
                            unit: carrier,
                            team,
                            pos: carrier_pos,
                        });
                    } else if self.ctf_carry_expired(&mut flag, carrier, dt) {
                        // The 1-flag carry limit: home again, no VO
                        // (`FlagItem::Update`, PC 0x524de0).
                        flag.status = FlagStatus::AtHome;
                        flag.current_pos = flag.home_pos;
                        flag.vel = Vec3::ZERO;
                        flag.landed = !flag.gravity;
                        self.events.push(Event::FlagCarryTimeout {
                            flag: flag_idx as u8,
                        });
                        self.events.push(Event::FlagReset {
                            flag: flag_idx as u8,
                        });
                    } else {
                        flag.current_pos = carrier_pos;
                        let carrier_team = self.unit(carrier).map_or(0, |u| u.team as usize);
                        let region = ctf.capture_regions.get(carrier_team);
                        // 2-flag: only the enemy flag scores.
                        let may_score =
                            ctf.mode == CtfMode::OneFlag || flag.team != carrier_team as u8;
                        let captured = match flag.ground.as_mut() {
                            // A ground capture is the carrier (himself, or
                            // his vehicle) entering his capture region, as
                            // the original's region entry: the region keeps
                            // a mask of the characters inside and fires an
                            // entry only for a new bit (`FUN_0034a580`,
                            // B2:342027-342050), and both objective scripts
                            // score from that entry handler alone. The entry
                            // also needs more than 0.3 s since his last
                            // mount change (`CanCharacterInteractWithFlag`,
                            // B2:37198); one that comes too soon is spent.
                            // A mount change inside re-reads the state with
                            // no entry, so a carrier standing in the region
                            // never scores by boarding or leaving a vehicle.
                            Some(g) => {
                                let now =
                                    region.is_some_and(|r| self.ctf_carrier_inside(carrier, r));
                                let entered = now && !g.inside;
                                g.inside = now;
                                entered && g.settled > CAPTURE_MOUNT_SETTLE
                            }
                            // Space and campaign flags: inside, every tick.
                            None => region.is_some_and(|r| r.contains(flag.current_pos)),
                        };

                        if captured && may_score {
                            let scoring_team = carrier_team as u8;
                            ctf.team_points[carrier_team] += 1;
                            self.events.push(Event::FlagCaptured {
                                flag: flag_idx as u8,
                                unit: carrier,
                                team: scoring_team,
                            });

                            flag.status = FlagStatus::AtHome;
                            flag.current_pos = flag.home_pos;
                            flag.vel = Vec3::ZERO;
                            flag.landed = !flag.gravity;

                            if !self.battle.campaign_rules
                                && ctf.team_points[carrier_team] >= ctf.limit(carrier_team)
                                && self.outcome.is_none()
                            {
                                self.outcome = Some(scoring_team);
                                self.events.push(Event::TeamDefeated {
                                    team: 1 - scoring_team,
                                });
                            }
                        }
                    }
                }
                FlagStatus::Dropped {
                    mut timer,
                    mut pickup_cooldown,
                } => {
                    self.settle_flag(&mut flag, dt);
                    pickup_cooldown = (pickup_cooldown - dt).fmax(0.0);
                    timer -= dt;

                    // OURS: a flag lying outside the battlefield boundary goes home at
                    // once. The original resets only on the kill floor, a death region or
                    // the timer, so a carrier who runs out and dies leaves the flag where
                    // nobody can reach it safely (maintainer decision 2026-12-11).
                    let out_of_bounds = self.kill_floor.is_some_and(|kf| flag.current_pos.y < kf)
                        || self
                            .death_regions
                            .iter()
                            .any(|r| r.contains(flag.current_pos))
                        || self
                            .boundary
                            .outside(flag.current_pos.x, flag.current_pos.z);

                    if out_of_bounds || timer <= 0.0 {
                        flag.status = FlagStatus::AtHome;
                        flag.current_pos = flag.home_pos;
                        flag.vel = Vec3::ZERO;
                        flag.landed = !flag.gravity;
                        self.events.push(Event::FlagReset {
                            flag: flag_idx as u8,
                        });
                    } else {
                        flag.status = FlagStatus::Dropped {
                            timer,
                            pickup_cooldown,
                        };

                        let only_enemy = matches!(ctf.mode, CtfMode::TwoFlag);
                        if pickup_cooldown <= 0.0 {
                            if let Some(touching_unit) =
                                self.ctf_find_pickup(&flag, only_enemy, &guard)
                            {
                                let unit_team = self.unit(touching_unit).map_or(0, |u| u.team);
                                flag.status = FlagStatus::Carried {
                                    carrier: touching_unit,
                                };
                                let inside = self.ctf_pickup_inside(&ctf, touching_unit);
                                if let Some(g) = flag.ground.as_mut() {
                                    g.picked_up(inside);
                                }
                                let (pos, _) = self.ctf_carrier_pos(touching_unit, &flag);
                                flag.current_pos = pos;
                                flag.vel = Vec3::ZERO;
                                flag.landed = false;
                                self.events.push(Event::FlagPickedUp {
                                    flag: flag_idx as u8,
                                    unit: touching_unit,
                                    team: unit_team,
                                });
                            }
                        }
                    }
                }
            }

            // Nobody carries it: no region state.
            if flag.carrier().is_none() {
                if let Some(g) = flag.ground.as_mut() {
                    g.inside = false;
                }
            }
            ctf.flags[flag_idx] = flag;
        }

        ctf.spawn_guard = guard;
        self.ctf = Some(ctf);
    }

    fn ctf_carrier_pos(&self, carrier: UnitHandle, flag: &Flag) -> (Vec3, bool) {
        if let Some(u) = self
            .units
            .get(carrier.index as usize)
            .filter(|u| u.gen == carrier.gen)
        {
            if let Some(m) = u.mount {
                if let Some(v) = self.vehicles.get(m.vehicle.index as usize) {
                    let dead = !u.alive
                        || v.health.cur <= 0.0
                        || (v.kind == crate::vehicle::VehicleKind::Flyer
                            && v.flyer.phase == FlightPhase::Crashed);
                    if dead {
                        (v.pos, true)
                    } else {
                        (v.pos + v.rot * flag.carried_offset, false)
                    }
                } else {
                    (u.soldier.pos, true)
                }
            } else if !u.alive {
                (u.soldier.pos, true)
            } else {
                let (s, c) = crate::fmath::sin_cos(u.soldier.yaw);
                let o = flag.carried_offset;
                (
                    u.soldier.pos + Vec3::new(c * o.x + s * o.z, o.y, -s * o.x + c * o.z),
                    false,
                )
            }
        } else {
            (flag.current_pos, true)
        }
    }

    /// Carrier `h`'s body for a capture, as a sphere (centre, radius): his
    /// vehicle's position when mounted, else his soldier's body sphere, the
    /// one a region's gather tests (`soldier_blast_sphere`).
    fn ctf_carrier_body(&self, h: UnitHandle) -> Option<(Vec3, f32)> {
        let u = self.unit(h)?;
        if let Some(v) = u.mount.and_then(|m| self.vehicle(m.vehicle)) {
            return Some((v.pos, 0.0));
        }
        let (lift, radius) = super::soldier_blast_sphere(u.soldier.stance);
        Some((u.soldier.pos + Vec3::Y * lift, radius))
    }

    /// Whether carrier `h`'s body touches `region` (the ground capture test).
    fn ctf_carrier_inside(&self, h: UnitHandle, region: &CaptureRegion) -> bool {
        self.ctf_carrier_body(h)
            .is_some_and(|(c, rad)| region.touches(c, rad))
    }

    /// A new ground carrier's region state at pickup.
    /// 1-flag: whether he already stands in his capture region, so a pickup
    /// there scores only once he walks out and back in. His entry fired
    /// before he held the flag, and the 1-flag pickup handler's own
    /// in-region test reads a capture region field the 1-flag objective
    /// never sets (it keeps only the ATT and DEF regions), so it never
    /// scores (`objectiveoneflagctf` OnFlagPickUp; `IsCharacterInRegion`,
    /// `FUN_0034a3c0` B2:341961, finds no region for a nil name).
    /// 2-flag: false, so a pickup inside his capture region scores on the
    /// next tick, as the 2-flag pickup handler scores a carrier who stands
    /// in his capture region (`objectivectf` OnFlagPickUp).
    fn ctf_pickup_inside(&self, ctf: &CtfState, carrier: UnitHandle) -> bool {
        ctf.mode == CtfMode::OneFlag
            && self
                .unit(carrier)
                .and_then(|u| ctf.capture_regions.get(usize::from(u.team)))
                .is_some_and(|r| self.ctf_carrier_inside(carrier, r))
    }

    /// Whether unit `h` carries a ground-rules flag: such a carrier cannot
    /// start a jet, keep a cloak, or (a droideka) roll or sprint. Checked
    /// against the original game. Space and campaign flags never lock.
    pub fn carries_flag(&self, h: UnitHandle) -> bool {
        self.ctf.as_ref().is_some_and(|c| {
            c.flags
                .iter()
                .any(|f| f.ground.is_some() && f.carrier() == Some(h))
        })
    }

    /// A class change gives the carrier `from` a new body `to`: he still has
    /// the flag, with the carry state as it was. The original ties a flag to
    /// the player (`flag+0x2ac`), and its class change (`FUN_0034dac0`)
    /// replaces only his soldier; nothing on that path drops the flag.
    pub(super) fn pass_flag(&mut self, from: UnitHandle, to: UnitHandle) {
        for f in self.ctf.iter_mut().flat_map(|c| &mut c.flags) {
            if f.carrier() == Some(from) {
                f.status = FlagStatus::Carried { carrier: to };
            }
        }
    }

    /// A ground flag's per-tick carry bookkeeping: the carrier's seat (for
    /// the capture settle) and the 1-flag carry limit. True when the limit
    /// ran out this tick.
    fn ctf_carry_expired(&self, flag: &mut Flag, carrier: UnitHandle, dt: f32) -> bool {
        let Some(g) = flag.ground.as_mut() else {
            return false;
        };
        let seat = self
            .unit(carrier)
            .and_then(|u| u.mount)
            .map(|m| (m.vehicle.index, m.seat));
        if seat == g.seat {
            g.settled = (g.settled + dt).fmin(SETTLED_CAP);
        } else {
            g.seat = seat;
            g.settled = 0.0;
        }
        if g.carry_limit.is_none() {
            return false;
        }
        g.carry_left -= dt;
        g.carry_left < 0.0
    }

    /// Record each human player's new life with the tick it is first seen
    /// alive (a LAN ground round's spawn guard).
    fn note_human_lives(&self, guard: &mut Vec<(u32, u32, u64)>) {
        for (i, u) in self.units.iter().enumerate() {
            if !u.alive || !u.is_player {
                continue;
            }
            let i = i as u32;
            match guard.iter_mut().find(|(k, _, _)| *k == i) {
                Some(e) if e.1 == u.gen => {}
                Some(e) => *e = (i, u.gen, self.tick),
                None => guard.push((i, u.gen, self.tick)),
            }
        }
    }

    fn ctf_find_pickup(
        &self,
        flag: &Flag,
        only_enemy: bool,
        guard: &[(u32, u32, u64)],
    ) -> Option<UnitHandle> {
        let (s_rad_sq, f_rad_sq) = (
            flag.soldier_pickup_radius * flag.soldier_pickup_radius,
            flag.flyer_pickup_radius * flag.flyer_pickup_radius,
        );

        for (idx, u) in self.units.iter().enumerate() {
            if !u.alive
                || (only_enemy && u.team == flag.team)
                || (!flag.allow_ai_pickup && !u.is_player)
                // openbf rule: locals (Jawas, Ewoks, Gamorreans) never pick
                // up a flag; a campaign keeps its own rules.
                || (u.team >= 2 && !self.battle.campaign_rules)
            {
                continue;
            }
            let handle = UnitHandle {
                index: idx as u32,
                gen: u.gen,
            };

            // A droideka rolling up, rolling or unrolling never picks up a
            // ground flag (the PS2 PickUp, FUN_0035d050, refuses states
            // 11-13), so a carrier is always on its legs and cannot fold
            // ([`Sim::carries_flag`]). Space and campaign flags keep their
            // old rule.
            if flag.ground.is_some() && u.droideka.as_ref().is_some_and(|d| d.in_transform()) {
                continue;
            }
            // A human player inside his spawn invulnerability in a network
            // game is refused (the PS2 PickUp, `FUN_0035d050`).
            if flag.ground.is_some()
                && guard.iter().any(|(k, gen, at)| {
                    *k == idx as u32
                        && *gen == u.gen
                        && self.tick < at + SPAWN_GUARD_SECS * u64::from(crate::TICK_HZ)
                })
            {
                continue;
            }
            if let Some(m) = u.mount {
                // openbf rule (the PC game's): a ground flag is picked up on
                // foot only.
                if flag.ground.is_some() {
                    continue;
                }
                if let Some(v) = self.vehicles.get(m.vehicle.index as usize) {
                    if v.health.cur <= 0.0 {
                        continue;
                    }
                    let is_pilot = v.seats.first().and_then(|s| s.occupant) == Some(handle);
                    if is_pilot && (v.pos - flag.current_pos).length_squared() <= f_rad_sq {
                        return Some(handle);
                    }
                }
            } else if (u.soldier.pos - flag.current_pos).length_squared() <= s_rad_sq {
                return Some(handle);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
