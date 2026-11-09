//! The `physics.ragdoll.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::json;

use crate::args::{desc, entity, invalid};
use crate::caps::vec3_schema;
use crate::ragdoll::{Ragdoll, activate_ragdoll, create_ragdoll, ragdoll_info, set_ragdoll_pose};

/// Entity 14 (generation 1) of the capability check fixture is a human ragdoll.
const FIXTURE_RAGDOLL: u64 = (1 << 32) | 14;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let ragdoll =
        || json!({"type": "integer", "description": "Ragdoll entity from physics.ragdoll.create."});
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "preset": {"type": "string", "enum": ["human", "custom"], "default": "human", "description": "human: Jolt's 12 part capsule human (LowerBody, MidBody, UpperBody, Head, UpperArmL/R, LowerArmL/R, UpperLegL/R, LowerLegL/R) on swing twist joints, 1.9 m tall, feet at `position`; custom: `parts`."},
                    "position": vec3_schema("Where the rest pose's origin goes (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4},
                    "motors": {"type": "boolean", "default": true, "description": "human: joint motors (20 Hz, 1000 N m) and 5 N m friction, needed to drive to poses."},
                    "activate": {"type": "boolean", "default": true},
                    "parts": {"type": "array", "description": "custom: [{name, parent (an earlier part's name; none for the first), shape, position, rotation, constraint: {type, settings}}] in world space of the rest pose; constraint types and settings as physics.constraint.create."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}, "parts": {"type": "array"}}})),
            examples: vec![
                Example::new(json!({"position": [0.0, 0.5, 2.0]}), "drop a human ragdoll"),
                Example::new(json!({"preset": "custom", "position": [3.0, 2.0, 0.0], "parts": [
                    {"name": "a", "shape": {"kind": "box", "half_extents": [0.3, 0.1, 0.1]}, "position": [0.0, 0.0, 0.0]},
                    {"name": "b", "parent": "a", "shape": {"kind": "box", "half_extents": [0.3, 0.1, 0.1]}, "position": [0.7, 0.0, 0.0],
                     "constraint": {"type": "hinge", "settings": {"point1": [0.35, 0.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}}}]}), "a two part custom ragdoll"),
            ],
            ..desc(
                "physics.ragdoll.create",
                Effects::Mutating,
                "Create ragdoll",
                "Spawn a ragdoll (Jolt's human or your parts and joints) and return its entity and part entities.",
                "The ragdoll entity holds `Ragdoll`, which names its last child holding the \
                 settings blob; every part is a child entity with `RagdollPart`, `Transform` \
                 (relative to the ragdoll) and `PhysicsBody`. The ragdoll entity's `Transform` \
                 follows the root part. Parts are stabilized, adjacent parts do not collide. \
                 Pose it with physics.ragdoll_pose.set.",
                &["ragdoll", "skeleton", "human", "character", "limp"],
            )
        },
        |app, args| {
            let e = create_ragdoll(&mut app.world, &args).map_err(invalid)?;
            let info = ragdoll_info(&app.world, e).map_err(invalid)?;
            let parts: Vec<_> = info["parts"].as_array().unwrap().iter().map(|p| p["entity"].clone()).collect();
            Ok(json!({"entity": e.to_bits(), "parts": parts}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": ragdoll(),
                    "mode": {"type": "string", "enum": ["teleport", "kinematic", "motors", "off"], "default": "teleport", "description": "teleport: put the bodies there now; kinematic: move them there every step (holding the pose against gravity); motors: drive the joint motors to it (the body stays dynamic); off: stop driving and turn the motors off."},
                    "turns": {"type": "array", "description": "[{joint, axis, angle}]: from the rest pose, turn `joint` (with its children) by `angle` radians around `axis` (rest pose world space) through its joint point. None is the rest pose."},
                },
            }),
            examples: vec![
                Example::new(json!({"entity": FIXTURE_RAGDOLL, "mode": "motors", "turns": [{"joint": "UpperArmL", "axis": [0.0, 0.0, 1.0], "angle": -1.2}, {"joint": "UpperArmR", "axis": [0.0, 0.0, 1.0], "angle": 1.2}]}), "drive ragdoll 14 to lower its arms"),
                Example::new(json!({"entity": FIXTURE_RAGDOLL, "mode": "kinematic"}), "hold ragdoll 14 in its rest pose"),
            ],
            ..desc(
                "physics.ragdoll_pose.set",
                Effects::Mutating,
                "Set ragdoll pose",
                "Pose a ragdoll at once, drive it to a pose by kinematics or by its motors, or stop driving.",
                "Writes the `ragdoll_pose` blob and `RagdollInput`. The pose is placed where the \
                 ragdoll's root is now. Motors need the human's \
                 `motors` (or motor settings in custom joints) and swing twist or hinge joints.",
                &["ragdoll", "pose", "animate", "motor", "kinematic"],
            )
        },
        |app, args| {
            let e = entity(&args, "entity")?;
            let mode = set_ragdoll_pose(&mut app.world, e, &args).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits(), "mode": mode}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": ragdoll()}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_RAGDOLL}), "wake ragdoll 14")],
            ..desc(
                "physics.ragdoll.enable",
                Effects::Mutating,
                "Activate ragdoll",
                "Wake every body of a ragdoll.",
                "A sleeping ragdoll stays asleep until something touches it.",
                &["ragdoll", "wake", "activate"],
            )
        },
        |app, args| {
            let e = entity(&args, "entity")?;
            activate_ragdoll(&mut app.world, e).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": ragdoll()}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_RAGDOLL}), "where ragdoll 14's parts are")],
            ..desc(
                "physics.ragdoll.get",
                Effects::ReadOnly,
                "Get ragdoll",
                "A ragdoll's root pose, bounds, awake state, drive mode and every part's entity, joint name and position.",
                "",
                &["ragdoll", "parts", "pose", "state"],
            )
        }
        .replaced_by_eval("luna.world.get(ragdoll, RagdollState) and its RagdollPart children's Transform"),
        |app, args| {
            let e = entity(&args, "entity")?;
            ragdoll_info(&app.world, e).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": ragdoll()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_RAGDOLL}), "remove ragdoll 14")],
            ..desc(
                "physics.ragdoll.remove",
                Effects::Destructive,
                "Remove ragdoll",
                "Remove a ragdoll, its bodies and joints, and despawn its entities.",
                "Despawning the ragdoll entity does the same; removing `Ragdoll` removes the bodies and keeps the entities.",
                &["ragdoll", "despawn"],
            )
        }
        .replaced_by_eval("luna.world.despawn(ragdoll)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            if app.world.get::<Ragdoll>(e).is_none() {
                return Err(invalid(format!("entity {} is not a ragdoll", e.to_bits())));
            }
            app.world.despawn(e);
            crate::sync_in(&mut app.world);
            Ok(json!({"removed": e.to_bits()}))
        },
    )
}
