//! Dev-only (issue #202): `OPENBF_DEV_POST_OPS` kills or rebuilds a
//! destroyable post's building at a set round second, so a headless run, a
//! LAN soak or a splitscreen smoke can see a post fall and come back before
//! bots attack it. `kill:<post>@<s>;rebuild:<post>@<s>`, post names as the
//! layout spells them (`kill:shield@60;rebuild:shield@120`). The ops run
//! inside [`WalkSim::step_tick`], after the sim's step of that tick, through
//! the sim's own kill and repair paths (no killer, no repairer), so every
//! peer of one process applies them on the same tick. Unset: nothing runs.
//! A name that is no destroyable post may name an object a mission's world
//! events watch (packet 3: `kill:woodl@30` on Kashyyyk Docks).
//!
//! The ops change the sim, so only a build with the dev-only cargo feature
//! `dev-post-ops` reads the variable at all; any other build (release, a
//! LAN peer) ignores it, and a flagged build's LAN build id differs
//! ([`crate::netplay::content::build_id`]), so a stray variable cannot split
//! a real LAN game.

use super::WalkSim;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PostOp {
    pub tick: u64,
    pub post: String,
    pub rebuild: bool,
}

/// `kill:<post>@<s>;rebuild:<post>@<s>`; malformed entries are skipped.
pub(crate) fn parse(spec: &str) -> Vec<PostOp> {
    spec.split(';')
        .filter_map(|op| {
            let (kind, rest) = op.trim().split_once(':')?;
            let (post, secs) = rest.rsplit_once('@')?;
            let secs: f32 = secs.trim().parse().ok()?;
            Some(PostOp {
                tick: (secs * core::TICK_HZ as f32) as u64,
                post: post.trim().to_owned(),
                rebuild: match kind.trim() {
                    "kill" => false,
                    "rebuild" => true,
                    _ => return None,
                },
            })
        })
        .collect()
}

/// The cargo feature `dev-post-ops` is on.
pub const ENABLED: bool = cfg!(feature = "dev-post-ops");

fn ops() -> &'static [PostOp] {
    static OPS: std::sync::OnceLock<Vec<PostOp>> = std::sync::OnceLock::new();
    OPS.get_or_init(|| {
        if !ENABLED {
            return Vec::new();
        }
        std::env::var("OPENBF_DEV_POST_OPS")
            .map(|s| parse(&s))
            .unwrap_or_default()
    })
}

impl WalkSim {
    /// Run this tick's dev post ops, if any.
    pub(super) fn dev_post_ops(&mut self) {
        let ops = ops();
        if ops.is_empty() {
            return;
        }
        let tick = self.sim.tick;
        for op in ops.iter().filter(|op| op.tick == tick) {
            let Some(station) = self
                .sim
                .cps
                .iter()
                .find(|c| c.destroyable && c.def.name.eq_ignore_ascii_case(&op.post))
                .and_then(|c| c.station)
                .or_else(|| {
                    self.world_events.as_ref().and_then(|rt| {
                        rt.watched_stations()
                            .find(|(_, name)| name.eq_ignore_ascii_case(&op.post))
                            .map(|(si, _)| si)
                    })
                })
            else {
                eprintln!(
                    "dev post op: no destroyable post or watched object {:?}",
                    op.post
                );
                continue;
            };
            eprintln!(
                "dev post op: {} {} at tick {tick}",
                if op.rebuild { "rebuild" } else { "kill" },
                op.post
            );
            if op.rebuild {
                let max = self.sim.stations[usize::from(station)].health.max;
                self.sim.repair_station_by(station, max, None);
            } else {
                self.sim.kill_station(station, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_spec_parses_kills_and_rebuilds_in_ticks() {
        let ops = super::parse("kill:shield@2;rebuild:cp3@0.5; bad ;nuke:x@1");
        assert_eq!(ops.len(), 2);
        assert_eq!(
            (ops[0].tick, ops[0].post.as_str(), ops[0].rebuild),
            (60, "shield", false)
        );
        assert_eq!(
            (ops[1].tick, ops[1].post.as_str(), ops[1].rebuild),
            (15, "cp3", true)
        );
    }
}
