// Computed keys are evaluated in order, each before its value.
var order = [];
function log(text, value) { order.push(text); return value; }
var object = {
  [log("k1", "a")]: log("v1", 1),
  [log("k2", "b")]: log("v2", 2),
};
print(order.join(), object.a, object.b);

// A computed key is converted once, before its value.
var conversions = 0;
var key = { toString() { conversions++; return "converted"; } };
var converted = { [key]: 1 };
print(Object.keys(converted).join(), conversions);

// Shorthand properties and concise methods.
var x = 1, y = 2;
var short = { x, y, method() { return this.x + this.y; } };
print(short.x, short.y, short.method());
print(short.method.hasOwnProperty("prototype"), typeof short.method.prototype);
try { new short.method(); } catch (error) { print(error.constructor.name); }

// Getters and setters with computed keys.
var stored = 0;
var name = "value";
var accessors = {
  get [name]() { return stored; },
  set [name](v) { stored = v * 2; },
};
accessors.value = 5;
print(accessors.value);
var descriptor = Object.getOwnPropertyDescriptor(accessors, "value");
print(descriptor.get.name, descriptor.set.name, descriptor.enumerable, descriptor.configurable);

// Function names inferred from keys.
var s = Symbol("described");
var named = {
  [s]: () => 0,
  [Symbol()]: function () {},
  ["computed" + 1]: function () {},
  literal: () => 0,
  "string key": function () {},
  1: function () {},
  own: function own() {},
  [s.description]() {},
};
var symbols = Object.getOwnPropertySymbols(named);
print(named[s].name, named[symbols[1]].name === "", named.computed1.name);
print(named.literal.name, named["string key"].name, named[1].name, named.own.name, named.described.name);

// Later keys of the same name replace earlier ones, and keep their first place.
var twice = { a: 1, b: 2, a: 3 };
print(Object.keys(twice).join(), twice.a);
