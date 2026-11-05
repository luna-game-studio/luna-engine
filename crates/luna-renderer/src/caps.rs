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
                "Backend, frame time and the last frame's visible instances, clusters and triangles.",
                "`visible_*`, `tested_clusters`, `occluded_*` and `dropped_*` come from the GPU \
                 cull passes (null where readback is unavailable, e.g. in the browser). \
                 `visible_instances` passed the GPU instance cull; `tested_clusters` reached the \
                 cluster test through the BVH traversal; `occluded_instances` / `_nodes` / \
                 `_clusters` were in the frustum (clusters: and the LOD cut) but hidden behind \
                 closer geometry; `dropped_*` exceeded the per-frame budgets. \
                 `uploaded_instances` were written to the GPU this frame (only changed ones), \
                 `commands` is the frame's recorded command count. `error` is the last frame's \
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
    )
}
