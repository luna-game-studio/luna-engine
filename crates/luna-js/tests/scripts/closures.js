// A counter: each call of the outer function has its own binding.
function counter() {
  var count = 0;
  return function () { count = count + 1; return count; };
}
var next = counter(), other = counter();
print(next(), next(), next(), other());

// Closures in a loop over `let`: one binding per iteration.
var fs = [];
for (let i = 0; i < 3; i++) { fs[i] = function () { return i; }; }
print(fs[0](), fs[1](), fs[2]());
var gs = [];
for (let i = 0; i < 6; i++) { gs[gs.length] = () => i; i++; }
print(gs.length, gs[0](), gs[1](), gs[2]());

// Over `var`: one binding for all of them.
var hs = [];
for (var j = 0; j < 3; j++) { hs[j] = function () { return j; }; }
print(hs[0](), hs[1](), hs[2]());

// A closure outlives its frame, and two closures share one binding.
function pair() {
  var v = 1;
  return { get: function () { return v; }, set: function (x) { v = x; } };
}
var p = pair();
p.set(5);
var q = pair();
print(p.get(), q.get());

// Three deep, a captured parameter, arrows.
function add(a) { return function (b) { return function (c) { return a + b + c; }; }; }
print(add(1)(2)(3));
const compose = (f, g) => x => f(g(x));
print(compose(x => x + 1, x => x * 2)(5));

// Function declarations are there before their statement runs.
print(early());
function early() {
  return typeof later + " " + helper();
  function helper() { return "helper"; }
}
var later;

// A named function expression's name is bound inside it only.
var fact = function f(n) { return n <= 1 ? 1 : n * f(n - 1); };
print(fact(5), typeof f);
var keeps = function g() { g = 1; return typeof g; };
print(keeps());

// A function in a block closes over the block's bindings.
{
  let depth = 0;
  function down(n) { depth++; if (n > 0) down(n - 1); return depth; }
  print(down(4));
}

// A block inside a loop: one binding per round.
var ws = [], k = 0;
while (k < 3) { let captured = k * 10; ws[k] = () => captured; k++; }
print(ws[0](), ws[1](), ws[2]());

// Default parameters see the parameters before them; the rest are an array.
function def(a, b = a + 1, ...rest) { return a + " " + b + " " + rest.length; }
print(def(1), def(1, 5), def(1, undefined, 7, 8));
function lazy(a = print("default evaluated")) { return a; }
print(lazy(1), lazy());
print(def.length, add.length, compose.length, def.name, fact.name, compose.name);

// An immediately called function takes a copy.
var out = "";
for (var m = 0; m < 3; m++) { (function (m) { out = out + m; })(m * 2); }
print(out);

// A closure reads a binding before its declaration ran.
function before() {
  var read = function () { return late; };
  try { read(); } catch (e) { print(e.name); }
  let late = "set";
  return read();
}
print(before());
