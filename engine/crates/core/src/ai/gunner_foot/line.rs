//! Friendly-fire line-of-fire and blast clearance checks for foot gunners.

use crate::ai::{LINE_CLEAR, LINE_PAST, LINE_SPREAD};
use crate::fmath::FloatExt;
use crate::sim::Sim;
use crate::unit::{Unit, UnitHandle};
use glam::Vec3;

/// How late a shot of class `wc` leaves and how fast it flies (s, m/s), for
/// [`friend_in_line`]. Card HVYW (OURS): a missile leaves a wind-up late and
/// flies slowly. Card TEAM (OURS): any other shot leaves after this tick's
/// walk - the sim moves the units, then fires - so a friend crossing a metre
/// in front of the muzzle met it (a mortar's shell, one tick old: 40 of the
/// BF2 maps' 53 mortar team kills in 8 seeds, the friend 1-2 m out).
pub(super) fn shot_late(wc: &crate::weapon::WeaponClass) -> (f32, f32) {
    let late = match wc.ordnance.kind {
        crate::weapon::OrdKind::Missile => wc.initial_salvo_delay,
        _ => 1.0 / crate::TICK_HZ as f32,
    };
    (late, wc.shot_ordnance().velocity)
}

/// Card FFLN: is a unit of `u`'s own team in its line of fire — the unit's
/// own aim from `eye`, out to `range` (its target) and [`LINE_PAST`] beyond,
/// where a miss flies on? A friend is in the line when its capsule's axis is
/// within [`LINE_CLEAR`] of it, widening by `spread` per metre ([`LINE_SPREAD`]
/// and the weapon's own spread). A friend beside or behind the muzzle counts
/// when it is that close to the muzzle itself. The answer is the side to step
/// to, away from the nearest such friend (+1 = the unit's right). OURS: the PS2's bots shoot through their friends
/// (`analysis/re-blaster-damage.md` section 6.3). Riders are behind their
/// vehicle's hull and are not counted.
///
/// Card HVYW (OURS): `late` is a MISSILE's wind-up (s) and speed (m/s). The
/// rocket leaves the tube a quarter of a second after the trigger and takes
/// a third of a second more to a tank 30 m off, and it kills the friend it
/// meets outright where a rifle's bolt wounds him: its line is cleared by
/// what the shooter walks in the wind-up and what the friend walks until
/// the rocket is where he is, on top of [`LINE_CLEAR`].
/// Card TEAM: the fastest a soldier walks or a shooter is carried, for the
/// grid's bound on [`friend_in_line`] (m/s; a sprint is under 10).
const LINE_WALK_BOUND: f32 = 20.0;

pub(super) fn friend_in_line(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    eye: Vec3,
    range: f32,
    spread: f32,
    late: Option<(f32, f32)>,
) -> Option<i8> {
    let (dir, right, _) = u.aim_frame();
    let line = Line {
        team: u.team,
        me: Some(me),
        eye,
        dir,
        right,
        own: u.soldier.vel.length(),
    };
    friend_on_line(sim, &line, range, spread, late)
}

/// A line of fire for [`friend_on_line`]: whose it is (`me` is skipped; an
/// item has no body in the way), where it starts and its aim frame, and how
/// fast the shooter moves (a missile's wind-up).
pub(crate) struct Line {
    pub team: u8,
    pub me: Option<UnitHandle>,
    pub eye: Vec3,
    pub dir: Vec3,
    pub right: Vec3,
    pub own: f32,
}

/// Card TKFIX (OURS, FFLN's rule carried to a bot's items): the auto-turret's
/// and a bot-flown remote droid's gun hold their shot while a friend on foot
/// is in the line of fire, as a soldier's does ([`friend_in_line`]). Their
/// guns fire inside a wide cone round the target and a salvo, once started,
/// runs on while the gun still swings, so both ends are asked: the gun's aim
/// (`aim`, its look frame) and the line from `muzzle` to the target `at`.
/// `spread` is the gun's own cone (radians); [`LINE_SPREAD`] is added here.
pub(crate) fn item_line_blocked(
    sim: &Sim,
    team: u8,
    muzzle: Vec3,
    aim: (Vec3, Vec3, Vec3),
    at: Vec3,
    spread: f32,
) -> bool {
    let range = (at - muzzle).length();
    let to = (at - muzzle).normalize_or_zero();
    let side = to.cross(Vec3::Y).normalize_or_zero();
    [(aim.0, aim.1), (to, side)]
        .into_iter()
        .any(|(dir, right)| {
            let line = Line {
                team,
                me: None,
                eye: muzzle,
                dir,
                right,
                own: 0.0,
            };
            friend_on_line(sim, &line, range, LINE_SPREAD + spread, None).is_some()
        })
}

/// Card TKFIX (OURS, RKEX's rule carried to a bot's droid): a unit of `team`
/// on foot within `r` + [`BLAST_CLEAR`] of `at`, where a bot's droid would
/// set off its destruct.
pub(crate) fn friend_near_blast(sim: &Sim, team: u8, at: Vec3, r: f32) -> bool {
    if r <= 0.0 {
        return false;
    }
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    near.iter().any(|&i| {
        let o = &sim.units[i as usize];
        sim.allied(team, o.team)
            && o.mount.is_none()
            && o.alive
            && o.capsule().center().distance(at) < r + BLAST_CLEAR
    })
}

/// [`friend_in_line`]'s geometry, for any line of fire.
fn friend_on_line(
    sim: &Sim,
    line: &Line,
    range: f32,
    spread: f32,
    late: Option<(f32, f32)>,
) -> Option<i8> {
    let Line {
        team,
        me,
        eye,
        dir,
        right,
        own,
    } = *line;
    let reach = range + LINE_PAST;
    let mut best: Option<(f32, i8)> = None;
    // Card TEAM: a friend in the line stands within the line's reach and
    // its widest clearance of the eye, plus what a unit at
    // [`LINE_WALK_BOUND`] walks before the shot is there; a missile's
    // walked term is longer, so it asks every unit.
    let wide = reach + LINE_CLEAR + spread.fmax(0.0) * reach + 1.0;
    let bound = match late {
        None => wide,
        Some((wind, speed)) if wind < 0.1 && speed > 20.0 => {
            wide + 2.0 * LINE_WALK_BOUND * (wind + reach / speed)
        }
        Some(_) => f32::INFINITY,
    };
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(eye, bound, &mut near);
    for &i in &near {
        let (h, o) = (sim.handle(i as usize), &sim.units[i as usize]);
        if Some(h) == me || !sim.allied(team, o.team) || o.mount.is_some() {
            continue;
        }
        let c = o.capsule();
        let (lo, hi) = (
            c.base.y + c.radius,
            c.base.y + (c.height - c.radius).fmax(c.radius),
        );
        // The nearest points of the ray and the (vertical) axis: the ray's
        // parameter for the axis' middle, the axis point at that height, and
        // the parameter once more for that point.
        let mut q = Vec3::new(c.base.x, 0.5 * (lo + hi), c.base.z);
        let mut t = 0.0;
        for _ in 0..2 {
            t = (q - eye).dot(dir).clamp(0.0, reach);
            q.y = (eye.y + dir.y * t).clamp(lo, hi);
        }
        if best.is_some_and(|(bt, _)| bt <= t) {
            continue;
        }
        let off = q - (eye + dir * t);
        let walked = late.map_or(0.0, |(wind, speed)| {
            own * wind + o.soldier.vel.length() * (wind + t / speed.fmax(1.0))
        });
        if off.length() < LINE_CLEAR + spread * t + walked {
            best = Some((t, if off.dot(right) > 0.0 { -1 } else { 1 }));
        }
    }
    best.map(|(_, side)| side)
}

/// Card RKEX (OURS, FFLN's rule carried to the blast): a weapon whose
/// ordnance detonates an impact explosion (the rocket launchers) holds its
/// shot while a unit of `u`'s team on foot stands within the explosion's
/// `DamageRadiusOuter` + [`BLAST_CLEAR`] of the target `at` - the blast that
/// kills the target kills him too. The PS2's bots fire regardless
/// (re-soldier-ai 6: no awareness of an AI friend); the side is the one
/// away from the nearest such friend, as [`friend_in_line`]'s.
pub(super) fn friend_in_blast(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    at: Vec3,
    wc: &crate::weapon::WeaponClass,
) -> Option<i8> {
    let r = wc.ordnance.explosion.as_ref()?.damage_outer;
    if r <= 0.0 {
        return None;
    }
    let (_, right, _) = u.aim_frame();
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    let mut best: Option<(f32, i8)> = None;
    for &i in &near {
        let (h, o) = (sim.handle(i as usize), &sim.units[i as usize]);
        if h == me || !sim.allied(u.team, o.team) || o.mount.is_some() || !o.alive {
            continue;
        }
        let off = o.capsule().center() - at;
        let d = off.length();
        if d < r + BLAST_CLEAR && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, if off.dot(right) > 0.0 { -1 } else { 1 }));
        }
    }
    best.map(|(_, side)| side)
}

/// Card RKSLF (OURS): does the exploding shot bot `i`'s weapon holds land
/// its blast on its own side? Asked where the shot leaves, not at the
/// press: the launcher's cycle releases a salvo after the trigger
/// (InitialSalvoDelay, a second salvo; `weapon::fire_cycle`), by when the
/// muzzle may face the cover beside it. The bolt's own spawn ray along the
/// aim (spread left out); true when the blast point,
/// [`crate::weapon::EXPLOSION_OFFSET`] short of the hit, is within
/// `DamageRadiusOuter` + [`BLAST_CLEAR`] of the bot or a team-mate on foot. The PS2's cycle cancels a salvo only when the weapon
/// is put away (weapon+0xc4), and its bots fire regardless (re-soldier-ai 6).
pub(crate) fn release_blasts_own_side(sim: &Sim, i: usize) -> bool {
    let u = &sim.units[i];
    let wc = &sim.weapon_classes[u.weapon_class];
    let Some(r) = wc.ordnance.explosion.as_ref().map(|e| e.damage_outer) else {
        return false;
    };
    let speed = wc.shot_ordnance().velocity;
    if r <= 0.0 || speed <= 0.0 {
        return false;
    }
    let me = sim.handle(i);
    let (fwd, _, _) = u.aim_frame();
    let who = crate::projectile::Shooter {
        owner: me,
        team: u.team,
        weapon_class: u.weapon_class,
        is_player: u.is_player,
    };
    let b = crate::projectile::Bolt::spawn(
        u.muzzle(),
        fwd,
        speed,
        wc.ordnance.life_span,
        who,
        sim.heightfield.as_ref(),
        sim.water_plane(),
        &sim.collision,
        crate::collision::HullFilter::All,
        sim.alive_units()
            .filter(|(h, _)| *h != me)
            .map(|(h, o)| (h, o.capsule())),
    );
    if matches!(b.hit, crate::projectile::Hit::None) {
        return false;
    }
    let at = b.end - fwd * crate::weapon::EXPLOSION_OFFSET;
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    near.iter().any(|&j| {
        let o = &sim.units[j as usize];
        o.alive
            && sim.allied(u.team, o.team)
            && (j as usize == i || o.mount.is_none())
            && (o.capsule().center() - at).length() < r + BLAST_CLEAR
    })
}

/// [`friend_in_blast`]'s margin past the explosion's outer radius (m): a
/// standing soldier's blast sphere reaches 0.73 m nearer than his centre
/// (`sim::blast::soldier_blast_sphere`) and a step more. PROVISIONAL (ours).
const BLAST_CLEAR: f32 = 1.0;
