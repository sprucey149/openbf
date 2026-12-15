//! The blast duck (OURS, part of "Enhanced sound"): a close explosion
//! turns the music and the ambience down a few dB for a moment, so the
//! blast reads over the bed and the bed comes back after it, as a mixing
//! engineer would ride them. The originals have no such duck; their one
//! run-time duck is voice-over attenuating the `main` bus
//! (analysis/re-mix-headroom.md 1.4 claim 10), which the port does not
//! build yet (card VODK, blocked). This duck moves only the bed track
//! (music, ambience), never the effects or voice-over, so the two cannot
//! stack on one sound once VODK lands: VODK's duck of `main` would
//! multiply with this one on the bed only.

/// OURS: the bed's dip under a blast at the listener, dB.
/// measure: a listening check of a grenade beside the player on a map
/// with loud ambience (BF2 KAS2, BF1 HOT1), Enhanced sound on and off.
pub const DEPTH_DB: f32 = 4.0;
/// OURS: time to reach the full dip, seconds (short: the blast's attack
/// is ~10 ms, so the bed is down within the blast's body).
/// measure: same listening check.
pub const ATTACK_SECS: f32 = 0.05;
/// OURS: how long the dip holds after the last blast before it releases.
/// measure: same listening check.
pub const HOLD_SECS: f32 = 0.3;
/// OURS: time to come back from the full dip, seconds.
/// measure: same listening check.
pub const RELEASE_SECS: f32 = 1.2;
/// OURS: a blast ducks fully at the listener and not at all from this far
/// plus twice its damage radius, linearly between. measure: same
/// listening check, a rocket landing 10, 20 and 40 m away.
pub const REACH_M: f32 = 20.0;

/// How strongly a blast `dist` metres from the nearest ear, with damage
/// radius `radius`, ducks the bed: 1 at the ear, 0 from the reach out.
pub fn strength(dist: f32, radius: f32) -> f32 {
    let reach = REACH_M + 2.0 * radius.clamp(0.0, 50.0);
    if !dist.is_finite() {
        return 0.0;
    }
    (1.0 - dist.max(0.0) / reach).clamp(0.0, 1.0)
}

/// The duck's envelope, in dB (0 = no dip).
#[derive(Clone, Debug, Default)]
pub struct Ducker {
    level: f32,
    target: f32,
    hold: f32,
}

impl Ducker {
    /// A blast of `strength` 0..1 ([`strength`]): the dip deepens to its
    /// depth if that is deeper than the one held, and holds again.
    pub fn trigger(&mut self, strength: f32) {
        if !strength.is_finite() || strength <= 0.0 {
            return;
        }
        let depth = -DEPTH_DB * strength.min(1.0);
        if depth <= self.target {
            self.target = depth;
            self.hold = HOLD_SECS;
        }
    }

    /// Advance `dt` seconds; returns the dip now, dB (<= 0). The level
    /// moves linearly in dB: down over [`ATTACK_SECS`] per full depth, up
    /// over [`RELEASE_SECS`].
    pub fn step(&mut self, dt: f32) -> f32 {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if self.level > self.target {
            self.level = (self.level - DEPTH_DB / ATTACK_SECS * dt).max(self.target);
        } else if self.hold > 0.0 {
            self.hold -= dt;
        } else {
            self.target = 0.0;
            self.level = (self.level + DEPTH_DB / RELEASE_SECS * dt).min(0.0);
        }
        self.level
    }

    /// The dip now, dB.
    pub fn level(&self) -> f32 {
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn strength_falls_with_distance_and_radius_widens_it() {
        assert_eq!(strength(0.0, 0.0), 1.0);
        assert_eq!(strength(10.0, 0.0), 0.5);
        assert_eq!(strength(20.0, 0.0), 0.0);
        assert_eq!(strength(30.0, 5.0), 0.0);
        assert!((strength(15.0, 5.0) - 0.5).abs() < 1e-6);
        assert_eq!(strength(f32::NAN, 1.0), 0.0);
        assert_eq!(strength(f32::INFINITY, 1.0), 0.0);
    }

    /// The envelope: down to -4 dB within the attack, held, then back to 0
    /// over the release; nothing without a blast.
    #[test]
    fn the_envelope_attacks_holds_and_releases() {
        let mut d = Ducker::default();
        for _ in 0..120 {
            assert_eq!(d.step(DT), 0.0);
        }
        d.trigger(1.0);
        let mut t = 0.0;
        let mut trace = Vec::new();
        while t < 3.0 {
            trace.push((t, d.step(DT)));
            t += DT;
        }
        let at = |s: f32| trace.iter().find(|(t, _)| *t >= s).unwrap().1;
        assert!((at(0.0) - (-DEPTH_DB * DT / ATTACK_SECS)).abs() < 1e-4);
        assert_eq!(at(ATTACK_SECS + DT), -DEPTH_DB);
        assert_eq!(at(ATTACK_SECS + HOLD_SECS - DT), -DEPTH_DB);
        let mid = at(ATTACK_SECS + HOLD_SECS + RELEASE_SECS / 2.0);
        assert!((mid + DEPTH_DB / 2.0).abs() < 0.15, "{mid}");
        assert_eq!(at(ATTACK_SECS + HOLD_SECS + RELEASE_SECS + 3.0 * DT), 0.0);
        assert!(trace.iter().all(|(_, l)| (-DEPTH_DB..=0.0).contains(l)));
        // Down never steps more than the attack rate, up never more than
        // the release rate.
        for w in trace.windows(2) {
            let dl = w[1].1 - w[0].1;
            assert!(dl >= -DEPTH_DB / ATTACK_SECS * DT - 1e-4);
            assert!(dl <= DEPTH_DB / RELEASE_SECS * DT + 1e-4);
        }
    }

    /// A weaker blast during a deep dip does not lift it; a stronger one
    /// deepens it; a far one (strength 0) does nothing.
    #[test]
    fn blasts_combine_by_the_deepest() {
        let mut d = Ducker::default();
        d.trigger(0.5);
        for _ in 0..10 {
            d.step(DT);
        }
        assert_eq!(d.level(), -2.0);
        d.trigger(0.25);
        for _ in 0..5 {
            d.step(DT);
        }
        assert_eq!(d.level(), -2.0);
        d.trigger(1.0);
        for _ in 0..10 {
            d.step(DT);
        }
        assert_eq!(d.level(), -4.0);
        let mut e = Ducker::default();
        e.trigger(0.0);
        e.trigger(f32::NAN);
        assert_eq!(e.step(DT), 0.0);
    }
}
