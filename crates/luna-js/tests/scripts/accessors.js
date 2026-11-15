var o = {
  _v: 1,
  get v() { return this._v; },
  set v(x) { this._v = x * 2; },
  get ro() { return "ro"; },
  set wo(x) { this.last = x; },
};
print(o.v);
o.v = 5;
print(o.v, o._v);
o.ro = 1;
print(o.ro, o.wo);
o.wo = 3;
print(o.last);

// In strict code an assignment no setter takes throws.
(function () { "use strict"; try { o.ro = 1; } catch (e) { print(e.name); } })();

// An inherited accessor runs with the object the property was read on.
function C() {}
C.prototype = o;
var c = new C();
c.v = 7;
print(c.v, c._v, o._v);

// Computed, numeric and string names.
var k = "dyn";
var d = { get [k]() { return "computed"; }, get 1() { return "one"; }, get "s t"() { return "str"; } };
print(d.dyn, d[1], d["s t"]);

// A getter and a setter of one name are one property; a later definition replaces.
var m = { get a() { return 1; }, set a(x) { print("set", x); } };
m.a = 2;
print(m.a);
var r = { get a() { return 1; }, a: 2 };
var r2 = { a: 2, get a() { return 1; } };
print(r.a, r2.a);

// A compound assignment and an update read, then write.
var count = {
  n: 0,
  get x() { print("get"); return this.n; },
  set x(v) { print("set", v); this.n = v; },
};
count.x += 5;
count.x++;
print(count.n);

// What a getter throws reaches the reader; a getter that reads itself ends in an error.
var bad = { get boom() { throw "from getter"; } };
try { bad.boom; } catch (e) { print(e); }
var rec = { get again() { return this.again; } };
try { rec.again; } catch (e) { print(e.name); }

// Methods and the names functions get from where they are defined.
var named = { m() { return 1; }, get g() { return 1; }, f: function () {}, a: () => {}, two(a, b) {} };
print(named.m.name, named.f.name, named.a.name, typeof named.m.prototype, named.two.length);
var assigned;
assigned = function () {};
print(assigned.name, named.m());

print("v" in o, delete o.v, "v" in o);
