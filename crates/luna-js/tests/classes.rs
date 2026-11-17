//! Classes: the errors ECMA-262 gives for each misuse of a constructor, `super()`, a
//! heritage, a class binding and a private method.

use luna_js::testing::Host;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// The constructor's name of what `source`, an expression, throws.
fn thrown(source: &str) -> String {
    let script = format!(
        "try {{ {source}; print('nothing'); }} catch (error) {{ print(error.constructor.name); }}"
    );
    printed(&script).trim_end().to_string()
}

#[test]
fn calling_a_class_without_new_throws_a_type_error() {
    assert_eq!(thrown("class A {} A()"), "TypeError");
    assert_eq!(thrown("class A {} A.call({})"), "TypeError");
    assert_eq!(thrown("class B extends Object {} B()"), "TypeError");
}

#[test]
fn a_derived_constructor_that_returns_without_calling_super_throws_a_reference_error() {
    assert_eq!(
        thrown("class A {} class B extends A { constructor() {} } new B()"),
        "ReferenceError"
    );
    assert_eq!(
        thrown("class A {} class B extends A { constructor() { return; } } new B()"),
        "ReferenceError"
    );
    // An object returned instead of `this` needs no `super()`; a primitive is refused.
    assert_eq!(
        printed(
            "class A {} class B extends A { constructor() { return { b: 1 }; } } print(new B().b)"
        ),
        "1\n"
    );
    assert_eq!(
        thrown("class A {} class B extends A { constructor() { super(); return 1; } } new B()"),
        "TypeError"
    );
}

#[test]
fn calling_super_twice_throws_a_reference_error_after_the_second_construction() {
    let source = "
        var constructed = 0;
        class A { constructor() { constructed++; } }
        class B extends A { constructor() { super(); super(); } }
        try { new B(); } catch (error) { print(error.constructor.name, constructed); }";
    assert_eq!(printed(source), "ReferenceError 2\n");
}

#[test]
fn extending_a_non_constructor_throws_a_type_error_and_extending_null_makes_a_prototype_without_one()
 {
    assert_eq!(thrown("class A extends 1 {}"), "TypeError");
    assert_eq!(thrown("class A extends (() => {}) {}"), "TypeError");
    let prototype = "function F() {} F.prototype = 1; class A extends F {}";
    assert_eq!(thrown(prototype), "TypeError");
    let source = "
        class N extends null {}
        print(Object.getPrototypeOf(N.prototype), Object.getPrototypeOf(N) === Function.prototype);
        try { new N(); } catch (error) { print(error.constructor.name); }
        class M extends null { constructor() { return Object.create(M.prototype); } }
        print(new M() instanceof M);";
    assert_eq!(printed(source), "null true\nTypeError\ntrue\n");
}

#[test]
fn a_class_read_in_its_own_heritage_expression_throws_a_reference_error() {
    assert_eq!(thrown("class C extends C {}"), "ReferenceError");
    assert_eq!(
        thrown("var D = class C extends (0, C) {}"),
        "ReferenceError"
    );
    assert_eq!(
        thrown("class C extends (() => C, Object) { static x = C.name; }"),
        "nothing"
    );
}

#[test]
fn private_methods_are_not_writable() {
    let source = "
        class A {
            #m() { return 1; }
            get #g() { return 2; }
            write() { this.#m = 0; }
            writeGetter() { this.#g = 0; }
            read() { return this.#m() + this.#g; }
        }
        var a = new A();
        try { a.write(); } catch (error) { print(error.constructor.name); }
        try { a.writeGetter(); } catch (error) { print(error.constructor.name); }
        print(a.read());";
    assert_eq!(printed(source), "TypeError\nTypeError\n3\n");
}

#[test]
fn a_returned_object_from_a_base_constructor_receives_the_derived_fields() {
    let source = "
        class Trojan { constructor(o) { return o; } }
        class Stamp extends Trojan {
            #secret = 'stamped';
            visible = 1;
            static read(o) { return o.#secret; }
            static has(o) { return #secret in o; }
        }
        var plain = {};
        new Stamp(plain);
        print(Stamp.read(plain), plain.visible, Stamp.has(plain), Stamp.has({}));
        try { new Stamp(plain); } catch (error) { print(error.constructor.name); }
        print(Object.keys(plain).join());";
    assert_eq!(
        printed(source),
        "stamped 1 true false\nTypeError\nvisible\n"
    );
}

#[test]
fn a_class_declarations_name_inside_it_is_its_own_binding_apart_from_the_outer_one() {
    let source = "var probeHeritage, setHeritage;
        class C extends (probeHeritage = function () { return C; },
                         setHeritage = function () { C = null; }, Object) {
            method() { return C; }
            viaEval() { return eval('C'); }
            assign() { C = 1; }
        }
        var cls = C;
        C = null;
        print(cls.prototype.method() === cls, probeHeritage() === cls,
              cls.prototype.viaEval() === cls, C);
        try { setHeritage(); } catch (e) { print(e.constructor.name); }
        try { cls.prototype.assign(); } catch (e) { print(e.constructor.name); }
        print(probeHeritage() === cls);
        var probe = function () { return D; }, seen;
        class D {
            static inner = D;
            static { try { seen = probe(); } catch (e) { seen = e.constructor.name; } }
        }
        print(D.inner === D, seen);";
    assert_eq!(
        printed(source),
        "true true true null\nTypeError\nTypeError\ntrue\ntrue ReferenceError\n"
    );
}
