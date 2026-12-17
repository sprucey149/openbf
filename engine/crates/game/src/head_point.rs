//! Where a soldier's head hit sphere sits on his rig, so a shot at the
//! drawn head is a head shot and a shot at the body a body shot.
//!
//! BF2 puts the head sphere on bone_head x (0.035, 0.03, 0) (FUN_00282f78
//! B2:216195-216340) and adds the class's CollisionHeadOffset
//! (FUN_0024f350 B2:168821-169060; analysis/re-hitzones.md 1). The
//! battle droid and the super battle droid share one rig. Its head point
//! stands 1.79 m up, but the battle droid's drawn head is centred 0.09 m
//! lower and further forward, and the super droid's head is the top of
//! his chest: his whole body ends at 1.77 m. BF2's droid classes move the
//! head down for these models: (0, -0.11, 0.05) for the battle droids
//! (cis_inf_default) and (0, -0.2, 0) for the super droid
//! (cis_inf_rifleman).
//!
//! OURS (the maintainer, 2026-12-16: a shot at the head is a head shot, a
//! shot at the body a body shot; follow the drawn head): those offsets put
//! the sphere 5-12 cm under the drawn head, so a shot at the chest scored
//! the head. openbf fits the point to the drawn head instead
//! ([fitted_head_point]): the sphere rests on the head's lowest vertex,
//! as the clone trooper's does, and keeps BF2's radius. It is a point on
//! bone_head, so it follows the head standing, crouched, prone and seated.
//! The sphere still reaches over the droids' drawn tops (less than BF2's
//! plain point did). BF1 draws the same two models and takes the same
//! points (BF1 moves no head).
//!
//! Not moved: the other authored offsets (snipers, Wookiees, the Jawa,
//! Grievous). They fit BF2's head table per animation bank, not the
//! per-model points openbf uses, and on these models the plain point is
//! already inside the drawn head (tests/suite/head_volumes.rs).

use crate::assets::SkinnedAsset;
use core::fmath::FloatExt;
use glam::Vec3;

/// BF2's head point in bone_head's frame.
pub const HEAD_POINT: Vec3 = Vec3::new(0.035, 0.03, 0.0);

/// (model, head point in bone_head's frame, +X up the spine, +Y forward):
/// [fitted_head_point] at BF2's droid head radius (0.17 x 1.788 /
/// 1.673), the higher of the two games' rigs (BF1's super droid fits 12 mm
/// lower), so in neither does the sphere reach under the drawn head; to
/// the millimetre, tests/suite/head_volumes.rs holding it to the rigs.
pub const HEAD_AT: &[(&str, [f32; 3])] = &[
    ("cis_inf_bdroid", [-0.006, 0.109, 0.0]),
    ("cis_inf_sbdroid", [-0.016, 0.064, 0.0]),
];

/// The head sphere's centre on model's bone_head, in the bone's frame.
pub fn head_point(model: &str) -> Vec3 {
    HEAD_AT
        .iter()
        .find(|(m, _)| m.eq_ignore_ascii_case(model))
        .map_or(HEAD_POINT, |(_, p)| Vec3::from_array(*p))
}

/// The head point that fits asset's drawn head (OURS, the droids'
/// [HEAD_AT]), in bone_head's frame: centred on the head vertices
/// across and front to back as modelled (bone_head's bind frame), and
/// raised up the spine until a sphere of radius r rests on the drawn
/// head's lowest vertex standing (the rifle stand idle at frame 4, as
/// roster::STANCE_BODY is taken). None without the head, its vertices
/// or the idle.
pub fn fitted_head_point(asset: &SkinnedAsset, r: f32) -> Option<Vec3> {
    let (sk, m) = (&asset.skeleton, &asset.mesh);
    let b = sk.index_of("bone_head")?;
    let clip = crate::animator::find_clip(&asset.clips, "human_rifle_stand_idle_emote")?;
    let palette = sk.palette(&asset.clips[clip].sample_frame(sk, 4).locals());
    let to_bone = sk.global_bind[b].inverse();
    let (mut lo, mut hi, mut floor) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN), f32::MAX);
    for i in head_vertices(asset) {
        let (j, w) = (m.joints[i], m.weights[i]);
        let at = Vec3::from(m.positions[i]);
        let p: Vec3 = (0..4)
            .filter(|&k| w[k] > 0.0)
            .map(|k| palette[usize::from(j[k])].transform_point3(at) * w[k])
            .sum();
        floor = floor.fmin(p.y);
        lo = lo.min(to_bone.transform_point3(at));
        hi = hi.max(to_bone.transform_point3(at));
    }
    // Height over the feet is linear in the point's place up the spine.
    let bone = palette[b] * sk.global_bind[b];
    let mid = (lo + hi) * 0.5;
    let y0 = bone.transform_point3(Vec3::new(0.0, mid.y, mid.z)).y;
    let up = bone.x_axis.y;
    (lo.x <= hi.x && up > 0.1).then(|| Vec3::new((floor + r - y0) / up, mid.y, mid.z))
}

/// The vertices of a soldier model's drawn head: those skinned mostly to
/// bone_head, else to bone_neck (the Gamorrean's head). A model whose head
/// is part of its chest mesh (the super battle droid) has neither; it
/// takes the chest's vertices in its top 0.15 m and within 0.12 m of its
/// middle, in the bind pose.
pub fn head_vertices(asset: &SkinnedAsset) -> Vec<usize> {
    let (sk, m) = (&asset.skeleton, &asset.mesh);
    let weight = |i: usize, bone: Option<usize>| -> f32 {
        let (j, w) = (m.joints[i], m.weights[i]);
        (0..4)
            .filter(|&k| Some(usize::from(j[k])) == bone)
            .map(|k| w[k])
            .sum()
    };
    for bone in ["bone_head", "bone_neck"] {
        let b = sk.index_of(bone);
        let out: Vec<usize> = (0..m.positions.len())
            .filter(|&i| weight(i, b) > 0.5)
            .collect();
        if !out.is_empty() {
            return out;
        }
    }
    let rib = sk.index_of("bone_ribcage");
    let top = m
        .positions
        .iter()
        .map(|p| p[1])
        .fold(f32::MIN, |a, b| a.fmax(b));
    (0..m.positions.len())
        .filter(|&i| {
            let p = m.positions[i];
            weight(i, rib) > 0.5 && p[1] > top - 0.15 && p[0].abs() < 0.12
        })
        .collect()
}
