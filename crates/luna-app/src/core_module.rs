//! The core module: module management and generic ECS access by component name.

use luna_ecs::{Access, ComponentFlags, ComponentId, Entity, EventCursor, QueryDesc, Stage, World};
use serde_json::{Map, Value, json};

use crate::reflect;
use crate::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest, ModuleState,
};

/// The core module: always enabled, never disabled. Its singleton holds `Time` and `FixedTime`.
pub const CORE: &str = luna_ecs::CORE;

pub(crate) struct CoreModule;

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn invalid(msg: impl Into<String>) -> CapError {
    CapError::InvalidArgs(msg.into())
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, CapError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("`{key}` must be a string")))
}

fn state_name(s: ModuleState) -> &'static str {
    match s {
        ModuleState::Enabled => "enabled",
        ModuleState::Disabled => "disabled",
        ModuleState::Faulted => "faulted",
        ModuleState::Suspended => "suspended",
        ModuleState::Core => "core",
    }
}

/// Each module's manifest with its plugin, state and registrations; the core has no manifest.
fn module_list(app: &mut App, _: Value) -> Result<Value, CapError> {
    let modules: Vec<Value> = app
        .modules()
        .into_iter()
        .map(|m| {
            let mut v = if m.state == ModuleState::Core {
                json!({ "name": m.manifest.name, "version": m.manifest.version })
            } else {
                let mut v = serde_json::to_value(&m.manifest).expect("manifests serialize");
                v["plugin"] = json!(m.plugin);
                v
            };
            v["state"] = json!(state_name(m.state));
            v["systems"] = json!(m.systems);
            v["capabilities"] = json!(m.capabilities);
            v
        })
        .collect();
    Ok(json!({ "modules": modules }))
}

fn names<T: Copy>(ids: &[T], name: impl Fn(T) -> Option<String>) -> Value {
    ids.iter()
        .map(|&id| name(id).unwrap_or_default())
        .collect::<Vec<_>>()
        .into()
}

fn schedule_list(app: &mut App, _: Value) -> Result<Value, CapError> {
    let w = &app.world;
    let component = |id: ComponentId| w.component_desc(id).map(|d| d.name.clone());
    let blob = |id: luna_ecs::BlobId| w.blob_name(id).map(str::to_string);
    let channel = |id: luna_ecs::ChannelId| w.channel_desc(id).map(|d| d.record.name.clone());
    let stages = Stage::ALL.map(|stage| {
        let systems: Vec<Value> = app
            .schedule
            .systems()
            .filter(|(_, d)| d.stage == stage)
            .map(|(id, d)| {
                let terms: Vec<Value> = d
                    .query
                    .terms
                    .iter()
                    .map(|t| match *t {
                        Access::Entity => json!({ "access": "entity" }),
                        Access::Read(c) => json!({ "component": component(c), "access": "read" }),
                        Access::Write(c) => json!({ "component": component(c), "access": "write" }),
                        Access::WriteMarked(c) => {
                            json!({ "component": component(c), "access": "write_marked" })
                        }
                    })
                    .collect();
                json!({
                    "name": d.name,
                    "module": app.system_module(id),
                    "labels": d.labels,
                    "before": d.before,
                    "after": d.after,
                    "parallel": d.parallel,
                    "exclusive": d.exclusive,
                    "access": {
                        "terms": terms,
                        "with": names(&d.query.with, component),
                        "without": names(&d.query.without, component),
                        "changed": names(&d.query.changed, component),
                        "reads": names(&d.reads, component),
                        "writes": names(&d.writes, component),
                        "blob_reads": names(&d.blob_reads, blob),
                        "blob_writes": names(&d.blob_writes, blob),
                        "sends": names(&d.sends, channel),
                        "reads_events": names(&d.reads_events, channel),
                    },
                })
            })
            .collect();
        json!({ "stage": stage.name(), "systems": systems })
    });
    Ok(json!({ "stages": stages }))
}

fn set_module_state(app: &mut App, args: Value, enable: bool) -> Result<Value, CapError> {
    let name = str_arg(&args, "name")?;
    if enable {
        app.enable_module(name)?
    } else {
        app.disable_module(name)?
    }
    Ok(json!({ "name": name, "state": state_name(app.module_state(name).unwrap()) }))
}

fn entity_arg(args: &Value) -> Result<Entity, CapError> {
    let e = args
        .get("entity")
        .and_then(Value::as_u64)
        .and_then(Entity::from_bits);
    e.ok_or_else(|| {
        invalid("`entity` must be an entity id (an integer returned by ecs.spawn or ecs.query)")
    })
}

fn component_by_name(world: &World, name: &str) -> Result<ComponentId, CapError> {
    world.component_id_by_name(name).ok_or_else(|| {
        invalid(format!(
            "no component named `{name}`; ecs.component.list lists them"
        ))
    })
}

/// Blob or payload bytes as JSON: a string if they are UTF-8, else an array of byte values.
fn bytes_json(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => bytes.into(),
    }
}

/// `{name: string or byte array}` as (blob id, bytes).
fn blobs_arg(world: &World, args: &Value) -> Result<Vec<(luna_ecs::BlobId, Vec<u8>)>, CapError> {
    let Some(blobs) = args.get("blobs") else {
        return Ok(Vec::new());
    };
    let blobs = blobs.as_object().ok_or_else(|| {
        invalid("`blobs` must be an object mapping blob names to strings or byte arrays")
    })?;
    blobs
        .iter()
        .map(|(name, v)| {
            let id = world
                .blob_id(name)
                .ok_or_else(|| invalid(format!("no blob named `{name}`")))?;
            let bytes = match v {
                Value::String(s) => Some(s.clone().into_bytes()),
                Value::Array(a) => a
                    .iter()
                    .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                    .collect(),
                _ => None,
            };
            let bytes = bytes.ok_or_else(|| {
                invalid(format!(
                    "blob `{name}` must be a string or an array of bytes"
                ))
            })?;
            Ok((id, bytes))
        })
        .collect()
}

/// `components` as (id, bytes): the given fields written over `base(id)` or, without one, over
/// the component's default.
fn components_arg(
    world: &World,
    args: &Value,
    base: impl Fn(ComponentId) -> Option<Vec<u8>>,
) -> Result<Vec<(ComponentId, Vec<u8>)>, CapError> {
    let comps = args
        .get("components")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            invalid("`components` must be an object mapping component names to field values")
        })?;
    let mut parts = Vec::new();
    for (name, fields) in comps {
        let id = component_by_name(world, name)?;
        let desc = world.component_desc(id).unwrap();
        let mut bytes = base(id).unwrap_or_else(|| desc.default_bytes());
        reflect::write(desc, fields, &mut bytes).map_err(|e| invalid(e.0))?;
        parts.push((id, bytes));
    }
    Ok(parts)
}

fn ecs_spawn(app: &mut App, args: Value) -> Result<Value, CapError> {
    let parts = components_arg(&app.world, &args, |_| None)?;
    let blobs = blobs_arg(&app.world, &args)?;
    let parts: Vec<(ComponentId, &[u8])> =
        parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
    let e = app
        .world
        .spawn_raw(&parts)
        .map_err(|e| CapError::Failed(e.to_string()))?;
    for (id, bytes) in blobs {
        app.world.set_blob(e, id, bytes);
    }
    Ok(json!({ "entity": e.to_bits() }))
}

/// The bytes of component `id` of `e`, if it has it.
fn component_bytes(world: &World, e: Entity, id: ComponentId) -> Option<&[u8]> {
    let size = world.component_desc(id)?.size as usize;
    let p = world.get_raw(e, id)?;
    if size == 0 {
        // A tag's column pointer may dangle.
        return Some(&[]);
    }
    // SAFETY: the entity has the component, its column holds `size` bytes per row, and the World
    // is borrowed immutably while the bytes are used.
    Some(unsafe { std::slice::from_raw_parts(p, size) })
}

fn ecs_set(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    let world = &app.world;
    if !world.contains(e) {
        return Err(CapError::NotFound(format!(
            "entity {} does not exist",
            e.to_bits()
        )));
    }
    let parts = components_arg(world, &args, |id| {
        component_bytes(world, e, id).map(<[u8]>::to_vec)
    })?;
    for (id, _) in &parts {
        let desc = world.component_desc(*id).unwrap();
        if desc.flags.contains(ComponentFlags::OUTPUT)
            || desc.flags.contains(ComponentFlags::MANAGED)
        {
            return Err(CapError::Denied(format!(
                "`{}` is written by its owner only (an output or managed component)",
                desc.name
            )));
        }
    }
    let parts: Vec<(ComponentId, &[u8])> =
        parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
    app.world
        .insert_raw(e, &parts)
        .map_err(|e| CapError::Failed(e.to_string()))?;
    Ok(json!({ "entity": e.to_bits() }))
}

fn ecs_get(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    if !app.world.contains(e) {
        return Err(CapError::Failed(format!(
            "entity {} does not exist",
            e.to_bits()
        )));
    }
    entity_json(&app.world, e)
}

fn ecs_singleton_get(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = str_arg(&args, "name")?;
    let e = app.world.find_singleton(name).ok_or_else(|| {
        CapError::NotFound(format!(
            "no singleton named `{name}`; singletons are named after their module"
        ))
    })?;
    let mut v = entity_json(&app.world, e)?;
    v["name"] = name.into();
    Ok(v)
}

/// `{entity, components: name -> fields, blobs: name -> text or bytes}` of a live entity.
fn entity_json(world: &World, e: Entity) -> Result<Value, CapError> {
    let mut out = Map::new();
    for (id, desc) in world.components().filter(|(id, _)| world.has(e, *id)) {
        let bytes = component_bytes(world, e, id).unwrap_or_default();
        out.insert(
            desc.name.clone(),
            reflect::read(desc, bytes).map_err(|e| CapError::Failed(e.0))?,
        );
    }
    let blobs: Map<String, Value> = world
        .blobs_of(e)
        .map(|(id, b)| (world.blob_name(id).unwrap().to_string(), bytes_json(b)))
        .collect();
    Ok(json!({ "entity": e.to_bits(), "components": out, "blobs": blobs }))
}

fn ecs_events(app: &mut App, args: Value) -> Result<Value, CapError> {
    let name = str_arg(&args, "channel")?;
    let world = &app.world;
    let channel = world.channel_id(name).ok_or_else(|| {
        invalid(format!(
            "no event channel named `{name}`; channels are named by their record component"
        ))
    })?;
    let int = |key: &str, default: u64| match args.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| invalid(format!("`{key}` must be a non-negative integer"))),
    };
    let mut cursor = EventCursor {
        channel,
        next: int("since", 0)?,
    };
    let limit = int("limit", 100)? as usize;
    let desc = &world.channel_desc(channel).unwrap().record;
    let (missed, events) = match world.read_events(&mut cursor) {
        Ok(events) => (0, events),
        Err(m) => (
            m.lost,
            world
                .read_events(&mut cursor)
                .expect("cursor is at the oldest event"),
        ),
    };
    let first = cursor.next - events.len() as u64;
    let events = events
        .take(limit)
        .map(|ev| {
            let record = reflect::read(desc, ev.record).map_err(|e| CapError::Failed(e.0))?;
            Ok(json!({
                "seq": ev.seq,
                "step": ev.step,
                "resimulating": ev.resimulating,
                "record": record,
                "payload": bytes_json(ev.payload),
            }))
        })
        .collect::<Result<Vec<_>, CapError>>()?;
    let next = first + events.len() as u64;
    Ok(json!({ "events": events, "next": next, "missed": missed }))
}

fn ecs_query(app: &mut App, args: Value) -> Result<Value, CapError> {
    let names = args
        .get("components")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("`components` must be an array of component names"))?;
    let with = names
        .iter()
        .map(|n| {
            n.as_str()
                .ok_or_else(|| invalid("component names must be strings"))
                .and_then(|n| component_by_name(&app.world, n))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let limit = match args.get("limit") {
        None => 100,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| invalid("`limit` must be a non-negative integer"))?
            as usize,
    };
    let mut q = app
        .world
        .query_dynamic(QueryDesc {
            with,
            ..Default::default()
        })
        .map_err(|e| CapError::Failed(e.to_string()))?;
    let (mut entities, mut total) = (Vec::new(), 0);
    q.for_each_chunk_raw(&mut app.world, |chunk| {
        total += chunk.len;
        let room = limit.saturating_sub(entities.len());
        entities.extend(chunk.entities.iter().take(room).map(|e| e.to_bits()));
    });
    Ok(json!({ "entities": entities, "total": total }))
}

fn ecs_components(app: &mut App, _: Value) -> Result<Value, CapError> {
    let comps: Vec<Value> = app
        .world
        .components()
        .map(|(_, d)| reflect::describe(d))
        .collect();
    Ok(json!({ "components": comps }))
}

fn entity_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "entity": { "type": "integer", "minimum": 1, "description": "Entity id returned by ecs.spawn or ecs.query" } },
        "required": ["entity"],
    })
}

fn name_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "name": { "type": "string", "description": "Module name, as listed by module.list" } },
        "required": ["name"],
    })
}

fn state_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "name": { "type": "string" }, "state": { "enum": ["enabled", "disabled", "faulted", "suspended"] } },
    })
}

impl Module for CoreModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("crates/luna-app/docs".into()),
            ..ModuleManifest::new(CORE, env!("CARGO_PKG_VERSION"))
        }
    }

    fn docs(&self) -> Vec<crate::DocFile> {
        [luna_abi::DOCS, luna_ecs::DOCS, DOCS].concat()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        crate::invoke::register(ctx.world())?;
        ctx.capability(
            CapabilityDesc {
                title: "List modules".into(),
                summary: "Lists every registered module with its manifest, plugin, state and what it owns.".into(),
                description: "Modules are listed in dependency order with their manifest (version, build, determinism, \
                              requires, provides, uses, contract, grants, docs). `state` is enabled, disabled, faulted, \
                              suspended (a module it depends on is disabled or faulted) or, for `luna.core`, core: the \
                              ECS, schedule and module host, which has no manifest. `systems` and `capabilities` are \
                              what the module registered when it was last enabled; an unloaded module owns none."
                    .into(),
                keywords: strings(&["module", "plugin", "list", "status", "dependencies"]),
                output_schema: Some(json!({ "type": "object", "properties": { "modules": { "type": "array" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "list all modules")],
                ..CapabilityDesc::new("module.list", Effects::ReadOnly)
            },
            module_list,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Disable module".into(),
                summary: "Disables a module: removes its systems and capabilities, keeps its World data.".into(),
                description: "Enabled modules that depend on it are suspended until it is enabled again. \
                              `luna.core` cannot be disabled. Disabling a disabled module does nothing."
                    .into(),
                keywords: strings(&["module", "disable", "unload", "turn off"]),
                input_schema: name_schema(),
                output_schema: Some(state_schema()),
                idempotent: true,
                examples: vec![Example::new(json!({ "name": "luna.renderer" }), "stop rendering")],
                ..CapabilityDesc::new("module.disable", Effects::Mutating)
            },
            |app, args| set_module_state(app, args, false),
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Enable module".into(),
                summary: "Enables a disabled module, registering its systems and capabilities again.".into(),
                description: "Fails if one of its dependencies is not enabled. Modules suspended for want of it are \
                              enabled again too. Enabling an enabled module does nothing."
                    .into(),
                keywords: strings(&["module", "enable", "load", "turn on"]),
                input_schema: name_schema(),
                output_schema: Some(state_schema()),
                idempotent: true,
                examples: vec![Example::new(json!({ "name": "luna.renderer" }), "resume rendering")],
                ..CapabilityDesc::new("module.enable", Effects::Mutating)
            },
            |app, args| set_module_state(app, args, true),
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Load hot module".into(),
                summary: "Loads a hot module from a native shared library and enables it.".into(),
                description: "The module name is the file name without extension and `lib` prefix. Its systems \
                              and capabilities appear right away; its components join the World by name. \
                              Hot modules are native shared libraries; the web build links source modules \
                              statically and extends further through scripts."
                    .into(),
                keywords: strings(&["module", "hot", "load", "plugin", "dll", "shared library", "dynamic"]),
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string", "description": "Path of the .so/.dll/.dylib file" } },
                    "required": ["path"],
                }),
                output_schema: Some(state_schema()),
                examples: vec![Example::new(json!({ "path": "modules/libcounter.so" }), "load the counter module")],
                ..CapabilityDesc::new("module.load", Effects::Mutating)
            },
            |app, args| {
                let path = str_arg(&args, "path")?.to_string();
                let name = app
                    .load_hot_module(&path)
                    .map_err(|e| CapError::Failed(format!("loading `{path}` failed: {e}")))?;
                Ok(json!({ "name": name, "state": state_name(app.module_state(&name).unwrap()) }))
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Reload module".into(),
                summary: "Disables and re-enables a module; a hot module picks up the new code from its file.".into(),
                description: "World data is kept, so a reloaded hot module continues from the stored component \
                              values. If the new code changes a component's layout the reload fails and the \
                              module stays disabled."
                    .into(),
                keywords: strings(&["module", "reload", "hot reload", "restart", "update code"]),
                input_schema: name_schema(),
                output_schema: Some(state_schema()),
                examples: vec![Example::new(json!({ "name": "luna.renderer" }), "restart the renderer")],
                ..CapabilityDesc::new("module.reload", Effects::Mutating)
            },
            |app, args| {
                let name = str_arg(&args, "name")?;
                app.reload_module(name)?;
                Ok(json!({ "name": name, "state": state_name(app.module_state(name).unwrap()) }))
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "List component types".into(),
                summary: "Lists registered component types with their size, alignment and fields.".into(),
                description: "Field `kind` is one of u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, bool, entity. \
                              Fields with `count` > 1 are arrays. `default` holds the field values missing fields take \
                              (zero when absent). `flags` lists `output` and `managed` (ecs.set refuses them), \
                              `transient` (not saved) and `rollback` (kept in rollback history). Use the names and \
                              fields with ecs.spawn, ecs.set and ecs.get."
                    .into(),
                keywords: strings(&["component", "type", "schema", "layout", "reflect", "fields"]),
                output_schema: Some(json!({ "type": "object", "properties": { "components": { "type": "array" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "list all component types")],
                ..CapabilityDesc::new("ecs.component.list", Effects::ReadOnly)
            },
            ecs_components,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Spawn entity".into(),
                summary: "Spawns an entity with components given by name and JSON field values, and optional blobs.".into(),
                description: "`components` maps a component name (see ecs.component.list) to an object of field values. \
                              Missing fields take the component's default (see ecs.component.list; zero without one). \
                              Arrays are JSON arrays; entity fields are entity ids. \
                              `blobs` maps a registered blob name to its bytes: a string (stored as UTF-8) or an array of byte values."
                    .into(),
                keywords: strings(&["entity", "spawn", "create", "add", "component", "blob", "text"]),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "components": { "type": "object", "additionalProperties": { "type": "object" } },
                        "blobs": { "type": "object", "additionalProperties": {
                            "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } }],
                        } },
                    },
                    "required": ["components"],
                }),
                output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" } } })),
                examples: vec![Example::new(
                    json!({ "components": { "game::Position": { "x": 1.0, "y": 2.0 } } }),
                    "spawn an entity at (1, 2)",
                )],
                ..CapabilityDesc::new("ecs.spawn", Effects::Mutating)
            }
            .replaced_by_eval("luna.world.spawn([[Transform, { translation: [1, 2, 3] }]])"),
            ecs_spawn,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Set components".into(),
                summary: "Writes field values into components of an existing entity, adding components it lacks.".into(),
                description: "`components` maps a component name to an object of field values. Fields not given keep \
                              their value; a component the entity lacks is added with its default for the fields not \
                              given. Output and managed components (see `flags` in ecs.component.list) are written by their \
                              owner only and are refused with DENIED; nothing is written then. Fails with NOT_FOUND if \
                              the entity does not exist."
                    .into(),
                keywords: strings(&["entity", "set", "write", "edit", "update", "component", "fields"]),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "entity": { "type": "integer", "minimum": 1 },
                        "components": { "type": "object", "additionalProperties": { "type": "object" } },
                    },
                    "required": ["entity", "components"],
                }),
                output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" } } })),
                idempotent: true,
                examples: vec![Example::new(
                    json!({ "entity": 4294967296u64, "components": { "game::Position": { "x": 3.0 } } }),
                    "move entity 0 (generation 1) to x = 3",
                )],
                ..CapabilityDesc::new("ecs.set", Effects::Mutating)
            }
            .replaced_by_eval("luna.world.set(entity, Transform, { translation: [0, 2, 0] })"),
            ecs_set,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Despawn entity".into(),
                summary: "Despawns an entity and all its components, with its children.".into(),
                description: "Children and their subtrees are despawned too; ecs.detach them first to keep them. \
                              Returns `despawned: false` if the entity did not exist."
                    .into(),
                keywords: strings(&["entity", "despawn", "delete", "remove", "destroy"]),
                input_schema: entity_schema(),
                output_schema: Some(json!({ "type": "object", "properties": { "despawned": { "type": "boolean" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({ "entity": 4294967296u64 }), "despawn entity 0 (generation 1)")],
                ..CapabilityDesc::new("ecs.despawn", Effects::Destructive)
            }
            .replaced_by_eval("luna.world.despawn(entity)"),
            |app, args| Ok(json!({ "despawned": app.world.despawn(entity_arg(&args)?) })),
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Get entity".into(),
                summary: "Reads all components and blobs of an entity as JSON.".into(),
                description: "Returns `components` mapping each component name to its field values and `blobs` mapping each \
                              blob name to its bytes (a string if they are UTF-8 text, else an array of byte values). \
                              Fails if the entity does not exist."
                    .into(),
                keywords: strings(&["entity", "get", "inspect", "read", "component", "fields"]),
                input_schema: entity_schema(),
                output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" }, "components": { "type": "object" }, "blobs": { "type": "object" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({ "entity": 4294967296u64 }), "inspect entity 0 (generation 1)")],
                ..CapabilityDesc::new("ecs.get", Effects::ReadOnly)
            }
            .replaced_by_eval("luna.world.get(entity, Transform)"),
            ecs_get,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Get singleton".into(),
                summary: "Reads a singleton entity, found by name, with all its components and blobs.".into(),
                description: "Singletons hold a module's settings and global state and are named after the module \
                              (`luna.physics`). Returns `name`, `entity`, `components` and `blobs` as ecs.get does. \
                              Fails with NOT_FOUND if no singleton has that name."
                    .into(),
                keywords: strings(&["singleton", "settings", "global", "state", "resource", "module"]),
                input_schema: json!({
                    "type": "object",
                    "properties": { "name": { "type": "string", "description": "Singleton name, usually a module name" } },
                    "required": ["name"],
                }),
                output_schema: Some(json!({ "type": "object", "properties": { "name": { "type": "string" }, "entity": { "type": "integer" }, "components": { "type": "object" }, "blobs": { "type": "object" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({ "name": "game.rules" }), "read the game.rules singleton")],
                ..CapabilityDesc::new("ecs.singleton.get", Effects::ReadOnly)
            }
            .replaced_by_eval("luna.world.get(luna.world.singleton(\"luna.renderer\"), RenderSettings)"),
            ecs_singleton_get,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "List symbols".into(),
                summary: "Lists the World's interned symbols: names whose index is their id.".into(),
                description: "Symbols are `u32` ids for names (UI names, action names, tags, state names). Id 0 is the \
                              empty name (no name); the others follow the order names were first interned; a dotted name's parent (`status` for \
                              `status.burning`) is interned before it."
                    .into(),
                keywords: strings(&["symbol", "name", "intern", "tag", "string", "id"]),
                output_schema: Some(json!({ "type": "object", "properties": { "symbols": { "type": "array", "items": { "type": "string" } } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "list every symbol")],
                ..CapabilityDesc::new("ecs.symbol.list", Effects::ReadOnly)
            },
            |app, _| {
                let names: Vec<&str> = app.world.symbols().map(|(_, n)| n).collect();
                Ok(json!({ "symbols": names }))
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Find entities".into(),
                summary: "Finds entities that have all the given components.".into(),
                description: "Returns up to `limit` (default 100) entity ids and the `total` number of matches. \
                              An empty `components` list matches every entity."
                    .into(),
                keywords: strings(&["entity", "query", "find", "search", "filter", "component"]),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "components": { "type": "array", "items": { "type": "string" } },
                        "limit": { "type": "integer", "minimum": 0, "default": 100 },
                    },
                    "required": ["components"],
                }),
                output_schema: Some(json!({
                    "type": "object",
                    "properties": { "entities": { "type": "array", "items": { "type": "integer" } }, "total": { "type": "integer" } },
                })),
                idempotent: true,
                examples: vec![Example::new(json!({ "components": ["game::Position"], "limit": 10 }), "first 10 entities with a position")],
                ..CapabilityDesc::new("ecs.query", Effects::ReadOnly)
            }
            .replaced_by_eval("luna.world.query(Transform)"),
            ecs_query,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Read events".into(),
                summary: "Reads the events of a channel after a sequence number, records decoded by field.".into(),
                description: "Channels are named by their record component (e.g. `luna_ui::UiEvent`). Returns up to `limit` \
                              (default 100) events from sequence number `since` (default 0) on, each with its `seq`, the fixed \
                              `step` it was sent in, `resimulating` (sent during a rollback re-run), its `record` fields and its `payload` (a string if UTF-8 text, else an array of byte values). \
                              Pass `next` as `since` to continue. `missed` counts events the channel dropped before they \
                              were read; reading then starts at the oldest event kept."
                    .into(),
                keywords: strings(&["event", "events", "signal", "log", "channel", "poll", "history"]),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "channel": { "type": "string", "description": "Name of the channel's record component" },
                        "since": { "type": "integer", "minimum": 0, "default": 0 },
                        "limit": { "type": "integer", "minimum": 0, "default": 100 },
                    },
                    "required": ["channel"],
                }),
                output_schema: Some(json!({
                    "type": "object",
                    "properties": {
                        "events": { "type": "array" },
                        "next": { "type": "integer" },
                        "missed": { "type": "integer" },
                    },
                })),
                idempotent: true,
                examples: vec![Example::new(
                    json!({ "channel": "game::Hit", "since": 0, "limit": 20 }),
                    "the first 20 hit events still kept",
                )],
                ..CapabilityDesc::new("ecs.event.read", Effects::ReadOnly)
            }
            .replaced_by_eval("luna.world.events(Channel, since)"),
            ecs_events,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "List schedule".into(),
                summary: "Lists every stage's systems in run order with module, labels, constraints, declared access and parallel switch.".into(),
                description: "Stages run in the listed order; `fixed` runs 0..n times per frame, one fixed step each, as \
                              `luna-ecs::FixedTime` on the `luna.core` singleton says. Within a stage systems run in \
                              the stable topological order of `before` / `after` (labels or systems of the same \
                              module), ties going to the earlier loaded module, then the earlier registered system. \
                              In `fixed`, systems without constraints sit at the label `fixed.gameplay`: after the \
                              systems `before` it, before the systems `after` it. \
                              `access` lists the query terms and what the system reads, writes, sends and reads \
                              beyond them; debug builds fault a module whose system touches anything else. \
                              `exclusive` systems get the whole World and are not checked. `parallel` is the \
                              system's switch: on, its rows run in ranges on the thread pool."
                    .into(),
                keywords: strings(&["schedule", "system", "order", "stage", "access", "parallel", "label"]),
                output_schema: Some(json!({ "type": "object", "properties": { "stages": { "type": "array" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "show which systems run in which order")],
                ..CapabilityDesc::new("schedule.list", Effects::ReadOnly)
            },
            schedule_list,
        )?;
        hierarchy_capabilities(ctx)?;
        snapshot_capabilities(ctx)?;
        docs_capabilities(ctx)
    }
}

/// The core's doc files: modules, capabilities, the invoke boundary and docs themselves.
pub(crate) const DOCS: &[crate::DocFile] = &[(
    "crates/luna-app/docs/core.toml",
    include_str!("../docs/core.toml"),
)];

fn docs_capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let kinds = luna_abi::docs::KINDS;
    ctx.capability(
        CapabilityDesc {
            title: "Search docs".into(),
            summary: "Finds doc entries of the loaded modules by keywords: capabilities, components, \
                      functions and operation guides."
                .into(),
            description: "BM25 over the structured docs every enabled module ships, plus capabilities that have no \
                          entry. Hits are `{id, kind, module, title, summary, score}`, best first; an exact id or \
                          title match ranks first. `total` counts matches before `limit`. An empty query lists every entry \
                          that passes the filters, in id order and without a limit. Read a hit with docs.get."
                .into(),
            keywords: strings(&["docs", "help", "search", "find", "reference", "guide", "manual", "api"]),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Keywords or a short phrase; empty lists every entry" },
                    "module": { "type": "string", "description": "Only entries of this module, or capabilities of this area" },
                    "kind": {
                        "oneOf": [
                            { "enum": kinds },
                            { "type": "array", "items": { "enum": kinds } },
                        ],
                        "description": "Only entries of this kind or these kinds",
                    },
                    "since": { "type": "string", "description": "Only entries added in this version or later" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 8 },
                },
                "required": ["query"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": {
                "hits": { "type": "array" }, "total": { "type": "integer" } } })),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "query": "spawn entity" }), "find how to create entities"),
                Example::new(json!({ "query": "load", "kind": "operation" }), "guides about loading"),
            ],
            ..CapabilityDesc::new("docs.search", Effects::ReadOnly)
        },
        |app, args| crate::docs::search(&mut app.docs, &app.capabilities, args),
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Get doc entry".into(),
            summary: "Returns one doc entry; a capability's comes with its descriptor, an operation's with the \
                      entries it uses."
                .into(),
            description: "`{entry, module, capability?, refs?}`. `entry` has `id`, `kind`, `summary` and whatever \
                          else it documents: `details`, `params`, `fields`, `returns`, `errors`, `examples`, \
                          `since`, `deprecated`, `see_also`; an operation also `goal`, `steps` and `refs`. A \
                          capability alias reaches its capability. NOT_FOUND names the closest ids."
                .into(),
            keywords: strings(&["docs", "help", "describe", "reference", "guide", "manual"]),
            input_schema: json!({
                "type": "object",
                "properties": { "id": { "type": "string", "description": "Entry id from docs.search" } },
                "required": ["id"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": {
                "entry": { "type": "object" }, "module": { "type": "string" },
                "capability": { "type": "object" }, "refs": { "type": "array" } } })),
            idempotent: true,
            examples: vec![Example::new(json!({ "id": "ecs.spawn" }), "how ecs.spawn works")],
            ..CapabilityDesc::new("docs.get", Effects::ReadOnly)
        },
        |app, args| crate::docs::get(&mut app.docs, &app.capabilities, args),
    )
}

// ---- hierarchy ----

fn entity_field(args: &Value, key: &str) -> Result<Option<Entity>, CapError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(Entity::from_bits)
            .map(Some)
            .ok_or_else(|| invalid(format!("`{key}` must be an entity id"))),
    }
}

fn ecs_attach(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    let parent = entity_field(&args, "parent")?.ok_or_else(|| invalid("`parent` is required"))?;
    app.world
        .attach(e, parent, entity_field(&args, "before")?)?;
    Ok(json!({ "entity": e.to_bits(), "parent": parent.to_bits() }))
}

fn ecs_detach(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    app.world.detach(e)?;
    Ok(json!({ "entity": e.to_bits() }))
}

fn ecs_child_list(app: &mut App, args: Value) -> Result<Value, CapError> {
    let e = entity_arg(&args)?;
    let w = &app.world;
    if !w.contains(e) {
        return Err(luna_ecs::EcsError::DeadEntity(e).into());
    }
    let children: Vec<u64> = w.children(e).map(Entity::to_bits).collect();
    Ok(
        json!({ "entity": e.to_bits(), "parent": w.parent(e).map(Entity::to_bits), "children": children }),
    )
}

fn hierarchy_capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            title: "Attach entity".into(),
            summary: "Makes an entity a child of another, in front of a sibling or last.".into(),
            description: "Moves `entity`, with its children, under `parent`, in front of `before` (another child of \
                          `parent`) or last when `before` is omitted. Fails with INVALID if `parent` is `entity` or \
                          one of its descendants, or `before` is not a child of `parent`; NOT_FOUND for a missing \
                          entity. Despawning a parent despawns its children."
                .into(),
            keywords: strings(&["hierarchy", "parent", "child", "attach", "reparent", "tree", "order"]),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "entity": { "type": "integer", "minimum": 1 },
                    "parent": { "type": "integer", "minimum": 1 },
                    "before": { "type": "integer", "minimum": 1, "description": "A child of `parent` to insert in front of" },
                },
                "required": ["entity", "parent"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" }, "parent": { "type": "integer" } } })),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "entity": 4294967297u64, "parent": 4294967296u64 }),
                "make entity 1 the last child of entity 0",
            )],
            ..CapabilityDesc::new("ecs.attach", Effects::Mutating)
        }
        .replaced_by_eval("luna.world.attach(child, parent)"),
        ecs_attach,
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Detach entity".into(),
            summary: "Takes an entity, with its children, out of its parent.".into(),
            description: "The entity becomes a root and keeps its own children. Does nothing to an entity without \
                          a parent; NOT_FOUND for a missing entity."
                .into(),
            keywords: strings(&["hierarchy", "parent", "child", "detach", "unparent", "tree"]),
            input_schema: entity_schema(),
            output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" } } })),
            idempotent: true,
            examples: vec![Example::new(json!({ "entity": 4294967297u64 }), "make entity 1 a root")],
            ..CapabilityDesc::new("ecs.detach", Effects::Mutating)
        }
        .replaced_by_eval("luna.world.detach(entity)"),
        ecs_detach,
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "List children".into(),
            summary: "Lists an entity's children in order, and its parent.".into(),
            description: "Returns `parent` (null for a root) and `children` in sibling order. NOT_FOUND for a \
                          missing entity."
                .into(),
            keywords: strings(&["hierarchy", "children", "parent", "tree", "siblings", "order"]),
            input_schema: entity_schema(),
            output_schema: Some(json!({
                "type": "object",
                "properties": {
                    "entity": { "type": "integer" },
                    "parent": { "type": ["integer", "null"] },
                    "children": { "type": "array", "items": { "type": "integer" } },
                },
            })),
            idempotent: true,
            examples: vec![Example::new(json!({ "entity": 4294967296u64 }), "the children of entity 0")],
            ..CapabilityDesc::new("ecs.child.list", Effects::ReadOnly)
        }
        .replaced_by_eval("luna.world.get(entity, Hierarchy)"),
        ecs_child_list,
    )?;
    Ok(())
}

fn ecs_snapshot_restore(app: &mut App, args: Value) -> Result<Value, CapError> {
    let bytes: Option<Vec<u8>> = args
        .get("snapshot")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                .collect()
        });
    let bytes = bytes.ok_or_else(|| {
        invalid("`snapshot` must be the array of bytes ecs.snapshot.save returned")
    })?;
    let w = &mut app.world;
    if args.get("remap").and_then(Value::as_bool).unwrap_or(false) {
        let pairs = w.load_remapped(&bytes)?;
        let pairs: Vec<[u64; 2]> = pairs
            .iter()
            .map(|(a, b)| [a.to_bits(), b.to_bits()])
            .collect();
        return Ok(json!({ "entities": w.entity_count(), "remapped": pairs }));
    }
    w.restore(&bytes)?;
    // Invocations in the restored queue belong to the past; the next boundary runs those queued
    // from now on.
    let requests = w.channel_id(<crate::InvokeRequest as luna_ecs::Component>::NAME);
    let requests = requests.unwrap();
    app.requests = w.channel_cursor(requests);
    Ok(json!({ "entities": w.entity_count() }))
}

fn snapshot_capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.capability(
        CapabilityDesc {
            title: "Save World snapshot".into(),
            summary: "Saves the whole World as snapshot bytes.".into(),
            description: "The snapshot holds component descriptors, symbols, singletons, entity ids, every component \
                          not flagged transient, blobs and, with `channels`, the events channels keep. Pass the \
                          returned `snapshot` to ecs.snapshot.restore."
                .into(),
            keywords: strings(&["snapshot", "save", "world", "state", "rollback", "serialize"]),
            input_schema: json!({
                "type": "object",
                "properties": { "channels": { "type": "boolean", "default": false, "description": "Also save the events channels keep" } },
            }),
            output_schema: Some(json!({ "type": "object", "properties": { "snapshot": { "type": "array", "items": { "type": "integer" } } } })),
            idempotent: true,
            examples: vec![Example::new(json!({}), "save the World")],
            ..CapabilityDesc::new("ecs.snapshot.save", Effects::ReadOnly)
        },
        |app, args| {
            let channels = args.get("channels").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({ "snapshot": app.world.snapshot(channels) }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Restore World snapshot".into(),
            summary: "Replaces the World with a snapshot, or loads its entities as new ones.".into(),
            description: "Without `remap` the World's entities, blobs, symbols and singletons are replaced and entity ids \
                          are kept. With `remap: true` the snapshot's entities are added as new entities, entity fields \
                          are rewritten to the new ids and `remapped` lists `[saved, new]` id pairs. Components are \
                          matched by name; a changed layout is converted by field name. Returns the live entity count. \
                          INVALID for bytes that are not a snapshot (nothing changes then)."
                .into(),
            keywords: strings(&["snapshot", "restore", "load", "rollback", "world", "remap", "prefab"]),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "snapshot": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } },
                    "remap": { "type": "boolean", "default": false, "description": "Load as new entities instead of replacing the World" },
                },
                "required": ["snapshot"],
            }),
            output_schema: Some(json!({
                "type": "object",
                "properties": {
                    "entities": { "type": "integer" },
                    "remapped": { "type": "array", "items": { "type": "array", "items": { "type": "integer" } } },
                },
            })),
            examples: vec![Example::new(
                json!({ "snapshot": World::new().snapshot(false), "remap": true }),
                "load the entities of an empty World's snapshot as new ones",
            )],
            ..CapabilityDesc::new("ecs.snapshot.restore", Effects::Destructive)
        },
        ecs_snapshot_restore,
    )?;
    Ok(())
}
