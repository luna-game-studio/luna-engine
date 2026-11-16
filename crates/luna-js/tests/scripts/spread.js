// Spread in calls, of arrays, strings and a custom iterable.
function list() { return Array.prototype.join.call(arguments, ","); }
print(list(...[1, 2], 3, ...[4]));
print(list(..."ab😀".length > 0 ? "xy" : ""));
var countdown = {
  [Symbol.iterator]() {
    var n = 3;
    return { next() { return n > 0 ? { value: n--, done: false } : { value: "ignored", done: true }; } };
  },
};
print(list(...countdown), list(...countdown, ...countdown));
print(Math.pow(...[2, 10]));

// Spread in array literals, with holes kept where the literal has them.
var holes = [, ...[1, 2], , ...""];
print(holes.length, 0 in holes, holes[1], holes[2], 3 in holes);
print([..."abc"].length, [...countdown].join());
var inner = [1, , 3];
var copied = [...inner];
print(copied.length, 1 in copied, copied[1]);

// new with spread.
function Pair(a, b) { this.sum = a + b; }
print(new Pair(...[3, 4]).sum);

// A method call keeps its this.
var holder = { base: 10, add(a, b) { return this.base + a + b; } };
print(holder.add(...[1, 2]));

// Spread of what is not iterable throws a TypeError.
try { list(...{}); } catch (error) { print(error.constructor.name); }
try { [...null]; } catch (error) { print(error.constructor.name); }

// Object spread copies own enumerable string and symbol keys, and calls getters once.
var calls = 0;
var symbol = Symbol("k");
var from = { a: 1, get b() { calls++; return 2; }, [symbol]: 3 };
Object.defineProperty(from, "hidden", { value: 4, enumerable: false });
var to = { z: 0, ...from, a: 5 };
print(Object.keys(to).join(), to.a, to.b, to[symbol], "hidden" in to, calls);
print(Object.getOwnPropertyDescriptor(to, "b").value, typeof Object.getOwnPropertyDescriptor(to, "b").get);
print(Object.keys({ ...null, ...undefined, ...1, ...true }).length);
var proto = { inherited: 1 };
var child = Object.create(proto);
child.own = 2;
print(Object.keys({ ...child }).join());
