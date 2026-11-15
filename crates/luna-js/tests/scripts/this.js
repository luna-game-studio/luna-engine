var global = this;
function sloppy() { return this; }
function strict() { "use strict"; return this; }
print(sloppy() === global, strict() === undefined);

var o = {
  name: "o",
  sloppy: sloppy,
  strict: strict,
  arrow: () => this,
  method() { return this.name; },
  inner: function () { var f = () => this.name; return f(); },
};
print(o.sloppy() === o, o.strict() === o, o.arrow() === global, o.method(), o.inner());
var detached = o.sloppy;
print(detached() === global, (0, o.strict)() === undefined, o["method"]());

// `new` makes the object, and the function fills it.
function Point(x, y) { this.x = x; this.y = y; }
Point.prototype.sum = function () { return this.x + this.y; };
var pt = new Point(1, 2);
print(pt.x, pt.y, pt.sum(), pt instanceof Point, pt.constructor === Point);
var ns = { Point: Point };
print(new ns.Point(3, 4).sum(), new Point().x, new Point(new Point(1, 2).sum(), 1).x);
var bare = new Point;
print(bare.y);

// new.target is the constructor under `new`, and undefined in a call.
function Target() { return new.target; }
print(Target() === undefined, new Target() === Target);
function Checks() { this.viaNew = new.target === Checks; }
print(new Checks().viaNew);

// An object a constructor returns replaces the new one; another value does not.
function ReturnsObject() { this.a = 1; return { b: 2 }; }
function ReturnsPrimitive() { this.a = 1; return 5; }
print(new ReturnsObject().a, new ReturnsObject().b, new ReturnsPrimitive().a);

// Arrows and methods are not constructors.
try { new (() => 1)(); } catch (e) { print(e.name); }
try { new o.method(); } catch (e) { print(e.name); }
try { new o.name(); } catch (e) { print(e.name); }

// An arrow has the `this` and the new.target of the function around it.
function Lex() {
  var arrow = () => new.target === Lex && this instanceof Lex;
  this.ok = arrow();
}
print(new Lex().ok);
var top = () => this;
print(top() === global);

// What is called is not a function.
try { o.missing(); } catch (e) { print(e.name); }
try { o.name(); } catch (e) { print(e.name); }

// A function has a prototype object when it can construct.
print(typeof Point.prototype, Point.prototype.constructor === Point);
print(typeof (() => 1).prototype, typeof o.method.prototype);
function Odd() {}
Odd.prototype = 5;
var odd = new Odd();
print(odd instanceof Point, typeof odd);

// A method reached through an optional chain keeps its `this`.
var chained = { name: "chained", get() { return this.name; } };
var nothing = null;
print(chained?.get(), (chained?.get)(), chained.get?.(), (chained.get)?.(), nothing?.get(), (nothing?.get)?.());
