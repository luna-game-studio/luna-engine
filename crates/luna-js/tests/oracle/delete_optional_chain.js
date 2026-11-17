// `delete` of an optional chain: the property deleted when the chain reaches it, and `true`
// with nothing evaluated after the link that short-circuits.

var o = { b: { c: 1, d: 2 }, k: 3 };
var k = "k";
print(delete o?.b.c, "c" in o.b);
print(delete o?.[k], k in o);
print(delete o?.b?.d, "d" in o.b);
var none = null;
var evaluated = 0;
print(delete none?.b, delete none?.[evaluated++], delete none?.b.c.d, evaluated);
var u;
print(delete u?.x.y, delete (u?.x));
print(delete o?.missing, delete o.b?.missing);
var frozen = Object.freeze({ f: 1 });
print(delete frozen?.f, "f" in frozen);
(function () {
    "use strict";
    try {
        delete frozen?.f;
        print("deleted");
    } catch (error) {
        print(error.constructor.name);
    }
    print(delete none?.f);
})();
var calls = 0;
var f = function () { calls++; return {}; };
print(delete f?.(), delete none?.(), calls);
