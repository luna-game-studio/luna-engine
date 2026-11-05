//! Slider constraints: limits, motors, friction, waking bodies, reference frames, springs and
//! islands.

use super::*;
use crate::body::MotionProperties;
use crate::constraints::{
    MotorSettings, MotorState, SliderConstraint, SliderConstraintSettings, SpringMode,
    SpringSettings,
};
use crate::layers::tests::layers;
use crate::math::{Mat3A, PI, square, to_rvec3, to_vec3a};
use crate::shape::BoxShape;
use crate::step::tests::LoggingContactListener;
use crate::test_util::{assert_approx, assert_vec_approx};

const MASS: f32 = 8.0 * 1000.0; // 2 x 2 x 2 box at density 1000

fn unit_box(c: &mut Ctx, position: Vec3A, motion: MotionType, activation: Activation) -> BodyId {
    let layer = if motion == MotionType::Static {
        layers::NON_MOVING
    } else {
        layers::MOVING
    };
    c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        position,
        Quat::IDENTITY,
        motion,
        MotionQuality::Discrete,
        layer,
        activation,
    )
}

fn x_slider() -> SliderConstraintSettings {
    let mut s = SliderConstraintSettings {
        auto_detect_point: true,
        ..Default::default()
    };
    s.set_slider_axis(Vec3A::X);
    s
}

fn limit_test(velocity: f32, min: f32, max: f32, expected_offset: f32) {
    let initial = Vec3A::new(3.0, 0.0, 0.0);
    let mut c = Ctx::default();
    let b1 = unit_box(
        &mut c,
        Vec3A::ZERO,
        MotionType::Static,
        Activation::Activate,
    );
    let b2 = unit_box(&mut c, initial, MotionType::Dynamic, Activation::Activate);
    c.body_mut(b2)
        .set_linear_velocity(Vec3A::new(velocity, 0.0, 0.0));
    // The bodies pass through each other.
    no_collision_between(&mut c, &[b1, b2]);
    let s = SliderConstraintSettings {
        limits_min: min,
        limits_max: max,
        ..x_slider()
    };
    add(&mut c, &s, b1, b2);
    c.simulate(1.0);
    assert_vec_approx(c.velocity(b2), Vec3A::ZERO, 1.0e-4);
    assert_vec_approx(
        c.position(b2),
        initial + expected_offset * s.slider_axis1,
        1.0e-4,
    );
}

#[test]
fn a_slider_stops_at_its_min_limit() {
    limit_test(-10.0, -7.0, 0.0, -7.0);
}

#[test]
fn a_slider_stops_at_its_max_limit() {
    limit_test(10.0, 0.0, 7.0, 7.0);
}

#[test]
fn a_velocity_motor_drives_a_body_against_a_static_body() {
    let initial = Vec3A::new(3.0, 0.0, 0.0);
    let acceleration = 2.0;
    let mut c = Ctx::default();
    let b1 = unit_box(
        &mut c,
        Vec3A::ZERO,
        MotionType::Static,
        Activation::Activate,
    );
    let b2 = unit_box(&mut c, initial, MotionType::Dynamic, Activation::Activate);
    let s = SliderConstraintSettings {
        motor_settings: MotorSettings::new(0.0, 0.0, MASS * acceleration, 0.0),
        ..x_slider()
    };
    let id = add(&mut c, &s, b1, b2);
    let slider = get::<SliderConstraint>(&mut c, id);
    slider.set_motor_state(MotorState::Velocity);
    slider.set_target_velocity(1.5 * acceleration);

    c.simulate(1.0);
    assert_vec_approx(c.velocity(b2), acceleration * s.slider_axis1, 1.0e-4);
    // The target velocity is reached after 1.5 s.
    c.simulate(1.0);
    let expected_vel = 1.5 * acceleration * s.slider_axis1;
    assert_vec_approx(c.velocity(b2), expected_vel, 1.0e-4);
    let expected_pos = c.predict_position(initial, Vec3A::ZERO, acceleration * s.slider_axis1, 1.5)
        + 0.5 * expected_vel;
    assert_vec_approx(c.position(b2), expected_pos, 1.0e-4);
}

#[test]
fn a_velocity_motor_drives_two_dynamic_bodies_apart() {
    let initial = Vec3A::new(3.0, 0.0, 0.0);
    let acceleration = 2.0;
    let mut c = Ctx::default();
    c.zero_gravity();
    let b1 = unit_box(
        &mut c,
        Vec3A::ZERO,
        MotionType::Dynamic,
        Activation::Activate,
    );
    let b2 = unit_box(&mut c, initial, MotionType::Dynamic, Activation::Activate);
    let s = SliderConstraintSettings {
        motor_settings: MotorSettings::new(0.0, 0.0, MASS * acceleration, 0.0),
        ..x_slider()
    };
    let id = add(&mut c, &s, b1, b2);
    let slider = get::<SliderConstraint>(&mut c, id);
    slider.set_motor_state(MotorState::Velocity);
    slider.set_target_velocity(3.0 * acceleration);

    // Both boxes get the same force in opposite directions: twice the relative velocity.
    c.simulate(1.0);
    let expected_vel = acceleration * s.slider_axis1;
    assert_vec_approx(c.velocity(b1), -expected_vel, 1.0e-4);
    assert_vec_approx(c.velocity(b2), expected_vel, 1.0e-4);
    c.simulate(1.0);
    let expected_vel = 1.5 * acceleration * s.slider_axis1;
    assert_vec_approx(c.velocity(b1), -expected_vel, 1.0e-4);
    assert_vec_approx(c.velocity(b2), expected_vel, 1.0e-4);
    let expected_pos1 = c.predict_position(
        Vec3A::ZERO,
        Vec3A::ZERO,
        -acceleration * s.slider_axis1,
        1.5,
    ) - 0.5 * expected_vel;
    let expected_pos2 =
        c.predict_position(initial, Vec3A::ZERO, acceleration * s.slider_axis1, 1.5)
            + 0.5 * expected_vel;
    assert_vec_approx(c.position(b1), expected_pos1, 1.0e-4);
    assert_vec_approx(c.position(b2), expected_pos2, 1.0e-4);
}

#[test]
fn a_position_motor_drives_a_body_to_the_target() {
    let initial = Vec3A::new(3.0, 0.0, 0.0);
    let target = Vec3A::new(10.0, 0.0, 0.0);
    let mut c = Ctx::default();
    let b1 = unit_box(
        &mut c,
        Vec3A::ZERO,
        MotionType::Static,
        Activation::Activate,
    );
    let b2 = unit_box(&mut c, initial, MotionType::Dynamic, Activation::Activate);
    let s = x_slider();
    let id = add(&mut c, &s, b1, b2);
    let slider = get::<SliderConstraint>(&mut c, id);
    slider.set_motor_state(MotorState::Position);
    slider.set_target_position((target - initial).dot(s.slider_axis1));
    c.simulate(2.0);
    assert_vec_approx(c.velocity(b2), Vec3A::ZERO, 1.0e-4);
    assert_vec_approx(c.position(b2), target, 1.0e-4);
}

#[test]
fn slider_friction_decelerates_a_body_evenly() {
    let initial = Vec3A::new(3.0, 0.0, 0.0);
    let initial_velocity = Vec3A::new(10.0, 0.0, 0.0);
    let deceleration = 2.0;
    let time = 2.0;
    let mut c = Ctx::default();
    let b1 = unit_box(
        &mut c,
        Vec3A::ZERO,
        MotionType::Static,
        Activation::Activate,
    );
    let b2 = unit_box(&mut c, initial, MotionType::Dynamic, Activation::Activate);
    c.body_mut(b2).set_linear_velocity(initial_velocity);
    let s = SliderConstraintSettings {
        max_friction_force: MASS * deceleration,
        ..x_slider()
    };
    add(&mut c, &s, b1, b2);
    c.simulate(time);
    assert_vec_approx(
        c.velocity(b2),
        initial_velocity - deceleration * time * s.slider_axis1,
        1.0e-4,
    );
    let expected = c.predict_position(
        initial,
        initial_velocity,
        -deceleration * s.slider_axis1,
        time,
    );
    assert_vec_approx(c.position(b2), expected, 1.0e-4);
}

/// Two boxes 10 m apart with a slider between them, both asleep. After a step nothing wakes;
/// then `wake` is woken and after another step `(body1 active, body2 active)` must hold.
fn wake_test(m1: MotionType, m2: MotionType, wake_first: bool, expected: (bool, bool)) {
    let mut c = Ctx::default();
    let b1 = unit_box(&mut c, Vec3A::ZERO, m1, Activation::DontActivate);
    let b2 = unit_box(
        &mut c,
        Vec3A::new(10.0, 0.0, 0.0),
        m2,
        Activation::DontActivate,
    );
    add(&mut c, &x_slider(), b1, b2);
    let active = |c: &Ctx| (c.w.is_active(b1), c.w.is_active(b2));
    assert_eq!(active(&c), (false, false));
    c.simulate_single_step();
    assert_eq!(active(&c), (false, false));
    let wake = if wake_first { b1 } else { b2 };
    c.w.activate_body(wake);
    assert_eq!(active(&c), (wake_first, !wake_first));
    c.simulate_single_step();
    assert_eq!(active(&c), expected);
}

#[test]
fn a_slider_between_static_and_kinematic_wakes_nothing() {
    wake_test(
        MotionType::Static,
        MotionType::Kinematic,
        false,
        (false, true),
    );
}

#[test]
fn a_slider_between_static_and_dynamic_cannot_wake_the_static_body() {
    wake_test(
        MotionType::Static,
        MotionType::Dynamic,
        false,
        (false, true),
    );
}

#[test]
fn a_kinematic_body_wakes_the_dynamic_body_it_is_constrained_to() {
    wake_test(
        MotionType::Kinematic,
        MotionType::Dynamic,
        true,
        (true, true),
    );
}

#[test]
fn a_kinematic_body_does_not_wake_another_kinematic_body() {
    wake_test(
        MotionType::Kinematic,
        MotionType::Kinematic,
        true,
        (true, false),
    );
}

#[test]
fn a_dynamic_body_wakes_the_dynamic_body_it_is_constrained_to() {
    wake_test(MotionType::Dynamic, MotionType::Dynamic, true, (true, true));
}

#[test]
fn a_slider_aligns_the_reference_frames_of_both_bodies() {
    let mut c = Ctx::default();
    let create = |c: &mut Ctx, p: Vec3A, q: Quat| {
        c.create_shape_body(
            Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
            p,
            q,
            MotionType::Dynamic,
            MotionQuality::Discrete,
            layers::MOVING,
            Activation::Activate,
        )
    };
    let b1 = create(
        &mut c,
        Vec3A::new(1.0, 2.0, 3.0),
        Quat::from_axis_angle(glam::Vec3::ONE.normalize(), 0.1 * PI),
    );
    let b2 = create(
        &mut c,
        Vec3A::new(-3.0, -2.0, -1.0),
        Quat::from_axis_angle(glam::Vec3::new(1.0, 0.0, 1.0).normalize(), 0.2 * PI),
    );
    no_collision_between(&mut c, &[b1, b2]);
    let frame = |c: &Ctx, b| {
        (
            Mat3A::from_quat(c.body(b).rotation()),
            c.body(b).center_of_mass_position(),
        )
    };
    let ((r1, p1), (r2, p2)) = (frame(&c, b1), frame(&c, b2));
    // The slider connects the centers of mass, rotated XY -> YZ.
    let s = SliderConstraintSettings {
        point1: p1,
        slider_axis1: r1.x_axis,
        normal_axis1: r1.y_axis,
        point2: p2,
        slider_axis2: r2.y_axis,
        normal_axis2: r2.z_axis,
        ..Default::default()
    };
    let id = add(&mut c, &s, b1, b2);
    let slider = get::<SliderConstraint>(&mut c, id);
    slider.set_motor_state(MotorState::Position);
    slider.set_target_position(0.0);
    c.simulate(1.0);
    let ((r1, p1), (r2, p2)) = (frame(&c, b1), frame(&c, b2));
    assert_vec_approx(r1.x_axis, r2.y_axis, 1.0e-4);
    assert_vec_approx(r1.y_axis, r2.z_axis, 1.0e-4);
    assert_vec_approx(r1.z_axis, r2.x_axis, 1.0e-4);
    assert_vec_approx(to_vec3a(p1), to_vec3a(p2), 1.0e-2);
}

#[test]
fn a_slider_with_a_limit_spring_follows_the_implicit_euler_spring() {
    let initial = Vec3A::new(10.0, 0.0, 0.0);
    let (frequency, damping) = (2.0f32, 0.1f32);
    for mode in 0..2 {
        let mut c = Ctx::default();
        let body = sphere(&mut c, initial, 0.5);
        let m = 1.0 / c.body(body).motion_properties().unwrap().inverse_mass();
        let omega = 2.0 * PI * frequency;
        let (k, cd) = (m * square(omega), 2.0 * m * damping * omega);
        let spring = if mode == 0 {
            SpringSettings::new(SpringMode::StiffnessAndDamping, k, cd)
        } else {
            SpringSettings::new(SpringMode::FrequencyAndDamping, frequency, damping)
        };
        let s = SliderConstraintSettings {
            point2: to_rvec3(initial),
            limits_spring_settings: spring,
            limits_min: 0.0,
            limits_max: 0.0,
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
            assert_approx(p.y, 0.0, 1.0e-6);
            assert_approx(p.z, 0.0, 1.0e-6);
        }
    }
}

#[test]
fn constrained_dynamic_bodies_share_an_island_and_others_do_not() {
    use MotionType::*;
    let motions = [Static, Kinematic, Dynamic];
    for m1 in motions {
        for m2 in motions {
            for m3 in motions {
                let mut c = Ctx::default();
                let b1 = unit_box(&mut c, Vec3A::ZERO, m1, Activation::Activate);
                let b2 = unit_box(&mut c, Vec3A::new(5.0, 0.0, 0.0), m2, Activation::Activate);
                let b3 = unit_box(&mut c, Vec3A::new(10.0, 0.0, 0.0), m3, Activation::Activate);
                for b in [b1, b2, b3] {
                    // All on the moving layer, like the reference test.
                    if c.body(b).is_static() {
                        c.w.set_object_layer(b, layers::MOVING);
                    }
                }
                let s = SliderConstraintSettings {
                    auto_detect_point: true,
                    ..Default::default()
                };
                add(&mut c, &s, b1, b2);
                add(&mut c, &s, b2, b3);
                let listener = LoggingContactListener::new();
                c.w.set_contact_listener(Some(listener.clone()));
                c.simulate_single_step();
                assert_eq!(listener.count(), 0);

                let island = |b: BodyId| {
                    c.body(b)
                        .motion_properties()
                        .filter(|_| !c.body(b).is_static())
                        .map_or(MotionProperties::INACTIVE, |mp| mp.island_index())
                };
                let (i1, i2, i3) = (island(b1), island(b2), island(b3));
                let check =
                    |m: MotionType, i: u32, i_other: u32, i_far: u32, m_other: MotionType| {
                        if m == Dynamic && m_other == Dynamic {
                            assert_ne!(i, MotionProperties::INACTIVE);
                            assert_eq!(i, i_other);
                        } else if m == Dynamic || m == Kinematic {
                            assert_ne!(i, MotionProperties::INACTIVE);
                            assert_ne!(i, i_other);
                            assert_ne!(i, i_far);
                        } else {
                            assert_eq!(i, MotionProperties::INACTIVE);
                        }
                    };
                check(m1, i1, i2, i3, m2);
                check(m3, i3, i2, i1, m2);
            }
        }
    }
}
