//! A shot at the drawn head is a head shot (the maintainer, 2026-12-16):
//! every soldier model's head sphere sits on his drawn head in each pose.
//! The drawn head is the model's head vertices (game::head_point::
//! head_vertices) under the pose; the sphere's centre is the
//! STANCE_BODY row the sim reads. Seated gunners: gunner_snipe.

use glam::{Vec3, Vec3Swizzles};

/// The head vertices' bounds, at(i) placing vertex i (lower, upper).
pub fn head_bounds(
    asset: &game::assets::SkinnedAsset,
    at: impl Fn(usize) -> Vec3,
) -> Option<(Vec3, Vec3)> {
    let verts = game::head_point::head_vertices(asset);
    if verts.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for i in verts {
        let p = at(i);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    Some((lo, hi))
}

/// Is c on the drawn head: inside its bounds and within the head
/// sphere's 0.17 m of their middle (plus 1 cm)?
pub fn on_head(c: Vec3, (lo, hi): (Vec3, Vec3)) -> bool {
    c.cmpge(lo).all() && c.cmple(hi).all() && c.distance((lo + hi) * 0.5) < 0.18
}

/// A model's baked asset, or None with no soldier bake at all. A bake
/// that has soldiers but not this model fails: a partial bake must not
/// pass as checked.
fn model_asset(game: &str, model: &str) -> Option<game::assets::SkinnedAsset> {
    let side = game::assets::baked_root().join(format!("side_{game}"));
    if !side.join("soldiers").is_dir() {
        eprintln!("SKIP: no {game} soldier bake");
        return None;
    }
    let path = [side.join("soldiers"), side.join("locals/soldiers")]
        .iter()
        .map(|d| d.join(format!("{model}.glb")))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{game} {model}: not in the bake"));
    Some(game::assets::load_skinned_glb(&path).expect(model))
}

/// The drawn head's bounds in the rifle idle of stance at frame 4 (as
/// the STANCE_BODY rows were taken), in his frame.
fn idle_head(asset: &game::assets::SkinnedAsset, stance: &str) -> (Vec3, Vec3) {
    let sk = &asset.skeleton;
    let m = &asset.mesh;
    let clip = game::animator::find_clip(&asset.clips, &format!("human_rifle_{stance}_idle_emote"))
        .expect("idle");
    let palette = sk.palette(&asset.clips[clip].sample_frame(sk, 4).locals());
    let at = |i: usize| -> Vec3 {
        let (j, w) = (m.joints[i], m.weights[i]);
        (0..4)
            .filter(|&n| w[n] > 0.0)
            .map(|n| palette[usize::from(j[n])].transform_point3(Vec3::from(m.positions[i])) * w[n])
            .sum()
    };
    head_bounds(asset, at).expect("a drawn head")
}

/// Every model in STANCE_BODY, standing, crouched and prone (the rifle
/// idles at frame 4, as the rows were taken): the head sphere's centre is
/// on the drawn head. Before the droid head points the super battle
/// droid's stood 1.79 m up, over his 1.77 m top.
#[test]
fn every_models_head_sphere_is_on_its_drawn_head_in_each_stance() {
    let mut checked = 0;
    for (game, model, row) in game::roster::STANCE_BODY {
        let Some(asset) = model_asset(game, model) else {
            continue;
        };
        for (k, stance) in ["stand", "crouch", "prone"].into_iter().enumerate() {
            let bounds = idle_head(&asset, stance);
            let c = Vec3::from_array(row[k]);
            println!(
                "{game} {model} {stance}: head {c:.3}, drawn head {:.3} .. {:.3}",
                bounds.0, bounds.1
            );
            assert!(
                on_head(c, bounds),
                "{game} {model} {stance}: head {c:.3} off the drawn head {bounds:.3?}"
            );
            checked += 1;
        }
    }
    println!("checked {checked}");
    if checked > 0 {
        assert_eq!(checked, 3 * game::roster::STANCE_BODY.len());
    }
}

/// The droid head points are fitted to the drawn heads
/// (head_point::fitted_head_point), BF2's droid head radius resting on
/// the head's lowest vertex standing: the table is the higher of the two
/// games' fits, to the millimetre. Every other model keeps BF2's point.
/// BF2 authors a head offset for exactly these classes.
#[test]
fn the_droid_head_points_are_fitted_to_the_drawn_heads() {
    use game::head_point::{fitted_head_point, head_point, HEAD_AT, HEAD_POINT};
    assert_eq!(head_point("rep_inf_trooper"), HEAD_POINT);
    assert_eq!(HEAD_POINT, Vec3::new(0.035, 0.03, 0.0));
    let r = 0.17 * 1.788 / core::unit::TROOPER_HEAD_Y;
    let mut checked = 0;
    for (model, at) in HEAD_AT {
        let at = Vec3::from_array(*at);
        assert_eq!(head_point(model), at);
        let mut fits = Vec::new();
        for game in ["bf2", "bf1"] {
            let Some(asset) = model_asset(game, model) else {
                continue;
            };
            let fit = fitted_head_point(&asset, r).expect(model);
            println!("{game} {model}: fitted {fit:.4}, table {at:.3}");
            assert!(
                (fit - at).abs().yz().max_element() < 3e-3,
                "{game} {model}: fitted {fit:?}, the table's {at:?}"
            );
            fits.push(fit.x);
            checked += 1;
        }
        if let Some(top) = fits.into_iter().reduce(f32::max) {
            assert!((top - at.x).abs() < 1.5e-3, "{model}: up {top}, {at:?}");
        }
    }
    if checked > 0 {
        assert_eq!(checked, 2 * HEAD_AT.len());
    }
    let Some(dir) = [game::assets::baked_root().join("classes")]
        .into_iter()
        .find(|d| d.is_dir())
    else {
        eprintln!("SKIP: no class bake");
        return;
    };
    let db = game::roster::load_classdb(&dir, "bf2", &["cis"]).expect("bf2 cis");
    let off = |class: &str| db.prop(class, "CollisionHeadOffset").map(str::to_owned);
    assert_eq!(off("cis_inf_default").as_deref(), Some("0.0 -0.11 0.05"));
    assert_eq!(off("cis_inf_rifleman").as_deref(), Some("0.0 -0.2 0.0"));
}

/// The first zone a level shot from 20 m meets, flown at aim (his frame)
/// from his front, left or right (side 0, 1, 2).
pub fn level_shot(
    p: &core::unit::BoltPrims,
    aim: Vec3,
    side: usize,
) -> Option<core::unit::HitZone> {
    let dir = [Vec3::NEG_Z, Vec3::X, Vec3::NEG_X][side];
    let w = |v: Vec3| p.to_world(v);
    let d = (w(dir) - w(Vec3::ZERO)).normalize();
    p.hit(w(aim - dir * 20.0), d, 40.0).map(|h| h.1)
}

/// Follow the drawn head (the maintainer, 2026-12-16): a level shot at the
/// middle of the drawn head is a head shot standing, crouched and prone,
/// from his front and both sides, and a level shot 3 cm under the drawn
/// head, standing and crouched, is a torso or body shot (from a side it
/// may miss, under a battle droid's head there is no body): both droids
/// and the clone trooper, both games. The droids' head sphere
/// keeps BF2's radius and rests on the drawn head (game::head_point);
/// on BF2's own head offsets it reached 5-12 cm under it.
#[test]
fn a_level_shot_under_the_drawn_head_is_a_body_shot() {
    use core::unit::{BoltPrims, HitZone, Posture};
    let mut checked = 0;
    for game in ["bf2", "bf1"] {
        for model in ["cis_inf_bdroid", "cis_inf_sbdroid", "rep_inf_trooper"] {
            let Some(asset) = model_asset(game, model) else {
                continue;
            };
            let body = game::roster::stance_body(game, model).expect("a row");
            for (posture, stance) in [
                (Posture::Stand, "stand"),
                (Posture::Crouch, "crouch"),
                (Posture::Prone, "prone"),
            ] {
                let (lo, hi) = idle_head(&asset, stance);
                let mid = (lo + hi) * 0.5;
                let p = BoltPrims::new(Vec3::ZERO, 0.0, posture, 1.0, Some(&body));
                let r = 0.17 * body.scale().max(1.0);
                let over = p.prims()[0].0.centre().y - r - lo.y;
                println!("{game} {model} {stance}: the head sphere ends {over:.3} m over the drawn head's foot");
                for side in 0..3 {
                    let case = format!("{game} {model} {stance} side {side}");
                    assert_eq!(
                        level_shot(&p, mid, side),
                        Some(HitZone::Head),
                        "{case}: head"
                    );
                    if posture != Posture::Prone {
                        let chest = Vec3::new(mid.x, lo.y - 0.03, mid.z);
                        let zone = level_shot(&p, chest, side);
                        println!("{case}: 3 cm under the drawn head: {zone:?}");
                        // From the side under a battle droid's head is air
                        // (no drawn vertex within 3 cm of that ray): a miss.
                        let body = matches!(zone, Some(HitZone::Torso | HitZone::Body));
                        assert!(
                            body || (side > 0 && zone.is_none()),
                            "{case}: a shot 3 cm under the drawn head scores {zone:?}"
                        );
                    }
                    checked += 1;
                }
            }
        }
    }
    if checked > 0 {
        assert_eq!(checked, 2 * 3 * 3 * 3);
    }
}

/// Moving the droid head points moved only the head sphere: each droid's
/// body size, torso sphere, body cylinder or prone box and bot body aim
/// point are bit for bit those of the rows before the move (the plain
/// rig's head point, origin/main before 2026-12-16), in every posture at
/// any turn. The size is the plain head's (roster::PLAIN_HEAD_Y), not
/// the moved head's.
#[test]
fn moving_a_droid_head_moves_only_the_head_sphere() {
    use core::unit::{BoltPrims, Posture, StanceBody};
    let plain = |p: [[f32; 3]; 5]| {
        let v = |i: usize| Vec3::from_array(p[i]);
        StanceBody::new([v(0), v(1), v(2)], [v(3), v(4)])
    };
    let bf2 = plain([
        [0.010, 1.788, 0.088],
        [-0.061, 1.386, 0.177],
        [-0.117, 0.447, 0.702],
        [0.112, 1.252, -0.154],
        [0.092, 0.914, -0.161],
    ]);
    let bf1 = plain([
        [-0.038, 1.754, 0.121],
        [-0.139, 1.305, 0.217],
        [-0.117, 0.447, 0.702],
        [0.134, 1.262, -0.200],
        [0.132, 0.948, -0.200],
    ]);
    let bits = |v: Vec3| v.to_array().map(f32::to_bits);
    for (game, old) in [("bf2", bf2), ("bf1", bf1)] {
        for model in ["cis_inf_bdroid", "cis_inf_sbdroid"] {
            let new = game::roster::stance_body(game, model).expect("a row");
            assert_eq!(
                new.scale().to_bits(),
                old.scale().to_bits(),
                "{game} {model}"
            );
            assert_eq!(new.torso, old.torso);
            for posture in [Posture::Stand, Posture::Crouch, Posture::Prone] {
                for yaw in [0.0, 1.1, -2.6] {
                    let pos = Vec3::new(3.0, -1.5, 7.0);
                    let a = BoltPrims::new(pos, yaw, posture, 1.0, Some(&new));
                    let b = BoltPrims::new(pos, yaw, posture, 1.0, Some(&old));
                    let case = format!("{game} {model} {posture:?} yaw {yaw}");
                    let (pa, pb) = (a.prims(), b.prims());
                    // Debug prints each f32's shortest exact form.
                    assert_eq!(
                        format!("{:?}", &pa[1..]),
                        format!("{:?}", &pb[1..]),
                        "{case}: body prims"
                    );
                    assert_eq!(
                        bits(a.aim_points().0),
                        bits(b.aim_points().0),
                        "{case}: aim"
                    );
                    assert_ne!(a.head, b.head, "{case}: the head moved");
                }
            }
        }
    }
}
