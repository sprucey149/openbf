use super::*;

#[test]
fn aligned_attack_keeps_the_actor_yaw_and_camera_while_aiming_the_weapon_right() {
    let (mut sim, hero, _) = scene();
    sim.weapon_classes[0] = saber(program(vec![
        field(K::Animation, vec![text("swing")], vec![]),
        field(K::AlignedToThrust, vec![V::Number(1.0)], vec![]),
        field(
            K::AnimatedMove,
            vec![],
            vec![field(K::VelocityZ, vec![V::Number(4.0)], vec![])],
        ),
    ]));
    sim.unit_mut(hero).unwrap().weapon.melee = None;
    sim.unit_mut(hero).unwrap().soldier.pitch = 0.0;
    let before = sim.unit(hero).unwrap().soldier.yaw;
    sim.saber_inputs(&mut [PadState {
        lx: i16::MAX,
        buttons: buttons::FIRE,
        ..Default::default()
    }]);
    let u = sim.unit(hero).unwrap();
    let state = u.weapon.melee.as_ref().unwrap();
    assert!(state.aligned_to_thrust);
    assert_eq!(
        u.soldier.yaw.to_bits(),
        before.to_bits(),
        "native owner frame never rotates toward the right input"
    );
    assert_eq!(u.soldier.pitch, 0.0);
    assert_eq!(
        state.retained_thrust,
        [0.0, 1.0],
        "physical D is raw native +right"
    );
    assert_eq!(
        state.weapon_forward(u.aim_frame().0),
        Vec3::new(
            f32::from_bits(0x3f35_0481),
            0.0,
            -f32::from_bits(0x3f35_0481)
        )
    );
    let frame = state.blade_frame(u.soldier.pos, u.soldier.yaw, u.soldier.pitch);
    assert_eq!(
        frame.z_axis.truncate(),
        state.weapon_forward(u.aim_frame().0)
    );
    let mut blocker = state.clone();
    blocker.deflect = Some(combo::Deflect {
        min_angle: -110.0,
        max_angle: 110.0,
        energy_cost: 0.0,
    });
    assert_eq!(
        blocker.weapon_forward(u.aim_frame().0),
        Vec3::NEG_Z,
        "33c9e0 skips Deflect states"
    );
}
