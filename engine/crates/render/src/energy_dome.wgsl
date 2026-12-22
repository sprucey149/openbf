// The energy shell (`energy_dome.rs`, OURS): premultiplied tint with a
// Fresnel rim, a soft contact against the scene's depth, a drifting
// hexagon tiling and the grow front. Every term is bounded so the shell can tint
// toward its colour but never blow out to white.

struct Params {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    // A stored depth d sits at clip w = y / (d - x).
    depth: vec4<f32>,
    // xyz the eye, w 1 when the eye is inside the shell.
    eye: vec4<f32>,
    // xyz the ellipsoid's half extents, w the grow.
    half_grow: vec4<f32>,
    // rgb the face-on tint, a the face-on opacity.
    body: vec4<f32>,
    // rgb the rim tint, a the opacity the rim adds.
    rim: vec4<f32>,
    // max opacity, Fresnel power, far wall weight, soft contact metres.
    shape: vec4<f32>,
    // emissive scale, emissive cap, grow front glow, grow front width.
    glow: vec4<f32>,
    // cell spacing (pattern units), line opacity, shimmer opacity, drift
    // radians.
    pattern: vec4<f32>,
    // seconds, pulse cycles a second, pulse depth, sun scatter.
    clock: vec4<f32>,
    // xyz toward the sun.
    sun: vec4<f32>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // The ellipsoid's normal in its own frame (per vertex, renormalized
    // per pixel).
    @location(1) n_local: vec3<f32>,
    @location(2) grow_v: f32,
    // Clip w: the shell's own view depth.
    @location(3) view_w: f32,
    // The point on the pattern's plane in cells, drifted round the crown.
    @location(4) cells: vec2<f32>,
    // Height over the half height, for the pulse band.
    @location(5) rise: f32,
};

@vertex
fn vs_main(
    @location(0) pos: vec3<f32>,
    @location(1) grow_v: f32,
    @location(2) plane: vec2<f32>,
) -> VsOut {
    var out: VsOut;
    let world = (p.model * vec4<f32>(pos, 1.0)).xyz;
    out.clip = p.view_proj * vec4<f32>(world, 1.0);
    out.view_w = out.clip.w;
    out.world = world;
    let half = p.half_grow.xyz;
    out.n_local = normalize(pos / (half * half));
    out.grow_v = grow_v;
    let cd = cos(p.pattern.w);
    let sd = sin(p.pattern.w);
    out.cells = vec2<f32>(cd * plane.x - sd * plane.y, sd * plane.x + cd * plane.y) / p.pattern.x;
    out.rise = pos.y / half.y;
    return out;
}

const SQRT3: f32 = 1.7320508;

// Distance from a hexagon's centre in the metric where its edges sit at 0.5.
fn hex_dist(q: vec2<f32>) -> f32 {
    let a = abs(q);
    return max(dot(a, vec2<f32>(0.5, 0.5 * SQRT3)), a.x);
}

// The nearest hexagon centre's offset (xy) and the centre itself (zw).
fn hex_cell(uv: vec2<f32>) -> vec4<f32> {
    let r = vec2<f32>(1.0, SQRT3);
    let h = r * 0.5;
    let a = uv - r * floor(uv / r) - h;
    let b = (uv - h) - r * floor((uv - h) / r) - h;
    let gv = select(b, a, dot(a, a) < dot(b, b));
    return vec4<f32>(gv, uv - gv);
}

fn hash12(q: vec2<f32>) -> f32 {
    let k = fract(q * vec2<f32>(0.1031, 0.1030));
    let d = dot(k, k.yx + 33.33);
    return fract((k.x + k.y) * (k.x + d));
}

// The hexagon tiling at `uv` (cells; `cell_px` a cell's size in pixels,
// inverted; `t` the clock): x its lines (0..1, antialiased, faded out where
// a cell is too small on screen), y its shimmering cell fill (0..1).
fn tiling(uv: vec2<f32>, cell_px: f32, t: f32) -> vec2<f32> {
    let c = hex_cell(uv);
    let edge = 0.5 - hex_dist(c.xy);
    // Lines about a pixel and a half wide however close, never more than
    // 2 % of a cell however far (where the tiling fades anyway).
    let aa = max(0.7 * cell_px, 1e-5);
    let width = min(0.02, 1.5 * aa);
    let line = 1.0 - smoothstep(width, width + aa, edge);
    let dense = 1.0 - smoothstep(0.06, 0.2, cell_px);
    // Each cell's own slow triangle wave, peaking sharply now and then.
    let phase = hash12(c.zw * 7.13 + 1.7);
    let s = abs(fract(t * (0.055 + 0.065 * phase) + phase) * 2.0 - 1.0);
    let s2 = s * s;
    let s4 = s2 * s2;
    let shimmer = s4 * s4 * smoothstep(0.0, 0.25, edge);
    return vec2<f32>(line * dense, shimmer * mix(0.4, 1.0, dense));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Soft contact with the scene behind the shell, in view depth.
    let d = textureLoad(scene_depth, vec2<i32>(in.clip.xy), 0);
    let scene_w = p.depth.y / max(d - p.depth.x, 1e-7);
    let gap = select(scene_w - in.view_w, 1e9, d <= 0.0);
    return shade(in, smoothstep(0.0, 1.0, clamp(gap / p.shape.w, 0.0, 1.0)));
}

// No soft contact: for adapters that cannot load depth texels (OpenGL).
@fragment
fn fs_hard(in: VsOut) -> @location(0) vec4<f32> {
    return shade(in, 1.0);
}

fn shade(in: VsOut, soft: f32) -> vec4<f32> {
    let grow = p.half_grow.w;
    let inside = p.eye.w > 0.5;

    // The ellipsoid's own normal, per pixel (the model only turns it).
    let n_local = normalize(in.n_local);
    let n = (p.model * vec4<f32>(n_local, 0.0)).xyz;
    let v = normalize(p.eye.xyz - in.world);
    let ndv = dot(n, v);
    let c = 1.0 - clamp(abs(ndv), 0.0, 1.0);
    let fres = pow(c, p.shape.y);
    // From outside the far wall is seen through the near one; from inside
    // every ray meets one wall.
    let face = select(p.shape.z, 1.0, inside || ndv > 0.0);

    // The hexagon tiling on the shell's own chart (one plane for the whole
    // shell, laid out by the game so cells keep their size and shape).
    let t = p.clock.x;
    let lat = tiling(in.cells, length(fwidth(in.cells)), t);
    // The lines' slow pulse, a soft band travelling down from the crown.
    let band = abs(fract(in.rise * 0.8 + t * p.clock.y) * 2.0 - 1.0);
    let pulse = 1.0 + p.clock.z * (band * 2.0 - 1.0);
    let lines = lat.x * pulse;

    // The grow: shown below the grow coordinate, a soft front that fades out
    // as the dome completes.
    let gv = in.grow_v;
    let shown = 1.0 - smoothstep(grow - 0.02, grow, gv);
    var front = 0.0;
    if grow < 1.0 {
        let ahead = (grow - gv) / p.glow.w;
        front = exp(-ahead * ahead) * (1.0 - smoothstep(0.8, 1.0, grow)) * p.glow.z;
    }

    // Toward the sun the shell scatters a little more of its tint.
    let toward = max(dot(-v, p.sun.xyz), 0.0);
    let t2 = toward * toward;
    let t4 = t2 * t2;
    let scatter = p.clock.w * t4 * t4;

    let weight = face * soft * shown;
    let alpha = min(
        p.body.a + p.rim.a * fres + p.pattern.y * lines + p.pattern.z * lat.y + scatter + front,
        p.shape.x,
    ) * weight;
    let tint = mix(p.body.rgb, p.rim.rgb, clamp(fres + 0.6 * lines + front, 0.0, 1.0));
    let emissive = min(p.glow.x * (0.5 * fres + lines + 0.5 * lat.y + front), p.glow.y) * weight;
    let add = tint * alpha + p.rim.rgb * emissive;
    if HDR {
        // As the world shader's `stored` draws a source-over blend.
        let low = dome_encode(add + (1.0 - alpha) * 0.0100228);
        let high = dome_encode(add + (1.0 - alpha) * 0.6038273);
        let slope = dot(high - low, vec3<f32>(1.0 / 3.0)) / 0.7;
        let base = mix(low - slope * 0.1, high - slope * 0.8, 0.25);
        return vec4<f32>(max(base, vec3<f32>(0.0)), 1.0 - slope);
    }
    return vec4<f32>(add, alpha);
}

// The High tiers' HDR world (#198, `render::hdr`) stores display values and
// has no hardware encoding.
override HDR: bool = false;

fn dome_encode(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}
