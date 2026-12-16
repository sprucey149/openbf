//! The galaxy's 3D scene draws and what each zoom hides.
//!
//! Checked against the original game (`ifs_freeform_main` main.f19, run
//! every frame): at Zoom 2 the galaxy disc and every `<p>_system` ring set
//! are hidden, and of the planets, fleet models and ports only those of the
//! selected planet stay visible. Card Pick, Battle and Battle Results use
//! Zoom 2 too. Hiding a model does not hide the effects attached to it (the
//! PS2 Card Pick at Polis Massa still shows Hoth's system halo). The gas
//! giants `yav_giant` and `end_giant` are not planets in that loop, so the
//! original never hides them: they draw with their moon.

use super::*;

/// Whether the galaxy disc and the system rings draw in `mode`.
pub(super) fn galaxy_shown(mode: &GalaxyCameraMode) -> bool {
    !matches!(mode, GalaxyCameraMode::Body(_))
}

/// Whether a body's globe, fleet models and orbital props draw in `mode`.
pub(super) fn body_shown(mode: &GalaxyCameraMode, body_id: &str) -> bool {
    match mode {
        GalaxyCameraMode::Body(selected) => selected == body_id,
        _ => true,
    }
}

impl GalaxyView {
    /// The scene's models for `state`: the disc and system rings, each
    /// shown body's globe and orbital props, then the shown fleets.
    pub(super) fn push_scene(&self, state: &GcState, draws: &mut Vec<DrawCmd>) {
        if galaxy_shown(&self.camera_mode) {
            if let Some(gal) = &self.galaxy {
                let gal_spin = Mat4::from_translation(gal.pivot)
                    * Mat4::from_rotation_y(self.galaxy_angle)
                    * Mat4::from_translation(-gal.pivot);
                self.push_xform_draws(&gal.draws, gal_spin, None, draws);
            }
            for grp in self.systems.values() {
                self.push_xform_draws(&grp.draws, Mat4::IDENTITY, None, draws);
            }
        }

        for (body_id, body) in &state.galaxy.bodies {
            if !body_shown(&self.camera_mode, body_id) {
                continue;
            }
            if body.kind != BodyKind::Star {
                let entity_key = match &body.anchor {
                    Anchor::Entity(name) => Some(name.to_ascii_lowercase()),
                    _ => None,
                };
                if let Some(ref key) = entity_key.filter(|k| self.planets.contains_key(k)) {
                    self.push_planet_group(key, draws);
                    if key == "yav" {
                        self.push_planet_group("yav_giant", draws);
                    } else if key == "end" {
                        self.push_planet_group("end_giant", draws);
                    }
                } else if !self.standin_globe.is_empty() {
                    let (tilt, spin_rate) = planet_anim(body_id);
                    let angle = if spin_rate == 0.0 {
                        0.0
                    } else {
                        self.spin_angle
                    };
                    let xform = Mat4::from_translation(self.body_world_pos(body))
                        * Mat4::from_rotation_x(tilt)
                        * Mat4::from_rotation_y(angle);
                    self.push_xform_draws(
                        &self.standin_globe,
                        xform,
                        Some(standin_tint(body_id)),
                        draws,
                    );
                }
            }
            for site in body.sites.values() {
                if let SiteMarker::Entity(ent_name) = &site.marker {
                    if let Some(group) = self.orbital_props.get(&ent_name.to_ascii_lowercase()) {
                        self.push_xform_draws(&group.draws, Mat4::IDENTITY, None, draws);
                    }
                }
            }
        }

        for (body_id, presence) in &state.fleets {
            if !body_shown(&self.camera_mode, body_id) {
                continue;
            }
            let Some(body) = state.galaxy.bodies.get(body_id) else {
                continue;
            };
            for side in [0u8, 1u8] {
                if !presence.has(side) {
                    continue;
                }
                let class_name = state
                    .galaxy
                    .era
                    .sides
                    .get(side as usize)
                    .and_then(|code| state.galaxy.era.side_defs.get(code))
                    .map(|d| d.fleet_class.to_ascii_lowercase())
                    .unwrap_or_else(|| {
                        if side == 0 {
                            "gal_prp_moncalamaricruiser".to_owned()
                        } else {
                            "gal_prp_stardestroyer".to_owned()
                        }
                    });
                if let Some(tpl) = self.fleet_templates.get(&class_name) {
                    let anchor_mat = self.fleet_anchor_matrix(body, side);
                    self.push_xform_draws(tpl, anchor_mat, None, draws);
                }
            }
        }
    }
}
