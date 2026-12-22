// The High tiers' tone map (#198, `tonemap.rs`), appended to world_scale.wgsl:
// one full-screen pass reads the HDR world target (display values, maybe
// above white, Rgba16Float) and writes the frame. Per pixel: exposure, the shoulder, the colour grade
// LUT, then FXAA and the upscale, as fs_upscale and fs_fxaa do for the other
// tiers.
//
// The world is authored for the original's display, as Medium draws it, so
// the curve works in display units: each channel is itself up to KNEE and
// rolls off to white by 2 - KNEE, where Medium clips at 1. The CPU twin is in
// tonemap.rs.

struct ToneParams {
    // x = exposure; y = the physical bloom's scale (0: none); zw unused.
    e: vec4<f32>,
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

// tonemap.rs KNEE.
const KNEE: f32 = 0.9;
const LUT_SIZE: f32 = 32.0;

fn t_encode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn t_decode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

// One display value: itself up to KNEE, then a parabola with slope 1 there
// that meets white with slope 0 at 2 - KNEE.
fn shoulder(d: vec3<f32>) -> vec3<f32> {
    let over = max(d - KNEE, vec3<f32>(0.0));
    let rolled = d - over * over / (4.0 * (1.0 - KNEE));
    return select(rolled, vec3<f32>(1.0), d >= vec3<f32>(2.0 - KNEE));
}

// The world's display value to the frame's, 0..1. The exposure scales light,
// so it acts on the decoded value; at 1 it is skipped.
fn curve(c: vec3<f32>) -> vec3<f32> {
    let d = max(c, vec3<f32>(0.0));
    if tone.e.x == 1.0 {
        return shoulder(d);
    }
    return shoulder(t_encode(t_decode(d) * tone.e.x));
}

// The world with the physical bloom added (display values, before the curve).
fn bloomed(c: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if tone.e.y > 0.0 {
        return c + tone.e.y * textureSampleLevel(bloom_level, grade_sampler, uv, 0.0).rgb;
    }
    return c;
}

// The grade, then the frame's encoding, from display values.
fn finish(d: vec3<f32>) -> vec4<f32> {
    if !GRADE && !LINEAR_OUT {
        return vec4<f32>(d, 1.0);
    }
    var out = t_decode(d);
    if GRADE {
        let at = d * ((LUT_SIZE - 1.0) / LUT_SIZE) + 0.5 / LUT_SIZE;
        out += textureSampleLevel(grade_lut, grade_sampler, at, 0.0).rgb;
    }
    if LINEAR_OUT {
        return vec4<f32>(out, 1.0);
    }
    return vec4<f32>(t_encode(out), 1.0);
}

@fragment
fn fs_tonemap(in: VsOut) -> @location(0) vec4<f32> {
    return finish(curve(bloomed(world_at(in.uv).rgb, in.uv)));
}

// fs_fxaa on the tone-mapped frame: the edge test reads tl(), the taps' luma
// clipped at white, and the blend mixes the taps and maps the mix once.
fn tl(c: vec3<f32>) -> f32 {
    // luma() takes the square root of the linear light; a display value is
    // already close to it.
    return dot(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(0.2126, 0.7152, 0.0722));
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
        return finish(curve(bloomed(center, in.uv)));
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
        return finish(curve(bloomed(near, in.uv)));
    }
    return finish(curve(bloomed(wide, in.uv)));
}
