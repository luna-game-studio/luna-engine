//! `ui.event.read`.

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::{Entity, EventCursor};
use serde_json::{Value, json};

use super::{desc, entity_at, entity_schema, invalid};
use crate::*;

fn ui_events(app: &mut App, args: Value) -> Result<Value, CapError> {
    let since = args.get("since").and_then(Value::as_u64).unwrap_or(0);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let source = entity_at(&args, "source")?;
    let kinds: Option<Vec<String>> = match args.get("kinds") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|k| k.as_str().map(String::from))
                .collect::<Option<_>>()
                .ok_or_else(|| invalid("`kinds` must be an array of event names"))?,
        ),
        Some(_) => return Err(invalid("`kinds` must be an array of event names")),
    };
    let channel = events::channel(&mut app.world);
    let mut cursor = EventCursor {
        channel,
        next: since,
    };
    let (read, missed) = match events::read(&app.world, &mut cursor) {
        Ok(evs) => (evs, 0),
        Err(m) => (events::read(&app.world, &mut cursor).unwrap(), m.lost),
    };
    let name = |id: u32| app.world.symbol_name(Symbol(id)).unwrap_or("").to_string();
    let mut out = Vec::new();
    let mut next = cursor.next;
    for (ev, payload) in read {
        let kind = name(ev.kind);
        let wanted = kinds.as_ref().is_none_or(|k| k.contains(&kind))
            && source.is_none_or(|s| ev.source == Some(s));
        if !wanted {
            continue;
        }
        if out.len() == limit {
            next = ev.seq;
            break;
        }
        let ent = |e: Option<Entity>| e.map_or(0, Entity::to_bits);
        out.push(json!({
            "seq": ev.seq,
            "frame": ev.frame,
            "kind": kind,
            "cause": events::CAUSES.get(ev.cause as usize).copied().unwrap_or("unknown"),
            "source": ent(ev.source),
            "item": ent(ev.item),
            "other": ent(ev.other),
            "i": ev.i,
            "f": ev.f,
            "text": String::from_utf8_lossy(&payload),
        }));
    }
    Ok(json!({"events": out, "next": next, "missed": missed}))
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "properties": {
                "since": {"type": "integer", "minimum": 0, "default": 0,
                    "description": "`next` of the previous call; 0 reads every event still kept."},
                "kinds": {"type": "array", "items": {"type": "string"},
                    "description": "Only these event kinds (`pressed`, `resized`, ...)."},
                "source": entity_schema("Only events this node emitted."),
                "limit": {"type": "integer", "minimum": 0, "default": 100},
            }}),
            examples: vec![
                Example::new(json!({}), "every UI event still kept"),
                Example::new(
                    json!({"kinds": ["resized", "minimum_size_changed"], "limit": 20}),
                    "recent size changes",
                ),
            ],
            ..desc(
                "ui.event.read",
                Effects::ReadOnly,
                "UI event log",
                "Reads the UI event log (pressed, toggled, resized, ...) after a cursor.",
                "Events come in the order they happened, each with `seq`, `frame`, `kind`, \
                 `cause` (pointer, key, text, api, accessibility, agent), the emitting `source` \
                 node, `item` / `other` entities, integer `i` and float `f` arguments and `text`. \
                 Pass `next` as `since` to continue; `missed` counts events dropped before they \
                 were read. Effects of input show after a frame (Godot: signals).",
            )
        }
        .replaced_by_eval("luna.world.events(UiEvent, since)"),
        ui_events,
    )
}
