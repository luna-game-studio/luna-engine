//! `luna.script`: the script host. It adds TypeScript and JavaScript script modules as child
//! modules that require it; each registers its components, channels, systems and capabilities
//! through the `luna` runtime, trusted or sandboxed (fuel, memory and stack limits) as the App's
//! policy in `ScriptSettings` says: sandboxed ones on QuickJS-NG, trusted ones on V8 when the
//! feature `v8` is on, else on QuickJS-NG. TypeScript is transformed by oxc;
//! scripts import other modules' data and API tables through generated contract modules, and
//! [`declarations`] gives editors the TypeScript declarations of both.

mod backend;
mod contract;
mod dts;
mod host;
mod module;
mod quickjs;
mod raw;
mod source;
pub mod testing;
mod transform;
#[cfg(all(feature = "v8", not(target_arch = "wasm32")))]
mod v8;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luna_app::{App, Build, ModuleError, ModuleManifest, Requirement};
#[cfg(feature = "module")]
use luna_app::{CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleState};
use luna_ecs::World;
use serde_json::Value;
#[cfg(feature = "module")]
use serde_json::json;

pub use backend::Backend;
pub use dts::{LUNA_D_TS, contract_declarations, declarations};
pub use module::ScriptModule;
use source::Source;
pub use transform::{Transformed, transform};

/// The script host's module name.
pub const MODULE: &str = "luna.script";
/// The blob on the `luna.script` singleton that holds each script module's entry, backend,
/// trust and last error, as a JSON object by module name.
pub const SCRIPTS: &str = "luna-script::scripts";

/// Script modules are trusted, as a game's own scripts are: no limits.
pub const TRUST_OWN: u32 = 0;
/// Every script module is sandboxed: its `[limits]` apply, and it gets neither the `modules`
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
            .contract_blobs(&[SCRIPTS])
            .docs_dir("crates/luna-script/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-script/docs/script.toml",
            include_str!("../docs/script.toml"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let e = ctx.singleton();
        let world = ctx.world();
        world.register::<ScriptSettings>();
        world.register_blob(SCRIPTS);
        if world.get::<ScriptSettings>(e).is_none() {
            world.insert(e, (ScriptSettings::default(),));
        }
        ctx.capability(
            CapabilityDesc {
                title: "Load script module".into(),
                summary: "Adds the script module whose manifest is `path` and enables it.".into(),
                description: "`path` is the module's `.toml` manifest; the entry file is its stem \
                              with `.ts` (or `.js`) beside it. The module requires `luna.script`, \
                              runs on V8 when built with it and trusted, else on QuickJS-NG, and \
                              is sandboxed when `ScriptSettings.trust` is \
                              1. A module that fails to load stays registered and disabled; \
                              `script.list` shows why."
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
                    json!({ "path": "examples/counter/counter.toml" }),
                    "load the example counter script",
                )],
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
                          file and last error."
                    .into(),
                keywords: vec!["script".into(), "error".into(), "fault".into()],
                idempotent: true,
                examples: vec![Example::new(json!({}), "list script modules")],
                ..CapabilityDesc::new("script.list", Effects::ReadOnly)
            },
            |app, _| Ok(json!({ "scripts": list(app) })),
        )?;
        Ok(())
    }
}

/// The script host's settings, the defaults while it has none.
pub fn settings(world: &World) -> ScriptSettings {
    let e = world.find_singleton(MODULE);
    e.and_then(|e| world.get::<ScriptSettings>(e).copied())
        .unwrap_or_default()
}

/// Adds the script module whose manifest is `path` (its entry file is the manifest's stem with
/// `.ts`, or else `.js`, beside it) and enables it; returns its name. `luna.script` must be
/// enabled.
pub fn load(app: &mut App, path: impl AsRef<Path>) -> Result<String, ModuleError> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)
        .map_err(|e| ModuleError::Failed(format!("cannot read {}: {e}", path.display())))?;
    let mut manifest = ModuleManifest::from_toml(&text)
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
    let mut manifest = ModuleManifest::from_toml(manifest).map_err(ModuleError::Failed)?;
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
    let sandboxed = settings(&app.world).trust == TRUST_NONE;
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
pub(crate) fn record(world: &mut World, module: &str, status: Value) {
    let (Some(host), Some(blob)) = (world.find_singleton(MODULE), world.blob_id(SCRIPTS)) else {
        return;
    };
    let old = world
        .blob(host, blob)
        .and_then(|b| serde_json::from_slice(b).ok());
    let mut all: serde_json::Map<String, Value> = old.unwrap_or_default();
    all.insert(module.to_string(), status);
    let bytes = serde_json::to_vec(&all).expect("JSON serializes");
    world.set_blob(host, blob, bytes);
}

#[cfg(feature = "module")]
fn list(app: &App) -> Vec<Value> {
    let w = &app.world;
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
            v["name"] = json!(m.manifest.name);
            v["state"] = json!(format!("{:?}", m.state).to_lowercase());
            v
        })
        .collect()
}
