//! The `physics.constraint.*` capabilities.

use luna_app::{CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use crate::args::{desc, entity, invalid};
use crate::joint::{
    JOINT_TYPES, create_joint, joint_info, list_joints, remove_joint, set_joint_enabled,
    set_joint_motor,
};

fn entity_schema(what: &str) -> Value {
    json!({"type": "integer", "description": what})
}

/// Entity 3 (generation 1) of the capability check fixture is a hinge joint.
const FIXTURE_JOINT: u64 = (1 << 32) | 5;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let joint = || entity_schema("Joint entity from physics.constraint.create.");
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["type", "body2"],
                "properties": {
                    "type": {"type": "string", "enum": JOINT_TYPES},
                    "body1": {"type": ["integer", "null"], "description": "Entity of body 1; absent or null attaches body 2 to the world."},
                    "body2": entity_schema("Entity of body 2 (from physics.body.create)."),
                    "settings": {"type": "object", "description": "Fields of Jolt's <Type>ConstraintSettings in snake case. Common: space (world|local, default world), enabled, priority, num_velocity_steps_override, num_position_steps_override. point/distance/fixed/hinge/slider/cone: point1, point2 (default point1). hinge: hinge_axis1/2, normal_axis1/2, limits_min, limits_max, limits_spring, max_friction_torque, motor. slider: slider_axis1/2, normal_axis1/2, limits_min, limits_max, max_friction_force, motor. distance: min_distance, max_distance, limits_spring. fixed: auto_detect_point, axis_x1/2, axis_y1/2. cone: twist_axis1/2, half_cone_angle. swing_twist: position1/2, twist_axis1/2, plane_axis1/2, swing_type (cone|pyramid), normal_half_cone_angle, plane_half_cone_angle, twist_min_angle, twist_max_angle, max_friction_torque, swing_motor, twist_motor. six_dof: position1/2, axis_x1/2, axis_y1/2, limit_min[6], limit_max[6], max_friction[6], fixed/free (axis names translation_x..rotation_z), motors {axis: motor}. path: path {points: [{position, tangent, normal}], looping}, path_position, path_rotation, path_fraction, max_friction_force, position_motor, rotation_constraint_type. gear: hinge_axis1/2, ratio, hinge1/hinge2 (joint entities). rack_and_pinion: hinge_axis, slider_axis, ratio, hinge/slider (joint entities). pulley: body_point1/2, fixed_point1/2, ratio, min_length, max_length. A spring is {mode, frequency_or_stiffness, damping}; a motor {spring, min/max_force_limit, min/max_torque_limit}. Angles in radians."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"type": "hinge", "body2": 4294967297u64, "settings": {"point1": [0.0, 3.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}}), "hang entity 0 from a hinge in the world"),
                Example::new(json!({"type": "distance", "body1": 4294967297u64, "body2": 4294967299u64, "settings": {"point1": [0.0, 2.0, 0.0], "point2": [1.5, 2.0, 0.0]}}), "a rod between entities 1 and 3"),
                Example::new(json!({"type": "six_dof", "body2": 4294967297u64, "settings": {"position1": [0.0, 2.0, 0.0], "fixed": ["translation_x", "translation_z", "rotation_x", "rotation_y", "rotation_z"]}}), "let entity 0 only move up and down"),
            ],
            ..desc(
                "physics.constraint.create",
                Effects::Mutating,
                "Create constraint",
                "Join two bodies (or a body and the world) with a joint of any Jolt type and return its entity.",
                "Types: point, distance, fixed, hinge, slider, cone, swing_twist, six_dof, path, \
                 gear, rack_and_pinion, pulley. Settings are in world space unless `space` is \
                 `local`; the second point and axes default to the first. The joint is an entity \
                 with `PhysicsJoint` and the settings component of its type (`HingeJoint`, ...), \
                 which `ecs.spawn` and `ecs.set` write too; losing a body detaches the joint \
                 (`JointState`) until the body is back. Unknown settings fields are an error.",
                &["constraint", "joint", "hinge", "rope", "chain", "motor"],
            )
        }
        .replaced_by_eval("luna.world.spawn([[PhysicsJoint, { body1, body2, enabled: true }], [PointJoint, { point1, point2 }]])"),
        |app, args| {
            let kind = args.get("type").and_then(Value::as_str).ok_or_else(|| {
                invalid(format!("`type` must be one of {}", JOINT_TYPES.join(", ")))
            })?;
            let body1 = match args.get("body1") {
                None | Some(Value::Null) => None,
                Some(_) => Some(entity(&args, "body1")?),
            };
            let body2 = entity(&args, "body2")?;
            let e = create_joint(&mut app.world, kind, body1, body2, args.get("settings"))
                .map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": joint()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_JOINT}), "remove joint entity 3")],
            ..desc(
                "physics.constraint.remove",
                Effects::Destructive,
                "Remove constraint",
                "Remove a joint and despawn its entity; the bodies stay.",
                "Despawning the joint entity does the same.",
                &["constraint", "joint", "break"],
            )
        }
        .replaced_by_eval("luna.world.despawn(joint)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            remove_joint(&mut app.world, e).map_err(invalid)?;
            Ok(json!({"removed": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity", "enabled"], "properties": {"entity": joint(), "enabled": {"type": "boolean"}}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_JOINT, "enabled": false}), "let go of what joint 2 holds")],
            ..desc(
                "physics.constraint.set",
                Effects::Mutating,
                "Enable constraint",
                "Turn a joint on or off without removing it; wakes its bodies.",
                "Writes `PhysicsJoint::enabled`, which the module applies at once.",
                &["constraint", "joint", "disable", "toggle"],
            )
        }
        .replaced_by_eval("luna.world.set(joint, PhysicsJoint, { enabled: false })"),
        |app, args| {
            let e = entity(&args, "entity")?;
            let on = args
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalid("`enabled` must be true or false".into()))?;
            set_joint_enabled(&mut app.world, e, on).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits(), "enabled": on}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": joint(),
                    "state": {"type": "string", "enum": ["off", "velocity", "position", "position_and_velocity"], "description": "Motor state (hinge, slider, path; swing twist: both motors)."},
                    "swing_state": {"type": "string", "description": "swing_twist only."},
                    "twist_state": {"type": "string", "description": "swing_twist only."},
                    "states": {"type": "object", "description": "six_dof: {translation_x..rotation_z: state}."},
                    "target_angular_velocity": {"description": "hinge: rad/s; swing_twist, six_dof: [x, y, z] in constraint space."},
                    "target_angle": {"type": "number", "description": "hinge, radians."},
                    "target_velocity": {"description": "slider, path: m/s; six_dof: [x, y, z]."},
                    "target_position": {"description": "slider: m; six_dof: [x, y, z]."},
                    "target_orientation": {"type": "array", "description": "swing_twist, six_dof: quaternion [x, y, z, w] in constraint space."},
                    "target_path_fraction": {"type": "number", "description": "path only."},
                },
            }),
            examples: vec![Example::new(json!({"entity": FIXTURE_JOINT, "state": "velocity", "target_angular_velocity": 3.0}), "spin hinge 2 at 3 rad/s")],
            ..desc(
                "physics.constraint_motor.set",
                Effects::Mutating,
                "Set constraint motor",
                "Set motor states and targets of a hinge, slider, swing twist, six DOF or path joint.",
                "Only the given fields change; they are written to the joint's settings component \
                 (`motor_state`, `target_*`) and applied at once. Returns the motor as it is now. \
                 Position targets need the motor's spring and torque or force limits from the \
                 create settings. Wakes the bodies.",
                &["constraint", "joint", "motor", "drive", "servo", "target"],
            )
        }
        .replaced_by_eval("luna.world.set(joint, HingeJoint, { motor_state: 1, target_angular_velocity: 2 })"),
        |app, args| {
            let e = entity(&args, "entity")?;
            set_joint_motor(&mut app.world, e, &args).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": joint()}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_JOINT}), "how hard joint 2 pulls")],
            ..desc(
                "physics.constraint.get",
                Effects::ReadOnly,
                "Get constraint",
                "A joint's type, bodies, enabled flag, status, total lambdas, motor and current angle or position.",
                "`status` is live, detached (a body or coupled joint is missing) or invalid. \
                 `lambdas` are the impulses of the last step per part (N s, or N m s for \
                 rotations); divide by the step time for forces. `current` is the hinge angle, \
                 slider position, path fraction or pulley length; both are null without a \
                 constraint.",
                &["constraint", "joint", "lambda", "force", "inspect"],
            )
        }
        .replaced_by_eval("luna.world.get(joint, PhysicsJoint), the kind component and JointState"),
        |app, args| {
            let e = entity(&args, "entity")?;
            joint_info(&mut app.world, e).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "every joint")],
            ..desc(
                "physics.constraint.list",
                Effects::ReadOnly,
                "List constraints",
                "Every joint with its type, bodies, enabled flag and status.",
                "In entity order.",
                &["constraint", "joint", "list"],
            )
        }
        .replaced_by_eval("luna.world.query(PhysicsJoint)"),
        |app, _| {
            let joints = list_joints(&mut app.world).map_err(CapError::Failed)?;
            Ok(json!({"constraints": joints}))
        },
    )
}
