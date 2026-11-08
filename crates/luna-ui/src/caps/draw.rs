//! `ui.screenshot` and `ui.stats`.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_renderer::{RenderUi, Renderer};
use serde_json::{Value, json};

use super::{ROOT, desc, entity_at, entity_schema, invalid};
use crate::draw::UiDrawStats;
use crate::*;

/// The physical pixel bounds (x0, y0, x1, y1) of `e`'s rect on its root's target.
fn pixel_bounds(world: &mut World, e: Entity) -> [f32; 4] {
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let x = world.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let mut top = e;
    while let Some(p) = tree::parent(world, top) {
        top = p;
    }
    let scale = world
        .get::<UiRoot>(top)
        .map_or(1.0, |r| if r.scale > 0.0 { r.scale } else { 1.0 });
    let corners = [[0.0, 0.0], [size[0], 0.0], [0.0, size[1]], size].map(|[u, v]| {
        [
            (x[0] * u + x[2] * v + x[4]) * scale,
            (x[1] * u + x[3] * v + x[5]) * scale,
        ]
    });
    let (xs, ys) = (corners.map(|c| c[0]), corners.map(|c| c[1]));
    let min = |a: [f32; 4]| a.into_iter().fold(f32::INFINITY, f32::min);
    let max = |a: [f32; 4]| a.into_iter().fold(f32::NEG_INFINITY, f32::max);
    [min(xs), min(ys), max(xs), max(ys)]
}

fn screenshot(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = match entity_at(&args, "entity")? {
        Some(e) => e,
        None => screen_root(&mut app.world).ok_or_else(|| invalid("there is no screen root"))?,
    };
    tree::node(&app.world, e).map_err(CapError::Failed)?;
    if cfg!(target_arch = "wasm32") {
        return Err(CapError::Failed("UI screenshots are native only".into()));
    }
    let path = match args.get("path") {
        None => std::env::temp_dir().join("luna-ui-screenshot.png"),
        Some(Value::String(p)) if !p.is_empty() => p.into(),
        Some(_) => return Err(invalid("`path` must be a file path")),
    };
    let [x0, y0, x1, y1] = pixel_bounds(&mut app.world, e);
    let renderer = app
        .world
        .resource_mut::<Renderer>()
        .ok_or_else(|| CapError::Failed("the renderer is not running".into()))?;
    let frame = renderer.read_frame().map_err(CapError::Failed)?;
    let (x0, y0) = (x0.floor().max(0.0) as u32, y0.floor().max(0.0) as u32);
    let (x1, y1) = (x1.ceil().max(0.0) as u32, y1.ceil().max(0.0) as u32);
    let image = frame.crop(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
    if image.width == 0 || image.height == 0 {
        return Err(CapError::Failed(format!(
            "node {} covers no pixels of the frame",
            e.to_bits()
        )));
    }
    image.write_png(&path).map_err(CapError::Failed)?;
    Ok(json!({
        "path": path.display().to_string(),
        "x": x0,
        "y": y0,
        "width": image.width,
        "height": image.height,
    }))
}

fn stats(app: &mut App, _: Value) -> Result<Value, CapError> {
    let d = app
        .world
        .resource::<UiDrawStats>()
        .copied()
        .unwrap_or_default();
    let upload = app
        .world
        .resource::<RenderUi>()
        .map(|ui| ui.stats)
        .unwrap_or_default();
    Ok(json!({
        "draw": {
            "renderer": app.world.resource::<Renderer>().is_some(),
            "painted_nodes": d.painted_nodes,
            "drawn_nodes": d.drawn_nodes,
            "primitives": d.primitives,
            "batches": d.batches,
            "draws": upload.draws,
            "uploaded_bytes": upload.uploaded_bytes,
            "atlas_pages": d.atlas_pages,
            "loose_textures": d.loose_textures,
        }
    }))
}

pub(super) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "properties": {
                "entity": entity_schema("Node to capture (default: the screen root)."),
                "path": {"type": "string", "description": "PNG file to write; default: luna-ui-screenshot.png in the temp directory"},
            }}),
            examples: vec![Example::new(json!({"entity": ROOT}), "the whole screen")],
            ..desc(
                "ui.screenshot",
                Effects::ReadOnly,
                "UI screenshot",
                "Writes the last frame cropped to a node's rect as a PNG file (native only).",
                "The crop is the node's rect as laid out last frame, transformed to the screen \
                 and rounded out to whole pixels; `x`, `y`, `width`, `height` say where it is. \
                 It shows everything drawn there, not only the node (Godot: \
                 `Viewport.get_texture().get_image()` cut to `get_global_rect()`).",
            )
        },
        screenshot,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            examples: vec![Example::new(
                json!({}),
                "drawing counters of the last frame",
            )],
            ..desc(
                "ui.stats",
                Effects::ReadOnly,
                "UI stats",
                "Counters of the last frame's UI work: painted nodes, primitives, batches, \
                 draws, uploaded bytes, atlas pages.",
                "`draw.painted_nodes` counts nodes whose drawing was rebuilt; an unchanged \
                 frame paints and uploads nothing. `draw.draws` is one per batch whatever the \
                 node count. Everything is 0 while no renderer runs.",
            )
        },
        stats,
    )
}
