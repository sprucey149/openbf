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
mod tests {
    use super::*;
    use crate::unit::UnitSpec;
    use crate::vehicle::flyer::FlyerParams;
    use crate::vehicle::gun::{Aimer, GunSetup, GunWeapon};
    use crate::vehicle::{SeatKind, SeatSetup, VehicleKind, VehicleSpec};
    use crate::weapon::HealthType;

    fn setup_sim() -> Sim {
        let mut s = Sim::empty(42);
        s.flyer_params = vec![Some(FlyerParams::default())];
        s.seat_setup = vec![Some(SeatSetup {
            radius: 5.0,
            body_active: vec![],
            boardable: vec![true],
            exit_drop: 10.0,
            ai_size: 1,
            guns: vec![Some(GunSetup {
                weapons: vec![GunWeapon {
                    class: 0,
                    infinite: true,
                    reserve_clips: 0,
                    fire_points: Vec::new(),
                    fire_limits: Vec::new(),
                    fire_pivots: Vec::new(),
                }],
                fire_point: Vec3::ZERO,
                pivot: Vec3::ZERO,
                eye: Vec3::ZERO,
                aimer: Aimer::default(),
                pilot: true,
                turn: None,
                framed: false,
                aimer_bind: glam::Quat::IDENTITY,
                weapon_aimer: None,
                follows_owner: false,
                gunner: None,
            })],
        })];
        s
    }

    fn spawn_soldier(sim: &mut Sim, team: u8, pos: Vec3) -> UnitHandle {
        let u = sim.spawn(&UnitSpec::trooper(team, pos)).unwrap();
        sim.unit_mut(u).unwrap().soldier.pos = pos;
        u
    }

    #[test]
    fn test_ctf_hash_invariance_when_none() {
        let s1 = Sim::empty(12345);
        let s2 = Sim::empty(12345);
        assert_eq!(s1.hash(), s2.hash());
        assert!(s1.ctf.is_none());
    }

    #[test]
    fn flag_hash_extends_the_legacy_record_only_for_active_state() {
        let mut ctf = CtfState::new_space_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let bytes = |ctf: &CtfState| {
            let mut out = Vec::new();
            ctf.hash_into(&mut |bytes| out.extend_from_slice(bytes));
            out
        };
        let mut legacy = vec![1];
        legacy.extend_from_slice(&5u32.to_le_bytes());
        legacy.extend_from_slice(&[0; 8]); // Team scores.
        legacy.extend_from_slice(&1u32.to_le_bytes());
        legacy.extend_from_slice(&[ctf.flags[0].team]);
        legacy.extend_from_slice(&[0; 13]); // Position and AtHome.

        assert_eq!(bytes(&ctf), legacy);
        ctf.flags[0].gravity = true;
        assert_eq!(bytes(&ctf), legacy);
        ctf.flags[0].landed = false;
        let falling = bytes(&ctf);
        assert_ne!(falling, legacy);
        ctf.flags[0].vel = Vec3::NEG_Y;
        assert_ne!(bytes(&ctf), falling);
        ctf.flags[0].landed = true;
        assert_eq!(bytes(&ctf), legacy);
        ctf.flags[0].allow_ai_pickup = false;
        assert_ne!(bytes(&ctf), legacy);
    }

    #[test]
    fn test_ctf_space_pickup_soldier_foot() {
        let mut sim = setup_sim();
        let home = Vec3::new(10.0, 0.0, 0.0);
        let ctf = CtfState::new_space_one_flag(
            3,
            home,
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
        );
        sim.install_ctf(ctf);

        // Unit 0 at (10.0, 2.0, 0.0): distance 2.0m <= 2.5m pickup radius
        let u0 = spawn_soldier(&mut sim, 0, Vec3::new(10.0, 2.0, 0.0));
        // Unit 1 at (10.0, 5.0, 0.0): distance 5.0m > 2.5m pickup radius
        let _u1 = spawn_soldier(&mut sim, 1, Vec3::new(10.0, 5.0, 0.0));

        sim.tick_ctf(0.1);
        let ctf_state = sim.ctf.as_ref().unwrap();
        assert_eq!(
            ctf_state.flags[0].status,
            FlagStatus::Carried { carrier: u0 }
        );
        assert_eq!(ctf_state.flags[0].carrier(), Some(u0));
    }

    #[test]
    fn test_ctf_space_pickup_flyer() {
        let mut sim = setup_sim();
        let home = Vec3::new(0.0, 0.0, 0.0);
        let ctf = CtfState::new_space_one_flag(
            5,
            home,
            Vec3::new(-500.0, 0.0, 0.0),
            Vec3::new(500.0, 0.0, 0.0),
        );
        sim.install_ctf(ctf);

        // Spawn a pilot unit and flyer at distance 15m (within 20m flyer pickup radius)
        let flyer_pos = Vec3::new(15.0, 0.0, 0.0);
        let v = sim.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: Some(0),
            neutral_when_empty: false,
            spawn_pad: None,
            pos: flyer_pos,
            yaw: 0.0,
            max_health: 1000.0,
            health_type: HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        });
        let pilot = spawn_soldier(&mut sim, 0, flyer_pos);
        assert!(sim.enter_vehicle(pilot, v, 0));

        sim.tick_ctf(0.1);
        let ctf_state = sim.ctf.as_ref().unwrap();
        assert_eq!(
            ctf_state.flags[0].status,
            FlagStatus::Carried { carrier: pilot }
        );
        // Current position of flag tracks vehicle pos + offset
        assert_eq!(
            ctf_state.flags[0].current_pos,
            flyer_pos + SPACE_CARRIED_OFFSET
        );
        sim.vehicles[v.index as usize].rot =
            glam::Quat::from_xyzw(0.0, 0.70710677, 0.0, 0.70710677);
        sim.tick_ctf(0.1);
        let pos = sim.ctf.as_ref().unwrap().flags[0].current_pos;
        assert!((pos - (flyer_pos + Vec3::new(-1.5, 1.5, 0.0))).length() < 0.001);
    }

    #[test]
    fn test_ctf_capture_scoring_and_win() {
        let mut sim = setup_sim();
        let home = Vec3::new(0.0, 0.0, 0.0);
        let team0_goal = Vec3::new(100.0, 0.0, 0.0);
        let team1_goal = Vec3::new(-100.0, 0.0, 0.0);
        let ctf = CtfState::new_space_one_flag(2, home, team0_goal, team1_goal);
        sim.install_ctf(ctf);

        let u0 = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Carried { carrier: u0 }
        );

        // Move unit 0 into team 0 capture region
        sim.unit_mut(u0).unwrap().soldier.pos = team0_goal;
        sim.tick_ctf(0.1);

        // Score should be 1, flag reset to home
        let ctf_state = sim.ctf.as_ref().unwrap();
        assert_eq!(ctf_state.team_points[0], 1);
        assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
        assert_eq!(ctf_state.flags[0].current_pos, home);
        assert!(sim.outcome.is_none());

        // Second capture to reach score_limit 2
        sim.unit_mut(u0).unwrap().soldier.pos = home;
        sim.tick_ctf(0.1);
        assert_eq!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Carried { carrier: u0 }
        );

        sim.unit_mut(u0).unwrap().soldier.pos = team0_goal;
        sim.tick_ctf(0.1);

        assert_eq!(sim.ctf.as_ref().unwrap().team_points[0], 2);
        assert_eq!(sim.outcome, Some(0)); // Team 0 wins
        assert!(sim
            .events
            .iter()
            .any(|e| matches!(e, Event::TeamDefeated { team: 1 })));
    }

    /// Card GCTF: a side wins at its own target. Team 1 plays to 1 and
    /// team 0 to 2: team 0's first capture does not win, team 1's does.
    #[test]
    fn a_side_wins_at_its_own_capture_target() {
        let home = Vec3::ZERO;
        let goals = [Vec3::new(100.0, 0.0, 0.0), Vec3::new(-100.0, 0.0, 0.0)];
        let capture = |sim: &mut Sim, u: UnitHandle, goal: Vec3| {
            sim.unit_mut(u).unwrap().soldier.pos = home;
            sim.tick_ctf(0.1);
            sim.unit_mut(u).unwrap().soldier.pos = goal;
            sim.tick_ctf(0.1);
        };
        let mut sim = setup_sim();
        let mut ctf = CtfState::new_space_one_flag(5, home, goals[0], goals[1]);
        ctf.set_side_limits([2, 1]);
        assert_eq!(ctf.limits(), [2, 1]);
        sim.install_ctf(ctf);
        let u0 = spawn_soldier(&mut sim, 0, Vec3::new(0.0, 0.0, 500.0));
        capture(&mut sim, u0, goals[0]);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
        assert!(sim.outcome.is_none(), "one of team 0's two is not a win");
        sim.unit_mut(u0).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 500.0);
        let u1 = spawn_soldier(&mut sim, 1, Vec3::new(0.0, 0.0, -500.0));
        capture(&mut sim, u1, goals[1]);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 1]);
        assert_eq!(sim.outcome, Some(1), "team 1 plays to 1");
    }

    /// Equal targets, set or not, hash as the one shared limit; differing
    /// targets add their own record.
    #[test]
    fn side_limits_hash_only_when_they_differ() {
        let bytes = |ctf: &CtfState| {
            let mut out = Vec::new();
            ctf.hash_into(&mut |b| out.extend_from_slice(b));
            out
        };
        let base = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::Y);
        let mut equal = base.clone();
        equal.set_side_limits([5, 5]);
        assert_eq!(equal.score_limit_side, None);
        assert_eq!(bytes(&equal), bytes(&base));
        let mut sides = base.clone();
        sides.set_side_limits([5, 4]);
        assert_eq!(sides.limits(), [5, 4]);
        assert_ne!(bytes(&sides), bytes(&base));
        // The whole sim's hash too.
        let mut a = Sim::empty(7);
        let mut b = Sim::empty(7);
        a.install_ctf(base.clone());
        b.install_ctf(equal);
        assert_eq!(a.hash(), b.hash());
        b.ctf.as_mut().unwrap().set_side_limits([4, 5]);
        assert_ne!(a.hash(), b.hash());
    }

    /// A ground capture is entering the authored region: kas2's base
    /// cylinder stands with its centre ~9 m over the floor, where the
    /// sphere of its radius never reaches a soldier.
    #[test]
    fn a_ground_capture_uses_the_authored_region() {
        let floor = Vec3::new(117.0, 31.0, -175.0);
        let centre = floor + Vec3::new(0.0, 9.0, 0.0);
        let mut r = CaptureRegion::new(0, centre, 2.5);
        assert!(!r.contains(floor + GROUND_CARRIED_OFFSET));
        r.area = crate::region::Region::from_rows(
            "cylinder",
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            centre.to_array(),
            [1.8, 10.0, 1.8],
        );
        assert!(r.contains(floor + GROUND_CARRIED_OFFSET));
        assert!(!r.contains(floor + Vec3::new(5.0, 1.5, 0.0)));
    }

    /// The pair scales with the session limit and never passes 60/40.
    #[test]
    fn side_limits_scale_with_the_session_limit_inside_the_cap() {
        assert_eq!(scaled_side_limits([5, 4], 5), [5, 4]);
        assert_eq!(scaled_side_limits([5, 4], 10), [10, 8]);
        assert_eq!(scaled_side_limits([6, 4], 3), [3, 2]);
        assert_eq!(scaled_side_limits([6, 4], 1), [1, 1]);
        assert_eq!(scaled_side_limits([4, 6], 15), [12, 18]);
        assert_eq!(scaled_side_limits([9, 4], 5), [6, 4]);
        for limit in 1..=15 {
            for a in 1..=8 {
                for b in 1..=8 {
                    let [x, y] = scaled_side_limits([a, b], limit);
                    assert!(x >= 1 && y >= 1);
                    assert!(
                        2 * x.max(y) <= 3 * x.min(y),
                        "{a}:{b} at {limit} -> {x}:{y}"
                    );
                }
            }
        }
    }

    /// A round judged on points weighs each side's points by its own target.
    #[test]
    fn points_lead_is_the_share_of_each_sides_target() {
        use std::cmp::Ordering;
        let mut c = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::Y);
        c.team_points = [2, 2];
        assert_eq!(c.points_leader(), Ordering::Equal);
        c.set_side_limits([5, 4]);
        assert_eq!(c.points_leader(), Ordering::Less);
        c.team_points = [5, 4];
        assert_eq!(c.points_leader(), Ordering::Equal);
        c.team_points = [3, 2];
        assert_eq!(c.points_leader(), Ordering::Greater);
    }

    #[test]
    fn test_ctf_dropped_timeout_and_cooldown() {
        let mut sim = setup_sim();
        let home = Vec3::new(0.0, 0.0, 0.0);
        let ctf = CtfState::new_space_one_flag(
            3,
            home,
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(-100.0, 0.0, 0.0),
        );
        sim.install_ctf(ctf);

        let u0 = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert!(sim.ctf.as_ref().unwrap().flags[0].carrier().is_some());

        // Kill u0 so flag is dropped
        sim.unit_mut(u0).unwrap().alive = false;
        sim.tick_ctf(0.1);

        let ctf_state = sim.ctf.as_ref().unwrap();
        match ctf_state.flags[0].status {
            FlagStatus::Dropped {
                timer,
                pickup_cooldown,
            } => {
                assert!(timer <= SPACE_FLAG_RETURN_TIMEOUT);
                assert!(pickup_cooldown > 0.0);
            }
            _ => panic!("Expected dropped flag"),
        }

        // Another unit at the dropped location should NOT pick it up while cooldown > 0
        let u1 = spawn_soldier(&mut sim, 1, home);
        sim.tick_ctf(0.1);
        assert!(matches!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Dropped { .. }
        ));

        // Advance past cooldown (0.5s total)
        sim.tick_ctf(0.4);
        // Now u1 should pick it up
        assert_eq!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Carried { carrier: u1 }
        );

        // Kill u1 and let full 15s timeout elapse
        sim.unit_mut(u1).unwrap().alive = false;
        sim.tick_ctf(0.1); // Flag dropped
        sim.tick_ctf(15.5); // Advance past 15s timeout

        let ctf_state = sim.ctf.as_ref().unwrap();
        assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
        assert_eq!(ctf_state.flags[0].current_pos, home);
        assert!(sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
    }

    /// OURS (2026-12-11): a flag dropped outside the battlefield boundary goes
    /// home on that tick; one dropped inside keeps its timer.
    #[test]
    fn a_flag_dropped_outside_the_boundary_goes_home_at_once() {
        let mut sim = setup_sim();
        sim.boundary
            .add_shape(&[[-60.0, -60.0], [-60.0, 60.0], [60.0, 60.0], [60.0, -60.0]]);
        let team0_home = Vec3::new(-50.0, 0.0, 0.0);
        let team1_home = Vec3::new(50.0, 0.0, 0.0);
        let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
        sim.install_ctf(ctf);

        // Dropped inside: it waits.
        let u1 = spawn_soldier(&mut sim, 1, team0_home);
        sim.tick_ctf(0.1);
        assert!(sim.ctf.as_ref().unwrap().flags[0].carrier().is_some());
        sim.unit_mut(u1).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 40.0);
        sim.unit_mut(u1).unwrap().alive = false;
        sim.tick_ctf(0.1);
        sim.tick_ctf(0.1);
        let status = sim.ctf.as_ref().unwrap().flags[0].status;
        assert!(
            matches!(status, FlagStatus::Dropped { .. }),
            "{status:?} {:?}",
            sim.events
        );
        sim.ctf.as_mut().unwrap().flags[0].status = FlagStatus::AtHome;
        sim.ctf.as_mut().unwrap().flags[0].current_pos = team0_home;

        // Carried out past the edge and dropped there: home on the next tick.
        let u2 = spawn_soldier(&mut sim, 1, team0_home);
        sim.tick_ctf(0.1);
        assert_eq!(sim.ctf.as_ref().unwrap().flags[0].carrier(), Some(u2));
        sim.unit_mut(u2).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 75.0);
        sim.unit_mut(u2).unwrap().alive = false;
        sim.events.clear();
        sim.tick_ctf(0.1);
        sim.tick_ctf(0.1);
        let flag = &sim.ctf.as_ref().unwrap().flags[0];
        assert_eq!(flag.status, FlagStatus::AtHome);
        assert_eq!(flag.current_pos, team0_home);
        assert!(sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
    }

    /// A homed ground flag starts its return timer at the flag class's
    /// Lifespan (`com_item_flag`: 15 s), not the 60 s of a flag with no home
    /// (FUN_0035d2f8 B2:343280-343287), and is home again once it runs out.
    #[test]
    fn two_flag_drop_returns_after_the_class_lifespan() {
        let mut sim = setup_sim();
        let team0_home = Vec3::new(-50.0, 0.0, 0.0);
        let team1_home = Vec3::new(50.0, 0.0, 0.0);
        let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
        assert!(ctf.flags.iter().all(|f| f.drop_timeout == 15.0));
        assert_eq!(
            CtfState::new_ground_one_flag(3, team0_home, team1_home, team0_home).flags[0]
                .drop_timeout,
            GROUND_FLAG_LIFESPAN
        );
        sim.install_ctf(ctf);
        let u1 = spawn_soldier(&mut sim, 1, team0_home);
        sim.tick_ctf(0.1);
        sim.unit_mut(u1).unwrap().soldier.pos = Vec3::ZERO;
        sim.unit_mut(u1).unwrap().alive = false;
        sim.tick_ctf(0.1);
        match sim.ctf.as_ref().unwrap().flags[0].status {
            FlagStatus::Dropped { timer, .. } => assert!(timer > 14.0 && timer <= 15.0),
            s => panic!("expected a dropped flag, got {s:?}"),
        }
        sim.tick_ctf(14.0);
        assert!(matches!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Dropped { .. }
        ));
        sim.tick_ctf(1.1);
        assert_eq!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::AtHome
        );
    }

    #[test]
    fn two_flag_owners_cannot_touch_their_dropped_flag() {
        let mut sim = setup_sim();
        let team0_home = Vec3::new(-50.0, 0.0, 0.0);
        let team1_home = Vec3::new(50.0, 0.0, 0.0);
        let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
        sim.install_ctf(ctf);

        // Enemy u1 (team 1) picks up Team 0 flag (flag 0)
        let u1 = spawn_soldier(&mut sim, 1, team0_home);
        sim.tick_ctf(0.1);
        assert_eq!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Carried { carrier: u1 }
        );

        // u1 dies at (0, 0, 0)
        sim.unit_mut(u1).unwrap().soldier.pos = Vec3::ZERO;
        sim.unit_mut(u1).unwrap().alive = false;
        sim.tick_ctf(0.1);
        assert!(matches!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Dropped { .. }
        ));

        // Advance cooldown past 0.5s
        sim.tick_ctf(0.5);

        // The owning team cannot touch its own flag (AllowTeamPickup 0):
        // a friendly standing on it leaves it dropped, the countdown runs.
        let _u0 = spawn_soldier(&mut sim, 0, Vec3::ZERO);
        sim.events.clear();
        sim.tick_ctf(0.1);
        assert!(matches!(
            sim.ctf.as_ref().unwrap().flags[0].status,
            FlagStatus::Dropped { .. }
        ));
        assert!(!sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagReturned { .. } | Event::FlagPickedUp { .. })));

        sim.tick_ctf(GROUND_FLAG_LIFESPAN);
        let ctf_state = sim.ctf.as_ref().unwrap();
        assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
        assert_eq!(ctf_state.flags[0].current_pos, team0_home);
        assert!(sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
    }

    /// A ground 1-flag round with the ground rules on, flag at `home`.
    fn ground_one_flag(sim: &mut Sim, home: Vec3, goal0: Vec3, goal1: Vec3) {
        let mut ctf = CtfState::new_ground_one_flag(5, home, goal0, goal1);
        ctf.enable_ground_rules();
        sim.install_ctf(ctf);
    }

    fn flag0(sim: &Sim) -> &Flag {
        &sim.ctf.as_ref().unwrap().flags[0]
    }

    fn ground_vehicle(sim: &mut Sim, pos: Vec3) -> crate::vehicle::VehicleHandle {
        sim.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: Some(0),
            neutral_when_empty: false,
            spawn_pad: None,
            pos,
            yaw: 0.0,
            max_health: 1000.0,
            health_type: HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        })
    }

    /// The ground rules extend the flag hash only when they are on: a space
    /// flag and a ground flag without them hash as before.
    #[test]
    fn ground_rules_hash_only_ground_flags() {
        let bytes = |ctf: &CtfState| {
            let mut out = Vec::new();
            ctf.hash_into(&mut |bytes| out.extend_from_slice(bytes));
            out
        };
        let mut space = CtfState::new_space_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let before = bytes(&space);
        space.enable_ground_rules();
        assert!(
            space.flags[0].ground.is_none(),
            "a space flag has no gravity"
        );
        assert_eq!(bytes(&space), before);
        let mut ground = CtfState::new_ground_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let before = bytes(&ground);
        ground.enable_ground_rules();
        assert_eq!(
            ground.flags[0].ground.unwrap().carry_limit,
            Some(ONE_FLAG_CARRY_LIMIT)
        );
        assert_ne!(bytes(&ground), before);
        let mut two = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        two.enable_ground_rules();
        assert!(two
            .flags
            .iter()
            .all(|f| f.ground.unwrap().carry_limit.is_none()));
    }

    /// The 1-flag carry limit: 180 s from pickup, then home with the
    /// carried-too-long event and a reset; not a moment before.
    #[test]
    fn one_flag_carry_times_out_at_180_seconds() {
        let mut sim = setup_sim();
        let home = Vec3::new(5.0, 0.0, 0.0);
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 100.0);
        for _ in 0..179 {
            sim.tick_ctf(1.0);
        }
        sim.tick_ctf(0.9);
        assert_eq!(flag0(&sim).carrier(), Some(u), "179.9 s: still carried");
        assert!(!sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagCarryTimeout { .. })));
        sim.tick_ctf(0.2);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
        assert_eq!(flag0(&sim).current_pos, home);
        let timeout = sim
            .events
            .iter()
            .position(|e| matches!(e, Event::FlagCarryTimeout { flag: 0 }))
            .expect("the carry limit fires");
        assert!(matches!(
            sim.events.get(timeout + 1),
            Some(Event::FlagReset { flag: 0 })
        ));
        // A 2-flag carry has no limit.
        let mut sim = setup_sim();
        let mut ctf = CtfState::new_two_flag(
            5,
            Vec3::new(-50.0, 0.0, 0.0),
            Vec3::new(-50.0, 0.0, 0.0),
            Vec3::new(50.0, 0.0, 0.0),
            Vec3::new(50.0, 0.0, 0.0),
        );
        ctf.enable_ground_rules();
        sim.install_ctf(ctf);
        let u = spawn_soldier(&mut sim, 1, Vec3::new(-50.0, 0.0, 0.0));
        sim.tick_ctf(0.1);
        sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 100.0);
        sim.tick_ctf(400.0);
        assert_eq!(flag0(&sim).carrier(), Some(u));
    }

    /// A ground flag is picked up on foot only; a space flag still lets a
    /// pilot scoop it from 20 m.
    #[test]
    fn ground_flags_are_picked_up_on_foot_only() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let v = ground_vehicle(&mut sim, Vec3::new(1.0, 0.0, 0.0));
        let pilot = spawn_soldier(&mut sim, 0, Vec3::new(1.0, 0.0, 0.0));
        assert!(sim.enter_vehicle(pilot, v, 0));
        sim.unit_mut(pilot).unwrap().soldier.pos = home;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "mounted: no pickup");
        sim.exit_vehicle(pilot);
        sim.unit_mut(pilot).unwrap().soldier.pos = home;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(pilot), "on foot: picked up");

        // Space keeps the flyer pickup.
        let mut sim = setup_sim();
        let mut space = CtfState::new_space_one_flag(5, home, home, home);
        space.enable_ground_rules();
        sim.install_ctf(space);
        let v = ground_vehicle(&mut sim, Vec3::new(15.0, 0.0, 0.0));
        let pilot = spawn_soldier(&mut sim, 0, Vec3::new(15.0, 0.0, 0.0));
        assert!(sim.enter_vehicle(pilot, v, 0));
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(pilot));
    }

    /// A droideka that is rolling up, rolling or unrolling cannot pick up
    /// a ground flag; on its legs it can, and then it cannot fold.
    #[test]
    fn a_rolling_droideka_cannot_pick_up_a_ground_flag() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let deka = sim
            .spawn(&UnitSpec {
                droideka: Some(std::sync::Arc::new(Default::default())),
                ..UnitSpec::trooper(0, home)
            })
            .unwrap();
        sim.unit_mut(deka).unwrap().soldier.pos = home;
        for state in [
            crate::droideka::IDLE_TO_ROLL,
            crate::droideka::ROLLING,
            crate::droideka::ROLL_TO_IDLE,
        ] {
            sim.unit_mut(deka).unwrap().droideka.as_mut().unwrap().state = state;
            sim.tick_ctf(0.1);
            assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "state {state}");
        }
        sim.unit_mut(deka).unwrap().droideka.as_mut().unwrap().state = crate::droideka::IDLE;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(deka));
        assert!(sim.carries_flag(deka));
    }

    /// In a LAN ground round a human player inside his spawn
    /// invulnerability cannot take a flag (the PS2 PickUp, card GCTF); a
    /// bot can, and outside LAN nothing changes.
    #[test]
    fn a_human_just_spawned_in_a_lan_round_cannot_pick_up_a_ground_flag() {
        for lan in [false, true] {
            let mut sim = setup_sim();
            sim.netplay_rows = lan;
            let home = Vec3::ZERO;
            ground_one_flag(
                &mut sim,
                home,
                Vec3::new(500.0, 0.0, 0.0),
                Vec3::new(-500.0, 0.0, 0.0),
            );
            let man = sim.spawn(&UnitSpec::trooper(0, home)).unwrap();
            sim.unit_mut(man).unwrap().is_player = true;
            sim.unit_mut(man).unwrap().soldier.pos = home;
            sim.tick_ctf(0.1);
            if !lan {
                assert_eq!(flag0(&sim).carrier(), Some(man));
                assert!(sim.ctf.as_ref().unwrap().spawn_guard.is_empty());
                continue;
            }
            assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "inside the guard");
            sim.tick += SPAWN_GUARD_SECS * u64::from(crate::TICK_HZ);
            sim.tick_ctf(0.1);
            assert_eq!(flag0(&sim).carrier(), Some(man), "after the guard");
        }
    }

    /// A ground flag whose carrier is gone (despawned, a LAN peer left)
    /// goes home instead of dropping where it was.
    #[test]
    fn a_vanished_carrier_sends_the_ground_flag_home() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(40.0, 0.0, 0.0);
        sim.tick_ctf(0.1);
        sim.events.clear();
        sim.units[u.index as usize].gen += 1;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
        assert_eq!(flag0(&sim).current_pos, home);
        assert!(sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
        assert!(!sim
            .events
            .iter()
            .any(|e| matches!(e, Event::FlagDropped { .. })));
    }

    /// Locals (team 2 and up) never pick up a flag.
    #[test]
    fn locals_never_pick_up_a_flag() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let jawa = spawn_soldier(&mut sim, 0, home);
        sim.unit_mut(jawa).unwrap().team = 2;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
        let u = spawn_soldier(&mut sim, 1, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
    }

    /// A capture waits more than 0.3 s after the carrier mounts: an entry
    /// sooner than that is spent, and only a new entry scores.
    #[test]
    fn capture_waits_out_a_mount_change() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        let goal = Vec3::new(200.0, 0.0, 0.0);
        ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        // Board a vehicle outside the region, then drive in 0.2 s later.
        let v = ground_vehicle(&mut sim, Vec3::new(5.0, 0.0, 0.0));
        sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(5.0, 0.0, 0.0);
        assert!(sim.enter_vehicle(u, v, 0));
        sim.tick_ctf(0.1);
        sim.tick_ctf(0.1);
        sim.vehicle_mut(v).unwrap().pos = goal;
        sim.tick_ctf(0.1);
        assert_eq!(
            flag0(&sim).carrier(),
            Some(u),
            "entered 0.2 s after boarding"
        );
        for _ in 0..10 {
            sim.tick_ctf(0.1);
        }
        assert_eq!(
            sim.ctf.as_ref().unwrap().team_points,
            [0, 0],
            "that entry is spent"
        );
        // Out and in again, settled: one capture.
        sim.vehicle_mut(v).unwrap().pos = Vec3::new(5.0, 0.0, 0.0);
        sim.tick_ctf(0.1);
        sim.vehicle_mut(v).unwrap().pos = goal;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "captured");
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
        // On foot from the pickup: no wait.
        let u2 = spawn_soldier(&mut sim, 1, home);
        sim.unit_mut(u).unwrap().alive = false;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u2));
        sim.unit_mut(u2).unwrap().soldier.pos = Vec3::new(-500.0, 0.0, 0.0);
        sim.tick_ctf(0.05);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 1]);
    }

    /// A carrier who enters his region too soon after boarding, then gets
    /// out and stands there, never scores: a mount change inside is no
    /// entry. Walking out and back in scores.
    #[test]
    fn a_standing_carrier_does_not_score_after_a_dismount() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        let goal = Vec3::new(200.0, 0.0, 0.0);
        ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        // Teleported in with a boarding on the same tick: spent.
        let v = ground_vehicle(&mut sim, goal);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        assert!(sim.enter_vehicle(u, v, 0));
        sim.tick_ctf(0.1);
        assert!(flag0(&sim).ground.unwrap().inside);
        for _ in 0..10 {
            sim.tick_ctf(0.1);
        }
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [0, 0], "seated");
        // Out of the vehicle, standing in the region.
        sim.exit_vehicle(u);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        assert!(sim.unit(u).unwrap().mount.is_none());
        for _ in 0..30 {
            sim.tick_ctf(0.1);
        }
        assert_eq!(flag0(&sim).carrier(), Some(u));
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [0, 0], "standing");
        sim.unit_mut(u).unwrap().soldier.pos = goal + Vec3::new(40.0, 0.0, 0.0);
        sim.tick_ctf(0.1);
        assert!(!flag0(&sim).ground.unwrap().inside);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        sim.tick_ctf(0.1);
        assert_eq!(
            sim.ctf.as_ref().unwrap().team_points,
            [1, 0],
            "walked back in"
        );
    }

    /// Entering scores once; the carrier state clears with the flag home.
    #[test]
    fn entering_the_region_scores_once() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        let goal = Vec3::new(200.0, 0.0, 0.0);
        ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        assert!(!flag0(&sim).ground.unwrap().inside);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        for _ in 0..20 {
            sim.tick_ctf(0.1);
        }
        let captures = sim
            .events
            .iter()
            .filter(|e| matches!(e, Event::FlagCaptured { .. }))
            .count();
        assert_eq!(captures, 1);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
        assert!(!flag0(&sim).ground.unwrap().inside, "no carrier, no state");
    }

    /// 1-flag: a flag picked up inside the picker's own capture region does
    /// not score until he walks out and back in.
    #[test]
    fn a_one_flag_pickup_inside_the_region_needs_a_new_entry() {
        let mut sim = setup_sim();
        let goal = Vec3::new(200.0, 0.0, 0.0);
        ground_one_flag(&mut sim, Vec3::ZERO, goal, Vec3::new(-500.0, 0.0, 0.0));
        // The flag lies dropped in team 0's region.
        {
            let f = &mut sim.ctf.as_mut().unwrap().flags[0];
            f.current_pos = goal;
            f.landed = true;
            f.status = FlagStatus::Dropped {
                timer: 15.0,
                pickup_cooldown: 0.0,
            };
        }
        let u = spawn_soldier(&mut sim, 0, goal);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        assert!(flag0(&sim).ground.unwrap().inside);
        for _ in 0..20 {
            sim.tick_ctf(0.1);
        }
        assert_eq!(
            sim.ctf.as_ref().unwrap().team_points,
            [0, 0],
            "picked up inside"
        );
        sim.unit_mut(u).unwrap().soldier.pos = goal + Vec3::new(40.0, 0.0, 0.0);
        sim.tick_ctf(0.1);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        sim.tick_ctf(0.1);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0], "out and in");
    }

    /// 2-flag: an enemy flag picked up inside the picker's own capture
    /// region scores at once (the next tick).
    #[test]
    fn a_two_flag_pickup_inside_the_region_scores() {
        let mut sim = setup_sim();
        let base0 = Vec3::new(200.0, 0.0, 0.0);
        let base1 = Vec3::new(-200.0, 0.0, 0.0);
        let mut ctf = CtfState::new_two_flag(5, base0, base0, base1, base1);
        ctf.enable_ground_rules();
        sim.install_ctf(ctf);
        // Team 1's flag lies dropped in team 0's base.
        {
            let f = &mut sim.ctf.as_mut().unwrap().flags[1];
            f.current_pos = base0 + Vec3::new(1.0, 0.0, 0.0);
            f.landed = true;
            f.status = FlagStatus::Dropped {
                timer: 15.0,
                pickup_cooldown: 0.0,
            };
        }
        let u = spawn_soldier(&mut sim, 0, base0 + Vec3::new(1.0, 0.0, 0.0));
        sim.tick_ctf(0.1);
        assert_eq!(sim.ctf.as_ref().unwrap().flags[1].carrier(), Some(u));
        sim.tick_ctf(0.1);
        assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
    }

    /// A dropped ground flag starts 1 m above the carrier and falls to the
    /// floor.
    #[test]
    fn ground_drop_starts_a_metre_up_and_lands() {
        let mut sim = setup_sim();
        sim.heightfield = Some(crate::sim::tests::flat_ground());
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let u = spawn_soldier(&mut sim, 0, home);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(u));
        let at = Vec3::new(10.0, 0.0, 10.0);
        sim.unit_mut(u).unwrap().soldier.pos = at;
        sim.unit_mut(u).unwrap().alive = false;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).current_pos, at + Vec3::Y);
        assert_eq!(flag0(&sim).vel, Vec3::ZERO);
        assert!(sim.events.iter().any(|e| matches!(
            e,
            Event::FlagDropped { pos, .. } if *pos == at + Vec3::Y
        )));
        for _ in 0..30 {
            sim.tick_ctf(1.0 / 30.0);
        }
        let f = flag0(&sim);
        assert!(f.landed, "on the floor");
        assert_eq!(f.current_pos.y, GROUND_FLAG_CLEARANCE);
        assert!(matches!(f.status, FlagStatus::Dropped { .. }));
    }

    /// Only a ground-rules carrier is locked.
    #[test]
    fn carries_flag_names_ground_carriers_only() {
        let mut sim = setup_sim();
        let home = Vec3::ZERO;
        let mut space = CtfState::new_space_one_flag(5, home, home, home);
        let u = spawn_soldier(&mut sim, 0, home);
        space.flags[0].status = FlagStatus::Carried { carrier: u };
        sim.install_ctf(space);
        assert!(!sim.carries_flag(u));
        let mut ground = CtfState::new_ground_one_flag(5, home, home, home);
        ground.enable_ground_rules();
        ground.flags[0].status = FlagStatus::Carried { carrier: u };
        sim.install_ctf(ground);
        assert!(sim.carries_flag(u));
    }
}
