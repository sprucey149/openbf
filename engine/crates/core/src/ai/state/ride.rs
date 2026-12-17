//! A rider's state: the pickup and its hash.

use super::{HoverOut, PickupWait, RideState};
use crate::fmath::FloatExt;

impl RideState {
    /// Called only after successful entry into a ground pilot seat.
    pub(crate) fn begin_pickup(
        &mut self,
        vehicle: crate::vehicle::VehicleHandle,
        tick: u64,
        kind: crate::vehicle::VehicleKind,
        ai: crate::vehicle::hover::HoverAi,
    ) {
        // Step 1c precedes ride(): suppress the boarding foot pad immediately.
        if kind == crate::vehicle::VehicleKind::Walker {
            self.sticks = Some([0.0; 2]);
        } else {
            self.hover = Some(HoverOut {
                sticks: [0.0; 3],
                ai,
            });
        }
        self.maintenance = None;
        self.walker_progress = None;
        self.pickup = Some(PickupWait {
            vehicle,
            seated: tick,
            started: None,
            released: None,
            complete: false,
            departed: false,
            post_stop: None,
            post_departure: None,
        });
    }

    pub(super) fn hash_into(&self, eat: &mut impl FnMut(&[u8])) {
        // Tag 2: `CmdState`'s stream starts with 1, so the two stay apart.
        eat(&[2, u8::from(self.use_req)]);
        if self.command_dismounted {
            eat(&[21]);
        }
        if let Some(draw) = self.bail_draw {
            eat(&[11, draw, u8::from(self.bail_seen)]);
        }
        if let Some(w) = self.pickup {
            eat(&[12, u8::from(w.complete)]);
            // Keep the old stream for idle/BF2 tenures. Departure changes the future.
            if w.departed {
                eat(&[15]);
            }
            if let Some(post) = w.post_stop {
                eat(&[19]);
                eat(&post.to_le_bytes());
            }
            if let Some(tick) = w.post_departure {
                eat(&[20]);
                eat(&tick.to_le_bytes());
            }
            eat(&w.vehicle.index.to_le_bytes());
            eat(&w.vehicle.gen.to_le_bytes());
            eat(&w.seated.to_le_bytes());
            if let Some(t) = w.released {
                eat(&[14]);
                eat(&t.to_le_bytes());
            }
            match w.started {
                Some(t) => {
                    eat(&[1]);
                    eat(&t.to_le_bytes());
                }
                None => eat(&[0]),
            }
        }
        if self.ordered_call {
            eat(&[16]);
        }
        if let Some(issuer) = self.player_board {
            issuer.hash_into(eat);
        }
        if let Some(owner) = self.called_board {
            eat(&[17]);
            eat(&owner.index.to_le_bytes());
            eat(&owner.gen.to_le_bytes());
        }
        if self.call_blocked {
            eat(&[18]);
        }
        match self.board {
            Some(v) => {
                eat(&v.index.to_le_bytes());
                eat(&v.gen.to_le_bytes());
            }
            None => eat(&u32::MAX.to_le_bytes()),
        }
        if self.board.is_some() {
            if let Some(c) = self.maintenance {
                eat(&[13]);
                eat(&c.owner.index.to_le_bytes());
                eat(&c.owner.gen.to_le_bytes());
                eat(&c.tick.to_le_bytes());
            }
        }
        eat(&self.since.to_le_bytes());
        eat(&self.block_until.to_le_bytes());
        if self.own_search_until != 0 {
            eat(b"GETOUT");
            eat(&self.own_search_until.to_le_bytes());
        }
        // Only a walker's driver adds to the stream (card WAI).
        if let Some(s) = self.sticks {
            eat(&[6]);
            for x in s {
                eat(&x.hash_bits().to_le_bytes());
            }
        }
        if let Some((anchor, ticks)) = self.walker_progress {
            eat(b"WALKER_PROGRESS");
            eat(&anchor.x.hash_bits().to_le_bytes());
            eat(&anchor.y.hash_bits().to_le_bytes());
            eat(&ticks.to_le_bytes());
        }
        // ...and a hover's (card VDROP); its `ai` is hashed on the vehicle.
        if let Some(h) = self.hover {
            eat(&[7]);
            for x in h.sticks {
                eat(&x.hash_bits().to_le_bytes());
            }
        }
        if let Some(f) = self.flyer {
            eat(&[12, f.takeoff as u8]);
            for x in f.sticks {
                eat(&x.hash_bits().to_le_bytes());
            }
        }
        // Card TURR: only a bot a turret was closed to, or one in its seat.
        if let Some(v) = self.closed {
            eat(&[8]);
            eat(&v.index.to_le_bytes());
            eat(&v.gen.to_le_bytes());
            eat(&self.closed_until.to_le_bytes());
        }
        if let Some(m) = self.man {
            eat(&[9]);
            for t in [m.seated, m.hittable, m.purpose] {
                eat(&t.to_le_bytes());
            }
            if let Some(p) = m.look {
                for v in [p.x, p.y, p.z] {
                    eat(&v.hash_bits().to_le_bytes());
                }
            }
            if let Some(p) = m.aim {
                eat(&[10]);
                for v in [p.x, p.y, p.z] {
                    eat(&v.hash_bits().to_le_bytes());
                }
            }
            if let Some(p) = m.want {
                eat(&[11]);
                for v in [p, m.track, m.track_rate] {
                    for v in v.to_array() {
                        eat(&v.hash_bits().to_le_bytes());
                    }
                }
            }
        }
    }
}
