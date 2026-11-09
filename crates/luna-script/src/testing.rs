//! Test helpers for script modules: run a module's checks on every backend this build has, so a
//! module whose behaviour depends on the engine is caught.

use luna_app::App;
use luna_app::testing::{check_capabilities, check_docs, check_module};

pub use crate::backend::Backend;
use crate::backend::CHOSEN;

/// The backends this build runs trusted script modules on: QuickJS-NG, V8 with the feature
/// `v8`, and the browser's JS engine in the web build.
pub fn backends() -> Vec<Backend> {
    [Backend::QuickJs, Backend::V8, Backend::Browser]
        .into_iter()
        .filter(|b| b.built())
        .collect()
}

/// Runs `f` with the trusted script modules this thread adds running on `backend`; sandboxed
/// ones stay on QuickJS-NG. Adding a module on a backend this build lacks fails.
pub fn with_backend<R>(backend: Backend, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Backend>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CHOSEN.set(self.0);
        }
    }
    let _restore = Restore(CHOSEN.replace(Some(backend)));
    f()
}

/// How many replicas of script modules named `module` are alive in this process: one per pool
/// thread once a parallel system of the module ran on the pool, none after it unloads.
pub fn replicas(module: &str) -> usize {
    crate::replica::live(module)
}

/// Runs `check_module`, `check_docs` and, if the module registers capabilities,
/// `check_capabilities` on script module `module` in the Apps `make_app` builds, once on every
/// backend of [`backends`]. Each problem names its backend.
pub fn check_script_module(make_app: impl Fn() -> App, module: &str) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    for backend in backends() {
        let on = |r: Result<(), Vec<String>>| {
            let found = r.err().unwrap_or_default().into_iter();
            found.map(move |p| format!("on {}: {p}", backend.name()))
        };
        with_backend(backend, || {
            problems.extend(on(check_module(&make_app, module)));
            problems.extend(on(check_docs(&make_app, module)));
            let app = make_app();
            if app.capabilities().of_module(module).next().is_some() {
                problems.extend(on(check_capabilities(&make_app, module)));
            }
        });
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}
