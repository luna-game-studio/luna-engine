//! Test helpers for script modules: run a module's checks and its own tests on every backend
//! this build has, so a module whose behaviour depends on the engine is caught.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luna_app::testing::{check_capabilities, check_docs, check_module};
use luna_app::{App, Determinism, ModuleManifest};

pub use crate::backend::Backend;
use crate::backend::CHOSEN;
use crate::source::Source;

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

thread_local! {
    pub(crate) static CALLS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static CAPTURES: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TRAMPOLINES: Cell<u64> = const { Cell::new(0) };
    pub(crate) static OPENED: Cell<u64> = const { Cell::new(0) };
}

/// How many module library files this thread opened (each a fresh shadow copy).
pub fn libraries_opened() -> u64 {
    OPENED.get()
}

/// How many calls into module libraries this thread made: system chunks, handlers and checked
/// entries that ran compiled.
pub fn compiled_calls() -> u64 {
    CALLS.get()
}

/// How many capture records this thread encoded for compiled callbacks and helpers.
pub fn captures_encoded() -> u64 {
    CAPTURES.get()
}

/// How many calls of interpreted functions module libraries made on this thread.
pub fn trampolines() -> u64 {
    TRAMPOLINES.get()
}

/// How many replicas of script modules named `module` are alive in this process: one per pool
/// thread once a parallel system of the module ran on the pool, none after it unloads.
pub fn replicas(module: &str) -> usize {
    crate::replica::live(module)
}

/// Checks the script module in directory `dir` (its manifest is the one `<stem>.luna` beside a
/// `<stem>.ts` or `<stem>.js`) on every backend of [`backends`], in the Apps `make_app` builds,
/// which add it: `check_module`,
/// `check_docs`, `check_capabilities` if it registers capabilities, and its tests, the
/// `test_*` exports of its `*.test.ts` and `*.test.js` files (see [`run_script_tests`]). Each
/// problem names its backend.
pub fn check_script_module(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
) -> Result<(), Vec<String>> {
    let dir = dir.as_ref();
    let fail = |why: String| Err(vec![format!("{}: {why}", dir.display())]);
    let mut manifests = Vec::new();
    let mut tests = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return fail(e.to_string()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stem = name.strip_suffix(".luna").unwrap_or_default();
        let entry = |e: &str| dir.join(format!("{stem}{e}")).is_file();
        if !stem.is_empty() && (entry(".ts") || entry(".js")) {
            manifests.push(name);
        } else if name.ends_with(".test.ts") || name.ends_with(".test.js") {
            tests.push(name);
        }
    }
    let [manifest] = manifests.as_slice() else {
        return fail(format!(
            "a script module's directory has one manifest, not {manifests:?}"
        ));
    };
    let text = std::fs::read_to_string(dir.join(manifest)).map_err(|e| vec![e.to_string()])?;
    let module = ModuleManifest::from_text(&text, &luna_app::builtin_tags())
        .map_err(|e| vec![e])?
        .name;
    let mut problems = Vec::new();
    for backend in backends() {
        let on = |r: Result<(), Vec<String>>| {
            let found = r.err().unwrap_or_default().into_iter();
            found.map(move |p| format!("on {}: {p}", backend.name()))
        };
        with_backend(backend, || {
            problems.extend(on(check_module(&make_app, &module)));
            problems.extend(on(check_docs(&make_app, &module)));
            let app = make_app();
            if app.capabilities().of_module(&module).next().is_some() {
                problems.extend(on(check_capabilities(&make_app, &module)));
            }
        });
    }
    tests.sort();
    let source = Source::Dir(dir.to_path_buf());
    if let Err(failed) = tests_on(&make_app, &module, &source, &tests) {
        problems.extend(failed);
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Runs the tests of script module `module` on every backend of [`backends`]: each `test_*`
/// export of each `*.test.ts` and `*.test.js` file among `files` (the module's files by path),
/// in a fresh App from `make_app`, which adds the module. A test is a function of `t`: `t.registry`
/// reads and writes the Registry at once (as `luna.registry` does in `script.eval`), `t.api` and
/// `t.invoke` call any API table and capability, `t.update(n)` runs `n` frames and `t.fixed(n)`
/// `n` fixed steps, and `t.assert(ok, message?)` and `t.equal(actual, expected, message?)`
/// throw when they fail. Test files import the module's contract module by its name (and may
/// import its other files) and run on QuickJS-NG, with `luna.math` for `Math` when the
/// module's manifest says `determinism = "platform"`; the module runs on each backend. Returns
/// how many tests ran, or each failure with its backend, file, test and the TypeScript
/// position of the throw.
pub fn run_script_tests<'a>(
    make_app: impl Fn() -> App,
    module: &str,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<usize, Vec<String>> {
    let files: BTreeMap<String, String> = files
        .into_iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    let tests: Vec<String> = files
        .keys()
        .filter(|p| p.ends_with(".test.ts") || p.ends_with(".test.js"))
        .cloned()
        .collect();
    tests_on(&make_app, module, &Source::Files(Arc::new(files)), &tests)
}

fn tests_on(
    make_app: &impl Fn() -> App,
    module: &str,
    source: &Source,
    files: &[String],
) -> Result<usize, Vec<String>> {
    let mut problems = Vec::new();
    let mut ran = 0;
    // Runs test `name` of `file` (or lists the file's tests) in a fresh App.
    let run = |file: &str, name: &str| {
        let mut app = make_app();
        let platform = app.module(module).map(|m| m.manifest.determinism);
        let platform = platform == Some(Determinism::Platform);
        crate::eval::test(&mut app, source, file, name, platform)
    };
    for backend in backends() {
        with_backend(backend, || {
            for file in files {
                let mut fail = |test: &str, why: String| {
                    problems.push(format!("on {}: {file}: {test}: {why}", backend.name()));
                };
                let names = run(file, "").and_then(|text| {
                    serde_json::from_str::<Vec<String>>(&text).map_err(|e| e.to_string())
                });
                let names = match names {
                    Ok(names) => names,
                    Err(why) => {
                        fail("loading", why);
                        continue;
                    }
                };
                for name in names {
                    ran += 1;
                    if let Err(why) = run(file, &name) {
                        fail(&name, why);
                    }
                }
            }
        });
    }
    if problems.is_empty() {
        Ok(ran)
    } else {
        Err(problems)
    }
}
