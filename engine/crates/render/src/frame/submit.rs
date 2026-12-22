//! Frame validation, buffer upload and ordered render passes.
use super::bloom_gather;
use super::{
    blend_order, continue_pass, create_instance_buffer, create_palette_buffer,
    display_view_allowed, draw_key, draw_key_layer, draw_mesh, iface_dir, mark, may_move,
    overlay_order, run_section, runs_key, skinned_go_before, sort_distance, sort_runs, Blended,
    DrawSort, FrameStats, FrameTarget, OverlayFn, ViewProjection, ViewSlot, WorldBox,
};
use crate::frustum;
use crate::mesh::{self, GpuMesh, Instance};
use crate::pixel_lights::put_back;
use crate::ssao::fields;
use crate::{
    Camera, DrawCmd, DrawLayer, DrawOrder, Globals, LightPath, RenderError, Renderer,
    SkinnedDrawCmd, Target, MAX_JOINTS, PALETTE_STRIDE,
};

impl Renderer {
    /// Full frame: the static opaque and masked draws (instanced runs), the
    /// skinned opaque draws (one call each with its palette), the water
    /// runs over both, then
    /// ONE blend pass — the world's blended draws and the skinned ones, far to
    /// near together (`blend_order`) — then the overlay.
    pub fn render_frame(
        &mut self,
        camera: &Camera,
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<OverlayFn<'_>>,
    ) -> Result<(), RenderError> {
        if self.capture_flat {
            let size: [u32; 2] = self.size().into();
            let target = match self
                .flat_frame
                .take()
                .filter(|target| target.size() == size)
            {
                Some(target) => target,
                None => self.frame_target(size)?,
            };
            self.render_frame_to(
                &target,
                camera,
                ViewProjection::Camera,
                draws,
                skinned,
                clear,
                overlay,
            )?;
            let result = if matches!(self.target, Target::Window { .. }) {
                self.mirror_frame(&target, None)
            } else {
                Ok(())
            };
            self.flat_frame = Some(target);
            return result;
        }
        self.advance_sky();
        let size = self.size();
        self.update_falling(camera, size);
        self.render_scene(
            camera,
            ViewProjection::Camera,
            draws,
            skinned,
            clear,
            overlay,
            None,
            true,
            None,
        )
    }

    /// Render a standalone scene into a caller-owned offscreen [`FrameTarget`]
    /// without presenting or altering the default window or headless target.
    ///
    /// Advances per-frame scene updates once and clears queued vehicle shadow
    /// triangles when done. To share one set of sky/falling updates and queued
    /// shadows across multiple views in the same frame, use
    /// [`Renderer::begin_frame`] and [`Frame::render_to`](crate::Frame::render_to).
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame_to(
        &mut self,
        target: &FrameTarget,
        camera: &Camera,
        projection: ViewProjection,
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<OverlayFn<'_>>,
    ) -> Result<(), RenderError> {
        self.advance_sky();
        self.update_falling(camera, target.size().into());
        self.render_scene(
            camera,
            projection,
            draws,
            skinned,
            clear,
            overlay,
            Some(target),
            true,
            None,
        )
    }

    /// One view of a frame shared by several (issue #194). Draws the world from `camera` at
    /// the slot's size into its own target, blits it into the slot's rectangle of the window,
    /// and records the overlay (which receives the slot's width and height; the caller's pass
    /// sets the viewport to the rectangle). Acquire once at the first view, one submit per
    /// view, present at the last. A view at a time: every shared buffer is written by this view
    /// and submitted before the next view writes it.
    pub fn render_view(
        &mut self,
        slot: ViewSlot,
        camera: &Camera,
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<OverlayFn<'_>>,
    ) -> Result<(), RenderError> {
        // The sky's clock is the frame's, not each view's.
        if slot.first {
            self.advance_sky();
        }
        let size = self.size();
        self.update_falling(camera, size);
        self.render_scene(
            camera,
            ViewProjection::Camera,
            draws,
            skinned,
            clear,
            overlay,
            None,
            true,
            Some(slot),
        )
    }

    /// One view: into `external` when given, else the renderer's own target, or the `slot`
    /// rectangle of the window when given (a split view, [`Renderer::render_view`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_scene(
        &mut self,
        camera: &Camera,
        projection: ViewProjection,
        draws: &[DrawCmd],
        skinned: &[SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<OverlayFn<'_>>,
        external: Option<&FrameTarget>,
        clear_shadows: bool,
        slot: Option<ViewSlot>,
    ) -> Result<(), RenderError> {
        let slot = slot.filter(|_| external.is_none());
        let first = slot.is_none_or(|s| s.first);
        if first {
            self.age_msaa();
        }
        let size = match (external, slot) {
            (Some(target), _) => target.size().into(),
            (None, Some(s)) => (s.rect[2], s.rect[3]),
            (None, None) => self.size(),
        };
        let leaves = self.falling_draw_list();
        for d in skinned {
            let Some(mesh) = self.skinned_meshes.get(d.mesh.0 as usize) else {
                return Err(RenderError::BadHandle(format!("skinned mesh {}", d.mesh.0)));
            };
            if !matches!(
                d.layer,
                DrawLayer::Opaque | DrawLayer::Blend | DrawLayer::Spec
            ) {
                return Err(RenderError::BadMesh(format!(
                    "a skinned draw on the {:?} pass: skinned draws are Opaque, Blend or Spec",
                    d.layer
                )));
            }
            if d.palette.len() > MAX_JOINTS || d.palette.len() <= mesh.max_joint as usize {
                return Err(RenderError::BadMesh(format!(
                    "palette of {} joints for a mesh using joint {} (max {MAX_JOINTS})",
                    d.palette.len(),
                    mesh.max_joint
                )));
            }
            if let Some(t) = d.texture {
                if t.0 as usize >= self.textures.len() {
                    return Err(RenderError::BadHandle(format!("texture {}", t.0)));
                }
            }
        }
        for d in draws {
            if d.mesh.0 as usize >= self.meshes.len() {
                return Err(RenderError::BadHandle(format!("mesh {}", d.mesh.0)));
            }
            if let Some(t) = d.texture {
                if t.0 as usize >= self.textures.len() {
                    return Err(RenderError::BadHandle(format!("texture {}", t.0)));
                }
            }
        }

        let ab = self.frame_ab;
        // The world target's format: Rgba16Float in an HDR frame (`hdr.rs`).
        let world_format = self.world.key.color;
        // It holds display values there; an sRGB target encodes the clear itself.
        let sky_clear = clear;
        let clear = match self.world.key.hdr {
            true => crate::tonemap::encode_clear(clear),
            false => clear,
        };
        let (frame_width, frame_height) = size;
        // The world's own size (`world_scale`); the projection keeps the frame's shape.
        let (width, height) = crate::world_scale::scaled(
            (frame_width, frame_height),
            ab.world_scale.unwrap_or(self.world_scale_now),
        );
        let aspect = frame_width as f32 / frame_height as f32;
        let guard = crate::affine::guard(aspect);
        let sun_direction = self.lighting.sun_dir.try_normalize();
        let use_sun_shadow = self.sun_shadow.is_some() && sun_direction.is_some();
        // A small split cell draws the smaller sun map (`sun_shadow::cell_map`).
        let shadow_cell = slot.is_some_and(|s| crate::sun_shadow::cell_map(s.rect, self.size()));
        if !use_sun_shadow {
            self.shadows.prepare(
                &self.device,
                &self.queue,
                projection.view_projection(camera, aspect),
            );
        }
        let scene_camera = camera.reaching(self.far_range);
        let view_proj = projection.view_projection(&scene_camera, aspect);
        let frustum = frustum::Frustum::from_view_proj(&view_proj);
        if let Some(sun) = sun_direction.filter(|_| use_sun_shadow) {
            self.prepare_character_shadows(
                camera.position,
                sun,
                view_proj,
                &frustum,
                draws,
                skinned,
            );
        }
        let iface_view_proj = projection.view_projection(
            &Camera {
                position: glam::Vec3::ZERO,
                ..scene_camera
            },
            aspect,
        );
        let (lighting, dome_gain) = self.lightning.unwrap_or((self.lighting, 1.0));
        let water_fog = lighting.water_fog.or(lighting.fog);
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos: camera.position.to_array(),
            guard_x: guard[0],
            sun_dir: self.lighting.sun_dir.normalize_or_zero().to_array(),
            sun_d4: f32::from(u8::from(self.lighting.sun_d4)),
            sun_color: lighting.sun_color,
            guard_y: guard[1],
            ambient_sky: lighting.ambient_sky,
            material_time: crate::material_scroll_time(self.water_time),
            ambient_ground: lighting.ambient_ground,
            fog_on: if lighting.fog.is_some() { 1.0 } else { 0.0 },
            fog_color: lighting.fog.map(|f| f.color).unwrap_or([0.0; 3]),
            fog_near: lighting.fog.map(|f| f.near).unwrap_or(0.0),
            fog_far: lighting.fog.map(|f| f.far).unwrap_or(1.0),
            time: self.time,
            fade_begin: self.lighting.far_fade.map(|f| f.begin).unwrap_or(0.0),
            fade_end: self.lighting.far_fade.map(|f| f.end).unwrap_or(0.0),
            water_fog_begin: self.lighting.water_fog_begin.unwrap_or(0.0),
            water_lit: self.lighting.water_lit,
            water_dim_begin: self.lighting.water_dim.map_or(0.0, |d| d[0]),
            water_dim_rate: self.lighting.water_dim.map_or(0.0, |d| d[1]),
            light2_dir: self
                .lighting
                .light2
                .map_or([0.0, -1.0, 0.0], |l| l.dir.normalize_or_zero().to_array()),
            sun_static: f32::from(u8::from(self.lighting.sun_static)),
            light2_color: self.lighting.light2.map_or([0.0; 3], |l| l.color),
            light2_static: self
                .lighting
                .light2
                .map_or(0.0, |l| f32::from(u8::from(l.is_static))),
            water_eye_shift: self.lighting.water.eye_shift.to_array(),
            glow_gain: self.lighting.glow_gain,
            water_specular: self.lighting.water.specular,
            speckle_ambient: self.lighting.water.speckle_ambient,
            speckle_specular: self.lighting.water.speckle_specular,
            speckle_axis: self.lighting.water.speckle_axis.to_array(),
            water_gain: self.lighting.water_gain,
            speckle_light: self.lighting.water.speckle_light.to_array(),
            speckle_far_begin: self.lighting.water.far_range[0],
            speckle_shift: self.lighting.water.speckle_shift.to_array(),
            speckle_far_end: self.lighting.water.far_range[1],
            water_grid_origin: self.lighting.water.far_diffuse.origin,
            water_grid_step: self.lighting.water.far_diffuse.step,
            water_grid_dims: self.lighting.water.far_diffuse.dims,
            water_grid_range: self.lighting.water.far_diffuse.range,
            water_grid_colors: self.lighting.water.far_diffuse.colors,
            water_fog_color: water_fog.map_or([0.0; 3], |f| f.color),
            water_fog_on: f32::from(u8::from(water_fog.is_some())),
            water_fog_range: water_fog.map_or([0.0, 1.0], |f| [f.near, f.far]),
            water_clip_y: 0.0,
            water_clip_on: 0.0,
            character_ambient: self.lighting.character_ambient.unwrap_or([0.0; 3]),
            character_ambient_on: f32::from(u8::from(self.lighting.character_ambient.is_some())),
            iface_dir: iface_dir(camera).to_array(),
            _pad11: 0.0,
            iface_view_proj: crate::draw::iface_depth_squeeze(iface_view_proj).to_cols_array_2d(),
            eye_axes: glam::Mat4::from_mat3(glam::Mat3::from_mat4(camera.view()).transpose())
                .to_cols_array_2d(),
        };
        self.queue
            .write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));
        // BF2's local lights (`point_light.rs`): the view's list, uploaded
        // as the shader's table; each lit draw gathers from it below.
        let filed = crate::point_light::file(&self.point_lights, camera.position, |p, r| {
            frustum.intersects_aabb(p - glam::Vec3::splat(r), p + glam::Vec3::splat(r))
        });
        if !(filed.is_empty() && self.point_table_clear) {
            self.queue.write_buffer(
                &self.points_buf,
                0,
                bytemuck::cast_slice(&crate::point_light::table(&filed)),
            );
            self.point_table_clear = filed.is_empty();
        }
        // A skinned draw is never prelit.
        let skinned_lights = |lit: Option<crate::LitSphere>| -> [u16; 4] {
            match lit {
                Some(s) if !filed.is_empty() => {
                    crate::point_light::gather(&filed, s, camera.position, false)
                }
                _ => [0; 4],
            }
        };
        let spec = crate::specular::SpecParams {
            cam_right: camera.right().normalize_or_zero().to_array(),
            mirror: if self.spec_mirror { 1.0 } else { 0.0 },
            pc_cube: if self.has_pc_spec_cube() { 1.0 } else { 0.0 },
            _pad: [0.0; 3],
        };
        self.queue
            .write_buffer(&self.spec_buf, 0, bytemuck::bytes_of(&spec));

        // Opaque, masked and water draws sort by `draw_key` (layer, mesh,
        // texture) so identical ones collapse into instanced runs — free for
        // the opaque and masked runs, which write depth and composite nothing
        // and go nearest first (`sort_runs`); the water runs composite, so the
        // key's layer rank and handle order carry their place. Blended draws CANNOT be reordered for batching:
        // alpha compositing is order-dependent, so they go in their own list
        // sorted back-to-front by distance from the eye and are drawn one at a
        // time.
        // Sorting per draw (not per triangle) is the approximation here, and
        // it is the standard one; intersecting transparent surfaces can still
        // resolve wrongly.
        // Frustum culling: drop draws whose world AABB is entirely outside the
        // view. Conservative (see `frustum`), so a committed golden must be
        // byte-identical with it on — that, not the unit tests, is the proof
        // it removes nothing visible. The same box drops a draw whose
        // distance bands discard every fragment it could make
        // (`draw::all_discarded`, card LODP).
        let mut culled = 0u32;
        let eye = camera.position;
        // Each draw's world box: the frustum test, the distance bands and the
        // near-first order below all read it, so a draw computes it once.
        let boxed = |d: &DrawCmd, meshes: &[GpuMesh], eye| {
            let m = meshes.get(d.mesh.0 as usize)?;
            let (lo, hi) = frustum::transformed_aabb(&d.model, m.bounds.0, m.bounds.1);
            Some((lo, hi, frustum::distance_range(lo, hi, eye)))
        };
        // The look's draw distance (`look.rs`): fades and far-scene switches
        // scaled, exactly as authored at 1.
        let draw_k = self.look.draw_distance;
        // Foliage past its fade: on a forest map, most of the instances.
        let shows = |d: &DrawCmd| {
            ab.foliage_unfiltered
                || d.fade.is_none_or(|fade| {
                    let at = glam::Vec2::new(d.model.w_axis.x - eye.x, d.model.w_axis.z - eye.z);
                    crate::look::scaled_fade(fade, draw_k).shows(at.length())
                })
        };
        let visible = |d: &DrawCmd, b: Option<WorldBox>, f: &frustum::Frustum| {
            let Some((lo, hi, (near, far))) = b else {
                return true;
            };
            let (cull, cull_near) = crate::draw::instance_cull(d);
            f.intersects_aabb(lo, hi) && !crate::draw::all_discarded(cull, cull_near, near, far)
        };
        // The far scene's switch (card LOD) drops the side of a geometry
        // not drawn from this eye, with or without culling: its model and
        // LOWD must never both draw.
        let switched = |d: &DrawCmd| {
            d.lod
                .is_none_or(|l| crate::look::scaled_switch(l, draw_k).drawn(eye))
        };
        let mut shadow_casters = Vec::new();
        let sun_on = sun_direction.filter(|_| use_sun_shadow);
        let mut far = self.plan_cascades(first, eye, sun_on, globals.material_time, shadow_cell);
        let light_frustum = self
            .sun_shadow
            .as_ref()
            .zip(sun_direction)
            .map(|(shadow, sun)| {
                let light_clip = shadow.light_clip(eye, sun, shadow_cell);
                shadow.prepare(self, light_clip, view_proj, eye, globals.material_time);
                frustum::Frustum::from_view_proj(&light_clip)
            });
        let far_begin = self.lighting.far_fade.map(|f| f.begin);
        let mut keep = Vec::with_capacity(draws.len());
        let mut sorts: Vec<DrawSort> = Vec::with_capacity(draws.len());
        let mut iface_frustum = None;
        for (i, d) in draws.iter().enumerate() {
            // Past its switch or its fade (on a forest map, most of the
            // instances) a draw needs no box, and nothing reads its sort.
            if self.cull
                && (!switched(d) || (self.meshes.get(d.mesh.0 as usize).is_some() && !shows(d)))
            {
                culled += 1;
                keep.push(false);
                sorts.push(DrawSort {
                    near: None,
                    may_discard: false,
                });
                continue;
            }
            let iface = d.light == LightPath::Iface;
            let eye = if iface { glam::Vec3::ZERO } else { eye };
            let b = boxed(d, &self.meshes, eye);
            let mut v = switched(d);
            if let Some(light_frustum) = &light_frustum {
                if v && !iface
                    && matches!(d.layer, DrawLayer::Opaque | DrawLayer::Mask)
                    && crate::character_shadow::rigid_caster(d, &self.meshes).is_none()
                    && (self.cull || shows(d))
                {
                    if visible(d, b, light_frustum) {
                        shadow_casters.push(i);
                    }
                    far.offer(i, |f| visible(d, b, f));
                }
            }
            if self.cull {
                let view = if iface {
                    iface_frustum
                        .get_or_insert_with(|| frustum::Frustum::from_view_proj(&iface_view_proj))
                } else {
                    &frustum
                };
                v = v && visible(d, b, view);
                culled += u32::from(!v);
            }
            keep.push(v);
            let (near, far) = b.map_or((0.0, 0.0), |b| b.2);
            sorts.push(DrawSort {
                near: (v && ab.order == DrawOrder::Near && may_move(d, far, far_begin))
                    .then(|| sort_distance(d, near, eye)),
                may_discard: ab.discard || crate::draw::may_discard_at(d, near, far, eye, draw_k),
            });
        }
        shadow_casters.sort_unstable_by_key(|&i| crate::sun_shadow::caster_key(&draws[i]));

        let mut order = sort_runs(
            (0..draws.len()).filter(|&i| {
                keep[i] && !matches!(draws[i].layer, DrawLayer::Blend | DrawLayer::Overlay)
            }),
            draws,
            &sorts,
        );
        let shadow_before = (use_sun_shadow
            && (!shadow_casters.is_empty() || far.on() || !self.shadows.is_empty()))
        .then(|| {
            // Keep rigid character parts (held weapons and live cloth) with
            // the skinned body, out of the scenery's shadow composite.
            let water = order.partition_point(|&i| !skinned_go_before(Some(draw_key(&draws[i]).0)));
            let character = |i: &usize| draws[*i].light == LightPath::Character;
            order[..water].sort_by_key(character);
            order[..water].partition_point(|i| !character(i))
        });
        // The blend pass holds the skinned blended draws too; the world ones'
        // instances follow the runs' in the pass's own order.
        let blended = blend_order(draws, &keep, skinned, camera.position);
        let blend_base = order.len();
        order.extend(blended.iter().filter_map(|b| match *b {
            Blended::World(i) => Some(i),
            Blended::Skinned(_) => None,
        }));
        let overlays = overlay_order(draws, &keep, camera.position);
        let overlay_base = order.len();
        order.extend_from_slice(&overlays);
        // The sky shells take the first slots of the same instance buffer, so
        // every other index below is offset by `sky_base`.
        let sky_base = self.sky.len();
        let atmosphere_time = self.atmosphere_time();
        let mut instances: Vec<Instance> = self
            .sky
            .iter()
            .map(|s| Instance {
                model: Self::sky_model(s, camera.position, atmosphere_time, self.water_time)
                    .to_cols_array_2d(),
                color: Self::sky_color(s),
                // The sky is never distance-culled: on the PS2 it is drawn by
                // the sky tick under draw flag 0x20, outside both scene
                // ranges (`analysis/re-fog.md` 2.4 [V]).
                cull: [mesh::NO_CULL; 2],
                cull_near: [mesh::NO_CULL_NEAR; 2],
                light: s.emission.unwrap_or(LightPath::Lit) as u32,
                fade: mesh::NO_FADE,
                lights: [0; 4],
                region_top: [0.0; 4],
                region_bottom: [0.0; 4],
            })
            .collect();
        if dome_gain != 1.0 {
            for dome in instances.iter_mut().take(self.stars.slot) {
                for channel in &mut dome.color[..3] {
                    *channel *= dome_gain;
                }
            }
        }
        let object_blend = |slot: usize| {
            self.sky[slot].depth && Self::sky_mode(&self.sky[slot]) == crate::SkyMode::Blend
        };
        let mut sky_order: Vec<_> = (0..sky_base).filter(|&slot| !object_blend(slot)).collect();
        let mut blended_sky: Vec<_> = (0..sky_base)
            .filter(|&slot| object_blend(slot))
            .map(|slot| {
                let center = self
                    .meshes
                    .get(self.sky[slot].mesh.0 as usize)
                    .map_or(glam::Vec3::ZERO, |m| (m.bounds.0 + m.bounds.1) * 0.5);
                let point =
                    glam::Mat4::from_cols_array_2d(&instances[slot].model).transform_point3(center);
                (slot, point.distance_squared(camera.position))
            })
            .collect();
        blended_sky.sort_by(|a, b| b.1.total_cmp(&a.1));
        let sky_solid_count = sky_order.len();
        sky_order.extend(blended_sky.iter().map(|(slot, _)| *slot));
        // A model's primitives are submitted together and share its sphere:
        // one gather serves the run.
        let mut last: Option<(crate::LitSphere, bool, [u16; 4])> = None;
        let mut draw_lights = vec![[0u16; 4]; draws.len()];
        if !filed.is_empty() {
            for (i, d) in draws.iter().enumerate() {
                let prelit = match d.light {
                    LightPath::Lit | LightPath::Character => false,
                    LightPath::Prelit | LightPath::PrelitAdd | LightPath::VertexLit => true,
                    _ => continue,
                };
                let (Some(s), true) = (d.lit, keep[i]) else {
                    continue;
                };
                draw_lights[i] = match last {
                    Some((ls, lp, l)) if ls == s && lp == prelit => l,
                    _ => {
                        let l = crate::point_light::gather(&filed, s, camera.position, prelit);
                        last = Some((s, prelit, l));
                        l
                    }
                };
            }
        }
        instances.extend(order.iter().map(|&i| {
            let (cull, cull_near) = crate::draw::instance_cull(&draws[i]);
            let region = draws[i].region_lit.and_then(|sphere| {
                crate::lighting::character_region_light(
                    &self.character_light_regions,
                    &lighting,
                    sphere,
                )
            });
            Instance {
                model: draws[i].model.to_cols_array_2d(),
                color: draws[i].color,
                cull,
                cull_near,
                light: draws[i].light as u32
                    | crate::affine::layer_bit(draws[i].layer)
                    | crate::normal_matrix::framed_bit(draws[i].framed),
                fade: draws[i].fade.map_or(mesh::NO_FADE, |f| {
                    let f = crate::look::scaled_fade(f, draw_k);
                    [f.begin, f.end, f.near, f.opacity]
                }),
                lights: draw_lights[i],
                region_top: region.map_or([0.0; 4], |r| [r[0][0], r[0][1], r[0][2], r[0][3] + 1.0]),
                region_bottom: region.map_or([0.0; 4], |r| r[1]),
            }
        }));
        let first_shadow_instance = far.add_instances(draws, &shadow_casters, &mut instances);
        let water_normal_y = crate::water_reflect::water_normal_height(&self.meshes, draws, &keep);
        let reflect_setup = water_normal_y.map(|water_y| {
            let sky_base_instances = instances[..sky_base].to_vec();
            let setup = self.build_water_reflect_setup(
                water_y,
                camera,
                view_proj,
                &globals,
                &self.sky,
                &sky_base_instances,
                atmosphere_time,
                draws,
                |d| {
                    !self.cull
                        || (switched(d)
                            && (self.meshes.get(d.mesh.0 as usize).is_none() || shows(d)))
                },
                &mut instances,
            );
            self.queue.write_buffer(
                &self.water_reflect.reflect_globals_buf,
                0,
                bytemuck::bytes_of(&setup.globals),
            );
            setup
        });
        if !instances.is_empty() {
            if instances.len() > self.instance_capacity {
                self.instance_capacity = instances.len().next_power_of_two();
                self.instance_buf = create_instance_buffer(&self.device, self.instance_capacity);
            }
            self.queue
                .write_buffer(&self.instance_buf, 0, bytemuck::cast_slice(&instances));
        }

        // Deduplicate consecutive identical palettes (a soldier's opaque, blend
        // and specular submeshes all share one `Arc<[Mat4]>`).
        let mut palette_slots: Vec<usize> = Vec::with_capacity(skinned.len());
        if !skinned.is_empty() {
            let mut unique_palettes: Vec<usize> = Vec::new();
            let mut last_ptr: Option<(*const glam::Mat4, usize, usize)> = None;
            for (i, d) in skinned.iter().enumerate() {
                let ptr = d.palette.as_ptr();
                let len = d.palette.len();
                let slot = match last_ptr {
                    Some((lp, ll, slot)) if lp == ptr && ll == len => slot,
                    _ => {
                        let slot = unique_palettes.len();
                        unique_palettes.push(i);
                        last_ptr = Some((ptr, len, slot));
                        slot
                    }
                };
                palette_slots.push(slot);
            }
            if skinned.len() > self.palette_capacity {
                self.palette_capacity = skinned.len().next_power_of_two();
                let (buf, bg) =
                    create_palette_buffer(&self.device, &self.palette_bgl, self.palette_capacity);
                self.palette_buf = buf;
                self.palette_bg = bg;
                self.skinned_instance_buf =
                    create_instance_buffer(&self.device, self.palette_capacity);
            }
            // Only the joints each unique palette has: a slot's stride leaves
            // room for every joint a mesh could use, and those past its
            // palette are never read (checked above).
            let size = (unique_palettes.len() * PALETTE_STRIDE) as wgpu::BufferAddress;
            let mut palettes = self
                .queue
                .write_buffer_with(
                    &self.palette_buf,
                    0,
                    wgpu::BufferSize::new(size).expect("skinned is not empty"),
                )
                .expect("the palette buffer holds every skinned draw");
            for (slot, &draw_idx) in unique_palettes.iter().enumerate() {
                let d = &skinned[draw_idx];
                let base = slot * PALETTE_STRIDE;
                for (j, m) in d.palette.iter().enumerate() {
                    let at = base + j * 64;
                    palettes[at..at + 64]
                        .copy_from_slice(bytemuck::bytes_of(&m.to_cols_array_2d()));
                }
            }
            drop(palettes);
            let inst: Vec<Instance> = skinned
                .iter()
                .map(|d| {
                    let mut inst = Instance {
                        model: d.model.to_cols_array_2d(),
                        color: d.color,
                        // Soldiers carry no cull: `SkinnedDrawCmd` has no `cull`
                        // field, because every skinned draw the port makes is a
                        // unit inside the near scene. Stated in the item 5 report.
                        cull: [mesh::NO_CULL; 2],
                        cull_near: [mesh::NO_CULL_NEAR; 2],
                        // A skinned draw carries no COL0: the PS2's normal light
                        // set (hemisphere + Light1 + Light2), with BF1's
                        // character ambient where the map has one — every
                        // skinned draw the port makes is a soldier — or, for a
                        // spawn screen's soldier, the interface set.
                        light: d.light as u32
                            | crate::affine::layer_bit(d.layer)
                            | crate::normal_matrix::framed_bit(d.framed),
                        fade: mesh::NO_FADE,
                        lights: skinned_lights(d.lit),
                        region_top: [0.0; 4],
                        region_bottom: [0.0; 4],
                    };
                    if d.light == LightPath::Character {
                        let sphere = d.lit.unwrap_or(crate::LitSphere {
                            centre: d.model.w_axis.truncate(),
                            radius: 0.0,
                        });
                        if let Some([top, bottom]) = crate::lighting::character_region_light(
                            &self.character_light_regions,
                            &lighting,
                            sphere,
                        ) {
                            inst.cull = [top[0], top[1]];
                            inst.cull_near = [top[2], top[3]];
                            inst.fade = bottom;
                            inst.light |= crate::lighting::CHARACTER_LIGHT_REGION;
                        }
                    }
                    inst
                })
                .collect();
            self.queue
                .write_buffer(&self.skinned_instance_buf, 0, bytemuck::cast_slice(&inst));
        }
        // The skinned opaque draws, in submission order. Every skinned draw
        // keeps its palette and instance slot at its SUBMISSION index, so the
        // passes below move only the order.
        let skin_opaque: Vec<usize> = (0..skinned.len())
            .filter(|&i| skinned[i].layer == DrawLayer::Opaque)
            .collect();
        // The skinned specular passes (queue SPEC2), in submission order —
        // none without a table, as the world's.
        let skin_spec: Vec<usize> = match self.spec_bg {
            Some(_) => (0..skinned.len())
                .filter(|&i| skinned[i].layer == DrawLayer::Spec)
                .collect(),
            None => Vec::new(),
        };

        // The grass (`grass.rs`): this view's sprite buffers and the visible
        // patches, far to near, uploaded before the pass opens; then the
        // leaves (`leaf.rs`), which ride the same buffers and pipeline.
        let foliage = crate::grass::FoliageView {
            frustum: (!ab.foliage_unfiltered).then_some(&frustum),
            density: self.look.foliage_density,
            distance: draw_k,
        };
        let mut grass = crate::grass::build(
            &self.grass.classes,
            &self.grass.patches,
            camera,
            self.time,
            foliage,
        );
        crate::leaf::build(
            &mut grass,
            &self.leaves.classes,
            &self.leaves.objects,
            self.leaves.near,
            camera,
            self.time,
            foliage,
        );
        if !grass.runs.is_empty() {
            let vb = bytemuck::cast_slice(&grass.vertices);
            let ib = bytemuck::cast_slice(&grass.instances);
            crate::grass::ensure(
                &self.device,
                &mut self.grass.vertex_buf,
                vb.len(),
                "grass vertices",
            );
            crate::grass::ensure(
                &self.device,
                &mut self.grass.instance_buf,
                ib.len(),
                "grass instances",
            );
            if let (Some((v, _)), Some((i, _))) = (&self.grass.vertex_buf, &self.grass.instance_buf)
            {
                self.queue.write_buffer(v, 0, vb);
                self.queue.write_buffer(i, 0, ib);
            }
        }

        // The laser bolts (`bolt.rs`) and the particle effects
        // (`particles.rs`): this view's ribbons and sprites, far to near.
        // The lists are the last view's, emptied and refilled (no allocation per view).
        let mut extra = std::mem::take(&mut self.particles.scratch_extra);
        extra.clear();
        extra.extend(leaves);
        if let Some(cloud) = &self.particles.cloud {
            extra.extend(cloud.draws(camera, atmosphere_time));
        }
        for dust in &mut self.particles.dust {
            extra.extend(dust.draws(camera, atmosphere_time));
        }
        let mut bolts = std::mem::take(&mut self.particles.scratch);
        bolts.vertices.clear();
        bolts.runs.clear();
        bolts.blur_runs.clear();
        bolts.soft = false;
        crate::particles::build_into(&mut bolts, &[], &[&self.particles.sky], camera, None);
        let sky_particle_runs = bolts.runs.len();
        // Soft sprites at High (`soft_particles.rs`): this view's uniform.
        bolts.soft = !ab.skips("bolts+particles") && self.prepare_soft_particles(view_proj);
        crate::particles::build_into(
            &mut bolts,
            &self.bolts.bolts,
            &[&self.particles.particles, &extra],
            camera,
            self.cull.then_some(&frustum),
        );
        if !bolts.vertices.is_empty() {
            let vb = bytemuck::cast_slice(&bolts.vertices);
            let inst = [crate::bolt::identity_instance()];
            let ib: &[u8] = bytemuck::cast_slice(&inst);
            crate::grass::ensure(
                &self.device,
                &mut self.bolts.vertex_buf,
                vb.len(),
                "bolt vertices",
            );
            crate::grass::ensure(
                &self.device,
                &mut self.bolts.instance_buf,
                ib.len(),
                "bolt instance",
            );
            if let (Some((v, _)), Some((i, _))) = (&self.bolts.vertex_buf, &self.bolts.instance_buf)
            {
                self.queue.write_buffer(v, 0, vb);
                self.queue.write_buffer(i, 0, ib);
            }
        }

        // The energy shell (`energy_dome.rs`): this view's uniform, its mesh when new.
        let dome_on = !ab.skips("dome") && self.prepare_energy_dome(view_proj, camera.position);

        // The star field (`stars.rs`): this view's quads.
        let mut star_vertices = std::mem::take(&mut self.stars.vertices);
        crate::stars::build(&self.stars, camera, self.time, &mut star_vertices);
        if !star_vertices.is_empty() {
            let vb = bytemuck::cast_slice(&star_vertices);
            let inst = [crate::bolt::identity_instance()];
            let ib: &[u8] = bytemuck::cast_slice(&inst);
            crate::grass::ensure(
                &self.device,
                &mut self.stars.vertex_buf,
                vb.len(),
                "star vertices",
            );
            crate::grass::ensure(
                &self.device,
                &mut self.stars.instance_buf,
                ib.len(),
                "star instance",
            );
            if let (Some((v, _)), Some((i, _))) = (&self.stars.vertex_buf, &self.stars.instance_buf)
            {
                self.queue.write_buffer(v, 0, vb);
                self.queue.write_buffer(i, 0, ib);
            }
        }
        let star_count = star_vertices.len() as u32;
        self.stars.vertices = star_vertices;

        // BF2's terrain light pass (`terrain_light.rs`): its parameters and
        // the frame's copy, before the frame is acquired.
        let terrain_light = self.terrain_light_wanted();
        if terrain_light {
            self.prepare_terrain_light(width, height);
        }

        // The DomeInfo frame filter (`filter.rs`): its parameters and copy.
        let bloom = self.prepare_bloom(width, height);
        let particle_blur = !bolts.blur_runs.is_empty() && !ab.skips("bolts+particles");
        if particle_blur {
            self.particle_blur
                .prepare(&self.device, world_format, [width, height]);
        }
        let filter = self.filter_wanted();
        if filter {
            self.prepare_filter(width, height);
        }
        let softness = self.softness_wanted();
        if softness {
            self.prepare_softness(width, height);
        }
        let full = self.water() == crate::Water::Enhanced;
        let water_targets = reflect_setup.as_ref().map(|_| {
            self.water_reflect
                .prepare_targets(&self.device, world_format, [width, height], full)
        });
        let has_water = (0..draws.len()).any(|i| keep[i] && draws[i].layer == DrawLayer::Water);
        let mut water_hi = self.water_hi_frame(
            has_water,
            view_proj,
            [width, height],
            water_targets.as_ref(),
        );

        // Acquire the frame's color view.
        let acquire = std::time::Instant::now();
        #[cfg(feature = "test-support")]
        if first {
            if let Some(wait) = self.acquire_delay {
                std::thread::sleep(wait);
            }
        }
        #[cfg(feature = "test-support")]
        if self.skip_frames {
            self.skip_view(&far);
            return Ok(());
        }
        // A later split view of a present takes the image the first one acquired; if the first
        // one found the surface lost, the whole present is skipped.
        let held = if first {
            self.held_frame = None;
            None
        } else {
            match self.held_frame.take() {
                Some((f, _)) => Some(f),
                None if external.is_none() && matches!(self.target, Target::Window { .. }) => {
                    self.skip_view(&far);
                    return Ok(());
                }
                None => None,
            }
        };
        let frame = if held.is_some() {
            held
        } else if external.is_none() && matches!(self.target, Target::Window { .. }) {
            let Some(frame) = self.acquire_window()? else {
                self.skip_view(&far);
                return Ok(());
            };
            Some(frame)
        } else {
            None
        };
        let (frame_texture, view) = match (external, &frame, &self.target) {
            (Some(target), _, _) => (&target.0.texture, target.0.view.clone()),
            (_, Some(frame), _) => (
                &frame.texture,
                frame.texture.create_view(&Default::default()),
            ),
            (_, _, Target::Headless { texture, view, .. }) => (texture, view.clone()),
            _ => unreachable!("a window frame was acquired"),
        };
        // Only the view that acquired the image waited for it: a later split view takes the held
        // image in no time and would hide the present's wait from the quality governor.
        if first {
            self.acquire_ms = acquire.elapsed().as_secs_f64() * 1000.0;
        }

        let mut draw_calls = 0u32;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame encoder"),
            });
        // The GPU timer, when on (`gpu_timer.rs`): out of `self` for the
        // frame, so the passes can mark it while they borrow the rest.
        // Only a present's first view is timed, unless `time_every_view` is on (the bench, or
        // the window under `OPENBF_GPU_TIMING=1`): then every view is, and the timer sums them
        // per present.
        let mut timer = if first || self.time_every_view {
            self.gpu_timer.take()
        } else {
            None
        };
        // Under `time_every_view` each view is a part of its present's sum; else the one
        // timed view is its present whole.
        let ends_present = !self.time_every_view || slot.is_none_or(|s| s.last);
        if let Some(t) = &mut timer {
            t.begin(&self.device, &mut encoder, first || !self.time_every_view);
        }
        // Ambient occlusion (`ssao.rs`): the view's last occlusion in place.
        let ao = self.ao();
        let ao_on = crate::ssao::begin(fields!(self), ao, slot.map(|s| s.rect), [width, height]);
        let sun_pass = self.sun_shadow.as_ref().filter(|_| shadow_before.is_some());
        if let Some(shadow) = sun_pass {
            draw_calls += shadow.draw_casters(
                self,
                &mut encoder,
                draws,
                &shadow_casters,
                first_shadow_instance,
                shadow_cell,
            );
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "sun shadow depth");
            }
            draw_calls += shadow.draw_far(self, &mut encoder, draws, &far);
            if let (Some(t), true) = (&mut timer, far.on()) {
                t.mark(&mut encoder, "sun cascade depth");
            }
        }
        // A scaled world draws in its own target, frame and depth, until the
        // upscale below; so does any world under FXAA (`world_scale.rs`).
        let fxaa = self.aa() == crate::Aa::Fxaa && !ab.skips("fxaa");
        // The map pass's own set under 4x MSAA (`msaa.rs`) or point lights
        // per pixel (`pixel_lights.rs`), taken out of the map meanwhile.
        let map_key = self.map_key();
        let mut map_set = (map_key != self.world.key)
            .then(|| self.world_sets.remove(&map_key))
            .flatten();
        let msaa_on = map_set.as_ref().is_some_and(|s| s.key.samples > 1);
        // The HDR world always draws in its own target, tone mapped at the end.
        let hdr = self.world.key.hdr;
        let world_target = ((width, height) != (frame_width, frame_height)
            || fxaa
            || hdr
            || msaa_on
            || slot.is_some()
            || ((particle_blur || reflect_setup.is_some())
                && !frame_texture
                    .usage()
                    .contains(wgpu::TextureUsages::COPY_SRC)))
        .then(|| {
            self.world_scale
                .target(&self.device, world_format, [width, height])
        });
        // [ours] A split view's bloom composite writes a second world target rather than
        // copying the frame first (`bloom.rs`); the passes after it draw there.
        let bloom_on = bloom && !ab.skips("bloom");
        let bloom_out = match (&world_target, slot) {
            (Some(t), Some(_)) if bloom_on && t.display_view().is_some() => {
                let out = self.world_scale.bloom_out(&self.device, world_format, t);
                self.bloom
                    .prepare_direct(&self.device, world_format, &t.texture);
                Some(out)
            }
            _ => None,
        };
        let frame_view = view.clone();
        let (frame_texture, view) = match &world_target {
            Some(t) => (&t.texture, t.view.clone()),
            None => (frame_texture, view),
        };
        let depth_view: &wgpu::TextureView = match (&world_target, external) {
            (Some(t), _) => &t.depth,
            (None, Some(t)) => &t.0.depth,
            (None, None) => &self.depth_view,
        };
        // The HDR world's plain view takes the display draws in the same pass.
        let water_view = self.world.display.filter(|_| !hdr).map(|format| {
            frame_texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(format),
                ..Default::default()
            })
        });
        if let (Some(setup), Some(wt)) = (&reflect_setup, &water_targets) {
            draw_calls += self.draw_water_reflection(
                &mut encoder,
                wt,
                setup,
                &sky_order,
                sky_solid_count,
                draws,
                clear,
                camera.position.y,
                ab.skips("sky"),
            );
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "water reflection");
            }
        }
        // The HDR world starts from the sky's back layers, blended as Medium does.
        let solid = &sky_order[..sky_solid_count];
        let back = match ab.skips("sky") {
            true => 0,
            false => self.sky_back_count(solid),
        };
        let sky_back = (back > 0).then(|| {
            self.world_scale
                .target(&self.device, self.format, [width, height])
        });
        if let Some(target) = &sky_back {
            draw_calls +=
                self.draw_sky_back(&mut encoder, target, solid, back, star_count, sky_clear);
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "sky");
            }
        }
        // The sky target already holds the clear; `sky_into` leaves out its black.
        let clear = match &sky_back {
            Some(_) => [0.0; 4],
            None => clear,
        };
        {
            // Under MSAA the map pass draws from the sky through the blend
            // pass in 4-sample targets with the 4-sample set (`msaa.rs`);
            // `single` keeps the world target the resolves write.
            let single = (frame_texture, view.clone(), depth_view);
            let ms = match msaa_on {
                true => self.msaa.as_mut().map(|s| {
                    s.target(
                        &self.device,
                        world_format,
                        self.world.display,
                        [width, height],
                    )
                }),
                false => None,
            };
            let mut single_set = map_set
                .take()
                .map(|set| std::mem::replace(&mut self.world, set));
            let (frame_texture, view, depth_view) = match &ms {
                Some(m) => (&m.texture, m.view.clone(), &m.depth),
                None => (frame_texture, view.clone(), depth_view),
            };
            let water_view = match &ms {
                Some(_) => self.world.display.filter(|_| !hdr).map(|format| {
                    frame_texture.create_view(&wgpu::TextureViewDescriptor {
                        format: Some(format),
                        ..Default::default()
                    })
                }),
                None => water_view,
            };
            let samples = if ms.is_some() { 4 } else { 1 };
            // Render pass shape from an earlier wgpu project's main.rs "Main Render Pass".
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("map pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0],
                            g: clear[1],
                            b: clear[2],
                            // The frame is opaque whatever the caller asks:
                            // no pipeline writes alpha (`FRAME_WRITES`), so
                            // this is the alpha every pixel keeps.
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            // Sky first: background domes and depth-tested object hulls. The
            // stars go after the base dome's shells (its mirror included) and
            // under the rest (a cloud deck covers them), as both ELFs order
            // the sky pass (`analysis/re-stars.md` §3).
            let star_slot = self.stars.slot.min(self.sky.len());
            let mut sky_fx_drawn = false;
            if let Some(sky) = &sky_back {
                self.world_scale
                    .sky_into(&self.device, &mut pass, sky, samples);
                draw_calls += 1;
            }
            if (sky_base > 0 || star_count > 0) && !ab.skips("sky") {
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                let mut bound = None;
                for (n, item) in sky_order[back..sky_solid_count]
                    .iter()
                    .map(|&slot| Some((slot, &self.sky[slot])))
                    .chain([None])
                    .enumerate()
                {
                    // The stars before the first shell left are in the back target.
                    let stars_due = back == 0 || n > 0;
                    if stars_due && item.map_or(self.sky.len(), |(i, _)| i) == star_slot {
                        draw_calls +=
                            self.draw_stars(&mut pass, &self.world.star_pipeline, star_count);
                        pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                        bound = None;
                    }
                    if !sky_fx_drawn && item.is_none_or(|(_, shell)| shell.depth) {
                        draw_calls += self.draw_particle_runs(
                            &mut pass,
                            &bolts.runs[..sky_particle_runs],
                            false,
                        );
                        sky_fx_drawn = true;
                        pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                        bound = None;
                    }
                    let Some((slot, shell)) = item else {
                        break;
                    };
                    let Some(mesh) = self.meshes.get(shell.mesh.0 as usize) else {
                        continue;
                    };
                    // Shells keep their authored order
                    // (a cloud deck composites over the dome, and an OPAQUE shell
                    // PAINTS over what is under it), so switch rather than sort.
                    let sky_idx = (
                        usize::from(shell.depth),
                        usize::from(shell.lit),
                        Self::sky_mode(shell).index(),
                    );
                    if bound != Some(sky_idx) {
                        pass.set_pipeline(
                            &self.world.sky_pipelines[sky_idx.0][sky_idx.1][sky_idx.2],
                        );
                        bound = Some(sky_idx);
                    }
                    pass.set_bind_group(1, self.tex_bg(shell.texture), &[]);
                    draw_mesh(&mut pass, mesh, slot as u32..slot as u32 + 1);
                    draw_calls += 1;
                }
            }
            if !sky_fx_drawn {
                draw_calls +=
                    self.draw_particle_runs(&mut pass, &bolts.runs[..sky_particle_runs], false);
            }
            mark(&mut timer, &mut pass, "sky");

            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_vertex_buffer(1, self.instance_buf.slice(..));

            // The map's fade is per MAP, not per draw: one bool for the whole
            // frame picks the `_fade` twin of every world pipeline below.
            let fade = self.lighting.far_fade.is_some();

            // Walk sorted order in runs of equal (layer, mesh, texture): one
            // instanced draw per run, and — because the layer leads the key —
            // at most six pipeline switches: Opaque → Mask → TerrainLayer →
            // FarSheet → Spec → Water → Speckle (`draw_key`), the skinned
            // opaque draws between Spec and Water.
            let mut run_start = 0;
            let mut bound_layer: Option<(DrawLayer, bool, bool)> = None;
            // The base terrain's runs (mesh, instances) for the terrain light
            // pass, which ends this pass once the terrain's layers are down
            // (before the first run past `TerrainLayer`) and resumes it.
            let mut terrain_runs: Vec<(usize, std::ops::Range<u32>)> = Vec::new();
            let mut lights_pending = terrain_light;
            let mut skin_pending = true;
            // The GPU timer's section of the runs being drawn (`run_section`).
            let mut section: Option<&'static str> = None;
            let mut water_display_active = false;
            let mut water_scene_copied = false;
            while run_start <= blend_base {
                let key = (run_start < blend_base).then(|| draw_key(&draws[order[run_start]]));
                let at_shadow = Some(run_start) == shadow_before;
                if lights_pending
                    && (at_shadow
                        || key.is_none_or(|k| k.0 > draw_key_layer(DrawLayer::TerrainLayer)))
                {
                    lights_pending = false;
                    if let Some(l) = section.take() {
                        mark(&mut timer, &mut pass, l);
                    }
                    drop(pass);
                    let src =
                        Self::msaa_copy_source(&mut encoder, ms.as_ref(), single.0, &single.1);
                    draw_calls += self.terrain_light_pass(
                        &mut encoder,
                        src,
                        &view,
                        depth_view,
                        &terrain_runs,
                    );
                    if let Some(t) = &mut timer {
                        t.mark(&mut encoder, "terrain lights");
                    }
                    pass = continue_pass(&mut encoder, &view, depth_view, "map pass, resumed");
                    pass.set_bind_group(0, &self.globals_bg, &[]);
                    pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                    bound_layer = None;
                    water_display_active = false;
                }
                if let Some(shadow) = sun_pass.filter(|_| at_shadow) {
                    if let Some(l) = section.take() {
                        mark(&mut timer, &mut pass, l);
                    }
                    drop(pass);
                    let sampled = self.msaa_depth_source(&mut encoder, ms.as_ref(), single.2);
                    draw_calls += shadow.composite(
                        self,
                        &mut encoder,
                        frame_texture,
                        depth_view,
                        sampled,
                        shadow_cell,
                    );
                    pass = continue_pass(&mut encoder, &view, depth_view, "after sun shadows");
                    mark(&mut timer, &mut pass, "sun shadow composite");
                    pass.set_bind_group(0, &self.globals_bg, &[]);
                    pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                    bound_layer = None;
                    water_display_active = false;
                }
                // The skinned opaque draws, one call each with its palette,
                // and their specular passes: before the first water run (or
                // at the end of the runs, on a map with no water), as both
                // PS2s draw them — an opaque model segment is bucket 5, the
                // near flat water bucket 8 (BF1) / 7 (BF2), kicked in
                // ascending order, and the water blends over what is down
                // with Z test AND Z write (`analysis/re-water.md` §9.1,
                // `[O]`; card WADE). Drawn after it, a wading soldier failed
                // the water's depth below the surface and ended at the belt.
                if skin_pending && skinned_go_before(key.map(|k| k.0)) {
                    skin_pending = false;
                    if let Some(l) = section.take() {
                        mark(&mut timer, &mut pass, l);
                    }
                    if water_display_active {
                        drop(pass);
                        pass =
                            continue_pass(&mut encoder, &view, depth_view, "after terrain layers");
                        pass.set_bind_group(0, &self.globals_bg, &[]);
                        water_display_active = false;
                    }
                    if !skin_opaque.is_empty() && !ab.skips("soldiers") {
                        pass.set_pipeline(match (fade, ab.discard) {
                            (false, false) => &self.world.no_discard.skinned,
                            (true, false) => &self.world.no_discard.fade_skinned,
                            (false, true) => &self.world.skinned_pipeline,
                            (true, true) => &self.world.fade_skinned_pipeline,
                        });
                        pass.set_vertex_buffer(1, self.skinned_instance_buf.slice(..));
                        for &i in &skin_opaque {
                            self.draw_skinned(&mut pass, &skinned[i], i, palette_slots[i]);
                            draw_calls += 1;
                        }
                    }
                    mark(&mut timer, &mut pass, "soldiers");
                    // Their specular passes, added over them before anything
                    // composites: the disc draws a segment's pass right
                    // after its base (`analysis/re-specular-pass.md` §7,
                    // `[O]`), and every spec segment the side bake writes is
                    // an opaque one (BF2 skips 0x04, `bake::spec`; no BF1
                    // side segment carries 0x04 and 0x20 together).
                    // `draw_skinned` binds each draw's palette.
                    if let (Some(spec_bg), false) = (&self.spec_bg, skin_spec.is_empty()) {
                        pass.set_pipeline(&self.world.spec_skinned_pipeline);
                        pass.set_bind_group(3, spec_bg, &[]);
                        pass.set_vertex_buffer(1, self.skinned_instance_buf.slice(..));
                        for &i in &skin_spec {
                            self.draw_skinned(&mut pass, &skinned[i], i, palette_slots[i]);
                            draw_calls += 1;
                        }
                    }
                    mark(&mut timer, &mut pass, "soldiers spec");
                    // BF1 bucket 6: all opaque geometry is down, water is not.
                    if !use_sun_shadow && !self.shadows.is_empty() {
                        drop(pass);
                        draw_calls +=
                            self.shadows
                                .draw(&mut encoder, frame_texture, &view, depth_view);
                        pass =
                            continue_pass(&mut encoder, &view, depth_view, "after vehicle shadows");
                        mark(&mut timer, &mut pass, "vehicle shadows");
                        pass.set_bind_group(0, &self.globals_bg, &[]);
                    }
                    // Back to the world's instances for the water runs.
                    pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                    bound_layer = None;
                }
                if key.is_none() {
                    break;
                }
                let mut run_end = run_start + 1;
                let run_key = runs_key(&draws[order[run_start]], sorts[order[run_start]]).0;
                while run_end < blend_base
                    && Some(run_end) != shadow_before
                    && runs_key(&draws[order[run_end]], sorts[order[run_end]]).0 == run_key
                {
                    run_end += 1;
                }

                let d = &draws[order[run_start]];
                let is_water_normal =
                    d.layer == DrawLayer::Water && d.light == LightPath::WaterNormal;
                let water_display = water_view.is_some()
                    && matches!(
                        d.layer,
                        DrawLayer::TerrainLayer | DrawLayer::Water | DrawLayer::Speckle
                    );
                let need_refract_copy =
                    is_water_normal && !water_scene_copied && water_targets.is_some();
                let need_depth_copy =
                    d.layer == DrawLayer::Water && Self::water_hi_needs_copy(water_hi.as_ref());
                if water_display != water_display_active || need_refract_copy || need_depth_copy {
                    if let Some(l) = section.take() {
                        mark(&mut timer, &mut pass, l);
                    }
                    drop(pass);
                    if let Some(hi) = water_hi.as_mut().filter(|_| need_depth_copy) {
                        if self.water_hi_copy(&mut encoder, hi, depth_view) {
                            if let Some(t) = &mut timer {
                                t.mark(&mut encoder, "water depth copy");
                            }
                        }
                    }
                    if need_refract_copy {
                        if let Some(wt) = &water_targets {
                            let src = Self::msaa_copy_source(
                                &mut encoder,
                                ms.as_ref(),
                                single.0,
                                &single.1,
                            );
                            encoder.copy_texture_to_texture(
                                src.as_image_copy(),
                                wt.scene_tex.as_image_copy(),
                                wgpu::Extent3d {
                                    width,
                                    height,
                                    depth_or_array_layers: 1,
                                },
                            );
                        }
                        water_scene_copied = true;
                    }
                    pass = continue_pass(
                        &mut encoder,
                        if water_display {
                            water_view.as_ref().unwrap()
                        } else {
                            &view
                        },
                        depth_view,
                        "water colour transition",
                    );
                    pass.set_bind_group(0, &self.globals_bg, &[]);
                    pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                    bound_layer = None;
                    water_display_active = water_display;
                }
                let may_discard = sorts[order[run_start]].may_discard;
                let run = run_section(d);
                if ab.skips(run) {
                    run_start = run_end;
                    continue;
                }
                if section != Some(run) {
                    if let Some(l) = section.replace(run) {
                        mark(&mut timer, &mut pass, l);
                    }
                }
                if terrain_light
                    && d.light == LightPath::Terrain
                    && d.layer != DrawLayer::TerrainLayer
                {
                    terrain_runs.push((
                        d.mesh.0 as usize,
                        (sky_base + run_start) as u32..(sky_base + run_end) as u32,
                    ));
                }
                if d.layer == DrawLayer::Spec {
                    // The specular pass: skipped without a table; else its
                    // additive pipeline, the palette at offset 0 (unread) and
                    // the table at group 3 — see `specular.rs`.
                    let Some(spec_bg) = &self.spec_bg else {
                        run_start = run_end;
                        continue;
                    };
                    if bound_layer.map(|b| b.0) != Some(DrawLayer::Spec) {
                        pass.set_pipeline(&self.world.spec_pipeline);
                        pass.set_bind_group(2, &self.palette_bg, &[0]);
                        pass.set_bind_group(3, spec_bg, &[]);
                        bound_layer = Some((DrawLayer::Spec, false, may_discard));
                    }
                } else if bound_layer != Some((d.layer, is_water_normal, may_discard)) {
                    let hi_normal = water_hi.as_ref().and_then(|h| h.normal(samples));
                    if let (true, Some((pipe, group))) = (is_water_normal, hi_normal) {
                        pass.set_pipeline(pipe);
                        pass.set_bind_group(2, &self.palette_bg, &[0]);
                        pass.set_bind_group(3, group, &[]);
                    } else if is_water_normal {
                        if let Some(wt) = &water_targets {
                            let water = self.water_reflect.pipeline_for(&self.device, samples, hdr);
                            pass.set_pipeline(water);
                            pass.set_bind_group(2, &self.palette_bg, &[0]);
                            pass.set_bind_group(3, &wt.bg, &[]);
                        }
                    } else if let (DrawLayer::Water, Some(hi)) = (d.layer, &water_hi) {
                        pass.set_pipeline(hi.flat(samples, may_discard));
                    } else {
                        let clean = &self.world.no_discard;
                        pass.set_pipeline(match (d.layer, fade) {
                            (DrawLayer::Water, _) if !may_discard => &clean.water,
                            (DrawLayer::TerrainLayer, _) if !may_discard => &clean.terrain_layer,
                            (DrawLayer::Mask, false) if !may_discard => &clean.mask,
                            (DrawLayer::Mask, true) if !may_discard => &clean.fade_mask,
                            (DrawLayer::Opaque, false) if !may_discard => &clean.opaque,
                            (DrawLayer::Opaque, true) if !may_discard => &clean.fade,
                            // The water pass carries its own fade (see
                            // `water_pipeline`), so it takes the same pipeline
                            // either way.
                            (DrawLayer::Water, _) => &self.world.water_pipeline,
                            // Additive, faded in its own entry point like the
                            // water it lies on (see `speckle_pipeline`).
                            (DrawLayer::Speckle, _) => &self.world.speckle_pipeline,
                            // No fade twin: no sheet is drawn on a fade map.
                            (DrawLayer::FarSheet, _) => &self.world.far_sheet_pipeline,
                            // Folds the fade in its own entry point.
                            (DrawLayer::TerrainLayer, _) => &self.world.terrain_layer_pipeline,
                            (DrawLayer::Spec, _) => unreachable!("bound above"),
                            (DrawLayer::Overlay, _) => unreachable!("bound in overlay pass"),
                            (DrawLayer::Mask, false) => &self.world.mask_pipeline,
                            (DrawLayer::Mask, true) => &self.world.fade_mask_pipeline,
                            (_, false) => &self.world.pipeline,
                            (_, true) => &self.world.fade_pipeline,
                        });
                    }
                    bound_layer = Some((d.layer, is_water_normal, may_discard));
                }
                // Enhanced flat water: the foam layer's group absorbs nothing.
                if let (DrawLayer::Water, false, Some(hi)) = (d.layer, is_water_normal, &water_hi) {
                    pass.set_bind_group(2, hi.flat_group(self.is_water_foam(d.texture)), &[]);
                }
                pass.set_bind_group(1, self.tex_bg(d.texture), &[]);
                draw_mesh(
                    &mut pass,
                    &self.meshes[d.mesh.0 as usize],
                    (sky_base + run_start) as u32..(sky_base + run_end) as u32,
                );
                draw_calls += 1;

                run_start = run_end;
            }
            if let Some(l) = section.take() {
                mark(&mut timer, &mut pass, l);
            }
            if water_display_active {
                drop(pass);
                pass = continue_pass(&mut encoder, &view, depth_view, "after water");
            }

            // The grass patches (queue FOLGG) and then the leaf patches (card
            // LEAF): after every opaque draw, before the blend pass, each run
            // one instanced draw of its class's sprite buffer.
            if let (false, Some((vbuf, _)), Some((ibuf, _))) = (
                grass.runs.is_empty() || ab.skips("grass"),
                &self.grass.vertex_buf,
                &self.grass.instance_buf,
            ) {
                if let Some(display_view) = &water_view {
                    drop(pass);
                    pass = continue_pass(
                        &mut encoder,
                        display_view,
                        depth_view,
                        "grass display colour",
                    );
                }
                pass.set_pipeline(&self.world.grass_pipeline);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_vertex_buffer(0, vbuf.slice(..));
                pass.set_vertex_buffer(1, ibuf.slice(..));
                for run in &grass.runs {
                    pass.set_bind_group(1, self.tex_bg(run.texture), &[]);
                    pass.draw(run.vertices.clone(), run.instances.clone());
                    draw_calls += 1;
                }
                if water_view.is_some() {
                    drop(pass);
                    pass = continue_pass(
                        &mut encoder,
                        &view,
                        depth_view,
                        "after grass display colour",
                    );
                    pass.set_bind_group(0, &self.globals_bg, &[]);
                }
            }
            mark(&mut timer, &mut pass, "grass");

            // The blend pass: after every opaque draw, far to near, one at a
            // time — the world's blended draws (their instances sit at
            // blend_base.. of the instance buffer, in this order) and the
            // skinned ones where their distance puts them. Passing from one
            // kind to the other rebinds the pipeline and the instance buffer.
            let mut world_slot = blend_base;
            let mut bound_skinned: Option<(bool, bool, bool)> = None;
            if !ab.skips("sky") {
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                for &slot in &sky_order[sky_solid_count..] {
                    let pipeline = &self.world.sky_pipelines[1][usize::from(self.sky[slot].lit)][1];
                    draw_calls += self.draw_sky_slot(&mut pass, slot, pipeline);
                }
            }
            for &b in blended.iter().filter(|_| !ab.skips("blend")) {
                let skin = matches!(b, Blended::Skinned(_));
                let additive = matches!(b, Blended::World(i) if draws[i].additive);
                let fading = fade || matches!(b, Blended::World(i) if draws[i].fade.is_some());
                if bound_skinned != Some((skin, fading, additive)) {
                    pass.set_pipeline(match (skin, fading, additive) {
                        (false, false, true) => &self.world.additive_blend_pipeline,
                        (false, true, true) => &self.world.fade_additive_blend_pipeline,
                        (false, false, false) => &self.world.blend_pipeline,
                        (false, true, false) => &self.world.fade_blend_pipeline,
                        (true, false, _) => &self.world.skinned_blend_pipeline,
                        (true, true, _) => &self.world.fade_skinned_blend_pipeline,
                    });
                    pass.set_bind_group(0, &self.globals_bg, &[]);
                    pass.set_vertex_buffer(
                        1,
                        if skin {
                            self.skinned_instance_buf.slice(..)
                        } else {
                            self.instance_buf.slice(..)
                        },
                    );
                    bound_skinned = Some((skin, fading, additive));
                }
                match b {
                    Blended::World(i) => {
                        debug_assert_eq!(order[world_slot], i);
                        let d = &draws[i];
                        let inst = (sky_base + world_slot) as u32;
                        world_slot += 1;
                        pass.set_bind_group(1, self.tex_bg(d.texture), &[]);
                        draw_mesh(&mut pass, &self.meshes[d.mesh.0 as usize], inst..inst + 1);
                    }
                    Blended::Skinned(i) => {
                        self.draw_skinned(&mut pass, &skinned[i], i, palette_slots[i])
                    }
                }
                draw_calls += 1;
            }
            mark(&mut timer, &mut pass, "blend");

            // MSAA ends here: colour and depth resolve into the world target
            // and the rest of the frame draws one sample (`msaa.rs`).
            if let (Some(m), Some(set)) = (&ms, single_set.take_if(|_| ms.is_some())) {
                drop(pass);
                Self::msaa_copy_source(&mut encoder, Some(m), single.0, &single.1);
                self.msaa_depth_source(&mut encoder, Some(m), single.2);
                put_back(&mut self.world, &mut self.world_sets, map_key, Some(set));
                if let Some(t) = &mut timer {
                    t.mark(&mut encoder, "msaa resolve");
                }
                pass = continue_pass(&mut encoder, &single.1, single.2, "after msaa resolve");
            }
            // Point lights per pixel at 1 sample: the frame's set back.
            put_back(&mut self.world, &mut self.world_sets, map_key, single_set);
            let (view, depth_view) = (single.1, single.2);
            if ao_on {
                drop(pass);
                let (enc, eye) = (&mut encoder, scene_camera.position);
                crate::ssao::pass(
                    fields!(self),
                    enc,
                    ao,
                    depth_view,
                    view_proj,
                    eye,
                    &mut timer,
                );
                pass = continue_pass(&mut encoder, &view, depth_view, "after ssao");
            }

            // The energy shell (`energy_dome.rs`): after the blend pass and
            // before the bolts and particles, in a pass of its own that reads
            // the scene's depth.
            if dome_on {
                drop(pass);
                draw_calls += self.energy_dome_pass(&mut encoder, &view, depth_view);
                pass = continue_pass(&mut encoder, &view, depth_view, "after energy dome");
                mark(&mut timer, &mut pass, "dome");
            }

            // The laser bolts (card FXB) and the particles (card FXP2):
            // after the blend pass, far to near, each bolt's core (NORMAL)
            // then its glow (ADDITIVE), each particle by its blend.
            if self.world.particle_display.is_none() && !ab.skips("bolts+particles") {
                let (runs, pass) = (&bolts.runs[sky_particle_runs..], pass.forget_lifetime());
                let views = [&view, depth_view];
                let (mut pass, calls) =
                    self.draw_particles(&mut encoder, Some(pass), views, runs, false, bolts.soft);
                draw_calls += calls;
                mark(&mut timer, &mut pass, "bolts+particles");
            }
        }
        if let (Some(display), false) = (
            &self.world.particle_display,
            bolts.runs.is_empty() || ab.skips("bolts+particles"),
        ) {
            let display_view = frame_texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(display.format),
                ..Default::default()
            });
            let runs = &bolts.runs[sky_particle_runs..];
            let views = [&display_view, depth_view];
            let (mut pass, calls) =
                self.draw_particles(&mut encoder, None, views, runs, true, bolts.soft);
            draw_calls += calls;
            mark(&mut timer, &mut pass, "bolts+particles");
        }
        // The particle blur and the sun flare draw in display values. A world
        // or external target carries that view (the HDR world its plain
        // view), and a surface where the backend allows; without it both are
        // left out rather than making an illegal view.
        let frame_display_view = match world_target.as_ref().or(external.map(|t| &t.0)) {
            Some(t) => t.display_view(),
            None => display_view_allowed(self.format, self.display_view_format()).then(|| {
                frame_texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(self.format.remove_srgb_suffix()),
                    ..Default::default()
                })
            }),
        };
        if let (true, Some(frame_display_view)) = (particle_blur, &frame_display_view) {
            let mut pass = self.particle_blur.pass(
                &mut encoder,
                frame_texture,
                frame_display_view,
                depth_view,
            );
            draw_calls += 1;
            pass.set_bind_group(0, &self.globals_bg, &[]);
            let characters = !skin_opaque.is_empty() && !ab.skips("soldiers");
            if characters {
                pass.set_stencil_reference(1);
                pass.set_pipeline(&self.world.heat_character_mask);
                pass.set_vertex_buffer(1, self.skinned_instance_buf.slice(..));
                for &i in &skin_opaque {
                    self.draw_skinned(&mut pass, &skinned[i], i, palette_slots[i]);
                    draw_calls += 1;
                }
            }
            pass.set_vertex_buffer(0, self.bolts.vertex_buf.as_ref().unwrap().0.slice(..));
            for over_character in [false, true].into_iter().take(1 + usize::from(characters)) {
                self.particle_blur.bind_composite(&mut pass, over_character);
                for (texture, vertices) in &bolts.blur_runs {
                    pass.set_bind_group(1, self.tex_bg(Some(*texture)), &[]);
                    pass.draw(vertices.clone(), 0..1);
                    draw_calls += 1;
                }
            }
            drop(pass);
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "particle blur");
            }
        }
        if bloom_on {
            draw_calls += self.bloom_gather_pass(
                &mut encoder,
                depth_view,
                bloom_gather::GatherList {
                    draws,
                    order: &order,
                    sky_order: &sky_order,
                    sky_base,
                    runs: &bolts.runs,
                },
                ab.skips("sky"),
                &mut timer,
            );
            draw_calls += self.sun_flare_pass(
                &mut encoder,
                self.bloom_gather_view(),
                depth_view,
                camera,
                width,
                height,
                true,
                projection,
            );
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "bloom flare");
            }
            draw_calls += self.bloom_pass(
                &mut encoder,
                frame_texture,
                &view,
                bloom_out.as_ref().map(|o| &o.view),
                &mut timer,
            );
        }
        // A split view carries on in the bloom's own target.
        let (frame_texture, view, frame_display_view, world_target) = match &bloom_out {
            Some(o) => (&o.texture, o.view.clone(), o.display_view(), Some(o)),
            None => (
                frame_texture,
                view,
                frame_display_view,
                world_target.as_ref(),
            ),
        };
        if let Some(frame_display_view) = &frame_display_view {
            draw_calls += self.sun_flare_pass(
                &mut encoder,
                frame_display_view,
                depth_view,
                camera,
                width,
                height,
                false,
                projection,
            );
        }
        // The frame filter lifts the finished 3D frame, before the overlay
        // (the PS2 draws its HUD after it, `analysis/re-glow.md` §3.3).
        if filter && !ab.skips("filter") {
            draw_calls += self.filter_pass(&mut encoder, frame_texture, &view);
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "filter");
            }
        }
        if softness && !ab.skips("softness") {
            draw_calls += self.softness_pass(&mut encoder, frame_texture, &view);
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "softness");
            }
        }
        // PC BF2's underwater tint over the finished 3D frame, before the
        // world overlays and the HUD (`underwater.rs`). Its place against the
        // first-person model is PROVISIONAL, trace: the PC render-object
        // order of vtable 0x7daacc against the weapon's draw.
        if self.underwater.tint.is_some() && !ab.skips("underwater") {
            let display = frame_display_view.as_ref();
            draw_calls += self.underwater_pass(
                &mut encoder,
                display.unwrap_or(&view),
                display.is_some(),
                view_proj,
                [width, height],
            );
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "underwater");
            }
        }
        if !overlays.is_empty() && !ab.skips("blend") {
            let mut pass = continue_pass(&mut encoder, &view, depth_view, "world overlays");
            pass.set_pipeline(&self.world.overlay_pipeline);
            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_vertex_buffer(1, self.instance_buf.slice(..));
            for (slot, &i) in overlays.iter().enumerate() {
                let d = &draws[i];
                pass.set_bind_group(1, self.tex_bg(d.texture), &[]);
                let inst = (sky_base + overlay_base + slot) as u32;
                draw_mesh(&mut pass, &self.meshes[d.mesh.0 as usize], inst..inst + 1);
                draw_calls += 1;
            }
            mark(&mut timer, &mut pass, "overlays");
        }
        if let Some(t) = &world_target {
            let (rect, tm) = (slot.map(|s| s.rect), &mut timer);
            let label = self.present_world(&mut encoder, t, &frame_view, rect, first, fxaa, ab, tm);
            draw_calls += 1;
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, label);
            }
        }
        self.frame_stats = FrameStats {
            draw_calls,
            culled,
            submitted: (draws.len() as u32).saturating_sub(culled),
        };
        if let Some(overlay) = overlay {
            overlay(
                &self.device,
                &self.queue,
                &mut encoder,
                &frame_view,
                [frame_width, frame_height],
            );
            if let Some(t) = &mut timer {
                t.mark(&mut encoder, "hud");
            }
        }
        if let Some(t) = &mut timer {
            t.resolve(&mut encoder);
        }
        self.queue.submit([encoder.finish()]);
        if clear_shadows {
            self.shadows.clear();
        }
        if let Some(mut t) = timer {
            t.submitted(ends_present);
            self.gpu_timer = Some(t);
        }
        // Not the last split view: keep the image for the next one.
        let frame = match frame {
            Some(f) if slot.is_some_and(|s| !s.last) => {
                self.held_frame = Some((f, frame_view.clone()));
                None
            }
            other => other,
        };
        if let Some(frame) = frame {
            self.present_window(frame);
        }
        self.particles.scratch = bolts;
        self.particles.scratch_extra = extra;
        Ok(())
    }
}
