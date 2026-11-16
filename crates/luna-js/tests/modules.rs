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
        &[("bottom.js", bottom), ("left.js", left), ("right.js", right)],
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
fn the_host_loads_each_module_once_per_specifier_and_attributes() {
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
    assert_eq!(
        sources.loads(),
        ["main.js -> ./m.js ", "main.js -> ./d.json type=json"]
    );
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
