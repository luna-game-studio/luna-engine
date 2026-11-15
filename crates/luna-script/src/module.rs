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
        // The contract modules the files import, as a library of the module was typed
        // against them.
        let mut typed: Vec<luna_tsc::Contract> = Vec::new();
        let program = Program::build(&self.source, &self.entry, platform, compiled, |import| {
            let exports = ctx.dependency(import).ok_or_else(|| {
                format!(
                    "a script module imports only `luna`, its own files by relative paths and \
                     the contract modules of the modules it requires; `{name}` does not require \
                     `{import}` (add a `[requires {import}]` section, or use one of its API tables in \
                     `uses.apis`)"
                )
            })?;
            let contract = ContractModule::new(ctx.registry(), &exports);
            typed.push(contract.typed(import));
            Ok(contract.js())
        });
        let mut program = program.map_err(failed)?;
        let contract = |import: &str| typed.iter().find(|c| c.module == import).cloned();
        let (library, plans, report) =
            crate::library::link(ctx.registry(), name, self.sandboxed, &program, &contract);
        self.report = report;
        if let Some(why) = &program.map_error {
            self.report["source_map_error"] = json!(why);
        }
        program.relink(&plans).map_err(failed)?;
        let program = Arc::new(program);
        let invoke = self.manifest.grants.invoke.clone();
        let sandbox = self.sandboxed.then_some(&self.manifest.limits);
        let host = Host::new(name, program, self.backend, sandbox, invoke);
        let host = Arc::new(host.map_err(failed)?);
        let library = library.map(Arc::new);
        library.iter().for_each(crate::library::watch);
        Host::adopt(&host, library);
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
        if let Some(why) = host
            .library
            .get()
            .and_then(|l| l.layout_error(ctx.registry()))
        {
            let r = &mut self.report;
            r["form"] = json!("interpreted");
            r["library_error"] = json!(why);
            let compiled = r["compiled"].as_u64().unwrap_or(0);
            r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + compiled);
            r["compiled"] = json!(0);
            let functions = r["functions"].as_array_mut().into_iter().flatten();
            for f in functions.filter(|f| f["form"] == "compiled") {
                f["form"] = json!("interpreted");
                f["reason"] = json!(why);
            }
        }
        if let Some((errors, readers)) = host.library.get().and_then(|l| l.enum_errors()) {
            let r = &mut self.report;
            r["enum_errors"] = json!(errors);
            let functions = r["functions"].as_array_mut().into_iter().flatten();
            let compiled = |f: &&mut Value| {
                f["form"] == "compiled" && readers.iter().any(|key| f["key"] == *key)
            };
            let mut interpreted = 0;
            for f in functions.filter(compiled) {
                f["form"] = json!("interpreted");
                f["reason"] = json!(errors[0]);
                interpreted += 1;
            }
            let compiled = r["compiled"].as_u64().unwrap_or(0) - interpreted;
            r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + interpreted);
            r["compiled"] = json!(compiled);
            if compiled == 0 {
                r["form"] = json!("interpreted");
            }
        }
        host.set_apis(apis);
        let _ = host.boundary.set(ctx.boundary(owned));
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
        if let Some(h) = &self.host {
            h.refuel();
        }
    }
}
