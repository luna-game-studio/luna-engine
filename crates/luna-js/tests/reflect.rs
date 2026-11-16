//! `Reflect`: the internal methods as functions, booleans where the operators would throw,
//! and `construct`'s `newTarget`.

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

// The expected output of each program below is what Node 24 prints for it.

#[test]
fn reflect_construct_passes_new_target_and_checks_it_is_a_constructor() {
    let source = r#"
function F() { this.nt = new.target; }
function G() {}
var made = Reflect.construct(F, [], G);
print(made.nt === G, Object.getPrototypeOf(made) === G.prototype);
class A { constructor(x) { this.x = x; } }
class B extends A {}
var b = Reflect.construct(A, [3], B);
print(b.x, b instanceof B);
var date = Reflect.construct(Date, [0], G);
print(Object.getPrototypeOf(date) === G.prototype, date.getTime === undefined);
[[F, Math.max], [F, () => {}], [() => {}, F], [F, {}], [Math.max, F]].forEach(function (pair, i) {
  try { Reflect.construct(pair[0], [], pair[1]); print(i, "no error"); } catch (e) { print(i, e.constructor.name); }
});
try { Reflect.construct(F, 1); } catch (e) { print("list", e.constructor.name); }
print(Reflect.construct(F, { length: 0 }).nt === F);
"#;
    let expected = r#"true true
3 true
true true
0 TypeError
1 TypeError
2 TypeError
3 TypeError
4 TypeError
list TypeError
true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn reflect_functions_return_booleans_where_operators_would_throw() {
    let source = r#"
"use strict";
var frozen = Object.freeze({ a: 1 });
print(Reflect.set(frozen, "a", 2), Reflect.set(frozen, "b", 2), Reflect.deleteProperty(frozen, "a"));
print(Reflect.defineProperty(frozen, "c", { value: 1 }), Reflect.setPrototypeOf(frozen, null), Reflect.preventExtensions(frozen));
print(Reflect.setPrototypeOf({}, Object.prototype), Reflect.isExtensible(frozen), Reflect.has(frozen, "a"));
var cycle = {}; var child = Object.create(cycle);
print(Reflect.setPrototypeOf(cycle, child));
var receiver = {};
var source = { set x(v) { this.got = v; }, get y() { return this; } };
print(Reflect.set(source, "x", 5, receiver), receiver.got, Reflect.get(source, "y", receiver) === receiver);
print(Reflect.set({}, "z", 1, 7), Reflect.set({ z: 0 }, "z", 1, frozen));
print(Reflect.ownKeys({ b: 1, 1: 1, [Symbol.iterator]: 1, a: 1 }).map(String).join());
print(JSON.stringify(Reflect.getOwnPropertyDescriptor({ q: 1 }, "q")), Reflect.getOwnPropertyDescriptor({}, "q"));
print(Reflect.getPrototypeOf([]) === Array.prototype, Reflect.apply(Math.max, null, [1, 3, 2]));
["apply", "defineProperty", "deleteProperty", "get", "getOwnPropertyDescriptor", "getPrototypeOf", "has",
 "isExtensible", "ownKeys", "preventExtensions", "set", "setPrototypeOf"].forEach(function (name) {
  try { Reflect[name](1, "a", {}); print(name, "no error"); } catch (e) { print(name, e.constructor.name); }
});
try { Reflect.apply(function () {}, null, 1); } catch (e) { print("apply list", e.constructor.name); }
try { Reflect.setPrototypeOf({}, 1); } catch (e) { print("setPrototypeOf proto", e.constructor.name); }
print(Object.prototype.toString.call(Reflect), typeof Reflect, Reflect.apply.length, Reflect.construct.length, Reflect.set.length);
"#;
    let expected = r#"false false false
false false true
true false true
false
true 5 true
false false
1,b,a,Symbol(Symbol.iterator)
{"value":1,"writable":true,"enumerable":true,"configurable":true} undefined
true 3
apply TypeError
defineProperty TypeError
deleteProperty TypeError
get TypeError
getOwnPropertyDescriptor TypeError
getPrototypeOf TypeError
has TypeError
isExtensible TypeError
ownKeys TypeError
preventExtensions TypeError
set TypeError
setPrototypeOf TypeError
apply list TypeError
setPrototypeOf proto TypeError
[object Reflect] object 3 2 3
"#;
    assert_eq!(printed(source), expected);
}
