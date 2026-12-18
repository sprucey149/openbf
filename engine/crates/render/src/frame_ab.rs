//! Per-frame interleaved pricing: what a frame leaves out or does differently,
//! so one run can draw the same world in several states and compare them.
//! Separate runs cannot do this here: another job on the machine moved the
//! Intel GPU's timestamps by a factor of four between runs, while frames drawn
//! a few milliseconds apart see the same machine. `game --bench` drives it
//! (`OPENBF_FRAMEAB`, `main/headless/detailed_bench.rs`); a game never sets this.

use crate::DrawOrder;

/// The sections of a frame that can be left out, named as the GPU timer names
/// them (`frame::run_section`).
const SECTIONS: [&str; 16] = [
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
    // The tone map's grade LUT (`tonemap.rs`); the pass itself stays.
    "grade",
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
    /// The world's samples this frame (`msaa:1`, `msaa:4`), over the tier's
    /// look or the run's own. Applied by the bench like `tier`.
    pub msaa: Option<u32>,
    /// Soft particles this frame (`soft:on`, `soft:off`), over the tier's
    /// look or the run's own. Applied by the bench like `tier`.
    pub soft_particles: Option<bool>,
    /// Point lights per pixel this frame (`px:on`, `px:off`), over the tier's
    /// look or the run's own. Applied by the bench like `tier`.
    pub pixel_lights: Option<bool>,
    /// Sun shadow cascades this frame (`csm:1`, `csm:2`, `csm:3`), over the
    /// tier's look or the run's own. Applied by the bench like `tier`.
    pub shadow_cascades: Option<u8>,
    /// The sun shadow's PCF width this frame (`pcf:1`, `pcf:3`, `pcf:5`).
    pub shadow_pcf: Option<u8>,
    /// The water this frame (`water:classic`, `water:enhanced`), over the
    /// tier's look or the run's own. Applied by the bench like `tier`.
    pub water: Option<crate::Water>,
    /// The HDR world this frame (`hdr:on`, `hdr:off`), over the tier's
    /// look or the run's own. Applied by the bench like `tier`.
    pub hdr: Option<bool>,
    /// The bloom this frame (`bloom:authored`, `bloom:physical[:<n>]`), over the
    /// tier's look or the run's own. Applied by the bench like `tier`.
    pub bloom: Option<crate::BloomStyle>,
    /// The ambient occlusion this frame (`ao:off`, `ao:half`, `ao:full`), over
    /// the tier's look or the run's own. Applied by the bench like `tier`.
    pub ao: Option<crate::Ao>,
}

/// The graphics tiers a `tier:` state can name (issue #198), lower case. The
/// game holds its tier names to this list (`game::graphics_tier` tests).
pub const TIER_NAMES: [&str; 4] = ["low", "medium", "high", "ultra"];

impl FrameAb {
    /// A state by name: `base`, `no:<section>`, `order:<order>`, `discard:on`,
    /// `scale:<fraction>`, `foliage:unfiltered`, `tier:<name>`, `aniso:<n>`, `aa:<off|fxaa>`, `msaa:<1|4>`, `soft:<on|off>`, `px:<on|off>`, `csm:<1-3>`, `pcf:<1|3|5>`,
    /// `water:<classic|enhanced>`, `hdr:<on|off>`, `bloom:<authored|physical|physical:<n>>`, `ao:<off|half|full>`, or several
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
            Some(("msaa", n)) => {
                ab.msaa = Some(match n {
                    "1" => 1,
                    "4" => 4,
                    _ => return Err(format!("no sample count {n:?}")),
                });
            }
            Some(("soft", on)) => {
                ab.soft_particles = Some(match on {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("no soft particle state {on:?}")),
                });
            }
            Some(("px", on)) => {
                ab.pixel_lights = Some(match on {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("no pixel light state {on:?}")),
                });
            }
            Some(("csm", n)) => {
                ab.shadow_cascades = Some(match n {
                    "1" => 1,
                    "2" => 2,
                    "3" => 3,
                    _ => return Err(format!("no cascade count {n:?}")),
                });
            }
            Some(("pcf", n)) => {
                ab.shadow_pcf = Some(match n {
                    "1" => 1,
                    "3" => 3,
                    "5" => 5,
                    _ => return Err(format!("no PCF width {n:?}")),
                });
            }
            Some(("water", w)) => {
                ab.water = Some(match w {
                    "classic" => crate::Water::Classic,
                    "enhanced" => crate::Water::Enhanced,
                    _ => return Err(format!("no water look {w:?}")),
                });
            }
            Some(("hdr", on)) => {
                ab.hdr = Some(match on {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("no HDR state {on:?}")),
                });
            }
            Some(("bloom", b)) => {
                ab.bloom = Some(match b {
                    "authored" => crate::BloomStyle::Authored,
                    "physical" => crate::BloomStyle::Physical(6),
                    // physical:<n> names the level count (Ultra draws 7).
                    _ => match b.strip_prefix("physical:").map(str::parse::<u8>) {
                        Some(Ok(n)) if (2..=8).contains(&n) => crate::BloomStyle::Physical(n),
                        _ => return Err(format!("no bloom {b:?}")),
                    },
                });
            }
            Some(("ao", a)) => {
                ab.ao = Some(match a {
                    "off" => crate::Ao::Off,
                    "half" => crate::Ao::Half,
                    "full" => crate::Ao::Full,
                    _ => return Err(format!("no ambient occlusion {a:?}")),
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
        let ms = FrameAb::parse("tier:high~msaa:1").unwrap();
        assert_eq!((ms.tier, ms.msaa), (Some("high"), Some(1)));
        assert_eq!(FrameAb::parse("msaa:4").unwrap().msaa, Some(4));
        assert_eq!(FrameAb::default().msaa, None);
        let soft = FrameAb::parse("tier:high~soft:off").unwrap();
        assert_eq!(
            (soft.tier, soft.soft_particles),
            (Some("high"), Some(false))
        );
        assert_eq!(
            FrameAb::parse("soft:on").unwrap().soft_particles,
            Some(true)
        );
        assert!(FrameAb::parse("soft:1").is_err());
        let px = FrameAb::parse("tier:high~px:off").unwrap();
        assert_eq!((px.tier, px.pixel_lights), (Some("high"), Some(false)));
        assert!(FrameAb::parse("px:2").is_err());
        let c = FrameAb::parse("tier:high~csm:1~pcf:1").unwrap();
        assert_eq!((c.shadow_cascades, c.shadow_pcf), (Some(1), Some(1)));
        assert!(FrameAb::parse("csm:4").is_err());
        assert!(FrameAb::parse("pcf:2").is_err());
        let h = FrameAb::parse("tier:high~hdr:off~no:grade").unwrap();
        assert_eq!(h.hdr, Some(false));
        assert!(h.skips("grade") && !h.skips("fxaa"));
        assert_eq!(FrameAb::parse("hdr:on").unwrap().hdr, Some(true));
        assert!(FrameAb::parse("hdr:yes").is_err());
        let b = FrameAb::parse("tier:high~bloom:authored").unwrap();
        assert_eq!(b.bloom, Some(crate::BloomStyle::Authored));
        assert!(FrameAb::parse("bloom:off").is_err());
        let p = FrameAb::parse("tier:ultra~bloom:physical:7").unwrap();
        assert_eq!(p.bloom, Some(crate::BloomStyle::Physical(7)));
        assert!(FrameAb::parse("bloom:physical:9").is_err());
        assert!(FrameAb::parse("bloom:physical:x").is_err());
        let w = FrameAb::parse("tier:high~water:classic").unwrap();
        assert_eq!(
            (w.tier, w.water),
            (Some("high"), Some(crate::Water::Classic))
        );
        assert_eq!(
            FrameAb::parse("water:enhanced").unwrap().water,
            Some(crate::Water::Enhanced)
        );
        assert!(FrameAb::parse("water:on").is_err());
        let ao = FrameAb::parse("tier:ultra~ao:half").unwrap();
        assert_eq!((ao.tier, ao.ao), (Some("ultra"), Some(crate::Ao::Half)));
        assert_eq!(FrameAb::parse("ao:off").unwrap().ao, Some(crate::Ao::Off));
        assert!(FrameAb::parse("ao:on").is_err());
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
            "msaa:2",
            "msaa:8",
            "msaa:",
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
