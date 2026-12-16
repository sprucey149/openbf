// Enhanced water's scene depth copy (`water_enhanced.rs`): one full-screen
// triangle writes each pixel's stored depth into an R32Float target, read by
// the water just after. Under 4x MSAA it reads two samples only, 1 and 2,
// which the standard pattern places mirrored about the pixel centre (1/4
// pixel apart vertically, 3/4 across): on a surface their mean is the
// centre's depth; where they differ by more than 5 % (an edge) it keeps the
// nearer. Samples 0 and 3 (3/4 pixel apart vertically) failed the shore
// test with a 1 % edge test on a ground seen at a grazing angle. All four,
// as `msaa.wgsl` reads them, cost 1.9 ms on the Intel iGPU at 1080p.
// OURS, PROVISIONAL, measure: the copy section with OPENBF_GPU_TIMING at
// tier:high on the couch PC.

@group(0) @binding(0) var hi_copy_src: texture_depth_2d;
@group(0) @binding(1) var hi_copy_src_ms: texture_depth_multisampled_2d;

@vertex
fn vs_hi_copy(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_hi_copy(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(textureLoad(hi_copy_src, vec2<i32>(pos.xy), 0), 0.0, 0.0, 0.0);
}

@fragment
fn fs_hi_copy_ms(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec2<i32>(pos.xy);
    let d1 = textureLoad(hi_copy_src_ms, c, 1);
    let d2 = textureLoad(hi_copy_src_ms, c, 2);
    let near = max(d1, d2);
    let mean = (d1 + d2) * 0.5;
    return vec4<f32>(select(near, mean, abs(d1 - d2) <= 0.05 * near), 0.0, 0.0, 0.0);
}
