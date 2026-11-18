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
    /// Where a status that changes at a frame's start waits for the frame's end.
    later: Option<Arc<crate::Later>>,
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
            later: None,
            report: Value::Null,
        }
    }

    fn start(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = &self.manifest.name;
        let failed = |why: String| ModuleError::Failed(format!("script module `{name}`: {why}"));
        let platform = self.manifest.determinism == Determinism::Platform;
        let tiered = crate::library::tiered(ctx.registry(), self.sandboxed, name);
        // With the typed tier the module's interpreted runs compute as its code does.
        let compiled = tiered || crate::library::ships(ctx.registry(), name);
        // The contract modules the files import, as a library of the module and the typed
        // tier type it against them.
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
        // What the typed tier types the module against: the declarations of the running App.
        let tier = tiered.then(|| luna_tsc::Module {
            name: name.clone(),
            files: program.sources.clone(),
            contracts: typed.clone(),
            provides: self.provides(),
        });
        let contract = |import: &str| typed.iter().find(|c| c.module == import).cloned();
        let (library, plans, report) = crate::library::link(
            ctx.registry(),
            name,
            self.sandboxed,
            &program,
            &contract,
            tier,
        );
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
        let differ = host.library.get().map(|l| l.layout_errors(ctx.registry()));
        for (form, why) in differ.unwrap_or_default() {
            interpreted(&mut self.report, form, why);
        }
        if let Some((errors, readers)) = host.library.get().and_then(|l| l.enum_errors()) {
            let r = &mut self.report;
            r["enum_errors"] = json!(errors);
            let functions = r["functions"].as_array_mut().into_iter().flatten();
            let linked = |f: &&mut Value| {
                (f["form"] == "compiled" || f["form"] == "jit")
                    && readers.iter().any(|key| f["key"] == *key)
            };
            let mut lost = Vec::new();
            for f in functions.filter(linked) {
                lost.push(f["form"].as_str().unwrap_or_default().to_string());
                f["form"] = json!("interpreted");
                f["reason"] = json!(errors[0]);
            }
            for form in &lost {
                r[form.as_str()] = json!(r[form.as_str()].as_u64().unwrap_or(1) - 1);
            }
            r["interpreted"] = json!(r["interpreted"].as_u64().unwrap_or(0) + lost.len() as u64);
            let left = ["compiled", "jit"]
                .into_iter()
                .find(|f| r[*f].as_u64() > Some(0));
            r["form"] = json!(left.unwrap_or("interpreted"));
        }
        host.set_apis(apis);
        let _ = host.boundary.set(ctx.boundary(owned));
        // A test that waits for the typed tier's code gets it linked by the end of the load.
        if crate::testing::jit() == Some(crate::testing::Jit::Wait)
            && let Some(why) = host.library.get().and_then(|l| l.land())
        {
            interpreted(&mut self.report, "jit", &why);
        }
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

impl Module for ScriptModule {
    fn manifest(&self) -> ModuleManifest {
        self.manifest.clone()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        self.later = crate::later(ctx.registry());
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
        // Code that arrives changes nothing the Registry holds: the frame it lands in is
        // the machine's. Code that does not arrive is an error, which `script.list` shows.
        if let Some(why) = h.library.get().and_then(|l| l.land()) {
            interpreted(&mut self.report, "jit", &why);
            let status = (self.manifest.name.clone(), self.status(None));
            if let Some(later) = &self.later {
                later.lock().unwrap().push(status);
            }
        }
    }
}
