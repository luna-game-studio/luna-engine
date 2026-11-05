//! Six DOF constraints: springs on any translation axes, damping-only velocity motors and fixed
//! axes on a body with locked rotation.

use super::*;
use crate::body::{AllowedDofs, BodyCreationSettings};
use crate::constraints::{
    SixDofAxis, SixDofConstraint, SixDofConstraintSettings, SpringMode, SpringSettings,
};
use crate::layers::tests::layers;
use crate::math::{PI, square, to_rvec3};
use crate::shape::BoxShape;
use crate::step::tests::assert_quat_approx;
use crate::test_util::assert_vec_approx;

#[test]
fn six_dof_limit_springs_follow_the_implicit_euler_spring_on_every_axis_combination() {
    let (frequency, damping) = (2.0f32, 0.1f32);
    for spring_axis in 0b001u32..=0b111 {
        for mode in 0..2 {
            let initial = Vec3A::new(
                10.0 * (spring_axis & 1) as f32,
                8.0 * (spring_axis & 2) as f32,
                6.0 * (spring_axis & 4) as f32,
            );
            let mut c = Ctx::default();
            c.zero_gravity();
            let body = sphere(&mut c, initial, 0.5);
            let m = 1.0 / c.body(body).motion_properties().unwrap().inverse_mass();
            let omega = 2.0 * PI * frequency;
            let (k, cd) = (m * square(omega), 2.0 * m * damping * omega);
            let mut s = SixDofConstraintSettings {
                position2: to_rvec3(initial),
                ..Default::default()
            };
            for axis in 0..3 {
                if (1 << axis) & spring_axis != 0 {
                    s.limits_spring_settings[axis] = if mode == 0 {
                        SpringSettings::new(SpringMode::StiffnessAndDamping, k, cd)
                    } else {
                        SpringSettings::new(SpringMode::FrequencyAndDamping, frequency, damping)
                    };
                    s.limit_min[axis] = 0.0;
                    s.limit_max[axis] = 0.0;
                }
            }
            add(&mut c, &s, BodyId::INVALID, body);

            let mut x = initial;
            let mut v = Vec3A::ZERO;
            let dt = c.dt;
            for _ in 0..120 {
                for axis in 0..3 {
                    if (1 << axis) & spring_axis != 0 {
                        v[axis] = (v[axis] - dt * k / m * x[axis])
                            / (1.0 + dt * cd / m + square(dt) * k / m);
                    }
                }
                x += v * dt;
                c.simulate_single_step();
                assert_vec_approx(c.position(body), x, 1.0e-5);
            }
        }
    }
}

#[test]
fn a_damping_only_velocity_motor_accelerates_independently_of_mass() {
    let (damping, target_velocity) = (4.0f32, 5.0f32);
    for axis in 0..6 {
        let is_rotation = axis >= 3;
        for radius in [0.5, 1.0] {
            let mut c = Ctx::default();
            c.zero_gravity();
            let body = sphere(&mut c, Vec3A::ZERO, radius);
            let mut s = SixDofConstraintSettings::default();
            s.motor_settings[axis].spring_settings =
                SpringSettings::new(SpringMode::MassNormalizedStiffnessAndDamping, 0.0, damping);
            let id = add(&mut c, &s, BodyId::INVALID, body);
            let mut target = Vec3A::ZERO;
            target[axis % 3] = target_velocity;
            let six_dof = get::<SixDofConstraint>(&mut c, id);
            six_dof.set_motor_state(
                SixDofAxis::ALL[axis],
                crate::constraints::MotorState::PositionAndVelocity,
            );
            if is_rotation {
                six_dof.set_target_angular_velocity_cs(target);
            } else {
                six_dof.set_target_velocity_cs(target);
            }

            let mut v = 0.0f32;
            let dt = c.dt;
            for _ in 0..120 {
                v = (v + dt * damping * target_velocity) / (1.0 + dt * damping);
                c.simulate_single_step();
                let mut expected = Vec3A::ZERO;
                expected[axis % 3] = v;
                let actual = if is_rotation {
                    c.body(body).angular_velocity()
                } else {
                    c.body(body).linear_velocity()
                };
                assert_vec_approx(actual, expected, 1.0e-5);
            }
        }
    }
}

#[test]
fn a_six_dof_with_all_axes_fixed_holds_a_body_with_locked_rotation_axes() {
    let mut c = Ctx::default();
    let shape: crate::shape::ShapeRef = Arc::new(BoxShape::new(Vec3A::ONE, 0.05));
    let s1 = BodyCreationSettings::new(
        shape.clone(),
        crate::math::RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    let body1 = c.create_body(&s1, Activation::Activate);
    let position2 = Vec3A::new(3.0, 0.0, 0.0);
    let mut s2 = BodyCreationSettings::new(
        shape,
        to_rvec3(position2),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    // Cannot rotate around X and Y.
    s2.allowed_dofs = AllowedDofs(
        AllowedDofs::ROTATION_Z.0
            | AllowedDofs::TRANSLATION_X.0
            | AllowedDofs::TRANSLATION_Y.0
            | AllowedDofs::TRANSLATION_Z.0,
    );
    let body2 = c.create_body(&s2, Activation::Activate);

    let mut six_dof = SixDofConstraintSettings::default();
    for axis in SixDofAxis::ALL {
        six_dof.make_fixed_axis(axis);
    }
    add(&mut c, &six_dof, body1, body2);
    c.simulate(1.0);
    assert_vec_approx(c.position(body2), position2, 5.0e-3);
    assert_quat_approx(c.body(body2).rotation(), Quat::IDENTITY, 5.0e-3);
}

#[test]
fn six_dof_axis_helpers_and_settings_round_trip() {
    let mut s = SixDofConstraintSettings::default();
    assert!(s.is_free_axis(SixDofAxis::RotationY));
    s.make_fixed_axis(SixDofAxis::RotationY);
    assert!(s.is_fixed_axis(SixDofAxis::RotationY));
    s.set_limited_axis(SixDofAxis::TranslationZ, -1.0, 2.0);
    assert!(
        !s.is_fixed_axis(SixDofAxis::TranslationZ) && !s.is_free_axis(SixDofAxis::TranslationZ)
    );
    s.max_friction[SixDofAxis::TranslationX as usize] = 3.0;

    let mut c = Ctx::default();
    let body = sphere(&mut c, Vec3A::ZERO, 0.5);
    let id = add(&mut c, &s, BodyId::INVALID, body);
    let six_dof = get::<SixDofConstraint>(&mut c, id);
    // A fixed axis is stored as a zero range.
    assert!(six_dof.is_fixed_axis(SixDofAxis::RotationY));
    assert_eq!(six_dof.limits_min(SixDofAxis::RotationY), 0.0);
    assert!(six_dof.is_free_axis(SixDofAxis::TranslationX));
    assert_eq!(six_dof.limits_min(SixDofAxis::TranslationZ), -1.0);
    assert_eq!(six_dof.limits_max(SixDofAxis::TranslationZ), 2.0);
    let back = six_dof.settings();
    assert_eq!(back.limit_min, six_dof.settings().limit_min);
    assert_eq!(back.limit_max[SixDofAxis::TranslationZ as usize], 2.0);
    assert_eq!(back.max_friction[SixDofAxis::TranslationX as usize], 3.0);
}
