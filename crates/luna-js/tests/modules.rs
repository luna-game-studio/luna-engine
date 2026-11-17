//! Modules: source text module records, their linking and evaluation with top-level `await`,
//! namespace objects, `import.meta`, `import()`, import attributes and JSON modules, loaded
//! from the embedder through `Host::load_module`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_js::embed::{Host as Embedder, ModuleSource};
use luna_js::testing::Host;

/// An embedder that serves named sources, records each load it is asked for, and fills
/// `import.meta` with the module's name.
#[derive(Clone, Default)]
struct Sources {
    files: Arc<Mutex<HashMap<String, String>>>,
    loads: Arc<Mutex<Vec<String>>>,
}

impl Sources {
    fn with(files: &[(&str, &str)]) -> Sources {
        let sources = Sources::default();
        for (name, text) in files {
            sources
                .files
                .lock()
                .unwrap()
                .insert(name.to_string(), text.to_string());
        }
        sources
    }

    fn loads(&self) -> Vec<String> {
        self.loads.lock().unwrap().clone()
    }
}

impl Embedder for Sources {
    fn load_module(
        &mut self,
        referrer: &str,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        let shown: Vec<String> = attributes.iter().map(|(k, v)| format!("{k}={v}")).collect();
        self.loads
            .lock()
            .unwrap()
            .push(format!("{referrer} -> {specifier} {}", shown.join(",")));
        let name = specifier.trim_start_matches("./").to_string();
        match self.files.lock().unwrap().get(&name) {
            Some(text) => Ok(ModuleSource {
                name,
                text: text.clone(),
            }),
            None => Err(format!("no module called '{name}'")),
        }
    }

    fn import_meta(&mut self, module: &str) -> Vec<(String, String)> {
        vec![("url".to_string(), format!("test:{module}"))]
    }
}

/// Runs `main` as a module over `files` and drains the jobs: what it printed, or what its
/// evaluation was rejected with.
fn run(files: &[(&str, &str)], main: &str) -> Result<String, String> {
    run_with(Sources::with(files), main)
}

fn run_with(sources: Sources, main: &str) -> Result<String, String> {
    let mut host = Host::new();
    host.rt.set_host(Box::new(sources));
    let ran = host.run_module("main.js", main);
    let printed = host.take_output();
    match ran {
        Ok(_) => Ok(printed),
        Err(thrown) => Err(format!("{}{printed}", host.describe(&thrown))),
    }
}

#[test]
fn a_cycle_sees_hoisted_function_declarations_and_a_tdz_error_for_an_uninitialised_let() {
    let a = "import { b, late } from './b.js';
             export function f() { return 'f'; }
             export let x = 1;
             print(b);";
    let b = "import { f, x } from './a.js';
             export const b = f();
             let caught;
             try { x; } catch (e) { caught = e.constructor.name; }
             print(caught);
             export let late = 2;";
    let printed = run(&[("a.js", a), ("b.js", b)], "import './a.js';").unwrap();
    assert_eq!(printed, "ReferenceError\nf\n");
}

#[test]
fn top_level_await_evaluates_the_graph_in_ecma_262_s_asynchronous_order() {
    // A diamond: main imports left and right, both import bottom; bottom and left await.
    let bottom = "print('bottom start'); await 0; print('bottom end');";
    let left = "import './bottom.js'; print('left start'); await 0; print('left end');";
    let right = "import './bottom.js'; print('right');";
    let main = "import './left.js'; import './right.js'; print('main');";
    let printed = run(
        &[
            ("bottom.js", bottom),
            ("left.js", left),
            ("right.js", right),
        ],
        main,
    )
    .unwrap();
    assert_eq!(
        printed,
        "bottom start\nbottom end\nleft start\nright\nleft end\nmain\n"
    );
}

#[test]
fn a_rejected_top_level_await_rejects_every_importer_with_the_same_error() {
    let failing = "export const e = new Error('once'); globalThis.thrown = e; await 0; throw e;";
    let one = "import './failing.js'; print('never one');";
    let two = "import './failing.js'; print('never two');";
    let main = "import('./one.js').catch(e => print('one', e === globalThis.thrown));
                import('./two.js').catch(e => print('two', e === globalThis.thrown));";
    let printed = run(
        &[("failing.js", failing), ("one.js", one), ("two.js", two)],
        main,
    )
    .unwrap();
    assert_eq!(printed, "one true\ntwo true\n");
}

#[test]
fn a_module_that_failed_to_evaluate_fails_again_on_the_next_import_without_running() {
    let failing = "print('ran'); throw new TypeError('bad');";
    let main = "import('./failing.js').catch(e => {
                    print('first', e.constructor.name);
                    return import('./failing.js');
                }).catch(e => print('second', e.constructor.name));";
    let printed = run(&[("failing.js", failing)], main).unwrap();
    assert_eq!(printed, "ran\nfirst TypeError\nsecond TypeError\n");
}

#[test]
fn export_star_as_ns_and_string_export_names_resolve() {
    let inner = "export const a = 1; const b = 2; export { b as 'a b' };";
    let middle = "export * as ns from './inner.js'; export { 'a b' as c } from './inner.js';";
    let main = "import { ns, c } from './middle.js'; import { 'a b' as d } from './inner.js';
                print(ns.a, ns['a b'], c, d);";
    let printed = run(&[("inner.js", inner), ("middle.js", middle)], main).unwrap();
    assert_eq!(printed, "1 2 2 2\n");
}

#[test]
fn an_ambiguous_star_export_is_left_out_of_the_namespace_and_an_explicit_import_of_it_is_a_syntax_error()
 {
    let one = "export const x = 1; export const y = 1;";
    let two = "export const x = 2;";
    let both = "export * from './one.js'; export * from './two.js';";
    let files = [("one.js", one), ("two.js", two), ("both.js", both)];
    let printed = run(
        &files,
        "import * as ns from './both.js'; print(Object.keys(ns), 'x' in ns);",
    )
    .unwrap();
    assert_eq!(printed, "y false\n");
    let failed = run(&files, "import { x } from './both.js';").unwrap_err();
    assert!(failed.starts_with("SyntaxError"), "{failed}");
}

#[test]
fn namespace_objects_have_a_null_prototype_sorted_keys_and_are_not_extensible() {
    let m = "export const b = 1, a = 2, Z = 3; export default 4;";
    let main = "import * as ns from './m.js';
                print(Object.getPrototypeOf(ns), Reflect.ownKeys(ns).map(String).join(),
                      Object.isExtensible(ns), ns[Symbol.toStringTag],
                      Reflect.set(ns, 'a', 5), Reflect.deleteProperty(ns, 'a'),
                      Reflect.defineProperty(ns, 'a', { value: 2 }),
                      JSON.stringify(Object.getOwnPropertyDescriptor(ns, 'a')));";
    let printed = run(&[("m.js", m)], main).unwrap();
    assert_eq!(
        printed,
        "null Z,a,b,default,Symbol(Symbol.toStringTag) false Module false false true \
         {\"value\":2,\"writable\":true,\"enumerable\":true,\"configurable\":false}\n"
    );
}

#[test]
fn a_namespace_reads_live_bindings_and_throws_for_one_in_its_tdz() {
    let a = "import * as self from './a.js';
             let caught;
             try { self.later; } catch (e) { caught = e.constructor.name; }
             print(caught, 'later' in self);
             export let later = 1;
             export var count = 0;
             export function bump() { count++; }";
    let main = "import * as a from './a.js'; a.bump(); a.bump(); print(a.count, a.later);";
    let printed = run(&[("a.js", a)], main).unwrap();
    assert_eq!(printed, "ReferenceError true\n2 1\n");
}

#[test]
fn dynamic_import_resolves_through_the_host_with_its_referrer_and_settles_in_a_job() {
    let sources = Sources::with(&[("dir/m.js", "export const v = 'loaded';")]);
    let main = "const p = import('./dir/m.js');
                print('sync', p instanceof Promise);
                p.then(ns => print(ns.v));
                Promise.resolve().then(() => print('earlier job'));";
    let printed = run_with(sources.clone(), main).unwrap();
    assert_eq!(printed, "sync true\nearlier job\nloaded\n");
    assert_eq!(sources.loads(), ["main.js -> ./dir/m.js "]);
}

#[test]
fn each_load_asks_the_host_and_a_name_the_realm_loaded_is_the_same_module() {
    let sources = Sources::with(&[
        ("m.js", "print('evaluated'); export default 1;"),
        ("d.json", "{\"a\": 1}"),
    ]);
    let main = "import a from './m.js'; import b from './m.js';
                import j from './d.json' with { type: 'json' };
                import k from './d.json' with { type: 'json' };
                const again = await import('./m.js');
                print(a === b, j === k, again.default);";
    let printed = run_with(sources.clone(), main).unwrap();
    assert_eq!(printed, "evaluated\ntrue true 1\n");
    // A module's requests are asked for once; `import()` asks again.
    let loads = [
        "main.js -> ./m.js ",
        "main.js -> ./d.json type=json",
        "main.js -> ./m.js ",
    ];
    assert_eq!(sources.loads(), loads);
}

#[test]
fn json_modules_need_the_type_json_attribute_and_export_the_parsed_value_as_default() {
    let files = [("d.json", "{\"list\": [1, 2], \"s\": \"x\"}")];
    let main = "import d from './d.json' with { type: 'json' };
                import * as ns from './d.json' with { type: 'json' };
                print(d.list.length, d.s, Object.keys(ns));";
    assert_eq!(run(&files, main).unwrap(), "2 x default\n");
    // Without the attribute the text is a module of JavaScript, which this is not.
    let failed = run(&files, "import d from './d.json';").unwrap_err();
    assert!(failed.starts_with("SyntaxError"), "{failed}");
}

#[test]
fn an_unknown_import_attribute_key_fails_the_load_with_a_syntax_error() {
    let files = [("m.js", "export default 1;")];
    let failed = run(&files, "import m from './m.js' with { kind: 'x' };").unwrap_err();
    assert!(failed.starts_with("SyntaxError"), "{failed}");
    let main = "import('./m.js', { with: { kind: 'x' } }).catch(e => print(e.constructor.name));";
    assert_eq!(run(&files, main).unwrap(), "SyntaxError\n");
}

#[test]
fn import_meta_is_one_object_per_module_filled_by_the_host_once() {
    let m = "export const meta = import.meta; export function again() { return import.meta; }";
    let main = "import { meta, again } from './m.js';
                print(meta === again(), meta === import.meta, Object.getPrototypeOf(meta),
                      meta.url, import.meta.url);";
    let printed = run(&[("m.js", m)], main).unwrap();
    assert_eq!(printed, "true false null test:m.js test:main.js\n");
}

#[test]
fn a_load_error_from_the_host_reaches_the_importer_with_its_message() {
    let failed = run(&[], "import './missing.js';").unwrap_err();
    assert!(failed.contains("no module called 'missing.js'"), "{failed}");
    let main = "import('./missing.js').catch(e => print(e.message));";
    assert_eq!(run(&[], main).unwrap(), "no module called 'missing.js'\n");
}

/// An embedder whose `import.meta` has `count` properties.
#[derive(Clone)]
struct Meta {
    sources: Sources,
    count: usize,
}

impl Embedder for Meta {
    fn load_module(
        &mut self,
        referrer: &str,
        specifier: &str,
        attributes: &[(String, String)],
    ) -> Result<ModuleSource, String> {
        self.sources.load_module(referrer, specifier, attributes)
    }

    fn import_meta(&mut self, _: &str) -> Vec<(String, String)> {
        (0..self.count)
            .map(|n| (format!("p{n}"), String::new()))
            .collect()
    }
}

/// The fuel `main` takes as a module over `files`, its jobs and what it owes included,
/// after `setup` ran as a script.
fn fuel_of(files: &[(&str, String)], setup: &str, main: &str, meta: usize) -> u64 {
    let limits = luna_js::limits::Limits {
        fuel: luna_js::limits::Fuel::Units(1 << 40),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, text)| (*name, text.as_str()))
        .collect();
    let sources = Sources::with(&files);
    host.rt.set_host(Box::new(Meta {
        sources,
        count: meta,
    }));
    host.run("setup.js", setup).unwrap();
    host.run("empty.js", "").unwrap();
    let before = host.rt.fuel_used();
    // What the evaluation is rejected with does not matter here.
    let _ = host.run_module("main.js", main);
    host.run("empty.js", "").unwrap();
    host.rt.fuel_used() - before
}

/// `count` module names and texts: `make(n)` is the text of the `n`th, `m{n}.js`.
fn many(count: usize, make: impl Fn(usize) -> String) -> Vec<(String, String)> {
    (0..count).map(|n| (format!("m{n}.js"), make(n))).collect()
}

fn borrowed(files: &[(String, String)]) -> Vec<(&str, String)> {
    files
        .iter()
        .map(|(name, text)| (name.as_str(), text.clone()))
        .collect()
}

#[test]
fn each_module_a_graph_loads_and_evaluates_costs_a_unit_for_each() {
    // Empty modules: compiling them costs nothing. What is left is about 11 units each: a
    // unit the load, a unit each step of the walk to it and on from it, a unit the
    // evaluation.
    const COUNT: usize = 1000;
    let files = many(COUNT, |_| String::new());
    let imports: String = (0..COUNT).map(|n| format!("import './m{n}.js';")).collect();
    let loaded = fuel_of(&borrowed(&files), "", &imports, 0);
    let unloaded = fuel_of(&borrowed(&files), "", &format!("/*{imports}*/"), 0);
    let each = (loaded - unloaded) as f64 / COUNT as f64;
    assert!(each >= 10.5, "{each} units for each module");
}

#[test]
fn compiling_a_module_costs_a_unit_a_byte_of_its_text() {
    const BYTES: usize = 1 << 20;
    let long = [("m.js", format!("/*{}*/", "a".repeat(BYTES)))];
    let short = [("m.js", "/**/".to_string())];
    let main = "import './m.js';";
    let compiled = fuel_of(&long, "", main, 0) - fuel_of(&short, "", main, 0);
    assert!(compiled >= BYTES as u64, "{compiled}");
}

#[test]
fn resolving_an_import_through_star_exports_costs_a_unit_a_module() {
    const DEPTH: usize = 200;
    let files = many(DEPTH + 1, |n| match n {
        DEPTH => "export const x = 1;".to_string(),
        n => format!("export * from './m{}.js';", n + 1),
    });
    let named = fuel_of(&borrowed(&files), "", "import { x } from './m0.js';", 0);
    let plain = fuel_of(&borrowed(&files), "", "import       './m0.js';", 0);
    assert!(named - plain >= DEPTH as u64, "{}", named - plain);
}

#[test]
fn a_namespace_costs_a_unit_a_name_to_list_resolve_and_sort_and_its_keys_a_unit_each() {
    const NAMES: usize = 1000;
    let exports: Vec<String> = (0..NAMES).map(|n| format!("a{n} = {n}")).collect();
    let files = [("m0.js", format!("export const {};", exports.join(", ")))];
    let namespace = fuel_of(&files, "", "import * as ns from './m0.js';", 0);
    let plain = fuel_of(&files, "", "import         './m0.js';     ", 0);
    let made = namespace - plain;
    assert!(made >= 3 * NAMES as u64, "{made}");
    let keys = fuel_of(
        &files,
        "",
        "import * as ns from './m0.js'; Reflect.ownKeys(ns);",
        0,
    );
    let none = fuel_of(
        &files,
        "",
        "import * as ns from './m0.js'; Reflect.ownKeys({});",
        0,
    );
    assert!(keys - none >= NAMES as u64, "{}", keys - none);
}

#[test]
fn binding_imports_costs_a_unit_an_import_and_a_unit_a_slot() {
    const NAMES: usize = 1000;
    let exports: Vec<String> = (0..NAMES).map(|n| format!("a{n} = {n}")).collect();
    let files = [("m0.js", format!("export const {};", exports.join(", ")))];
    let names: Vec<String> = (0..NAMES).map(|n| format!("a{n}")).collect();
    let list = names.join(", ");
    let imported = fuel_of(
        &files,
        "",
        &format!("import {{ {list} }} from './m0.js';"),
        0,
    );
    // The same text, compiled alike, with the names in a comment.
    let plain = fuel_of(&files, "", &format!("import /*{list}*/ './m0.js';"), 0);
    // A unit each to resolve, to bind and to make the binding's slot.
    let bound = imported - plain;
    assert!(bound >= 3 * NAMES as u64, "{bound}");
}

#[test]
fn modules_an_awaiting_module_leaves_ready_cost_a_unit_each_when_it_settles() {
    const PARENTS: usize = 2000;
    let parents = |leaf: &str| {
        let mut files = many(PARENTS, |_| "import './leaf.js';".to_string());
        files.push(("leaf.js".to_string(), leaf.to_string()));
        files
    };
    let imports: String = (0..PARENTS)
        .map(|n| format!("import './m{n}.js';"))
        .collect();
    let fulfilled = fuel_of(&borrowed(&parents("await 0;")), "", &imports, 0);
    let at_once = fuel_of(&borrowed(&parents("0;      ")), "", &imports, 0);
    // A unit each to gather and to leave ready.
    assert!(
        fulfilled - at_once >= 2 * PARENTS as u64 - 100,
        "{}",
        fulfilled - at_once
    );
    let rejected = fuel_of(&borrowed(&parents("await 0; throw 1;")), "", &imports, 0);
    let thrown = fuel_of(&borrowed(&parents("throw 1;         ")), "", &imports, 0);
    // A unit each to reject, to evaluate and to leave ready.
    assert!(
        rejected - thrown >= 3 * PARENTS as u64 - 100,
        "{}",
        rejected - thrown
    );
}

#[test]
fn import_attributes_cost_a_unit_a_key_and_import_meta_a_unit_a_property() {
    const KEYS: usize = 5000;
    let files = [("m.js", String::new())];
    let setup = format!(
        "var big = {{}}; for (var i = 0; i < {KEYS}; i++) big['k' + i] = 'x'; var small = {{}};"
    );
    let many = fuel_of(
        &files,
        &setup,
        "import('./m.js', { with: big }).catch(() => {});",
        0,
    );
    let few = fuel_of(
        &files,
        &setup,
        "import('./m.js', { with: small }).catch(() => {});",
        0,
    );
    // A unit a key to list them, and a unit a key to read it; the source is shorter.
    assert!(many - few >= 2 * KEYS as u64 - 100, "{}", many - few);
    let meta = fuel_of(&files, "", "import.meta;", KEYS);
    let none = fuel_of(&files, "", "0;          ", KEYS);
    assert!(meta - none >= KEYS as u64, "{}", meta - none);
}

#[test]
fn a_json_module_costs_a_unit_for_each_64_bytes_of_its_text() {
    const BYTES: usize = 1 << 20;
    let long = [("d.json", format!("\"{}\"", "a".repeat(BYTES)))];
    let short = [("d.json", "\"\"".to_string())];
    let main = "import d from './d.json' with { type: 'json' };";
    let parsed = fuel_of(&long, "", main, 0) - fuel_of(&short, "", main, 0);
    assert!(parsed >= (BYTES / 64) as u64, "{parsed}");
}

#[test]
fn a_graph_deeper_than_the_re_entries_allowed_is_a_range_error() {
    // Deep enough to overflow the published native stack were the depth not bounded.
    const DEPTH: usize = 20_000;
    let files = many(DEPTH + 1, |n| match n {
        DEPTH => "export const x = 1;".to_string(),
        n => format!("export * from './m{}.js';", n + 1),
    });
    let thread = std::thread::Builder::new().stack_size(luna_js::limits::NATIVE_STACK);
    // On a thread of the published stack: without the bound, the walk overflows it.
    let failed = thread
        .spawn(move || {
            let files: Vec<(&str, &str)> = files
                .iter()
                .map(|(n, t)| (n.as_str(), t.as_str()))
                .collect();
            run(&files, "import { x } from './m0.js';").unwrap_err()
        })
        .unwrap()
        .join()
        .unwrap();
    assert!(failed.starts_with("RangeError"), "{failed}");
}

/// A runtime with fuel to count, whose embedder serves `files`.
fn counted(files: &[(String, String)]) -> Host {
    let limits = luna_js::limits::Limits {
        fuel: luna_js::limits::Fuel::Units(1 << 40),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    host.rt.set_host(Box::new(Sources::with(&files)));
    host
}

/// The fuel and the time `main`, a module, takes on `host`.
fn spent(host: &mut Host, name: &str, main: &str) -> (u64, std::time::Duration) {
    let (before, started) = (host.rt.fuel_used(), std::time::Instant::now());
    host.run_module(name, main).unwrap();
    (host.rt.fuel_used() - before, started.elapsed())
}

/// `count` leaves, `m{n}.js` exporting `x{n}`, and `star.js`, which exports all of them.
fn stars(count: usize) -> Vec<(String, String)> {
    let mut files = many(count, |n| format!("export const x{n} = {n};"));
    let star: String = (0..count)
        .map(|n| format!("export * from './m{n}.js';\n"))
        .collect();
    files.push(("star.js".to_string(), star));
    files
}

#[test]
fn a_namespace_over_many_star_exports_takes_time_in_step_with_its_charge() {
    let mut host = counted(&stars(3000));
    let main = "import * as ns from './star.js'; print(Object.keys(ns).length);";
    let (fuel, time) = spent(&mut host, "main.js", main);
    assert_eq!(host.take_output(), "3000\n");
    let each = time.as_nanos() as f64 / fuel as f64;
    // Measured: about 0.4 µs a unit when each walk looked in a list of the modules seen.
    assert!(each < 150.0, "{each} ns a unit over {fuel} units");
}

#[test]
fn reading_an_export_of_a_namespace_resolves_nothing_again() {
    const READS: u64 = 5000;
    let mut host = counted(&stars(2000));
    host.run_module(
        "main.js",
        "import * as ns from './star.js'; globalThis.ns = ns;",
    )
    .unwrap();
    let mut fuel = |work: &str| {
        let before = host.rt.fuel_used();
        host.run("reads.js", work).unwrap();
        host.rt.fuel_used() - before
    };
    let reads = fuel(&format!("for (var i = 0; i < {READS}; i++) ns.x1999;"));
    let plain = fuel(&format!(
        "var o = {{ x1999: 0 }}; for (var i = 0; i < {READS}; i++) o.x1999;"
    ));
    assert!(reads < plain + 10 * READS, "{reads} against {plain}");
}

#[test]
fn importing_a_loaded_graph_again_walks_none_of_it() {
    const LEAVES: usize = 5000;
    let mut files = many(LEAVES, |n| format!("export const x{n} = {n};"));
    let wide: String = (0..LEAVES)
        .map(|n| format!("import './m{n}.js';\n"))
        .collect();
    files.push(("wide.js".to_string(), wide));
    let mut host = counted(&files);
    host.run_module("main.js", "await import('./wide.js');")
        .unwrap();
    let started = std::time::Instant::now();
    host.run(
        "again.js",
        "for (var i = 0; i < 300; i++) import('./wide.js');",
    )
    .unwrap();
    let time = started.elapsed();
    // Measured: about 0.6 s when each import walked the graph again.
    assert!(time.as_millis() < 100, "{time:?}");
    let before = host.rt.fuel_used();
    host.run(
        "again.js",
        "for (var i = 0; i < 300; i++) import('./wide.js');",
    )
    .unwrap();
    let fuel = host.rt.fuel_used() - before;
    assert!(fuel < 300 * 100, "{fuel} units");
}

#[test]
fn modules_waiting_in_a_chain_longer_than_the_re_entries_allowed_settle() {
    // A chain of 200 under an awaiting module, then 100 more over it: none is deeper than the
    // re-entries allowed, but 300 wait for the one at the bottom.
    let chains = |bottom: &str| {
        let mut files = many(200, |n| match n {
            0 => bottom.to_string(),
            n => format!(
                "import {{ v as w }} from './m{}.js'; export const v = w + 1;",
                n - 1
            ),
        });
        for n in 0..100 {
            let below = match n {
                0 => "m199".to_string(),
                n => format!("b{}", n - 1),
            };
            let text = format!("import {{ v as w }} from './{below}.js'; export const v = w + 1;");
            files.push((format!("b{n}.js"), text));
        }
        files
    };
    let main = "var shown = ns => print('v', ns.v), failed = e => print('rejected', e.message);
                import('./m199.js').then(shown, failed);
                import('./b99.js').then(shown, failed);";
    let mut host = counted(&chains("await 0; export const v = 0;"));
    host.run_module("main.js", main).unwrap();
    assert_eq!(host.take_output(), "v 199\nv 299\n");
    let mut host = counted(&chains(
        "await 0; throw new Error('bottom'); export const v = 0;",
    ));
    host.run_module("main.js", main).unwrap();
    assert_eq!(host.take_output(), "rejected bottom\nrejected bottom\n");
}

#[test]
fn the_namespace_s_sort_costs_a_unit_for_each_64_code_units_it_compares() {
    const NAMES: usize = 1000;
    const LENGTH: usize = 2000;
    let prefix = "a".repeat(LENGTH);
    // Out of order, so that the sort compares about log2(1000) times a name.
    let exports: String = (0..NAMES)
        .map(|n| format!("export const {prefix}{:04} = 0;\n", n * 7919 % NAMES))
        .collect();
    let files = [("m0.js", exports)];
    let namespace = fuel_of(&files, "", "import * as ns from './m0.js';", 0);
    let plain = fuel_of(&files, "", "import         './m0.js';     ", 0);
    // At least 8 comparisons a name, each of 2,000 code units.
    let compared = (NAMES * 8 * LENGTH / 64) as u64;
    assert!(namespace - plain >= compared, "{}", namespace - plain);
}

#[test]
fn running_a_module_with_the_name_of_a_loaded_one_is_an_error() {
    let mut host = Host::new();
    host.rt.set_host(Box::new(Sources::with(&[])));
    host.run_module("main.js", "print('first');").unwrap();
    let thrown = host.run_module("main.js", "print('second');").unwrap_err();
    let described = host.describe(&thrown);
    assert!(described.starts_with("TypeError"), "{described}");
    assert_eq!(host.take_output(), "first\n");
}

#[test]
fn messages_show_at_most_the_start_of_a_long_specifier_or_attribute() {
    let mut host = Host::new();
    host.run(
        "long.js",
        "var long = 'k'.repeat(100000), lengths = [];
         var keep = e => lengths.push(e.message.length);
         import(long).catch(keep);
         import('x', { with: { [long]: 'v' } }).catch(keep);
         import('x', { with: { type: long } }).catch(keep);",
    )
    .unwrap();
    host.run(
        "show.js",
        "print(lengths.length, Math.max(...lengths) < 400);",
    )
    .unwrap();
    assert_eq!(host.take_output(), "3 true\n");
}

/// What `main`, run as a module over `files` with `fuel` units, ends with.
fn ended_with(
    files: &[(&str, &str)],
    main: &str,
    fuel: u64,
) -> Result<(), Option<luna_js::limits::Terminated>> {
    let limits = luna_js::limits::Limits {
        fuel: luna_js::limits::Fuel::Units(fuel),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    host.rt.set_host(Box::new(Sources::with(files)));
    host.run_module("main.js", main)
        .map(drop)
        .map_err(|thrown| thrown.terminated)
}

#[test]
fn a_module_that_runs_out_of_fuel_ends_the_call_wherever_it_runs() {
    use luna_js::limits::Terminated;
    let looping = "for (;;);";
    // The body of the module run.
    assert_eq!(
        ended_with(&[], looping, 100_000),
        Err(Some(Terminated::Fuel))
    );
    // A module a script imports.
    let files = [("loop.js", looping)];
    let script = "import('./loop.js');";
    assert_eq!(
        ended_with(&files, script, 100_000),
        Err(Some(Terminated::Fuel))
    );
    // A module that runs once the module it waits for settles, out of memory, which
    // what it made no longer holds once the call ends.
    let grows = "import './wait.js'; (function () { var a = []; for (;;) a.push([1, 2, 3]); })();";
    let files = [("wait.js", "await 0;"), ("grow.js", grows)];
    let limits = luna_js::limits::Limits {
        memory: Some(32 << 20),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    host.rt.set_host(Box::new(Sources::with(&files)));
    let thrown = host
        .run_module("main.js", "import './grow.js';")
        .unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
}

#[test]
fn an_import_that_runs_out_of_fuel_while_loading_or_linking_ends_the_call() {
    use luna_js::limits::Terminated;
    const NAMES: usize = 20_000;
    let exports: Vec<String> = (0..NAMES).map(|n| format!("x{n} = {n}")).collect();
    let names: Vec<String> = (0..NAMES).map(|n| format!("x{n}")).collect();
    let b = format!("export const {};", exports.join(", "));
    let a = format!("import {{ {} }} from './b.js';", names.join(", "));
    let files = [("a.js", a.as_str()), ("b.js", b.as_str())];
    let main = "import('./a.js');";
    let limits = luna_js::limits::Limits {
        fuel: luna_js::limits::Fuel::Units(1 << 40),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    host.rt.set_host(Box::new(Sources::with(&files)));
    host.run_module("main.js", main).unwrap();
    let all = host.rt.fuel_used();
    // Each budget short of the whole ends the call: loading, linking or evaluating.
    for budget in (1..100).map(|step| all * step / 100) {
        let ended = ended_with(&files, main, budget);
        assert_eq!(ended, Err(Some(Terminated::Fuel)), "{budget} of {all}");
    }
}

/// The accounted size after running `main` over `files` and letting go what it made.
fn kept_size(files: &[(&str, &str)], main: &str) -> u64 {
    let mut host = Host::new();
    host.rt.set_host(Box::new(Sources::with(files)));
    host.run_module("main.js", main).unwrap();
    host.rt.collect();
    host.rt.heap.accounted()
}

#[test]
fn a_module_record_counts_its_name_and_its_lists() {
    const NAME: usize = 1 << 20;
    let long = format!("{}.js", "n".repeat(NAME));
    let files = [
        (long.as_str(), "export const x = 0;"),
        ("short.js", "export const x = 0;"),
    ];
    let named = kept_size(&files, &format!("import '{long}';"));
    let short = kept_size(
        &files,
        &format!("import 'short.js';{}", " ".repeat(NAME - 5)),
    );
    // The record's name, and the realm's table's.
    assert!(named >= short + 2 * NAME as u64, "{named} against {short}");
    // An import a slot: the record's list of loaded modules and of its environment.
    const IMPORTS: usize = 10_000;
    let leaves = many(IMPORTS, |n| format!("export const x{n} = 0;"));
    let leaves: Vec<(&str, &str)> = leaves
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let all: String = (0..IMPORTS)
        .map(|n| format!("import {{ x{n} }} from './m{n}.js';\n"))
        .collect();
    let few: String = (0..IMPORTS)
        .map(|n| format!("import          './m{n}.js';\n"))
        .collect();
    let imported = kept_size(&leaves, &all);
    let plain = kept_size(&leaves, &few);
    // Each binding: a slot of the environment, a capture of each of the module's two
    // functions and its code; 33.7 bytes measured.
    assert!(
        imported >= plain + 33 * IMPORTS as u64,
        "{imported} against {plain}"
    );
}

/// Imports `q.js`, then `p.js`, which `q.js` imports, and prints how each ended.
const Q_THEN_P: &str = "import('./q.js').then(() => print('q loaded'), e => print('q failed'))
      .then(() => import('./p.js'))
      .then(() => print('p loaded'), e => print('p failed: ' + e.constructor.name));";

#[test]
fn a_graph_whose_load_failed_is_walked_again_by_the_next_import() {
    // `p.js`'s requests all load, but `q.js`, which it imports, fails on another: the next
    // import of `p.js` loads `q.js`'s requests again, and fails as the first did.
    let files = [
        ("q.js", "import './p.js'; export { x } from './missing.js';"),
        ("p.js", "import { x } from './q.js'; print('p sees ' + x);"),
    ];
    let printed = run(&files, Q_THEN_P).unwrap();
    assert_eq!(printed, "q failed\np failed: TypeError\n");
}

#[test]
fn no_module_of_a_graph_runs_while_a_module_of_it_is_missing() {
    let files = [
        (
            "q.js",
            "import './p.js'; import './missing.js'; export const y = 'Y';",
        ),
        ("p.js", "import { y } from './q.js'; print('p sees ' + y);"),
    ];
    let printed = run(&files, Q_THEN_P).unwrap();
    assert_eq!(printed, "q failed\np failed: TypeError\n");
}

#[test]
fn a_module_of_many_exports_takes_time_in_step_with_the_bytes_it_compiles() {
    const EXPORTS: usize = 100_000;
    let names: String = (0..EXPORTS).map(|n| format!("x as a{n}, ")).collect();
    let files = vec![("x.js".to_string(), "export const x = 0;".to_string())];
    let mut host = counted(&files);
    // Exports of its own and exports of another module's, each a short name.
    for (name, text) in [
        ("own.js", format!("const x = 0; export {{ {names} }};")),
        (
            "indirect.js",
            format!("export {{ {names} }} from './x.js';"),
        ),
    ] {
        let (fuel, time) = spent(&mut host, name, &text);
        assert!(
            fuel >= text.len() as u64,
            "{fuel} units for {} bytes",
            text.len()
        );
        let each = time.as_nanos() as f64 / fuel as f64;
        println!("{name}: {each} ns a unit over {fuel} units");
        // Measured: 59 to 71 ns a unit, with a unit an export charged besides or not.
        assert!(each < 150.0, "{name}: {each} ns a unit over {fuel} units");
    }
}
