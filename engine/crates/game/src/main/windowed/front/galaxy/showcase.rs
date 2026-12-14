//! The 3D bonus cards and capital ship drawn in camera space over the
//! galaxy: the Bonus screen (`ifs_freeform_purchase_tech`), the Build Fleet
//! tab and the Card Pick screen (`ifs_freeform_battle_card`). The pointer's
//! card boxes come from the same placements, projected with the same camera.

use std::f32::consts::{FRAC_PI_2, PI};

use core::fmath::FloatExt;
use galactic::GcState;
use glam::{Mat4, Vec3};
use render::{DrawCmd, PointLight};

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
}

// Bonus arc (purchase_tech main pc 1-12, f29, f30 pc 62): card i at angle
// 0.25 * (i - selected) on a circle of radius 25 (29 for the selected card)
// around (0, -2, -55), drawn only while cos > 0.
pub(super) const ARC_RADIUS: f32 = 25.0;
pub(super) const ARC_RADIUS_SELECTED: f32 = 29.0;
pub(super) const ARC_STEP: f32 = 0.25;
pub(super) const ARC_Y: f32 = -2.0;
pub(super) const ARC_Z: f32 = -55.0;
// Held slots (purchase_tech main pc 14-23, f30 pc 73-94).
pub(super) const HELD_X: [f32; 3] = [-8.625, -2.875, 2.875];
pub(super) const HELD_Y: f32 = 4.5;
pub(super) const HELD_Z: f32 = -35.0;
// Card Pick row (battle_card f0 pc 111-121): x = (i - n / 2) * 6 with the
// script's 1-based i, y 0, z -25.
pub(super) const PICK_STEP: f32 = 6.0;
pub(super) const PICK_Z: f32 = -25.0;
/// The vertical field of view the PS2 draws its shell models with, about
/// 60 deg: a focal length of 380-420 shell units (of 448) measured from the
/// held slots' spacing and the arc's cards (PCSX2 frames 06, 09). The scene
/// camera's own fov differs per zoom. measure: trace the shell model pass's
/// projection in the ELF.
pub(super) const SHELL_FOV_Y: f32 = 60.0 * PI / 180.0;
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

/// One card placed in camera space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct CardPlace {
    pub index: usize,
    pub pos: Vec3,
    /// Turn about the camera's up axis.
    pub yaw: f32,
    /// The PS2's alpha for the card. [ours] Drawn as a darkening.
    /// replace: blended card draws.
    pub shade: f32,
}

/// The Bonus arc's visible cards, nearest first. [ours] They jump to
/// their places. replace: the PS2's eases (radius over 0.6 s, the arc's turn).
pub(super) fn bonus_arc(n: usize, selected: usize) -> Vec<CardPlace> {
    let mut out: Vec<CardPlace> = (0..n)
        .filter_map(|i| {
            let a = ARC_STEP * (i as f32 - selected as f32);
            let c = a.cos();
            if c <= 0.0 {
                return None;
            }
            let r = if i == selected {
                ARC_RADIUS_SELECTED
            } else {
                ARC_RADIUS
            };
            Some(CardPlace {
                index: i,
                pos: Vec3::new(r * a.sin(), ARC_Y, ARC_Z + r * c),
                // [ours] Faces out from the arc's centre.
                // trace: the ifs_purchase_tech_rotate quaternion (f8 pc 46-76).
                yaw: a,
                // purchase_tech f8: alpha 0.825 c^2 + 0.125.
                shade: 0.825 * c * c + 0.125,
            })
        })
        .collect();
    out.sort_by(|a, b| b.pos.z.total_cmp(&a.pos.z));
    out
}

/// A held slot's centre.
pub(super) fn held_slot(slot: usize) -> Vec3 {
    Vec3::new(HELD_X[slot.min(2)], HELD_Y, HELD_Z)
}

/// The Card Pick row: alpha 1 for the selected card, 0.5 for the others
/// (every held card is usable here). The selected card does not move.
pub(super) fn card_pick_row(n: usize, selected: usize) -> Vec<CardPlace> {
    (0..n)
        .map(|i| CardPlace {
            index: i,
            pos: Vec3::new((i as f32 + 1.0 - n as f32 * 0.5) * PICK_STEP, 0.0, PICK_Z),
            yaw: 0.0,
            shade: if i == selected { 1.0 } else { 0.5 },
        })
        .collect()
}

/// Camera space as the shell pass sees it under a camera of `fov_y`: x and
/// y scaled so a point projects where SHELL_FOV_Y would put it.
pub(super) fn shell_projection(fov_y: f32) -> Mat4 {
    let k = (0.5 * fov_y).tan() / (0.5 * SHELL_FOV_Y).tan();
    Mat4::from_scale(Vec3::new(k, k, 1.0))
}

/// A placed card's model matrix in camera space. The gal_shell plates lie
/// on XZ facing -Y with their top along +Z: -90 deg about X then 180 about
/// Z stands them up facing the camera.
pub(super) fn card_model(p: &CardPlace) -> Mat4 {
    let upright = Mat4::from_rotation_z(PI) * Mat4::from_rotation_x(-FRAC_PI_2);
    Mat4::from_translation(p.pos) * Mat4::from_rotation_y(p.yaw) * upright
}

/// The window box (pixels) a camera-space card covers, or None behind the eye.
pub(super) fn card_rect(
    fov_y: f32,
    viewport: [f32; 2],
    p: &CardPlace,
    half: [f32; 2],
) -> Option<[f32; 4]> {
    let focal = 0.5 * viewport[1] / (0.5 * fov_y).tan();
    let turn = Mat4::from_rotation_y(p.yaw);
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

    pub(in super::super) fn set_showcase(&mut self, showcase: GalaxyShowcase) {
        self.showcase = showcase;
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
            GalaxyShowcase::PurchaseCards {
                cards, selected, ..
            } => bonus_arc(cards.len(), selected),
            GalaxyShowcase::BattleCardPick { cards, selected } => {
                card_pick_row(cards.len(), selected)
            }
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
    pub(super) fn push_showcase(&self, draws: &mut Vec<DrawCmd>) -> Vec<PointLight> {
        if self.showcase == GalaxyShowcase::None {
            return Vec::new();
        }
        let cam_world = self.camera.view().inverse();
        let shell = cam_world * shell_projection(self.camera.fov_y);
        let card = |draws: &mut Vec<DrawCmd>, key: &str, p: &CardPlace| {
            if let Some(tpl) = self.card_template(key) {
                let s = p.shade;
                self.push_xform_draws(tpl, shell * card_model(p), Some([s, s, s, 1.0]), draws);
            }
        };
        match &self.showcase {
            GalaxyShowcase::PurchaseCards {
                cards,
                selected,
                held,
            } => {
                for p in bonus_arc(cards.len(), *selected) {
                    card(draws, &cards[p.index], &p);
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
                    self.push_xform_draws(tpl, shell * local, None, draws);
                }
            }
            GalaxyShowcase::BattleCardPick { cards, selected } => {
                for p in card_pick_row(cards.len(), *selected) {
                    card(draws, &cards[p.index], &p);
                }
            }
            GalaxyShowcase::None => {}
        }
        // [ours] A key and a fill light on the camera. The PS2 uses
        // ifs_purchase_lighting (ambient 0.25 grey, a white directional
        // light along (0, -0.7, -0.7)). replace: that lighting.
        let key_pos = (cam_world * Vec3::new(4.0, 6.0, -11.0).extend(1.0)).truncate();
        let fill_pos = (cam_world * Vec3::new(-6.0, 2.0, -13.0).extend(1.0)).truncate();
        vec![
            game::point_light::omni(key_pos, [255, 252, 245], 90.0, false),
            game::point_light::omni(fill_pos, [180, 210, 255], 90.0, false),
        ]
    }
}
