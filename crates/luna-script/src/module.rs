//! `ScriptModule`: a script module as the App's module list sees it.

use std::sync::Arc;

use luna_app::{Determinism, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{ComponentId, Registry};
use serde_json::{Value, json};

use crate::backend::Backend;
use crate::contract::ContractModule;
use crate::host::Host;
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
    /// The typed tier's state of the load a save is replacing, for the next load.
    previous: Option<crate::library::Kept>,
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
            previous: None,
        }
    }

    fn start(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = &self.manifest.name;
        let failed = |why: String| ModuleError::Failed(format!("script module `{name}`: {why}"));
        let platform = self.manifest.determinism == Determinism::Platform;
        let tiered = crate::library::tiered(ctx.registry(), self.sandboxed);
        // With the typed tier the module's interpreted runs compute as its code does.
        let compiled = tiered || crate::library::ships(ctx.registry(), name);
        let mut contracts = Vec::new();
        let program = Program::build(&self.source, &self.entry, platform, compiled, |import| {
            let exports = (ctx.dependency(import)).ok_or_else(|| not_required(name, import))?;
            let contract = ContractModule::new(ctx.registry(), &exports);
            let js = contract.js();
            contracts.push(contract.typed(import));
            Ok(js)
        });
        let mut program = program.map_err(failed)?;
        // What the typed tier types the module against: the declarations of the running App.
        let previous = self.previous.take();
        let tier = tiered.then(|| {
            let module = luna_tsc::Module {
                name: name.clone(),
                files: program.sources.clone(),
                contracts,
                provides: self.provides(),
            };
            (module, previous)
        });
        let (library, plans, report) =
            crate::library::link(ctx.registry(), name, self.sandboxed, &program, tier);
        self.report = report;
        program.relink(&plans).map_err(failed)?;
        #[cfg(not(target_arch = "wasm32"))]
        let files: Vec<String> = program.sources.iter().map(|(p, _)| p.clone()).collect();
        let program = Arc::new(program);
        let invoke = self.manifest.grants.invoke.clone();
        let sandbox = self.sandboxed.then_some(&self.manifest.limits);
        let host = Host::new(name, program, self.backend, sandbox, invoke);
        let host = Arc::new(host.map_err(failed)?);
        Host::adopt(&host, library.map(Arc::new));
        let mut scope = Scope::Load {
            ctx,
            owned: &mut self.owned,
            host: host.clone(),
            source: &self.source,
            apis: Vec::new(),
        };
        let r = host.load(&mut scope, &self.entry);
        let Scope::Load {
            ctx, owned, apis, ..
        } = scope
        else {
            unreachable!()
        };
        r.map_err(|(_, why)| failed(why))?;
        let differ = host.library.get().map(|l| l.layout_errors(ctx.registry()));
        for (form, why) in differ.unwrap_or_default() {
            interpreted(&mut self.report, form, why);
        }
        host.set_apis(apis);
        let _ = host.boundary.set(ctx.boundary(owned));
        // A test that waits for the typed tier's code gets it linked by the end of the load.
        if crate::testing::jit() == Some(crate::testing::Jit::Wait)
            && let Some(done) = host.library.get().and_then(|l| l.land())
        {
            landed(&mut self.report, done);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let (false, Source::Dir(dir)) = (self.sandboxed, &self.source) {
            let entry = self.entry.clone();
            let mut watched = crate::watch::Watched::new(dir.clone(), entry, platform, compiled);
            watched.imports = ctx.dependencies().to_vec();
            crate::watch::loaded(ctx.registry(), name, watched, &files);
        }
        self.host = Some(host);
        Ok(())
    }

    /// The descriptions of the API tables the manifest says the module provides, from their
    /// files beside it; a file that does not read or parse is left to `api.provide`'s error.
    fn provides(&self) -> Vec<Value> {
        let tables = self.manifest.provides.apis.iter();
        let described = tables.filter_map(|api| {
            let text = self.source.read(&format!("api/{}.luna", api.name)).ok()?;
            Some(luna_app::ApiDesc::parse(&text).ok()?.description().clone())
        });
        described.collect()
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

/// Lists the functions of `form` in `report` as interpreted because of `why`: the code of
/// that form does not run.
fn interpreted(r: &mut Value, form: &str, why: &str) {
    let error = if form == "jit" {
        "jit_error"
    } else {
        "library_error"
    };
    r[error] = json!(why);
    let lost = r[form].as_u64().unwrap_or(0);
    r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + lost);
    r[form] = json!(0);
    let left = ["compiled", "jit"]
        .into_iter()
        .find(|f| r[*f].as_u64() > Some(0));
    r["form"] = json!(left.unwrap_or("interpreted"));
    let functions = r["functions"].as_array_mut().into_iter().flatten();
    for f in functions.filter(|f| f["form"] == form) {
        f["form"] = json!("interpreted");
        f["reason"] = json!(why);
    }
}

/// Puts what the typed tier's compile ended with into `report`: how long it took, or why its
/// functions stay interpreted.
fn landed(report: &mut Value, done: Result<f64, String>) {
    match done {
        Ok(ms) => report["jit_ms"] = json!(ms),
        Err(why) => interpreted(report, "jit", &why),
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

    fn unload(&mut self, registry: &mut Registry) {
        let Some(host) = self.host.take() else { return };
        // A save's reload keeps the typed tier's code for the functions it did not edit.
        #[cfg(not(target_arch = "wasm32"))]
        if crate::watch::unloading(registry, &self.manifest.name) {
            self.previous = host.library.get().and_then(|l| l.kept.clone());
        }
        host.unload();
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
        if let Some(done) = h.library.get().and_then(|l| l.land()) {
            landed(&mut self.report, done);
            crate::record_later(&self.manifest.name, self.status(None));
        }
    }
}
