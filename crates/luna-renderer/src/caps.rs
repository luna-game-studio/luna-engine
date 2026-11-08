//! The `render.*` capabilities.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use crate::{DebugView, RenderAssets, RenderSettings, Renderer};

fn renderer(app: &mut App) -> Result<&mut Renderer, CapError> {
    app.world
        .resource_mut::<Renderer>()
        .ok_or_else(|| CapError::Failed("the renderer is not running".into()))
}

fn settings(app: &mut App) -> &mut RenderSettings {
    if app.world.resource::<RenderSettings>().is_none() {
        app.world.insert_resource(RenderSettings::default());
    }
    app.world.resource_mut::<RenderSettings>().unwrap()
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

fn stats(app: &mut App, _: Value) -> Result<Value, CapError> {
    Ok(renderer(app)?.stats())
}

fn set_debug_view(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = args.get("view").and_then(Value::as_str).unwrap_or("");
    let view = DebugView::from_name(name).ok_or_else(|| {
        CapError::InvalidArgs(format!(
            "`view` must be one of lit, albedo, normal, clusters, lod; got `{name}`"
        ))
    })?;
    settings(app).debug_view = view;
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

fn describe_frame(app: &mut App, _: Value) -> Result<Value, CapError> {
    renderer(app)?.describe_frame().map_err(CapError::Failed)
}

fn screenshot(app: &mut App, args: Value) -> Result<Value, CapError> {
    let path = match args.get("path") {
        None => std::env::temp_dir().join("luna-screenshot.png"),
        Some(Value::String(p)) if !p.is_empty() => p.into(),
        Some(_) => return Err(CapError::InvalidArgs("`path` must be a file path".into())),
    };
    let image = renderer(app)?.read_frame().map_err(CapError::Failed)?;
    write_png(&path, &image).map_err(CapError::Failed)?;
    Ok(json!({ "path": path.display().to_string(), "width": image.width, "height": image.height }))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_png(path: &std::path::Path, image: &crate::Image) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&image.rgba)
        .map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn write_png(_: &std::path::Path, _: &crate::Image) -> Result<(), String> {
    Err("screenshots are native only".into())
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
    let mesh = sphere(n)?;
    let (clusters, levels) = (mesh.clusters.len(), mesh.level_count);
    let triangles = 2 * 6 * n * n;
    if app.world.resource::<RenderAssets>().is_none() {
        app.world.insert_resource(RenderAssets::default());
    }
    let index = app
        .world
        .resource_mut::<RenderAssets>()
        .unwrap()
        .add_mesh(mesh);
    Ok(json!({ "mesh": index, "triangles": triangles, "clusters": clusters, "levels": levels }))
}

#[cfg(not(target_arch = "wasm32"))]
fn sphere(n: u32) -> Result<luna_vgeo::VgMesh, CapError> {
    use luna_vgeo::builder;
    Ok(builder::build(&builder::cube_sphere(n)))
}

#[cfg(target_arch = "wasm32")]
fn sphere(_: u32) -> Result<luna_vgeo::VgMesh, CapError> {
    Err(CapError::Failed(
        "building meshes needs the native mesh builder".into(),
    ))
}

fn assets(app: &mut App) -> &mut RenderAssets {
    if app.world.resource::<RenderAssets>().is_none() {
        app.world.insert_resource(RenderAssets::default());
    }
    app.world.resource_mut::<RenderAssets>().unwrap()
}

/// `args[key]` as `N` numbers in 0..=1 (`N - 1` allowed when `alpha` fills the last), if present.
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
        None => [[0.9, 0.9, 0.9, 1.0], [0.2, 0.2, 0.2, 1.0]],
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
    let to_u8 = |c: [f32; 4]| c.map(|x| (x * 255.0).round() as u8);
    let rgba = crate::checker(size, cells, colors.map(to_u8));
    let texture = assets(app).add_texture(size, size, rgba);
    Ok(json!({ "texture": texture, "size": size, "cells": cells }))
}

fn set_material(app: &mut App, args: Value) -> Result<Value, CapError> {
    let assets = assets(app);
    let (count, textures) = (assets.materials().len(), assets.textures().len());
    let index = args
        .get("material")
        .and_then(Value::as_u64)
        .filter(|&i| i <= count as u64)
        .ok_or_else(|| {
            CapError::InvalidArgs(format!(
                "`material` must be an existing material index or {count} to add one"
            ))
        })? as u32;
    let mut m = assets
        .materials()
        .get(index as usize)
        .copied()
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
        match args.get(key) {
            None => {}
            Some(Value::Null) => *field = crate::NO_TEXTURE,
            Some(v) => {
                *field = v.as_u64().filter(|&t| t < textures as u64).ok_or_else(|| {
                    CapError::InvalidArgs(format!(
                        "`{key}` must be a texture index below {textures}, or null for none"
                    ))
                })? as u32;
            }
        }
    }
    match assets.material_mut(index) {
        Some(existing) => *existing = m,
        None => {
            assets.add_material(m);
        }
    }
    Ok(json!({ "material": index }))
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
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
        stats,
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
                "render.set_debug_view",
                Effects::Mutating,
                "Set debug view",
                "Shows the lit image, albedo, normals, cluster ids or LOD level.",
                "`lod` colors pixels by the DAG depth of their cluster; together with \
                 `render.set_lod_threshold` it shows the cut changing.",
            )
        },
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
                "render.set_lod_threshold",
                Effects::Mutating,
                "Set LOD threshold",
                "Sets the screen-space error, in pixels, below which a coarser cluster is drawn.",
                "Default 1. Larger values draw fewer triangles; watch `render.stats`.",
            )
        },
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
                "render.set_occlusion",
                Effects::Mutating,
                "Set occlusion culling",
                "Turns two-pass HZB occlusion culling on or off (default on).",
                "Occlusion culling never changes the image, only how many clusters are drawn; \
                 compare `visible_clusters` and `occluded_clusters` in `render.stats`.",
            )
        },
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
                "render.set_backface_culling",
                Effects::Mutating,
                "Set back-face culling",
                "Turns culling of back-facing clusters and triangles on or off (default on).",
                "Clusters whose normal cone faces away from the eye are skipped on the GPU and \
                 back-facing triangles are not rasterized. Closed meshes look the same either \
                 way; compare `visible_clusters` and `backfacing_clusters` in `render.stats`.",
            )
        },
        set_backface_culling,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "Passes of the last frame")],
            ..desc(
                "render.describe_frame",
                Effects::ReadOnly,
                "Describe frame",
                "The last frame's render graph: passes, resource uses, barriers and lifetimes.",
                "Culled passes are listed with `culled: true`.",
            )
        },
        describe_frame,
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
        screenshot,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": { "subdivisions": { "type": "integer", "minimum": 1, "maximum": 128, "description": "Grid cells per cube face edge; 12 * n^2 triangles. Default 16" } },
            }),
            examples: vec![Example::new(json!({ "subdivisions": 8 }), "A 768-triangle sphere")],
            ..desc(
                "render.add_mesh_sphere",
                Effects::Mutating,
                "Add sphere mesh",
                "Adds a unit sphere mesh with cluster LODs to the render assets; returns its index.",
                "Use the index as `MeshInstance.mesh` (component `luna-renderer::MeshInstance`) \
                 with `ecs.spawn`. Native only (needs the mesh builder).",
            )
        },
        add_mesh_sphere,
    )?;
    let color = |n: usize| json!({ "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 }, "minItems": n, "maxItems": 4 });
    let texture = json!({ "type": ["integer", "null"], "minimum": 0, "description": "Texture index from `render.add_checker_texture`; null for none" });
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
                "render.add_checker_texture",
                Effects::Mutating,
                "Add checker texture",
                "Adds a procedural checkerboard texture to the render assets; returns its index.",
                "Put the index on a material with `render.set_material` (`base_color_tex`). \
                 Textures are mipmapped on upload. On a mesh from `render.add_mesh_sphere` each \
                 cube face spans the texture once.",
            )
        },
        add_checker_texture,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({
                "type": "object",
                "properties": {
                    "material": { "type": "integer", "minimum": 0, "description": "Material index; the current material count adds a new material" },
                    "base_color": color(3),
                    "metallic": { "type": "number", "minimum": 0, "maximum": 1 },
                    "roughness": { "type": "number", "minimum": 0, "maximum": 1 },
                    "emissive": color(3),
                    "base_color_tex": texture,
                    "normal_tex": texture,
                    "metal_rough_tex": texture,
                },
                "required": ["material"],
            }),
            examples: vec![Example::new(
                json!({ "material": 0, "base_color": [0.9, 0.9, 0.9], "roughness": 0.4 }),
                "Set (or add) material 0",
            )],
            ..desc(
                "render.set_material",
                Effects::Mutating,
                "Set material",
                "Changes fields of a material, or adds one; returns its index.",
                "Fields left out keep their value (a new material starts from the default). \
                 `base_color_tex` is multiplied into `base_color`; `metal_rough_tex` holds \
                 roughness in green and metalness in blue; `normal_tex` is a tangent-space \
                 normal map. Use the index as `MeshInstance.material`.",
            )
        },
        set_material,
    )
}
