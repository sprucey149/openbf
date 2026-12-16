//! BF1 authored vehicle volumes: capped z-fail at every distance (a deliberate
//! improvement over the PS2's uncapped far z-pass), then one display-space
//! multiply of 1 - 48/128. Overlaps darken only once. See re-vehicle-shadow §5.
use glam::{Mat4, Vec3};
use std::collections::HashMap;

/// Prepared once at asset load; frame work is linear in the authored mesh.
pub struct ShadowMesh {
    positions: Vec<Vec3>,
    faces: Vec<Vec<usize>>,
    normals: Vec<Vec3>,
    edges: Vec<(usize, usize, usize, usize)>,
    points: Vec<Vec3>,
    pushed: Vec<Vec3>,
    lit: Vec<bool>,
}
impl ShadowMesh {
    pub fn new(positions: &[[f32; 3]], faces: &[Vec<u16>]) -> Result<Self, String> {
        let positions: Vec<_> = positions.iter().copied().map(Vec3::from_array).collect();
        if positions.len() < 4 || faces.is_empty() || positions.iter().any(|p| !p.is_finite()) {
            return Err("empty or non-finite shadow mesh".into());
        }
        let mut pending = HashMap::new();
        let mut edges = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (f, face) in faces.iter().enumerate() {
            if face.len() < 3 || face.iter().any(|&v| v as usize >= positions.len()) {
                return Err("invalid shadow face".into());
            }
            for i in 0..face.len() {
                let a = face[i] as usize;
                let b = face[(i + 1) % face.len()] as usize;
                if a == b || !seen.insert((a, b)) {
                    return Err("duplicate shadow edge".into());
                }
                if let Some(other) = pending.remove(&(b, a)) {
                    edges.push((a, b, f, other));
                } else {
                    pending.insert((a, b), f);
                }
            }
        }
        if !pending.is_empty() {
            return Err("open shadow mesh".into());
        }
        // B1 0x4acb20 keeps the first consecutive cross with squared length
        // in (1e-5, 1e6), or the LAST cross if none qualifies. Tiny authored
        // gear faces exercise that fallback; rejecting them loses the X-wing.
        let normals = faces
            .iter()
            .map(|face| {
                let mut normal = Vec3::ZERO;
                for triple in face.windows(3) {
                    let a = positions[triple[0] as usize];
                    let b = positions[triple[1] as usize];
                    let c = positions[triple[2] as usize];
                    normal = (b - a).cross(c - b);
                    let size = normal.length_squared();
                    if size > 1e-5 && size < 1e6 {
                        break;
                    }
                }
                normal
            })
            .collect();
        Ok(Self {
            normals,
            points: vec![Vec3::ZERO; positions.len()],
            pushed: vec![Vec3::ZERO; positions.len()],
            lit: vec![false; faces.len()],
            positions,
            faces: faces
                .iter()
                .map(|f| f.iter().map(|&v| v as usize).collect())
                .collect(),
            edges,
        })
    }
    /// Append outward-facing triangles, already in world space. Caps are
    /// retained even when the view is inside or farther than the PS2's 30 m.
    pub fn append_volume(&mut self, transform: Mat4, extrusion: Vec3, out: &mut Vec<[f32; 3]>) {
        if extrusion.length_squared() < 1e-8 {
            return;
        }
        let local_light = transform.inverse().transform_vector3(extrusion);
        for ((p, q), &original) in self
            .points
            .iter_mut()
            .zip(&mut self.pushed)
            .zip(&self.positions)
        {
            *p = transform.transform_point3(on_grid(original));
            *q = transform.transform_point3(on_grid(original + local_light));
        }
        let (points, pushed) = (&self.points, &self.pushed);
        for (lit, normal) in self.lit.iter_mut().zip(&self.normals) {
            *lit = normal.dot(local_light) < 0.0;
        }
        let lit = &self.lit;
        let mut tri =
            |a: Vec3, b: Vec3, c: Vec3| out.extend([a.to_array(), b.to_array(), c.to_array()]);
        // Both caps are the faces turned AWAY from the sun, at their place
        // (reversed, so the volume stays closed and outward) and pushed along
        // it: B1 FUN_004ad180 picks them by n.L > 0 under DAT_00522ecc (ELF 1,
        // no writer) and FUN_004adbc8 draws that one set as the near and the
        // far cap (`analysis/re-vehicle-shadow.md` §2). Capping with the lit
        // faces instead laid a cap on the model's own sunlit surfaces, which
        // z-fought them: the BF1 AAT's side guns flickered dark.
        for (f, face) in self.faces.iter().enumerate() {
            if lit[f] {
                continue;
            }
            for i in 1..face.len() - 1 {
                tri(points[face[0]], points[face[i + 1]], points[face[i]]);
                tri(pushed[face[0]], pushed[face[i]], pushed[face[i + 1]]);
            }
        }
        for &(a, b, f, g) in &self.edges {
            if lit[f] == lit[g] {
                continue;
            }
            let (a, b) = if lit[f] { (a, b) } else { (b, a) };
            tri(points[b], points[a], pushed[a]);
            tri(points[b], pushed[a], pushed[b]);
        }
    }
}

/// A volume vertex as the PS2 sends it: B1 FUN_004adbc8 packs each one, in
/// the piece's own frame, into 16 bits over a box of +-DAT_00522ed4 (ELF
/// 512 m), `(int)((v + 512) * 65535 / 1024)` with the R5900's truncating
/// convert, and the VU1 unpacks it over that box. The 1.56 cm grid holds the
/// near cap off the model it was authored on, fixed in the model's frame;
/// at full precision the cap lay exactly on the AAT's side-gun faces and
/// their z-fight changed every frame.
fn on_grid(v: Vec3) -> Vec3 {
    const BOX: f32 = 512.0;
    let scale = 65535.0 / (BOX + BOX);
    ((v + BOX) * scale).trunc() / scale - BOX
}

/// The two shadow pipelines for a colour target of one sample count.
struct ShadowPipes {
    volume: wgpu::RenderPipeline,
    shade: wgpu::RenderPipeline,
}

/// What a set of [`ShadowPipes`] is built from.
struct ShadowBuild<'a> {
    device: &'a wgpu::Device,
    shader: &'a wgpu::ShaderModule,
    layout: &'a wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    display_format: wgpu::TextureFormat,
    unclipped_depth: bool,
    /// The target blends in linear light (the HDR world): the darkening
    /// takes the linear fallback's opacity.
    linear: bool,
}

impl ShadowBuild<'_> {
    /// The volume (z-fail stencil) and darkening pipelines at `samples`
    /// samples; the stencil counts per sample under MSAA.
    fn pipes(&self, samples: u32) -> ShadowPipes {
        let Self {
            device,
            shader,
            layout,
            format,
            display_format,
            unclipped_depth,
            linear,
        } = *self;
        let face = |op| wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: op,
            pass_op: wgpu::StencilOperation::Keep,
        };
        let make = |shade: bool| {
            let depth_only = !shade && unclipped_depth;
            let targets = [Some(wgpu::ColorTargetState {
                format: if shade { display_format } else { format },
                blend: shade.then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: if shade {
                    wgpu::ColorWrites::COLOR
                } else {
                    wgpu::ColorWrites::empty()
                },
            })];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if shade {
                    "shadow darkening"
                } else {
                    "shadow z-fail"
                }),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(if shade {
                        "vs_full"
                    } else if depth_only {
                        "vs_volume_unclipped"
                    } else {
                        "vs_volume"
                    }),
                    buffers: if shade {
                        &[]
                    } else {
                        &[wgpu::VertexBufferLayout {
                            array_stride: 12,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 0,
                            }],
                        }]
                    },
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    unclipped_depth: depth_only,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::device::depth_format(device.features()),
                    depth_write_enabled: false,
                    depth_compare: if shade {
                        wgpu::CompareFunction::Always
                    } else {
                        wgpu::CompareFunction::GreaterEqual
                    },
                    stencil: if shade {
                        wgpu::StencilState {
                            front: wgpu::StencilFaceState {
                                compare: wgpu::CompareFunction::NotEqual,
                                ..Default::default()
                            },
                            back: wgpu::StencilFaceState {
                                compare: wgpu::CompareFunction::NotEqual,
                                ..Default::default()
                            },
                            read_mask: 255,
                            write_mask: 0,
                        }
                    } else {
                        wgpu::StencilState {
                            front: face(wgpu::StencilOperation::DecrementWrap),
                            back: face(wgpu::StencilOperation::IncrementWrap),
                            read_mask: 255,
                            write_mask: 255,
                        }
                    },
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: (!depth_only).then(|| wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(if !shade {
                        "fs_volume"
                    } else if linear || display_format.is_srgb() {
                        "fs_linear_fallback"
                    } else {
                        "fs_black"
                    }),
                    targets: &targets,
                    compilation_options: Default::default(),
                }),
                multiview: None,
                cache: None,
            })
        };
        ShadowPipes {
            volume: make(false),
            shade: make(true),
        }
    }
}

pub(crate) struct ShadowState {
    vertices: Vec<[f32; 3]>,
    pub(crate) scratch: crate::character_shadow::Scratch,
    buffer: wgpu::Buffer,
    capacity: usize,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    pipes: ShadowPipes,
    /// The 4-sample pipelines of MSAA, built on first use.
    pipes_ms: std::sync::OnceLock<ShadowPipes>,
    /// The HDR world's pipelines (`hdr.rs`) at 1 and 4 samples, built on
    /// first use.
    pipes_hdr: [std::sync::OnceLock<ShadowPipes>; 2],
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    display_format: wgpu::TextureFormat,
    unclipped_depth: bool,
}
impl ShadowState {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        display: Option<wgpu::TextureFormat>,
    ) -> Self {
        let display_format = display.unwrap_or(format);
        let unclipped_depth = device
            .features()
            .contains(wgpu::Features::DEPTH_CLIP_CONTROL);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shadow volume"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shadow.wgsl").into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow camera"),
            entries: &[crate::bindings::uniform_layout(
                0,
                wgpu::ShaderStages::VERTEX,
                false,
                None,
            )],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let uniform = crate::resources::buffer(
            device,
            "shadow camera",
            64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow camera"),
            layout: &bgl,
            entries: &[crate::bindings::entire_buffer(0, &uniform)],
        });
        let pipes = ShadowBuild {
            device,
            shader: &shader,
            layout: &layout,
            format,
            display_format,
            unclipped_depth,
            linear: false,
        }
        .pipes(1);
        Self {
            vertices: Vec::new(),
            scratch: crate::character_shadow::Scratch::default(),
            buffer: crate::resources::buffer(
                device,
                "shadow triangles",
                12,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            capacity: 1,
            uniform,
            bind,
            pipes,
            pipes_ms: std::sync::OnceLock::new(),
            pipes_hdr: Default::default(),
            device: device.clone(),
            shader,
            layout,
            format,
            display_format,
            unclipped_depth,
        }
    }

    /// The pipelines for a target of `samples` samples (`msaa.rs`); the
    /// 4-sample set is built on first use.
    fn pipes(&self, device: &wgpu::Device, samples: u32) -> &ShadowPipes {
        if samples == 1 {
            return &self.pipes;
        }
        self.pipes_ms.get_or_init(|| {
            ShadowBuild {
                device,
                shader: &self.shader,
                layout: &self.layout,
                format: self.format,
                display_format: self.display_format,
                unclipped_depth: self.unclipped_depth,
                linear: false,
            }
            .pipes(samples)
        })
    }

    /// Build the 4-sample pipelines ahead of the first MSAA frame.
    pub(crate) fn prepare_msaa(&self, device: &wgpu::Device) {
        self.pipes(device, 4);
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn vertices_and_scratch_mut(
        &mut self,
    ) -> (&mut Vec<[f32; 3]>, &mut crate::character_shadow::Scratch) {
        (&mut self.vertices, &mut self.scratch)
    }

    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, camera: Mat4) {
        if self.vertices.is_empty() {
            return;
        }
        if self.vertices.len() > self.capacity {
            self.capacity = self.vertices.len().next_power_of_two();
            self.buffer = crate::resources::buffer(
                device,
                "shadow triangles",
                (self.capacity * 12) as u64,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.vertices));
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&camera.to_cols_array()),
        );
    }
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) -> u32 {
        if self.vertices.is_empty() {
            return 0;
        }
        // The HDR world has no display view; it darkens in linear light.
        let display = match texture.format() == crate::tonemap::HDR_FORMAT {
            true => view.clone(),
            false => texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.display_format),
                ..Default::default()
            }),
        };
        self.draw_phase(encoder, view, depth, false);
        self.draw_phase(encoder, &display, depth, true);
        2
    }

    pub fn write_stencil(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) {
        self.draw_phase(encoder, view, depth, false);
    }

    fn draw_phase(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        shade: bool,
    ) {
        let depth_only = !shade && self.unclipped_depth;
        let color_att = [Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(if shade {
                "shadow darkening"
            } else {
                "shadow stencil"
            }),
            color_attachments: if depth_only { &[] } else { &color_att },
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: if shade {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(0)
                    },
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_stencil_reference(0);
        // The 4-sample set was built when MSAA was turned on (prepare_msaa).
        let samples = depth.texture().sample_count();
        let pipes = match (
            view.texture().format() == crate::tonemap::HDR_FORMAT,
            samples,
        ) {
            (true, _) => self.pipes_hdr[usize::from(samples > 1)].get_or_init(|| {
                let hdr = crate::tonemap::HDR_FORMAT;
                ShadowBuild {
                    device: &self.device,
                    shader: &self.shader,
                    layout: &self.layout,
                    format: hdr,
                    display_format: hdr,
                    unclipped_depth: self.unclipped_depth,
                    linear: true,
                }
                .pipes(samples)
            }),
            (false, 1) => &self.pipes,
            _ => self.pipes_ms.get().expect("MSAA shadow pipelines prepared"),
        };
        if shade {
            pass.set_pipeline(&pipes.shade);
            pass.draw(0..3, 0..1);
        } else {
            pass.set_pipeline(&pipes.volume);
            pass.set_vertex_buffer(0, self.buffer.slice(..));
            pass.draw(0..self.vertices.len() as u32, 0..1);
        }
    }
}
impl crate::Renderer {
    /// Submit BF1 shadow triangles for the next logical frame only; an empty
    /// slice disables the pass.
    ///
    /// When rendering multiple views through [`Renderer::begin_frame`], queued
    /// triangles remain active across every view in that [`Frame`](crate::Frame)
    /// and are cleared automatically when the frame finishes or drops.
    /// Standalone calls to [`Renderer::render_frame`] and
    /// [`Renderer::render_frame_to`] clear the queue after rendering.
    pub fn set_shadow_triangles(&mut self, triangles: &[[f32; 3]]) {
        self.shadows.vertices.clear();
        self.shadows.vertices.extend_from_slice(triangles);
    }
}
