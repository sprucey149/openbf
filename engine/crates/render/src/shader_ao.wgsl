// Ambient occlusion on High and Ultra (issue #198, `render::ssao`). Joined
// after the world module's other files; nothing here runs unless the
// pipeline's `AO` constant is true.
//
// Only the ambient term of a Lit or Character pixel is darkened: the
// hemisphere (or BF1 character, or light region) ambient times the vertex
// colour, never baked vertex light, the sun, Light2 or the point lights.
// The occlusion is the view's last one (`ssao.wgsl`), read where this point
// was in that frame and kept only where the depth there matches, so a
// moving soldier's newly seen edge takes none rather than a wrong one.

// Relative depth difference past which a history texel is another surface.
// OURS, PROVISIONAL, measure: a soldier running past a wall at High, the
// edge halo against AO_DEPTH_MATCH 0.05 and 0.2.
const AO_DEPTH_MATCH: f32 = 0.1;

// Set when `px_light` already took the occlusion off (pixel lights), so
// `ao_light` does not take it twice.
var<private> ao_taken: bool = false;

// The occlusion (0 none, 1 all) at world point `p`, from the last frame's
// history: its 2x2 texels around where `p` was, weighted bilinearly and
// kept only where their depth matches.
fn ao_occlusion(p: vec3<f32>) -> f32 {
    if ao_view.size.z < 0.5 {
        return 0.0;
    }
    let c = ao_view.prev_view_proj * vec4<f32>(p, 1.0);
    if c.w <= 1e-3 {
        return 0.0;
    }
    let uv = c.xy / c.w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let t = uv * ao_view.size.xy - vec2<f32>(0.5);
    let base = floor(t);
    let f = t - base;
    let hi = vec2<i32>(ao_view.size.xy) - vec2<i32>(1);
    var sum = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let o = vec2<f32>(f32(i & 1u), f32(i >> 1u));
        let q = vec2<i32>(base + o);
        if any(q < vec2<i32>(0)) || any(q > hi) {
            continue;
        }
        let s = textureLoad(ao_history, q, 0).rg;
        if abs(s.g - c.w) > AO_DEPTH_MATCH * c.w {
            continue;
        }
        let wb = mix(1.0 - f.x, f.x, o.x) * mix(1.0 - f.y, f.y, o.y);
        sum += s.r * wb;
        weight += wb;
    }
    if weight <= 1e-4 {
        return 0.0;
    }
    return sum / weight;
}

// The ambient term of a Lit or Character draw in display units, as
// `vertex_lighting` makes it, at this pixel's normal.
fn ao_ambient(in: VsOut) -> vec3<f32> {
    let n = normalize(in.world_normal);
    var a = mix(
        linear_to_srgb(globals.ambient_ground),
        linear_to_srgb(globals.ambient_sky),
        n.y * 0.5 + 0.5,
    );
    if in.light == LIGHT_CHARACTER && globals.character_ambient_on > 0.5 {
        a = linear_to_srgb(globals.character_ambient);
    }
    if in.region_top.w >= 1.0 {
        a = mix(in.region_bottom.rgb, in.region_top.rgb, n.y * 0.5 + 0.5);
    }
    return a;
}

fn ao_path(path: u32) -> bool {
    return path == 0u || path == LIGHT_CHARACTER;
}

// A PC bump draw's ambient with the occlusion taken off, before `bump_lit`
// clamps the sum at 1 (exact); `ao_light` then leaves the pixel alone.
fn ao_bump(in: VsOut, ambient: vec3<f32>) -> vec3<f32> {
    if !ao_path(in.light) {
        return ambient;
    }
    ao_taken = true;
    return ambient * (1.0 - ao_occlusion(in.world_pos));
}

// A vertex-lit pixel's finished light with the occluded ambient taken off.
// Only Lit and Character carry an ambient term. Exact unless the light sum
// was clamped at the GS's top, where it takes off a little more than it
// should (kept: it needs a sum above 2 and occlusion at once). PC bump
// draws took it off before their clamp (`ao_bump`).
fn ao_light(in: VsOut, light: vec3<f32>) -> vec3<f32> {
    if ao_taken || !ao_path(in.light) {
        return light;
    }
    let occ = ao_occlusion(in.world_pos);
    if occ <= 0.0 {
        return light;
    }
    let vcol_g = linear_to_srgb(max(in.color.rgb, vec3<f32>(0.0)));
    return max(light - vcol_g * ao_ambient(in) * occ, vec3<f32>(0.0));
}

// The ambient `px_light` takes off its light sum before the clamp (exact).
fn ao_px(in: VsOut) -> vec3<f32> {
    ao_taken = true;
    let occ = ao_occlusion(in.world_pos);
    if occ <= 0.0 {
        return vec3<f32>(0.0);
    }
    return ao_ambient(in) * occ;
}
