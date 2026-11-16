// __proto__ in object literals, and Object.prototype's __proto__ and legacy accessors.
var p = { inherited: 1 };
var a = { __proto__: p };
print(Object.getPrototypeOf(a) === p, a.inherited, Object.keys(a).length);
var b = { "__proto__": p };
print(Object.getPrototypeOf(b) === p);
var c = { ['__proto__']: p };
print(Object.getPrototypeOf(c) === Object.prototype, Object.keys(c).join(), c.__proto__ === p);
var __proto__ = p;
var d = { __proto__ };
print(Object.getPrototypeOf(d) === Object.prototype, d.hasOwnProperty('__proto__'));
var e = { __proto__() { return 'method'; } };
print(Object.getPrototypeOf(e) === Object.prototype, e.__proto__());
var f = { __proto__: null };
print(Object.getPrototypeOf(f), 'toString' in f);
var g = { __proto__: 5 };
print(Object.getPrototypeOf(g) === Object.prototype);

// The accessor on Object.prototype.
var descriptor = Object.getOwnPropertyDescriptor(Object.prototype, '__proto__');
print(typeof descriptor.get, typeof descriptor.set, descriptor.enumerable, descriptor.configurable);
var q = {};
q.__proto__ = p;
print(Object.getPrototypeOf(q) === p, q.__proto__ === p);
q.__proto__ = 7;
print(Object.getPrototypeOf(q) === p);
print((1).__proto__ === Object.getPrototypeOf(1), 'abc'.__proto__ === Object.getPrototypeOf('abc'));
try { descriptor.get.call(undefined); } catch (error) { print(error.constructor.name); }
try { descriptor.set.call(null, {}); } catch (error) { print(error.constructor.name); }
print(descriptor.set.call(1, {}));
var frozen = Object.preventExtensions({});
try { frozen.__proto__ = p; } catch (error) { print(error.constructor.name); }
var cyclic = {};
try { p.__proto__ = Object.create(p); } catch (error) { print(error.constructor.name); }
var bare = Object.create(null);
bare.__proto__ = p;
print(Object.getPrototypeOf(bare), bare.__proto__ === p);

// __defineGetter__, __defineSetter__ and the lookups.
var o = {};
o.__defineGetter__('x', function () { return 'got'; });
o.__defineSetter__('x', function (value) { this.set = value; });
o.x = 3;
print(o.x, o.set, Object.keys(o).join());
var getter = Object.getOwnPropertyDescriptor(o, 'x');
print(getter.enumerable, getter.configurable);
var child = Object.create(o);
print(child.__lookupGetter__('x') === getter.get, child.__lookupSetter__('x') === getter.set);
print(child.__lookupGetter__('set'), ({}).__lookupGetter__('__proto__') === descriptor.get);
try { o.__defineGetter__('y', 1); } catch (error) { print(error.constructor.name); }
print(o.__defineGetter__.length, o.__lookupSetter__.name);
