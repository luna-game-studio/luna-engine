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
fn a_constraint_cannot_join_a_body_to_itself() {
    let mut c = Ctx::default();
    let body = sphere(&mut c, Vec3A::ZERO, 0.5);
    let s = PointConstraintSettings::default();
    assert!(c.w.create_constraint(&s, body, body).is_none());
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

/// Counts its solver iterations and always reports an impulse, so no iteration loop stops early.
#[derive(Debug)]
struct CountingConstraint {
    base: crate::constraints::ConstraintBase,
    velocity_steps: u32,
    position_steps: u32,
}

impl Constraint for CountingConstraint {
    fn base(&self) -> &crate::constraints::ConstraintBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut crate::constraints::ConstraintBase {
        &mut self.base
    }
    fn sub_type(&self) -> crate::constraints::ConstraintSubType {
        crate::constraints::ConstraintSubType::User1
    }
    fn constraint_to_body1_matrix(&self) -> crate::math::Affine3A {
        crate::math::Affine3A::IDENTITY
    }
    fn constraint_to_body2_matrix(&self) -> crate::math::Affine3A {
        crate::math::Affine3A::IDENTITY
    }
    fn notify_shape_changed(&mut self, _: BodyId, _: Vec3A) {}
    fn reset_warm_start(&mut self) {}
    fn setup_velocity_constraint(&mut self, _: &crate::body::Body, _: &crate::body::Body, _: f32) {
        self.velocity_steps = 0;
        self.position_steps = 0;
    }
    fn warm_start_velocity_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
    ) {
    }
    fn solve_velocity_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
    ) -> bool {
        self.velocity_steps += 1;
        true
    }
    fn solve_position_constraint(
        &mut self,
        _: &mut crate::constraints::ConstraintBody,
        _: &mut crate::constraints::ConstraintBody,
        _: f32,
        _: f32,
    ) -> bool {
        self.position_steps += 1;
        true
    }
}

#[test]
fn an_island_runs_the_most_solver_steps_any_of_its_constraints_or_contact_bodies_asks_for() {
    // (constraint override, override of the bodies b and c, b touches c) -> (velocity, position)
    // steps. An override of 0 asks for the defaults (10, 2), which then count as well.
    let cases = [
        ((0, 0), None, false, (10, 2)),
        ((3, 1), None, false, (3, 1)),
        // Bodies without overrides bring the defaults in through their contact.
        ((3, 1), None, true, (10, 2)),
        ((3, 1), Some((1, 1)), true, (3, 1)),
        ((3, 1), Some((20, 5)), true, (20, 5)),
        ((0, 0), Some((1, 1)), true, (10, 2)),
        // A body override only counts through the body's contacts, not its constraints.
        ((3, 1), Some((20, 5)), false, (3, 1)),
    ];
    for (constraint_override, body_override, touching, expected) in cases {
        let mut c = Ctx::default();
        c.zero_gravity();
        let a = sphere(&mut c, Vec3A::ZERO, 0.4);
        let b = sphere(&mut c, Vec3A::X, 0.5);
        // Overlaps b by 0.1 m when touching, otherwise 1 m away.
        let gap = if touching { 0.9 } else { 2.0 };
        let other = sphere(&mut c, Vec3A::new(1.0 + gap, 0.0, 0.0), 0.5);
        if let Some((v, p)) = body_override {
            for id in [a, b, other] {
                let mp = c.body_mut(id).motion_properties_mut().unwrap();
                mp.set_num_velocity_steps_override(v);
                mp.set_num_position_steps_override(p);
            }
        }
        let settings = crate::constraints::ConstraintSettings {
            num_velocity_steps_override: constraint_override.0,
            num_position_steps_override: constraint_override.1,
            ..Default::default()
        };
        let base = crate::constraints::ConstraintBase::new(&settings, c.body(a), c.body(b));
        let id = c.w.add_constraint(Box::new(CountingConstraint {
            base,
            velocity_steps: 0,
            position_steps: 0,
        }));
        c.simulate_single_step();
        let counted = get::<CountingConstraint>(&mut c, id);
        assert_eq!(
            (counted.velocity_steps, counted.position_steps),
            expected,
            "{constraint_override:?} {body_override:?} {touching}"
        );
    }
}
