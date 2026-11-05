//! Soft bodies colliding with rigid bodies: the reference engine's soft body collision tests and
//! acceptance scenes.

use std::sync::{Arc, Mutex};

use super::*;
use crate::shape::{ConvexHullShapeSettings, ScaledShape, ShapeSettings};

/// Lowest world y of any vertex.
fn min_vertex_y(c: &Ctx, id: BodyId) -> f32 {
    (0..soft(c, id).vertices().len())
        .map(|i| vertex_position(c, id, i).y)
        .fold(f32::MAX, f32::min)
}

#[test]
fn a_soft_body_rests_on_a_scaled_convex_hull() {
    let half_extent = Vec3A::new(2.5, 0.25, 2.5);
    let corners = |scale: f32| -> Vec<Vec3A> {
        (0..8)
            .map(|i| {
                scale
                    * half_extent
                    * Vec3A::new(
                        if i & 1 != 0 { 1.0 } else { -1.0 },
                        if i & 2 != 0 { 1.0 } else { -1.0 },
                        if i & 4 != 0 { 1.0 } else { -1.0 },
                    )
            })
            .collect()
    };
    let hull = ConvexHullShapeSettings::new(corners(1.0)).create().unwrap();
    // A hull twice the size, the hull scaled 2x and the hull scaled inside out give the same.
    let shapes: [crate::shape::ShapeRef; 3] = [
        ConvexHullShapeSettings::new(corners(2.0)).create().unwrap(),
        Arc::new(ScaledShape::new(hull.clone(), Vec3A::splat(2.0))),
        Arc::new(ScaledShape::new(hull, Vec3A::new(-2.0, 2.0, 2.0))),
    ];
    for shape in shapes {
        let mut c = Ctx::default();
        // Top at y = 0.
        c.create_body(
            &BodyCreationSettings::new(
                shape,
                RVec3::new(0.0, -0.5, 0.0),
                Quat::IDENTITY,
                MotionType::Static,
                layers::NON_MOVING,
            ),
            Activation::DontActivate,
        );
        let sb = SoftBodyCreationSettings::new(
            Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
            RVec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            layers::MOVING,
        );
        let id = add_soft_body(&mut c, &sb);
        c.simulate(2.0);
        assert_approx(min_vertex_y(&c, id), 0.0, 1.0e-5);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Validate,
    Add,
}

/// Logs every soft body contact callback: (event, soft body, other body).
struct LoggingListener {
    log: Mutex<Vec<(Event, BodyId, BodyId)>>,
    validate_result: SoftBodyValidateResult,
}

impl LoggingListener {
    fn new(validate_result: SoftBodyValidateResult) -> Arc<Self> {
        Arc::new(Self {
            log: Mutex::new(Vec::new()),
            validate_result,
        })
    }

    fn contains(&self, event: Event, soft_body: BodyId, other: BodyId) -> bool {
        self.log
            .lock()
            .unwrap()
            .contains(&(event, soft_body, other))
    }

    fn len(&self) -> usize {
        self.log.lock().unwrap().len()
    }
}

impl SoftBodyContactListener for LoggingListener {
    fn on_soft_body_contact_validate(
        &self,
        soft_body: &Body,
        other: &Body,
        _settings: &mut SoftBodyContactSettings,
    ) -> SoftBodyValidateResult {
        let mut log = self.log.lock().unwrap();
        log.push((Event::Validate, soft_body.id(), other.id()));
        self.validate_result
    }

    fn on_soft_body_contact_added(&self, soft_body: &Body, manifold: &SoftBodyManifold) {
        let mut touched: Vec<BodyId> = manifold
            .vertices()
            .iter()
            .filter(|v| manifold.has_contact(v))
            .map(|v| manifold.contact_body_id(v))
            .chain((0..manifold.num_sensor_contacts()).map(|i| manifold.sensor_contact_body_id(i)))
            .collect();
        touched.sort_unstable();
        touched.dedup();
        let mut log = self.log.lock().unwrap();
        log.extend(touched.into_iter().map(|b| (Event::Add, soft_body.id(), b)));
    }
}

fn static_sensor(c: &mut Ctx, shape: crate::shape::ShapeRef, position: RVec3) -> BodyId {
    let mut s = BodyCreationSettings::new(
        shape,
        position,
        Quat::IDENTITY,
        MotionType::Static,
        layers::SENSOR,
    );
    s.is_sensor = true;
    c.create_body(&s, Activation::DontActivate)
}

#[test]
fn sensors_detect_a_soft_body_only_when_a_vertex_is_inside() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let listener = LoggingListener::new(SoftBodyValidateResult::AcceptContact);
    c.w.set_soft_body_contact_listener(Some(listener.clone()));

    // Spans [-0.5, 0.5].
    let mut sb = SoftBodyCreationSettings::new(
        Arc::new(SoftBodySharedSettings::create_cube(5, 0.25)),
        RVec3::ZERO,
        Quat::IDENTITY,
        layers::MOVING,
    );
    sb.allow_sleeping = false;
    let soft_body = add_soft_body(&mut c, &sb);
    // Contains vertices.
    let sensor = static_sensor(
        &mut c,
        Arc::new(BoxShape::new(Vec3A::splat(0.3), 0.05)),
        RVec3::new(0.5, 0.0, 0.0),
    );
    // Its bounds overlap the soft body, but it holds no vertex.
    let sensor2 = static_sensor(
        &mut c,
        Arc::new(crate::shape::SphereShape::new(0.05)),
        RVec3::new(0.125, 0.0, 0.0),
    );

    c.simulate_single_step();

    assert!(listener.contains(Event::Validate, soft_body, sensor));
    assert!(listener.contains(Event::Add, soft_body, sensor));
    assert!(listener.contains(Event::Validate, soft_body, sensor2));
    assert!(!listener.contains(Event::Add, soft_body, sensor2));
    // Sensors do not push.
    for v in soft(&c, soft_body).vertices() {
        assert_eq!(v.velocity, Vec3A::ZERO);
    }
}

/// A fast sphere tunnels through a soft cube with discrete motion; with a linear cast it stops
/// at the cube and passes on its momentum. A rejecting soft body listener lets it pass.
#[test]
fn a_linear_cast_sphere_hits_a_soft_body_and_a_discrete_one_tunnels() {
    use crate::body::MotionQuality;
    use crate::step::tests::LoggingContactListener;

    const DT: f32 = 1.0 / 60.0;
    const SPHERE_MASS: f32 = 200.0;
    const SOFT_BODY_MASS: f32 = 6.0 * 6.0 * 6.0;
    let start = Vec3A::new(2.0, 0.0, 0.0);
    // Moves 5 m in one step through the cube spanning [-0.5, 0.5].
    let velocity = Vec3A::new(-5.0 / DT, 0.0, 0.0);
    let cube = Arc::new(SoftBodySharedSettings::create_cube(6, 0.2));

    #[derive(Clone, Copy, PartialEq)]
    enum Test {
        NoListener,
        Listener,
        RejectingListener,
    }
    for test in [Test::NoListener, Test::Listener, Test::RejectingListener] {
        for quality in [MotionQuality::Discrete, MotionQuality::LinearCast] {
            let mut c = Ctx::new(DT, 1);
            c.zero_gravity();
            let mut s = BodyCreationSettings::new(
                Arc::new(crate::shape::SphereShape::new(1.0)),
                to_rvec3(start),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
            );
            s.motion_quality = quality;
            s.override_mass_properties = OverrideMassProperties::CalculateInertia;
            s.mass_properties_override.mass = SPHERE_MASS;
            s.linear_velocity = velocity;
            s.linear_damping = 0.0;
            let sphere = c.create_body(&s, Activation::Activate);
            assert_approx(
                c.body(sphere).motion_properties().unwrap().inverse_mass(),
                1.0 / SPHERE_MASS,
                1.0e-9,
            );
            let sb = SoftBodyCreationSettings::new(
                cube.clone(),
                RVec3::ZERO,
                Quat::IDENTITY,
                layers::MOVING,
            );
            let soft_body = add_soft_body(&mut c, &sb);
            assert_approx(
                c.body(soft_body)
                    .motion_properties()
                    .unwrap()
                    .inverse_mass(),
                1.0 / SOFT_BODY_MASS,
                1.0e-9,
            );

            let contacts = LoggingContactListener::new();
            c.w.set_contact_listener(Some(contacts.clone()));
            let listener = LoggingListener::new(if test == Test::RejectingListener {
                SoftBodyValidateResult::RejectContact
            } else {
                SoftBodyValidateResult::AcceptContact
            });
            if test != Test::NoListener {
                c.w.set_soft_body_contact_listener(Some(listener.clone()));
            }

            c.simulate_single_step();

            // Rigid body contacts never involve soft bodies.
            assert_eq!(contacts.count(), 0);
            if quality == MotionQuality::Discrete || test == Test::RejectingListener {
                assert_vec_approx(c.position(sphere), start + DT * velocity, 1.0e-4);
                assert_vec_approx(c.velocity(sphere), velocity, 1.0e-3);
                assert_eq!(c.velocity(soft_body), Vec3A::ZERO);
                if quality == MotionQuality::Discrete {
                    assert_eq!(listener.len(), 0);
                } else {
                    assert!(listener.contains(Event::Validate, soft_body, sphere));
                    assert!(!listener.contains(Event::Add, soft_body, sphere));
                }
            } else {
                // Time stealing stops the sphere at the cube.
                let slop = c.w.settings().penetration_slop;
                assert_vec_approx(c.position(sphere), Vec3A::new(1.5, 0.0, 0.0), 1.001 * slop);
                assert!(c.velocity(soft_body).x < 0.0);
                // The impulse on a face also spins the cube a little, losing some momentum.
                let initial = SPHERE_MASS * velocity.x;
                let after =
                    SPHERE_MASS * c.velocity(sphere).x + SOFT_BODY_MASS * c.velocity(soft_body).x;
                assert_approx(after, initial, 0.05 * initial.abs());
                if test == Test::NoListener {
                    assert_eq!(listener.len(), 0);
                } else {
                    assert!(listener.contains(Event::Validate, soft_body, sphere));
                    assert!(listener.contains(Event::Add, soft_body, sphere));
                }
            }
        }
    }
}

/// A cloth skinned to one joint hangs within its max distance (and above its back stops),
/// follows the joint, hard skins with a zero multiplier and only moves its kinematic row when
/// skin constraints are off.
#[test]
fn skinned_constraints_keep_a_cloth_near_its_animated_skin() {
    const NX: u32 = 5;
    const NZ: u32 = 5;
    const MAX_DISTANCE: f32 = 0.1;
    const BACK_STOP_DISTANCE: f32 = 0.05;
    for use_back_stop in [false, true] {
        let mut c = Ctx::default();
        let mut s = create_cloth(
            NX,
            NZ,
            0.2,
            |_, z| if z == 0 { 0.0 } else { 1.0 },
            VertexAttributes::new(1.0e-3, 1.0e-3, f32::MAX, LraType::None),
            BendType::Distance,
        );
        s.inv_bind_matrices.push(InvBind {
            joint_index: 0,
            inv_bind: glam::Mat4::IDENTITY,
        });
        for v in 0..s.vertices.len() as u32 {
            let kinematic = s.vertices[v as usize].inv_mass == 0.0;
            let mut skinned = Skinned::new(
                v,
                if kinematic { 0.0 } else { MAX_DISTANCE },
                if use_back_stop {
                    BACK_STOP_DISTANCE
                } else {
                    f32::MAX
                },
                40.0,
            );
            skinned.weights[0] = SkinWeight {
                inv_bind_index: 0,
                weight: 1.0,
            };
            s.skinned_constraints.push(skinned);
        }
        s.calculate_skinned_constraint_normals();
        s.optimize();
        // Every vertex is surrounded by faces.
        assert!(
            s.skinned_constraints
                .iter()
                .all(|c| c.normal_info >> 24 > 0)
        );
        let rest: Vec<Vec3A> = s.vertices.iter().map(|v| Vec3A::from(v.position)).collect();
        let kinematic: Vec<bool> = s.vertices.iter().map(|v| v.inv_mass == 0.0).collect();

        let mut sb =
            SoftBodyCreationSettings::new(Arc::new(s), RVec3::ZERO, Quat::IDENTITY, layers::MOVING);
        sb.allow_sleeping = false;
        sb.update_position = false;
        let id = add_soft_body(&mut c, &sb);
        let skin = |c: &mut Ctx, translation: Vec3A, hard: bool| {
            let joint = glam::Mat4::from_translation(translation.into());
            c.w.skin_soft_body_vertices(id, &[joint], hard);
        };
        fn soft_mut(c: &mut Ctx, id: BodyId) -> &mut SoftBodyMotionProperties {
            c.w.body_mut(id).unwrap().soft_body_mut().unwrap()
        }

        // Displaced vertices are hard skinned back and stopped.
        for v in soft_mut(&mut c, id).vertices_mut() {
            v.position += Vec3A::Y;
            v.velocity = Vec3A::new(1.0, 2.0, 3.0);
        }
        skin(&mut c, Vec3A::ZERO, true);
        for (v, &p) in soft(&c, id).vertices().iter().zip(&rest) {
            assert_eq!(v.position, p);
            assert_eq!(v.velocity, Vec3A::ZERO);
        }

        // Hanging under gravity.
        for _ in 0..60 {
            skin(&mut c, Vec3A::ZERO, false);
            c.simulate_single_step();
        }
        let mut min_y = f32::MAX;
        for (v, &p) in soft(&c, id).vertices().iter().zip(&rest) {
            let delta = v.position - p;
            assert!(delta.length() <= MAX_DISTANCE + 1.0e-3);
            min_y = min_y.min(delta.y);
        }
        if use_back_stop {
            // The back stop spheres below the cloth hold the vertices up.
            assert!(min_y >= -BACK_STOP_DISTANCE - 1.0e-3, "{min_y}");
            assert!(min_y < -0.5 * BACK_STOP_DISTANCE, "{min_y}");
        } else {
            assert!(min_y < -0.9 * MAX_DISTANCE, "{min_y}");
        }

        // The cloth follows the joint up.
        let translation = Vec3A::Y;
        for i in 1..=60 {
            skin(&mut c, translation * (i as f32 / 30.0).min(1.0), false);
            c.simulate_single_step();
        }
        for (k, (v, &p)) in soft(&c, id).vertices().iter().zip(&rest).enumerate() {
            let delta = v.position - (p + translation);
            if kinematic[k] {
                assert_vec_approx(delta, Vec3A::ZERO, 1.0e-5);
            } else {
                assert!(delta.length() <= MAX_DISTANCE + 1.0e-3);
            }
        }

        // A zero multiplier hard skins everything.
        soft_mut(&mut c, id).set_skinned_max_distance_multiplier(0.0);
        assert_eq!(soft(&c, id).skinned_max_distance_multiplier(), 0.0);
        skin(&mut c, translation, false);
        c.simulate_single_step();
        for (v, &p) in soft(&c, id).vertices().iter().zip(&rest) {
            assert_vec_approx(v.position, p + translation, 1.0e-5);
        }
        soft_mut(&mut c, id).set_skinned_max_distance_multiplier(1.0);

        // Without skin constraints skinning moves only the kinematic vertices.
        soft_mut(&mut c, id).set_enable_skin_constraints(false);
        assert!(!soft(&c, id).enable_skin_constraints());
        let before: Vec<Vec3A> = soft(&c, id).vertices().iter().map(|v| v.position).collect();
        let translation2 = Vec3A::new(0.0, 2.0, 0.0);
        skin(&mut c, translation2, false);
        for (k, v) in soft(&c, id).vertices().iter().enumerate() {
            if kinematic[k] {
                assert_eq!(v.position, rest[k] + translation2);
            } else {
                assert_eq!(v.position, before[k]);
            }
        }
    }
}
