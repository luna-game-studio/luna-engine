//! Ragdolls as entities: Jolt's code-built 12 part human or a ragdoll described in JSON, one
//! entity per part plus a root entity, posed directly, driven to a pose by motors or by
//! kinematics, and activated.

use std::collections::BTreeMap;
use std::sync::Arc;

use luna_ecs::{Entity, World, component};
use luna_physics::body::{Activation, BodyCreationSettings, BodyId};
use luna_physics::constraints::{
    AnyConstraintSettings, ConstraintId, ConstraintSubType, HingeConstraint, MotorSettings,
    MotorState, SwingTwistConstraint, SwingTwistConstraintSettings,
};
use luna_physics::math::{Affine3A, PI, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use luna_physics::ragdoll::{Ragdoll as PhysicsRagdoll, RagdollPart as Part, RagdollSettings};
use luna_physics::shape::{CapsuleShape, ShapeRef};
use luna_physics::skeleton::{Skeleton, SkeletonPose};
use luna_renderer::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, Physics, PhysicsBody, PhysicsShapes, Velocity};

component! {
    /// A ragdoll of `luna.physics`; its parts are entities with [`RagdollPart`]. The entity's
    /// `Transform` follows the root part. Despawning it, or any part, removes the whole ragdoll.
    pub struct Ragdoll {
        pub parts: u32,
    }
}

component! {
    /// One body of a ragdoll: `ragdoll` is the ragdoll entity, `joint` the skeleton joint index,
    /// `shape` its [`PhysicsShapes`] handle. The `Transform` follows the body.
    pub struct RagdollPart {
        pub ragdoll: u64,
        pub joint: u32,
        pub shape: u32,
    }
}

/// How a ragdoll is driven towards its target pose every step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drive {
    Kinematic,
    Motors,
}

pub(crate) struct RagdollObject {
    pub ragdoll: PhysicsRagdoll,
    pub parts: Vec<Entity>,
    /// Per joint, the point (in the rest pose) it turns around.
    pivots: Vec<Vec3A>,
    drive: Option<(Drive, SkeletonPose)>,
    preset: &'static str,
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
fn human(motors: bool) -> (RagdollSettings, Vec<Vec3A>) {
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
    let pivots = HUMAN_PIVOTS
        .iter()
        .map(|&(x, y)| Vec3A::new(x, y, 0.0))
        .collect();
    (settings, pivots)
}

/// A ragdoll from `{parts: [{name, parent, shape, position, rotation, constraint: {type,
/// settings}}]}`; constraints and positions are in world space of the rest pose.
fn custom(f: &Fields) -> Result<(RagdollSettings, Vec<Vec3A>), String> {
    let parts = f
        .get("parts")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty())
        .ok_or("`parts` must list the ragdoll's parts, the root first")?;
    let mut skeleton = Skeleton::new();
    let mut names: Vec<String> = Vec::new();
    let mut settings = RagdollSettings::default();
    let mut pivots = Vec::new();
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
                let raw = c.get("settings");
                let (s, _) = crate::joint::settings_from_json(kind, raw)?;
                let pivot = raw
                    .and_then(|r| r.get("point1").or_else(|| r.get("position1")))
                    .and_then(crate::args::floats::<3>)
                    .map(Vec3A::from_array)
                    .unwrap_or(position);
                pivots.push(pivot);
                c.finish()?;
                Some(s)
            }
        };
        if parent.is_none() {
            pivots.push(position);
        }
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
    Ok((settings, pivots))
}

/// Creates a ragdoll from JSON (see `physics.ragdoll.create`): the root entity and one entity
/// per part.
pub fn create_ragdoll(world: &mut World, args: &Value) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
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
    let (mut settings, pivots) = if preset == "human" {
        human(f.bool("motors", true)?)
    } else {
        custom(&f)?
    };
    let activate = f.bool("activate", true)?;
    f.get("entity");
    f.finish()?;
    if !settings.stabilize() {
        return Err("the parts' masses and inertias cannot be stabilized".into());
    }
    settings.calculate_constraint_priorities(0);
    settings.disable_parent_child_collisions(None, 0.0);
    settings.calculate_body_index_to_constraint_index();
    settings.calculate_constraint_index_to_body_idx_pair();
    let settings = Arc::new(settings);
    let shapes = world
        .resource_mut::<PhysicsShapes>()
        .ok_or("luna.physics is not running")?;
    let handles: Vec<u32> = settings
        .parts
        .iter()
        .map(|p| shapes.add(p.body.shape.clone()))
        .collect();
    let root = world.spawn((
        Transform {
            translation: position.to_array(),
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        },
        Ragdoll {
            parts: settings.parts.len() as u32,
        },
    ));
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let w = &mut physics.world;
    let Some(mut ragdoll) = settings.create_ragdoll(root.index(), root.to_bits(), w) else {
        world.insert_resource(physics);
        world.despawn(root);
        return Err("the physics world is full".into());
    };
    let activation = if activate {
        Activation::Activate
    } else {
        Activation::DontActivate
    };
    ragdoll.add_to_physics_system(w, activation);
    // The rest pose placed at `position` / `rotation`.
    let place = Affine3A::from_rotation_translation(rotation, position.into());
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    for (m, p) in pose.joint_matrices.iter_mut().zip(&settings.parts) {
        *m = place
            * Affine3A::from_rotation_translation(
                p.body.rotation,
                to_vec3a(p.body.position).into(),
            );
    }
    pose.calculate_joint_states();
    ragdoll.set_pose(w, &pose);
    let mut parts = Vec::new();
    for (j, &id) in ragdoll.body_ids().iter().enumerate() {
        let b = w.body(id).unwrap();
        let e = world.spawn((
            Transform {
                translation: to_vec3a(b.position()).to_array(),
                rotation: b.rotation().to_array(),
                scale: [1.0; 3],
            },
            PhysicsBody { id: id.to_bits() },
            Velocity::default(),
            RagdollPart {
                ragdoll: root.to_bits(),
                joint: j as u32,
                shape: handles[j],
            },
        ));
        w.body_mut(id).unwrap().set_user_data(e.to_bits());
        parts.push(e);
    }
    physics.objects.ragdolls.insert(
        root,
        RagdollObject {
            ragdoll,
            parts,
            pivots,
            drive: None,
            preset,
        },
    );
    world.insert_resource(physics);
    Ok(root)
}

fn destroy(world: &mut World, physics: &mut Physics, root: Entity) {
    let r = physics.objects.ragdolls.remove(&root).unwrap();
    let ids: Vec<BodyId> = r.ragdoll.body_ids().to_vec();
    crate::objects::destroy_bodies(physics, &ids);
    for e in r.parts.into_iter().chain([root]) {
        world.despawn(e);
    }
}

pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .ragdolls
        .iter()
        .filter(|&(&root, r)| {
            world.get::<Ragdoll>(root).is_none()
                || r.parts
                    .iter()
                    .any(|&p| world.get::<RagdollPart>(p).is_none())
        })
        .map(|(&e, _)| e)
        .collect();
    for root in gone {
        destroy(world, physics, root);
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

pub(crate) fn sync_out(world: &mut World, physics: &mut Physics) {
    for (&root, r) in &physics.objects.ragdolls {
        let (p, q) = r.ragdoll.root_transform(&physics.world);
        if let Some(t) = world.get_mut::<Transform>(root) {
            let (p, q) = (to_vec3a(p).to_array(), q.to_array());
            if t.translation != p || t.rotation != q {
                t.translation = p;
                t.rotation = q;
            }
        }
    }
}

fn object(world: &World, root: Entity) -> Result<(&Physics, &RagdollObject), String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let r = physics
        .objects
        .ragdolls
        .get(&root)
        .ok_or_else(|| format!("entity {} is not a ragdoll", root.to_bits()))?;
    Ok((physics, r))
}

/// The pose of `turns` (joint name, world axis of the rest pose, angle): each joint turns
/// around its pivot and carries its children along, placed where the root body is now.
fn posed(physics: &Physics, r: &RagdollObject, turns: &[(usize, Vec3A, f32)]) -> SkeletonPose {
    let settings = r.ragdoll.settings();
    let skeleton = &settings.skeleton;
    let n = skeleton.joint_count();
    let mut motion = vec![Affine3A::IDENTITY; n];
    for j in 0..n {
        let pivot = r.pivots[j];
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
    let rest_root = Affine3A::from_rotation_translation(
        rest_root.rotation,
        to_vec3a(rest_root.position).into(),
    );
    let (p, q) = r.ragdoll.root_transform(&physics.world);
    let now = Affine3A::from_rotation_translation(q, to_vec3a(p).into());
    let place = now * rest_root.inverse();
    let mut pose = SkeletonPose::new(skeleton.clone());
    for (j, (m, part)) in pose
        .joint_matrices
        .iter_mut()
        .zip(&settings.parts)
        .enumerate()
    {
        let rest = Affine3A::from_rotation_translation(
            part.body.rotation,
            to_vec3a(part.body.position).into(),
        );
        *m = place * motion[j] * rest;
    }
    pose.calculate_joint_states();
    pose
}

/// Poses a ragdoll from JSON (see `physics.ragdoll.set_pose`). Returns the drive mode set.
pub fn set_ragdoll_pose(
    world: &mut World,
    root: Entity,
    args: &Value,
) -> Result<&'static str, String> {
    object(world, root)?;
    let f = Fields::new(Some(args), "")?;
    f.get("entity");
    let mode = f.choice(
        "mode",
        "teleport",
        &[
            ("teleport", "teleport"),
            ("kinematic", "kinematic"),
            ("motors", "motors"),
            ("off", "off"),
        ],
    )?;
    let mut turns = Vec::new();
    {
        let (_, r) = object(world, root)?;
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
    }
    f.finish()?;
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let pose = posed(&physics, &physics.objects.ragdolls[&root], &turns);
    let Physics {
        world: w, objects, ..
    } = &mut physics;
    let r = objects.ragdolls.get_mut(&root).unwrap();
    let result = match mode {
        "teleport" => {
            r.ragdoll.set_pose(w, &pose);
            r.ragdoll.reset_warm_start(w);
            r.drive = None;
            Ok(mode)
        }
        "kinematic" => {
            r.drive = Some((Drive::Kinematic, pose));
            r.ragdoll.activate(w);
            Ok(mode)
        }
        "motors" => {
            let all_motorized = (0..r.ragdoll.constraint_count()).all(|i| {
                matches!(
                    r.ragdoll.constraint(w, i).sub_type(),
                    ConstraintSubType::SwingTwist | ConstraintSubType::Hinge
                )
            });
            if all_motorized {
                r.ragdoll.drive_to_pose_using_motors(w, &pose);
                r.drive = Some((Drive::Motors, pose));
                r.ragdoll.activate(w);
                Ok(mode)
            } else {
                Err("motors drive swing twist and hinge joints only".to_string())
            }
        }
        _ => {
            for i in 0..r.ragdoll.constraint_count() {
                let c = r.ragdoll.constraint_mut(w, i);
                if let Some(st) = c.downcast_mut::<SwingTwistConstraint>() {
                    st.set_swing_motor_state(MotorState::Off);
                    st.set_twist_motor_state(MotorState::Off);
                } else if let Some(h) = c.downcast_mut::<HingeConstraint>() {
                    h.set_motor_state(MotorState::Off);
                }
            }
            r.drive = None;
            r.ragdoll.activate(w);
            Ok(mode)
        }
    };
    world.insert_resource(physics);
    if result.is_ok() {
        crate::sync_out(world);
    }
    result
}

/// Wakes every body of a ragdoll.
pub fn activate_ragdoll(world: &mut World, root: Entity) -> Result<(), String> {
    object(world, root)?;
    let mut physics = world.remove_resource::<Physics>().unwrap();
    physics.objects.ragdolls[&root]
        .ragdoll
        .activate(&mut physics.world);
    world.insert_resource(physics);
    Ok(())
}

/// What `physics.ragdoll.get` reports.
pub fn ragdoll_info(world: &World, root: Entity) -> Result<Value, String> {
    let (physics, r) = object(world, root)?;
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
                "entity": e.to_bits(),
                "joint": skeleton.joint(j).name,
                "position": b.map(|b| to_vec3a(b.position()).to_array()),
            })
        })
        .collect();
    Ok(json!({
        "entity": root.to_bits(),
        "preset": r.preset,
        "active": r.ragdoll.is_active(&physics.world),
        "root_position": to_vec3a(p).to_array(),
        "root_rotation": q.to_array(),
        "bounds_min": bounds.min.to_array(),
        "bounds_max": bounds.max.to_array(),
        "drive": match &r.drive { None => "none", Some((Drive::Kinematic, _)) => "kinematic", Some((Drive::Motors, _)) => "motors" },
        "parts": parts,
    }))
}
