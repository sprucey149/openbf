//! Card RCYC (the maintainer, 2026-10-01): the LAST RESORT for a bot that is on the
//! level and going nowhere — "it should be available in case a bot gets
//! somehow stuck somewhere (which should never happen because we close all
//! those gaps where it could get stuck)". [`watch`] is the whole rule; the
//! tests of what is and is not recycled are in stall/tests.rs.
//!
//! Stock conquest has no exit once the losing side is clamped at alive =
//! tickets (re-round-stalls.md C7): one bot that cannot move and cannot be
//! reached holds the round open for ever. Card BNDS gives up a bot that is
//! OFF the level ([`super::LostState`]); this gives up one that is on it. The
//! rule is ours (PROVISIONAL): the PS2 sets a stuck flag and what its agents
//! do with it is unread.
//!
//! The test is NET progress, not the route's stuck window — a wall slide or
//! a door that pushes a crowd back and forth resets that window every time,
//! and it is not asked of one leg (a stuck bot's leg flips between two
//! hubs). A bot PACING a wall moves metres every second, so in the endgame,
//! where it holds the round open, progress is NEW ground only; mid-round it
//! is [`RECYCLE_ROAM`] from where the count began, which a bot lapping a
//! dead end never gets (card OBSR).
//!
//! Card RLOOP (the maintainer, 2026-10-11: "they just stand there ... for a few
//! minutes?"): two minutes is too long for a bot that does not move at all.
//! One whose walk FAILS [`PIN_FAILS`] progress windows without ever being
//! [`PIN_ROAM`] from where the first failed is given up after about 22 s:
//! [`send_off`] walks it round what stopped it along the floor (card RETW's
//! search) when it can, and recycles it when it cannot.
//! The count is of failed windows, so a crowd pushing through a door and a
//! bot going round an obstacle (whose windows do not fail) are not in it.
//!
//! Card UNSN: a give-up here (`NavTick::stalled`) is first offered to
//! [`super::unseen`], which moves the bot on where no human sees it; only
//! when that finds no safe spot does the recycle happen.

use super::state::{AiState, LostState, NavTick, StallState};
use super::{
    PIN_FAILS, PIN_ROAM, PIN_WALKED, RECYCLE_AFTER, RECYCLE_NET, RECYCLE_ROAM, RETURN_PLANS,
};
use crate::sim::Sim;
use glam::Vec3;

/// One tick of the watch for a bot at `pos`.
///
/// `arrived` — it is where it wants to be (on its post or defence spot, or
/// it has nowhere to go): the watch closes. `walking` — it wants to walk
/// this tick and nothing excuses it (not on a held position, not fighting an
/// enemy it sees, not running from a grenade, not under a squad order): the
/// tick counts. Any other tick the watch waits.
///
/// Progress starts the count again. Mid-round it is [`RECYCLE_ROAM`] from
/// where the count started (`at`). In the `endgame` — a side down to its
/// last reinforcements, where one bot going nowhere holds the round open —
/// it is NEW GROUND only: [`RECYCLE_NET`] outside the box of everything
/// covered since the watch opened, so a bot pacing a wall is caught. A bot
/// that has counted [`RECYCLE_AFTER`] ticks without progress is given up
/// (`NavTick::stalled`; `Sim::step`'s write-back kills it as
/// [`crate::sim::DeathCause::Stalled`] — with its ticket, like a lost bot's,
/// so a 1 v 1 stall ends at once — and it respawns at an owned post).
///
/// Card RLOOP: `failed` — the walk's progress windows that failed this tick
/// (1 for a leg's, 2 for a lost bot's return walk, whose test fails every
/// other window). They are counted while the bot stays within [`PIN_ROAM`]
/// of where the first one happened, through every new plan, and at
/// [`PIN_FAILS`] a bot off the level is given up as lost
/// (`NavTick::recycle`); one on it is handed to [`send_off`] (the return
/// value: true on that tick).
pub(super) fn watch(
    st: &mut AiState,
    pos: Vec3,
    arrived: bool,
    walking: bool,
    endgame: bool,
    failed: u8,
    nt: &mut NavTick,
) -> bool {
    if arrived {
        st.stall = None;
        return false;
    }
    // Card RLOOP: the failures count at ONE place — away from it, on any
    // tick, they start again.
    if let Some(s) = st.stall.as_mut() {
        if s.fails > 0 && (pos - s.pin).length_squared() >= PIN_ROAM * PIN_ROAM {
            s.fails = 0;
        }
    }
    if !walking {
        return false;
    }
    let mut s = st.stall.unwrap_or(StallState {
        at: pos,
        lo: pos,
        hi: pos,
        ticks: 0,
        pin: pos,
        fails: 0,
        walked: None,
    });
    let mut pinned = false;
    if failed > 0 {
        if s.fails == 0 {
            s.pin = pos;
        }
        s.fails = s.fails.saturating_add(failed);
        if s.fails >= PIN_FAILS {
            // A bot off the level is given up as lost, as by its own clock.
            if st.lost.is_some_and(|l| l.confirmed && !l.pinned) {
                nt.recycle = 1;
            } else {
                pinned = true;
            }
        }
    }
    let new_ground = (s.lo - pos).max(pos - s.hi).max_element() >= RECYCLE_NET;
    if new_ground {
        s.lo = s.lo.min(pos);
        s.hi = s.hi.max(pos);
    }
    let moved = (pos - s.at).length_squared() >= RECYCLE_ROAM * RECYCLE_ROAM;
    if new_ground || (moved && !endgame) {
        s.at = pos;
        s.ticks = 0;
    } else {
        s.ticks += 1;
        if s.ticks >= RECYCLE_AFTER {
            nt.stalled = 1;
        }
    }
    st.stall = Some(s);
    pinned
}

/// Card RLOOP: what becomes of a bot on the level that [`watch`] found
/// pinned. Card RETW's floor search (`Sim::floor_walk_to`) looks for a walk
/// from its feet to its leg's waypoint, round what the steering could not
/// get past; with one, the bot walks it as a [`LostState::pinned`] spell
/// and its count starts again. With none — no leg, no walk on its floor
/// (BF2 Utapau's pit, 21 m under hub 60), or pinned again within
/// [`PIN_WALKED`] of where its last walk began (`StallState::walked`), or
/// its walk got nowhere — it is recycled (`NavTick::stalled`). Ours,
/// PROVISIONAL, like the count.
pub(super) fn send_off(sim: &Sim, st: &mut AiState, pos: Vec3, nt: &mut NavTick) {
    let Some(mut s) = st.stall else {
        return;
    };
    let again = st.lost.is_some_and(|l| l.pinned)
        || s.walked
            .is_some_and(|w| (pos - w).length_squared() < PIN_WALKED * PIN_WALKED);
    let walk = st
        .route()
        .filter(|_| !again)
        .and_then(|r| sim.floor_walk_to(pos, r.waypoint));
    match walk {
        Some(path) if path.len > 0 => {
            st.lost = Some(LostState {
                since: sim.tick,
                confirmed: true,
                pinned: true,
                path,
                plans: RETURN_PLANS,
                ..LostState::default()
            });
            s.fails = 0;
            s.walked = Some(pos);
            st.stall = Some(s);
            nt.failed(super::why::Why::Pinned);
        }
        _ => nt.stalled = 1,
    }
}

#[cfg(test)]
mod tests;
