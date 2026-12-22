// The world target stretched over the frame (`world_scale.rs`).

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_upscale(@builtin(vertex_index) i: u32) -> VsOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VsOut;
    out.pos = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@group(0) @binding(0) var world: texture_2d<f32>;
@group(0) @binding(1) var world_sampler: sampler;

@fragment
fn fs_upscale(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(world, world_sampler, in.uv);
}

// The sky's back layers, drawn as Medium draws them, into the HDR world as
// display values (`WorldScale::sky_into`).
@fragment
fn fs_sky_back(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureLoad(world, vec2<i32>(in.pos.xy), 0).rgb;
    // The pass was cleared to black: a write there under the terrain only costs time.
    if all(c == vec3<f32>(0.0)) {
        discard;
    }
    let e = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
    return vec4<f32>(e, 1.0);
}

// FXAA (look `aa`, issue #198): the upscale and a luma edge blend in one
// pass. A console-style variant: four corner taps and the centre decide, and
// two or four more taps along the edge blend it. Flat and faint areas return
// exactly what fs_upscale returns. Corners sit half a world texel out on
// each axis (a linear tap there averages a 2x2 block), and texels are the
// world's, so it works at any world scale.

fn world_at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(world, world_sampler, uv, 0.0);
}

// Perceptual luma of a linear colour (the world target is read through its
// sRGB view).
fn luma(c: vec3<f32>) -> f32 {
    return sqrt(dot(c, vec3<f32>(0.299, 0.587, 0.114)));
}

@fragment
fn fs_fxaa(in: VsOut) -> @location(0) vec4<f32> {
    let center = textureSample(world, world_sampler, in.uv);
    let texel = 1.0 / vec2<f32>(textureDimensions(world));
    let nw = luma(world_at(in.uv + texel * vec2<f32>(-0.5, -0.5)).rgb);
    let ne = luma(world_at(in.uv + texel * vec2<f32>(0.5, -0.5)).rgb);
    let sw = luma(world_at(in.uv + texel * vec2<f32>(-0.5, 0.5)).rgb);
    let se = luma(world_at(in.uv + texel * vec2<f32>(0.5, 0.5)).rgb);
    let mid = luma(center.rgb);
    let lo = min(mid, min(min(nw, ne), min(sw, se)));
    let hi = max(mid, max(max(nw, ne), max(sw, se)));
    // OURS, PROVISIONAL, measure: edge threshold by eye on kas2 and mus1
    // at 1080p (FXAA's own defaults are 1/8 relative, 1/20 absolute).
    if hi - lo < max(0.05, hi * 0.125) {
        return center;
    }
    // The edge runs across the luma gradient.
    var dir = vec2<f32>(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = max((nw + ne + sw + se) * 0.03125, 0.0078125);
    let scale = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * scale, vec2<f32>(-8.0), vec2<f32>(8.0)) * texel;
    let near = 0.5 * (world_at(in.uv - dir * (1.0 / 6.0)) + world_at(in.uv + dir * (1.0 / 6.0)));
    let wide = 0.5 * near + 0.25 * (world_at(in.uv - dir * 0.5) + world_at(in.uv + dir * 0.5));
    let l = luma(wide.rgb);
    // The wide blend crossed another edge: keep the near one.
    let rgb = select(wide.rgb, near.rgb, l < lo || l > hi);
    return vec4<f32>(rgb, center.a);
}
