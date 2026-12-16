// Sun shadow cascades (issue #198, High and Ultra). Joined after
// sun_shadow.wgsl in a module of its own, so Medium's entry points above
// keep their text. Cascade 0 is the near map (light_depth, shadow.light_clip);
// cascades 1 and 2 are the far maps.

struct Cascades {
    far_clip: array<mat4x4<f32>, 2>,
    // Where each cascade's band ends, metres from the eye; w = cascade count.
    reach: vec4<f32>,
    // Depth bias of each cascade, in its map's depth units.
    bias: vec4<f32>,
    // How far each cascade moves a receiver along its surface normal, metres.
    offset: vec4<f32>,
    // x = PCF kernel width, y = overlap share between cascades,
    // z = the last cascade's fade-out share.
    shape: vec4<f32>,
};
@group(0) @binding(4) var<uniform> cascades: Cascades;
@group(0) @binding(5) var far_depth_1: texture_depth_2d;
@group(0) @binding(6) var far_depth_2: texture_depth_2d;

// A filter w texels wide: (w-1)^2 filtered compares one texel apart, each
// covering two texels, so their sum is flat in the middle and w wide
// (w = 1: one compare, Medium's).
fn pcf(map: texture_depth_2d, uv: vec2<f32>, z: f32, w: i32) -> f32 {
    if (w <= 1) { return textureSampleCompareLevel(map, light_compare, uv, z); }
    let texel = 1.0 / vec2<f32>(textureDimensions(map));
    let n = w - 1;
    let start = -0.5 * f32(n - 1);
    var sum = 0.0;
    for (var y = 0; y < n; y += 1) {
        for (var x = 0; x < n; x += 1) {
            let at = uv + (vec2(f32(x), f32(y)) + start) * texel;
            sum += textureSampleCompareLevel(map, light_compare, at, z);
        }
    }
    return sum / f32(n * n);
}

fn cascade_clip(c: i32) -> mat4x4<f32> {
    if (c == 0) { return shadow.light_clip; }
    return cascades.far_clip[c - 1];
}

fn cascade_size(c: i32) -> vec2<f32> {
    if (c == 0) { return vec2<f32>(textureDimensions(light_depth)); }
    if (c == 1) { return vec2<f32>(textureDimensions(far_depth_1)); }
    return vec2<f32>(textureDimensions(far_depth_2));
}

// Lit share of a receiver in cascade c: 1 lit, 0 shadowed, -1 where the
// cascade's map does not hold the kernel around it.
fn cascade_lit(c: i32, world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let w = i32(cascades.shape.x);
    let r = (w - 1) / 2;
    let p = world + normal * cascades.offset[c];
    let light = (cascade_clip(c) * vec4(p, 1.0)).xyz;
    let uv = light.xy * vec2(0.5, -0.5) + vec2(0.5);
    let edge = f32(r + 1) / cascade_size(c);
    if (any(uv < edge) || any(uv > 1.0 - edge) || light.z < 0.0 || light.z > 1.0) {
        return -1.0;
    }
    let z = light.z - cascades.bias[c];
    if (c == 0) { return pcf(light_depth, uv, z, w); }
    if (c == 1) { return pcf(far_depth_1, uv, z, w); }
    return pcf(far_depth_2, uv, z, w);
}

// Shadow of a receiver from cascade c on (1 shadowed, 0 lit): a cascade that
// does not hold it hands it to the next.
fn cascade_shadow(c: i32, world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let count = i32(cascades.reach.w);
    for (var k = c; k < count; k += 1) {
        let lit = cascade_lit(k, world, normal);
        if (lit >= 0.0) { return 1.0 - lit; }
    }
    return 0.0;
}

// The pick is sun_cascades.rs cascade_pick: the first cascade whose band
// holds the distance; over the last share of a band the next cascade takes
// over linearly, and past the last one the shadow fades out.
@fragment fn fs_cascades(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let world = receiver(pixel.xy);
    // The receiver's normal from its neighbours in the quad. On a silhouette
    // it may point anywhere, which moves that pixel's lookup by at most the
    // offset, a few texels.
    let dn = cross(dpdx(world), dpdy(world));
    let distance = length(world - shadow.eye_and_time.xyz);
    let count = i32(cascades.reach.w);
    var c = 0;
    loop {
        if (c >= count || distance < cascades.reach[c]) { break; }
        c += 1;
    }
    if (c >= count) { discard; }
    let dl = length(dn);
    var normal = vec3(0.0);
    if (dl > 1e-12) {
        let facing = dot(dn, shadow.eye_and_time.xyz - world) < 0.0;
        normal = dn / dl * select(1.0, -1.0, facing);
    }
    var shade = cascade_shadow(c, world, normal);
    let last = c == count - 1;
    let end = cascades.reach[c];
    let start = end * (1.0 - select(cascades.shape.y, cascades.shape.z, last));
    if (distance > start) {
        if (last) {
            shade *= 1.0 - smoothstep(start, end, distance);
        } else {
            let t = (distance - start) / (end - start);
            shade = mix(shade, cascade_shadow(c + 1, world, normal), t);
        }
    }
    if (shade <= 0.0) { discard; }
    return vec4(0.0, 0.0, 0.0, shade * shadow.params.w);
}
