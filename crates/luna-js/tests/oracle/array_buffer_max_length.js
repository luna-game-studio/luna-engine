// The longest buffer is 2^31 - 1 bytes, official QuickJS's bound, and so is the longest a
// resizable or growable one may grow to: a longer length or maximum throws a RangeError
// before a byte is allocated, the object made first. The buffers at the bound itself take
// two gigabytes, so the cases inside it are short.

function attempt(name, make) {
    try {
        var made = make();
        print(name, "made", made.byteLength, made.maxByteLength);
    } catch (e) {
        print(name, "threw", e.constructor.name);
    }
}

var max = 2 ** 31 - 1;
attempt("ArrayBuffer one past", function () { return new ArrayBuffer(max + 1); });
attempt("ArrayBuffer 2^53 - 1", function () { return new ArrayBuffer(2 ** 53 - 1); });
attempt("ArrayBuffer 2^53", function () { return new ArrayBuffer(2 ** 53); });
attempt("ArrayBuffer max one past", function () { return new ArrayBuffer(0, { maxByteLength: max + 1 }); });
attempt("ArrayBuffer length past max", function () { return new ArrayBuffer(9, { maxByteLength: 8 }); });
attempt("SharedArrayBuffer one past", function () { return new SharedArrayBuffer(max + 1); });
attempt("SharedArrayBuffer max one past", function () { return new SharedArrayBuffer(0, { maxByteLength: max + 1 }); });
attempt("resize past", function () { var b = new ArrayBuffer(1, { maxByteLength: 8 }); b.resize(max + 1); return b; });
attempt("transfer past", function () { return new ArrayBuffer(1).transfer(max + 1); });
attempt("ArrayBuffer inside", function () { return new ArrayBuffer(2 ** 16, { maxByteLength: 2 ** 17 }); });
attempt("SharedArrayBuffer inside", function () { return new SharedArrayBuffer(2 ** 16, { maxByteLength: 2 ** 17 }); });
attempt("transfer inside", function () { return new ArrayBuffer(4, { maxByteLength: 16 }).transfer(12); });
