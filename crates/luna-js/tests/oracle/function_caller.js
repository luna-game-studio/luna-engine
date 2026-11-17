// `caller` and `arguments` of functions, which luna-js reads as official QuickJS does: the
// one %ThrowTypeError% that is their getter and setter gives `undefined` when it is called
// with no argument on a sloppy function that has a `prototype`, and throws otherwise. ES2025
// has it throw for every function; test262's tests of the `caller` extension want the
// reads to give a value. Its own call on such a function, with no argument, gives
// `undefined` too, where ECMA-262 throws.
function kind(get) { try { return String(get()); } catch (e) { return e.constructor.name; } }
function f() {}
var g = function () {};
out(kind(() => f.caller), kind(() => f.arguments), kind(() => g.caller), kind(() => Function('').caller));
out(kind(() => (function () { 'use strict'; }).caller), kind(() => f.bind().caller), kind(() => (() => 1).caller));
out(kind(() => ({ m() {} }).m.caller), kind(() => (class {}).caller), kind(() => (function* () {}).caller), kind(() => (async function () {}).caller));
out(kind(() => Function.prototype.caller), kind(() => Function.prototype.arguments));
out(kind(() => { f.caller = 1; return 'set'; }), kind(() => { 'use strict'; f.arguments = 1; return 'set'; }));
var d = Object.getOwnPropertyDescriptor(Function.prototype, 'caller');
var e = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments');
out(d.get === d.set, d.get === e.get, e.get === e.set);
out(kind(() => d.get()), kind(() => d.get.call(f, 1)), kind(() => d.get.call(f)), kind(() => d.get.call({})));
out(Object.hasOwn(f, 'caller'), Object.hasOwn(f, 'arguments'));
out(kind(() => (function () { return arguments.callee.caller; })()));
