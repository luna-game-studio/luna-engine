//! The `physics.vehicle.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_physics::math::Vec3A;
use serde_json::{Value, json};

use crate::args::{desc, entity, invalid};
use crate::caps::{floats, rotation_arg, vec3_schema};
use crate::vehicle::{
    VEHICLE_KINDS, Vehicle, VehicleInput, create_vehicle, drive_vehicle, vehicle_info,
};

/// Entity 5 (generation 1) of the capability check fixture is a car.
const FIXTURE_VEHICLE: u64 = (1 << 32) | 8;

fn input_number(args: &Value, key: &str) -> Result<f32, luna_app::CapError> {
    match args.get(key) {
        None => Ok(0.0),
        Some(v) => v
            .as_f64()
            .map(|f| f as f32)
            .ok_or_else(|| invalid(format!("`{key}` must be a number"))),
    }
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let vehicle =
        || json!({"type": "integer", "description": "Vehicle entity from physics.vehicle.create."});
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
                 `WheelState`, its `Transform` the wheel's pose. Drive it with \
                 physics.vehicle_input.set; read it with physics.vehicle.get. Wheels find the ground \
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
            let e = create_vehicle(&mut app.world, kind, position, rotation, args.get("settings"))
                .map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": vehicle(),
                    "forward": {"type": "number", "minimum": -1, "maximum": 1, "description": "Throttle; negative reverses."},
                    "right": {"type": "number", "minimum": -1, "maximum": 1, "description": "Steering; positive turns right."},
                    "brake": {"type": "number", "minimum": 0, "maximum": 1},
                    "hand_brake": {"type": "number", "minimum": 0, "maximum": 1},
                },
            }),
            examples: vec![Example::new(json!({"entity": FIXTURE_VEHICLE, "forward": 1.0, "right": 0.3}), "drive vehicle 4 forward, turning right")],
            ..desc(
                "physics.vehicle_input.set",
                Effects::Mutating,
                "Drive vehicle",
                "Set a vehicle's throttle, steering, brake and hand brake.",
                "The input stays until changed (it is the entity's `VehicleInput`); omitted \
                 fields are 0. Wakes the vehicle.",
                &["vehicle", "car", "drive", "steer", "throttle", "brake"],
            )
        }
        .replaced_by_eval("luna.world.insert(vehicle, VehicleInput, { forward: 1, right: 0.2 })"),
        |app, args| {
            let e = entity(&args, "entity")?;
            let input = VehicleInput {
                forward: input_number(&args, "forward")?,
                right: input_number(&args, "right")?,
                brake: input_number(&args, "brake")?,
                hand_brake: input_number(&args, "hand_brake")?,
            };
            drive_vehicle(&mut app.world, e, input).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": vehicle()}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_VEHICLE}), "how fast vehicle 4 goes")],
            ..desc(
                "physics.vehicle.get",
                Effects::ReadOnly,
                "Get vehicle",
                "A vehicle's pose, engine RPM, gear, forward speed and per wheel contact.",
                "`speed` is along the chassis forward axis (m/s); `gear` is negative in reverse.",
                &["vehicle", "car", "rpm", "gear", "speed", "wheels"],
            )
        }
        .replaced_by_eval("luna.world.get(vehicle, VehicleState) and each wheel child's WheelState"),
        |app, args| {
            let e = entity(&args, "entity")?;
            vehicle_info(&app.world, e).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": vehicle()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_VEHICLE}), "remove vehicle 4")],
            ..desc(
                "physics.vehicle.remove",
                Effects::Destructive,
                "Remove vehicle",
                "Remove a vehicle with its chassis body and despawn the entity.",
                "Despawning the entity does the same.",
                &["vehicle", "despawn"],
            )
        }
        .replaced_by_eval("luna.world.despawn(vehicle)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            if app.world.get::<Vehicle>(e).is_none() {
                return Err(invalid(format!("entity {} is not a vehicle", e.to_bits())));
            }
            app.world.despawn(e);
            crate::sync_in(&mut app.world);
            Ok(json!({"removed": e.to_bits()}))
        },
    )
}
