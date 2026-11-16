// The traps a proxy sees, in order, in the operations whose steps ECMA-262 leaves to the
// implementation and luna-js orders as official QuickJS does: for-in over a proxy and over
// an object whose prototype is a proxy (EnumerateObjectProperties), and the reads, writes
// and comparisons of Array.prototype.sort over a proxy (SortIndexedProperties' comparisons).
//
// Never compared: toSorted's reads, where official QuickJS asks `has` before each `get` and
// ECMA-262 reads through holes with `get` alone.

var log = [];
function logged(target) {
    return new Proxy(target, {
        getPrototypeOf: function (t) { log.push("getPrototypeOf"); return Reflect.getPrototypeOf(t); },
        getOwnPropertyDescriptor: function (t, k) { log.push("gopd " + String(k)); return Reflect.getOwnPropertyDescriptor(t, k); },
        ownKeys: function (t) { log.push("ownKeys"); return Reflect.ownKeys(t); },
        has: function (t, k) { log.push("has " + String(k)); return Reflect.has(t, k); },
        get: function (t, k, r) { log.push("get " + String(k)); return Reflect.get(t, k, r); },
        set: function (t, k, v, r) { log.push("set " + String(k)); return Reflect.set(t, k, v, r); },
        deleteProperty: function (t, k) { log.push("delete " + String(k)); return Reflect.deleteProperty(t, k); },
        defineProperty: function (t, k, d) { log.push("define " + String(k)); return Reflect.defineProperty(t, k, d); },
    });
}
function flush(label) {
    print(label + ": " + log.join("; "));
    log = [];
}

for (var key in logged({ a: 1, b: 2, 0: 3 })) log.push("key " + key);
flush("for-in");

var child = Object.create(logged({ p: 1, q: 2 }));
child.own = 1;
for (var key in child) log.push("key " + key);
flush("for-in over a proxy prototype");

var hidden = logged(Object.defineProperty({ a: 1 }, "b", { value: 2, enumerable: false }));
for (var key in hidden) log.push("key " + key);
flush("for-in skips what is not enumerable");

var array = logged([3, 1, , 2]);
Array.prototype.sort.call(array, function (x, y) { log.push("compare " + x + " " + y); return x - y; });
flush("sort");

