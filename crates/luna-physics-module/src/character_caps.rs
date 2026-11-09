//! The `physics.character.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::json;

use crate::args::{desc, entity, invalid};
use crate::caps::{floats, shape_schema, vec3_schema};
use crate::character::{Character, character_info, create_character, move_character};

/// Entity 4 (generation 1) of the capability check fixture is a character.
const FIXTURE_CHARACTER: u64 = (1 << 32) | 6;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let character = || json!({"type": "integer", "description": "Character entity from physics.character.create."});
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {"type": "string", "enum": ["virtual", "rigid"], "default": "virtual", "description": "virtual: Jolt's CharacterVirtual (collide and slide, pushes bodies, walks stairs, sticks to the floor); rigid: a dynamic body that does not tip over."},
                    "shape": shape_schema(),
                    "position": vec3_schema("Center of the shape (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4},
                    "layer": {"type": "integer", "minimum": 0, "description": "Object layer (default 1, moving)."},
                    "max_slope_angle": {"type": "number", "minimum": 0, "maximum": 1.57, "description": "Steepest walkable slope, radians (default 50°)."},
                    "mass": {"type": "number", "minimum": 0, "description": "kg (70 virtual, 80 rigid)."},
                    "max_strength": {"type": "number", "minimum": 0, "description": "virtual: max push force in N (default 100)."},
                    "friction": {"type": "number", "minimum": 0, "description": "rigid: friction of the body (default 0.2)."},
                    "inner_body": {"type": "boolean", "default": true, "description": "virtual: a kinematic body that follows the character so ray casts and sensors see it."},
                    "stick_to_floor": {"type": "boolean", "default": true},
                    "step_up": {"type": "number", "minimum": 0, "default": 0.4, "description": "virtual: highest stair step it walks up (m)."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"position": [0.0, 1.0, 3.0]}), "a capsule character standing at z = 3"),
                Example::new(json!({"kind": "rigid", "shape": {"kind": "capsule", "half_height": 0.6, "radius": 0.3}, "position": [2.0, 1.0, 0.0]}), "a rigid body character"),
            ],
            ..desc(
                "physics.character.create",
                Effects::Mutating,
                "Create character",
                "Spawn a walking character (Jolt CharacterVirtual or rigid Character) and return its entity.",
                "Default shape: a capsule of half height 0.5 and radius 0.3, centered on \
                 `position`. Steer it with physics.character.move; read it with \
                 physics.character.get or the `CharacterState` component. Gravity is the \
                 world's.",
                &["character", "player", "walk", "controller", "capsule"],
            )
        }
        .replaced_by_eval("luna.world.spawn([[Transform, {}], [Character, { shape }], [CharacterInput, {}]]) with a shape entity from luna.api(codec).decode"),
        |app, args| {
            let e = create_character(&mut app.world, &args).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": character(),
                    "velocity": vec3_schema("Desired horizontal velocity, m/s (default 0: stand still)."),
                    "jump": {"type": "number", "minimum": 0, "description": "Jump speed, m/s, used at the next step on the ground."},
                },
            }),
            examples: vec![Example::new(json!({"entity": FIXTURE_CHARACTER, "velocity": [2.0, 0.0, 0.0]}), "walk character 3 along +x at 2 m/s")],
            ..desc(
                "physics.character.move",
                Effects::Mutating,
                "Move character",
                "Set a character's desired velocity and optionally make it jump.",
                "The input stays until changed (it is the entity's `CharacterInput`). On the \
                 ground the character moves with the ground plus this velocity; in the air it \
                 keeps its vertical speed.",
                &["character", "walk", "run", "jump", "input"],
            )
        }
        .replaced_by_eval("luna.world.insert(character, CharacterInput, { velocity: [2, 0, 0], jump: 4 })"),
        |app, args| {
            let e = entity(&args, "entity")?;
            let v = floats(&args, "velocity", [0.0; 3])?;
            let jump = crate::caps::number(&args, "jump", 0.0)?;
            move_character(&mut app.world, e, v, jump).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits(), "velocity": v, "jump": jump}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": character()}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_CHARACTER}), "is character 3 on the ground")],
            ..desc(
                "physics.character.get",
                Effects::ReadOnly,
                "Get character",
                "A character's position, velocity, ground state (on_ground, on_steep_ground, not_supported, in_air), ground and contacts.",
                "`ground_entity` is the entity it stands on (0 none); `contacts` lists what a \
                 virtual character touched in the last step.",
                &["character", "ground", "contacts", "state"],
            )
        }
        .replaced_by_eval("luna.world.get(character, CharacterState)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            character_info(&app.world, e).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": character()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_CHARACTER}), "remove character 3")],
            ..desc(
                "physics.character.remove",
                Effects::Destructive,
                "Remove character",
                "Remove a character and despawn its entity.",
                "Despawning the entity does the same.",
                &["character", "despawn"],
            )
        }
        .replaced_by_eval("luna.world.despawn(character)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            if app.world.get::<Character>(e).is_none() {
                return Err(invalid(format!("entity {} is not a character", e.to_bits())));
            }
            app.world.despawn(e);
            crate::sync_in(&mut app.world);
            Ok(json!({"removed": e.to_bits()}))
        },
    )
}
