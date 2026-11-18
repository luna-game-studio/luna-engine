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

/// The backends this build runs trusted script modules on: `luna-js`, and the browser's JS
/// engine in the web build.
pub fn backends() -> Vec<Backend> {
    [Backend::Luna, Backend::Browser]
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

/// Runs `f` with the trusted script modules this thread adds running on `backend`; its
/// sandboxed modules and evals run on `luna-js`. Adding a module on a backend this build lacks
/// fails.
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

/// How the loads of trusted script modules on a thread use the typed tier, whatever
/// `ScriptSettings.jit` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jit {
    /// Never.
    Off,
    /// Always, and a load waits for its code and links it before it returns, as a frame
    /// boundary does for code a load under [`Jit::Hold`] left compiling. On the web nothing can
    /// wait: the page compiles between calls, and the code is linked at a frame boundary after.
    Wait,
    /// Always, and no code is linked at a frame boundary: every function stays interpreted.
    Hold,
}

/// Runs `f` with the loads and frames of trusted script modules on this thread using the
/// typed tier as `mode` says. A build without the typed tier never uses it.
pub fn with_jit<R>(mode: Jit, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Jit>);
    impl Drop for Restore {
        fn drop(&mut self) {
            JIT.set(self.0);
        }
    }
    let _restore = Restore(JIT.replace(Some(mode)));
    f()
}

/// The mode [`with_jit`] set on this thread.
pub(crate) fn jit() -> Option<Jit> {
    JIT.get()
}

/// Whether this build carries the typed tier natively, which [`with_jit`] turns on.
pub const TIER: bool = cfg!(all(feature = "jit", not(target_arch = "wasm32")));

/// How many script modules' typed-tier code is in memory in this process.
pub fn jit_modules() -> usize {
    #[cfg(all(feature = "jit", not(target_arch = "wasm32")))]
    return luna_jit::live();
    #[cfg(not(all(feature = "jit", not(target_arch = "wasm32"))))]
    0
}

/// Keeps why a module's typed-tier compile failed, for [`jit_failures`].
#[cfg_attr(not(feature = "jit"), allow(dead_code))]
pub(crate) fn jit_failed(why: String) {
    JIT_FAILURES.with_borrow_mut(|all| all.push(why));
}

/// Keeps how long each function of code that landed on this thread took to compile.
#[cfg_attr(not(feature = "jit"), allow(dead_code))]
pub(crate) fn jit_landed(times: &[std::time::Duration]) {
    JIT_TIMES.with_borrow_mut(|all| all.extend(times));
    JIT_COMPILES.set(JIT_COMPILES.get() + times.len());
}

/// How many functions the typed-tier code that landed on this thread compiled: every typed
/// function of a module at each of its loads.
pub fn jit_compiles() -> usize {
    JIT_COMPILES.get()
}

/// How long each function of the typed-tier code that landed on this thread took to compile,
/// since the last call. On the web the page compiles a load's functions as one module: one
/// time per load, from the load until its functions were linked.
pub fn jit_compile_times() -> Vec<std::time::Duration> {
    JIT_TIMES.take()
}

/// Why the typed tier compiled nothing for a module this thread loaded, and why the compiles
/// that landed on this thread failed, since the last call.
pub fn jit_failures() -> Vec<String> {
    JIT_FAILURES.take()
}

thread_local! {
    static JIT: Cell<Option<Jit>> = const { Cell::new(None) };
    static JIT_FAILURES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static JIT_COMPILES: Cell<usize> = const { Cell::new(0) };
    static JIT_TIMES: RefCell<Vec<std::time::Duration>> = const { RefCell::new(Vec::new()) };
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
/// `None`; and with the typed tier as `jit` says.
fn with_form<R>(module: &str, library: Option<Value>, jit: Jit, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<(String, Option<Value>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORM.set(self.0.take());
        }
    }
    let _restore = Restore(FORM.replace(Some((module.to_string(), library))));
    with_jit(jit, f)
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
    with_form(&module, reference.clone(), Jit::Off, || {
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
    // The other forms: the same checks with the module's library and, in a build that
    // carries it, through the typed tier, and each test in every form with the same result,
    // Registry, events and faults.
    let mut forms = Vec::new();
    match linked {
        Some(entry) => forms.push(("compiled", Some(entry), Jit::Off)),
        None => match build(make_app, dir, &found) {
            Ok(built) => {
                let entry = json!({ "file": built.library.display().to_string() });
                forms.push(("compiled", Some(entry), Jit::Off));
            }
            Err(why) => problems.push(format!("building the library of `{module}`: {why}")),
        },
    }
    if cfg!(all(feature = "jit", not(target_arch = "wasm32"))) {
        forms.push(("typed tier", reference.clone(), Jit::Wait));
    }
    for (form, library, jit) in &forms {
        let named = |r: Result<(), Vec<String>>| {
            let found = r.err().unwrap_or_default().into_iter();
            found.map(move |p| format!("{form}: {p}"))
        };
        with_form(&module, library.clone(), *jit, || {
            with_backend(Backend::Luna, || {
                problems.extend(named(check_module(make_app, &module)));
                problems.extend(named(check_docs(make_app, &module).map(drop)));
                let app = make_app();
                if app.capabilities().of_module(&module).next().is_some() {
                    problems.extend(named(check_capabilities(make_app, &module)));
                }
            })
        });
    }
    problems.extend(compare_forms(
        make_app,
        &module,
        &source,
        &found.tests,
        (reference, &forms),
    ));
    problems.extend(jit_failures());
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
            true => luna_tsc::entry(&dir.join(&name)).ok(),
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
) -> Result<luna_tsc::testing::Built, String> {
    let dir = dir.as_ref();
    build(&make_app, dir, &find(dir)?)
}

/// The script module in directory `dir` (as [`check_script_module`] finds it) as the compiler
/// takes it: its files, and the contract modules and API tables of the App `make_app` builds,
/// which adds the module.
pub fn module(
    make_app: impl Fn() -> App,
    dir: impl AsRef<Path>,
) -> Result<luna_tsc::Module, String> {
    let dir = dir.as_ref();
    gather(&make_app, dir, &find(dir)?)
}

fn build(
    make_app: &impl Fn() -> App,
    dir: &Path,
    found: &Found,
) -> Result<luna_tsc::testing::Built, String> {
    luna_tsc::testing::build(&gather(make_app, dir, found)?, &found.manifest)
}

fn gather(
    make_app: &impl Fn() -> App,
    dir: &Path,
    found: &Found,
) -> Result<luna_tsc::Module, String> {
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
    Ok(luna_tsc::Module {
        name: found.module.clone(),
        files: program.sources.clone(),
        contracts: contracts.collect(),
        provides,
    })
}

/// What a test leaves: its result (a failure's message and the position it names first), the
/// Registry's hash with its events, and the module's state and error.
type Outcome = (Result<String, String>, u64, String);

/// A form a module's tests run in beside interpreted: its name, the library its loads link
/// (an entry of the `LIBRARIES` blob) and how they use the typed tier.
type CompiledForm = (&'static str, Option<Value>, Jit);

/// Runs each test of `files` on `luna-js` interpreted (with the library `reference` names,
/// for a module crate's Rust part) and in each of `forms`, all with luna.math; each
/// difference is a problem.
fn compare_forms(
    make_app: &impl Fn() -> App,
    module: &str,
    source: &Source,
    files: &[String],
    (reference, forms): (Option<Value>, &[CompiledForm]),
) -> Vec<String> {
    let mut problems = Vec::new();
    let run = |library: Option<Value>, jit: Jit, file: &str, name: &str| -> Outcome {
        with_form(module, library, jit, || {
            with_backend(Backend::Luna, || {
                let mut app = make_app();
                let platform = app.module(module).map(|m| m.manifest.determinism);
                let platform = platform == Some(Determinism::Platform);
                let r = crate::eval::test(&mut app, source, file, name, platform, true);
                let first = |e: String| e.lines().take(2).collect::<Vec<_>>().join("\n");
                let state = format!("{:?}", app.module_state(module));
                (r.map_err(first), hash(&mut app), state)
            })
        })
    };
    for file in files {
        let names = run(reference.clone(), Jit::Off, file, "")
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
            let interpreted = run(reference.clone(), Jit::Off, file, &name);
            for (form, library, jit) in forms {
                let other = run(library.clone(), *jit, file, &name);
                if interpreted != other {
                    problems.push(format!(
                        "{file}: {name}: the {form} form differs: interpreted {interpreted:?}, \
                         {form} {other:?}"
                    ));
                }
            }
        }
    }
    problems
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
/// import its other files) and run on `luna-js`, with `luna.math` for `Math` when the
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
