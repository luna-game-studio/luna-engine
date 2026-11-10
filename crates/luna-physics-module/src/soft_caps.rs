//! The `physics.soft.*` capabilities.

use luna_app::{CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::json;

use crate::args::{desc, invalid};
use crate::caps::vec3_schema;
use crate::soft::{SOFT_PRESETS, create_soft_body};

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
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
                 a ray cast of `luna.physics.query.v1` hits their faces. The entity holds `SoftBody`, which names a \
                 child entity holding the settings blob; its `Transform` follows the body's \
                 center and the `vertices` blob holds the vertices relative to it.",
                &["soft body", "cloth", "rope", "deformable", "xpbd", "balloon"],
            )
        },
        |app, args| {
            let e = create_soft_body(&mut app.registry, &args).map_err(invalid)?;
            Ok(json!({"entity": e.to_bits()}))
        },
    )
}
