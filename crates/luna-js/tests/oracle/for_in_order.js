// The order for-in visits keys in, where ECMA-262's EnumerateObjectProperties leaves it to
// the implementation and luna-js follows official QuickJS: the own string keys of an object
// in [[OwnPropertyKeys]] order (integer keys ascending, then the others as created), then
// its prototype's but for the names an earlier object had when the walk reached it; a key
// deleted before the walk reaches it is skipped, a key added during the walk is not
// visited, and a prototype changed during the walk is read when the walk reaches it.
//
// Never compared: nothing; every line is the oracle's.

function keys(object) {
    var seen = [];
    for (var key in object) seen.push(key);
    return seen.join(",");
}

print(keys({ b: 1, 10: 1, a: 1, 2: 1, "-1": 1, "01": 1, 4294967295: 1, 4294967294: 1 }));
var proto = { p2: 1, 0: 1, p1: 1 };
var object = Object.create(proto);
object.o = 1;
object[1] = 1;
print(keys(object));

// A shadowing key visited once, from the object that has it first.
var shadowed = Object.create({ a: 1, b: 1, c: 1 });
shadowed.b = 2;
print(keys(shadowed));

// Deletions and additions while walking.
var walked = { a: 1, b: 1, c: 1 }, seen = [];
for (var key in walked) {
    seen.push(key);
    if (key === "a") { delete walked.c; walked.d = 1; }
}
print(seen.join(","));

// A key the object had when the walk reached it hides the prototype's, also once deleted.
var parent = { x: 1 };
var child = Object.create(parent);
child.y = 3;
child.x = 2;
seen = [];
for (var key in child) {
    seen.push(key);
    if (key === "y") delete child.x;
}
print(seen.join(","));

// The prototype is read when the walk reaches it.
var first = { a: 1 }, second = { z: 1 };
var changing = Object.create(first);
changing.own = 1;
seen = [];
for (var key in changing) {
    seen.push(key);
    Object.setPrototypeOf(changing, second);
}
print(seen.join(","));

// An array, a function, an arguments object and a boolean wrapper.
var array = [1, 2];
array.extra = 1;
print(keys(array), keys(function f(a) {}), keys((function () { return arguments; })(1, 2)), keys(Object(true)));
