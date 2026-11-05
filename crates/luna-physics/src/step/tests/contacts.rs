//! Contacts and the solver: restitution, penetration slop, speculative contacts, friction,
//! capacity limits, manifold reduction, collision response estimates and simulation filters.

use std::sync::Arc;

use super::*;
use crate::body::{AllowedDofs, OverrideMassProperties};
use crate::collision::{
    ClosestHitCollector, CollideShapeCollector, CollideShapeSettings, ShapeFilter,
    collide_shape_vs_shape,
};
use crate::contact::{CollisionEstimationResult, estimate_collision_response};
use crate::math::{Affine3A, Mat3A, PI, to_vec3a};
use crate::shape::{
    CompoundShape, Shape, StaticCompoundShape, StaticCompoundShapeSettings, SubShapeIdCreator,
};
use crate::step::SimShapeFilter;
use crate::test_util::{assert_approx, assert_vec_approx};

const CONFIGS: [(f32, u32); 3] = [(1.0 / 60.0, 1), (2.0 / 60.0, 2), (4.0 / 60.0, 4)];

/// Drops a unit sphere so it just touches the floor after 1 s, then returns it.
fn sphere_at_floor_after_one_second(
    c: &mut Ctx,
    restitution: f32,
) -> (BodyId, BodyId, Vec3A, Vec3A) {
    let travelled = c.predict_position(Vec3A::ZERO, Vec3A::ZERO, GRAVITY, 1.0);
    // Slightly into the floor so the collision is surely found.
    let hit = Vec3A::new(0.0, 1.0 - 1.0e-4, 0.0);
    let initial = hit - travelled;
    let floor = c.create_floor();
    let sphere = c.create_sphere(initial, 1.0, MotionType::Dynamic, layers::MOVING);
    c.body_mut(sphere).set_restitution(restitution);
    (floor, sphere, hit, initial)
}

fn elastic_bounce(c: &mut Ctx, gravity_through_force: bool) {
    if gravity_through_force {
        c.zero_gravity();
    }
    let (_, body, hit, initial) = sphere_at_floor_after_one_second(c, 1.0);
    let apply_gravity = move |w: &mut PhysicsWorld| {
        if gravity_through_force {
            let b = w.body_mut(body).unwrap();
            assert_eq!(
                b.accumulated_force(),
                Vec3A::ZERO,
                "forces are reset after a step"
            );
            let m = 1.0 / b.motion_properties().unwrap().inverse_mass();
            b.add_force(GRAVITY * m);
        }
    };

    c.simulate_with(1.0, apply_gravity);
    assert_vec_approx(c.position(body), hit, 1.0e-6);
    assert_vec_approx(c.velocity(body), GRAVITY, 1.0e-4);

    apply_gravity(&mut c.w);
    c.simulate_single_step();
    let sub_dt = c.step_dt();
    let remaining = c.dt - sub_dt;
    let reflected_after_sub_step = -GRAVITY;
    let reflected_after_step = reflected_after_sub_step + remaining * GRAVITY;
    assert_vec_approx(c.velocity(body), reflected_after_step, 1.0e-4);
    let after_sub_step = hit + reflected_after_sub_step * sub_dt;
    let after_step =
        c.predict_position(after_sub_step, reflected_after_sub_step, GRAVITY, remaining);
    assert_vec_approx(c.position(body), after_step, 1.0e-6);

    let expected = c.predict_position(after_step, reflected_after_step, GRAVITY, 1.0 - c.dt);
    c.simulate_with(1.0 - c.dt, apply_gravity);
    assert_vec_approx(c.position(body), expected, 1.0e-5);
    assert_vec_approx(expected, initial, 1.0e-5);

    let pre = c.position(body);
    assert!(c.velocity(body).y > 0.0);
    apply_gravity(&mut c.w);
    c.simulate_single_step();
    assert!(c.velocity(body).y < 1.0e-6);
    assert!(c.position(body).y < pre.y + 1.0e-6);
}

#[test]
fn a_fully_elastic_sphere_bounces_back_to_its_start_height() {
    for gravity_through_force in [false, true] {
        for (dt, steps) in CONFIGS {
            elastic_bounce(&mut Ctx::new(dt, steps), gravity_through_force);
        }
    }
}

#[test]
fn a_partially_elastic_sphere_matches_a_simple_bounce_model() {
    let mut c = Ctx::default();
    c.create_floor();
    let restitution = 0.9;
    let radius = 2.0;
    let body = c.create_sphere(
        Vec3A::new(0.0, 10.0, 0.0),
        radius,
        MotionType::Dynamic,
        layers::MOVING,
    );
    c.body_mut(body).set_restitution(restitution);
    let (mut pos, mut vel) = (Vec3A::new(0.0, 10.0, 0.0), Vec3A::ZERO);
    let slop = c.w.settings().penetration_slop;
    for _ in 0..1000 {
        let penetration = radius - pos.y;
        if penetration > -slop && vel.y < 0.0 {
            vel = -restitution * vel;
        } else {
            vel += GRAVITY * c.dt;
        }
        pos += vel * c.dt;
        c.simulate_single_step();
        assert_vec_approx(c.position(body), pos, 1.0e-5);
        assert_vec_approx(c.velocity(body), vel, 1.0e-5);
    }
}

#[test]
fn two_elastic_spheres_swap_velocities_without_gravity_leaking_sideways() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let s1 = c.create_sphere(
            Vec3A::new(-2.0, 0.0, 0.0),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        let s2 = c.create_sphere(
            Vec3A::new(2.0, 0.0, 0.0),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        for (id, v) in [(s1, 5.0), (s2, -10.0)] {
            c.body_mut(id).set_restitution(1.0);
            c.body_mut(id).set_linear_velocity(Vec3A::new(v, 0.0, 0.0));
        }
        c.simulate(1.0);
        assert_vec_approx(
            c.velocity(s1),
            Vec3A::new(-10.0, 0.0, 0.0) + GRAVITY,
            1.0e-5,
        );
        assert_vec_approx(c.velocity(s2), Vec3A::new(5.0, 0.0, 0.0) + GRAVITY, 1.0e-5);
    }
}

#[test]
fn an_inelastic_sphere_stops_on_the_floor_and_stays() {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let (_, body, hit, _) = sphere_at_floor_after_one_second(&mut c, 0.0);
        c.simulate(1.0);
        assert_vec_approx(c.position(body), hit, 1.0e-6);
        assert_vec_approx(c.velocity(body), GRAVITY, 1.0e-4);
        c.simulate_single_step();
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-4);
        assert_vec_approx(c.position(body), hit, 1.0e-4);
        c.simulate(1.0);
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-4);
        assert_vec_approx(c.position(body), hit, 1.0e-4);
    }
}

#[test]
fn restitution_needs_the_minimum_approach_speed() {
    for elastic in [false, true] {
        let mut c = Ctx::default();
        c.zero_gravity();
        let s1 = c.create_sphere(
            Vec3A::new(0.0, -2.0, 0.0),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        let s2 = c.create_sphere(
            Vec3A::new(0.0, 2.0, 0.0),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        for id in [s1, s2] {
            c.body_mut(id).set_restitution(1.0);
        }
        c.body_mut(s1).set_linear_velocity(Vec3A::Y);
        let mut s = *c.w.settings();
        s.min_velocity_for_restitution = if elastic { 0.99 } else { 1.01 };
        c.w.set_settings(s);
        let (e1, e2) = if elastic {
            (Vec3A::ZERO, Vec3A::Y)
        } else {
            (0.5 * Vec3A::Y, 0.5 * Vec3A::Y)
        };
        c.simulate(2.5);
        assert_vec_approx(c.velocity(s1), e1, 1.0e-6);
        assert_vec_approx(c.velocity(s2), e2, 1.0e-6);
    }
}

/// A unit box starting `depth` into the floor ends at `final_depth` after 1 s, at rest.
fn penetration_slop(depth_in_slops: f32, final_in_slops: f32) {
    for (dt, steps) in CONFIGS {
        let mut c = Ctx::new(dt, steps);
        let slop = c.w.settings().penetration_slop;
        c.create_floor();
        let initial = Vec3A::new(0.0, 1.0 - depth_in_slops * slop, 0.0);
        let body = c.create_box(
            initial,
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::ONE,
        );
        c.simulate(1.0);
        assert_vec_approx(
            c.position(body),
            Vec3A::new(0.0, 1.0 - final_in_slops * slop, 0.0),
            1.0e-5,
        );
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-6);
        assert_vec_approx(c.body(body).angular_velocity(), Vec3A::ZERO, 1.0e-6);
    }
}

#[test]
fn penetration_up_to_the_slop_is_left_alone() {
    penetration_slop(1.0, 1.0);
}

#[test]
fn penetration_beyond_the_slop_is_pushed_back_to_the_slop() {
    penetration_slop(2.0, 1.0);
}

#[test]
fn penetration_below_the_slop_does_not_move_the_body() {
    penetration_slop(0.1, 0.1);
}

/// A box and a sphere above the floor at `distance_in_spec` speculative distances, moving
/// with `velocity`, under zero gravity; floor restitution `floor_restitution`.
fn speculative_setup(
    distance_in_spec: f32,
    velocity: Vec3A,
    restitution: f32,
) -> (
    Ctx,
    Arc<LoggingContactListener>,
    BodyId,
    BodyId,
    BodyId,
    Vec3A,
    Vec3A,
) {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.zero_gravity();
    let log = log_contacts(&mut c.w);
    let distance = distance_in_spec * c.w.settings().speculative_contact_distance;
    let box_pos = Vec3A::new(0.0, 1.0 + distance, 0.0);
    let sphere_pos = box_pos + Vec3A::new(5.0, 0.0, 0.0);
    let bx = c.create_box(
        box_pos,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    let sp = c.create_sphere(sphere_pos, 1.0, MotionType::Dynamic, layers::MOVING);
    for id in [bx, sp] {
        c.body_mut(id).set_linear_velocity(velocity);
        c.body_mut(id).set_restitution(restitution);
    }
    (c, log, floor, bx, sp, box_pos, sphere_pos)
}

#[test]
fn bodies_outside_the_speculative_distance_tunnel_one_step_before_colliding() {
    let v = Vec3A::new(0.0, -60.0, 0.0);
    let (mut c, log, floor, bx, sp, box_pos, sphere_pos) = speculative_setup(1.1, v, 0.0);
    c.simulate_single_step();
    assert_eq!(log.count(), 0);
    assert_vec_approx(c.position(bx), box_pos + v * c.dt, 1.0e-6);
    assert_vec_approx(c.position(sp), sphere_pos + v * c.dt, 1.0e-6);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    for id in [bx, sp] {
        assert!(log.contains(EventType::Validate, id, floor));
        assert!(log.contains(EventType::Add, id, floor));
    }
}

#[test]
fn a_speculative_contact_stops_a_fast_body_exactly_at_the_floor() {
    let v = Vec3A::new(0.0, -60.0, 0.0);
    let (mut c, log, floor, bx, sp, _, _) = speculative_setup(0.9, v, 0.0);
    let distance = 0.9 * c.w.settings().speculative_contact_distance;
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    for id in [bx, sp] {
        assert!(log.contains(EventType::Validate, id, floor));
        assert!(log.contains(EventType::Add, id, floor));
    }
    log.clear();
    let expected_v = Vec3A::new(0.0, -distance / c.dt, 0.0);
    assert_vec_approx(c.position(bx), Vec3A::new(0.0, 1.0, 0.0), 1.0e-3);
    assert_vec_approx(c.velocity(bx), expected_v, 0.05);
    assert_vec_approx(c.body(bx).angular_velocity(), Vec3A::ZERO, 1.0e-2);
    assert_vec_approx(c.position(sp), Vec3A::new(5.0, 1.0, 0.0), 1.0e-6);
    assert_vec_approx(c.velocity(sp), expected_v, 1.0e-4);
    assert_vec_approx(c.body(sp).angular_velocity(), Vec3A::ZERO, 1.0e-4);

    c.simulate_single_step();
    assert!(log.count() >= 2);
    assert!(log.contains(EventType::Persist, bx, floor));
    assert!(log.contains(EventType::Persist, sp, floor));
    assert_vec_approx(c.position(bx), Vec3A::new(0.0, 1.0, 0.0), 1.0e-3);
    assert_vec_approx(c.velocity(bx), Vec3A::ZERO, 0.05);
    assert_vec_approx(c.body(bx).angular_velocity(), Vec3A::ZERO, 1.0e-2);
    assert_vec_approx(c.position(sp), Vec3A::new(5.0, 1.0, 0.0), 1.0e-4);
    assert_vec_approx(c.velocity(sp), Vec3A::ZERO, 1.0e-4);
    assert_vec_approx(c.body(sp).angular_velocity(), Vec3A::ZERO, 1.0e-4);
}

#[test]
fn a_speculative_contact_with_restitution_bounces_from_where_it_is() {
    let v = Vec3A::new(0.0, -60.0, 0.0);
    let (mut c, log, floor, bx, sp, box_pos, sphere_pos) = speculative_setup(0.9, v, 1.0);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    for id in [bx, sp] {
        assert!(log.contains(EventType::Validate, id, floor));
        assert!(log.contains(EventType::Add, id, floor));
    }
    log.clear();
    assert_vec_approx(c.position(bx), box_pos - v * c.dt, 0.01);
    assert_vec_approx(c.velocity(bx), -v, 0.1);
    assert_vec_approx(c.body(bx).angular_velocity(), Vec3A::ZERO, 0.02);
    assert_vec_approx(c.position(sp), sphere_pos - v * c.dt, 1.0e-5);
    assert_vec_approx(c.velocity(sp), -v, 2.0e-4);
    assert_vec_approx(c.body(sp).angular_velocity(), Vec3A::ZERO, 2.0e-4);

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Remove, bx, floor));
    assert!(log.contains(EventType::Remove, sp, floor));
}

#[test]
fn a_speculative_contact_that_is_not_reached_changes_nothing() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.body_mut(floor).set_restitution(1.0);
    c.zero_gravity();
    let mut s = *c.w.settings();
    s.min_velocity_for_restitution = 0.0;
    c.w.set_settings(s);
    let log = log_contacts(&mut c.w);
    let distance = 0.9 * s.speculative_contact_distance;
    let v = Vec3A::new(0.0, -0.9 * distance / c.dt, 0.0);
    let sp = c.create_sphere(
        Vec3A::new(0.0, 1.0 + distance, 0.0),
        1.0,
        MotionType::Dynamic,
        layers::MOVING,
    );
    c.body_mut(sp).set_linear_velocity(v);
    c.body_mut(sp).set_restitution(1.0);

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, sp, floor));
    assert!(log.contains(EventType::Add, sp, floor));
    log.clear();
    assert_eq!(c.velocity(sp), v);

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, sp, floor));
    assert!(log.contains(EventType::Persist, sp, floor));
    assert_vec_approx(-c.velocity(sp), v, 1.0e-6);
}

#[test]
fn a_sensor_gets_no_speculative_contacts_and_passes_through() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.zero_gravity();
    let log = log_contacts(&mut c.w);
    let initial = Vec3A::new(
        5.0,
        1.0 + 0.9 * c.w.settings().speculative_contact_distance,
        0.0,
    );
    let v = Vec3A::new(0.0, -1.0 / c.dt, 0.0);
    let sp = c.create_sphere(initial, 1.0, MotionType::Dynamic, layers::MOVING);
    c.body_mut(sp).set_is_sensor(true);
    c.body_mut(sp).set_linear_velocity(v);
    c.simulate_single_step();
    assert_eq!(log.count(), 0);
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, sp, floor));
    assert!(log.contains(EventType::Add, sp, floor));
    assert_vec_approx(c.position(sp), initial + 2.0 * c.dt * v, 1.0e-6);
    assert_vec_approx(c.velocity(sp), v, 1.0e-6);
    assert_vec_approx(c.body(sp).angular_velocity(), Vec3A::ZERO, 1.0e-6);
}

#[test]
fn a_speculative_contact_moving_away_reports_a_contact_but_does_not_slow_down() {
    let v = Vec3A::new(0.0, 60.0, 0.0);
    let (mut c, log, floor, bx, sp, box_pos, sphere_pos) = speculative_setup(0.9, v, 1.0);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    for id in [bx, sp] {
        assert!(log.contains(EventType::Validate, id, floor));
        assert!(log.contains(EventType::Add, id, floor));
    }
    log.clear();
    for (id, start) in [(bx, box_pos), (sp, sphere_pos)] {
        assert_vec_approx(c.position(id), start + v * c.dt, 1.0e-6);
        assert_vec_approx(c.velocity(id), v, 1.0e-6);
        assert_vec_approx(c.body(id).angular_velocity(), Vec3A::ZERO, 1.0e-6);
    }
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Remove, bx, floor));
    assert!(log.contains(EventType::Remove, sp, floor));
}

#[test]
fn running_out_of_contact_constraints_is_reported() {
    let mut c = Ctx::with_limits(1.0 / 60.0, 1, 4096, 8);
    c.create_floor();
    for i in 0..8 {
        c.create_box(
            Vec3A::new(3.0 * i as f32, 0.9, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::ONE,
        );
    }
    assert!(c.simulate_single_step().is_empty());
    c.create_box(
        Vec3A::new(24.0, 0.9, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::ONE,
    );
    assert!(
        c.simulate_single_step()
            .contains(PhysicsUpdateError::CONTACT_CONSTRAINTS_FULL)
    );
}

#[test]
fn sliding_friction_decelerates_by_friction_times_gravity() {
    let (friction_floor, friction_box) = (0.9f32, 0.8f32);
    let combined = (friction_floor * friction_box).sqrt();
    for angle in (0..360).step_by(30) {
        let mut c = Ctx::with_limits(1.0 / 60.0, 1, 4096, 8);
        let floor = c.create_floor();
        c.body_mut(floor).set_friction(friction_floor);
        let a = (angle as f32).to_radians();
        let mut s = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
            to_rvec3(Vec3A::new(0.0, 0.999, 0.0)),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        s.friction = friction_box;
        s.linear_damping = 0.0;
        s.linear_velocity = Vec3A::new(a.sin(), 0.0, a.cos()) * 20.0;
        let bx = c.create_body(&s, Activation::Activate);
        let deceleration = combined * c.w.gravity().length();
        let (mut v, mut p) = (s.linear_velocity, Vec3A::new(0.0, 0.999, 0.0));
        for _ in 0..60 {
            c.simulate_single_step();
            v -= v.normalize() * deceleration * c.dt;
            p += v * c.dt;
        }
        assert_vec_approx(to_vec3a(c.body(bx).center_of_mass_position()), p, 1.0e-2);
        assert_quat_approx(c.body(bx).rotation(), Quat::IDENTITY, 1.0e-2);
        assert_vec_approx(c.velocity(bx), v, 2.0e-2);
        assert_vec_approx(c.body(bx).angular_velocity(), Vec3A::ZERO, 1.0e-2);
    }
}

#[test]
fn spinning_friction_slows_a_box_turning_on_the_floor() {
    let (friction_floor, friction_box) = (0.2f32, 0.3f32);
    let combined = (friction_floor * friction_box).sqrt();
    let mut c = Ctx::with_limits(1.0 / 60.0, 1, 4096, 8);
    let floor = c.create_floor();
    c.body_mut(floor).set_friction(friction_floor);
    let initial = Vec3A::new(10.0, 0.999, 10.0);
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        to_rvec3(initial),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.friction = friction_box;
    s.angular_damping = 0.0;
    s.angular_velocity = Vec3A::new(0.0, 10.0, 0.0);
    let bx = c.create_body(&s, Activation::Activate);
    let contact_force =
        c.w.gravity().length() / c.body(bx).motion_properties().unwrap().inverse_mass();
    // Friction at the corners of the box, sqrt(2) from the center.
    let torque = combined * 2.0f32.sqrt() * contact_force;
    let alpha = Vec3A::new(0.0, c.body(bx).inverse_inertia().z_axis.z * torque, 0.0);
    let (mut w, mut rotation) = (s.angular_velocity, Quat::IDENTITY);
    for _ in 0..60 {
        c.simulate_single_step();
        w -= alpha * c.dt;
        let len = w.length();
        rotation = (Quat::from_axis_angle((w / len).into(), len * c.dt) * rotation).normalize();
    }
    assert!(w.y >= 0.0 && w.y < 5.0);
    assert_vec_approx(
        to_vec3a(c.body(bx).center_of_mass_position()),
        initial,
        1.0e-4,
    );
    assert_quat_approx(c.body(bx).rotation(), rotation, 2.0e-3);
    assert_vec_approx(c.velocity(bx), Vec3A::ZERO, 4.0e-4);
    assert_vec_approx(c.body(bx).angular_velocity(), w, 5.0e-3);
}

#[test]
fn friction_on_speculative_contacts_acts_at_the_surface_so_spheres_roll_without_slipping() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.body_mut(floor).set_restitution(0.8);
    c.body_mut(floor).set_friction(0.5);
    let (radius, v0) = (0.1f32, 2.0f32);
    let mut s = BodyCreationSettings::new(
        Arc::new(SphereShape::new(radius)),
        to_rvec3(Vec3A::new(0.0, radius, 1.0)),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.restitution = 0.8;
    s.friction = 0.5;
    s.linear_velocity = Vec3A::new(v0, 0.0, 0.0);
    s.linear_damping = 0.0;
    s.angular_damping = 0.0;
    let rolling = c.create_body(&s, Activation::Activate);
    s.position = to_rvec3(Vec3A::new(0.0, 1.35, -1.0));
    let bouncing = c.create_body(&s, Activation::Activate);
    c.simulate(5.0);
    // Rolling without slipping: v1 = 5/7 v0 for a solid sphere.
    let v1 = 5.0 / 7.0 * v0;
    let w1 = v1 / radius;
    for id in [rolling, bouncing] {
        assert_vec_approx(c.velocity(id), Vec3A::new(v1, 0.0, 0.0), 2.0e-4 * v1);
        assert_vec_approx(
            c.body(id).angular_velocity(),
            Vec3A::new(0.0, 0.0, -w1),
            2.0e-4 * w1,
        );
    }
}

#[test]
fn a_contact_without_effective_mass_is_ignored() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.body_mut(floor).set_friction(1.0);
    let log = log_contacts(&mut c.w);
    let initial = Vec3A::new(0.0, 0.99, 0.0);
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        to_rvec3(initial),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.allowed_dofs = AllowedDofs::ROTATION_Y;
    s.angular_damping = 0.0;
    s.override_mass_properties = OverrideMassProperties::CalculateInertia;
    s.mass_properties_override.mass = 1.0;
    s.friction = 1.0;
    let bx = c.create_body(&s, Activation::Activate);
    let torque = Vec3A::new(0.0, 100.0, 0.0);
    c.body_mut(bx).add_torque(torque);
    c.simulate_single_step();
    assert!(log.contains(EventType::Add, floor, bx));
    let expected = torque * c.dt * c.body(bx).inverse_inertia().y_axis.y;
    assert_vec_approx(c.body(bx).angular_velocity(), expected, 1.0e-6);
    assert_eq!(c.velocity(bx), Vec3A::ZERO);
    assert_eq!(c.position(bx), initial);
}

#[test]
fn a_tiny_rotation_around_a_locked_axis_does_not_blow_up_friction() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.body_mut(floor).set_friction(1.0);
    let initial = Vec3A::new(0.0, 0.5 - c.w.settings().penetration_slop, 0.0);
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        to_rvec3(initial),
        Quat::from_xyzw(1.0e-20, 0.0, 0.0, 1.0),
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.allowed_dofs = AllowedDofs::PLANE_2D;
    s.linear_velocity = Vec3A::new(0.0, -1.0, 0.0);
    s.friction = 1.0;
    let id = c.create_body(&s, Activation::Activate);
    c.simulate_single_step();
    assert_vec_approx(c.position(id), initial, 1.0e-5);
    assert_vec_approx(c.velocity(id), Vec3A::ZERO, 1.0e-3);
}

fn four_box_compound() -> Arc<StaticCompoundShape> {
    let b: ShapeRef = Arc::new(BoxShape::new(Vec3A::splat(2.0), 0.05));
    let mut settings = StaticCompoundShapeSettings::new();
    for p in [
        Vec3A::new(5.0, 0.0, 0.0),
        Vec3A::new(-5.0, 0.0, 0.0),
        Vec3A::new(0.0, 0.0, 5.0),
        Vec3A::new(0.0, 0.0, -5.0),
    ] {
        settings.0.add_shape(p, Quat::IDENTITY, b.clone(), 0);
    }
    Arc::new(StaticCompoundShape::new(&settings).unwrap())
}

#[test]
fn switching_manifold_reduction_reports_the_contacts_that_appear_and_disappear() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let floor = c.create_floor();
    let compound = four_box_compound();
    let ids: Vec<SubShapeId> = (0..4)
        .map(|i| {
            compound
                .sub_shape_id_from_index(i, SubShapeIdCreator::new())
                .id()
        })
        .collect();
    let mut s = BodyCreationSettings::new(
        compound,
        to_rvec3(Vec3A::new(0.0, 1.99, 0.0)),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.use_manifold_reduction = true;
    let body = c.create_body(&s, Activation::Activate);

    // Coplanar contacts merge into one manifold: 4 validates and 1 add.
    c.simulate_single_step();
    assert_eq!(log.count(), 5);
    let kept = log
        .entries()
        .iter()
        .find(|e| e.kind == EventType::Add)
        .map(|e| {
            if e.body2 == body {
                e.manifold.sub_shape_id2
            } else {
                e.manifold.sub_shape_id1
            }
        })
        .unwrap();
    assert!(log.contains_sub(EventType::Add, floor, SubShapeId::EMPTY, body, kept));
    log.clear();

    c.w.set_use_manifold_reduction(body, false);
    c.simulate_single_step();
    assert_eq!(log.count(), 8, "4 validates, 1 persist and 3 adds");
    assert!(log.contains_sub(EventType::Persist, floor, SubShapeId::EMPTY, body, kept));
    for &id in ids.iter().filter(|&&id| id != kept) {
        assert!(log.contains_sub(EventType::Add, floor, SubShapeId::EMPTY, body, id));
    }
    log.clear();

    c.w.set_use_manifold_reduction(body, true);
    c.simulate_single_step();
    assert_eq!(log.count(), 8, "4 validates, 1 persist and 3 removes");
    assert!(log.contains_sub(EventType::Persist, floor, SubShapeId::EMPTY, body, kept));
    for &id in ids.iter().filter(|&&id| id != kept) {
        assert!(log.contains_sub(EventType::Remove, floor, SubShapeId::EMPTY, body, id));
    }
}

/// Predicts the response in `on_contact_added` with the settings it applies.
struct PredictingListener {
    inv_mass_scale1: f32,
    linear_surface_velocity: Vec3A,
    angular_surface_velocity: Vec3A,
    result: Mutex<Option<CollisionEstimationResult>>,
}

impl ContactListener for PredictingListener {
    fn on_contact_added(&self, b1: &Body, b2: &Body, m: &ContactManifold, s: &mut ContactSettings) {
        s.relative_linear_surface_velocity = self.linear_surface_velocity;
        s.relative_angular_surface_velocity = self.angular_surface_velocity;
        s.inv_mass_scale1 = self.inv_mass_scale1;
        s.inv_inertia_scale1 = self.inv_mass_scale1;
        *self.result.lock().unwrap() = Some(estimate_collision_response(b1, b2, m, s, 1.0, 10));
    }
}

#[test]
fn the_collision_response_estimate_matches_the_simulation() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let half1 = Vec3A::new(0.1, 1.0, 2.0);
    let half2 = Vec3A::new(0.2, 3.0, 4.0);
    let base = Vec3A::new(1.0, 2.0, 3.0);
    for mt in [
        MotionType::Static,
        MotionType::Kinematic,
        MotionType::Dynamic,
    ] {
        for restitution in [0.0, 0.3, 1.0] {
            for friction in [0.0, 0.3, 1.0] {
                for y in [0.0, 0.5, half2.y] {
                    for z in [0.0, 0.5, half2.z] {
                        for w in [0.0, -1.0, 1.0] {
                            for inv_m1 in [1.0, 2.0] {
                                for lsv in [Vec3A::ZERO, Vec3A::new(2.0, 2.5, 3.0)] {
                                    for asv in [Vec3A::ZERO, Vec3A::new(2.5, 3.0, 3.5)] {
                                        let listener = Arc::new(PredictingListener {
                                            inv_mass_scale1: inv_m1,
                                            linear_surface_velocity: lsv,
                                            angular_surface_velocity: asv,
                                            result: Mutex::new(None),
                                        });
                                        c.w.set_contact_listener(Some(listener.clone()));
                                        let b1 = c.create_box(
                                            base,
                                            Quat::IDENTITY,
                                            MotionType::Dynamic,
                                            layers::MOVING,
                                            half1,
                                        );
                                        let layer = if mt == MotionType::Static {
                                            layers::NON_MOVING
                                        } else {
                                            layers::MOVING
                                        };
                                        let p2 =
                                            base + Vec3A::new(half1.x + half2.x - 1.0e-4, y, z);
                                        let b2 = c.create_box(p2, Quat::IDENTITY, mt, layer, half2);
                                        for id in [b1, b2] {
                                            c.body_mut(id).set_friction(friction);
                                            c.body_mut(id).set_restitution(restitution);
                                        }
                                        c.body_mut(b1)
                                            .set_linear_velocity(Vec3A::new(1.0, 1.0, 0.0));
                                        c.body_mut(b1)
                                            .set_angular_velocity(Vec3A::new(0.0, w, 0.0));
                                        if mt != MotionType::Static {
                                            c.body_mut(b2)
                                                .set_linear_velocity(Vec3A::new(-1.0, 0.0, 0.0));
                                        }
                                        c.simulate_single_step();
                                        let r =
                                            listener.result.lock().unwrap().expect("contact added");
                                        assert_vec_approx(
                                            r.linear_velocity1,
                                            c.velocity(b1),
                                            1.0e-6,
                                        );
                                        assert_vec_approx(
                                            r.angular_velocity1,
                                            c.body(b1).angular_velocity(),
                                            1.0e-6,
                                        );
                                        assert_vec_approx(
                                            r.linear_velocity2,
                                            c.velocity(b2),
                                            1.0e-6,
                                        );
                                        assert_vec_approx(
                                            r.angular_velocity2,
                                            c.body(b2).angular_velocity(),
                                            1.0e-6,
                                        );
                                        c.w.remove_bodies(&[b2, b1]);
                                        c.w.destroy_bodies(&[b2, b1]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Keeps the compound's user-data-1 sphere off the platform.
struct PlatformFilter {
    platform: Mutex<BodyId>,
    compound: Mutex<BodyId>,
}

impl SimShapeFilter for PlatformFilter {
    fn should_collide(
        &self,
        b1: &Body,
        s1: &dyn Shape,
        _: SubShapeId,
        b2: &Body,
        s2: &dyn Shape,
        _: SubShapeId,
    ) -> bool {
        let (platform, compound) = (
            *self.platform.lock().unwrap(),
            *self.compound.lock().unwrap(),
        );
        if b1.id() == platform && b2.id() == compound {
            s2.user_data() != 1
        } else if b1.id() == compound && b2.id() == platform {
            s1.user_data() != 1
        } else {
            true
        }
    }
}

#[test]
fn the_simulation_shape_filter_lets_one_sphere_pass_the_platform() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let filter = Arc::new(PlatformFilter {
        platform: Mutex::new(BodyId::INVALID),
        compound: Mutex::new(BodyId::INVALID),
    });
    c.w.set_sim_shape_filter(Some(filter.clone()));
    let floor = c.create_floor();
    let platform = c.create_body(
        &BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::new(10.0, 0.5, 10.0), 0.05)),
            to_rvec3(Vec3A::new(0.0, 3.5, 0.0)),
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    *filter.platform.lock().unwrap() = platform;

    let mut sphere = SphereShape::new(0.5);
    sphere.set_user_data(1);
    let mut settings = StaticCompoundShapeSettings::new();
    settings.0.add_shape(
        Vec3A::new(0.0, -2.0, 0.0),
        Quat::IDENTITY,
        Arc::new(sphere) as ShapeRef,
        0,
    );
    settings.0.add_shape(
        Vec3A::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        Arc::new(SphereShape::new(0.5)) as ShapeRef,
        0,
    );
    let compound = Arc::new(StaticCompoundShape::new(&settings).unwrap());
    let sphere_id = compound
        .sub_shape_id_from_index(0, SubShapeIdCreator::new())
        .id();
    let sphere2_id = compound
        .sub_shape_id_from_index(1, SubShapeIdCreator::new())
        .id();
    let body = c.create_body(
        &BodyCreationSettings::new(
            compound,
            to_rvec3(Vec3A::new(0.0, 7.0, 0.0)),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        ),
        Activation::Activate,
    );
    *filter.compound.lock().unwrap() = body;

    c.simulate(2.0);
    assert_vec_approx(
        c.position(body),
        Vec3A::new(0.0, 2.5, 0.0),
        1.01 * c.w.settings().penetration_slop,
    );
    assert_quat_approx(c.body(body).rotation(), Quat::IDENTITY, 1.0e-6);
    let empty = SubShapeId::EMPTY;
    assert!(log.contains_sub(EventType::Add, platform, empty, body, sphere2_id));
    assert!(!log.contains_sub(EventType::Add, platform, empty, body, sphere_id));
    assert!(log.contains_sub(EventType::Add, floor, empty, body, sphere_id));
    assert!(!log.contains_sub(EventType::Add, floor, empty, body, sphere2_id));
}

/// Reports only the deepest hit of a body pair.
#[allow(clippy::too_many_arguments)]
fn collide_deepest_hit_only(
    b1: &Body,
    b2: &Body,
    t1: &Affine3A,
    t2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    let mut closest = ClosestHitCollector::new();
    collide_shape_vs_shape(
        &**b1.shape(),
        &**b2.shape(),
        Vec3A::ONE,
        Vec3A::ONE,
        t1,
        t2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        &mut closest,
        filter,
    );
    if let Some(hit) = closest.hit {
        collector.add_hit(&hit);
    }
}

#[test]
fn the_body_vs_body_collision_can_be_replaced() {
    for deepest_only in [false, true] {
        let mut c = Ctx::default();
        let log = log_contacts(&mut c.w);
        // A floor of 21 x 21 small boxes, 2 m apart; the sensor covers 11 x 11 of them.
        let mut settings = StaticCompoundShapeSettings::new();
        let small: ShapeRef = Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05));
        for x in -10..=10 {
            for z in -10..=10 {
                settings.0.add_shape(
                    Vec3A::new(x as f32 * 2.0, 0.0, z as f32 * 2.0),
                    Quat::IDENTITY,
                    small.clone(),
                    0,
                );
            }
        }
        let floor = c.create_body(
            &BodyCreationSettings::new(
                Arc::new(StaticCompoundShape::new(&settings).unwrap()),
                RVec3::ZERO,
                Quat::IDENTITY,
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );
        let mut s = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::splat(10.99), 0.05)),
            to_rvec3(Vec3A::new(0.0, 5.0, 0.0)),
            Quat::IDENTITY,
            MotionType::Kinematic,
            layers::MOVING,
        );
        s.is_sensor = true;
        s.collide_kinematic_vs_non_dynamic = true;
        s.use_manifold_reduction = false;
        let sensor = c.create_body(&s, Activation::Activate);
        if deepest_only {
            c.w.set_sim_collide_body_vs_body(collide_deepest_hit_only);
        }
        c.simulate_single_step();
        let count = log
            .entries()
            .iter()
            .filter(|e| e.kind == EventType::Add && e.body1 == floor && e.body2 == sensor)
            .count();
        assert_eq!(count, if deepest_only { 1 } else { 11 * 11 });
    }
}

#[test]
fn friction_and_restitution_combine_through_replaceable_functions() {
    fn friction_sum(b1: &Body, _: SubShapeId, b2: &Body, _: SubShapeId) -> f32 {
        b1.friction() + b2.friction()
    }
    let mut c = Ctx::default();
    let floor = c.create_floor();
    c.body_mut(floor).set_friction(0.0);
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        to_rvec3(Vec3A::new(0.0, 0.999, 0.0)),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.friction = 0.5;
    s.linear_velocity = Vec3A::new(5.0, 0.0, 0.0);
    s.linear_damping = 0.0;
    let bx = c.create_body(&s, Activation::Activate);
    // Geometric mean with a frictionless floor: slides freely.
    c.simulate(0.5);
    assert_approx(c.velocity(bx).x, 5.0, 1.0e-3);
    c.w.set_combine_friction(friction_sum);
    c.simulate(0.5);
    assert!(
        c.velocity(bx).x < 5.0 - 0.5 * 9.81 * 0.4,
        "now friction 0.5 applies"
    );
}

#[test]
fn stepping_after_warm_up_does_not_grow_the_step_buffers() {
    let mut c = Ctx::default();
    // Awake bodies, so the later steps do the same work as the warm-up ones.
    let mut settings = *c.w.settings();
    settings.allow_sleeping = false;
    c.w.set_settings(settings);
    c.create_floor();
    for i in 0..5 {
        c.create_box(
            Vec3A::new(0.0, 1.0 + 2.0 * i as f32, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::ONE,
        );
    }
    c.simulate(1.0);
    let capacities = |c: &Ctx| (c.w.buffers.capacities(), c.w.contacts.capacities());
    let before = capacities(&c);
    c.simulate(1.0);
    assert_eq!(capacities(&c), before);
}

#[test]
fn the_world_space_inverse_inertia_masks_locked_axes() {
    let mut c = Ctx::default();
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(0.3, 0.5, 0.7), 0.05)),
        RVec3::ZERO,
        Quat::from_axis_angle(glam::Vec3::Z, 0.25 * PI),
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.allowed_dofs = AllowedDofs::PLANE_2D;
    let id = c.create_body(&s, Activation::Activate);
    let inv = c.body(id).inverse_inertia();
    let only_z = Mat3A::from_cols(Vec3A::ZERO, Vec3A::ZERO, Vec3A::new(0.0, 0.0, inv.z_axis.z));
    assert!(inv.abs_diff_eq(only_z, 1.0e-9));
}
