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
                "`visible_*`, `tested_clusters`, `occluded_*` and `dropped_*` come from the GPU \
                 cull passes of a recent frame, read back without waiting for the GPU (null \
                 until the first read arrives, and on the null backend). \
                 `visible_instances` passed the GPU instance cull; `tested_clusters` reached the \
                 cluster test through the BVH traversal; `occluded_instances` / `_nodes` / \
                 `_clusters` were in the frustum (clusters: and the LOD cut) but hidden behind \
                 closer geometry; `backfacing_clusters` were in the LOD cut and the frustum but \
                 faced away from the eye; `dropped_*` exceeded the per-frame budgets, and \
                 `dropped_transparent_triangles` were not blended: they were past the 262 144 \
                 see-through triangles a view blends, or past the 2^28 comparisons a frame \
                 spends putting those of one depth in order (16 384 triangles at one depth). \
                 `blended_clusters` of the `visible_clusters` are drawn with a blended \
                 material: the forward pass draws them, and `visible_triangles` counts only the \
                 triangles of the others, which the visibility and shadow passes draw. \
                 `uploaded_instances` were written to the GPU this frame (only changed ones), \
                 `scanned_instances` the instance entities the CPU looked at (only changed ones), \
                 `commands` is the frame's recorded command count. `bindless` tells whether \
                 passes read resources by slot from global binding arrays (Vulkan, native wgpu \
                 with binding arrays) or bind a group per pass. `textures` counts the texture \
                 indices in use: the material textures resident in the VRAM cache and the \
                 render targets a material samples. `texture_bytes` is what the resident \
                 material textures hold on the GPU (each one's mip chain, or its 1024 x 1024 \
                 layer where passes bind a group each), `texture_budget_bytes` the \
                 `luna-resource` VRAM budget in bytes, which every consumer of the VRAM cache \
                 shares (material textures, grading tables, UI textures; `resource.stats` \
                 gives each one's bytes), `texture_pinned` how many of them the frame drew (a material \
                 of an instance inside a view's frustum names them; those are never evicted), \
                 `texture_uploads` and `texture_evicted` the uploads and evictions since the \
                 renderer started, `texture_reloads` the uploads of a texture that had been \
                 evicted and was drawn again, `texture_uploads_deferred` the evicted textures \
                 the frame drew whose upload waits for a later frame (a frame uploads 16 MiB \
                 of them again, and their surfaces show the material's own factors until \
                 then), `texture_evicted_idle` and `texture_evicted_budget` the evictions of \
                 a texture no frame drew for the idle time and of one that had to go for the \
                 budget, and `texture_over_budget` whether the cache's entries of every consumer \
                 weigh more than that budget, which after a sweep means the ones the frame \
                 uses alone do. Where passes bind a group each, the material \
                 textures are the layers of one array texture: `texture_array_layers` is how \
                 many layers it is allocated with (`textures` of them are in use, the rest \
                 wait for the next upload) and `texture_array_bytes` what it holds; once at \
                 most half its layers have been in use for the `luna-resource` idle time it is \
                 built again with the layers in use only. Both are 0 on the bindless path. \
                 `error` is the last frame's error, if any.",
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
    )
}
