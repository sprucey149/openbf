//! Per-frame interleaved pricing: what a frame leaves out or does differently,
//! so one run can draw the same world in several states and compare them.
//! Separate runs cannot do this here: another job on the machine moved the
//! Intel GPU's timestamps by a factor of four between runs, while frames drawn
//! a few milliseconds apart see the same machine. `game --bench` drives it
//! (`OPENBF_FRAMEAB`, `main/headless/detailed_bench.rs`); a game never sets this.

use crate::DrawOrder;

/// The sections of a frame that can be left out, named as the GPU timer names
/// them (`frame::run_section`).
const SECTIONS: [&str; 15] = [
    "sky",
    "terrain",
    "terrain layers",
    "far sheet",
    "models",
    "specular",
    "soldiers",
    "water",
    "grass",
    "blend",
    "dome",
    "bolts+particles",
    "bloom",
    "filter",
    "fxaa",
];

/// How the next frame differs from the game's own. The default is the game's.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FrameAb {
    skip: u32,
    pub(crate) order: DrawOrder,
    /// Every draw through the pipelines that can discard.
    pub(crate) discard: bool,
    /// The world at this fraction of the window (`world_scale`).
    pub(crate) world_scale: Option<f32>,
    /// Foliage drawn as it was before the distance and frustum filters.
    pub(crate) foliage_unfiltered: bool,
    /// A graphics tier to draw this frame in (`tier:<name>`, one of
    /// [`TIER_NAMES`]). The renderer does not read it: the tier table is the
    /// game's, so the bench resolves the name to a [`crate::Look`] and
    /// applies it around the frame.
    pub tier: Option<&'static str>,
    /// The texture anisotropy to draw this frame at (`aniso:<n>`, 1..=16),
    /// over the tier's look or the run's own. Applied by the bench like
    /// `tier`; the renderer does not read it.
    pub anisotropy: Option<u8>,
    /// The edge smoothing to draw this frame with (`aa:off`, `aa:fxaa`), over
    /// the tier's look or the run's own. Applied by the bench like `tier`.
    pub aa: Option<crate::Aa>,
}

/// The graphics tiers a `tier:` state can name (issue #198), lower case. The
/// game holds its tier names to this list (`game::graphics_tier` tests).
pub const TIER_NAMES: [&str; 4] = ["low", "medium", "high", "ultra"];

impl FrameAb {
    /// A state by name: `base`, `no:<section>`, `order:<order>`, `discard:on`,
    /// `scale:<fraction>`, `foliage:unfiltered`, `tier:<name>`, `aniso:<n>`, `aa:<off|fxaa>`, or several
    /// joined by `~`.
    ///
    /// `tier:<name>` (low, medium, high, ultra; any case) draws the frame in
    /// that graphics tier's look, with the tier's own values for the
    /// Graphics page's overrides: `game --bench` applies the look before the
    /// frame and puts the run's own back after it. Its world cap draws as a
    /// `scale:` unless the state names one or the run sets `--bench-scale`.
    pub fn parse(name: &str) -> Result<Self, String> {
        let mut ab = Self::default();
        for part in name.split('~') {
            ab.apply(part)?;
        }
        Ok(ab)
    }

    fn apply(&mut self, name: &str) -> Result<(), String> {
        let ab = self;
        if name == "base" {
            return Ok(());
        }
        match name.split_once(':') {
            Some(("no", section)) => {
                let bit = SECTIONS
                    .iter()
                    .position(|s| *s == section)
                    .ok_or_else(|| format!("no frame section {section:?}"))?;
                ab.skip |= 1 << bit;
            }
            Some(("order", order)) => {
                ab.order = DrawOrder::parse(order).ok_or_else(|| format!("no order {order:?}"))?;
            }
            Some(("discard", "on")) => ab.discard = true,
            Some(("foliage", "unfiltered")) => ab.foliage_unfiltered = true,
            Some(("tier", tier)) => {
                ab.tier = Some(
                    TIER_NAMES
                        .into_iter()
                        .find(|t| t.eq_ignore_ascii_case(tier))
                        .ok_or_else(|| format!("no graphics tier {tier:?}"))?,
                );
            }
            Some(("aniso", n)) => {
                let a = n
                    .parse::<u8>()
                    .ok()
                    .filter(|a| (1..=16).contains(a))
                    .ok_or_else(|| format!("no anisotropy {n:?}"))?;
                ab.anisotropy = Some(a);
            }
            Some(("aa", aa)) => {
                ab.aa = Some(match aa {
                    "off" => crate::Aa::Off,
                    "fxaa" => crate::Aa::Fxaa,
                    _ => return Err(format!("no edge smoothing {aa:?}")),
                });
            }
            Some(("scale", fraction)) => {
                let f = fraction
                    .parse::<f32>()
                    .map_err(|_| format!("no scale {fraction:?}"))?;
                ab.world_scale = Some(f.clamp(0.25, 1.0));
            }
            _ => return Err(format!("no frame state {name:?}")),
        }
        Ok(())
    }

    /// The same state drawn at `scale` of the window, unless it names its
    /// own `scale:` (the bench's `tier:` states, their world cap).
    pub fn or_scale(mut self, scale: f32) -> Self {
        self.world_scale.get_or_insert(scale.clamp(0.25, 1.0));
        self
    }

    /// Whether this frame leaves out `section`.
    pub(crate) fn skips(&self, section: &str) -> bool {
        self.skip != 0
            && SECTIONS
                .iter()
                .position(|s| *s == section)
                .is_some_and(|bit| self.skip & (1 << bit) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_names_one_change_and_base_changes_nothing() {
        assert_eq!(FrameAb::parse("base"), Ok(FrameAb::default()));
        let no_models = FrameAb::parse("no:models").unwrap();
        assert!(no_models.skips("models") && !no_models.skips("terrain"));
        assert_eq!(no_models.order, DrawOrder::default());
        assert_eq!(FrameAb::parse("order:mesh").unwrap().order, DrawOrder::Mesh);
        assert!(FrameAb::parse("discard:on").unwrap().discard);
        assert_eq!(
            FrameAb::parse("scale:0.75").unwrap().world_scale,
            Some(0.75)
        );
        assert!(!FrameAb::default().skips("sky"));
        let both = FrameAb::parse("order:mesh~no:sky~no:water").unwrap();
        assert_eq!(both.order, DrawOrder::Mesh);
        assert!(both.skips("sky") && both.skips("water") && !both.skips("terrain"));
        assert!(
            FrameAb::parse("foliage:unfiltered")
                .unwrap()
                .foliage_unfiltered
        );
        assert_eq!(FrameAb::parse("tier:low").unwrap().tier, Some("low"));
        assert_eq!(FrameAb::parse("tier:Medium").unwrap().tier, Some("medium"));
        let low_no_filter = FrameAb::parse("tier:low~no:filter").unwrap();
        assert!(low_no_filter.tier == Some("low") && low_no_filter.skips("filter"));
        assert_eq!(FrameAb::default().tier, None);
        assert_eq!(
            FrameAb::parse("tier:low")
                .unwrap()
                .or_scale(0.75)
                .world_scale,
            Some(0.75)
        );
        let aniso = FrameAb::parse("tier:medium~aniso:1").unwrap();
        assert_eq!((aniso.tier, aniso.anisotropy), (Some("medium"), Some(1)));
        assert_eq!(FrameAb::default().anisotropy, None);
        let fxaa = FrameAb::parse("tier:medium~aa:fxaa").unwrap();
        assert_eq!(
            (fxaa.tier, fxaa.aa),
            (Some("medium"), Some(crate::Aa::Fxaa))
        );
        assert_eq!(FrameAb::parse("aa:off").unwrap().aa, Some(crate::Aa::Off));
        assert!(FrameAb::parse("no:fxaa").unwrap().skips("fxaa"));
        let own = FrameAb::parse("scale:0.5~tier:low").unwrap().or_scale(0.75);
        assert_eq!(own.world_scale, Some(0.5));
        for bad in [
            "no:nothing",
            "order:sideways",
            "scale:big",
            "foliage:far",
            "tier:bogus",
            "tier:",
            "aniso:0",
            "aniso:32",
            "aniso:x",
            "aa:msaa",
            "fast",
        ] {
            assert!(FrameAb::parse(bad).is_err(), "{bad}");
        }
    }

    /// Each section in the table has a bit of its own. The frame's labels are
    /// held to this table by `frame::tests`.
    #[test]
    fn every_section_a_frame_can_skip_has_a_bit() {
        for section in SECTIONS {
            let ab = FrameAb::parse(&format!("no:{section}")).unwrap();
            assert!(ab.skips(section), "{section}");
        }
    }
}
