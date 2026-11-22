//! The `render.*` capabilities.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use crate::{Renderer, RendererHandle};

fn renderer<R>(handle: &RendererHandle, f: impl FnOnce(&mut Renderer) -> R) -> Result<R, CapError> {
    handle
        .with(f)
        .ok_or_else(|| CapError::Failed("the renderer is not running".into()))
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

fn describe_frame(handle: &RendererHandle) -> Result<Value, CapError> {
    renderer(handle, |r| r.describe_frame())?.map_err(CapError::Failed)
}

fn screenshot(handle: &RendererHandle, app: &mut App, args: Value) -> Result<Value, CapError> {
    let file_path = |key| {
        args.get(key)
            .map(|path| {
                path.as_str()
                    .filter(|p| !p.is_empty())
                    .ok_or_else(|| CapError::InvalidArgs(format!("`{key}` must be a file path")))
            })
            .transpose()
    };
    let path = file_path("path")?;
    let project_path = file_path("project_path")?;
    let no_replace = match &args["no_replace"] {
        Value::Null => false,
        Value::Bool(value) => *value,
        _ => {
            return Err(CapError::InvalidArgs(
                "`no_replace` must be a boolean".into(),
            ));
        }
    };
    if path.is_some() && project_path.is_some() {
        return Err(CapError::InvalidArgs(
            "pass only one of `path` and `project_path`".into(),
        ));
    }
    if no_replace && project_path.is_none() {
        return Err(CapError::InvalidArgs(
            "`no_replace` needs `project_path`".into(),
        ));
    }
    let region = args
        .get("region")
        .map(|rect| -> Result<_, CapError> {
            let pixels = |key| {
                rect.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| {
                        CapError::InvalidArgs(format!("`region.{key}` must be an unsigned integer"))
                    })
            };
            Ok((
                pixels("x")?,
                pixels("y")?,
                pixels("width")?,
                pixels("height")?,
            ))
        })
        .transpose()?;
    let (mut image, camera) =
        renderer(handle, Renderer::read_frame_with_camera)?.map_err(CapError::Failed)?;
    let size = [image.width, image.height];
    if let Some((x, y, width, height)) = region {
        if width == 0 || height == 0 || x >= image.width || y >= image.height {
            return Err(CapError::InvalidArgs(
                "`region` must cover at least one pixel in the frame".into(),
            ));
        }
        image = image.crop(x, y, width, height);
    }
    let path = if let Some(project_path) = project_path {
        let mut png = Vec::new();
        image.encode_png(&mut png).map_err(CapError::Failed)?;
        luna_scene::write_project_file(&app.registry, project_path, &png, no_replace)?;
        app.report_file_save(project_path);
        project_path.to_owned()
    } else {
        let path = path
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("luna-screenshot.png"));
        image.write_png(&path).map_err(CapError::Failed)?;
        path.display().to_string()
    };
    let camera = camera.map(|camera| {
        let pose = camera.pose;
        let settings = camera.settings;
        json!({
            "entity": camera.entity.to_bits(),
            "pose": {
                "x_axis": pose.x_axis,
                "y_axis": pose.y_axis,
                "z_axis": pose.z_axis,
                "translation": pose.translation,
            },
            "settings": {
                "fov_y": settings.fov_y,
                "near": settings.near,
                "active": settings.active,
                "target": settings.target.map_or(0, |target| target.to_bits()),
            },
            "clip_from_world": camera.clip_from_world.to_cols_array(),
            "size": size,
        })
    });
    Ok(json!({ "path": path, "width": image.width, "height": image.height, "camera": camera }))
}

pub(crate) fn register(
    ctx: &mut ModuleContext,
    handle: &RendererHandle,
) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(json!({}), "Counts of the last frame")],
            ..desc(
                "render.stats",
                Effects::ReadOnly,
                "Renderer statistics",
                "Backend, frame time, the last frame's counts and a recent frame's visible clusters and triangles.",
                "Never waits for the GPU. Besides the instance, mesh, material, debug, strand, \
                 dynamic mesh, slot and UI counts it reports `uploaded_bytes` (bytes the last frame \
                 wrote to GPU buffers and textures: 0 for a frame where nothing changed), \
                 `bind_groups` (bind groups the last frame created: on the bindless path 0 for a \
                 frame whose passes bind what the frame before bound; the portable path makes each \
                 pass's group anew every frame), `graph_build_us` (microseconds spent building and \
                 compiling the frame's render graph) and `views` (the main view, one per camera with \
                 a target texture, and a probe's capture view in a frame that draws a face). \
                 `textures` counts the texture indices in use: the material textures resident in the \
                 VRAM cache and the render targets a material samples. `texture_bytes` is what the \
                 resident material textures hold on the GPU (each one's mip chain on the bindless \
                 path, its 1024 x 1024 layer of the material array on the portable one) and the \
                 resident grading tables (4 bytes a texel, a texture of its own on both paths), \
                 `texture_budget_bytes` the `luna-resource::ResourceSettings.vram_budget_mb` in \
                 bytes, which bounds the entries of every consumer of the VRAM cache together \
                 (material textures, grading tables, UI textures; `resource.stats` gives each one's \
                 bytes), `texture_pinned` how many of them the frame drew or applied (those are never \
                 evicted; a texture is drawn when a material of an instance inside the frustum of the \
                 main camera or of a camera with a target names it, hidden behind something or not), \
                 `texture_uploads` and `texture_evicted` the uploads and evictions since the renderer \
                 started, `texture_reloads` the uploads of a texture that had been evicted and was \
                 drawn again, `texture_uploads_deferred` the evicted textures the frame drew whose \
                 upload waits for a later frame (a frame uploads 16 MiB of returning textures, and \
                 always the first; a surface whose texture is away shows its material's own factors), \
                 `texture_evicted_idle` and `texture_evicted_budget` the evictions of a texture no \
                 frame drew for the idle time and of one that had to go for the budget, the one drawn \
                 longest ago first, and `texture_over_budget` whether the VRAM cache's entries of \
                 every consumer weigh more than that budget, which after a sweep means the ones the \
                 frame uses alone do. On the portable path the material textures are the layers of \
                 one array texture: `texture_array_layers` is how many layers it is allocated with \
                 (`textures` of them are in use; a free one is taken by the next upload, which writes \
                 that layer alone) and `texture_array_bytes` what the array holds on the GPU \
                 (5,592,404 bytes a layer; 4 bytes, one white texel, without textures). Once at most \
                 half its layers have been in use for `luna-resource::ResourceSettings.idle_ms` (10 s \
                 where that is 0), the array is built again with the layers in use only, which \
                 uploads each of them again; so after that time fewer than half its layers are free. \
                 Both fields are 0 on the bindless path, where each texture is a GPU texture of its \
                 own. `visible_*` and the other cull counts are the main view's, from a recent frame; \
                 `blended_clusters` of the `visible_clusters` are drawn with a blended material, by \
                 the forward pass alone, and `visible_triangles` counts the triangles of the others, \
                 which the visibility pass draws. `shadow_visible_clusters`, \
                 `shadow_visible_triangles`, `shadow_dropped_clusters` and `shadow_dropped_triangles` \
                 count the main view's list of what casts the sun's shadow, from the last frame that \
                 redrew its cascades: that list is culled from the sun's own view, holds a quarter of \
                 the camera's budgets, and drops and counts what is past them. `shadow_tiles` is how \
                 many tiles of the shadow atlas lights hold, `shadow_tile_passes` how many the last \
                 frame drew (none in a frame where no holder, level of detail or geometry changed) \
                 and `shadow_casters_left_out` how many spot and point lights that cast and that a \
                 view sees hold none, the atlas having eight and a point light taking six. \
                 `dropped_transparent_triangles` were not blended: they were past the 262 144 \
                 see-through triangles a view blends, or past the 2^28 comparisons a frame spends \
                 putting those of one depth in order (16 384 triangles at one depth). \
                 `light_overflow` counts the main view's light clusters (16 x 16 tiles by 8 depth \
                 slices) that its light list, 65 536 light indices long, had no room for: their \
                 pixels walk every light, where every other cluster walks only the lights that reach \
                 it. `probes` counts the frame's probes, `probes_captured` those whose capture has \
                 landed, `probes_left_out` those without one of the eight capture slots (they show \
                 their `color`), `probe_overflow` those a pixel may leave out because four probes \
                 before them in the list, which puts small volumes first, reach into theirs (counted \
                 by the spheres around the volumes, so it errs high), and `probe_faces_drawn` the \
                 probe faces the frame drew, 0 or 1; a frame that draws one counts its capture view \
                 in `views`. `post_fx` is the post-process settings the main view rendered with, \
                 every setting of every group by its name, without the overrides (see \
                 `luna-renderer::BloomSettings`), `post_fx_volumes` how many volumes blended into it, \
                 `bloom_passes` how many bloom passes the frame recorded (0 when no view collects \
                 bloom) and `motion_vector_passes` how many motion-vector passes it recorded. Eye \
                 adaptation's exposure is kept on the GPU and is not reported.\n\n\
                 `visible_*`, `tested_clusters`, `occluded_*` and `dropped_*` come from the GPU cull \
                 passes of a recent frame, read back without waiting for the GPU (null until the \
                 first read arrives, and on the null backend). `visible_instances` passed the GPU \
                 instance cull; `tested_clusters` reached the cluster test through the BVH traversal; \
                 `occluded_instances` / `_nodes` / `_clusters` were in the frustum (clusters: and the \
                 LOD cut) but hidden behind closer geometry; `backfacing_clusters` were in the LOD \
                 cut and the frustum but faced away from the eye; `dropped_*` exceeded the per-frame \
                 budgets. `uploaded_instances` were written to the GPU this frame (only changed \
                 ones), `scanned_instances` the instance entities the CPU looked at (only changed \
                 ones), `commands` is the frame's recorded command count. `bindless` tells whether \
                 passes read resources by slot from global binding arrays (Vulkan, native wgpu with \
                 binding arrays) or bind a group per pass. `error` is the last frame's error, if any.",

            )
        },
        {
            let h = handle.clone();
            move |_: &mut App, _| stats(&h)
        },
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
                "properties": {
                    "path": { "type": "string", "description": "PNG file to write; default: luna-screenshot.png in the temp directory" },
                    "project_path": { "type": "string", "description": "PNG path relative to the project root, in place of path" },
                    "no_replace": { "type": "boolean", "description": "Require a new file for project_path" },
                    "region": {
                        "type": "object",
                        "description": "Capture rectangle in frame pixels from its top left",
                        "properties": {
                            "x": { "type": "integer", "minimum": 0 },
                            "y": { "type": "integer", "minimum": 0 },
                            "width": { "type": "integer", "minimum": 1 },
                            "height": { "type": "integer", "minimum": 1 },
                        },
                        "required": ["x", "y", "width", "height"],
                    },
                },
            }),
            examples: vec![Example::new(json!({}), "Write to the temp directory")],
            ..desc(
                "render.screenshot",
                Effects::ReadOnly,
                "Screenshot",
                "Writes the last frame as a PNG file and returns its path, dimensions and camera (native only).",
                "Captures what the final pass produced, including debug views. Pass `region` to \
                 crop to part of the frame, clipped to the right and bottom edges. \
                 `camera` is null when the frame has no camera entity. Otherwise it gives the \
                 camera's `entity`, its `Camera` component values in `settings` and its world-space \
                 `pose` as `x_axis`, `y_axis`, `z_axis` and `translation`, with scale ignored as in \
                 rendering. `clip_from_world` is the column-major 4 x 4 world-to-clip matrix for \
                 the frame. `size` gives the full output `[width, height]` in pixels, even \
                 when the PNG is cropped. \
                 `project_path` is relative to the asset root and creates missing directories. \
                 A successful project write reports a file change. \
                 Set `no_replace` with `project_path` to return CONFLICT if that file already exists.",
            )
        },
        {
            let h = handle.clone();
            move |app: &mut App, args| screenshot(&h, app, args)
        },
    )
}
