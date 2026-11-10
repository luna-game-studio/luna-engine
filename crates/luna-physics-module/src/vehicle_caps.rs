//! The `physics.vehicle.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_physics::math::Vec3A;
use serde_json::{Value, json};

use crate::args::{desc, invalid};
use crate::caps::{floats, rotation_arg, vec3_schema};
use crate::vehicle::{VEHICLE_KINDS, create_vehicle};

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["kind"],
                "properties": {
                    "kind": {"type": "string", "enum": VEHICLE_KINDS, "description": "car: Jolt's 4 wheeled sample car; motorcycle: the leaning two wheeler; tank: two tracks of 9 wheels."},
                    "position": vec3_schema("Chassis position (default origin); put it above the ground."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "Quaternion [x, y, z, w]; the vehicle faces +z."},
                    "settings": {"type": "object", "description": "Overrides of the preset. All kinds: mass, max_torque, min_rpm, max_rpm, transmission (auto|manual), gear_ratios, shift_up_rpm, shift_down_rpm, clutch_strength. car: half_extents, wheel_radius, wheel_width, suspension_min_length, suspension_max_length, max_steering_angle, four_wheel_drive, anti_roll_bars, tester (ray|sphere|cylinder)."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"kind": "car", "position": [0.0, 2.0, 0.0]}), "a car above the origin"),
                Example::new(json!({"kind": "car", "position": [0.0, 2.0, 6.0], "settings": {"four_wheel_drive": true, "max_torque": 800.0}}), "a stronger 4x4"),
                Example::new(json!({"kind": "tank", "position": [8.0, 2.0, 0.0]}), "a tank"),
            ],
            ..desc(
                "physics.vehicle.create",
                Effects::Mutating,
                "Create vehicle",
                "Spawn a wheeled car, motorcycle or tank from Jolt's presets and return its chassis entity.",
                "The chassis is a `RigidBody` entity (an offset center of mass box) with \
                 `Vehicle`, `VehicleEngine`, `VehicleTransmission`, `VehicleInput` and \
                 `VehicleState`; each wheel is a child entity with `VehicleWheel` and \
                 `WheelState`, its `Transform` the wheel's pose. Drive it through \
                 `VehicleInput`; read `VehicleState` and `WheelState`. Wheels find the ground \
                 in the moving layer's collision set.",
                &["vehicle", "car", "drive", "wheels", "tank", "motorcycle", "bike"],
            )
        },
        |app, args| {
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("`kind` must be one of {}", VEHICLE_KINDS.join(", "))))?;
            let position = Vec3A::from_array(floats(&args, "position", [0.0; 3])?);
            let rotation = rotation_arg(&args)?;
            let e = create_vehicle(&mut app.registry, kind, position, rotation, args.get("settings"))
                .map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )
}
