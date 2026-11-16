// Array.prototype.sort with a comparator that is not a consistent comparator, where
// ECMA-262 leaves the order to the implementation and luna-js follows official QuickJS: its
// introspective quicksort (median of three, three-way partition, insertion sort below seven
// elements, heapsort past depth 50) over the values present, ties broken by position, then
// the undefineds, then the holes deleted. Also how often the comparator is called, which
// follows from the same algorithm, and the order with a comparator that throws part way.
//
// Never compared: nothing; every line is the oracle's.

function seeded(seed) {
    return function () {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        return seed / 2147483648;
    };
}

var sizes = [0, 1, 2, 3, 5, 6, 7, 8, 13, 31, 64, 200];
for (var s = 0; s < sizes.length; s++) {
    var n = sizes[s], random = seeded(n + 1), a = [], calls = 0;
    for (var i = 0; i < n; i++) a.push(i);
    a.sort(function () { calls++; return random() < 0.5 ? -1 : 1; });
    print(n, calls, a.join(","));
    var b = [];
    for (var j = 0; j < n; j++) b.push(j % 7);
    calls = 0;
    b.sort(function (x, y) { calls++; return (x + y) % 3 - 1; });
    print(n, calls, b.join(","));
}

var always = [5, 3, 8, 1, 9, 2, 7, 4, 6, 0, 11, 10];
print(always.slice().sort(function () { return 1; }).join(","));
print(always.slice().sort(function () { return -1; }).join(","));
print(always.slice().sort(function () { return 0; }).join(","));
print(always.slice().sort(function (x, y) { return x < y; }).join(","));
print(always.slice().sort(function () { return NaN; }).join(","));

var count = 0, thrower = always.slice();
try {
    thrower.sort(function (x, y) { if (++count === 9) throw new RangeError("stop"); return x - y; });
} catch (e) {
    print(e.name, count, thrower.join(","));
}

var holes = [3, , undefined, 1, , 2, undefined];
holes.sort(function (x, y) { return y - x; });
print(holes.length, Object.keys(holes).join(","), String(holes[3]), String(holes[4]));
