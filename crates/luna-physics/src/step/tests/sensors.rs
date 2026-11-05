//! Sensors: they report contacts but never push anything.

use std::collections::HashSet;

use super::*;
use crate::body::MotionProperties;
use crate::collision::{
    AnyHitCollector, BackFaceMode, CollideShapeCollector, CollideShapeSettings, CollisionCollector,
    DefaultShapeFilter, ShapeFilter, collide_shape_vs_shape,
};
use crate::geometry::IndexedTriangle;
use crate::math::{Affine3A, Vec3};
use crate::shape::{
    BoxShapeSettings, MeshShape, MeshShapeSettings, ShapeSettings, StaticCompoundShape,
    StaticCompoundShapeSettings, SubShapeIdCreator,
};
use crate::step::{SimCollideBodyVsBody, default_sim_collide_body_vs_body};
use crate::test_util::assert_vec_approx;

fn sensor_settings(motion: MotionType, layer: ObjectLayer) -> BodyCreationSettings {
    let mut s = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05)),
        RVec3::ZERO,
        Quat::IDENTITY,
        motion,
        layer,
    );
    s.is_sensor = true;
    s
}

fn island_index(c: &Ctx, id: BodyId) -> u32 {
    c.body(id).motion_properties().unwrap().island_index()
}

/// A body moving down at 1 m/s from y = 2 through a 2 m sensor cube at the origin.
fn passes_through_sensor(c: &mut Ctx, body: BodyId, sensor: BodyId, log: &LoggingContactListener) {
    // Not touching after one step.
    c.simulate_single_step();
    assert_eq!(log.count(), 0);

    // Touching after half a second and a step.
    c.simulate(0.5 + c.step_dt());
    assert!(log.contains(EventType::Add, body, sensor));
    log.clear();

    c.simulate_single_step();
    assert!(log.contains(EventType::Persist, body, sensor));
    assert!(!log.contains(EventType::Remove, body, sensor));
    log.clear();

    // Out at the bottom after 3 more seconds, never slowed down.
    c.simulate(3.0);
    assert!(log.contains(EventType::Remove, body, sensor));
    assert_vec_approx(
        c.position(body),
        Vec3A::new(0.0, -1.5 - 3.0 * c.dt, 0.0),
        1.0e-4,
    );
}

#[test]
fn a_dynamic_body_passes_through_a_static_sensor() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let log = log_contacts(&mut c.w);
    let sensor = c.create_body(
        &sensor_settings(MotionType::Static, layers::SENSOR),
        Activation::DontActivate,
    );
    let body = c.create_box(
        Vec3A::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    );
    c.body_mut(body)
        .set_linear_velocity(Vec3A::new(0.0, -1.0, 0.0));
    passes_through_sensor(&mut c, body, sensor, &log);
}

#[test]
fn a_kinematic_body_is_detected_by_static_and_kinematic_sensors() {
    // Static sensor; kinematic sensor created before and after the body (the pair is found from
    // either active index).
    for (sensor_motion, sensor_first) in [
        (MotionType::Static, true),
        (MotionType::Kinematic, true),
        (MotionType::Kinematic, false),
    ] {
        let mut c = Ctx::default();
        let log = log_contacts(&mut c.w);
        let create_sensor = |c: &mut Ctx| {
            c.create_body(
                &sensor_settings(sensor_motion, layers::SENSOR),
                if sensor_motion == MotionType::Static {
                    Activation::DontActivate
                } else {
                    Activation::Activate
                },
            )
        };
        let early = sensor_first.then(|| create_sensor(&mut c));
        let body = c.create_box(
            Vec3A::new(0.0, 2.0, 0.0),
            Quat::IDENTITY,
            MotionType::Kinematic,
            layers::MOVING,
            Vec3A::splat(0.5),
        );
        c.body_mut(body)
            .set_linear_velocity(Vec3A::new(0.0, -1.0, 0.0));
        let sensor = early.unwrap_or_else(|| create_sensor(&mut c));
        passes_through_sensor(&mut c, body, sensor, &log);
    }
}

#[test]
fn a_sleeping_body_is_seen_by_a_static_sensor_only_while_awake() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let sensor = c.create_body(
        &sensor_settings(MotionType::Static, layers::SENSOR),
        Activation::DontActivate,
    );
    let floor = c.create_floor();
    let max_penetration = c.w.settings().max_penetration_distance;
    let body = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        Vec3A::new(0.0, 0.5 - max_penetration, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::DontActivate,
    );

    c.simulate_single_step();
    assert_eq!(log.count(), 0);
    assert!(!c.w.is_active(sensor));
    assert_eq!(island_index(&c, body), MotionProperties::INACTIVE);

    c.w.activate_body(body);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    for other in [floor, sensor] {
        assert!(log.contains(EventType::Validate, other, body));
        assert!(log.contains(EventType::Add, other, body));
    }
    log.clear();
    assert!(!c.w.is_active(sensor));
    assert_ne!(island_index(&c, body), MotionProperties::INACTIVE);

    // Asleep after a second: both contacts go away.
    c.simulate(1.0);
    assert!(!c.w.is_active(body));
    assert!(log.contains(EventType::Remove, floor, body));
    assert!(log.contains(EventType::Remove, sensor, body));
    assert_eq!(island_index(&c, body), MotionProperties::INACTIVE);
}

#[test]
fn an_active_kinematic_sensor_keeps_seeing_a_sleeping_body() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let sensor = c.create_body(
        &sensor_settings(MotionType::Kinematic, layers::SENSOR),
        Activation::Activate,
    );
    let floor = c.create_floor();
    let max_penetration = c.w.settings().max_penetration_distance;
    let body = c.create_shape_body(
        Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
        Vec3A::new(0.0, 0.5 - max_penetration, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        layers::MOVING,
        Activation::DontActivate,
    );

    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Validate, sensor, body));
    assert!(log.contains(EventType::Add, sensor, body));
    log.clear();
    // The sensor has an island of its own.
    assert_ne!(island_index(&c, sensor), MotionProperties::INACTIVE);
    assert_eq!(island_index(&c, body), MotionProperties::INACTIVE);

    c.simulate_single_step();
    assert_eq!(log.count(), 1);
    assert!(log.contains(EventType::Persist, sensor, body));
    log.clear();

    c.w.activate_body(body);
    c.simulate_single_step();
    assert_eq!(log.count(), 3);
    assert!(log.contains(EventType::Validate, floor, body));
    assert!(log.contains(EventType::Add, floor, body));
    assert!(log.contains(EventType::Persist, sensor, body));
    log.clear();
    // A sensor never joins the island of what it detects.
    let separate_islands = |c: &Ctx| {
        let (s, b) = (island_index(c, sensor), island_index(c, body));
        s != MotionProperties::INACTIVE && b != MotionProperties::INACTIVE && s != b
    };
    assert!(separate_islands(&c));

    c.simulate_single_step();
    assert!(log.count() >= 2);
    assert!(log.contains(EventType::Persist, floor, body));
    assert!(!log.contains(EventType::Remove, floor, body));
    assert!(log.contains(EventType::Persist, sensor, body));
    assert!(!log.contains(EventType::Remove, sensor, body));
    log.clear();
    assert!(separate_islands(&c));

    // Asleep after a second: the floor contact goes away, the sensor's stays.
    c.simulate(1.0);
    assert!(!c.w.is_active(body));
    assert!(log.contains(EventType::Remove, floor, body));
    assert!(!log.contains(EventType::Remove, sensor, body));
}

#[test]
fn sensors_detect_each_other_only_in_layers_that_collide() {
    for sensor_detects_sensor in [false, true] {
        let mut c = Ctx::default();
        let log = log_contacts(&mut c.w);
        let layer = if sensor_detects_sensor {
            layers::MOVING
        } else {
            layers::SENSOR
        };
        let mut s = sensor_settings(MotionType::Static, layer);
        let sensor1 = c.create_body(&s, Activation::DontActivate);
        s.motion_type = MotionType::Kinematic;
        s.position = RVec3::new(0.0, 3.0, 0.0);
        s.linear_velocity = Vec3A::new(0.0, -2.0, 0.0);
        let sensor2 = c.create_body(&s, Activation::Activate);

        c.simulate_single_step();
        assert_eq!(log.count(), 0);

        c.simulate(0.5 + c.dt);
        if sensor_detects_sensor {
            assert!(log.contains(EventType::Add, sensor1, sensor2));
        } else {
            assert_eq!(log.count(), 0);
        }
        log.clear();

        c.simulate_single_step();
        if sensor_detects_sensor {
            assert!(log.contains(EventType::Persist, sensor1, sensor2));
            assert!(!log.contains(EventType::Remove, sensor1, sensor2));
        } else {
            assert_eq!(log.count(), 0);
        }
        log.clear();

        c.simulate(2.0);
        if sensor_detects_sensor {
            assert!(log.contains(EventType::Remove, sensor1, sensor2));
        } else {
            assert_eq!(log.count(), 0);
        }
        assert_vec_approx(
            c.position(sensor2),
            Vec3A::new(0.0, 3.0, 0.0) + s.linear_velocity * (2.5 + 3.0 * c.dt),
            1.0e-4,
        );
    }
}

/// Turns every contact of one body into a sensor contact.
struct SensorOverridingListener {
    log: Arc<LoggingContactListener>,
    body: Mutex<BodyId>,
}

impl SensorOverridingListener {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            log: LoggingContactListener::new(),
            body: Mutex::new(BodyId::INVALID),
        })
    }

    fn apply(&self, b1: &Body, b2: &Body, s: &mut ContactSettings) {
        assert!(!s.is_sensor);
        let body = *self.body.lock().unwrap();
        if b1.id() == body || b2.id() == body {
            s.is_sensor = true;
        }
    }
}

impl ContactListener for SensorOverridingListener {
    fn on_contact_validate(
        &self,
        b1: &Body,
        b2: &Body,
        base_offset: RVec3,
        r: &CollideShapeResult,
    ) -> ValidateResult {
        self.log.on_contact_validate(b1, b2, base_offset, r)
    }

    fn on_contact_added(&self, b1: &Body, b2: &Body, m: &ContactManifold, s: &mut ContactSettings) {
        self.log.on_contact_added(b1, b2, m, s);
        self.apply(b1, b2, s);
    }

    fn on_contact_persisted(
        &self,
        b1: &Body,
        b2: &Body,
        m: &ContactManifold,
        s: &mut ContactSettings,
    ) {
        self.log.on_contact_persisted(b1, b2, m, s);
        self.apply(b1, b2, s);
    }

    fn on_contact_removed(&self, pair: &SubShapeIdPair) {
        self.log.on_contact_removed(pair);
    }
}

#[test]
fn a_contact_listener_can_make_a_body_pass_through_like_a_sensor() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let listener = SensorOverridingListener::new();
    c.w.set_contact_listener(Some(listener.clone()));
    let log = &listener.log;
    let ground = c.create_body(
        &BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::new(5.0, 1.0, 5.0), 0.05)),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    let falling = |c: &mut Ctx, x: f32| {
        let id = c.create_box(
            Vec3A::new(x, 2.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
            Vec3A::splat(0.5),
        );
        c.body_mut(id).set_allow_sleeping(false);
        c.body_mut(id)
            .set_linear_velocity(Vec3A::new(0.0, -1.0, 0.0));
        id
    };
    let lands = falling(&mut c, -2.0);
    let passes = falling(&mut c, 2.0);
    *listener.body.lock().unwrap() = passes;

    c.simulate_single_step();
    assert_eq!(log.count(), 0);

    c.simulate(0.5);
    assert!(log.contains(EventType::Add, lands, ground));
    assert!(log.contains(EventType::Add, passes, ground));
    log.clear();

    c.simulate_single_step();
    for id in [lands, passes] {
        assert!(log.contains(EventType::Persist, id, ground));
        assert!(!log.contains(EventType::Remove, id, ground));
    }
    log.clear();

    c.simulate(3.0 + c.dt);
    assert!(log.contains(EventType::Persist, lands, ground));
    assert!(!log.contains(EventType::Remove, lands, ground));
    assert!(log.contains(EventType::Remove, passes, ground));
    assert_vec_approx(c.position(lands), Vec3A::new(-2.0, 1.5, 0.0), 5.0e-3);
    assert_vec_approx(
        c.position(passes),
        Vec3A::new(2.0, -1.5 - 3.0 * c.dt, 0.0),
        1.0e-4,
    );
}

#[test]
fn a_contact_listener_can_make_a_linear_cast_body_pass_through_like_a_sensor() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let slop = c.w.settings().penetration_slop;
    let listener = SensorOverridingListener::new();
    c.w.set_contact_listener(Some(listener.clone()));
    let log = &listener.log;
    let wall = c.create_body(
        &BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::new(0.1, 10.0, 10.0), 0.05)),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        ),
        Activation::DontActivate,
    );
    let velocity = Vec3A::new(500.0, 0.0, 0.0);
    let bullet = |c: &mut Ctx, p: Vec3A| {
        let id = c.create_shape_body(
            Arc::new(BoxShape::new(Vec3A::splat(0.1), 0.05)),
            p,
            Quat::IDENTITY,
            MotionType::Dynamic,
            MotionQuality::LinearCast,
            layers::MOVING,
            Activation::Activate,
        );
        let b = c.body_mut(id);
        b.set_allow_sleeping(false);
        b.set_linear_velocity(velocity);
        b.set_restitution(1.0);
        id
    };
    let (start1, start2) = (Vec3A::new(-0.5, 2.0, 0.0), Vec3A::new(-0.5, -2.0, 0.0));
    let stops = bullet(&mut c, start1);
    let passes = bullet(&mut c, start2);
    *listener.body.lock().unwrap() = passes;

    c.simulate_single_step();
    assert!(log.contains(EventType::Add, stops, wall));
    assert!(log.contains(EventType::Add, passes, wall));
    log.clear();
    // The first stops at the wall's surface, the second went right through.
    assert_vec_approx(
        c.position(stops),
        start1 + Vec3A::new(0.3 + slop, 0.0, 0.0),
        1.0e-4,
    );
    assert_vec_approx(c.position(passes), start2 + velocity * c.dt, 1.0e-4);

    // The first starts the step touching, the second left.
    c.simulate_single_step();
    assert!(log.contains(EventType::Persist, stops, wall));
    assert!(log.contains(EventType::Remove, passes, wall));
    log.clear();

    c.simulate_single_step();
    assert!(log.contains(EventType::Remove, stops, wall));
}

#[test]
fn a_sensor_reports_every_sub_shape_of_a_compound_entering_and_leaving() {
    const BOTTOM: u64 = 0;
    const MIDDLE: u64 = 1;
    const TOP: u64 = 2;
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let mut s = sensor_settings(MotionType::Static, layers::SENSOR);
    s.shape = Arc::new(BoxShape::new(Vec3A::splat(5.0), 0.05));
    s.position = RVec3::new(0.0, 10.0, 0.0);
    let sensor = c.create_body(&s, Activation::DontActivate);

    let mut compound = StaticCompoundShapeSettings::new();
    for (y, user_data) in [(-1.0, BOTTOM), (0.0, MIDDLE), (1.0, TOP)] {
        let mut part = BoxShapeSettings::new(Vec3A::splat(0.4));
        part.user_data = user_data;
        compound.0.add_shape(
            Vec3A::new(0.0, y, 0.0),
            Quat::IDENTITY,
            Arc::new(part) as Arc<dyn ShapeSettings>,
            0,
        );
    }
    let mut s = BodyCreationSettings::new(
        Arc::new(StaticCompoundShape::new(&compound.0).unwrap()),
        RVec3::new(0.0, 20.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
    );
    // Without reduction every sub shape gets its own callbacks.
    s.use_manifold_reduction = false;
    let body = c.create_body(&s, Activation::Activate);

    while c.position(body).y > 0.0 {
        c.simulate_single_step();
    }

    let events: Vec<(EventType, u64)> = log
        .entries()
        .into_iter()
        .filter(|e| matches!(e.kind, EventType::Add | EventType::Remove))
        .map(|e| {
            assert_eq!(e.body1, sensor);
            assert_eq!(e.manifold.sub_shape_id1, SubShapeId::EMPTY);
            assert_eq!(e.body2, body);
            let user_data = c
                .body(body)
                .shape()
                .sub_shape_user_data(e.manifold.sub_shape_id2);
            (e.kind, user_data)
        })
        .collect();
    use EventType::{Add, Remove};
    assert_eq!(
        events,
        [
            (Add, BOTTOM),
            (Add, MIDDLE),
            (Add, TOP),
            (Remove, BOTTOM),
            (Remove, MIDDLE),
            (Remove, TOP)
        ]
    );
}

#[test]
fn a_kinematic_sensor_detects_static_bodies_only_when_asked_to() {
    let mut c = Ctx::default();
    let log = log_contacts(&mut c.w);
    let static1 = c.create_sphere(Vec3A::ZERO, 1.0, MotionType::Static, layers::NON_MOVING);
    // In a layer that collides with static bodies.
    let sensor = c.create_body(
        &sensor_settings(MotionType::Kinematic, layers::MOVING),
        Activation::Activate,
    );
    // Created after the sensor, so with a higher id.
    let static2 = c.create_sphere(Vec3A::ZERO, 1.0, MotionType::Static, layers::NON_MOVING);

    c.simulate_single_step();
    assert_eq!(log.count(), 0);

    c.body_mut(sensor)
        .set_collide_kinematic_vs_non_dynamic(true);
    c.simulate_single_step();
    assert_eq!(log.count(), 4);
    assert!(log.contains(EventType::Add, static1, sensor));
    assert!(log.contains(EventType::Add, static2, sensor));
    log.clear();

    c.body_mut(sensor)
        .set_collide_kinematic_vs_non_dynamic(false);
    c.simulate_single_step();
    assert_eq!(log.count(), 2);
    assert!(log.contains(EventType::Remove, static1, sensor));
    assert!(log.contains(EventType::Remove, static2, sensor));
}

/// Every triangle, back faces included.
fn collide_all(
    body1: &Body,
    body2: &Body,
    transform1: &Affine3A,
    transform2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    settings.back_face_mode = BackFaceMode::CollideWithBackFaces;
    default_sim_collide_body_vs_body(
        body1, body2, transform1, transform2, settings, collector, filter,
    );
}

/// At most one hit per body pair.
fn collide_per_body(
    body1: &Body,
    body2: &Body,
    transform1: &Affine3A,
    transform2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _: &dyn ShapeFilter,
) {
    let mut any = AnyHitCollector::new();
    collide_shape_vs_shape(
        &**body1.shape(),
        &**body2.shape(),
        Vec3A::ONE,
        Vec3A::ONE,
        transform1,
        transform2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        &mut any,
        &DefaultShapeFilter,
    );
    if let Some(hit) = any.hit {
        collector.add_hit(&hit);
    }
}

/// Bits of the child index in the sub shape ids of the pyramid floor (21 x 21 children).
const FLOOR_CHILD_BITS: u32 = 9;

/// At most one hit per pair of leaf shapes (the floor's children; the sensor is a single box).
fn collide_per_leaf(
    body1: &Body,
    body2: &Body,
    transform1: &Affine3A,
    transform2: &Affine3A,
    settings: &mut CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    struct PerLeaf<'a, 'b> {
        out: &'a mut CollideShapeCollector<'b>,
        floor_is_1: bool,
        seen: HashSet<u32>,
    }
    impl CollisionCollector<CollideShapeResult> for PerLeaf<'_, '_> {
        fn add_hit(&mut self, hit: &CollideShapeResult) {
            let id = if self.floor_is_1 {
                hit.sub_shape_id1
            } else {
                hit.sub_shape_id2
            };
            if self.seen.insert(id.pop_id(FLOOR_CHILD_BITS).0) {
                self.out.add_hit(hit);
            }
        }
        fn early_out_fraction(&self) -> f32 {
            self.out.early_out_fraction()
        }
        fn reset_early_out_fraction(&mut self, fraction: f32) {
            self.out.reset_early_out_fraction(fraction);
        }
    }
    let mut per_leaf = PerLeaf {
        out: collector,
        floor_is_1: body1.is_static(),
        seen: HashSet::new(),
    };
    default_sim_collide_body_vs_body(
        body1,
        body2,
        transform1,
        transform2,
        settings,
        &mut per_leaf,
        filter,
    );
}

#[test]
fn the_body_vs_body_collision_function_decides_how_many_hits_a_sensor_gets() {
    // A pyramid with a flat top.
    let pyramid = MeshShapeSettings::new(
        [
            (1.0, 0.0, 1.0),
            (1.0, 0.0, -1.0),
            (-1.0, 0.0, -1.0),
            (-1.0, 0.0, 1.0),
            (0.1, 1.0, 0.1),
            (0.1, 1.0, -0.1),
            (-0.1, 1.0, -0.1),
            (-0.1, 1.0, 0.1),
        ]
        .map(|(x, y, z)| Vec3::new(x, y, z))
        .to_vec(),
        [
            (0, 1, 4),
            (4, 1, 5),
            (1, 2, 5),
            (2, 6, 5),
            (2, 3, 6),
            (3, 7, 6),
            (3, 0, 7),
            (0, 4, 7),
            (4, 5, 6),
            (4, 6, 7),
        ]
        .map(|(a, b, c)| IndexedTriangle::new(a, b, c))
        .to_vec(),
        Vec::new(),
    );
    let num_triangles = pyramid.indexed_triangles.len();
    assert_eq!(num_triangles, 10);
    let pyramid: ShapeRef = Arc::new(MeshShape::new(&pyramid).unwrap());
    let mut floor_shape = StaticCompoundShapeSettings::new();
    for x in -10..=10 {
        for z in -10..=10 {
            floor_shape.0.add_shape(
                Vec3A::new(x as f32 * 2.0, 0.0, z as f32 * 2.0),
                Quat::IDENTITY,
                pyramid.clone(),
                0,
            );
        }
    }
    let floor_shape = Arc::new(StaticCompoundShape::new(&floor_shape.0).unwrap());

    for (f, expected) in [
        (collide_all as SimCollideBodyVsBody, 11 * 11 * num_triangles),
        (collide_per_leaf, 11 * 11),
        (collide_per_body, 1),
    ] {
        let mut c = Ctx::default();
        let log = log_contacts(&mut c.w);
        let floor = c.create_body(
            &BodyCreationSettings::new(
                floor_shape.clone(),
                RVec3::ZERO,
                Quat::IDENTITY,
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );
        // Slightly smaller than 11 x 11 pyramids, so it holds all their triangles and no others.
        let mut s = sensor_settings(MotionType::Kinematic, layers::MOVING);
        s.shape = Arc::new(BoxShape::new(Vec3A::splat(10.99), 0.05));
        s.position = RVec3::new(0.0, 5.0, 0.0);
        s.collide_kinematic_vs_non_dynamic = true;
        s.use_manifold_reduction = false;
        let sensor = c.create_body(&s, Activation::Activate);
        c.w.set_sim_collide_body_vs_body(f);

        c.simulate_single_step();
        let count = log
            .entries()
            .iter()
            .filter(|e| e.kind == EventType::Add && e.body1 == floor && e.body2 == sensor)
            .count();
        assert_eq!(count, expected);
    }
}
