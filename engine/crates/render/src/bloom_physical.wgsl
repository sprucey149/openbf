// Physical bloom (#198, bloom_physical.rs): a dual-filter mip chain over the
// HDR world. Each down pass halves the image with five taps; the first also
// keeps only the light above 1.0. Each up pass adds an eight-tap tent of the
// smaller level onto the next larger one (additive blend). The tone map adds
// the half-size level to the world before the tone curve.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;

// True for the first down pass: it reads the world and keeps light above 1.
override PREFILTER: bool = false;

// The world stores display values; only the part above white (1.0) blooms, so
// nothing Medium shows unclipped adds any. It fades in over a soft knee from
// 1.0 to 1.2 round this threshold. OURS, PROVISIONAL, measure: by eye on a
// bright map (bf1_hot1 snow) at High.
const THRESHOLD: f32 = 1.1;
const KNEE: f32 = 0.1;
// One texel's most: a single very bright texel would flicker as it moves.
const CAP: f32 = 64.0;

struct BloomOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_chain(@builtin(vertex_index) i: u32) -> BloomOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: BloomOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// The part of `c` above the threshold, with a quadratic knee.
fn keep(c_in: vec3<f32>) -> vec3<f32> {
    let c = min(max(c_in, vec3<f32>(0.0)), vec3<f32>(CAP));
    let b = max(c.r, max(c.g, c.b));
    var soft = clamp(b - THRESHOLD + KNEE, 0.0, 2.0 * KNEE);
    soft = soft * soft / (4.0 * KNEE);
    return c * (max(soft, b - THRESHOLD) / max(b, 1e-4));
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(src, smp, uv, 0.0).rgb;
    if PREFILTER {
        return keep(c);
    }
    return c;
}

@fragment
fn fs_down(in: BloomOut) -> @location(0) vec4<f32> {
    let d = 1.0 / vec2<f32>(textureDimensions(src));
    var sum = tap(in.uv) * 4.0;
    sum += tap(in.uv + vec2<f32>(-d.x, -d.y));
    sum += tap(in.uv + vec2<f32>(d.x, -d.y));
    sum += tap(in.uv + vec2<f32>(-d.x, d.y));
    sum += tap(in.uv + vec2<f32>(d.x, d.y));
    return vec4<f32>(sum * 0.125, 1.0);
}

@fragment
fn fs_up(in: BloomOut) -> @location(0) vec4<f32> {
    let h = 0.5 / vec2<f32>(textureDimensions(src));
    var sum = tap(in.uv + vec2<f32>(-2.0 * h.x, 0.0));
    sum += tap(in.uv + vec2<f32>(2.0 * h.x, 0.0));
    sum += tap(in.uv + vec2<f32>(0.0, -2.0 * h.y));
    sum += tap(in.uv + vec2<f32>(0.0, 2.0 * h.y));
    sum += tap(in.uv + vec2<f32>(-h.x, -h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    sum += tap(in.uv + vec2<f32>(h.x, h.y)) * 2.0;
    return vec4<f32>(sum / 12.0, 1.0);
}
