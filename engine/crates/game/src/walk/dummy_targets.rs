//! Test-only enemy dummies for walk and netplay tests.

use super::*;

impl WalkSim {
    /// Drop a line of enemy troopers ahead of the spawn (one pacing
    /// sideways, reversing every 3 s), feet on the terrain.
    pub fn spawn_dummy_targets(&mut self) {
        let base = self.soldier().pos;
        for (dx, dz, vx) in [
            (-4.0, -18.0, 0.0),
            (5.0, -25.0, 0.0),
            (0.0, -35.0, 2.0), // pacer
        ] {
            let controller = if vx != 0.0 {
                Controller::Pacer {
                    vel: Vec3::new(vx, 0.0, 0.0),
                    period: 3 * core::TICK_HZ,
                }
            } else {
                Controller::Idle
            };
            self.sim.spawn(&UnitSpec {
                controller,
                ..UnitSpec::trooper(1, base + Vec3::new(dx, 0.0, dz))
            });
        }
    }
}
