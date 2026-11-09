//! The `render.*` capabilities.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use luna_ecs::Entity;

use crate::procedural::{GREYS, make_checker, make_sphere};
use crate::{DebugView, Material, RENDERER, RenderSettings, Renderer, RendererHandle, Texture};

fn renderer<R>(handle: &RendererHandle, f: impl FnOnce(&mut Renderer) -> R) -> Result<R, CapError> {
    handle
        .with(f)
        .ok_or_else(|| CapError::Failed("the renderer is not running".into()))
}

/// The settings on the `luna.renderer` singleton, written back marked.
fn settings(app: &mut App) -> &mut RenderSettings {
    let singleton = app.world.singleton(RENDERER);
    if app.world.get::<RenderSettings>(singleton).is_none() {
        app.world.insert(singleton, (RenderSettings::default(),));
    }
    app.world.get_mut::<RenderSettings>(singleton).unwrap()
}

fn desc(
    id: &str,
    effects: Effects,
    title: &str,
    summary: &str,
    description: &str,
) -> CapabilityDesc {
    CapabilityDesc {
        title: title.into(),
        summary: summary.into(),
        description: description.into(),
        keywords: vec!["render".into(), "graphics".into()],
        ..CapabilityDesc::new(id, effects)
    }
}

fn stats(handle: &RendererHandle) -> Result<Value, CapError> {
    renderer(handle, |r| r.stats())
}

fn set_debug_view(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = args.get("view").and_then(Value::as_str).unwrap_or("");
    let view = DebugView::from_name(name).ok_or_else(|| {
        CapError::InvalidArgs(format!(
            "`view` must be one of lit, albedo, normal, clusters, lod; got `{name}`"
        ))
    })?;
    settings(app).debug_view = view as u32;
    Ok(json!({ "view": view.name() }))
}

fn set_lod_threshold(app: &mut App, args: Value) -> Result<Value, CapError> {
    let pixels = args
        .get("pixels")
        .and_then(Value::as_f64)
        .filter(|p| p.is_finite() && *p > 0.0)
        .ok_or_else(|| CapError::InvalidArgs("`pixels` must be a positive number".into()))?;
    settings(app).lod_threshold_px = pixels as f32;
    Ok(json!({ "pixels": pixels }))
}

fn set_occlusion(app: &mut App, args: Value) -> Result<Value, CapError> {
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| CapError::InvalidArgs("`enabled` must be a boolean".into()))?;
    settings(app).occlusion = enabled;
    Ok(json!({ "enabled": enabled }))
}

fn set_backface_culling(app: &mut App, args: Value) -> Result<Value, CapError> {
    let enabled = args
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| CapError::InvalidArgs("`enabled` must be a boolean".into()))?;
    settings(app).backface_culling = enabled;
    Ok(json!({ "enabled": enabled }))
}

fn describe_frame(handle: &RendererHandle) -> Result<Value, CapError> {
    renderer(handle, |r| r.describe_frame())?.map_err(CapError::Failed)
}

fn screenshot(handle: &RendererHandle, args: Value) -> Result<Value, CapError> {
    let path = match args.get("path") {
        None => std::env::temp_dir().join("luna-screenshot.png"),
        Some(Value::String(p)) if !p.is_empty() => p.into(),
        Some(_) => return Err(CapError::InvalidArgs("`path` must be a file path".into())),
    };
    let image = renderer(handle, |r| r.read_frame())?.map_err(CapError::Failed)?;
    image.write_png(&path).map_err(CapError::Failed)?;
    Ok(json!({ "path": path.display().to_string(), "width": image.width, "height": image.height }))
}

fn add_mesh_sphere(app: &mut App, args: Value) -> Result<Value, CapError> {
    let n = match args.get("subdivisions") {
        None => 16,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=128).contains(n))
            .ok_or_else(|| CapError::InvalidArgs("`subdivisions` must be 1..=128".into()))?
            as u32,
    };
    let m = make_sphere(&mut app.world, n).map_err(CapError::Failed)?;
    let mesh = m.mesh.map(Entity::to_bits);
    Ok(
        json!({ "mesh": mesh, "triangles": m.triangles, "clusters": m.clusters, "levels": m.levels }),
    )
}

fn color<const N: usize>(
    args: &Value,
    key: &str,
    alpha: Option<f32>,
) -> Result<Option<[f32; N]>, CapError> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let invalid = || CapError::InvalidArgs(format!("`{key}` must be {N} numbers in 0..=1"));
    let numbers: Vec<f32> = value
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|v| {
            v.as_f64()
                .filter(|x| (0.0..=1.0).contains(x))
                .map(|x| x as f32)
        })
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    let mut out = [alpha.unwrap_or(0.0); N];
    if numbers.len() != N && !(alpha.is_some() && numbers.len() == N - 1) {
        return Err(invalid());
    }
    out[..numbers.len()].copy_from_slice(&numbers);
    Ok(Some(out))
}

fn add_checker_texture(app: &mut App, args: Value) -> Result<Value, CapError> {
    let int = |key: &str, default: u64, max: u64| match args.get(key) {
        None => Ok(default),
        Some(v) => v.as_u64().filter(|n| (1..=max).contains(n)).ok_or_else(|| {
            CapError::InvalidArgs(format!("`{key}` must be an integer in 1..={max}"))
        }),
    };
    let size = int("size", 256, 4096)? as u32;
    let cells = int("cells", 8, size as u64)? as u32;
    let colors = match args.get("colors") {
        None => GREYS,
        Some(Value::Array(c)) if c.len() == 2 => {
            let two = json!({ "a": c[0], "b": c[1] });
            [
                color::<4>(&two, "a", Some(1.0))?.unwrap(),
                color::<4>(&two, "b", Some(1.0))?.unwrap(),
            ]
        }
        Some(_) => {
            return Err(CapError::InvalidArgs(
                "`colors` must hold two colors".into(),
            ));
        }
    };
    let texture =
        make_checker(&mut app.world, size, cells, colors).map_err(CapError::InvalidArgs)?;
    Ok(json!({ "texture": texture.to_bits(), "size": size, "cells": cells }))
}

fn entity(app: &App, args: &Value, key: &str) -> Result<Option<Entity>, CapError> {
    let Some(v) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    v.as_u64()
        .and_then(Entity::from_bits)
        .filter(|&e| app.world.contains(e))
        .map(Some)
        .ok_or_else(|| CapError::InvalidArgs(format!("`{key}` must be a live entity")))
}

fn set_material(app: &mut App, args: Value) -> Result<Value, CapError> {
    let target = entity(app, &args, "material")?;
    let mut m = target
        .and_then(|e| app.world.get::<Material>(e).copied())
        .unwrap_or_default();
    if let Some(c) = color::<4>(&args, "base_color", Some(1.0))? {
        m.base_color = c;
    }
    if let Some(c) = color::<3>(&args, "emissive", None)? {
        m.emissive = c;
    }
    for (key, field) in [
        ("metallic", &mut m.metallic),
        ("roughness", &mut m.roughness),
    ] {
        if let Some(v) = args.get(key) {
            *field = v
                .as_f64()
                .filter(|x| (0.0..=1.0).contains(x))
                .ok_or_else(|| {
                    CapError::InvalidArgs(format!("`{key}` must be a number in 0..=1"))
                })? as f32;
        }
    }
    for (key, field) in [
        ("base_color_tex", &mut m.base_color_tex),
        ("normal_tex", &mut m.normal_tex),
        ("metal_rough_tex", &mut m.metal_rough_tex),
    ] {
        if args.get(key).is_some() {
            let texture = entity(app, &args, key)?;
            if texture.is_some_and(|t| app.world.get::<Texture>(t).is_none()) {
                return Err(CapError::InvalidArgs(format!(
                    "`{key}` must be a texture entity, or null for none"
                )));
            }
            *field = texture;
        }
    }
    let e = match target {
        Some(e) => {
            app.world.insert(e, (m,));
            e
        }
        None => app.world.spawn((m,)),
    };
    Ok(json!({ "material": e.to_bits() }))
}

pub(crate) fn register(
    ctx: &mut ModuleContext,
    handle: &RendererHandle,
) -> Result<(), ModuleError> {
    let views = json!(["lit", "albedo", "normal", "clusters", "lod"]);
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "Counts of the last frame")],
            ..desc(
                "render.stats",
                Effects::ReadOnly,
                "Renderer statistics",
                "Backend, frame time, the last frame's counts and a recent frame's visible clusters and triangles.",
                "`visible_*`, `tested_clusters`, `occluded_*` and `dropped_*` come from the GPU \
                 cull passes of a recent frame, read back without waiting for the GPU (null \
                 until the first read arrives, and on the null backend). \
                 `visible_instances` passed the GPU instance cull; `tested_clusters` reached the \
                 cluster test through the BVH traversal; `occluded_instances` / `_nodes` / \
                 `_clusters` were in the frustum (clusters: and the LOD cut) but hidden behind \
                 closer geometry; `backfacing_clusters` were in the LOD cut and the frustum but \
                 faced away from the eye; `dropped_*` exceeded the per-frame budgets. \
                 `uploaded_instances` were written to the GPU this frame (only changed ones), \
                 `scanned_instances` the instance entities the CPU looked at (only changed ones), \
                 `commands` is the frame's recorded command count. `bindless` tells whether \
                 passes read resources by slot from global binding arrays (Vulkan, native wgpu \
                 with binding arrays) or bind a group per pass. `error` is the last frame's \
                 error, if any.",
            )
        },
        {
            let h = handle.clone();
            move |_: &mut App, _| stats(&h)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "view": { "type": "string", "enum": views } },
                "required": ["view"],
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "view": "clusters" }), "Color pixels by cluster"),
                Example::new(json!({ "view": "lit" }), "Back to the shaded image"),
            ],
            ..desc(
                "render.debug_view.set",
                Effects::Mutating,
                "Set debug view",
                "Shows the lit image, albedo, normals, cluster ids or LOD level.",
                "`lod` colors pixels by the DAG depth of their cluster; together with \
                 `render.lod_threshold.set` it shows the cut changing.",
            )
        }
        .replaced_by_eval("luna.world.set(luna.world.singleton(\"luna.renderer\"), RenderSettings, { debug_view: 3 })"),
        set_debug_view,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "pixels": { "type": "number", "exclusiveMinimum": 0 } },
                "required": ["pixels"],
            }),
            idempotent: true,
            examples: vec![Example::new(json!({ "pixels": 4.0 }), "Coarser LODs")],
            ..desc(
                "render.lod_threshold.set",
                Effects::Mutating,
                "Set LOD threshold",
                "Sets the screen-space error, in pixels, below which a coarser cluster is drawn.",
                "Default 1. Larger values draw fewer triangles; watch `render.stats`.",
            )
        }
        .replaced_by_eval("luna.world.set(luna.world.singleton(\"luna.renderer\"), RenderSettings, { lod_threshold_px: 4 })"),
        set_lod_threshold,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "enabled": { "type": "boolean" } },
                "required": ["enabled"],
            }),
            idempotent: true,
            examples: vec![
                Example::new(
                    json!({ "enabled": false }),
                    "Draw every cluster in the LOD cut",
                ),
                Example::new(
                    json!({ "enabled": true }),
                    "Skip clusters hidden behind others",
                ),
            ],
            ..desc(
                "render.occlusion.set",
                Effects::Mutating,
                "Set occlusion culling",
                "Turns two-pass HZB occlusion culling on or off (default on).",
                "Occlusion culling never changes the image, only how many clusters are drawn; \
                 compare `visible_clusters` and `occluded_clusters` in `render.stats`.",
            )
        }
        .replaced_by_eval("luna.world.set(luna.world.singleton(\"luna.renderer\"), RenderSettings, { occlusion: false })"),
        set_occlusion,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "enabled": { "type": "boolean" } },
                "required": ["enabled"],
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "enabled": false }),
                "Draw back faces too, e.g. to compare cluster counts",
            )],
            ..desc(
                "render.backface_culling.set",
                Effects::Mutating,
                "Set back-face culling",
                "Turns culling of back-facing clusters and triangles on or off (default on).",
                "Clusters whose normal cone faces away from the eye are skipped on the GPU and \
                 back-facing triangles are not rasterized. Closed meshes look the same either \
                 way; compare `visible_clusters` and `backfacing_clusters` in `render.stats`.",
            )
        }
        .replaced_by_eval("luna.world.set(luna.world.singleton(\"luna.renderer\"), RenderSettings, { backface_culling: false })"),
        set_backface_culling,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "Passes of the last frame")],
            ..desc(
                "render.frame.describe",
                Effects::ReadOnly,
                "Describe frame",
                "The last frame's render graph: passes, resource uses, barriers and lifetimes.",
                "Culled passes are listed with `culled: true`.",
            )
        },
        {
            let h = handle.clone();
            move |_: &mut App, _| describe_frame(&h)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string", "description": "PNG file to write; default: luna-screenshot.png in the temp directory" } },
            }),
            examples: vec![Example::new(json!({}), "Write to the temp directory")],
            ..desc(
                "render.screenshot",
                Effects::ReadOnly,
                "Screenshot",
                "Writes the last frame as a PNG file and returns its path (native only).",
                "Captures what the final pass produced, including debug views.",
            )
        },
        {
            let h = handle.clone();
            move |_: &mut App, args| screenshot(&h, args)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "subdivisions": { "type": "integer", "minimum": 1, "maximum": 128, "description": "Grid cells per cube face edge; 12 * n^2 triangles. Default 16" } },
            }),
            examples: vec![Example::new(json!({ "subdivisions": 8 }), "A 768-triangle sphere")],
            ..desc(
                "render.mesh_sphere.create",
                Effects::Mutating,
                "Add sphere mesh",
                "Spawns a mesh entity holding a unit sphere with cluster LODs; returns the entity.",
                "Use the entity as `MeshInstance.mesh` (component `luna-renderer::MeshInstance`) \
                 with `ecs.spawn`; despawning it frees the mesh. Native only (needs the mesh \
                 builder).",
            )
        }
        .replaced_by_eval("luna.api(procedural).sphere({ subdivisions: 8 })"),
        add_mesh_sphere,
    )?;
    let color = |n: usize| json!({ "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 }, "minItems": n, "maxItems": 4 });
    let texture = json!({ "type": ["integer", "null"], "minimum": 0, "description": "Texture entity, e.g. from `render.checker_texture.create`; null for none" });
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "size": { "type": "integer", "minimum": 1, "maximum": 4096, "description": "Edge in texels; default 256" },
                    "cells": { "type": "integer", "minimum": 1, "description": "Squares per edge; default 8" },
                    "colors": { "type": "array", "items": color(3), "minItems": 2, "maxItems": 2, "description": "Two sRGB colors, [r, g, b] or [r, g, b, a] in 0..1; the first is at the top-left" },
                },
            }),
            examples: vec![Example::new(
                json!({ "size": 256, "cells": 8, "colors": [[0.9, 0.1, 0.1], [0.95, 0.95, 0.95]] }),
                "A red and white checkerboard",
            )],
            ..desc(
                "render.checker_texture.create",
                Effects::Mutating,
                "Add checker texture",
                "Spawns a texture entity holding a procedural checkerboard; returns the entity.",
                "Put the entity on a material with `render.material.set` (`base_color_tex`). \
                 Textures are mipmapped on upload. On a mesh from `render.mesh_sphere.create` each \
                 cube face spans the texture once.",
            )
        }
        .replaced_by_eval("luna.api(procedural).checker({ size: 256, cells: 8, color_a: [0.9, 0.1, 0.1, 1], color_b: [1, 1, 1, 1] })"),
        add_checker_texture,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "material": { "type": "integer", "minimum": 1, "description": "Entity to give the material; left out, a new material entity is spawned" },
                    "base_color": color(3),
                    "metallic": { "type": "number", "minimum": 0, "maximum": 1 },
                    "roughness": { "type": "number", "minimum": 0, "maximum": 1 },
                    "emissive": color(3),
                    "base_color_tex": texture,
                    "normal_tex": texture,
                    "metal_rough_tex": texture,
                },
            }),
            examples: vec![Example::new(
                json!({ "base_color": [0.9, 0.9, 0.9], "roughness": 0.4 }),
                "Add a light grey material",
            )],
            ..desc(
                "render.material.set",
                Effects::Mutating,
                "Set material",
                "Changes fields of a material entity, or spawns one; returns the entity.",
                "Fields left out keep their value (a new material starts from the default). \
                 `base_color_tex` is multiplied into `base_color`; `metal_rough_tex` holds \
                 roughness in green and metalness in blue; `normal_tex` is a tangent-space \
                 normal map. Use the entity as `MeshInstance.material`; it is the component \
                 `luna-renderer::Material`, which `ecs.set` edits too.",
            )
        }
        .replaced_by_eval("luna.world.spawn([[Material, { base_color: [0.9, 0.9, 0.9, 1], roughness: 0.4 }]])"),
        set_material,
    )
}
