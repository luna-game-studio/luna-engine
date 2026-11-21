//! `luna.script`: the script host. It adds JavaScript script modules as child modules that
//! require it; each registers its components, channels, systems and capabilities
//! through the `luna` runtime, trusted or sandboxed (fuel, memory and stack limits) as the App's
//! policy in `ScriptSettings` says: sandboxed ones on `luna-js`, trusted ones on the browser's
//! JS engine in the web build, else on `luna-js`.
//! It reads JavaScript only, with `luna-js`'s parser; an author's TypeScript is compiled by the
//! author's tool, and its source map names the TypeScript's positions. Scripts import other
//! modules' data and API tables through generated contract modules, and [`declarations`]
//! gives editors the TypeScript declarations of both. Agents run code against
//! the engine with `script.eval` and read the declarations with `script.describe`.
//!
//! The typed tier is the feature `jit`. `cargo test -p luna-script` tests the build without
//! it; `cargo test -p luna-script --features jit` runs the tier's tests, as the workspace's
//! test runs do (`luna-tsc` turns the feature on).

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
mod luna;
mod module;
mod raw;
mod replica;
mod source;
mod sourcemap;
pub mod testing;
#[cfg(feature = "jit")]
mod tier;
mod timing;
mod transform;
#[cfg(all(feature = "v8", not(target_arch = "wasm32")))]
mod v8;
#[cfg(not(target_arch = "wasm32"))]
mod watch;
#[cfg(target_arch = "wasm32")]
mod web;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luna_app::{App, Build, ModuleError, ModuleManifest, Requirement};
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
pub use library::{Form, LIBRARIES, Library, add_library, set_form, set_jit};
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

/// The build decides whether trusted script modules use the typed tier: builds with debug
/// assertions do.
pub const JIT_BY_BUILD: u32 = 0;
/// Trusted script modules use the typed tier, in a build that carries it.
pub const JIT_ON: u32 = 1;
/// No script module uses the typed tier.
pub const JIT_OFF: u32 = 2;

luna_ecs::component! {
    /// How `luna.script` runs script modules, on its singleton: `trust` is [`TRUST_OWN`] or
    /// [`TRUST_NONE`], read when a script module is added; `eval` is 0 (off) or 1; `jit` is
    /// [`JIT_BY_BUILD`], [`JIT_ON`] or [`JIT_OFF`], read when a script module loads;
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
            jit: JIT_BY_BUILD,
            watch_ms: 0,
        }
    }
}

/// The static module `luna.script`.
pub struct ScriptHost;

#[cfg(feature = "module")]
impl Module for ScriptHost {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION"))
            .contract_components(&["ScriptSettings"])
            .contract_blobs(&[SCRIPTS, EVAL_GRANTS, LIBRARIES])
            .docs_dir("crates/luna-script/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-script/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let e = ctx.singleton();
        let later = Arc::new(Later::default());
        LATERS.set(ctx.registry(), &later);
        let timings = Arc::new(timing::Timings::default());
        timing::serve(ctx.registry(), &timings);
        let desc = luna_ecs::SystemDesc::new("luna.script.timing", luna_ecs::Stage::Last);
        ctx.system(desc, move |_, _: &mut luna_ecs::QueryState<()>| {
            timing::end_frame(&timings)
        })?;
        let intl = Arc::new(IntlData::default());
        INTL_DATA.set(ctx.registry(), &intl);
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
            let min_stack = std::env::var("RUST_MIN_STACK").ok();
            if let Some(why) = luna::stack_warning(min_stack.as_deref()) {
                eprintln!("luna.script: {why}");
            }
            let watch = Arc::new(std::sync::Mutex::new(watch::Watch::default()));
            watch::serve(ctx.registry(), &watch);
            let desc = luna_ecs::SystemDesc {
                exclusive: true,
                ..luna_ecs::SystemDesc::new(watch::WATCH, luna_ecs::Stage::Last)
            };
            ctx.system(desc, move |registry, _: &mut luna_ecs::QueryState<()>| {
                recorded(registry, &later);
                watch::poll(registry, &watch)
            })?;
        }
        // Nothing is watched there; a typed-tier compile that failed is still recorded.
        #[cfg(all(target_arch = "wasm32", feature = "jit"))]
        {
            let desc = luna_ecs::SystemDesc {
                exclusive: true,
                ..luna_ecs::SystemDesc::new("luna.script.tier", luna_ecs::Stage::Last)
            };
            ctx.system(desc, move |registry, _: &mut luna_ecs::QueryState<()>| {
                recorded(registry, &later)
            })?;
        }
        ctx.capability(
            CapabilityDesc {
                title: "Load script module".into(),
                summary: "Adds the script module whose manifest is `path` and enables it.".into(),
                description: r#"`path` is the module's `.luna` manifest (kind `module`); the entry file is the one its `script` key names, a path inside the module's directory (the manifest refuses one outside it), else its stem with `.js` beside it. luna loads JavaScript only: a `.ts` file is a load error that says to compile it with the author's tool (tsc, esbuild, swc, …). A `.js` file runs as written, and when a tool built it and left its source map (a `//# sourceMappingURL=` comment naming a file beside it, or an inline `data:` URL), errors name positions in the file the tool built it from. Imports are `luna`, relative paths inside the module's directory (the path as written, or with `.js` added), and the contract modules of the modules it requires (a `[requires]` section, or a provider of an API table in `uses.apis`), named after them: `import { Transform } from "luna.scene"` gives the handles of that module's components and channels and its API tables. The module requires `luna.script`, so disabling the host suspends it. A module that fails to load stays registered and disabled, and `script.list` shows the error with its file, line and column. It runs on luna-js, or trusted in the web build on the browser's JS engine, and is sandboxed when `ScriptSettings.trust` is 1. Errors: `NOT_FOUND`: `luna.script` is not enabled; `FAILED`: the files do not read or the module fails to load."#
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
                    json!({ "path": "examples/orbit/orbit.luna" }),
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
                          file, last error and form (compiled, jit or interpreted)."
                    .into(),
                description: r#"Each item: `name`, `state` (enabled, disabled, faulted, suspended), `entry`, `backend` (`luna`; `browser` for a trusted module in the web build), `trust` (`own` or `none`), `error`: why the last load failed or why the module faulted, with the script's file, line, column and stack, or null, `form` (`compiled` when its library linked a function, else `jit` when the typed tier compiles one, else `interpreted`) and `library` (the library's path, or the module's name for a library linked into the binary; null without one). With a library it also gives `shadow` (the copy of the library file the module runs with, while it runs with code from it), `build`, how many functions are `compiled`, `interpreted` and `stale` (compiled by a library that was built from other files than the module's: any edit of any file makes every function of the library stale until it is built again), and `library_error`: why the library links nothing (a sandboxing App, another module's library, a layout that changed, a stale library, a CPU level this CPU lacks). A module the App names a library for that this build does not have gives `library_error` with `library` null. `capture_mismatches` is there when calls of a compiled helper ran its interpreted body because its captures could not be read or were not of the types it was compiled for: per helper its `key`, the `calls` and the last `reason`. `enum_errors` is there when an enum's object was not the constants the library holds for it once the module's files had run: its readers run interpreted. `source_map_error` is there when the source map a `.js` file names (a `//# sourceMappingURL=` comment: a file beside it, or an inline `data:` URL) could not be read or does not parse: the map is ignored, and positions in that file are the JavaScript's. A module that uses the typed tier gives how many functions are `jit` (compiled in memory at load; they run interpreted until their code lands at a frame boundary) and `interpreted`, and `jit_error`: why the typed tier compiles nothing, or why its code did not arrive (the functions it counted are then counted as interpreted). `interpreted_ms` is the median, over the module's last 120 frames, of the milliseconds a frame spends in its interpreted code (less what that code spends in compiled or typed-tier functions it calls, plus what compiled code spends calling back into it), timed by the host; 0 before a frame ends, null for a sandboxed module, and left out of what a script gets from `script.list` and of the copy of a queued `script.list`'s result on the `InvokeResult` channel (an agent's reply through the agent link has it). See `op.script.untyped_time`."#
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
                summary: "Runs JavaScript against the engine now, sandboxed, and returns its \
                          value and console lines."
                    .into(),
                description: r#"Refused (`DENIED`) until `eval` of `luna-script::ScriptSettings` on the `luna.script` singleton is 1. `code` is JavaScript, the body of an async function: `return` gives the value and `await` works within the call. It runs between frames on luna-js in a fresh context, natively and in the browser alike, with the globals of script modules (no `Date`, `Math.random` or `eval`).

It may import `luna` and the contract module of any of the App's modules (enabled, disabled or faulted, so an agent can repair a module's data before enabling it again), named after the module (`import { Transform } from "luna.scene"`), and gets `luna`:

- `luna.registry`: `get(e, C)` (the fields, or undefined), `query(C, ...)` (entities with all of them; none given, every entity), `events(ch, since)`, `blob(e, b)`, `singleton(name)`, `symbol(name)`, `symbolName(id)`, and writes applied at once: `spawn([[C, values], ...])`, `insert(e, C, values)`, `set(e, C, values)` (the given fields of a component the entity has), `remove`, `despawn`, `attach`, `detach`, `setBlob`, `send(ch, record)`.
- `luna.api(table)`: a wrapper over any API table an enabled module provides (its name or a contract module's constant), exclusive entries included: `luna.api("luna.physics.query.v1").raycast({ ... })`.
- `luna.invoke(id, args)`: runs a capability and returns its result. Read-only capabilities of any area the grants open; a mutating or destructive one only when the grants name its area in `invoke` (`"grants": {"invoke": ["physics"]}`; `*` does not count); never `script.eval` itself. `ecs.snapshot.restore` is refused, since it replaces Registry data the grants cannot check.
- `luna.Status`: the error type of a failed host call.

Grants: `grants` (a manifest's `grants`: `registry_write` and `send` by owner module and channel, `invoke` by capability area, `*` for all) intersected with the policy's eval grants, the blob `luna-script::eval_grants`; without `grants`, the policy's. Writes to outputs and managed components are refused as for every module.

Limits: `fuel` units of `luna-js`'s fuel (default 50,000,000) and `memory_mb` (default 64); out of either it ends with `LIMIT`, and writes made before stay. The result is `{ value, logs }`: `value` is `JSON.stringify` of what the code returned (entities are numbers, BigInts strings, `undefined` null); `logs` holds the first 1,000 `console` lines (`warn: ` and `error: ` lines prefixed). An exception fails the call with its message and the code's line; a thrown `luna.Status` fails it with that status.

Errors: `DENIED`: eval is off, or the code writes, sends or invokes outside its grants; `INVALID`: a syntax error, an import of a module that is not enabled, or bad arguments of a host call; `LIMIT`: it ran out of fuel or memory; `PANIC`: the code threw an exception."#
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
                        "code": { "type": "string", "description": "The body of an async function." },
                        "fuel": { "type": "integer", "minimum": 1, "default": 50_000_000,
                                  "description": "Units of `luna-js`'s fuel it may spend." },
                        "memory_mb": { "type": "integer", "minimum": 1, "default": 64,
                                       "description": "Its heap limit." },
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
            // The capability holds the App's Intl data for as long as the module is loaded.
            move |app, args| {
                let _ = &intl;
                eval::run(app, args)
            },
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Describe script API".into(),
                summary: "Returns the TypeScript declarations of a module, API table, component \
                          or channel for script.eval, or of `luna` itself."
                    .into(),
                description: r#"Give one of `module` (the contract module of an enabled module: its components, channels and API tables), `api` (one table by name), `component` or `channel` (by full name). The result's `declarations` is TypeScript, the reference for names and types, headed by how `script.eval` code (JavaScript) imports the item; `docs` lists each declared item's doc entry id, summary and `eval` examples. With no argument it returns `luna.d.ts`, the declarations of the `luna` module, whose `EvalLuna` is what `script.eval` code gets as `luna`. For a script module loaded with a library or through the typed tier, `functions` lists each of its functions with `key`, `at` (file:line:column), `form` (`compiled`, `jit`, `interpreted` or `stale`), `reason` and `detail`. An interpreted function's `reason` is why the build left it so (`construct`, `unsound`, `polymorphic`, `untyped_result`, `capture` or `parallel_cell`) and its `detail` says what in it (`captures 'names', an array`); a function added since the library was built, and a stale one, have a null `reason` and a `detail` that says so. Errors: `NOT_FOUND`: no enabled module has the named module, table, component or channel; `INVALID`: more than one of `module`, `api`, `component` and `channel` is given."#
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

/// The Intl data the project's packs hold for a web build's languages, which its scripts'
/// `luna-js` runtimes read in place of the compiled data; `None` without it, or when it does
/// not read. Read once for the file where it is: every runtime shares it.
pub fn intl_data(registry: &Registry) -> Option<Arc<luna_js::intl::Data>> {
    let source = luna_scene::project_file_source(registry, luna_scene::INTL_DATA)?;
    let cache = INTL_DATA.get(registry);
    let mut cached = cache.as_ref().map(|cache| {
        cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    if let Some(Some((from, data))) = cached.as_deref()
        && *from == source
    {
        return data.clone();
    }
    let files = luna_scene::project_files(registry, "intl/");
    let (_, bytes) = files
        .into_iter()
        .find(|(p, _)| p == luna_scene::INTL_DATA)?;
    let data = match luna_js::intl::Data::from_blob(bytes) {
        Ok(data) => Some(Arc::new(data)),
        Err(why) => {
            eprintln!("luna.script: {}: {why}", luna_scene::INTL_DATA);
            None
        }
    };
    if let Some(cached) = cached.as_deref_mut() {
        *cached = Some((source, data.clone()));
    }
    data
}

/// The Intl data an App's scripts read, and where it was read from.
type IntlData =
    std::sync::Mutex<Option<(luna_scene::FileSource, Option<Arc<luna_js::intl::Data>>)>>;

/// The Intl data of each App's script host, found from its Registry.
static INTL_DATA: luna_app::ModuleCache<IntlData> = luna_app::ModuleCache::new();

/// The script host's settings, the defaults while it has none.
pub fn settings(registry: &Registry) -> ScriptSettings {
    let e = registry.find_singleton(MODULE);
    e.and_then(|e| registry.get::<ScriptSettings>(e).copied())
        .unwrap_or_default()
}

/// Adds the script module whose manifest is `path` (its entry file is the manifest's `script`,
/// or the manifest's stem with `.js` beside it) and enables it; returns its name.
/// `luna.script` must be enabled.
pub fn load(app: &mut App, path: impl AsRef<Path>) -> Result<String, ModuleError> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)
        .map_err(|e| ModuleError::Failed(format!("cannot read {}: {e}", path.display())))?;
    let mut manifest = ModuleManifest::from_text(&text, &app.tags())
        .map_err(|e| ModuleError::Failed(format!("{}: {e}", path.display())))?;
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    if let Some(docs) = &manifest.docs {
        manifest.docs = Some(dir.join(docs).display().to_string());
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let entry = manifest.script_entry(&stem).map_err(ModuleError::Failed)?;
    // A TypeScript entry alone is named, so the load says to compile it.
    let ts = format!("{stem}.ts");
    let lone_ts = manifest.script.is_none() && !dir.join(&entry).is_file();
    let entry = match lone_ts && dir.join(&ts).is_file() {
        true => ts,
        false => entry,
    };
    add(app, manifest, Source::Dir(dir), entry)
}

/// Adds a script module from text: its manifest, its entry file's path and every file by path
/// relative to the module's directory. For builds without files to read, such as the web
/// build; the module has no docs.
pub fn load_files<'a>(
    app: &mut App,
    manifest: &str,
    entry: &str,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, ModuleError> {
    let mut manifest =
        ModuleManifest::from_text(manifest, &app.tags()).map_err(ModuleError::Failed)?;
    manifest.docs = None;
    let files: BTreeMap<String, String> = files
        .into_iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    add(app, manifest, Source::Files(Arc::new(files)), entry.into())
}

fn add(
    app: &mut App,
    mut manifest: ModuleManifest,
    source: Source,
    entry: String,
) -> Result<String, ModuleError> {
    manifest.build = Build::Script;
    manifest.requires.push(Requirement {
        name: MODULE.into(),
        version: format!("^{}", env!("CARGO_PKG_VERSION")),
    });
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

/// Statuses of an App's script modules that changed at a frame's start, where no Registry is
/// at hand: the host's system keeps them at the frame's end ([`recorded`]).
pub(crate) type Later = std::sync::Mutex<Vec<(String, Value)>>;

/// The statuses kept for the frame's end of each App's script host, found from its Registry.
static LATERS: luna_app::ModuleCache<Later> = luna_app::ModuleCache::new();

/// The queue of statuses kept for the frame's end of `registry`'s App.
pub(crate) fn later(registry: &Registry) -> Option<Arc<Later>> {
    LATERS.get(registry)
}

/// Keeps the statuses queued in `later`, each under the error its module shows now.
#[cfg_attr(
    not(any(not(target_arch = "wasm32"), feature = "jit")),
    allow(dead_code)
)]
fn recorded(registry: &mut Registry, later: &Later) {
    let queued = std::mem::take(&mut *later.lock().unwrap());
    for (module, mut status) in queued {
        let known = registry
            .find_singleton(MODULE)
            .zip(registry.blob_id(SCRIPTS));
        let blob = known.and_then(|(e, b)| registry.blob(e, b));
        let all: Option<Value> = blob.and_then(|b| serde_json::from_slice(b).ok());
        if let Some(old) = all.filter(|a| a[&module].is_object()) {
            status["error"] = old[&module]["error"].clone();
            record(registry, &module, status);
        }
    }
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

#[cfg(all(test, feature = "module", not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The status `registry`'s App lists of script module `module`.
    fn status(registry: &Registry, module: &str) -> Value {
        let known = registry
            .find_singleton(MODULE)
            .zip(registry.blob_id(SCRIPTS));
        let blob = known.and_then(|(e, b)| registry.blob(e, b)).unwrap();
        serde_json::from_slice::<Value>(blob).unwrap()[module].clone()
    }

    #[test]
    fn a_status_a_frame_s_start_changes_is_kept_by_its_own_app_only() {
        let app = || {
            let mut app = App::new();
            app.add_module(ScriptHost).unwrap();
            record(&mut app.registry, "t.same", json!({ "error": "" }));
            app
        };
        let (mut a, mut b) = (app(), app());
        let changed = json!({ "jit_error": "refused", "error": "" });
        later(&a.registry)
            .unwrap()
            .lock()
            .unwrap()
            .push(("t.same".into(), changed.clone()));
        b.update();
        assert_eq!(status(&b.registry, "t.same"), json!({ "error": "" }));
        a.update();
        assert_eq!(status(&a.registry, "t.same"), changed);
    }
}
