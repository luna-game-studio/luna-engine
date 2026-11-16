// Sloppy code with plain parameters: `arguments` and the parameters are the same bindings.
function mapped(a, b) {
  arguments[0] = 10;
  print(a, arguments[0]);
  b = 20;
  print(arguments[1], arguments.length);
  arguments[2] = 30;
  print(arguments.length, arguments[2]);
  return arguments;
}
var args = mapped(1, 2);
print(args.length, args[0], args[1], typeof args.callee, args.callee === mapped);

// A parameter no argument was passed for is not shared.
function unpassed(a, b) {
  b = 5;
  print(arguments[1], arguments.length, 1 in arguments);
  arguments[1] = 7;
  print(b);
}
unpassed(1);

// Strict code, default and rest parameters: `arguments` is a copy.
function strict(a, b) {
  "use strict";
  arguments[0] = 10;
  a = 3;
  print(a, arguments[0], arguments.length);
}
strict(1, 2, 3);
function strictCallee() {
  "use strict";
  try { return arguments.callee; } catch (e) { return e.name; }
}
print(strictCallee());
function withDefault(a, b = 2) {
  arguments[0] = 10;
  a = 4;
  print(a, arguments[0], arguments.length);
}
withDefault(1);
function withRest(a, ...rest) {
  arguments[0] = 10;
  print(a, arguments[0], arguments.length, rest.length, rest[0], rest[1]);
}
withRest(1, 2, 3);

// Deleting an element ends the sharing.
function deleted(a) {
  delete arguments[0];
  arguments[0] = 9;
  print(a, arguments[0]);
}
deleted(1);

// An arrow has the `arguments` of the function around it.
function outer() {
  var f = () => arguments[0] + arguments.length;
  return f(100, 200);
}
print(outer(1, 2, 3));

function lengths() { return arguments.length; }
print(lengths(), lengths(1), lengths(1, undefined), lengths(1, 2, 3, 4, 5));
function few(a, b, c) { return "" + a + b + c; }
print(few(1), few(1, 2, 3, 4));

// A closure over a parameter stays in step with `arguments`.
function shared(a) {
  var get = function () { return a; };
  arguments[0] = "changed";
  return get();
}
print(shared("first"));

// `arguments` can be assigned, and its length too.
function assigned() {
  arguments.length = 7;
  var length = arguments.length;
  arguments = "replaced";
  return length + " " + arguments;
}
print(assigned(1, 2));

// A `var arguments` starts as the arguments object.
function declared(a) {
  var first = typeof arguments + " " + arguments.length;
  var arguments = "assigned";
  return first + " " + arguments;
}
print(declared(1, 2));
