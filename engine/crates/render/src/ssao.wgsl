// Screen-space ambient occlusion (issue #198, High and Ultra; `render::ssao`).
// The renderer has no normal buffer, so the normal comes from the depth
// buffer: the nearer neighbour on each axis, crossed. Samples are scene
// points in a screen disc around the pixel; each one that rises above the
// pixel's tangent plane occludes by the sine of its rise, fading to nothing
// at the radius. A flat surface gives exactly 0. Then a depth-aware blur,
// across and then down. Output: r the occlusion, g the view depth.

struct AoParams {
    view_proj: mat4x4<f32>,
    world_from_clip: mat4x4<f32>,
    // xyz the eye, w the radius in metres.
    eye: vec4<f32>,
    // x, y: clip z = x * w + y (reverse Z); z: full-size pixels per metre
    // at view depth 1; w: the strength.
    depth: vec4<f32>,
    // x: full-size pixels per AO texel (1 or 2); y: samples.
    shape: vec4<f32>,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var<uniform> ap: AoParams;
// The blur's input (bound but unread by `fs_ao`).
@group(0) @binding(2) var src: texture_2d<f32>;

// The view depth written where there is no geometry (the sky).
const SKY_W: f32 = 60000.0;
// The disc's largest radius in full-size pixels: near the eye a radius in
// metres covers half the screen, which costs cache and finds nothing new.
const MAX_PX: f32 = 96.0;
// A sample counts only this far above the tangent plane: metres, plus a
// share of the view depth for the depth buffer's own error.
const BIAS_M: f32 = 0.01;
const BIAS_K: f32 = 0.002;
// The blur: taps each side, their weights, and the relative depth step past
// which a tap is another surface.
const BLUR_R: i32 = 4;
const BLUR_DEPTH: f32 = 0.05;

@vertex
fn vs_ao(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn full_size() -> vec2<i32> {
    return vec2<i32>(textureDimensions(depth_tex));
}

fn load_depth(q: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, q, 0);
}

fn view_w(d: f32) -> f32 {
    return ap.depth.y / (d - ap.depth.x);
}

// The world point full-size pixel `q`'s centre shows at depth `d`.
fn world_at(q: vec2<i32>, d: f32) -> vec3<f32> {
    let full = vec2<f32>(full_size());
    let ndc = vec2<f32>(
        (f32(q.x) + 0.5) / full.x * 2.0 - 1.0,
        1.0 - (f32(q.y) + 0.5) / full.y * 2.0,
    );
    let h = ap.world_from_clip * vec4<f32>(ndc, d, 1.0);
    return h.xyz / h.w;
}

// The edge from `c` to its nearer neighbour along `step` (signed as +step);
// a far marker where both neighbours are sky or off the image.
fn edge(q: vec2<i32>, step: vec2<i32>, c: vec3<f32>) -> vec3<f32> {
    let hi = full_size() - vec2<i32>(1);
    let qa = q + step;
    let qb = q - step;
    var ea = vec3<f32>(1e9);
    var eb = vec3<f32>(1e9);
    if all(qa >= vec2<i32>(0)) && all(qa <= hi) {
        let da = load_depth(qa);
        if da > 0.0 {
            ea = world_at(qa, da) - c;
        }
    }
    if all(qb >= vec2<i32>(0)) && all(qb <= hi) {
        let db = load_depth(qb);
        if db > 0.0 {
            eb = c - world_at(qb, db);
        }
    }
    return select(eb, ea, dot(ea, ea) <= dot(eb, eb));
}

@fragment
fn fs_ao(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let hi = full_size() - vec2<i32>(1);
    let q = min(vec2<i32>(pos.xy) * i32(ap.shape.x), hi);
    let d = load_depth(q);
    if d <= 0.0 {
        return vec4<f32>(0.0, SKY_W, 0.0, 0.0);
    }
    let c = world_at(q, d);
    let w = min(view_w(d), SKY_W);
    let radius = ap.eye.w;
    let r_px = min(radius * ap.depth.z / w, MAX_PX);
    let ex = edge(q, vec2<i32>(1, 0), c);
    let ey = edge(q, vec2<i32>(0, 1), c);
    if r_px < 1.0 || dot(ex, ex) > 1e16 || dot(ey, ey) > 1e16 {
        return vec4<f32>(0.0, w, 0.0, 0.0);
    }
    var n = normalize(cross(ey, ex));
    if dot(n, ap.eye.xyz - c) < 0.0 {
        n = -n;
    }
    // Interleaved gradient noise turns the spiral per pixel; the blur
    // takes the pattern out.
    let noise = fract(52.9829189 * fract(dot(pos.xy, vec2<f32>(0.06711056, 0.00583715))));
    let count = u32(ap.shape.y);
    let bias = BIAS_M + BIAS_K * w;
    let r2 = radius * radius;
    var occ = 0.0;
    for (var i = 0u; i < count; i++) {
        let t = (f32(i) + 0.5) / f32(count);
        let a = f32(i) * 2.3999632 + noise * 6.2831853;
        let r = max(r_px * sqrt(fract(t + noise * 0.37)), 1.0);
        let qs = clamp(q + vec2<i32>(round(vec2<f32>(cos(a), sin(a)) * r)), vec2<i32>(0), hi);
        let ds = load_depth(qs);
        if ds <= 0.0 {
            continue;
        }
        let v = world_at(qs, ds) - c;
        let l2 = dot(v, v);
        if l2 >= r2 {
            continue;
        }
        let rise = dot(v, n) - bias;
        if rise <= 0.0 {
            continue;
        }
        occ += rise * inverseSqrt(l2 + 1e-6) * (1.0 - l2 / r2);
    }
    occ = clamp(occ * ap.depth.w / f32(count), 0.0, 1.0);
    return vec4<f32>(occ, w, 0.0, 0.0);
}

fn blur(pos: vec4<f32>, step: vec2<i32>) -> vec4<f32> {
    let q = vec2<i32>(pos.xy);
    let hi = vec2<i32>(textureDimensions(src)) - vec2<i32>(1);
    let c = textureLoad(src, q, 0).rg;
    var sum = 0.0;
    var weight = 0.0;
    for (var i = -BLUR_R; i <= BLUR_R; i++) {
        let s = textureLoad(src, clamp(q + step * i, vec2<i32>(0), hi), 0).rg;
        // A Gaussian of sigma 2.5 taps.
        let g = exp(-f32(i * i) / 12.5);
        let same = max(0.0, 1.0 - abs(s.g - c.g) / (BLUR_DEPTH * c.g));
        sum += s.r * g * same;
        weight += g * same;
    }
    // The centre's own weight is 1, so weight > 0; all zeros stay 0.
    return vec4<f32>(sum / weight, c.g, 0.0, 0.0);
}

@fragment
fn fs_blur_x(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(pos, vec2<i32>(1, 0));
}

@fragment
fn fs_blur_y(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return blur(pos, vec2<i32>(0, 1));
}
