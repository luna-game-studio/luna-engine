//! The `ui.*` capabilities.

mod draw;
mod input;
mod layout;

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::Entity;
use serde_json::{Value, json};

use crate::*;

fn invalid(msg: impl Into<String>) -> CapError {
    CapError::InvalidArgs(msg.into())
}

fn entity_at(args: &Value, key: &str) -> Result<Option<Entity>, CapError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(Entity::from_bits)
            .map(Some)
            .ok_or_else(|| invalid(format!("`{key}` must be an entity id"))),
    }
}

fn node_at(app: &App, args: &Value, key: &str) -> Result<Entity, CapError> {
    let e = entity_at(args, key)?.ok_or_else(|| invalid(format!("`{key}` is required")))?;
    tree::node(&app.registry, e).map_err(CapError::Failed)?;
    Ok(e)
}

fn desc(
    id: &str,
    effects: Effects,
    title: &str,
    summary: &str,
    description: &str,
) -> CapabilityDesc {
    let mut keywords = vec!["ui".into(), "gui".into(), "widget".into(), "control".into()];
    keywords.extend(id.split('.').skip(1).map(String::from));
    CapabilityDesc {
        title: title.into(),
        summary: summary.into(),
        description: description.into(),
        keywords,
        ..CapabilityDesc::new(id, effects)
    }
}

fn entity_schema(what: &str) -> Value {
    json!({"type": "integer", "description": what})
}

/// The screen root of a fresh App.
const ROOT: u64 = 1 << 32;

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            output_schema: Some(json!({
                "type": "object",
                "properties": {
                    "kinds": { "type": "array", "items": { "type": "string" } },
                    "events": { "type": "array", "items": { "type": "string" } },
                },
                "required": ["kinds", "events"],
            })),
            idempotent: true,
            examples: vec![Example::new(json!({}), "List the widget and event kinds")],
            ..desc(
                "ui.kinds.list",
                Effects::ReadOnly,
                "List UI kinds",
                "Lists registered widget kinds and UI event kinds.",
                "Returns widget kind names in `kinds` and UI event names in `events`.",
            )
        },
        |app, _| {
            let mut kinds = kinds::names(&mut app.registry);
            kinds.sort_unstable();
            kinds.dedup();
            let events = events::KINDS.read(&app.registry);
            let events: Vec<_> = events.iter().flat_map(|names| names.iter()).collect();
            Ok(json!({ "kinds": kinds, "events": events }))
        },
    )?;
    input::register(ctx)?;
    layout::register(ctx)?;
    draw::register(ctx)
}
