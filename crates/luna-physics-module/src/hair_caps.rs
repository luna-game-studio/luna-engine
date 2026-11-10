//! The `physics_hair.*` capabilities of `luna.physics_hair`.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::json;

use crate::args::{desc, entity, invalid};
use crate::caps::boolean;
use crate::hair::hair_info;

/// Entity 3 (generation 1) of the capability check fixture is a head with hair.
const FIXTURE_HEAD: u64 = (1 << 32) | 3;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity"],
                "properties": {
                    "entity": {"type": "integer", "description": "Entity with `PhysicsHair`."},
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
            hair_info(&mut app.registry, e, positions).map_err(invalid)
        },
    )
}
