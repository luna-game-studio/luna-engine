//! Proxies: every trap with ECMA-262's arguments, missing traps that forward, each
//! invariant's `TypeError`, revocation, callability from the target, built-ins that see a
//! proxy only through its traps, and chains of proxies bounded by the stack limit.

use std::thread;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

// The expected output of each program below is what Node 24 prints for it, but for two
// places ECMA-262 leaves to the implementation: the for-in walk, which reads each key's
// descriptor when it reaches the object, as official QuickJS does, where Node reads it
// once; and the last program, where Node calls through a hundred thousand proxies.

#[test]
fn a_missing_trap_forwards_to_the_target() {
    let source = r#"
var target = { a: 1 };
var p = new Proxy(target, {});
p.b = 2;
print(p.a, target.b, "a" in p, Object.keys(p).join(), delete p.a, "a" in target);
Object.defineProperty(p, "c", { value: 3, enumerable: true });
print(JSON.stringify(Object.getOwnPropertyDescriptor(target, "c")));
print(Object.getPrototypeOf(p) === Object.prototype, Object.isExtensible(p));
Object.preventExtensions(p);
print(Object.isExtensible(target));
var f = new Proxy(function (a, b) { return a + b; }, {});
print(f(2, 3), typeof f);
var C = new Proxy(class { constructor(x) { this.x = x; } }, {});
print(new C(7).x);
"#;
    let expected = r#"1 2 true a,b true false
{"value":3,"writable":false,"enumerable":true,"configurable":false}
true true
false
5 function
7
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_proxy_is_callable_or_constructible_exactly_when_its_target_is() {
    let source = r#"
function kind(value) {
  var callable = typeof value === "function";
  var constructible = true;
  try { Reflect.construct(String, [], value); } catch (e) { constructible = false; }
  return callable + "/" + constructible;
}
print(kind(new Proxy({}, {})));
print(kind(new Proxy(function () {}, {})));
print(kind(new Proxy(() => {}, {})));
print(kind(new Proxy(class {}, {})));
print(kind(new Proxy(Math.max, {})));
print(kind(new Proxy(new Proxy(function () {}, {}), {})));
print(kind(new Proxy(function () {}.bind(null), {})));
print(kind(new Proxy({}, { apply: function () {}, construct: function () { return {}; } })));
try { new Proxy({}, {})(); } catch (e) { print("call", e.constructor.name); }
print(Object.prototype.toString.call(new Proxy(function () {}, {})), Object.prototype.toString.call(new Proxy([], {})));
var bound = Function.prototype.bind.call(new Proxy(function () { return this; }, { getPrototypeOf: function () { return Array.prototype; } }));
print(Object.getPrototypeOf(bound) === Array.prototype);
"#;
    let expected = r#"false/false
true/true
true/false
true/true
true/false
true/true
true/true
false/false
call TypeError
[object Function] [object Array]
true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_revoked_proxy_throws_type_error_on_every_operation_and_is_array_through_it() {
    let source = r#"
var r = Proxy.revocable([], {});
print(Array.isArray(r.proxy), Array.isArray(new Proxy(r.proxy, {})));
r.revoke(); r.revoke();
var p = r.proxy;
var ops = {
  get: function () { return p.x; },
  set: function () { p.x = 1; },
  has: function () { return "x" in p; },
  delete: function () { delete p.x; },
  keys: function () { Reflect.ownKeys(p); },
  gopd: function () { Object.getOwnPropertyDescriptor(p, "x"); },
  define: function () { Object.defineProperty(p, "x", {}); },
  getPrototypeOf: function () { Object.getPrototypeOf(p); },
  setPrototypeOf: function () { Object.setPrototypeOf(p, null); },
  isExtensible: function () { Object.isExtensible(p); },
  preventExtensions: function () { Object.preventExtensions(p); },
  isArray: function () { Array.isArray(p); },
  isArrayThrough: function () { Array.isArray(new Proxy(p, {})); },
  toString: function () { Object.prototype.toString.call(p); },
};
Object.keys(ops).forEach(function (k) {
  try { ops[k](); print(k, "no error"); } catch (e) { print(k, e.constructor.name); }
});
var f = Proxy.revocable(function () {}, {});
f.revoke();
try { f.proxy(); } catch (e) { print("call", e.constructor.name); }
try { new f.proxy(); } catch (e) { print("construct", e.constructor.name); }
print(typeof f.proxy);
try { new Proxy(p, {}); print("proxy of revoked ok"); } catch (e) { print("proxy of revoked", e.constructor.name); }
"#;
    let expected = r#"true true
get TypeError
set TypeError
has TypeError
delete TypeError
keys TypeError
gopd TypeError
define TypeError
getPrototypeOf TypeError
setPrototypeOf TypeError
isExtensible TypeError
preventExtensions TypeError
isArray TypeError
isArrayThrough TypeError
toString TypeError
call TypeError
construct TypeError
function
proxy of revoked ok
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn each_invariant_violation_throws_type_error() {
    let source = r#"
function check(label, f) {
  try { f(); print(label, "no error"); } catch (e) { print(label, e.constructor.name); }
}
var frozen = Object.freeze({ a: 1 });
var sealed = Object.preventExtensions({ b: 1 });
check("getPrototypeOf type", function () { Object.getPrototypeOf(new Proxy({}, { getPrototypeOf: function () { return 1; } })); });
check("getPrototypeOf non-extensible", function () { Object.getPrototypeOf(new Proxy(sealed, { getPrototypeOf: function () { return null; } })); });
check("setPrototypeOf non-extensible", function () { Object.setPrototypeOf(new Proxy(sealed, { setPrototypeOf: function () { return true; } }), null); });
check("isExtensible", function () { Object.isExtensible(new Proxy({}, { isExtensible: function () { return false; } })); });
check("preventExtensions", function () { Object.preventExtensions(new Proxy({}, { preventExtensions: function () { return true; } })); });
check("gOPD hides non-configurable", function () { Object.getOwnPropertyDescriptor(new Proxy(frozen, { getOwnPropertyDescriptor: function () { return undefined; } }), "a"); });
check("gOPD reports non-configurable", function () { Object.getOwnPropertyDescriptor(new Proxy({ a: 1 }, { getOwnPropertyDescriptor: function () { return { value: 1, configurable: false }; } }), "a"); });
check("defineProperty adds to non-extensible", function () { Object.defineProperty(new Proxy(sealed, { defineProperty: function () { return true; } }), "z", { value: 1 }); });
check("defineProperty non-configurable", function () { Object.defineProperty(new Proxy({}, { defineProperty: function () { return true; } }), "z", { value: 1, configurable: false }); });
check("has hides", function () { "a" in new Proxy(frozen, { has: function () { return false; } }); });
check("get lies", function () { new Proxy(frozen, { get: function () { return 2; } }).a; });
check("set changes", function () { "use strict"; new Proxy(frozen, { set: function () { return true; } }).a = 2; });
check("deleteProperty", function () { delete new Proxy(frozen, { deleteProperty: function () { return true; } }).a; });
check("ownKeys leaves out", function () { Object.keys(new Proxy(frozen, { ownKeys: function () { return []; } })); });
check("ownKeys adds to non-extensible", function () { Reflect.ownKeys(new Proxy(sealed, { ownKeys: function () { return ["b", "c"]; } })); });
check("construct gives a primitive", function () { new (new Proxy(function () {}, { construct: function () { return 1; } }))(); });
check("set fails sloppy", function () { new Proxy({}, { set: function () { return false; } }).a = 1; });
check("set fails strict", function () { "use strict"; new Proxy({}, { set: function () { return false; } }).a = 1; });
"#;
    let expected = r#"getPrototypeOf type TypeError
getPrototypeOf non-extensible TypeError
setPrototypeOf non-extensible TypeError
isExtensible TypeError
preventExtensions TypeError
gOPD hides non-configurable TypeError
gOPD reports non-configurable TypeError
defineProperty adds to non-extensible TypeError
defineProperty non-configurable TypeError
has hides TypeError
get lies TypeError
set changes TypeError
deleteProperty TypeError
ownKeys leaves out TypeError
ownKeys adds to non-extensible TypeError
construct gives a primitive TypeError
set fails sloppy no error
set fails strict TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn every_trap_is_called_with_ecma_262_s_arguments_and_receiver() {
    let source = r#"
var log = [];
var target = function () { "use strict"; return 1; };
var handler = {};
["getPrototypeOf", "setPrototypeOf", "isExtensible", "preventExtensions", "getOwnPropertyDescriptor",
 "defineProperty", "has", "get", "set", "deleteProperty", "ownKeys", "apply", "construct"].forEach(function (name) {
  handler[name] = function (t) {
    var args = Array.prototype.slice.call(arguments, 1).map(function (a) {
      if (a === p) return "proxy";
      if (typeof a === "function") return "fn";
      if (Array.isArray(a)) return "[" + a.join() + "]";
      if (typeof a === "symbol") return a.toString();
      if (typeof a === "object" && a !== null) return "{" + Object.keys(a).join() + "}";
      return String(a);
    });
    log.push(name + "(" + (t === target) + (args.length ? "," + args.join(",") : "") + ")");
    return Reflect[name].apply(null, arguments);
  };
});
var p = new Proxy(target, handler);
Object.getPrototypeOf(p);
Object.setPrototypeOf(p, Function.prototype);
Object.isExtensible(p);
Object.getOwnPropertyDescriptor(p, "length");
Object.defineProperty(p, "x", { value: 1, writable: true, configurable: true });
"x" in p;
p.x;
p.y = 2;
delete p.y;
Object.keys(p);
p(3, 4);
new p(5);
var s = Symbol("s");
p[s];
var child = Object.create(p);
child.z = 1;
Object.preventExtensions(p);
print(log.join("\n"));
"#;
    let expected = r#"getPrototypeOf(true)
setPrototypeOf(true,fn)
isExtensible(true)
getOwnPropertyDescriptor(true,length)
defineProperty(true,x,{value,writable,configurable})
has(true,x)
get(true,x,proxy)
set(true,y,2,proxy)
getOwnPropertyDescriptor(true,y)
defineProperty(true,y,{value,writable,enumerable,configurable})
deleteProperty(true,y)
ownKeys(true)
getOwnPropertyDescriptor(true,length)
getOwnPropertyDescriptor(true,name)
getOwnPropertyDescriptor(true,prototype)
getOwnPropertyDescriptor(true,x)
apply(true,undefined,[3,4])
construct(true,[5],proxy)
get(true,prototype,proxy)
get(true,Symbol(s),proxy)
set(true,z,1,{})
preventExtensions(true)
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn own_keys_rejects_duplicates_and_non_property_keys() {
    let source = r#"
function check(label, keys) {
  try { print(label, Reflect.ownKeys(new Proxy({}, { ownKeys: function () { return keys; } })).length); }
  catch (e) { print(label, e.constructor.name); }
}
var s = Symbol();
check("strings and symbols", ["a", s, "1"]);
check("duplicate", ["a", "a"]);
check("duplicate symbol", [s, s]);
check("number", [1]);
check("object", [{}]);
check("undefined", [undefined]);
check("array-like", { length: 2, 0: "x", 1: "y" });
try { Reflect.ownKeys(new Proxy({}, { ownKeys: function () { return "ab"; } })); } catch (e) { print("primitive", e.constructor.name); }
var order = Object.keys(new Proxy({ b: 1, a: 1, 2: 1 }, { ownKeys: function () { return ["a", "2", "b"]; } }));
print(order.join());
"#;
    let expected = r#"strings and symbols 3
duplicate TypeError
duplicate symbol TypeError
number TypeError
object TypeError
undefined TypeError
array-like 2
primitive TypeError
a,2,b
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn proxies_reach_the_fast_paths_only_through_the_generic_path() {
    let source = r#"
var log = [];
var handler = {
  get: function (t, k, r) { log.push("get " + String(k)); return Reflect.get(t, k, r); },
  set: function (t, k, v, r) { log.push("set " + String(k)); return Reflect.set(t, k, v, r); },
  has: function (t, k) { log.push("has " + String(k)); return Reflect.has(t, k); },
  deleteProperty: function (t, k) { log.push("delete " + String(k)); return Reflect.deleteProperty(t, k); },
  defineProperty: function (t, k, d) { log.push("define " + String(k)); return Reflect.defineProperty(t, k, d); },
};
var p = new Proxy([1, 2, 3], handler);
p.push(4); print(log.join("; ")); log = [];
print(p.indexOf(3)); print(log.join("; ")); log = [];
Array.prototype.reverse.call(p); print(log.join("; ")); log = [];
print(JSON.stringify(p)); print(log.join("; ")); log = [];
print(Array.prototype.concat.call([], p).length); print(log.join("; ")); log = [];
var spread = [...p]; print(spread.join()); print(log.join("; ")); log = [];
var obj = Object.create(new Proxy({ inherited: 1 }, handler));
print(obj.inherited, "inherited" in obj); print(log.join("; ")); log = [];
obj.fresh = 1; print(log.join("; ")); log = [];
for (var k in new Proxy({ a: 1, b: 2 }, { ownKeys: function (t) { log.push("ownKeys"); return Reflect.ownKeys(t); }, getOwnPropertyDescriptor: function (t, k) { log.push("gopd " + k); return Reflect.getOwnPropertyDescriptor(t, k); } })) log.push("key " + k);
print(log.join("; "));
"#;
    let expected = r#"get push; get length; set 3; define 3; set length; define length
2
get indexOf; get length; has 0; get 0; has 1; get 1; has 2; get 2
get length; has 0; get 0; has 3; get 3; set 0; define 0; set 3; define 3; has 1; get 1; has 2; get 2; set 1; define 1; set 2; define 2
[4,3,2,1]
get toJSON; get length; get 0; get 1; get 2; get 3
4
get Symbol(Symbol.isConcatSpreadable); get length; has 0; get 0; has 1; get 1; has 2; get 2; has 3; get 3
4,3,2,1
get Symbol(Symbol.iterator); get length; get 0; get length; get 1; get length; get 2; get length; get 3; get length
1 true
get inherited; has inherited
set fresh
ownKeys; gopd a; gopd b; gopd a; key a; gopd b; key b
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_deep_proxy_chain_counts_against_the_stack_limit() {
    let source = r#"
function deep(base, handler) { for (var i = 0; i < 100000; i++) base = new Proxy(base, handler); return base; }
var traps = { get: function (t, k, r) { return Reflect.get(t, k, r); }, has: function (t, k) { return Reflect.has(t, k); } };
var plain = deep({ x: 1 }, {});
var trapped = deep({ x: 1 }, traps);
var callable = deep(function () { return 1; }, {});
[function () { return plain.x; }, function () { return "x" in plain; }, function () { plain.y = 1; },
 function () { return Object.keys(plain); }, function () { return trapped.x; }, function () { return "x" in trapped; },
 function () { return callable(); }, function () { return new callable(); }, function () { return Object.getPrototypeOf(plain); }].forEach(function (f) {
  try { f(); print("no error"); } catch (e) { print(e.constructor.name); }
});
var shallow = { x: 1 }; for (var i = 0; i < 50; i++) shallow = new Proxy(shallow, traps);
print(shallow.x, "x" in shallow, typeof callable, Array.isArray(deep([], {})));
"#;
    let expected = "RangeError\n".repeat(9) + "1 true function true\n";
    let thread = thread::Builder::new().stack_size(luna_js::limits::NATIVE_STACK);
    let output = thread.spawn(move || printed(source)).expect("a thread");
    assert_eq!(output.join().expect("no overflow"), expected);
}
