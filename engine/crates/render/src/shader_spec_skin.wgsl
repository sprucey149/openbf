// SPECULAR draws (`render::DrawLayer::Spec`, queue SPEC): the second pass
// the disc draws right after a specular segment's base, ADDED over it
// (`analysis/re-specular-pass.md`, every claim [O], so PROVISIONAL):
//   * vs_spec: the tex-gen, per vertex as the VU1 does it (§3). R = 2(N.I)N - I
//     with I the unit eye -> vertex ray, then t = 0.5 + 0.5 d with
//     d = 2(X.L)(X.R) - L.R -- the disc dots the light in a camera frame whose
//     up and back axes are negated against R's (§4); `spec.mirror` = 0 takes
//     the consistent d = L.R. s = power / 255 rides in the instance alpha.
//     The table REPEATs, so s past 1 wraps (power 255 -> column 0).
//   * fs_spec: the GS's add, Cs * Ad + Cd with Cs = min(1, T * rgb) (TFX
//     MODULATE over a flat unlit colour, §2) and Ad the BASE pass's own
//     alpha -- its texel's, since the base writes it to the PSMCT32 frame
//     (§6). The GS adds in its gamma units; the target here is linear, so
//     this recomputes the base's colour (`shade_unfogged`, the same inputs
//     the base draw had), adds in gamma, and returns the linear difference
//     for an additive (One, One) blend. The fog and the far fade are applied
//     to both sides of the difference -- PROVISIONAL, [H]: whether BF1 fogs a
//     Specular segment is not read (§7), and BF2 draws the pass only in the
//     near scene, where its fog never reaches (the viewer culls the pass
//     there).
@group(3) @binding(0) var t_spec: texture_2d<f32>;
@group(3) @binding(1) var s_spec: sampler;
struct SpecParams {
    // The camera's screen-right axis, world space.
    cam_right: vec3<f32>,
    // 1 = the disc's mirrored light, 0 = the consistent one.
    mirror: f32,
    // 1 = `t_pc_cube` holds the PC cube's +Y face (`render::Renderer::
    // set_pc_spec_cube`), 0 = none, and a PC bump pass adds nothing.
    pc_cube: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};
@group(3) @binding(2) var<uniform> spec: SpecParams;
@group(3) @binding(3) var t_pc_cube: texture_2d<f32>;

struct VsSpecOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // The BASE draw's colour: the vertex colour alone, because every base
    // draw the viewer makes carries a white instance colour.
    @location(2) color: vec4<f32>,
    @location(3) view_dist: f32,
    @location(4) cull: vec2<f32>,
    @location(5) cull_near: vec2<f32>,
    // xy = the table coordinate; for a PC environment draw, xyz = the
    // world reflection its cube is read along.
    @location(6) spec_uv: vec3<f32>,
    @location(7) spec_rgb: vec3<f32>,
    // The base draw's `render::LightPath`, so `fs_spec` recomputes the base
    // colour the base draw had.
    @location(8) @interpolate(flat) light: u32,
    // The base draw's fade, so the pass screens the same pixels away.
    @location(9) @interpolate(flat) fade: f32,
    @location(10) fog_depth: f32,
    // The base draw's complete per-vertex material lighting.
    @location(11) lighting: vec3<f32>,
    // The base draw's `VsOut::wc`.
    @location(12) wc: f32,
    // The base draw's world position and light regions, for a PC bump
    // draw's per-pixel light (`bump_lit`, `pc_bump_spec`).
    @location(13) world_pos: vec3<f32>,
    @location(14) @interpolate(flat) region_top: vec4<f32>,
    @location(15) @interpolate(flat) region_bottom: vec4<f32>,
};

@vertex
fn vs_spec(in: VsIn) -> VsSpecOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    // The same expressions as `vs_main`, so the pass lands on its base's
    // depth and the LessEqual test keeps it.
    let world_pos = model * vec4<f32>(in.position, 1.0);
    let world_normal = instance_normal(model, in.normal, in.light);
    return spec_varyings(world_pos, world_normal, in.uv, in.color, in.inst_color, in.cull, in.cull_near, in.light, fade_alpha(in.m3.xyz, in.fade), in.lights, in.region_bottom, in.region_top);
}

// The skinned twin (queue SPEC2): `vs_skinned`'s expressions, so the pass
// lands on a soldier's own depth, and R from the SKINNED normal -- the disc
// runs the pass inside the one per-segment draw every RedModel takes, skinned
// included (`analysis/re-specular-pass.md` §1, [O]).
@vertex
fn vs_spec_skinned(in: VsSkinnedIn) -> VsSpecOut {
    let model = mat4x4<f32>(in.m0, in.m1, in.m2, in.m3);
    let skin = in.weights.x * palette.joints[in.joints.x]
        + in.weights.y * palette.joints[in.joints.y]
        + in.weights.z * palette.joints[in.joints.z]
        + in.weights.w * palette.joints[in.joints.w];
    let world = model * skin;
    let world_pos = world * vec4<f32>(in.position, 1.0);
    let world_normal = skinned_normal(model, skin, in.normal, in.light);
    return spec_varyings(world_pos, world_normal, in.uv, in.color, in.inst_color, in.cull, in.cull_near, in.light, 1.0, in.lights, in.region_bottom, vec4<f32>(0.0));
}

// The pass's varyings from one vertex's world position and normal: the base's
// own (clip position, colour, distance) plus the tex-gen.
fn spec_varyings(
    world_pos: vec4<f32>,
    world_normal: vec3<f32>,
    uv: vec2<f32>,
    color: vec4<f32>,
    inst_color: vec4<f32>,
    cull: vec2<f32>,
    cull_near: vec2<f32>,
    light: u32,
    fade: f32,
    lights: vec4<u32>,
    region_bottom: vec4<f32>,
    rigid_region_top: vec4<f32>,
) -> VsSpecOut {
    var out: VsSpecOut;
    out.light = light & 0xffu;
    out.fade = fade;
    var base: VsOut;
    base.world_pos = world_pos.xyz;
    base.world_normal = world_normal;
    base.color = color;
    base.light = out.light;
    base.region_top = rigid_region_top;
    base.region_bottom = region_bottom;
    if (light & LIGHT_REGION) != 0u {
        base.region_top = region_top(cull, cull_near);
        base.region_bottom = region_bottom;
    }
    out.lighting = vertex_lighting(base, lights);
    out.world_pos = world_pos.xyz;
    out.region_top = base.region_top;
    out.region_bottom = base.region_bottom;
    out.clip_pos = mesh_clip(world_pos, light);
    out.world_normal = world_normal;
    out.uv = uv;
    out.color = color;
    out.wc = affine_w(out.clip_pos, light);
    if out.wc > 0.0 {
        out.color = vec4<f32>(color.rgb * out.wc, color.a);
        out.lighting = out.lighting * out.wc;
    }
    let eye_delta = mesh_eye_delta(world_pos.xyz, light);
    out.view_dist = length(eye_delta);
    out.fog_depth = out.clip_pos.w;
    out.cull = cull;
    out.cull_near = cull_near;
    if (light & LIGHT_REGION) != 0u {
        out.cull = vec2<f32>(1.0e9);
        out.cull_near = vec2<f32>(0.0);
    }

    let n = normalize(world_normal);
    let i = normalize(eye_delta);
    let r = 2.0 * dot(n, i) * n - i;
    let l = normalize(globals.sun_dir);
    var d = dot(l, r);
    if spec.mirror > 0.5 {
        d = 2.0 * dot(spec.cam_right, l) * dot(spec.cam_right, r) - d;
    }
    out.spec_uv = vec3<f32>(inst_color.a, 0.5 + 0.5 * d, 0.0);
    if material.bump.y > 0.5 {
        // The PC's vertex R = I - 2 (I.N) N, I = eye -> vertex.
        out.spec_uv = i - 2.0 * dot(n, i) * n;
    }
    out.spec_rgb = inst_color.rgb;
    return out;
}

// sRGB transfer, both ways (the exact curve, not gamma 2.2: the target's own
// encode is the exact one, and the difference below must vanish where the
// add does).
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// The PC's specular pass for a bump draw (`analysis/re-pc-bump.md` §3):
// `0x702480` binds the NORMAL map to stage 0 and `0x702df0` draws once per
// directional light through `specularlighting_shader.xml` ps004:
//     lobe = dot(cube.rgb, c1.rgb) + cube.a * c1.a
//     out  = lobe * c0 * c2 * v0.w * lrp(c0.w, t0.w, 1)
// cube = `specularcubemap` at N_b in vs044's frame (X = T without its H part,
// Y = H = normalize(V - L), Z = T x H), c0 the material's specular colour
// (`in.spec_rgb`), c1 `0x701ff0`'s channel select of its power, c2 the light
// colour, v0.w the vertex normal's front test, and the gloss lerp the normal
// map's alpha (`bake::bump` folds c0.w into it). Each pass adds One/One, so
// the sum clamps once (`fs_spec`).
//
// OURS: H per pixel, not vs044's per-vertex frame interpolated.
// replace: the interpolated frame, if a still shows the per-vertex lobe.
// trace: the per-light float `0x702df0` folds into c2 and its light flag
// 0x800; both read as 1 / every directional light here, the sun and Light2.
fn pc_spec_select(power: f32) -> vec4<f32> {
    let t = (power - 10.0) * (1.0 / 90.0);
    var c: vec4<f32>;
    if t < 0.33333298563957214 {
        let s = 3.000030040740967 * t;
        c = vec4<f32>(1.0 - s, s, 0.0, 0.0);
    } else if t < 0.6666659712791443 {
        let s = (t - 0.3333300054073334) * 3.000030040740967;
        c = vec4<f32>(0.0, 1.0 - s, s, 0.0);
    } else {
        let s = (t - 0.6666600108146667) * 3.000030040740967;
        c = vec4<f32>(0.0, 0.0, 1.0 - s, s);
    }
    return clamp(c, vec4<f32>(-1.0), vec4<f32>(1.0));
}

fn pc_spec_light(f: BumpFrame, v: vec3<f32>, travel: vec3<f32>, color_g: vec3<f32>, c1: vec4<f32>, c0: vec3<f32>) -> vec3<f32> {
    let h = unit_or(v - travel, f.n);
    let x = unit_or(f.t - h * dot(h, f.t), vec3<f32>(0.0));
    let z = unit_or(cross(f.t, h), vec3<f32>(0.0));
    let d = vec3<f32>(dot(f.nb, x), dot(f.nb, h), dot(f.nb, z));
    if d.y <= 0.0 || d.y < max(abs(d.x), abs(d.z)) {
        return vec3<f32>(0.0);
    }
    let st = (vec2<f32>(d.x, d.z) / d.y + vec2<f32>(1.0)) * 0.5;
    let cube = textureSampleLevel(t_pc_cube, s_spec, st, 0.0);
    let lobe = clamp(dot(cube.rgb, c1.rgb) + cube.a * c1.a, -1.0, 1.0);
    let front = bump_front(f.n, -travel);
    let c2 = min(color_g, vec3<f32>(1.0));
    return clamp(lobe * c0 * c2 * (front * f.gloss), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn pc_bump_spec(in: VsSpecOut, f: BumpFrame) -> vec3<f32> {
    if spec.pc_cube < 0.5 {
        return vec3<f32>(0.0);
    }
    let c1 = pc_spec_select(in.spec_uv.x * 255.0);
    let c0 = min(in.spec_rgb, vec3<f32>(1.0));
    let v = unit_or(-mesh_eye_delta(in.world_pos, in.light), f.n);
    let w = bump_weights(in.region_top, in.region_bottom);
    var add = pc_spec_light(f, v, globals.sun_dir, linear_to_srgb(globals.sun_color) * w.x, c1, c0);
    if any(globals.light2_color != vec3<f32>(0.0)) {
        add += pc_spec_light(f, v, normalize(globals.light2_dir), linear_to_srgb(globals.light2_color) * w.y, c1, c0);
    }
    return add;
}

// The PC's environment pass (`analysis/re-pc-envmap.md`): `0x702c06` gives
// the cube one light slot of colour 1, and `specularlighting_shader.xml`
// ps003 with its vertex shader writes
//     out = cube(R) * c0, alpha = t0.a
// c0 the material's specular colour (`in.spec_rgb`), added One/One under the
// alpha test of `0x7021a0` (reference 0x7f).
// PROVISIONAL: the test's compare is GREATER, which the pass's own state block
// leaves as it finds it. trace: the last `D3DRS_ALPHAFUNC` write before it.
// OURS: the base texture's sampler reads the cube, and the per-instance byte
// `0x702720` scales c0 by is read as 1.
fn pc_env_spec(in: VsSpecOut) -> vec3<f32> {
    let uv = material_uv(in.uv);
    let alpha = textureSample(t_color, s_color, uv).a;
    let cube = textureSample(t_env, s_color, in.spec_uv).rgb;
    if alpha <= 127.0 / 255.0 {
        return vec3<f32>(0.0);
    }
    return cube * min(in.spec_rgb, vec3<f32>(1.0));
}

@fragment
fn fs_spec(in: VsSpecOut) -> @location(0) vec4<f32> {
    var b: VsOut;
    b.clip_pos = in.clip_pos;
    b.world_normal = in.world_normal;
    b.uv = in.uv;
    b.color = vec4<f32>(unweight(in.color.rgb, in.wc), in.color.a);
    b.view_dist = in.view_dist;
    b.cull = in.cull;
    b.cull_near = in.cull_near;
    b.light = in.light;
    b.fade = in.fade;
    b.fog_depth = in.fog_depth;
    b.lighting = unweight(in.lighting, in.wc);
    b.wc = 0.0;
    b.world_pos = in.world_pos;
    b.region_top = in.region_top;
    b.region_bottom = in.region_bottom;
    far_cull(b);
    let base = shade_unfogged(b);
    var add: vec3<f32>;
    if material.bump.x > 0.5 {
        let texel = textureSample(t_bump, s_color, material_uv(in.uv));
        add = pc_bump_spec(in, bump_frame(in.world_pos, in.world_normal, in.uv, texel));
    } else if material.bump.y > 0.5 {
        add = pc_env_spec(in);
    } else {
        let t = textureSample(t_spec, s_spec, in.spec_uv.xy).r;
        add = min(t * in.spec_rgb, vec3<f32>(1.0)) * clamp(base.a, 0.0, 1.0);
    }
    let before = clamp(base.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let after = srgb_to_linear(min(linear_to_srgb(before) + add, vec3<f32>(1.0)));
    let shown = clamp(apply_fog(base.rgb, in.fog_depth), vec3<f32>(0.0), vec3<f32>(1.0));
    let wanted = clamp(apply_fog(after, in.fog_depth), vec3<f32>(0.0), vec3<f32>(1.0));
    if HDR {
        let d = max(linear_to_srgb(wanted) - linear_to_srgb(shown), vec3<f32>(0.0));
        return vec4<f32>(d * far_fade(in.fog_depth), 0.0);
    }
    let delta = max(wanted - shown, vec3<f32>(0.0));
    return vec4<f32>(delta * far_fade(in.fog_depth), 0.0);
}

struct VsSkinnedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
    @location(8) inst_color: vec4<f32>,
    @location(9) joints: vec4<u32>,
    @location(10) weights: vec4<f32>,
    @location(11) cull: vec2<f32>,
    @location(12) cull_near: vec2<f32>,
    @location(13) light: u32,
    @location(14) region_bottom: vec4<f32>,
    @location(15) lights: vec4<u32>,
};

@vertex
fn vs_skinned(in: VsSkinnedIn) -> VsOut {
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
    out.lighting = vertex_lighting(out, in.lights);
    out.wc = affine_w(out.clip_pos, in.light);
    if out.wc > 0.0 {
        out.color = vec4<f32>(out.color.rgb * out.wc, out.color.a);
        out.lighting = out.lighting * out.wc;
    }
    return out;
}

// [ours] Gather only marked emissive surfaces, before display clipping.
fn bloom_light(in: VsOut) -> vec4<f32> {
    let uv = material_uv(in.uv);
    let texel = textureSample(t_color, s_color, uv);
    let base = texel * in.color;
    let gain = emission_gain(texel.a, in);
    let d = min(linear_to_srgb(base.rgb * detail_factor(uv)) * gain, vec3<f32>(2.0));
    let fogged = linear_to_srgb(apply_fog(srgb_to_linear(d), in.fog_depth));
    let coverage = select(base.a, 1.0, in.light == LIGHT_GLOW);
    return vec4<f32>(fogged * 0.5 * coverage * far_fade(in.fog_depth), max(1.0, in.bloom_gain));
}
@fragment
fn fs_bloom(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw); far_cull(in); return bloom_light(in);
}
@fragment
fn fs_bloom_mask(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw); far_cull(in); mask_test(in); return bloom_light(in);
}
