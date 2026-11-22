//! The core module: module management and generic ECS access by component name.

use luna_ecs::{Access, ComponentId, Registry, Stage};
use serde_json::{Value, json};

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
                v["build"] = json!(m.manifest.build);
                v["requires"] = json!(m.manifest.requires);
                v["plugin"] = json!(m.plugin);
                v["owned"] = json!(m.owned);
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
    let w = &app.registry;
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
                        "reads_all": d.reads_all,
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

fn ecs_components(app: &mut App, _: Value) -> Result<Value, CapError> {
    let comps: Vec<Value> = app
        .registry
        .components()
        .map(|(_, d)| reflect::describe(d))
        .collect();
    Ok(json!({ "components": comps }))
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
        let mut files = crate::doc_files!("crates/luna-app/docs");
        files.extend(luna_ecs::DOCS.iter().flat_map(|d| d.1.iter().copied()));
        files.extend(crate::doc_files!("crates/luna-abi/docs"));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        crate::invoke::register(ctx.registry())?;
        crate::file_change::register(ctx.registry())?;
        ctx.capability(
            CapabilityDesc {
                title: "List modules".into(),
                summary: "Lists every registered module with its manifest, plugin, state and what it owns.".into(),
                description: "Modules are listed in dependency order with their manifest (version, build, determinism, \
                              requires, provides, uses, grants, docs). `state` is enabled, disabled, faulted, \
                              suspended (a module it depends on is disabled or faulted) or, for `luna.core`, core: the \
                              ECS, schedule and module host, which has no manifest. `systems` and `capabilities` are \
                              what the module registered when it was last enabled; an unloaded module owns none. \
                              `owned` lists the components, channels and blobs its loads registered, which stay its \
                              own while it is unloaded."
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
                summary: "Disables a module: removes its systems and capabilities, keeps its Registry data.".into(),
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
                description: "Its manifest is the `luna.module` in the library's directory; without one the \
                              module is named after the file, without extension and `lib` prefix. Its systems \
                              and capabilities appear right away; its components join the Registry by name. \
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
                description: "Registry data is kept, so a reloaded hot module continues from the stored component \
                              values. A component the module owns whose layout the new code changes \
                              migrates its rows by field name. If the new code changes the layout \
                              of a component it does not own, the reload fails and the module stays disabled."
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
                              (zero when absent). `flags` lists `output` and `managed` (written by their owner only), \
                              `transient` (not saved) and `rollback` (kept in rollback history). script.eval reads \
                              and writes them by these names and fields through `luna.registry`. Each field is \
                              `{name, offset, kind, count}` plus, when the field has one, a `hint` saying what its \
                              values mean: `{unit: \"kg\"}`, `{values: {static: 0, dynamic: 2}}` (an enum), \
                              `{flags: {contacts: 1}}` (one-bit masks), `{color: \"linear\"}` or \
                              `{color: \"srgb\"}`, or `{symbol: true}` (a `u32` holding a symbol)."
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
                title: "List symbols".into(),
                summary: "Lists the Registry's interned symbols: names whose index is their id.".into(),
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
                let names: Vec<&str> = app.registry.symbols().map(|(_, n)| n).collect();
                Ok(json!({ "symbols": names }))
            },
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
                              `access` lists the query (`terms`, `with`, `without`, `changed`) and, beyond it, the \
                              components the system reads and writes (`reads`, `writes`), the blobs it reads and \
                              writes (`blob_reads`, `blob_writes`), the channels it sends to (`sends`) and the \
                              channels whose events it reads (`reads_events`). `reads_all` covers every component, \
                              blob and event channel. Debug builds fault a module whose \
                              system touches anything else. \
                              `exclusive` systems get the whole Registry and are not checked. `parallel` is the \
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
        snapshot_capabilities(ctx)?;
        docs_capabilities(ctx)
    }
}

fn docs_capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let kinds = luna_abi::docs::KINDS;
    ctx.capability(
        CapabilityDesc {
            title: "Search docs".into(),
            summary: "Finds doc entries of the project's modules by keywords: capabilities, components, \
                      functions and operation guides."
                .into(),
            description: "BM25 over the structured docs every module ships, enabled or not, and those of the \
                          modules a contract file names that are not loaded, plus capabilities that have no \
                          entry, and over their translations: an entry matches through its English or any \
                          translation and is one hit. Hits are `{id, kind, module, title, summary, score, lang, \
                          stale?, enabled, loaded}`, best first, served in the language `lang` resolves to (a BCP 47 tag, \
                          English by default; an entry without a translation in it is served in English, `lang` \
                          says which, and `stale` marks a translation made from English that has changed since); \
                          `enabled` is false for an entry of a module that is disabled (enable it with \
                          module.enable before using what the entry documents) or not loaded, when `loaded` is \
                          false too (add the module to the project and build it). An exact id or title match \
                          ranks first. `total` counts matches before `limit`. An empty \
                          query lists every entry that passes the filters, in id order and without a limit. Read \
                          a hit with docs.get. INVALID for a `lang` that is no BCP 47 tag (`zh_CN`)."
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
                    "lang": { "type": "string", "description": "BCP 47 language tag the hits are served in (`zh-CN`); English by default" },
                },
                "required": ["query"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": {
                "hits": { "type": "array" }, "total": { "type": "integer" } } })),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "query": "spawn entity" }), "find how to create entities"),
                Example::new(json!({ "query": "load", "kind": "operation" }), "guides about loading"),
                Example::new(json!({ "query": "文档", "lang": "zh-CN" }), "a Chinese query, hits in Chinese"),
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
            description: "`{entry, module, enabled, loaded, capability?, refs?}`. `enabled` is false when the \
                          module is disabled (module.enable enables it) or not loaded; `loaded` is false when it \
                          is not loaded (add it to the project and build it). `entry` has `id`, `kind`, `summary` and whatever \
                          else it documents: `details`, `params`, `fields`, `returns`, `errors`, `examples`, \
                          `since`, `deprecated`, `see_also`; an operation also `goal`, `steps` and `refs`. \
                          `entry` and `refs` are served in the language `lang` resolves to (a BCP 47 tag, English \
                          by default): each field a translation holds replaces the English one, example code \
                          stays English, `lang` says which language was served and `stale` marks a translation \
                          made from English that has changed since. `capability` stays English. A capability \
                          alias reaches its capability. NOT_FOUND names the closest ids; INVALID for a `lang` that \
                          is no BCP 47 tag."
                .into(),
            keywords: strings(&["docs", "help", "describe", "reference", "guide", "manual"]),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Entry id from docs.search" },
                    "lang": { "type": "string", "description": "BCP 47 language tag the entry is served in (`zh-CN`); English by default" },
                },
                "required": ["id"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": {
                "entry": { "type": "object" }, "module": { "type": "string" },
                "enabled": { "type": "boolean" }, "loaded": { "type": "boolean" },
                "capability": { "type": "object" }, "refs": { "type": "array" } } })),
            idempotent: true,
            examples: vec![
                Example::new(json!({ "id": "op.ecs.edit_entities" }), "how to edit entities"),
                Example::new(json!({ "id": "op.docs.find", "lang": "zh-CN" }), "a guide in Chinese"),
            ],
            ..CapabilityDesc::new("docs.get", Effects::ReadOnly)
        },
        |app, args| crate::docs::get(&mut app.docs, &app.capabilities, args),
    )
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
    let w = &mut app.registry;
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
            title: "Save Registry snapshot".into(),
            summary: "Saves the whole Registry as snapshot bytes.".into(),
            description: "The snapshot holds component descriptors, symbols, singletons, entity ids, every component \
                          not flagged transient, blobs and, with `channels`, the events channels keep. Pass the \
                          returned `snapshot` to ecs.snapshot.restore."
                .into(),
            keywords: strings(&["snapshot", "save", "registry", "state", "rollback", "serialize"]),
            input_schema: json!({
                "type": "object",
                "properties": { "channels": { "type": "boolean", "default": false, "description": "Also save the events channels keep" } },
            }),
            output_schema: Some(json!({ "type": "object", "properties": { "snapshot": { "type": "array", "items": { "type": "integer" } } } })),
            idempotent: true,
            examples: vec![Example::new(json!({}), "save the Registry")],
            ..CapabilityDesc::new("ecs.snapshot.save", Effects::ReadOnly)
        },
        |app, args| {
            let channels = args.get("channels").and_then(Value::as_bool).unwrap_or(false);
            Ok(json!({ "snapshot": app.registry.snapshot(channels) }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Restore Registry snapshot".into(),
            summary: "Replaces the Registry with a snapshot, or loads its entities as new ones.".into(),
            description: "Without `remap` the Registry's entities, blobs, symbols and singletons are replaced and entity ids \
                          are kept. With `remap: true` the snapshot's entities are added as new entities, entity fields \
                          are rewritten to the new ids and `remapped` lists `[saved, new]` id pairs. Components are \
                          matched by name; a changed layout is converted by field name. Returns the live entity count. \
                          INVALID for bytes that are not a snapshot (nothing changes then)."
                .into(),
            keywords: strings(&["snapshot", "restore", "load", "rollback", "registry", "remap", "prefab"]),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "snapshot": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } },
                    "remap": { "type": "boolean", "default": false, "description": "Load as new entities instead of replacing the Registry" },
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
                json!({ "snapshot": Registry::new().snapshot(false), "remap": true }),
                "load the entities of an empty Registry's snapshot as new ones",
            )],
            ..CapabilityDesc::new("ecs.snapshot.restore", Effects::Destructive)
        },
        ecs_snapshot_restore,
    )?;
    Ok(())
}
