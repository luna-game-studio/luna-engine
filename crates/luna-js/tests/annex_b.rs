//! Annex B's function declarations in blocks of global code, across the scripts of a realm:
//! the global `var` twin is made only where ECMA-262 B.3.2.2 lets it be, never with an
//! error.

use luna_js::testing::Host;

/// Runs each script in turn in one realm and returns what they printed; fails on an
/// exception.
fn printed(scripts: &[&str]) -> String {
    let mut host = Host::new();
    for script in scripts {
        if let Err(thrown) = host.run("test.js", script) {
            panic!("{script}: {}", host.describe(&thrown));
        }
    }
    host.take_output()
}

#[test]
fn a_global_lexical_binding_of_an_earlier_script_skips_the_twin() {
    let output = printed(&[
        "let lex = 1;",
        "{ function lex() {} print(typeof lex); } print(typeof lex, lex);",
    ]);
    assert_eq!(output, "function\nnumber 1\n");
}

#[test]
fn a_global_object_that_cannot_take_the_twin_skips_it() {
    let output = printed(&[
        "Object.preventExtensions(globalThis);",
        "{ function nonext() {} print(typeof nonext); } print(typeof globalThis.nonext, 'nonext' in globalThis);",
    ]);
    assert_eq!(output, "function\nundefined false\n");
}

#[test]
fn a_twin_the_global_object_can_take_is_made_and_updated() {
    let output = printed(&[
        "var before = typeof made;",
        "print(typeof made); { function made() { return 'made'; } } print(made());",
        "var d = Object.getOwnPropertyDescriptor(globalThis, 'made'); print(d.enumerable, d.configurable);",
    ]);
    assert_eq!(output, "undefined\nmade\ntrue false\n");
}

#[test]
fn a_twin_made_at_instantiation_is_set_even_when_its_property_was_deleted_since() {
    let output = printed(&[
        "globalThis.zz = 'pre';",
        "delete globalThis.zz; { function zz() {} } print(typeof zz, typeof globalThis.zz);",
    ]);
    assert_eq!(output, "function function\n");
}
