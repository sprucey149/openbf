//! The chase, eye, seat and turret cameras of a walk, with the view pull, field of view and see-through rules.

use super::*;
use core::fmath::FloatExt;

const HANDOVER_RATE: f32 = 2.0;
const HANDOVER_REACH_SQUARED: f32 = 900.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CamOwner {
    Soldier(UnitHandle),
    Seat(core::vehicle::VehicleHandle, u8),
    Guided(u64),
    Droid(u64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Handover {
    pub age: f32,
    pub position: Vec3,
    pub rot: Quat,
}
const SOLDIER_MOVE_TENSION: f32 = 15.0;
const EXIT_SETTLED_SQUARED: f32 = 1.0e-6;

impl extensions::runtime::EyeClipQuery for WalkSim {
    fn clip_tracked_eye(&self, anchor: Vec3, tracked: Vec3) -> Vec3 {
        Self::clip_tracked_eye(self, anchor, tracked)
    }
}

impl WalkSim {
    pub fn camera(&self) -> Camera {
        let cam = self.camera_track().0;
        match self.cam_handover {
            Some(h) => Camera {
                near: cam.near,
                far: cam.far,
                ..flyer_camera::camera_at(h.position, h.rot, cam.fov_y)
            },
            None => cam,
        }
    }

    pub(super) fn cam_owner_now(&self) -> Option<CamOwner> {
        if self.round_end.as_ref().is_some_and(|r| r.shot.is_some())
            || self.backdrop.is_some()
            || self.death_cam.is_some()
        {
            return None;
        }
        let me = self.sim.unit(self.player).filter(|u| u.alive)?;
        if let Some(r) = self.sim.controlled_guided(self.player) {
            return Some(CamOwner::Guided(r.id));
        }
        if let Some(d) = self.sim.controlled_droid(self.player) {
            return Some(CamOwner::Droid(d.id));
        }
        Some(match me.mount {
            Some(m) => CamOwner::Seat(m.vehicle, m.seat),
            None => CamOwner::Soldier(self.player),
        })
    }

    fn cam_owner_point(&self) -> Option<Vec3> {
        Some(match self.cam_owner_now()? {
            CamOwner::Soldier(_) => self.sim.unit(self.player)?.soldier.pos,
            CamOwner::Seat(v, _) => self.sim.vehicle(v)?.pos,
            CamOwner::Guided(_) => self.sim.controlled_guided(self.player)?.pos,
            CamOwner::Droid(_) => self.sim.controlled_droid(self.player)?.pos,
        })
    }

    pub(super) fn next_cam_handover(&self, handed: bool, previous: &Camera) -> Option<Handover> {
        let from_rot = camera_rotation(previous.yaw, previous.pitch, previous.roll);
        if handed {
            return Some(Handover {
                age: 0.0,
                position: previous.position,
                rot: from_rot,
            });
        }
        let held = self.cam_handover?;
        if held.age.is_infinite() || self.cam_owner_now().is_none() {
            return None;
        }
        let age = held.age + core::TICK_DT;
        let f = HANDOVER_RATE * age;
        let new = self.camera_track().0;
        let to_rot = camera_rotation(new.yaw, new.pitch, new.roll);
        let settled = Handover {
            age: f32::INFINITY,
            position: new.position,
            rot: to_rot,
        };
        if f >= 1.0 {
            return Some(settled);
        }
        let zoom = self
            .sim
            .unit(self.player)
            .and_then(|u| u.zoom)
            .or_else(|| self.sim.seat_zoom(self.player))
            .map_or(1.0, |z| z.value);
        if zoom != 1.0 || self.first_person() {
            return Some(Handover { age, ..settled });
        }
        if new.position.distance_squared(previous.position) >= HANDOVER_REACH_SQUARED {
            return Some(settled);
        }
        let mid_rot = crate::sim_pose::quat_slerp(from_rot, to_rot, 0.5);
        let mid = (previous.position + new.position) * 0.5;
        let bow = previous.position.distance(new.position) * 0.5 * (1.0 - f);
        let arc = mid + mid_rot * Vec3::Z * bow;
        let position = previous.position + (arc - previous.position) * f;
        let position = match self.cam_owner_point() {
            Some(p) => self.handover_clear(p + Vec3::Y * CAMERA_PULL_Y, position),
            None => position,
        };
        Some(Handover {
            age,
            position,
            rot: crate::sim_pose::quat_slerp(from_rot, to_rot, f * f),
        })
    }

    fn handover_clear(&self, from: Vec3, to: Vec3) -> Vec3 {
        let mut f = if self.camera_blockers.is_empty() {
            1.0
        } else {
            self.camera_blockers.fraction(
                from,
                to,
                None,
                |i| self.live_instance_pose(i),
                &self.sim.doors,
            )
        };
        let track = to - from;
        let len = track.length();
        if let Some(h) = self.sim.heightfield.as_ref().filter(|_| len > 1e-3) {
            let cutters = &self.sim.collision.cutters;
            if let Some(t) =
                core::collision::ray_heightfield(h, cutters, from, track / len, len, 0.25)
            {
                f = f.fmin(t / len);
            }
        }
        from + track * f
    }

    /// Keep headset or tracked eye translation inside the scenery using the
    /// camera's existing blocker and terrain queries.
    pub fn clip_tracked_eye(&self, anchor: Vec3, tracked: Vec3) -> Vec3 {
        self.handover_clear(anchor, tracked)
    }

    pub(super) fn feed_handover(&mut self) {
        let Some(h) = self.cam_handover else {
            return;
        };
        if let Some(c) = &mut self.cam_flyer {
            c.eye = h.position;
            c.rot = h.rot;
        }
        if let Some(c) = &mut self.cam_gunner {
            c.eye = h.position;
            c.rot = h.rot;
        }
        if let Some(c) = &mut self.cam_guided {
            c.eye = h.position;
            c.rot = h.rot;
        }
    }

    /// The drawn camera, and for a camera the world pulls in, which one it
    /// is, its pull point and its track's clear fraction this frame.
    pub(super) fn camera_track(&self) -> (Camera, Option<Track>) {
        // The end of the round stands on its camera shot (BF1, issue #33).
        if let Some(shot) = self.round_end.as_ref().and_then(|r| r.shot) {
            let cam = Camera {
                fov_y: self.fov_y(),
                ..shot.camera()
            };
            return (cam, None);
        }
        if let Some(b) = &self.backdrop {
            return (b.camera(), None);
        }
        if let Some(cam) = self.guided_seat_camera() {
            return (cam, None);
        }
        if let Some(view) = self.held_seat_view() {
            return (view, None);
        }
        if let Some(cam) = self.spectate_camera() {
            return (cam, None);
        }
        if let Some(d) = &self.death_cam {
            return (d.camera(self.fov_y()), None);
        }
        if let Some(got) = self.droid_camera() {
            return got;
        }
        if let Some(got) = self.flyer_seat_camera() {
            return got;
        }
        if let Some(got) = self.flyer_gunner_camera() {
            return got;
        }
        if let Some(got) = self.seat_camera() {
            return got;
        }
        let me = &self.sim.units[self.player.index as usize];
        let ideal = me.ideal_camera(self.sim.ground_rules, self.sim.views());
        if me.eye_view() {
            return (self.eye_camera(&ideal), None);
        }
        let (center, position) = self.drawn_eye(me, &ideal);
        let position = position - self.cam_jet_lag;
        // A wall pulls the camera in toward the PS2's 1.5 m point: it keeps
        // its view (pitch and yaw, the look along his aim) and never drops
        // under that height to the floor at his feet (playtest 2026-10-28).
        let pull = me.soldier.pos + Vec3::Y * CAMERA_PULL_Y;
        let (position, mut track) =
            self.settle_camera(CamKind::Soldier, pull, position, None, None);
        let body = me.soldier.pos + Vec3::Y * CAMERA_SIGHT_BODY_Y.fmin(center.y - me.soldier.pos.y);
        track.sights = [center, body];
        let cam = Camera {
            position: position + self.cam_exit.unwrap_or(Vec3::ZERO),
            yaw: me.soldier.yaw,
            pitch: core::fmath::atan2(ideal.forward.y, ideal.forward.with_y(0.0).length()),
            fov_y: self.fov_y(),
            ..Camera::default()
        };
        (cam, Some(track))
    }

    pub(super) fn next_seat_view(&self) -> Option<Camera> {
        let me = self.sim.units.get(self.player.index as usize)?;
        if !me.alive {
            return self.seat_view;
        }
        me.mount.is_some().then(|| self.camera())
    }

    /// A dead rider's held seat view: it holds until he respawns, on the
    /// ground and in space alike. The PS2 player camera keeps its last
    /// matrix once the hull's destructor clears what it follows, and the
    /// death camera set up on the crash is not current (`re-vehicle-death.md`
    /// §11, a Space Assault crash). replace: a PS2 capture of a vehicle death
    /// held on the spawn screen past 4 s.
    pub(super) fn held_seat_view(&self) -> Option<Camera> {
        let me = self.sim.units.get(self.player.index as usize)?;
        self.seat_view.filter(|_| !me.alive && !me.body)
    }

    /// Is the drawn view a dead rider's held seat view?
    pub fn holds_seat_view(&self) -> bool {
        self.held_seat_view().is_some()
    }

    pub fn eye_camera(&self, eye: &core::unit::IdealCamera) -> Camera {
        look_camera(eye.position, eye.forward, self.fov_y())
    }

    pub fn first_person(&self) -> bool {
        self.sim
            .unit(self.player)
            .is_some_and(|u| u.first_person_view())
    }

    /// Is the player's view looking from the soldier's eye (first person or
    /// scope) rather than an external camera (scenic shot, backdrop, guided
    /// missile, remote droid, or vehicle seat)?
    pub fn in_eye_view(&self) -> bool {
        if self.round_end.as_ref().is_some_and(|r| r.shot.is_some())
            || self.backdrop.is_some()
            || self.sim.controlled_guided(self.player).is_some()
            || self.sim.controlled_droid(self.player).is_some()
        {
            return false;
        }
        self.sim.unit(self.player).is_some_and(|u| u.eye_view())
    }

    /// Are first-person arms and gun drawn in the player's view?
    pub fn shows_first_person_arms(&self) -> bool {
        self.in_eye_view() && self.sim.unit(self.player).is_some_and(|u| u.zoom.is_none())
    }

    /// One tick of the camera collision's stored fraction
    /// ([`WalkSim::cam_pull`]).
    pub(super) fn step_cam_pull(&mut self) {
        let Some(track) = self.camera_track().1 else {
            self.cam_pull = 1.0;
            self.cam_pull_track = None;
            return;
        };
        self.cam_pull = if self.same_cam_track(&track) {
            crate::camera_collide::ease_pull(self.cam_pull, track.raw, core::TICK_DT)
        } else {
            track.raw
        };
        self.cam_pull_track = Some((track.kind, track.target));
    }

    pub(super) fn same_cam_track(&self, track: &Track) -> bool {
        self.cam_pull_track.is_some_and(|(kind, target)| {
            kind == track.kind
                && target.distance_squared(track.target) <= CAM_PULL_SNAP_M * CAM_PULL_SNAP_M
        })
    }

    pub(super) fn drawn_eye(
        &self,
        me: &core::unit::Unit,
        ideal: &core::unit::IdealCamera,
    ) -> (Vec3, Vec3) {
        let sec = me.section();
        let Some((eye_y, offset)) = self.cam_place.filter(|_| !me.eye_view()) else {
            return (ideal.center, ideal.position);
        };
        if (eye_y, offset) == (sec.eye_y, sec.offset) {
            return (ideal.center, ideal.position);
        }
        let lift = Vec3::Y * (eye_y - sec.eye_y);
        let d = offset - sec.offset;
        let right = ideal.forward.cross(ideal.up);
        (
            ideal.center + lift,
            ideal.position + lift + right * d.x + ideal.up * d.y - ideal.forward * d.z,
        )
    }

    pub(super) fn next_cam_exit(&self, was_mounted: bool, previous: &Camera) -> Option<Vec3> {
        let me = self.sim.unit(self.player)?;
        if !me.alive
            || me.mount.is_some()
            || me.eye_view()
            || self.backdrop.is_some()
            || self.death_cam.is_some()
            || self.round_end.as_ref().is_some_and(|r| r.shot.is_some())
            || self.sim.controlled_guided(self.player).is_some()
            || self.sim.controlled_droid(self.player).is_some()
        {
            return None;
        }
        if self.cam_exit.is_none() && !was_mounted {
            return None;
        }
        let ideal = self.camera_track().0.position - self.cam_exit.unwrap_or(Vec3::ZERO);
        let center = me.soldier.pos + Vec3::Y * me.section().eye_y;
        if center.distance_squared(previous.position) > CAMERA_SNAP_SQUARED {
            return None;
        }
        let lag =
            (previous.position - ideal) * core::fmath::exp(-SOLDIER_MOVE_TENSION * core::TICK_DT);
        (lag.length_squared() > EXIT_SETTLED_SQUARED).then_some(lag)
    }

    pub(super) fn next_cam_jet_lag(&self) -> Vec3 {
        let Some(me) = self.sim.units.get(self.player.index as usize) else {
            return Vec3::ZERO;
        };
        if self.backdrop.is_some() || me.mount.is_some() || me.eye_view() {
            return Vec3::ZERO;
        }
        let vel = me.soldier.stance.jetting().then_some(me.soldier.vel);
        core::unit::jet_camera_lag(self.cam_jet_lag, vel)
    }

    pub(super) fn next_cam_place(&self) -> Option<(f32, Vec3)> {
        let me = self.sim.unit(self.player)?;
        if self.backdrop.is_some() || me.mount.is_some() || me.eye_view() {
            return None;
        }
        let sec = me.section();
        let to = (sec.eye_y, sec.offset);
        match self.cam_place {
            Some(from) if me.zoom.is_none() => Some(ease_camera_place(from, to, core::TICK_DT)),
            _ => Some(to),
        }
    }

    /// The end of the round, one frame (issue #33): it starts the first time
    /// the round is decided - the viewer's result, a shot drawn from the
    /// mission's (seeded by the round's tick), the banner for `music_secs` -
    /// and steps with this frame's presses on the stats pages (issue #50;
    /// the caller makes them when [`crate::round_end::RoundEnd::wants_stats`]).
    /// Whether it is left and which menu cue this input requested.
    pub fn follow_round_end(
        &mut self,
        dt: f32,
        pad: ui::stats::Pad,
        music_secs: Option<f32>,
        show_stats: bool,
    ) -> (bool, Option<ui::shell_feel::MenuSound>) {
        let Some(winner) = self.sim.outcome else {
            return (false, None);
        };
        // The first player's side, the one the shared sting plays for (an away first player's
        // handle may name a bot's unit: their side at the drop).
        let team = self.viewer_team();
        let r = self.round_end.get_or_insert_with(|| {
            use crate::round_end::{result_for, RoundEnd};
            let result = result_for(winner, team);
            // `FUN_00381110` plays the end movie when the winners mask has
            // bit 2, the script's team 1 (sim team 0): a draw sets both.
            let movie = self
                .campaign
                .as_ref()
                .and_then(|c| c.end_movie())
                .filter(|_| winner == 0 || winner == core::sim::OUTCOME_DRAW)
                .map(str::to_owned);
            let end = RoundEnd::start(
                result,
                &self.end_shots,
                self.sim.tick as u32,
                music_secs,
                movie,
            );
            if show_stats {
                end
            } else {
                end.without_stats()
            }
        });
        let sound = r.step(dt, pad);
        (r.done(), sound)
    }

    /// The level start's backdrop follows slot 0's spawn screen and ends
    /// with the player's first spawn (card SSELB): after that a spawn screen
    /// stands over the place he died.
    pub fn follow_backdrop(&mut self) {
        let alive = self.sim.units[self.player.index as usize].alive;
        if alive || !self.sim.spawn_screens {
            self.backdrop = None;
        }
        if let Some(b) = self.backdrop.as_mut() {
            b.follow(
                self.sim
                    .spawn_stage
                    .get(usize::from(self.local_slot))
                    .copied()
                    .unwrap_or_default(),
            );
        }
    }

    /// Where the reticle sits, as a fraction of the window's height from the
    /// top (§10.4): the point 1024 m along the player's aim ray through the
    /// drawn camera. With the camera at its ideal place that is tan(tilt) /
    /// tan(fov_y / 2) of the half height above the centre, at any aspect.
    /// A rider's stays on the centre (the seat cameras are PROVISIONAL).
    pub fn reticle_y(&self) -> f32 {
        if let Some(r) = self.sim.controlled_guided(self.player) {
            let clip = self.camera().view_proj(1.0) * (r.pos + r.forward() * 1024.0).extend(1.0);
            return 0.5 - 0.5 * clip.y / clip.w;
        }
        let me = &self.sim.units[self.player.index as usize];
        if let Some(look) = self.sim.seat_look(self.player) {
            let point = look.eye + look.view * 1024.0;
            let clip = self.camera().view_proj(1.0) * point.extend(1.0);
            return 0.5 - 0.5 * clip.y / clip.w;
        }
        let (a, d) = if let Some(droid) = self.sim.controlled_droid(self.player) {
            (droid.muzzle(), droid.aim_frame().0)
        } else {
            me.aim_ray(self.sim.ground_rules, self.sim.views())
        };
        let clip = self.camera().view_proj(1.0) * (a + d * 1024.0).extend(1.0);
        0.5 - 0.5 * clip.y / clip.w
    }

    pub(super) fn droid_camera(&self) -> Option<(Camera, Option<Track>)> {
        let d = self.sim.controlled_droid(self.player)?;
        let (target, cam) = droid_camera(d, self.sim.droid_class(d)?, self.fov_y());
        let (position, track) =
            self.settle_camera(CamKind::Droid, target, cam.position, None, None);
        Some((Camera { position, ..cam }, Some(track)))
    }

    /// The player's seat camera, when the player rides (card VSEAT). A
    /// building turret's gunner is in third person always, the camera on the
    /// gun's look; zoomed (card VTURZ) it is [`turret_scope_camera`].
    pub(super) fn seat_camera(&self) -> Option<(Camera, Option<Track>)> {
        if self.sim.seat_zoom(self.player).is_some() {
            let look = self.sim.seat_look(self.player)?;
            return Some((turret_scope_camera(&look, self.fov_y()), None));
        }
        let m = self.sim.unit(self.player)?.mount?;
        let v = self.sim.vehicle(m.vehicle)?;
        let seat = self
            .vehicle_seats
            .get(v.class as usize)
            .and_then(|r| r.get(usize::from(m.seat)));
        let gun_look = v
            .guns
            .get(usize::from(m.seat))
            .and_then(|g| g.as_ref())
            .map(|g| g.look);
        // A walker's pilot looks along the walker's aim (card WALK), armed
        // seat or not.
        let walker_pilot = v.kind == core::vehicle::VehicleKind::Walker && m.seat == 0;
        let look = if walker_pilot {
            Some((v.walker.aim_yaw, v.walker.aim_pitch))
        } else {
            gun_look
        };
        let (target, cam) = self
            .walker_seat_camera(v, seat, look)
            .or_else(|| self.turret_seat_camera(v, seat))
            .unwrap_or_else(|| {
                let origin = self.seat_pull_origin(v, m.seat);
                vehicle_camera(v, seat, look, self.fov_y(), origin)
            });
        let target = if m.seat == 0 && v.kind != core::vehicle::VehicleKind::Turret {
            self.pull_point_on_own_side(v, target)
        } else {
            target
        };
        // A building turret's camera passes its own building, as its aim
        // ray does (`Sim::aim_point`); a rider's, his own vehicle's hull.
        let (position, track) = self.settle_camera(
            CamKind::Seat,
            target,
            cam.position,
            v.instance,
            Some(m.vehicle),
        );
        Some((Camera { position, ..cam }, Some(track)))
    }

    /// `[ours]` A pilot's or a flyer gunner's pull point, stopped short of any wall or
    /// terrain between it and the section's fixed point on the vehicle. A tall model's
    /// point stands metres off the hull, and a gunner's hangs on his seat's MountPos
    /// (BF1 TIE bomber seat 1: 15 m behind). Without this it passes a hangar's sheet,
    /// a wall beside a banked flyer or the ground behind a parked one, and the camera
    /// settles on the far side of them.
    pub(super) fn pull_point_on_own_side(&self, v: &core::vehicle::Vehicle, point: Vec3) -> Vec3 {
        let base = v.pos + v.rot * (Vec3::Y * CAMERA_PULL_Y);
        let f = self.camera_blockers.fraction(
            base,
            point,
            v.instance,
            |i| self.live_instance_pose(i),
            &self.sim.doors,
        );
        let end = base + (point - base) * f;
        let Some(h) = &self.sim.heightfield else {
            return end;
        };
        let (dir, len) = ((end - base).normalize_or_zero(), (end - base).length());
        let cutters = &self.sim.collision.cutters;
        match core::collision::ray_heightfield(h, cutters, base, dir, len, 0.25) {
            Some(t) => base + dir * (t - CAMERA_TERRAIN_GAP).fmax(0.0),
            None => end,
        }
    }

    /// The point a seat's camera is pulled in toward, in the vehicle's frame: the
    /// pilot's by [`vehicle_pull_height`], and a gunner's the fixed point of his own
    /// turret's section, which no class writes (BF2 `FUN_00270540`, BF1
    /// `FUN_00225cd8`), on his gun's pivot.
    pub(crate) fn seat_pull_origin(&self, v: &core::vehicle::Vehicle, seat: u8) -> Vec3 {
        if seat == 0 {
            let top = self.vehicle_tops.get(v.class as usize).copied().flatten();
            return Vec3::Y * vehicle_pull_height(v.kind, top);
        }
        let pivot = self
            .sim
            .seat_look(self.player)
            .filter(|l| l.gun.framed)
            .map_or(Vec3::ZERO, |l| l.gun.pivot);
        pivot + Vec3::Y * CAMERA_PULL_Y
    }

    /// A building turret gunner's unzoomed camera as `(pull point, camera)`
    /// (`analysis/re-turret-draw.md` 4 [V]): `TrackCenter` and `TrackOffset` on
    /// the aim frame at the turret node, where the zoomed eye stands too
    /// ([`core::vehicle::gun::GunSetup::scope_eye`]); a class with no turret
    /// node has it at the building's origin. Hung on the origin instead,
    /// `tur_bldg_geoturret`'s centre (0, 0, -2) lay under the sheet where the
    /// ground rises behind the turret (card SEATCAM). The pull point is the
    /// section's fixed (0, [`CAMERA_PULL_Y`], 0) on the same frame.
    pub(super) fn turret_seat_camera(
        &self,
        v: &core::vehicle::Vehicle,
        seat: Option<&crate::vehicle_class::SeatSpec>,
    ) -> Option<(Vec3, Camera)> {
        let gunner = self.sim.unit(self.player)?.mount?.seat != 0;
        let framed = match v.kind {
            core::vehicle::VehicleKind::Turret => true,
            core::vehicle::VehicleKind::Flyer => gunner,
            _ => false,
        };
        if !framed {
            return None;
        }
        let (seat, l) = (seat?, self.sim.seat_look(self.player)?);
        let [x, y, z] = core::vehicle::gun::frame(l.look);
        let pivot = if l.gun.framed {
            l.gun.pivot
        } else {
            Vec3::ZERO
        };
        let frame = Mat4::from_rotation_translation(v.rot, v.pos)
            * Mat4::from_cols(
                x.extend(0.0),
                y.extend(0.0),
                z.extend(0.0),
                pivot.extend(1.0),
            );
        let (_, cam) = walker_view::camera_on_frame(
            frame,
            Vec3::from(seat.track_center.unwrap_or([0.0, 2.0, 0.0])),
            Vec3::from(seat.track_offset.unwrap_or([0.0, 1.0, 8.0])),
            seat.tilt_value.unwrap_or(0.0),
            self.fov_y(),
        );
        Some((frame.transform_point3(Vec3::Y * CAMERA_PULL_Y), cam))
    }

    /// Pull a camera wanted at `desired` looking at `target` in along the
    /// track until the world's big models are
    /// [`crate::camera_collide::CAMERA_RADIUS`] clear of it (`own_instance`,
    /// a gunner's building, excepted; props never pull, they are seen
    /// through, [`WalkSim::camera_see_through`]; vehicles pull a BF2
    /// soldier's camera, [`WalkSim::vehicle_pull`], and are seen through
    /// otherwise; a shorter track at once, a longer one at the PS2's return
    /// rate), then
    /// in short of the terrain sheet where the track crosses it
    /// (the sheet is a surface, met from above or below; a cutter's hole is
    /// none), then keep it [`CAMERA_TERRAIN_GAP`] off the sheet on the side
    /// it is on. It never moves through the sheet: BF2 GEO1's hangar is 31 m
    /// under uncut terrain, and its entrance deck lies in a cutter's hole
    /// beside the hill, where a floor alone lifted the camera onto the hill.
    pub(super) fn settle_camera(
        &self,
        kind: CamKind,
        target: Vec3,
        desired: Vec3,
        own_instance: Option<u32>,
        own_vehicle: Option<core::vehicle::VehicleHandle>,
    ) -> (Vec3, Track) {
        // The world's big drawn models: pull the camera in along the track
        // line before flooring, so a wall behind the player shortens the
        // track instead of putting the camera inside the room next door
        // (`camera_collide`).
        let raw = if self.camera_blockers.is_empty() {
            1.0
        } else {
            self.camera_blockers.fraction(
                target,
                desired,
                own_instance,
                |i| self.live_instance_pose(i),
                &self.sim.doors,
            )
        };
        let raw = if self.vehicles_pull(kind) {
            raw.fmin(self.vehicle_pull(target, desired, own_vehicle))
        } else {
            raw
        };
        let track = Track {
            kind,
            target,
            raw,
            own_instance,
            own_vehicle,
            sights: [target; 2],
        };
        // In at once, back out at the PS2's rate (`step_cam_pull`).
        let f = if self.same_cam_track(&track) {
            raw.fmin(self.cam_pull)
        } else {
            raw
        };
        let mut position = target + (desired - target) * f;
        if let Some(h) = &self.sim.heightfield {
            let track = position - target;
            let len = track.length();
            if len > 1e-3 {
                let dir = track / len;
                let cutters = &self.sim.collision.cutters;
                if let Some(t) =
                    core::collision::ray_heightfield(h, cutters, target, dir, len, 0.25)
                {
                    position = target + dir * (t - CAMERA_TERRAIN_GAP).fmax(0.0);
                }
            }
            let y = h.height_at(position.x, position.z);
            if !self
                .sim
                .collision
                .is_cut(Vec3::new(position.x, y, position.z))
            {
                position.y = if position.y >= y {
                    position.y.fmax(y + CAMERA_TERRAIN_GAP)
                } else {
                    position.y.fmin(y - CAMERA_TERRAIN_GAP)
                };
            }
        }
        (position, track)
    }

    /// Do vehicles pull this camera in? BF2's soldier camera casts its
    /// rays with mask 0x98 (`analysis/re-aim-assist.md` 10.6, B2
    /// `FUN_001cef68`): terrain 0x80, building 0x10 and 0x08, the layer
    /// BF2's vehicles collide on (`re-hover.md` 13, B2:2785-2788). BF1's
    /// 0x48 is building 8 and terrain 0x40, and its vehicles are layer 4:
    /// its camera passes through them.
    pub(super) fn vehicles_pull(&self, kind: CamKind) -> bool {
        kind == CamKind::Soldier && self.sim.ground_rules == core::soldier::GroundRules::Bf2
    }

    /// The fraction of the track from `target` to `desired` clear of every
    /// vehicle hull but `own`'s: the PS2's five parallel rays (the centre's
    /// and four moved along the camera's right and up rows, B1
    /// `FUN_001b58f0` B1:59447-59626; B2 `FUN_001cef68` the same), against
    /// the hulls' ordnance bodies,
    /// stopping [`crate::camera_collide::CAMERA_RADIUS`] short as the
    /// world's models do (the port's margin for the near plane's corners).
    pub(super) fn vehicle_pull(
        &self,
        target: Vec3,
        desired: Vec3,
        own: Option<core::vehicle::VehicleHandle>,
    ) -> f32 {
        let track = desired - target;
        let len = track.length();
        if len < 1e-3 {
            return 1.0;
        }
        let dir = track / len;
        let right = dir.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        let up = right.cross(dir);
        let r = crate::camera_collide::CAMERA_RADIUS;
        let filter = core::collision::HullFilter::HullsExcept([own, None]);
        [Vec3::ZERO, right + up, right - up, up - right, -right - up]
            .into_iter()
            .filter_map(|o| {
                self.sim.collision.ray_with(
                    target + o * r,
                    dir,
                    len,
                    core::collision::Layers::ORDNANCE,
                    filter,
                )
            })
            .map(|h| ((h.t - r) / len).clamp(0.0, 1.0))
            .fold(1.0, core::fmath::FloatExt::fmin)
    }

    /// The chase camera's vertical FOV: the PS2's, times the player's option
    /// for this view ([`Self::fov_kind`]); zoom and scopes scale with it.
    /// The PS2's is 2 atan(tan(FOV / 2) x 0.7666 / S) (`re-zoom.md` §5):
    /// [`chase_fov_y`] is it for the third-person FOV at S = 1, on every map.
    /// The seat cameras take it too (card VSEAT, PROVISIONAL).
    pub fn fov_y(&self) -> f32 {
        let kind = self.fov_kind();
        let k = clamp_fov(kind, self.fov.get(kind));
        if let Some(degrees) = self.guided_fov().or_else(|| self.flyer_fov()) {
            let (s, c) = core::fmath::sin_cos(degrees.to_radians() * 0.5);
            return (2.0 * core::fmath::atan2(PS2_FOV_TAN_SCALE * s / c, 1.0) * k).fmin(MAX_FOV_Y);
        }
        let mut fov = self.seat_fovs().map_or_else(chase_fov_y, |(third, _)| {
            let (s, c) = core::fmath::sin_cos(third.to_radians() * 0.5);
            2.0 * core::fmath::atan2(PS2_FOV_TAN_SCALE * s / c, 1.0)
        });
        if self.zoom_s != 1.0 || self.zoom_fov_mix != 0.0 {
            let (third, first) = self.zoom_fovs();
            let half = |rad: f32| {
                let (s, c) = core::fmath::sin_cos(rad * 0.5);
                s / c
            };
            let eased = half((third + (first - third) * self.zoom_fov_mix).to_radians())
                / half(third.to_radians());
            fov = 2.0 * core::fmath::atan2(half(fov) * eased, self.zoom_s);
        }
        (fov * k).fmin(MAX_FOV_Y)
    }

    /// Which Field of View option this view takes: a flyer's pilot the
    /// starfighter one, any other seat the vehicle one (as the controls
    /// pages, `control_layout::current`); on foot, a droid or a guided
    /// rocket the on-foot one.
    pub fn fov_kind(&self) -> ui::menu::FovKind {
        use ui::menu::FovKind;
        let remote = self.sim.controlled_guided(self.player).is_some()
            || self.sim.controlled_droid(self.player).is_some();
        let mounted = self.sim.unit(self.player).and_then(|u| u.mount).is_some();
        if remote {
            FovKind::OnFoot
        } else if self.player_pilots_flyer() {
            FovKind::Starfighter
        } else if mounted {
            FovKind::Vehicle
        } else {
            FovKind::OnFoot
        }
    }

    /// The (third-person, zoomed) FOVs in degrees the zoom eases between:
    /// the soldier class's, or in a seat the seat camera's unzoomed one and
    /// the turret class's `FirstPersonFOV` (card VTURZ, re-turret-draw 4: a
    /// zoomed turret's camera takes the class's +0x1bc, 48 when not
    /// authored - `tur_bldg_recoilless_lg`'s 12.98 deg at zoom 3 against
    /// 13.0-13.5 fitted to the PS2's frame, `lead_tmp/vturz/fit_fov.py`).
    pub(super) fn zoom_fovs(&self) -> (f32, f32) {
        if let Some(fovs) = self.seat_fovs() {
            return fovs;
        }
        let soldier = chase_fovs();
        let Some(m) = self.sim.unit(self.player).and_then(|u| u.mount) else {
            return soldier;
        };
        let first = self
            .sim
            .vehicle(m.vehicle)
            .and_then(|v| self.vehicle_seats.get(v.class as usize))
            .and_then(|r| r.get(usize::from(m.seat)))
            .and_then(|s| s.first_person_fov)
            .unwrap_or(48.0);
        (soldier.0, first)
    }

    /// A droid's drawn pose by its manifest instance.
    pub(super) fn station_pose(&self, instance: u32) -> Option<Mat4> {
        self.sim
            .stations
            .iter()
            .find(|s| s.instance == Some(instance))
            .map(|s| s.pose())
    }

    /// Live pose of any animated station or campaign world instance (doors).
    pub(super) fn live_instance_pose(&self, instance: u32) -> Option<Mat4> {
        self.station_pose(instance)
            .or_else(|| self.world_instance_poses()?.get(&instance).copied())
    }

    /// The props and vehicles the drawn chase camera sees through now (ours,
    /// playtest 2026-10-28, `crate::camera_collide`): those between it and
    /// the player's eye or body (a seat's or droid's camera: its target),
    /// and those it stands in. Nothing for a camera the world does not pull
    /// (the round's end, the backdrop, a zoomed turret).
    pub fn camera_see_through(&self) -> crate::camera_collide::SeeThrough {
        let (cam, Some(t)) = self.camera_track() else {
            return Default::default();
        };
        let sights = t.sights;
        let props = if self.camera_blockers.is_empty() {
            Vec::new()
        } else {
            self.camera_blockers.see_through(
                cam.position,
                &sights,
                t.own_instance,
                |i| self.live_instance_pose(i),
                &self.sim.doors,
            )
        };
        let alive = self
            .sim
            .vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| v.alive);
        let vehicles = if self.vehicles_pull(t.kind) {
            Vec::new()
        } else {
            crate::camera_collide::see_through_vehicles(
                &self.sim.collision,
                alive.map(|(i, v)| core::vehicle::VehicleHandle {
                    index: i as u32,
                    gen: v.gen,
                }),
                cam.position,
                &sights,
                t.own_vehicle,
            )
        };
        crate::camera_collide::SeeThrough { props, vehicles }
    }

    /// Is the player's own body left out of the draw (the scope view,
    /// `re-zoom.md` §5)?
    pub fn player_body_hidden(&self) -> bool {
        self.in_eye_view() || self.camera_in_body()
    }

    /// Has the world pulled the chase camera into the soldier
    /// ([`crate::camera_collide::BODY_HIDE_DIST`] from his pull point)? His
    /// body is hidden then (the PS2 ghosts him).
    pub fn camera_in_body(&self) -> bool {
        match self.camera_track() {
            (cam, Some(t)) if t.kind == CamKind::Soldier => {
                cam.position.distance(t.target) < crate::camera_collide::BODY_HIDE_DIST
            }
            _ => false,
        }
    }
}

pub(crate) fn camera_rotation(yaw: f32, pitch: f32, roll: f32) -> Quat {
    core::vehicle::hover::quat_y(yaw)
        * core::vehicle::hover::quat_x(pitch)
        * core::vehicle::hover::quat_z(-roll)
}

#[cfg(test)]
mod fov_tests;
