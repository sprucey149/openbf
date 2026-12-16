// Soft particles (issue #198, `soft_particles.rs`): High and Ultra only.
// Appended after `grass.wgsl` and `bolt.wgsl`: the same texel as the hard
// entry points, then faded near the opaque surface behind the fragment.
// The hard entry points stay as they are, so Medium draws as before.

struct SoftParams {
    // A stored depth d sits at clip w = y / (d - x); z = 1 / fade metres.
    depth: vec4<f32>,
};

// Group 2 binding 0 is the skinned palette in this module; it is not used here.
@group(2) @binding(1) var<uniform> soft: SoftParams;
@group(2) @binding(2) var soft_depth: texture_depth_2d;

fn soft_w(d: f32) -> f32 {
    return soft.depth.y / max(d - soft.depth.x, 1e-7);
}

// 0 where the fragment lies on the scene, 1 from fade metres in front of it.
fn soft_fade(pos: vec4<f32>) -> f32 {
    let scene = textureLoad(soft_depth, vec2<i32>(pos.xy), 0);
    return saturate((soft_w(scene) - soft_w(pos.z)) * soft.depth.z);
}

@fragment
fn fs_bolt_core_soft(in: GrassOut) -> @location(0) vec4<f32> {
    let t = bolt_texel(in);
    let c = vec4<f32>(t.rgb, t.a * soft_fade(in.clip_pos));
    if c.a <= 0.0 {
        discard;
    }
    return c;
}

@fragment
fn fs_atmosphere_soft(in: GrassOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let rgb = srgb_to_linear(linear_to_srgb(texel.rgb) * in.color.rgb);
    let alpha = texel.a * in.color.a * soft_fade(in.clip_pos);
    return vec4(rgb * alpha, alpha);
}

@fragment
fn fs_bolt_glow_soft(in: GrassOut) -> @location(0) vec4<f32> {
    let t = bolt_texel(in);
    let c = vec4<f32>(t.rgb, t.a * soft_fade(in.clip_pos));
    if c.a <= 0.0 {
        discard;
    }
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn fs_bolt_core_display_soft(in: GrassOut) -> @location(0) vec4<f32> {
    let t = display_texel(in);
    let c = vec4<f32>(t.rgb, t.a * soft_fade(in.clip_pos));
    if c.a <= 0.0 {
        discard;
    }
    return c;
}

@fragment
fn fs_bolt_glow_display_soft(in: GrassOut) -> @location(0) vec4<f32> {
    let t = display_texel(in);
    let c = vec4<f32>(t.rgb, t.a * soft_fade(in.clip_pos));
    if c.a <= 0.0 {
        discard;
    }
    return vec4<f32>(c.rgb * c.a, c.a);
}
