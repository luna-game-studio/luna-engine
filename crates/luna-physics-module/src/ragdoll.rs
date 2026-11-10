//! Ragdolls as entities: a root holding `Ragdoll`, which names an entity holding the settings
//! (skeleton, part bodies, joints) as a blob, and one child entity per part holding
//! `RagdollPart`. The module writes the part poses into the part entities; `RagdollInput` and a
//! pose blob drive the ragdoll to a pose by teleporting, kinematics or motors.
//! `physics.ragdoll.create` builds the settings of Jolt's code-built 12 part human or of a
//! ragdoll described in JSON.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use luna_ecs::{ChangeCursor, Disabled, Entity, Hierarchy, Prefab, Registry, component};
use luna_physics::body::{Activation, BodyCreationSettings};
use luna_physics::constraints::{
    AnyConstraintSettings, ConstraintId, ConstraintSubType, HingeConstraint, MotorSettings,
    MotorState, SwingTwistConstraint, SwingTwistConstraintSettings,
};
use luna_physics::math::{Affine3A, PI, Quat, RVec3, Vec3, Vec3A, to_rvec3, to_vec3a};
use luna_physics::ragdoll::{Ragdoll as PhysicsRagdoll, RagdollPart as Part, RagdollSettings};
use luna_physics::shape::{CapsuleShape, ShapeRef};
use luna_physics::skeleton::{Skeleton, SkeletonPose};
use luna_physics::stream::StreamReader;
use luna_physics::world::PhysicsWorld;
use luna_platform::log;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, Physics, PhysicsBody, Velocity};

/// Blob of a ragdoll settings entity: `RagdollSettings::save_binary_state` (the skeleton, each
/// part's body settings with its shape and its joint to its parent, the additional joints) in
/// the rest pose. The module stabilizes the masses, sets the joint priorities and keeps parts
/// joined to each other from colliding when it reads them.
pub const RAGDOLL_SETTINGS_BLOB: &str = "luna-physics-module::ragdoll_settings";
/// Blob of a ragdoll root: the target pose of [`RagdollInput`], per joint its world space
/// translation (x, y, z) then rotation (x, y, z, w), little endian f32.
pub const RAGDOLL_POSE_BLOB: &str = "luna-physics-module::ragdoll_pose";

component! {
    /// A ragdoll of `luna.physics`, made at the next sync-in from `settings`, an entity holding
    /// [`RAGDOLL_SETTINGS_BLOB`] (any number of ragdolls may share one), its rest pose placed by
    /// the entity's `Transform`; `sleeping` makes it asleep until something touches it. Each
    /// child entity holding [`RagdollPart`] stands for one body. The entity's `Transform`
    /// follows the root part, as the placement of the rest pose that puts the root part where it
    /// is. Editing this component, the settings blob or the parts makes the ragdoll again in the
    /// pose it has; removing it or despawning the entity removes the ragdoll.
    #[derive(Default)]
    pub struct Ragdoll {
        pub settings: Option<Entity>,
        pub sleeping: bool,
    }
}

component! {
    /// One body of a ragdoll, on a child entity of the ragdoll: `joint` is its skeleton joint
    /// index. The module gives it `PhysicsBody` and writes its pose relative to the ragdoll into
    /// its `Transform` and its world velocity into its `Velocity`.
    pub struct RagdollPart {
        pub joint: u32,
    }
}

component! {
    /// How a ragdoll is driven to the pose in its [`RAGDOLL_POSE_BLOB`]: `drive` is
    /// [`RagdollInput::OFF`] (motors off), [`RagdollInput::TELEPORT`] (put the bodies there once
    /// per write), [`RagdollInput::KINEMATIC`] (move them there every step) or
    /// [`RagdollInput::MOTORS`] (drive the joint motors to it). Each write applies it again.
    pub struct RagdollInput {
        pub drive: u32,
    }
}

impl RagdollInput {
    pub const OFF: u32 = 0;
    pub const TELEPORT: u32 = 1;
    pub const KINEMATIC: u32 = 2;
    pub const MOTORS: u32 = 3;
}

impl Default for RagdollInput {
    fn default() -> Self {
        RagdollInput {
            drive: RagdollInput::OFF,
        }
    }
}

component! {
    /// What became of a `Ragdoll`: `status` [`RagdollState::LIVE`], or [`RagdollState::INVALID`]
    /// when it cannot be made (the reason is logged).
    pub struct RagdollState {
        pub status: u32,
    }
    flags: OUTPUT
}

impl RagdollState {
    pub const LIVE: u32 = 1;
    pub const INVALID: u32 = 3;
}

/// How a ragdoll is driven towards its target pose every step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drive {
    Kinematic,
    Motors,
}

pub(crate) struct RagdollObject {
    pub ragdoll: PhysicsRagdoll,
    /// The part entity of each joint.
    parts: Vec<Option<Entity>>,
    drive: Option<(Drive, SkeletonPose)>,
    /// Whether a body was awake at the last sync-out (or the ragdoll is new).
    awake: bool,
}

impl RagdollObject {
    pub(crate) fn remap(&mut self, map: &BTreeMap<ConstraintId, ConstraintId>) {
        let ids = (0..self.ragdoll.constraint_count())
            .map(|i| map[&self.ragdoll.constraint_id(i).unwrap()])
            .collect();
        self.ragdoll = PhysicsRagdoll::from_parts(
            self.ragdoll.settings().clone(),
            self.ragdoll.body_ids().to_vec(),
            ids,
        );
    }
}

/// Where sync-in stopped reading the change logs that describe ragdolls, and the settings read
/// from settings entities.
#[derive(Default)]
pub(crate) struct RagdollSync {
    cursors: Option<Vec<ChangeCursor>>,
    settings: HashMap<Entity, Arc<RagdollSettings>>,
}

const HUMAN_JOINTS: [&str; 12] = [
    "LowerBody",
    "MidBody",
    "UpperBody",
    "Head",
    "UpperArmL",
    "UpperArmR",
    "LowerArmL",
    "LowerArmR",
    "UpperLegL",
    "UpperLegR",
    "LowerLegL",
    "LowerLegR",
];
const HUMAN_PARENTS: [Option<usize>; 12] = [
    None,
    Some(0),
    Some(1),
    Some(2),
    Some(2),
    Some(2),
    Some(4),
    Some(5),
    Some(0),
    Some(0),
    Some(8),
    Some(9),
];
/// Body positions (x, y) in the rest pose.
const HUMAN_POSITIONS: [(f32, f32); 12] = [
    (0.0, 1.15),
    (0.0, 1.35),
    (0.0, 1.55),
    (0.0, 1.825),
    (-0.425, 1.55),
    (0.425, 1.55),
    (-0.8, 1.55),
    (0.8, 1.55),
    (-0.15, 0.8),
    (0.15, 0.8),
    (-0.15, 0.3),
    (0.15, 0.3),
];
/// Where each part's constraint attaches it to its parent (x, y), in the rest pose.
const HUMAN_PIVOTS: [(f32, f32); 12] = [
    (0.0, 1.15),
    (0.0, 1.25),
    (0.0, 1.45),
    (0.0, 1.65),
    (-0.225, 1.55),
    (0.225, 1.55),
    (-0.65, 1.55),
    (0.65, 1.55),
    (-0.15, 1.05),
    (0.15, 1.05),
    (-0.15, 0.55),
    (0.15, 0.55),
];

/// Jolt's code-built human (`RagdollLoader::sCreate`, swing twist joints) standing on y = 0,
/// with the motors and friction of its asset when `motors` is set.
fn human(motors: bool) -> RagdollSettings {
    let capsule = |h: f32, r: f32| -> ShapeRef { Arc::new(CapsuleShape::new(h, r)) };
    let shapes = [
        capsule(0.15, 0.10),
        capsule(0.15, 0.10),
        capsule(0.15, 0.10),
        capsule(0.075, 0.10),
        capsule(0.15, 0.06),
        capsule(0.15, 0.06),
        capsule(0.15, 0.05),
        capsule(0.15, 0.05),
        capsule(0.2, 0.075),
        capsule(0.2, 0.075),
        capsule(0.2, 0.06),
        capsule(0.2, 0.06),
    ];
    let lying = Quat::from_rotation_z(0.5 * PI);
    let rotations = [
        lying,
        lying,
        lying,
        Quat::IDENTITY,
        lying,
        lying,
        lying,
        lying,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
    ];
    let twist_axes = [
        Vec3A::ZERO,
        Vec3A::Y,
        Vec3A::Y,
        Vec3A::Y,
        -Vec3A::X,
        Vec3A::X,
        -Vec3A::X,
        Vec3A::X,
        -Vec3A::Y,
        -Vec3A::Y,
        -Vec3A::Y,
        -Vec3A::Y,
    ];
    let twist = [
        0.0, 5.0, 5.0, 90.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0,
    ];
    let normal = [
        0.0, 10.0, 10.0, 45.0, 90.0, 90.0, 0.0, 0.0, 45.0, 45.0, 0.0, 0.0,
    ];
    let plane = [
        0.0, 10.0, 10.0, 45.0, 45.0, 45.0, 90.0, 90.0, 45.0, 45.0, 60.0, 60.0,
    ];
    let mut skeleton = Skeleton::new();
    for (name, parent) in HUMAN_JOINTS.iter().zip(HUMAN_PARENTS) {
        skeleton.add_joint(name, parent);
    }
    let mut motor = MotorSettings::new(20.0, 2.0, f32::MAX, 1000.0);
    motor.set_force_limits(-f32::MAX, f32::MAX);
    let mut settings = RagdollSettings::default();
    settings.skeleton = Arc::new(skeleton);
    for p in 0..HUMAN_JOINTS.len() {
        let (x, y) = HUMAN_POSITIONS[p];
        let body = BodyCreationSettings::new(
            shapes[p].clone(),
            RVec3::new(x as _, y as _, 0.0),
            rotations[p],
            MotionType::Dynamic,
            LAYER_MOVING as _,
        );
        let to_parent = (p > 0).then(|| {
            let (cx, cy) = HUMAN_PIVOTS[p];
            let position = RVec3::new(cx as _, cy as _, 0.0);
            let mut st = SwingTwistConstraintSettings {
                position1: position,
                position2: position,
                twist_axis1: twist_axes[p],
                twist_axis2: twist_axes[p],
                plane_axis1: Vec3A::Z,
                plane_axis2: Vec3A::Z,
                twist_min_angle: -(twist[p] as f32).to_radians(),
                twist_max_angle: (twist[p] as f32).to_radians(),
                normal_half_cone_angle: (normal[p] as f32).to_radians(),
                plane_half_cone_angle: (plane[p] as f32).to_radians(),
                ..Default::default()
            };
            if motors {
                st.swing_motor_settings = motor;
                st.twist_motor_settings = motor;
                st.max_friction_torque = 5.0;
            }
            AnyConstraintSettings::from(st)
        });
        settings.parts.push(Part { body, to_parent });
    }
    settings
}

/// A ragdoll from `{parts: [{name, parent, shape, position, rotation, constraint: {type,
/// settings}}]}`; constraints and positions are in world space of the rest pose.
fn custom(f: &Fields) -> Result<RagdollSettings, String> {
    let parts = f
        .get("parts")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty())
        .ok_or("`parts` must list the ragdoll's parts, the root first")?;
    let mut skeleton = Skeleton::new();
    let mut names: Vec<String> = Vec::new();
    let mut settings = RagdollSettings::default();
    for (i, p) in parts.iter().enumerate() {
        let p = Fields::new(Some(p), format!("parts[{i}]"))?;
        let name = p
            .str("name")?
            .map_or_else(|| format!("part{i}"), str::to_owned);
        let parent = match p.str("parent")? {
            None => None,
            Some(n) => Some(names.iter().position(|x| x == n).ok_or_else(|| {
                format!("`parts[{i}].parent` must name an earlier part, not {n}")
            })?),
        };
        if i == 0 && parent.is_some() {
            return Err("the first part is the root and has no parent".into());
        }
        if i > 0 && parent.is_none() {
            return Err(format!("`parts[{i}].parent` is required"));
        }
        let shape = crate::caps::shape_arg(p.get("shape"))
            .map_err(|e| e.to_string())?
            .create()?;
        let position = p.vec3("position", Vec3A::ZERO)?;
        let rotation = p.quat("rotation", Quat::IDENTITY)?;
        let to_parent = match (parent, p.get("constraint")) {
            (None, _) => None,
            (Some(_), None) => return Err(format!("`parts[{i}].constraint` is required")),
            (Some(_), Some(c)) => {
                let c = Fields::new(Some(c), format!("parts[{i}].constraint"))?;
                let kind = c.str("type")?.unwrap_or("swing_twist");
                let (s, _) = crate::joint::settings_from_json(kind, c.get("settings"))?;
                c.finish()?;
                Some(s)
            }
        };
        p.finish()?;
        skeleton.add_joint(&name, parent);
        names.push(name);
        settings.parts.push(Part {
            body: BodyCreationSettings::new(
                shape,
                to_rvec3(position),
                rotation,
                MotionType::Dynamic,
                LAYER_MOVING as _,
            ),
            to_parent,
        });
    }
    settings.skeleton = Arc::new(skeleton);
    Ok(settings)
}

/// The settings as the module uses them: masses stabilized, joint priorities set, parts joined
/// to each other kept from colliding, lookup tables built.
fn prepare(mut s: RagdollSettings) -> Result<Arc<RagdollSettings>, String> {
    if s.parts.is_empty() || s.parts.len() != s.skeleton.joint_count() {
        return Err("the settings need one part per skeleton joint".into());
    }
    if !s.stabilize() {
        return Err("the parts' masses and inertias cannot be stabilized".into());
    }
    s.calculate_constraint_priorities(0);
    s.disable_parent_child_collisions(None, 0.0);
    s.calculate_body_index_to_constraint_index();
    s.calculate_constraint_index_to_body_idx_pair();
    Ok(Arc::new(s))
}

/// The settings entity `settings` holds, read once and kept until its blob changes.
fn settings_of(
    registry: &Registry,
    cache: &mut HashMap<Entity, Arc<RagdollSettings>>,
    settings: Option<Entity>,
) -> Result<Arc<RagdollSettings>, String> {
    let e = settings.ok_or("`settings` names no entity")?;
    if let Some(s) = cache.get(&e) {
        return Ok(s.clone());
    }
    let bytes = registry
        .blob_id(RAGDOLL_SETTINGS_BLOB)
        .and_then(|b| registry.blob(e, b))
        .ok_or("`settings` names no entity holding ragdoll settings")?;
    let mut inp = StreamReader::new(bytes);
    let s = RagdollSettings::restore_binary_state(&mut inp).map_err(|e| e.0)?;
    if !inp.remaining().is_empty() {
        return Err("the ragdoll settings have bytes left over".into());
    }
    let s = prepare(s)?;
    cache.insert(e, s.clone());
    Ok(s)
}

/// Creates a ragdoll from JSON (see `physics.ragdoll.create`): the root entity, one child entity
/// per part and, last, the settings entity, made at once.
pub fn create_ragdoll(registry: &mut Registry, args: &Value) -> Result<Entity, String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let f = Fields::new(Some(args), "")?;
    let preset = f.choice(
        "preset",
        "human",
        &[("human", "human"), ("custom", "custom")],
    )?;
    let position = f.vec3("position", Vec3A::ZERO)?;
    let rotation = f.quat("rotation", Quat::IDENTITY)?;
    let settings = if preset == "human" {
        human(f.bool("motors", true)?)
    } else {
        custom(&f)?
    };
    let activate = f.bool("activate", true)?;
    f.get("entity");
    f.finish()?;
    let mut bytes = Vec::new();
    settings.save_binary_state(&mut bytes);
    let n = settings.parts.len();
    prepare(settings)?;
    let root = registry.spawn((Transform {
        translation: position.to_array(),
        rotation: rotation.to_array(),
        scale: [1.0; 3],
    },));
    for joint in 0..n as u32 {
        let part = registry.spawn((
            Transform::IDENTITY,
            Velocity::default(),
            RagdollPart { joint },
        ));
        registry
            .attach(part, root, None)
            .expect("a new entity attaches under a live one");
    }
    let s = registry.spawn_empty();
    let blob = registry.register_blob(RAGDOLL_SETTINGS_BLOB);
    registry.set_blob(s, blob, bytes);
    registry
        .attach(s, root, None)
        .expect("a new entity attaches under a live one");
    registry.insert(
        root,
        (Ragdoll {
            settings: Some(s),
            sleeping: !activate,
        },),
    );
    crate::sync_in(registry);
    if registry.get::<RagdollState>(root).map(|s| s.status) != Some(RagdollState::LIVE) {
        registry.despawn(root);
        crate::sync_in(registry);
        return Err("the physics world is full".into());
    }
    Ok(root)
}

fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

fn affine(position: RVec3, rotation: Quat) -> Affine3A {
    Affine3A::from_rotation_translation(rotation, to_vec3a(position).into())
}

/// The pose and velocities a ragdoll made again starts with.
struct Carried {
    offset: RVec3,
    matrices: Vec<Affine3A>,
    velocities: Vec<(Vec3A, Vec3A)>,
}

fn carry(w: &PhysicsWorld, r: &PhysicsRagdoll) -> Carried {
    let mut matrices = vec![Affine3A::IDENTITY; r.body_count()];
    let offset = r.get_pose_matrices(w, &mut matrices);
    let velocities = r
        .body_ids()
        .iter()
        .map(|&id| {
            w.body(id).map_or((Vec3A::ZERO, Vec3A::ZERO), |b| {
                (b.linear_velocity(), b.angular_velocity())
            })
        })
        .collect();
    Carried {
        offset,
        matrices,
        velocities,
    }
}

/// Makes the ragdoll `r` describes for root `root` in the pose `carried` (the rest pose placed by
/// the root's `Transform` without one, or when the joint count changed), or says why it cannot.
fn make(
    registry: &mut Registry,
    physics: &mut Physics,
    root: Entity,
    r: &Ragdoll,
    carried: Option<Carried>,
) -> Result<RagdollObject, String> {
    let settings = settings_of(
        registry,
        &mut physics.objects.ragdoll_sync.settings,
        r.settings,
    )?;
    let n = settings.parts.len();
    let mut parts = vec![None; n];
    for c in registry.children(root) {
        let Some(p) = registry.get::<RagdollPart>(c) else {
            continue;
        };
        let slot = parts
            .get_mut(p.joint as usize)
            .ok_or_else(|| format!("part {c:?} names joint {}; the skeleton has {n}", p.joint))?;
        if slot.replace(c).is_some() {
            return Err(format!("two parts name joint {}", p.joint));
        }
    }
    crate::state::plan(physics, root);
    let w = &mut physics.world;
    let mut ragdoll = settings
        .create_ragdoll(root.index(), root.to_bits(), w)
        .ok_or("the physics world is full")?;
    for (&id, part) in ragdoll.body_ids().iter().zip(&parts) {
        let e = part.unwrap_or(root);
        w.body_mut(id).unwrap().set_user_data(e.to_bits());
    }
    let activation = if r.sleeping {
        Activation::DontActivate
    } else {
        Activation::Activate
    };
    ragdoll.add_to_physics_system(w, activation);
    match carried.filter(|c| c.matrices.len() == n) {
        Some(c) => {
            ragdoll.set_pose_matrices(w, c.offset, &c.matrices);
            for (&id, &(linear, angular)) in ragdoll.body_ids().iter().zip(&c.velocities) {
                w.set_linear_and_angular_velocity(id, linear, angular);
            }
        }
        None => {
            let t = registry.get::<Transform>(root).copied().unwrap_or_default();
            let place = Affine3A::from_rotation_translation(
                Quat::from_array(t.rotation).normalize(),
                Vec3::from_array(t.translation),
            );
            let matrices: Vec<Affine3A> = settings
                .parts
                .iter()
                .map(|p| place * affine(p.body.position, p.body.rotation))
                .collect();
            ragdoll.set_pose_matrices(w, RVec3::ZERO, &matrices);
        }
    }
    for (&id, part) in ragdoll.body_ids().iter().zip(&parts) {
        let Some(p) = *part else {
            continue;
        };
        registry.insert(p, (PhysicsBody { id: id.to_bits() },));
        if registry.get::<Velocity>(p).is_none() {
            registry.insert(p, (Velocity::default(),));
        }
    }
    Ok(RagdollObject {
        ragdoll,
        parts,
        drive: None,
        awake: true,
    })
}

/// Takes `PhysicsBody` off the part entities of `old` that still hold its bodies and are not
/// parts of `new`.
fn release_parts(registry: &mut Registry, old: &RagdollObject, new: Option<&RagdollObject>) {
    for (&id, part) in old.ragdoll.body_ids().iter().zip(&old.parts) {
        let Some(p) = *part else {
            continue;
        };
        let kept = new.is_some_and(|n| n.parts.contains(&Some(p)));
        if !kept && registry.get::<PhysicsBody>(p).map(|b| b.id) == Some(id.to_bits()) {
            registry.remove::<PhysicsBody>(p);
        }
    }
}

/// Brings the ragdoll of `root` in line with its components, keeping the pose it has; `written`:
/// its input was written since the last sync-in.
fn sync_ragdoll(registry: &mut Registry, physics: &mut Physics, root: Entity, written: bool) {
    let old = physics.objects.ragdolls.remove(&root);
    let carried = old.as_ref().map(|o| carry(&physics.world, &o.ragdoll));
    if let Some(o) = &old {
        let ids = o.ragdoll.body_ids().to_vec();
        crate::objects::destroy_bodies(physics, &ids);
    }
    let r = registry
        .get::<Ragdoll>(root)
        .copied()
        .filter(|_| !tagged(registry, root));
    let made = r.map(|r| make(registry, physics, root, &r, carried));
    if let Some(o) = &old {
        release_parts(registry, o, made.as_ref().and_then(|m| m.as_ref().ok()));
    }
    let status = match made {
        None => {
            if registry.contains(root) && registry.get::<RagdollState>(root).is_some() {
                registry.remove::<RagdollState>(root);
            }
            return;
        }
        Some(Ok(made)) => {
            physics.objects.ragdolls.insert(root, made);
            apply_input(registry, physics, root, written || old.is_none());
            RagdollState::LIVE
        }
        Some(Err(error)) => {
            if registry.get::<RagdollState>(root).map(|s| s.status) != Some(RagdollState::INVALID) {
                log::warn!("luna.physics: ragdoll {root:?} cannot be made: {error}");
            }
            RagdollState::INVALID
        }
    };
    match registry.get_mut::<RagdollState>(root) {
        Some(s) if s.status == status => {}
        Some(s) => s.status = status,
        None => {
            registry.insert(root, (RagdollState { status },));
        }
    }
}

/// The target pose in the [`RAGDOLL_POSE_BLOB`] of `root`, if it holds one for every joint.
fn target_pose(
    registry: &Registry,
    root: Entity,
    skeleton: &Arc<Skeleton>,
) -> Option<SkeletonPose> {
    let bytes = registry.blob(root, registry.blob_id(RAGDOLL_POSE_BLOB)?)?;
    if bytes.len() != skeleton.joint_count() * 28 {
        return None;
    }
    let floats: Vec<f32> = bytes
        .chunks(4)
        .map(|w| f32::from_le_bytes(w.try_into().unwrap()))
        .collect();
    if !floats.iter().all(|x| x.is_finite()) {
        return None;
    }
    let mut pose = SkeletonPose::new(skeleton.clone());
    for (m, f) in pose.joint_matrices.iter_mut().zip(floats.chunks(7)) {
        let rotation = Quat::from_xyzw(f[3], f[4], f[5], f[6]);
        if rotation.length() < 1.0e-6 {
            return None;
        }
        *m = Affine3A::from_rotation_translation(rotation.normalize(), Vec3::new(f[0], f[1], f[2]));
    }
    pose.calculate_joint_states();
    Some(pose)
}

/// The bytes of [`RAGDOLL_POSE_BLOB`] for `pose`.
fn pose_bytes(pose: &SkeletonPose) -> Vec<u8> {
    let offset = to_vec3a(pose.root_offset());
    pose.joint_matrices
        .iter()
        .flat_map(|m| {
            let (_, rotation, translation) = m.to_scale_rotation_translation();
            let t = (Vec3A::from(translation) + offset).to_array();
            [t[0], t[1], t[2]].into_iter().chain(rotation.to_array())
        })
        .flat_map(f32::to_le_bytes)
        .collect()
}

fn motorized(w: &PhysicsWorld, r: &PhysicsRagdoll) -> bool {
    (0..r.constraint_count()).all(|i| {
        matches!(
            r.constraint(w, i).sub_type(),
            ConstraintSubType::SwingTwist | ConstraintSubType::Hinge
        )
    })
}

/// Applies the `RagdollInput` of `root`: `written` when it was written since the last sync-in or
/// the ragdoll is new; a ragdoll made again keeps driving but does not teleport again.
fn apply_input(registry: &Registry, physics: &mut Physics, root: Entity, written: bool) {
    let Some(input) = registry.get::<RagdollInput>(root).copied() else {
        return;
    };
    let Some(r) = physics.objects.ragdolls.get_mut(&root) else {
        return;
    };
    let w = &mut physics.world;
    if input.drive == RagdollInput::OFF {
        if !written {
            return;
        }
        for i in 0..r.ragdoll.constraint_count() {
            let c = r.ragdoll.constraint_mut(w, i);
            if let Some(st) = c.downcast_mut::<SwingTwistConstraint>() {
                st.set_swing_motor_state(MotorState::Off);
                st.set_twist_motor_state(MotorState::Off);
            } else if let Some(h) = c.downcast_mut::<HingeConstraint>() {
                h.set_motor_state(MotorState::Off);
            }
        }
        if r.drive.take().is_some() {
            r.ragdoll.activate(w);
        }
        return;
    }
    if input.drive > RagdollInput::MOTORS || (input.drive == RagdollInput::TELEPORT && !written) {
        if input.drive > RagdollInput::MOTORS {
            log::warn!(
                "luna.physics: ragdoll {root:?} has drive {}, past the last 3",
                input.drive
            );
        }
        return;
    }
    let Some(pose) = target_pose(registry, root, &r.ragdoll.settings().skeleton) else {
        log::warn!("luna.physics: ragdoll {root:?} has no pose blob for every joint to drive to");
        return;
    };
    match input.drive {
        RagdollInput::TELEPORT => {
            r.ragdoll.set_pose(w, &pose);
            r.ragdoll.reset_warm_start(w);
            r.drive = None;
            r.awake = true;
        }
        RagdollInput::KINEMATIC => {
            r.drive = Some((Drive::Kinematic, pose));
            r.ragdoll.activate(w);
        }
        _ if !motorized(w, &r.ragdoll) => {
            log::warn!(
                "luna.physics: ragdoll {root:?}: motors drive swing twist and hinge joints only"
            );
        }
        _ => {
            r.ragdoll.drive_to_pose_using_motors(w, &pose);
            r.drive = Some((Drive::Motors, pose));
            r.ragdoll.activate(w);
        }
    }
}

fn sorted(mut v: Vec<Entity>) -> Vec<Entity> {
    v.sort_unstable();
    v.dedup();
    v
}

fn track(registry: &mut Registry) -> Vec<ChangeCursor> {
    let ids = [
        registry.register::<Ragdoll>(),
        registry.register::<RagdollPart>(),
        registry.register::<Hierarchy>(),
        registry.register::<RagdollInput>(),
    ];
    let mut cursors: Vec<ChangeCursor> = ids
        .into_iter()
        .map(|id| registry.track_changes(id))
        .collect();
    for name in [RAGDOLL_SETTINGS_BLOB, RAGDOLL_POSE_BLOB] {
        let blob = registry.register_blob(name);
        cursors.push(registry.track_blob_changes(blob));
    }
    cursors
}

/// Makes, remakes and removes the ragdolls whose `Ragdoll`, settings blob or parts changed since
/// the last sync-in, in entity order, then applies the inputs and target poses written since.
pub(crate) fn sync_in(registry: &mut Registry, physics: &mut Physics) {
    let sync = &mut physics.objects.ragdoll_sync;
    let logged = match &mut sync.cursors {
        Some(cursors) => {
            let mut logs = Vec::with_capacity(cursors.len());
            for c in cursors.iter_mut() {
                logs.extend(registry.read_changes(c).map(<[Entity]>::to_vec));
            }
            <[Vec<Entity>; 6]>::try_from(logs).ok()
        }
        None => {
            sync.cursors = Some(track(registry));
            None
        }
    };
    let ragdolls = &physics.objects.ragdolls;
    let (dirty, inputs) = match logged {
        Some([made, parts, hierarchy, input, settings, pose]) => {
            for s in &settings {
                sync.settings.remove(s);
            }
            let part_of: BTreeMap<Entity, Entity> = ragdolls
                .iter()
                .flat_map(|(&r, o)| o.parts.iter().flatten().map(move |&p| (p, r)))
                .collect();
            let mut dirty = made;
            for e in parts.into_iter().chain(hierarchy) {
                dirty.push(e);
                dirty.extend(registry.contains(e).then(|| registry.parent(e)).flatten());
                dirty.extend(part_of.get(&e));
            }
            if !settings.is_empty() {
                registry
                    .query::<(Entity, &Ragdoll)>()
                    .for_each(registry, |(e, r)| {
                        if r.settings.is_some_and(|s| settings.contains(&s)) {
                            dirty.push(e);
                        }
                    });
            }
            dirty.retain(|e| registry.get::<Ragdoll>(*e).is_some() || ragdolls.contains_key(e));
            (sorted(dirty), sorted([input, pose].concat()))
        }
        None => {
            sync.settings.clear();
            let mut all: Vec<Entity> = ragdolls.keys().copied().collect();
            registry
                .query::<(Entity, &Ragdoll)>()
                .for_each(registry, |(e, _)| all.push(e));
            (sorted(all), Vec::new())
        }
    };
    for &e in &dirty {
        sync_ragdoll(registry, physics, e, inputs.binary_search(&e).is_ok());
    }
    for e in inputs {
        if dirty.binary_search(&e).is_err() {
            apply_input(registry, physics, e, true);
        }
    }
}

pub(crate) fn pre_step(physics: &mut Physics, dt: f32) {
    for r in physics.objects.ragdolls.values() {
        if let Some((Drive::Kinematic, pose)) = &r.drive {
            r.ragdoll
                .drive_to_pose_using_kinematics(&mut physics.world, pose, dt);
        }
    }
}

/// Clears the bits of ragdoll bodies in `todo` (a bit per body slot) and returns how many were
/// set: the ragdolls write their parts themselves.
pub(crate) fn unmark(physics: &Physics, todo: &mut [u64]) -> usize {
    let mut cleared = 0;
    for r in physics.objects.ragdolls.values() {
        for id in r.ragdoll.body_ids() {
            let i = id.index() as usize;
            let (word, bit) = (i / 64, 1u64 << (i % 64));
            if let Some(w) = todo.get_mut(word)
                && *w & bit != 0
            {
                *w &= !bit;
                cleared += 1;
            }
        }
    }
    cleared
}

/// Writes the root `Transform`, and each part's `Transform` (relative to the root) and
/// `Velocity`, of the ragdolls awake now or at the last sync-out; only values that changed.
pub(crate) fn sync_out(registry: &mut Registry, physics: &mut Physics) {
    let w = &physics.world;
    for (&root, r) in &mut physics.objects.ragdolls {
        let active = r.ragdoll.is_active(w);
        if !(active || r.awake) {
            continue;
        }
        r.awake = active;
        let ids = r.ragdoll.body_ids();
        let Some(root_body) = w.body(ids[0]) else {
            continue;
        };
        let rest = &r.ragdoll.settings().parts[0].body;
        let origin = affine(root_body.position(), root_body.rotation())
            * affine(rest.position, rest.rotation).inverse();
        let to_root = origin.inverse();
        let poses = std::iter::once((root, origin)).chain(ids.iter().zip(&r.parts).filter_map(
            |(&id, part)| {
                let b = w.body(id)?;
                Some((
                    part.as_ref().copied()?,
                    to_root * affine(b.position(), b.rotation()),
                ))
            },
        ));
        for (e, pose) in poses {
            let (_, rotation, translation) = pose.to_scale_rotation_translation();
            let (translation, rotation) = (translation.to_array(), rotation.to_array());
            if registry
                .get::<Transform>(e)
                .is_some_and(|t| t.translation != translation || t.rotation != rotation)
            {
                let t = registry.get_mut::<Transform>(e).unwrap();
                (t.translation, t.rotation) = (translation, rotation);
            }
        }
        for (&id, part) in ids.iter().zip(&r.parts) {
            let (Some(p), Some(b)) = (*part, w.body(id)) else {
                continue;
            };
            let motion = (
                b.linear_velocity().to_array(),
                b.angular_velocity().to_array(),
            );
            if registry
                .get::<Velocity>(p)
                .is_some_and(|v| (v.linear, v.angular) != motion)
            {
                let v = registry.get_mut::<Velocity>(p).unwrap();
                (v.linear, v.angular) = motion;
            }
        }
    }
}

/// Makes the next sync-out write every ragdoll.
pub(crate) fn rewrite(physics: &mut Physics) {
    for r in physics.objects.ragdolls.values_mut() {
        r.awake = true;
    }
}

/// The simulation, holding the ragdoll of `root`.
fn object(registry: &Registry, root: Entity) -> Result<luna_app::SlotRef<Physics>, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    if !physics.objects.ragdolls.contains_key(&root) {
        return Err(format!("entity {} is not a ragdoll", root.to_bits()));
    }
    Ok(physics)
}

/// Per joint, the point (in the rest pose) it turns around: where the joint to its parent
/// attaches it, or its body's position for the root.
fn pivots(w: &PhysicsWorld, r: &PhysicsRagdoll) -> Vec<Vec3A> {
    let settings = r.settings();
    let mut pivots: Vec<Vec3A> = settings
        .parts
        .iter()
        .map(|p| to_vec3a(p.body.position))
        .collect();
    for (j, part) in settings.parts.iter().enumerate() {
        let Some(c) = settings.constraint_index_for_body_index(j) else {
            continue;
        };
        let body = &part.body;
        let com = affine(body.position, body.rotation)
            * Affine3A::from_translation(body.shape.center_of_mass().into());
        let to_body = r.constraint(w, c).constraint_to_body2_matrix();
        pivots[j] = com.transform_point3a(to_body.translation);
    }
    pivots
}

/// The pose of `turns` (joint name, world axis of the rest pose, angle): each joint turns
/// around its pivot and carries its children along, placed where the root body is now.
fn posed(physics: &Physics, r: &RagdollObject, turns: &[(usize, Vec3A, f32)]) -> SkeletonPose {
    let settings = r.ragdoll.settings();
    let skeleton = &settings.skeleton;
    let pivots = pivots(&physics.world, &r.ragdoll);
    let n = skeleton.joint_count();
    let mut motion = vec![Affine3A::IDENTITY; n];
    for j in 0..n {
        let pivot = pivots[j];
        let mut turn = Affine3A::IDENTITY;
        for &(_, axis, angle) in turns.iter().filter(|t| t.0 == j) {
            turn = Affine3A::from_translation(pivot.into())
                * Affine3A::from_axis_angle(axis.into(), angle)
                * Affine3A::from_translation((-pivot).into())
                * turn;
        }
        let parent = skeleton
            .joint(j)
            .parent_joint_index
            .map_or(Affine3A::IDENTITY, |p| motion[p]);
        motion[j] = parent * turn;
    }
    let rest_root = &settings.parts[0].body;
    let rest_root = affine(rest_root.position, rest_root.rotation);
    let (p, q) = r.ragdoll.root_transform(&physics.world);
    let place = affine(p, q) * rest_root.inverse();
    let mut pose = SkeletonPose::new(skeleton.clone());
    for (j, (m, part)) in pose
        .joint_matrices
        .iter_mut()
        .zip(&settings.parts)
        .enumerate()
    {
        *m = place * motion[j] * affine(part.body.position, part.body.rotation);
    }
    pose.calculate_joint_states();
    pose
}

/// Poses a ragdoll from JSON (see `physics.ragdoll_pose.set`) by writing its target pose blob and
/// `RagdollInput`. Returns the drive mode set.
pub fn set_ragdoll_pose(
    registry: &mut Registry,
    root: Entity,
    args: &Value,
) -> Result<&'static str, String> {
    object(registry, root)?;
    let f = Fields::new(Some(args), "")?;
    f.get("entity");
    let (mode, drive) = f.choice(
        "mode",
        ("teleport", RagdollInput::TELEPORT),
        &[
            ("teleport", ("teleport", RagdollInput::TELEPORT)),
            ("kinematic", ("kinematic", RagdollInput::KINEMATIC)),
            ("motors", ("motors", RagdollInput::MOTORS)),
            ("off", ("off", RagdollInput::OFF)),
        ],
    )?;
    let mut turns = Vec::new();
    let physics = object(registry, root)?;
    let r = &physics.objects.ragdolls[&root];
    let skeleton = &r.ragdoll.settings().skeleton;
    for (i, t) in f
        .get("turns")
        .map(|t| t.as_array().ok_or("`turns` must be a list"))
        .transpose()?
        .into_iter()
        .flatten()
        .enumerate()
    {
        let t = Fields::new(Some(t), format!("turns[{i}]"))?;
        let name = t
            .str("joint")?
            .ok_or(format!("`turns[{i}].joint` is required"))?;
        let j = skeleton
            .joint_index(name)
            .ok_or_else(|| format!("`turns[{i}].joint`: no joint named {name}"))?;
        turns.push((j, t.axis("axis", Vec3A::Z)?, t.f32("angle", 0.0)?));
        t.finish()?;
    }
    f.finish()?;
    if drive == RagdollInput::MOTORS && !motorized(&physics.world, &r.ragdoll) {
        return Err("motors drive swing twist and hinge joints only".into());
    }
    let bytes = pose_bytes(&posed(&physics, r, &turns));
    drop(physics);
    let blob = registry.register_blob(RAGDOLL_POSE_BLOB);
    registry.set_blob(root, blob, bytes);
    match registry.get_mut::<RagdollInput>(root) {
        Some(input) => input.drive = drive,
        None => {
            registry.insert(root, (RagdollInput { drive },));
        }
    }
    crate::sync_in(registry);
    crate::sync_out(registry);
    Ok(mode)
}

/// Wakes every body of a ragdoll.
pub fn activate_ragdoll(registry: &mut Registry, root: Entity) -> Result<(), String> {
    object(registry, root)?;
    let mut physics = crate::take_physics(registry).unwrap();
    physics.objects.ragdolls[&root]
        .ragdoll
        .activate(&mut physics.world);
    crate::put_physics(registry, physics);
    Ok(())
}

/// A ragdoll as JSON: its root pose, bounds, drive mode and parts.
pub fn ragdoll_info(registry: &Registry, root: Entity) -> Result<Value, String> {
    let physics = object(registry, root)?;
    let r = &physics.objects.ragdolls[&root];
    let skeleton = &r.ragdoll.settings().skeleton;
    let (p, q) = r.ragdoll.root_transform(&physics.world);
    let bounds = r.ragdoll.world_space_bounds(&physics.world);
    let parts: Vec<Value> = r
        .parts
        .iter()
        .zip(r.ragdoll.body_ids())
        .enumerate()
        .map(|(j, (e, &id))| {
            let b = physics.world.body(id);
            json!({
                "entity": e.map(Entity::to_bits),
                "joint": skeleton.joint(j).name,
                "position": b.map(|b| to_vec3a(b.position()).to_array()),
            })
        })
        .collect();
    let settings = registry.get::<Ragdoll>(root).and_then(|r| r.settings);
    Ok(json!({
        "entity": root.to_bits(),
        "settings": settings.map(Entity::to_bits),
        "active": r.ragdoll.is_active(&physics.world),
        "root_position": to_vec3a(p).to_array(),
        "root_rotation": q.to_array(),
        "bounds_min": bounds.min.to_array(),
        "bounds_max": bounds.max.to_array(),
        "drive": match &r.drive { None => "none", Some((Drive::Kinematic, _)) => "kinematic", Some((Drive::Motors, _)) => "motors" },
        "parts": parts,
    }))
}
