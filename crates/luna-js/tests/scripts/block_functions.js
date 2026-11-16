// Block-level function declarations in sloppy code, with their var-scoped twin.
print(typeof f, f);
{
    print(typeof f);
    function f() { return 'f'; }
}
print(typeof f, f());

// Not hoisted out of a block whose scope has a let of the same name.
{
    let g = 1;
    {
        function g() {}
    }
    print(typeof g);
}
print(typeof g);

// Not hoisted when a let at the function's top level has the name.
function letted() {
    let h = 'let';
    { function h() {} }
    return h;
}
print(letted());

// The twin takes the value at the declaration, not at the block's entry. (Official
// QuickJS gives the twin the function here; ECMA-262 B.3.2.1 and V8 give it 1.)
function twin() {
    var seen = [];
    {
        seen.push(typeof t);
        t = 1;
        seen.push(t);
        function t() {}
        seen.push(typeof t);
        t = 2;
    }
    seen.push(t);
    return seen.join();
}
print(twin());

// In a switch, a loop body block and a try.
function places() {
    switch (1) { case 1: function s() { return 's'; } }
    for (var n = 0; n < 1; n++) { function l() { return 'l'; } }
    try { function tr() { return 'tr'; } } finally {}
    return s() + l() + tr();
}
print(places());

// A parameter of the same name keeps its value until the declaration runs.
function param(p) {
    var before = p;
    { function p() {} }
    return [before, typeof p].join();
}
print(param('given'));

// Only plain functions: a generator or async function stays in its block.
{ function* gen() {} async function af() {} }
print(typeof gen, typeof af);

// Strict code has no twin.
(function () {
    'use strict';
    {
        function strict() {}
    }
    print(typeof strict);
})();

// Global code: the twin is a property of the global object.
{ function onGlobal() {} }
print(typeof globalThis.onGlobal, Object.getOwnPropertyDescriptor(globalThis, 'onGlobal').configurable);
