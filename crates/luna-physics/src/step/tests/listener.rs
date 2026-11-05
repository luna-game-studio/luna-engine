//! Contact listener callbacks: order, body order, persistence, removal and the settings a
//! listener can change.

use std::sync::atomic::{AtomicI32, Ordering};

use super::*;
use crate::body::OverrideMassProperties;
use crate::math::to_vec3a;
use crate::shape::StaticCompoundShape;
use crate::shape::StaticCompoundShapeSettings;
use crate::test_util::assert_vec_approx;

/// A unit sphere that reaches the floor after 1 s of free fall.
fn falling_sphere(c: &mut Ctx, restitution: f32) -> (BodyId, BodyId, Vec3A, Vec3A) {
    let travelled = c.predict_position(Vec3A::ZERO, Vec3A::ZERO, GRAVITY, 1.0);
    let hit = Vec3A::new(0.0, 1.0 - 1.0e-4, 0.0);
    let floor = c.create_floor();
    let body = c.create_sphere(hit - travelled, 1.0, MotionType::Dynamic, layers::MOVING);
    c.body_mut(body).set_restitution(restitution);
    assert!(floor < body);
    (floor, body, hit, hit - travelled)
}

/// The floor contact of a unit sphere resting at the origin: body order, sub shapes, normal and
/// a single point near the origin.
#[track_caller]
fn assert_floor_contact(e: &LogEntry, kind: EventType, floor: BodyId, body: BodyId, slop: f32) {
    assert_eq!(e.kind, kind);
    assert_eq!((e.body1, e.body2), (floor, body), "lowest id first");
    assert_eq!(e.manifold.sub_shape_id1, SubShapeId::EMPTY);
    assert_eq!(e.manifold.sub_shape_id2, SubShapeId::EMPTY);
    assert_vec_approx(e.manifold.world_space_normal, Vec3A::Y, 1.0e-6);
    assert_eq!(e.manifold.relative_contact_points_on1.len(), 1);
    assert_eq!(e.manifold.relative_contact_points_on2.len(), 1);
    for p in [
        e.manifold.world_space_contact_point_on1(0),
        e.manifold.world_space_contact_point_on2(0),
    ] {
        assert!(to_vec3a(p).length_squared() <= slop * slop);
    }
}

#[test]
fn an_elastic_bounce_reports_validate_add_then_remove() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let slop = c.w.settings().penetration_slop;
    let (floor, body, _, _) = falling_sphere(&mut c, 1.0);

    c.simulate(1.0);
    assert_eq!(log.count(), 0);
    c.simulate(c.dt);
    assert_eq!(log.count(), 2);
    let validate = log.entry(0);
    assert_eq!(validate.kind, EventType::Validate);
    assert_eq!(
        (validate.body1, validate.body2),
        (body, floor),
        "dynamic body first"
    );
    assert_floor_contact(&log.entry(1), EventType::Add, floor, body, slop);
    log.clear();

    c.simulate(1.0);
    assert_eq!(log.count(), 1);
    let remove = log.entry(0);
    assert_eq!(remove.kind, EventType::Remove);
    assert_eq!((remove.body1, remove.body2), (floor, body));
}

#[test]
fn a_resting_contact_persists_until_the_body_sleeps_or_leaves() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let slop = c.w.settings().penetration_slop;
    let (floor, body, hit, initial) = falling_sphere(&mut c, 0.0);

    c.simulate(1.0);
    assert_eq!(log.count(), 0);
    c.simulate(c.dt);
    assert_vec_approx(c.position(body), hit, slop);
    assert_eq!(log.count(), 2);
    assert_eq!(log.entry(0).kind, EventType::Validate);
    assert_eq!((log.entry(0).body1, log.entry(0).body2), (body, floor));
    assert_floor_contact(&log.entry(1), EventType::Add, floor, body, slop);
    log.clear();

    c.simulate(10.0 * c.dt);
    assert_vec_approx(c.position(body), hit, slop);
    assert_eq!(log.count(), 10);
    for e in log.entries() {
        assert_floor_contact(&e, EventType::Persist, floor, body, slop);
    }
    log.clear();

    // A sleeping body's contacts are removed.
    c.w.deactivate_body(body);
    c.simulate(1.0);
    assert_vec_approx(c.position(body), hit, slop);
    assert!(!c.body(body).is_active());
    assert_eq!(log.count(), 1);
    assert_eq!(log.entry(0).kind, EventType::Remove);
    assert_eq!((log.entry(0).body1, log.entry(0).body2), (floor, body));
    log.clear();

    c.w.activate_body(body);
    assert!(c.body(body).is_active());
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, floor, body));
    assert!(log.contains(EventType::Add, floor, body));
    log.clear();

    // Rolling keeps the contact; extra validates may come from the moving body.
    c.body_mut(body).set_linear_velocity(Vec3A::X);
    c.simulate(10.0 * c.dt);
    let (mut validates, mut persists) = (0, 0);
    for e in log.entries() {
        match e.kind {
            EventType::Validate => validates += 1,
            EventType::Persist => {
                assert_eq!((e.body1, e.body2), (floor, body));
                assert_vec_approx(e.manifold.world_space_normal, Vec3A::Y, 1.0e-6);
                assert_eq!(e.manifold.relative_contact_points_on1.len(), 1);
                assert!(
                    to_vec3a(e.manifold.world_space_contact_point_on1(0))
                        .y
                        .abs()
                        < slop
                );
                assert!(
                    to_vec3a(e.manifold.world_space_contact_point_on2(0))
                        .y
                        .abs()
                        < slop
                );
                persists += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(validates <= 10);
    assert_eq!(persists, 10);
    log.clear();

    c.w.set_position(body, to_rvec3(initial), Activation::Activate);
    c.simulate(10.0 * c.dt);
    assert_eq!(log.count(), 1);
    assert_eq!(log.entry(0).kind, EventType::Remove);
    assert_eq!((log.entry(0).body1, log.entry(0).body2), (floor, body));
}

#[derive(Default)]
struct CountingListener {
    added: AtomicI32,
    removed: AtomicI32,
}

impl CountingListener {
    fn net_added(&self) -> i32 {
        self.added.load(Ordering::Relaxed) - self.removed.load(Ordering::Relaxed)
    }

    fn reset(&self) {
        self.added.store(0, Ordering::Relaxed);
        self.removed.store(0, Ordering::Relaxed);
    }
}

impl ContactListener for CountingListener {
    fn on_contact_added(&self, _: &Body, _: &Body, _: &ContactManifold, _: &mut ContactSettings) {
        self.added.fetch_add(1, Ordering::Relaxed);
    }

    fn on_contact_removed(&self, _: &SubShapeIdPair) {
        self.removed.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn bodies_stay_in_contact_while_any_sub_shape_touches() {
    for sign in [-1.0f32, 1.0] {
        let mut c = Ctx::default();
        let floor = c.create_floor();
        let mut settings = StaticCompoundShapeSettings::new();
        for x in [-2.0, 2.0] {
            settings.0.add_shape(
                Vec3A::new(x, 0.0, 0.0),
                Quat::IDENTITY,
                Arc::new(SphereShape::new(1.0)) as ShapeRef,
                0,
            );
        }
        let body = c.create_body(
            &BodyCreationSettings::new(
                Arc::new(StaticCompoundShape::new(&settings).unwrap()),
                RVec3::new(0.0, 0.999, 0.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
            ),
            Activation::Activate,
        );
        let listener = Arc::new(CountingListener::default());
        c.w.set_contact_listener(Some(listener.clone()));
        let in_contact = |w: &PhysicsWorld| {
            let r = w.were_bodies_in_contact(floor, body);
            assert_eq!(
                r,
                w.were_bodies_in_contact(body, floor),
                "order does not matter"
            );
            r
        };

        assert!(!in_contact(&c.w), "no contact before the first step");
        c.simulate_single_step();
        assert!(in_contact(&c.w));
        assert_eq!(listener.net_added(), 1);
        listener.reset();

        // Lifting one side: the other sphere still touches (a merged manifold may swap sub shapes).
        c.w.add_impulse_at(
            body,
            Vec3A::new(0.0, 10000.0, 0.0),
            to_rvec3(Vec3A::new(-sign * 2.0, 0.0, 0.0)),
        );
        c.simulate_single_step();
        assert_eq!(listener.net_added(), 0);
        c.simulate_single_step();
        assert!(in_contact(&c.w));
        assert_eq!(listener.net_added(), 0);
        listener.reset();

        c.w.add_impulse_at(
            body,
            Vec3A::new(0.0, 10000.0, 0.0),
            to_rvec3(Vec3A::new(sign * 2.0, 0.0, 0.0)),
        );
        c.simulate_single_step();
        assert_eq!(listener.net_added(), 0);
        c.simulate_single_step();
        assert!(!in_contact(&c.w));
        assert_eq!(listener.net_added(), -1);
        assert_eq!(listener.removed.load(Ordering::Relaxed), 1);
    }
}

/// Gives the contact a constant surface velocity in the floor's local space.
struct SurfaceVelocityListener {
    floor: BodyId,
    box_id: BodyId,
    linear: Vec3A,
    angular: Vec3A,
}

impl SurfaceVelocityListener {
    fn apply(&self, b1: &Body, b2: &Body, s: &mut ContactSettings) {
        assert!(b1.id() == self.floor || b2.id() == self.box_id);
        s.relative_linear_surface_velocity = -(b1.rotation() * self.linear);
        s.relative_angular_surface_velocity = -(b1.rotation() * self.angular);
    }
}

impl ContactListener for SurfaceVelocityListener {
    fn on_contact_added(&self, b1: &Body, b2: &Body, _: &ContactManifold, s: &mut ContactSettings) {
        self.apply(b1, b2, s);
    }

    fn on_contact_persisted(
        &self,
        b1: &Body,
        b2: &Body,
        _: &ContactManifold,
        s: &mut ContactSettings,
    ) {
        self.apply(b1, b2, s);
    }
}

#[test]
fn a_surface_velocity_carries_a_box_like_a_conveyor_belt() {
    let mut c = Ctx::default();
    let floor_rotation = Quat::from_axis_angle(glam::Vec3::Y, 10f32.to_radians());
    let floor = c.create_box(
        Vec3A::new(0.0, -1.0, 0.0),
        floor_rotation,
        MotionType::Static,
        layers::NON_MOVING,
        Vec3A::new(100.0, 1.0, 100.0),
    );
    c.body_mut(floor).set_friction(1.0);
    for (linear, angular) in [
        (Vec3A::new(0.0, 0.0, -2.0), Vec3A::ZERO),
        (Vec3A::ZERO, Vec3A::new(0.0, 30f32.to_radians(), 0.0)),
    ] {
        let box_id = c.create_box(
            Vec3A::new(0.0, 0.999, 0.0),
            Quat::from_axis_angle(glam::Vec3::Y, 30f32.to_radians()),
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::ONE,
        );
        c.body_mut(box_id).set_friction(1.0);
        c.w.set_contact_listener(Some(Arc::new(SurfaceVelocityListener {
            floor,
            box_id,
            linear,
            angular,
        })));
        c.simulate(5.0);
        assert_vec_approx(c.velocity(box_id), floor_rotation * linear, 0.005);
        assert_vec_approx(
            c.body(box_id).angular_velocity(),
            floor_rotation * angular,
            2.0e-4,
        );
    }
}

/// The inverse mass scale a mass-override test body asks for, encoded in its user data.
fn inv_mass_scale(body: &Body) -> f32 {
    let ud = body.user_data();
    let index = (if ud & 1 != 0 { ud >> 1 } else { ud >> 3 }) & 0b11;
    [1.0, 0.0, 0.5, 2.0][index as usize]
}

struct MassOverrideListener;

impl ContactListener for MassOverrideListener {
    fn on_contact_added(&self, b1: &Body, b2: &Body, _: &ContactManifold, s: &mut ContactSettings) {
        let (s1, s2) = (inv_mass_scale(b1), inv_mass_scale(b2));
        s.inv_mass_scale1 = s1;
        s.inv_inertia_scale1 = s1;
        s.inv_mass_scale2 = s2;
        s.inv_inertia_scale2 = s2;
    }

    fn on_contact_persisted(
        &self,
        b1: &Body,
        b2: &Body,
        m: &ContactManifold,
        s: &mut ContactSettings,
    ) {
        self.on_contact_added(b1, b2, m, s);
    }
}

const MOTION_TYPES: [MotionType; 3] = [
    MotionType::Static,
    MotionType::Kinematic,
    MotionType::Dynamic,
];

fn layer_for(m: MotionType) -> ObjectLayer {
    if m == MotionType::Static {
        layers::NON_MOVING
    } else {
        layers::MOVING
    }
}

#[test]
fn listener_mass_scales_change_the_outcome_of_an_elastic_collision() {
    for m1 in MOTION_TYPES {
        for m2 in MOTION_TYPES {
            if m1 == MotionType::Static && m2 == MotionType::Static {
                continue;
            }
            for i in 0..16u64 {
                let mut c = Ctx::default();
                c.zero_gravity();
                let v1 = if m1 != MotionType::Static { 3.0 } else { 0.0 };
                let v2 = if m2 != MotionType::Static { -4.0 } else { 0.0 };
                let mut s = BodyCreationSettings::new(
                    Arc::new(SphereShape::new(1.0)),
                    RVec3::new(-2.0, 0.0, 0.0),
                    Quat::IDENTITY,
                    m1,
                    layer_for(m1),
                );
                s.override_mass_properties = OverrideMassProperties::CalculateInertia;
                s.mass_properties_override.mass = 1.0;
                s.restitution = 1.0;
                s.linear_damping = 0.0;
                s.linear_velocity = Vec3A::new(v1, 0.0, 0.0);
                s.user_data = i << 1;
                let b1 = c.create_body(&s, Activation::Activate);
                s.motion_type = m2;
                s.object_layer = layer_for(m2);
                s.mass_properties_override.mass = 2.0;
                s.position = RVec3::new(2.0, 0.0, 0.0);
                s.linear_velocity = Vec3A::new(v2, 0.0, 0.0);
                s.user_data += 1;
                let b2 = c.create_body(&s, Activation::Activate);
                c.w.set_contact_listener(Some(Arc::new(MassOverrideListener)));

                c.simulate(1.0);

                let inv_mass = |id: BodyId| {
                    let b = c.body(id);
                    if b.is_dynamic() {
                        inv_mass_scale(b) * b.motion_properties().unwrap().inverse_mass()
                    } else {
                        0.0
                    }
                };
                let (im1, im2) = (inv_mass(b1), inv_mass(b2));
                let (e1, e2) = if im1 == 0.0 && im2 == 0.0 {
                    (v1, v2)
                } else {
                    (
                        (2.0 * im1 * v2 + (im2 - im1) * v1) / (im1 + im2),
                        (2.0 * im2 * v1 + (im1 - im2) * v2) / (im1 + im2),
                    )
                };
                assert_vec_approx(c.velocity(b1), Vec3A::new(e1, 0.0, 0.0), 1.0e-5);
                assert_vec_approx(c.velocity(b2), Vec3A::new(e2, 0.0, 0.0), 1.0e-5);
            }
        }
    }
}

/// Gives one body infinite mass in every contact it is part of.
struct InfiniteMassListener(BodyId);

impl ContactListener for InfiniteMassListener {
    fn on_contact_added(&self, b1: &Body, b2: &Body, _: &ContactManifold, s: &mut ContactSettings) {
        if b1.id() == self.0 {
            s.inv_mass_scale1 = 0.0;
            s.inv_inertia_scale1 = 0.0;
        } else if b2.id() == self.0 {
            s.inv_mass_scale2 = 0.0;
            s.inv_inertia_scale2 = 0.0;
        }
    }

    fn on_contact_persisted(
        &self,
        b1: &Body,
        b2: &Body,
        m: &ContactManifold,
        s: &mut ContactSettings,
    ) {
        self.on_contact_added(b1, b2, m, s);
    }
}

#[test]
fn a_body_given_infinite_mass_by_the_listener_does_not_move() {
    for swap in [false, true] {
        let mut c = Ctx::default();
        c.zero_gravity();
        let box_pos = Vec3A::new(0.0, 2.0, 0.0);
        let mut box_settings = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::splat(2.0), 0.05)),
            to_rvec3(box_pos),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        box_settings.override_mass_properties = OverrideMassProperties::CalculateInertia;
        box_settings.mass_properties_override.mass = 1.0;
        let mut sphere_settings = BodyCreationSettings::new(
            Arc::new(SphereShape::new(2.0)),
            RVec3::new(30.0, 2.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        sphere_settings.linear_velocity = Vec3A::new(-100.0, 0.0, 0.0);
        sphere_settings.override_mass_properties = OverrideMassProperties::CalculateInertia;
        sphere_settings.mass_properties_override.mass = 10.0;
        sphere_settings.restitution = 0.1;
        sphere_settings.linear_damping = 0.0;
        let (box_id, sphere) = if swap {
            let sphere = c.create_body(&sphere_settings, Activation::Activate);
            (c.create_body(&box_settings, Activation::Activate), sphere)
        } else {
            let box_id = c.create_body(&box_settings, Activation::Activate);
            (
                box_id,
                c.create_body(&sphere_settings, Activation::Activate),
            )
        };
        c.w.set_contact_listener(Some(Arc::new(InfiniteMassListener(box_id))));

        c.simulate(0.3);
        assert_eq!(c.position(box_id), box_pos);
        assert_eq!(c.velocity(box_id), Vec3A::ZERO);
        assert_eq!(c.body(box_id).angular_velocity(), Vec3A::ZERO);
        assert_vec_approx(
            c.velocity(sphere),
            -sphere_settings.linear_velocity * 0.1,
            1.0e-5,
        );
    }
}

#[test]
fn kinematic_vs_non_dynamic_contacts_are_reported_only_when_asked_for() {
    for m1 in MOTION_TYPES {
        for allow1 in [false, true] {
            for active1 in [false, true] {
                for m2 in MOTION_TYPES {
                    for allow2 in [false, true] {
                        for active2 in [false, true] {
                            let moving1 = m1 != MotionType::Static && active1;
                            let moving2 = m2 != MotionType::Static && active2;
                            if !moving1 && !moving2 {
                                continue;
                            }
                            let mut c = Ctx::default();
                            c.zero_gravity();
                            let v1 = Vec3A::new(if moving1 { 1.0 } else { 0.0 }, 0.0, 0.0);
                            let v2 = Vec3A::new(if moving2 { -1.0 } else { 0.0 }, 0.0, 0.0);
                            let mut s = BodyCreationSettings::new(
                                Arc::new(SphereShape::new(1.0)),
                                RVec3::new(-0.5, 0.0, 0.0),
                                Quat::IDENTITY,
                                m1,
                                layer_for(m1),
                            );
                            s.linear_velocity = v1;
                            s.collide_kinematic_vs_non_dynamic = allow1;
                            let activation = |a| {
                                if a {
                                    Activation::Activate
                                } else {
                                    Activation::DontActivate
                                }
                            };
                            let b1 = c.create_body(&s, activation(active1));
                            s.motion_type = m2;
                            s.object_layer = layer_for(m2);
                            s.position = RVec3::new(0.5, 0.0, 0.0);
                            s.linear_velocity = v2;
                            s.collide_kinematic_vs_non_dynamic = allow2;
                            let b2 = c.create_body(&s, activation(active2));
                            let log = log_contacts(&mut c.w);

                            c.simulate_single_step();

                            let dynamic = m1 == MotionType::Dynamic || m2 == MotionType::Dynamic;
                            if allow1 || allow2 || dynamic {
                                assert_eq!(log.count(), 2);
                                assert!(log.contains(EventType::Validate, b1, b2));
                                assert!(log.contains(EventType::Add, b1, b2));
                            } else {
                                assert_eq!(log.count(), 0);
                            }
                            for (id, m, v) in [(b1, m1, v1), (b2, m2, v2)] {
                                if m == MotionType::Dynamic {
                                    assert_ne!(c.velocity(id), v);
                                    assert!(c.body(id).is_active());
                                } else {
                                    assert_eq!(c.velocity(id), v);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_zero_time_step_sends_no_contact_callbacks() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let floor = c.create_floor();
    let b1 = c.create_sphere(Vec3A::ZERO, 1.0, MotionType::Dynamic, layers::MOVING);
    c.w.update(0.0, 1);
    assert_eq!(log.count(), 0);
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, floor, b1));
    assert!(log.contains(EventType::Add, floor, b1));
    log.clear();

    let b2 = c.create_sphere(
        Vec3A::new(4.0, 0.0, 0.0),
        1.0,
        MotionType::Dynamic,
        layers::MOVING,
    );
    c.w.update(0.0, 1);
    assert_eq!(log.count(), 0);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    assert!(log.contains(EventType::Validate, floor, b1));
    assert!(log.contains(EventType::Persist, floor, b1));
    assert!(log.contains(EventType::Validate, floor, b2));
    assert!(log.contains(EventType::Add, floor, b2));
}
