// for...of over an array, a string by code points, and a custom iterable.
var seen = [];
for (var item of [1, 2, 3]) seen.push(item);
print(seen.join());
seen = [];
for (const ch of "a😀b") seen.push(ch.length);
print(seen.join());
function range(n) {
  var log = { next: 0, returned: 0 };
  var iterable = {
    log: log,
    [Symbol.iterator]() {
      var i = 0;
      return {
        next() { log.next++; return i < n ? { value: i++, done: false } : { done: true }; },
        return() { log.returned++; return {}; },
      };
    },
  };
  return iterable;
}
var r = range(3);
seen = [];
for (let value of r) seen.push(value);
print(seen.join(), r.log.next, r.log.returned);

// break, return and throw from the body call return() on the iterator once.
r = range(10);
for (var value of r) { if (value == 2) break; }
print("break", value, r.log.next, r.log.returned);
r = range(10);
function early() { for (var value of r) { if (value == 1) return value; } }
print("return", early(), r.log.returned);
r = range(10);
try { for (var value of r) { throw new Error("stop"); } } catch (error) { print("throw", error.message, r.log.returned); }
r = range(10);
outer: for (var a of [1, 2]) { for (var b of r) { continue outer; } }
print("continue outer", r.log.returned);
r = range(10);
for (var value of r) { if (value < 3) continue; break; }
print("continue then break", value, r.log.returned);

// Each iteration has its own let binding.
var closures = [];
for (let x of [1, 2, 3]) closures.push(() => x);
print(closures[0](), closures[1](), closures[2]());

// Destructuring heads.
var pairs = [];
for (var [k, v] of [["a", 1], ["b", 2]]) pairs.push(k + v);
for (const { name, size = 0 } of [{ name: "c" }, { name: "d", size: 4 }]) pairs.push(name + size);
var o = {};
for (o.last of [7, 8]);
print(pairs.join(), o.last);

// The head's let is not initialised while the iterable is evaluated.
try { for (let tdz of [tdz]); } catch (error) { print(error.constructor.name); }

// A result that is not an object throws a TypeError.
var bad = { [Symbol.iterator]() { return { next() { return 1; } }; } };
try { for (var x of bad); } catch (error) { print(error.constructor.name); }
