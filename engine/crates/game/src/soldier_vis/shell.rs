//! A side's soldier stood still outside any battle, for a shell screen
//! (Galactic Conquest's Units carousel): his body from the side bake, the
//! weapon in his hand and one frame of his idle clip. Drawn on the
//! interface light path ([`render::LightPath::Iface`]), so his model
//! matrix is relative to the eye.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use glam::Mat4;
use render::{DrawCmd, Renderer, SkinnedDrawCmd, TextureHandle};

use super::{push_with_spec, SoldierAsset, SoldierVisuals, WeaponAsset};

/// One posed shell soldier, uploaded.
pub struct ShellSoldier {
    body: SoldierAsset,
    weapon: Option<WeaponAsset>,
    palette: Arc<[Mat4]>,
}

/// The clip the soldier stands in, tried in order (the first the model has
/// wins): `idle` first, then the rifle idle every human bank holds.
fn pose_clips(idle: &str) -> [&str; 2] {
    [idle, "human_rifle_stand_idle_emote_full"]
}

impl ShellSoldier {
    /// Load `body` (and `weapon`, when given) from `game`'s side bake and
    /// pose him on the first frame of `idle`, else of the rifle idle, else
    /// in his bind pose. `None` when the body is not baked.
    pub fn load(
        r: &mut Renderer,
        assets_dir: &Path,
        game: &str,
        body: &str,
        weapon: Option<&str>,
        idle: &str,
    ) -> Option<Self> {
        let mut cache: HashMap<String, Option<TextureHandle>> = HashMap::new();
        let body = SoldierVisuals::load_body(Some(&mut *r), assets_dir, game, body, &mut cache)?;
        let weapon = weapon
            .map(|w| SoldierVisuals::load_weapon(Some(&mut *r), assets_dir, game, w, &mut cache))
            .filter(|w| !w.parts.is_empty());
        let skel = &body.asset.skeleton;
        let pose = pose_clips(idle)
            .iter()
            .find_map(|name| crate::animator::find_clip(&body.asset.clips, name))
            .map(|i| body.asset.clips[i].sample(skel, 0.0, true))
            .unwrap_or_else(|| crate::skin::Pose::bind(skel));
        let palette: Arc<[Mat4]> = skel.palette_from_pose(&pose).into();
        Some(Self {
            body,
            weapon,
            palette,
        })
    }

    /// His draws at `model` (eye-relative, world axes), his light scaled
    /// by `tint`: the body's skinned parts and the weapon's.
    pub fn draws(&self, model: Mat4, tint: f32) -> (Vec<SkinnedDrawCmd>, Vec<DrawCmd>) {
        let colour = [tint, tint, tint, 1.0];
        let mut body = Vec::new();
        for (mesh, tex, layer, spec) in &self.body.meshes {
            let base = SkinnedDrawCmd {
                mesh: *mesh,
                texture: *tex,
                color: colour,
                model,
                palette: self.palette.clone(),
                layer: *layer,
                light: render::LightPath::Iface,
                lit: None,
            };
            push_with_spec(&mut body, base, *spec);
        }
        for d in &mut body {
            d.light = render::LightPath::Iface;
        }
        let mut gun = Vec::new();
        if let (Some(hp), Some(w)) = (self.body.hp_weapons, &self.weapon) {
            let skel = &self.body.asset.skeleton;
            w.part_draws(model * self.palette[hp] * skel.global_bind[hp], &mut gun);
        }
        for d in &mut gun {
            d.light = render::LightPath::Iface;
            d.color[..3].iter_mut().for_each(|c| *c *= tint);
        }
        (body, gun)
    }
}
