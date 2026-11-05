//! The `luna.physics` module: rigid bodies as POD components, simulated by a `luna-physics`
//! world on a fixed timestep and kept in sync with the entities' `Transform`.
//!
//! - **sync-in** (`PreUpdate`): creates bodies for new `RigidBody` entities in one batch, removes
//!   the bodies of despawned entities or removed components, and applies `Transform` and
//!   `Velocity` values that differ from the body (a moved kinematic body is driven there with
//!   `move_kinematic`, other bodies are placed there).
//! - **step** (`Update`): runs fixed steps for the frame time in `Time` (one step per update when
//!   there is no `Time` resource).
//! - **sync-out** (`PostUpdate`): writes `Transform` and `Velocity` of awake bodies and of bodies
//!   that fell asleep since the last frame, so sleeping and static bodies keep their change ticks.

mod caps;

use std::collections::BTreeMap;
use std::sync::Mutex;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, Stage, World, component};
use luna_physics::body::{
    Activation, BodyCreationSettings, BodyId, MotionQuality, OverrideMassProperties,
};
use luna_physics::collision::{
    AllHitCollector, CollidePointResult, CollideShapeResult, CollideShapeSettings,
    DefaultShapeFilter, RayCastResult,
};
use luna_physics::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterfaceTable, NoFilter, ObjectLayerPairFilterTable,
    ObjectVsBroadPhaseLayerFilterTable,
};
use luna_physics::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use luna_physics::query::RRayCast;
use luna_physics::settings::PhysicsSettings;
use luna_physics::shape::{
    BoxShape, BoxShapeSettings, CapsuleShape, CapsuleShapeSettings, CylinderShape,
    CylinderShapeSettings, ShapeRef, ShapeSettings, SphereShape, SphereShapeSettings,
};
use luna_physics::state::{StateRecorder, StateRecorderState};
use luna_physics::stream::{StreamIn, StreamOut, StreamReader};
use luna_physics::world::PhysicsWorld;
use luna_platform::{Instant, Time, log};
use luna_renderer::Transform;

pub use luna_physics;
pub use luna_physics::body::MotionType;

/// Name of the physics module.
pub const PHYSICS: &str = "luna.physics";

/// Object layer of bodies that never move; they do not collide with each other.
pub const LAYER_NON_MOVING: u32 = 0;
/// Object layer of kinematic and dynamic bodies; they collide with everything.
pub const LAYER_MOVING: u32 = 1;
const NUM_LAYERS: u32 = 2;
const MAX_BODIES: u32 = 65536;

component! {
    /// A body simulated by `luna.physics`. It starts at the entity's `Transform` (scale is
    /// ignored) with the entity's `Velocity`, if any. `shape` is a [`PhysicsShapes`] handle,
    /// `motion_type` 0 static, 1 kinematic, 2 dynamic, `motion_quality` 0 discrete, 1 linear cast
    /// (continuous collision), `layer` [`LAYER_NON_MOVING`] or [`LAYER_MOVING`]. A `mass` of 0
    /// takes the mass from the shape (density 1000 kg/m³). Changes after the body exists are not
    /// applied; remove `PhysicsBody` to rebuild the body from it.
    pub struct RigidBody {
        pub shape: u32,
        pub motion_type: u32,
        pub motion_quality: u32,
        pub layer: u32,
        pub mass: f32,
        pub friction: f32,
        pub restitution: f32,
        pub linear_damping: f32,
        pub angular_damping: f32,
        pub gravity_factor: f32,
        pub sensor: bool,
        pub allow_sleeping: bool,
    }
}

impl RigidBody {
    /// A body with the default material (friction 0.2, no restitution), damping and layer.
    pub fn new(shape: u32, motion_type: MotionType) -> Self {
        RigidBody {
            shape,
            motion_type: motion_type as u32,
            motion_quality: 0,
            layer: if motion_type == MotionType::Static {
                LAYER_NON_MOVING
            } else {
                LAYER_MOVING
            },
            mass: 0.0,
            friction: 0.2,
            restitution: 0.0,
            linear_damping: 0.05,
            angular_damping: 0.05,
            gravity_factor: 1.0,
            sensor: false,
            allow_sleeping: true,
        }
    }

    pub fn motion(&self) -> Option<MotionType> {
        [
            MotionType::Static,
            MotionType::Kinematic,
            MotionType::Dynamic,
        ]
        .get(self.motion_type as usize)
        .copied()
    }
}

component! {
    /// The body of a `RigidBody` entity, written by the module (`BodyId` bits). 0 means the body
    /// could not be created (unknown shape, bad layer or motion type, or a full world).
    pub struct PhysicsBody {
        pub id: u64,
    }
}

component! {
    /// Linear (m/s) and angular (rad/s) velocity of a body. Written by the module every frame the
    /// body is awake; a value set by a game or agent is applied to the body.
    pub struct Velocity {
        pub linear: [f32; 3],
        pub angular: [f32; 3],
    }
}

impl Default for Velocity {
    fn default() -> Self {
        Velocity {
            linear: [0.0; 3],
            angular: [0.0; 3],
        }
    }
}

/// A primitive shape described by its dimensions (meters).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeDesc {
    Box {
        half_extents: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
    /// A cylinder of `half_height` with hemispheres of `radius` on both ends, along Y.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    /// Along Y.
    Cylinder {
        half_height: f32,
        radius: f32,
    },
}

impl ShapeDesc {
    /// Builds the shape, rejecting non-positive or non-finite sizes.
    pub fn create(&self) -> Result<ShapeRef, String> {
        let sizes: &[f32] = match self {
            ShapeDesc::Box { half_extents } => half_extents,
            ShapeDesc::Sphere { radius } => &[*radius],
            ShapeDesc::Capsule {
                half_height,
                radius,
            }
            | ShapeDesc::Cylinder {
                half_height,
                radius,
            } => &[*half_height, *radius],
        };
        if !sizes.iter().all(|s| s.is_finite() && *s > 0.0) {
            return Err(format!("shape sizes must be positive numbers: {self:?}"));
        }
        let settings: Box<dyn ShapeSettings> = match *self {
            ShapeDesc::Box { half_extents } => {
                let mut s = BoxShapeSettings::new(Vec3A::from_array(half_extents));
                // Thin boxes would otherwise be rounded away entirely.
                s.convex_radius = s.convex_radius.min(0.5 * s.half_extent.min_element());
                Box::new(s)
            }
            ShapeDesc::Sphere { radius } => Box::new(SphereShapeSettings::new(radius)),
            ShapeDesc::Capsule {
                half_height,
                radius,
            } => Box::new(CapsuleShapeSettings::new(half_height, radius)),
            ShapeDesc::Cylinder {
                half_height,
                radius,
            } => {
                let mut s = CylinderShapeSettings::new(half_height, radius);
                s.convex_radius = s.convex_radius.min(0.5 * half_height.min(radius));
                Box::new(s)
            }
        };
        settings.create().map_err(|e| e.0)
    }

    /// The description of a primitive shape, `None` for other shapes.
    pub fn of(shape: &ShapeRef) -> Option<ShapeDesc> {
        if let Some(b) = shape.downcast_ref::<BoxShape>() {
            return Some(ShapeDesc::Box {
                half_extents: b.half_extent().to_array(),
            });
        }
        if let Some(s) = shape.downcast_ref::<SphereShape>() {
            return Some(ShapeDesc::Sphere { radius: s.radius() });
        }
        if let Some(c) = shape.downcast_ref::<CapsuleShape>() {
            return Some(ShapeDesc::Capsule {
                half_height: c.half_height_of_cylinder(),
                radius: c.radius(),
            });
        }
        let c = shape.downcast_ref::<CylinderShape>()?;
        Some(ShapeDesc::Cylinder {
            half_height: c.half_height(),
            radius: c.radius(),
        })
    }
}

/// Shapes that `RigidBody::shape` refers to by index. World data: it survives the module being
/// disabled.
#[derive(Default)]
pub struct PhysicsShapes {
    shapes: Vec<ShapeRef>,
}

impl PhysicsShapes {
    pub fn add(&mut self, shape: ShapeRef) -> u32 {
        self.shapes.push(shape);
        self.shapes.len() as u32 - 1
    }

    pub fn add_desc(&mut self, desc: ShapeDesc) -> Result<u32, String> {
        Ok(self.add(desc.create()?))
    }

    pub fn get(&self, handle: u32) -> Option<&ShapeRef> {
        self.shapes.get(handle as usize)
    }

    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }
}

/// The simulation state, a World resource while `luna.physics` is enabled.
pub struct Physics {
    /// The simulated world. Poses and velocities changed here directly are overwritten by the
    /// entity's `Transform` and `Velocity` unless [`Physics::write_back`] copies them over.
    pub world: PhysicsWorld,
    /// Seconds per fixed step.
    pub fixed_dt: f32,
    /// Collision steps per fixed step.
    pub collision_steps: u32,
    /// Fixed steps one frame may run; time beyond that is dropped so a slow frame cannot snowball.
    pub max_steps_per_frame: u32,
    /// While paused, only explicit steps (`physics.step`) advance the simulation.
    pub paused: bool,
    accumulator: f32,
    entities: BTreeMap<BodyId, Entity>,
    /// Bodies awake after the last sync-out.
    awake: Vec<BodyId>,
    /// Poses that moved kinematic bodies reach in the next fixed step.
    kinematic_targets: Vec<(BodyId, RVec3, Quat)>,
    steps: u64,
    step_ms: f32,
}

impl Default for Physics {
    fn default() -> Self {
        Self::new()
    }
}

impl Physics {
    /// An empty world with two object layers (non-moving, moving), Jolt's default settings and
    /// 60 fixed steps per second.
    pub fn new() -> Self {
        let mut pairs = ObjectLayerPairFilterTable::new(NUM_LAYERS);
        pairs.enable_collision(LAYER_MOVING as u16, LAYER_MOVING as u16);
        pairs.enable_collision(LAYER_MOVING as u16, LAYER_NON_MOVING as u16);
        let mut bp = BroadPhaseLayerInterfaceTable::new(NUM_LAYERS, NUM_LAYERS);
        bp.map_object_to_broad_phase_layer(LAYER_NON_MOVING as u16, BroadPhaseLayer(0));
        bp.map_object_to_broad_phase_layer(LAYER_MOVING as u16, BroadPhaseLayer(1));
        let obj_vs_bp =
            ObjectVsBroadPhaseLayerFilterTable::new(&bp, NUM_LAYERS, &pairs, NUM_LAYERS);
        Physics {
            world: PhysicsWorld::new(MAX_BODIES, bp, obj_vs_bp, pairs),
            fixed_dt: 1.0 / 60.0,
            collision_steps: 1,
            max_steps_per_frame: 4,
            paused: false,
            accumulator: 0.0,
            entities: BTreeMap::new(),
            awake: Vec::new(),
            kinematic_targets: Vec::new(),
            steps: 0,
            step_ms: 0.0,
        }
    }

    /// The entity whose body this is.
    pub fn entity(&self, body: BodyId) -> Option<Entity> {
        self.entities.get(&body).copied()
    }

    /// Fixed steps run so far.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Wall time of the fixed steps of the last frame that ran any, in milliseconds.
    pub fn step_ms(&self) -> f32 {
        self.step_ms
    }

    pub fn stats(&self) -> PhysicsStats {
        let active = self.world.active_bodies().len() as u32;
        // Island and contact counts are kept from the last step that had awake bodies.
        let (islands, contacts) = if active == 0 {
            (0, 0)
        } else {
            (
                self.world.num_islands() as u32,
                self.world.num_contact_constraints() as u32,
            )
        };
        PhysicsStats {
            bodies: self.world.num_bodies(),
            active_bodies: active,
            islands,
            contacts,
            step_ms: self.step_ms,
            steps: self.steps,
        }
    }

    /// The first body the ray from `origin` along `direction` hits within `max_distance`.
    pub fn raycast(&self, origin: Vec3A, direction: Vec3A, max_distance: f32) -> Option<RayHit> {
        let dir = direction.try_normalize()? * max_distance;
        let ray = RRayCast::new(to_rvec3(origin), dir);
        let mut hit = RayCastResult::default();
        let query = self.world.narrow_phase_query();
        if !query.cast_ray(&ray, &mut hit, &NoFilter, &NoFilter, &NoFilter) {
            return None;
        }
        let point = ray.point_on_ray(hit.fraction);
        let body = self.world.body(hit.body_id)?;
        Some(RayHit {
            entity: self.entity(hit.body_id)?,
            distance: hit.fraction * max_distance,
            point: to_vec3a(point).to_array(),
            normal: body
                .world_space_surface_normal(hit.sub_shape_id2, point)
                .to_array(),
        })
    }

    /// Entities whose shapes contain `point`, in id order.
    pub fn overlap_point(&self, point: Vec3A) -> Vec<Entity> {
        let mut hits = AllHitCollector::<CollidePointResult>::new();
        self.world.narrow_phase_query().collide_point(
            to_rvec3(point),
            &mut hits,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        self.entities_of(hits.hits.iter().map(|h| h.body_id))
    }

    /// Entities whose shapes touch `shape` placed at `position` with `rotation`, in id order.
    pub fn overlap_shape(&self, shape: &ShapeRef, position: Vec3A, rotation: Quat) -> Vec<Entity> {
        let mut hits = AllHitCollector::<CollideShapeResult>::new();
        self.world.narrow_phase_query().collide_shape(
            &**shape,
            Vec3A::ONE,
            &Affine3A::from_rotation_translation(rotation, position.into()),
            &CollideShapeSettings::default(),
            to_rvec3(Vec3A::ZERO),
            &mut hits,
            &NoFilter,
            &NoFilter,
            &NoFilter,
            &DefaultShapeFilter,
        );
        self.entities_of(hits.hits.iter().map(|h| h.body_id2))
    }

    fn entities_of(&self, bodies: impl Iterator<Item = BodyId>) -> Vec<Entity> {
        let mut out: Vec<Entity> = bodies.filter_map(|id| self.entity(id)).collect();
        out.sort_by_key(|e| e.to_bits());
        out.dedup();
        out
    }

    /// Runs the fixed steps that `frame_dt` seconds add up to; `None` runs exactly one.
    pub fn advance(&mut self, frame_dt: Option<f32>) {
        if self.paused {
            return;
        }
        let n = match frame_dt {
            None => 1,
            Some(dt) => {
                self.accumulator += dt.max(0.0);
                let n = (self.accumulator / self.fixed_dt).floor();
                self.accumulator -= n * self.fixed_dt;
                (n as u32).min(self.max_steps_per_frame)
            }
        };
        self.run_steps(n);
    }

    /// Runs `n` fixed steps now, paused or not.
    pub fn run_steps(&mut self, n: u32) {
        if n == 0 {
            return;
        }
        let start = Instant::now();
        for i in 0..n {
            for &(id, position, rotation) in &self.kinematic_targets {
                if i == 0 {
                    self.world
                        .move_kinematic(id, position, rotation, self.fixed_dt);
                } else if i == 1 {
                    self.world
                        .set_linear_and_angular_velocity(id, Vec3A::ZERO, Vec3A::ZERO);
                }
            }
            self.world.update(self.fixed_dt, self.collision_steps);
        }
        // A kinematic body moved to a pose stops there.
        for (id, ..) in self.kinematic_targets.drain(..) {
            self.world
                .set_linear_and_angular_velocity(id, Vec3A::ZERO, Vec3A::ZERO);
        }
        self.steps += n as u64;
        self.step_ms = start.elapsed().as_secs_f32() * 1000.0;
    }

    /// Copies the pose and velocity of `entity`'s body into its `Transform` and `Velocity`, so
    /// direct changes to the body are kept.
    pub fn write_back(&self, world: &mut World, entity: Entity) {
        let Some(id) = world.get::<PhysicsBody>(entity).map(|p| body_id(p.id)) else {
            return;
        };
        let Some(body) = self.world.body(id) else {
            return;
        };
        let (position, rotation) = (to_vec3a(body.position()), body.rotation());
        let (v, w) = (body.linear_velocity(), body.angular_velocity());
        if let Some(t) = world.get_mut::<Transform>(entity) {
            t.translation = position.to_array();
            t.rotation = rotation.to_array();
        }
        if let Some(vel) = world.get_mut::<Velocity>(entity) {
            vel.linear = v.to_array();
            vel.angular = w.to_array();
        }
    }
}

/// Counts of the simulation; see `physics.stats`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhysicsStats {
    pub bodies: u32,
    pub active_bodies: u32,
    pub islands: u32,
    pub contacts: u32,
    pub step_ms: f32,
    pub steps: u64,
}

/// The first hit of a ray.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub entity: Entity,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// Spawns an entity with `transform`, `velocity` and `body` using a new shape built from
/// `shape`, and creates its body at once. Fails, spawning nothing, when the body cannot be made.
pub fn spawn_body(
    world: &mut World,
    shape: ShapeDesc,
    mut body: RigidBody,
    transform: Transform,
    velocity: Velocity,
) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    let shapes = world
        .resource_mut::<PhysicsShapes>()
        .ok_or("luna.physics is not running")?;
    body.shape = shapes.add_desc(shape)?;
    let e = world.spawn((transform, body, velocity));
    sync_in(world);
    if world.get::<PhysicsBody>(e).is_some_and(|p| p.id != 0) {
        return Ok(e);
    }
    world.despawn(e);
    Err(format!(
        "no body for {body:?}: the motion type must be 0..=2, the motion quality 0..=1 and the \
         layer {LAYER_NON_MOVING} (static only) or {LAYER_MOVING}"
    ))
}

/// The body of a live entity.
pub fn entity_body(world: &World, entity: Entity) -> Result<BodyId, String> {
    match world.get::<PhysicsBody>(entity) {
        Some(p) if p.id != 0 => Ok(body_id(p.id)),
        _ => Err(format!("entity {} has no physics body", entity.to_bits())),
    }
}

/// Removes the body of `entity` and despawns the entity.
pub fn remove_body(world: &mut World, entity: Entity) -> Result<(), String> {
    entity_body(world, entity)?;
    world.despawn(entity);
    sync_in(world);
    Ok(())
}

/// Applies an impulse (N·s) to a dynamic body, at `point` or at its center of mass, waking it.
/// Returns the new linear and angular velocity.
pub fn apply_impulse(
    world: &mut World,
    entity: Entity,
    impulse: Vec3A,
    point: Option<Vec3A>,
) -> Result<Velocity, String> {
    let id = entity_body(world, entity)?;
    let mut physics = world
        .remove_resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let dynamic = physics.world.body(id).is_some_and(|b| b.is_dynamic());
    if dynamic {
        match point {
            Some(p) => physics.world.add_impulse_at(id, impulse, to_rvec3(p)),
            None => physics.world.add_impulse(id, impulse),
        }
        physics.write_back(world, entity);
    }
    world.insert_resource(physics);
    if !dynamic {
        return Err(format!("entity {} is not a dynamic body", entity.to_bits()));
    }
    Ok(*world.get::<Velocity>(entity).unwrap())
}

/// States saved by `physics.save_state`, by name. World data: it survives the module being
/// disabled.
#[derive(Default)]
pub struct PhysicsSavedStates(pub BTreeMap<String, Vec<u8>>);

/// The simulation state of the running module (every body's pose, velocity and sleep state, the
/// contact cache, constraints and gravity) as bytes for [`restore_state`].
pub fn save_state(world: &World) -> Result<Vec<u8>, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let mut recorder = StateRecorder::new();
    physics
        .world
        .save_state(&mut recorder, StateRecorderState::ALL, None);
    Ok(recorder.into_data())
}

/// Rolls the simulation back to a state from [`save_state`] and writes every body's pose and
/// velocity into its entity. Fails, possibly halfway, when the data is cut off or names a body
/// that no longer exists; bodies created since keep their state.
pub fn restore_state(world: &mut World, data: &[u8]) -> Result<(), String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    sync_in(world);
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let mut recorder = StateRecorder::from_data(data.to_vec());
    let ok = physics.world.restore_state(&mut recorder, None);
    physics.kinematic_targets.clear();
    for &e in physics.entities.values() {
        physics.write_back(world, e);
    }
    physics.awake = physics.world.active_bodies().to_vec();
    world.insert_resource(physics);
    if ok {
        Ok(())
    } else {
        Err("the state does not match the bodies (cut off, or a body was removed since)".into())
    }
}

/// The physics state saved into the World while `luna.physics` is disabled; enabling the module
/// continues from it. The world is kept as bytes: every body's id and creation settings (shapes
/// and materials written once), then its saved state; the module's own bookkeeping stays as is.
pub struct PhysicsSnapshot {
    bodies: Vec<u8>,
    state: Vec<u8>,
    settings: PhysicsSettings,
    /// The module data, with an empty world.
    module: Physics,
}

impl PhysicsSnapshot {
    fn save(mut physics: Physics) -> Self {
        let world = &physics.world;
        let mut bodies = Vec::new();
        let (mut shapes, mut materials, mut filters) = Default::default();
        let ids: Vec<BodyId> = world.bodies().iter().map(|b| b.id()).collect();
        (&mut bodies as &mut dyn StreamOut).write(&(ids.len() as u32));
        for id in ids {
            let out: &mut dyn StreamOut = &mut bodies;
            out.write(&id);
            let body = world.body(id).unwrap();
            body.body_creation_settings().save_with_children(
                out,
                &mut shapes,
                &mut materials,
                &mut filters,
            );
            // Exact, since rebuilding them from the settings inverts the inertia twice.
            let mp = body.motion_properties();
            out.write(&mp.map_or(0.0, |m| m.inverse_mass()));
            out.write(&mp.map_or(Mat3A::ZERO, |m| m.local_space_inverse_inertia()));
        }
        let mut state = StateRecorder::new();
        world.save_state(&mut state, StateRecorderState::ALL, None);
        let settings = *world.settings();
        physics.world = Physics::new().world;
        PhysicsSnapshot {
            bodies,
            state: state.into_data(),
            settings,
            module: physics,
        }
    }

    /// Rebuilds the world: the bodies with their ids, then their state.
    fn restore(self) -> Result<Physics, String> {
        let mut physics = self.module;
        let world = &mut physics.world;
        world.set_settings(self.settings);
        let mut inp = StreamReader::new(&self.bodies);
        let inp: &mut dyn StreamIn = &mut inp;
        let (mut shapes, mut materials, mut filters) = Default::default();
        let n: u32 = inp.read_value();
        let mut ids = Vec::new();
        for _ in 0..n {
            let id: BodyId = inp.read_value();
            let settings = BodyCreationSettings::restore_with_children(
                inp,
                &mut shapes,
                &mut materials,
                &mut filters,
            )
            .map_err(|e| e.0)?;
            let (inv_mass, inv_inertia): (f32, Mat3A) = (inp.read_value(), inp.read_value());
            world
                .create_body_with_id(id, &settings)
                .ok_or("a saved body id is taken")?;
            if let Some(mp) = world.body_mut(id).and_then(|b| b.motion_properties_mut()) {
                mp.set_inverse_mass(inv_mass);
                mp.set_local_space_inverse_inertia(inv_inertia);
            }
            ids.push(id);
        }
        let state = world.add_bodies_prepare(&ids);
        world.add_bodies_finalize(state, Activation::DontActivate);
        if !world.restore_state(&mut StateRecorder::from_data(self.state), None) {
            return Err("the saved physics state does not match its bodies".into());
        }
        Ok(physics)
    }
}

pub(crate) fn body_id(bits: u64) -> BodyId {
    BodyId::new(bits as u32, (bits >> 32) as u32)
}

fn creation_settings(
    rb: &RigidBody,
    shape: &ShapeRef,
    t: &Transform,
    v: &Velocity,
    entity: Entity,
) -> Option<BodyCreationSettings> {
    // A moving body in the non-moving layer would fall through the ground.
    if rb.layer >= NUM_LAYERS
        || (rb.motion()? != MotionType::Static && rb.layer == LAYER_NON_MOVING)
    {
        return None;
    }
    let mut s = BodyCreationSettings::new(
        shape.clone(),
        to_rvec3(Vec3A::from_array(t.translation)),
        Quat::from_array(t.rotation).normalize(),
        rb.motion()?,
        rb.layer as u16,
    );
    s.motion_quality = match rb.motion_quality {
        0 => MotionQuality::Discrete,
        1 => MotionQuality::LinearCast,
        _ => return None,
    };
    s.linear_velocity = Vec3A::from_array(v.linear);
    s.angular_velocity = Vec3A::from_array(v.angular);
    s.user_data = entity.to_bits();
    s.friction = rb.friction;
    s.restitution = rb.restitution;
    s.linear_damping = rb.linear_damping;
    s.angular_damping = rb.angular_damping;
    s.gravity_factor = rb.gravity_factor;
    s.is_sensor = rb.sensor;
    s.allow_sleeping = rb.allow_sleeping;
    if rb.mass > 0.0 {
        s.override_mass_properties = OverrideMassProperties::CalculateInertia;
        s.mass_properties_override.mass = rb.mass;
    }
    Some(s)
}

/// What sync-in found different between an entity and its body.
struct Change {
    entity: Entity,
    id: BodyId,
    pose: Option<(RVec3, Quat)>,
    velocity: Option<(Vec3A, Vec3A)>,
}

/// Creates, removes and updates bodies from the components. Runs in `PreUpdate`; capabilities
/// call it to make their changes take effect at once.
pub fn sync_in(world: &mut World) {
    let Some(mut physics) = world.remove_resource::<Physics>() else {
        return;
    };
    remove_stale_bodies(world, &mut physics);
    create_bodies(world, &mut physics);
    apply_changes(world, &mut physics);
    world.insert_resource(physics);
}

fn remove_stale_bodies(world: &mut World, physics: &mut Physics) {
    let stale: Vec<(BodyId, Entity)> = physics
        .entities
        .iter()
        .map(|(&id, &e)| (id, e))
        .filter(|&(id, e)| {
            let owned = world.get::<PhysicsBody>(e).map(|p| p.id) == Some(id.to_bits());
            !(owned && world.get::<RigidBody>(e).is_some())
        })
        .collect();
    if stale.is_empty() {
        return;
    }
    let ids: Vec<BodyId> = stale.iter().map(|&(id, _)| id).collect();
    physics.world.remove_bodies(&ids);
    physics.world.destroy_bodies(&ids);
    for (id, e) in stale {
        physics.entities.remove(&id);
        if world.get::<PhysicsBody>(e).map(|p| p.id) == Some(id.to_bits()) {
            world.remove::<PhysicsBody>(e);
        }
    }
}

fn create_bodies(world: &mut World, physics: &mut Physics) {
    let mut new = Vec::new();
    world
        .query::<(Entity, &RigidBody, &Transform)>()
        .without::<PhysicsBody>()
        .for_each(world, |(e, rb, t)| new.push((e, *rb, *t)));
    if new.is_empty() {
        return;
    }
    let mut created = Vec::with_capacity(new.len());
    for (e, rb, t) in new {
        let v = world.get::<Velocity>(e).copied().unwrap_or_default();
        let shapes = world.resource::<PhysicsShapes>();
        let shape = shapes.and_then(|s| s.get(rb.shape));
        let id = shape
            .and_then(|shape| creation_settings(&rb, shape, &t, &v, e))
            .and_then(|s| physics.world.create_body(&s));
        match id {
            Some(id) => {
                physics.entities.insert(id, e);
                created.push(id);
            }
            None => log::warn!(
                "luna.physics: no body for entity {e:?}: check its shape handle {}, motion type {}, motion quality {} and layer {}",
                rb.shape,
                rb.motion_type,
                rb.motion_quality,
                rb.layer
            ),
        }
        let bits = id.map_or(0, BodyId::to_bits);
        world.insert(e, (PhysicsBody { id: bits }, v));
    }
    let state = physics.world.add_bodies_prepare(&created);
    physics
        .world
        .add_bodies_finalize(state, Activation::Activate);
}

/// Applies `Transform` and `Velocity` values that differ from the bodies. The comparison runs
/// over parallel row ranges; changes are applied in entity order so the result does not depend
/// on the thread count.
fn apply_changes(world: &mut World, physics: &mut Physics) {
    let changes = Mutex::new(Vec::new());
    let sim = &physics.world;
    world
        .query::<(Entity, &PhysicsBody, &Transform, &Velocity)>()
        .par_for_each(world, |(e, pb, t, v)| {
            let id = body_id(pb.id);
            let Some(body) = sim.body(id) else { return };
            let position = Vec3A::from_array(t.translation);
            let rotation = Quat::from_array(t.rotation);
            let pose = (to_vec3a(body.position()) != position || body.rotation() != rotation)
                .then(|| (to_rvec3(position), rotation.normalize()));
            let (lin, ang) = (Vec3A::from_array(v.linear), Vec3A::from_array(v.angular));
            let velocity = (!body.is_static()
                && (body.linear_velocity() != lin || body.angular_velocity() != ang))
                .then_some((lin, ang));
            if pose.is_some() || velocity.is_some() {
                changes.lock().unwrap().push(Change {
                    entity: e,
                    id,
                    pose,
                    velocity,
                });
            }
        });
    let mut changes = changes.into_inner().unwrap();
    changes.sort_by_key(|c| c.entity.to_bits());
    for c in changes {
        if let Some((lin, ang)) = c.velocity {
            physics
                .world
                .set_linear_and_angular_velocity(c.id, lin, ang);
        }
        let Some((position, rotation)) = c.pose else {
            continue;
        };
        let kinematic = physics
            .world
            .body(c.id)
            .is_some_and(|b| b.motion_type() == MotionType::Kinematic);
        if kinematic {
            physics.kinematic_targets.retain(|&(id, ..)| id != c.id);
            physics.kinematic_targets.push((c.id, position, rotation));
        } else {
            physics
                .world
                .set_position_and_rotation(c.id, position, rotation, Activation::Activate);
        }
    }
}

fn step(world: &mut World) {
    let dt = world.resource::<Time>().map(Time::delta_secs);
    if let Some(physics) = world.resource_mut::<Physics>() {
        physics.advance(dt);
    }
}

/// Writes the pose and velocity of every body that is awake or was awake after the last
/// sync-out into its entity.
pub fn sync_out(world: &mut World) {
    let Some(mut physics) = world.remove_resource::<Physics>() else {
        return;
    };
    let mut ids = std::mem::take(&mut physics.awake);
    ids.extend_from_slice(physics.world.active_bodies());
    ids.sort_unstable();
    ids.dedup();
    for &id in &ids {
        if let Some(e) = physics.entity(id) {
            physics.write_back(world, e);
        }
    }
    ids.clear();
    ids.extend_from_slice(physics.world.active_bodies());
    physics.awake = ids;
    world.insert_resource(physics);
}

/// The `luna.physics` static module.
pub struct PhysicsModule;

impl Module for PhysicsModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(PHYSICS, env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<Transform>();
        world.register::<RigidBody>();
        world.register::<PhysicsBody>();
        world.register::<Velocity>();
        if world.resource::<PhysicsShapes>().is_none() {
            world.insert_resource(PhysicsShapes::default());
        }
        if world.resource::<PhysicsSavedStates>().is_none() {
            world.insert_resource(PhysicsSavedStates::default());
        }
        let physics = match world.remove_resource::<PhysicsSnapshot>() {
            Some(snapshot) => snapshot
                .restore()
                .map_err(|e| ModuleError::Failed(format!("luna.physics: {e}")))?,
            None => world.remove_resource::<Physics>().unwrap_or_default(),
        };
        world.insert_resource(physics);
        ctx.add_system(Stage::PreUpdate, "luna.physics.sync_in", sync_in);
        ctx.add_system(Stage::Update, "luna.physics.step", step);
        ctx.add_system(Stage::PostUpdate, "luna.physics.sync_out", sync_out);
        caps::register(ctx)
    }

    fn unload(&mut self, world: &mut World) {
        if let Some(physics) = world.remove_resource::<Physics>() {
            world.insert_resource(PhysicsSnapshot::save(physics));
        }
    }
}
