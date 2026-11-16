// Function declarations in the blocks of sloppy code (Annex B.3.2 and B.3.3): the binding
// in the block, its var-scoped twin, when the twin is made and when it is skipped, in
// functions and in global code. The twin's value after an assignment to the block's
// binding before the declaration is left out: official QuickJS gives it the function where
// ECMA-262 gives it the assigned value.

function show(label, read) {
    try {
        print(label + ": " + read());
    } catch (error) {
        print(label + ": " + error.constructor.name);
    }
}

// The twin is undefined before the block and the function after it.
(function () {
    show("before", function () { return typeof f; });
    { function f() { return "f"; } }
    show("after", function () { return f(); });
})();

// Sibling blocks: the later declaration updates the twin.
(function () {
    { function g() { return "first"; } }
    show("first block", function () { return g(); });
    { function g() { return "second"; } }
    show("second block", function () { return g(); });
})();

// A function declared at the top level of the same function is updated by the block's.
(function () {
    show("existing before", function () { return h(); });
    { function h() { return "inner"; } }
    show("existing after", function () { return h(); });
    function h() { return "outer"; }
})();

// A var of the name is updated, and starts as undefined.
(function () {
    show("var before", function () { return typeof v; });
    var v = 1;
    show("var assigned", function () { return v; });
    { function v() {} }
    show("var after", function () { return typeof v; });
})();

// Skipped: a let in a block between, a let at the top of the function, a parameter.
(function () {
    { let s = "let"; { function s() {} } show("let between", function () { return s; }); }
    show("let between, outside", function () { return typeof s; });
})();
(function () {
    let t = "top let";
    { function t() {} }
    show("top let", function () { return t; });
})();
(function (p) {
    { function p() {} }
    show("parameter", function () { return p; });
})("argument");
(function () {
    { function arguments() {} }
    show("arguments", function () { return typeof arguments; });
})();

// Nested blocks: the inner declaration conflicts with the outer block's and is skipped.
(function () {
    { function n() { return "outer block"; } { function n() { return "inner block"; } } }
    show("nested", function () { return n(); });
})();

// The block's binding is independent of the twin once the declaration ran.
(function () {
    var seen;
    { function i() { return "i"; } i = 2; seen = i; }
    show("independent", function () { return [seen, typeof i].join(); });
})();

// In switch cases, loops, try, catch and labels.
(function () {
    switch (1) { case 0: function c0() {} break; case 1: function c1() { return "case"; } }
    show("switch", function () { return [typeof c0, c1()].join(); });
    for (var k = 0; k < 2; k++) { function l() { return k; } }
    show("loop", function () { return l(); });
    try { function tr() { return "try"; } } catch (e) {}
    show("try", function () { return tr(); });
    try { throw null; } catch (e) { function ca() { return "catch"; } }
    show("catch body", function () { return ca(); });
    try { throw null; } catch (q) { if (true) function q() { return "catch name"; } }
    show("catch parameter", function () { return q(); });
    try { throw {}; } catch ({ r }) { { function r() {} } }
    show("destructured catch", function () { return typeof r; });
    { label: function lab() { return "label"; } }
    show("label", function () { return lab(); });
})();

// The clause of an if, taken or not.
(function () {
    show("clause before", function () { return typeof yes; });
    if (true) function yes() { return "yes"; } else function no() { return "no"; }
    show("clause after", function () { return [yes(), typeof no].join(); });
    if (false) function never() {}
    show("clause not taken", function () { return typeof never; });
})();

// Generators and async functions stay in their blocks.
(function () {
    { function* gen() {} async function as() {} }
    show("generator", function () { return [typeof gen, typeof as].join(); });
})();

// Global code: the twin is a global var.
show("global before", function () { return typeof globalBlock; });
{ function globalBlock() { return "global"; } }
show("global after", function () { return globalBlock(); });
show("global property", function () {
    var descriptor = Object.getOwnPropertyDescriptor(globalThis, "globalBlock");
    return [descriptor.writable, descriptor.enumerable, descriptor.configurable].join();
});
if (true) function globalClause() { return "global clause"; }
show("global clause", function () { return globalClause(); });
{ let globalLet = "let"; { function globalLet() {} } }
show("global let between", function () { return typeof globalLet; });
