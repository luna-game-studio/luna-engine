//! Continuous collision detection of linear cast bodies.

use super::*;
use crate::collision::tests::active_edges::{flat_height_field, flat_mesh, flat_mesh_settings};
use crate::settings::PhysicsSettings;
use crate::shape::{OffsetCenterOfMassShapeSettings, ScaledShape, ShapeSettings};
use crate::test_util::{assert_approx, assert_vec_approx};

const BOX_EXTENT: f32 = 0.5;
const FREQUENCY: f32 = 60.0;
/// Two meters per step: enough to pass through a box in one step.
const VELOCITY: Vec3A = Vec3A::new(2.0 * FREQUENCY, 0.0, 0.0);
const POS1: Vec3A = Vec3A::new(-1.0, 0.0, 0.0);
const POS2: Vec3A = Vec3A::new(1.0, 0.0, 0.0);

fn ctx() -> Ctx {
    let mut c = Ctx::new(1.0 / FREQUENCY, 1);
    c.zero_gravity();
    c
}

fn create_box(
    c: &mut Ctx,
    position: Vec3A,
    quality: MotionQuality,
    activation: Activation,
) -> BodyId {
    c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::splat(BOX_EXTENT), 0.05)),
        position,
        Quat::IDENTITY,
        MotionType::Dynamic,
        quality,
        layers::MOVING,
        activation,
    )
}

#[track_caller]
fn assert_moving(c: &Ctx, id: BodyId, position: Vec3A, velocity: Vec3A, tolerance: f32) {
    assert_vec_approx(c.position(id), position, tolerance);
    assert_vec_approx(c.velocity(id), velocity, 1.0e-4);
    assert_vec_approx(c.body(id).angular_velocity(), Vec3A::ZERO, 1.0e-4);
}

#[test]
fn fast_discrete_boxes_tunnel_through_each_other() {
    let mut c = ctx();
    let log = log_contacts(&mut c.w);
    let box1 = create_box(&mut c, POS1, MotionQuality::Discrete, Activation::Activate);
    c.body_mut(box1).set_linear_velocity(VELOCITY);
    // Linear casts are triggered relative to the inner radius.
    assert_approx(c.body(box1).shape().inner_radius(), BOX_EXTENT, 1.0e-6);
    let box2 = create_box(&mut c, POS2, MotionQuality::Discrete, Activation::Activate);
    c.body_mut(box2).set_linear_velocity(-VELOCITY);

    c.simulate_single_step();
    assert_eq!(log.count(), 0);
    assert_moving(&c, box1, POS1 + VELOCITY / FREQUENCY, VELOCITY, 1.0e-6);
    assert_moving(&c, box2, POS2 - VELOCITY / FREQUENCY, -VELOCITY, 1.0e-6);
}

#[test]
fn two_elastic_linear_cast_boxes_bounce_off_each_other() {
    let mut c = ctx();
    let slop = c.w.settings().penetration_slop;
    let log = log_contacts(&mut c.w);
    let box1 = create_box(
        &mut c,
        POS1,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box1).set_linear_velocity(VELOCITY);
    c.body_mut(box1).set_restitution(1.0);
    let box2 = create_box(
        &mut c,
        POS2,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box2).set_linear_velocity(-VELOCITY);
    c.body_mut(box2).set_restitution(1.0);
    let (at1, at2) = (
        Vec3A::new(-BOX_EXTENT, 0.0, 0.0),
        Vec3A::new(BOX_EXTENT, 0.0, 0.0),
    );

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, box1, box2));
    assert!(log.contains(EventType::Add, box1, box2));
    assert_moving(&c, box1, at1, -VELOCITY, slop);
    assert_moving(&c, box2, at2, VELOCITY, slop);
    log.clear();

    // They started the step touching: the contact persists.
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, box1, box2));
    assert!(log.contains(EventType::Persist, box1, box2));
    assert_moving(&c, box1, at1 - VELOCITY / FREQUENCY, -VELOCITY, slop);
    assert_moving(&c, box2, at2 + VELOCITY / FREQUENCY, VELOCITY, slop);
    log.clear();

    c.simulate_single_step();
    assert_eq!(log.count(), 1);
    assert!(log.contains(EventType::Remove, box1, box2));
    assert_moving(&c, box1, at1 - 2.0 * VELOCITY / FREQUENCY, -VELOCITY, slop);
    assert_moving(&c, box2, at2 + 2.0 * VELOCITY / FREQUENCY, VELOCITY, slop);
}

#[test]
fn two_inelastic_linear_cast_boxes_stop_against_each_other() {
    let mut c = ctx();
    let slop = c.w.settings().penetration_slop;
    let log = log_contacts(&mut c.w);
    let box1 = create_box(
        &mut c,
        POS1,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box1).set_linear_velocity(VELOCITY);
    let box2 = create_box(
        &mut c,
        POS2,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box2).set_linear_velocity(-VELOCITY);
    let (at1, at2) = (
        Vec3A::new(-BOX_EXTENT, 0.0, 0.0),
        Vec3A::new(BOX_EXTENT, 0.0, 0.0),
    );

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, box1, box2));
    assert!(log.contains(EventType::Add, box1, box2));
    assert_moving(&c, box1, at1, Vec3A::ZERO, slop);
    assert_moving(&c, box2, at2, Vec3A::ZERO, slop);

    for i in 0..10 {
        log.clear();
        c.simulate_single_step();
        // Only the first step validates; after that the contact cache is used.
        assert_eq!(log.count(), if i == 0 { 2 } else { 1 });
        if i == 0 {
            assert!(log.contains(EventType::Validate, box1, box2));
        }
        assert!(log.contains(EventType::Persist, box1, box2));
        assert_moving(&c, box1, at1, Vec3A::ZERO, slop);
        assert_moving(&c, box2, at2, Vec3A::ZERO, slop);
    }
}

#[test]
fn a_linear_cast_box_wakes_the_sleeping_box_it_hits() {
    for quality2 in [MotionQuality::LinearCast, MotionQuality::Discrete] {
        let mut c = ctx();
        let slop = c.w.settings().penetration_slop;
        let log = log_contacts(&mut c.w);
        let activations = log_activations(&mut c.w);
        let box1 = create_box(
            &mut c,
            POS1,
            MotionQuality::LinearCast,
            Activation::Activate,
        );
        c.body_mut(box1).set_linear_velocity(VELOCITY);
        let box2 = create_box(&mut c, POS2, quality2, Activation::DontActivate);
        assert!(!c.w.is_active(box2));

        // Box 2 is woken and given velocity, but does not move this step.
        c.simulate_single_step();
        assert_eq!(log.count(), 2);
        assert!(log.contains(EventType::Validate, box1, box2));
        assert!(log.contains(EventType::Add, box1, box2));
        let v = 0.5 * VELOCITY;
        let touching = POS2 - Vec3A::new(2.0 * BOX_EXTENT, 0.0, 0.0);
        assert_moving(&c, box1, touching, v, slop);
        assert_moving(&c, box2, POS2, v, 1.0e-6);
        assert!(c.w.is_active(box2));
        assert!(activations.contains(ActivationEvent::Activated(box2)));
        log.clear();

        c.simulate_single_step();
        assert_eq!(log.count(), 2);
        assert!(log.contains(EventType::Validate, box1, box2));
        assert!(log.contains(EventType::Persist, box1, box2));
        assert_moving(&c, box1, touching + v / FREQUENCY, v, slop);
        assert_moving(&c, box2, POS2 + v / FREQUENCY, v, 1.0e-6);
    }
}

#[test]
fn an_elastic_frictionless_linear_cast_box_hitting_at_an_angle_keeps_its_sideways_velocity() {
    let offset = Vec3A::new(1.0, 0.0, -2.0);
    let velocity = -FREQUENCY * 2.0 * offset;
    let mut c = ctx();
    let slop = c.w.settings().penetration_slop;
    let log = log_contacts(&mut c.w);
    let activations = log_activations(&mut c.w);
    // Box 1 hits the center of a face of box 2.
    let box1 = create_box(
        &mut c,
        Vec3A::new(2.0 * BOX_EXTENT, 0.0, 0.0) + offset,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    let b = c.body_mut(box1);
    b.set_linear_velocity(velocity);
    b.set_restitution(1.0);
    b.set_friction(0.0);
    let box2 = create_box(
        &mut c,
        Vec3A::ZERO,
        MotionQuality::Discrete,
        Activation::DontActivate,
    );
    c.body_mut(box2).set_restitution(1.0);
    c.body_mut(box2).set_friction(0.0);

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, box1, box2));
    assert!(log.contains(EventType::Add, box1, box2));
    // Box 2 takes over the x velocity, box 1 keeps only its z velocity. The slop applies along
    // x, while box 1 moves twice as fast along z: sqrt(1^2 + 2^2) ~ 2.3.
    assert_vec_approx(
        c.position(box1),
        Vec3A::new(2.0 * BOX_EXTENT, 0.0, 0.0),
        2.3 * slop,
    );
    assert_vec_approx(c.velocity(box1), Vec3A::new(0.0, 0.0, velocity.z), 1.0e-4);
    assert_vec_approx(c.body(box1).angular_velocity(), Vec3A::ZERO, 2.0e-4);
    assert_vec_approx(c.position(box2), Vec3A::ZERO, 1.0e-6);
    assert_vec_approx(c.velocity(box2), Vec3A::new(velocity.x, 0.0, 0.0), 1.0e-4);
    assert_vec_approx(c.body(box2).angular_velocity(), Vec3A::ZERO, 2.0e-4);
    assert!(c.w.is_active(box2));
    assert!(activations.contains(ActivationEvent::Activated(box2)));
}

#[test]
fn a_linear_cast_box_misses_a_fast_discrete_box_that_already_moved_past() {
    let mut c = ctx();
    let log = log_contacts(&mut c.w);
    let box1 = create_box(
        &mut c,
        POS1,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box1).set_linear_velocity(VELOCITY);
    let box2 = create_box(&mut c, POS2, MotionQuality::Discrete, Activation::Activate);
    c.body_mut(box2).set_linear_velocity(-VELOCITY);

    c.simulate_single_step();
    assert_eq!(log.count(), 0);
    assert_moving(&c, box1, POS1 + VELOCITY / FREQUENCY, VELOCITY, 1.0e-6);
    assert_moving(&c, box2, POS2 - VELOCITY / FREQUENCY, -VELOCITY, 1.0e-6);
}

#[test]
fn a_linear_cast_box_hits_a_slow_discrete_box_where_it_moved_to() {
    let mut c = ctx();
    let slop = c.w.settings().penetration_slop;
    let log = log_contacts(&mut c.w);
    let box1 = create_box(
        &mut c,
        POS1,
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box1).set_linear_velocity(VELOCITY);
    // 0.1 m per step.
    let velocity2 = Vec3A::new(-0.1 * FREQUENCY, 0.0, 0.0);
    let box2 = create_box(&mut c, POS2, MotionQuality::Discrete, Activation::Activate);
    c.body_mut(box2).set_linear_velocity(velocity2);

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, box1, box2));
    assert!(log.contains(EventType::Add, box1, box2));
    let pos2 = POS2 + velocity2 / FREQUENCY;
    let v = 0.5 * (VELOCITY + velocity2);
    assert_moving(
        &c,
        box1,
        pos2 - Vec3A::new(2.0 * BOX_EXTENT, 0.0, 0.0),
        v,
        slop,
    );
    assert_moving(&c, box2, pos2, v, 1.0e-5);
}

#[test]
fn linear_cast_boxes_hitting_many_sleeping_boxes_wake_all_of_them() {
    let mut c = ctx();
    let log = log_contacts(&mut c.w);
    let mut sleeping = Vec::new();
    for i in 0..65 {
        let offset = Vec3A::new(0.0, 0.0, 2.0 * i as f32);
        let box1 = create_box(
            &mut c,
            POS1 + offset,
            MotionQuality::LinearCast,
            Activation::Activate,
        );
        c.body_mut(box1).set_linear_velocity(VELOCITY);
        let box2 = create_box(
            &mut c,
            POS2 + offset,
            MotionQuality::Discrete,
            Activation::DontActivate,
        );
        sleeping.push(box2);
    }
    // Hits the first of them from the other side later in the step, once it is awake.
    let box3 = create_box(
        &mut c,
        POS2 + Vec3A::new(2.5, 0.0, 0.0),
        MotionQuality::LinearCast,
        Activation::Activate,
    );
    c.body_mut(box3).set_linear_velocity(-VELOCITY);

    c.simulate_single_step();
    assert!(sleeping.iter().all(|&id| c.w.is_active(id)));
    assert!(log.contains(EventType::Add, box3, sleeping[0]));
    let v = -0.25 * VELOCITY;
    assert_vec_approx(c.velocity(box3), v, 1.0e-4);
    assert_vec_approx(c.velocity(sleeping[0]), v, 1.0e-4);
}

#[test]
fn a_linear_cast_body_with_an_offset_center_of_mass_lands_on_the_floor() {
    for com_offset in [Vec3A::ZERO, Vec3A::new(0.0, 3.0, 0.0)] {
        let mut c = Ctx::default();
        c.zero_gravity();
        // 0.1 m thick floor and panel.
        let half_height = 0.05;
        c.create_body(
            &BodyCreationSettings::new(
                Arc::new(BoxShape::new(Vec3A::new(50.0, half_height, 50.0), 0.05)),
                RVec3::ZERO,
                Quat::IDENTITY,
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );
        let panel = OffsetCenterOfMassShapeSettings::new(
            com_offset,
            Arc::new(BoxShape::new(Vec3A::new(2.0, half_height, 2.0), 0.05)) as ShapeRef,
        )
        .create()
        .unwrap();
        let mut s = BodyCreationSettings::new(
            panel,
            RVec3::new(0.0, 0.5, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        s.motion_quality = MotionQuality::LinearCast;
        // 1 m per step.
        s.linear_velocity = Vec3A::new(0.0, -60.0, 0.0);
        let id = c.create_body(&s, Activation::Activate);

        c.simulate_single_step();
        // On the floor, not through it.
        let max_penetration = c.w.settings().linear_cast_max_penetration;
        assert_vec_approx(
            c.position(id),
            Vec3A::new(
                0.0,
                half_height + half_height * (1.0 - max_penetration),
                0.0,
            ),
            1.0e-6,
        );
    }
}

fn frictionless_floor(c: &mut Ctx, shape: ShapeRef, check_active_edges: bool) {
    c.w.set_settings(PhysicsSettings {
        check_active_edges,
        ..Default::default()
    });
    let floor = c.create_body(
        &BodyCreationSettings::new(
            shape,
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    c.body_mut(floor).set_friction(0.0);
}

fn small_sliding_box(c: &mut Ctx, p: Vec3A, v: Vec3A, quality: MotionQuality) -> BodyId {
    let id = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::splat(0.1), 0.05)),
        p,
        Quat::IDENTITY,
        MotionType::Dynamic,
        quality,
        layers::MOVING,
        Activation::Activate,
    );
    let b = c.body_mut(id);
    b.set_linear_velocity(v);
    b.set_friction(0.0);
    id
}

fn flat_floors() -> Vec<ShapeRef> {
    let mut floors = Vec::new();
    for shape in [flat_mesh(), flat_height_field()] {
        floors.push(Arc::new(ScaledShape::new(shape.clone(), Vec3A::new(-1.0, 1.0, 1.0))) as _);
        floors.push(shape);
    }
    floors
}

#[test]
fn a_box_slides_over_internal_edges_only_when_active_edges_are_checked() {
    for floor in flat_floors() {
        for check_active_edges in [false, true] {
            let mut c = Ctx::default();
            let slop = c.w.settings().penetration_slop;
            frictionless_floor(&mut c, floor.clone(), check_active_edges);
            let start = Vec3A::new(-3.0, 0.1 - slop, 0.0);
            let v = Vec3A::new(3.0, 0.0, 0.0);
            let id = small_sliding_box(&mut c, start, v, MotionQuality::Discrete);

            c.simulate(2.0);
            let expected = start + 2.0 * v;
            if check_active_edges {
                assert_vec_approx(c.position(id), expected, 1.0e-3);
                assert_vec_approx(c.velocity(id), v, 2.0e-3);
            } else {
                // Stopped by an internal edge.
                assert!(c.position(id).x < expected.x - 1.0);
            }
        }
    }
}

#[test]
fn a_linear_cast_box_sweeps_over_internal_edges_only_when_active_edges_are_checked() {
    for floor in flat_floors() {
        for check_active_edges in [false, true] {
            let mut c = Ctx::default();
            let slop = c.w.settings().penetration_slop;
            frictionless_floor(&mut c, floor.clone(), check_active_edges);
            c.zero_gravity();
            // Ends half a slop below the floor, which does not stop it; the downward velocity
            // keeps the floor's faces from being culled as back faces.
            let start = Vec3A::new(-3.0, 0.1 + slop, 0.0);
            let v = Vec3A::new(6.0 * 60.0, -1.5 * slop * 60.0, 0.0);
            let id = small_sliding_box(&mut c, start, v, MotionQuality::LinearCast);

            c.simulate_single_step();
            let expected = start + v / 60.0;
            if check_active_edges {
                assert_vec_approx(c.position(id), expected, 1.0e-4);
                assert_vec_approx(c.velocity(id), v, 1.0e-4);
            } else {
                assert!(c.position(id).x < expected.x - 1.0);
            }
        }
    }
}

#[test]
fn enhanced_internal_edge_removal_lets_a_box_slide_over_a_mesh_whose_edges_are_all_active() {
    for enhanced in [false, true] {
        let mut c = Ctx::default();
        let slop = c.w.settings().penetration_slop;
        let mut mesh = flat_mesh_settings();
        mesh.active_edge_cos_threshold_angle = -1.0;
        frictionless_floor(&mut c, mesh.create().unwrap(), true);
        let start = Vec3A::new(-3.0, 0.1 - slop, 0.0);
        let v = Vec3A::new(3.0, 0.0, 0.0);
        let id = small_sliding_box(&mut c, start, v, MotionQuality::Discrete);
        c.body_mut(id).set_enhanced_internal_edge_removal(enhanced);

        c.simulate(2.0);
        let expected = start + 2.0 * v;
        if enhanced {
            // Close to an undisturbed slide, like the reference engine, which ends at
            // (2.999228, 0.080606, 0.000277) moving at 2.997869 m/s.
            assert_vec_approx(c.position(id), expected, 2.0e-3);
            assert_vec_approx(c.velocity(id), v, 3.0e-3);
        } else {
            // Every edge between the triangles stops it.
            assert!(c.position(id).x < expected.x - 1.0);
        }
    }
}
