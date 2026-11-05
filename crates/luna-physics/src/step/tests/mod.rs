//! Simulation tests: a test context like the reference physics tests use, and the scenarios.

mod ccd;
mod contacts;
mod determinism;
mod islands;
mod listener;
mod motion;
pub(crate) mod parallel;
mod scenarios;
mod sensors;
mod state;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::body::{
    Activation, Body, BodyActivationListener, BodyCreationSettings, BodyId, MotionQuality,
    MotionType,
};
use crate::collision::CollideShapeResult;
use crate::contact::{
    ContactListener, ContactManifold, ContactSettings, PhysicsUpdateError, SubShapeIdPair,
    ValidateResult,
};
use crate::layers::ObjectLayer;
use crate::layers::tests::{layers, test_layer_setup};
use crate::math::{Quat, RVec3, Vec3A, to_rvec3};
use crate::shape::{BoxShape, ShapeRef, SphereShape, SubShapeId};
use crate::world::PhysicsWorld;

pub(crate) const GRAVITY: Vec3A = Vec3A::new(0.0, -9.81, 0.0);

/// A world plus the update parameters, with helpers to create bodies and predict motion.
pub(crate) struct Ctx {
    pub w: PhysicsWorld,
    pub dt: f32,
    pub steps: u32,
}

impl Ctx {
    pub fn new(dt: f32, steps: u32) -> Self {
        Self::with_limits(dt, steps, 4096, 1024)
    }

    pub fn with_limits(dt: f32, steps: u32, max_body_pairs: u32, max_contacts: u32) -> Self {
        let (bp, obj_vs_bp, pairs) = test_layer_setup();
        let mut w = PhysicsWorld::new(1024, bp, obj_vs_bp, pairs);
        w.set_contact_limits(max_body_pairs, max_contacts);
        Self { w, dt, steps }
    }

    pub fn default() -> Self {
        Self::new(1.0 / 60.0, 1)
    }

    pub fn step_dt(&self) -> f32 {
        self.dt / self.steps as f32
    }

    pub fn zero_gravity(&mut self) {
        self.w.set_gravity(Vec3A::ZERO);
    }

    /// A 200 x 2 x 200 static box with its top at y = 0.
    pub fn create_floor(&mut self) -> BodyId {
        let s = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::new(100.0, 1.0, 100.0), 0.0)),
            to_rvec3(Vec3A::new(0.0, -1.0, 0.0)),
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        );
        self.w
            .create_and_add_body(&s, Activation::DontActivate)
            .unwrap()
    }

    pub fn create_body(&mut self, s: &BodyCreationSettings, activation: Activation) -> BodyId {
        self.w.create_and_add_body(s, activation).unwrap()
    }

    /// A body without damping in collision group 0, like the reference tests make them.
    #[allow(clippy::too_many_arguments)]
    pub fn create_shape_body(
        &mut self,
        shape: ShapeRef,
        position: Vec3A,
        rotation: Quat,
        motion: MotionType,
        quality: MotionQuality,
        layer: ObjectLayer,
        activation: Activation,
    ) -> BodyId {
        let mut s = BodyCreationSettings::new(shape, to_rvec3(position), rotation, motion, layer);
        s.motion_quality = quality;
        s.linear_damping = 0.0;
        s.angular_damping = 0.0;
        s.collision_group.group_id = 0;
        self.create_body(&s, activation)
    }

    pub fn create_box(
        &mut self,
        position: Vec3A,
        rotation: Quat,
        motion: MotionType,
        layer: ObjectLayer,
        half_extent: Vec3A,
    ) -> BodyId {
        self.create_shape_body(
            Arc::new(BoxShape::new(
                half_extent,
                0.05_f32.min(half_extent.min_element()),
            )),
            position,
            rotation,
            motion,
            MotionQuality::Discrete,
            layer,
            Activation::Activate,
        )
    }

    pub fn create_sphere(
        &mut self,
        position: Vec3A,
        radius: f32,
        motion: MotionType,
        layer: ObjectLayer,
    ) -> BodyId {
        self.create_shape_body(
            Arc::new(SphereShape::new(radius)),
            position,
            Quat::IDENTITY,
            motion,
            MotionQuality::Discrete,
            layer,
            Activation::Activate,
        )
    }

    pub fn body(&self, id: BodyId) -> &Body {
        self.w.body(id).unwrap()
    }

    pub fn body_mut(&mut self, id: BodyId) -> &mut Body {
        self.w.body_mut(id).unwrap()
    }

    pub fn position(&self, id: BodyId) -> Vec3A {
        crate::math::to_vec3a(self.body(id).position())
    }

    pub fn velocity(&self, id: BodyId) -> Vec3A {
        self.body(id).linear_velocity()
    }

    pub fn simulate_single_step(&mut self) -> PhysicsUpdateError {
        self.w.update(self.dt, self.steps)
    }

    pub fn simulate(&mut self, total: f32) -> PhysicsUpdateError {
        self.simulate_with(total, |_| {})
    }

    /// Runs `round(total / dt)` updates, calling `pre_step` before each.
    pub fn simulate_with(
        &mut self,
        total: f32,
        mut pre_step: impl FnMut(&mut PhysicsWorld),
    ) -> PhysicsUpdateError {
        let mut errors = PhysicsUpdateError::NONE;
        for _ in 0..(total / self.dt).round() as u32 {
            pre_step(&mut self.w);
            errors |= self.simulate_single_step();
        }
        errors
    }

    /// Symplectic Euler, the integrator the world uses.
    pub fn predict_position(
        &self,
        mut pos: Vec3A,
        mut vel: Vec3A,
        acc: Vec3A,
        total: f32,
    ) -> Vec3A {
        let dt = self.step_dt();
        for _ in 0..(total / dt).round() as u32 {
            vel += acc * dt;
            pos += vel * dt;
        }
        pos
    }

    pub fn predict_orientation(
        &self,
        mut rot: Quat,
        mut w: Vec3A,
        alpha: Vec3A,
        total: f32,
    ) -> Quat {
        let dt = self.step_dt();
        for _ in 0..(total / dt).round() as u32 {
            w += alpha * dt;
            let len = w.length();
            if len != 0.0 {
                rot = Quat::from_axis_angle((w / len).into(), len * dt) * rot;
            }
        }
        rot
    }
}

/// Asserts two rotations are within `tolerance` of each other (either sign).
#[track_caller]
pub(crate) fn assert_quat_approx(a: Quat, b: Quat, tolerance: f32) {
    use crate::math::Vec4;
    let close = |q: Quat| (Vec4::from(a) - Vec4::from(q)).length_squared() <= tolerance * tolerance;
    assert!(close(b) || close(-b), "{a} != {b} (tolerance {tolerance})");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventType {
    Validate,
    Add,
    Persist,
    Remove,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LogEntry {
    pub kind: EventType,
    pub body1: BodyId,
    pub body2: BodyId,
    pub manifold: ContactManifold,
}

/// Records every contact callback and checks the ordering contracts while doing so.
#[derive(Default)]
pub(crate) struct LoggingContactListener {
    log: Mutex<Vec<LogEntry>>,
    existing: Mutex<HashSet<SubShapeIdPair>>,
}

impl LoggingContactListener {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn clear(&self) {
        self.log.lock().unwrap().clear();
    }

    pub fn count(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    pub fn entry(&self, i: usize) -> LogEntry {
        self.log.lock().unwrap()[i]
    }

    pub fn entries(&self) -> Vec<LogEntry> {
        self.log.lock().unwrap().clone()
    }

    pub fn contains(&self, kind: EventType, a: BodyId, b: BodyId) -> bool {
        self.log.lock().unwrap().iter().any(|e| {
            e.kind == kind && ((e.body1 == a && e.body2 == b) || (e.body1 == b && e.body2 == a))
        })
    }

    pub fn contains_sub(
        &self,
        kind: EventType,
        a: BodyId,
        sa: SubShapeId,
        b: BodyId,
        sb: SubShapeId,
    ) -> bool {
        self.log.lock().unwrap().iter().any(|e| {
            let (s1, s2) = (e.manifold.sub_shape_id1, e.manifold.sub_shape_id2);
            e.kind == kind
                && ((e.body1 == a && s1 == sa && e.body2 == b && s2 == sb)
                    || (e.body1 == b && s1 == sb && e.body2 == a && s2 == sa))
        })
    }

    fn push(&self, kind: EventType, body1: BodyId, body2: BodyId, manifold: ContactManifold) {
        self.log.lock().unwrap().push(LogEntry {
            kind,
            body1,
            body2,
            manifold,
        });
    }

    fn key(b1: &Body, b2: &Body, m: &ContactManifold) -> SubShapeIdPair {
        SubShapeIdPair {
            body1: b1.id(),
            sub_shape_id1: m.sub_shape_id1,
            body2: b2.id(),
            sub_shape_id2: m.sub_shape_id2,
        }
    }
}

impl ContactListener for LoggingContactListener {
    fn on_contact_validate(
        &self,
        b1: &Body,
        b2: &Body,
        _: RVec3,
        _: &CollideShapeResult,
    ) -> ValidateResult {
        assert!(
            b1.motion_type() >= b2.motion_type(),
            "validate gets the body with the higher motion type first"
        );
        self.push(
            EventType::Validate,
            b1.id(),
            b2.id(),
            ContactManifold::default(),
        );
        ValidateResult::AcceptContact
    }

    fn on_contact_added(&self, b1: &Body, b2: &Body, m: &ContactManifold, _: &mut ContactSettings) {
        assert!(b1.id() < b2.id());
        assert!(
            self.existing.lock().unwrap().insert(Self::key(b1, b2, m)),
            "contact added twice"
        );
        self.push(EventType::Add, b1.id(), b2.id(), *m);
    }

    fn on_contact_persisted(
        &self,
        b1: &Body,
        b2: &Body,
        m: &ContactManifold,
        _: &mut ContactSettings,
    ) {
        assert!(b1.id() < b2.id());
        assert!(
            self.existing
                .lock()
                .unwrap()
                .contains(&Self::key(b1, b2, m)),
            "persisted without being added"
        );
        self.push(EventType::Persist, b1.id(), b2.id(), *m);
    }

    fn on_contact_removed(&self, pair: &SubShapeIdPair) {
        assert!(pair.body1 < pair.body2);
        assert!(
            self.existing.lock().unwrap().remove(pair),
            "removed without being added"
        );
        let m = ContactManifold {
            sub_shape_id1: pair.sub_shape_id1,
            sub_shape_id2: pair.sub_shape_id2,
            ..Default::default()
        };
        self.push(EventType::Remove, pair.body1, pair.body2, m);
    }
}

/// Installs a fresh logging listener on the world and returns it.
pub(crate) fn log_contacts(w: &mut PhysicsWorld) -> Arc<LoggingContactListener> {
    let l = LoggingContactListener::new();
    w.set_contact_listener(Some(l.clone()));
    l
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivationEvent {
    Activated(BodyId),
    Deactivated(BodyId),
}

/// Records every activation and deactivation.
#[derive(Default)]
pub(crate) struct LoggingActivationListener {
    log: Mutex<Vec<ActivationEvent>>,
}

impl LoggingActivationListener {
    pub fn count(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    pub fn contains(&self, event: ActivationEvent) -> bool {
        self.log.lock().unwrap().contains(&event)
    }

    pub fn clear(&self) {
        self.log.lock().unwrap().clear();
    }
}

impl BodyActivationListener for LoggingActivationListener {
    fn on_body_activated(&self, id: BodyId, _user_data: u64) {
        self.log
            .lock()
            .unwrap()
            .push(ActivationEvent::Activated(id));
    }

    fn on_body_deactivated(&self, id: BodyId, _user_data: u64) {
        self.log
            .lock()
            .unwrap()
            .push(ActivationEvent::Deactivated(id));
    }
}

/// Installs a fresh activation listener on the world and returns it.
pub(crate) fn log_activations(w: &mut PhysicsWorld) -> Arc<LoggingActivationListener> {
    let l = Arc::new(LoggingActivationListener::default());
    w.set_body_activation_listener(Some(l.clone()));
    l
}
