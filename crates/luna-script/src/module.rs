//! `ScriptModule`: a script module as the App's module list sees it.

use std::sync::Arc;

use luna_app::{Determinism, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{ComponentId, Registry};
use serde_json::{Value, json};

use crate::backend::Backend;
use crate::contract::ContractModule;
use crate::host::Host;
use crate::library::Linked;
use crate::raw::Scope;
use crate::source::{Program, Source};

/// A script module: `load` reads and transforms its files, generates the contract modules they
/// import, evaluates them in a fresh context on its backend and calls the entry module's `load()`;
/// `unload` drops the context.
pub struct ScriptModule {
    /// From the sidecar, with `build = "script"` and a requirement on `luna.script`.
    manifest: ModuleManifest,
    source: Source,
    /// The entry file, relative to the module's directory.
    entry: String,
    sandboxed: bool,
    backend: Backend,
    /// Components its registrations created: it may write them even as outputs, and their
    /// layouts migrate on reload. Kept across reloads.
    owned: Vec<ComponentId>,
    host: Option<Arc<Host>>,
    /// What its last load linked of its library: form, library, build, counts and functions.
    report: Value,
}

/// Why module `name` may not import module `import`.
pub(crate) fn not_required(name: &str, import: &str) -> String {
    format!(
        "a script module imports only `luna`, its own files by relative paths and the contract \
         modules of the modules it requires; `{name}` does not require `{import}` (add a \
         `[requires {import}]` section, or use one of its API tables in `uses.apis`)"
    )
}

impl ScriptModule {
    pub(crate) fn new(
        manifest: ModuleManifest,
        source: Source,
        entry: String,
        sandboxed: bool,
        backend: Backend,
    ) -> Self {
        ScriptModule {
            manifest,
            source,
            entry,
            sandboxed,
            backend,
            owned: Vec::new(),
            host: None,
            report: Value::Null,
        }
    }

    fn start(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = &self.manifest.name;
        let failed = |why: String| ModuleError::Failed(format!("script module `{name}`: {why}"));
        let platform = self.manifest.determinism == Determinism::Platform;
        let compiled = crate::library::ships(ctx.registry(), name);
        // What the library was typed against.
        let mut typed: Vec<luna_tsc::Contract> = Vec::new();
        // The Rust part of a module crate of Rust and TypeScript, whose binding module is
        // made from its library once that is linked.
        let rust = luna_tsc::rust::specifier(name);
        // A sandboxed module's files are read within its memory cap.
        let room = (self.sandboxed).then_some(crate::source::room(self.manifest.limits.memory_mb));
        let program = Program::build(
            &self.source,
            &self.entry,
            platform,
            compiled,
            room,
            |import| {
                if import == rust {
                    return Ok(String::new());
                }
                let exports = (ctx.dependency(import)).ok_or_else(|| not_required(name, import))?;
                let contract = ContractModule::new(ctx.registry(), &exports);
                typed.push(contract.typed(import));
                Ok(contract.js())
            },
        );
        let mut program = program.map_err(failed)?;
        let contract = |import: &str| typed.iter().find(|c| c.module == import).cloned();
        let (library, plans, report) =
            crate::library::link(ctx.registry(), name, self.sandboxed, &program, &contract);
        self.report = report;
        if program.code(&rust).is_some() {
            let binding = library.as_ref().and_then(Linked::binding).ok_or_else(|| {
                let why = match self.report["library_error"].as_str() {
                    Some(why) => format!("its library does not run: {why}"),
                    None => "the App names no library of the crate for it \
                             (luna_script::add_library)"
                        .to_string(),
                };
                failed(format!(
                    "it imports `{rust}`, the Rust part of a module crate of Rust and \
                     JavaScript, and {why}"
                ))
            })?;
            program.set_code(&rust, binding);
        }
        if let Some(rust) = library.as_ref().and_then(|l| l.rust.as_ref()) {
            self.report["rust"] = rust.clone();
        }
        if let Some(why) = &program.map_error {
            self.report["source_map_error"] = json!(why);
        }
        program.relink(&plans).map_err(failed)?;
        #[cfg(not(target_arch = "wasm32"))]
        let files: Vec<String> = (program.sources.iter().map(|(p, _)| p.clone()))
            .chain(program.maps_read.iter().cloned())
            .collect();
        let program = Arc::new(program);
        let invoke = self.manifest.grants.invoke.clone();
        let sandbox = self.sandboxed.then_some(&self.manifest.limits);
        // A sandboxed module compiles no code from strings unless evals are on.
        let strings = !self.sandboxed || crate::settings(ctx.registry()).eval == 1;
        let intl = crate::intl_data(ctx.registry());
        let host = Host::new(name, program, self.backend, sandbox, invoke, strings, intl);
        let host = Arc::new(host.map_err(failed)?);
        let library = library.map(Arc::new);
        if let Some(l) = &library {
            crate::library::watch(ctx.registry().id(), l);
        }
        Host::adopt(&host, library);
        if !self.sandboxed {
            crate::timing::watch(ctx.registry(), name, &host.timing);
        }
        let mut scope = Scope::Load {
            ctx,
            owned: &mut self.owned,
            host: host.clone(),
            source: &self.source,
            apis: Vec::new(),
            pending: Some(Vec::new()),
        };
        // The Rust part first, so the TypeScript can use what it registers.
        let rust_loaded = match host.library.get() {
            Some(l) => l.load_rust(&mut scope),
            None => Ok(()),
        };
        rust_loaded.map_err(failed)?;
        let r = host.load(&mut scope, &self.entry);
        let Scope::Load {
            ctx, owned, apis, ..
        } = scope
        else {
            unreachable!()
        };
        r.map_err(|(_, why)| failed(why))?;
        if let Some(why) = host
            .library
            .get()
            .and_then(|l| l.layout_error(ctx.registry()))
        {
            interpreted(&mut self.report, why);
        }
        if let Some((errors, readers)) = host.library.get().and_then(|l| l.enum_errors()) {
            let r = &mut self.report;
            r["enum_errors"] = json!(errors);
            let functions = r["functions"].as_array_mut().into_iter().flatten();
            let mut lost = 0;
            for f in functions
                .filter(|f| f["form"] == "compiled" && readers.iter().any(|key| f["key"] == *key))
            {
                lost += 1;
                f["form"] = json!("interpreted");
                f["reason"] = json!(errors[0]);
            }
            let compiled = r["compiled"].as_u64().unwrap_or(0) - lost;
            r["compiled"] = json!(compiled);
            r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + lost);
            r["form"] = json!(if compiled > 0 {
                "compiled"
            } else {
                "interpreted"
            });
        }
        host.set_apis(apis);
        let _ = host.boundary.set(ctx.boundary(owned));
        #[cfg(not(target_arch = "wasm32"))]
        if let (false, Source::Dir(dir)) = (self.sandboxed, &self.source) {
            let entry = self.entry.clone();
            let mut watched = crate::watch::Watched::new(dir.clone(), entry, platform, compiled);
            watched.imports = ctx.dependencies().to_vec();
            watched.imports.push(rust);
            // A library file rebuilt reloads the module as a changed script does: both parts.
            let library = crate::library::file(ctx.registry(), name);
            let files: Vec<String> = files.into_iter().chain(library).collect();
            crate::watch::loaded(ctx.registry(), name, watched, &files);
        }
        self.host = Some(host);
        Ok(())
    }

    /// What `script.list` shows of the module, and `script.describe` of its functions.
    fn status(&self, error: Option<String>) -> Value {
        let mut v = json!({
            "entry": self.entry,
            "backend": self.backend.name(),
            "trust": if self.sandboxed { "none" } else { "own" },
            "error": error,
        });
        for (k, x) in self.report.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v
    }
}

/// The module's compiled functions fall back to their source when the layouts differ.
fn interpreted(r: &mut Value, why: &str) {
    r["library_error"] = json!(why);
    let lost = r["compiled"].as_u64().unwrap_or(0);
    r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + lost);
    r["compiled"] = json!(0);
    r["form"] = json!("interpreted");
    let functions = r["functions"].as_array_mut().into_iter().flatten();
    for f in functions.filter(|f| f["form"] == "compiled") {
        f["form"] = json!("interpreted");
        f["reason"] = json!(why);
    }
}

impl Module for ScriptModule {
    fn manifest(&self) -> ModuleManifest {
        self.manifest.clone()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let r = self.start(ctx);
        let status = self.status(r.as_ref().err().map(|e| e.to_string()));
        crate::record(ctx.registry(), &self.manifest.name, status);
        r
    }

    /// The `*.strings.toml` files in `strings/` beside the manifest. A module read from a pack
    /// has none here: `luna.i18n` reads its tables from the pack's `strings/<module>/`.
    fn strings(&self) -> Vec<luna_app::StringsFile> {
        let Source::Dir(dir) = &self.source else {
            return Vec::new();
        };
        let Ok(read) = std::fs::read_dir(dir.join("strings")) else {
            return Vec::new();
        };
        let mut files: Vec<std::path::PathBuf> = read
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.to_string_lossy().ends_with(".strings.toml"))
            .collect();
        files.sort();
        files.into_iter().map(luna_app::StringsFile::File).collect()
    }

    fn unload(&mut self, registry: &mut Registry) {
        let Some(host) = self.host.take() else { return };
        #[cfg(not(target_arch = "wasm32"))]
        crate::watch::unloading(registry, &self.manifest.name);
        host.unload();
        // The library goes with the host: what `script.list` read from it is kept.
        if let Some(missed) = host.library.get().and_then(|l| l.mismatches()) {
            self.report["capture_mismatches"] = missed;
        }
        let fault = host.fault.lock().unwrap().clone();
        if fault.is_some() {
            crate::record(registry, &self.manifest.name, self.status(fault));
        }
    }

    fn faulted(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.faulted())
    }

    fn begin_frame(&mut self) {
        let Some(h) = &self.host else { return };
        h.refuel();
    }
}
