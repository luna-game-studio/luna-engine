//! The rigid body character: ground detection after the world update, steering, shape and
//! layer changes, and the reference engine's character gathering sample.

use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, MotionType};
use crate::character::{Character, CharacterSettings, GroundState};
use crate::geometry::Plane;
use crate::layers::tests::layers;
use crate::math::{PI, Quat, RVec3, Vec3, Vec3A, sin, to_rvec3, to_vec3a};
use crate::shape::{
    CapsuleShape, HeightFieldShapeSettings, RotatedTranslatedShape, ShapeRef, ShapeSettings,
};
use crate::step::tests::Ctx;
use crate::test_util::{assert_approx, assert_vec_approx};

const COLLISION_TOLERANCE: f32 = 0.05;

fn capsule(height: f32, radius: f32) -> ShapeRef {
    Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 0.5 * height + radius, 0.0),
        Quat::IDENTITY,
        Arc::new(CapsuleShape::new(0.5 * height, radius)),
    ))
}

fn character_settings() -> CharacterSettings {
    let mut s = CharacterSettings::new(capsule(1.35, 0.3));
    s.layer = layers::MOVING;
    // Contacts touching the lower sphere of the capsule support.
    s.base.supporting_volume = Plane::new(Vec3A::Y, -0.3);
    s
}

fn spawn(c: &mut Ctx, position: Vec3A) -> Character {
    let character = Character::new(
        &character_settings(),
        to_rvec3(position),
        Quat::IDENTITY,
        0,
        &mut c.w,
    );
    character.add_to_physics_system(&mut c.w, Activation::Activate);
    character
}

fn step(c: &mut Ctx, character: &mut Character) {
    c.simulate_single_step();
    character.post_simulation(COLLISION_TOLERANCE, &c.w);
}

#[test]
fn falls_lands_and_walks_without_tipping_over() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    let mut character = spawn(&mut c, Vec3A::new(0.0, 2.0, 0.0));
    step(&mut c, &mut character);
    assert_eq!(character.ground_state(), GroundState::InAir);
    assert!(!character.ground_body_id().is_valid());

    for _ in 0..60 {
        step(&mut c, &mut character);
    }
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_eq!(character.ground_body_id(), floor);
    assert_vec_approx(character.ground_normal(), Vec3A::Y, 1.0e-4);
    assert_approx(to_vec3a(character.position(&c.w)).y, 0.0, 0.03);
    assert_vec_approx(character.ground_velocity(), Vec3A::ZERO, 1.0e-6);

    // Walk sideways at 2 m/s: the body slides on its friction without rotating.
    for _ in 0..60 {
        let vertical = character.linear_velocity(&c.w).y;
        character.set_linear_velocity(Vec3A::new(2.0, vertical, 0.0), &mut c.w);
        step(&mut c, &mut character);
        assert_eq!(character.ground_state(), GroundState::OnGround);
    }
    assert_approx(to_vec3a(character.position(&c.w)).x, 2.0, 0.05);
    assert!(character.rotation(&c.w).abs_diff_eq(Quat::IDENTITY, 1.0e-6));
}

#[test]
fn steep_slopes_and_unsupported_contacts_are_told_apart() {
    let mut c = Ctx::default();
    // A 60 degree slope.
    let rotation = Quat::from_axis_angle(Vec3::Z, 60.0 * PI / 180.0);
    c.create_box(
        Vec3A::ZERO,
        rotation,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(10.0, 0.5, 10.0),
    );
    let normal = rotation * Vec3A::Y;
    let mut on_slope = spawn(&mut c, (0.5 + 0.3) * normal - Vec3A::new(0.0, 0.3, 0.0));
    step(&mut c, &mut on_slope);
    assert_eq!(on_slope.ground_state(), GroundState::OnSteepGround);
    assert_vec_approx(on_slope.ground_normal(), normal, 1.0e-3);

    // Touching a wall with the top of the capsule only: above the supporting volume.
    let mut c = Ctx::default();
    c.zero_gravity();
    c.create_box(
        Vec3A::new(0.0, 5.0, 0.5 + 0.3 + 0.01),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(5.0, 0.3, 0.5),
    );
    let mut against_wall = spawn(&mut c, Vec3A::new(0.0, 5.0 - 1.35, 0.0));
    step(&mut c, &mut against_wall);
    assert_eq!(against_wall.ground_state(), GroundState::NotSupported);
    assert!(against_wall.ground_body_id().is_valid());
}

#[test]
fn shape_switch_is_refused_when_the_new_shape_would_penetrate() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = spawn(&mut c, Vec3A::ZERO);
    for _ in 0..30 {
        step(&mut c, &mut character);
    }
    let crouching = capsule(0.5, 0.3);
    assert!(character.set_shape(crouching.clone(), 0.1, &mut c.w));
    assert!(Arc::ptr_eq(
        c.w.body(character.body_id()).unwrap().shape(),
        &crouching
    ));
    // A ceiling the standing shape would push into.
    c.create_box(
        Vec3A::new(0.0, 1.9, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(2.0, 0.5, 2.0),
    );
    assert!(!character.set_shape(capsule(1.35, 0.3), 0.1, &mut c.w));
    assert!(Arc::ptr_eq(character.shape(), &crouching));
}

#[test]
fn layer_changes_reach_the_body_and_the_settings_round_trip() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = spawn(&mut c, Vec3A::new(0.0, 1.0, 0.0));
    character.set_layer(layers::MOVING2, &mut c.w);
    assert_eq!(character.layer(), layers::MOVING2);
    assert_eq!(
        c.w.body(character.body_id()).unwrap().object_layer(),
        layers::MOVING2
    );
    let s = character.character_settings(&c.w);
    assert_eq!(s.layer, layers::MOVING2);
    assert_approx(s.mass, 80.0, 1.0e-3);
    assert_approx(s.friction, 0.2, 1.0e-6);
    assert_approx(s.base.max_slope_angle, 50.0 * PI / 180.0, 1.0e-5);
    assert_eq!(s.allowed_dofs, character_settings().allowed_dofs);
    let id = character.body_id();
    character.destroy(&mut c.w);
    assert!(c.w.body(id).is_none());
}

#[test]
fn characters_gather_in_the_middle_of_a_bumpy_terrain() {
    const N: u32 = 64;
    let mut terrain = Vec::with_capacity((N * N) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 * 8.0 / N as f32, y as f32 * 8.0 / N as f32);
            terrain.push(0.5 * sin(fx) * sin(fy));
        }
    }
    let offset = Vec3A::new(-0.5 * N as f32, 0.0, -0.5 * N as f32);
    let height_field = HeightFieldShapeSettings::new(&terrain, offset, Vec3A::ONE, N)
        .create()
        .unwrap();
    let mut c = Ctx::default();
    c.create_body(
        &BodyCreationSettings::new(
            height_field,
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    let mut characters = Vec::new();
    for y in -1..=1 {
        for x in -1..=1 {
            if x != 0 || y != 0 {
                let p = Vec3A::new(8.0 * x as f32, 2.0, 8.0 * y as f32);
                characters.push(spawn(&mut c, p));
            }
        }
    }
    let distance = |c: &Ctx, ch: &Character| {
        let p = to_vec3a(ch.position(&c.w));
        Vec3A::new(p.x, 0.0, p.z).length()
    };
    let start: Vec<f32> = characters.iter().map(|ch| distance(&c, ch)).collect();
    for _ in 0..300 {
        // Supported characters walk to the center, keeping their vertical velocity.
        for ch in &characters {
            if ch.is_supported() {
                let current = ch.linear_velocity(&c.w);
                let p = to_vec3a(ch.position(&c.w));
                let mut desired = -Vec3A::new(p.x, 0.0, p.z).normalize_or_zero() * 2.0;
                desired.y = current.y;
                ch.set_linear_velocity(0.75 * current + 0.25 * desired, &mut c.w);
            }
        }
        c.simulate_single_step();
        for ch in &mut characters {
            ch.post_simulation(COLLISION_TOLERANCE, &c.w);
        }
    }
    for (ch, start) in characters.iter().zip(start) {
        let end = distance(&c, ch);
        assert!(end < 0.5 * start, "{start} -> {end}");
        // On the terrain, not through it.
        assert!(to_vec3a(ch.position(&c.w)).y > -1.0);
        assert!(ch.is_supported());
    }
}

#[test]
fn a_rigid_character_restores_its_ground_with_the_world() {
    use crate::state::{StateRecorder, StateRecorderState};
    use crate::stream::{StreamIn, StreamOut};
    let mut c = Ctx::default();
    let floor = c.create_floor();
    let mut character = spawn(&mut c, Vec3A::new(0.0, 0.5, 0.0));
    for _ in 0..30 {
        step(&mut c, &mut character);
    }
    assert_eq!(character.ground_state(), GroundState::OnGround);
    let mut saved = StateRecorder::new();
    c.w.save_state(&mut saved, StateRecorderState::ALL, None);
    character.save_state(&mut saved as &mut dyn StreamOut);

    character.set_position(RVec3::new(0.0, 10.0, 0.0), Activation::Activate, &mut c.w);
    step(&mut c, &mut character);
    assert_eq!(character.ground_state(), GroundState::InAir);

    assert!(c.w.restore_state(&mut saved, None));
    character.restore_state(&mut saved as &mut dyn StreamIn);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_eq!(character.ground_body_id(), floor);
    assert_approx(to_vec3a(character.position(&c.w)).y, 0.0, 0.03);
}

#[test]
fn a_character_takes_over_an_existing_body() {
    let mut c = Ctx::default();
    c.create_floor();
    let original = spawn(&mut c, Vec3A::new(0.0, 2.0, 0.0));
    let id = original.body_id();
    let mut character = Character::from_body(&character_settings(), id);
    assert_eq!(character.body_id(), id);
    assert_eq!(character.layer(), layers::MOVING);
    for _ in 0..120 {
        step(&mut c, &mut character);
    }
    assert_eq!(character.ground_state(), GroundState::OnGround);
}
