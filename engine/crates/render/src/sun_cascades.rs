//! Sun shadow cascades on High and Ultra (issue #198, GRAPHICS_TIERS.md P5).
//!
//! Cascade 0 is the camera-local map of `sun_shadow.rs`, drawn as before.
//! High adds one far cascade, Ultra two ([`far_cascades`]). Each far map is
//! kept per view and redrawn every other frame (views and cascades take
//! turns), or at once when it no longer fits the view: the eye moved, the
//! sun turned, the view was not drawn. Between redraws the composite reads
//! the kept map with the light clip it was drawn with, so the two always
//! agree.
//!
//! The far casters come from the walk over the draws that already picks the
//! near casters: one more frustum test per near-caster candidate, only on a
//! frame that redraws a far map. No second walk and no list on other frames.
//!
//! The composite (`sun_cascades.wgsl`, `fs_cascades`) picks the cascade by
//! distance from the eye ([`cascade_pick`]), filters with a PCF kernel
//! ([`crate::Look::shadow_pcf`]) and pushes each receiver along its surface
//! normal (from its screen derivatives) by a few texels of its cascade, so a lit
//! plane does not shadow itself. Medium (one cascade, one tap) draws through
//! `sun_shadow.wgsl` as before; this module then builds nothing.

use crate::bindings;
use crate::frustum::Frustum;
use crate::mesh::Instance;
use crate::sun_shadow::{Receivers, ShadowMap, SunShadow};
use crate::{DrawCmd, PassKey, Renderer};
use glam::{Mat4, Vec3};

/// One cascade past the near map: its map's edge in texels, and how far
/// from the eye its band reaches (metres).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Far {
    pub size: u32,
    pub reach: f32,
}

// OURS PROVISIONAL (issue #198 plan): High's far cascade, 2048 texels to
// 120 m (11.7 cm texels). measure: tier:high against tier:high~csm:1 GPU and
// main-thread CPU on kas2 XL, 1 and 4 views, on the couch PC (780M).
const HIGH: [Far; 1] = [Far {
    size: 2048,
    reach: 120.0,
}];
// OURS PROVISIONAL: Ultra's two, 2048 to 90 m and 2048 to 250 m (8.8 and
// 24 cm texels). measure: tier:ultra against tier:ultra~csm:2 on the
// desktop at 1440p, and a look at long shadows on a wide map.
const ULTRA: [Far; 2] = [
    Far {
        size: 2048,
        reach: 90.0,
    },
    Far {
        size: 2048,
        reach: 250.0,
    },
];

/// The far cascades of a look with `count` cascades (1 to 3).
pub(crate) fn far_cascades(count: u8) -> &'static [Far] {
    match count {
        0 | 1 => &[],
        2 => &HIGH,
        _ => &ULTRA,
    }
}

/// Where the near map's band ends: Medium's fade end.
pub(crate) const NEAR_REACH: f32 = crate::sun_shadow::FADE_END;
// OURS PROVISIONAL: the next cascade takes over over the last 10 % of a
// band. measure: a look at the seam on a long slope at High.
const OVERLAP: f32 = 0.1;
/// The last cascade fades out over the same share of its band as the near
/// map does on Medium (24 to 31 m).
const LAST_FADE: f32 =
    (crate::sun_shadow::FADE_END - crate::sun_shadow::FADE_START) / crate::sun_shadow::FADE_END;
// OURS PROVISIONAL: casters up to this far toward the sun from a receiver
// (the near map's 0.75 of 192 m). measure: a tall cliff's shadow at Ultra.
const CASTER_REACH: f32 = 144.0;
// OURS PROVISIONAL: a kept far map is redrawn at once when the eye has moved
// this share of its reach since. measure: a fast fly-by at High.
const MOVE_LIMIT: f32 = 0.02;
// OURS PROVISIONAL: the receiver moves along its normal by this many texels
// past the kernel's radius. measure: the acne test plane at grazing sun.
const NORMAL_TEXELS: f32 = 1.0;

/// Band ends of a look's cascades, nearest first, metres from the eye.
pub(crate) fn splits(count: u8) -> Vec<f32> {
    std::iter::once(NEAR_REACH)
        .chain(far_cascades(count).iter().map(|f| f.reach))
        .collect()
}

/// Which cascade shades a receiver `distance` metres from the eye
/// ([`cascade_pick`]): `cascade`, and the share `next` of what follows it
/// (the next cascade, or no shadow past the last).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pick {
    pub cascade: usize,
    pub next: f32,
}

/// The CPU twin of `fs_cascades`'s pick: the first band that holds the
/// distance; over its last [`OVERLAP`] the next cascade takes over
/// linearly, over the last band's last [`LAST_FADE`] the shadow fades out
/// (smoothstep). `None` past the last band.
#[cfg(test)]
pub(crate) fn cascade_pick(distance: f32, splits: &[f32]) -> Option<Pick> {
    let cascade = splits.iter().position(|&end| distance < end)?;
    let end = splits[cascade];
    let last = cascade + 1 == splits.len();
    let start = end * (1.0 - if last { LAST_FADE } else { OVERLAP });
    let next = if distance <= start {
        0.0
    } else if last {
        let t = ((distance - start) / (end - start)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    } else {
        (distance - start) / (end - start)
    };
    Some(Pick { cascade, next })
}

/// The light-space origin of a map at `texels_per_metre` for an eye at
/// `eye`: the eye under the light's rotation, x and y snapped to whole
/// texels, so a still scene keeps its texel grid as the eye moves.
pub(crate) fn snapped_origin(rotation: Mat4, eye: Vec3, texels_per_metre: f32) -> Vec3 {
    let mut anchor = rotation.transform_point3(eye);
    anchor.x = (anchor.x * texels_per_metre).round() / texels_per_metre;
    anchor.y = (anchor.y * texels_per_metre).round() / texels_per_metre;
    anchor
}

/// The light's rotation for a sun travelling along `direction`.
pub(crate) fn light_rotation(direction: Vec3) -> Mat4 {
    let up = if direction.y.abs() > 0.95 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    Mat4::look_to_rh(Vec3::ZERO, direction, up)
}

/// The light's clip for a square map of `size` texels, `half_span` metres
/// either side of the eye, `depth` metres deep with the eye `eye_depth`
/// metres in from the sun's side; its origin on whole texels.
pub(crate) fn light_clip(
    eye: Vec3,
    direction: Vec3,
    size: u32,
    half_span: f32,
    depth: f32,
    eye_depth: f32,
) -> Mat4 {
    let rotation = light_rotation(direction);
    let texels_per_metre = size as f32 / (2.0 * half_span);
    let anchor = snapped_origin(rotation, eye, texels_per_metre);
    let view = Mat4::from_translation(-anchor - Vec3::Z * eye_depth) * rotation;
    let projection =
        Mat4::orthographic_rh(-half_span, half_span, -half_span, half_span, 0.0, depth);
    projection * view
}

/// A far cascade's depth: receivers a reach either side of the eye and
/// casters [`CASTER_REACH`] beyond them toward the sun.
fn far_depth(f: Far) -> (f32, f32) {
    (2.0 * f.reach + CASTER_REACH, f.reach + CASTER_REACH)
}

fn far_clip(eye: Vec3, sun: Vec3, f: Far) -> Mat4 {
    let (depth, eye_depth) = far_depth(f);
    light_clip(eye, sun, f.size, f.reach, depth, eye_depth)
}

/// Texel edge of a cascade's map in metres.
fn texel(size: u32, half_span: f32) -> f32 {
    2.0 * half_span / size as f32
}

/// The cascade composite's uniform (`Cascades` in `sun_cascades.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CascadeView {
    far_clip: [[[f32; 4]; 4]; 2],
    reach: [f32; 4],
    bias: [f32; 4],
    offset: [f32; 4],
    shape: [f32; 4],
}

/// What the cascade path builds once, the first time a look asks for it.
pub(crate) struct Kit {
    shader: wgpu::ShaderModule,
    group_layout: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    uniform: wgpu::Buffer,
    /// The far casters' vertex uniform and its group, one per far cascade.
    far_uniform: [wgpu::Buffer; 2],
    far_camera: [wgpu::BindGroup; 2],
    receivers: Receivers,
    receivers_ms: std::sync::OnceLock<Receivers>,
    /// Into the HDR world (`hdr.rs`) at 1 and 4 samples, built on first use.
    receivers_hdr: [std::sync::OnceLock<Receivers>; 2],
}

impl Kit {
    /// The receivers into the HDR world at `samples`.
    pub(crate) fn receivers_hdr(&self, device: &wgpu::Device, samples: u32) -> &Receivers {
        self.receivers_hdr[usize::from(samples > 1)].get_or_init(|| {
            let key = PassKey::single(device, crate::tonemap::HDR_FORMAT).with_samples(samples);
            Receivers::build_named(
                device,
                &self.shader,
                &self.layout,
                key,
                "sun cascade composite",
                "fs_cascades",
            )
        })
    }

    fn new(device: &wgpu::Device, s: &SunShadow) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sun shadow cascades"),
            source: wgpu::ShaderSource::Wgsl(
                [
                    include_str!("sun_shadow.wgsl"),
                    include_str!("sun_cascades.wgsl"),
                ]
                .join("\n")
                .into(),
            ),
        });
        let depth_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun cascade receiver"),
            entries: &[
                bindings::uniform_layout(0, wgpu::ShaderStages::VERTEX_FRAGMENT, false, None),
                depth_entry(1),
                depth_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                bindings::uniform_layout(4, wgpu::ShaderStages::FRAGMENT, false, None),
                depth_entry(5),
                depth_entry(6),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sun cascade receiver"),
            bind_group_layouts: &[&group_layout],
            push_constant_ranges: &[],
        });
        let uniform = crate::resources::buffer(
            device,
            "sun cascades",
            std::mem::size_of::<CascadeView>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let far_uniform = [0, 1].map(|_| {
            crate::resources::buffer(
                device,
                "sun cascade caster view",
                s.view_bytes(),
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            )
        });
        let far_camera = [0, 1].map(|c| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sun cascade caster view"),
                layout: s.camera_layout(),
                entries: &[bindings::entire_buffer(0, &far_uniform[c])],
            })
        });
        let key = PassKey::single(device, s.display_format());
        let receivers = Receivers::build_named(
            device,
            &shader,
            &layout,
            key,
            "sun cascade composite",
            "fs_cascades",
        );
        Self {
            shader,
            group_layout,
            layout,
            uniform,
            far_uniform,
            far_camera,
            receivers,
            receivers_ms: std::sync::OnceLock::new(),
            receivers_hdr: Default::default(),
        }
    }

    pub(crate) fn receivers(
        &self,
        device: &wgpu::Device,
        s: &SunShadow,
        samples: u32,
    ) -> &Receivers {
        if samples == 1 {
            return &self.receivers;
        }
        self.receivers_ms.get_or_init(|| {
            let key = PassKey::single(device, s.display_format()).with_samples(samples);
            Receivers::build_named(
                device,
                &self.shader,
                &self.layout,
                key,
                "sun cascade composite",
                "fs_cascades",
            )
        })
    }
}

/// A far map as last drawn: what it was drawn for.
#[derive(Debug, Clone, Copy)]
struct Kept {
    clip: Mat4,
    frame: u64,
    eye: Vec3,
    sun: Vec3,
    far: Far,
}

/// One view's far maps.
#[derive(Default)]
struct FarView {
    maps: Vec<ShadowMap>,
    kept: Vec<Option<Kept>>,
}

/// The cascade state a [`SunShadow`] carries.
#[derive(Default)]
pub(crate) struct CascadeState {
    kit: Option<Kit>,
    /// Frames drawn with cascades on (counted at a present's first view) and
    /// the view now being drawn within it.
    frame: u64,
    view: usize,
    /// The look's cascade count and PCF width as last planned.
    cascades: u8,
    pcf: u8,
    views: Vec<FarView>,
}

/// Whether a kept map must be redrawn this frame: none kept, another
/// layout or sun, a view not drawn last frame, an eye past
/// [`MOVE_LIMIT`], or its turn (every other frame, views and cascades
/// alternating).
fn due(kept: Option<&Kept>, far: Far, eye: Vec3, sun: Vec3, frame: u64, turn: usize) -> bool {
    let Some(k) = kept else {
        return true;
    };
    k.far != far
        || k.sun != sun
        || frame > k.frame + 2
        || k.eye.distance(eye) > MOVE_LIMIT * far.reach
        || (frame + turn as u64).is_multiple_of(2)
}

impl CascadeState {
    /// Whether the composite draws through the cascade path.
    pub(crate) fn on(&self) -> bool {
        self.cascades > 1 || self.pcf > 1
    }

    pub(crate) fn kit(&self) -> Option<&Kit> {
        self.kit.as_ref().filter(|_| self.on())
    }

    /// The composite's group: the near group's four bindings, the cascade
    /// uniform and this view's far maps (the near map again where a slot
    /// has none).
    pub(crate) fn group(
        &self,
        device: &wgpu::Device,
        s: &SunShadow,
        scene_depth: &wgpu::TextureView,
        near: &wgpu::TextureView,
    ) -> Option<wgpu::BindGroup> {
        let kit = self.kit()?;
        let maps = self.views.get(self.view).map_or(&[][..], |v| &v.maps[..]);
        let far = |i: usize| maps.get(i).map_or(near, |m| &m.depth);
        Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sun cascade receiver"),
            layout: &kit.group_layout,
            entries: &[
                bindings::entire_buffer(0, s.uniform()),
                bindings::texture_view(1, scene_depth),
                bindings::texture_view(2, near),
                bindings::sampler(3, s.compare()),
                bindings::entire_buffer(4, &kit.uniform),
                bindings::texture_view(5, far(0)),
                bindings::texture_view(6, far(1)),
            ],
        }))
    }
}

/// One far map to redraw this frame and the casters its frustum takes.
pub(crate) struct FarJob {
    cascade: usize,
    frustum: Frustum,
    casters: Vec<usize>,
}

/// This view's far work ([`Renderer::plan_cascades`]).
#[derive(Default)]
pub(crate) struct FarPlan {
    on: bool,
    view: usize,
    jobs: Vec<FarJob>,
    first_instance: usize,
}

impl FarPlan {
    /// The cascade path is drawing: the composite runs even with no near
    /// caster, as the kept far maps may hold shadows.
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// A near-caster candidate: kept by each due far map whose frustum
    /// `inside` passes.
    pub(crate) fn offer(&mut self, i: usize, inside: impl Fn(&Frustum) -> bool) {
        for job in &mut self.jobs {
            if inside(&job.frustum) {
                job.casters.push(i);
            }
        }
    }

    /// Append the near casters' instances (`near`, sorted) and then each
    /// job's, sorted into instanced runs; the near ones' first index.
    pub(crate) fn add_instances(
        &mut self,
        draws: &[DrawCmd],
        near: &[usize],
        instances: &mut Vec<Instance>,
    ) -> usize {
        let first = instances.len();
        let instance = |&i: &usize| crate::sun_shadow::caster_instance(&draws[i]);
        instances.extend(near.iter().map(instance));
        self.first_instance = instances.len();
        for job in &mut self.jobs {
            job.casters
                .sort_unstable_by_key(|&i| crate::sun_shadow::caster_key(&draws[i]));
            instances.extend(job.casters.iter().map(instance));
        }
        first
    }
}

impl SunShadow {
    /// Redraw this view's due far maps. Each is cleared even with no caster.
    pub(crate) fn draw_far(
        &self,
        r: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        draws: &[DrawCmd],
        plan: &FarPlan,
    ) -> u32 {
        let Some(kit) = self.cascades.kit() else {
            return 0;
        };
        let Some(view) = self.cascades.views.get(plan.view) else {
            return 0;
        };
        let mut first = plan.first_instance;
        let mut calls = 0;
        for job in &plan.jobs {
            let map = &view.maps[job.cascade];
            calls += self.draw_into(
                r,
                encoder,
                &map.depth,
                &kit.far_camera[job.cascade],
                draws,
                &job.casters,
                first,
            );
            first += job.casters.len();
        }
        calls
    }
}

impl Renderer {
    /// Build the cascade path's shader and pipelines when the look first
    /// asks for it (and the 4-sample receivers under MSAA), never mid-frame.
    pub(crate) fn prepare_cascades(&mut self) {
        let wants = self.look.shadow_cascades > 1 || self.look.shadow_pcf > 1;
        let samples = self.msaa();
        let Some(s) = self.sun_shadow.as_mut() else {
            return;
        };
        if wants && s.cascades.kit.is_none() {
            let kit = Kit::new(&self.device, s);
            s.cascades.kit = Some(kit);
        }
        if let (true, Some(kit)) = (wants && samples > 1, &s.cascades.kit) {
            kit.receivers(&self.device, s, samples);
        }
    }

    /// The window gave no image, so this view is not drawn: its far maps are
    /// due again, and the uploads queued for it are flushed, or a hidden
    /// window would pile them up.
    pub(crate) fn skip_view(&mut self, plan: &FarPlan) {
        if let Some(v) = self
            .sun_shadow
            .as_mut()
            .and_then(|s| s.cascades.views.get_mut(plan.view))
        {
            for job in &plan.jobs {
                v.kept[job.cascade] = None;
            }
        }
        self.queue.submit([]);
    }

    /// This view's cascade work: count the view, and when the look draws
    /// cascades, write their uniforms and list the far maps due a redraw.
    /// `first` is a present's first view; `cell` draws the split cells' near map.
    pub(crate) fn plan_cascades(
        &mut self,
        first: bool,
        eye: Vec3,
        sun: Option<Vec3>,
        time: f32,
        cell: bool,
    ) -> FarPlan {
        let (cascades, pcf) = (self.look.shadow_cascades, self.look.shadow_pcf);
        let Some(s) = self.sun_shadow.as_mut() else {
            return FarPlan::default();
        };
        let st = &mut s.cascades;
        st.cascades = cascades;
        st.pcf = pcf;
        // Frames count only while far maps draw, so a bench that switches
        // looks between frames sees the same redraws as a game. A map kept
        // across a switch is redrawn within one such frame at worst.
        if first {
            st.frame += u64::from(!far_cascades(cascades).is_empty());
            st.view = 0;
        } else {
            st.view += 1;
        }
        let Some(sun) = sun.filter(|_| st.on()) else {
            return FarPlan::default();
        };
        if st.kit.is_none() {
            let kit = Kit::new(&self.device, s);
            s.cascades.kit = Some(kit);
        }
        let near_size = s.map_size(cell);
        let st = &mut s.cascades;
        let fars = far_cascades(cascades);
        let (frame, view) = (st.frame, st.view);
        if st.views.len() <= view {
            st.views.resize_with(view + 1, FarView::default);
        }
        let v = &mut st.views[view];
        // Maps are made as first needed and kept while the sun shadow is on:
        // a look that steps from 3 cascades to 2 and back, or a bench
        // switching looks every frame, makes no new texture.
        for (c, f) in fars.iter().enumerate() {
            if v.maps.get(c).is_none_or(|m| m.size != f.size) {
                let map = ShadowMap::new(&self.device, "sun cascade depth", f.size);
                v.maps.truncate(c);
                v.maps.push(map);
                v.kept.truncate(c);
                v.kept.push(None);
            }
        }
        let kit = st.kit.as_ref().expect("built above");
        let mut plan = FarPlan {
            on: true,
            view,
            ..FarPlan::default()
        };
        for (c, &f) in fars.iter().enumerate() {
            if !due(v.kept[c].as_ref(), f, eye, sun, frame, view + c) {
                continue;
            }
            let clip = far_clip(eye, sun, f);
            v.kept[c] = Some(Kept {
                clip,
                frame,
                eye,
                sun,
                far: f,
            });
            self.queue.write_buffer(
                &kit.far_uniform[c],
                0,
                &crate::sun_shadow::caster_view_bytes(clip, eye, time),
            );
            plan.jobs.push(FarJob {
                cascade: c,
                frustum: Frustum::from_view_proj(&clip),
                casters: Vec::new(),
            });
        }
        let near_texel = texel(near_size, crate::sun_shadow::HALF_SPAN);
        let r = f32::from((pcf.max(1) - 1) / 2);
        let mut u = CascadeView {
            far_clip: [[[0.0; 4]; 4]; 2],
            reach: [0.0; 4],
            bias: [0.0; 4],
            offset: [0.0; 4],
            shape: [f32::from(pcf.max(1)), OVERLAP, LAST_FADE, 0.0],
        };
        let reach = splits(cascades);
        u.reach[3] = reach.len() as f32;
        u.reach[0] = NEAR_REACH;
        u.bias[0] = crate::sun_shadow::RECEIVER_BIAS / crate::sun_shadow::LIGHT_DEPTH;
        u.offset[0] = near_texel * (r + NORMAL_TEXELS);
        for (c, f) in fars.iter().enumerate() {
            let t = texel(f.size, f.reach);
            u.reach[c + 1] = f.reach;
            u.bias[c + 1] = crate::sun_shadow::RECEIVER_BIAS * (t / near_texel) / far_depth(*f).0;
            u.offset[c + 1] = t * (r + NORMAL_TEXELS);
            if let Some(k) = &v.kept[c] {
                u.far_clip[c] = k.clip.to_cols_array_2d();
            }
        }
        self.queue
            .write_buffer(&kit.uniform, 0, bytemuck::bytes_of(&u));
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_rise_and_cover_near_to_far() {
        for count in 1..=3u8 {
            let s = splits(count);
            assert_eq!(s.len(), usize::from(count));
            assert_eq!(s[0], NEAR_REACH, "the near map starts at the eye");
            assert!(s.windows(2).all(|w| w[0] < w[1]), "{s:?}");
            // Each far cascade's square holds its band, and holds the band
            // before it, so the overlap has both.
            for (i, f) in far_cascades(count).iter().enumerate() {
                assert!(f.reach >= s[i + 1] && f.reach > s[i]);
            }
            // Every distance up to the last end has a cascade.
            let end = *s.last().unwrap();
            let mut d = 0.0;
            while d < end {
                assert!(cascade_pick(d, &s).is_some(), "{d} of {s:?}");
                d += 0.25;
            }
            assert!(cascade_pick(end, &s).is_none());
        }
        assert_eq!(splits(2), [31.0, 120.0]);
        assert_eq!(splits(3), [31.0, 90.0, 250.0]);
        assert_eq!(*splits(3).last().unwrap(), 250.0, "Ultra reaches 250 m");
    }

    #[test]
    fn cascade_pick_at_sample_distances() {
        let s = splits(3);
        let p = |d| cascade_pick(d, &s).map(|p| (p.cascade, (p.next * 1000.0).round() / 1000.0));
        assert_eq!(p(0.0), Some((0, 0.0)));
        assert_eq!(p(20.0), Some((0, 0.0)));
        // The near band's overlap: 27.9 to 31 m, the next one rising linearly.
        assert_eq!(p(27.9), Some((0, 0.0)));
        assert_eq!(p(29.45), Some((0, 0.5)));
        assert_eq!(p(31.0), Some((1, 0.0)), "past the end is the next band");
        assert_eq!(p(60.0), Some((1, 0.0)));
        // 81 to 90 m hands over to the far map.
        assert_eq!(p(85.5), Some((1, 0.5)));
        assert_eq!(p(90.0), Some((2, 0.0)));
        // The last band fades out over its last 7/31, smoothstep.
        let start = 250.0 * (1.0 - LAST_FADE);
        assert_eq!(p(start - 1.0), Some((2, 0.0)));
        assert_eq!(p((start + 250.0) / 2.0), Some((2, 0.5)));
        assert_eq!(p(250.0), None);
        // One cascade fades as Medium's map does, 24 to 31 m.
        let one = splits(1);
        assert!(cascade_pick(24.0, &one).unwrap().next.abs() < 1e-4);
        assert!(cascade_pick(30.99, &one).unwrap().next > 0.99);
        // High: the near map hands over to the 120 m cascade.
        let high = splits(2);
        assert_eq!(cascade_pick(29.45, &high).unwrap().cascade, 0);
        assert!((cascade_pick(29.45, &high).unwrap().next - 0.5).abs() < 1e-3);
        assert_eq!(cascade_pick(100.0, &high).unwrap().cascade, 1);
    }

    /// Moving the eye by less than a texel keeps the light origin on the
    /// same grid: it changes by whole texels only (here, none or one).
    #[test]
    fn origins_move_by_whole_texels() {
        let sun = Vec3::new(0.45, -1.0, 0.25).normalize();
        let rotation = light_rotation(sun);
        for f in HIGH.iter().chain(&ULTRA) {
            let tpm = f.size as f32 / (2.0 * f.reach);
            let eye = Vec3::new(103.7, 12.3, -57.9);
            let a = snapped_origin(rotation, eye, tpm);
            for step in [0.1, 0.33, 0.49, 0.9] {
                let moved = eye + Vec3::new(1.0, 0.3, -0.7).normalize() * step / tpm;
                let b = snapped_origin(rotation, moved, tpm);
                for (x, y) in [(a.x, b.x), (a.y, b.y)] {
                    let (gx, gy) = (x * tpm, y * tpm);
                    assert!((gx - gx.round()).abs() < 1e-2, "{gx}");
                    assert!((gy - gy.round()).abs() < 1e-2, "{gy}");
                    let texels = (y - x) * tpm;
                    assert!((texels - texels.round()).abs() < 1e-2, "{texels}");
                    assert!(texels.round().abs() <= 1.0, "{texels}");
                }
            }
            // The clip maps the snapped origin to the same spot either way.
            let c = far_clip(eye, sun, *f);
            let d = far_clip(eye + Vec3::X * 0.2 / tpm, sun, *f);
            let probe = Vec3::new(110.0, 0.0, -50.0);
            let (pc, pd) = (c.project_point3(probe), d.project_point3(probe));
            let shift = (pc.truncate() - pd.truncate()) * 0.5 * f.size as f32;
            assert!(
                (shift.x - shift.x.round()).abs() < 1e-2
                    && (shift.y - shift.y.round()).abs() < 1e-2,
                "{shift:?}"
            );
        }
    }

    #[test]
    fn a_kept_map_is_redrawn_on_its_turn_or_when_stale() {
        let f = HIGH[0];
        let sun = Vec3::NEG_Y;
        let eye = Vec3::ZERO;
        assert!(due(None, f, eye, sun, 5, 0));
        let k = Kept {
            clip: Mat4::IDENTITY,
            frame: 5,
            eye,
            sun,
            far: f,
        };
        assert!(!due(Some(&k), f, eye, sun, 6, 1), "6 + 1 is not its turn");
        assert!(due(Some(&k), f, eye, sun, 6, 0), "its turn");
        assert!(due(Some(&k), f, eye, Vec3::X, 6, 1), "the sun turned");
        assert!(
            due(Some(&k), f, Vec3::X * 3.0, sun, 6, 1),
            "the eye moved 3 m"
        );
        assert!(!due(Some(&k), f, Vec3::X * 1.0, sun, 6, 1), "1 m is within");
        assert!(due(Some(&k), f, eye, sun, 9, 0), "a view not drawn a while");
        assert!(due(Some(&k), ULTRA[1], eye, sun, 6, 1), "another layout");
    }
}
