// The variables a direct eval declares in a function's parameters: in a scope of the
// parameters, apart from the body's variables of the same name and from what an eval of the
// body declares, in arrow functions and others, and `arguments` declared that way in an
// arrow; an eval in a closure of the parameters, which sees none of the body's
// declarations; a `var` of the body named as a parameter, which starts with its value; and
// an eval of the body declaring a `var` or a function named as a parameter, in the body's
// scope. Left out, where official QuickJS departs from ECMA-262: deleting such a `var` of an
// eval (QuickJS keeps it), and a closure of the parameters reading `arguments` after the
// body's `var arguments` is assigned (QuickJS gives the body's value). Nothing here is
// implementation-defined; official QuickJS and luna-js both follow ECMA-262.
var x = 'outside', probe;
var arrow = (a = eval('var x = "param"'), read = () => x) => {
  var x = 'body';
  probe = () => x;
  return read();
};
out(arrow(), probe(), x);
function plain(a = eval('var x = "param"'), read = () => x) {
  var x = 'body';
  probe = () => x;
  return read();
}
out(plain(), probe(), x);
var unshadowed = (a = eval('var y = "param"'), read = () => y) => {
  probe = () => y;
  return read();
};
out(unshadowed(), probe(), typeof y);
var later = (a = () => z, b = eval('var z = "param"')) => {
  var z = 'body';
  return [a(), z];
};
out(later());
var args = (a = eval('var arguments = "param"'), read = () => arguments) => {
  var arguments = 'body';
  return [arguments, read()];
};
out(args());
function named(a = eval('var named = 1'), read = () => named) {
  return read();
}
out(named(), typeof named);
var g = 'g';
out((function (a = () => eval('g')) { var g = 1; return a(); })());
out((function (a = () => eval('typeof h')) { function h() {} return a(); })());
out((function (a = () => eval('typeof l')) { let l = 1; return a(); })());
out((function (a = eval('var w = 1'), b = () => w) { eval('var w = 3'); return [w, b()]; })());
out((function (a, b = () => a) { var a = 9; return [a, b()]; })(4));
out((function (a, b = () => a) { function a() {} return [typeof a, b()]; })(4));
out((function (a, b = () => a) { var a; return [a, b()]; })(4));
out(((a, b = () => a) => { var a = 9; return [a, b()]; })(4));
out((function (a, b = () => a, c = eval('var q = 7')) { var a; eval('var q = 8'); return [a, b(), q, (() => q)()]; })(2));
out((function (a = () => eval('var v = 1; v'), b = () => typeof v) { var v = 5; return [a(), b(), v]; })());
out((function (a, ...r) { var r = 3; return [r, (() => a)()]; })(1, 2));
out((function ({ a }, b = () => a) { var a = 3; return [a, b()]; })({ a: 1 }));
function kind(get) { try { return String(get()); } catch (e) { return e.constructor.name; } }
out(kind(() => (function (a, b = 1) { eval('var a = 11'); return a; })(4)));
out(kind(() => (function (a = 1) { eval('var a = 11'); return a; })(4)));
out(kind(() => (function (a, b = 1) { eval('function a() {}'); return typeof a; })(4)));
out(kind(() => ((a, b = 1) => { eval('var a = 11'); return a; })(4)));
out(kind(() => ((a, b = 1) => { eval('function a() {}'); return typeof a; })(4)));
out(kind(() => (function (a, b = 1) { { eval('var a = 11'); } return (() => a)(); })(4)));
out(kind(() => (function (a, b = 1) { let c; eval('var c = 11'); return c; })(4)));
out(kind(() => (function (a = eval('var a = 5')) { return a; })()));
out(kind(() => (function (a = (arguments = 5)) { var arguments; return arguments; })()));
out(kind(() => (function (a = 1) { var arguments; return typeof arguments; })()));
out(kind(() => (function (a, b = () => a) { var a = 2; eval('var a = 11'); return [a, b()]; })(4)));
out(kind(() => (function (a, b = () => eval('a')) { eval('var a = 11'); return [a, b()]; })(4)));
out(kind(() => (function (a, b = 1) { eval('var a = 11'); return eval('a'); })(4)));
out(kind(() => (function (a, b = 1) { return (function () { eval('var a = 3'); return a; })() + a; })(4)));
out(kind(() => (function (a = eval('var z = 1'), b = 1) { eval('var z = 2'); return (() => eval('z'))(); })()));
out(kind(() => (function (a, b = 1) { eval('a = 11'); return a; })(4)));
