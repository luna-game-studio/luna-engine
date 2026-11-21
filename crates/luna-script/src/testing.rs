//! Test helpers for script modules: run a module's checks and its own tests on every backend
//! this build has, so a module whose behaviour depends on the engine is caught.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use luna_app::testing::{check_capabilities, check_docs, check_module};
use luna_app::{App, Determinism, ModuleManifest};
use serde_json::{Value, json};

pub use crate::backend::Backend;
use crate::backend::CHOSEN;
use crate::source::Source;

/// The backends this build runs trusted script modules on.
pub fn backends() -> Vec<Backend> {
    [Backend::V8, Backend::Browser]
        .into_iter()
        .filter(|b| b.built())
        .collect()
}

/// The backend a script module runs on in the web build when `web`, else natively, sandboxed
/// or trusted, with `chosen` asked for by [`with_backend`]: the rules of either build, read in
/// this one. An error says why a build cannot run the backend chosen.
pub fn backend_on(web: bool, chosen: Option<Backend>, sandboxed: bool) -> Result<Backend, String> {
    crate::backend::pick(web, chosen, sandboxed)
}

/// Runs `f` with script modules this thread adds running on `backend`. Adding a module on
/// a backend this build lacks fails.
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
    /// The module a check runs as shipping compiled, with what the `LIBRARIES` blob would name
    /// as its library (none for the interpreted form of a script module).
    static FORM: RefCell<Option<(String, Option<Value>)>> = const { RefCell::new(None) };
}

/// Runs `f` with the loads on this thread taking the CPU for one of level `cpu` (`baseline` or
/// `x86-64-v3`), whatever it is.
pub fn with_cpu<R>(cpu: &str, f: impl FnOnce() -> R) -> R {
    luna_app::cpu::with_level(cpu, f)
}

/// Runs `f` with the loads of script module `module` on this thread shipping compiled: with
/// `library` (an entry of the `LIBRARIES` blob), or interpreted with `luna.math` when it is
/// `None`.
fn with_form<R>(module: &str, library: Option<Value>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<(String, Option<Value>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORM.set(self.0.take());
        }
    }
    let _restore = Restore(FORM.replace(Some((module.to_string(), library))));
    f()
}

/// Whether a check on this thread runs module `module` as shipping compiled.
pub(crate) fn ships(module: &str) -> bool {
    FORM.with_borrow(|f| f.as_ref().is_some_and(|(m, _)| m == module))
}

/// The library a check on this thread links for module `module`, as the `LIBRARIES` blob
/// names one.
pub(crate) fn library(module: &str) -> Option<Value> {
    FORM.with_borrow(|f| match f {
        Some((m, Some(entry))) if m == module => Some(entry.clone()),
        _ => None,
    })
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
/// `<stem>.js`) on every backend of [`backends`], in the Apps `make_app` builds,
/// which add it: `check_module`,
/// `check_docs`, `check_capabilities` if it registers capabilities, and its tests, the
/// `test_*` exports of its `*.test.js` files (see [`run_script_tests`]). Each
/// problem names its backend.
pub fn check_script_module(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
) -> Result<(), Vec<String>> {
    check(&make_app, dir.as_ref(), None)
}

/// [`check_script_module`] of a module crate of Rust and TypeScript, whose script module is in
/// directory `dir` (the crate's) and whose library is `library` (`linked()` of its
/// `luna_module!`): its interpreted form runs the library's Rust part and no compiled
/// TypeScript, its compiled form both.
pub fn check_mixed_module(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
    library: luna_abi::LinkedModule,
) -> Result<(), Vec<String>> {
    check(&make_app, dir.as_ref(), Some(library))
}

fn check(
    make_app: &impl Fn() -> App,
    dir: &Path,
    mixed: Option<luna_abi::LinkedModule>,
) -> Result<(), Vec<String>> {
    let found = find(dir).map_err(|why| vec![format!("{}: {why}", dir.display())])?;
    if found.tests.is_empty() {
        return Err(vec![format!(
            "{}: no tests: no `*.test.js` beside the manifest or the entry `{}`",
            dir.display(),
            found.entry
        )]);
    }
    let module = found.module.clone();
    let mut problems = Vec::new();
    let source = Source::Dir(dir.to_path_buf());
    let linked = mixed.map(|m| crate::Library::Linked(m).entry());
    // A module crate's interpreted form still has its library, for its Rust part.
    let reference = linked.clone().map(|mut e| {
        e["form"] = json!("interpreted");
        e
    });
    // Every interpreted run of a module that ships compiled uses luna.math.
    with_form(&module, reference.clone(), || {
        for backend in backends() {
            let on = |r: Result<(), Vec<String>>| {
                let found = r.err().unwrap_or_default().into_iter();
                found.map(move |p| format!("on {}: {p}", backend.name()))
            };
            with_backend(backend, || {
                problems.extend(on(check_module(make_app, &module)));
                problems.extend(on(check_docs(make_app, &module).map(drop)));
                let app = make_app();
                if app.capabilities().of_module(&module).next().is_some() {
                    problems.extend(on(check_capabilities(make_app, &module)));
                }
            });
        }
        if let Err(failed) = tests_on(make_app, &module, &source, &found.tests) {
            problems.extend(failed);
        }
    });
    let compiled = match linked {
        Some(entry) => Some(entry),
        None => match build(make_app, dir, &found) {
            Ok(built) => Some(json!({ "file": built.library.display().to_string() })),
            Err(why) => {
                problems.push(format!("building the library of `{module}`: {why}"));
                None
            }
        },
    };
    if let Some(compiled) = compiled {
        let named = |r: Result<(), Vec<String>>| {
            r.err()
                .unwrap_or_default()
                .into_iter()
                .map(|p| format!("compiled: {p}"))
        };
        with_form(&module, Some(compiled.clone()), || {
            problems.extend(named(check_module(make_app, &module)));
            problems.extend(named(check_docs(make_app, &module).map(drop)));
            let app = make_app();
            if app.capabilities().of_module(&module).next().is_some() {
                problems.extend(named(check_capabilities(make_app, &module)));
            }
        });
        problems.extend(compare_forms(
            make_app,
            &module,
            &source,
            &found.tests,
            reference,
            compiled,
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// A script module's directory: its manifest's text, its name, its entry file and its test
/// files.
struct Found {
    manifest: String,
    module: String,
    entry: String,
    tests: Vec<String>,
}

/// The script module in `dir`: its manifest is the one `<stem>.luna` whose entry, its
/// `script` or a `<stem>.js` beside it, is there; its tests are the `*.test.js` files beside
/// the manifest and beside the entry.
fn find(dir: &Path) -> Result<Found, String> {
    let mut manifests = Vec::new();
    let mut tests = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let script = match name.ends_with(".luna") {
            true => luna_js2rs::entry(&dir.join(&name)).ok(),
            false => None,
        };
        if let Some(script) = script.filter(|e| dir.join(e).is_file()) {
            manifests.push((name.clone(), script));
        } else if name.ends_with(".test.js") {
            tests.push(name);
        }
    }
    let [(manifest, entry)] = manifests.as_slice() else {
        let names: Vec<&String> = manifests.iter().map(|(m, _)| m).collect();
        return Err(format!(
            "a script module's directory has one manifest, not {names:?}"
        ));
    };
    let text = std::fs::read_to_string(dir.join(manifest)).map_err(|e| e.to_string())?;
    let module = ModuleManifest::from_text(&text, &luna_app::builtin_tags())?.name;
    // A tool's output directory holds the tests it built beside the entry.
    if let Some((built, _)) = entry.rsplit_once('/') {
        let entries = std::fs::read_dir(dir.join(built)).map_err(|e| e.to_string())?;
        let names = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned());
        tests.extend(
            names
                .filter(|n| n.ends_with(".test.js"))
                .map(|n| format!("{built}/{n}")),
        );
    }
    tests.sort();
    Ok(Found {
        manifest: text,
        module,
        entry: entry.clone(),
        tests,
    })
}

/// Compiles the script module in directory `dir` (as [`check_script_module`] finds it) and
/// builds its library under `target/compiled-modules/<module>/`, typed against the contract
/// modules and API tables of the App `make_app` builds, which adds the module.
pub fn build_library(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
) -> Result<luna_js2rs::testing::Built, String> {
    let dir = dir.as_ref();
    build(&make_app, dir, &find(dir)?)
}

/// The script module in directory `dir` (as [`check_script_module`] finds it) as the compiler
/// takes it: its files, and the contract modules and API tables of the App `make_app` builds,
/// which adds the module.
pub fn module(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
) -> Result<luna_js2rs::Module, String> {
    let dir = dir.as_ref();
    gather(&make_app, dir, &find(dir)?)
}

fn build(
    make_app: &impl Fn() -> App,
    dir: &Path,
    found: &Found,
) -> Result<luna_js2rs::testing::Built, String> {
    luna_js2rs::testing::build(&gather(make_app, dir, found)?, &found.manifest)
}

fn gather(
    make_app: &impl Fn() -> App,
    dir: &Path,
    found: &Found,
) -> Result<luna_js2rs::Module, String> {
    let app = make_app();
    let mut imported = Vec::new();
    let source = Source::Dir(dir.to_path_buf());
    let program =
        crate::source::Program::build(&source, &found.entry, false, false, None, |name| {
            imported.push(name.to_string());
            Ok(String::new())
        })?;
    let contracts = imported.iter().filter_map(|name| {
        let exports = app.exports(name)?;
        Some(crate::contract::ContractModule::new(&app.registry, &exports).typed(name))
    });
    let provides = app
        .exports(&found.module)
        .map(|e| e.apis)
        .unwrap_or_default();
    Ok(luna_js2rs::Module {
        name: found.module.clone(),
        files: program.sources.clone(),
        contracts: contracts.collect(),
        provides,
    })
}

/// What a test leaves: its result (a failure's message and the position it names first), the
/// Registry's hash with its events, and the module's state and error.
type Outcome = (Result<String, String>, u64, String);

/// Compares each test of `files` on the script backend with its compiled result.
fn compare_forms(
    make_app: &impl Fn() -> App,
    module: &str,
    source: &Source,
    files: &[String],
    reference: Option<Value>,
    compiled: Value,
) -> Vec<String> {
    let mut problems = Vec::new();
    let run = |library: Option<Value>, file: &str, name: &str| -> Outcome {
        with_form(module, library, || {
            let mut app = make_app();
            let platform = app.module(module).map(|m| m.manifest.determinism);
            let platform = platform == Some(Determinism::Platform);
            let r = crate::eval::test(&mut app, source, file, name, platform, true);
            let first = |e: String| e.lines().take(2).collect::<Vec<_>>().join("\n");
            let state = format!("{:?}", app.module_state(module));
            (r.map_err(first), hash(&mut app), state)
        })
    };
    for file in files {
        let names = run(reference.clone(), file, "")
            .0
            .and_then(|text| serde_json::from_str::<Vec<String>>(&text).map_err(|e| e.to_string()));
        let names = match names {
            Ok(names) => names,
            Err(why) => {
                problems.push(format!("{file}: loading: {why}"));
                continue;
            }
        };
        for name in names {
            let interpreted = run(reference.clone(), file, &name);
            let compiled = run(Some(compiled.clone()), file, &name);
            if interpreted != compiled {
                problems.push(format!(
                    "{file}: {name}: the compiled form differs: interpreted {interpreted:?}, \
                     compiled {compiled:?}"
                ));
            }
        }
    }
    problems
}

/// Runs generated JavaScript in the unit tests of the source transforms.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn eval_text(code: &str) -> String {
    crate::v8::platform();
    let isolate = &mut v8::Isolate::new(Default::default());
    v8::scope!(let scope, isolate);
    let context = v8::Context::new(scope, Default::default());
    let scope = &mut v8::ContextScope::new(scope, context);
    let source = v8::String::new(scope, code).unwrap();
    let value = v8::Script::compile(scope, source, None)
        .and_then(|s| s.run(scope))
        .unwrap_or_else(|| panic!("failed to evaluate {code}"));
    value.to_rust_string_lossy(scope)
}

/// The hash of `app`'s Registry with its events, without the script host's own blobs, which
/// name the form.
fn hash(app: &mut App) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if let Some(host) = app.registry.find_singleton(crate::MODULE) {
        for name in [crate::SCRIPTS, crate::library::LIBRARIES] {
            if let Some(b) = app.registry.blob_id(name) {
                app.registry.set_blob(host, b, Vec::new());
            }
        }
    }
    let mut h = DefaultHasher::new();
    app.registry.snapshot(true).hash(&mut h);
    h.finish()
}

/// Runs the tests of script module `module` on every backend of [`backends`]: each `test_*`
/// export of each `*.test.js` file among `files` (the module's files by path),
/// in a fresh App from `make_app`, which adds the module. A test is a function of `t`: `t.registry`
/// reads and writes the Registry at once (as `luna.registry` does in `script.eval`), `t.api` and
/// `t.invoke` call any API table and capability, `t.update(n)` runs `n` frames and `t.fixed(n)`
/// `n` fixed steps, and `t.assert(ok, message?)` and `t.equal(actual, expected, message?)`
/// throw when they fail. Test files import the module's contract module by its name (and may
/// import its other files) and run on the build's JavaScript engine, with `luna.math` when the
/// module's manifest says `determinism = "platform"`; the module runs on each backend. Returns
/// how many tests ran, or each failure with its backend, file, test and the position of the
/// throw (the author's, through a tool's source map).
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
        .filter(|p| p.ends_with(".test.js"))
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
        crate::eval::test(&mut app, source, file, name, platform, ships(module))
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

/// Runs `f` with the calls into script modules on this thread not timed for `script.list`'s
/// `interpreted_ms`: what measuring it costs is the difference.
pub fn without_interpreted_timing<R>(f: impl FnOnce() -> R) -> R {
    crate::timing::UNTIMED.set(true);
    let r = f();
    crate::timing::UNTIMED.set(false);
    r
}
