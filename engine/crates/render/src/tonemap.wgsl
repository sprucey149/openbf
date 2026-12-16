// The High tiers' tone map (#198, `tonemap.rs`), appended to world_scale.wgsl:
// one full-screen pass reads the HDR world target (linear light, Rgba16Float)
// and writes the frame. Per pixel: exposure, AgX, the colour grade LUT, then
// FXAA and the upscale, as fs_upscale and fs_fxaa do for the other tiers.
//
// AgX follows its published description: an inset matrix toward the
// primaries, a log2 encoding over a fixed range of stops, a sigmoid (the
// usual 6th order polynomial fit), then the outset matrix in linear light.
// The matrices come from tonemap.rs, which also holds the CPU twin.

struct ToneParams {
    // x = exposure; y = the physical bloom's scale (0: none); zw unused.
    e: vec4<f32>,
    inset: mat3x3<f32>,
    outset: mat3x3<f32>,
};
@group(1) @binding(0) var<uniform> tone: ToneParams;
// The grade: a 32^3 LUT of LINEAR residuals over the display cube, so the
// identity is all zeros and adds exactly nothing.
@group(1) @binding(1) var grade_lut: texture_3d<f32>;
@group(1) @binding(2) var grade_sampler: sampler;
// The physical bloom's half-size level (bloom_physical.rs), sampled with the
// grade's linear sampler; one black texel when the frame has none.
@group(2) @binding(0) var bloom_level: texture_2d<f32>;

// False leaves the grade stage out (the bench's `no:grade`).
override GRADE: bool = true;
// True for an sRGB frame (the hardware encodes); false writes display values.
override LINEAR_OUT: bool = true;

const AGX_MIN_EV: f32 = -12.47393;
const AGX_MAX_EV: f32 = 4.026069;
const LUT_SIZE: f32 = 32.0;

fn t_encode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn t_decode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

fn agx_sigmoid(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
}

// Scene light to linear display light in 0..1.
fn agx(c: vec3<f32>) -> vec3<f32> {
    var v = tone.inset * max(c * tone.e.x, vec3<f32>(0.0));
    v = clamp(log2(max(v, vec3<f32>(1e-10))), vec3<f32>(AGX_MIN_EV), vec3<f32>(AGX_MAX_EV));
    v = (v - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV);
    let shown = clamp(agx_sigmoid(v), vec3<f32>(0.0), vec3<f32>(1.0));
    return clamp(tone.outset * pow(shown, vec3<f32>(2.2)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// The world with the physical bloom added (scene light, before AgX).
fn bloomed(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if tone.e.y > 0.0 {
        return c + tone.e.y * textureSampleLevel(bloom_level, grade_sampler, uv, 0.0).rgb;
    }
    return c;
}

// The grade, then the frame's encoding.
fn finish(lin: vec3<f32>) -> vec4<f32> {
    var out = lin;
    if GRADE {
        let d = t_encode(lin);
        let at = d * ((LUT_SIZE - 1.0) / LUT_SIZE) + 0.5 / LUT_SIZE;
        out = lin + textureSampleLevel(grade_lut, grade_sampler, at, 0.0).rgb;
    }
    if LINEAR_OUT {
        return vec4<f32>(out, 1.0);
    }
    return vec4<f32>(t_encode(out), 1.0);
}

@fragment
fn fs_tonemap(in: VsOut) -> @location(0) vec4<f32> {
    return finish(agx(bloomed(world_at(in.uv).rgb, in.uv)));
}

// fs_fxaa on the tone-mapped frame, priced for the iGPU: the edge test reads
// tl(), AgX of the taps' luma alone (AgX keeps grey grey, so this is exact
// for grey and close for colour), and the blend mixes the HDR taps and maps
// the mix once. Full AgX on every tap cost about 3 ms at 1080p on the iGPU.
fn tl(c: vec3<f32>) -> f32 {
    let y = max(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)) * tone.e.x, 1e-10);
    let v = (clamp(log2(y), AGX_MIN_EV, AGX_MAX_EV) - AGX_MIN_EV) / (AGX_MAX_EV - AGX_MIN_EV);
    let v2 = v * v;
    let v4 = v2 * v2;
    let s = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
    // As luma() does: the square root of the linear display light.
    return pow(clamp(s, 0.0, 1.0), 1.1);
}

@fragment
fn fs_tonemap_fxaa(in: VsOut) -> @location(0) vec4<f32> {
    let center = world_at(in.uv).rgb;
    let texel = 1.0 / vec2<f32>(textureDimensions(world));
    let nw = tl(world_at(in.uv + texel * vec2<f32>(-0.5, -0.5)).rgb);
    let ne = tl(world_at(in.uv + texel * vec2<f32>(0.5, -0.5)).rgb);
    let sw = tl(world_at(in.uv + texel * vec2<f32>(-0.5, 0.5)).rgb);
    let se = tl(world_at(in.uv + texel * vec2<f32>(0.5, 0.5)).rgb);
    let mid = tl(center);
    let lo = min(mid, min(min(nw, ne), min(sw, se)));
    let hi = max(mid, max(max(nw, ne), max(sw, se)));
    if hi - lo < max(0.05, hi * 0.125) {
        return finish(agx(bloomed(center, in.uv)));
    }
    var dir = vec2<f32>(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    let scale = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * scale, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let near = 0.5 * (world_at(in.uv - dir * (1.0 / 6.0)).rgb + world_at(in.uv + dir * (1.0 / 6.0)).rgb);
    let wide = 0.5 * near + 0.25 * (world_at(in.uv - dir * 0.5).rgb + world_at(in.uv + dir * 0.5).rgb);
    let l = tl(wide);
    // The wide blend crossed another edge: keep the near one.
    if l < lo || l > hi {
        return finish(agx(bloomed(near, in.uv)));
    }
    return finish(agx(bloomed(wide, in.uv)));
}
