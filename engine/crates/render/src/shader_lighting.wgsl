// `shade` without the fog. Split out for the WATER pass, which is fogged by
// its own rule and not by the world's (`fs_water`); every other entry point
// goes on reaching it through `shade`.
//
// The colour is the PS2's VU1 path for the draw (`render::LightPath`,
// `analysis/re-model-lighting.md` §2/§3, [O]): `in.color` carries the
// vertex colour — a world model's COL0, white where it has none — times the
// instance tint.
const LIGHT_PRELIT: u32 = 1u;
const LIGHT_PRELIT_ADD: u32 = 2u;
const LIGHT_UNLIT: u32 = 3u;
const LIGHT_UNLIT_ADD: u32 = 4u;
const LIGHT_TERRAIN: u32 = 5u;
const LIGHT_CHARACTER: u32 = 6u;
const LIGHT_GLOW: u32 = 7u;
const LIGHT_UNSCALED: u32 = 8u;
const LIGHT_REGION: u32 = 0x200u;
const LIGHT_IFACE: u32 = 9u;
const LIGHT_VERTEX_LIT: u32 = 10u;
// `render::IFACE_AMBIENT`.
const IFACE_AMBIENT: f32 = 0.5;

fn region_top(cull: vec2<f32>, cull_near: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(cull, cull_near.x, cull_near.y + 1.0);
}

fn vertex_lit_path(path: u32) -> bool {
    return path == 0u || path == LIGHT_CHARACTER || path == LIGHT_PRELIT
        || path == LIGHT_PRELIT_ADD || path == LIGHT_VERTEX_LIT || path == LIGHT_IFACE;
}

fn vertex_lighting(in: VsOut, lights: vec4<u32>) -> vec3<f32> {
    if !vertex_lit_path(in.light) {
        return vec3<f32>(0.0);
    }
    let n = normalize(in.world_normal);
    var ndotl = max(dot(n, -globals.sun_dir), 0.0);
    // BF1's VU1 sun term (`analysis/re-sun-direction.md` §1.8): its light
    // record is (-L/2, 1/2), so d = (1 + n.l)/2, squared twice.
    if globals.sun_d4 > 0.5 {
        let d = (1.0 + dot(n, -globals.sun_dir)) * 0.5;
        let d2 = d * d;
        ndotl = d2 * d2;
    }
    // The light is ONE sum in GS (display) units, as the VU1 makes it, and
    // the GS multiplies it into the texel once (card LSUM,
    // `analysis/re-kamino-decks.md` §2 [O]): every baked colour is linear,
    // so each goes back to display units before its weight. Summing the
    // linear colours left a deck under an ambient and a sun of one size
    // 1.4 x dark. The CPU twin and its referee: `render::lighting::light_sum`.
    var sun_g = linear_to_srgb(globals.sun_color) * ndotl;
    var light2_g = vec3<f32>(0.0);
    if any(globals.light2_color != vec3<f32>(0.0)) {
        light2_g = linear_to_srgb(globals.light2_color)
            * max(dot(n, -normalize(globals.light2_dir)), 0.0);
    }
    // Hemisphere ambient: n.y = +1 takes the sky colour, -1 the ground
    // (the VU's ambient pass, `analysis/re-model-lighting.md` §2).
    var ambient_g = mix(
        linear_to_srgb(globals.ambient_ground),
        linear_to_srgb(globals.ambient_sky),
        n.y * 0.5 + 0.5,
    );
    // A soldier and his weapon on BF1 take `CharacterAmbientColor` instead
    // (`analysis/re-model-lighting.md` §12); otherwise `Lit` exactly.
    if in.light == LIGHT_CHARACTER && globals.character_ambient_on > 0.5 {
        ambient_g = linear_to_srgb(globals.character_ambient);
    }
    if in.region_top.w >= 1.0 {
        ambient_g = mix(in.region_bottom.rgb, in.region_top.rgb, n.y * 0.5 + 0.5);
        sun_g *= in.region_top.w - 1.0;
        light2_g *= in.region_bottom.w;
    }
    let local = point_sum(in.world_pos, in.world_normal, lights);
    let dynamic_g = sun_g * (1.0 - globals.sun_static)
        + light2_g * (1.0 - globals.light2_static) + local;
    // Both PC Direct3D 9 (`normal_shader.xml`: `mul r0.xyz, t0, v0`) and PS2
    // GS hardware (`MODULATE`) sum lights in display (sRGB) units AND
    // multiply vertex colour / texel in display units.
    let vcol_g = linear_to_srgb(max(in.color.rgb, vec3<f32>(0.0)));
    switch in.light {
        case LIGHT_IFACE: {
            let sum = (IFACE_AMBIENT + max(dot(n, -globals.iface_dir), 0.0)) * in.color.rgb;
            return clamp(sum, vec3<f32>(0.0), vec3<f32>(GS_MAX));
        }
        case LIGHT_PRELIT: {
            return min(vcol_g * clamp(dynamic_g, vec3<f32>(0.0), vec3<f32>(GS_MAX)), vec3<f32>(GS_MAX));
        }
        case LIGHT_PRELIT_ADD: {
            return clamp(vcol_g + dynamic_g, vec3<f32>(0.0), vec3<f32>(GS_MAX));
        }
        case LIGHT_VERTEX_LIT: {
            return clamp(vcol_g + local, vec3<f32>(0.0), vec3<f32>(GS_MAX));
        }
        default: {
            // A PC bump draw lights its directional terms per pixel
            // (`bump_lit`); only the point sum stays per vertex.
            if material.bump.x > 0.5 {
                return local;
            }
            return min(
                vcol_g * clamp(ambient_g + sun_g + light2_g + local, vec3<f32>(0.0), vec3<f32>(GS_MAX)),
                vec3<f32>(GS_MAX),
            );
        }
    }
}

// PC Battlefront II normal mapping (`analysis/re-pc-bump.md` §2):
// a PC-authored segment whose BF2 `MTRL` word carries 0x20 binds its `TNAM`
// slot 1 normal map (`render::BumpDesc`) and the PC draws it through the
// `bump` RTYP (core.lvl `SHDR`, `bump_shader.xml`). Its lit pixel shader
// ps037 is
//     light = sat(c0 + c1 * sat(N_b . L)); out = t0 * v0 * light
// with N_b the normal map `_bx2`, L the sun in tangent space (vs416 zeroes it
// where the vertex normal faces away), c0 the ambient and c1 the sun colour;
// ps041 adds the second light OUTSIDE the saturate, `+ c2 * sat(N_b . L2)`.
// The PC's light constants are the authored colours, the units the PS2's GS
// terms here are in, so both take `linear_to_srgb` of the same globals; the
// clamp is the PC's 1, not the GS's 2 (`GS_MAX`).
//
// OURS: the tangent frame comes from screen derivatives of the world
// position and uv (T = dP/du, B = dP/dv), not the VBUF's tangent and
// binormal: every vertex attribute location is taken. On the measured
// AT-RT (`rep_walk_oneman_atst`) the authored tangent is dP/du (mean cos
// 0.954) and the binormal dP/dv (0.931), so the frame is the same one.
// replace: the VBUF's own tangent and binormal once a vertex format has room.
// OURS: the ambient stays the hemisphere of the vertex normal and the point
// lights the per-vertex `point_sum`, as every other lit draw here.
// trace: what the bump vs uploads to ps037's c0, and its point-light states.
struct BumpFrame {
    t: vec3<f32>,
    n: vec3<f32>,
    nb: vec3<f32>,
    gloss: f32,
};

fn bump_path(path: u32) -> bool {
    return path == 0u || path == LIGHT_CHARACTER;
}

fn unit_or(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let l2 = dot(v, v);
    if l2 > 1e-24 {
        return v * inverseSqrt(l2);
    }
    return fallback;
}

// Derivatives: the caller is in uniform control flow (`material.bump.x`).
fn bump_frame(p: vec3<f32>, normal: vec3<f32>, uv: vec2<f32>, texel: vec4<f32>) -> BumpFrame {
    let n = unit_or(normal, vec3<f32>(0.0, 1.0, 0.0));
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let du1 = dpdx(uv);
    let du2 = dpdy(uv);
    let flip = select(1.0, -1.0, du1.x * du2.y - du1.y * du2.x < 0.0);
    let t = unit_or((dp1 * du2.y - dp2 * du1.y) * flip, vec3<f32>(0.0));
    let b = unit_or((dp2 * du1.x - dp1 * du2.x) * flip, vec3<f32>(0.0));
    let m = texel.rgb * 2.0 - vec3<f32>(1.0);
    var f: BumpFrame;
    f.n = n;
    f.t = t;
    f.nb = unit_or(t * m.x + b * m.y + n * m.z, n);
    f.gloss = texel.a;
    return f;
}

// vs416's back-face test, on the interpolated vertex normal.
fn bump_front(n: vec3<f32>, to_light: vec3<f32>) -> f32 {
    return select(0.0, 1.0, dot(n, to_light) > 0.0);
}

// The light regions' weights on the sun and Light2 (`vertex_lighting`).
fn bump_weights(region_top: vec4<f32>, region_bottom: vec4<f32>) -> vec2<f32> {
    if region_top.w >= 1.0 {
        return vec2<f32>(region_top.w - 1.0, region_bottom.w);
    }
    return vec2<f32>(1.0);
}

// The light a PC bump draw's texel is multiplied by, display units; the
// vertex colour multiplies it after. `in.lighting` is the point sum.
fn bump_lit(in: VsOut, nb: vec3<f32>) -> vec3<f32> {
    let n = unit_or(in.world_normal, vec3<f32>(0.0, 1.0, 0.0));
    var ambient_g = mix(
        linear_to_srgb(globals.ambient_ground),
        linear_to_srgb(globals.ambient_sky),
        n.y * 0.5 + 0.5,
    );
    if in.light == LIGHT_CHARACTER && globals.character_ambient_on > 0.5 {
        ambient_g = linear_to_srgb(globals.character_ambient);
    }
    if in.region_top.w >= 1.0 {
        ambient_g = mix(in.region_bottom.rgb, in.region_top.rgb, n.y * 0.5 + 0.5);
    }
    let w = bump_weights(in.region_top, in.region_bottom);
    let ls = -globals.sun_dir;
    let sun_g = linear_to_srgb(globals.sun_color) * (w.x * max(dot(nb, ls), 0.0) * bump_front(n, ls));
    var light2_g = vec3<f32>(0.0);
    if any(globals.light2_color != vec3<f32>(0.0)) {
        let l2 = -normalize(globals.light2_dir);
        light2_g = linear_to_srgb(globals.light2_color) * (w.y * max(dot(nb, l2), 0.0) * bump_front(n, l2));
    }
    if AO {
        ambient_g = ao_bump(in, ambient_g);
    }
    return clamp(ambient_g + sun_g, vec3<f32>(0.0), vec3<f32>(1.0)) + light2_g + max(in.lighting, vec3<f32>(0.0));
}

fn emission_gain(texel_alpha: f32, in: VsOut) -> f32 {
    return select(2.0, 1.0 + glow_as(texel_alpha, in.color.a) / 128.0, in.light == LIGHT_GLOW)
        * globals.glow_gain;
}

fn shade_unfogged(in: VsOut) -> vec4<f32> {
    let uv = material_uv(in.uv);
    var texel = textureSample(t_color, s_color, uv);
    if in.light == LIGHT_TERRAIN {
        let display = textureSample(t_color_display, s_color, uv);
        texel = vec4<f32>(srgb_to_linear(display.rgb), display.a);
    }
    let base = texel * in.color;
    let detail = detail_factor(uv);
    let bumped = material.bump.x > 0.5;
    var bump: BumpFrame;
    if bumped {
        bump = bump_frame(in.world_pos, in.world_normal, in.uv, textureSample(t_bump, s_color, uv));
    }
    if vertex_lit_path(in.light) {
        let tex_g = linear_to_srgb(max(texel.rgb, vec3<f32>(0.0)));
        let d_g = detail_factor_display(uv);
        var light = max(in.lighting, vec3<f32>(0.0));
        if bumped && bump_path(in.light) {
            light = linear_to_srgb(max(in.color.rgb, vec3<f32>(0.0))) * bump_lit(in, bump.nb);
        }
        if AO {
            light = ao_light(in, light);
        }
        if HDR {
            return vec4<f32>(srgb_to_linear(tex_g * d_g * light), base.a);
        }
        let out_g = min(tex_g * d_g * light, vec3<f32>(1.0));
        return vec4<f32>(srgb_to_linear(out_g), base.a);
    }
    let tex = texel.rgb * detail;
    var rgb: vec3<f32>;
    switch in.light {
        case LIGHT_UNLIT: {
            rgb = base.rgb * detail;
        }
        case LIGHT_UNLIT_ADD: {
            rgb = tex * (vec3<f32>(1.0) + in.color.rgb);
        }
        // BF2's self-lit segments on an HDR map (card GLOW): the unlit
        // colour times the GS's gain in DISPLAY units, clamped where the
        // frame buffer clamps. `Glow`'s alpha is the gain's mask, not a
        // coverage: an opaque draw writes it nowhere, so it returns 1.
        case LIGHT_GLOW: {
            let gain = (1.0 + glow_as(texel.a, in.color.a) / 128.0) * globals.glow_gain;
            if HDR {
                return vec4<f32>(srgb_to_linear(linear_to_srgb(base.rgb * detail) * gain), 1.0);
            }
            let d = min(linear_to_srgb(base.rgb * detail) * gain, vec3<f32>(1.0));
            return vec4<f32>(srgb_to_linear(d), 1.0);
        }
        case LIGHT_UNSCALED: {
            if HDR {
                let h = linear_to_srgb(base.rgb * detail) * 2.0 * globals.glow_gain;
                return vec4<f32>(srgb_to_linear(h), base.a);
            }
            let d = min(linear_to_srgb(base.rgb * detail) * 2.0 * globals.glow_gain, vec3<f32>(1.0));
            rgb = srgb_to_linear(d);
        }
        default: {
            // LIGHT_TERRAIN: the heightfield's GS vertex byte, 0x80 = 1.0,
            // reaching 1.94 on BF1; multiply in display units like PC D3D9
            // terrain shading and PS2 GS MODULATE, clamping at white.
            let tex_g = linear_to_srgb(max(texel.rgb, vec3<f32>(0.0)));
            let d_g = detail_factor_display(uv);
            if HDR {
                rgb = srgb_to_linear(tex_g * d_g * (in.color.rgb * (255.0 / 128.0)));
            } else {
                rgb = srgb_to_linear(min(tex_g * d_g * (in.color.rgb * (255.0 / 128.0)), vec3<f32>(1.0)));
            }
        }
    }
    if in.light == LIGHT_TERRAIN && material.detail.w > 0.0 {
        let patch_size = material.detail.w;
        let local = floor(in.world_pos.xz / patch_size) - floor(globals.camera_pos.xz / patch_size);
        let detail_alpha = textureSample(t_detail, s_color, in.world_pos.xz * material.detail.x / patch_size).a;
        if all(abs(local) <= vec2<f32>(1.0)) {
            if HDR {
                rgb = srgb_to_linear(max(linear_to_srgb(max(rgb, vec3<f32>(0.0))) * (2.0 * detail_alpha), vec3<f32>(0.0)));
            } else {
                rgb = srgb_to_linear(clamp(linear_to_srgb(rgb) * (2.0 * detail_alpha), vec3<f32>(0.0), vec3<f32>(1.0)));
            }
        }
    }
    return vec4<f32>(rgb, base.a);
}

// The PS2's fog (`analysis/re-fog-amount.md` §8, [O]; the curve PROVISIONAL,
// card FOGC). The maps author FogColor + FogRange(near, far) in their `sky_`
// chunk. Every fog pass binds the CORE.LVL texture `fogspread` and feeds it
// (s, t) = (f, f), f = (planar view depth - near) / (far - near) (§2-§4);
// the amount is its alpha there, and the GS lerps the framebuffer's STORED
// bytes toward the fog colour (§5.3). So: encode the shaded colour and the
// (linear, baked) fog colour to sRGB, lerp, decode for the sRGB target.
// `depth` is planar view depth (the vertex's clip w), not radial distance.
// Nearer than `near` (f <= 0) nothing is fogged: the PS2 never fogs its near
// scene, where the table's floor of 1/255 would tint dark texels (§5.5).
fn apply_fog(color: vec3<f32>, depth: f32) -> vec3<f32> {
    if globals.fog_on < 0.5 {
        return color;
    }
    let a = fog_amount(depth);
    if a <= 0.0 {
        return color;
    }
    let c = linear_to_srgb(max(color, vec3<f32>(0.0)));
    return srgb_to_linear(mix(c, linear_to_srgb(globals.fog_color), a));
}

// The fog amount at planar view depth `depth`, 0..248/255 (the fog on).
fn fog_amount(depth: f32) -> f32 {
    return fog_amount_range(depth, vec2<f32>(globals.fog_near, globals.fog_far));
}

fn fog_amount_range(depth: f32, range: vec2<f32>) -> f32 {
    let f = (depth - range.x) / max(range.y - range.x, 1e-3);
    if f <= 0.0 {
        return 0.0;
    }
    let x = min(f, 1.0) * 128.0;
    let i = min(u32(x), 127u);
    return mix(FOGSPREAD_DIAGONAL[i], FOGSPREAD_DIAGONAL[i + 1u], x - f32(i)) / 255.0;
}

// `fogspread`'s alpha along its diagonal: the 64x32 texture (identical on
// both discs, `re-fog-amount.md` §3) sampled bilinear and clamped at
// normalized (f, f), f = k / 128. Linear between entries it is within 0.1/255
// of the texture itself. Swappable: FOGC may replace the curve.
var<private> FOGSPREAD_DIAGONAL: array<f32, 129> = array<f32, 129>(
    1.0, 1.0, 2.0, 3.25, 4.25, 5.5, 6.5, 7.25, 8.5, 9.75, 11.0, 12.5, 14.0, 15.0, 16.5, 18.25,
    19.75, 21.5, 23.5, 25.25, 26.75, 28.0, 30.0, 32.25, 33.5, 34.75, 37.0, 39.25, 41.25, 43.5, 45.0, 46.5,
    48.5, 50.5, 52.5, 54.5, 56.5, 58.5, 61.0, 63.5, 65.5, 67.5, 69.5, 71.5, 73.75, 75.75, 78.5, 81.25,
    83.25, 85.5, 88.0, 90.25, 92.25, 94.5, 97.0, 99.5, 101.75, 103.75, 106.0, 108.75, 111.25, 113.5, 116.0, 118.5,
    120.75, 123.25, 125.5, 127.5, 130.0, 132.5, 135.0, 137.5, 140.0, 142.5, 145.0, 147.5, 149.5, 151.5, 154.0, 156.5,
    159.0, 161.5, 163.5, 165.5, 168.25, 170.75, 172.5, 174.75, 177.25, 179.5, 182.0, 184.25, 186.25, 188.5, 190.5, 192.5,
    194.5, 196.5, 199.0, 201.5, 203.25, 204.75, 207.0, 209.25, 211.25, 213.5, 215.5, 217.25, 218.75, 220.5, 222.5, 224.5,
    226.0, 227.5, 229.5, 231.25, 232.75, 234.0, 235.5, 237.25, 238.75, 240.5, 242.0, 243.25, 244.5, 245.75, 247.0, 248.0,
    248.0,
);

// The near scene's fade into the sky, for a map that draws NO far layer:
// BF2 END1/FEL1/YAV1 and the three that author no fog at all (DAG1, DEA1,
// NAB2) set `FarSceneRange(0)`, so the PS2 draws nothing into the far-scene
// buffer and its composite pass — a full-screen sprite keyed on a 256-entry
// depth->alpha palette, alpha 0 nearer than b, a ramp b..c, the far buffer
// alone past c (`analysis/re-fog.md` 2.5 [V code, D look]) — fades the near
// scene into the SKY. The authored fog colour is never drawn on those maps
// (re-fog.md 6), and `game::viewer::apply_lighting` drops it.
//
// Returns the NEAR scene's weight, which the `_fade` entry points write as
// alpha: 1 nearer than b, 0 past c. DEVIATIONS, both PROVISIONAL: the ramp is
// an unquantized reciprocal-depth ramp where the PS2 uses Z-buffer high bytes,
// and this composites per FRAGMENT in draw order rather than compositing the
// finished near-scene buffer once.
fn far_fade(dist: f32) -> f32 {
    if globals.fade_end <= globals.fade_begin {
        return 1.0;
    }
    let begin = max(globals.fade_begin, 1e-3);
    let end = globals.fade_end;
    return clamp((1.0 / max(dist, 1e-3) - 1.0 / end) / (1.0 / begin - 1.0 / end), 0.0, 1.0);
}

@fragment
fn fs_terrain_layer(in: VsOut) -> @location(0) vec4<f32> {
    far_cull(in);
    let c = shade(in);
    return vec4<f32>(c.rgb, c.a * far_fade(in.fog_depth));
}

@fragment
fn fs_terrain_layer_display(in: VsOut) -> @location(0) vec4<f32> {
    far_cull(in);
    let c = shade(in);
    return vec4<f32>(linear_to_srgb(c.rgb), c.a * far_fade(in.fog_depth));
}

// The three world entry points again, with the fade in alpha. OPAQUE and MASK
// draws REPLACE alpha with the fade -- an opaque material's own alpha is not
// a coverage (grime, specular, a scroll ramp) and compositing with it would
// dissolve the surface -- while a BLEND draw multiplies, keeping the
// material's composite weight. The skinned fade pipelines take `fs_fade` and
// `fs_blend_fade` too.
@fragment
fn fs_fade(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw);
    far_cull(in);
    return stored(vec4<f32>(shade(in).rgb, far_fade(in.fog_depth)));
}

@fragment
fn fs_mask_fade(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw);
    far_cull(in);
    mask_test(in);
    return stored(vec4<f32>(shade(in).rgb, far_fade(in.fog_depth)));
}

@fragment
fn fs_blend_fade(raw: VsOut) -> @location(0) vec4<f32> {
    let in = affine_in(raw);
    far_cull(in);
    let c = shade(in);
    return stored(vec4<f32>(c.rgb, c.a * far_fade(in.fog_depth)));
}

// WATER draws (`render::DrawLayer::Water`): the map's surface, composited by
// its own alpha over the solid world and writing depth. UNLIT: the PS2
// colours its flat water per vertex in a VU1 overlay that reads no light
// colour and no normal, and draws its ocean at unity
// (`analysis/re-water-colour.md` §0/§1.2/§1.9 [O]). The instance colour is
// the GS-terms tint (`game::viewer::water_look`: MaxDiffuse / 255, the LUT's
// mean, and the alpha table's mean), and routine B adds the view-angle term
//     F = (1 - max(0, V.y))^3,  V = normalize((eye - water_eye_shift) - p)
// to colour AND alpha with `SpecularColor` / 255 as its weight (0 on an
// ocean), each clamped at the VU's 255/128. The GS then modulates:
// PROVISIONAL [O]: F per fragment (the PS2's per vertex on a 4 m grid) and
// the LUT's mean in place of its per-vertex noise (§5).
//
// BF2's OCEAN is lit (`globals.water_lit` > 0, card KSEAL): its packet
// carries the FFT normals, and the PS2's sea reads the texture x the sun's
// colour. The GS colour is scaled by `sun byte / 128 x max(n.l, 0) x weight`
// and by a loss with planar depth (`water_dim_*`), both fitted to PCSX2
// frames, PROVISIONAL (`game::viewer::water_look`, **Lit ocean**). Weight 0
// leaves every other map's water as the statements above made it.
//
// The fog is the water's own. The PS2 never fogs its near water in either
// game, and only BF1 fogs the far pass — so this fogs nothing inside
// `water_fog_begin`, applies the world's ramp past it, and takes
// `water_fog_begin == 0` as "never" (`analysis/re-water.md` §1 [V];
// `game::viewer::water_look` picks the distance per map). The port draws
// ONE water pass where the PS2 draws two of the same tiles, so the crossover
// is where the near scene ends rather than where the far pass starts.
//
// The far fade rides along unconditionally: `far_fade` is exactly 1.0 on a
// map without one, and this target is blended on every map, so there is no
// `_fade` twin of this entry point.
const GS_MAX: f32 = 255.0 / 128.0;

fn water_grid_color(at: vec2<i32>) -> vec3<f32> {
    let dims = vec2<i32>(globals.water_grid_dims);
    let wrapped = ((at % dims) + dims) % dims;
    let index = u32(wrapped.y * dims.x + wrapped.x);
    let packed = globals.water_grid_colors[index / 4u][index % 4u];
    return vec3<f32>(f32(packed & 255u), f32((packed >> 8u) & 255u), f32((packed >> 16u) & 255u)) / 255.0;
}

fn water_diffuse(in: VsOut) -> vec3<f32> {
    if any(globals.water_grid_dims == vec2<u32>(0u)) || in.fog_depth <= globals.water_grid_range.x {
        return in.color.rgb;
    }
    let q = (in.world_pos.xz - globals.water_grid_origin) / globals.water_grid_step;
    let cell = vec2<i32>(floor(q));
    let f = fract(q);
    let a = water_grid_color(cell);
    let b = water_grid_color(cell + vec2<i32>(1, 0));
    let c = water_grid_color(cell + vec2<i32>(0, 1));
    let d = water_grid_color(cell + vec2<i32>(1, 1));
    let low = vec4<f32>(1.0 - f.x - f.y, f.x, f.y, 0.0);
    let high = vec4<f32>(0.0, 1.0 - f.y, 1.0 - f.x, f.x + f.y - 1.0);
    let depth_step = vec2<f32>(globals.view_proj[0].w, globals.view_proj[2].w) * globals.water_grid_step;
    let depth = in.fog_depth - dot(f, depth_step);
    let corner_depths = depth + vec4<f32>(0.0, depth_step.x, depth_step.y, depth_step.x + depth_step.y);
    let weights = select(low, high, f.x + f.y > 1.0) * max(corner_depths, vec4<f32>(AFFINE_NEAR));
    let far = (a * weights.x + b * weights.y + c * weights.z + d * weights.w) / dot(weights, vec4<f32>(1.0));
    return mix(in.color.rgb, far, water_range_weight(in.fog_depth, globals.water_grid_range));
}

fn water_range_weight(depth: f32, range: vec2<f32>) -> f32 {
    if range.y <= range.x {
        return 0.0;
    }
    return clamp((depth - range.x) / (range.y - range.x), 0.0, 1.0);
}

fn water_texel(uv: vec2<f32>) -> vec4<f32> {
    let display_bytes = material.detail.z > 0.5;
    let texel = textureSampleBias(t_color, s_color, uv, select(0.0, -115.0 / 16.0, display_bytes));
    return vec4<f32>(select(linear_to_srgb(texel.rgb), texel.rgb, display_bytes), texel.a);
}

fn far_water_add(rgb: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let row = select(vec4<f32>(0.0, 2.0, 1.0, 3.0), vec4<f32>(1.0, 3.0, 0.0, 2.0), (u32(pixel.y) & 2u) != 0u);
    let step = 8.0 * globals.water_gain / 255.0;
    return floor(rgb / step + row[u32(pixel.x) & 3u] / 8.0) * step;
}

fn water_color(in: VsOut) -> vec4<f32> {
    far_cull(in);
    // The ocean's foam layer takes its own tiling (`uv_scale`, 1 on every
    // other water draw): the PS2's foam texture matrix scales by `FoamTile`
    // and shares the base's scroll offset (`analysis/re-water.md` §3d).
    let uv = in.uv * material.scroll.zw + material.scroll.xy * globals.time;
    // Donor water approximation. Normals are uploaded LINEAR, with tangent
    // X along world X and tangent Y along +Z (the baked water UV basis).
    // The authored reflection/refraction colours replace unavailable scene
    // reflection/refraction buffers. PROVISIONAL; replace: matched original
    // Xbox captures of the near and grazing water, including animated normals.
    if in.light == 11u {
        let texel = textureSample(t_color, s_color, uv);
        let n = normalize(vec3<f32>(texel.r * 2.0 - 1.0, texel.b * 2.0 - 1.0, texel.g * 2.0 - 1.0));
        let v = normalize(globals.camera_pos - in.world_pos);
        let limits = globals.speckle_axis.xy;
        let f = mix(limits.x, limits.y, pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0));
        // Approximate an environment's horizon-to-zenith response. In
        // particular, equal reflection/refraction colours still show waves.
        let sky = 0.5 + 0.5 * max(reflect(-v, n).y, 0.0);
        let reflected = vec4<f32>(globals.water_specular.rgb * sky, globals.water_specular.a);
        let col = mix(in.color, reflected, f);
        var rgb = srgb_to_linear(col.rgb);
        if globals.water_fog_begin > 0.0 && in.view_dist > globals.water_fog_begin {
            rgb = apply_fog(rgb, in.fog_depth);
        }
        return vec4<f32>(rgb, clamp(col.a, 0.0, 1.0) * far_fade(in.fog_depth));
    }
    let texel = water_texel(uv);
    let v = normalize(globals.camera_pos - globals.water_eye_shift - in.world_pos);
    let f = pow(1.0 - max(v.y, 0.0), 3.0);
    let tint = min(vec4<f32>(water_diffuse(in), in.color.a) + globals.water_specular * f, vec4<f32>(GS_MAX));
    var rgb = srgb_to_linear(min(texel.rgb * tint.rgb * globals.water_gain, vec3<f32>(1.0)));
    if globals.water_lit > 0.0 {
        let ndotl = max(dot(normalize(in.world_normal), -globals.sun_dir), 0.0);
        let dim = max(1.0 - globals.water_dim_rate * max(in.fog_depth - globals.water_dim_begin, 0.0), 0.0);
        let light = linear_to_srgb(globals.sun_color) * (GS_MAX * ndotl * globals.water_lit);
        rgb = srgb_to_linear(linear_to_srgb(rgb) * min(light, vec3<f32>(GS_MAX)) * dim);
    }
    var alpha = min(texel.a * tint.a, 1.0);
    let fog = water_fog_amount(in);
    if fog > 0.0 {
        let combined = alpha * (1.0 - fog) + fog;
        let display = linear_to_srgb(rgb) * (alpha * (1.0 - fog))
            + linear_to_srgb(globals.water_fog_color) * fog;
        rgb = srgb_to_linear(display / combined);
        alpha = combined;
    }
    return vec4<f32>(rgb, alpha * far_fade(in.fog_depth));
}

fn water_fog_amount(in: VsOut) -> f32 {
    if globals.water_fog_on < 0.5 || globals.water_fog_begin <= 0.0 || in.view_dist <= globals.water_fog_begin {
        return 0.0;
    }
    return fog_amount_range(in.fog_depth, globals.water_fog_range);
}

@fragment
fn fs_water(in: VsOut) -> @location(0) vec4<f32> {
    return water_color(in);
}

@fragment
fn fs_water_display(in: VsOut) -> @location(0) vec4<f32> {
    let c = water_color(in);
    return vec4<f32>(linear_to_srgb(c.rgb), c.a);
}

// The water's SPECKLE layer (queue W3, `DrawLayer::Speckle`): one frame of
// the map's `SpeckleTextures`, tiled over the water mesh at its own scale and
// scrolled, ADDED over the finished water — the PS2's ALPHA 0x48, `Cs·As +
// Cd` (`analysis/re-water.md` §1 [V]). Its colour is the VU1 overlay's
// routine A (`re-water-colour.md` §1.7 [O]), unlit:
//     colour = SpeckleAmbient + SpeckleSpecular x lobe^32  (GS terms, rgba,
//              clamped at 255/128)
//     lobe   = max(0, l . normalize((p - eye + speckle_shift) * speckle_axis))
// — with `LightAzimAndElev` (1, 0) on every map, a horizontal cos^32 lobe
// toward the sun's azimuth. `Cs` = texel x colour (MODULATE); `As` = the
// sum's alpha ALONE, because the near speckle's TEX0 has its TCC cleared, so
// the sheet's alpha never reaches the blend (`re-water-alpha.md` §7.1
// [V][O]). The instance alpha carries the port's cross-fade weight between
// two frames (`game::viewer::SpeckleAnim`).
//
// Premultiplied into the (One, One) blend. Where the WATER takes the fog
// (`fs_water`), the add fades by the same `fog_amount`: the PS2 lays its `fogspread`
// pass over the far tile after the speckle. The far fade scales it as it
// scales the water.
fn speckle_color(in: VsOut) -> vec4<f32> {
    far_cull(in);
    let uv = in.uv * material.scroll.zw + material.scroll.xy * globals.time;
    let d = (in.world_pos - globals.camera_pos + globals.speckle_shift) * globals.speckle_axis;
    var lobe = 0.0;
    if dot(d, d) > 0.0 {
        lobe = pow(max(dot(globals.speckle_light, normalize(d)), 0.0), 32.0);
    }
    let col = min(globals.speckle_ambient + globals.speckle_specular * lobe, vec4<f32>(GS_MAX));
    let texel = water_texel(uv);
    let rgb = min(texel.rgb * col.rgb * globals.water_gain, vec3<f32>(1.0));
    let far = water_range_weight(in.fog_depth, vec2<f32>(globals.speckle_far_begin, globals.speckle_far_end));
    let near_weight = col.a * in.color.a;
    let far_weight = col.a * in.color.r * texel.a;
    let weight = mix(near_weight, far_weight, far);
    let far_rgb = rgb * far_weight;
    let quantized = select(far_rgb, far_water_add(far_rgb, in.clip_pos.xy), material.detail.z > 0.5);
    let contribution = mix(rgb * near_weight, quantized, far);
    let fade = far_fade(in.fog_depth) * (1.0 - water_fog_amount(in));
    return vec4<f32>(contribution / max(weight, 1e-6), weight * fade);
}

@fragment
fn fs_speckle(in: VsOut) -> @location(0) vec4<f32> {
    let c = speckle_color(in);
    return vec4<f32>(srgb_to_linear(c.rgb) * c.a, 0.0);
}

@fragment
fn fs_speckle_display(in: VsOut) -> @location(0) vec4<f32> {
    let c = speckle_color(in);
    return vec4<f32>(c.rgb * c.a, 0.0);
}

// Sky shells: pre-lit dome art, drawn before everything with no depth test.
// No lighting (the dome texture IS the sky). The map's `DomeInfo.Ambient`
// arrives as the instance colour.
//
// NO sky draw is ever fogged, and that is the ELF's rule, not ours: the sky
// tick draws every shell, the base dome, `Stars` and every `SkyObject` with
// the draw flag 0x20 set (0x20031), and both fog gates test it out --
// BF2 `(flags & 0x20020) == 0x20000` at 723621, BF1 `(flags & 0x20) == 0` at
// 594590 (`analysis/re-fog.md` 2.4 [V]). So `apply_fog` is never reached
// from here. Until 2026-09-03 a PARALLAX shell went through a second,
// FOGGED entry point (`fs_sky_fogged`) on the argument that it is authored
// LANDSCAPE and that leaving it sharp behind fogged terrain left a seam at
// the horizon -- the seam on Kamino. The PS2 draws that shell sharp and the
// seam is what the disc shows; the entry point is deleted.
//
// The shell's own material picks the blend state -- `render::SkyMode`, the
// ELF's per-material GS state under the sky draw flag. OPAQUE and BLEND share
// this entry point and differ only in the pipeline's blend: `None` paints,
// ALPHA_BLENDING composites. There is no third, alpha-tested sky mode (LEAD
// CORRECTION 2, session 12).
@fragment
fn fs_sky(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let base = texel * in.color;
    if in.light == LIGHT_GLOW || in.light == LIGHT_UNSCALED {
        let gain = emission_gain(texel.a, in);
        let rgb = srgb_to_linear(min(linear_to_srgb(base.rgb) * gain, vec3<f32>(1.0)));
        return stored(vec4<f32>(rgb, select(base.a, 1.0, in.light == LIGHT_GLOW)));
    }
    return stored(base);
}

@fragment
fn fs_sky_bloom(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let base = texel * in.color;
    if in.light != LIGHT_GLOW && in.light != LIGHT_UNSCALED {
        return vec4<f32>(vec3<f32>(0.0), base.a);
    }
    let gain = emission_gain(texel.a, in);
    let rgb = min(linear_to_srgb(base.rgb) * gain, vec3<f32>(2.0));
    return vec4<f32>(rgb * 0.5, select(base.a, 1.0, in.light == LIGHT_GLOW));
}

// Sky objects use material lighting, with fog disabled around their draw
// (`analysis/re-bf2-geonosis-atmosphere.md`).
@fragment
fn fs_sky_lit(in: VsOut) -> @location(0) vec4<f32> {
    return stored(shade_unfogged(in));
}

