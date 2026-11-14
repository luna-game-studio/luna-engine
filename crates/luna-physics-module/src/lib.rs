//! The `luna.physics` module: rigid bodies as POD components, simulated by a `luna-physics`
//! world and kept in sync with the entities' `Transform`.
//!
//! Its systems run in the `Fixed` stage after `fixed.gameplay`, once per fixed step, in this
//! order (each is also a label other modules order themselves by):
//!
//! - **sync-in**: looks only at the entities the change logs name. It creates bodies for new
//!   `RigidBody` entities in one batch (in entity order), removes the bodies of despawned
//!   entities or removed components, and applies `Transform` and `Velocity` values that differ
//!   from the body (a moved kinematic body is driven there with `move_kinematic`, other bodies
//!   are placed there). Bodies whose shape entity's blob changed get the new shape in place.
//! - **step**: one simulation step of `FixedTime.dt`, unless physics is paused.
//! - **sync-out**: writes `Transform` and `Velocity` of awake bodies and of bodies that fell
//!   asleep since the last sync-out, so sleeping and static bodies keep their change ticks. A pose
//!   or velocity game code wrote into an awake body's `Transform` or `Velocity` since sync-in is
//!   kept, and the next sync-in applies it to the body.
//! - **events**: sends the step's contact and trigger records to the `ContactEvent` and
//!   `TriggerEvent` channels.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod args;
mod caps;
pub mod character;
pub mod codec;
mod debug_draw;
mod events;
pub mod hair;
mod hair_caps;
pub mod joint;
pub mod layers;
pub mod objects;
pub mod query;
pub mod ragdoll;
mod ragdoll_caps;
mod settings;
pub mod soft;
mod soft_caps;
mod state;
pub mod vehicle;
mod vehicle_caps;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest, SlotOwner};
use luna_ecs::{
    CORE, ChangeCursor, ChangeFeed, ChangeLogKey, Disabled, Entity, FIXED_ANCHOR, FixedTime, Poll,
    Prefab, QueryState, Registry, Stage, SystemDesc, component,
};
use luna_physics::body::{
    Activation, AllowedDofs, Body, BodyCreationSettings, BodyId, MotionQuality,
    OverrideMassProperties,
};
use luna_physics::collision::{
    AllHitCollector, ClosestHitCollector, CollidePointResult, CollideShapeResult,
    CollideShapeSettings, DefaultShapeFilter, RayCastResult, ShapeCast, ShapeCastResult,
    ShapeCastSettings,
};
use luna_physics::constraints::{Constraint, ConstraintId};
use luna_physics::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterfaceTable, CollisionGroup, NoFilter, ObjectLayer,
    ObjectLayerPairFilterTable, ObjectVsBroadPhaseLayerFilterTable,
};
use luna_physics::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use luna_physics::query::RRayCast;
use luna_physics::serialize::{IdToMaterialMap, MaterialToIdMap};
use luna_physics::settings::PhysicsSettings as SimSettings;
use luna_physics::shape::{
    BoxShape, BoxShapeSettings, CapsuleShape, CapsuleShapeSettings, CylinderShape,
    CylinderShapeSettings, IdToShapeMap, ShapeRef, ShapeSettings, ShapeToIdMap, SphereShape,
    SphereShapeSettings, restore_shape_with_children, save_shape_with_children,
};
use luna_physics::soft_body::SoftBodyCreationSettings;
use luna_physics::state::{StateRecorder, StateRecorderState};
use luna_physics::stream::{StreamIn, StreamOut, StreamReader};
use luna_physics::world::PhysicsWorld;
use luna_platform::{Instant, log};
use luna_scene::Transform;

pub use debug_draw::{PhysicsDebugDraw, PhysicsDebugSettings};
pub use events::{ContactEvent, TriggerEvent};
pub use layers::{GROUP_FILTER_PAIRS_BLOB, PhysicsGroupFilter};
pub use luna_physics;
pub use luna_physics::body::MotionType;
pub use query::QueryFilter;
pub use settings::PhysicsSettings;
pub use state::{PhysicsCacheMark, PhysicsSavedState, STATE_BLOB, restore_state, save_state};

/// Name of the physics module.
pub const PHYSICS: &str = "luna.physics";

/// Object layer of bodies that never move; they do not collide with each other (default layers).
pub const LAYER_NON_MOVING: u32 = 0;
/// Object layer of kinematic and dynamic bodies; they collide with everything (default layers).
pub const LAYER_MOVING: u32 = 1;
/// `RigidBody::group_filter` of a body without a collision group filter.
pub const NO_GROUP_FILTER: u32 = u32::MAX;
const MAX_BODIES: u32 = 65536;

component! {
    /// A body simulated by `luna.physics`. It starts at the entity's `Transform` (scale is
    /// ignored) with the entity's `Velocity`, if any. `shape` is an entity holding the
    /// [`SHAPE_BLOB`] blob (a body naming none gets no body); editing that blob reshapes every
    /// body naming it at the next sync-in. `motion_type` is 0 static, 1 kinematic, 2 dynamic,
    /// `motion_quality` 0 discrete, 1 linear cast (continuous collision), `layer` an object layer of [`PhysicsLayerTable`] ([`LAYER_NON_MOVING`]
    /// or [`LAYER_MOVING`] by default). A `mass` of 0 takes the mass from the shape (density
    /// 1000 kg/m³). `allowed_dofs` are the degrees of freedom the body moves in: bits 0-2
    /// translation along X, Y, Z, bits 3-5 rotation around X, Y, Z (63 = all, 0x23 = a body in
    /// the XY plane). `group_filter` is the `handle` of the [`PhysicsGroupFilter`] table that
    /// decides which `group_id`/`sub_group_id` pairs collide ([`NO_GROUP_FILTER`], `u32::MAX`,
    /// for none). `num_velocity_steps_override`/`num_position_steps_override` set the solver
    /// iterations of an island this body has a contact in (0 uses the settings; an island runs
    /// the most any of its contact bodies and constraints ask for). `events` holds
    /// [`RigidBody::CONTACTS`] for a body whose contacts are sent as [`ContactEvent`]s; a sensor
    /// sends [`TriggerEvent`]s unless it holds [`RigidBody::NO_TRIGGERS`]. A pair reports when
    /// either body does.
    ///
    /// Changes after the body exists are applied to it at the next sync-in (a change the body
    /// cannot take is logged and ignored); removing `PhysicsBody` rebuilds the body from scratch.
    pub struct RigidBody {
        pub shape: Option<Entity>,
        #[values(static = 0, kinematic = 1, dynamic = 2)]
        pub motion_type: u32,
        #[values(discrete = 0, linear_cast = 1)]
        pub motion_quality: u32,
        pub layer: u32,
        #[unit(kg)]
        pub mass: f32,
        pub friction: f32,
        pub restitution: f32,
        pub linear_damping: f32,
        pub angular_damping: f32,
        pub gravity_factor: f32,
        pub sensor: bool,
        pub allow_sleeping: bool,
        #[flags(
            translation_x = 1,
            translation_y = 2,
            translation_z = 4,
            rotation_x = 8,
            rotation_y = 16,
            rotation_z = 32,
        )]
        pub allowed_dofs: u32,
        pub group_filter: u32,
        pub group_id: u32,
        pub sub_group_id: u32,
        pub num_velocity_steps_override: u32,
        pub num_position_steps_override: u32,
        #[flags(contacts = RigidBody::CONTACTS, no_triggers = RigidBody::NO_TRIGGERS)]
        pub events: u32,
    }
}

impl Default for RigidBody {
    /// A dynamic body on [`LAYER_MOVING`] without a shape, as [`RigidBody::new`] makes it.
    fn default() -> Self {
        RigidBody::new(None, MotionType::Dynamic)
    }
}

impl RigidBody {
    /// `events` bit: send this body's contacts.
    pub const CONTACTS: u32 = 1;
    /// `events` bit: a sensor that sends no triggers.
    pub const NO_TRIGGERS: u32 = 2;

    /// A body with the default material (friction 0.2, no restitution), damping and layer.
    pub fn new(shape: impl Into<Option<Entity>>, motion_type: MotionType) -> Self {
        RigidBody {
            shape: shape.into(),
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
            allowed_dofs: AllowedDofs::ALL.0 as u32,
            group_filter: NO_GROUP_FILTER,
            group_id: CollisionGroup::INVALID_GROUP,
            sub_group_id: CollisionGroup::INVALID_SUB_GROUP,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
            events: 0,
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
        #[unit(m/s)]
        pub linear: [f32; 3],
        #[unit(rad/s)]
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

    /// Builds the shape and spawns a shape entity holding it.
    pub fn spawn(&self, registry: &mut Registry) -> Result<Entity, String> {
        Ok(spawn_shape(registry, &self.create()?))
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

/// The blob of a shape entity: the shape in `luna-physics`' binary format, with its children and
/// materials ([`shape_bytes`]).
pub const SHAPE_BLOB: &str = "luna-physics-module::shape";

/// `shape` in the format of [`SHAPE_BLOB`].
pub fn shape_bytes(shape: &ShapeRef) -> Vec<u8> {
    let mut out = Vec::new();
    save_shape_with_children(
        shape,
        &mut out,
        &mut ShapeToIdMap::new(),
        &mut MaterialToIdMap::new(),
    );
    out
}

/// Reads a shape written by [`shape_bytes`]; fails on bytes that are cut off, corrupt or longer.
pub fn shape_from_bytes(bytes: &[u8]) -> Result<ShapeRef, String> {
    let mut inp = StreamReader::new(bytes);
    let shape = restore_shape_with_children(
        &mut inp,
        &mut IdToShapeMap::new(),
        &mut IdToMaterialMap::new(),
    )
    .map_err(|e| e.0)?
    .ok_or("the shape blob holds no shape")?;
    if !inp.is_eof() {
        return Err("the shape blob holds bytes after the shape".into());
    }
    Ok(shape)
}

/// The shape entity `e` holds, read from its [`SHAPE_BLOB`].
pub fn shape_of(registry: &Registry, e: Entity) -> Option<ShapeRef> {
    shape_from_bytes(registry.blob(e, registry.blob_id(SHAPE_BLOB)?)?).ok()
}

/// Spawns a shape entity holding `shape`.
pub fn spawn_shape(registry: &mut Registry, shape: &ShapeRef) -> Entity {
    let e = registry.spawn_empty();
    let blob = registry.register_blob(SHAPE_BLOB);
    registry.set_blob(e, blob, shape_bytes(shape));
    e
}

/// Spawns a shape entity holding `shape` as the last child of `owner`, so despawning the owner
/// frees it.
pub(crate) fn spawn_owned_shape(
    registry: &mut Registry,
    shape: &ShapeRef,
    owner: Entity,
) -> Entity {
    let e = spawn_shape(registry, shape);
    registry
        .attach(e, owner, None)
        .expect("a new entity attaches under a live one");
    e
}

/// Object layers the [`PhysicsLayerTable`] has room for.
pub const MAX_LAYERS: u32 = 32;

component! {
    /// The object layers and which of them collide, on the `luna.physics` singleton. Layers
    /// `0..count` exist; layer `i` puts its bodies into broadphase layer `broad_phase[i]` (one tree
    /// each), takes only static bodies when bit `i` of `static_only` is set (a moving body there
    /// would pass through the static bodies it should rest on), and collides with layer `j` when
    /// bit `j` of `collides[i]` or bit `i` of `collides[j]` is set.
    ///
    /// A change rebuilds the world at the next sync-in with every body kept (and woken). A table
    /// that is invalid or would leave a body in a layer that no longer exists or allows its motion
    /// type is logged and replaced by the layers the world runs with.
    pub struct PhysicsLayerTable {
        pub count: u32,
        pub static_only: u32,
        pub collides: [u32; 32],
        pub broad_phase: [u8; 32],
    }
}

impl Default for PhysicsLayerTable {
    /// [`LAYER_NON_MOVING`] (static only) and [`LAYER_MOVING`], each its own broadphase layer;
    /// moving bodies collide with everything.
    fn default() -> Self {
        let mut t = PhysicsLayerTable {
            count: 2,
            static_only: 1 << LAYER_NON_MOVING,
            collides: [0; 32],
            broad_phase: [0; 32],
        };
        t.broad_phase[LAYER_MOVING as usize] = 1;
        t.set_collides(LAYER_MOVING, LAYER_MOVING, true);
        t.set_collides(LAYER_MOVING, LAYER_NON_MOVING, true);
        t
    }
}

impl PhysicsLayerTable {
    /// Whether `layer` exists and may hold a body of `motion`.
    pub fn allows(&self, layer: u32, motion: MotionType) -> bool {
        layer < self.count.min(MAX_LAYERS)
            && (motion == MotionType::Static || self.static_only & (1 << layer) == 0)
    }

    /// Whether layers `a` and `b` (below [`MAX_LAYERS`]) collide.
    pub fn collides(&self, a: u32, b: u32) -> bool {
        self.collides[a as usize] & (1 << b) != 0 || self.collides[b as usize] & (1 << a) != 0
    }

    /// Makes layers `a` and `b` (below [`MAX_LAYERS`]) collide or not, in both rows.
    pub fn set_collides(&mut self, a: u32, b: u32, on: bool) {
        for (r, c) in [(a, b), (b, a)] {
            if on {
                self.collides[r as usize] |= 1 << c;
            } else {
                self.collides[r as usize] &= !(1 << c);
            }
        }
    }

    /// Fails when there are no layers or too many, a pair names a layer that does not exist, or
    /// a broadphase layer is the reserved 255.
    fn check(&self) -> Result<(), String> {
        let n = self.count;
        if !(1..=MAX_LAYERS).contains(&n) {
            return Err(format!("need 1 to {MAX_LAYERS} object layers"));
        }
        let all = (0..MAX_LAYERS).flat_map(|a| (0..MAX_LAYERS).map(move |b| (a, b)));
        if let Some((a, b)) = all
            .filter(|&(a, b)| a >= n || b >= n)
            .find(|&(a, b)| self.collides[a as usize] & (1 << b) != 0)
        {
            return Err(format!(
                "layer pair [{a}, {b}] names a layer that does not exist"
            ));
        }
        if self.broad_phase[..n as usize].contains(&BroadPhaseLayer::INVALID.0) {
            return Err("broadphase layer 255 is reserved".into());
        }
        Ok(())
    }
}

/// The simulation state: the cache of `luna.physics` while it is enabled ([`physics_of`]).
pub struct Physics {
    /// The simulated world. Poses and velocities changed here directly are overwritten by the
    /// entity's `Transform` and `Velocity` unless [`Physics::write_back`] copies them over.
    pub world: PhysicsWorld,
    /// Collision steps per fixed step, from [`PhysicsSettings`].
    collision_steps: u32,
    /// While paused ([`PhysicsSettings::paused`]), fixed steps skip the simulation step (sync-in
    /// still applies edits); only `physics.step` advances it.
    paused: bool,
    /// The [`PhysicsSettings`] last applied; `None` until the first sync-in.
    settings: Option<PhysicsSettings>,
    /// The [`PhysicsGroupFilter`] tables by handle.
    filters: BTreeMap<u32, layers::GroupTable>,
    /// Where sync-in stopped reading the change logs of [`PhysicsGroupFilter`] and
    /// [`GROUP_FILTER_PAIRS_BLOB`]; `None` until the first sync-in.
    filter_feed: ChangeFeed,
    /// The body of each `RigidBody` entity.
    owners: BTreeMap<Entity, BodyId>,
    /// The `RigidBody` each body of a `RigidBody` entity was made from or last edited with, by
    /// body index.
    applied: Vec<Option<RigidBody>>,
    /// The `Transform` pose and `Velocity` each body in `applied` and its entity last agreed on,
    /// by body index; sync-out writes the entries of other slots too, and they are never read.
    synced: Vec<(Pose, Motion)>,
    /// Where sync-in stopped reading the change logs of `Transform`, `RigidBody`, `Velocity`,
    /// `PhysicsBody`, `Prefab` and `Disabled` (in that order); `None` until the first sync-in and
    /// after a log overflowed.
    cursors: Option<[ChangeCursor; 6]>,
    /// Entities changed between sync-in and sync-out, for the next sync-in.
    pending: Vec<Entity>,
    layers: PhysicsLayerTable,
    /// Where sync-in stopped reading the change log of `PhysicsLayerTable`; `None` until the
    /// first sync-in.
    layer_feed: ChangeFeed,
    /// The shapes of shape entities that bodies were made from, read from their blobs.
    shapes: BTreeMap<Entity, ShapeRef>,
    /// Where sync-in stopped reading the change log of the shape blob; `None` until the first
    /// sync-in.
    shape_feed: ChangeFeed,
    /// Shapes `spawn_body` made since the last sync-in with the bytes it wrote to their blobs;
    /// sync-in caches those whose blob still holds them, so it does not read them back.
    primed: BTreeMap<Entity, (ShapeRef, Box<[u8]>)>,
    /// Bodies not made because their shape entity had no shape blob, by shape entity; sync-in
    /// makes them when the blob arrives.
    // shortcut: a body restored with `PhysicsBody` 0 from a snapshot taken while it waited does
    // not wait again (a rebuilt cache starts empty); find such bodies in `sync_all` if snapshots
    // taken mid-wait turn up.
    waiting: BTreeMap<Entity, Vec<Entity>>,
    /// Bodies awake after the last sync-out.
    awake: Vec<BodyId>,
    /// Poses that moved kinematic bodies reach in the next fixed step.
    kinematic_targets: Vec<(BodyId, RVec3, Quat)>,
    steps: u64,
    step_ms: f32,
    /// Constraints, characters, vehicles, ragdolls and soft bodies, by entity.
    pub(crate) objects: objects::Objects,
    /// The contact listener installed in `world`.
    contacts: Arc<events::Contacts>,
    /// Records of the fixed steps run since `luna.physics.events` last sent them.
    contact_events: Vec<ContactEvent>,
    trigger_events: Vec<TriggerEvent>,
    /// While a saved state is restored: the body ids each object had, and the lowest slot
    /// above them that may be free, for objects the state does not know.
    plan: BTreeMap<Entity, Vec<BodyId>>,
    spare: u32,
    /// While a saved state is restored: the states of each joint's bodies when it was made.
    made_at: BTreeMap<Entity, Vec<u8>>,
    /// The singleton holds the state `physics.state.save` wrote; the next step takes it off.
    shown: bool,
    /// The rows sync-out writes, kept so each run reuses its buffers and table matches.
    out_rows: Option<OutRows>,
}

/// Accessors of one of the module's caches, found from the Registry it serves.
macro_rules! slot {
    ($slot:ident: $t:ty, $vis:vis $of:ident, $of_mut:ident, $take:ident, $put:ident) => {
        static $slot: luna_app::Slot<$t> = luna_app::Slot::new();

        /// The cache while its module serves `registry` and nobody took it out.
        #[track_caller]
        $vis fn $of(registry: &Registry) -> Option<luna_app::SlotRef<$t>> {
            $slot.read(registry)
        }

        /// The cache for writing, while its module serves `registry` and nobody took it out.
        #[track_caller]
        $vis fn $of_mut(registry: &Registry) -> Option<luna_app::SlotMut<$t>> {
            $slot.write(registry)
        }

        /// Takes the cache out while code needs it and the Registry mutably; put it back after.
        #[allow(dead_code)]
        #[track_caller]
        pub(crate) fn $take(registry: &Registry) -> Option<$t> {
            $slot.take(registry)
        }

        #[allow(dead_code)]
        #[track_caller]
        pub(crate) fn $put(registry: &Registry, value: $t) {
            $slot.put(registry, value);
        }
    };
}
pub(crate) use slot;

slot!(PHYSICS_SLOT: Physics, pub physics_of, physics_of_mut, take_physics, put_physics);
slot!(DEBUG_SLOT: PhysicsDebugDraw, pub debug_draw_of, debug_draw_of_mut, take_debug_draw, put_debug_draw);

impl Default for Physics {
    fn default() -> Self {
        Self::new()
    }
}

impl Physics {
    /// An empty world with the default layers (non-moving, moving) and Jolt's default settings.
    pub fn new() -> Self {
        Self::with_layers(PhysicsLayerTable::default()).expect("the default layers are valid")
    }

    /// An empty world with `layers`; fails when a layer pair names a missing layer, there are
    /// no layers or too many, or a broadphase layer is the reserved 255.
    pub fn with_layers(layers: PhysicsLayerTable) -> Result<Self, String> {
        Self::with_capacity(layers, MAX_BODIES)
    }

    /// An empty world with `layers` and room for `max_bodies` bodies (65,536 by default). Insert
    /// it to [`PhysicsModule::with_physics`] to use it.
    pub fn with_capacity(layers: PhysicsLayerTable, max_bodies: u32) -> Result<Self, String> {
        layers.check()?;
        let n = layers.count;
        let used = &layers.broad_phase[..n as usize];
        let num_bp = used.iter().map(|&b| b as u32 + 1).max().unwrap();
        let mut pairs = ObjectLayerPairFilterTable::new(n);
        for a in 0..n {
            for b in (0..=a).filter(|&b| layers.collides(a, b)) {
                pairs.enable_collision(a as ObjectLayer, b as ObjectLayer);
            }
        }
        let mut bp = BroadPhaseLayerInterfaceTable::new(n, num_bp);
        for (i, &l) in used.iter().enumerate() {
            bp.map_object_to_broad_phase_layer(i as ObjectLayer, BroadPhaseLayer(l));
        }
        let obj_vs_bp = ObjectVsBroadPhaseLayerFilterTable::new(&bp, num_bp, &pairs, n);
        let contacts = Arc::new(events::Contacts::new(max_bodies));
        let mut world = PhysicsWorld::new(max_bodies, bp, obj_vs_bp, pairs);
        world.set_contact_listener(Some(contacts.clone()));
        Ok(Physics {
            world,
            collision_steps: 1,
            paused: false,
            settings: None,
            filters: BTreeMap::new(),
            filter_feed: ChangeFeed::default(),
            owners: BTreeMap::new(),
            applied: Vec::new(),
            synced: Vec::new(),
            cursors: None,
            pending: Vec::new(),
            layers,
            layer_feed: ChangeFeed::default(),
            shapes: BTreeMap::new(),
            shape_feed: ChangeFeed::default(),
            primed: BTreeMap::new(),
            waiting: BTreeMap::new(),
            awake: Vec::new(),
            kinematic_targets: Vec::new(),
            steps: 0,
            step_ms: 0.0,
            objects: objects::Objects::default(),
            contacts,
            contact_events: Vec::new(),
            trigger_events: Vec::new(),
            plan: BTreeMap::new(),
            spare: 0,
            made_at: BTreeMap::new(),
            shown: false,
            out_rows: None,
        })
    }

    /// The layers the world was built with.
    pub fn layers(&self) -> &PhysicsLayerTable {
        &self.layers
    }

    /// The entity whose body this is (kept in the body's user data).
    pub fn entity(&self, body: BodyId) -> Option<Entity> {
        Entity::from_bits(self.world.body(body)?.user_data())
    }

    /// The shape entity `e` holds, read once and kept until its blob changes.
    fn shape(&mut self, registry: &Registry, e: Option<Entity>) -> Option<ShapeRef> {
        let e = e?;
        if let Some(s) = self.shapes.get(&e) {
            return Some(s.clone());
        }
        let bytes = registry.blob(e, registry.blob_id(SHAPE_BLOB)?)?;
        let shape = shape_from_bytes(bytes)
            .inspect_err(|err| log::warn!("luna.physics: entity {e:?} holds no valid shape: {err}"))
            .ok()?;
        self.shapes.insert(e, shape.clone());
        Some(shape)
    }

    fn synced(&self, id: BodyId) -> Option<&(Pose, Motion)> {
        let i = id.index() as usize;
        self.applied.get(i)?.as_ref()?;
        self.synced.get(i)
    }

    fn set_applied(&mut self, id: BodyId, applied: Option<Applied>) {
        let i = id.index() as usize;
        if self.applied.len() <= i {
            self.applied.resize(i + 1, None);
            self.synced.resize(i + 1, Default::default());
        }
        let reports = applied
            .as_ref()
            .is_some_and(|a| events::reports(&a.rigid_body));
        self.contacts.set_reports(id, reports);
        self.applied[i] = applied.map(|a| {
            self.synced[i] = (a.pose, a.velocity);
            a.rigid_body
        });
    }

    /// Fixed steps run so far.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Wall time of the last simulation step, in milliseconds.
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

    /// The first body `filter` lets through that the ray from `origin` along `direction` hits
    /// within `max_distance`.
    pub fn raycast(
        &self,
        origin: Vec3A,
        direction: Vec3A,
        max_distance: f32,
        filter: QueryFilter,
    ) -> Option<RayHit> {
        let dir = direction.try_normalize()? * max_distance;
        let ray = RRayCast::new(to_rvec3(origin), dir);
        let mut hit = RayCastResult::default();
        let query = self.world.narrow_phase_query();
        if !query.cast_ray(&ray, &mut hit, &NoFilter, &filter, &filter) {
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
            sub_shape: hit.sub_shape_id2.value(),
        })
    }

    /// Entities `filter` lets through whose shapes contain `point`, in id order.
    pub fn overlap_point(&self, point: Vec3A, filter: QueryFilter) -> Vec<Entity> {
        let mut hits = AllHitCollector::<CollidePointResult>::new();
        self.world.narrow_phase_query().collide_point(
            to_rvec3(point),
            &mut hits,
            &NoFilter,
            &filter,
            &filter,
            &DefaultShapeFilter,
        );
        self.entities_of(hits.hits.iter().map(|h| h.body_id))
    }

    /// Entities `filter` lets through whose shapes touch `shape` placed at `position` with
    /// `rotation`, in id order.
    pub fn overlap_shape(
        &self,
        shape: &ShapeRef,
        position: Vec3A,
        rotation: Quat,
        filter: QueryFilter,
    ) -> Vec<Entity> {
        let mut hits = AllHitCollector::<CollideShapeResult>::new();
        self.world.narrow_phase_query().collide_shape(
            &**shape,
            Vec3A::ONE,
            &Affine3A::from_rotation_translation(rotation, position.into()),
            &CollideShapeSettings::default(),
            to_rvec3(Vec3A::ZERO),
            &mut hits,
            &NoFilter,
            &filter,
            &filter,
            &DefaultShapeFilter,
        );
        self.entities_of(hits.hits.iter().map(|h| h.body_id2))
    }

    /// The first body `filter` lets through that `shape`, swept from `position`/`rotation`
    /// along `direction` (its length is the distance), touches. A shape that starts in a body
    /// hits it at fraction 0 with the deepest penetration.
    pub fn shape_cast(
        &self,
        shape: &ShapeRef,
        position: Vec3A,
        rotation: Quat,
        direction: Vec3A,
        filter: QueryFilter,
    ) -> Option<ShapeCastHit> {
        let start = Affine3A::from_rotation_translation(rotation, position.into());
        let cast = ShapeCast::from_world_transform(&**shape, Vec3A::ONE, &start, direction);
        let settings = ShapeCastSettings {
            return_deepest_point: true,
            ..Default::default()
        };
        let mut hit = ClosestHitCollector::<ShapeCastResult>::new();
        self.world.narrow_phase_query().cast_shape(
            &cast,
            &settings,
            RVec3::ZERO,
            &mut hit,
            &NoFilter,
            &filter,
            &filter,
            &DefaultShapeFilter,
        );
        let hit = hit.hit?;
        Some(ShapeCastHit {
            entity: self.entity(hit.body_id2)?,
            fraction: hit.fraction,
            distance: hit.fraction * direction.length(),
            point: hit.contact_point_on2.to_array(),
            normal: (-hit.penetration_axis.normalize_or_zero()).to_array(),
            penetration_depth: hit.penetration_depth,
            sub_shape: hit.sub_shape_id2.value(),
        })
    }

    fn entities_of(&self, bodies: impl Iterator<Item = BodyId>) -> Vec<Entity> {
        let mut out: Vec<Entity> = bodies.filter_map(|id| self.entity(id)).collect();
        out.sort_by_key(|e| e.to_bits());
        out.dedup();
        out
    }

    /// Runs one simulation step of `dt` seconds; its contact and trigger records carry `step`.
    pub fn run_step(&mut self, dt: f32, step: u64) {
        // The step's duration is a statistic, never an input of the simulation.
        #[allow(clippy::disallowed_methods)]
        let start = Instant::now();
        for &(id, position, rotation) in &self.kinematic_targets {
            self.world.move_kinematic(id, position, rotation, dt);
        }
        objects::pre_step(self, dt);
        self.world.update(dt, self.collision_steps);
        self.contacts
            .drain(step, &mut self.contact_events, &mut self.trigger_events);
        objects::post_step(self);
        // A kinematic body moved to a pose stops there.
        for (id, ..) in self.kinematic_targets.drain(..) {
            self.world
                .set_linear_and_angular_velocity(id, Vec3A::ZERO, Vec3A::ZERO);
        }
        self.steps += 1;
        self.step_ms = start.elapsed().as_secs_f32() * 1000.0;
    }

    /// Copies the pose and velocity of `entity`'s body into its `Transform` and `Velocity`, so
    /// direct changes to the body are kept. Ragdoll parts are written by their ragdoll.
    pub fn write_back(&mut self, registry: &mut Registry, entity: Entity) {
        if registry.get::<ragdoll::RagdollPart>(entity).is_some() {
            return;
        }
        if let Some(id) = registry.get::<PhysicsBody>(entity).map(|pb| body_id(pb.id)) {
            write_out(registry, self, id, &[], &[]);
        }
    }
}

/// Copies body `id`'s pose and velocity into its entity, if that entity still holds the body.
/// Entities in `moved` keep their `Transform`, those in `spun` their `Velocity` (both sorted).
fn write_out(
    registry: &mut Registry,
    physics: &mut Physics,
    id: BodyId,
    moved: &[Entity],
    spun: &[Entity],
) {
    let Some(body) = physics.world.body(id) else {
        return;
    };
    let Some(e) = Entity::from_bits(body.user_data()) else {
        return;
    };
    if registry.get::<PhysicsBody>(e).map(|b| b.id) != Some(id.to_bits()) {
        return;
    }
    let (pose, motion) = state_of(body);
    let mut synced = physics.synced.get_mut(id.index() as usize);
    if !listed(moved, e)
        && let Some(t) = registry.get_mut::<Transform>(e)
    {
        (t.translation, t.rotation) = pose;
        if let Some(s) = synced.as_deref_mut() {
            s.0 = pose;
        }
    }
    if !listed(spun, e)
        && let Some(v) = registry.get_mut::<Velocity>(e)
    {
        (v.linear, v.angular) = motion;
        if let Some(s) = synced {
            s.1 = motion;
        }
    }
}

/// Whether `e` is in `edited` (sorted).
fn listed(edited: &[Entity], e: Entity) -> bool {
    edited
        .binary_search_by_key(&e.to_bits(), |m| m.to_bits())
        .is_ok()
}

/// `body`'s pose and velocity as `Transform` and `Velocity` hold them.
fn state_of(body: &Body) -> (Pose, Motion) {
    (
        (
            to_vec3a(body.position()).to_array(),
            body.rotation().to_array(),
        ),
        (
            body.linear_velocity().to_array(),
            body.angular_velocity().to_array(),
        ),
    )
}

/// Writes the bodies marked in `todo` (a bit per body slot) into the rows that hold them, in row
/// order, as [`write_out`] would, and unmarks them. Returns how many it wrote; a body
/// whose entity lacks `Transform` or `Velocity` stays marked.
fn write_rows(
    registry: &mut Registry,
    physics: &mut Physics,
    todo: &mut [u64],
    moved: &[Entity],
    spun: &[Entity],
) -> usize {
    let mut rows = (physics.out_rows.take()).unwrap_or_else(|| OutRows(registry.query()));
    let (sim, synced) = (&physics.world, &mut physics.synced);
    let mut done = 0;
    rows.0.for_each(registry, |(e, pb, mut t, mut v)| {
        let id = body_id(pb.id);
        let (word, bit) = (id.index() as usize / 64, 1 << (id.index() % 64));
        if todo.get(word).is_none_or(|w| w & bit == 0) {
            return;
        }
        let Some(body) = sim
            .body(id)
            .filter(|b| Entity::from_bits(b.user_data()) == Some(e))
        else {
            return;
        };
        todo[word] &= !bit;
        done += 1;
        let (pose, motion) = state_of(body);
        let (keep_pose, keep_motion) = (listed(moved, e), listed(spun, e));
        if !keep_pose {
            (t.translation, t.rotation) = pose;
        }
        if !keep_motion {
            (v.linear, v.angular) = motion;
        }
        // Written in one store, and without checking `applied` (an entry outside it is never
        // read): that check would cost a cache miss per body.
        if let Some(s) = synced.get_mut(id.index() as usize) {
            *s = (
                if keep_pose { s.0 } else { pose },
                if keep_motion { s.1 } else { motion },
            );
        }
    });
    physics.out_rows = Some(rows);
    done
}

/// The rows sync-out writes.
struct OutRows(
    QueryState<(
        Entity,
        &'static PhysicsBody,
        &'static mut Transform,
        &'static mut Velocity,
    )>,
);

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
    /// The sub shape id hit.
    pub sub_shape: u32,
}

/// The first hit of a shape cast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeCastHit {
    pub entity: Entity,
    /// Part of the sweep done at the hit, 0 to 1.
    pub fraction: f32,
    pub distance: f32,
    /// Contact point on the body that was hit.
    pub point: [f32; 3],
    /// Surface normal of the body that was hit, towards the cast shape.
    pub normal: [f32; 3],
    /// How deep the shape started inside the body (fraction 0), else 0.
    pub penetration_depth: f32,
    /// The sub shape id hit.
    pub sub_shape: u32,
}

component! {
    /// The live state of a body and the settings it was made with, as `luna.physics.query.v1`
    /// `get_body` reports it. `motion_type` is a `MotionType` index
    /// (static, kinematic, dynamic); `active` (awake), `sensor` and `allow_sleeping` are 0 or 1;
    /// `mass` (kg) is 0 for static and kinematic bodies. `body` holds the `BodyId` bits, `shape`
    /// the `RigidBody::shape` entity, and `bounds_min` and `bounds_max` the world bounds.
    #[derive(Default)]
    pub struct BodyInfo {
        pub body: u64,
        pub shape: Option<Entity>,
        pub motion_type: u32,
        pub motion_quality: u32,
        pub layer: u32,
        pub active: u32,
        pub sensor: u32,
        pub allow_sleeping: u32,
        pub position: [f32; 3],
        pub rotation: [f32; 4],
        pub linear_velocity: [f32; 3],
        pub angular_velocity: [f32; 3],
        pub mass: f32,
        pub friction: f32,
        pub restitution: f32,
        pub gravity_factor: f32,
        pub linear_damping: f32,
        pub angular_damping: f32,
        pub allowed_dofs: u32,
        pub group_id: u32,
        pub sub_group_id: u32,
        pub num_velocity_steps_override: u32,
        pub num_position_steps_override: u32,
        pub bounds_min: [f32; 3],
        pub bounds_max: [f32; 3],
    }
}

/// The body of `entity` as it is in the simulation now.
pub fn body_info(registry: &Registry, entity: Entity) -> Result<BodyInfo, String> {
    let id = entity_body(registry, entity)?;
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let b = physics
        .world
        .body(id)
        .ok_or_else(|| format!("entity {} has no physics body", entity.to_bits()))?;
    let mp = b.motion_properties();
    let group = b.collision_group();
    let bounds = b.world_space_bounds();
    Ok(BodyInfo {
        body: id.to_bits(),
        shape: registry.get::<RigidBody>(entity).and_then(|rb| rb.shape),
        motion_type: b.motion_type() as u32,
        motion_quality: mp.map_or(0, |m| {
            (m.motion_quality() == MotionQuality::LinearCast) as u32
        }),
        layer: b.object_layer() as u32,
        active: b.is_active() as u32,
        sensor: b.is_sensor() as u32,
        position: to_vec3a(b.position()).to_array(),
        rotation: b.rotation().to_array(),
        linear_velocity: b.linear_velocity().to_array(),
        angular_velocity: b.angular_velocity().to_array(),
        mass: mp
            .filter(|m| b.is_dynamic() && m.inverse_mass() > 0.0)
            .map_or(0.0, |m| 1.0 / m.inverse_mass()),
        friction: b.friction(),
        restitution: b.restitution(),
        gravity_factor: mp.map_or(1.0, |m| m.gravity_factor()),
        linear_damping: mp.map_or(0.0, |m| m.linear_damping()),
        angular_damping: mp.map_or(0.0, |m| m.angular_damping()),
        allow_sleeping: b.allow_sleeping() as u32,
        allowed_dofs: mp.map_or(AllowedDofs::ALL, |m| m.allowed_dofs()).0 as u32,
        group_id: group.group_id,
        sub_group_id: group.sub_group_id,
        num_velocity_steps_override: mp.map_or(0, |m| m.num_velocity_steps_override()),
        num_position_steps_override: mp.map_or(0, |m| m.num_position_steps_override()),
        bounds_min: bounds.min.to_array(),
        bounds_max: bounds.max.to_array(),
    })
}

/// Spawns an entity with `transform`, `velocity` and `body` using a new shape entity built from
/// `shape` (a child of the body's entity); the next sync-in creates its body. Fails, spawning
/// nothing, when the description cannot make a body.
pub fn spawn_body(
    registry: &mut Registry,
    shape: ShapeDesc,
    body: RigidBody,
    transform: Transform,
    velocity: Velocity,
) -> Result<Entity, String> {
    // A group filter table spawned since the last sync-in counts.
    layers::sync_group_filters(registry);
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let shape = shape.create()?;
    if !valid(&body, &BodyInputs::new(&physics)) {
        return Err(format!(
            "no body for {body:?}: the motion type must be 0..=2, the motion quality 0..=1, the \
             layer an object layer that allows the motion type (by default {LAYER_NON_MOVING} \
             for static bodies or {LAYER_MOVING}), allowed_dofs 1..=63, group_filter a known \
             handle or {NO_GROUP_FILTER} and the step overrides 0..=255"
        ));
    }
    drop(physics);
    let e = registry.spawn((transform, velocity, body));
    let s = registry.spawn_empty();
    let blob = registry.register_blob(SHAPE_BLOB);
    let bytes = shape_bytes(&shape);
    registry.set_blob(s, blob, bytes.clone());
    registry
        .attach(s, e, None)
        .expect("a new entity attaches under a live one");
    registry.get_mut::<RigidBody>(e).unwrap().shape = Some(s);
    let mut physics = crate::physics_of_mut(registry).unwrap();
    physics.primed.insert(s, (shape, bytes.into()));
    Ok(e)
}

/// The body of a live entity.
pub fn entity_body(registry: &Registry, entity: Entity) -> Result<BodyId, String> {
    match registry.get::<PhysicsBody>(entity) {
        Some(p) if p.id != 0 => Ok(body_id(p.id)),
        _ => Err(format!("entity {} has no physics body", entity.to_bits())),
    }
}

/// Removes the body of `entity` and despawns the entity.
pub fn remove_body(registry: &mut Registry, entity: Entity) -> Result<(), String> {
    entity_body(registry, entity)?;
    registry.despawn(entity);
    sync_in(registry);
    Ok(())
}

/// A copy of the running world to make it again with other layers. The world is kept as bytes:
/// every body's id and creation settings (shapes and materials written once; soft bodies with
/// their shared settings), then its saved state.
/// Constraints are taken out of the world as values (vehicle and path settings cannot be written
/// as bytes) and put back in their order; their state is in the bytes too. The module's own
/// bookkeeping, characters and ragdolls included, stays as is.
pub(crate) struct WorldCopy {
    bodies: Vec<u8>,
    state: Vec<u8>,
    settings: SimSettings,
    /// In constraint list order, with the ids they had.
    constraints: Vec<(ConstraintId, Box<dyn Constraint>)>,
    /// The module data, with an empty world.
    module: Physics,
}

impl WorldCopy {
    pub(crate) fn save(mut physics: Physics) -> Self {
        let world = &physics.world;
        let mut bodies = Vec::new();
        let (mut shapes, mut materials, mut filters, mut shared) = Default::default();
        let ids: Vec<BodyId> = world.bodies().iter().map(|b| b.id()).collect();
        (&mut bodies as &mut dyn StreamOut).write(&(ids.len() as u32));
        for id in ids {
            let out: &mut dyn StreamOut = &mut bodies;
            out.write(&id);
            let body = world.body(id).unwrap();
            if let Some(soft) = body.soft_body_creation_settings() {
                out.write(&true);
                soft.save_with_children(out, &mut shared, &mut materials, &mut filters);
                continue;
            }
            out.write(&false);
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
        // Removing from the back keeps the list order of the others.
        let ids = world.constraints().ids().to_vec();
        let mut constraints: Vec<(ConstraintId, Box<dyn Constraint>)> = ids
            .into_iter()
            .rev()
            .map(|id| (id, physics.world.remove_constraint(id).unwrap()))
            .collect();
        constraints.reverse();
        // The world of an empty module with the same layers (valid: the world was built with them).
        let max_bodies = physics.world.max_bodies();
        physics.world = Physics::with_capacity(physics.layers, max_bodies)
            .expect("the layers built a world before")
            .world;
        physics
            .world
            .set_contact_listener(Some(physics.contacts.clone()));
        WorldCopy {
            bodies,
            state: state.into_data(),
            settings,
            constraints,
            module: physics,
        }
    }

    /// Rebuilds the world: the bodies with their ids, then their state.
    pub(crate) fn restore(self) -> Result<Physics, String> {
        let mut physics = self.module;
        let world = &mut physics.world;
        world.set_settings(self.settings);
        let mut inp = StreamReader::new(&self.bodies);
        let inp: &mut dyn StreamIn = &mut inp;
        let (mut shapes, mut materials, mut filters, mut shared) = Default::default();
        let n: u32 = inp.read_value();
        let mut ids = Vec::new();
        for _ in 0..n {
            let id: BodyId = inp.read_value();
            if inp.read_value::<bool>() {
                let s = SoftBodyCreationSettings::restore_with_children(
                    inp,
                    &mut shared,
                    &mut materials,
                    &mut filters,
                )
                .map_err(|e| e.0)?;
                let body = world.create_soft_body_without_id(&s);
                world
                    .assign_body_id(body, Some(id))
                    .map_err(|_| "a saved body id is taken")?;
                ids.push(id);
                continue;
            }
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
        let map = self
            .constraints
            .into_iter()
            .map(|(old, c)| (old, world.add_constraint(c)))
            .collect();
        physics.objects.remap(&map);
        vehicle::add_step_listeners(&mut physics);
        soft::reapply_vertex_masses(&mut physics);
        if !physics
            .world
            .restore_state(&mut StateRecorder::from_data(self.state), None)
        {
            return Err("the saved physics state does not match its bodies".into());
        }
        Ok(physics)
    }
}

pub(crate) fn body_id(bits: u64) -> BodyId {
    BodyId::new(bits as u32, (bits >> 32) as u32)
}

/// What a `RigidBody` refers to in the Registry, besides its shape.
struct BodyInputs<'a> {
    filters: &'a BTreeMap<u32, layers::GroupTable>,
    layers: &'a PhysicsLayerTable,
}

impl<'a> BodyInputs<'a> {
    fn new(physics: &'a Physics) -> Self {
        BodyInputs {
            filters: &physics.filters,
            layers: &physics.layers,
        }
    }
}

/// Whether `rb` names a motion type its layer allows, a known motion quality and group filter,
/// and holds in-range degrees of freedom and step overrides.
fn valid(rb: &RigidBody, inputs: &BodyInputs) -> bool {
    rb.motion()
        .is_some_and(|m| inputs.layers.allows(rb.layer, m))
        && rb.motion_quality <= 1
        && (1..=AllowedDofs::ALL.0 as u32).contains(&rb.allowed_dofs)
        && rb.num_velocity_steps_override <= 255
        && rb.num_position_steps_override <= 255
        && (rb.group_filter == NO_GROUP_FILTER || inputs.filters.contains_key(&rb.group_filter))
}

/// The settings `rb` makes with `shape`, or `None` when it has no shape or is not [`valid`].
fn creation_settings(
    rb: &RigidBody,
    shape: Option<ShapeRef>,
    inputs: &BodyInputs,
    t: &Transform,
    v: &Velocity,
    entity: Entity,
) -> Option<BodyCreationSettings> {
    let motion = rb.motion()?;
    let shape = shape?;
    if !valid(rb, inputs) {
        return None;
    }
    let group_filter = match rb.group_filter {
        NO_GROUP_FILTER => None,
        handle => Some(inputs.filters.get(&handle)?.filter.clone()),
    };
    let mut s = BodyCreationSettings::new(
        shape,
        to_rvec3(Vec3A::from_array(t.translation)),
        Quat::from_array(t.rotation).normalize(),
        motion,
        rb.layer as ObjectLayer,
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
    s.allowed_dofs = AllowedDofs(rb.allowed_dofs as u8);
    s.collision_group = CollisionGroup {
        group_filter,
        group_id: rb.group_id,
        sub_group_id: rb.sub_group_id,
    };
    s.num_velocity_steps_override = rb.num_velocity_steps_override;
    s.num_position_steps_override = rb.num_position_steps_override;
    if rb.mass > 0.0 {
        s.override_mass_properties = OverrideMassProperties::CalculateInertia;
        s.mass_properties_override.mass = rb.mass;
    }
    Some(s)
}

/// Brings a live body from `old` to `new` in place; `reshape` gives it the shape of `s` even when
/// `new` names the same shape entity. Returns false when only a rebuild can (a body created
/// static has no motion properties to become kinematic or dynamic with).
fn apply_rigid_body(
    physics: &mut Physics,
    id: BodyId,
    (old, new): (&RigidBody, &RigidBody),
    s: &BodyCreationSettings,
    reshape: bool,
) -> bool {
    let w = &mut physics.world;
    let Some(body) = w.body(id) else {
        return true;
    };
    if body.motion_properties().is_none() && s.motion_type != MotionType::Static {
        return false;
    }
    let reshape = reshape || new.shape != old.shape;
    if reshape {
        w.set_shape(id, s.shape.clone(), false, Activation::DontActivate);
    }
    if new.motion_type != old.motion_type {
        w.set_motion_type(id, s.motion_type, Activation::DontActivate);
    }
    w.set_object_layer(id, s.object_layer);
    w.set_motion_quality(id, s.motion_quality);
    w.set_gravity_factor(id, s.gravity_factor);
    let body = w.body_mut(id).unwrap();
    body.set_friction(s.friction);
    body.set_restitution(s.restitution);
    body.set_is_sensor(s.is_sensor);
    body.set_collision_group(s.collision_group.clone());
    if body.motion_properties().is_some() {
        body.set_allow_sleeping(s.allow_sleeping);
        let mp = body.motion_properties_mut().unwrap();
        mp.set_linear_damping(s.linear_damping);
        mp.set_angular_damping(s.angular_damping);
        mp.set_num_velocity_steps_override(s.num_velocity_steps_override);
        mp.set_num_position_steps_override(s.num_position_steps_override);
        let mass_changed = reshape
            || (new.mass, new.allowed_dofs, new.motion_type)
                != (old.mass, old.allowed_dofs, old.motion_type);
        if mass_changed {
            mp.set_mass_properties(s.allowed_dofs, &s.mass_properties());
        }
    }
    if s.motion_type != MotionType::Static {
        w.activate_body(id);
    }
    true
}

/// What a `RigidBody` entity's body was last synced with.
struct Applied {
    /// The `RigidBody` the body was made from or last edited with.
    rigid_body: RigidBody,
    /// The `Transform` pose the entity and the body last agreed on.
    pose: Pose,
    /// The `Velocity` the entity and the body last agreed on.
    velocity: Motion,
}

type Pose = ([f32; 3], [f32; 4]);
type Motion = ([f32; 3], [f32; 3]);

fn pose_of(t: &Transform) -> Pose {
    (t.translation, t.rotation)
}

fn velocity_of(v: &Velocity) -> Motion {
    (v.linear, v.angular)
}

/// What sync-in found different between an entity and its body.
struct Change {
    entity: Entity,
    id: BodyId,
    /// The entity's `Transform` pose.
    pose: Option<Pose>,
    velocity: Option<(Vec3A, Vec3A)>,
    /// The `RigidBody` now, and the one the body was made from when known.
    rigid_body: Option<(RigidBody, Option<RigidBody>)>,
}

/// Applies a changed [`PhysicsLayerTable`], [`PhysicsSettings`] and [`PhysicsGroupFilter`]
/// tables, then creates, removes and updates bodies from the components. It looks only at the
/// entities the change logs of `Transform`, `RigidBody`, `Velocity` and `PhysicsBody` name, and
/// compares every body once on its first run and after a log dropped entries it had not read.
/// Runs in `Fixed`; capabilities and C functions that read the simulation call it to make their
/// changes take effect at once.
pub fn sync_in(registry: &mut Registry) {
    if crate::physics_of(registry).is_some() && !state::marked(registry) {
        state::rebuild(registry);
    }
    layers::sync(registry);
    settings::sync(registry);
    layers::sync_group_filters(registry);
    let Some(mut physics) = crate::take_physics(registry) else {
        return;
    };
    let edited = edited_shapes(registry, &mut physics);
    let mut changed = std::mem::take(&mut physics.pending);
    if read_logs(registry, &mut physics, |_, log| {
        changed.extend_from_slice(log)
    }) {
        changed.sort_unstable_by_key(|e| e.to_bits());
        changed.dedup();
        sync_entities(registry, &mut physics, &changed);
    } else {
        physics.cursors = Some(track_logs(registry));
        sync_all(registry, &mut physics);
    }
    reshape_bodies(registry, &mut physics, &edited);
    objects::sync_after_bodies(registry, &mut physics, &edited);
    // Its own inserts and removals are not changes to look at again.
    skip_own_writes(registry, &mut physics);
    crate::put_physics(registry, physics);
}

/// The shape entities bodies were made from whose shape blob was set or that were despawned
/// since the last sync-in (every one after the log dropped entries), sorted; their shapes are
/// read again when next asked for. Bodies waiting for a shape whose blob arrived lose their
/// `PhysicsBody` of id 0, so this sync-in makes them.
fn edited_shapes(registry: &mut Registry, physics: &mut Physics) -> Vec<Entity> {
    let blob = registry.register_blob(SHAPE_BLOB);
    let (mut edited, arrived): (Vec<Entity>, Vec<Entity>) = match physics
        .shape_feed
        .poll(registry, |_| vec![ChangeLogKey::Blob(blob)])
    {
        Poll::Changed(log) => (log.into_iter()).partition(|e| physics.shapes.contains_key(e)),
        Poll::Nothing => (Vec::new(), Vec::new()),
        Poll::Missed => (
            physics.shapes.keys().copied().collect(),
            physics.waiting.keys().copied().collect(),
        ),
    };
    edited.sort_unstable_by_key(|e| e.to_bits());
    edited.dedup();
    for e in &edited {
        physics.shapes.remove(e);
    }
    for s in arrived {
        if registry.blob(s, blob).is_none() {
            continue;
        }
        for e in physics.waiting.remove(&s).unwrap_or_default() {
            if registry.get::<PhysicsBody>(e).is_some_and(|p| p.id == 0) {
                registry.remove::<PhysicsBody>(e);
            }
        }
    }
    for (e, (shape, bytes)) in std::mem::take(&mut physics.primed) {
        if registry.blob(e, blob) == Some(&bytes[..]) {
            physics.shapes.insert(e, shape);
        }
    }
    edited
}

/// Gives the bodies made from an `edited` shape entity (sorted) its new shape, in entity order. A
/// body whose shape entity is gone or holds no valid shape keeps the shape it has.
fn reshape_bodies(registry: &Registry, physics: &mut Physics, edited: &[Entity]) {
    if edited.is_empty() {
        return;
    }
    let named = |rb: &RigidBody| rb.shape.is_some_and(|s| listed(edited, s));
    let bodies: Vec<(Entity, BodyId, RigidBody)> = physics
        .owners
        .iter()
        .filter_map(|(&e, &id)| {
            let rb = physics.applied.get(id.index() as usize)?.as_ref()?;
            named(rb).then_some((e, id, *rb))
        })
        .collect();
    for (e, id, rb) in bodies {
        let (Some(t), Some(v)) = (registry.get::<Transform>(e), registry.get::<Velocity>(e)) else {
            continue;
        };
        let shape = physics.shape(registry, rb.shape);
        if let Some(s) = creation_settings(&rb, shape, &BodyInputs::new(physics), t, v, e) {
            apply_rigid_body(physics, id, (&rb, &rb), &s, true);
        }
    }
}

fn track_logs(registry: &mut Registry) -> [ChangeCursor; 6] {
    let ids = [
        registry.register::<Transform>(),
        registry.register::<RigidBody>(),
        registry.register::<Velocity>(),
        registry.register::<PhysicsBody>(),
        registry.register::<Prefab>(),
        registry.register::<Disabled>(),
    ];
    ids.map(|id| registry.track_changes(id))
}

/// Hands each log's entities since its cursor to `read` with the log's index (`Transform`,
/// `RigidBody`, `Velocity`, `PhysicsBody`, `Prefab`, `Disabled`), moving the cursors to the logs' ends. False when there
/// are no cursors or a log dropped entries they had not read.
fn read_logs(
    registry: &Registry,
    physics: &mut Physics,
    mut read: impl FnMut(usize, &[Entity]),
) -> bool {
    let Some(cursors) = &mut physics.cursors else {
        return false;
    };
    for (i, cursor) in cursors.iter_mut().enumerate() {
        let Some(log) = registry.read_changes(cursor) else {
            return false;
        };
        read(i, log);
    }
    true
}

/// Moves the cursors past the module's own writes; after an overflow the next sync-in compares
/// every body.
fn skip_own_writes(registry: &Registry, physics: &mut Physics) {
    if !read_logs(registry, physics, |_, _| {}) {
        physics.cursors = None;
    }
}

/// Whether `e` still holds the `RigidBody` and the id of body `id`, and is neither a prefab nor
/// disabled.
fn owns(registry: &Registry, e: Entity, id: BodyId) -> bool {
    registry.get::<PhysicsBody>(e).map(|p| p.id) == Some(id.to_bits())
        && registry.get::<RigidBody>(e).is_some()
        && !tagged(registry, e)
}

/// Prefabs and disabled entities are data, not part of the simulation.
fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

/// Whether `e` needs a body made: it has no `PhysicsBody`, or one naming a body this cache did not
/// make (from a restored or loaded Registry). 0 stays: the body could not be made.
fn unmade(registry: &Registry, physics: &Physics, e: Entity) -> bool {
    registry
        .get::<PhysicsBody>(e)
        .is_none_or(|p| p.id != 0 && !physics.owners.contains_key(&e))
}

/// Syncs the `changed` entities (sorted, no repeats).
fn sync_entities(registry: &mut Registry, physics: &mut Physics, changed: &[Entity]) {
    let stale = changed
        .iter()
        .filter_map(|&e| {
            let &id = physics.owners.get(&e)?;
            (!owns(registry, e, id)).then_some((e, id))
        })
        .collect();
    remove_bodies(registry, physics, stale);
    let new = changed
        .iter()
        .copied()
        .filter(|&e| {
            unmade(registry, physics, e)
                && !tagged(registry, e)
                && registry.get::<RigidBody>(e).is_some()
                && registry.get::<Transform>(e).is_some()
        })
        .collect();
    create_bodies(registry, physics, new);
    let changes = changed
        .iter()
        .filter_map(|&e| {
            compare(
                &physics.world,
                &physics.applied,
                e,
                registry.get(e)?,
                registry.get(e)?,
                registry.get(e)?,
                registry.get(e)?,
            )
        })
        .collect();
    apply_changes(registry, physics, changes);
}

/// Syncs every entity: the first run, and after a change log overflowed. The comparison runs
/// over parallel row ranges; changes are applied in entity order so the result does not depend on
/// the thread count.
fn sync_all(registry: &mut Registry, physics: &mut Physics) {
    let stale = physics
        .owners
        .iter()
        .map(|(&e, &id)| (e, id))
        .filter(|&(e, id)| !owns(registry, e, id))
        .collect();
    remove_bodies(registry, physics, stale);
    let mut new = Vec::new();
    registry
        .query::<(Entity, &RigidBody, &Transform)>()
        .for_each(registry, |(e, ..)| new.push(e));
    new.retain(|&e| unmade(registry, physics, e));
    create_bodies(registry, physics, new);
    let changes = Mutex::new(Vec::new());
    let (sim, applied) = (&physics.world, &physics.applied);
    registry
        .query::<(Entity, &PhysicsBody, &RigidBody, &Transform, &Velocity)>()
        .par_for_each(registry, |(e, pb, rb, t, v)| {
            if let Some(c) = compare(sim, applied, e, pb, rb, t, v) {
                changes.lock().unwrap().push(c);
            }
        });
    let mut changes = changes.into_inner().unwrap();
    changes.sort_by_key(|c| c.entity.to_bits());
    apply_changes(registry, physics, changes);
}

/// Removes the bodies of entities that lost them (despawned, `RigidBody` or `PhysicsBody` removed).
fn remove_bodies(registry: &mut Registry, physics: &mut Physics, stale: Vec<(Entity, BodyId)>) {
    if stale.is_empty() {
        return;
    }
    let ids: Vec<BodyId> = stale.iter().map(|&(_, id)| id).collect();
    objects::destroy_bodies(physics, &ids);
    objects::prune(registry, physics);
    for (e, id) in stale {
        if registry.get::<PhysicsBody>(e).map(|p| p.id) == Some(id.to_bits()) {
            registry.remove::<PhysicsBody>(e);
        }
    }
}

/// Creates the bodies of `new` entities (`RigidBody` and `Transform`, no `PhysicsBody`) in one
/// batch, in entity order so body ids depend only on the order the entities were created.
fn create_bodies(registry: &mut Registry, physics: &mut Physics, mut new: Vec<Entity>) {
    if new.is_empty() {
        return;
    }
    new.sort_unstable_by_key(|e| e.to_bits());
    let shape_blob = registry.register_blob(SHAPE_BLOB);
    let mut created = Vec::with_capacity(new.len());
    for e in new {
        let rb = *registry.get::<RigidBody>(e).unwrap();
        let t = *registry.get::<Transform>(e).unwrap();
        let v = registry.get::<Velocity>(e).copied().unwrap_or_default();
        // shortcut: a body's pose is its local `Transform`, so a body under a parent with a
        // `Transform` would be placed wrongly; refused until bodies read and write the global
        // pose. A parent without one (a scene's root) leaves the local pose the global one.
        let parent = registry
            .parent(e)
            .filter(|&p| registry.get::<Transform>(p).is_some());
        let shape = physics.shape(registry, rb.shape);
        let settings = creation_settings(&rb, shape, &BodyInputs::new(physics), &t, &v, e)
            .filter(|_| parent.is_none());
        let id = settings.and_then(|s| {
            state::plan(physics, e);
            physics.world.create_body(&s)
        });
        match id {
            None if parent.is_some() => log::warn!(
                "luna.physics: no body for entity {e:?}: its parent has a `Transform`, and bodies are roots or under a parent without one"
            ),
            Some(id) => {
                physics.owners.insert(e, id);
                physics.set_applied(
                    id,
                    Some(Applied {
                        rigid_body: rb,
                        pose: pose_of(&t),
                        velocity: velocity_of(&v),
                    }),
                );
                created.push(id);
            }
            None if rb
                .shape
                .is_some_and(|s| registry.blob(s, shape_blob).is_none()) =>
            {
                let s = rb.shape.unwrap();
                log::info!("luna.physics: entity {e:?} waits for a shape on entity {s:?}");
                physics.waiting.entry(s).or_default().push(e);
            }
            None => log::warn!(
                "luna.physics: no body for entity {e:?}: check its shape entity {:?}, motion type {}, motion quality {}, layer {}, allowed DOFs {}, group filter {} and step overrides",
                rb.shape,
                rb.motion_type,
                rb.motion_quality,
                rb.layer,
                rb.allowed_dofs,
                rb.group_filter
            ),
        }
        let bits = id.map_or(0, BodyId::to_bits);
        registry.insert(e, (PhysicsBody { id: bits }, v));
    }
    physics.objects.joint_sync.bodies_added |= !created.is_empty();
    let state = physics.world.add_bodies_prepare(&created);
    physics
        .world
        .add_bodies_finalize(state, Activation::Activate);
}

/// What differs between an entity's `RigidBody`, `Transform` and `Velocity` and its body.
fn compare(
    sim: &PhysicsWorld,
    applied: &[Option<RigidBody>],
    e: Entity,
    pb: &PhysicsBody,
    rb: &RigidBody,
    t: &Transform,
    v: &Velocity,
) -> Option<Change> {
    let id = body_id(pb.id);
    let body = sim.body(id)?;
    let old = applied.get(id.index() as usize).copied().flatten();
    let rigid_body = (old.as_ref() != Some(rb)).then_some((*rb, old));
    let position = Vec3A::from_array(t.translation);
    let rotation = Quat::from_array(t.rotation);
    let pose = (to_vec3a(body.position()) != position || body.rotation() != rotation)
        .then_some(pose_of(t));
    let (lin, ang) = (Vec3A::from_array(v.linear), Vec3A::from_array(v.angular));
    let velocity = (!body.is_static()
        && (body.linear_velocity() != lin || body.angular_velocity() != ang))
        .then_some((lin, ang));
    (pose.is_some() || velocity.is_some() || rigid_body.is_some()).then_some(Change {
        entity: e,
        id,
        pose,
        velocity,
        rigid_body,
    })
}

/// Applies `changes` (in entity order) to the bodies.
fn apply_changes(registry: &mut Registry, physics: &mut Physics, changes: Vec<Change>) {
    let mut rebuild = Vec::new();
    for c in changes {
        if let Some((new, old)) = c.rigid_body {
            match physics.applied.get_mut(c.id.index() as usize) {
                Some(Some(a)) => {
                    *a = new;
                    physics.contacts.set_reports(c.id, events::reports(&new));
                }
                // Unknown (a restored Registry): the body was made from this component.
                _ => {
                    let pose = pose_of(registry.get::<Transform>(c.entity).unwrap());
                    let velocity = velocity_of(registry.get::<Velocity>(c.entity).unwrap());
                    physics.owners.insert(c.entity, c.id);
                    physics.set_applied(
                        c.id,
                        Some(Applied {
                            rigid_body: new,
                            pose,
                            velocity,
                        }),
                    );
                }
            }
            if let Some(old) = old {
                let (t, v) = (
                    registry.get::<Transform>(c.entity),
                    registry.get::<Velocity>(c.entity),
                );
                let shape = physics.shape(registry, new.shape);
                let s = creation_settings(
                    &new,
                    shape,
                    &BodyInputs::new(physics),
                    t.unwrap(),
                    v.unwrap(),
                    c.entity,
                );
                match s {
                    None => log::warn!(
                        "luna.physics: entity {:?} keeps its body: the edited RigidBody is invalid ({new:?})",
                        c.entity
                    ),
                    Some(s) if !apply_rigid_body(physics, c.id, (&old, &new), &s, false) => {
                        rebuild.push((c.entity, c.id));
                        continue;
                    }
                    Some(_) => {}
                }
            }
        }
        if let Some((lin, ang)) = c.velocity {
            if let Some(Some(_)) = physics.applied.get(c.id.index() as usize) {
                physics.synced[c.id.index() as usize].1 = (lin.to_array(), ang.to_array());
            }
            physics
                .world
                .set_linear_and_angular_velocity(c.id, lin, ang);
        }
        let Some(pose) = c.pose else {
            continue;
        };
        if let Some(Some(_)) = physics.applied.get(c.id.index() as usize) {
            physics.synced[c.id.index() as usize].0 = pose;
        }
        let (position, rotation) = (
            to_rvec3(Vec3A::from_array(pose.0)),
            Quat::from_array(pose.1).normalize(),
        );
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
    if rebuild.is_empty() {
        return;
    }
    // Bodies that cannot take their edit in place are made again from their components.
    let ids: Vec<BodyId> = rebuild.iter().map(|&(_, id)| id).collect();
    objects::destroy_bodies(physics, &ids);
    objects::prune(registry, physics);
    for &(e, _) in &rebuild {
        registry.remove::<PhysicsBody>(e);
    }
    create_bodies(
        registry,
        physics,
        rebuild.into_iter().map(|(e, _)| e).collect(),
    );
}

/// One simulation step of `FixedTime.dt`, unless paused.
fn step(registry: &mut Registry) {
    let ft = registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<FixedTime>(c))
        .copied()
        .unwrap_or_default();
    if crate::physics_of(registry).is_some_and(|p| p.shown && !p.paused) {
        crate::physics_of_mut(registry).unwrap().shown = false;
        state::take(registry);
    }
    if let Some(mut physics) = crate::physics_of_mut(registry)
        && !physics.paused
    {
        physics.run_step(ft.dt as f32, ft.step);
    }
}

/// Writes the pose and velocity of every body that is awake or was awake after the last
/// sync-out into its entity. A `Transform` or `Velocity` that game code wrote since sync-in keeps
/// the game's value: the next sync-in applies it to the body. Entities changed since sync-in are
/// kept for the next sync-in; this system's own writes are not.
pub fn sync_out(registry: &mut Registry) {
    let Some(mut physics) = crate::take_physics(registry) else {
        return;
    };
    let (mut changed, mut moved, mut spun) = (Vec::new(), Vec::new(), Vec::new());
    let complete = read_logs(registry, &mut physics, |i, log| {
        changed.extend_from_slice(log);
        match i {
            0 => moved.extend_from_slice(log),
            2 => spun.extend_from_slice(log),
            _ => {}
        }
    });
    if !complete {
        physics.cursors = None;
        moved.clear();
        spun.clear();
    }
    physics.pending.append(&mut changed);
    // Written, not just stamped: the value differs from the one the body was synced with.
    let synced = |e: &Entity| physics.owners.get(e).and_then(|&id| physics.synced(id));
    moved.retain(|e| {
        synced(e)
            .zip(registry.get::<Transform>(*e))
            .is_some_and(|(s, t)| s.0 != pose_of(t))
    });
    spun.retain(|e| {
        synced(e)
            .zip(registry.get::<Velocity>(*e))
            .is_some_and(|(s, v)| s.1 != velocity_of(v))
    });
    moved.sort_unstable_by_key(|e| e.to_bits());
    spun.sort_unstable_by_key(|e| e.to_bits());
    // The bodies to write, a bit per body slot: those awake now, and those awake after the last
    // sync-out and asleep now (they get their resting pose once).
    let mark = |todo: &mut [u64], id: BodyId| {
        let i = id.index() as usize;
        todo[i / 64] |= 1 << (i % 64);
    };
    let marked = |todo: &[u64], id: BodyId| {
        let i = id.index() as usize;
        todo[i / 64] & (1 << (i % 64)) != 0
    };
    let mut todo = vec![0u64; (physics.world.max_bodies() as usize).div_ceil(64)];
    // Bits of neighbouring slots are gathered before they are stored: storing each one would
    // wait on the store before it whenever the slots share a word.
    let (mut word, mut bits) = (0, 0u64);
    for &id in physics.world.active_bodies() {
        let i = id.index() as usize;
        if i / 64 != word {
            todo[word] |= bits;
            (word, bits) = (i / 64, 0);
        }
        bits |= 1 << (i % 64);
    }
    if let Some(w) = todo.get_mut(word) {
        *w |= bits;
    }
    let mut ids = std::mem::take(&mut physics.awake);
    let mut asleep = Vec::new();
    if ids != physics.world.active_bodies() {
        // Only live bodies: a bit stands for whichever body holds the slot now.
        asleep.extend(
            ids.iter()
                .filter(|&&id| !marked(&todo, id) && physics.world.body(id).is_some()),
        );
        ids.clear();
        ids.extend_from_slice(physics.world.active_bodies());
    }
    for &id in &asleep {
        mark(&mut todo, id);
    }
    let mut left = asleep.len() + ids.len() - ragdoll::unmark(&physics, &mut todo);
    // With many bodies to write, one pass over the rows costs less than an entity lookup per body.
    if left * 4 >= physics.owners.len() {
        left -= write_rows(registry, &mut physics, &mut todo, &moved, &spun);
    }
    if left > 0 {
        for &id in asleep.iter().chain(&ids) {
            if marked(&todo, id) {
                write_out(registry, &mut physics, id, &moved, &spun);
            }
        }
    }
    physics.awake = ids;
    objects::sync_out(registry, &mut physics);
    skip_own_writes(registry, &mut physics);
    crate::put_physics(registry, physics);
}

/// The labels of `luna.physics`' systems in the `Fixed` stage, in run order.
pub const LABELS: [&str; 4] = [
    "luna.physics.sync_in",
    "luna.physics.step",
    "luna.physics.sync_out",
    "luna.physics.events",
];

/// The `luna.physics` static module. The instance owns the module's caches, so they outlive a
/// disable (the simulation itself is saved to the state blob and dropped then).
#[derive(Default)]
pub struct PhysicsModule {
    owners: Option<Owners>,
    preset: Option<Physics>,
}

struct Owners {
    physics: SlotOwner<Physics>,
    debug: SlotOwner<PhysicsDebugDraw>,
}

impl PhysicsModule {
    /// The module, simulating in `physics` (for example one from [`Physics::with_capacity`])
    /// when it first loads without a saved state.
    pub fn with_physics(physics: Physics) -> Self {
        PhysicsModule {
            owners: None,
            preset: Some(physics),
        }
    }
}

#[cfg(feature = "module")]
impl Module for PhysicsModule {
    fn manifest(&self) -> ModuleManifest {
        let m = ModuleManifest::new(PHYSICS, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-physics-module/docs")
            .provides_api(codec::CODEC, 0)
            .provides_api(query::QUERY, 0)
            .uses_api(luna_scene::codec_api::NAME, 0);
        LABELS.into_iter().fold(m, |m, l| m.provides_label(l))
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!(
            "crates/luna-physics-module/docs/drop_body.md",
            "crates/luna-physics-module/docs/drop_body.zh-Hans.md",
            "crates/luna-physics-module/docs/objects.md",
            "crates/luna-physics-module/docs/query.md",
            "crates/luna-physics-module/docs/query.zh-Hans.md",
            "crates/luna-physics-module/docs/save_restore.md",
        );
        files.push((
            "crates/luna-physics-module/docs/physics.luna",
            include_str!("../docs/physics.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<Transform>();
        registry.register::<RigidBody>();
        registry.register::<PhysicsBody>();
        registry.register::<Velocity>();
        registry.register::<joint::PhysicsJoint>();
        registry.register::<joint::JointState>();
        joint::JointDesc::register(registry);
        registry.register_blob(joint::PATH_BLOB);
        registry.register::<character::Character>();
        registry.register::<character::CharacterInput>();
        registry.register::<character::CharacterState>();
        registry.register::<vehicle::Vehicle>();
        registry.register::<vehicle::VehicleEngine>();
        registry.register::<vehicle::VehicleTransmission>();
        registry.register::<vehicle::VehicleWheel>();
        registry.register::<vehicle::VehicleInput>();
        registry.register::<vehicle::VehicleState>();
        registry.register::<vehicle::VehicleEngine>();
        registry.register::<vehicle::VehicleTransmission>();
        registry.register::<vehicle::VehicleWheel>();
        registry.register::<vehicle::WheelState>();
        registry.register::<soft::SoftBody>();
        registry.register::<soft::SoftBodyState>();
        registry.register::<ragdoll::Ragdoll>();
        registry.register::<ragdoll::RagdollPart>();
        registry.register::<ragdoll::RagdollInput>();
        registry.register::<ragdoll::RagdollState>();
        for blob in [
            soft::SOFT_SETTINGS_BLOB,
            soft::SOFT_PINS_BLOB,
            soft::VERTICES_BLOB,
            ragdoll::RAGDOLL_SETTINGS_BLOB,
            ragdoll::RAGDOLL_POSE_BLOB,
            vehicle::CURVES_BLOB,
        ] {
            registry.register_blob(blob);
        }
        events::register(registry);
        registry.register_blob(SHAPE_BLOB);
        // The debug drawing cache outlives a disable, as the module instance does.
        let preset = self.preset.take();
        let owners = self.owners.get_or_insert_with(|| Owners {
            physics: SlotOwner::default(),
            debug: SlotOwner::new(Some(PhysicsDebugDraw::default()).into()),
        });
        PHYSICS_SLOT.set(registry, &owners.physics);
        DEBUG_SLOT.set(registry, &owners.debug);
        registry.register::<PhysicsLayerTable>();
        registry.register::<PhysicsSettings>();
        registry.register::<PhysicsDebugSettings>();
        registry.register::<PhysicsGroupFilter>();
        registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
        registry.register::<PhysicsSavedState>();
        registry.register::<PhysicsCacheMark>();
        registry.register_blob(STATE_BLOB);
        registry.register_blob(hair::HAIR_STATE_BLOB);
        let single = registry.singleton(PHYSICS);
        let table = registry.get::<PhysicsLayerTable>(single).copied();
        // An invalid table is replaced by the running layers at the first sync-in.
        let physics = preset.unwrap_or_else(|| {
            table
                .and_then(|t| Physics::with_layers(t).ok())
                .unwrap_or_default()
        });
        if table.is_none() {
            registry.insert(single, (physics.layers,));
        }
        crate::put_physics(registry, physics);
        state::mark(registry);
        if state::on_singleton(registry) {
            state::rebuild(registry);
        }
        settings::sync(registry);
        layers::sync_group_filters(registry);
        if registry.get::<PhysicsDebugSettings>(single).is_none() {
            registry.insert(single, (PhysicsDebugSettings::default(),));
        }
        // Each system is named after its label and runs after the one before it.
        let systems: [fn(&mut Registry); 4] = [sync_in, step, sync_out, events::send];
        let mut after = FIXED_ANCHOR;
        for (name, run) in LABELS.into_iter().zip(systems) {
            let desc = SystemDesc {
                exclusive: true,
                labels: vec![name.into()],
                after: vec![after.into()],
                ..SystemDesc::new(name, Stage::Fixed)
            };
            ctx.system(desc, move |w, _: &mut QueryState<()>| run(w))?;
            after = name;
        }
        let debug = SystemDesc {
            exclusive: true,
            ..SystemDesc::new("luna.physics.debug_draw", Stage::PostUpdate)
        };
        ctx.system(debug, debug_draw::debug_draw)?;
        codec::provide(ctx)?;
        query::provide(ctx)?;
        caps::register(ctx)?;
        vehicle_caps::register(ctx)?;
        soft_caps::register(ctx)?;
        ragdoll_caps::register(ctx)
    }

    fn unload(&mut self, registry: &mut Registry) {
        debug_draw::release(registry);
        if let Some(physics) = crate::take_physics(registry) {
            state::show(registry, state::save(&physics));
        }
    }
}
