// Enhanced water (issue #198, `water_enhanced.rs`): High and Ultra only.
// Joined after the world text and `water_normal.wgsl` in a module of its
// own. The Classic entry points (`fs_water`, `fs_water_normal`) stay as they
// are, so Medium draws as before. Each colour below is still the map's own
// (water colours, specular, Fresnel band, fog); this adds:
// - Schlick Fresnel from the view angle in place of the authored curve's shape;
// - a soft shoreline: alpha rises over the first metres of water depth;
// - depth absorption: what is seen through the water fades with the path
//   length through it toward the map's own water fog colour, or without
//   one toward the water's own colour (never the world's distance fog); a
//   map with no fog at all absorbs nothing.
// Both read the scene depth copied just before the water draws.

struct WaterHi {
    // A stored depth d sits at clip w = y / (d - x); z = 1 / shore metres;
    // w = 1 / absorption metres.
    depth: vec4<f32>,
    // x = the base reflectance at normal incidence.
    fresnel: vec4<f32>,
    // rgb = the map's own water fog colour; w = 1 when it authors one.
    absorb: vec4<f32>,
};

// The flat-water pipeline (world layout plus group 2); the palette at group
// 2 binding 0 is not used by these entry points.
@group(2) @binding(6) var hi_depth_flat: texture_2d<f32>;
@group(2) @binding(7) var<uniform> hi_flat: WaterHi;
// The normal-mapped (PC reflection) pipeline: group 3 beside its targets.
@group(3) @binding(6) var hi_depth_normal: texture_2d<f32>;
@group(3) @binding(7) var<uniform> hi_normal: WaterHi;

// Schlick: f0 at normal incidence, 1 at grazing.
fn hi_schlick(f0: f32, cos_v: f32) -> f32 {
    let m = 1.0 - clamp(cos_v, 0.0, 1.0);
    let m2 = m * m;
    return f0 + (1.0 - f0) * m2 * m2 * m;
}

fn hi_w(p: WaterHi, d: f32) -> f32 {
    return p.depth.y / max(d - p.depth.x, 1e-7);
}

// x = shore fade (0 at the waterline, 1 from the shore depth down);
// y = transmittance through the water to the scene behind (1 = clear).
// Nothing behind (a cleared depth) or an eye under the surface: 1, 1, the
// Classic look.
fn hi_behind(p: WaterHi, scene_d: f32, in: VsOut) -> vec2<f32> {
    let to_eye = globals.camera_pos - in.world_pos;
    if scene_d <= 0.0 || to_eye.y <= 0.0 {
        return vec2<f32>(1.0, 1.0);
    }
    // The scene point lies on the same ray at scene_w / frag_w of the way.
    let r = max(hi_w(p, scene_d) / hi_w(p, in.clip_pos.z) - 1.0, 0.0);
    let below = to_eye.y * r;
    let path = length(to_eye) * r;
    // The world fog only switches absorption on; it never picks its colour.
    let absorb = select(0.0, p.depth.w, globals.water_fog_on > 0.5);
    return vec2<f32>(clamp(below * p.depth.z, 0.0, 1.0), exp(-path * absorb));
}

fn hi_scene_depth_flat(in: VsOut) -> f32 {
    return textureLoad(hi_depth_flat, vec2<i32>(in.clip_pos.xy), 0).r;
}

fn hi_scene_depth_normal(in: VsOut) -> f32 {
    return textureLoad(hi_depth_normal, vec2<i32>(in.clip_pos.xy), 0).r;
}

// `water_color` with the three changes above.
fn water_color_hi(in: VsOut) -> vec4<f32> {
    far_cull(in);
    let p = hi_flat;
    let behind = hi_behind(p, hi_scene_depth_flat(in), in);
    let uv = in.uv * material.scroll.zw + material.scroll.xy * globals.time;
    var rgb: vec3<f32>;
    var alpha: f32;
    if in.light == 11u {
        let texel = textureSample(t_color, s_color, uv);
        let n = normalize(vec3<f32>(texel.r * 2.0 - 1.0, texel.b * 2.0 - 1.0, texel.g * 2.0 - 1.0));
        let v = normalize(globals.camera_pos - in.world_pos);
        let limits = globals.speckle_axis.xy;
        let f = mix(limits.x, limits.y, hi_schlick(p.fresnel.x, dot(n, v)));
        let sky = 0.5 + 0.5 * max(reflect(-v, n).y, 0.0);
        let reflected = vec4<f32>(globals.water_specular.rgb * sky, globals.water_specular.a);
        let col = mix(in.color, reflected, f);
        rgb = srgb_to_linear(col.rgb);
        alpha = clamp(col.a, 0.0, 1.0);
    } else {
        let texel = water_texel(uv);
        let v = normalize(globals.camera_pos - globals.water_eye_shift - in.world_pos);
        let f = hi_schlick(p.fresnel.x, max(v.y, 0.0));
        let tint = min(vec4<f32>(water_diffuse(in), in.color.a) + globals.water_specular * f, vec4<f32>(GS_MAX));
        rgb = srgb_to_linear(min(texel.rgb * tint.rgb * globals.water_gain, vec3<f32>(1.0)));
        if globals.water_lit > 0.0 {
            let ndotl = max(dot(normalize(in.world_normal), -globals.sun_dir), 0.0);
            let dim = max(1.0 - globals.water_dim_rate * max(in.fog_depth - globals.water_dim_begin, 0.0), 0.0);
            let light = linear_to_srgb(globals.sun_color) * (GS_MAX * ndotl * globals.water_lit);
            rgb = srgb_to_linear(linear_to_srgb(rgb) * min(light, vec3<f32>(GS_MAX)) * dim);
        }
        alpha = min(texel.a * tint.a, 1.0);
    }
    // Absorption as one layer: the scene behind keeps behind.y of its light
    // and the rest becomes the water fog colour, or without one the water's
    // own (its alpha alone rises), under the surface's own alpha.
    let absorbed = 1.0 - behind.y * (1.0 - alpha);
    if absorbed > alpha && absorbed > 0.0 {
        if p.absorb.w > 0.5 {
            let display = (linear_to_srgb(rgb) * alpha
                + linear_to_srgb(p.absorb.rgb) * (absorbed - alpha)) / absorbed;
            rgb = srgb_to_linear(display);
        }
        alpha = absorbed;
    }
    // Each path's own fog, as Classic draws it.
    if in.light == 11u {
        if globals.water_fog_begin > 0.0 && in.view_dist > globals.water_fog_begin {
            rgb = apply_fog(rgb, in.fog_depth);
        }
    } else {
        let fog = water_fog_amount(in);
        if fog > 0.0 {
            let combined = alpha * (1.0 - fog) + fog;
            let display = linear_to_srgb(rgb) * (alpha * (1.0 - fog))
                + linear_to_srgb(globals.water_fog_color) * fog;
            rgb = srgb_to_linear(display / combined);
            alpha = combined;
        }
    }
    return vec4<f32>(rgb, alpha * behind.x * far_fade(in.fog_depth));
}

@fragment
fn fs_water_hi(in: VsOut) -> @location(0) vec4<f32> {
    return water_color_hi(in);
}

@fragment
fn fs_water_hi_display(in: VsOut) -> @location(0) vec4<f32> {
    let c = water_color_hi(in);
    return vec4<f32>(linear_to_srgb(c.rgb), c.a);
}

// `water_normal_color` with the three changes above.
fn water_normal_color_hi(in: VsOut) -> vec4<f32> {
    far_cull(in);
    let p = hi_normal;
    let behind = hi_behind(p, hi_scene_depth_normal(in), in);
    let uv = in.uv * material.scroll.zw + material.scroll.xy * globals.time;
    let texel = textureSample(t_color, s_color, uv);
    let n = normalize(vec3<f32>(
        texel.r * 2.0 - 1.0,
        max(texel.b * 2.0 - 1.0, 0.05),
        texel.g * 2.0 - 1.0,
    ));
    let v = normalize(globals.camera_pos - in.world_pos);
    let dims = max(vec2<f32>(textureDimensions(t_water_scene)), vec2<f32>(1.0));
    let screen_uv = clamp(in.clip_pos.xy / dims, vec2<f32>(0.0), vec2<f32>(1.0));

    let scene_g = water_rt_display(textureSample(t_water_scene, s_water_rt, screen_uv).rgb);
    // No colour of its own here: without a water fog it absorbs nothing.
    let fog_g = linear_to_srgb(p.absorb.rgb);
    let kept = select(1.0, behind.y, p.absorb.w > 0.5);
    let refracted_g = mix(fog_g, scene_g * in.color.rgb, kept);

    let w_xz = vec2<f32>(globals.view_proj[0].w, globals.view_proj[2].w);
    let w_len = length(w_xz);
    let fwd_xz = select(vec2<f32>(0.0, -1.0), w_xz / w_len, w_len > 1e-4);
    let right_xz = vec2<f32>(-fwd_xz.y, fwd_xz.x);
    let bump_view = vec2<f32>(dot(n.xz, right_xz), dot(n.xz, fwd_xz));
    let reflect_uv = clamp(
        screen_uv + bump_view * 0.03,
        vec2<f32>(0.001),
        vec2<f32>(0.999),
    );
    let refl_g = water_rt_display(textureSample(t_water_reflect, s_water_rt, reflect_uv).rgb);
    let l = normalize(-globals.sun_dir);
    let h = normalize(l + v);
    let spec = pow(max(dot(n, h), 0.0), 8.0) * linear_to_srgb(globals.sun_color) * 0.35;
    let reflected_g = min(refl_g * globals.water_specular.a + spec, vec3<f32>(1.0));

    let limits = globals.speckle_axis.xy;
    let f_raw = mix(limits.x, limits.y, hi_schlick(p.fresnel.x, dot(n, v)));
    let above = select(0.0, 1.0, globals.camera_pos.y > in.world_pos.y);
    let f = f_raw * above;

    var display_rgb = mix(refracted_g, reflected_g, f);
    let fog = water_fog_amount(in);
    if fog > 0.0 {
        display_rgb = mix(display_rgb, linear_to_srgb(globals.water_fog_color), fog);
    } else if globals.water_fog_begin > 0.0 && in.view_dist > globals.water_fog_begin {
        display_rgb = linear_to_srgb(apply_fog(srgb_to_linear(display_rgb), in.fog_depth));
    }
    return vec4<f32>(display_rgb, behind.x * far_fade(in.fog_depth));
}

@fragment
fn fs_water_normal_hi_display(in: VsOut) -> @location(0) vec4<f32> {
    return water_normal_color_hi(in);
}

@fragment
fn fs_water_normal_hi(in: VsOut) -> @location(0) vec4<f32> {
    let c = water_normal_color_hi(in);
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}
