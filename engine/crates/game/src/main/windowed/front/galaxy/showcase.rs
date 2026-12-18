//! The 3D bonus cards and capital ship drawn in camera space over the
//! galaxy: the Bonus screen (`ifs_freeform_purchase_tech`), the Build Fleet
//! tab and the Card Pick screen (`ifs_freeform_battle_card`). The pointer's
//! card boxes come from the same placements, projected with the same camera.

use std::f32::consts::{FRAC_PI_2, PI};

use core::fmath::FloatExt;
use galactic::GcState;
use glam::{Mat4, Vec3};
use render::{DrawCmd, PointLight, Renderer};

use super::card_ease::CardEase;
use super::GalaxyView;

/// The 3D foreground a GC screen shows over the galaxy scene.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in super::super) enum GalaxyShowcase {
    #[default]
    None,
    /// The Bonus screen: the shop cards on an arc and the three held slots.
    PurchaseCards {
        cards: Vec<String>,
        selected: usize,
        held: [Option<String>; 3],
    },
    /// The Build Fleet tab: the side's capital ship turning.
    PurchaseFleet { fleet_class: String },
    /// Card Pick: the side's held cards in a row.
    BattleCardPick { cards: Vec<String>, selected: usize },
    /// The Units screen: the side's soldiers on a carousel (units.rs).
    PurchaseUnits {
        units: Vec<super::units::ShowcaseUnit>,
        selected: usize,
    },
}

// Bonus arc (purchase_tech main pc 1-12, f29, f30 pc 62): card i at angle
// 0.25 * (i - selected) on a circle of radius 25 (29 for the selected card)
// around (0, -2, -55), drawn only while cos > 0.
pub(super) const ARC_RADIUS: f32 = 25.0;
pub(super) const ARC_RADIUS_SELECTED: f32 = 29.0;
pub(super) const ARC_STEP: f32 = 0.25;
pub(super) const ARC_Y: f32 = -2.0;
pub(super) const ARC_Z: f32 = -55.0;
/// The arc's container: ScreenRelative (0.5, 0.5), model depth 0.01
/// (purchase_tech f30 pc 43-51, main pc 30).
const ARC_ANCHOR: [f32; 2] = [0.5, 0.5];
const ARC_DEPTH: f32 = 0.01;
// Held slots (purchase_tech main pc 14-23, f26, f30 pc 66-94): x, y, z go
// to both the model's translation and its element position.
pub(super) const HELD_X: [f32; 3] = [-8.625, -2.875, 2.875];
pub(super) const HELD_Y: f32 = 4.5;
pub(super) const HELD_Z: f32 = -35.0;
/// The slots' container: ScreenRelative (1, 0), model depth 0.015.
const HELD_ANCHOR: [f32; 2] = [1.0, 0.0];
const HELD_DEPTH: f32 = 0.015;
// Card Pick row (battle_card f0 pc 111-121): x = (i - n / 2) * 6 with the
// script's 1-based i, y 0, z -25. The models sit straight on the screen
// (no container, anchor (0, 0)), depth 0.01 (main pc 67).
pub(super) const PICK_STEP: f32 = 6.0;
pub(super) const PICK_Z: f32 = -25.0;
const PICK_DEPTH: f32 = 0.01;

// The PS2 shell's model pass, checked against the original game
// (SWBFRNT2.ELF): the scene draw FUN_005a3d40 (0x5a3d40) puts each
// top-level element at its ScreenRelative anchor on a 512 x 448 screen,
// mapped through the safe area (0.05 + 0.9 a), at (512 (x - 0.5),
// -384 (y - 0.5), -443.4) with axes diag(1.0221, -0.857, 1). The model
// draw FUN_0059f6c8 (0x59f6c8, via FUN_0059fdb0) flips that y axis and
// multiplies the whole parent translation by the model's depth, then
// places the model at its own translation in those axes. The camera sees
// 30 deg either side across the 512 units.

/// The shell screen's width in its own units.
const SHELL_W: f32 = 512.0;
/// The plane the anchors sit on: 256 / tan 30 deg (FUN_005a3d40).
const SHELL_PLANE: f32 = 443.405_4;
/// Model axes in the shell camera: x by 0x3f443fe6 (DAT_007c56e8) x 4/3,
/// y by 384 / 448 (FUN_005a3d40).
pub(super) const SHELL_AXES: [f32; 2] = [1.022_133, 384.0 / 448.0];
/// The safe area the anchors map through: 0.05 + 0.9 a on both axes
/// (top-level containers set UseSafezone, FUN_001809a0; the safe area is
/// 460.8 x 403.2 from (25.6, 22.4)).
const SAFE_OFFSET: f32 = 0.05;
const SAFE_SCALE: f32 = 0.9;
/// The shell camera's vertical field of view: tan(fov / 2) = 0.75 tan 30
/// deg, a 4:3 frustum 60 deg across (FUN_005a3d40).
pub(super) const SHELL_FOV_Y: f32 = 0.817_275_7;
/// `[ours]` The Build Fleet ship's projection, kept from before the shell
/// pass was traced. replace: the inline build on the galaxy screen.
const FLEET_FOV_Y: f32 = 60.0 * PI / 180.0;
/// `[ours]` How far the bonus cards are pulled toward the eye. The PS2
/// draws its shell models after the galaxy scene, so they cover it: frame
/// 13 shows the Card Pick card over the planet and the cruiser behind it.
/// The port draws them in the scene's own depth pass, where a card 29 units
/// out sat behind a Zoom 2 globe, whose near side is closer. Scaling the
/// cards about the eye keeps every pixel where it was and brings them
/// nearer than any globe (the nearest card point is then under 1 unit out,
/// the near plane 0.1). Their lights move with them (light_place).
/// replace: a shell pass of its own after the scene.
pub(super) const SHELL_PULL: f32 = 0.01;
/// Half the card plate's width and height when the bake lacks
/// gal_shell_empty (its bounds otherwise).
pub(super) const CARD_HALF_FALLBACK: [f32; 2] = [2.902, 3.140_007];

/// BF2 material bit 0x40: the segment adds to the frame (GS ALPHA 0x48).
const BF2_ADDITIVE: u32 = 0x40;

/// The glass plate every card has (gal_shell_test, flags 0x10004).
const CARD_PLATE_FLAG: u32 = 0x10000;

/// `[ours]` How strongly the glass plate draws. At full strength its face
/// reads about 5 times brighter over the backdrop than on the PS2 (frame 06:
/// face about 18 over a backdrop of 6, edge about 140). measure: trace the
/// plate's vertex alpha and the shell pass's blend.
const CARD_PLATE_ALPHA: f32 = 0.35;

/// Draw a card template's 0x40 segments additively. The card models carry
/// flags 0x44 over the plate's 0x10004, and BF2 picks the additive path from
/// bit 0x40 (`FUN_0058ed70`, analysis/re-ctf.md 5). As plain blends they draw
/// with no depth write in mesh order, so far faces cover near ones and the
/// models look inside out. `draws` is the template's range of the upload.
pub(super) fn mark_additive(scene: &game::assets::Scene, class: &str, draws: &mut [DrawCmd]) {
    let Some(mesh) = scene.resolve_model(class).and_then(|m| scene.meshes.get(m)) else {
        return;
    };
    let mut base: Vec<&mut DrawCmd> = draws
        .iter_mut()
        .filter(|d| d.layer != render::DrawLayer::Spec)
        .collect();
    if base.len() != mesh.submeshes.len() {
        return;
    }
    for (d, sub) in base.iter_mut().zip(&mesh.submeshes) {
        if d.layer == render::DrawLayer::Blend && sub.4 & BF2_ADDITIVE != 0 {
            d.additive = true;
        }
        if sub.4 & CARD_PLATE_FLAG != 0 {
            d.color[3] *= CARD_PLATE_ALPHA;
        }
    }
}

/// How much of the scene shows behind the bonus cards. The PS2 draws a
/// black shell_cube behind them (`ifs_freeform_purchase_tech` main.f30 pc
/// 6-42; its other ports lay a 75% black screen there), so the glass cards
/// read against the dark and not the bright galaxy core.
/// `[ours]` 0.03 (linear) leaves the galaxy faint, as on PS2 frame 06.
/// measure: the backdrop against more PS2 card frames.
pub(super) const CARD_BACKDROP: f32 = 0.03;

/// Scale the scene drawn so far by `CARD_BACKDROP` on the Bonus screen, as
/// a black layer over it would.
pub(super) fn dim_for_cards(
    showcase: &GalaxyShowcase,
    draws: &mut [DrawCmd],
    particles: &mut [render::ParticleDraw],
) {
    // Card Pick has none: PS2 frame 13 shows the planet fully lit.
    if !matches!(showcase, GalaxyShowcase::PurchaseCards { .. }) {
        return;
    }
    for d in draws {
        for c in &mut d.color[..3] {
            *c *= CARD_BACKDROP;
        }
    }
    for p in particles {
        for c in &mut p.color[..3] {
            *c = (f32::from(*c) * CARD_BACKDROP) as u8;
        }
    }
}

/// One card placed in the shell camera's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CardPlace {
    pub index: usize,
    /// The model's origin in the shell camera (shell_place).
    pub pos: Vec3,
    /// Turn about the camera's up axis.
    pub yaw: f32,
    /// The PS2's alpha for the card. [ours] Drawn as a darkening.
    /// replace: blended card draws.
    pub shade: f32,
}

/// Where the shell pass puts a model's origin in its camera: `anchor` is
/// its top-level container's ScreenRelative, `elem` the element positions
/// down to the model (screen units, y down), `depth` the model's depth and
/// `t` its own translation.
pub(super) fn shell_place(anchor: [f32; 2], elem: Vec3, depth: f32, t: Vec3) -> Vec3 {
    let [ax, ay] = anchor.map(|a| SAFE_OFFSET + SAFE_SCALE * a);
    let [kx, ky] = SHELL_AXES;
    let parent = Vec3::new(
        SHELL_W * (ax - 0.5) + kx * elem.x,
        -0.75 * SHELL_W * (ay - 0.5) - ky * elem.y,
        -SHELL_PLANE + elem.z,
    );
    depth * parent + Vec3::new(kx * t.x, ky * t.y, t.z)
}

/// The Bonus arc at rest with `selected` out front, nearest first.
#[cfg(test)]
pub(super) fn bonus_arc(n: usize, selected: usize) -> Vec<CardPlace> {
    bonus_arc_eased(&CardEase::settled(n, selected))
}

/// The Bonus arc's visible cards as `ease` has them now, nearest first
/// (purchase_tech f8): card i at angle ARC_STEP i - offset.
pub(super) fn bonus_arc_eased(ease: &CardEase) -> Vec<CardPlace> {
    let mut out: Vec<CardPlace> = (0..ease.len())
        .filter_map(|i| {
            let a = ARC_STEP * i as f32 - ease.offset();
            let c = a.cos();
            if c <= 0.0 {
                // [ours] Not drawn. f8 draws them at alpha 0.125 behind
                // the arc. replace: draw them so.
                return None;
            }
            let r = ease.radius(i);
            let t = Vec3::new(r * a.sin(), ARC_Y, ARC_Z + r * c);
            Some(CardPlace {
                index: i,
                pos: shell_place(ARC_ANCHOR, Vec3::ZERO, ARC_DEPTH, t),
                // purchase_tech f8 pc 43-76: the card turns by a + spin
                // about the up axis, the spin from ifs_purchase_tech_rotate
                // (0 unlocked, -pi locked, 0.5 s when bought). Every GC
                // card is unlocked (accept reads Buy, f6 pc 144), so 0.
                yaw: a,
                // purchase_tech f8 pc 28-36: alpha 0.825 c^2 + 0.125.
                shade: 0.825 * c * c + 0.125,
            })
        })
        .collect();
    out.sort_by(|a, b| b.pos.z.total_cmp(&a.pos.z));
    out
}

/// A held slot's centre. The script gives the slot's x, y, z to the model
/// both as its translation and as its element position.
pub(super) fn held_slot(slot: usize) -> Vec3 {
    let t = Vec3::new(HELD_X[slot.min(2)], HELD_Y, HELD_Z);
    shell_place(HELD_ANCHOR, t, HELD_DEPTH, t)
}

/// The Card Pick row: alpha 1 for the selected card, 0.5 for the others
/// (every held card is usable here). The selected card does not move.
pub(super) fn card_pick_row(n: usize, selected: usize) -> Vec<CardPlace> {
    (0..n)
        .map(|i| {
            let x = (i as f32 + 1.0 - n as f32 * 0.5) * PICK_STEP;
            let t = Vec3::new(x, 0.0, PICK_Z);
            CardPlace {
                index: i,
                pos: shell_place([0.0, 0.0], Vec3::ZERO, PICK_DEPTH, t),
                yaw: 0.0,
                shade: if i == selected { 1.0 } else { 0.5 },
            }
        })
        .collect()
}

/// Camera space as a pass of `shell_fov` sees it under a camera of
/// `fov_y`: x and y scaled so a point projects where `shell_fov` puts it.
pub(super) fn shell_projection(fov_y: f32, shell_fov: f32) -> Mat4 {
    let k = (0.5 * fov_y).tan() / (0.5 * shell_fov).tan();
    Mat4::from_scale(Vec3::new(k, k, 1.0))
}

/// Where the card pass puts camera space in the world: the scene camera's
/// inverse view, the pull toward the eye and the shell pass's projection.
pub(super) fn card_space(camera: &render::Camera) -> Mat4 {
    camera.view().inverse()
        * Mat4::from_scale(Vec3::splat(SHELL_PULL))
        * shell_projection(camera.fov_y, SHELL_FOV_Y)
}

/// A card light at `pos` (camera space, before the pull) with `range`,
/// pulled toward the eye as the cards are, so they light the cards as
/// before (the falloff goes by distance over range).
fn light_place(cam_world: Mat4, pos: Vec3, rgb: [u8; 3], range: f32) -> PointLight {
    let at = cam_world.transform_point3(pos * SHELL_PULL);
    game::point_light::omni(at, rgb, range * SHELL_PULL, false)
}

/// The model's own axes in the shell camera (SHELL_AXES).
fn shell_axes() -> Mat4 {
    Mat4::from_scale(Vec3::new(SHELL_AXES[0], SHELL_AXES[1], 1.0))
}

/// A placed card's model matrix in camera space. The gal_shell plates lie
/// on XZ facing -Y with their top along +Z: -90 deg about X then 180 about
/// Z stands them up facing the camera.
pub(super) fn card_model(p: &CardPlace) -> Mat4 {
    let upright = Mat4::from_rotation_z(PI) * Mat4::from_rotation_x(-FRAC_PI_2);
    Mat4::from_translation(p.pos) * shell_axes() * Mat4::from_rotation_y(p.yaw) * upright
}

/// The window box (pixels) a camera-space card covers, or None behind the eye.
pub(super) fn card_rect(
    fov_y: f32,
    viewport: [f32; 2],
    p: &CardPlace,
    half: [f32; 2],
) -> Option<[f32; 4]> {
    let focal = 0.5 * viewport[1] / (0.5 * fov_y).tan();
    let turn = shell_axes() * Mat4::from_rotation_y(p.yaw);
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let q = p.pos + turn.transform_vector3(Vec3::new(sx * half[0], sy * half[1], 0.0));
        if q.z > -0.01 {
            return None;
        }
        let x = 0.5 * viewport[0] + focal * q.x / -q.z;
        let y = 0.5 * viewport[1] - focal * q.y / -q.z;
        r = [r[0].fmin(x), r[1].fmin(y), r[2].fmax(x), r[3].fmax(y)];
    }
    Some(r)
}

impl GalaxyView {
    /// The showcase `gc` shows, from the campaign's card and fleet models.
    pub(in super::super) fn showcase_for_ui(
        gc: &ui::shell_ps2::galactic::GcUiState,
        state: &GcState,
    ) -> GalaxyShowcase {
        use ui::shell_ps2::galactic::{GcPurchaseTab, GcScreen};
        let card_mesh = |id: &str| -> String {
            state
                .galaxy
                .economy
                .cards
                .get(id)
                .map(|c| c.mesh.to_ascii_lowercase())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| format!("gal_shell_{id}"))
        };
        match gc.screen {
            GcScreen::Purchase if gc.purchase_tab == GcPurchaseTab::Cards => {
                let cards = gc.shop_cards.iter().map(|c| card_mesh(&c.id)).collect();
                let held = std::array::from_fn(|i| gc.held_cards[i].as_deref().map(card_mesh));
                GalaxyShowcase::PurchaseCards {
                    cards,
                    selected: gc.cursor,
                    held,
                }
            }
            GcScreen::Purchase if gc.purchase_tab == GcPurchaseTab::Fleet => {
                let side = usize::from(gc.active_side);
                let fleet_class = state
                    .galaxy
                    .era
                    .sides
                    .get(side)
                    .and_then(|code| state.galaxy.era.side_defs.get(code))
                    .map(|d| d.fleet_class.to_ascii_lowercase())
                    .unwrap_or_else(|| "gal_prp_moncalamaricruiser".to_owned());
                GalaxyShowcase::PurchaseFleet { fleet_class }
            }
            GcScreen::Purchase if gc.purchase_tab == GcPurchaseTab::Units => {
                let side = state
                    .galaxy
                    .era
                    .sides
                    .get(usize::from(gc.active_side))
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let units = gc
                    .shop_units
                    .iter()
                    .map(|u| super::units::ShowcaseUnit {
                        model: super::units::shell_model(&side, &u.id),
                        owned: u.owned,
                    })
                    .collect();
                GalaxyShowcase::PurchaseUnits {
                    units,
                    selected: gc.cursor,
                }
            }
            GcScreen::CardPick => {
                let cards = gc
                    .card_pick_choices
                    .iter()
                    .map(|c| card_mesh(&c.id))
                    .collect();
                GalaxyShowcase::BattleCardPick {
                    cards,
                    selected: gc.cursor,
                }
            }
            _ => GalaxyShowcase::None,
        }
    }

    /// Show `showcase`, loading any soldier it stands into `r`. The Bonus
    /// arc rests when the screen opens or its cards change, and eases to a
    /// new selection.
    pub(in super::super) fn set_showcase(&mut self, showcase: GalaxyShowcase, r: &mut Renderer) {
        if let GalaxyShowcase::PurchaseCards {
            cards, selected, ..
        } = &showcase
        {
            let open = matches!(self.showcase, GalaxyShowcase::PurchaseCards { .. });
            self.card_ease.show(open, cards.len(), *selected);
        }
        self.showcase = showcase;
        self.load_unit_models(r);
    }

    /// One frame of the Bonus arc's motion.
    pub(super) fn advance_showcase(&mut self, dt: f32) {
        if matches!(self.showcase, GalaxyShowcase::PurchaseCards { .. }) {
            self.card_ease.update(dt);
        }
    }

    /// Put the Bonus arc at rest on its selection.
    #[cfg(test)]
    pub(in super::super) fn settle_showcase(&mut self) {
        if let GalaxyShowcase::PurchaseCards {
            cards, selected, ..
        } = &self.showcase
        {
            self.card_ease = CardEase::settled(cards.len(), *selected);
        }
    }

    /// The pointer's boxes for the cards `gc` shows, nearest first, in the
    /// window's pixels.
    pub(super) fn showcase_cards(
        &self,
        gc: &ui::shell_ps2::galactic::GcUiState,
        state: &GcState,
        viewport: [f32; 2],
    ) -> Vec<ui::shell_ps2::galactic::GcProjectedCard> {
        let places = match Self::showcase_for_ui(gc, state) {
            GalaxyShowcase::PurchaseCards { cards, .. } if self.card_ease.len() == cards.len() => {
                bonus_arc_eased(&self.card_ease)
            }
            GalaxyShowcase::PurchaseCards {
                cards, selected, ..
            } => bonus_arc_eased(&CardEase::settled(cards.len(), selected)),
            GalaxyShowcase::BattleCardPick { cards, selected } => {
                card_pick_row(cards.len(), selected)
            }
            GalaxyShowcase::PurchaseUnits { .. } => return self.unit_boxes(viewport),
            _ => Vec::new(),
        };
        places
            .iter()
            .filter_map(|p| {
                let rect = card_rect(SHELL_FOV_Y, viewport, p, self.card_half)?;
                Some(ui::shell_ps2::galactic::GcProjectedCard {
                    index: p.index,
                    rect,
                })
            })
            .collect()
    }

    fn card_template(&self, key: &str) -> Option<&Vec<(usize, Mat4)>> {
        self.card_templates
            .get(key)
            .or_else(|| self.card_templates.get("gal_shell_empty"))
    }

    /// Push the showcase's draws; returns its lights (none when empty).
    pub(super) fn push_showcase(
        &self,
        draws: &mut Vec<DrawCmd>,
        skinned: &mut Vec<render::SkinnedDrawCmd>,
    ) -> Vec<PointLight> {
        if let GalaxyShowcase::PurchaseUnits { .. } = self.showcase {
            self.push_units(draws, skinned);
            return Vec::new();
        }
        if self.showcase == GalaxyShowcase::None {
            return Vec::new();
        }
        let cam_world = self.camera.view().inverse();
        let shell = card_space(&self.camera);
        let card = |draws: &mut Vec<DrawCmd>, key: &str, p: &CardPlace| {
            if let Some(tpl) = self.card_template(key) {
                let s = p.shade;
                self.push_xform_draws(tpl, shell * card_model(p), Some([s, s, s, 1.0]), draws);
            }
        };
        match &self.showcase {
            GalaxyShowcase::PurchaseCards { cards, held, .. } => {
                for p in bonus_arc_eased(&self.card_ease) {
                    if let Some(key) = cards.get(p.index) {
                        card(draws, key, &p);
                    }
                }
                for (slot, mesh) in held.iter().enumerate() {
                    let p = CardPlace {
                        index: slot,
                        pos: held_slot(slot),
                        yaw: 0.0,
                        shade: 1.0,
                    };
                    card(draws, mesh.as_deref().unwrap_or("gal_shell_empty"), &p);
                }
            }
            GalaxyShowcase::PurchaseFleet { fleet_class } => {
                if let Some(tpl) = self.fleet_templates.get(fleet_class) {
                    // [ours] Build Fleet has no PS2 screen (the PS2 builds on
                    // the map): the ship 5.2 units across at z -18, turning.
                    // replace: the inline build on the galaxy screen.
                    let raw_r = self.fleet_radii.get(fleet_class).copied().unwrap_or(0.1);
                    let scale = (5.2 / raw_r.fmax(0.01)).clamp(0.1, 150.0);
                    let local = Mat4::from_translation(Vec3::new(0.0, 0.4, -18.0))
                        * Mat4::from_rotation_x(0.28)
                        * Mat4::from_rotation_y(self.clock * 0.55 + 0.6)
                        * Mat4::from_scale(Vec3::splat(scale));
                    let fleet = cam_world * shell_projection(self.camera.fov_y, FLEET_FOV_Y);
                    self.push_xform_draws(tpl, fleet * local, None, draws);
                }
            }
            GalaxyShowcase::BattleCardPick { cards, selected } => {
                for p in card_pick_row(cards.len(), *selected) {
                    card(draws, &cards[p.index], &p);
                }
            }
            GalaxyShowcase::None | GalaxyShowcase::PurchaseUnits { .. } => {}
        }
        // [ours] A key and a fill light on the camera, pulled with the cards
        // (the Build Fleet ship is not pulled, so neither are its lights).
        // The PS2 uses ifs_purchase_lighting (ambient 0.25 grey, a white
        // directional light along (0, -0.7, -0.7)). replace: that lighting.
        if matches!(self.showcase, GalaxyShowcase::PurchaseFleet { .. }) {
            let key_pos = cam_world.transform_point3(Vec3::new(4.0, 6.0, -11.0));
            let fill_pos = cam_world.transform_point3(Vec3::new(-6.0, 2.0, -13.0));
            return vec![
                game::point_light::omni(key_pos, [255, 252, 245], 90.0, false),
                game::point_light::omni(fill_pos, [180, 210, 255], 90.0, false),
            ];
        }
        vec![
            light_place(cam_world, Vec3::new(4.0, 6.0, -11.0), [255, 252, 245], 90.0),
            light_place(
                cam_world,
                Vec3::new(-6.0, 2.0, -13.0),
                [180, 210, 255],
                90.0,
            ),
        ]
    }
}
