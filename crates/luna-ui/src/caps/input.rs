//! `ui.input.click`.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use serde_json::{Value, json};

use super::{ROOT, desc, entity_schema, invalid, node_at};
use crate::*;

/// The pointer at `e`'s centre, in physical pixels.
fn centre(app: &mut App, e: Entity) -> [f32; 2] {
    let w = &app.registry;
    let [sx, sy] = w.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let x = w.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let (u, v) = (sx / 2.0, sy / 2.0);
    let at = [x[0] * u + x[2] * v + x[4], x[1] * u + x[3] * v + x[5]];
    let s = root_scale(app, Some(e));
    [at[0] * s, at[1] * s]
}

/// The scale of `e`'s root, or of the screen root.
fn root_scale(app: &mut App, e: Option<Entity>) -> f32 {
    let w = &mut app.registry;
    let mut top = e.or_else(|| screen_root(w));
    while let Some(p) = top.and_then(|t| tree::parent(w, t)) {
        top = Some(p);
    }
    let scale = top
        .and_then(|t| w.get::<UiRoot>(t))
        .map_or(1.0, |r| r.scale);
    if scale > 0.0 { scale } else { 1.0 }
}

fn click(app: &mut App, args: Value) -> Result<Value, CapError> {
    let at = match args.get("at") {
        Some(Value::Array(p)) if p.len() == 2 => {
            let c = |i: usize| p[i].as_f64().map(|v| v as f32);
            let (Some(x), Some(y)) = (c(0), c(1)) else {
                return Err(invalid("`at` must be two numbers"));
            };
            let s = root_scale(app, None);
            [x * s, y * s]
        }
        Some(_) => return Err(invalid("`at` must be [x, y]")),
        None => {
            let e = node_at(app, &args, "entity")?;
            centre(app, e)
        }
    };
    let button = args.get("button").and_then(Value::as_str).unwrap_or("Left");
    let events = json!({ "events": [
        { "type": "pointer_moved", "x": at[0], "y": at[1] },
        { "type": "mouse_button", "button": button, "pressed": true },
        { "type": "mouse_button", "button": button, "pressed": false },
    ] });
    let queued = app.invoke("platform.input.simulate", events)?;
    Ok(json!({ "queued": queued["queued"], "at": at }))
}

pub(super) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "properties": {
                "entity": entity_schema("Node to click at the centre of its rect."),
                "at": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                    "description": "Or a point in the screen's logical units."},
                "button": {"type": "string", "enum": ["Left", "Right", "Middle"], "default": "Left"},
            }}),
            examples: vec![
                Example::new(json!({"entity": ROOT}), "click the middle of the screen"),
                Example::new(json!({"at": [100, 40], "button": "Right"}), "right-click a point"),
            ],
            ..desc(
                "ui.input.click",
                Effects::Mutating,
                "Click UI",
                "Queues a pointer move and a button press and release over a node or a point.",
                "The input is routed in the next frame like a user's (hover, focus, capture, \
                 bubbling) and tagged as the agent's; read the effects (`luna-ui::UiEvent` records) after a \
                 frame. `at` returns the physical pixel clicked. Other pointer input (drags, \
                 wheel, touch) goes through platform.input.simulate in physical pixels (Godot: \
                 a mouse click through `Viewport::push_input`).",
            )
        },
        click,
    )
}
