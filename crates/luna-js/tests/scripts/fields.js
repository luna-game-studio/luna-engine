// Public and static fields: initialised in order, with this bound.
var log = [];
function note(what) { log.push(what); return what; }

class Counter {
  first = note('first');
  second = this.first + ' then second';
  [note('key')] = note('computed');
  static total = note('static');
  static double = Counter.total + '!';
  count = 0;
}
print(log.join());
var a = new Counter();
print(a.first, '|', a.second, '|', a.key, a.count);
print(Counter.total, Counter.double);
print(log.join());
new Counter();
print(log.join());

// Fields are own, enumerable, writable and configurable data properties.
var descriptor = Object.getOwnPropertyDescriptor(a, 'count');
print(descriptor.writable, descriptor.enumerable, descriptor.configurable);
print(Object.keys(a).join());

// A derived class's fields are defined once super() returns.
class Base { constructor() { this.seen = this.extra; } }
class WithFields extends Base {
  extra = 'extra';
  constructor() {
    super();
    this.after = this.extra;
  }
}
var w = new WithFields();
print(w.seen, w.after);

// Functions in fields are named after them.
class Named {
  method = function () {};
  arrow = () => this;
  static ['comp' + 'uted'] = () => {};
}
var n = new Named();
print(n.method.name, n.arrow.name, n.arrow() === n, Named.computed.name);

// A field without an initialiser is undefined, and fields override inherited setters.
var proto = { set value(v) { print('setter called'); } };
function Parent() {}
Parent.prototype = proto;
class Child extends Parent { value; }
var child = new Child();
print(Object.prototype.hasOwnProperty.call(child, 'value'), child.value);

// Initialisers reach the bindings of the function the class is in.
function local() {
  let seed = 5;
  var other = 'other';
  class L {
    x = seed * 2;
    static y = seed + 1;
    z = () => other;
  }
  return [new L().x, L.y, new L().z()].join();
}
print(local());
