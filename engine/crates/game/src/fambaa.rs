//! BF1 Naboo Plains' Gungan fambaas (issue #174, cards FAMB-2 and FAMB-3,
//! `analysis/plan/FAMBAA.md`): which pads carry them and who owns them. They
//! stand in every Naboo Plains battle (their dome is `core::sim::fambaa`'s).
//!
//! The original loads them only in the historical battle (`nab1c_h`, whose
//! `NAB1_H.LVL` holds the classes); openbf stands them in every Naboo Plains
//! battle, on the two pads the historical layout uses: the shield fambaa on
//! `perma_spawn10` and the generator on `perma_spawn13`, whose kaadu gives
//! way. They are installed once, as fixed buildings (`core::sim::fambaa`),
//! by `crate::vehicle_pads::install_for_battle`.

use core::sim::FambaaRole;
use std::cell::Cell;

/// One fambaa's pad: the pad instance it stands on, its class and role, and
/// whether the pad's own vehicle rows give way to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FambaaPad {
    pub pad: &'static str,
    pub class: &'static str,
    pub role: FambaaRole,
    pub clears_pad: bool,
}

/// BF1 Naboo Plains (`bf1_nab1`): the two pads that author `ClassHisDef`
/// (the historical battle's row) for the two fambaa classes.
pub const NAB1: [FambaaPad; 2] = [
    FambaaPad {
        pad: "perma_spawn10",
        class: "nab_bldg_fambaa_shield",
        role: FambaaRole::Shield,
        clears_pad: false,
    },
    FambaaPad {
        pad: "perma_spawn13",
        class: "nab_bldg_fambaa_generator",
        role: FambaaRole::Generator,
        clears_pad: true,
    },
];

/// The class file the fambaa classes are baked into (card FAMB-1).
pub const CLASS_FILE: &str = "bf1_nab1_h.ron";

thread_local! {
    static OFF_HERE: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` with no fambaas on this thread (A/B measurements against the map
/// as it was without them).
pub fn without<R>(f: impl FnOnce() -> R) -> R {
    let was = OFF_HERE.with(|c| c.replace(true));
    let out = f();
    OFF_HERE.with(|c| c.set(was));
    out
}

/// The fambaa pads of map `map` (its bake folder's name) of `game`. The rule
/// keys on the map, so every mode of it has them.
pub fn pads(game: &str, map: &str) -> &'static [FambaaPad] {
    if OFF_HERE.with(Cell::get) {
        return &[];
    }
    match (game, map) {
        ("bf1", "bf1_nab1") => &NAB1,
        _ => &[],
    }
}

/// Who owns the fambaas: the side holding `cp1` once the posts' starting
/// owners are set (`cp1`: the post name and its owner, as the sim holds
/// them), else, with no such post (Hunt), the defenders of a mission that
/// names its attackers (`MissionDef::attacking_team`, 1-based: the other
/// port team).
pub fn owner(cp1: Option<Option<u8>>, attacking_team: Option<u8>) -> Option<u8> {
    match cp1 {
        Some(Some(t)) => Some(t),
        _ => attacking_team.map(|a| if a == 1 { 1 } else { 0 }),
    }
}

/// The kill feed's name for a fambaa.
pub fn feed_name(role: FambaaRole) -> &'static str {
    match role {
        FambaaRole::Shield => "the shield fambaa",
        FambaaRole::Generator => "the shield generator",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pads_are_nab1s_alone() {
        assert_eq!(pads("bf1", "bf1_nab1"), &NAB1, "on by default");
        assert!(pads("bf1", "bf1_nab2").is_empty());
        assert!(pads("bf2", "bf2_nab2").is_empty());
        without(|| assert!(pads("bf1", "bf1_nab1").is_empty()));
        assert_eq!(pads("bf1", "bf1_nab1"), &NAB1);
    }

    /// cp1's owner first; Hunt's defenders by the 1-based attacking team.
    #[test]
    fn the_owner_is_cp1s_else_the_defenders() {
        assert_eq!(owner(Some(Some(1)), Some(1)), Some(1));
        assert_eq!(owner(Some(Some(0)), None), Some(0));
        assert_eq!(
            owner(None, Some(1)),
            Some(1),
            "Hunt: cis attack, gun defend"
        );
        assert_eq!(owner(None, Some(2)), Some(0));
        assert_eq!(owner(Some(None), Some(1)), Some(1));
        assert_eq!(owner(None, None), None);
    }
}
