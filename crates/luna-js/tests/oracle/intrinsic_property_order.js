// The own property keys, in order, of the global object and of every intrinsic of ECMA-262
// clauses 19 and 20: Object, Function, Boolean, Symbol, Error, the native errors and
// AggregateError, each with its prototype, and %ThrowTypeError%; and of those of the later
// clauses luna-js has: Number, Math, BigInt, String, JSON, Date, RegExp, Array, Map, Set,
// WeakMap, WeakSet, Reflect, Proxy, WeakRef, FinalizationRegistry, ArrayBuffer,
// SharedArrayBuffer, DataView, %TypedArray% and its kinds, Atomics; and ECMA-402's
// Intl with its constructors. ECMA-262 orders an
// object's keys by when each was created and leaves the order an implementation creates
// an intrinsic's properties in to it; luna-js creates them in official QuickJS's order.
//
// Also the keys of what a program makes: a function, an arrow function, a bound function,
// an error with and without a cause, an AggregateError, and an arguments object of a
// sloppy and of a strict function.
//
// Never compared, the names in each `never` list:
//   - what official QuickJS has from a later edition or of its own: InternalError,
//     SuppressedError, DisposableStack, AsyncDisposableStack, the global object's
//     Symbol.toStringTag, Symbol.dispose, Symbol.asyncDispose, Error.isError,
//     Function.prototype's fileName, lineNumber and columnNumber, Math.sumPrecise,
//     JSON.isRawJSON and JSON.rawJSON, Promise.allKeyed and Promise.allSettledKeyed, and the
//     Array.fromAsync, Iterator.concat, Iterator.zip and Iterator.zipKeyed, Map's and WeakMap's getOrInsert and getOrInsertComputed, the iterator
//     helpers chunks, windows, includes and join with
//     Iterator.prototype[Symbol.dispose]
//     and AsyncIterator.prototype[Symbol.asyncDispose], ArrayBuffer.prototype's immutable,
//     sliceToImmutable and transferToImmutable, Uint8Array's base64 and hex methods, and
//     Atomics.pause;
//   - %IntlSegmentIteratorPrototype%'s Symbol.toStringTag, which ECMA-402 gives it and
//     official QuickJS does not;
//   - Set.groupBy, which official QuickJS gives Set as well as Map and ECMA-262 does not;
//   - `stack`, a departure: luna-js gives an error an own `stack` in its own format, where
//     QuickJS has an accessor on Error.prototype.
//
//   - the order of a script's own declarations among the global object's keys, a
//     departure: ECMA-262 makes the functions keys before the vars, as luna-js does, and
//     QuickJS takes both in source order. This file declares its functions first.
//
// Not compared yet, the names in each `later` list: what ECMAScript 2025 has and luna-js
// does not have yet. What builds one takes it out of its list.

function includes(list, text) {
    for (var i = 0; i < list.length; i++) if (list[i] === text) return true;
    return false;
}

function list(name, object, never, later) {
    var keys = Object.getOwnPropertyNames(object), symbols = Object.getOwnPropertySymbols(object);
    var line = [], i, text;
    for (i = 0; i < symbols.length; i++) keys.push(symbols[i]);
    for (i = 0; i < keys.length; i++) {
        text = typeof keys[i] === "symbol" ? "[" + keys[i].description + "]" : keys[i];
        if (includes(later, text)) built.push(name + "." + text);
        else if (!includes(never, text)) line.push(text);
    }
    print(name + ": " + line.join(" "));
}

// The names of `later` lists an object has: none on luna-js while the lists are true.
var built = [];

list("globalThis", globalThis, [
    "InternalError", "SuppressedError", "DisposableStack", "AsyncDisposableStack",
    "[Symbol.toStringTag]",
], [
    "eval",
]);
list("Object", Object, [], []);
list("Object.prototype", Object.prototype, [], []);
list("Function", Function, [], []);
list("Function.prototype", Function.prototype, ["fileName", "lineNumber", "columnNumber"], []);
list("%ThrowTypeError%", Object.getOwnPropertyDescriptor(Function.prototype, "caller").get, [], []);
list("Boolean", Boolean, [], []);
list("Boolean.prototype", Boolean.prototype, [], []);
list("Symbol", Symbol, ["dispose", "asyncDispose"], []);
list("Symbol.prototype", Symbol.prototype, [], []);
list("Error", Error, ["isError"], []);
list("Error.prototype", Error.prototype, ["stack"], []);
var errors = [EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError, AggregateError];
for (var i = 0; i < errors.length; i++) {
    list(errors[i].name, errors[i], [], []);
    list(errors[i].name + ".prototype", errors[i].prototype, [], []);
}

list("a function", function f(a, b) {}, [], []);
list("an arrow function", (a) => a, [], []);
list("a bound function", (function f(a, b) {}).bind(null, 1), [], []);
list("Number", Number, [], []);
list("Number.prototype", Number.prototype, [], []);
list("Math", Math, ["sumPrecise"], []);
list("Reflect", Reflect, [], []);
list("Proxy", Proxy, [], []);
list("BigInt", BigInt, [], []);
list("BigInt.prototype", BigInt.prototype, [], []);
list("JSON", JSON, ["isRawJSON", "rawJSON"], []);
list("Date", Date, [], []);
list("Date.prototype", Date.prototype, [], []);
list("RegExp", RegExp, [], []);
list("RegExp.prototype", RegExp.prototype, [], []);
list("a regular expression", /a/g, [], []);
list("%RegExpStringIteratorPrototype%", Object.getPrototypeOf(/a/[Symbol.matchAll]("")), [], []);
list("String", String, [], []);
list("String.prototype", String.prototype, [], []);
list("Array", Array, ["fromAsync"], []);
list("Array.prototype", Array.prototype, [], []);
list("Array.prototype[Symbol.unscopables]", Array.prototype[Symbol.unscopables], [], []);
list("%ArrayIteratorPrototype%", Object.getPrototypeOf([][Symbol.iterator]()), [], []);
list("an array", [1, 2], [], []);
var upsert = ["getOrInsert", "getOrInsertComputed"];
list("Map", Map, [], []);
list("Map.prototype", Map.prototype, upsert, []);
list("%MapIteratorPrototype%", Object.getPrototypeOf(new Map().keys()), [], []);
list("Set", Set, ["groupBy"], []);
list("Set.prototype", Set.prototype, [], []);
list("%SetIteratorPrototype%", Object.getPrototypeOf(new Set().keys()), [], []);
list("WeakMap", WeakMap, [], []);
list("WeakMap.prototype", WeakMap.prototype, upsert, []);
list("WeakSet", WeakSet, [], []);
list("WeakSet.prototype", WeakSet.prototype, [], []);
list("WeakRef", WeakRef, [], []);
list("WeakRef.prototype", WeakRef.prototype, [], []);
list("FinalizationRegistry", FinalizationRegistry, [], []);
list("FinalizationRegistry.prototype", FinalizationRegistry.prototype, [], []);
list("ArrayBuffer", ArrayBuffer, [], []);
list("ArrayBuffer.prototype", ArrayBuffer.prototype,
    ["immutable", "sliceToImmutable", "transferToImmutable"], []);
list("SharedArrayBuffer", SharedArrayBuffer, [], []);
list("SharedArrayBuffer.prototype", SharedArrayBuffer.prototype, [], []);
list("DataView", DataView, [], []);
list("DataView.prototype", DataView.prototype, [], []);
list("%TypedArray%", Object.getPrototypeOf(Int8Array), [], []);
list("%TypedArray.prototype%", Object.getPrototypeOf(Int8Array.prototype), [], []);
var kinds = ["Uint8ClampedArray", "Int8Array", "Uint8Array", "Int16Array", "Uint16Array",
    "Int32Array", "Uint32Array", "BigInt64Array", "BigUint64Array", "Float16Array",
    "Float32Array", "Float64Array"];
for (var n = 0; n < kinds.length; n++) {
    list(kinds[n], globalThis[kinds[n]], ["fromBase64", "fromHex"], []);
    list(kinds[n] + ".prototype", globalThis[kinds[n]].prototype,
        ["toBase64", "toHex", "setFromBase64", "setFromHex"], []);
}
list("Atomics", Atomics, ["pause"], []);
list("a typed array", new Int16Array(3), [], []);
list("an ArrayBuffer", new ArrayBuffer(4), [], []);
list("a DataView", new DataView(new ArrayBuffer(4)), [], []);

// ECMA-402's: Intl and its constructors, each with its prototype. Never compared: what the
// 13th edition adds to Intl.Locale (variants, firstDayOfWeek and the locale-info getters).
list("Intl", Intl, [], []);
var localeInfo = ["variants", "firstDayOfWeek", "getCalendars", "getTimeZones", "getTextInfo",
    "getWeekInfo", "getCollations", "getHourCycles", "getNumberingSystems"];
var intlNames = ["Locale", "NumberFormat", "Collator", "DateTimeFormat", "PluralRules",
    "ListFormat", "RelativeTimeFormat", "DisplayNames", "Segmenter", "DurationFormat"];
for (var n = 0; n < intlNames.length; n++) {
    list("Intl." + intlNames[n], Intl[intlNames[n]], [], []);
    list("Intl." + intlNames[n] + ".prototype", Intl[intlNames[n]].prototype, localeInfo, []);
}
var segments = new Intl.Segmenter("en", { granularity: "word" }).segment("ab");
list("%IntlSegmentsPrototype%", Object.getPrototypeOf(segments), [], []);
list("%IntlSegmentIteratorPrototype%", Object.getPrototypeOf(segments[Symbol.iterator]()),
    ["[Symbol.toStringTag]"], []);
list("a segment", segments.containing(0), [], []);

list("an error", new Error("m"), ["stack"], []);
list("an error without a message", new Error(), ["stack"], []);
list("an error with a cause", new TypeError("m", { cause: 1 }), ["stack"], []);
list("an AggregateError", new AggregateError([], "m", { cause: 1 }), ["stack"], []);
list("Promise", Promise, ["allKeyed", "allSettledKeyed"], []);
list("Promise.prototype", Promise.prototype, [], []);
var GeneratorFunction = Object.getPrototypeOf(function* () {});
list("%GeneratorFunction.prototype%", GeneratorFunction, [], []);
list("GeneratorFunction", GeneratorFunction.constructor, [], []);
list("%GeneratorPrototype%", GeneratorFunction.prototype, [], []);
list("%IteratorPrototype%", Object.getPrototypeOf(GeneratorFunction.prototype), [
    "chunks", "windows", "includes", "join", "[Symbol.dispose]",
], []);
list("Iterator", Iterator, ["concat", "zip", "zipKeyed"], []);
list("%IteratorHelperPrototype%", Object.getPrototypeOf([].values().map(String)), [], []);
list("%WrapForValidIteratorPrototype%", Object.getPrototypeOf(Iterator.from({ next: 0 })), [], []);
var AsyncFunction = Object.getPrototypeOf(async function () {});
list("%AsyncFunction.prototype%", AsyncFunction, [], []);
list("AsyncFunction", AsyncFunction.constructor, [], []);
var AsyncGeneratorFunction = Object.getPrototypeOf(async function* () {});
list("%AsyncGeneratorFunction.prototype%", AsyncGeneratorFunction, [], []);
list("AsyncGeneratorFunction", AsyncGeneratorFunction.constructor, [], []);
list("%AsyncGeneratorPrototype%", AsyncGeneratorFunction.prototype, [], []);
list("%AsyncIteratorPrototype%", Object.getPrototypeOf(AsyncGeneratorFunction.prototype), ["[Symbol.asyncDispose]"], []);
list("a generator function", function* g(a) {}, [], []);
list("an async function", async function f(a) {}, [], []);
list("an async generator function", async function* g(a) {}, [], []);
list("a class", class C { constructor(a) {} static m() {} }, [], []);
list("a derived class", class D extends Object {}, [], []);
list("arguments", (function () { return arguments; })(1, 2), [], []);
list("strict arguments", (function () { "use strict"; return arguments; })(1, 2), [], []);
