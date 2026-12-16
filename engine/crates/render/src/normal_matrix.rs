//! Normal transform helper mirroring WGSL normal_matrix_mul in shader_base.wgsl
//! (also used by grass.wgsl). Skinned draws blend joints first, then apply
//! this to the instance matrix only (skinned_normal).
//!
//! For rotation plus uniform scale (including uniform reflections), the upper
//! 3x3 is orthogonal up to a scalar, so the fast path returns the legacy direct
//! multiply bit-for-bit. For non-uniform scale or shear, the inverse-transpose
//! of the upper 3x3 (via scale-normalized cofactors) keeps transformed normals
//! perpendicular to transformed surface tangents without overflow or underflow.
//!
//! A framed draw (the first-person arms and weapon) instead drops its view
//! stretch and is lit as if unstretched: `framed_normal`.

use glam::{Mat4, Vec3};

const UNIFORM_TOL: f32 = 1.0e-5;
const DET_EPS: f32 = 1.0e-7;
const LEN2_EPS: f32 = 1.0e-24;

/// True when the upper 3x3 of model is orthogonal with equal column lengths
/// within UNIFORM_TOL (covers rotations, uniform scales, and uniform mirrors).
pub fn is_uniform_orthogonal(model: Mat4) -> bool {
    let c0 = model.x_axis.truncate();
    let c1 = model.y_axis.truncate();
    let c2 = model.z_axis.truncate();
    let l0 = c0.dot(c0);
    let l1 = c1.dot(c1);
    let l2 = c2.dot(c2);
    let max_l = l0.max(l1.max(l2));
    if max_l <= 0.0 {
        return true;
    }
    let scale_diff = (l0 - l1).abs().max((l1 - l2).abs().max((l2 - l0).abs()));
    let ortho_err = c0.dot(c1).abs().max(c1.dot(c2).abs().max(c2.dot(c0).abs()));
    scale_diff <= UNIFORM_TOL * max_l && ortho_err <= UNIFORM_TOL * max_l
}

/// Transform a local normal through model using the inverse-transpose of the
/// upper 3x3 when model has non-uniform scale or shear, or the direct linear
/// multiply when model is orthogonal with uniform scale.
pub fn transform_normal(model: Mat4, n: Vec3) -> Vec3 {
    let c0 = model.x_axis.truncate();
    let c1 = model.y_axis.truncate();
    let c2 = model.z_axis.truncate();
    let l0 = c0.dot(c0);
    let l1 = c1.dot(c1);
    let l2 = c2.dot(c2);
    let max_l = l0.max(l1.max(l2));
    if max_l <= 0.0 {
        return (model * n.extend(0.0)).truncate();
    }
    let scale_diff = (l0 - l1).abs().max((l1 - l2).abs().max((l2 - l0).abs()));
    let ortho_err = c0.dot(c1).abs().max(c1.dot(c2).abs().max(c2.dot(c0).abs()));
    if scale_diff <= UNIFORM_TOL * max_l && ortho_err <= UNIFORM_TOL * max_l {
        return (model * n.extend(0.0)).truncate();
    }
    let inv_s = 1.0 / max_l.sqrt();
    let a0 = c0 * inv_s;
    let a1 = c1 * inv_s;
    let a2 = c2 * inv_s;
    let cof0 = a1.cross(a2);
    let cof1 = a2.cross(a0);
    let cof2 = a0.cross(a1);
    let det = a0.dot(cof0);
    if det.abs() <= DET_EPS {
        return (model * n.extend(0.0)).truncate();
    }
    let t = (cof0 * n.x + cof1 * n.y + cof2 * n.z) / det;
    let t_len2 = t.dot(t);
    if t_len2 <= LEN2_EPS {
        return Vec3::ZERO;
    }
    t * (n.length() / t_len2.sqrt())
}

/// Instance light bit for a [`crate::DrawCmd::framed`] draw.
pub const FRAMED_BIT: u32 = 0x400;

/// [`FRAMED_BIT`] when `framed`, else 0.
pub fn framed_bit(framed: bool) -> u32 {
    if framed {
        FRAMED_BIT
    } else {
        0
    }
}

/// A framed draw's normal (WGSL framed_normal). Its model is eye * S * T:
/// S stretches the camera's x and y (the view's framing), T is a turn with
/// any uniform scale. In the camera frame each row of S * T is a row of T
/// times its stretch, so unit rows give T back and the normal is lit as if
/// unstretched. `eye` turns camera axes into the world (the inverse view).
/// Rotation plus uniform scale keeps the direct multiply, bit for bit.
pub fn framed_normal(model: Mat4, eye: Mat4, n: Vec3) -> Vec3 {
    if is_uniform_orthogonal(model) {
        return (model * n.extend(0.0)).truncate();
    }
    let e = glam::Mat3::from_mat4(eye);
    let rows = (e.transpose() * glam::Mat3::from_mat4(model)).transpose();
    let unit = |r: Vec3| r * (1.0 / r.dot(r).max(LEN2_EPS).sqrt());
    let turn =
        glam::Mat3::from_cols(unit(rows.x_axis), unit(rows.y_axis), unit(rows.z_axis)).transpose();
    e * (turn * n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat3, Quat};

    fn legacy_normal(model: Mat4, n: Vec3) -> Vec3 {
        (model * n.extend(0.0)).truncate()
    }

    #[test]
    fn uniform_scale_and_rotation_stay_bit_identical() {
        let rot = Quat::from_euler(glam::EulerRot::YXZ, 0.73, -0.41, 1.19);
        let cases = [
            Mat4::IDENTITY,
            Mat4::from_rotation_translation(rot, Vec3::new(12.0, -4.0, 8.0)),
            Mat4::from_scale_rotation_translation(
                Vec3::splat(0.25),
                rot,
                Vec3::new(-3.0, 5.0, 1.0),
            ),
            Mat4::from_scale_rotation_translation(Vec3::splat(3.5), rot, Vec3::new(0.0, 2.0, -7.0)),
            Mat4::from_scale(Vec3::new(-2.0, 2.0, 2.0)) * Mat4::from_quat(rot),
        ];
        let normals = [
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec3::new(-1.0, 1.0, 0.5).normalize(),
            Vec3::new(0.0, 127.0 / 128.0, 0.0),
        ];
        for m in cases {
            assert!(is_uniform_orthogonal(m), "expected uniform orthogonal: {m}");
            for n in normals {
                let got = transform_normal(m, n);
                let old = legacy_normal(m, n);
                assert_eq!(got.x.to_bits(), old.x.to_bits(), "x bits differ");
                assert_eq!(got.y.to_bits(), old.y.to_bits(), "y bits differ");
                assert_eq!(got.z.to_bits(), old.z.to_bits(), "z bits differ");
            }
        }
    }

    #[test]
    fn non_uniform_scale_preserves_surface_perpendicularity() {
        let rot = Quat::from_euler(glam::EulerRot::YXZ, 0.6, 0.35, -0.2);
        let model = Mat4::from_rotation_translation(rot, Vec3::new(1.0, 2.0, -3.0))
            * Mat4::from_scale(Vec3::new(4.0, 0.25, 1.5));
        assert!(!is_uniform_orthogonal(model));

        // Tilted 45-degree plane with two orthogonal tangents and unit normal.
        let t1 = Vec3::new(1.0, 1.0, 0.0).normalize();
        let t2 = Vec3::Z;
        let n = Vec3::new(-1.0, 1.0, 0.0).normalize();

        let wt1 = (model * t1.extend(0.0)).truncate().normalize();
        let wt2 = (model * t2.extend(0.0)).truncate().normalize();
        let wn = transform_normal(model, n);
        assert!((wn.length() - 1.0).abs() < 1e-5, "length={}", wn.length());
        assert!(
            wt1.dot(wn).abs() < 1e-5,
            "normal not perpendicular to wt1: dot={}",
            wt1.dot(wn)
        );
        assert!(
            wt2.dot(wn).abs() < 1e-5,
            "normal not perpendicular to wt2: dot={}",
            wt2.dot(wn)
        );

        // Confirm the legacy path fails perpendicularity badly on this transform.
        let bad = legacy_normal(model, n).normalize();
        assert!(
            wt1.dot(bad).abs() > 0.7,
            "expected legacy normal skew > 0.7, got {}",
            wt1.dot(bad)
        );
    }

    #[test]
    fn non_uniform_reflection_keeps_outward_sign_and_perpendicularity() {
        let model = Mat4::from_scale(Vec3::new(-3.0, 0.5, 2.0));
        assert!(!is_uniform_orthogonal(model));
        let t1 = Vec3::new(1.0, 1.0, 0.0).normalize();
        let n = Vec3::new(-1.0, 1.0, 0.0).normalize();
        let wt1 = (model * t1.extend(0.0)).truncate().normalize();
        let wn = transform_normal(model, n);
        assert!(wt1.dot(wn).abs() < 1e-5);
        // Expected inverse-transpose direction: (-1/(-3), 1/0.5, 0) = (+1/3, +2, 0).
        let expected = Vec3::new(1.0 / 3.0, 2.0, 0.0).normalize();
        assert!(
            wn.dot(expected) > 0.9999,
            "got {wn:?}, expected {expected:?}"
        );
    }

    #[test]
    fn shear_matrix_preserves_perpendicularity() {
        let shear = Mat3::from_cols(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.5, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let model = Mat4::from_mat3(shear);
        assert!(!is_uniform_orthogonal(model));
        let t1 = Vec3::new(0.0, 1.0, 0.0);
        let t2 = Vec3::new(0.0, 0.0, 1.0);
        let n = Vec3::new(1.0, 0.0, 0.0);
        let wt1 = (model * t1.extend(0.0)).truncate().normalize();
        let wt2 = (model * t2.extend(0.0)).truncate().normalize();
        let wn = transform_normal(model, n);
        assert!(wt1.dot(wn).abs() < 1e-5, "dot wt1={}", wt1.dot(wn));
        assert!(wt2.dot(wn).abs() < 1e-5, "dot wt2={}", wt2.dot(wn));
    }

    #[test]
    fn singular_zero_and_extreme_scales_stay_finite() {
        for m in [
            Mat4::ZERO,
            Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0)),
            Mat4::from_scale(Vec3::new(1.0e6, 2.0e6, 5.0e5)),
            Mat4::from_scale(Vec3::new(1.0e-6, 2.0e-6, 5.0e-7)),
        ] {
            let wn = transform_normal(m, Vec3::new(0.6, 0.8, 0.0));
            assert!(wn.is_finite(), "non-finite normal for {m}: {wn:?}");
        }
        assert_eq!(
            transform_normal(Mat4::from_scale(Vec3::new(4.0, 0.25, 1.0)), Vec3::ZERO),
            Vec3::ZERO
        );
        let tiny = Mat4::from_scale(Vec3::new(4.0e-6, 2.5e-7, 1.0e-6));
        let wn = transform_normal(tiny, Vec3::new(-1.0, 1.0, 0.0).normalize());
        let expected = Vec3::new(-0.25, 4.0, 0.0).normalize();
        assert!(
            wn.dot(expected) > 0.9999,
            "tiny scale: {wn:?} vs {expected:?}"
        );
    }

    // The first-person arms and weapon: eye * S * T, S the view's framing
    // (game::first_person::model_matrix). The light must see T, not S.
    #[test]
    fn a_framed_draw_is_lit_as_if_unstretched() {
        let eye = Mat4::from_rotation_translation(
            Quat::from_euler(glam::EulerRot::YXZ, 0.9, -0.3, 0.1),
            Vec3::new(40.0, 3.0, -12.0),
        );
        let turn = Mat4::from_rotation_translation(
            Quat::from_euler(glam::EulerRot::YXZ, -0.4, 0.7, 0.25),
            Vec3::new(0.1, -0.2, -0.4),
        );
        let n = Vec3::new(-1.0, 1.0, 0.5).normalize();
        let want = (eye * turn * n.extend(0.0)).truncate();
        // BF1 at the default view is about 1.43, BF2 about 0.91.
        for frame in [0.5, 0.91, 1.43, 2.0] {
            let model = eye * Mat4::from_scale(Vec3::new(frame, frame, 1.0)) * turn;
            let got = framed_normal(model, eye, n);
            assert!(
                (got - want).length() < 1e-5,
                "frame {frame}: {got} vs {want}"
            );
            // A uniform bone scale is dropped with the stretch.
            let scaled = model * Mat4::from_scale(Vec3::splat(0.5));
            let got = framed_normal(scaled, eye, n).normalize();
            assert!((got - want).length() < 1e-5, "scaled {frame}: {got}");
            // The stretched prop rule tilts it (about a degree at 0.91).
            let bent = transform_normal(model, n).normalize();
            assert!(bent.dot(want) < 0.9999, "frame {frame}: {bent} vs {want}");
        }
    }

    #[test]
    fn an_unstretched_framed_draw_keeps_the_direct_multiply() {
        let eye = Mat4::from_rotation_translation(
            Quat::from_euler(glam::EulerRot::YXZ, 0.9, -0.3, 0.1),
            Vec3::new(40.0, 3.0, -12.0),
        );
        let model = eye * Mat4::from_rotation_x(0.6);
        let n = Vec3::new(0.3, -0.8, 0.5);
        let got = framed_normal(model, eye, n);
        let old = legacy_normal(model, n);
        assert_eq!(
            got.to_array().map(f32::to_bits),
            old.to_array().map(f32::to_bits)
        );
    }

    #[test]
    fn the_shader_reads_the_same_framed_bit() {
        let wgsl = crate::world_wgsl::WORLD_WGSL;
        assert!(wgsl.contains(&format!("const FRAMED_BIT: u32 = {FRAMED_BIT:#x}u;")));
    }
}
