// A tag receives the same frozen strings object at every call of one site.
var objects = [];
function tag(strings) { objects.push(strings); return strings; }
function site() { return tag`one${1}two`; }
site();
site();
tag`one${1}two`;
print(objects[0] === objects[1], objects[0] === objects[2]);
print(Object.isFrozen(objects[0]), Object.isFrozen(objects[0].raw), Array.isArray(objects[0]));
var raw = Object.getOwnPropertyDescriptor(objects[0], "raw");
print(raw.writable, raw.enumerable, raw.configurable);
print(objects[0].length, objects[0][0], objects[0][1]);

// raw strings keep escapes; invalid escapes give undefined cooked strings.
function both(strings) { return strings.raw.join("|") + " " + strings.join("|"); }
print(both`a\tb${0}\x41`.length, (function (s) { return s.raw[0].length + " " + s[0].length; })`a\tb`);
function cookedOf(strings) { return strings[0] === undefined ? "undefined" : strings[0]; }
print(cookedOf`\unicode`, cookedOf`\xg`, cookedOf`\01`);
print((function (s) { return s.raw[0]; })`\unicode`);

// Substitutions are passed after the strings, evaluated in order.
var order = [];
function values(strings, ...rest) { return rest.join(); }
print(values`${order.push(1)}${order.push(2)}${3}`, order.join());

// A member tag is called with its object as this.
var receiver = { name: "receiver", tag(strings) { return this.name; } };
print(receiver.tag`x`, receiver["tag"]`y`);

// Untagged templates convert their substitutions to strings.
print(`${1 + 1} and ${"two"} and ${{ toString() { return "three"; } }}`);
