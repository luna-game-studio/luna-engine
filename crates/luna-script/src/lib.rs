//! `luna.script`: the script host. It adds JavaScript script modules as child modules that
//! require it; each registers its components, channels, systems and capabilities
//! through the `luna` runtime. V8 runs native scripts, with deadlines and a heap limit for
//! sandboxed modules. The web build uses the browser's JS engine for trusted scripts.
//! Its parser reads JavaScript. An author's TypeScript is compiled by the
//! author's tool, and its source map names the TypeScript's positions. Scripts import other
//! modules' data and API tables through generated contract modules, and [`declarations`]
//! gives editors the TypeScript declarations of both. Agents run code against
//! the engine with `script.eval` and read the declarations with `script.describe`.
// The contract-only build compiles the module's code without its `Module` impl.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod backend;
mod contract;
mod describe;
mod dts;
mod edit;
// Only the browser backend runs modules as functions.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod esm;
mod eval;
mod host;
mod inline;
mod library;
mod module;
mod raw;
mod replica;
mod source;
mod sourcemap;
pub mod testing;
mod timing;
mod transform;
#[cfg(not(target_arch = "wasm32"))]
mod v8;
#[cfg(not(target_arch = "wasm32"))]
mod watch;
#[cfg(target_arch = "wasm32")]
mod web;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luna_app::{App, Build, ModuleError, ModuleManifest};
#[cfg(feature = "module")]
use luna_app::{CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleState};
use luna_ecs::Registry;
use serde_json::Value;
#[cfg(feature = "module")]
use serde_json::json;

pub use backend::Backend;
#[cfg(not(target_arch = "wasm32"))]
pub use dts::LIB_LUNA_D_TS;
pub use dts::{LUNA_D_TS, contract_declarations, declarations};
pub use library::{Form, LIBRARIES, Library, add_library, set_form};
pub use module::ScriptModule;
use source::Source;
pub use transform::{Transformed, transform};

/// The script host's module name.
pub const MODULE: &str = "luna.script";
/// The blob on the `luna.script` singleton that holds each script module's entry, backend,
/// trust and last error, as a JSON object by module name.
pub const SCRIPTS: &str = "luna-script::scripts";
/// The blob on the `luna.script` singleton that holds the policy's eval grants as JSON in the
/// shape of a manifest's `grants`, where `*` in a list names everything: the most any
/// `script.eval` gets. Without it, an eval may write every module's inputs, send to every
/// channel and invoke the read-only capabilities of every area but `module`; a capability
/// that changes the engine is invoked only when the eval's grants name its area.
pub const EVAL_GRANTS: &str = "luna-script::eval_grants";

/// Script modules are trusted, as a game's own scripts are: no limits.
pub const TRUST_OWN: u32 = 0;
/// Every script module is sandboxed: its `limits` apply, and it gets neither the `modules`
/// nor the `io_write` grant.
pub const TRUST_NONE: u32 = 1;

luna_ecs::component! {
    /// How `luna.script` runs script modules, on its singleton: `trust` is [`TRUST_OWN`] or
    /// [`TRUST_NONE`], read when a script module is added; `eval` is 0 (off) or 1.
    /// `jit` remains in the component layout for existing projects.
    /// `watch_ms` is how often, natively, the files of loaded trusted script modules are
    /// looked at for a save that reloads their module (0, the default, never).
    pub struct ScriptSettings {
        pub trust: u32,
        pub eval: u32,
        pub jit: u32,
        pub watch_ms: u32,
    }
}

impl Default for ScriptSettings {
    fn default() -> Self {
        ScriptSettings {
            trust: TRUST_OWN,
            eval: 0,
            jit: 0,
            watch_ms: 0,
        }
    }
}

/// The static module `luna.script`.
pub struct ScriptHost;

#[cfg(feature = "module")]
impl Module for ScriptHost {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION")).docs_dir("crates/luna-script/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-script/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let e = ctx.singleton();
        let timings = Arc::new(timing::Timings::default());
        timing::serve(ctx.registry(), &timings);
        let desc = luna_ecs::SystemDesc::new("luna.script.timing", luna_ecs::Stage::Last);
        ctx.system(desc, move |_, _: &mut luna_ecs::QueryState<()>| {
            timing::end_frame(&timings)
        })?;
        let registry = ctx.registry();
        registry.register::<ScriptSettings>();
        registry.register_blob(SCRIPTS);
        registry.register_blob(EVAL_GRANTS);
        registry.register_blob(LIBRARIES);
        if registry.get::<ScriptSettings>(e).is_none() {
            registry.insert(e, (ScriptSettings::default(),));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let watch = Arc::new(std::sync::Mutex::new(watch::Watch::default()));
            watch::serve(ctx.registry(), &watch);
            let desc = luna_ecs::SystemDesc {
                exclusive: true,
                ..luna_ecs::SystemDesc::new(watch::WATCH, luna_ecs::Stage::Last)
            };
            ctx.system(desc, move |registry, _: &mut luna_ecs::QueryState<()>| {
                watch::poll(registry, &watch)
            })?;
        }
        ctx.capability(
            CapabilityDesc {
                title: "Load script module".into(),
                summary: "Adds the script module whose manifest is `path` and enables it.".into(),
                description: r#"`path` is the module's `luna.module` manifest. Its `script` key names the JavaScript entry file inside the module's directory. Compile TypeScript with your own tool before loading the module. JavaScript runs as written. If a tool left a source map in a `//# sourceMappingURL=` comment, either as a file beside the script or as an inline `data:` URL, errors report positions in the author's source. Modules may import `luna`, relative paths inside their directory, and the contract modules of their dependencies. Relative imports use the path as written or with `.js` added. A dependency is a module named in `[requires]` or a provider of an API table in `uses.apis`. For example, `import { Transform } from "luna.scene"` imports the component handle. Disabling `luna.script` suspends its modules. A module whose code fails to load stays registered and disabled, and `script.list` shows its error. Native modules run on V8, with limits when `ScriptSettings.trust` is 1. The web build runs trusted modules on the browser's JavaScript engine. `NOT_FOUND` means `luna.script` is disabled. `FAILED` means the files could not be read or the module could not load."#
                    .into(),
                keywords: vec![
                    "script".into(),
                    "typescript".into(),
                    "javascript".into(),
                    "module".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"],
                }),
                examples: vec![Example::new(
                    json!({ "path": "examples/orbit/luna.module" }),
                    "load the example orbit script",
                )],
                docs: vec!["script.list".into(), "module.reload".into()],
                ..CapabilityDesc::new("script.load", Effects::Mutating)
            },
            |app, args| {
                let path = args["path"]
                    .as_str()
                    .ok_or_else(|| CapError::InvalidArgs("`path` must be a string".into()))?;
                let name = load(app, path).map_err(CapError::from)?;
                let state = app.module_state(&name);
                Ok(json!({ "name": name, "enabled": state == Some(ModuleState::Enabled) }))
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "List script modules".into(),
                summary: "Lists the script modules with their state, backend, trust, entry \
                          file, last error and form (compiled or interpreted)."
                    .into(),
                description: r#"Each item: `name`, `state` (enabled, disabled, faulted, suspended), `entry`, `backend` (`v8` natively or `browser` on the web), `trust` (`own` or `none`), `error`: why the last load failed or why the module faulted, with the script's file, line, column and stack, or null, `form` (`compiled` when its library linked a function, otherwise `interpreted`) and `library` (the library's path, or the module's name for a library linked into the binary; null without one). With a library it also gives `shadow` (the copy of the library file the module runs with, while it runs with code from it), `build`, how many functions are `compiled`, `interpreted` and `stale` (compiled by a library that was built from other files than the module's: any edit of any file makes every function of the library stale until it is built again), and `library_error`: why the library links nothing (a sandboxing App, another module's library, a layout that changed, a stale library, a CPU level this CPU lacks). A module the App names a library for that this build does not have gives `library_error` with `library` null. `capture_mismatches` is there when calls of a compiled helper ran its interpreted body because its captures could not be read or were not of the types it was compiled for: per helper its `key`, the `calls` and the last `reason`. `enum_errors` is there when an enum's object was not the constants the library holds for it once the module's files had run: its readers run interpreted. `source_map_error` is there when the source map a `.js` file names (a `//# sourceMappingURL=` comment: a file beside it, or an inline `data:` URL) could not be read or does not parse: the map is ignored, and positions in that file are the JavaScript's. `interpreted_ms` is the median, over the module's last 120 frames, of the milliseconds a frame spends in its interpreted code (less what that code spends in compiled functions it calls, plus what compiled code spends calling back into it), timed by the host; 0 before a frame ends, null for a sandboxed module, and left out of what a script gets from `script.list` and of the copy of a queued `script.list`'s result on the `InvokeResult` channel (an agent's reply through the agent link has it). See `op.script.untyped_time`."#
                    .into(),
                keywords: vec!["script".into(), "error".into(), "fault".into()],
                idempotent: true,
                examples: vec![Example::new(json!({}), "list script modules")],
                docs: vec![
                    "script.load".into(),
                    "module.list".into(),
                    "op.script.compile".into(),
                    "op.script.untyped_time".into(),
                ],
                ..CapabilityDesc::new("script.list", Effects::ReadOnly)
            },
            |app, _| Ok(json!({ "scripts": list(app) })),
        )?;
        // The host's clock stays the host's: a script never reads its timings.
        ctx.script_view("script.list", |result| {
            let scripts = result["scripts"].as_array_mut().into_iter().flatten();
            for script in scripts.filter_map(Value::as_object_mut) {
                script.remove("interpreted_ms");
            }
        })?;
        ctx.capability(
            CapabilityDesc {
                title: "Run script".into(),
                summary: "Runs JavaScript against the engine in a fresh context and returns its \
                          value and console lines."
                    .into(),
                description: r#"Refused (`DENIED`) until `eval` of `luna-script::ScriptSettings` on the `luna.script` singleton is 1. `code` is the JavaScript body of a function. Use `return` to give its value. Code runs between frames in a fresh context with the globals of script modules. Native eval runs on V8 and may `await` work that settles within the call. Web eval runs synchronously in the browser's script realm.

It may import `luna` and the contract module of any of the App's modules (enabled, disabled or faulted, so an agent can repair a module's data before enabling it again), named after the module (`import { Transform } from "luna.scene"`), and gets `luna`:

- `luna.registry`: `get(e, C)` (the fields, or undefined), `query(C, ...)` (entities with all of them; none given, every entity), `events(ch, since)`, `blob(e, b)`, `singleton(name)`, `symbol(name)`, `symbolName(id)`, and writes applied at once: `spawn([[C, values], ...])`, `insert(e, C, values)`, `set(e, C, values)` (the given fields of a component the entity has), `remove`, `despawn`, `attach`, `detach`, `setBlob`, `send(ch, record)`.
- `luna.api(table)`: a wrapper over any API table an enabled module provides (its name or a contract module's constant), exclusive entries included: `luna.api("luna.physics.query.v1").raycast({ ... })`.
- `luna.invoke(id, args)`: runs a capability and returns its result. Read-only capabilities of any area the grants open; a mutating or destructive one only when the grants name its area in `invoke` (`"grants": {"invoke": ["physics"]}`; `*` does not count); never `script.eval` itself. `ecs.snapshot.restore` is refused, since it replaces Registry data the grants cannot check.
- `luna.Status`: the error type of a failed host call.

Grants: `grants` (a manifest's `grants`: `registry_write` and `send` by owner module and channel, `invoke` by capability area, `*` for all) intersected with the policy's eval grants, the blob `luna-script::eval_grants`; without `grants`, the policy's. Writes to outputs and managed components are refused as for every module.

Native eval applies `timeout_ms` (default 60,000) and `memory_mb` (default 64) to the V8 call. Browser eval uses the browser's execution limits. The source parsing budget uses `memory_mb` on either target. A reached limit ends the call with `LIMIT`. Writes made before that stay. The result is `{ value, logs }`: `value` is `JSON.stringify` of what the code returned (entities are numbers, BigInts strings, `undefined` null); `logs` holds the first 1,000 `console` lines (`warn: ` and `error: ` lines prefixed). An exception fails the call with its message and the code's line; a thrown `luna.Status` fails it with that status.

Errors: `DENIED`: eval is off, or the code writes, sends or invokes outside its grants; `INVALID`: a syntax error, an import of a module that is not enabled, or bad arguments of a host call; `LIMIT`: a deadline or memory limit was reached; `PANIC`: the code threw an exception."#
                    .into(),
                keywords: vec![
                    "script".into(),
                    "eval".into(),
                    "javascript".into(),
                    "run".into(),
                    "run code".into(),
                    "code".into(),
                    "agent".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "code": { "type": "string", "description": "The body of a JavaScript function. Native eval supports await." },
                        "timeout_ms": { "type": "integer", "minimum": 1, "default": 60_000,
                                        "description": "Native V8 execution deadline in milliseconds." },
                        "memory_mb": { "type": "integer", "minimum": 1, "default": 64,
                                       "description": "Source parsing budget and native V8 heap limit in MiB." },
                        "grants": { "type": "object", "description": "The grants it asks for, within the policy's." },
                    },
                    "required": ["code"],
                }),
                output_schema: Some(json!({
                    "type": "object",
                    "properties": { "value": {}, "logs": { "type": "array", "items": { "type": "string" } } },
                })),
                examples: vec![
                    Example::new(
                        json!({ "code": "return luna.registry.query().length;" }),
                        "count the entities",
                    ),
                    Example::new(
                        json!({ "code": "import { ScriptSettings } from \"luna.script\";\nreturn luna.registry.get(luna.registry.singleton(\"luna.script\"), ScriptSettings);" }),
                        "read a component through a contract module",
                    ),
                    Example::new(
                        json!({ "code": "import { ScriptSettings } from \"luna.script\";\nconst e = luna.registry.spawn([[ScriptSettings, { trust: 1 }]]);\nconsole.log(\"spawned\", e);\nreturn luna.registry.get(e, ScriptSettings);" }),
                        "spawn an entity and read it back",
                    ),
                ],
                docs: vec!["script.describe".into(), "op.script.agent".into()],
                ..CapabilityDesc::new(eval::ID, Effects::Destructive)
            },
            eval::run,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Describe script API".into(),
                summary: "Returns the TypeScript declarations of a module, API table, component \
                          or channel for script.eval, or of `luna` itself."
                    .into(),
                description: r#"Give one of `module` (the contract module of an enabled module: its components, channels and API tables), `api` (one table by name), `component` or `channel` (by full name). The result's `declarations` is TypeScript, the reference for names and types, headed by how `script.eval` code (JavaScript) imports the item; `docs` lists each declared item's doc entry id, summary and `eval` examples. With no argument it returns `luna.d.ts`, the declarations of the `luna` module, whose `EvalLuna` is what `script.eval` code gets as `luna`. For a script module loaded with a library, `functions` lists each of its functions with `key`, `at` (file:line:column), `form` (`compiled`, `interpreted` or `stale`), `reason` and `detail`. An interpreted function's `reason` is why the build left it so (`construct`, `unsound`, `polymorphic`, `untyped_result`, `capture` or `parallel_cell`) and its `detail` says what in it (`captures 'names', an array`); a function added since the library was built, and a stale one, have a null `reason` and a `detail` that says so. Errors: `NOT_FOUND`: no enabled module has the named module, table, component or channel; `INVALID`: more than one of `module`, `api`, `component` and `channel` is given."#
                    .into(),
                keywords: vec![
                    "script".into(),
                    "typescript".into(),
                    "declarations".into(),
                    "types".into(),
                    "api".into(),
                    "d.ts".into(),
                    "signature".into(),
                    "script api".into(),
                ],
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "module": { "type": "string" },
                        "api": { "type": "string" },
                        "component": { "type": "string" },
                        "channel": { "type": "string" },
                    },
                }),
                idempotent: true,
                examples: vec![
                    Example::new(json!({}), "the luna runtime"),
                    Example::new(
                        json!({ "module": MODULE }),
                        "the script host's contract module",
                    ),
                    Example::new(
                        json!({ "component": "luna-script::ScriptSettings" }),
                        "one component",
                    ),
                ],
                docs: vec!["script.eval".into(), "op.script.agent".into()],
                ..CapabilityDesc::new("script.describe", Effects::ReadOnly)
            },
            describe::describe,
        )?;
        Ok(())
    }
}

/// The script host's settings, the defaults while it has none.
pub fn settings(registry: &Registry) -> ScriptSettings {
    let e = registry.find_singleton(MODULE);
    e.and_then(|e| registry.get::<ScriptSettings>(e).copied())
        .unwrap_or_default()
}

/// Adds the script module whose manifest (`luna.module`) is at `path` and enables it.
/// Returns its name. Its entry file is the one the manifest's `script` names, relative to it.
/// `luna.script` must be enabled.
pub fn load(app: &mut App, path: impl AsRef<Path>) -> Result<String, ModuleError> {
    let path = path.as_ref();
    if path.file_name().is_none_or(|name| name != "luna.module") {
        return Err(ModuleError::Failed(format!(
            "{}: a script module's manifest is named luna.module",
            path.display()
        )));
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| ModuleError::Failed(format!("cannot read {}: {e}", path.display())))?;
    let mut manifest = ModuleManifest::from_text(&text, &app.tags())
        .map_err(|e| ModuleError::Failed(format!("{}:{e}", path.display())))?;
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    if let Some(docs) = &manifest.docs {
        manifest.docs = Some(dir.join(docs).display().to_string());
    }
    let entry =
        entry(&manifest).map_err(|e| ModuleError::Failed(format!("{}: {e}", path.display())))?;
    add(app, manifest, Source::Dir(dir), entry)
}

/// Adds a script module from its JSON manifest and every file by path relative to the module's
/// directory, the one its `script` names among them. Used when the module's files come from
/// memory, such as in the web build. The module has no docs directory.
pub fn load_files<'a>(
    app: &mut App,
    manifest: &str,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, ModuleError> {
    let mut manifest =
        ModuleManifest::from_json(manifest, &app.tags()).map_err(ModuleError::Failed)?;
    manifest.docs = None;
    let entry = entry(&manifest).map_err(ModuleError::Failed)?;
    let files: BTreeMap<String, String> = files
        .into_iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    add(app, manifest, Source::Files(Arc::new(files)), entry)
}

/// The entry file a script module's manifest names, relative to its directory.
fn entry(manifest: &ModuleManifest) -> Result<String, String> {
    let script = manifest.script.as_deref().ok_or_else(|| {
        format!(
            "the manifest of `{}` names no `script`, the entry file of a script module",
            manifest.name
        )
    })?;
    luna_data::within(script).ok_or_else(|| {
        format!(
            "`script = {script:?}` names a file outside the module's directory, where its entry must be"
        )
    })
}

fn add(
    app: &mut App,
    mut manifest: ModuleManifest,
    source: Source,
    entry: String,
) -> Result<String, ModuleError> {
    manifest.build = Build::Script;
    manifest
        .requires
        .insert(MODULE.into(), format!("^{}", env!("CARGO_PKG_VERSION")));
    let sandboxed = settings(&app.registry).trust == TRUST_NONE;
    if sandboxed {
        manifest.grants.modules = false;
        manifest.grants.io_write = false;
    }
    let backend = backend::choose(sandboxed)?;
    let name = manifest.name.clone();
    app.add_module(ScriptModule::new(
        manifest, source, entry, sandboxed, backend,
    ))?;
    Ok(name)
}

/// Keeps `status` as module `module`'s entry in the `luna.script` singleton's blob.
pub(crate) fn record(registry: &mut Registry, module: &str, status: Value) {
    let (Some(host), Some(blob)) = (registry.find_singleton(MODULE), registry.blob_id(SCRIPTS))
    else {
        return;
    };
    let old = registry
        .blob(host, blob)
        .and_then(|b| serde_json::from_slice(b).ok());
    let mut all: serde_json::Map<String, Value> = old.unwrap_or_default();
    all.insert(module.to_string(), status);
    let bytes = serde_json::to_vec(&all).expect("JSON serializes");
    registry.set_blob(host, blob, bytes);
}

/// Makes `why` the error `script.list` shows of module `module`, whatever else it shows.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn record_error(registry: &mut Registry, module: &str, why: String) {
    let known = registry
        .find_singleton(MODULE)
        .zip(registry.blob_id(SCRIPTS));
    let blob = known.and_then(|(e, b)| registry.blob(e, b));
    let all: Option<Value> = blob.and_then(|b| serde_json::from_slice(b).ok());
    let mut status = all.map_or(Value::Null, |a| a[module].clone());
    if status.is_object() {
        status["error"] = Value::String(why);
        record(registry, module, status);
    }
}

#[cfg(feature = "module")]
fn list(app: &App) -> Vec<Value> {
    let w = &app.registry;
    let known = w.find_singleton(MODULE).zip(w.blob_id(SCRIPTS));
    let blob = known.and_then(|(e, b)| w.blob(e, b));
    let all: serde_json::Map<String, Value> = blob
        .and_then(|b| serde_json::from_slice(b).ok())
        .unwrap_or_default();
    let scripts = app.modules().into_iter();
    let scripts = scripts.filter(|m| m.manifest.build == Build::Script);
    scripts
        .map(|m| {
            let mut v = all.get(&m.manifest.name).cloned().unwrap_or(json!({}));
            if let Some(o) = v.as_object_mut() {
                // `script.describe` of the module gives them.
                o.remove("functions");
                // What belongs to this process, and what changed since the module loaded, is
                // read from its library.
                let live = library::live(w.id(), &m.manifest.name);
                let shadow = live.as_ref().and_then(|l| l.shadow.as_ref());
                o.extend(shadow.map(|s| ("shadow".to_string(), json!(s))));
                let missed = live.and_then(|l| l.mismatches());
                o.extend(missed.map(|m| ("capture_mismatches".to_string(), m)));
            }
            v["name"] = json!(m.manifest.name);
            v["state"] = json!(format!("{:?}", m.state).to_lowercase());
            v["interpreted_ms"] = json!(timing::median(w, &m.manifest.name));
            v
        })
        .collect()
}
