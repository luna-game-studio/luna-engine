// A typed array's sort with a comparator that disagrees with itself: the order is the
// implementation's, and luna-js sorts the positions with official QuickJS's quicksort, ties
// broken by position, so it gives QuickJS's order and makes its calls. A comparator that
// throws leaves the array as it was; one that shrinks or detaches the buffer leaves the
// elements the view still has sorted.

var seed = 7;
function next() { seed = (seed * 1103515245 + 12345) % 2147483648; return seed; }

function sorted(Kind, count, compare) {
    var a = new Kind(count);
    for (var i = 0; i < count; i++) a[i] = Kind === BigInt64Array ? BigInt(next() % 100 - 50) : next() % 100 - 50;
    var calls = 0;
    try {
        a.sort(function (x, y) { calls++; return compare(Number(x), Number(y), calls); });
        print(Kind.name, count, "sorted", calls, Array.prototype.join.call(a));
    } catch (e) {
        print(Kind.name, count, "threw", e, calls, Array.prototype.join.call(a));
    }
}

var kinds = [Int8Array, Uint16Array, Float32Array, Float64Array, BigInt64Array];
for (var k = 0; k < kinds.length; k++) {
    sorted(kinds[k], 5, function (x, y, calls) { return (x * 7 + y * 3 + calls) % 3 - 1; });
    sorted(kinds[k], 40, function (x, y, calls) { return (x * 7 + y * 3 + calls) % 3 - 1; });
    sorted(kinds[k], 100, function (x, y, calls) { return calls % 5 === 0 ? 0 : x < y ? 1 : -1; });
    sorted(kinds[k], 30, function (x, y, calls) { if (calls === 20) throw "stop"; return x - y; });
}

var b = new ArrayBuffer(16, { maxByteLength: 16 });
var shrunk = new Uint8Array(b);
for (var i = 0; i < 16; i++) shrunk[i] = 16 - i;
var once = true;
shrunk.sort(function (x, y) { if (once) { once = false; b.resize(6); } return x - y; });
print("shrunk", shrunk.length, Array.prototype.join.call(shrunk));
var c = new ArrayBuffer(8);
var detached = new Int16Array(c);
detached.set([4, 3, 2, 1]);
var done = false;
detached.sort(function (x, y) { if (!done) { done = true; c.transfer(); } return x - y; });
print("detached", detached.length, Array.prototype.join.call(detached));
