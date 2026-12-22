//! `[ours]` A battle of armies its map was never made for (Galactic Conquest
//! fights any space map in either era): the pads name only the map's own
//! armies' vehicles, so every hangar would stand empty. Each such pad gets the
//! nearest vehicle of the army that holds that side here. The original has no
//! such battle.

use super::{class_key_team, side_row, spec_for, PAD_CLASS};
use crate::classdb::{fnv1a_lowercase, ClassDb};
use manifest::{Manifest, ManifestInstance};
use std::borrow::Cow;

/// One role's vehicles per army, best first: the first one the side's files
/// have is taken (BF1 and BF2 name them differently).
struct Role {
    all: &'static [&'static str],
    imp: &'static [&'static str],
    rep: &'static [&'static str],
    cis: &'static [&'static str],
}

impl Role {
    fn of(&self, faction: &str) -> &'static [&'static str] {
        match faction {
            "all" => self.all,
            "imp" => self.imp,
            "rep" => self.rep,
            "cis" => self.cis,
            _ => &[],
        }
    }
}

/// `[ours]` The pairs are ours: like for like by what each vehicle does.
/// replace: a pairing the original's own data gives, if one is found.
const ROLES: &[Role] = &[
    // Space: fighter, interceptor, bomber, transport.
    Role {
        all: &["all_fly_xwing_sc"],
        imp: &["imp_fly_tiefighter_sc"],
        rep: &["rep_fly_arc170fighter_sc"],
        cis: &["cis_fly_droidfighter_sc"],
    },
    Role {
        all: &["all_fly_awing"],
        imp: &["imp_fly_tieinterceptor"],
        rep: &["rep_fly_anakinstarfighter_sc"],
        cis: &["cis_fly_tridroidfighter"],
    },
    Role {
        all: &["all_fly_ywing_sc"],
        imp: &["imp_fly_tiebomber_sc"],
        rep: &["rep_fly_vwing"],
        cis: &["cis_fly_greviousfighter"],
    },
    Role {
        all: &["all_fly_gunship_sc"],
        imp: &["imp_fly_trooptrans"],
        rep: &["rep_fly_gunship_sc"],
        cis: &["cis_fly_droidgunship"],
    },
    // Ground: tank, speeder bike and mount, light walker, heavy walker.
    Role {
        all: &["all_hover_combatspeeder"],
        imp: &["imp_hover_fightertank"],
        rep: &["rep_hover_fightertank"],
        cis: &["cis_hover_aat", "cis_tread_hailfire", "cis_tread_snailtank"],
    },
    Role {
        all: &["all_hover_combatspeeder"],
        imp: &["imp_hover_speederbike"],
        rep: &["rep_hover_barcspeeder", "rep_hover_speederbike"],
        cis: &["cis_hover_stap"],
    },
    Role {
        all: &["all_walk_tauntaun"],
        imp: &["imp_hover_speederbike"],
        rep: &["rep_hover_barcspeeder", "rep_hover_speederbike"],
        cis: &["cis_hover_stap"],
    },
    Role {
        all: &["all_hover_combatspeeder"],
        imp: &[
            "imp_walk_atst",
            "imp_walk_atst_snow",
            "imp_walk_atst_jungle",
        ],
        rep: &["rep_walk_oneman_atst", "rep_hover_fightertank"],
        cis: &["cis_walk_spider"],
    },
    Role {
        all: &["all_hover_hovernaut", "all_hover_combatspeeder"],
        imp: &["imp_walk_atat"],
        rep: &["rep_walk_atte"],
        cis: &["cis_hover_mtt", "cis_tread_snailtank"],
    },
    // Ground flyers: fighter, bomber, gunship.
    Role {
        all: &["all_fly_snowspeeder", "all_fly_xwing"],
        imp: &["imp_fly_tiefighter", "imp_hover_speederbike"],
        rep: &["rep_fly_jedifighter", "rep_hover_barcspeeder"],
        cis: &[
            "cis_fly_geofighter",
            "cis_fly_droidfighter",
            "cis_hover_stap",
        ],
    },
    Role {
        all: &["all_fly_xwing", "all_fly_snowspeeder"],
        imp: &["imp_fly_tiefighter", "imp_hover_speederbike"],
        rep: &["rep_fly_jedifighter", "rep_hover_barcspeeder"],
        cis: &["cis_fly_droidfighter", "cis_hover_stap"],
    },
    Role {
        all: &["all_fly_ywing", "all_hover_combatspeeder"],
        imp: &["imp_fly_tiebomber", "imp_hover_fightertank"],
        rep: &["rep_fly_gunship", "rep_hover_fightertank"],
        cis: &["cis_fly_maf", "cis_hover_aat"],
    },
];

/// `to`'s vehicle for the place of `class`; `None` when no role lists it or
/// `to`'s files have none. The class's own name tells its side: Endor gives
/// both teams the Empire's speeder bikes.
fn counterpart(db: &ClassDb, class: &str, to: &str) -> Option<&'static str> {
    let from = class.split('_').next().unwrap_or("").to_ascii_lowercase();
    ROLES
        .iter()
        .filter(|r| r.of(&from).iter().any(|c| c.eq_ignore_ascii_case(class)))
        .flat_map(|r| r.of(to))
        .copied()
        .find(|c| spec_for(db, c, 0).is_some())
}

/// `m` with its pads keyed for `factions`, the armies fighting, where it was
/// made for `own`, its mission's (both in port team order). Borrowed as it is
/// for the mission's own pair, and for an army the map's pads already name.
pub fn pads_for<'a>(
    m: &'a Manifest,
    db: &ClassDb,
    factions: &[String; 2],
    own: &[String; 2],
) -> Cow<'a, Manifest> {
    if factions.iter().all(|f| own.contains(f)) {
        return Cow::Borrowed(m);
    }
    let keyed = |i: &ManifestInstance, t: usize| {
        i.props
            .iter()
            .any(|(k, _)| class_key_team(*k, factions) == Some(t as u8))
    };
    let pads = || m.instances.iter().filter(|i| i.class == PAD_CLASS);
    // An army on the other side than its own hangars' needs the swap too.
    let swap = [0, 1].map(|t| {
        factions[t] != own[t] && (factions[t] == own[1 - t] || !pads().any(|i| keyed(i, t)))
    });
    if swap == [false; 2] {
        return Cow::Borrowed(m);
    }
    let mut out = m.clone();
    for inst in out.instances.iter_mut().filter(|i| i.class == PAD_CLASS) {
        for t in (0..2).filter(|t| swap[*t]) {
            if keyed(inst, t) {
                continue;
            }
            let Some((side, _)) = side_row(&factions[t]) else {
                continue;
            };
            // The setter's last key wins, so the last one is the pad's class.
            let class = inst
                .props
                .iter()
                .rev()
                .find(|(k, _)| class_key_team(*k, own) == Some(t as u8))
                .and_then(|(_, v)| counterpart(db, v.trim(), &factions[t]));
            if let Some(class) = class {
                let key = fnv1a_lowercase(&format!("Class{side}"));
                inst.props.push((key, class.to_owned()));
            }
        }
    }
    Cow::Owned(out)
}
