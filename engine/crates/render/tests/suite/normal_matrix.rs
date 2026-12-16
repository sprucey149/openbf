//! Headless GPU referee for non-uniform normal transforms in shader_base.wgsl
//! (vs_main / mesh_vertex and vs_skinned). Ignored by default because it needs
//! a GPU adapter; run through scripts/gpu_tests.sh.

use glam::{Mat4, Vec3};
use render::{
    Camera, DrawCmd, DrawLayer, LightPath, Lighting, MeshData, SkinnedDrawCmd, SkinnedMeshData,
};

use crate::common::{capture_pixel, headless, pixel, N};

fn linear_to_srgb(linear: f32) -> f32 {
    let l = linear.clamp(0.0, 1.0);
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

fn gs_sun_byte(sun_linear: f32, ndotl: f32) -> u8 {
    ((linear_to_srgb(sun_linear) * ndotl.clamp(0.0, 1.0)).clamp(0.0, 1.0) * 255.0).round() as u8
}

fn overhead_sun() -> Lighting {
    Lighting {
        sun_dir: Vec3::new(0.0, -1.0, 0.0),
        sun_color: [0.5, 0.5, 0.5],
        sun_static: true,
        light2: None,
        ambient_sky: [0.0, 0.0, 0.0],
        ambient_ground: [0.0, 0.0, 0.0],
        ..Lighting::default()
    }
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored)"]
fn stretched_rigid_and_skinned_meshes_use_inverse_transpose_normal() {
    let mut r = headless();
    r.lighting = overhead_sun();
    let cam = Camera::default();

    // Tilted normal (-1, 1, 0).normalize() on a quad at z = -3.
    let n_tilted = Vec3::new(-1.0, 1.0, 0.0).normalize();
    let n_arr = [n_tilted.x, n_tilted.y, n_tilted.z];
    let positions = [
        [-4.0, -4.0, 0.0],
        [4.0, -4.0, 0.0],
        [4.0, 4.0, 0.0],
        [-4.0, 4.0, 0.0],
    ];
    let rigid = r
        .add_mesh(&MeshData {
            positions: &positions,
            normals: &[n_arr; 4],
            uvs: &[[0.0, 0.0]; 4],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("rigid mesh upload");

    let skinned = r
        .add_skinned_mesh(&SkinnedMeshData {
            positions: &positions,
            normals: &[n_arr; 4],
            uvs: &[[0.0, 0.0]; 4],
            colors: None,
            joints: &[[0, 0, 0, 0]; 4],
            weights: &[[1.0, 0.0, 0.0, 0.0]; 4],
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("skinned mesh upload");

    // 1) Uniform scale (2, 2, 2): normal stays (-1, 1, 0).normalize(), ndotl = 0.7071.
    let uniform_model =
        Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0)) * Mat4::from_scale(Vec3::splat(2.0));
    let uniform_draw =
        DrawCmd::flat(rigid, [1.0, 1.0, 1.0, 1.0], uniform_model).with_light(LightPath::Character);
    r.render(&cam, &[uniform_draw], [0.0, 0.0, 0.0, 1.0])
        .expect("uniform rigid render");
    let (uniform_buf, w, _) = r.capture_rgba().expect("capture uniform");
    let uniform_px = pixel(&uniform_buf, w, N / 2, N / 2);

    // 2) Stretched scale (4, 0.25, 1) on rigid mesh:
    //    True inverse-transpose normal is (-0.25, 4.0, 0).normalize(), ndotl = 0.9980.
    //    Naive model*n gives (-4.0, 0.25, 0).normalize(), ndotl = 0.0624 (nearly dark).
    let stretched_model = Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0))
        * Mat4::from_scale(Vec3::new(4.0, 0.25, 1.0));
    let stretched_draw = DrawCmd::flat(rigid, [1.0, 1.0, 1.0, 1.0], stretched_model)
        .with_light(LightPath::Character);
    r.render(&cam, &[stretched_draw], [0.0, 0.0, 0.0, 1.0])
        .expect("stretched rigid render");
    let (stretched_buf, _, _) = r.capture_rgba().expect("capture stretched");
    let stretched_px = pixel(&stretched_buf, w, N / 2, N / 2);

    // 3) Combined scene: uniform-scale quad on left half, stretched quad on right half.
    let left_quad = r
        .add_mesh(&MeshData {
            positions: &[
                [-1.0, -1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 1.0, 0.0],
                [-1.0, 1.0, 0.0],
            ],
            normals: &[n_arr; 4],
            uvs: &[[0.0, 0.0]; 4],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("left mesh upload");
    let right_quad = r
        .add_mesh(&MeshData {
            positions: &[
                [0.0, -1.0, 0.0],
                [1.0, -1.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            normals: &[n_arr; 4],
            uvs: &[[0.0, 0.0]; 4],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("right mesh upload");
    let right_model = Mat4::from_translation(Vec3::new(0.2, 0.0, -3.0))
        * Mat4::from_scale(Vec3::new(2.0, 0.5, 1.0));
    let scene_draws = [
        DrawCmd::flat(
            left_quad,
            [1.0, 1.0, 1.0, 1.0],
            Mat4::from_translation(Vec3::new(-0.2, 0.0, -3.0)) * Mat4::from_scale(Vec3::splat(1.2)),
        )
        .with_light(LightPath::Character),
        DrawCmd::flat(right_quad, [1.0, 1.0, 1.0, 1.0], right_model)
            .with_light(LightPath::Character),
    ];
    r.render(&cam, &scene_draws, [0.0, 0.0, 0.0, 1.0])
        .expect("combined scene render");
    let (scene_buf, _, _) = r.capture_rgba().expect("capture scene");

    let expected_uniform = gs_sun_byte(0.5, n_tilted.y);
    let expected_stretched = gs_sun_byte(
        0.5,
        render::normal_matrix::transform_normal(stretched_model, n_tilted).y,
    );
    let expected_right = gs_sun_byte(
        0.5,
        render::normal_matrix::transform_normal(right_model, n_tilted).y,
    );

    assert!(
        uniform_px[0].abs_diff(expected_uniform) <= 3,
        "uniform pixel {uniform_px:?} vs expected {expected_uniform}"
    );
    assert!(
        stretched_px[0].abs_diff(expected_stretched) <= 3,
        "stretched rigid pixel {stretched_px:?} vs expected {expected_stretched} (uniform was {uniform_px:?})"
    );
    assert!(
        stretched_px[0] > uniform_px[0] + 20,
        "stretched quad should be brighter than 45-deg uniform quad: stretched={stretched_px:?}, uniform={uniform_px:?}"
    );
    let left_px = pixel(&scene_buf, w, 16, N / 2);
    let right_px = pixel(&scene_buf, w, 48, N / 2);
    assert!(
        left_px[0].abs_diff(expected_uniform) <= 3,
        "scene left uniform pixel {left_px:?} vs expected {expected_uniform}"
    );
    assert!(
        right_px[0].abs_diff(expected_right) <= 3,
        "scene right stretched pixel {right_px:?} vs expected {expected_right}"
    );

    // 4) Same stretched transform on a skinned draw (vs_skinned).
    let skinned_draw = SkinnedDrawCmd {
        mesh: skinned,
        texture: None,
        color: [1.0, 1.0, 1.0, 1.0],
        model: stretched_model,
        palette: vec![Mat4::IDENTITY].into(),
        layer: DrawLayer::Opaque,
        light: LightPath::Character,
        lit: None,
    };
    r.render_frame(&cam, &[], &[skinned_draw], [0.0, 0.0, 0.0, 1.0], None)
        .expect("stretched skinned render");
    let skinned_px = capture_pixel(&mut r, N / 2, N / 2);
    assert!(
        skinned_px[0].abs_diff(expected_stretched) <= 3,
        "stretched skinned pixel {skinned_px:?} vs expected {expected_stretched}"
    );
}

// A vertex shared by two joints turns its normal by the blended joint matrix,
// as before. Only the instance matrix gets the inverse-transpose.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored)"]
fn blended_skin_keeps_the_blended_joint_normal() {
    let mut r = headless();
    r.lighting = overhead_sun();
    let cam = Camera::default();
    let n = Vec3::new(1.0, 0.0, 1.0).normalize();
    let skinned = r
        .add_skinned_mesh(&SkinnedMeshData {
            positions: &[
                [-4.0, -4.0, 0.0],
                [4.0, -4.0, 0.0],
                [4.0, 4.0, 0.0],
                [-4.0, 4.0, 0.0],
            ],
            normals: &[n.to_array(); 4],
            uvs: &[[0.0, 0.0]; 4],
            colors: None,
            joints: &[[0, 1, 0, 0]; 4],
            weights: &[[0.5, 0.5, 0.0, 0.0]; 4],
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("skinned mesh upload");
    // Half of identity and half of a quarter turn: not orthogonal.
    let turn = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let skin = (Mat4::IDENTITY + turn) * 0.5;
    let skin_n = (skin * n.extend(0.0)).truncate();
    let uniform = Mat4::from_translation(Vec3::new(0.0, 0.0, -3.0));
    let stretched = uniform * Mat4::from_scale(Vec3::new(4.0, 0.25, 1.0));
    for (model, expected_n) in [
        (uniform, skin_n.normalize()),
        (
            stretched,
            render::normal_matrix::transform_normal(stretched, skin_n).normalize(),
        ),
    ] {
        let draw = SkinnedDrawCmd {
            mesh: skinned,
            texture: None,
            color: [1.0, 1.0, 1.0, 1.0],
            model,
            palette: vec![Mat4::IDENTITY, turn].into(),
            layer: DrawLayer::Opaque,
            light: LightPath::Character,
            lit: None,
        };
        r.render_frame(&cam, &[], &[draw], [0.0, 0.0, 0.0, 1.0], None)
            .expect("blended skinned render");
        let px = capture_pixel(&mut r, N / 2, N / 2);
        let expected = gs_sun_byte(0.5, expected_n.y);
        assert!(
            px[0].abs_diff(expected) <= 3,
            "blended skin pixel {px:?} vs expected {expected} for {model}"
        );
    }
}
