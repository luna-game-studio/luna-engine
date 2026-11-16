// What Function.prototype.toString gives for a function without source text, which
// ECMA-262 only requires to match NativeFunction: luna-js gives official QuickJS's text,
// `function name() {` and `[native code]` indented by four spaces on a line of its own.
// Covered: a global function, constructors, static and prototype methods, a method whose
// key is a symbol, a getter, the function prototype itself and %ThrowTypeError%.
//
// A departure, never compared: a bound function. Its name, `bound` and its target's, is no
// property name, so luna-js leaves it out (`function () {`), as NativeFunction asks and V8
// does; official QuickJS writes it (`function bound keys() {`).

function text(what, f) {
    print(what + ": " + Function.prototype.toString.call(f));
}

text("parseInt", parseInt);
text("Object", Object);
text("Object.keys", Object.keys);
text("Object.prototype.toString", Object.prototype.toString);
text("Function", Function);
text("Function.prototype", Function.prototype);
text("Function.prototype.call", Function.prototype.call);
text("Function.prototype[Symbol.hasInstance]", Function.prototype[Symbol.hasInstance]);
text("%ThrowTypeError%", Object.getOwnPropertyDescriptor(Function.prototype, "caller").get);
text("Boolean", Boolean);
text("Symbol", Symbol);
text("Symbol.for", Symbol.for);
text("Symbol.prototype[Symbol.toPrimitive]", Symbol.prototype[Symbol.toPrimitive]);
text("get Symbol.prototype.description", Object.getOwnPropertyDescriptor(Symbol.prototype, "description").get);
text("Error", Error);
text("TypeError", TypeError);
text("AggregateError", AggregateError);
text("Error.prototype.toString", Error.prototype.toString);
