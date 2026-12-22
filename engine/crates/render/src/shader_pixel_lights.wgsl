// Point lights per pixel (issue #198, High and Ultra; `render::pixel_lights`).
// This file is joined after the world module into a module of its own, so
// the per-vertex entry points and their text stay as they were.
//
// A lit draw (one that names point lights, on a vertex-lit path other than
// the interface's) keeps every other light term per vertex and moves only
// the point sum to the fragment: the same law (`point_sum`), from the
// interpolated world position and normal, then the path's own clamp. So a
// big floor is lit where the light is, not only at its corners. Prelit
// geometry gains no sun term. A draw without point lights carries none and
// shades exactly as the per-vertex entry points do.

struct VsPxOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // A lit Prelit, Lit or Character draw carries its vertex colour here in
    // display units (`px_part`); every other draw as in `VsOut`.
    @location(2) color: vec4<f32>,
    @location(3) view_dist: f32,
    @location(4) cull: vec2<f32>,
    @location(5) cull_near: vec2<f32>,
    @location(6) @interpolate(flat) light: u32,
    @location(7) world_pos: vec3<f32>,
    @location(8) @interpolate(flat) fade: f32,
    @location(9) fog_depth: f32,
    // A lit draw: its light before the point sum and the clamp (`px_part`).
    @location(10) lighting: vec3<f32>,
    @location(11) wc: f32,
    @location(12) @interpolate(flat) region_top: vec4<f32>,
    @location(13) @interpolate(flat) region_bottom: vec4<f32>,
    @location(14) @interpolate(flat) bloom_gain: f32,
    // The point-light records the fragment sums, one per byte (records are
    // 1..=255, `MAX_POINT_LIGHTS`); 0 = shade as per vertex.
    @location(15) @interpolate(flat) lights: u32,
};

fn px_out(v: VsOut, lights: u32) -> VsPxOut {
    var o: VsPxOut;
    o.clip_pos = v.clip_pos;
    o.world_normal = v.world_normal;
    o.uv = v.uv;
    o.color = v.color;
    o.view_dist = v.view_dist;
    o.cull = v.cull;
    o.cull_near = v.cull_near;
    o.light = v.light;
    o.world_pos = v.world_pos;
    o.fade = v.fade;
    o.fog_depth = v.fog_depth;
    o.lighting = v.lighting;
    o.wc = v.wc;
    o.region_top = v.region_top;
    o.region_bottom = v.region_bottom;
    o.bloom_gain = v.bloom_gain;
    o.lights = lights;
    return o;
}

fn px_strip(p: VsPxOut) -> VsOut {
    var o: VsOut;
    o.clip_pos = p.clip_pos;
    o.world_normal = p.world_normal;
    o.uv = p.uv;
    o.color = p.color;
    o.view_dist = p.view_dist;
    o.cull = p.cull;
    o.cull_near = p.cull_near;
    o.light = p.light;
    o.world_pos = p.world_pos;
    o.fade = p.fade;
    o.fog_depth = p.fog_depth;
    o.lighting = p.lighting;
    o.wc = p.wc;
    o.region_top = p.region_top;
    o.region_bottom = p.region_bottom;
    o.bloom_gain = p.bloom_gain;
    return o;
}

// The vertex part of a lit draw's light, in display units, before the
// point sum and the clamp (`vertex_lighting` has the terms and why):
//   Prelit: the dynamic terms; `carry`: the vertex colour rides in color.rgb
//   PrelitAdd: vertex colour + the dynamic terms
//   VertexLit: the vertex colour
//   Lit, Character: ambient + sun + Light2; `carry` as Prelit
//   a PC bump draw: nothing (`bump_lit` adds its point sum)
struct PxPart {
    sum: vec3<f32>,
    vcol: vec3<f32>,
    carry: bool,
};

fn px_part(in: VsOut) -> PxPart {
    let n = normalize(in.world_normal);
    var ndotl = max(dot(n, -globals.sun_dir), 0.0);
    if globals.sun_d4 > 0.5 {
        let d = (1.0 + dot(n, -globals.sun_dir)) * 0.5;
        let d2 = d * d;
        ndotl = d2 * d2;
    }
    var sun_g = linear_to_srgb(globals.sun_color) * ndotl;
    var light2_g = vec3<f32>(0.0);
    if any(globals.light2_color != vec3<f32>(0.0)) {
        light2_g = linear_to_srgb(globals.light2_color)
            * max(dot(n, -normalize(globals.light2_dir)), 0.0);
    }
    var ambient_g = mix(
        linear_to_srgb(globals.ambient_ground),
        linear_to_srgb(globals.ambient_sky),
        n.y * 0.5 + 0.5,
    );
    if in.light == LIGHT_CHARACTER && globals.character_ambient_on > 0.5 {
        ambient_g = linear_to_srgb(globals.character_ambient);
    }
    if in.region_top.w >= 1.0 {
        ambient_g = mix(in.region_bottom.rgb, in.region_top.rgb, n.y * 0.5 + 0.5);
        sun_g *= in.region_top.w - 1.0;
        light2_g *= in.region_bottom.w;
    }
    let dynamic_g = sun_g * (1.0 - globals.sun_static)
        + light2_g * (1.0 - globals.light2_static);
    var part: PxPart;
    part.vcol = linear_to_srgb(max(in.color.rgb, vec3<f32>(0.0)));
    part.carry = false;
    switch in.light {
        case LIGHT_PRELIT: {
            part.sum = dynamic_g;
            part.carry = true;
        }
        case LIGHT_PRELIT_ADD: {
            part.sum = part.vcol + dynamic_g;
        }
        case LIGHT_VERTEX_LIT: {
            part.sum = part.vcol;
        }
        default: {
            if material.bump.x > 0.5 {
                part.sum = vec3<f32>(0.0);
            } else {
                part.sum = ambient_g + sun_g + light2_g;
                part.carry = true;
            }
        }
    }
    return part;
}

// A finished per-vertex result and the draw's lights to the fragment. Only a
// draw with lights on a path that takes them changes: its light becomes
// `px_part`, weighted as `mesh_vertex` weights it (`affine_w`).
fn px_vertex(raw: VsOut, lights: vec4<u32>) -> VsPxOut {
    var out = px_out(raw, 0u);
    if all(lights == vec4<u32>(0u)) || !vertex_lit_path(raw.light) || raw.light == LIGHT_IFACE {
        return out;
    }
    let part = px_part(affine_in(raw));
    let w = select(1.0, raw.wc, raw.wc > 0.0);
    out.lighting = part.sum * w;
    if part.carry {
        out.color = vec4<f32>(part.vcol * w, raw.color.a);
    }
    out.lights = lights.x | (lights.y << 8u) | (lights.z << 16u) | (lights.w << 24u);
    return out;
}

@vertex
fn vs_main_px(in: VsIn) -> VsPxOut {
    var plain = in;
    plain.lights = vec4<u32>(0u);
    return px_vertex(mesh_vertex(plain), in.lights);
}

// `vs_skinned`'s body (an entry point cannot be called), without its point
// sum, then `px_vertex`.
@vertex
fn vs_skinned_px(in: VsSkinnedIn) -> VsPxOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    let skin = in.weights.x * palette.joints[in.joints.x]
        + in.weights.y * palette.joints[in.joints.y]
        + in.weights.z * palette.joints[in.joints.z]
        + in.weights.w * palette.joints[in.joints.w];
    let world = model * skin;
    var out: VsOut;
    let world_pos = world * vec4<f32>(in.position, 1.0);
    out.clip_pos = mesh_clip(world_pos, in.light);
    out.world_normal = skinned_normal(model, skin, in.normal, in.light);
    out.uv = in.uv;
    out.color = in.color * in.inst_color;
    out.view_dist = length(mesh_eye_delta(world_pos.xyz, in.light));
    out.fog_depth = out.clip_pos.w;
    out.world_pos = world_pos.xyz;
    out.cull = in.cull;
    out.cull_near = in.cull_near;
    out.light = in.light & 0xffu;
    if (in.light & LIGHT_REGION) != 0u {
        out.region_top = region_top(in.cull, in.cull_near);
        out.region_bottom = in.region_bottom;
        out.cull = vec2<f32>(1.0e9);
        out.cull_near = vec2<f32>(0.0);
    }
    out.fade = 1.0;
    out.lighting = vertex_lighting(out, vec4<u32>(0u));
    out.wc = affine_w(out.clip_pos, in.light);
    if out.wc > 0.0 {
        out.color = vec4<f32>(out.color.rgb * out.wc, out.color.a);
        out.lighting = out.lighting * out.wc;
    }
    return px_vertex(out, in.lights);
}

// `point_sum`'s law over the packed records, for one pixel. It stops at the
// last record and skips a light the pixel is out of range of (its term is 0
// there), which saves most of the work on a big floor.
fn px_point_sum(p: vec3<f32>, normal: vec3<f32>, lights: u32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    let n = normalize(normal);
    var rest = lights;
    while rest != 0u {
        let i = rest & 0xffu;
        rest = rest >> 8u;
        if i == 0u {
            continue;
        }
        let l = points.lights[i];
        let to = l.pos_inv_r2.xyz - p;
        let d2 = dot(to, to);
        let r = d2 * l.pos_inv_r2.w;
        if r >= 1.0 {
            continue;
        }
        let fall = 1.0 - r;
        let s = 0.5 + 0.5 * dot(to, n) * inverseSqrt(max(d2, 1e-12));
        sum += l.color.rgb * (s * s * fall * fall);
    }
    return sum;
}

// The fragment's light: the point sum here, then the path's clamp as
// `vertex_lighting` has it. `in` is unweighted (`affine_in`). A carried
// colour is left in color.rgb: the vertex-lit shading reads only its alpha.
fn px_light(in: VsOut, lights: u32) -> vec3<f32> {
    let local = px_point_sum(in.world_pos, in.world_normal, lights);
    let top = vec3<f32>(GS_MAX);
    switch in.light {
        case LIGHT_PRELIT_ADD, LIGHT_VERTEX_LIT: {
            return clamp(in.lighting + local, vec3<f32>(0.0), top);
        }
        case LIGHT_PRELIT: {
            return min(in.color.rgb * clamp(in.lighting + local, vec3<f32>(0.0), top), top);
        }
        default: {
            if material.bump.x > 0.5 {
                return local;
            }
            // Ambient occlusion comes off the sum before the clamp here:
            // the carried colour is in display units (`ao_light` would
            // read it as linear).
            if AO {
                let sum = in.lighting - ao_px(in);
                return min(in.color.rgb * clamp(sum + local, vec3<f32>(0.0), top), top);
            }
            return min(in.color.rgb * clamp(in.lighting + local, vec3<f32>(0.0), top), top);
        }
    }
}

fn px_lit(in: VsOut, lights: u32) -> VsOut {
    var o = in;
    if lights != 0u {
        o.lighting = px_light(in, lights);
    }
    return o;
}

// `fs_main`, `fs_mask` and the three `_fade` entry points with the light
// finished per pixel.
@fragment
fn fs_main_px(raw: VsPxOut) -> @location(0) vec4<f32> {
    let in = affine_in(px_strip(raw));
    far_cull(in);
    return stored(shade(px_lit(in, raw.lights)));
}

@fragment
fn fs_mask_px(raw: VsPxOut) -> @location(0) vec4<f32> {
    let in = affine_in(px_strip(raw));
    far_cull(in);
    mask_test(in);
    return stored(shade(px_lit(in, raw.lights)));
}

@fragment
fn fs_fade_px(raw: VsPxOut) -> @location(0) vec4<f32> {
    let in = affine_in(px_strip(raw));
    far_cull(in);
    return stored(vec4<f32>(shade(px_lit(in, raw.lights)).rgb, far_fade(in.fog_depth)));
}

@fragment
fn fs_mask_fade_px(raw: VsPxOut) -> @location(0) vec4<f32> {
    let in = affine_in(px_strip(raw));
    far_cull(in);
    mask_test(in);
    return stored(vec4<f32>(shade(px_lit(in, raw.lights)).rgb, far_fade(in.fog_depth)));
}

@fragment
fn fs_blend_fade_px(raw: VsPxOut) -> @location(0) vec4<f32> {
    let in = affine_in(px_strip(raw));
    far_cull(in);
    let c = shade(px_lit(in, raw.lights));
    return stored(vec4<f32>(c.rgb, c.a * far_fade(in.fog_depth)));
}
