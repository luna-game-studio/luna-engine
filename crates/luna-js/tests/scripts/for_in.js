// Integer keys ascending, then strings in insertion order.
var keys = [];
var object = { b: 1, 2: 1, a: 1, 1: 1, [Symbol("s")]: 1 };
for (var key in object) keys.push(key);
print(keys.join());

// Inherited enumerable keys come after own ones, and a shadowed key is visited once.
var proto = { inherited: 1, shared: 1 };
var child = Object.create(proto);
child.own = 1;
child.shared = 2;
Object.defineProperty(proto, "hidden", { value: 1, enumerable: false });
keys = [];
for (var key in child) keys.push(key);
print(keys.join());

// A non-enumerable own key hides an enumerable inherited one of the same name.
var shadowing = Object.create({ masked: 1 });
Object.defineProperty(shadowing, "masked", { value: 2, enumerable: false });
keys = [];
for (var key in shadowing) keys.push(key);
print(keys.length);

// Keys deleted during the loop are skipped; keys added are not visited.
var changing = { a: 1, b: 2, c: 3 };
keys = [];
for (var key in changing) {
  keys.push(key);
  if (key == "a") { delete changing.b; changing.d = 4; }
}
print(keys.join());

// Arrays give their indices as strings.
keys = [];
for (var index in ["x", "y"]) keys.push(typeof index + index);
print(keys.join());

// null and undefined give nothing.
var count = 0;
for (var key in null) count++;
for (var key in undefined) count++;
print(count);

// Destructuring heads and member targets.
var letters = [];
for (var [first, second] in { ab: 1, cd: 2 }) letters.push(second + first);
var holder = {};
for (holder.key in { only: 1 });
print(letters.join(), holder.key);
