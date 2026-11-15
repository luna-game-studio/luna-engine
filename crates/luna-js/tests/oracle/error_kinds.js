// Which error a failing operation throws, by its constructor: ECMA-262 names the kind of
// each, and this file holds luna-js to official QuickJS's reading of it, operation by
// operation. Covered: reading and calling through null and undefined, calling and
// constructing what is not a function or a constructor, unresolvable and uninitialized
// names, assignments that strict code refuses, `in` and `instanceof` with a wrong right
// side, converting a symbol and an object that has no primitive, Object's and Symbol's
// functions given a wrong argument, descriptors that contradict themselves or the
// property they redefine, prototype chains that would loop, a bound function of what is
// not a function, and an array length that is not one.
// Messages are never compared, only constructors.

function kind(what, operation) {
    try {
        operation();
        print(what + ": no error");
    } catch (error) {
        var named = typeof error === "object" && error !== null;
        print(what + ": " + (named ? error.constructor.name : "not an object"));
    }
}

var frozen = Object.freeze({ a: 1 });
var fixed = Object.preventExtensions({});
var getter = { get a() { return 1; } };
var symbol = Symbol("s");
var stubborn = { toString: function () { return {}; }, valueOf: function () { return {}; } };

kind("null.x", function () { return null.x; });
kind("undefined.x", function () { return undefined.x; });
kind("null.x = 1", function () { null.x = 1; });
kind("null[key]", function () { return null[{ toString: function () { throw new RangeError(); } }]; });
kind("undefined()", function () { undefined(); });
kind("a number called", function () { (1)(); });
kind("a missing method called", function () { ({}).missing(); });
kind("new of a number", function () { new 1(); });
kind("new of an arrow function", function () { new (() => 1)(); });
kind("new of a built-in method", function () { new Object.keys(); });
kind("new Symbol", function () { new Symbol(); });
kind("an unresolvable name read", function () { return missing; });
kind("typeof an unresolvable name", function () { return typeof missing; });
kind("an unresolvable name assigned in strict code", function () { "use strict"; missing = 1; });
kind("a let read before its declaration", function () { return early; let early = 1; });
kind("a const assigned", function () { const c = 1; c = 2; });
kind("a frozen property assigned in strict code", function () { "use strict"; frozen.a = 2; });
kind("a frozen property assigned in sloppy code", function () { frozen.a = 2; });
kind("a property added to a fixed object in strict code", function () { "use strict"; fixed.a = 1; });
kind("a getter without a setter assigned in strict code", function () { "use strict"; getter.a = 2; });
kind("a frozen property deleted in strict code", function () { "use strict"; delete frozen.a; });
kind("a property of a string assigned in strict code", function () { "use strict"; "s".a = 1; });
kind("an index of a string assigned in strict code", function () { "use strict"; "s"[0] = "t"; });
kind("in a number", function () { return "a" in 1; });
kind("instanceof a number", function () { return {} instanceof 1; });
kind("instanceof an object", function () { return {} instanceof {}; });
kind("instanceof a function without a prototype object", function () { function F() {} F.prototype = 1; return {} instanceof F; });
kind("a symbol to a string", function () { return "" + symbol; });
kind("a symbol to a number", function () { return +symbol; });
kind("String of a symbol", function () { return String(symbol); });
kind("an object without a primitive to a string", function () { return "" + stubborn; });
kind("an object without a primitive to a number", function () { return +stubborn; });
kind("an object without a primitive as a key", function () { return ({})[stubborn]; });
kind("Object.defineProperty of a number", function () { Object.defineProperty(1, "a", {}); });
kind("Object.defineProperty with a number as descriptor", function () { Object.defineProperty({}, "a", 1); });
kind("a descriptor with a value and a getter", function () { Object.defineProperty({}, "a", { value: 1, get: function () {} }); });
kind("a descriptor whose getter is not a function", function () { Object.defineProperty({}, "a", { get: 1 }); });
kind("a frozen property redefined", function () { Object.defineProperty(frozen, "a", { value: 2 }); });
kind("a property defined on a fixed object", function () { Object.defineProperty(fixed, "a", { value: 1 }); });
kind("Object.defineProperties with null", function () { Object.defineProperties({}, null); });
kind("Object.create of a number", function () { Object.create(1); });
kind("Object.setPrototypeOf of undefined", function () { Object.setPrototypeOf(undefined, null); });
kind("Object.setPrototypeOf to a number", function () { Object.setPrototypeOf({}, 1); });
kind("a prototype chain that loops", function () { var a = {}, b = Object.create(a); Object.setPrototypeOf(a, b); });
kind("the prototype of a fixed object set", function () { Object.setPrototypeOf(fixed, {}); });
kind("the prototype of Object.prototype set", function () { Object.setPrototypeOf(Object.prototype, {}); });
kind("Object.keys of null", function () { Object.keys(null); });
kind("Object.assign to undefined", function () { Object.assign(undefined, {}); });
kind("Object.fromEntries of undefined", function () { Object.fromEntries(undefined); });
kind("Object.prototype.toString of null", function () { return Object.prototype.toString.call(null); });
kind("Object.prototype.valueOf of null", function () { return Object.prototype.valueOf.call(null); });
kind("Object.prototype.hasOwnProperty of undefined", function () { return Object.prototype.hasOwnProperty.call(undefined, "a"); });
kind("Symbol.keyFor of a string", function () { Symbol.keyFor("s"); });
kind("Symbol.prototype.toString of a string", function () { Symbol.prototype.toString.call("s"); });
kind("Symbol.prototype.description of an object", function () { Object.getOwnPropertyDescriptor(Symbol.prototype, "description").get.call({}); });
kind("Boolean.prototype.valueOf of a number", function () { Boolean.prototype.valueOf.call(1); });
kind("Function.prototype.call of an object", function () { Function.prototype.call.call({}); });
kind("Function.prototype.apply with a number as arguments", function () { parseInt.apply(null, 1); });
kind("Function.prototype.bind of an object", function () { Function.prototype.bind.call({}); });
kind("Function.prototype.toString of an object", function () { Function.prototype.toString.call({}); });
kind("new of a bound arrow function", function () { new ((() => 1).bind(null))(); });
kind("caller of a strict function", function () { return (function () { "use strict"; }).caller; });
kind("callee of strict arguments", function () { "use strict"; return arguments.callee; });
kind("Error.prototype.toString of a number", function () { Error.prototype.toString.call(1); });
kind("an array length of -1", function () { [].length = -1; });
kind("an array length of 1.5", function () { [].length = 1.5; });
kind("new Array(-1)", function () { new Array(-1); });
kind("the length of a frozen array set in strict code", function () { "use strict"; Object.freeze([1]).length = 0; });
kind("a thrown number", function () { throw 1; });
kind("a thrown null", function () { throw null; });
