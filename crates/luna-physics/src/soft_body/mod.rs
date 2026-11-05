//! Soft bodies: particles held together by XPBD constraints (edges, dihedral bends, volumes,
//! skinning, long range attachments, Cosserat rods) and inflated by pressure, colliding with
//! rigid bodies.
//!
//! A soft body is a [`Body`] of motion type dynamic whose motion properties carry a
//! [`SoftBodyMotionProperties`] and whose shape is a [`SoftBodyShape`] (its faces, for queries).
//! Its vertices live relative to the body, which follows their bounds. Soft bodies are in the
//! broadphase and have their own active list; the step updates them after the rigid bodies, in
//! parallel: first every soft body finds the rigid bodies it may touch, then each body is solved
//! (the update groups of a big body in parallel too), and last the velocity changes go to the
//! rigid bodies they hit.

mod collision;
mod motion;
mod serialize;
mod shape;
mod shared_settings;
mod sort;
mod state;
#[cfg(test)]
mod tests;
mod vertex;

pub use collision::{
    SoftBodyContactListener, SoftBodyContactSettings, SoftBodyManifold, SoftBodyValidateResult,
};
pub use motion::SoftBodyMotionProperties;
pub use serialize::{IdToSharedSettingsMap, SharedSettingsToIdMap};
pub use shape::SoftBodyShape;
pub(crate) use shape::{register as register_collision_functions, update_shape};
pub use shared_settings::{
    BendType, DEFAULT_ANGLE_TOLERANCE, DihedralBend, Edge, Face, InvBind, Lra, LraType,
    OptimizationResults, RodBendTwist, RodStretchShear, SkinWeight, Skinned,
    SoftBodySharedSettings, VERTEX_CONSTRAINT_BATCH, Vertex, VertexAttributes, Volume,
};
pub use vertex::SoftBodyVertex;

use std::sync::Arc;

use glam::Mat4;
use rayon::prelude::*;

use crate::body::{
    Activation, Body, BodyCreationSettings, BodyId, BodyManager, MotionProperties, MotionType,
};
use crate::disjoint::BodySlots;
use crate::layers::{BroadPhaseLayerInterface, CollisionGroup, ObjectLayer};
use crate::math::{Mat3A, Quat, RVec3, Vec3A, is_near_zero, to_rvec3};
use crate::settings::PhysicsSettings;
use crate::shape::EmptyShape;
use crate::world::PhysicsWorld;
use collision::{CollideContext, SoftBodyCollisions};
use motion::{SoftBodyStepResult, UpdateContext};

/// Everything needed to create a soft body. Defaults match the reference engine.
#[derive(Clone, Debug)]
pub struct SoftBodyCreationSettings {
    /// Must be optimized.
    pub settings: Arc<SoftBodySharedSettings>,
    pub position: RVec3,
    pub rotation: Quat,
    pub user_data: u64,
    pub object_layer: ObjectLayer,
    pub collision_group: CollisionGroup,
    /// Solver sub steps per collision step.
    pub num_iterations: u32,
    /// dv/dt = -linear_damping * v per vertex.
    pub linear_damping: f32,
    /// Per vertex speed limit (m/s).
    pub max_linear_velocity: f32,
    pub restitution: f32,
    pub friction: f32,
    /// n·R·T of the enclosed gas.
    pub pressure: f32,
    pub gravity_factor: f32,
    pub vertex_radius: f32,
    /// Let the body follow its vertices (off for something attached to the static world).
    pub update_position: bool,
    /// Bake `rotation` into the vertices and keep the body rotation identity (more accurate).
    pub make_rotation_identity: bool,
    pub allow_sleeping: bool,
    pub faces_double_sided: bool,
}

impl SoftBodyCreationSettings {
    pub fn new(
        settings: Arc<SoftBodySharedSettings>,
        position: RVec3,
        rotation: Quat,
        object_layer: ObjectLayer,
    ) -> Self {
        Self {
            settings,
            position,
            rotation,
            user_data: 0,
            object_layer,
            collision_group: CollisionGroup::default(),
            num_iterations: 5,
            linear_damping: 0.1,
            max_linear_velocity: 500.0,
            restitution: 0.0,
            friction: 0.2,
            pressure: 0.0,
            gravity_factor: 1.0,
            vertex_radius: 0.0,
            update_position: true,
            make_rotation_identity: true,
            allow_sleeping: true,
            faces_double_sided: false,
        }
    }
}

impl MotionProperties {
    pub fn soft_body(&self) -> Option<&SoftBodyMotionProperties> {
        self.soft.as_deref()
    }

    pub fn soft_body_mut(&mut self) -> Option<&mut SoftBodyMotionProperties> {
        self.soft.as_deref_mut()
    }

    /// Recomputes mass and inertia from the soft body's vertices (call after changing their
    /// inverse masses). A kinematic vertex makes mass and inertia infinite.
    pub fn calculate_soft_body_mass_and_inertia(&mut self) {
        let soft = self.soft.as_deref().expect("not a soft body");
        match soft.mass_properties() {
            Some(m) => self.set_mass_properties(crate::body::AllowedDofs::ALL, &m),
            None => {
                self.inv_mass = 0.0;
                self.inv_inertia = Mat3A::ZERO;
            }
        }
    }
}

impl Body {
    /// A soft body without id; give it one by adding it to a world.
    pub(crate) fn new_soft(
        s: &SoftBodyCreationSettings,
        bp: &dyn BroadPhaseLayerInterface,
    ) -> Self {
        let rotation = if s.make_rotation_identity {
            Quat::IDENTITY
        } else {
            s.rotation
        };
        // The soft body shape replaces this once the vertices exist.
        let mut b = BodyCreationSettings::new(
            Arc::new(EmptyShape::new(Vec3A::ZERO)),
            s.position,
            rotation,
            MotionType::Dynamic,
            s.object_layer,
        );
        b.user_data = s.user_data;
        b.collision_group = s.collision_group.clone();
        b.friction = s.friction;
        b.restitution = s.restitution;
        b.linear_damping = s.linear_damping;
        b.angular_damping = 0.0;
        b.max_linear_velocity = s.max_linear_velocity;
        b.max_angular_velocity = f32::MAX;
        b.gravity_factor = s.gravity_factor;
        b.allow_sleeping = s.allow_sleeping;
        let mut body = Body::new(&b, bp);
        let mp = body.motion_properties_mut().unwrap();
        mp.soft = Some(Box::new(SoftBodyMotionProperties::new(s)));
        mp.calculate_soft_body_mass_and_inertia();
        body.update_soft_body_shape();
        body.calculate_world_space_bounds();
        body
    }

    pub fn is_soft_body(&self) -> bool {
        self.soft_body().is_some()
    }

    pub fn soft_body(&self) -> Option<&SoftBodyMotionProperties> {
        self.motion_properties()?.soft_body()
    }

    pub fn soft_body_mut(&mut self) -> Option<&mut SoftBodyMotionProperties> {
        self.motion_properties_mut()?.soft_body_mut()
    }

    /// The settings that recreate this soft body (`None` for rigid bodies).
    pub fn soft_body_creation_settings(&self) -> Option<SoftBodyCreationSettings> {
        let mp = self.motion_properties()?;
        let soft = mp.soft_body()?;
        let mut s = SoftBodyCreationSettings::new(
            soft.settings().clone(),
            self.position(),
            self.rotation(),
            self.object_layer(),
        );
        s.user_data = self.user_data();
        s.collision_group = self.collision_group().clone();
        s.friction = self.friction();
        s.restitution = self.restitution();
        s.num_iterations = soft.num_iterations();
        s.linear_damping = mp.linear_damping();
        s.max_linear_velocity = mp.max_linear_velocity();
        s.gravity_factor = mp.gravity_factor();
        s.pressure = soft.pressure();
        s.update_position = soft.update_position();
        s.vertex_radius = soft.vertex_radius();
        s.allow_sleeping = mp.allow_sleeping();
        s.faces_double_sided = soft.faces_double_sided();
        Some(s)
    }
}

/// What every soft body update of a step reads.
struct SoftBodyStep<'a> {
    gravity: Vec3A,
    settings: &'a PhysicsSettings,
    dt: f32,
    listener: Option<&'a dyn SoftBodyContactListener>,
}

/// Runs one soft body update on `body` (which must be a soft body) against what it may collide
/// with, calls the contact listener and refreshes the body's shape.
fn update_soft_body(
    body: &mut Body,
    step: &SoftBodyStep,
    collisions: &mut SoftBodyCollisions,
) -> SoftBodyStepResult {
    let rotation = body.rotation();
    let mp = body.motion_properties_mut().expect("soft bodies move");
    let mut soft = mp.soft.take().expect("not a soft body");
    let ctx = UpdateContext::new(mp, soft.num_iterations(), rotation, step.gravity, step.dt);
    soft.determine_collisions(collisions);
    soft.iterate(mp, &ctx, &mut collisions.shapes);
    let need_callback = std::mem::take(&mut soft.need_contact_callback);
    mp.soft = Some(soft);

    if need_callback && let Some(listener) = step.listener {
        // Only sensors that contain a vertex are reported.
        for i in (0..collisions.sensors.len()).rev() {
            if !collisions.sensors[i].has_contact {
                collisions.sensors.swap_remove(i);
            }
        }
        let soft = body.soft_body().unwrap();
        let manifold = SoftBodyManifold {
            vertices: soft.vertices(),
            collisions,
            ccd_contacts: &soft.ccd_contacts,
        };
        listener.on_soft_body_contact_added(body, &manifold);
    }

    let mp = body.motion_properties_mut().unwrap();
    let mut soft = mp.soft.take().unwrap();
    let result = soft.update_state(mp, &ctx, step.settings);
    mp.soft = Some(soft);
    body.update_soft_body_shape();
    result
}

/// Adds the velocity changes a soft body gave the dynamic bodies it touched (`rotation` is the
/// soft body's), waking those that now move.
fn apply_rigid_body_velocities(
    bodies: &mut BodyManager,
    rotation: Quat,
    collisions: &SoftBodyCollisions,
) {
    for cs in collisions.shapes.iter().filter(|c| c.update_velocities) {
        let Some(body) = bodies.get_mut(cs.body_id).filter(|b| !b.is_static()) else {
            continue;
        };
        let linear =
            body.linear_velocity() + rotation * (cs.linear_velocity - cs.original_linear_velocity);
        let angular = body.angular_velocity()
            + rotation * (cs.angular_velocity - cs.original_angular_velocity);
        body.set_linear_velocity_clamped(linear);
        body.set_angular_velocity_clamped(angular);
        let moving = !is_near_zero(body.linear_velocity(), 1.0e-12)
            || !is_near_zero(body.angular_velocity(), 1.0e-12);
        if !body.is_active() && moving && body.is_in_broad_phase() {
            bodies.activate_bodies(&[cs.body_id]);
        }
    }
}

/// Scratch of the soft body phase, reused every step.
#[derive(Default)]
pub(crate) struct SoftBodyStepBuffers {
    bodies: Vec<BodyId>,
    /// What each soft body (in `bodies` order) may collide with.
    collisions: Vec<SoftBodyCollisions>,
    results: Vec<SoftBodyStepResult>,
    sleeping: Vec<BodyId>,
}

impl SoftBodyStepBuffers {
    #[cfg(test)]
    pub fn capacities(&self) -> Vec<usize> {
        let mut c = vec![
            self.bodies.capacity(),
            self.collisions.capacity(),
            self.results.capacity(),
            self.sleeping.capacity(),
        ];
        for col in &self.collisions {
            c.extend(col.capacities());
        }
        c
    }
}

impl PhysicsWorld {
    /// Creates a soft body (not yet in the broadphase); `None` when all body slots are taken.
    pub fn create_soft_body(&mut self, settings: &SoftBodyCreationSettings) -> Option<BodyId> {
        let body = self.create_soft_body_without_id(settings);
        self.bodies.add_body(body).ok()
    }

    /// Creates a soft body outside the world; `assign_body_id` brings it in.
    pub fn create_soft_body_without_id(&self, settings: &SoftBodyCreationSettings) -> Body {
        Body::new_soft(settings, self.broad_phase_layer_interface())
    }

    pub fn create_and_add_soft_body(
        &mut self,
        settings: &SoftBodyCreationSettings,
        activation: Activation,
    ) -> Option<BodyId> {
        let id = self.create_soft_body(settings)?;
        self.add_body(id, activation);
        Some(id)
    }

    /// Awake soft bodies, in no particular order.
    pub fn active_soft_bodies(&self) -> &[BodyId] {
        self.bodies.active_soft_bodies()
    }

    /// Hears about soft bodies touching rigid bodies and sensors.
    pub fn set_soft_body_contact_listener(
        &mut self,
        listener: Option<Arc<dyn SoftBodyContactListener>>,
    ) {
        self.soft_body_contact_listener = listener;
    }

    pub fn soft_body_contact_listener(&self) -> Option<&Arc<dyn SoftBodyContactListener>> {
        self.soft_body_contact_listener.as_ref()
    }

    /// Skins soft body `id` to `joint_matrices` (relative to its center of mass transform), see
    /// [`SoftBodyMotionProperties::skin_vertices`]; queries see hard skinned vertices at once.
    pub fn skin_soft_body_vertices(
        &mut self,
        id: BodyId,
        joint_matrices: &[Mat4],
        hard_skin_all: bool,
    ) {
        let Some(body) = self.bodies.get_mut(id).filter(|b| b.is_soft_body()) else {
            return;
        };
        let (position, rotation) = (body.center_of_mass_position(), body.rotation());
        body.soft_body_mut().unwrap().skin_vertices(
            position,
            rotation,
            joint_matrices,
            hard_skin_all,
        );
        body.update_soft_body_shape();
    }

    fn soft_body_collide_context(&self) -> CollideContext<'_> {
        CollideContext {
            bodies: &self.bodies,
            broad_phase: &self.broad_phase,
            obj_vs_bp: &*self.obj_vs_bp,
            pair_filter: &*self.pair_filter,
            listener: self.soft_body_contact_listener.as_deref(),
            combine_friction: self.contacts.combine_friction,
            combine_restitution: self.contacts.combine_restitution,
            sim_shape_filter: self.sim_shape_filter.as_deref(),
        }
    }

    /// Updates one soft body right away, outside [`update`](Self::update) and on this thread
    /// (also when it is not in the broadphase, and regardless of sleeping), colliding with the
    /// rigid bodies as they are. A soft body that is in the world is still updated by the step
    /// as well.
    pub fn soft_body_custom_update(&mut self, id: BodyId, dt: f32) {
        let Some(body) = self.bodies.get(id).filter(|b| b.is_soft_body()) else {
            return;
        };
        let rotation = body.rotation();
        let mut collisions = SoftBodyCollisions::default();
        self.soft_body_collide_context()
            .determine_colliding_shapes(body, &mut collisions);
        let step = SoftBodyStep {
            gravity: self.gravity,
            settings: &self.settings,
            dt,
            listener: self.soft_body_contact_listener.as_deref(),
        };
        let body = self.bodies.get_mut(id).unwrap();
        let result = update_soft_body(body, &step, &mut collisions);
        let position = body.position() + to_rvec3(result.delta_position);
        apply_rigid_body_velocities(&mut self.bodies, rotation, &collisions);
        self.set_position(id, position, Activation::DontActivate);
    }

    /// The soft body step phase: every awake soft body (sorted by id) finds what it may collide
    /// with, then all are updated in parallel, then serially the bodies they hit get their
    /// velocity changes, the soft bodies move onto their vertices, the broadphase is updated and
    /// resting ones go to sleep.
    pub(crate) fn phase_soft_bodies(&mut self, dt: f32) {
        let mut buffers = std::mem::take(&mut self.buffers.soft_bodies);
        buffers.bodies.clear();
        buffers
            .bodies
            .extend_from_slice(self.bodies.active_soft_bodies());
        if buffers.bodies.is_empty() {
            self.buffers.soft_bodies = buffers;
            return;
        }
        buffers.bodies.sort_unstable();
        let n = buffers.bodies.len();
        if buffers.collisions.len() < n {
            buffers.collisions.resize_with(n, Default::default);
        }

        let collide = self.soft_body_collide_context();
        buffers
            .bodies
            .par_iter()
            .zip(buffers.collisions[..n].par_iter_mut())
            .with_max_len(1)
            .for_each(|(&id, collisions)| {
                let body = collide.bodies.get(id).expect("active body exists");
                collide.determine_colliding_shapes(body, collisions);
            });

        let step = SoftBodyStep {
            gravity: self.gravity,
            settings: &self.settings,
            dt,
            listener: self.soft_body_contact_listener.as_deref(),
        };
        let slots = BodySlots::new(self.bodies.slots_mut());
        buffers
            .bodies
            .par_iter()
            .zip(buffers.collisions[..n].par_iter_mut())
            .with_max_len(1)
            .map(|(id, collisions)| {
                // SAFETY: the ids are unique, so every task has its own body, and a task touches
                // no other body.
                let body = unsafe { slots.get_mut(id.index()) };
                update_soft_body(body, &step, collisions)
            })
            .collect_into_vec(&mut buffers.results);

        buffers.sleeping.clear();
        for (k, &id) in buffers.bodies.iter().enumerate() {
            let rotation = self.bodies.get(id).unwrap().rotation();
            apply_rigid_body_velocities(&mut self.bodies, rotation, &buffers.collisions[k]);
            buffers.collisions[k].clear();
            let result = &buffers.results[k];
            let body = self.bodies.get_mut(id).unwrap();
            body.add_position_step(result.delta_position);
            body.calculate_world_space_bounds();
            if result.can_sleep {
                buffers.sleeping.push(id);
            }
        }
        self.broad_phase
            .notify_bodies_aabb_changed(&self.bodies, &buffers.bodies);
        self.bodies.deactivate_bodies(&buffers.sleeping);
        self.buffers.soft_bodies = buffers;
    }
}
