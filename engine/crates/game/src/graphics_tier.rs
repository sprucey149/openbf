//! Graphics tiers (issue #198, `analysis/plan/GRAPHICS_TIERS.md`): one
//! Graphics Quality setting picks Low, Medium, High or Ultra, and the tier
//! table ([`SHIPPED`], RON kept in this file) turns it into a [`render::Look`].
//!
//! - Medium is the default: its look is `render::Look::default()`, the
//!   renderer as it drew before tiers plus 4x anisotropic filtering and FXAA.
//! - Low is the original look, cheaper (the table's comments), without FXAA.
//! - High and Ultra are being built up: so far they are Medium with more
//!   anisotropic filtering (8x, 16x), 4x MSAA under the FXAA, soft
//!   particles, point lights per pixel and far sun shadow cascades (one at
//!   High, two at Ultra) with a wider shadow filter. They draw the world in HDR,
//!   tone mapped (`render::tonemap`), with physical bloom (six levels
//!   at High, seven at Ultra) beside the authored one and screen-space ambient occlusion (half size
//!   at High and Ultra). Their modern effects land one by one; the menu
//!   says so.
//! - The Graphics page's Hard shadows, Scene softness and Distant terrain
//!   rows are overrides on top of the tier: choosing a tier sets them to its
//!   values, and one changed after that shows the tier as Custom.
//! - Below the render scales, the automatic quality governor steps down the
//!   tier's ladder ([`TierLadder`], `quality_governor::TierHook`), never below
//!   Low and never above the player's choice.
//! - Low Power Resolution folded into the tiers: a tier's world cap is the top
//!   of its render scale ladder, and the governor steps on from there.
//!
//! Nothing here reaches the sim: the look moves only what the renderer draws,
//! so LAN peers may run different tiers.

use std::sync::OnceLock;

use render::Look;
use serde::{Deserialize, Serialize};

/// The player's Graphics Quality choice. Saved by name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GraphicsTier {
    Low,
    #[default]
    Medium,
    High,
    Ultra,
}

impl GraphicsTier {
    /// Every tier, lowest first: the menu's order.
    pub const ALL: [GraphicsTier; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
        }
    }

    /// The tier's place in [`GraphicsTier::ALL`] (the menu's index).
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(1)
    }

    /// The tier at `index` in [`GraphicsTier::ALL`], Medium past the end.
    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// A tier by name, any case (`--graphics-tier`, `OPENBF_GRAPHICS_TIER`).
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The tier the table draws for this choice: itself when the table lists
    /// it, else Medium (a table that leaves one out).
    pub fn drawn(self) -> Self {
        if table().entry(self).is_some() {
            self
        } else {
            Self::Medium
        }
    }
}

/// The colour style (D2): the original colours, or the Sci-fi grade. Saved by
/// name; `None` in the profile is the tier's own default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColourStyle {
    Original,
    SciFi,
}

impl ColourStyle {
    /// The style a tier takes when the player chose none: Sci-fi at High and
    /// Ultra (D2), the original colours below. The HDR tone map carries
    /// a grade LUT, but it holds the identity until the Sci-fi grade is made,
    /// so every tier shows the original colours.
    pub fn for_tier(choice: Option<ColourStyle>, tier: GraphicsTier) -> ColourStyle {
        choice.unwrap_or(match tier {
            GraphicsTier::Low | GraphicsTier::Medium => ColourStyle::Original,
            GraphicsTier::High | GraphicsTier::Ultra => ColourStyle::SciFi,
        })
    }
}

/// One step of a tier's governor ladder: a look field set toward a cheaper
/// value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Step {
    SunShadows(bool),
    HalfBloom(bool),
    HalfFilter(bool),
    FoliageDensity(f32),
    DrawDistance(f32),
    ParticleLodBias(f32),
    FarBodies(u16),
    Anisotropy(u8),
    Aa(render::Aa),
    Msaa(u32),
    SoftParticles(bool),
    PixelLights(bool),
    ShadowCascades(u8),
    ShadowPcf(u8),
    Water(render::Water),
    Hdr(bool),
    Bloom(render::BloomStyle),
    Ao(render::Ao),
}

impl Step {
    fn apply(self, look: &mut Look) {
        match self {
            Step::SunShadows(on) => look.sun_shadows = on,
            Step::HalfBloom(on) => look.half_bloom = on,
            Step::HalfFilter(on) => look.half_filter = on,
            Step::FoliageDensity(v) => look.foliage_density = v,
            Step::DrawDistance(v) => look.draw_distance = v,
            Step::ParticleLodBias(v) => look.particle_lod_bias = v,
            Step::FarBodies(n) => look.far_bodies = n,
            Step::Anisotropy(v) => look.anisotropy = v,
            Step::Aa(v) => look.aa = v,
            Step::Msaa(v) => look.msaa = v,
            Step::SoftParticles(on) => look.soft_particles = on,
            Step::PixelLights(on) => look.pixel_lights = on,
            Step::ShadowCascades(n) => look.shadow_cascades = n,
            Step::ShadowPcf(n) => look.shadow_pcf = n,
            Step::Water(w) => look.water = w,
            Step::Hdr(on) => look.hdr = on,
            Step::Bloom(b) => look.bloom = b,
            Step::Ao(a) => look.ao = a,
        }
    }
}

/// A tier's row of the table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierEntry {
    pub tier: GraphicsTier,
    #[serde(default)]
    pub look: Look,
    /// The governor's steps below this tier, applied in order.
    #[serde(default)]
    pub ladder: Vec<Step>,
}

/// The tier table ([`SHIPPED`], RON kept in this file).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierTable {
    pub tiers: Vec<TierEntry>,
    /// Stops added to a map's High and Ultra exposure, by map folder name
    /// (`bf2_kas2`): the hook for the per-map tuning pass. A visual pack's
    /// exposure adds to it (`pack_look.rs`). Empty: every map as solved.
    #[serde(default)]
    pub map_exposure: std::collections::BTreeMap<String, f32>,
}

/// The table compiled into the game.
pub const SHIPPED: &str = r#"
// Graphics tiers (issue #198, analysis/plan/GRAPHICS_TIERS.md): each tier's look and
// the automatic quality governor's steps below it, cheapest last. A look field left
// out keeps Medium's value (render::Look's default). A tier left out draws as
// Medium. OPENBF_GRAPHICS_TIERS=<file> reads another table, for tuning without a build.
(
    tiers: [
        (
            tier: Low,
            // OURS, PROVISIONAL, measure: the Low budget (Mustafar four views at 4K,
            // GPU p50 at least 25 % below Medium; kas2 XL four views, main-thread CPU
            // p50 at least 2 ms below) on the couch PC with OPENBF_FRAMEAB.
            look: (
                sun_shadows: false,
                half_bloom: true,
                half_filter: true,
                draw_distance: 0.75,
                foliage_density: 0.5,
                particle_lod_bias: 1.0,
                // OURS, measure: --bench-views 4 --xl on kas2 at Low, GPU ms
                // with every far body against this many.
                far_bodies: 32,
                world_cap: 0.75,
                // OURS, PROVISIONAL, measure: the Low budget with OPENBF_FRAMEAB
                // (tier:low against tier:low~aniso:1) on the couch PC.
                anisotropy: 4,
                // No FXAA on the weakest hardware (2026-12-15).
                aa: Off,
            ),
            // The floor: the governor never steps below Low.
            ladder: [],
        ),
        (
            tier: Medium,
            look: (),
            // Below the render scales, Medium steps toward Low's look, the most
            // GPU time first. OURS, measure: each step's saving with OPENBF_FRAMEAB.
            // FXAA goes first: about 1 ms at 1080p on an Intel iGPU, and the
            // least seen of the steps.
            ladder: [
                Aa(Off),
                SunShadows(false),
                HalfBloom(true),
                HalfFilter(true),
                FoliageDensity(0.5),
                DrawDistance(0.75),
                ParticleLodBias(1.0),
                FarBodies(32),
            ],
        ),
        (
            tier: High,
            // Medium plus 8x anisotropic filtering, 4x MSAA (FXAA stays on
            // over it), soft particles, point lights per pixel and a far sun
            // shadow cascade (and AO, below), so far.
            // OURS, PROVISIONAL, measure: tier:high against tier:medium,
            // tier:high~msaa:1, tier:high~soft:off and tier:high~px:off with
            // OPENBF_FRAMEAB on the couch PC.
            look: (
                anisotropy: 8,
                msaa: 4,
                soft_particles: true,
                pixel_lights: true,
                // The near map and one far cascade to 120 m, PCF 3x3. OURS,
                // PROVISIONAL, measure: tier:high against tier:high~csm:1 and
                // tier:high~pcf:1 on the couch PC, kas2 XL 1 and 4 views.
                shadow_cascades: 2,
                shadow_pcf: 3,
                // Full-size reflection, Schlick Fresnel, soft shoreline and depth
                // absorption. OURS, PROVISIONAL, measure: tier:high against
                // tier:high~water:classic on the couch PC, bf2_nab2 Xbox bake.
                water: Enhanced,
                // The world in HDR, tone mapped (the Original colours until the
                // Sci-fi grade is made). OURS, PROVISIONAL, measure: tier:high
                // against tier:high~hdr:off on the couch PC.
                hdr: true,
                // Physical bloom beside the authored chain: only what is above white
                // blooms, six levels from half size, scaled by the map's authored
                // weight. OURS, PROVISIONAL, measure: tier:high against
                // tier:high~bloom:authored on the couch PC.
                bloom: Physical(6),
                // Screen-space ambient occlusion at half size on the ambient light of
                // lit models and soldiers (render::ssao). OURS, PROVISIONAL, measure:
                // tier:high against tier:high~ao:off on the couch PC.
                ao: Half,
            ),
            // AO goes first: a pass over the depth every frame wherever lit models
            // and soldiers stand (issue #198 card: cost).
            // Its own extras first, the costliest first (MSAA), then Medium's
            // steps down to Low's look. Point lights per pixel go after HDR: about
            // 1 ms at 1080p on the Intel iGPU in a lamp-lit Utapau hall (1.8 ms
            // when it clocks down), as much as FXAA there. Soft particles go after
            // FXAA: they cost only where sprites cover the screen. Then PCF 3
            // (about 1.3 ms on the iGPU) and then the far cascade (about 0.75
            // ms) go after point lights. Then Enhanced water, before FXAA: 0.4
            // to 1.6 ms on the iGPU at 1 sample on a water map (the full-size
            // reflection is most of it), nothing on a map without water
            // (issue #198 card: cost).
            // HDR and the tone map go straight after MSAA: on the iGPU at 1080p
            // they cost about 2 ms at 1 sample (the tone map 1.6 of it), more than
            // any later step, and 5 to 13 ms at 4x MSAA (the Rgba16Float terrain
            // layers most of it), while with the identity grade they change the
            // look little; about 0.1 to 0.3 ms on the RTX.
            // Physical bloom goes with HDR (it needs it); no step of its own.
            ladder: [
                Ao(Off),
                Msaa(1),
                Hdr(false),
                PixelLights(false),
                ShadowPcf(1),
                ShadowCascades(1),
                Water(Classic),
                Aa(Off),
                SoftParticles(false),
                Anisotropy(4),
                SunShadows(false),
                HalfBloom(true),
                HalfFilter(true),
                FoliageDensity(0.5),
                DrawDistance(0.75),
                ParticleLodBias(1.0),
                FarBodies(32),
            ],
        ),
        (
            tier: Ultra,
            // High plus 16x anisotropic filtering, a third cascade with a
            // wider PCF and a seventh bloom level, so far. OURS, PROVISIONAL, measure: tier:ultra
            // against tier:high with OPENBF_FRAMEAB.
            look: (
                anisotropy: 16,
                msaa: 4,
                soft_particles: true,
                pixel_lights: true,
                // Two far cascades to 250 m, PCF 5x5. OURS, PROVISIONAL,
                // measure: tier:ultra against tier:ultra~csm:2 at 1440p.
                shadow_cascades: 3,
                shadow_pcf: 5,
                water: Enhanced,
                hdr: true,
                bloom: Physical(7),
                // AO at half size, as at High: the maintainer saw no difference between
                // half and full size in matched stills (2026-12-17), and full
                // costs 3 to 5 times as much. OURS, PROVISIONAL, measure: a
                // look at tier:ultra~ao:full in play on a map with lit models.
                ao: Half,
            ),
            ladder: [
                Ao(Off),
                Msaa(1),
                Hdr(false),
                PixelLights(false),
                ShadowCascades(2),
                ShadowPcf(3),
                ShadowPcf(1),
                ShadowCascades(1),
                Water(Classic),
                Aa(Off),
                SoftParticles(false),
                Anisotropy(8),
                Anisotropy(4),
                SunShadows(false),
                HalfBloom(true),
                HalfFilter(true),
                FoliageDensity(0.5),
                DrawDistance(0.75),
                ParticleLodBias(1.0),
                FarBodies(32),
            ],
        ),
    ],
    // Per-map exposure at High and Ultra, in stops, by map folder name, for
    // the tuning pass: for example "bf1_hot1": -0.25. Empty: each map's
    // exposure as solved from its key light (render::tonemap::exposure_for).
    map_exposure: {},
)
"#;

impl TierTable {
    /// Parse a table; it must list Medium (every unlisted tier draws as it).
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let t: TierTable = ron::from_str(text)?;
        for (map, stops) in &t.map_exposure {
            extensions::look::check_map(map)?;
            extensions::look::check_stops(*stops)
                .map_err(|e| anyhow::anyhow!("map_exposure for {map}: {e}"))?;
        }
        anyhow::ensure!(
            t.entry(GraphicsTier::Medium).is_some(),
            "the graphics tier table lists no Medium tier"
        );
        Ok(t)
    }

    pub fn shipped() -> Self {
        Self::parse(SHIPPED).expect("the shipped tier table parses")
    }

    pub fn entry(&self, tier: GraphicsTier) -> Option<&TierEntry> {
        self.tiers.iter().find(|e| e.tier == tier)
    }

    fn drawn_entry(&self, tier: GraphicsTier) -> &TierEntry {
        self.entry(tier)
            .or_else(|| self.entry(GraphicsTier::Medium))
            .expect("a parsed table lists Medium")
    }

    /// The tier's own look, before overrides and steps.
    pub fn base(&self, tier: GraphicsTier) -> Look {
        self.drawn_entry(tier).look
    }

    /// How many governor steps the tier has below it.
    pub fn steps(&self, tier: GraphicsTier) -> usize {
        self.drawn_entry(tier).ladder.len()
    }

    /// The look to draw: the tier's, with the player's overrides, then `down`
    /// steps of its ladder.
    pub fn look(&self, tier: GraphicsTier, overrides: Overrides, down: usize) -> Look {
        let mut look = self.drawn_entry(tier).look;
        overrides.apply(&mut look);
        self.stepped(tier, look, down)
    }

    /// `base` with the first `down` steps of the tier's ladder on it: the
    /// bench steps the look it draws, whatever set it.
    pub fn stepped(&self, tier: GraphicsTier, base: Look, down: usize) -> Look {
        let mut look = base;
        for step in self.drawn_entry(tier).ladder.iter().take(down) {
            step.apply(&mut look);
        }
        look.clamped()
    }
}

/// The table in use: `OPENBF_GRAPHICS_TIERS=<file>` when set and valid, else
/// the shipped one. Read once.
pub fn table() -> &'static TierTable {
    static TABLE: OnceLock<TierTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        if let Ok(path) = std::env::var("OPENBF_GRAPHICS_TIERS") {
            match std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|t| TierTable::parse(&t))
            {
                Ok(t) => return t,
                Err(e) => eprintln!("graphics tiers: {path}: {e:#}; using the shipped table"),
            }
        }
        TierTable::shipped()
    })
}

/// A tier forced for this run (`--graphics-tier`, `OPENBF_GRAPHICS_TIER`):
/// it draws with its own values, whatever the profile says, and is never
/// saved.
pub fn forced() -> Option<GraphicsTier> {
    *FORCED.get_or_init(|| {
        let name = std::env::var("OPENBF_GRAPHICS_TIER").ok()?;
        let tier = GraphicsTier::parse(&name);
        if tier.is_none() {
            eprintln!("OPENBF_GRAPHICS_TIER={name}: not a tier (low, medium, high, ultra)");
        }
        tier
    })
}

static FORCED: OnceLock<Option<GraphicsTier>> = OnceLock::new();

/// `--graphics-tier <name>`: force a tier for this run ([`forced`]). Call
/// before the first frame; it wins over `OPENBF_GRAPHICS_TIER`.
pub fn force(tier: GraphicsTier) {
    if FORCED.set(Some(tier)).is_err() && forced() != Some(tier) {
        eprintln!("graphics tier: already chosen for this run; --graphics-tier ignored");
    }
}

/// The Graphics page's overrides on top of the tier (D7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overrides {
    pub hard_shadows: bool,
    pub scene_softness: bool,
    pub terrain_lod: bool,
}

impl Overrides {
    /// A tier's own values: what choosing it sets the rows to.
    pub fn of(tier: GraphicsTier) -> Self {
        let look = table().base(tier);
        Self {
            hard_shadows: look.sun_shadows,
            scene_softness: look.softness,
            terrain_lod: look.terrain_lod,
        }
    }

    pub fn of_settings(s: &crate::profile::Settings) -> Self {
        Self {
            hard_shadows: s.hard_shadows,
            scene_softness: s.scene_softness,
            terrain_lod: s.terrain_lod,
        }
    }

    fn apply(self, look: &mut Look) {
        look.sun_shadows = self.hard_shadows;
        look.softness = self.scene_softness;
        look.terrain_lod = self.terrain_lod;
    }
}

/// The tier a profile draws: the forced one, else its own.
pub fn active_tier(s: &crate::profile::Settings) -> GraphicsTier {
    forced().unwrap_or(s.graphics_tier)
}

/// The look a profile draws `down` governor steps below its tier. A forced
/// tier ([`forced`]) takes its own values, not the profile's overrides.
pub fn look_for(s: &crate::profile::Settings, down: usize) -> Look {
    let tier = active_tier(s);
    let overrides = match forced() {
        Some(t) => Overrides::of(t),
        None => Overrides::of_settings(s),
    };
    table().look(tier, overrides, down)
}

/// Whether the profile's overrides differ from its tier's values: the
/// Graphics Quality row then reads Custom.
pub fn is_custom(s: &crate::profile::Settings) -> bool {
    Overrides::of_settings(s) != Overrides::of(s.graphics_tier)
}

/// The Graphics Quality row's state for the menu.
pub fn menu_quality(s: &crate::profile::Settings) -> ui::menu::GraphicsQuality {
    ui::menu::GraphicsQuality {
        tier: s.graphics_tier.index() as u8,
        custom: is_custom(s),
    }
}

/// The governor's side of the tiers (`quality_governor::TierHook`): the
/// steps of the drawn tier's ladder, and how many it stands down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TierLadder {
    pub tier: GraphicsTier,
    pub down: usize,
}

impl TierLadder {
    /// Follow the player's tier (a menu change); a ladder that shrank holds
    /// the governor's step at its floor.
    pub fn set_tier(&mut self, tier: GraphicsTier) {
        self.tier = tier;
        self.down = self.down.min(table().steps(tier));
    }
}

impl crate::quality_governor::TierHook for TierLadder {
    fn steps(&self) -> usize {
        table().steps(self.tier)
    }
    fn apply(&mut self, down: usize) {
        self.down = down.min(self.steps());
    }
}

/// The automatic quality governor with the tier ladder under it, driven as
/// the window drives them (`main/windowed/events/render.rs`), for the pipelined
/// bench: the render scales from the tier's world cap down, then the
/// tier's own steps.
#[derive(Debug, Clone)]
pub struct GovernedTier {
    pub governor: crate::quality_governor::Governor,
    pub ladder: TierLadder,
}

impl GovernedTier {
    pub fn new(tier: GraphicsTier) -> Self {
        let mut governor = crate::quality_governor::Governor::default();
        governor.set_top(table().base(tier).world_cap);
        let mut ladder = TierLadder::default();
        ladder.set_tier(tier);
        Self { governor, ladder }
    }

    /// One frame (`Governor::frame`): the quality to draw the next one at.
    /// The ladder stands down `tier_down` steps; the caller draws
    /// [`TierTable::stepped`] with `ladder.down` when it moved.
    pub fn frame(
        &mut self,
        dt_ms: f32,
        busy_ms: Option<f32>,
        wait_ms: Option<f32>,
        budget_ms: f32,
    ) -> crate::quality_governor::Quality {
        use crate::quality_governor::TierHook;
        let q = self
            .governor
            .frame(dt_ms, busy_ms, wait_ms, budget_ms, self.ladder.steps());
        self.ladder.apply(q.tier_down);
        q
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Medium is the renderer's default look, and new profiles start on it.
    #[test]
    fn medium_is_the_default_look() {
        let t = TierTable::shipped();
        assert_eq!(t.base(GraphicsTier::Medium), Look::default());
        let defaults = crate::profile::Settings::default();
        assert_eq!(defaults.graphics_tier, GraphicsTier::Medium);
        assert_eq!(
            t.look(GraphicsTier::Medium, Overrides::of_settings(&defaults), 0),
            Look::default()
        );
        assert!(!is_custom(&defaults));
    }

    /// Low per the plan: shadows off, half the bloom blur, the frame filter
    /// at half size, draw distance 0.75, half the foliage, particle bias +1,
    /// world cap 0.75; nothing below it. Medium keeps the full-size filter.
    #[test]
    fn low_is_the_plans_steps() {
        let t = TierTable::shipped();
        let low = t.base(GraphicsTier::Low);
        assert_eq!(
            low,
            Look {
                sun_shadows: false,
                softness: false,
                terrain_lod: false,
                half_bloom: true,
                half_filter: true,
                draw_distance: 0.75,
                foliage_density: 0.5,
                particle_lod_bias: 1.0,
                far_bodies: 32,
                world_cap: 0.75,
                anisotropy: 4,
                aa: render::Aa::Off,
                msaa: 1,
                soft_particles: false,
                pixel_lights: false,
                shadow_cascades: 1,
                shadow_pcf: 1,
                water: render::Water::Classic,
                hdr: false,
                bloom: render::BloomStyle::Authored,
                ao: render::Ao::Off,
            }
        );
        assert_eq!(t.steps(GraphicsTier::Low), 0);
        assert!(!t.base(GraphicsTier::Medium).half_filter);
    }

    /// Medium's ladder ends at Low's look, but for the world cap, which the
    /// governor's render scales already cover.
    #[test]
    fn medium_ladder_floor_is_low() {
        let t = TierTable::shipped();
        let steps = t.steps(GraphicsTier::Medium);
        assert!(steps > 0);
        let floor = t.look(
            GraphicsTier::Medium,
            Overrides::of(GraphicsTier::Medium),
            steps,
        );
        assert_eq!(
            floor,
            Look {
                world_cap: 1.0,
                ..t.base(GraphicsTier::Low)
            }
        );
        // Past the end changes nothing more.
        assert_eq!(
            t.look(
                GraphicsTier::Medium,
                Overrides::of(GraphicsTier::Medium),
                steps + 3
            ),
            floor
        );
    }

    /// Every tier filters textures anisotropically: Low and Medium 4x, High
    /// 8x, Ultra 16x. High and Ultra draw their own rows, and their
    /// ladders step the anisotropy down first, then end at Low's look.
    #[test]
    fn tiers_draw_their_own_anisotropy() {
        let t = TierTable::shipped();
        let a: Vec<u8> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).anisotropy)
            .collect();
        assert_eq!(a, [4, 4, 8, 16]);
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            assert_eq!(tier.drawn(), tier);
            assert_eq!(
                t.base(tier),
                Look {
                    anisotropy: t.base(tier).anisotropy,
                    msaa: 4,
                    soft_particles: true,
                    pixel_lights: true,
                    shadow_cascades: t.base(tier).shadow_cascades,
                    shadow_pcf: t.base(tier).shadow_pcf,
                    water: render::Water::Enhanced,
                    hdr: true,
                    bloom: t.base(tier).bloom,
                    ao: t.base(tier).ao,
                    ..Look::default()
                },
                "{tier:?} is Medium but for anisotropy, MSAA, soft particles, pixel lights, cascades, HDR, bloom, AO"
            );
            let o = Overrides::of(tier);
            assert_eq!(o, Overrides::of(GraphicsTier::Medium), "{tier:?}");
            let steps = t.steps(tier);
            let floor = t.look(tier, o, steps);
            assert_eq!(
                floor,
                Look {
                    world_cap: 1.0,
                    ..t.base(GraphicsTier::Low)
                },
                "{tier:?}"
            );
        }
        let high = |down| t.look(GraphicsTier::High, Overrides::of(GraphicsTier::High), down);
        assert_eq!(high(0).ao, render::Ao::Half);
        assert_eq!(high(1).ao, render::Ao::Off, "High drops AO first");
        assert_eq!(high(2).msaa, 1, "then MSAA");
        assert!(high(2).hdr);
        assert!(!high(3).hdr, "then HDR");
        assert!(!high(4).pixel_lights, "then point lights per pixel");
        assert_eq!(high(5).shadow_pcf, 1, "then the shadow filter");
        assert_eq!(high(6).shadow_cascades, 1, "then the far cascade");
        assert_eq!(high(6).water, render::Water::Enhanced);
        assert_eq!(high(7).water, render::Water::Classic, "then Enhanced water");
        assert_eq!(high(8).aa, render::Aa::Off, "then FXAA");
        assert!(!high(9).soft_particles, "then soft particles");
        let medium_one = t.look(GraphicsTier::Medium, Overrides::of(GraphicsTier::Medium), 1);
        assert_eq!(
            high(10),
            medium_one,
            "High ten steps down is Medium one down"
        );
        let ultra = |down| {
            t.look(
                GraphicsTier::Ultra,
                Overrides::of(GraphicsTier::Ultra),
                down,
            )
        };
        assert_eq!(ultra(0).ao, render::Ao::Half);
        assert_eq!(ultra(1).ao, render::Ao::Off, "Ultra drops AO first");
        let a: Vec<_> = (1..14)
            .map(|d| {
                let l = ultra(d);
                let shadows = (l.shadow_cascades, l.shadow_pcf);
                (
                    l.msaa,
                    l.water == render::Water::Enhanced,
                    l.aa,
                    l.soft_particles,
                    l.pixel_lights,
                    shadows,
                    l.anisotropy,
                    l.hdr,
                )
            })
            .collect();
        use render::Aa::{Fxaa, Off};
        assert_eq!(
            a,
            [
                (4, true, Fxaa, true, true, (3, 5), 16, true),
                (1, true, Fxaa, true, true, (3, 5), 16, true),
                (1, true, Fxaa, true, true, (3, 5), 16, false),
                (1, true, Fxaa, true, false, (3, 5), 16, false),
                (1, true, Fxaa, true, false, (2, 5), 16, false),
                (1, true, Fxaa, true, false, (2, 3), 16, false),
                (1, true, Fxaa, true, false, (2, 1), 16, false),
                (1, true, Fxaa, true, false, (1, 1), 16, false),
                (1, false, Fxaa, true, false, (1, 1), 16, false),
                (1, false, Off, true, false, (1, 1), 16, false),
                (1, false, Off, false, false, (1, 1), 16, false),
                (1, false, Off, false, false, (1, 1), 8, false),
                (1, false, Off, false, false, (1, 1), 4, false)
            ]
        );
    }

    /// FXAA from Medium up, never on Low (2026-12-15); the governor drops
    /// it first.
    #[test]
    fn fxaa_from_medium_up() {
        let t = TierTable::shipped();
        let aa: Vec<render::Aa> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).aa)
            .collect();
        use render::Aa::{Fxaa, Off};
        assert_eq!(aa, [Off, Fxaa, Fxaa, Fxaa]);
        for tier in [
            GraphicsTier::Medium,
            GraphicsTier::High,
            GraphicsTier::Ultra,
        ] {
            // High and Ultra drop AO, MSAA, HDR, point lights per pixel and their
            // cascade and filter steps before.
            let down = match tier {
                GraphicsTier::Medium => 1,
                GraphicsTier::High => 8,
                _ => 10,
            };
            assert_eq!(
                t.look(tier, Overrides::of(tier), down - 1).aa,
                Fxaa,
                "{tier:?}"
            );
            assert_eq!(t.look(tier, Overrides::of(tier), down).aa, Off, "{tier:?}");
        }
    }

    #[test]
    fn msaa_on_high_and_ultra_only() {
        let t = TierTable::shipped();
        let m: Vec<u32> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).msaa)
            .collect();
        assert_eq!(m, [1, 1, 4, 4], "Low and Medium stay one sample");
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            let one_down = t.look(tier, Overrides::of(tier), 1 + ao_steps(tier));
            assert_eq!(one_down.msaa, 1, "{tier:?}");
            assert_eq!(one_down.aa, render::Aa::Fxaa, "{tier:?} keeps FXAA");
        }
    }

    /// Soft particles on High and Ultra only, dropped after FXAA (which goes
    /// after MSAA, HDR, point lights per pixel, the shadow steps and the water).
    #[test]
    fn soft_particles_on_high_and_ultra_only() {
        let t = TierTable::shipped();
        let s: Vec<bool> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).soft_particles)
            .collect();
        assert_eq!(s, [false, false, true, true]);
        for (tier, at) in [(GraphicsTier::High, 9), (GraphicsTier::Ultra, 11)] {
            let o = Overrides::of(tier);
            assert!(t.look(tier, o, at - 1).soft_particles, "{tier:?}");
            assert!(!t.look(tier, o, at).soft_particles, "{tier:?}");
        }
    }

    /// Enhanced water on High and Ultra only, dropped after the shadow steps
    /// and before FXAA.
    #[test]
    fn enhanced_water_on_high_and_ultra_only() {
        use render::Water::{Classic, Enhanced};
        let t = TierTable::shipped();
        let w: Vec<render::Water> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).water)
            .collect();
        assert_eq!(w, [Classic, Classic, Enhanced, Enhanced]);
        for (tier, at) in [(GraphicsTier::High, 7), (GraphicsTier::Ultra, 9)] {
            let o = Overrides::of(tier);
            let before = t.look(tier, o, at - 1);
            let after = t.look(tier, o, at);
            assert_eq!(
                (before.water, before.shadow_cascades),
                (Enhanced, 1),
                "{tier:?}"
            );
            assert_eq!(
                (after.water, after.aa),
                (Classic, render::Aa::Fxaa),
                "{tier:?}"
            );
        }
    }

    /// Point lights per pixel on High and Ultra only, dropped right after
    /// MSAA and HDR.
    #[test]
    fn pixel_lights_on_high_and_ultra_only() {
        let t = TierTable::shipped();
        let s: Vec<bool> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).pixel_lights)
            .collect();
        assert_eq!(s, [false, false, true, true]);
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            let o = Overrides::of(tier);
            let k = ao_steps(tier);
            assert!(t.look(tier, o, 2 + k).pixel_lights, "{tier:?}");
            assert!(!t.look(tier, o, 3 + k).pixel_lights, "{tier:?}");
        }
    }

    /// Sun shadow cascades: the near map alone below High, 2 at High and 3
    /// at Ultra. The ladders drop Ultra's third cascade, then the PCF width,
    /// then the far cascade: PCF 3 costs more than the far cascade on the iGPU.
    #[test]
    fn cascades_on_high_and_ultra_only() {
        let t = TierTable::shipped();
        let c: Vec<(u8, u8)> = GraphicsTier::ALL
            .iter()
            .map(|&tier| (t.base(tier).shadow_cascades, t.base(tier).shadow_pcf))
            .collect();
        assert_eq!(c, [(1, 1), (1, 1), (2, 3), (3, 5)]);
        let want: [&[(u8, u8)]; 4] = [
            &[(1, 1)],
            &[(1, 1)],
            &[(2, 3), (2, 1), (1, 1)],
            &[(3, 5), (2, 5), (2, 3), (2, 1), (1, 1)],
        ];
        for (tier, want) in GraphicsTier::ALL.into_iter().zip(want) {
            let o = Overrides::of(tier);
            let mut walk: Vec<(u8, u8)> = (0..=t.steps(tier))
                .map(|d| {
                    let l = t.look(tier, o, d);
                    (l.shadow_cascades, l.shadow_pcf)
                })
                .collect();
            walk.dedup();
            assert_eq!(walk, want, "{tier:?}");
        }
    }

    /// HDR on High and Ultra only; their ladders turn it off second, straight
    /// after MSAA: it costs more than any later step.
    #[test]
    fn hdr_on_high_and_ultra_off_after_msaa() {
        let t = TierTable::shipped();
        let h: Vec<bool> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).hdr)
            .collect();
        assert_eq!(h, [false, false, true, true]);
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            let o = Overrides::of(tier);
            let at = t
                .drawn_entry(tier)
                .ladder
                .iter()
                .position(|s| *s == Step::Hdr(false))
                .expect("an HDR step")
                + 1;
            assert_eq!(at, 2 + ao_steps(tier), "{tier:?}: straight after MSAA");
            let on = t.look(tier, o, at - 1);
            assert!(on.hdr, "{tier:?}");
            assert_eq!(on.msaa, 1, "{tier:?}");
            let off = t.look(tier, o, at);
            let bloom = render::BloomStyle::Authored;
            let only = Look {
                hdr: false,
                bloom,
                ..on
            };
            assert_eq!(off, only, "{tier:?}: only HDR and its bloom change");
        }
    }

    /// Physical bloom at High (6 levels) and Ultra (7); it goes with HDR,
    /// the second step down, as the authored bloom.
    #[test]
    fn physical_bloom_on_high_and_ultra_goes_with_hdr() {
        use render::BloomStyle::{Authored, Physical};
        let t = TierTable::shipped();
        let b: Vec<_> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).bloom)
            .collect();
        assert_eq!(b, [Authored, Authored, Physical(6), Physical(7)]);
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            let look = |down| t.look(tier, Overrides::of(tier), down);
            let k = ao_steps(tier);
            assert_eq!(look(1 + k).bloom, t.base(tier).bloom, "{tier:?}");
            assert!(!look(2 + k).hdr);
            assert_eq!(look(2 + k).bloom, Authored, "{tier:?}: with HDR");
        }
        // A table step to the authored bloom (OPENBF_GRAPHICS_TIERS).
        let mut l = t.base(GraphicsTier::High);
        Step::Bloom(Authored).apply(&mut l);
        assert_eq!(l.bloom, Authored);
    }

    /// The steps at the head of a tier's ladder that change only the AO.
    fn ao_steps(tier: GraphicsTier) -> usize {
        TierTable::shipped()
            .drawn_entry(tier)
            .ladder
            .iter()
            .take_while(|s| matches!(s, Step::Ao(_)))
            .count()
    }

    /// AO at Half on High and Ultra, never below; both drop it first, before
    /// MSAA.
    #[test]
    fn ao_on_high_and_ultra_dropped_first() {
        use render::Ao::{Half, Off};
        let t = TierTable::shipped();
        let a: Vec<_> = GraphicsTier::ALL
            .iter()
            .map(|&tier| t.base(tier).ao)
            .collect();
        assert_eq!(a, [Off, Off, Half, Half]);
        assert_eq!(
            (ao_steps(GraphicsTier::High), ao_steps(GraphicsTier::Ultra)),
            (1, 1)
        );
        for tier in [GraphicsTier::High, GraphicsTier::Ultra] {
            let k = ao_steps(tier);
            let o = Overrides::of(tier);
            let off = t.look(tier, o, k);
            assert_eq!(
                off,
                Look {
                    ao: Off,
                    ..t.base(tier)
                },
                "{tier:?}: only AO changes"
            );
        }
    }

    #[test]
    fn names_and_indices_round_trip() {
        for (i, t) in GraphicsTier::ALL.into_iter().enumerate() {
            assert_eq!(t.index(), i);
            assert_eq!(GraphicsTier::from_index(i), t);
            assert_eq!(GraphicsTier::parse(&t.name().to_uppercase()), Some(t));
        }
        assert_eq!(GraphicsTier::parse("normal"), None);
        assert_eq!(
            ron::to_string(&GraphicsTier::Low).unwrap(),
            "Low",
            "saved by name"
        );
    }

    #[test]
    fn colour_style_defaults_by_tier() {
        assert_eq!(
            ColourStyle::for_tier(None, GraphicsTier::Medium),
            ColourStyle::Original
        );
        assert_eq!(
            ColourStyle::for_tier(None, GraphicsTier::Ultra),
            ColourStyle::SciFi
        );
        assert_eq!(
            ColourStyle::for_tier(Some(ColourStyle::Original), GraphicsTier::High),
            ColourStyle::Original
        );
    }

    #[test]
    fn a_table_without_medium_is_refused() {
        assert!(TierTable::parse("(tiers: [(tier: Low)])").is_err());
        assert!(TierTable::parse("(tiers: [(tier: Medium)])").is_ok());
    }

    #[test]
    fn the_ladder_follows_the_tier() {
        use crate::quality_governor::TierHook;
        let mut l = TierLadder::default();
        assert_eq!(l.steps(), table().steps(GraphicsTier::Medium));
        l.apply(99);
        assert_eq!(l.down, l.steps());
        l.set_tier(GraphicsTier::Low);
        assert_eq!((l.steps(), l.down), (0, 0));
    }

    /// The bench's names for the tiers (`render::FrameAb`'s `tier:` states)
    /// are this module's, so every one resolves.
    #[test]
    fn frame_ab_tier_names_are_the_tiers() {
        let names: Vec<String> = GraphicsTier::ALL
            .iter()
            .map(|t| t.name().to_ascii_lowercase())
            .collect();
        assert_eq!(names, render::TIER_NAMES);
        for name in render::TIER_NAMES {
            assert!(GraphicsTier::parse(name).is_some(), "{name}");
        }
    }

    /// Stepping a base look applies the ladder to it, not to the tier's own
    /// look: the bench steps whatever it draws.
    #[test]
    fn stepped_starts_from_the_given_look() {
        let t = TierTable::shipped();
        let base = Look {
            terrain_lod: true,
            ..Look::default()
        };
        assert_eq!(t.stepped(GraphicsTier::Medium, base, 0), base);
        let two = t.stepped(GraphicsTier::Medium, base, 2);
        assert!(two.terrain_lod && two.aa == render::Aa::Off && !two.sun_shadows);
        assert_eq!(t.stepped(GraphicsTier::Low, base, 3), base);
    }

    /// The pipelined bench's governor (`GovernedTier`): a long over-budget
    /// stretch walks the render scales down first, and only then the tier
    /// ladder, to its floor.
    #[test]
    fn the_bench_governor_steps_the_tiers_after_the_scales() {
        use crate::quality_governor::{TierHook, SCALES};
        let mut g = GovernedTier::new(GraphicsTier::Medium);
        let floor = SCALES[SCALES.len() - 1];
        let mut seen = Vec::new();
        for _ in 0..(600.0 / 0.040) as usize {
            let q = g.frame(40.0, None, None, 1000.0 / 60.0);
            assert_eq!(q.tier_down, g.ladder.down);
            if q.tier_down > 0 {
                assert_eq!(q.scale, floor, "a tier step before the last scale");
            }
            if seen.last() != Some(&(q.scale, q.tier_down)) {
                seen.push((q.scale, q.tier_down));
            }
        }
        let steps = g.ladder.steps();
        assert!(steps > 0);
        assert_eq!(seen.last(), Some(&(floor, steps)), "{seen:?}");
        assert_eq!(
            seen.len(),
            SCALES.len() + steps,
            "one step at a time: {seen:?}"
        );
        // The floor's look is Low's but for the world cap.
        let look = table().stepped(GraphicsTier::Medium, Look::default(), g.ladder.down);
        assert!(look.half_filter && !look.sun_shadows);
    }

    /// Low's world cap tops the bench governor's scales, and Low has no
    /// steps below it.
    #[test]
    fn the_bench_governor_starts_at_the_tier_cap() {
        use crate::quality_governor::TierHook;
        let g = GovernedTier::new(GraphicsTier::Low);
        assert_eq!(g.governor.scales()[0], 0.75);
        assert_eq!(g.ladder.steps(), 0);
    }
}
