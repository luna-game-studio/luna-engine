//! The `ui.*` capabilities.

mod draw;
mod events;
mod input;
mod layout;

use luna_app::reflect;
use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::{Component, ComponentId, Entity, World};
use serde_json::{Map, Value, json};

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
            .ok_or_else(|| {
                invalid(format!(
                    "`{key}` must be an entity id (from ui.tree.get or ui.spawn)"
                ))
            }),
    }
}

fn node_at(app: &App, args: &Value, key: &str) -> Result<Entity, CapError> {
    let e = entity_at(args, key)?.ok_or_else(|| invalid(format!("`{key}` is required")))?;
    tree::node(&app.world, e).map_err(CapError::Failed)?;
    Ok(e)
}

/// Components agents read and write, by short name. Outputs are read-only.
fn component_ids(world: &mut World) -> Vec<(&'static str, ComponentId, bool)> {
    fn c<T: Component>(w: &mut World, writable: bool) -> (&'static str, ComponentId, bool) {
        (
            T::NAME.rsplit("::").next().unwrap(),
            w.register::<T>(),
            writable,
        )
    }
    vec![
        c::<UiNode>(world, true),
        c::<UiPart>(world, true),
        c::<UiRoot>(world, true),
        c::<UiPlace>(world, true),
        c::<UiTransform>(world, true),
        c::<UiOffsetTransform>(world, true),
        c::<UiCanvas>(world, true),
        c::<UiModulate>(world, true),
        c::<UiMouse>(world, true),
        c::<UiFocus>(world, true),
        c::<UiStyle>(world, true),
        c::<UiKind>(world, true),
        c::<UiA11y>(world, true),
        c::<UiMeasure>(world, false),
        c::<UiRect>(world, false),
        c::<UiGlobal>(world, false),
        c::<UiState>(world, false),
    ]
}

/// Inserts the defaults of an optional component the node lacks.
fn insert_default(world: &mut World, e: Entity, name: &str) {
    match name {
        "UiTransform" => world.insert(e, (UiTransform::default(),)),
        "UiOffsetTransform" => world.insert(e, (UiOffsetTransform::default(),)),
        "UiModulate" => world.insert(e, (UiModulate::default(),)),
        "UiA11y" => world.insert(e, (UiA11y::default(),)),
        _ => false,
    };
}

fn read_components(world: &mut World, e: Entity) -> Value {
    let mut out = Map::new();
    for (name, id, _) in component_ids(world) {
        let (Some(desc), Some(p)) = (world.component_desc(id), world.get_raw(e, id)) else {
            continue;
        };
        // SAFETY: the entity has the component, its column holds `size` bytes per row, and the
        // World is borrowed immutably until the bytes are read.
        let bytes = unsafe { std::slice::from_raw_parts(p, desc.size as usize) };
        out.insert(name.into(), reflect::read(desc, bytes).unwrap());
    }
    Value::Object(out)
}

/// Writes `fields` per component name into the node, adding optional components it lacks.
fn write_components(world: &mut World, e: Entity, comps: &Value) -> Result<(), CapError> {
    let Some(comps) = comps.as_object() else {
        return Err(invalid(
            "`components` must map component names to field objects",
        ));
    };
    let known = component_ids(world);
    for (name, fields) in comps {
        let short = name.rsplit("::").next().unwrap();
        let Some(&(_, id, writable)) = known.iter().find(|c| c.0 == short) else {
            let names: Vec<_> = known.iter().filter(|c| c.2).map(|c| c.0).collect();
            return Err(invalid(format!(
                "no UI component `{name}` (writable: {})",
                names.join(", ")
            )));
        };
        if !writable {
            return Err(invalid(format!("`{short}` is written by luna.ui")));
        }
        if !world.has(e, id) {
            insert_default(world, e, short);
        }
        let desc = world.component_desc(id).unwrap().clone();
        let p = world
            .get_raw_mut(e, id)
            .ok_or_else(|| invalid(format!("node {} has no `{short}`", e.to_bits())))?;
        // SAFETY: the entity has the component and its column holds `size` bytes per row; the
        // World stays borrowed mutably while the bytes are written.
        let bytes = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
        reflect::write(&desc, fields, bytes).map_err(|e| invalid(e.0))?;
    }
    Ok(())
}

fn ui_get(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = node_at(app, &args, "entity")?;
    let parent = tree::parent(&app.world, e).map(Entity::to_bits);
    let components = read_components(&mut app.world, e);
    Ok(json!({ "entity": e.to_bits(), "parent": parent, "components": components }))
}

fn ui_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = node_at(app, &args, "entity")?;
    write_components(
        &mut app.world,
        e,
        args.get("components").unwrap_or(&Value::Null),
    )?;
    ui_get(app, json!({ "entity": e.to_bits() }))
}

fn ui_spawn(app: &mut App, args: Value) -> Result<Value, CapError> {
    let kind = args
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("`kind` must be a string"))?;
    let parent = match entity_at(&args, "parent")? {
        Some(p) => p,
        None => {
            screen_root(&mut app.world).ok_or_else(|| CapError::Failed("no screen root".into()))?
        }
    };
    let before = entity_at(&args, "before")?;
    let e = spawn(&mut app.world, kind, Some(parent)).map_err(invalid)?;
    let res = match before {
        Some(b) => (app.world.attach(e, parent, Some(b))).map_err(|err| invalid(err.to_string())),
        None => Ok(()),
    }
    .and_then(|_| match args.get("props") {
        Some(props) => write_components(&mut app.world, e, props),
        None => Ok(()),
    });
    if let Err(err) = res {
        app.world.despawn(e);
        return Err(err);
    }
    Ok(json!({ "entity": e.to_bits() }))
}

fn ui_reparent(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = node_at(app, &args, "entity")?;
    match entity_at(&args, "parent")? {
        Some(p) => {
            tree::node(&app.world, p).map_err(invalid)?;
            let before = entity_at(&args, "before")?;
            (app.world.attach(e, p, before)).map_err(|err| invalid(err.to_string()))?
        }
        None => app.world.detach(e)?,
    }
    let parent = tree::parent(&app.world, e).map(Entity::to_bits);
    Ok(json!({ "entity": e.to_bits(), "parent": parent }))
}

fn ui_tree(app: &mut App, args: Value) -> Result<Value, CapError> {
    let tops = match entity_at(&args, "entity")? {
        Some(e) => {
            tree::node(&app.world, e).map_err(CapError::Failed)?;
            vec![e]
        }
        None => crate::layout::roots(&mut app.world),
    };
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
    let w = &app.world;
    let mut nodes = Vec::new();
    let mut total = 0;
    for top in tops {
        let o = PreOrder::build(w, top);
        for i in 0..o.entities.len() {
            total += 1;
            if total <= offset || nodes.len() >= limit {
                continue;
            }
            let e = o.entities[i];
            let kind = w.get::<UiKind>(e).map_or(0, |k| k.kind);
            let rect = w.get::<UiRect>(e).copied().unwrap_or_default();
            let flags = w.get::<UiGlobal>(e).map_or(0, |g| g.flags);
            let parent = tree::parent(w, e).map(Entity::to_bits);
            nodes.push(json!({
                "entity": e.to_bits(),
                "kind": w.symbol_name(Symbol(kind)).unwrap_or(""),
                "role": crate::a11y::role_of(w, e),
                "depth": o.depth[i],
                "parent": parent,
                "rect": { "position": rect.position, "size": rect.size },
                "visible": flags & GLOBAL_VISIBLE_IN_TREE != 0,
                "children": tree::children(w, e).len(),
            }));
        }
    }
    Ok(json!({ "nodes": nodes, "total": total, "offset": offset }))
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
        docs: vec!["doc:design/ui.md#11-agent-and-c-surface".into()],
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
            idempotent: true,
            input_schema: json!({"type": "object", "properties": {
                "entity": entity_schema("Root or node whose subtree to list (default: every root)."),
                "offset": {"type": "integer", "minimum": 0, "default": 0},
                "limit": {"type": "integer", "minimum": 0, "default": 200},
            }}),
            examples: vec![Example::new(json!({}), "every UI node")],
            ..desc(
                "ui.tree.get",
                Effects::ReadOnly,
                "UI tree",
                "Lists UI nodes in tree order with kind, accessibility role, rect, visibility and child count.",
                "Nodes come parents first, siblings in order, each with `depth` and `parent`. \
                 `role` is what a screen reader is told (`button`, `slider`, `text_field`, ...). \
                 `rect` is in the parent's space as laid out last frame. Page with `offset` and \
                 `limit`; `total` counts every node of the listed trees (Godot: the scene tree \
                 of Control nodes).",
            )
        }
        .replaced_by_eval("walk luna.world.query(UiRoot, UiNode) through each node's Hierarchy, reading UiKind and UiRect"),
        ui_tree,
    )?;
    ctx.capability(
        CapabilityDesc {
            idempotent: true,
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {
                "entity": entity_schema("UI node."),
            }}),
            examples: vec![Example::new(
                json!({"entity": ROOT}),
                "the screen root of a fresh app",
            )],
            ..desc(
                "ui.get",
                Effects::ReadOnly,
                "Get UI node",
                "Reads a UI node's components (placement, transform, rect, ...) as JSON.",
                "`components` maps short names (`UiPlace`, `UiRect`, `UiGlobal`, ...) to their \
                 fields. Entity fields are ids, 0 for none (Godot: Control properties).",
            )
        }
        .replaced_by_eval("luna.world.get(node, UiPlace)"),
        ui_get,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity", "components"], "properties": {
                "entity": entity_schema("UI node."),
                "components": {"type": "object", "additionalProperties": {"type": "object"},
                    "description": "Component short name to the fields to change."},
            }}),
            examples: vec![Example::new(
                json!({"entity": ROOT, "components": {"UiCanvas": {"visible": true}}}),
                "show the screen root",
            )],
            ..desc(
                "ui.set",
                Effects::Mutating,
                "Set UI node fields",
                "Changes fields of a UI node's components; the next frame lays it out again.",
                "Fields not named keep their values. `UiTransform`, `UiOffsetTransform`, \
                 `UiModulate` and `UiA11y` are added with defaults when missing. `UiPlace` holds \
                 anchors and offsets (left, top, right, bottom), grow, min / max size. Outputs \
                 (`UiRect`, `UiGlobal`, `UiMeasure`, `UiState`) are refused; tree links are edited by \
                 ui.parent.set. \
                 Returns the node as ui.get does.",
            )
        }
        .replaced_by_eval("luna.world.set(node, UiPlace, { offsets: [10, 10, 110, 40] })"),
        ui_set,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["kind"], "properties": {
                "kind": {"type": "string", "description": "A kind's name: control, box, hbox, vbox, center, label, panel_container, margin, aspect, grid, flow, hflow, vflow, or one a module defined (`UiKindDef` entities)."},
                "parent": entity_schema("Parent node (default: the screen root)."),
                "before": entity_schema("Child of `parent` to insert before (default: last)."),
                "props": {"type": "object", "description": "Initial component fields, as ui.set takes."},
            }}),
            examples: vec![Example::new(
                json!({"kind": "control", "props": {"UiPlace": {"offsets": [10.0, 10.0, 110.0, 40.0]}}}),
                "a 100 × 30 control at (10, 10) on the screen",
            )],
            ..desc(
                "ui.spawn",
                Effects::Mutating,
                "Spawn UI node",
                "Creates a widget of a kind under a parent node and returns its entity.",
                "The node gets the kind's components with Godot's defaults (Godot: \
                 `add_child` of a new Control).",
            )
        }
        .replaced_by_eval("luna.world.spawn([[UiKind, { kind: luna.world.symbol(\"control\") }]]), then luna.world.attach(node, parent)"),
        ui_spawn,
    )?;
    ctx.capability(
        CapabilityDesc {
            input_schema: json!({"type": "object", "required": ["entity"], "properties": {
                "entity": entity_schema("Node to move with its subtree."),
                "parent": {"type": ["integer", "null"], "description": "New parent; null detaches."},
                "before": entity_schema("Child of `parent` to insert before (default: last)."),
            }}),
            examples: vec![Example::new(json!({"entity": ROOT, "parent": null}), "detach a node (a root stays as it is)")],
            ..desc(
                "ui.parent.set",
                Effects::Mutating,
                "Reparent UI node",
                "Moves a UI node with its subtree under another parent or to another position.",
                "Fails when `parent` is the node or one of its descendants (Godot: `reparent`, \
                 `move_child`).",
            )
        }
        .replaced_by_eval("luna.world.attach(node, parent, before)"),
        ui_reparent,
    )?;
    events::register(ctx)?;
    input::register(ctx)?;
    layout::register(ctx)?;
    draw::register(ctx)
}
