//! A side's soldier stood outside any battle, for a shell screen
//! (Galactic Conquest's Units carousel): his body from the side bake, the
//! weapon in his hand and his anim set's clips ([`super::shell_anim`]).
//! Drawn on the interface light path ([`render::LightPath::Iface`]), so
//! his model matrix is relative to the eye.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use glam::Mat4;
use render::{DrawCmd, Renderer, SkinnedDrawCmd, TextureHandle};

use super::shell_anim::{Layers, ShellAnimSet};
use super::{push_with_spec, SoldierAsset, SoldierVisuals, WeaponAsset};
use crate::skin::Pose;

/// The PS2's interface clip rate: a clip lasts frames / 30 s
/// (FUN_0059edb0).
const SHELL_FPS: f32 = 30.0;

/// One shell soldier, uploaded.
pub struct ShellSoldier {
    body: SoldierAsset,
    weapon: Option<WeaponAsset>,
    /// His still pose: the first frame of his unselected clip.
    still: Arc<[Mat4]>,
    /// The set's clips, resolved: (layers, upper clip, lower clip).
    clips: Vec<(Layers, usize, usize)>,
}

impl ShellSoldier {
    /// Load `body` (and `weapon`, when given) from `game`'s side bake with
    /// `set`'s clips. He stands on the first frame of his unselected clip,
    /// else in his bind pose. `None` when the body is not baked.
    pub fn load(
        r: &mut Renderer,
        assets_dir: &Path,
        game: &str,
        body: &str,
        weapon: Option<&str>,
        set: &ShellAnimSet,
    ) -> Option<Self> {
        let mut cache: HashMap<String, Option<TextureHandle>> = HashMap::new();
        let body = SoldierVisuals::load_body(Some(&mut *r), assets_dir, game, body, &mut cache)?;
        let weapon = weapon
            .map(|w| SoldierVisuals::load_weapon(Some(&mut *r), assets_dir, game, w, &mut cache))
            .filter(|w| !w.parts.is_empty());
        let find = |n: &str| crate::animator::find_clip(&body.asset.clips, n);
        let mut clips = Vec::new();
        for l in [set.unselected, set.select_start, set.select_loop] {
            let pair = match l {
                Layers::Full(c) => find(c).map(|i| (i, i)),
                Layers::Split { upper, lower } => find(upper).zip(find(lower)),
            };
            if let Some((u, d)) = pair {
                clips.push((l, u, d));
            }
        }
        let mut s = Self {
            body,
            weapon,
            still: Arc::from(Vec::new()),
            clips,
        };
        let pose = s
            .clip_pose(set.unselected, 0.0)
            .unwrap_or_else(|| Pose::bind(&s.body.asset.skeleton));
        s.still = s.palette(&pose);
        Some(s)
    }

    fn resolved(&self, l: Layers) -> Option<(usize, usize)> {
        self.clips
            .iter()
            .find(|(k, ..)| *k == l)
            .map(|&(_, u, d)| (u, d))
    }

    /// Seconds `l` lasts (its upper clip's); `None` when he lacks it.
    pub fn length(&self, l: Layers) -> Option<f32> {
        let (u, _) = self.resolved(l)?;
        Some(self.body.asset.clips[u].frames as f32 / SHELL_FPS)
    }

    /// `l` at `phase` (0..1): a string clip on the whole body; a table's
    /// upper clip, then its lower one on the lower layer's bones, both at
    /// the one phase (FUN_00176780).
    pub fn clip_pose(&self, l: Layers, phase: f32) -> Option<Pose> {
        let (u, d) = self.resolved(l)?;
        let skel = &self.body.asset.skeleton;
        let clips = &self.body.asset.clips;
        let at = |i: usize| clips[i].sample(skel, phase * clips[i].frames as f32, true);
        let mut pose = at(u);
        if let (Layers::Split { .. }, Some(rig)) = (l, &self.body.rig) {
            if d != u {
                let lower = at(d);
                let (_, mask) = rig.layer_masks();
                for (b, x) in pose.0.iter_mut().enumerate() {
                    if mask.get(b).copied().unwrap_or(false) {
                        *x = lower.0[b];
                    }
                }
            }
        }
        Some(pose)
    }

    /// `pose`'s skinning palette.
    pub fn palette(&self, pose: &Pose) -> Arc<[Mat4]> {
        self.body.asset.skeleton.palette_from_pose(pose).into()
    }

    /// His draws at `model` (eye-relative, world axes), his light scaled
    /// by `tint`, posed by `palette` (his still pose when `None`): the
    /// body's skinned parts and the weapon's.
    pub fn draws(
        &self,
        model: Mat4,
        tint: f32,
        palette: Option<&Arc<[Mat4]>>,
    ) -> (Vec<SkinnedDrawCmd>, Vec<DrawCmd>) {
        let palette = palette.unwrap_or(&self.still);
        let colour = [tint, tint, tint, 1.0];
        let mut body = Vec::new();
        for (mesh, tex, layer, spec) in &self.body.meshes {
            let base = SkinnedDrawCmd {
                mesh: *mesh,
                texture: *tex,
                color: colour,
                model,
                palette: palette.clone(),
                layer: *layer,
                light: render::LightPath::Iface,
                lit: None,
                framed: false,
            };
            push_with_spec(&mut body, base, *spec);
        }
        for d in &mut body {
            d.light = render::LightPath::Iface;
        }
        let mut gun = Vec::new();
        if let (Some(hp), Some(w)) = (self.body.hp_weapons, &self.weapon) {
            let skel = &self.body.asset.skeleton;
            w.part_draws(model * palette[hp] * skel.global_bind[hp], &mut gun);
        }
        for d in &mut gun {
            d.light = render::LightPath::Iface;
            d.color[..3].iter_mut().for_each(|c| *c *= tint);
        }
        (body, gun)
    }
}
