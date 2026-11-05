//! Distance and hinge springs, and the settings shared by all constraints.

use std::sync::Arc;

use super::*;
use crate::constraints::util::axis_angle;
use crate::constraints::{
    DistanceConstraintSettings, HingeConstraintSettings, PointConstraint, PointConstraintSettings,
    SpringMode, SpringSettings,
};
use crate::math::{Mat3A, PI, square, to_rvec3};
use crate::test_util::assert_approx;

/// Stiffness and damping of a spring with the given frequency and damping ratio for `mass`.
fn spring_constants(mass: f32, frequency: f32, damping: f32) -> (f32, f32) {
    let omega = 2.0 * PI * frequency;
    (mass * square(omega), 2.0 * mass * damping * omega)
}

/// The same spring given as stiffness and damping (mode 0) or frequency and damping (mode 1).
fn spring_settings(mode: u32, k: f32, c: f32, frequency: f32, damping: f32) -> SpringSettings {
    if mode == 0 {
        SpringSettings::new(SpringMode::StiffnessAndDamping, k, c)
    } else {
        SpringSettings::new(SpringMode::FrequencyAndDamping, frequency, damping)
    }
}

#[test]
fn a_distance_constraint_with_a_spring_follows_the_implicit_euler_spring() {
    let initial = Vec3A::new(10.0, 0.0, 0.0);
    let (frequency, damping) = (2.0, 0.1);
    for mode in 0..2 {
        let mut c = Ctx::default();
        c.zero_gravity();
        let body = sphere(&mut c, initial, 0.5);
        let m = 1.0 / c.body(body).motion_properties().unwrap().inverse_mass();
        let (k, cd) = spring_constants(m, frequency, damping);
        let s = DistanceConstraintSettings {
            point2: to_rvec3(initial),
            limits_spring_settings: spring_settings(mode, k, cd, frequency, damping),
            min_distance: 0.0,
            max_distance: 0.0,
            ..Default::default()
        };
        add(&mut c, &s, BodyId::INVALID, body);

        let (mut x, mut v) = (initial.x, 0.0f32);
        let dt = c.dt;
        for _ in 0..120 {
            v = (v - dt * k / m * x) / (1.0 + dt * cd / m + square(dt) * k / m);
            x += v * dt;
            c.simulate_single_step();
            let p = c.position(body);
            assert_approx(p.x, x, 5.0e-6);
            assert_eq!(p.y, 0.0);
            assert_eq!(p.z, 0.0);
        }
    }
}

#[test]
fn a_hinge_with_a_limit_spring_follows_the_implicit_euler_spring() {
    let initial_angle = 100.0f32.to_radians();
    let (frequency, damping) = (2.0, 0.1);
    for mode in 0..2 {
        let mut c = Ctx::default();
        let body = sphere(&mut c, Vec3A::ZERO, 0.5);
        c.body_mut(body).set_allow_sleeping(false);
        let inv_inertia = c
            .body(body)
            .motion_properties()
            .unwrap()
            .inverse_inertia_for_rotation(&Mat3A::IDENTITY);
        let inertia = inv_inertia.inverse().y_axis.length();
        let (k, cd) = spring_constants(inertia, frequency, damping);
        let s = HingeConstraintSettings {
            limits_spring_settings: spring_settings(mode, k, cd, frequency, damping),
            limits_min: 0.0,
            limits_max: 0.0,
            ..Default::default()
        };
        add(&mut c, &s, BodyId::INVALID, body);
        c.w.set_rotation(
            body,
            Quat::from_rotation_y(initial_angle),
            Activation::Activate,
        );

        let (mut angle, mut w) = (initial_angle, 0.0f32);
        let dt = c.dt;
        for _ in 0..120 {
            w = (w - dt * k / inertia * angle)
                / (1.0 + dt * cd / inertia + square(dt) * k / inertia);
            angle += w * dt;
            c.simulate_single_step();
            let (axis, mut actual) = axis_angle(c.body(body).rotation());
            if axis.y < 0.0 {
                actual = -actual;
            }
            assert_approx(actual, angle, 0.1f32.to_radians());
            assert_approx(axis.x, 0.0, 1.0e-5);
            assert_approx(axis.z, 0.0, 1.0e-5);
        }
    }
}

#[test]
fn constraint_user_data_round_trips_through_the_settings() {
    let mut c = Ctx::default();
    let body = c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        crate::layers::tests::layers::MOVING,
        Vec3A::ONE,
    );
    let mut s = PointConstraintSettings::default();
    s.common.user_data = 0x1234567887654321;
    let id = add(&mut c, &s, body, BodyId::INVALID);
    let constraint = c.w.constraint_mut(id).unwrap();
    assert_eq!(constraint.user_data(), 0x1234567887654321);
    constraint.set_user_data(0x5678123443218765);
    assert_eq!(constraint.user_data(), 0x5678123443218765);
    assert_eq!(
        get::<PointConstraint>(&mut c, id)
            .settings()
            .common
            .user_data,
        0x5678123443218765
    );
}

#[test]
fn constraints_cannot_be_created_on_soft_bodies() {
    use crate::soft_body::{SoftBodyCreationSettings, SoftBodySharedSettings};
    let mut c = Ctx::default();
    let soft =
        c.w.create_soft_body(&SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(2, 0.5)),
            crate::math::RVec3::ZERO,
            Quat::IDENTITY,
            crate::layers::tests::layers::MOVING,
        ))
        .unwrap();
    let rigid = sphere(&mut c, Vec3A::new(2.0, 0.0, 0.0), 0.5);
    let s = PointConstraintSettings::default();
    assert!(c.w.create_constraint(&s, soft, rigid).is_none());
    assert!(c.w.create_constraint(&s, rigid, soft).is_none());
    assert!(c.w.create_constraint(&s, rigid, BodyId::INVALID).is_some());
}

#[test]
fn an_awake_body_wakes_the_sleeping_body_it_is_jointed_to_and_a_disabled_joint_does_not() {
    for enabled in [true, false] {
        let mut c = Ctx::default();
        let awake = sphere(&mut c, Vec3A::new(0.0, 10.0, 0.0), 0.5);
        let asleep = sphere(&mut c, Vec3A::new(2.0, 10.0, 0.0), 0.5);
        c.w.deactivate_body(asleep);
        let mut s = PointConstraintSettings {
            point1: crate::math::RVec3::new(1.0, 10.0, 0.0),
            point2: crate::math::RVec3::new(1.0, 10.0, 0.0),
            ..Default::default()
        };
        s.common.enabled = enabled;
        add(&mut c, &s, awake, asleep);
        c.simulate_single_step();
        assert_eq!(c.w.is_active(asleep), enabled);
        // Jointed, both bodies fall together; otherwise the sleeping one stays put.
        assert_eq!(c.position(asleep).y < 10.0, enabled);
    }
}
