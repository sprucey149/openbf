// ── The DomeInfo frame filter (`filter.rs`, card BFLT) ──────────────────────
// `analysis/re-glow.md` §3 [O]: over the finished 3D frame, per channel in
// display bytes, out = min(1, v + gain · max(0, lowpass(v) − threshold)).
// The frame's copy is read through two views: `t_frame` in the target's
// sRGB format (linear light, for the pixels left as they were) and `t_disp`
// without the sRGB suffix (the GS's display bytes, so the box averages
// bytes, not linear light). The n × n box is separable (card ISPF):
// `fs_filter_rows` averages n texels along x into `t_rows`, `fs_filter`
// averages n of those along y, two texels a sample.
struct FilterParams {
    // x = threshold (0..1 of a display byte 255), y = gain (Intensity/128),
    p: vec4<f32>,
};
@group(0) @binding(0) var t_frame: texture_2d<f32>;
@group(0) @binding(1) var<uniform> fp: FilterParams;
@group(0) @binding(2) var t_disp: texture_2d<f32>;
@group(0) @binding(3) var t_rows: texture_2d<f32>;
// Linear, clamped to the edge: one sample half-way between two texel
// centres is their mean (its weight 1/2 is exact in the filter's fixed
// point), and an edge pair is the border texel, as the per-texel clamp.
@group(0) @binding(4) var s_pair: sampler;

// The sum of the n texels from `first` along `axis` (1,0 or 0,1) through
// `px`'s other coordinate: n/2 pair samples plus the odd one.
fn box_sum(t: texture_2d<f32>, px: vec2<i32>, axis: vec2<i32>, first: i32, n: i32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(t));
    let inv = 1.0 / vec2<f32>(size);
    let along = vec2<f32>(axis);
    let across = (vec2<f32>(px) + 0.5) * (vec2<f32>(1.0) - along);
    var sum = vec3<f32>(0.0);
    var i = 0;
    for (; i + 1 < n; i += 2) {
        // The boundary between texels first+i and first+i+1.
        let uv = (across + along * f32(first + i + 1)) * inv;
        sum += 2.0 * textureSampleLevel(t, s_pair, uv, 0.0).rgb;
    }
    if i < n {
        let q = clamp(px * (vec2<i32>(1) - axis) + axis * (first + i), vec2<i32>(0), size - 1);
        sum += textureLoad(t, q, 0).rgb;
    }
    return sum;
}

fn f_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// One triangle over the whole target.
@vertex
fn vs_filter(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// The PS2's 2:1 box at 256×224 is a box of height/224 output pixels here,
// centred on the pixel (its sub-pixel blur is below one PS2 pixel); the
// edges repeat the border texel.

// Pass 1: the mean of the n display texels along x.
@fragment
fn fs_filter_rows(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let n = i32(fp.p.z);
    if HDR {
        return vec4<f32>(box_sum_hdr(px, n) / f32(n), 1.0);
    }
    let sum = box_sum(t_disp, px, vec2<i32>(1, 0), px.x - n / 2, n);
    return vec4<f32>(sum / f32(n), 1.0);
}

// Pass 2: the mean of the n row means along y, thresholded and added.
@fragment
fn fs_filter(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let n = i32(fp.p.z);
    let low = box_sum(t_rows, px, vec2<i32>(0, 1), px.y - n / 2, n) / f32(n);
    if HDR {
        return filter_out_hdr(px, low);
    }
    if fp.p.w > 0.0 {
        let original = textureLoad(t_disp, px, 0).rgb;
        return vec4<f32>(f_srgb_to_linear(mix(original, low, fp.p.w)), 1.0);
    }
    let add = fp.p.y * max(low - vec3<f32>(fp.p.x), vec3<f32>(0.0));
    // Below the threshold the pixel is left as it was, bit for bit.
    if all(add == vec3<f32>(0.0)) {
        return textureLoad(t_frame, px, 0);
    }
    let v = textureLoad(t_disp, px, 0).rgb;
    let out = min(v + add, vec3<f32>(1.0));
    return vec4<f32>(f_srgb_to_linear(out), 1.0);
}

// Half size (`Look::half_filter`, the Low tier): as the PS2 did, the frame is
// boxed 2:1 first. Each half texel starts as the mean of its 2 x 2 display
// texels (one linear sample at their shared corner); the n-wide box then runs
// in half texels along x and along y, and the last pass reads that half-size
// low-pass back with one linear sample a pixel. fs_filter stays as it was.

// Half pass 1: along x, the means of n 2 x 2 blocks of the display copy.
@fragment
fn fs_filter_half_rows(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let hp = vec2<i32>(pos.xy);
    let n = i32(fp.p.z);
    let inv = 1.0 / vec2<f32>(textureDimensions(t_disp));
    if HDR {
        var s = vec3<f32>(0.0);
        for (var i = 0; i < n; i += 1) {
            let corner = vec2<f32>(f32(2 * (hp.x - n / 2 + i) + 1), f32(2 * hp.y + 1));
            s += f_encode(textureSampleLevel(t_disp, s_pair, corner * inv, 0.0).rgb);
        }
        return vec4<f32>(s / f32(n), 1.0);
    }
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < n; i += 1) {
        let corner = vec2<f32>(f32(2 * (hp.x - n / 2 + i) + 1), f32(2 * hp.y + 1));
        sum += textureSampleLevel(t_disp, s_pair, corner * inv, 0.0).rgb;
    }
    return vec4<f32>(sum / f32(n), 1.0);
}

// Half pass 2: along y, the means of n of pass 1's texels. Here binding 2
// (t_disp) holds pass 1's target, not the display copy.
@fragment
fn fs_filter_half_cols(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let hp = vec2<i32>(pos.xy);
    let n = i32(fp.p.z);
    let sum = box_sum(t_disp, hp, vec2<i32>(0, 1), hp.y - n / 2, n);
    return vec4<f32>(sum / f32(n), 1.0);
}

// Half pass 3, full size: the half low-pass (t_rows) at this pixel, then the
// same threshold and add as fs_filter. An even box is centred half a half
// texel up-left of its texel, so the read moves down-right by that much.
@fragment
fn fs_filter_half(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let px = vec2<i32>(pos.xy);
    let half_size = vec2<f32>(textureDimensions(t_rows));
    let shift = select(0.0, 0.5, (i32(fp.p.z) & 1) == 0);
    let low = textureSampleLevel(t_rows, s_pair, (pos.xy * 0.5 + shift) / half_size, 0.0).rgb;
    if HDR {
        return filter_out_hdr(px, low);
    }
    if fp.p.w > 0.0 {
        let original = textureLoad(t_disp, px, 0).rgb;
        return vec4<f32>(f_srgb_to_linear(mix(original, low, fp.p.w)), 1.0);
    }
    let add = fp.p.y * max(low - vec3<f32>(fp.p.x), vec3<f32>(0.0));
    if all(add == vec3<f32>(0.0)) {
        return textureLoad(t_frame, px, 0);
    }
    let v = textureLoad(t_disp, px, 0).rgb;
    let out = min(v + add, vec3<f32>(1.0));
    return vec4<f32>(f_srgb_to_linear(out), 1.0);
}

// The High tiers' HDR world (#198, `render::hdr`): the copy holds linear
// light, maybe above 1, and both `t_frame` and `t_disp` are that copy. The
// passes encode it to display units, threshold and add as above without the
// clamp at white, and write linear light back. The row means' 10-bit target
// still holds the low-pass to display white.
override HDR: bool = false;

fn f_encode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// box_sum over the copy along x, each pair encoded.
fn box_sum_hdr(px: vec2<i32>, n: i32) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(t_disp));
    let inv = 1.0 / vec2<f32>(size);
    let first = px.x - n / 2;
    let y = f32(px.y) + 0.5;
    var sum = vec3<f32>(0.0);
    var i = 0;
    for (; i + 1 < n; i += 2) {
        let uv = vec2<f32>(f32(first + i + 1), y) * inv;
        sum += 2.0 * f_encode(textureSampleLevel(t_disp, s_pair, uv, 0.0).rgb);
    }
    if i < n {
        let q = clamp(vec2<i32>(first + i, px.y), vec2<i32>(0), size - 1);
        sum += f_encode(textureLoad(t_disp, q, 0).rgb);
    }
    return sum;
}

// The last pass at `px` with the low-pass `low` (display units).
fn filter_out_hdr(px: vec2<i32>, low: vec3<f32>) -> vec4<f32> {
    let lin = textureLoad(t_frame, px, 0);
    let original = f_encode(lin.rgb);
    if fp.p.w > 0.0 {
        return vec4<f32>(f_srgb_to_linear(max(mix(original, low, fp.p.w), vec3<f32>(0.0))), 1.0);
    }
    let add = fp.p.y * max(low - vec3<f32>(fp.p.x), vec3<f32>(0.0));
    if all(add == vec3<f32>(0.0)) {
        return lin;
    }
    return vec4<f32>(f_srgb_to_linear(original + add), 1.0);
}
