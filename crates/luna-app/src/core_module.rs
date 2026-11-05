//! The core module: module management and generic ECS access by component name.

use luna_ecs::{ComponentId, Entity, QueryDesc, World};
use serde_json::{Map, Value, json};

use crate::reflect;
use crate::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest, ModuleState,
};

/// The core module: always enabled, never disabled.
pub const CORE: &str = "luna.core";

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
    }
}

fn module_list(app: &mut App, _: Value) -> Result<Value, CapError> {
    let modules: Vec<Value> = app
        .modules()
        .into_iter()
        .map(|m| {
            json!({
                "name": m.manifest.name,
                "version": m.manifest.version,
                "dependencies": m.manifest.dependencies,
                "plugin": m.plugin,
                "state": state_name(m.state),
                "systems": m.systems,
                "capabilities": m.capabilities,
            })
        })
        .collect();
    Ok(json!({ "modules": modules }))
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
            "no component named `{name}`; ecs.components lists them"
        ))
    })
}

fn ecs_spawn(app: &mut App, args: Value) -> Result<Value, CapError> {
    let comps = args
        .get("components")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            invalid("`components` must be an object mapping component names to field values")
        })?;
    let mut parts = Vec::new();
    for (name, fields) in comps {
        let id = component_by_name(&app.world, name)?;
        let desc = app.world.component_desc(id).unwrap();
        let mut bytes = vec![0u8; desc.size as usize];
        reflect::write(desc, fields, &mut bytes).map_err(|e| invalid(e.0))?;
        parts.push((id, bytes));
    }
    let parts: Vec<(ComponentId, &[u8])> =
        parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
    let e = app
        .world
        .spawn_raw(&parts)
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
    let mut out = Map::new();
    for (id, desc) in app
        .world
        .components()
        .filter(|(id, _)| app.world.has(e, *id))
    {
        let bytes = match (desc.size, app.world.get_raw(e, id)) {
            (0, _) | (_, None) => &[][..],
            // SAFETY: the entity has the component, its column holds `size` bytes per row, and the
            // World is borrowed immutably until the bytes are read.
            (size, Some(p)) => unsafe { std::slice::from_raw_parts(p, size as usize) },
        };
        out.insert(
            desc.name.clone(),
            reflect::read(desc, bytes).map_err(|e| CapError::Failed(e.0))?,
        );
    }
    Ok(json!({ "entity": e.to_bits(), "components": out }))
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
        "properties": { "name": { "type": "string" }, "state": { "enum": ["enabled", "disabled"] } },
    })
}

impl Module for CoreModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(CORE, env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "List modules".into(),
                summary: "Lists every registered module with its version, dependencies, plugin, state and what it owns.".into(),
                description: "Modules are listed in dependency order. `systems` and `capabilities` are what the module \
                              registered when it was last enabled; a disabled module owns none."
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
                description: "Fails if an enabled module depends on it; disable the dependents first. \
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
                description: "Fails if one of its dependencies is not enabled. Enabling an enabled module does nothing.".into(),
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
                summary: "Loads a hot module from a native library or .wasm file and enables it.".into(),
                description: "The module name is the file name without extension and `lib` prefix. Its systems \
                              and capabilities appear right away; its components join the World by name. \
                              `.wasm` files run sandboxed in the engine's wasm interpreter on every platform."
                    .into(),
                keywords: strings(&["module", "hot", "load", "plugin", "dll", "wasm", "dynamic"]),
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string", "description": "Path of the .so/.dll/.dylib or .wasm file" } },
                    "required": ["path"],
                }),
                output_schema: Some(state_schema()),
                examples: vec![Example::new(json!({ "path": "modules/counter.wasm" }), "load the counter module")],
                ..CapabilityDesc::new("module.load_hot", Effects::Mutating)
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
                              Fields with `count` > 1 are arrays. Use the names and fields with ecs.spawn and ecs.get."
                    .into(),
                keywords: strings(&["component", "type", "schema", "layout", "reflect", "fields"]),
                output_schema: Some(json!({ "type": "object", "properties": { "components": { "type": "array" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "list all component types")],
                ..CapabilityDesc::new("ecs.components", Effects::ReadOnly)
            },
            ecs_components,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Spawn entity".into(),
                summary: "Spawns an entity with components given by name and JSON field values.".into(),
                description: "`components` maps a component name (see ecs.components) to an object of field values. \
                              Missing fields are zero. Arrays are JSON arrays; entity fields are entity ids."
                    .into(),
                keywords: strings(&["entity", "spawn", "create", "add", "component"]),
                input_schema: json!({
                    "type": "object",
                    "properties": { "components": { "type": "object", "additionalProperties": { "type": "object" } } },
                    "required": ["components"],
                }),
                output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" } } })),
                examples: vec![Example::new(
                    json!({ "components": { "game::Position": { "x": 1.0, "y": 2.0 } } }),
                    "spawn an entity at (1, 2)",
                )],
                ..CapabilityDesc::new("ecs.spawn", Effects::Mutating)
            },
            ecs_spawn,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Despawn entity".into(),
                summary: "Despawns an entity and all its components.".into(),
                description: "Returns `despawned: false` if the entity did not exist.".into(),
                keywords: strings(&["entity", "despawn", "delete", "remove", "destroy"]),
                input_schema: entity_schema(),
                output_schema: Some(json!({ "type": "object", "properties": { "despawned": { "type": "boolean" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({ "entity": 4294967296u64 }), "despawn entity 0 (generation 1)")],
                ..CapabilityDesc::new("ecs.despawn", Effects::Destructive)
            },
            |app, args| Ok(json!({ "despawned": app.world.despawn(entity_arg(&args)?) })),
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Get entity".into(),
                summary: "Reads all components of an entity as JSON field values.".into(),
                description: "Returns `components` mapping each component name to its field values. Fails if the entity does not exist."
                    .into(),
                keywords: strings(&["entity", "get", "inspect", "read", "component", "fields"]),
                input_schema: entity_schema(),
                output_schema: Some(json!({ "type": "object", "properties": { "entity": { "type": "integer" }, "components": { "type": "object" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({ "entity": 4294967296u64 }), "inspect entity 0 (generation 1)")],
                ..CapabilityDesc::new("ecs.get", Effects::ReadOnly)
            },
            ecs_get,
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
            },
            ecs_query,
        )?;
        Ok(())
    }
}
