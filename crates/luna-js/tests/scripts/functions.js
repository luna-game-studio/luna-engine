// two declarations of one name: the last wins, before any statement
print(dup());
function dup() { return 1; }
function dup() { return 2; }
var dup2 = 5; function dup2() {} print(typeof dup2);
// function in switch case, closure over the switch's let
function sw(k) { switch (k) { case 1: let v = "one"; return inner(); function inner() { return v; } case 2: return typeof inner; } }
print(sw(1), sw(2));
// nested try in loops with labelled break and continue
var log = "";
outer: for (var i = 0; i < 3; i++) {
  for (var j = 0; j < 3; j++) {
    try {
      try { if (j == 1) continue outer; if (i == 2) break outer; log += i + "" + j + " "; }
      finally { log += "f1 "; }
    } finally { log += "f2 "; }
  }
}
print(log);
// exception inside a finally inside a catch
function deep() {
  try { throw "a"; }
  catch (e) { try { throw e + "b"; } finally { print("inner"); } }
  finally { print("outer"); }
}
try { deep(); } catch (e) { print(e); }
// a catch parameter captured by a closure, one per catch
var cs = [];
for (var n = 0; n < 2; n++) { try { throw n; } catch (e) { cs[n] = () => e; } }
print(cs[0](), cs[1]());
// mapped arguments with a closure and a later reassignment of the parameter
function m(a, b) { var f = () => a + b; arguments[0] = 10; b = 5; return f() + arguments[1]; }
print(m(1, 2));
// arguments in a default
function ad(a = arguments.length) { return a; }
print(ad(), ad(undefined, 1, 2));
// this in nested plain functions is not inherited; arrows nest
var o = { v: 1, f() { function g() { return this === undefined || this === globalThis0; } var h = () => () => this.v; return g() + " " + h()(); } };
var globalThis0 = this;
print(o.f());
// a constructor called through a variable holding a member; new with a call result
function A(x) { this.x = x; }
function make() { return A; }
print(new (make())(3).x, new A(new A(1).x + 1).x);
// instanceof walks prototypes; a prototype replaced after construction
function B() {} var b = new B(); B.prototype = {}; print(b instanceof B, new B() instanceof B);
// getter on the prototype chain through element access; setter on the chain
var proto = { get g() { return this.own + 1; }, set s(v) { this.own = v; } };
function C() { this.own = 1; } C.prototype = proto;
var c = new C(); var key = "g"; print(c[key]); c["s"] = 41; print(c.g);
// return in the middle of nested loops inside try/finally
function r() { for (var i = 0; ; i++) { try { for (;;) { if (i == 2) return i; break; } } finally { log = "r" + i; } } }
print(r(), log);
// typeof of an undeclared name inside a function, delete of a local
function t() { var local = 1; return typeof nothing + " " + (delete local) + " " + local; }
print(t());
// function length and name of various forms
print((function (a, b = 1, c) {}).length, ((a, ...r) => 0).length, (function () {}).name === "", (() => {}).name === "");
var obj = { ["k" + 1]: function () {}, plain() {}, get acc() { return 1; } };
print(obj.plain.name);
// callee name shadowed by a parameter and by a var
print((function g(g) { return g; })(7), (function h() { var h = 8; return h; })(), typeof (function k() { return k; })());
// recursion through arguments.callee
print((function (n) { return n <= 1 ? 1 : n * arguments.callee(n - 1); })(5));
// an exception a native throws inside nested frames is caught outside, the stack restored
function lvl1() { return lvl2() + 1; } function lvl2() { return null.x; }
try { lvl1(); } catch (e) { print(e.name); }
print(lvl3()); function lvl3() { return 3; }
// closures created in a loop inside a function called repeatedly share nothing
function mk() { var fs = []; for (let i = 0; i < 2; i++) fs[i] = () => i * 10; return fs; }
var one = mk(), two = mk(); print(one[1](), two[0]());
// compound assignment to a captured variable; update of a captured variable
function acc() { var total = 0; return { add(n) { total += n; return total; }, inc: () => ++total, post: () => total++ }; }
var ac = acc(); print(ac.add(5), ac.inc(), ac.post(), ac.add(0));
// a let captured in a for body by a function declaration in the block
var blk = []; for (let i = 0; i < 2; i++) { function inblock() { return i; } blk[i] = inblock; }
print(blk[0](), blk[1]());
// strict function: assignment to undeclared throws, this undefined, arguments unmapped
(function () { "use strict"; try { undeclaredName = 1; } catch (e) { print(e.name); } })();
// sloppy: creates a global
(function () { createdGlobal = 1; })(); print(createdGlobal);
// finally overriding a break with a continue
var fc = ""; for (var q = 0; q < 3; q++) { try { if (q == 1) break; } finally { if (q == 1) continue; } fc += q; } print(fc);
// throw in a default parameter, caught by the caller
function tp(a = (() => { throw "from default"; })()) {} try { tp(); } catch (e) { print(e); }
// immediately invoked arrow with rest
print(((...xs) => xs.length)(1, 2, 3));
// conditional and logical chains of calls
function id(x) { return x; } print(id(0) || id("") || id("last"), id(1) && id(2), id(null) ?? id("dflt"));
// new.target in a function called by an arrow called by new
function NT() { var a = () => (() => new.target === NT)(); this.r = a(); } print(new NT().r);
// string keys that are indices in arguments
function ix() { return arguments["1"] + arguments[0]; } print(ix("a", "b"));
// A strict assignment to an undeclared name runs its right side before it throws.
var sideEffects = [];
(function () {
    "use strict";
    try { notDeclared = sideEffects.push('right side'); } catch (e) { print(e.name, sideEffects.join()); }
    try { notDeclared += sideEffects.push('compound'); } catch (e) { print(e.name, sideEffects.join()); }
})();
