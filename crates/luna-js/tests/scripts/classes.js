// Base and derived classes: constructors, methods, accessors, statics and super.
class Shape {
  constructor(name) {
    this.name = name;
    this.made = new.target.name;
  }
  describe() { return 'a shape called ' + this.name; }
  get label() { return '<' + this.name + '>'; }
  set label(value) { this.name = value.slice(1, -1); }
  static create(name) { return new this(name); }
  static kind() { return 'shape'; }
}

class Circle extends Shape {
  constructor(radius) {
    super('circle');
    this.radius = radius;
  }
  describe() { return super.describe() + ' of radius ' + this.radius; }
  get label() { return super.label + '!'; }
  static kind() { return 'round ' + super.kind(); }
  grow() {
    super.radius = this.radius * 2;
    return this.radius;
  }
}

var c = new Circle(2);
print(c.describe());
print(c.label, c.made);
c.label = '<disc>';
print(c.name, c instanceof Circle, c instanceof Shape);
print(Circle.kind(), Circle.create(3).describe());
print(c.grow(), Object.getPrototypeOf(Circle) === Shape);
print(typeof Shape, Shape.name, Circle.length, Shape.prototype.constructor === Shape);
print(Object.keys(Shape.prototype).length, Object.getOwnPropertyNames(Shape.prototype).join());

// A class expression's name is bound inside it, and only there.
var Named = class Inner {
  who() { return Inner.name; }
};
print(new Named().who(), typeof Inner);

// Anonymous classes take their name from where they are defined.
var anonymous = class {};
var holder = { ['computed' + 1]: class {} };
print(anonymous.name, holder.computed1.name);

// Methods are not enumerable, and accessors pair up.
var descriptor = Object.getOwnPropertyDescriptor(Shape.prototype, 'label');
print(typeof descriptor.get, typeof descriptor.set, descriptor.enumerable);

// super in an arrow and in an object literal's method.
class Base { greet() { return 'hello'; } }
class Derived extends Base {
  greet() { var arrow = () => super.greet(); return arrow() + ' world'; }
}
print(new Derived().greet());
var proto = { hi() { return 'proto hi'; } };
var object = { hi() { return super.hi() + ' and more'; } };
Object.setPrototypeOf(object, proto);
print(object.hi());

// A derived class's default constructor passes every argument on.
class Pair { constructor(a, b) { this.sum = a + b; } }
class Passing extends Pair {}
print(new Passing(3, 4).sum);

// An arrow that calls super() before this is read.
class Late extends Pair {
  constructor() {
    var make = () => super(1, 2);
    make();
    this.after = this.sum * 10;
  }
}
print(new Late().after);

// Getters and setters with computed keys, and a static method named after a symbol.
var key = 'dyn';
class Keys {
  get [key + 'amic']() { return 'got'; }
  static [Symbol.iterator]() { return 'iterating'; }
}
print(new Keys().dynamic, Keys[Symbol.iterator](), Keys[Symbol.iterator].name);
