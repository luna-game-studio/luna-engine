//! `luna.script`: the script host. It adds TypeScript and JavaScript script modules as child
//! modules that require it; each registers its components, channels, systems and capabilities
//! through the `luna` runtime, trusted or sandboxed (fuel, memory and stack limits) as the App's
//! policy in `ScriptSettings` says: sandboxed ones on QuickJS-NG, trusted ones on the browser's JS
//! engine in the web build, on V8 natively when the feature `v8` is on, else on QuickJS-NG.
//! TypeScript is transformed by oxc;
//! scripts import other modules' data and API tables through generated contract modules, and
//! [`declarations`] gives editors the TypeScript declarations of both. Agents run code against
//! the engine with `script.eval` and read the declarations with `script.describe`.

// The contract-only build compiles the module's code without its `Module` impl.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod backend;
mod contract;
mod describe;
mod dts;
// Only the browser backend runs modules as functions.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod esm;
mod eval;
mod host;
mod inline;
mod library;
mod module;
mod quickjs;
mod raw;
mod replica;
mod source;
pub mod testing;
mod transform;
#[cfg(all(feature = "v8", not(target_arch = "wasm32")))]
mod v8;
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
pub use dts::{LUNA_D_TS, contract_declarations, declarations};
pub use library::{LIBRARIES, Library, add_library};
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
    pub struct ScriptSettings {
        pub trust: u32,
        pub eval: u32,
    }
}

impl Default for ScriptSettings {
    fn default() -> Self {
        ScriptSettings {
            trust: TRUST_OWN,
            eval: 0,
        }
    }
}

/// The clock QuickJS-NG compiled for wasm32 imports from the page. Script modules have no clock
/// (their `Date` and `performance` are removed), so the engine module answers it with 0 and
/// the page needs no import for it.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
extern "C" fn __rquickjs_host_now_us() -> f64 {
    0.0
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
        let registry = ctx.registry();
        registry.register::<ScriptSettings>();
        registry.register_blob(SCRIPTS);
        registry.register_blob(EVAL_GRANTS);
        registry.register_blob(LIBRARIES);
        if registry.get::<ScriptSettings>(e).is_none() {
            registry.insert(e, (ScriptSettings::default(),));
        }
        ctx.capability(
            CapabilityDesc {
                title: "Load script module".into(),
                summary: "Adds the script module whose manifest is `path` and enables it.".into(),
                description: r#"`path` is the module's `.luna` manifest (kind `module`); the entry file is its stem with `.ts` (or `.js`) beside it. TypeScript is transformed to JavaScript when the module loads and never type-checked; errors name positions in the TypeScript. Imports are `luna`, relative paths inside the module's directory (`.ts` and `.js` files import each other), and the contract modules of the modules it requires (a `[requires]` section, or a provider of an API table in `uses.apis`), named after them: `import { Transform } from "luna.scene"` gives the handles of that module's components and channels and its API tables. The module requires `luna.script`, so disabling the host suspends it. A module that fails to load stays registered and disabled, and `script.list` shows the error with its file, line and column. It runs on V8 when built with it and trusted, else on QuickJS-NG, and is sandboxed when `ScriptSettings.trust` is 1. Errors: `NOT_FOUND`: `luna.script` is not enabled; `FAILED`: the files do not read or the module fails to load."#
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
                          file, last error and form (compiled or interpreted)."
                    .into(),
                description: r#"Each item: `name`, `state` (enabled, disabled, faulted, suspended), `entry`, `backend` (`quickjs`; for a trusted module `v8` in a native build with the feature `v8`, `browser` in the web build), `trust` (`own` or `none`), `error`: why the last load failed or why the module faulted, with the script's file, line, column and stack, or null, `form` (`compiled` when its library linked a function, else `interpreted`) and `library` (the library's path, or the module's name for a library linked into the binary; null without one). With a library it also gives `shadow` (the copy opened), `build`, how many functions are `compiled`, `interpreted` and `stale` (compiled, but edited since), and `library_error`: why the library links nothing (a sandboxing App, another module's library, a layout that changed)."#
                    .into(),
                keywords: vec!["script".into(), "error".into(), "fault".into()],
                idempotent: true,
                examples: vec![Example::new(json!({}), "list script modules")],
                docs: vec!["script.load".into(), "module.list".into()],
                ..CapabilityDesc::new("script.list", Effects::ReadOnly)
            },
            |app, _| Ok(json!({ "scripts": list(app) })),
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Run script".into(),
                summary: "Runs TypeScript against the engine now, sandboxed, and returns its \
                          value and console lines."
                    .into(),
                description: r#"Refused (`DENIED`) until `eval` of `luna-script::ScriptSettings` on the `luna.script` singleton is 1. `code` is the body of an async function: `return` gives the value and `await` works within the call. It runs between frames on QuickJS-NG in a fresh context, natively and in the browser alike, with the globals of script modules (no `Date`, `Math.random` or `eval`).

It may import `luna` and the contract module of any of the App's modules (enabled, disabled or faulted, so an agent can repair a module's data before enabling it again), named after the module (`import { Transform } from "luna.scene"`), and gets `luna`:

- `luna.registry`: `get(e, C)` (the fields, or undefined), `query(C, ...)` (entities with all of them; none given, every entity), `events(ch, since)`, `blob(e, b)`, `singleton(name)`, `symbol(name)`, `symbolName(id)`, and writes applied at once: `spawn([[C, values], ...])`, `insert(e, C, values)`, `set(e, C, values)` (the given fields of a component the entity has), `remove`, `despawn`, `attach`, `detach`, `setBlob`, `send(ch, record)`.
- `luna.api(table)`: a wrapper over any API table an enabled module provides (its name or a contract module's constant), exclusive entries included: `luna.api("luna.physics.query.v1").raycast({ ... })`.
- `luna.invoke(id, args)`: runs a capability and returns its result. Read-only capabilities of any area the grants open; a mutating or destructive one only when the grants name its area in `invoke` (`"grants": {"invoke": ["physics"]}`; `*` does not count); never `script.eval` itself. `ecs.snapshot.restore` is refused, since it replaces Registry data the grants cannot check.
- `luna.Status`: the error type of a failed host call.

Grants: `grants` (a manifest's `grants`: `registry_write` and `send` by owner module and channel, `invoke` by capability area, `*` for all) intersected with the policy's eval grants, the blob `luna-script::eval_grants`; without `grants`, the policy's. Writes to outputs and managed components are refused as for every module.

Limits: `fuel` interpreter checkpoints (default 50,000,000) and `memory_mb` (default 64); out of either it ends with `LIMIT`, and writes made before stay. The result is `{ value, logs }`: `value` is `JSON.stringify` of what the code returned (entities are numbers, BigInts strings, `undefined` null); `logs` holds the first 1,000 `console` lines (`warn: ` and `error: ` lines prefixed). An exception fails the call with its message and the code's line; a thrown `luna.Status` fails it with that status.

Errors: `DENIED`: eval is off, or the code writes, sends or invokes outside its grants; `INVALID`: a syntax error, an import of a module that is not enabled, or bad arguments of a host call; `LIMIT`: it ran out of fuel or memory; `PANIC`: the code threw an exception."#
                    .into(),
                keywords: vec![
                    "script".into(),
                    "eval".into(),
                    "typescript".into(),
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
                        "lang": { "type": "string", "enum": ["ts", "js"], "default": "ts",
                                  "description": "`ts` (default) or `js`." },
                        "fuel": { "type": "integer", "minimum": 1, "default": 50_000_000,
                                  "description": "Interpreter checkpoints it may spend." },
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
            eval::run,
        )?;
        ctx.capability(
            CapabilityDesc {
                title: "Describe script API".into(),
                summary: "Returns the TypeScript declarations of a module, API table, component \
                          or channel for script.eval, or of `luna` itself."
                    .into(),
                description: r#"Give one of `module` (the contract module of an enabled module: its components, channels and API tables), `api` (one table by name), `component` or `channel` (by full name). The result's `declarations` is TypeScript, headed by how `script.eval` code imports the item; `docs` lists each declared item's doc entry id, summary and `eval` examples. With no argument it returns `luna.d.ts`, the declarations of the `luna` module, whose `EvalLuna` is what `script.eval` code gets as `luna`. For a script module loaded with a library, `functions` lists each of its functions with `key`, `at` (file:line:column), `form` (`compiled`, `interpreted` or `stale`) and `reason`. Errors: `NOT_FOUND`: no enabled module has the named module, table, component or channel; `INVALID`: more than one of `module`, `api`, `component` and `channel` is given."#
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

/// Adds the script module whose manifest is `path` (its entry file is the manifest's stem with
/// `.ts`, or else `.js`, beside it) and enables it; returns its name. `luna.script` must be
/// enabled.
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
    let ts = format!("{stem}.ts");
    let entry = if dir.join(&ts).is_file() {
        ts
    } else {
        format!("{stem}.js")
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
            // `script.describe` of the module gives them.
            if let Some(o) = v.as_object_mut() {
                o.remove("functions");
            }
            v["name"] = json!(m.manifest.name);
            v["state"] = json!(format!("{:?}", m.state).to_lowercase());
            v
        })
        .collect()
}
