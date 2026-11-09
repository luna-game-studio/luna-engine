//! The physics world: bodies, broadphase, layer setup and settings. Everything goes through
//! `&self` (queries) or `&mut self` (edits), so no body locks are needed.

mod dynamics;
mod state;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::body::{
    Activation, Body, BodyCreationSettings, BodyId, BodyManager, BodyPair, MotionType,
};
use crate::broadphase::{AddState, BroadPhaseQuadTree, BroadPhaseQuery};
use crate::collision::{AllHitCollector, CollisionCollector};
use crate::contact::ContactConstraintManager;
use crate::geometry::AABox;
use crate::layers::{
    BroadPhaseLayerFilter, BroadPhaseLayerInterface, ObjectLayer, ObjectLayerFilter,
    ObjectLayerPairFilter, ObjectVsBroadPhaseLayerFilter,
};
use crate::math::{Quat, RVec3, Vec3A};
use crate::query::NarrowPhaseQuery;
use crate::settings::PhysicsSettings;
use crate::step::{
    PhysicsStepListener, SimCollideBodyVsBody, SimShapeFilter, StepBuffers,
    default_sim_collide_body_vs_body,
};

/// Owns the bodies and the broadphase, and decides which layers collide.
pub struct PhysicsWorld {
    pub(crate) bodies: BodyManager,
    pub(crate) broad_phase: BroadPhaseQuadTree,
    bp_interface: Box<dyn BroadPhaseLayerInterface>,
    pub(crate) obj_vs_bp: Box<dyn ObjectVsBroadPhaseLayerFilter>,
    pub(crate) pair_filter: Box<dyn ObjectLayerPairFilter>,
    pub(crate) settings: PhysicsSettings,
    pub(crate) gravity: Vec3A,
    pub(crate) contacts: ContactConstraintManager,
    pub(crate) constraints: crate::constraints::ConstraintManager,
    pub(crate) step_listeners: Vec<Arc<dyn PhysicsStepListener>>,
    pub(crate) sim_collide: SimCollideBodyVsBody,
    pub(crate) sim_shape_filter: Option<Arc<dyn SimShapeFilter>>,
    pub(crate) soft_body_contact_listener:
        Option<Arc<dyn crate::soft_body::SoftBodyContactListener>>,
    pub(crate) previous_step_dt: f32,
    /// Bodies whose contact cache is invalid until the end of the next step.
    pub(crate) bodies_cache_invalid: Vec<BodyId>,
    pub(crate) buffers: StepBuffers,
}

/// Default body pair capacity of the contact cache.
pub const DEFAULT_MAX_BODY_PAIRS: u32 = 65536;
/// Default number of contact constraints per step.
pub const DEFAULT_MAX_CONTACT_CONSTRAINTS: u32 = 10240;

impl PhysicsWorld {
    /// A world with room for `max_bodies` bodies.
    pub fn new(
        max_bodies: u32,
        bp_interface: impl BroadPhaseLayerInterface + 'static,
        obj_vs_bp: impl ObjectVsBroadPhaseLayerFilter + 'static,
        pair_filter: impl ObjectLayerPairFilter + 'static,
    ) -> Self {
        Self {
            bodies: BodyManager::new(max_bodies),
            broad_phase: BroadPhaseQuadTree::new(&bp_interface),
            bp_interface: Box::new(bp_interface),
            obj_vs_bp: Box::new(obj_vs_bp),
            pair_filter: Box::new(pair_filter),
            settings: PhysicsSettings::default(),
            gravity: Vec3A::new(0.0, -9.81, 0.0),
            contacts: ContactConstraintManager::new(
                DEFAULT_MAX_BODY_PAIRS,
                DEFAULT_MAX_CONTACT_CONSTRAINTS,
            ),
            constraints: Default::default(),
            step_listeners: Vec::new(),
            sim_collide: default_sim_collide_body_vs_body,
            sim_shape_filter: None,
            soft_body_contact_listener: None,
            previous_step_dt: 0.0,
            bodies_cache_invalid: Vec::new(),
            buffers: StepBuffers::default(),
        }
    }

    pub fn settings(&self) -> &PhysicsSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: PhysicsSettings) {
        self.settings = settings;
    }

    pub fn broad_phase_layer_interface(&self) -> &dyn BroadPhaseLayerInterface {
        &*self.bp_interface
    }

    pub fn object_vs_broad_phase_layer_filter(&self) -> &dyn ObjectVsBroadPhaseLayerFilter {
        &*self.obj_vs_bp
    }

    pub fn object_layer_pair_filter(&self) -> &dyn ObjectLayerPairFilter {
        &*self.pair_filter
    }

    pub fn bodies(&self) -> &BodyManager {
        &self.bodies
    }

    pub fn body(&self, id: BodyId) -> Option<&Body> {
        self.bodies.get(id)
    }

    /// Mutable access for settings that don't affect the broadphase (user data, friction, ...).
    pub fn body_mut(&mut self, id: BodyId) -> Option<&mut Body> {
        self.bodies.get_mut(id)
    }

    pub fn num_bodies(&self) -> u32 {
        self.bodies.num_bodies()
    }

    pub fn max_bodies(&self) -> u32 {
        self.bodies.max_bodies()
    }

    pub fn broad_phase(&self) -> &BroadPhaseQuadTree {
        &self.broad_phase
    }

    pub fn broad_phase_query(&self) -> &dyn BroadPhaseQuery {
        &self.broad_phase
    }

    pub fn narrow_phase_query(&self) -> NarrowPhaseQuery<'_> {
        NarrowPhaseQuery::new(&self.bodies, &self.broad_phase)
    }

    /// Creates a body (not yet in the broadphase); `None` when all `max_bodies` slots are taken.
    pub fn create_body(&mut self, settings: &BodyCreationSettings) -> Option<BodyId> {
        self.bodies
            .add_body(self.create_body_without_id(settings))
            .ok()
    }

    /// Creates a body with a chosen id; `None` when that slot is taken or out of range.
    pub fn create_body_with_id(
        &mut self,
        id: BodyId,
        settings: &BodyCreationSettings,
    ) -> Option<BodyId> {
        self.bodies
            .add_body_with_id(self.create_body_without_id(settings), id)
            .ok()
    }

    /// Makes the next bodies created without a chosen id take `ids`, in order, while their slots
    /// are free (see [`BodyManager::plan_ids`]): characters and ragdolls made again get the ids
    /// they had.
    pub fn plan_body_ids(&mut self, ids: &[BodyId]) {
        self.bodies.plan_ids(ids);
    }

    /// Creates a body outside the world; `assign_body_id` brings it in, dropping it destroys it.
    pub fn create_body_without_id(&self, settings: &BodyCreationSettings) -> Body {
        Body::new(settings, &*self.bp_interface)
    }

    /// Gives a body made by `create_body_without_id` an id (the next free one, or `id`).
    /// Hands the body back on failure.
    #[allow(clippy::result_large_err)] // the body is handed back on failure
    pub fn assign_body_id(&mut self, body: Body, id: Option<BodyId>) -> Result<BodyId, Body> {
        match id {
            Some(id) => self.bodies.add_body_with_id(body, id),
            None => self.bodies.add_body(body),
        }
    }

    /// Takes a body that is not in the broadphase out of the world, clearing its id.
    pub fn unassign_body_id(&mut self, id: BodyId) -> Option<Body> {
        self.bodies.remove_body(id)
    }

    /// Destroys a body that is not in the broadphase.
    pub fn destroy_body(&mut self, id: BodyId) {
        self.bodies.remove_body(id);
    }

    pub fn destroy_bodies(&mut self, ids: &[BodyId]) {
        for &id in ids {
            self.destroy_body(id);
        }
    }

    /// Adds a body to the broadphase (one-off: add many with `add_bodies_prepare`/`finalize`,
    /// or call `optimize_broad_phase` afterwards, to keep the tree shallow).
    pub fn add_body(&mut self, id: BodyId, activation: Activation) {
        if self.bodies.get(id).is_some_and(|b| !b.is_in_broad_phase()) {
            let state = self.broad_phase.add_bodies_prepare(&self.bodies, &[id]);
            self.add_bodies_finalize(state, activation);
        }
    }

    pub fn create_and_add_body(
        &mut self,
        settings: &BodyCreationSettings,
        activation: Activation,
    ) -> Option<BodyId> {
        let id = self.create_body(settings)?;
        self.add_body(id, activation);
        Some(id)
    }

    /// Builds the broadphase subtrees for a batch of bodies without changing the world, so it
    /// can run beside queries. Drop the state to abort.
    pub fn add_bodies_prepare(&self, ids: &[BodyId]) -> AddState {
        self.broad_phase.add_bodies_prepare(&self.bodies, ids)
    }

    /// Attaches a prepared batch in O(1) per broadphase layer.
    pub fn add_bodies_finalize(&mut self, state: AddState, activation: Activation) {
        let ids: Vec<BodyId> = state.body_ids().collect();
        self.broad_phase.add_bodies_finalize(state);
        for &id in &ids {
            self.bodies.get_mut(id).unwrap().set_in_broad_phase(true);
        }
        if activation == Activation::Activate {
            self.bodies.activate_bodies(&ids);
        }
    }

    /// Takes a body out of the broadphase (deactivating it); it keeps its id.
    pub fn remove_body(&mut self, id: BodyId) {
        self.remove_bodies(&[id]);
    }

    pub fn remove_bodies(&mut self, ids: &[BodyId]) {
        let ids: Vec<BodyId> = ids
            .iter()
            .copied()
            .filter(|&id| self.bodies.get(id).is_some_and(|b| b.is_in_broad_phase()))
            .collect();
        self.bodies.deactivate_bodies(&ids);
        self.broad_phase.remove_bodies(&ids);
        for &id in &ids {
            self.bodies.get_mut(id).unwrap().set_in_broad_phase(false);
        }
    }

    pub fn is_added(&self, id: BodyId) -> bool {
        self.bodies.get(id).is_some_and(|b| b.is_in_broad_phase())
    }

    pub fn activate_body(&mut self, id: BodyId) {
        self.bodies.activate_bodies(&[id]);
    }

    pub fn activate_bodies(&mut self, ids: &[BodyId]) {
        self.bodies.activate_bodies(ids);
    }

    /// Wakes every body whose bounds overlap `aabox`.
    pub fn activate_bodies_in_aabox(
        &mut self,
        aabox: &AABox,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let mut hits = AllHitCollector::new();
        self.broad_phase
            .collide_aabox(aabox, &mut hits, bp_filter, object_filter);
        self.bodies.activate_bodies(&hits.hits);
    }

    pub fn deactivate_body(&mut self, id: BodyId) {
        self.bodies.deactivate_bodies(&[id]);
    }

    pub fn deactivate_bodies(&mut self, ids: &[BodyId]) {
        self.bodies.deactivate_bodies(ids);
    }

    pub fn is_active(&self, id: BodyId) -> bool {
        self.bodies.get(id).is_some_and(|b| b.is_active())
    }

    /// Awake bodies, in no particular order.
    pub fn active_bodies(&self) -> &[BodyId] {
        self.bodies.active_bodies()
    }

    /// Moves a body (no dynamics: it is placed there), grows its broadphase bounds and
    /// optionally wakes it.
    pub fn set_position_and_rotation(
        &mut self,
        id: BodyId,
        position: RVec3,
        rotation: Quat,
        activation: Activation,
    ) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        body.set_position_and_rotation_internal(position, rotation);
        if body.is_in_broad_phase() {
            let wake = activation == Activation::Activate && !body.is_static();
            self.broad_phase
                .notify_bodies_aabb_changed(&self.bodies, &[id]);
            if wake {
                self.bodies.activate_bodies(&[id]);
            }
        }
    }

    /// Like `set_position_and_rotation` but skips bodies that are already there (within
    /// floating point noise).
    pub fn set_position_and_rotation_when_changed(
        &mut self,
        id: BodyId,
        position: RVec3,
        rotation: Quat,
        activation: Activation,
    ) {
        let Some(body) = self.bodies.get(id) else {
            return;
        };
        let moved = (body.position() - position).length_squared() > 1.0e-12;
        if moved || !body.rotation().abs_diff_eq(rotation, 1.0e-6) {
            self.set_position_and_rotation(id, position, rotation, activation);
        }
    }

    pub fn set_position(&mut self, id: BodyId, position: RVec3, activation: Activation) {
        if let Some(rotation) = self.bodies.get(id).map(|b| b.rotation()) {
            self.set_position_and_rotation(id, position, rotation, activation);
        }
    }

    pub fn set_rotation(&mut self, id: BodyId, rotation: Quat, activation: Activation) {
        if let Some(position) = self.bodies.get(id).map(|b| b.position()) {
            self.set_position_and_rotation(id, position, rotation, activation);
        }
    }

    /// Gives a body another shape (its origin stays put), optionally with the new shape's mass
    /// and inertia. Its cached contacts are dropped and its broadphase bounds updated.
    pub fn set_shape(
        &mut self,
        id: BodyId,
        shape: crate::shape::ShapeRef,
        update_mass_properties: bool,
        activation: Activation,
    ) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        if Arc::ptr_eq(body.shape(), &shape) {
            return;
        }
        body.set_shape_internal(shape, update_mass_properties);
        let (in_broad_phase, wake) = (
            body.is_in_broad_phase(),
            activation == Activation::Activate && !body.is_static(),
        );
        self.invalidate_contact_cache(id);
        if in_broad_phase {
            self.broad_phase
                .notify_bodies_aabb_changed(&self.bodies, &[id]);
            if wake {
                self.bodies.activate_bodies(&[id]);
            }
        }
    }

    /// Moves a body to another object layer (and broadphase tree if that changes too).
    pub fn set_object_layer(&mut self, id: BodyId, layer: ObjectLayer) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        if body.object_layer() == layer {
            return;
        }
        body.set_object_layer_internal(layer, &*self.bp_interface);
        if body.is_in_broad_phase() {
            self.broad_phase
                .notify_bodies_layer_changed(&self.bodies, &[id]);
        }
    }

    /// Changes the motion type; making a body static puts it to sleep. A body created static
    /// needs `allow_dynamic_or_kinematic` to become movable.
    pub fn set_motion_type(&mut self, id: BodyId, motion_type: MotionType, activation: Activation) {
        let Some(body) = self.bodies.get(id) else {
            return;
        };
        if motion_type == MotionType::Static && body.is_active() {
            self.bodies.deactivate_bodies(&[id]);
        }
        let body = self.bodies.get_mut(id).unwrap();
        body.set_motion_type(motion_type);
        if motion_type != MotionType::Static
            && activation == Activation::Activate
            && body.is_in_broad_phase()
        {
            self.bodies.activate_bodies(&[id]);
        }
    }

    pub fn set_user_data(&mut self, id: BodyId, user_data: u64) {
        if let Some(b) = self.bodies.get_mut(id) {
            b.set_user_data(user_data);
        }
    }

    pub fn user_data(&self, id: BodyId) -> u64 {
        self.bodies.get(id).map_or(0, |b| b.user_data())
    }

    /// Re-initializes a body from settings; the body must not be in the broadphase.
    pub fn apply_body_creation_settings(&mut self, id: BodyId, settings: &BodyCreationSettings) {
        if let Some(b) = self.bodies.get_mut(id) {
            b.apply_body_creation_settings(settings, &*self.bp_interface);
        }
    }

    /// Rebuilds every broadphase tree; call after adding many bodies one at a time.
    pub fn optimize_broad_phase(&mut self) {
        self.broad_phase.optimize(&self.bodies);
    }

    /// Rebuilds one dirty broadphase tree (what a simulation step does once per step).
    pub fn update_broad_phase(&mut self) {
        let state = self.broad_phase.update_prepare(&self.bodies);
        self.broad_phase.update_finalize(state);
    }

    /// Overlapping pairs of an active body and any other body, each reported once; bounds are
    /// grown by the speculative contact distance.
    pub fn find_colliding_pairs(&self, collector: &mut dyn CollisionCollector<BodyPair>) {
        self.broad_phase.find_colliding_pairs(
            &self.bodies,
            self.bodies.active_bodies(),
            self.settings.speculative_contact_distance,
            &*self.obj_vs_bp,
            &*self.pair_filter,
            collector,
        );
    }

    /// Bounds of everything in the broadphase.
    pub fn bounds(&self) -> AABox {
        self.broad_phase.bounds()
    }
}
