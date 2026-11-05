//! The reference engine's character samples as acceptance tests: walking up stairs, sliding
//! down a steep slope, standing on moving platforms, pushing boxes, walking on a planet, riding
//! a space ship, and the inner body.

use std::sync::{Arc, Mutex};

use super::TestCharacter;
use crate::body::{
    Activation, Body, BodyCreationSettings, BodyId, MotionType, OverrideMassProperties,
};
use crate::character::{
    CharacterContact, CharacterContactListener, CharacterContactSettings, CharacterVirtual,
    CharacterVirtualSettings, CollideWith, ExtendedUpdateSettings, GroundState,
};
use crate::collision::RayCastResult;
use crate::geometry::{Plane, Triangle};
use crate::layers::NoFilter;
use crate::layers::tests::layers;
use crate::math::{PI, Quat, RVec3, Vec3, Vec3A, to_rvec3, to_vec3a};
use crate::query::RRayCast;
use crate::shape::{
    BoxShape, CapsuleShape, MeshShapeSettings, RotatedTranslatedShape, ShapeRef, ShapeSettings,
    SphereShape,
};
use crate::step::tests::Ctx;
use crate::test_util::{assert_approx, assert_vec_approx};

fn dynamic_box(position: Vec3A, half_extent: Vec3A, mass: f32) -> BodyCreationSettings {
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(half_extent, 0.05)),
        to_rvec3(position),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    s.override_mass_properties = OverrideMassProperties::CalculateInertia;
    s.mass_properties_override.mass = mass;
    s
}

#[test]
fn walks_up_stairs_like_the_reference_engine() {
    // (step, y, z) of the same scene in the reference engine (ten 0.3 m steps, 4 m/s, 60 Hz).
    #[allow(clippy::excessive_precision)]
    const REFERENCE: [(u32, f32, f32); 9] = [
        (10, 0.0, -1.333333),
        (20, 0.0, -0.666666),
        (30, 0.302095, -0.049785),
        (40, 0.885710, 0.489857),
        (50, 1.461033, 1.038912),
        (60, 2.031890, 1.597824),
        (70, 2.600043, 2.167661),
        (80, 3.005874, 2.682886),
        (90, 2.826862, 3.349552),
    ];
    let mut c = Ctx::default();
    c.create_floor();
    let mut triangles = Vec::new();
    for i in 0..10 {
        let base = Vec3::new(0.0, 0.3 * i as f32, 0.3 * i as f32);
        let b1 = base + Vec3::new(2.0, 0.0, 0.0);
        let s1 = b1 + Vec3::new(0.0, 0.3, 0.0);
        let p1 = s1 + Vec3::new(0.0, 0.0, 0.3);
        let w = Vec3::new(-4.0, 0.0, 0.0);
        triangles.push(Triangle::new(s1, b1, s1 + w));
        triangles.push(Triangle::new(b1, b1 + w, s1 + w));
        triangles.push(Triangle::new(s1, p1 + w, p1));
        triangles.push(Triangle::new(s1, s1 + w, p1 + w));
    }
    let mesh = MeshShapeSettings::from_triangles(&triangles, vec![])
        .create()
        .unwrap();
    c.create_body(
        &BodyCreationSettings::new(
            mesh,
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 0.0, -2.0));
    character.create(&mut c);
    character.horizontal_speed = Vec3A::new(0.0, 0.0, 4.0);
    let mut reference = REFERENCE.iter();
    for i in 1..=90 {
        character.step(&mut c);
        if i % 10 == 0 {
            let &(step, y, z) = reference.next().unwrap();
            assert_eq!(step, i);
            assert_vec_approx(character.position(), Vec3A::new(0.0, y, z), 2.0e-3);
            assert_eq!(character.ground_state(), GroundState::OnGround);
        }
    }
}

#[test]
fn pushes_a_box_like_the_reference_engine() {
    // (step, character x, box x) of the same scene in the reference engine: a 10 kg box,
    // 0.5 x 1 x 0.5 m, pushed at 2 m/s.
    #[allow(clippy::excessive_precision)]
    const REFERENCE: [(u32, f32, f32); 6] = [
        (20, 0.601950, 1.185988),
        (40, 1.240571, 1.810571),
        (60, 1.871853, 2.441853),
        (80, 2.503117, 3.073117),
        (100, 3.134885, 3.704885),
        (120, 3.767481, 4.337481),
    ];
    let mut c = Ctx::default();
    c.create_floor();
    let pushed = c.create_body(
        &dynamic_box(Vec3A::new(1.0, 0.5, 0.0), Vec3A::new(0.25, 0.5, 0.25), 10.0),
        Activation::Activate,
    );
    let mut character = TestCharacter::new();
    character.create(&mut c);
    character.horizontal_speed = Vec3A::new(2.0, 0.0, 0.0);
    let mut reference = REFERENCE.iter();
    for i in 1..=120 {
        character.step(&mut c);
        if i % 20 == 0 {
            let &(step, x, box_x) = reference.next().unwrap();
            assert_eq!(step, i);
            // The push speed differs by about 0.3%: 2 cm over 2 s.
            assert_approx(character.position().x, x, 0.03);
            assert_approx(c.position(pushed).x, box_x, 0.03);
        }
    }
}

#[test]
fn the_push_is_limited_by_the_max_strength() {
    let mut c = Ctx::default();
    c.create_floor();
    let heavy = c.create_body(
        &dynamic_box(Vec3A::new(1.0, 0.5, 0.0), Vec3A::new(0.25, 0.5, 0.25), 10.0),
        Activation::Activate,
    );
    let mut character = TestCharacter::new();
    character.settings.max_strength = 0.0;
    character.create(&mut c);
    character.horizontal_speed = Vec3A::new(2.0, 0.0, 0.0);
    character.simulate(&mut c, 1.0);
    // No strength: the box stays and blocks the character.
    assert_approx(c.position(heavy).x, 1.0, 1.0e-3);
    assert!(character.position().x < 1.0 - 0.25 - 0.3);
}

#[test]
fn slides_down_a_steep_slope() {
    let mut c = Ctx::default();
    c.create_floor();
    let angle = 60.0 * PI / 180.0;
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    c.create_box(
        Vec3A::new(0.0, 5.0, 0.0),
        rotation,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(10.0, 0.5, 2.0),
    );
    let normal = rotation * Vec3A::Y;
    // Just above the slope, 3 m up.
    let mut character = TestCharacter::new();
    let on_slope = Vec3A::new(0.0, 5.0, 0.0) + (0.5 + 0.35) * normal - Vec3A::new(0.0, 1.0, 0.0);
    character.initial_position = to_rvec3(on_slope);
    character.create(&mut c);
    character.step(&mut c);
    let start = character.position();
    let mut was_steep = false;
    for _ in 0..30 {
        character.step(&mut c);
        was_steep |= character.ground_state() == GroundState::OnSteepGround;
        // It stays on the slope plane.
        let height_above = (character.position() - Vec3A::new(0.0, 5.0, 0.0)).dot(normal);
        assert!(height_above > 0.0 && height_above < 1.0, "{height_above}");
    }
    assert!(was_steep);
    // Downhill is -x along the slope.
    let moved = character.position() - start;
    assert!(moved.x < -0.3 && moved.y < -0.5, "{moved}");
    assert_approx(moved.dot(normal), 0.0, 0.05);
}

#[test]
fn rides_a_platform_moving_sideways() {
    let mut c = Ctx::default();
    let platform = c.create_box(
        Vec3A::ZERO,
        Quat::IDENTITY,
        MotionType::Kinematic,
        layers::MOVING,
        Vec3A::new(5.0, 1.0, 5.0),
    );
    c.body_mut(platform).set_allow_sleeping(false);
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 1.0, 0.0));
    character.create(&mut c);
    character.step(&mut c);
    c.body_mut(platform)
        .set_linear_velocity(Vec3A::new(2.0, 0.0, 1.0));
    for _ in 0..60 {
        character.step(&mut c);
        assert_eq!(character.ground_state(), GroundState::OnGround);
    }
    // The character follows one step behind.
    let expected = c.position(platform) - Vec3A::new(2.0, 0.0, 1.0) * c.dt + Vec3A::Y;
    assert_vec_approx(character.position(), expected, 1.0e-3);
}

#[test]
fn presses_down_on_the_dynamic_body_it_stands_on() {
    let mut c = Ctx::default();
    let mut s = dynamic_box(Vec3A::ZERO, Vec3A::new(2.0, 0.5, 2.0), 100.0);
    s.gravity_factor = 0.0;
    let raft = c.create_body(&s, Activation::Activate);
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 0.5, 0.0));
    character.create(&mut c);
    character.simulate(&mut c, 0.5);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_eq!(character.ch().ground_body_id(), raft);
    // The character's weight (70 kg) pushes the weightless raft (100 kg) down.
    assert!(c.velocity(raft).y < -1.0, "{}", c.velocity(raft));
}

/// Conveyor belts and sensors through the contact listener.
#[derive(Default)]
struct ConveyorListener {
    belt: Mutex<BodyId>,
    sensor_hits: Mutex<Vec<BodyId>>,
    ghost: Mutex<BodyId>,
}

impl CharacterContactListener for ConveyorListener {
    fn on_adjust_body_velocity(
        &self,
        _character: &CharacterVirtual,
        body2: &Body,
        linear_velocity: &mut Vec3A,
        _angular_velocity: &mut Vec3A,
    ) {
        if body2.id() == *self.belt.lock().unwrap() {
            *linear_velocity += Vec3A::new(0.0, 0.0, 1.5);
        }
    }

    fn on_contact_validate(
        &self,
        _character: &CharacterVirtual,
        contact: &CharacterContact,
    ) -> bool {
        contact.body_b != *self.ghost.lock().unwrap()
    }

    fn on_contact_added(
        &self,
        _character: &CharacterVirtual,
        contact: &CharacterContact,
        _settings: &mut CharacterContactSettings,
    ) {
        if contact.is_sensor_b {
            self.sensor_hits.lock().unwrap().push(contact.body_b);
        }
    }
}

#[test]
fn the_listener_makes_conveyor_belts_sensors_and_ghost_walls() {
    let mut c = Ctx::default();
    let belt = c.create_floor();
    let mut sensor = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        to_rvec3(Vec3A::new(0.0, 0.5, 2.0)),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    sensor.is_sensor = true;
    let sensor = c.create_body(&sensor, Activation::DontActivate);
    let ghost = c.create_box(
        Vec3A::new(0.0, 1.0, 4.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(2.0, 1.0, 0.1),
    );
    let listener = Arc::new(ConveyorListener::default());
    *listener.belt.lock().unwrap() = belt;
    *listener.ghost.lock().unwrap() = ghost;

    let mut character = TestCharacter::new();
    character.create(&mut c);
    character.ch_mut().set_listener(Some(listener.clone()));
    // Standing still on the belt carries the character along at the belt speed, through the
    // sensor and through the wall the listener rejects.
    character.simulate(&mut c, 4.0);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_vec_approx(
        character.ch().ground_velocity(),
        Vec3A::new(0.0, 0.0, 1.5),
        1.0e-4,
    );
    assert!(character.position().z > 5.5, "{}", character.position());
    assert_eq!(*listener.sensor_hits.lock().unwrap(), vec![sensor]);
}

#[test]
fn crouching_is_refused_back_to_standing_under_a_low_ceiling() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = TestCharacter::new();
    character.create(&mut c);
    let standing = character.ch().shape().clone();
    let crouching: ShapeRef = Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 0.5 * 0.5 + 0.3, 0.0),
        Quat::IDENTITY,
        Arc::new(CapsuleShape::new(0.5 * 0.5, 0.3)),
    ));
    let with = CollideWith::layer(layers::MOVING);
    assert!(
        character
            .ch_mut()
            .set_shape(crouching.clone(), 0.1, &mut c.w, &with)
    );
    // A ceiling at 1.4 m: the crouching character (1.1 m) fits, the standing one (1.95 m) not.
    c.create_box(
        Vec3A::new(0.0, 1.9, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(2.0, 0.5, 2.0),
    );
    assert!(
        !character
            .ch_mut()
            .set_shape(standing.clone(), 0.1, &mut c.w, &with)
    );
    assert!(Arc::ptr_eq(character.ch().shape(), &crouching));
    // Without the check the switch always happens.
    assert!(
        character
            .ch_mut()
            .set_shape(standing.clone(), f32::MAX, &mut c.w, &with)
    );
    assert!(Arc::ptr_eq(character.ch().shape(), &standing));
}

#[test]
fn the_inner_body_follows_the_character_and_is_seen_by_queries() {
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = TestCharacter::new();
    character.settings.inner_body_shape = Some(Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 0.5 * 1.35 + 0.3, 0.0),
        Quat::IDENTITY,
        Arc::new(CapsuleShape::new(0.5 * 1.35, 0.3)),
    )));
    character.settings.inner_body_layer = layers::MOVING;
    character.create(&mut c);
    let inner = character.ch().inner_body_id();
    assert!(inner.is_valid());
    assert!(c.w.body(inner).unwrap().is_kinematic());

    // The character does not collide with its own inner body.
    character.horizontal_speed = Vec3A::new(1.0, 0.0, 0.0);
    character.simulate(&mut c, 1.0);
    assert_approx(character.position().x, 1.0, 1.0e-3);
    let ray = |c: &Ctx| {
        let mut hit = RayCastResult::default();
        let found = c.w.narrow_phase_query().cast_ray(
            &RRayCast::new(
                to_rvec3(Vec3A::new(-5.0, 1.0, 0.0)),
                Vec3A::new(10.0, 0.0, 0.0),
            ),
            &mut hit,
            &NoFilter,
            &NoFilter,
            &NoFilter,
        );
        found.then_some(hit.body_id)
    };
    assert_eq!(ray(&c), Some(inner));
    let inner_x = to_vec3a(c.w.body(inner).unwrap().position()).x;
    assert_approx(inner_x, character.position().x, 1.0e-5);

    character.character.take().unwrap().destroy(&mut c.w);
    assert!(c.w.body(inner).is_none());
    assert_eq!(ray(&c), None);
}

#[test]
fn walks_around_a_planet() {
    const PLANET_RADIUS: f32 = 20.0;
    let mut c = Ctx::default();
    c.create_sphere(
        Vec3A::ZERO,
        PLANET_RADIUS,
        MotionType::Static,
        layers::NON_MOVING,
    );
    let mut settings = CharacterVirtualSettings::new(Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 0.5 * 1.35 + 0.3, 0.0),
        Quat::IDENTITY,
        Arc::new(CapsuleShape::new(0.5 * 1.35, 0.3)),
    )));
    settings.base.supporting_volume = Plane::new(Vec3A::Y, -0.3);
    let mut character = CharacterVirtual::new(
        &settings,
        to_rvec3(Vec3A::new(0.0, PLANET_RADIUS, 0.0)),
        Quat::IDENTITY,
        0,
        &mut c.w,
    );
    let with = CollideWith::layer(layers::MOVING);
    let gravity_strength = c.w.gravity().length();
    let mut walked = 0.0;
    for _ in 0..240 {
        // Up points away from the center; the character turns with it.
        let old_up = character.up();
        let up = to_vec3a(character.position()).normalize();
        character.set_up(up);
        let rotation =
            (Quat::from_rotation_arc(old_up.into(), up.into()) * character.rotation()).normalize();
        character.set_rotation(rotation, &mut c.w);

        let current_vertical_velocity = character.linear_velocity().dot(up) * up;
        let ground_velocity = character.ground_velocity();
        let mut velocity = if character.ground_state() == GroundState::OnGround
            && (current_vertical_velocity - ground_velocity).dot(up) < 0.1
        {
            ground_velocity
        } else {
            current_vertical_velocity
        };
        let gravity = -up * gravity_strength;
        velocity += gravity * c.dt;
        // Walk "forward" along the surface at 3 m/s (around the z axis).
        let forward = Vec3A::Z.cross(up).normalize();
        velocity += 3.0 * forward;
        character.set_linear_velocity(velocity);
        let before = to_vec3a(character.position());
        character.extended_update(
            c.dt,
            gravity,
            &ExtendedUpdateSettings::default(),
            &mut c.w,
            &with,
        );
        walked += (to_vec3a(character.position()) - before).length();
        c.simulate_single_step();
    }
    // 4 s at 3 m/s along the surface, standing on it all the way.
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_approx(to_vec3a(character.position()).length(), PLANET_RADIUS, 0.01);
    assert_approx(walked, 12.0, 0.2);
    let angle = to_vec3a(character.position()).angle_between(Vec3A::Y);
    assert_approx(angle * PLANET_RADIUS, 12.0, 0.2);
}

/// Cancels the ship's own motion, so the character sees the ship as standing still.
struct Dampener(Mutex<(Vec3A, Vec3A)>);

impl CharacterContactListener for Dampener {
    fn on_adjust_body_velocity(
        &self,
        _character: &CharacterVirtual,
        _body2: &Body,
        linear_velocity: &mut Vec3A,
        angular_velocity: &mut Vec3A,
    ) {
        let (linear, angular) = *self.0.lock().unwrap();
        *linear_velocity -= linear;
        *angular_velocity -= angular;
    }
}

#[test]
fn stays_on_a_flying_space_ship() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let ship_position = Vec3A::new(-25.0, 15.0, 0.0);
    let ship = c.create_box(
        ship_position,
        Quat::IDENTITY,
        MotionType::Kinematic,
        layers::MOVING,
        Vec3A::new(10.0, 0.5, 10.0),
    );
    c.body_mut(ship).set_allow_sleeping(false);
    let shape: ShapeRef = Arc::new(RotatedTranslatedShape::new(
        Vec3A::new(0.0, 0.5 * 1.35 + 0.3, 0.0),
        Quat::IDENTITY,
        Arc::new(CapsuleShape::new(0.5 * 1.35, 0.3)),
    ));
    let local_start = Vec3A::new(2.0, 0.5, 1.0);
    let mut character = CharacterVirtual::new(
        &CharacterVirtualSettings::new(shape),
        to_rvec3(ship_position + local_start),
        Quat::IDENTITY,
        0,
        &mut c.w,
    );
    let dampener = Arc::new(Dampener(Mutex::new((Vec3A::ZERO, Vec3A::ZERO))));
    character.set_listener(Some(dampener.clone()));
    let with = CollideWith::layer(layers::MOVING);
    let ship_gravity = Vec3A::new(0.0, -9.81, 0.0);
    let transform = |c: &Ctx| {
        let b = c.w.body(ship).unwrap();
        (to_vec3a(b.center_of_mass_position()), b.rotation())
    };
    let mut previous = transform(&c);
    let mut time = 0.0_f32;
    for _ in 0..180 {
        time += c.dt;
        // Carry the character with the ship's motion since the last frame.
        let (position, rotation) = transform(&c);
        let local = previous.1.inverse() * (to_vec3a(character.position()) - previous.0);
        character.set_position(to_rvec3(position + rotation * local), &mut c.w);
        character.set_up(rotation * Vec3A::Y);
        character.set_rotation(rotation, &mut c.w);

        let up = character.up();
        let current_vertical_velocity = character.linear_velocity().dot(previous.1 * Vec3A::Y) * up;
        let mut velocity = if character.ground_state() == GroundState::OnGround
            && (current_vertical_velocity - character.ground_velocity()).dot(up) < 0.1
        {
            character.ground_velocity()
        } else {
            current_vertical_velocity
        };
        let gravity = rotation * ship_gravity;
        velocity += gravity * c.dt;
        character.set_linear_velocity(velocity);
        character.extended_update(
            c.dt,
            gravity,
            &ExtendedUpdateSettings::default(),
            &mut c.w,
            &with,
        );
        previous = (position, rotation);
        assert_eq!(character.ground_state(), GroundState::OnGround);

        // The ship flies and tumbles.
        let linear = Vec3A::new(time.sin(), 0.0, time.cos()) * 50.0;
        let angular = Vec3A::new((2.0 * time).sin(), 1.0, (2.0 * time).cos()) * 0.5;
        *dampener.0.lock().unwrap() = (linear, angular);
        c.w.set_linear_and_angular_velocity(ship, linear, angular);
        c.simulate_single_step();
    }
    // Still standing where it started on the deck (as of the ship's pose at the last update).
    let (position, rotation) = previous;
    let local = rotation.inverse() * (to_vec3a(character.position()) - position);
    assert_vec_approx(local, local_start, 1.0e-3);
}

#[test]
fn walks_smoothly_over_internal_mesh_edges_with_enhanced_removal() {
    // A floor of triangles whose edges all count as active, so every internal edge can bump.
    let mut triangles = Vec::new();
    for z in -5..5 {
        for x in -5..10 {
            let (fx, fz) = (x as f32, z as f32);
            triangles.push(Triangle::new(
                Vec3::new(fx, 0.0, fz),
                Vec3::new(fx, 0.0, fz + 1.0),
                Vec3::new(fx + 1.0, 0.0, fz + 1.0),
            ));
            triangles.push(Triangle::new(
                Vec3::new(fx, 0.0, fz),
                Vec3::new(fx + 1.0, 0.0, fz + 1.0),
                Vec3::new(fx + 1.0, 0.0, fz),
            ));
        }
    }
    let mut mesh = MeshShapeSettings::from_triangles(&triangles, vec![]);
    mesh.active_edge_cos_threshold_angle = -1.0;
    let mut c = Ctx::default();
    c.create_body(
        &BodyCreationSettings::new(
            mesh.create().unwrap(),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    let mut character = TestCharacter::new();
    character.settings.base.enhanced_internal_edge_removal = true;
    character.initial_position = to_rvec3(Vec3A::new(-4.0, 0.0, 0.25));
    character.create(&mut c);
    assert!(character.ch().enhanced_internal_edge_removal());
    character.horizontal_speed = Vec3A::new(3.0, 0.0, 0.0);
    for _ in 0..120 {
        character.step(&mut c);
        assert_eq!(character.ground_state(), GroundState::OnGround);
        assert!(character.position().y.abs() < 1.0e-3);
    }
    assert_vec_approx(character.position(), Vec3A::new(2.0, 0.0, 0.25), 1.0e-3);
}

#[test]
fn refresh_contacts_finds_the_ground_after_a_teleport() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    let mut character = TestCharacter::new();
    character.initial_position = to_rvec3(Vec3A::new(0.0, 3.0, 0.0));
    character.create(&mut c);
    let with = CollideWith::layer(layers::MOVING);
    character.ch_mut().refresh_contacts(&mut c.w, &with);
    assert_eq!(character.ground_state(), GroundState::InAir);
    character.set_position(&mut c, Vec3A::ZERO);
    character.ch_mut().refresh_contacts(&mut c.w, &with);
    assert_eq!(character.ground_state(), GroundState::OnGround);
    assert_eq!(character.ch().ground_body_id(), floor);
    assert_vec_approx(character.ch().ground_normal(), Vec3A::Y, 1.0e-6);
}

#[test]
fn settings_round_trip() {
    let mut c = Ctx::default();
    let mut settings = CharacterVirtualSettings::new(Arc::new(SphereShape::new(0.5)));
    settings.mass = 50.0;
    settings.max_strength = 20.0;
    settings.character_padding = 0.05;
    settings.base.max_slope_angle = 0.5;
    settings.inner_body_shape = Some(Arc::new(SphereShape::new(0.4)));
    let character = CharacterVirtual::new(&settings, RVec3::ZERO, Quat::IDENTITY, 7, &mut c.w);
    let back = character.character_virtual_settings(&c.w);
    assert_eq!(back.id, settings.id);
    assert_eq!(back.mass, 50.0);
    assert_eq!(back.max_strength, 20.0);
    assert_eq!(back.character_padding, 0.05);
    assert_approx(back.base.max_slope_angle, 0.5, 1.0e-5);
    assert_eq!(back.inner_body_id_override, character.inner_body_id());
    assert_eq!(c.w.user_data(character.inner_body_id()), 7);
}

#[test]
fn a_character_pushing_a_box_resumes_bit_for_bit_after_a_rollback() {
    use crate::state::{StateRecorder, StateRecorderState};
    use crate::stream::{StreamIn, StreamOut};
    let mut c = Ctx::default();
    c.create_floor();
    let pushed = c.create_body(
        &dynamic_box(Vec3A::new(1.0, 0.5, 0.0), Vec3A::new(0.25, 0.5, 0.25), 10.0),
        Activation::Activate,
    );
    let mut character = TestCharacter::new();
    character.create(&mut c);
    character.horizontal_speed = Vec3A::new(2.0, 0.0, 0.0);
    for _ in 0..30 {
        character.step(&mut c);
    }
    let mut saved = StateRecorder::new();
    c.w.save_state(&mut saved, StateRecorderState::ALL, None);
    character.ch().save_state(&mut saved as &mut dyn StreamOut);
    let run = |character: &mut TestCharacter, c: &mut Ctx| {
        (0..40)
            .map(|_| {
                character.step(c);
                let ch = character.ch();
                (
                    ch.position(),
                    ch.linear_velocity(),
                    ch.ground_state(),
                    ch.active_contacts().len(),
                    c.body(pushed).center_of_mass_position(),
                )
            })
            .collect::<Vec<_>>()
    };
    let first = run(&mut character, &mut c);
    assert!(c.position(pushed).x > 1.5, "the box was pushed");

    let mut saved = StateRecorder::from_data(saved.into_data());
    assert!(c.w.restore_state(&mut saved, None));
    character
        .ch_mut()
        .restore_state(&mut saved as &mut dyn StreamIn);
    assert!(saved.is_eof() && !saved.is_failed());
    assert_eq!(run(&mut character, &mut c), first);
}

#[test]
fn a_validating_character_restore_reports_a_changed_velocity() {
    use crate::state::StateRecorder;
    use crate::stream::{StreamIn, StreamOut};
    let mut c = Ctx::default();
    c.create_floor();
    let mut character = TestCharacter::new();
    character.create(&mut c);
    character.simulate(&mut c, 0.5);
    let mut saved = StateRecorder::new();
    character.ch().save_state(&mut saved as &mut dyn StreamOut);
    saved.set_validating(true);
    character
        .ch_mut()
        .restore_state(&mut saved as &mut dyn StreamIn);
    assert_eq!(saved.first_mismatch(), None);

    saved.rewind();
    let v = character.ch().linear_velocity();
    character.ch_mut().set_linear_velocity(v + Vec3A::X);
    character
        .ch_mut()
        .restore_state(&mut saved as &mut dyn StreamIn);
    assert!(saved.first_mismatch().is_some());
    assert_eq!(character.ch().linear_velocity(), v);
}
