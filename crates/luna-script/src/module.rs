//! `ScriptModule`: a script module as the App's module list sees it.

use std::sync::Arc;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{ComponentId, World};
use serde_json::{Value, json};

use crate::quickjs::Host;
use crate::raw::Scope;
use crate::source::Source;

/// A script module: `load` reads its files, evaluates them in a fresh QuickJS-NG context and
/// calls the entry module's `load()`; `unload` drops the context.
pub struct ScriptModule {
    /// From the sidecar, with `build = "script"` and a requirement on `luna.script`.
    manifest: ModuleManifest,
    source: Source,
    /// The entry file, relative to the module's directory.
    entry: String,
    sandboxed: bool,
    /// Components its registrations created: it may write them even as outputs, and their
    /// layouts migrate on reload. Kept across reloads.
    owned: Vec<ComponentId>,
    host: Option<Arc<Host>>,
}

impl ScriptModule {
    pub(crate) fn new(
        manifest: ModuleManifest,
        source: Source,
        entry: String,
        sandboxed: bool,
    ) -> Self {
        ScriptModule {
            manifest,
            source,
            entry,
            sandboxed,
            owned: Vec::new(),
            host: None,
        }
    }

    fn start(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = &self.manifest.name;
        let failed = |why: String| ModuleError::Failed(format!("script module `{name}`: {why}"));
        let text = self.source.read(&self.entry).map_err(failed)?;
        let host = Host::new(
            name,
            self.source.clone(),
            self.sandboxed,
            &self.manifest.limits,
        );
        let host = Arc::new(host.map_err(failed)?);
        let mut scope = Scope::Load {
            ctx,
            owned: &mut self.owned,
            host: host.clone(),
        };
        let r = host.load(&mut scope, &self.entry, text);
        let Scope::Load { ctx, owned, .. } = scope else {
            unreachable!()
        };
        r.map_err(|(_, why)| failed(why))?;
        let _ = host.boundary.set(ctx.boundary(owned));
        self.host = Some(host);
        Ok(())
    }

    /// What `script.list` shows of the module.
    fn status(&self, error: Option<String>) -> Value {
        json!({
            "entry": self.entry,
            "backend": "quickjs",
            "trust": if self.sandboxed { "none" } else { "own" },
            "error": error,
        })
    }
}

impl Module for ScriptModule {
    fn manifest(&self) -> ModuleManifest {
        self.manifest.clone()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let r = self.start(ctx);
        let status = self.status(r.as_ref().err().map(|e| e.to_string()));
        crate::record(ctx.world(), &self.manifest.name, status);
        r
    }

    fn unload(&mut self, world: &mut World) {
        let Some(host) = self.host.take() else { return };
        host.unload();
        let fault = host.fault.lock().unwrap().clone();
        if fault.is_some() {
            crate::record(world, &self.manifest.name, self.status(fault));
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
