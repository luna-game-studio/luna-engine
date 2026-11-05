//! Soft bodies: particles held together by XPBD constraints (edges, dihedral bends, volumes,
//! long range attachments, Cosserat rods) and inflated by pressure.
//!
//! A soft body is a [`Body`] of motion type dynamic whose motion properties carry a
//! [`SoftBodyMotionProperties`]. Its vertices live relative to the body, which follows their
//! bounds. Soft bodies are in the broadphase and have their own active list; the step updates
//! them after the rigid bodies, in parallel, one body per task.

mod motion;
mod serialize;
mod shared_settings;
mod sort;
mod state;
#[cfg(test)]
mod tests;

pub use motion::{SoftBodyMotionProperties, SoftBodyVertex};
pub use serialize::{IdToSharedSettingsMap, SharedSettingsToIdMap};
pub use shared_settings::{
    BendType, DEFAULT_ANGLE_TOLERANCE, DihedralBend, Edge, Face, InvBind, Lra, LraType,
    OptimizationResults, RodBendTwist, RodStretchShear, SkinWeight, Skinned,
    SoftBodySharedSettings, VERTEX_CONSTRAINT_BATCH, Vertex, VertexAttributes, Volume,
};

use std::sync::{Arc, OnceLock};

use rayon::prelude::*;

use crate::body::{Activation, Body, BodyCreationSettings, BodyId, MotionProperties, MotionType};
use crate::disjoint::BodySlots;
use crate::layers::{BroadPhaseLayerInterface, CollisionGroup, ObjectLayer};
use crate::math::{Mat3A, Quat, RVec3, Vec3A, to_rvec3};
use crate::settings::PhysicsSettings;
use crate::shape::{EmptyShape, ShapeRef};
use crate::world::PhysicsWorld;
use motion::SoftBodyStepResult;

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

/// The shape every soft body carries; queries see nothing of a soft body yet.
fn soft_body_shape() -> &'static ShapeRef {
    static SHAPE: OnceLock<ShapeRef> = OnceLock::new();
    SHAPE.get_or_init(|| Arc::new(EmptyShape::new(Vec3A::ZERO)))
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
        let mut b = BodyCreationSettings::new(
            soft_body_shape().clone(),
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

/// Runs one soft body update on `body` (which must be a soft body).
fn update_soft_body(
    body: &mut Body,
    gravity: Vec3A,
    settings: &PhysicsSettings,
    dt: f32,
) -> SoftBodyStepResult {
    let rotation = body.rotation();
    let mp = body.motion_properties_mut().expect("soft bodies move");
    let mut soft = mp.soft.take().expect("not a soft body");
    let result = soft.update(mp, rotation, gravity, settings, dt);
    mp.soft = Some(soft);
    result
}

/// Scratch of the soft body phase, reused every step.
#[derive(Default)]
pub(crate) struct SoftBodyStepBuffers {
    bodies: Vec<BodyId>,
    results: Vec<SoftBodyStepResult>,
    sleeping: Vec<BodyId>,
}

impl SoftBodyStepBuffers {
    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 3] {
        [
            self.bodies.capacity(),
            self.results.capacity(),
            self.sleeping.capacity(),
        ]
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

    /// Updates one soft body right away, outside [`update`](Self::update) and on this thread
    /// (also when it is not in the broadphase, and regardless of sleeping). A soft body that is
    /// in the world is still updated by the step as well.
    pub fn soft_body_custom_update(&mut self, id: BodyId, dt: f32) {
        let (gravity, settings) = (self.gravity, self.settings);
        let Some(body) = self.bodies.get_mut(id).filter(|b| b.is_soft_body()) else {
            return;
        };
        let result = update_soft_body(body, gravity, &settings, dt);
        let position = body.position() + to_rvec3(result.delta_position);
        self.set_position(id, position, Activation::DontActivate);
    }

    /// The soft body step phase: updates every awake soft body (sorted by id, in parallel),
    /// moves it onto its vertices, updates the broadphase and puts resting ones to sleep.
    pub(crate) fn phase_soft_bodies(&mut self, dt: f32) {
        let buffers = &mut self.buffers.soft_bodies;
        buffers.bodies.clear();
        buffers
            .bodies
            .extend_from_slice(self.bodies.active_soft_bodies());
        if buffers.bodies.is_empty() {
            return;
        }
        buffers.bodies.sort_unstable();
        let (gravity, settings) = (self.gravity, &self.settings);
        let slots = BodySlots::new(self.bodies.slots_mut());
        buffers
            .bodies
            .par_iter()
            .with_max_len(1)
            .map(|id| {
                // SAFETY: the ids are unique, so every task has its own body.
                let body = unsafe { slots.get_mut(id.index()) };
                update_soft_body(body, gravity, settings, dt)
            })
            .collect_into_vec(&mut buffers.results);

        buffers.sleeping.clear();
        for (&id, result) in buffers.bodies.iter().zip(&buffers.results) {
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
    }
}
