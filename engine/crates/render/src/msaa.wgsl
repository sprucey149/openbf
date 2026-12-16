// MSAA depth resolve (msaa.rs). Where the four samples lie on one plane the
// pixel keeps their mean, which is the 1-sample depth at the pixel centre:
// depth is affine across a plane on screen, and the standard 4x pattern is
// centred with samples 0 and 3, and 1 and 2, mirrored about the centre, so
// on a plane d0 + d3 == d1 + d2. Elsewhere (an edge) the pixel keeps its
// nearest sample, the largest value since depth is reverse-Z. An adapter
// with other sample places only takes the nearest more often.
// OURS: the plane test's tolerance. measure: soft dome contact and the bloom
// depth test along silhouettes on real maps.

@group(0) @binding(0) var depth_ms: texture_depth_multisampled_2d;

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_depth(@builtin(position) p: vec4<f32>) -> @builtin(frag_depth) f32 {
    let c = vec2<i32>(p.xy);
    let d0 = textureLoad(depth_ms, c, 0);
    let d1 = textureLoad(depth_ms, c, 1);
    let d2 = textureLoad(depth_ms, c, 2);
    let d3 = textureLoad(depth_ms, c, 3);
    let near = max(max(d0, d1), max(d2, d3));
    if (abs((d0 + d3) - (d1 + d2)) <= 1e-4 * near) {
        return (d0 + d1 + d2 + d3) * 0.25;
    }
    return near;
}
