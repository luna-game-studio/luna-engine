//! The reference engine's virtual character tests: same scenarios, same expected values.

use std::sync::Arc;

use super::{EventType, TestCharacter};
use crate::body::{Activation, BodyCreationSettings, MotionType};
use crate::character::GroundState;
use crate::geometry::{IndexedTriangle, Triangle};
use crate::layers::tests::layers;
use crate::math::{PI, Quat, Vec3, Vec3A, cos, sin, to_rvec3};
use crate::shape::{BoxShape, MeshShapeSettings, ShapeSettings};
use crate::step::tests::Ctx;
use crate::test_util::{assert_approx, assert_vec_approx};

/// Tolerance of an exact comparison in the reference tests.
const EXACT: f32 = 1.0e-6;

fn degrees(d: f32) -> f32 {
    d * PI / 180.0
}

#[test]
fn falling_and_jumping() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 2.0, 0.0));
    character.create(&mut c);

    // Still in the air after 1 step.
    character.step(&mut c);
    assert_eq!(character.ground_state(), GroundState::InAir);

    // On the floor after a while.
    character.simulate(&mut c, 1.0);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_vec_approx(character.position(), Vec3A::ZERO, EXACT);
    assert_vec_approx(character.effective_velocity, Vec3A::ZERO, EXACT);

    // Jump.
    character.jump_speed = 1.0;
    character.step(&mut c);
    let velocity = Vec3A::new(0.0, 1.0 + c.dt * c.w.gravity().y, 0.0);
    assert_vec_approx(character.position(), velocity * c.dt, EXACT);
    assert_vec_approx(character.effective_velocity, velocity, EXACT);
    assert_eq!(character.ground_state(), GroundState::InAir);

    // Back on the floor.
    character.simulate(&mut c, 1.0);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_vec_approx(character.position(), Vec3A::ZERO, EXACT);
    assert_vec_approx(character.effective_velocity, Vec3A::ZERO, EXACT);
}

#[test]
fn moving_on_slope() {
    const FLOOR_HALF_HEIGHT: f32 = 1.0;
    const MOVEMENT_TIME: f32 = 1.5;
    let mut slope_angle = degrees(5.0);
    while slope_angle < degrees(85.0) {
        let mut c = Ctx::default();
        let slope_rotation = Quat::from_axis_angle(Vec3::Z, slope_angle);
        c.create_box(
            Vec3A::ZERO,
            slope_rotation,
            MotionType::Static,
            layers::NON_MOVING,
            Vec3A::new(100.0, FLOOR_HALF_HEIGHT, 100.0),
        );

        // Touching the slope.
        let mut character = TestCharacter::new();
        let radius_and_padding = character.radius_standing + character.settings.character_padding;
        character.initial_position = to_rvec3(Vec3A::new(
            0.0,
            (radius_and_padding + FLOOR_HALF_HEIGHT) / cos(slope_angle) - radius_and_padding,
            0.0,
        ));
        character.create(&mut c);

        let too_steep = slope_angle > character.settings.base.max_slope_angle;
        let expected_ground_state = if too_steep {
            GroundState::OnSteepGround
        } else {
            GroundState::OnGround
        };
        let gravity = c.w.gravity();
        let time_step = c.dt;
        let slope_normal = slope_rotation * Vec3A::Y;

        // After 1 step: one frame of gravity without the part into the slope.
        let mut position_after_1_step = crate::math::to_vec3a(character.initial_position);
        if too_steep {
            let mut velocity = gravity * time_step;
            velocity -= velocity.dot(slope_normal) * slope_normal;
            position_after_1_step += velocity * time_step;
        }
        character.step(&mut c);
        assert_eq!(
            character.ground_state(),
            expected_ground_state,
            "angle {slope_angle}"
        );
        assert_vec_approx(character.position(), position_after_1_step, 1.0e-5);

        // Start from rest to keep the expected value simple.
        character.ch_mut().set_linear_velocity(Vec3A::ZERO);
        let start = character.position();
        character.horizontal_speed = Vec3A::new(2.0, 0.0, 0.0);
        character.simulate(&mut c, MOVEMENT_TIME);
        assert_eq!(
            character.ground_state(),
            expected_ground_state,
            "angle {slope_angle}"
        );
        let translation = character.position() - start;

        let mut expected_translation = if too_steep {
            // Falling: Euler integration.
            let mut velocity = Vec3A::ZERO;
            let mut translation = Vec3A::ZERO;
            for _ in 0..(MOVEMENT_TIME / time_step).round() as u32 {
                velocity += gravity * time_step;
                translation += velocity * time_step;
            }
            translation
        } else {
            // Every frame adds dt * gravity, which the next update resets.
            (character.horizontal_speed + gravity * time_step) * MOVEMENT_TIME
        };
        // No movement into the slope.
        expected_translation -= expected_translation.dot(slope_normal) * slope_normal;
        assert_vec_approx(translation, expected_translation, 1.0e-4);

        slope_angle += degrees(10.0);
    }
}

#[test]
fn stick_to_floor() {
    const FLOOR_HALF_HEIGHT: f32 = 1.0;
    let slope_angle = degrees(45.0);
    const MOVEMENT_TIME: f32 = 1.5;
    for stick in [true, false] {
        let mut c = Ctx::default();
        let slope_rotation = Quat::from_axis_angle(Vec3::Z, slope_angle);
        let floor = c.create_box(
            Vec3A::ZERO,
            slope_rotation,
            MotionType::Static,
            layers::NON_MOVING,
            Vec3A::new(100.0, FLOOR_HALF_HEIGHT, 100.0),
        );

        let mut character = TestCharacter::new();
        let radius_and_padding = character.radius_standing + character.settings.character_padding;
        character.initial_position = to_rvec3(Vec3A::new(
            0.0,
            (radius_and_padding + FLOOR_HALF_HEIGHT) / cos(slope_angle) - radius_and_padding,
            0.0,
        ));
        character.update_settings.stick_to_floor_step_down = if stick {
            Vec3A::new(0.0, -0.5, 0.0)
        } else {
            Vec3A::ZERO
        };
        character.create(&mut c);
        let id = character.ch().id();
        let log = character.listener.clone();

        character.step(&mut c);
        assert_eq!(character.ground_state(), GroundState::OnGround);
        assert_eq!(log.entry_count(), 2);
        assert!(log.contains(EventType::ValidateBody, id, floor));
        assert!(log.contains(EventType::AddBody, id, floor));
        log.clear();

        character.ch_mut().set_linear_velocity(Vec3A::ZERO);
        let start = character.position();
        let time_step = c.dt;
        let num_steps = (MOVEMENT_TIME / time_step).round() as u32;
        for _ in 0..num_steps {
            // Down the slope, faster than gravity can keep the character on it.
            character.horizontal_speed = Vec3A::new(-10.0, 0.0, 0.0);
            character.step(&mut c);
            if stick {
                assert_eq!(character.ground_state(), GroundState::OnGround);
                assert_eq!(log.entry_count(), 2);
                assert!(log.contains(EventType::ValidateBody, id, floor));
                assert!(log.contains(EventType::PersistBody, id, floor));
                log.clear();
            } else {
                assert_eq!(character.ground_state(), GroundState::InAir);
                assert_eq!(log.entry_count(), 1);
                assert!(log.contains(EventType::RemoveBody, id, floor));
            }
        }

        let translation = character.position() - start;
        let expected_translation = if stick {
            // Follows the slope exactly.
            let mut t = character.horizontal_speed * MOVEMENT_TIME;
            t.y = t.x * slope_angle.tan();
            t
        } else {
            let mut velocity = character.horizontal_speed;
            let mut t = Vec3A::ZERO;
            for _ in 0..num_steps {
                velocity += c.w.gravity() * time_step;
                t += velocity * time_step;
            }
            t
        };
        assert_vec_approx(translation, expected_translation, 1.0e-4);
    }
}

fn stairs_mesh() -> BodyCreationSettings {
    const STEP_HEIGHT: f32 = 0.3;
    let mut triangles = Vec::new();
    for i in 0..10 {
        let base = Vec3::new(0.0, STEP_HEIGHT * i as f32, STEP_HEIGHT * i as f32);
        let b1 = base + Vec3::new(2.0, 0.0, 0.0);
        let s1 = b1 + Vec3::new(0.0, STEP_HEIGHT, 0.0);
        let p1 = s1 + Vec3::new(0.0, 0.0, STEP_HEIGHT);
        let width = Vec3::new(-4.0, 0.0, 0.0);
        let (b2, s2, p2) = (b1 + width, s1 + width, p1 + width);
        triangles.push(Triangle::new(s1, b1, s2));
        triangles.push(Triangle::new(b1, b2, s2));
        triangles.push(Triangle::new(s1, p2, p1));
        triangles.push(Triangle::new(s1, s2, p2));
    }
    let mesh = MeshShapeSettings::from_triangles(&triangles, vec![]);
    BodyCreationSettings::new(
        mesh.create().unwrap(),
        to_rvec3(Vec3A::ZERO),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    )
}

#[test]
fn walk_stairs() {
    const STEP_HEIGHT: f32 = 0.3;
    const NUM_STEPS: f32 = 10.0;
    let mesh_stairs = stairs_mesh();
    // Stair walking is sensitive to the time step.
    for frequency in [60.0, 120.0, 240.0, 360.0] {
        let time_step = 1.0 / frequency;
        let mut c = Ctx::new(time_step, 1);
        c.create_floor();
        c.create_body(&mesh_stairs, Activation::DontActivate);

        // In front of the stairs.
        let mut character = TestCharacter::new();
        character.initial_position = to_rvec3(Vec3A::new(0.0, 0.0, -2.0));
        character.update_settings.walk_stairs_step_up = Vec3A::ZERO;
        character.create(&mut c);

        // Without stair walking the character gets stuck at the first step.
        character.horizontal_speed = Vec3A::new(0.0, 0.0, 4.0);
        character.simulate(&mut c, 1.0);
        assert_eq!(character.ground_state(), GroundState::OnGround);
        let radius_and_padding = character.radius_standing + character.settings.character_padding;
        assert_vec_approx(
            character.position(),
            Vec3A::new(0.0, 0.0, -radius_and_padding),
            1.1e-2,
        );

        character.update_settings.walk_stairs_step_up = Vec3A::new(0.0, 0.4, 0.0);
        let movement_time =
            (NUM_STEPS * STEP_HEIGHT + radius_and_padding) / character.horizontal_speed.z;
        // Stair stepping slows down a little: add slack.
        let max_steps = (1.5 * (movement_time / time_step).round()) as u32;

        let mut last_position = character.position();
        let mut reached_goal = false;
        for _ in 0..max_steps {
            character.step(&mut c);
            assert_eq!(
                character.ground_state(),
                GroundState::OnGround,
                "{frequency} Hz"
            );
            let position = character.position();
            assert_approx(position.x, 0.0, EXACT);
            assert!(position.z > last_position.z, "always moving forward");
            assert!(
                position.z < NUM_STEPS * STEP_HEIGHT,
                "not beyond the stairs"
            );
            if position.y > NUM_STEPS * STEP_HEIGHT - 1.0e-3 {
                reached_goal = true;
                break;
            }
            last_position = position;
        }
        assert!(reached_goal, "{frequency} Hz");
    }
}

#[test]
fn rotating_platform() {
    const FLOOR_HALF_HEIGHT: f32 = 1.0;
    const FLOOR_HALF_WIDTH: f32 = 10.0;
    const CHARACTER_POSITION: f32 = 0.9 * FLOOR_HALF_WIDTH;
    const ANGULAR_VELOCITY: f32 = 2.0 * PI;
    let mut c = Ctx::default();
    let platform = c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Kinematic,
        layers::MOVING,
        Vec3A::new(FLOOR_HALF_WIDTH, FLOOR_HALF_HEIGHT, FLOOR_HALF_WIDTH),
    );
    c.body_mut(platform).set_allow_sleeping(false);

    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(CHARACTER_POSITION, FLOOR_HALF_HEIGHT, 0.0));
    character.create(&mut c);
    character.step(&mut c);
    assert_eq!(character.ground_state(), GroundState::OnGround);

    // A full turn per second.
    c.body_mut(platform)
        .set_angular_velocity(Vec3A::new(0.0, ANGULAR_VELOCITY, 0.0));
    let initial = crate::math::to_vec3a(character.initial_position);
    for t in 0..60 {
        character.step(&mut c);
        assert_eq!(character.ground_state(), GroundState::OnGround);
        // The ground velocity is updated at the end of a step, so the character follows the
        // platform one step behind.
        let rotation = Quat::from_axis_angle(Vec3::Y, t as f32 * c.dt * ANGULAR_VELOCITY);
        assert_vec_approx(character.position(), rotation * initial, 1.0e-4);
    }
}

#[test]
fn moving_platform_up() {
    const FLOOR_HALF_HEIGHT: f32 = 1.0;
    const FLOOR_HALF_WIDTH: f32 = 10.0;
    const LINEAR_VELOCITY: f32 = 0.5;
    let mut c = Ctx::default();
    let platform = c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Kinematic,
        layers::MOVING,
        Vec3A::new(FLOOR_HALF_WIDTH, FLOOR_HALF_HEIGHT, FLOOR_HALF_WIDTH),
    );
    c.body_mut(platform).set_allow_sleeping(false);

    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, FLOOR_HALF_HEIGHT, 0.0));
    character.create(&mut c);
    character.step(&mut c);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    let initial = crate::math::to_vec3a(character.initial_position);

    let follow = |c: &mut Ctx, character: &mut TestCharacter| {
        for _ in 0..60 {
            character.step(c);
            assert_eq!(character.ground_state(), GroundState::OnGround);
            let expected = c.position(platform) + initial;
            assert_vec_approx(character.position(), expected, 1.0e-2);
        }
    };
    // Up.
    c.body_mut(platform)
        .set_linear_velocity(Vec3A::new(0.0, LINEAR_VELOCITY, 0.0));
    follow(&mut c, &mut character);
    // Stop.
    c.body_mut(platform).set_linear_velocity(Vec3A::ZERO);
    character.simulate(&mut c, 0.5);
    // Down.
    c.body_mut(platform)
        .set_linear_velocity(Vec3A::new(0.0, -LINEAR_VELOCITY, 0.0));
    follow(&mut c, &mut character);
}

#[test]
fn contact_point_limit() {
    let mut ctx = Ctx::default();
    let floor = ctx.create_floor();
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 1.0, 0.0));
    character.update_settings.stick_to_floor_step_down = Vec3A::ZERO;
    character.update_settings.walk_stairs_step_up = Vec3A::ZERO;
    character.create(&mut ctx);
    let character_radius = character.radius_standing + character.settings.character_padding;

    // A half cylinder with caps made of very many triangles.
    const POS_SEGMENTS: u32 = 2;
    const ANGLE_SEGMENTS: u32 = 768;
    const CYLINDER_LENGTH: f32 = 2.0;
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for pos in 0..POS_SEGMENTS {
        for angle in 0..ANGLE_SEGMENTS {
            let start = vertices.len() as u32;
            let radius = character_radius + 0.01;
            let angle_rad = (-0.5 + angle as f32 / ANGLE_SEGMENTS as f32) * PI;
            let (s, co) = (sin(angle_rad), cos(angle_rad));
            let x = CYLINDER_LENGTH * (-0.5 + pos as f32 / (POS_SEGMENTS - 1) as f32);
            let y = if angle == 0 || angle == ANGLE_SEGMENTS - 1 {
                0.5
            } else {
                (1.0 - co) * radius
            };
            let z = s * radius;
            vertices.push(Vec3::new(x, y, z));
            if pos > 0 && angle > 0 {
                triangles.push(IndexedTriangle::new(
                    start,
                    start - 1,
                    start - ANGLE_SEGMENTS,
                ));
                triangles.push(IndexedTriangle::new(
                    start - 1,
                    start - ANGLE_SEGMENTS - 1,
                    start - ANGLE_SEGMENTS,
                ));
            }
        }
    }
    let end = ANGLE_SEGMENTS * (POS_SEGMENTS - 1);
    for angle in 0..ANGLE_SEGMENTS - 1 {
        triangles.push(IndexedTriangle::new(0, angle + 1, angle));
        triangles.push(IndexedTriangle::new(end, end + angle, end + angle + 1));
    }
    let mesh = MeshShapeSettings::new(vertices, triangles, vec![]);
    let cylinder = ctx.create_body(
        &BodyCreationSettings::new(
            mesh.create().unwrap(),
            character.initial_position,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );

    let pos_end = Vec3A::new(0.5 * CYLINDER_LENGTH - character_radius, 1.0, 0.0);
    let neg_end = Vec3A::new(-0.5 * CYLINDER_LENGTH + character_radius, 1.0, 0.0);
    let max_hits = character.ch().max_num_hits() as usize;

    let run = |character: &mut TestCharacter, ctx: &mut Ctx, speed: f32, reduced: bool| {
        character.horizontal_speed = Vec3A::new(speed, 0.0, 0.0);
        for _ in 0..60 {
            character.step(ctx);
            assert!(character.ch().max_hits_exceeded());
            if reduced {
                assert!(character.num_contacts() <= max_hits);
                assert_eq!(character.ch().ground_body_id(), cylinder);
                assert!(character.ch().ground_normal().dot(Vec3A::Y) > 0.999);
            } else {
                assert_eq!(character.num_contacts(), max_hits);
            }
        }
    };

    // With hit reduction the character reaches both caps.
    run(&mut character, &mut ctx, CYLINDER_LENGTH, true);
    assert_vec_approx(character.position(), pos_end, 1.0e-4);
    run(&mut character, &mut ctx, -CYLINDER_LENGTH, true);
    assert_vec_approx(character.position(), neg_end, 1.0e-4);

    // Without it the character does not reach the end, and then gets stuck.
    character.ch_mut().set_hit_reduction_cos_max_angle(-1.0);
    run(&mut character, &mut ctx, CYLINDER_LENGTH, false);
    let cur_pos = character.position();
    assert!((pos_end - cur_pos).length() > 0.01);
    run(&mut character, &mut ctx, -CYLINDER_LENGTH, false);
    assert_vec_approx(character.position(), cur_pos, 1.0e-6);

    // Next to the half cylinder only the floor is hit.
    character.set_position(&mut ctx, Vec3A::new(0.0, 0.0, 1.0));
    character.horizontal_speed = Vec3A::new(CYLINDER_LENGTH, 0.0, 0.0);
    for _ in 0..60 {
        character.step(&mut ctx);
        assert!(!character.ch().max_hits_exceeded());
        assert_eq!(character.num_contacts(), 1);
        assert_eq!(character.ch().ground_body_id(), floor);
        assert!(character.ch().ground_normal().dot(Vec3A::Y) > 0.999);
    }
    assert_vec_approx(
        character.position(),
        Vec3A::new(CYLINDER_LENGTH, 0.0, 1.0),
        1.0e-4,
    );
}

#[test]
fn stair_walk_along_wall() {
    for frequency in [60.0, 120.0, 240.0, 360.0] {
        let mut c = Ctx::new(1.0 / frequency, 1);
        c.create_floor();
        let mut character = TestCharacter::new();
        character.create(&mut c);

        const WALL_HALF_THICKNESS: f32 = 0.05;
        let z =
            -character.radius_standing - character.ch().character_padding() - WALL_HALF_THICKNESS;
        c.create_body(
            &BodyCreationSettings::new(
                Arc::new(BoxShape::new(
                    Vec3A::new(50.0, 1.0, WALL_HALF_THICKNESS),
                    0.05,
                )),
                to_rvec3(Vec3A::new(0.0, 1.0, z)),
                Quat::IDENTITY,
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );

        // Moving along the wall must not trigger stair walking (no extra speed).
        character.horizontal_speed = Vec3A::new(5.0, 0.0, -1.0);
        character.simulate(&mut c, 1.0);
        assert_eq!(character.ground_state(), GroundState::OnGround);
        assert_vec_approx(character.position(), Vec3A::new(5.0, 0.0, 0.0), 1.0e-2);
    }
}

#[test]
fn initially_intersecting() {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(-0.5, 0.5, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::splat(0.5),
    );
    for penetration_recovery in [0.0, 0.5, 0.75, 1.0] {
        let mut character = TestCharacter::new();
        character.settings.penetration_recovery_speed = penetration_recovery;
        character.create(&mut c);
        assert_vec_approx(character.position(), Vec3A::ZERO, EXACT);

        let radius_and_padding = character.radius_standing + character.settings.character_padding;
        let mut x = 0.0;
        for _ in 0..3 {
            x += penetration_recovery * (radius_and_padding - x);
            character.step(&mut c);
            assert_vec_approx(character.position(), Vec3A::new(x, 0.0, 0.0), EXACT);
        }
    }
}

#[test]
fn initially_intersecting_2() {
    let mut c = Ctx::default();
    c.create_floor();
    c.create_box(
        Vec3A::new(-0.5, 0.5, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::splat(0.5),
    );
    // Two very steep slopes that intersect the character.
    const SIZE: f32 = 1.0;
    const THICKNESS: f32 = 0.1;
    let slope_angle = degrees(75.0);
    let slope = Arc::new(BoxShape::new(Vec3A::new(SIZE, THICKNESS, SIZE), 0.05));
    for angle in [slope_angle, -slope_angle] {
        c.create_body(
            &BodyCreationSettings::new(
                slope.clone(),
                to_rvec3(Vec3A::ZERO),
                Quat::from_axis_angle(Vec3::Z, angle),
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );
    }

    let mut character = TestCharacter::new();
    character.create(&mut c);
    assert_vec_approx(character.position(), Vec3A::ZERO, EXACT);

    // The character is driven up.
    let mut y = 0.0;
    for _ in 0..10 {
        character.step(&mut c);
        let new_y = character.position().y;
        assert!(new_y >= y);
        y = new_y;
    }
    assert!(character.position().x.abs() < 1.0e-3);
    assert!(y > 0.5);
    assert!(character.position().z.abs() < 1.0e-3);

    // Moving along the slopes it does not get stuck and falls back on the floor past them.
    character.horizontal_speed = 2.0 * Vec3A::X;
    const NUM_STEPS: u32 = 60;
    let start = character.position();
    for _ in 0..NUM_STEPS {
        character.step(&mut c);
    }
    let mut expected = start + character.horizontal_speed * NUM_STEPS as f32 * c.dt;
    expected.y = 0.0;
    assert_vec_approx(character.position(), expected, 0.05);
}

#[test]
fn character_vs_character() {
    let mut c = Ctx::default();
    let floor = c.create_floor();

    // Different radii and paddings.
    let mut character1 = TestCharacter::new();
    character1.radius_standing = 0.2;
    character1.settings.character_padding = 0.04;
    character1.create(&mut c);
    let mut character2 = TestCharacter::new();
    character2.initial_position = to_rvec3(Vec3A::new(1.0, 0.0, 0.0));
    character2.radius_standing = 0.3;
    character2.settings.character_padding = 0.03;
    character2.create(&mut c);
    let id2 = character2.ch().id();

    // A box behind character 2 that must never be hit.
    let box_extent = Vec3A::new(0.1, 1.0, 1.0);
    let back_box = BodyCreationSettings::new(
        Arc::new(BoxShape::new(box_extent, 0.05)),
        to_rvec3(Vec3A::new(1.5, 0.0, 0.0)),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    c.create_body(&back_box, Activation::DontActivate);

    let radius1 = character1.radius_standing + character1.settings.character_padding;
    let radius2 = character2.radius_standing + character2.settings.character_padding;
    let initial2 = crate::math::to_vec3a(character2.initial_position);
    let at_character2 = initial2 - Vec3A::new(radius1 + radius2, 0.0, 0.0);

    let reset = |c: &mut Ctx, character1: &mut TestCharacter| {
        character1.set_position(c, Vec3A::ZERO);
        character1.ch_mut().set_linear_velocity(Vec3A::ZERO);
    };

    // So fast that one step would pass character 2 and reach the box: stops at character 2.
    character1.horizontal_speed = Vec3A::new(600.0, 0.0, 0.0);
    character1.step_with(&mut c, &[character2.ch()]);
    assert_vec_approx(character1.position(), at_character2, EXACT);
    assert_eq!(character1.num_contacts(), 2);
    assert!(character1.ch().has_collided_with(floor));
    assert!(character1.ch().has_collided_with_character(id2));

    // Slowly, so the collision is found by the contact gathering instead of the sweep.
    reset(&mut c, &mut character1);
    character1.horizontal_speed = Vec3A::new(1.0, 0.0, 0.0);
    character1.step_with(&mut c, &[character2.ch()]);
    assert_eq!(character1.num_contacts(), 1);
    assert!(character1.ch().has_collided_with(floor));
    for _ in 0..60 {
        character1.step_with(&mut c, &[character2.ch()]);
    }
    assert_vec_approx(character1.position(), at_character2, EXACT);
    assert_eq!(character1.num_contacts(), 2);
    assert!(character1.ch().has_collided_with(floor));
    assert!(character1.ch().has_collided_with_character(id2));

    // A box between the characters.
    reset(&mut c, &mut character1);
    let box_position = Vec3A::new(0.5, 0.0, 0.0);
    let mut between = back_box.clone();
    between.position = to_rvec3(box_position);
    let box_id = c.create_body(&between, Activation::DontActivate);
    let at_box = box_position - Vec3A::new(radius1 + box_extent.x, 0.0, 0.0);

    // Through the box and character 2 in one step: stops at the box.
    character1.horizontal_speed = Vec3A::new(600.0, 0.0, 0.0);
    character1.step_with(&mut c, &[character2.ch()]);
    assert_vec_approx(character1.position(), at_box, EXACT);
    assert_eq!(character1.num_contacts(), 2);
    assert!(character1.ch().has_collided_with(floor));
    assert!(character1.ch().has_collided_with(box_id));

    // Slowly.
    reset(&mut c, &mut character1);
    character1.horizontal_speed = Vec3A::new(1.0, 0.0, 0.0);
    character1.step_with(&mut c, &[character2.ch()]);
    assert_eq!(character1.num_contacts(), 1);
    assert!(character1.ch().has_collided_with(floor));
    for _ in 0..60 {
        character1.step_with(&mut c, &[character2.ch()]);
    }
    assert_vec_approx(character1.position(), at_box, EXACT);
    assert_eq!(character1.num_contacts(), 2);
    assert!(character1.ch().has_collided_with(floor));
    assert!(character1.ch().has_collided_with(box_id));
}
