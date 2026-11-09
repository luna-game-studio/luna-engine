//! The `physics_hair.*` capabilities of `luna.physics_hair`.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::json;

use crate::args::{desc, entity, invalid};
use crate::caps::{boolean, vec3_schema};
use crate::hair::{PhysicsHair, create_hair, hair_info};

/// Entity 2 (generation 1) of the capability check fixture is a head with hair.
const FIXTURE_HEAD: u64 = (1 << 32) | 2;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let groom =
        || json!({"type": "integer", "description": "Entity with hair, from physics_hair.create."});
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "entity": {"type": "integer", "description": "Grow the hair on this entity (it follows its Transform); default a new kinematic sphere head of `radius` (a convex hull the hair collides with)."},
                    "position": vec3_schema("Where the new head goes (default [0, 1.5, 0])."),
                    "strands": {"type": "integer", "minimum": 1, "maximum": 4096, "default": 64},
                    "segments": {"type": "integer", "minimum": 1, "maximum": 64, "default": 12, "description": "Rods per strand."},
                    "length": {"type": "number", "exclusiveMinimum": 0, "default": 0.3},
                    "radius": {"type": "number", "exclusiveMinimum": 0, "default": 0.12, "description": "Radius of the sphere the roots sit on."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"position": [0.0, 1.5, 2.0]}), "a head with 64 strands of 30 cm hair"),
                Example::new(json!({"entity": FIXTURE_HEAD, "strands": 200, "length": 0.5}), "longer, thicker hair on entity 1"),
            ],
            ..desc(
                "physics_hair.create",
                Effects::Mutating,
                "Create hair",
                "Grow GPU simulated hair strands on a sphere around an entity (or a new head) that the hair follows.",
                "Strands are Cosserat rods solved on the GPU in render passes, pulled by gravity \
                 and colliding with bodies (the head is one). Moving the entity's \
                 `Transform` drags the roots. Needs a GPU renderer; with the null backend the \
                 hair exists but is not simulated. The `PhysicsHair` component holds the groom.",
                &["hair", "strands", "fur", "groom", "gpu", "cosserat"],
            )
        }
        .replaced_by_eval("luna.world.spawn([[Transform, {}], [PhysicsHair, { strands: 128, segments: 8, length: 0.3, radius: 0.1 }]])"),
        |app, args| {
            let e = create_hair(&mut app.world, &args).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": groom(),
                    "positions": {"type": "boolean", "default": false, "description": "Include every strand vertex (world space)."},
                },
            }),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_HEAD}), "is entity 1's hair simulated, how low it hangs")],
            ..desc(
                "physics_hair.get",
                Effects::ReadOnly,
                "Get hair",
                "Strand and vertex counts, whether the hair runs on the GPU (and why not), frames simulated, bounds and lowest tip.",
                "Asking starts reading the strands back from the GPU; they arrive frames later and keep \
                 coming until 120 frames after the last ask. Bounds and lowest tip are missing \
                 until the first arrived.",
                &["hair", "strands", "stats"],
            )
        },
        |app, args| {
            let e = entity(&args, "entity")?;
            let positions = boolean(&args, "positions", false)?;
            hair_info(&mut app.world, e, positions).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": groom()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_HEAD}), "shave entity 1")],
            ..desc(
                "physics_hair.remove",
                Effects::Destructive,
                "Remove hair",
                "Remove an entity's hair (the entity stays).",
                "",
                &["hair", "remove"],
            )
        }
        .replaced_by_eval("luna.world.remove(entity, PhysicsHair)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            if !app.world.remove::<PhysicsHair>(e) {
                return Err(invalid(format!("entity {} has no hair", e.to_bits())));
            }
            Ok(json!({"removed": e.to_bits()}))
        },
    )
}
