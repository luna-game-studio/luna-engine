//! The `physics.soft.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use crate::args::{desc, entity, invalid};
use crate::caps::{boolean, vec3_schema};
use crate::soft::{
    SOFT_PRESETS, SoftBody, create_soft_body, pin_soft_body_vertices, soft_body_info,
};

/// Entity 28 (generation 1) of the capability check fixture is a cloth.
const FIXTURE_SOFT: u64 = (1 << 32) | 28;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let soft =
        || json!({"type": "integer", "description": "Soft body entity from physics.soft.create."});
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["preset"],
                "properties": {
                    "preset": {"type": "string", "enum": SOFT_PRESETS, "description": "cloth: size_x x size_z vertices `spacing` apart in the XZ plane, pin corners|edge|none (default corners); rope: `segments` Cosserat rods over `length` along +x, first vertex pinned; sphere: pressurized ball of `radius`; cube: `grid`³ vertices `spacing` apart; mesh: your `vertices` and `faces`."},
                    "position": vec3_schema("Where the body's origin goes (default origin)."),
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4},
                    "size_x": {"type": "integer", "minimum": 2, "maximum": 128, "default": 16},
                    "size_z": {"type": "integer", "minimum": 2, "maximum": 128},
                    "spacing": {"type": "number", "exclusiveMinimum": 0},
                    "pin": {"type": "string", "enum": ["corners", "edge", "none"]},
                    "segments": {"type": "integer", "minimum": 1},
                    "length": {"type": "number", "exclusiveMinimum": 0},
                    "radius": {"type": "number", "exclusiveMinimum": 0},
                    "grid": {"type": "integer", "minimum": 2, "maximum": 32},
                    "vertices": {"type": "array", "items": {"type": "array"}, "description": "mesh: [[x, y, z], ...]"},
                    "faces": {"type": "array", "items": {"type": "array"}, "description": "mesh: [[a, b, c], ...] vertex indices, counter-clockwise seen from outside."},
                    "pinned": {"type": "array", "items": {"type": "integer"}, "description": "Vertex indices to pin instead of the preset's."},
                    "compliance": {"type": "number", "minimum": 0, "default": 0.0001, "description": "Edge compliance (inverse stiffness)."},
                    "bend": {"type": "string", "enum": ["none", "distance", "dihedral"], "default": "none"},
                    "bend_compliance": {"type": "number", "minimum": 0},
                    "lra": {"type": "string", "enum": ["none", "euclidean", "geodesic"], "default": "none", "description": "Long range attachments to the pinned vertices (keep cloth from stretching)."},
                    "layer": {"type": "integer", "minimum": 0},
                    "settings": {"type": "object", "description": "iterations, pressure (sphere default 2000), friction, restitution, linear_damping, gravity_factor, vertex_radius, allow_sleeping, faces_double_sided."},
                },
            }),
            output_schema: Some(json!({"type": "object", "properties": {"entity": {"type": "integer"}}})),
            examples: vec![
                Example::new(json!({"preset": "cloth", "position": [0.0, 3.0, 0.0], "size_x": 12, "spacing": 0.15}), "a cloth pinned at its corners"),
                Example::new(json!({"preset": "rope", "position": [0.0, 4.0, 0.0], "segments": 16, "length": 3.0}), "a rope hanging from one end"),
                Example::new(json!({"preset": "sphere", "position": [2.0, 3.0, 0.0], "radius": 0.4}), "a bouncy pressurized ball"),
            ],
            ..desc(
                "physics.soft.create",
                Effects::Mutating,
                "Create soft body",
                "Spawn a cloth, rope, pressurized sphere, soft cube or custom triangle mesh soft body.",
                "Soft bodies collide with rigid bodies (not with each other) and are bodies: \
                 physics.ray.cast hits their faces. The entity holds `SoftBody`, which names a \
                 child entity holding the settings blob; its `Transform` follows the body's \
                 center and the `vertices` blob holds the vertices relative to it.",
                &["soft body", "cloth", "rope", "deformable", "xpbd", "balloon"],
            )
        },
        |app, args| {
            let e = create_soft_body(&mut app.world, &args).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "required": ["entity", "vertices"],
                "properties": {
                    "entity": soft(),
                    "vertices": {"type": "array", "items": {"type": "integer", "minimum": 0}},
                    "pinned": {"type": "boolean", "default": true, "description": "false unpins."},
                },
            }),
            examples: vec![Example::new(
                json!({"entity": FIXTURE_SOFT, "vertices": [0], "pinned": false}),
                "let one corner of cloth 28 go",
            )],
            ..desc(
                "physics.soft_pin.set",
                Effects::Mutating,
                "Pin soft body vertices",
                "Pin vertices of a soft body in place, or unpin them so they move again.",
                "Pinned vertices are kinematic (inverse mass 0). Returns how many vertices are \
                 pinned now. Wakes the body.",
                &["soft body", "cloth", "pin", "attach", "release"],
            )
        }
        .replaced_by_eval("luna.world.setBlob(soft, blob(\"luna-physics-module::soft_pins\"), new Uint32Array([0, 15]))"),
        |app, args| {
            let e = entity(&args, "entity")?;
            let list: Option<Vec<u32>> =
                args.get("vertices")
                    .and_then(Value::as_array)
                    .and_then(|a| {
                        a.iter()
                            .map(|i| i.as_u64().and_then(|i| u32::try_from(i).ok()))
                            .collect()
                    });
            let list = list.ok_or_else(|| invalid("`vertices` must list vertex indices".into()))?;
            let pinned = boolean(&args, "pinned", true)?;
            let n = pin_soft_body_vertices(&mut app.world, e, &list, pinned).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits(), "pinned": n}))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": soft(), "vertices": {"type": "boolean", "default": false, "description": "Also return every vertex position."}}}),
            idempotent: true,
            examples: vec![Example::new(json!({"entity": FIXTURE_SOFT}), "how far cloth 28 sags")],
            ..desc(
                "physics.soft.get",
                Effects::ReadOnly,
                "Soft body stats",
                "A soft body's vertex, face, edge and pin counts, center, lowest point, volume, bounds and sleep state.",
                "`center` is the mean vertex, `lowest` the lowest vertex height; with \
                 `vertices: true` also `positions` in world space.",
                &["soft body", "cloth", "stats", "vertices"],
            )
        }
        .replaced_by_eval("luna.world.get(soft, SoftBodyState) and its vertices blob"),
        |app, args| {
            let e = entity(&args, "entity")?;
            let all = boolean(&args, "vertices", false)?;
            soft_body_info(&app.world, e, all).map_err(invalid)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {"entity": soft()}}),
            examples: vec![Example::new(json!({"entity": FIXTURE_SOFT}), "remove cloth 28")],
            ..desc(
                "physics.soft.remove",
                Effects::Destructive,
                "Remove soft body",
                "Remove a soft body and despawn its entity.",
                "Despawning the entity does the same.",
                &["soft body", "despawn"],
            )
        }
        .replaced_by_eval("luna.world.despawn(soft)"),
        |app, args| {
            let e = entity(&args, "entity")?;
            if app.world.get::<SoftBody>(e).is_none() {
                return Err(invalid(format!("entity {} is not a soft body", e.to_bits())));
            }
            app.world.despawn(e);
            crate::sync_in(&mut app.world);
            Ok(json!({"removed": e.to_bits()}))
        },
    )
}
