//! Realms: several in one runtime, each with its own intrinsics and global object, whose
//! functions keep the realm they were made in.

use luna_js::testing::Host;

/// Runs `source` with test262's `$262` and gives what it printed.
fn run(source: &str) -> String {
    let mut host = Host::new();
    host.install_262();
    if let Err(thrown) = host.run("realms.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn a_function_from_another_realm_throws_errors_of_its_own_realm() {
    let printed = run("var other = $262.createRealm().global;
         var has = other.Object.prototype.hasOwnProperty;
         try { has.call(null, 'x'); } catch (e) {
             print(e instanceof other.TypeError, e instanceof TypeError);
         }
         try { other.eval('null.x'); } catch (e) {
             print(e.constructor === other.TypeError);
         }");
    assert_eq!(printed, "true false\ntrue\n");
}

#[test]
fn get_function_realm_follows_bound_functions_and_proxies_to_the_target() {
    let printed = run("var other = $262.createRealm().global;
         var C = new other.Function();
         C.prototype = null;
         var target = new Proxy(C.bind(), {});
         var made = Reflect.construct(Array, [], target);
         print(Object.getPrototypeOf(made) === other.Array.prototype);
         var plain = Reflect.construct(Object, [], target);
         print(Object.getPrototypeOf(plain) === other.Object.prototype);");
    assert_eq!(printed, "true\ntrue\n");
}

#[test]
fn array_species_from_another_realm_uses_the_current_realms_array() {
    let printed = run("var other = $262.createRealm().global;
         var array = new other.Array(1, 2);
         var mapped = Array.prototype.map.call(array, function (x) { return x; });
         print(Object.getPrototypeOf(mapped) === Array.prototype);
         var sliced = other.Array.prototype.slice.call([1, 2]);
         print(Object.getPrototypeOf(sliced) === other.Array.prototype);");
    assert_eq!(printed, "true\ntrue\n");
}

#[test]
fn tagged_template_objects_are_cached_per_realm_and_site() {
    let printed = run("function tag(strings) { return strings; }
         function site() { return tag`a${1}b`; }
         var first = site(), again = site(), elsewhere = tag`a${1}b`;
         print(first === again, first === elsewhere);
         var other = $262.createRealm();
         var theirs = other.evalScript('function tag(s) { return s; } tag`a${1}b`');
         print(Object.getPrototypeOf(theirs) === other.global.Array.prototype,
               Object.isFrozen(theirs));");
    assert_eq!(printed, "true false\ntrue true\n");
}

#[test]
fn a_realm_made_by_create_realm_has_fresh_intrinsics_and_its_own_global() {
    let printed = run("var realm = $262.createRealm();
         var other = realm.global;
         print(other === globalThis, other.Array === Array,
               other.Object.prototype === Object.prototype);
         realm.evalScript('var made = 1; let lexical = 2;');
         print(other.made, typeof made, realm.evalScript('lexical'));
         print(other.$262 === realm, typeof realm.createRealm);");
    assert_eq!(printed, "false false false\n1 undefined 2\ntrue function\n");
}

#[test]
fn realms_nothing_keeps_are_freed_with_everything_they_made() {
    let mut host = Host::new();
    host.install_262();
    let setup = "
        function realms(count) {
            for (var i = 0; i < count; i++) {
                var other = $262.createRealm().global;
                var made = other.eval('var kept = { f: function () { return kept; } }; kept');
                made.back = { here: made, realm: other, Array: Array };
                other.Function('return 1')();
                other.mine = made.f;
            }
        }
        realms(1);";
    host.run("setup.js", setup).unwrap();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    host.run("realms.js", "realms(50);").unwrap();
    host.rt.collect();
    let after = host.rt.heap.accounted();
    assert!(after <= before + 1024, "{before} then {after}");
}

/// An embedder that serves `leaf.js`, whose array is made in the realm that loads it.
struct Leaf;

impl luna_js::embed::Host for Leaf {
    fn load_module(
        &mut self,
        _: &str,
        specifier: &str,
        _: &[(String, String)],
    ) -> Result<luna_js::embed::ModuleSource, String> {
        Ok(luna_js::embed::ModuleSource {
            name: specifier.trim_start_matches("./").to_string(),
            text: "export const array = [];".to_string(),
        })
    }
}

#[test]
fn each_realm_loads_its_own_modules() {
    let mut host = Host::new();
    host.install_262();
    host.rt.set_host(Box::new(Leaf));
    host.run(
        "realms.js",
        "var r1 = $262.createRealm(), r2 = $262.createRealm(), a1, a2;
         r1.evalScript('import(\"./leaf.js\")').then(ns => { a1 = ns.array; });
         r2.evalScript('import(\"./leaf.js\")').then(ns => { a2 = ns.array; });",
    )
    .unwrap();
    host.run(
        "show.js",
        "print(a1 === a2, a2 instanceof r2.global.Array, a2 instanceof r1.global.Array);",
    )
    .unwrap();
    assert_eq!(host.take_output(), "false true false\n");
}

#[test]
fn realms_that_imported_a_module_are_freed_under_a_cap() {
    let limits = luna_js::limits::Limits {
        memory: Some(64 << 20),
        ..Default::default()
    };
    let mut host = Host::with_limits(limits);
    host.install_262();
    host.rt.set_host(Box::new(Leaf));
    // Each run drains the jobs, which hold the realm until its import is done.
    for made in 0..10_000 {
        let realm = format!("$262.createRealm().evalScript('import(\"./leaf{made}.js\")');");
        if let Err(thrown) = host.run("realm.js", &realm) {
            panic!(
                "realm {made}: {:?} {}",
                thrown.terminated,
                host.describe(&thrown)
            );
        }
    }
}
