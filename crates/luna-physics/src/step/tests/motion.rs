//! Rigid body motion without contacts: gravity, forces, impulses, damping, limits, kinematic
//! bodies, allowed degrees of freedom and step listeners.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::body::{AllowedDofs, OverrideMassProperties};
use crate::math::{Mat3A, PI, to_vec3a};
use crate::shape::{BoxShapeSettings, MassProperties, OffsetCenterOfMassShape, ShapeSettings};
use crate::step::{PhysicsStepListener, StepListenerContext};
use crate::test_util::{TestRandom, assert_approx, assert_vec_approx};

const CONFIGS: [(f32, u32); 3] = [(1.0 / 60.0, 1), (2.0 / 60.0, 2), (4.0 / 60.0, 4)];

fn unit_box(c: &mut Ctx, motion: MotionType) -> BodyId {
    c.create_box(
        Vec3A::new(0.0, 10.0, 0.0),
        Quat::IDENTITY,
        motion,
        layers::MOVING,
        Vec3A::ONE,
    )
}

#[test]
fn free_fall_follows_symplectic_euler_for_any_number_of_collision_steps() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let initial = Vec3A::new(0.0, 10.0, 0.0);
        let body = unit_box(&mut c, MotionType::Dynamic);
        c.simulate(2.0);
        assert_vec_approx(c.velocity(body), 2.0 * GRAVITY, 1.0e-4);
        let expected = c.predict_position(initial, Vec3A::ZERO, GRAVITY, 2.0);
        assert_vec_approx(c.position(body), expected, 1.0e-6);
    }
}

#[test]
fn a_force_applied_every_update_accelerates_by_force_over_mass() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let acceleration = Vec3A::new(2.0, 0.0, 0.0);
        let body = unit_box(&mut c, MotionType::Dynamic);
        let mass = 8.0 * 1000.0;
        assert_approx(
            c.body(body).motion_properties().unwrap().inverse_mass(),
            1.0 / mass,
            1.0e-6,
        );
        c.simulate_with(2.0, |w| {
            w.body_mut(body).unwrap().add_force(mass * acceleration)
        });
        assert_vec_approx(c.velocity(body), 2.0 * (GRAVITY + acceleration), 1.0e-4);
        let expected = c.predict_position(
            Vec3A::new(0.0, 10.0, 0.0),
            Vec3A::ZERO,
            GRAVITY + acceleration,
            2.0,
        );
        assert_vec_approx(c.position(body), expected, 1.0e-6);
    }
}

#[test]
fn a_torque_applied_every_update_spins_up_by_torque_over_inertia() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let alpha = Vec3A::new(0.0, 2.0, 0.0);
        let body = unit_box(&mut c, MotionType::Dynamic);
        let mass = 8.0 * 1000.0;
        let inertia = mass * 8.0 / 12.0;
        let local = c
            .body(body)
            .motion_properties()
            .unwrap()
            .local_space_inverse_inertia();
        assert!(local.abs_diff_eq(
            Mat3A::from_diagonal(glam::Vec3::splat(1.0 / inertia)),
            1.0e-6
        ));
        c.simulate_with(2.0, |w| {
            w.body_mut(body).unwrap().add_torque(inertia * alpha)
        });
        assert_vec_approx(c.body(body).angular_velocity(), 2.0 * alpha, 1.0e-4);
        let expected = c.predict_orientation(Quat::IDENTITY, Vec3A::ZERO, alpha, 2.0);
        assert_quat_approx(c.body(body).rotation(), expected, 1.0e-4);
    }
}

#[test]
fn mass_and_inertia_follow_the_override_mode() {
    let mut c = Ctx::default();
    let density = 1234.0;
    let extent = Vec3A::new(2.0, 4.0, 6.0);
    let mass = extent.x * extent.y * extent.z * density;
    let sq = Vec3A::new(
        extent.y * extent.y + extent.z * extent.z,
        extent.x * extent.x + extent.z * extent.z,
        extent.x * extent.x + extent.y * extent.y,
    );
    let inv_diag = |m: f32| Mat3A::from_diagonal((m / 12.0 * sq).recip().into());
    let mut box_settings = BoxShapeSettings::new(0.5 * extent);
    box_settings.density = density;
    let mut s = BodyCreationSettings::new(
        box_settings.create().unwrap(),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );

    let b1 = c.w.create_body(&s).unwrap();
    let mp = c.body(b1).motion_properties().unwrap();
    assert_approx(mp.inverse_mass(), 1.0 / mass, 1.0e-6);
    assert!(
        mp.local_space_inverse_inertia()
            .abs_diff_eq(inv_diag(mass), 1.0e-6)
    );

    c.body_mut(b1)
        .motion_properties_mut()
        .unwrap()
        .scale_to_mass(2.0);
    let mp = c.body(b1).motion_properties().unwrap();
    assert_approx(mp.inverse_mass(), 0.5, 1.0e-6);
    assert!(
        mp.local_space_inverse_inertia()
            .abs_diff_eq(inv_diag(2.0), 1.0e-6)
    );

    s.override_mass_properties = OverrideMassProperties::CalculateInertia;
    s.mass_properties_override.mass = 13.0;
    let b2 = c.w.create_body(&s).unwrap();
    let mp = c.body(b2).motion_properties().unwrap();
    assert_approx(mp.inverse_mass(), 1.0 / 13.0, 1.0e-6);
    assert!(
        mp.local_space_inverse_inertia()
            .abs_diff_eq(inv_diag(13.0), 1.0e-6)
    );

    let rotation = Mat3A::from_quat(Quat::from_axis_angle(glam::Vec3::ONE.normalize(), 0.1 * PI));
    let diagonal = Mat3A::from_diagonal(glam::Vec3::new(3.0, 2.0, 1.0));
    s.override_mass_properties = OverrideMassProperties::MassAndInertiaProvided;
    s.mass_properties_override.inertia = rotation * diagonal * rotation.transpose();
    let b3 = c.w.create_body(&s).unwrap();
    let mp = c.body(b3).motion_properties().unwrap();
    assert_approx(mp.inverse_mass(), 1.0 / 13.0, 1.0e-6);
    let expected = rotation * diagonal.inverse() * rotation.transpose();
    assert!(
        mp.local_space_inverse_inertia()
            .abs_diff_eq(expected, 1.0e-6)
    );
}

#[test]
fn locked_degrees_of_freedom_ignore_force_and_torque_on_those_axes() {
    for dofs in 1..=0b11_1111u8 {
        let mut c = Ctx::default();
        c.zero_gravity();
        let initial_position = Vec3A::new(1.0, 2.0, 3.0);
        let initial_rotation =
            Quat::from_axis_angle(glam::Vec3::ONE.normalize(), 20.0f32.to_radians());
        let shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(0.3, 0.5, 0.7), 0.05));
        let mut s = BodyCreationSettings::new(
            shape.clone(),
            to_rvec3(initial_position),
            initial_rotation,
            MotionType::Dynamic,
            layers::MOVING,
        );
        s.linear_damping = 0.0;
        s.angular_damping = 0.0;
        s.allowed_dofs = AllowedDofs(dofs);
        let body = c.create_body(&s, Activation::Activate);
        let force = Vec3A::new(100000.0, 110000.0, 120000.0);
        let torque = Vec3A::new(13000.0, 14000.0, 15000.0);
        c.body_mut(body).add_force(force);
        c.body_mut(body).add_torque(torque);
        c.simulate_single_step();

        let linear_lock = AllowedDofs(dofs).translation_mask();
        let angular_lock = AllowedDofs(dofs).rotation_mask();
        let mp: MassProperties = shape.mass_properties();
        let expected_v = linear_lock * (force / mp.mass * c.dt);
        assert!(linear_lock == Vec3A::ZERO || expected_v.length() > 1.0);
        assert_vec_approx(c.velocity(body), expected_v, 1.0e-6);
        assert_vec_approx(
            c.position(body),
            initial_position + expected_v * c.dt,
            1.0e-6,
        );

        let r = Mat3A::from_quat(initial_rotation);
        let lock = Mat3A::from_diagonal(angular_lock.into());
        let inv_inertia = lock * (r * mp.inertia.inverse() * r.transpose()) * lock;
        let expected_w = inv_inertia * torque * c.dt;
        assert!(angular_lock == Vec3A::ZERO || expected_w.length() > 1.0);
        assert_vec_approx(c.body(body).angular_velocity(), expected_w, 1.0e-6);
        let len = expected_w.length();
        let expected_rotation = if len > 0.0 {
            Quat::from_axis_angle((expected_w / len).into(), len * c.dt) * initial_rotation
        } else {
            initial_rotation
        };
        assert_quat_approx(c.body(body).rotation(), expected_rotation, 1.0e-6);
    }
}

#[test]
fn move_kinematic_reaches_the_target_along_a_straight_line_and_slerp() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        const NUM_STEPS: u32 = 60;
        let body = c.create_box(
            Vec3A::ZERO,
            Quat::IDENTITY,
            MotionType::Kinematic,
            layers::MOVING,
            Vec3A::ONE,
        );
        let mut random = TestRandom::new(0x5eed);
        for _ in 0..10 {
            let old_rotation = c.body(body).rotation();
            let old_position = c.position(body);
            let position = Vec3A::new(
                random.range(-1.0, 1.0),
                random.range(-1.0, 1.0),
                random.range(-1.0, 1.0),
            ) * 5.0;
            let rotation = random.rotation();
            c.w.move_kinematic(body, to_rvec3(position), rotation, c.dt * NUM_STEPS as f32);
            for j in 0..NUM_STEPS {
                c.simulate_single_step();
                let fraction = (j + 1) as f32 / NUM_STEPS as f32;
                assert_vec_approx(
                    c.position(body),
                    old_position + (position - old_position) * fraction,
                    1.0e-4,
                );
                assert_quat_approx(
                    c.body(body).rotation(),
                    old_rotation.slerp(rotation, fraction),
                    1.0e-5,
                );
            }
            assert_vec_approx(c.position(body), position, 1.0e-4);
            assert_quat_approx(c.body(body).rotation(), rotation, 1.0e-5);
        }
    }
}

/// Counts its calls and checks the context it gets.
struct CountingListener {
    count: AtomicU32,
    expected_steps: u32,
    expected_dt: f32,
}

impl PhysicsStepListener for CountingListener {
    fn on_step(&self, ctx: &StepListenerContext, _: &mut PhysicsWorld) {
        assert_eq!(ctx.delta_time, self.expected_dt);
        let count = self.count.fetch_add(1, Ordering::Relaxed);
        assert_eq!(ctx.is_first_step, count.is_multiple_of(self.expected_steps));
        assert_eq!(
            ctx.is_last_step,
            (count + 1).is_multiple_of(self.expected_steps)
        );
    }
}

#[test]
fn step_listeners_run_once_per_collision_step_until_removed() {
    for steps in [1, 2, 4] {
        let mut c = Ctx::new(1.0 / 60.0, steps);
        let listeners: Vec<Arc<CountingListener>> = (0..10)
            .map(|_| {
                Arc::new(CountingListener {
                    count: AtomicU32::new(0),
                    expected_steps: steps,
                    expected_dt: 1.0 / 60.0 / steps as f32,
                })
            })
            .collect();
        for l in &listeners {
            c.w.add_step_listener(l.clone());
        }
        let count = |ls: &[Arc<CountingListener>]| {
            ls.iter()
                .map(|l| l.count.load(Ordering::Relaxed))
                .collect::<Vec<_>>()
        };

        // No time passing calls nothing.
        c.w.update(0.0, steps);
        assert!(count(&listeners).iter().all(|&n| n == 0));

        // Listeners run even with nothing awake: they may wake bodies.
        c.simulate_single_step();
        assert!(count(&listeners).iter().all(|&n| n == steps));

        unit_box(&mut c, MotionType::Dynamic);
        c.simulate_single_step();
        assert!(count(&listeners).iter().all(|&n| n == 2 * steps));

        for l in &listeners {
            let l: Arc<dyn PhysicsStepListener> = l.clone();
            c.w.remove_step_listener(&l);
        }
        c.simulate_single_step();
        assert!(count(&listeners).iter().all(|&n| n == 2 * steps));
    }
}

struct ActivatingListener {
    body: BodyId,
}

impl PhysicsStepListener for ActivatingListener {
    fn on_step(&self, ctx: &StepListenerContext, w: &mut PhysicsWorld) {
        if ctx.is_first_step {
            assert!(!w.is_active(self.body));
            w.set_linear_velocity(self.body, Vec3A::new(10.0, 0.0, 0.0));
            assert!(w.is_active(self.body));
        } else {
            assert!(w.is_active(self.body));
        }
    }
}

#[test]
fn a_body_woken_by_a_step_listener_moves_in_the_same_update() {
    let mut c = Ctx::new(1.0 / 60.0, 2);
    c.zero_gravity();
    let body = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::DontActivate,
    );
    c.w.add_step_listener(Arc::new(ActivatingListener { body }));
    c.simulate_single_step();
    assert!(c.w.is_active(body));
    assert_eq!(c.w.linear_velocity(body), Vec3A::new(10.0, 0.0, 0.0));
    assert_vec_approx(c.position(body), Vec3A::new(10.0 / 60.0, 0.0, 0.0), 1.0e-7);
}

/// A 1 x 2 x 3 box whose center of mass is moved by `offset`, created asleep.
fn offset_com_box(c: &mut Ctx, offset: Vec3A) -> (BodyId, f32) {
    c.zero_gravity();
    let half = Vec3A::new(0.5, 1.0, 1.5);
    let inner = BoxShapeSettings::new(half).create().unwrap();
    let body = c.create_shape_body(
        Arc::new(OffsetCenterOfMassShape::new(inner, offset)),
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::DontActivate,
    );
    let mass = 8.0 * half.x * half.y * half.z * 1000.0;
    let inertia_y = mass / 12.0 * ((2.0 * half.x).powi(2) + (2.0 * half.z).powi(2))
        + mass * offset.x * offset.x;
    let mp = c.body(body).motion_properties().unwrap();
    assert_approx(mp.inverse_mass(), 1.0 / mass, 1.0e-6);
    assert_approx(
        mp.inverse_inertia_for_rotation(&Mat3A::IDENTITY).y_axis.y,
        1.0 / inertia_y,
        1.0e-6,
    );
    (body, inertia_y)
}

#[test]
fn an_angular_impulse_wakes_the_body_and_spins_it_around_its_center_of_mass() {
    for offset in [Vec3A::ZERO, Vec3A::new(5.0, 0.0, 0.0)] {
        let mut c = Ctx::default();
        let (body, inertia_y) = offset_com_box(&mut c, offset);
        let impulse = Vec3A::new(0.0, 10000.0, 0.0);
        assert!(!c.w.is_active(body));
        c.w.add_angular_impulse(body, impulse);
        assert!(c.w.is_active(body));
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-6);
        assert_vec_approx(
            c.body(body).angular_velocity(),
            Vec3A::new(0.0, impulse.y / inertia_y, 0.0),
            1.0e-6,
        );
    }
}

#[test]
fn a_torque_wakes_the_body_and_spins_it_up_in_the_next_update() {
    for offset in [Vec3A::ZERO, Vec3A::new(5.0, 0.0, 0.0)] {
        let mut c = Ctx::default();
        let (body, inertia_y) = offset_com_box(&mut c, offset);
        let torque = Vec3A::new(0.0, 100000.0, 0.0);
        c.w.add_torque(body, torque, Activation::Activate);
        assert!(c.w.is_active(body));
        assert_eq!(c.body(body).angular_velocity(), Vec3A::ZERO);
        c.simulate_single_step();
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-6);
        assert_vec_approx(
            c.body(body).angular_velocity(),
            Vec3A::new(0.0, torque.y / inertia_y * c.dt, 0.0),
            1.0e-6,
        );
    }
}

#[test]
fn a_force_on_a_sleeping_body_is_dropped_unless_it_may_wake_it() {
    let mut c = Ctx::default();
    let body = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::DontActivate,
    );
    c.w.add_force(body, Vec3A::X, Activation::DontActivate);
    assert_eq!(c.body(body).accumulated_force(), Vec3A::ZERO);
    assert!(!c.w.is_active(body));
    c.w.add_force(body, Vec3A::X, Activation::Activate);
    assert_eq!(c.body(body).accumulated_force(), Vec3A::X);
    assert!(c.w.is_active(body));
    c.simulate_single_step();
    assert_eq!(
        c.body(body).accumulated_force(),
        Vec3A::ZERO,
        "forces last one update"
    );
}

#[test]
fn an_impulse_at_a_point_changes_linear_and_angular_velocity() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let body = c.create_sphere(Vec3A::ZERO, 1.0, MotionType::Dynamic, layers::MOVING);
    let mp = c.body(body).motion_properties().unwrap();
    let (inv_m, inv_i) = (mp.inverse_mass(), mp.local_space_inverse_inertia());
    let impulse = Vec3A::new(0.0, 0.0, 10.0);
    let point = Vec3A::new(1.0, 0.0, 0.0);
    c.w.add_impulse_at(body, impulse, to_rvec3(point));
    assert_vec_approx(c.velocity(body), impulse * inv_m, 1.0e-6);
    assert_vec_approx(
        c.body(body).angular_velocity(),
        inv_i * point.cross(impulse),
        1.0e-6,
    );
}

#[test]
fn damping_scales_velocity_by_one_minus_damping_times_dt_each_step() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut s = BodyCreationSettings::new(
        Arc::new(SphereShape::new(1.0)),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.linear_damping = 0.5;
    s.angular_damping = 2.0;
    s.linear_velocity = Vec3A::new(3.0, 0.0, 0.0);
    s.angular_velocity = Vec3A::new(0.0, 1.0, 0.0);
    let body = c.create_body(&s, Activation::Activate);
    let (mut v, mut w) = (3.0f32, 1.0f32);
    for _ in 0..30 {
        c.simulate_single_step();
        v *= 1.0 - 0.5 * c.dt;
        w *= 1.0 - 2.0 * c.dt;
    }
    assert_approx(c.velocity(body).x, v, 1.0e-5);
    assert_approx(c.body(body).angular_velocity().y, w, 1.0e-5);
}

#[test]
fn velocities_are_clamped_to_the_body_limits() {
    let mut c = Ctx::default();
    let mut s = BodyCreationSettings::new(
        Arc::new(SphereShape::new(1.0)),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.max_linear_velocity = 5.0;
    s.max_angular_velocity = 2.0;
    let body = c.create_body(&s, Activation::Activate);
    c.w.set_linear_and_angular_velocity(
        body,
        Vec3A::new(30.0, 40.0, 0.0),
        Vec3A::new(0.0, 0.0, 10.0),
    );
    assert_vec_approx(c.velocity(body), Vec3A::new(3.0, 4.0, 0.0), 1.0e-5);
    assert_vec_approx(
        c.body(body).angular_velocity(),
        Vec3A::new(0.0, 0.0, 2.0),
        1.0e-5,
    );
    // Gravity cannot push it past the limit either.
    c.simulate(1.0);
    assert_approx(c.velocity(body).length(), 5.0, 1.0e-4);
}

#[test]
fn gyroscopic_force_keeps_angular_momentum_and_tumbles_an_unstable_axis() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(0.1, 0.5, 1.0), 0.05)),
        RVec3::ZERO,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.angular_damping = 0.0;
    s.apply_gyroscopic_force = true;
    // Spin around the intermediate axis with a small disturbance.
    s.angular_velocity = Vec3A::new(0.01, 5.0, 0.0);
    let body = c.create_body(&s, Activation::Activate);
    let momentum = |c: &Ctx| {
        let b = c.body(body);
        let inv = b.inverse_inertia();
        (inv.inverse() * b.angular_velocity()).length()
    };
    let initial = momentum(&c);
    let mut max_x = 0.0f32;
    for _ in 0..300 {
        c.simulate_single_step();
        max_x = max_x.max(c.body(body).angular_velocity().x.abs());
    }
    assert_approx(momentum(&c), initial, initial * 1.0e-3);
    assert!(
        max_x > 1.0,
        "the intermediate axis is unstable, got {max_x}"
    );
}

#[test]
fn making_a_body_static_stops_it_and_a_convertible_static_body_can_fall() {
    let mut c = Ctx::default();
    let falling = unit_box(&mut c, MotionType::Dynamic);
    c.simulate(0.5);
    assert!(c.velocity(falling).y < 0.0);
    c.w.set_motion_type(falling, MotionType::Static, Activation::DontActivate);
    assert!(!c.w.is_active(falling));
    assert_eq!(c.velocity(falling), Vec3A::ZERO);
    let p = c.position(falling);
    c.simulate(0.5);
    assert_eq!(c.position(falling), p);

    let mut s = BodyCreationSettings::new(
        Arc::new(SphereShape::new(1.0)),
        to_rvec3(Vec3A::new(10.0, 10.0, 0.0)),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    s.allow_dynamic_or_kinematic = true;
    let sphere = c.create_body(&s, Activation::DontActivate);
    c.w.set_motion_type(sphere, MotionType::Dynamic, Activation::Activate);
    c.simulate(0.5);
    assert!(to_vec3a(c.body(sphere).position()).y < 10.0);
}

#[test]
fn two_worlds_simulate_independently() {
    let mut worlds = [Ctx::default(), Ctx::default()];
    let starts = [Vec3A::new(1.0, 2.0, 3.0), Vec3A::new(4.0, 5.0, 6.0)];
    let velocities = [Vec3A::new(1.0, 0.0, 0.0), Vec3A::new(2.0, 0.0, 0.0)];
    let ids: Vec<BodyId> = worlds
        .iter_mut()
        .zip(starts.iter().zip(&velocities))
        .map(|(c, (&p, &v))| {
            c.zero_gravity();
            let id = c.create_box(
                p,
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
                Vec3A::ONE,
            );
            c.body_mut(id).set_linear_velocity(v);
            id
        })
        .collect();
    for c in &mut worlds {
        c.simulate(1.0);
    }
    for i in 0..2 {
        assert_vec_approx(
            worlds[i].position(ids[i]),
            starts[i] + velocities[i],
            1.0e-5,
        );
    }
}
