//! The Units screen's soldier carousel (`ifs_freeform_purchase_unit`): the
//! side's classes standing on a ring in camera space, the selected one in
//! front. Every soldier plays his anim set ([`game::soldier_vis::shell_anim`]);
//! unowned ones are dark (colour 75 of 255).

use std::collections::{HashMap, HashSet};

use core::fmath::FloatExt;
use galactic::GcState;
use game::soldier_vis::shell::ShellSoldier;
use game::soldier_vis::shell_anim::{Layers, ShellAnim, ShellAnimSet};
use glam::{Mat3, Mat4, Vec3};
use render::{DrawCmd, Renderer, SkinnedDrawCmd};

use super::card_ease::Interp;
use super::{GalaxyShowcase, GalaxyView};

// Carousel (purchase_unit main pc 0-7 and the closure upvalues, f20-f24):
// unit i at angle 0.5 i less the turn; radius 2, the selected one's eased
// to 3 over 0.5 s; x = r sin, y = -0.8, z = -5.6 + r cos; the turn eases
// over 0.3 s to 0.5 times the selected index.
pub(super) const UNIT_STEP: f32 = 0.5;
pub(super) const UNIT_RADIUS: f32 = 2.0;
pub(super) const UNIT_RADIUS_SELECTED: f32 = 3.0;
pub(super) const UNIT_Y: f32 = -0.8;
pub(super) const UNIT_Z: f32 = -5.6;
pub(super) const RADIUS_EASE_S: f32 = 0.5;
pub(super) const TURN_EASE_S: f32 = 0.3;
/// The models' depth (purchase_unit f19-f24).
pub(super) const UNIT_DEPTH: f32 = 0.004;
/// The shell model rule (FUN_005a3d40 / FUN_0059fdb0): a screen root sits
/// 443.405 shell units into the screen, and a model's parent translation
/// is scaled by its depth, so the ring is pushed back 1.77.
pub(super) const SHELL_ROOT_Z: f32 = -443.405;
/// The shell camera's vertical half angle tangent: 0.75 tan 30 deg.
pub(super) const SHELL_TAN_V: f32 = 0.75 * 0.577_350_3;
/// The shell model axes: x 1.0221, y 384 / 448.
pub(super) const UNIT_AXES: [f32; 2] = [1.0221, 384.0 / 448.0];
/// Owned and not-owned model colour (purchase_unit f19, main pc 29-31).
pub(super) const OWNED_COLOUR: u8 = 255;
pub(super) const UNOWNED_COLOUR: u8 = 75;
/// `[ours]` A soldier's pointer box about his feet, metres: half width
/// and height. The PS2 tests the model (ifs_purchase_unit_IsMouseOverModel).
/// trace: that test.
pub(super) const UNIT_BOX: [f32; 2] = [0.45, 1.9];

/// One unit of the carousel: its model (None draws a named box) and
/// whether the side owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct ShowcaseUnit {
    pub model: Option<ShellModel>,
    pub owned: bool,
}

/// A shell soldier's body, the weapon in his hand and his anim set.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in super::super) struct ShellModel {
    pub body: &'static str,
    pub weapon: Option<&'static str>,
    pub anim: ShellAnimSet,
}

const RIFLE_EMOTE: &str = "human_rifle_stand_idle_emote_full";
const RIFLE_LOOK: &str = "human_rifle_stand_idle_lookaround_full";
const BAZOOKA_EMOTE: &str = "human_bazooka_stand_idle_emote";
const SBDROID_EMOTE: &str = "sbdroid_rifle_stand_idle_emote";

/// An upper clip over the rifle idle's legs.
const fn over_rifle(upper: &'static str) -> Layers {
    Layers::Split {
        upper,
        lower: RIFLE_EMOTE,
    }
}

// The script's anim sets (purchase_unit main pc 39-160). The rifle set
// stands for its marksperson, wookiee and magnaguard copies (the same
// clips; their banks only say where the PS2 looks them up), the bazooka
// set for the battle droid's.
pub(super) const RIFLE: ShellAnimSet = ShellAnimSet {
    unselected: over_rifle(RIFLE_EMOTE),
    select_start: Layers::Full(RIFLE_LOOK),
    select_loop: over_rifle(RIFLE_EMOTE),
};
pub(super) const BAZOOKA: ShellAnimSet = ShellAnimSet {
    unselected: over_rifle(BAZOOKA_EMOTE),
    select_start: Layers::Full("human_bazooka_stand_idle_lookaround"),
    select_loop: over_rifle(BAZOOKA_EMOTE),
};
pub(super) const BDROID_RIFLE: ShellAnimSet = ShellAnimSet {
    unselected: Layers::Full(RIFLE_EMOTE),
    select_start: Layers::Full(RIFLE_LOOK),
    select_loop: Layers::Full(RIFLE_EMOTE),
};
pub(super) const SBDROID: ShellAnimSet = ShellAnimSet {
    unselected: over_rifle(SBDROID_EMOTE),
    select_start: Layers::Full("sbdroid_rifle_standalert_idle_emote"),
    select_loop: over_rifle(SBDROID_EMOTE),
};

/// The PS2's shell soldier per side and unit (purchase_unit main,
/// `ifs_purchase_team_table`; each class's body, weapon and anim set).
/// Only BF2's four sides have one; the droideka is a
/// walker the side bake does not hold as a soldier.
pub(super) fn shell_model(side: &str, unit: &str) -> Option<ShellModel> {
    let (body, weapon, anim) = match (side, unit) {
        ("all", "soldier") => ("all_inf_soldier", Some("all_weap_inf_rifle"), RIFLE),
        ("all", "pilot") => ("all_inf_pilot", Some("all_weap_inf_pistol"), RIFLE),
        ("all", "assault") => ("all_inf_vanguard", Some("all_weap_inf_launcher"), BAZOOKA),
        ("all", "sniper") => (
            "all_inf_marksperson",
            Some("all_weap_inf_sniperrifle"),
            RIFLE,
        ),
        ("all", "marine") => ("all_inf_tantive4trooper", Some("all_weap_inf_rifle"), RIFLE),
        ("all", "engineer") => ("all_inf_engineer", Some("all_weap_inf_pistol"), RIFLE),
        ("all", "officer") => ("all_inf_bothanspy", Some("all_weap_inf_seeker"), RIFLE),
        ("all", "special") => ("all_inf_wookie", Some("all_weap_inf_bowcaster"), RIFLE),
        ("imp", "soldier") => ("imp_inf_stormtrooper", Some("imp_weap_inf_rifle"), RIFLE),
        ("imp", "pilot") => ("imp_inf_pilot", Some("imp_weap_inf_pistol"), RIFLE),
        ("imp", "assault") => (
            "imp_inf_shocktrooper",
            Some("imp_weap_inf_launcher"),
            BAZOOKA,
        ),
        ("imp", "sniper") => ("imp_inf_scout", Some("imp_weap_inf_sniperrifle"), RIFLE),
        ("imp", "marine") => ("imp_inf_shocktrooper", Some("imp_weap_inf_rifle"), RIFLE),
        ("imp", "engineer") => ("imp_inf_gunner", Some("imp_weap_inf_rifle"), RIFLE),
        ("imp", "officer") => ("imp_inf_atatcommander", Some("com_weap_inf_torpedo"), RIFLE),
        ("imp", "special") => ("imp_inf_darktrooper", Some("imp_weap_inf_rifle"), RIFLE),
        ("rep", "soldier") => ("rep_inf_ep3trooper", Some("rep_weap_inf_rifle"), RIFLE),
        ("rep", "pilot") => ("rep_inf_ep3spacepilot", Some("rep_weap_inf_pistol"), RIFLE),
        ("rep", "assault") => (
            "rep_inf_ep3heavytrooper",
            Some("rep_weap_inf_launcher"),
            BAZOOKA,
        ),
        ("rep", "sniper") => ("rep_inf_ep3sniper", Some("rep_weap_inf_sniperrifle"), RIFLE),
        ("rep", "marine") => ("rep_inf_ep3trooper", Some("rep_weap_inf_rifle"), RIFLE),
        ("rep", "engineer") => ("rep_inf_ep3armoredpilot", Some("rep_weap_inf_rifle"), RIFLE),
        ("rep", "officer") => (
            "rep_inf_clonecommander",
            Some("rep_weap_inf_chaingun"),
            BAZOOKA,
        ),
        ("rep", "special") => ("rep_inf_ep3jettrooper", Some("com_weap_inf_torpedo"), RIFLE),
        ("cis", "soldier") => ("cis_inf_sbdroid", None, SBDROID),
        ("cis", "pilot") => ("cis_inf_bdroid", Some("cis_weap_inf_pistol"), BDROID_RIFLE),
        ("cis", "assault") => ("cis_inf_bdroid", Some("cis_weap_inf_launcher"), BAZOOKA),
        ("cis", "sniper") => (
            "cis_inf_bdroid",
            Some("cis_weap_inf_sniperrifle"),
            BDROID_RIFLE,
        ),
        ("cis", "marine") => ("cis_inf_bdroid", Some("cis_weap_inf_rifle"), BDROID_RIFLE),
        ("cis", "engineer") => ("cis_inf_bdroid", Some("cis_weap_inf_pistol"), BDROID_RIFLE),
        ("cis", "officer") => ("cis_inf_magnaguard", Some("com_weap_inf_torpedo"), RIFLE),
        _ => return None,
    };
    Some(ShellModel { body, weapon, anim })
}

/// One soldier placed on the ring, in shell space (before the depth push).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct UnitPlace {
    pub index: usize,
    pub pos: Vec3,
    /// Turn about the up axis: he faces out from the ring's centre.
    pub yaw: f32,
}

/// The carousel's turn and radii between frames. Both ease with the shell's
/// purchase interpolator (purchase_unit carousel_interpolator and
/// radius_interpolator, make_purchase_interpolator).
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Carousel {
    selected: Option<usize>,
    turn: Interp,
    radii: Vec<Interp>,
}

fn radius_for(i: usize, selected: usize) -> f32 {
    if i == selected {
        UNIT_RADIUS_SELECTED
    } else {
        UNIT_RADIUS
    }
}

impl Carousel {
    /// Step `dt` toward `selected` of `n`. A new screen (or a new list)
    /// starts settled; a new selection eases from where it is now.
    pub(super) fn step(&mut self, n: usize, selected: usize, dt: f32) {
        match self.selected {
            Some(old) if self.radii.len() == n => {
                if old != selected {
                    let to = UNIT_STEP * selected as f32;
                    self.turn = Interp::new(self.turn.value(), to, TURN_EASE_S);
                    for (i, r) in self.radii.iter_mut().enumerate() {
                        let to = radius_for(i, selected);
                        if to != radius_for(i, old) {
                            *r = Interp::new(r.value(), to, RADIUS_EASE_S);
                        }
                    }
                }
            }
            _ => {
                self.turn = Interp::rest(UNIT_STEP * selected as f32);
                self.radii = (0..n)
                    .map(|i| Interp::rest(radius_for(i, selected)))
                    .collect();
            }
        }
        self.selected = Some(selected);
        self.turn.update(dt);
        self.radii.iter_mut().for_each(|r| r.update(dt));
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Every soldier's place, nearest first.
    pub(super) fn places(&self) -> Vec<UnitPlace> {
        let turn = self.turn.value();
        let mut out: Vec<UnitPlace> = self
            .radii
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let a = UNIT_STEP * i as f32 - turn;
                let r = r.value();
                UnitPlace {
                    index: i,
                    pos: Vec3::new(r * a.sin(), UNIT_Y, UNIT_Z + r * a.cos()),
                    yaw: a,
                }
            })
            .collect();
        out.sort_by(|a, b| b.pos.z.total_cmp(&a.pos.z));
        out
    }
}

/// Shell space to the camera's frame under a camera of `fov_y`: the model
/// axes, then x and y scaled so a point projects where the shell camera
/// would put it. The ring's container sits at the screen's centre [M]
/// (frame 07: the selected soldier centred).
pub(super) fn shell_frame(fov_y: f32) -> Mat4 {
    let k = (0.5 * fov_y).tan() / SHELL_TAN_V;
    Mat4::from_scale(Vec3::new(k * UNIT_AXES[0], k * UNIT_AXES[1], 1.0))
}

/// A placed soldier's model matrix in the camera's frame.
pub(super) fn unit_model(fov_y: f32, p: &UnitPlace) -> Mat4 {
    let at = p.pos + Vec3::new(0.0, 0.0, SHELL_ROOT_Z * UNIT_DEPTH);
    shell_frame(fov_y) * Mat4::from_translation(at) * Mat4::from_rotation_y(p.yaw)
}

/// The window box (pixels) of a soldier's pointer box ([`UNIT_BOX`]).
pub(super) fn unit_rect(fov_y: f32, viewport: [f32; 2], p: &UnitPlace) -> Option<[f32; 4]> {
    let m = unit_model(fov_y, &UnitPlace { yaw: 0.0, ..*p });
    let focal = 0.5 * viewport[1] / (0.5 * fov_y).tan();
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (sx, y) in [
        (-1.0, 0.0),
        (1.0, 0.0),
        (1.0, UNIT_BOX[1]),
        (-1.0, UNIT_BOX[1]),
    ] {
        let q = m.transform_point3(Vec3::new(sx * UNIT_BOX[0], y, 0.0));
        if q.z > -0.01 {
            return None;
        }
        let x = 0.5 * viewport[0] + focal * q.x / -q.z;
        let y = 0.5 * viewport[1] - focal * q.y / -q.z;
        r = [r[0].fmin(x), r[1].fmin(y), r[2].fmax(x), r[3].fmax(y)];
    }
    Some(r)
}

/// The carousel's loaded soldiers and its motion.
#[derive(Default)]
pub(super) struct UnitShowcase {
    models: HashMap<ShellModel, Option<ShellSoldier>>,
    /// The sides whose soldiers are all loaded.
    preloaded: HashSet<String>,
    pub(super) carousel: Carousel,
    pub(super) anims: UnitAnims,
}

/// Every unit's player and which one is selected.
#[derive(Default)]
pub(super) struct UnitAnims {
    pub(super) players: Vec<Option<ShellAnim>>,
    selected: Option<usize>,
}

impl UnitAnims {
    /// Follow `selected` of `sets`: a new screen (or list) enters, every
    /// unit unselected from time 0 and then the selected one selected
    /// (Enter, f4); a new selection unselects the old one and selects it
    /// (SetSelected, f20).
    pub(super) fn follow(&mut self, sets: &[Option<ShellAnimSet>], selected: usize) {
        let same = self.players.len() == sets.len()
            && self
                .players
                .iter()
                .zip(sets)
                .all(|(p, s)| p.as_ref().map(|p| p.set) == *s);
        if !same || self.selected.is_none() {
            self.players = sets.iter().map(|s| s.map(ShellAnim::new)).collect();
            self.selected = None;
        }
        if self.selected == Some(selected) {
            return;
        }
        if let Some(p) = self
            .selected
            .and_then(|i| self.players.get_mut(i)?.as_mut())
        {
            p.unselect();
        }
        if let Some(p) = self.players.get_mut(selected).and_then(Option::as_mut) {
            p.select();
        }
        self.selected = Some(selected);
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl GalaxyView {
    /// Load every soldier `side` (an era side code) can stand, once per
    /// side. A side is about 0.1 s of loading, so the game calls this on
    /// the frame the galaxy opens, not on the first Units press.
    pub(in super::super) fn preload_units(&mut self, side: &str, r: &mut Renderer) {
        let side = side.to_ascii_lowercase();
        if self.units.preloaded.contains(&side) {
            return;
        }
        for unit in ui::shell_ps2::galactic::UNIT_ORDER {
            let Some(m) = shell_model(&side, unit) else {
                continue;
            };
            if !self.units.models.contains_key(&m) {
                let s = ShellSoldier::load(r, &self.assets_dir, "bf2", m.body, m.weapon, &m.anim);
                self.units.models.insert(m, s);
            }
        }
        self.units.preloaded.insert(side);
    }

    /// [`Self::preload_units`] for every side a player commands (the AI
    /// never opens the Units screen).
    pub(in super::super) fn preload_player_units(&mut self, state: &GcState, r: &mut Renderer) {
        for (side, code) in state.sides.iter().zip(&state.galaxy.era.sides) {
            if side.controller != galactic::SideController::Ai {
                self.preload_units(code, r);
            }
        }
    }

    /// Load the soldiers `showcase` stands that are not loaded yet (a
    /// fallback: [`Self::preload_units`] has normally loaded them).
    pub(super) fn load_unit_models(&mut self, r: &mut Renderer) {
        let GalaxyShowcase::PurchaseUnits { units, .. } = &self.showcase else {
            self.units.carousel.reset();
            self.units.anims.reset();
            return;
        };
        for m in units.iter().filter_map(|u| u.model.as_ref()) {
            if !self.units.models.contains_key(m) {
                let s = ShellSoldier::load(r, &self.assets_dir, "bf2", m.body, m.weapon, &m.anim);
                self.units.models.insert(m.clone(), s);
            }
        }
    }

    pub(super) fn step_units(&mut self, dt: f32) {
        if let GalaxyShowcase::PurchaseUnits { units, selected } = &self.showcase {
            self.units.carousel.step(units.len(), *selected, dt);
            let sets: Vec<Option<ShellAnimSet>> = units
                .iter()
                .map(|u| u.model.as_ref().map(|m| m.anim))
                .collect();
            let anims = &mut self.units.anims;
            anims.follow(&sets, *selected);
            // Every unit animates each frame (Update, f6 pc 15-29).
            for (u, p) in units.iter().zip(&mut anims.players) {
                let soldier = u
                    .model
                    .as_ref()
                    .and_then(|m| self.units.models.get(m)?.as_ref());
                if let (Some(s), Some(p)) = (soldier, p.as_mut()) {
                    p.step(s, dt);
                }
            }
        }
    }

    fn unit_soldier(&self, u: &ShowcaseUnit) -> Option<&ShellSoldier> {
        self.units.models.get(u.model.as_ref()?)?.as_ref()
    }

    /// The units with no soldier drawn (their box is the UI's).
    pub(super) fn bare_units(&self) -> Vec<usize> {
        match &self.showcase {
            GalaxyShowcase::PurchaseUnits { units, .. } => units
                .iter()
                .enumerate()
                .filter(|(_, u)| self.unit_soldier(u).is_none())
                .map(|(i, _)| i)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The soldiers' pointer boxes, nearest first.
    pub(super) fn unit_boxes(
        &self,
        viewport: [f32; 2],
    ) -> Vec<ui::shell_ps2::galactic::GcProjectedCard> {
        self.units
            .carousel
            .places()
            .iter()
            .filter_map(|p| {
                let rect = unit_rect(self.camera.fov_y, viewport, p)?;
                Some(ui::shell_ps2::galactic::GcProjectedCard {
                    index: p.index,
                    rect,
                })
            })
            .collect()
    }

    /// The soldiers' draws, on the interface light path (eye-relative).
    /// `[ours]` The PS2 lights them by ifs_purchase_lighting (ambient 0.25,
    /// a white light along (0, -0.7, -0.7)); the port's interface light set
    /// is the spawn screens'. replace: that light set.
    pub(super) fn push_units(&self, draws: &mut Vec<DrawCmd>, skinned: &mut Vec<SkinnedDrawCmd>) {
        let GalaxyShowcase::PurchaseUnits { units, .. } = &self.showcase else {
            return;
        };
        let rot = Mat4::from_mat3(Mat3::from_mat4(self.camera.view().inverse()));
        for p in self.units.carousel.places() {
            let Some(u) = units.get(p.index) else {
                continue;
            };
            let Some(soldier) = self.unit_soldier(u) else {
                continue;
            };
            let colour = if u.owned {
                OWNED_COLOUR
            } else {
                UNOWNED_COLOUR
            };
            let tint = game::spawn_preview::colour_unit(colour);
            let palette = self
                .units
                .anims
                .players
                .get(p.index)
                .and_then(|a| a.as_ref()?.palette());
            let model = rot * unit_model(self.camera.fov_y, &p);
            let (body, gun) = soldier.draws(model, tint, palette);
            skinned.extend(body);
            draws.extend(gun);
        }
    }
}

#[cfg(test)]
#[path = "units_tests.rs"]
mod tests;
