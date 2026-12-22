// Single v0 shader: textured lambert with the map's own sun (and BF2's
// Light2), hemisphere ambient and the PS2's `fogspread` fog (bake::lighting reads
// them out of each map's `sky_`/`lght`), modulated by vertex color (terrain
// lightmap; a world model's COL0) and per-instance flat color. Each static
// draw picks one of the PS2's VU1 lighting paths (`render::LightPath`,
// `shade_unfogged`).
// Three transparency modes, PIPELINE-selected from the draw's glTF alphaMode
// (ALPHA RULE v2 — `bake::alpha` writes it per primitive):
//   OPAQUE -> `fs_main`, no discard, depth written
//   MASK   -> `fs_mask`, alpha-test at MASK_CUTOFF (the PS2's: disc alpha >= 193)
//             then `fs_main`'s shading, depth written
//   BLEND  -> `fs_main` through the blend pipeline, composited, no depth write
// SKINNED draws take the OPAQUE and BLEND entry points through `vs_skinned`
// (and the specular pass through `vs_spec_skinned`) and never MASK: the disc alpha-tests no side model, and blends only a
// segment whose own MTRL word carries 0x04 (`analysis/re-side-alpha.md` §0,
// [O]; `render::SkinnedDrawCmd::layer`).
// The alpha mode is NOT a property of the texture any more: one texture can
// serve draws of all three modes.
// The SKY pass runs TWO modes off the RAW MTRL word instead
// (`render::SkyMode`, the ELF's own rule under the sky draw flag): ONE entry
// point, `fs_sky`, for both OPAQUE and BLEND. It has no alpha-test entry
// point -- under the sky flag the ELF composites every alpha-carrying
// material -- and no FOGGED entry point either: the same 0x20 flag excludes
// every sky draw from the fog pass in both games (re-fog.md 2.4).
//
// Structure adapted from an earlier wgpu project's mesh shader (camera uniform at group 0,
// vs/fs pair) — model matrix moved from a per-object uniform to instance
// attributes so the whole draw list is one buffer write.

struct Globals {
    view_proj: mat4x4<f32>,
    // guard_x / guard_y: the PS2's guard band per unit of this frame's clip x / y
    // (`render::affine::guard`, `affine_w`).
    camera_pos: vec3<f32>, guard_x: f32,
    // Direction the sunlight TRAVELS (sun -> scene), normalized.
    sun_dir: vec3<f32>, sun_d4: f32,
    sun_color: vec3<f32>, guard_y: f32,
    // Hemisphere ambient: sky lights up-facing surfaces, ground down-facing.
    // A map that authors one ambient colour sets both the same.
    ambient_sky: vec3<f32>, material_time: f32,
    ambient_ground: vec3<f32>, fog_on: f32,
    fog_color: vec3<f32>, fog_near: f32,
    // `time` is seconds, WRAPPED by the caller (see Renderer::time) so the
    // water scroll keeps its precision in a long session; model materials
    // scroll on `material_time` (unwrapped clock modulo 255 s).
    // fade_begin/fade_end: NearSceneRange's b and c on a map with NO far
    // layer (`render::FarFade`). fade_end <= fade_begin means "no fade".
    fog_far: f32, time: f32, fade_begin: f32, fade_end: f32,
    // water_fog_begin: metres past which a WATER draw takes the fog ramp;
    // 0 means "this map's water is never fogged" (`render::Lighting`).
    // water_lit: the weight of the sun's diffuse term on a WATER draw; 0 =
    // unlit (`render::Lighting::water_lit`).
    // water_dim_*: a lit water draw's loss with planar depth (`render::
    // Lighting::water_dim`); rate 0 = none.
    water_fog_begin: f32, water_lit: f32, water_dim_begin: f32, water_dim_rate: f32,
    // The second directional light (BF2 `GlobalLights.Light2`, travel
    // direction; zero colour on a map without one) and the two `Static()`
    // flags, 1.0 = set (`render::Lighting`).
    light2_dir: vec3<f32>, sun_static: f32,
    light2_color: vec3<f32>, light2_static: f32,
    // The flat water's colour constants (`render::WaterShading`, the PS2's
    // VU1 water overlay's constant block): `fs_water` and `fs_speckle`.
    // glow_gain: a factor on LIGHT_GLOW / LIGHT_UNSCALED's display gain, 1
    // but on a map `game::viewer::look` tunes (`render::Lighting::glow_gain`).
    water_eye_shift: vec3<f32>, glow_gain: f32,
    water_specular: vec4<f32>,
    speckle_ambient: vec4<f32>,
    speckle_specular: vec4<f32>,
    speckle_axis: vec3<f32>, water_gain: f32,
    speckle_light: vec3<f32>, speckle_far_begin: f32,
    speckle_shift: vec3<f32>, speckle_far_end: f32,
    water_grid_origin: vec2<f32>, water_grid_step: vec2<f32>,
    water_grid_dims: vec2<u32>, water_grid_range: vec2<f32>,
    water_grid_colors: array<vec4<u32>, 16>,
    water_fog_color: vec3<f32>, water_fog_on: f32,
    water_fog_range: vec2<f32>, water_clip_y: f32, water_clip_on: f32,
    // BF1's character ambient, flat, for LIGHT_CHARACTER draws while
    // character_ambient_on is 1 (`render::Lighting::character_ambient`).
    character_ambient: vec3<f32>, character_ambient_on: f32,
    // `render::IFACE_DIR_CAMERA` in the world (travel direction), for
    // LIGHT_IFACE draws.
    iface_dir: vec3<f32>, _pad11: f32,
    iface_view_proj: mat4x4<f32>,
    // The inverse view's turn (camera axes in the world), for framed_normal.
    eye_axes: mat4x4<f32>,
};

// The twins in `render::NoDiscard` set this false: a draw whose bands and fade
// cannot fire this frame (`render::draw::may_discard`) runs without `far_cull`'s
// discards, so the GPU can write its depth before shading.
override CULLS: bool = true;

// The High tiers' HDR world (#198, `render::hdr`): true only in the pipelines
// of an Rgba16Float key. Its target stores display values with room above
// white: light above it is kept for the tone map, and every entry point that
// hands linear light to an sRGB target encodes it itself (`stored`). False
// leaves every clamp and output below as it was.
override HDR: bool = false;

// How an HDR pipeline that blends in linear light at Medium combines
// (`render::hdr::blend_mode`): 0 paints, 1 is source over, 2 adds rgb times
// alpha, 3 is source over premultiplied.
override HDR_BLEND: i32 = 0;

// A linear colour as the target stores it: the HDR world has no hardware
// encoding, nor its linear blend. A blended draw (blend One, 1 - alpha) gives
// a line fitted to what the linear blend makes of a dark scene (LOW) and of a
// light one (HIGH): one slope for the three channels, TINT its lean to HIGH.
// Against the linear blend, over covers and scenes of 0 to 1: a grey cover is
// at most 15 of 255 off, 4 on average; a coloured one 8 on average, and over
// a bright scene up to 60 in one channel.
// OURS, PROVISIONAL, replace: dual-source blending, one slope a channel.
fn stored(c: vec4<f32>) -> vec4<f32> {
    if !HDR {
        return c;
    }
    let rgb = max(c.rgb, vec3<f32>(0.0));
    if HDR_BLEND == 0 {
        return vec4<f32>(linear_to_srgb(rgb), c.a);
    }
    let a = clamp(c.a, 0.0, 1.0);
    let add = select(rgb * a, rgb, HDR_BLEND == 3);
    let keep = select(1.0 - a, 1.0, HDR_BLEND == 2);
    let low = linear_to_srgb(add + keep * BLEND_LOW_LINEAR);
    let high = linear_to_srgb(add + keep * BLEND_HIGH_LINEAR);
    let slope = dot(high - low, vec3<f32>(1.0 / 3.0)) / (BLEND_HIGH - BLEND_LOW);
    let base = mix(low - slope * BLEND_LOW, high - slope * BLEND_HIGH, BLEND_TINT);
    return vec4<f32>(max(base, vec3<f32>(0.0)), 1.0 - slope);
}
// The sky's hulls and its water reflection stack up from black, so their line
// starts darker (its back layers blend exactly, `Renderer::draw_sky_back`).
override HDR_SKY: bool = false;
override BLEND_LOW: f32 = select(0.1, 0.05, HDR_SKY);
// srgb_to_linear of the same.
override BLEND_LOW_LINEAR: f32 = select(0.0100228, 0.0039359, HDR_SKY);
const BLEND_HIGH: f32 = 0.8;
// srgb_to_linear of the same.
const BLEND_HIGH_LINEAR: f32 = 0.6038273;
const BLEND_TINT: f32 = 0.25;

// The High tiers' ambient occlusion (#198, `render::ssao`): true only in the
// map pass pipelines of a look with it. A Lit or Character pixel then loses
// the occluded share of its ambient light (`shader_ao.wgsl`); false leaves
// every path as it was.
override AO: bool = false;

@group(0) @binding(0) var<uniform> globals: Globals;
// BF2's local lights (`render::point_light`, card BPNT): the view's table.
// Record 0 is "no light"; an instance names up to four records.
struct PointRecord {
    // xyz = the light's world position, w = 1 / range^2.
    pos_inv_r2: vec4<f32>,
    // rgb in GS units (0x80 = 1.0): the VU's packed colour byte / 128.
    color: vec4<f32>,
};
struct PointTable {
    lights: array<PointRecord, 256>,
};
@group(0) @binding(1) var<uniform> points: PointTable;
// The view's last ambient occlusion (`render::ssao`): r the occlusion, g the
// view depth it was found at. Read only where `AO` is true.
@group(0) @binding(2) var ao_history: texture_2d<f32>;
struct AoView {
    // The view-projection the history was made with.
    prev_view_proj: mat4x4<f32>,
    // xy the history's size in texels; z = 1 when it holds a frame.
    size: vec4<f32>,
};
@group(0) @binding(3) var<uniform> ao_view: AoView;
@group(1) @binding(0) var t_color: texture_2d<f32>;
@group(1) @binding(1) var s_color: sampler;
@group(1) @binding(4) var t_color_display: texture_2d<f32>;
// PS2 detail map (`<name>_dtl`): signal in ALPHA, modulated x2 over the base
// (audit A2 §4). Materials without one bind the base view here and set
// detail_strength = 0.
@group(1) @binding(2) var t_detail: texture_2d<f32>;
struct MaterialParams {
    // x = detail UV scale (1.0 = same UVs), y = 0/1 detail on,
    detail: vec4<f32>,
    // xy = UV units per second. Zero on every texture but a map's water, so
    // `uv + 0.0 * time` is exactly `uv` and no other draw's output moves.
    // zw = the mesh-UV multiplier, read ONLY by `fs_speckle` (1 elsewhere).
    scroll: vec4<f32>,
    // xy = a UV offset the draw sets each frame (a tread's scroll,
    // `game::viewer::treads`); zero on every other texture.
    offset: vec4<f32>,
    // x = 1: the texture carries a PC normal map (`render::BumpDesc`,
    // binding 5) and its lit draws take `bump_lit`; 0 everywhere else.
    // y = 1: it carries a PC environment cube (`render::EnvDesc`, binding
    // 6) and its specular pass is the PC's environment pass.
    bump: vec4<f32>,
};
@group(1) @binding(3) var<uniform> material: MaterialParams;
// A PC BF2 normal map (`bake::bump`): tangent-space normal in rgb, the
// specular pass's gloss weight in alpha. Without one the base view, unread.
@group(1) @binding(5) var t_bump: texture_2d<f32>;
// A PC BF2 environment cube (`bake::envmap`), gamma bytes. Without one a
// blank cube, unread.
@group(1) @binding(6) var t_env: texture_cube<f32>;

// Skinned draws: per-draw joint palette (model-space joint matrices, i.e.
// joint_global * inverse_bind), bound with a dynamic offset per draw.
struct Palette {
    joints: array<mat4x4<f32>, 96>,
};
@group(2) @binding(0) var<uniform> palette: Palette;

struct VsIn {
    // Vertex-rate (slot 0)
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>, // Unorm8x4 -> 0..1
    // Instance-rate (slot 1): model matrix columns + flat tint
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) inst_color: vec4<f32>,
    @location(9) region_top: vec4<f32>,
    @location(10) region_bottom: vec4<f32>,
    // Far-scene cull band [lo, hi], metres (render::mesh::NO_CULL = never).
    @location(11) cull: vec2<f32>,
    // Far scene's NEAR edge band, metres (render::mesh::NO_CULL_NEAR = 0 = never).
    @location(12) cull_near: vec2<f32>,
    // render::LightPath.
    @location(13) light: u32,
    // render::Fade [begin, end, near] metres, opacity (render::mesh::NO_FADE = never).
    @location(14) fade: vec4<f32>,
    // The point-light table records this instance takes, 0 = none.
    @location(15) lights: vec4<u32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // Radial distance from the eye, for the far-scene cull and fades.
    @location(3) view_dist: f32,
    // Per-instance, so it is the same value across the whole primitive.
    @location(4) cull: vec2<f32>,
    @location(5) cull_near: vec2<f32>,
    @location(6) @interpolate(flat) light: u32,
    // World position, read by the water's two entry points only.
    @location(7) world_pos: vec3<f32>,
    // The instance's fade alpha (`fade_alpha`); 1 = drawn whole.
    @location(8) @interpolate(flat) fade: f32,
    // PLANAR view depth (clip w), the fog's coordinate (`fog_amount`).
    @location(9) fog_depth: f32,
    // The complete per-vertex material lighting in display units.
    @location(10) lighting: vec3<f32>,
    // The depth `color.rgb` and `lighting` are weighted by (`affine_w`); 0 on a
    // draw that blends them in perspective.
    @location(11) wc: f32,
    @location(12) @interpolate(flat) region_top: vec4<f32>,
    @location(13) @interpolate(flat) region_bottom: vec4<f32>,
    @location(14) @interpolate(flat) bloom_gain: f32,
};

// The PS2's vertex-colour blend (card BPRL, `analysis/re-vertex-colour-interp.md`
// §3-§5 [O]): the GS blends a triangle's vertex colour linearly in SCREEN
// space, and the VU1 clipper cuts a triangle only beyond the guard band or the
// near plane. A GPU blends in perspective, which carries the colour of a
// vertex under the camera far up a big floor. A model draw's vertex colour
// (rgb) and point sum therefore go out as a * wc beside wc and the fragment
// stage divides: weights beta * wc, the screen-space ones for a vertex in
// view, a convex mix always (plain `@interpolate(linear)` extrapolates across
// a triangle with a vertex behind the eye). wc is the vertex's depth, no
// nearer than where its view ray meets the guard band, or the near plane.
// A NAMED DEVIATION from perspective shading; AFFINE_COLOUR = false switches
// it off. Not taken by terrain, sky, water or glow, and only rgb is weighted:
// a vertex's alpha stays perspective-interpolated (§8, unmeasured).
// The CPU twin and its referee: `render::affine`.
const AFFINE_COLOUR: bool = true;
// `Instance::light`'s bit for "this draw's pass takes the blend"
// (`render::affine::AFFINE_BIT`); the low byte is the `render::LightPath`.
const AFFINE_BIT: u32 = 0x100u;
const AFFINE_NEAR: f32 = 0.1;
// `Instance::light`'s bit for a framed draw (`render::normal_matrix::FRAMED_BIT`).
const FRAMED_BIT: u32 = 0x400u;

fn affine_w(clip: vec4<f32>, light: u32) -> f32 {
    let path = light & 0xffu;
    if !AFFINE_COLOUR || (light & AFFINE_BIT) == 0u || (path > LIGHT_UNLIT_ADD && path != LIGHT_CHARACTER && path != LIGHT_VERTEX_LIT) {
        return 0.0;
    }
    return max(max(clip.w, AFFINE_NEAR), max(abs(clip.x) * globals.guard_x, abs(clip.y) * globals.guard_y));
}

// The fragment side: a * wc and wc, both blended in perspective, back to a.
fn unweight(a: vec3<f32>, wc: f32) -> vec3<f32> {
    if wc > 0.0 {
        return a / wc;
    }
    return a;
}

fn affine_in(v: VsOut) -> VsOut {
    var o = v;
    o.color = vec4<f32>(unweight(v.color.rgb, v.wc), v.color.a);
    o.lighting = unweight(v.lighting, v.wc);
    return o;
}

// BF2's point-light term (card BPNT, `analysis/re-point-lights.md` §7 [O];
// VU1 0x23a-0x2a0), per vertex as the PS2 computes it, for the instance's
// <= 4 lights:
//     sum += C * ((1 + N.L^)/2)^2 * (1 - min(1, d^2/r^2))^2
// in GS units; the fragment stage adds it to the draw's light
// (`gs_lit`). The VU's 0.5/d is a fast reciprocal root, up to ~9 % high;
// this one is exact -- a stated deviation.
fn point_sum(p: vec3<f32>, normal: vec3<f32>, lights: vec4<u32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    if all(lights == vec4<u32>(0u)) {
        return sum;
    }
    let n = normalize(normal);
    for (var k = 0u; k < 4u; k++) {
        let i = lights[k];
        if i == 0u {
            continue;
        }
        let l = points.lights[i];
        let to = l.pos_inv_r2.xyz - p;
        let d2 = dot(to, to);
        let fall = 1.0 - min(d2 * l.pos_inv_r2.w, 1.0);
        let s = 0.5 + 0.5 * dot(to, n) * inverseSqrt(max(d2, 1e-12));
        sum += l.color.rgb * (s * s * fall * fall);
    }
    return sum;
}

fn mesh_clip(pos: vec4<f32>, light: u32) -> vec4<f32> {
    if (light & 0xffu) == LIGHT_IFACE {
        return globals.iface_view_proj * pos;
    }
    return globals.view_proj * pos;
}

fn mesh_eye_delta(pos: vec3<f32>, light: u32) -> vec3<f32> {
    if (light & 0xffu) == LIGHT_IFACE {
        return pos;
    }
    return pos - globals.camera_pos;
}

// True for rotation + uniform scale (mirrors too), and for a zero matrix.
fn uniform_orthogonal(model: mat4x4<f32>) -> bool {
    let c0 = model[0].xyz;
    let c1 = model[1].xyz;
    let c2 = model[2].xyz;
    let l0 = dot(c0, c0);
    let l1 = dot(c1, c1);
    let l2 = dot(c2, c2);
    let max_l = max(l0, max(l1, l2));
    let scale_diff = max(abs(l0 - l1), max(abs(l1 - l2), abs(l2 - l0)));
    let ortho_err = max(abs(dot(c0, c1)), max(abs(dot(c1, c2)), abs(dot(c2, c0))));
    return max_l <= 0.0 || (scale_diff <= 1e-5 * max_l && ortho_err <= 1e-5 * max_l);
}

// Inverse-transpose of the upper 3x3 for non-uniform scale or shear; direct
// multiply for rotation + uniform scale so uniform-scale draws stay bit-equal.
fn normal_matrix_mul(model: mat4x4<f32>, n: vec3<f32>) -> vec3<f32> {
    if uniform_orthogonal(model) {
        return (model * vec4<f32>(n, 0.0)).xyz;
    }
    let c0 = model[0].xyz;
    let c1 = model[1].xyz;
    let c2 = model[2].xyz;
    let max_l = max(dot(c0, c0), max(dot(c1, c1), dot(c2, c2)));
    let inv_s = inverseSqrt(max_l);
    let a0 = c0 * inv_s;
    let a1 = c1 * inv_s;
    let a2 = c2 * inv_s;
    let cof0 = cross(a1, a2);
    let cof1 = cross(a2, a0);
    let cof2 = cross(a0, a1);
    let det = dot(a0, cof0);
    if abs(det) <= 1e-7 {
        return (model * vec4<f32>(n, 0.0)).xyz;
    }
    let t = (cof0 * n.x + cof1 * n.y + cof2 * n.z) / det;
    let t_len2 = dot(t, t);
    if t_len2 <= 1e-24 {
        return vec3<f32>(0.0);
    }
    return t * (length(n) * inverseSqrt(t_len2));
}

// A framed draw (first-person arms and weapon): the model is eye * S * T, S
// the view's stretch of the camera's x and y. In the camera frame each row of
// S * T is a row of T times its stretch, so unit rows give T back: lit as if
// unstretched. The CPU twin: `render::normal_matrix::framed_normal`.
fn framed_normal(model: mat4x4<f32>, n: vec3<f32>) -> vec3<f32> {
    if uniform_orthogonal(model) {
        return (model * vec4<f32>(n, 0.0)).xyz;
    }
    let eye = mat3x3<f32>(globals.eye_axes[0].xyz, globals.eye_axes[1].xyz, globals.eye_axes[2].xyz);
    let rows = transpose(transpose(eye) * mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz));
    let turn = transpose(mat3x3<f32>(
        rows[0] * inverseSqrt(max(dot(rows[0], rows[0]), 1e-24)),
        rows[1] * inverseSqrt(max(dot(rows[1], rows[1]), 1e-24)),
        rows[2] * inverseSqrt(max(dot(rows[2], rows[2]), 1e-24)),
    ));
    return eye * (turn * n);
}

// An instance's normal: framed or by the normal matrix.
fn instance_normal(model: mat4x4<f32>, n: vec3<f32>, light: u32) -> vec3<f32> {
    if (light & FRAMED_BIT) != 0u {
        return framed_normal(model, n);
    }
    return normal_matrix_mul(model, n);
}

// A skinned normal: the blended joint matrix turns it directly, as before
// (a blend of turns is not orthogonal, but that is how the skin is lit).
// Only a stretched instance matrix takes instance_normal.
fn skinned_normal(model: mat4x4<f32>, skin: mat4x4<f32>, n: vec3<f32>, light: u32) -> vec3<f32> {
    if uniform_orthogonal(model) {
        return ((model * skin) * vec4<f32>(n, 0.0)).xyz;
    }
    return instance_normal(model, (skin * vec4<f32>(n, 0.0)).xyz, light);
}

fn mesh_vertex(in: VsIn) -> VsOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    var out: VsOut;
    let world_pos = model * vec4<f32>(in.position, 1.0);
    out.clip_pos = mesh_clip(world_pos, in.light);
    out.world_normal = instance_normal(model, in.normal, in.light);
    out.uv = in.uv;
    out.color = in.color * in.inst_color;
    // A self-lit BF2 segment's colour word replaces the draw's (card GLOW):
    // no instance tint.
    let path = in.light & 0xffu;
    out.bloom_gain = in.inst_color.a;
    if path == LIGHT_GLOW {
        out.color = in.color;
    }
    out.view_dist = length(mesh_eye_delta(world_pos.xyz, in.light));
    out.fog_depth = out.clip_pos.w;
    out.world_pos = world_pos.xyz;
    out.cull = in.cull;
    out.cull_near = in.cull_near;
    out.light = path;
    out.region_top = in.region_top;
    out.region_bottom = in.region_bottom;
    out.fade = fade_alpha(in.m3.xyz, in.fade);
    out.lighting = vertex_lighting(out, in.lights);
    out.wc = affine_w(out.clip_pos, in.light);
    if out.wc > 0.0 {
        out.color = vec4<f32>(out.color.rgb * out.wc, out.color.a);
        out.lighting = out.lighting * out.wc;
    }
    return out;
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    return mesh_vertex(in);
}

@vertex
fn vs_speckle(in: VsIn) -> VsOut {
    var out = mesh_vertex(in);
    out.color = in.inst_color;
    return out;
}

@vertex
fn vs_sky_bloom(in: VsIn) -> VsOut {
    var out = mesh_vertex(in);
    out.clip_pos.z = 0.0;
    return out;
}

// The terrain foliage's fade (`render::Fade`, analysis/re-foliage.md §6):
// by the HORIZONTAL distance from the instance's origin to the eye, 1 up to
// `begin`, linear to 0 at `end`, and max(d / near, 0.1)^2 nearer than `near`.
// Per instance, as the PS2 computes it once per instance. Times the
// instance's opacity (`f.w`): 1 for the foliage, a constant for the chase
// camera's see-through props (`render::Fade::see_through`, ours).
fn fade_alpha(origin: vec3<f32>, f: vec4<f32>) -> f32 {
    let d = length(origin.xz - globals.camera_pos.xz);
    if d > f.x {
        return clamp((f.y - d) / max(f.y - f.x, 1e-6), 0.0, 1.0) * f.w;
    }
    if f.z > 0.0 && d < f.z {
        let r = max(d / f.z, 0.1);
        return r * r * f.w;
    }
    return f.w;
}

// The 4x4 Bayer threshold of a pixel, in (0, 1).
fn bayer4(p: vec2<f32>) -> f32 {
    let x = u32(p.x) & 3u;
    let y = u32(p.y) & 3u;
    let a = x ^ y;
    let v = ((a & 1u) << 3u) | ((y & 1u) << 2u) | (a & 2u) | ((y & 2u) >> 1u);
    return (f32(v) + 0.5) / 16.0;
}

// PS2 detail modulation. The GS multiplies the two texels as stored, i.e. in
// gamma space; `detail_factor_display` returns the raw `detail.a * 2` multiplier
// for display-unit shading paths, and `detail_factor` raises it to 2.2 for the
// linear unlit/glow paths. Alpha is untouched — the alpha test must see the
// base alpha.
fn detail_factor_display(uv: vec2<f32>) -> f32 {
    if material.detail.y == 0.0 || material.detail.w > 0.0 {
        return 1.0;
    }
    return textureSample(t_detail, s_color, uv * material.detail.x).a * 2.0;
}

fn detail_factor(uv: vec2<f32>) -> f32 {
    let d = detail_factor_display(uv);
    if d == 1.0 {
        return 1.0;
    }
    return pow(d, 2.2);
}

// OPAQUE and BLEND draws: no alpha test at all. An OPAQUE material's alpha is
// not a mask (grime, specular, a scroll ramp) and reading it as one is what
// shredded the Kamino crates; a BLEND material's alpha is the composite
// weight and testing it would delete the surface.
@fragment
fn fs_main(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw);
    far_cull(in);
    return stored(shade(in));
}

// The far-scene cull: a draw carrying a cull distance is not drawn past it,
// and one carrying a NEAR edge is not drawn nearer than it.
// The PS2 ends its NEAR scene at a camera frustum whose far plane is
// `NearSceneRange[2]` -- that is where its heightfield stops -- and culls
// far-scene draws (world models by bounding sphere, the water's low-res pass,
// the LOWR sheet) at `FarSceneRange` (`analysis/re-fog.md` 2.5,
// `analysis/re-lowr.md` 2.2 [V]). `game::viewer::far_cull` picks the distance
// per draw; the two DEVIATIONS from the ELF are that this is one radial test
// per fragment rather than a planar clip plus a per-object sphere test, and
// that a culled draw leaves the frame's clear colour behind it rather than
// the PS2's far-scene buffer. NO sky draw ever reaches here.
// The near edge is for far-scene draws only: the PS2 draws the `LOWR` sheet into a
// SEPARATE far-scene buffer the near scene composites over, so its overlap
// with the heightfield costs it nothing; one depth buffer has to cut the
// overlap instead (`game::viewer::lowres_range`). A geometry's LOWD
// extension (card UTAS) takes the same edge at `NearSceneRange[1]`, the far
// scene's reach. NO_CULL_NEAR is 0, so the test is a no-op for every other draw.
// Each edge is a band [lo, hi] (`render::draw::instance_cull`), read at ONE
// dithered point per pixel; every draw's band has width 0 today (the far
// scene's model / LOWD switch picks a whole draw on the CPU,
// `render::LodSwitch`). `render::fragment_kept` is this test in Rust.
fn far_cull(in: VsOut) {
    if !CULLS {
        return;
    }
    if globals.water_clip_on > 0.5 && in.world_pos.y < globals.water_clip_y {
        discard;
    }
    let u = bayer4(in.clip_pos.xy);
    if in.view_dist > mix(in.cull.x, in.cull.y, u)
        || in.view_dist < mix(in.cull_near.x, in.cull_near.y, u) {
        discard;
    }
    // A fading instance (`fade_alpha`) as an ordered dither: the PS2 blends
    // that alpha, the port screens it (`render::Fade`, PROVISIONAL). Every
    // draw without a fade carries 1.0 and never reaches the test.
    if in.fade < 1.0 && in.fade <= bayer4(in.clip_pos.xy) {
        discard;
    }
}

// The PS2's alpha-test cutoff in DISC alpha terms (the lead's [D]
// composition of two [V] facts, `analysis/RE_LOG.md` "Alpha-test cutoff in
// disc terms"):
//   * a cutout (0x02) segment is tested ATST GEQUAL at AREF 0x60 = 96 on the
//     GS's 0..0x80 scale, TFX MODULATE, so the tested alpha is At * Av >> 7,
//     and the opaque vertex colour these draws carry gives
//     Av = (0xff * 0xff >> 8 + 1) >> 1 = 0x7f (`analysis/re-material-flags.md`
//     §2 "Texture function", §3 for the colour);
//   * the `pal_` loader uploads every CLUT alpha as At = (A * 0x81) >> 8, so
//     the disc's 0xff is the GS's 0x80 (`analysis/re-hud-icons.md` §1
//     citation 3).
// A texel survives iff ((A * 129 >> 8) * 127 >> 7) >= 96, i.e. A >= 193
// (191 if Av were a full 0x80; the cited formula gives 0x7f, so 193). The
// literal sits between 192/255 = 0.75294 and 193/255 = 0.75686, ~1000 float
// ULPs clear of the lower one, so 192 is discarded and 193 kept.
// `bake::detail::ALPHA_TEST` is the same number in 8 bits;
// `alpha_test_threshold_matches_the_shader` reads this line and pins both to
// the composition for every alpha.
const MASK_CUTOFF: f32 = 0.753;

// Surfaces and their bloom mask share the same material clock.
fn material_uv(uv: vec2<f32>) -> vec2<f32> {
    return uv + material.scroll.xy * globals.material_time + material.offset.xy;
}

// MASK draws: the disc's cutout materials (leaves, bamboo, banners, grates).
// A self-lit BF2 segment (`LIGHT_GLOW`) tests its overridden As against the
// same AREF 0x60 — disc alpha >= 98 under the full vertex alpha
// (`analysis/re-glow.md` §1.3 [D]).
fn mask_test(in: VsOut) {
    let uv = material_uv(in.uv);
    let texel = textureSample(t_color, s_color, uv);
    if in.light == LIGHT_GLOW {
        if glow_as(texel.a, in.color.a) < 96.0 {
            discard;
        }
        return;
    }
    let base = texel * in.color;
    if base.a < MASK_CUTOFF {
        discard;
    }
}

// BF2's self-lit alpha (`render::LightPath::Glow`, `analysis/re-glow.md`
// §1.2): As = min(255, At * Av >> 7) on the GS's scale, At = A * 129 >> 8
// the CLUT upload of the texel's disc alpha A, Av the VU1's vertex alpha
// (the vertex colour's alpha x 255, `bake::glb::glow_vertex_alpha`).
fn glow_as(tex_a: f32, vert_a: f32) -> f32 {
    let at = floor(round(tex_a * 255.0) * 129.0 / 256.0);
    let av = round(vert_a * 255.0);
    return min(255.0, floor(at * av / 128.0));
}

@fragment
fn fs_mask(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw);
    far_cull(in);
    mask_test(in);
    return stored(shade(in));
}

// The `LOWR` far-LOD sheet's alpha test (`render::DrawLayer::FarSheet`, queue
// CLN5), in DISC alpha terms — `MASK_CUTOFF`'s composition with the sheet's
// own numbers: TEST 0x5010b is ATST GEQUAL at AREF 0x10 (`analysis/re-lowr.md`
// 2.2 [V]); the draw's base colour is 0x80808080, so Av = 0x80 and the tested
// alpha is At itself (TFX MODULATE, TCC 1 — the engine's one texture path,
// `re-water-alpha.md` 0, [D] for this draw); the CLUT upload gives
// At = (A * 0x81) >> 8. A texel survives iff A >= 32. PROVISIONAL [D].
const SHEET_CUTOFF: f32 = 0.1235;

// The `LOWR` sheet: UNLIT — base colour 0x80808080 is GS unity and the disc
// stores no normal (`analysis/re-lowr.md` 1/2.2 [V]) — alpha-tested at its own
// AREF, and fogged like any far-scene draw (`apply_fog`). The
// texture times the vertex/instance colour, nothing else. No `_fade` twin: a
// map with no far layer draws no sheet (`game::viewer::lowres_range`).
@fragment
fn fs_far_sheet(in: VsOut) -> @location(0) vec4<f32> {
    far_cull(in);
    let base = textureSample(t_color, s_color, in.uv) * in.color;
    if base.a < SHEET_CUTOFF {
        discard;
    }
    return stored(vec4<f32>(apply_fog(base.rgb, in.fog_depth), 1.0));
}

fn shade(in: VsOut) -> vec4<f32> {
    let c = shade_unfogged(in);
    return vec4<f32>(apply_fog(c.rgb, in.fog_depth), c.a);
}

