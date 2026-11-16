//! `Iterator` and its helpers: laziness, the limits of `take` and `drop`, closing the
//! underlying iterator on `return` and on a throwing callback, `flatMap`'s inner iterables,
//! the consuming methods, `Iterator.from`, the abstract constructor with its accessors, and
//! the shape of the generator and async function prototypes.

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

// The expected output of each program below is what Node 24 prints for it.

#[test]
fn a_throwing_callback_closes_the_underlying_iterator() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var kinds = ['map', 'filter', 'flatMap', 'forEach', 'some', 'every', 'find', 'reduce'];
for (var k = 0; k < kinds.length; k++) {
    var log = [];
    var it = logging([1, 2], log);
    try {
        var r = it[kinds[k]](function () { throw new RangeError('cb'); });
        if (r && typeof r.next === 'function') r.next();
        log.push('no throw');
    } catch (e) { log.push(e.constructor.name); }
    print(kinds[k], log.join(' '));
}
var rlog = []; var bad = logging([1], rlog); bad.return = function () { rlog.push('return'); throw new TypeError('ret'); };
try { bad.map(function () { throw new RangeError('first'); }).next(); } catch (e) { print(e.constructor.name, rlog.join(' ')); }
var nlog = []; var nf = logging([1], nlog);
try { nf.map(1); } catch (e) { print(e.constructor.name, nlog.join(' ')); }
var throwsNext = { next: function () { throw new SyntaxError('n'); }, return: function () { print('closed'); return {}; } }; Object.setPrototypeOf(throwsNext, Iterator.prototype);
try { throwsNext.map(function (x) { return x; }).next(); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"map next0 return RangeError
filter next0 return RangeError
flatMap next0 return RangeError
forEach next0 return RangeError
some next0 return RangeError
every next0 return RangeError
find next0 return RangeError
reduce next0 next1 return RangeError
RangeError next0 return
TypeError return
SyntaxError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn flat_map_rejects_strings_as_inner_iterables() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var log = [];
try { logging([1], log).flatMap(function () { return 'abc'; }).next(); } catch (e) { log.push(e.constructor.name); }
print(log.join(' '));
print([...logging([1], []).flatMap(function () { return new String('ab'); })].join(), [...logging([1, 2], []).flatMap(function (x) { return { next: function () { return { done: x-- <= 0, value: x }; } }; })].join());
try { [...logging([1], []).flatMap(function () { return 5; })]; } catch (e) { print(e.constructor.name); }
try { [...logging([1], []).flatMap(function () { return null; })]; } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"next0 return TypeError
a,b 0,1,0
TypeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn generator_and_async_function_prototypes_have_ecma_262_s_shape() {
    let source = r#"
var GF = Object.getPrototypeOf(function* () {}), AF = Object.getPrototypeOf(async function () {}), AGF = Object.getPrototypeOf(async function* () {});
var GP = GF.prototype, AGP = AGF.prototype;
function d(o, k) { var x = Object.getOwnPropertyDescriptor(o, k); return x ? [typeof x.value, x.writable, x.enumerable, x.configurable].join(':') : 'none'; }
print(Object.getPrototypeOf(GF) === Function.prototype, Object.getPrototypeOf(AF) === Function.prototype, Object.getPrototypeOf(AGF) === Function.prototype);
print(GF.constructor.name, AF.constructor.name, AGF.constructor.name, GF.constructor.length, Object.getPrototypeOf(GF.constructor) === Function);
print(d(GF, 'constructor'), d(AF, 'constructor'), d(AGF, 'constructor'), d(GF, 'prototype'), d(AGF, 'prototype'), d(GF.constructor, 'prototype'));
print(GF[Symbol.toStringTag], AF[Symbol.toStringTag], AGF[Symbol.toStringTag], GP[Symbol.toStringTag], AGP[Symbol.toStringTag]);
print(d(GP, 'constructor'), GP.constructor === GF, AGP.constructor === AGF, Object.getPrototypeOf(GP) === Iterator.prototype);
print(Object.getPrototypeOf(AGP) === Object.getPrototypeOf(Object.getPrototypeOf((async function* () {})())), typeof Object.getPrototypeOf(AGP)[Symbol.asyncIterator]);
print(GF.constructor.prototype === GF, AF.constructor.prototype === AF, AGF.constructor.prototype === AGF);
"#;
    let expected = r#"true true true
GeneratorFunction AsyncFunction AsyncGeneratorFunction 1 true
function:false:false:true function:false:false:true function:false:false:true object:false:false:true object:false:false:true object:false:false:false
GeneratorFunction AsyncFunction AsyncGeneratorFunction Generator AsyncGenerator
object:false:false:true true true true
false function
true true true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn helpers_are_lazy_and_pull_one_value_per_next() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var helpers = [
    ['map', function (it) { return it.map(function (x, i) { return x * 10 + i; }); }],
    ['filter', function (it) { return it.filter(function (x) { return x % 2; }); }],
    ['take', function (it) { return it.take(2); }],
    ['drop', function (it) { return it.drop(1); }],
    ['flatMap', function (it) { return it.flatMap(function (x) { return [x, -x]; }); }],
];
for (var h = 0; h < helpers.length; h++) {
    var log = [];
    var helper = helpers[h][1](logging([1, 2, 3], log));
    log.push('made');
    var out = [];
    for (var k = 0; k < 4; k++) { var r = helper.next(); out.push(r.done ? 'done' : r.value); log.push('|'); }
    print(helpers[h][0], out.join(), log.join(' '));
}
var chained = []; var c = logging([1, 2, 3, 4, 5], chained).map(function (x) { return x + 1; }).filter(function (x) { return x % 2; }).take(1);
print(JSON.stringify(c.next()), JSON.stringify(c.next()), chained.join(' '));
print(Object.prototype.toString.call(c), typeof c.next, Object.getPrototypeOf(Object.getPrototypeOf(c)) === Iterator.prototype);
"#;
    let expected = r#"map 10,21,32,done made next0 | next1 | next2 | next3 |
filter 1,3,done,done made next0 | next1 next2 | next3 | |
take 1,2,done,done made next0 | next1 | return | |
drop 2,3,done,done made next0 next1 | next2 | next3 | |
flatMap 1,-1,2,-2 made next0 | | next1 | |
{"value":3,"done":false} {"done":true} next0 next1 return
[object Iterator Helper] function true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn iterator_from_wraps_an_object_with_next_and_returns_a_true_iterator_unchanged() {
    let source = r#"
var plain = { i: 0, next: function () { return { value: this.i++, done: this.i > 2 }; } };
var wrapped = Iterator.from(plain);
print(wrapped === plain, wrapped instanceof Iterator, JSON.stringify(wrapped.next()), JSON.stringify(wrapped.next()), JSON.stringify(wrapped.next()));
print(JSON.stringify(wrapped.return()), Object.getPrototypeOf(wrapped) !== Iterator.prototype, Object.getOwnPropertyNames(Object.getPrototypeOf(wrapped)).join());
var gen = (function* () { yield 1; })(); print(Iterator.from(gen) === gen);
var arrayIt = [1, 2][Symbol.iterator](); print(Iterator.from(arrayIt) === arrayIt);
print([...Iterator.from('a😀')].length, Iterator.from([5, 6]).toArray().join());
var closing = { next: function () { return { done: true }; }, return: function () { return { closed: 1 }; } };
print(Iterator.from(closing).return().closed);
var iterableOnly = { [Symbol.iterator]: function () { return plain; } }; print(Iterator.from(iterableOnly) !== plain);
try { Iterator.from(5); } catch (e) { print(e.constructor.name); }
try { Iterator.from({ [Symbol.iterator]: function () { return 1; } }); } catch (e) { print(e.constructor.name); }
try { Object.getPrototypeOf(Iterator.from(plain)).next.call({}); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"false true {"value":0,"done":false} {"value":1,"done":false} {"value":2,"done":true}
{"done":true} true next,return
true
true
2 5,6
1
true
TypeError
TypeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn reduce_some_every_find_and_to_array_consume_and_close_as_ecma_262_says() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var cases = [
    ['reduce', function (it) { return it.reduce(function (a, b) { return a + b; }); }],
    ['reduce0', function (it) { return it.reduce(function (a, b) { return a + b; }, 100); }],
    ['toArray', function (it) { return it.toArray().join('/'); }],
    ['some', function (it) { return it.some(function (x) { return x === 2; }); }],
    ['someNo', function (it) { return it.some(function (x) { return x > 5; }); }],
    ['every', function (it) { return it.every(function (x) { return x < 2; }); }],
    ['everyYes', function (it) { return it.every(function (x) { return x < 5; }); }],
    ['find', function (it) { return it.find(function (x) { return x > 1; }); }],
    ['findNo', function (it) { return it.find(function (x) { return x > 5; }); }],
    ['forEach', function (it) { var s = []; it.forEach(function (x, i) { s.push(x + '@' + i); }); return s.join('/'); }],
];
for (var c = 0; c < cases.length; c++) { var log = []; var r = cases[c][1](logging([1, 2, 3], log)); print(cases[c][0], r, log.join(' ')); }
var elog = []; try { logging([], elog).reduce(function () {}); } catch (e) { print(e.constructor.name, elog.join(' ')); }
var vlog = []; try { logging([1], vlog).reduce(1); } catch (e) { print(e.constructor.name, vlog.join(' ')); }
try { Iterator.prototype.toArray.call(1); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"reduce 6 next0 next1 next2 next3
reduce0 106 next0 next1 next2 next3
toArray 1/2/3 next0 next1 next2 next3
some true next0 next1 return
someNo false next0 next1 next2 next3
every false next0 next1 return
everyYes true next0 next1 next2 next3
find 2 next0 next1 return
findNo undefined next0 next1 next2 next3
forEach 1@0/2@1/3@2 next0 next1 next2 next3
TypeError next0
TypeError return
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn return_on_a_helper_closes_the_underlying_iterator_once() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var kinds = ['map', 'filter', 'take', 'drop', 'flatMap'];
var fns = { map: function (x) { return x; }, filter: function () { return true; }, take: 5, drop: 0, flatMap: function (x) { return [x]; } };
for (var k = 0; k < kinds.length; k++) {
    var log = [];
    var h = logging([1, 2, 3], log)[kinds[k]](fns[kinds[k]]);
    var a = JSON.stringify(h.return());
    var b = JSON.stringify(h.return());
    var c = JSON.stringify(h.next());
    var log2 = [];
    var h2 = logging([1, 2, 3], log2)[kinds[k]](fns[kinds[k]]);
    h2.next();
    var d = JSON.stringify(h2.return()), e = JSON.stringify(h2.return());
    print(kinds[k], a, b, c, log.join(' '), '/', d, e, log2.join(' '));
}
var inner = []; var outer = [];
var fm = logging([1], outer).flatMap(function () { return logging([7, 8], inner); });
fm.next(); fm.return(); print(inner.join(' '), outer.join(' '));
"#;
    let expected = r#"map {"done":true} {"done":true} {"done":true} return / {"done":true} {"done":true} next0 return
filter {"done":true} {"done":true} {"done":true} return / {"done":true} {"done":true} next0 return
take {"done":true} {"done":true} {"done":true} return / {"done":true} {"done":true} next0 return
drop {"done":true} {"done":true} {"done":true} return / {"done":true} {"done":true} next0 return
flatMap {"done":true} {"done":true} {"done":true} return / {"done":true} {"done":true} next0 return
next0 return next0 return
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn take_and_drop_reject_negative_and_nan_limits_with_range_error() {
    let source = r#"
function logging(values, log) {
    var i = 0;
    var it = {
        next: function () { log.push("next" + i); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; },
        return: function () { log.push("return"); return {}; },
    };
    Object.setPrototypeOf(it, Iterator.prototype);
    return it;
}
var limits = [-1, NaN, 'x', -Infinity, undefined, 0, 1.9, Infinity, '2'];
for (var m = 0; m < 2; m++) {
    var name = m ? 'drop' : 'take';
    var line = [name];
    for (var l = 0; l < limits.length; l++) {
        var log = [];
        try { var r = logging([1, 2, 3], log)[name](limits[l]); line.push(String(limits[l]) + '=' + [...r].join('/') + '(' + log.join(' ') + ')'); }
        catch (e) { line.push(String(limits[l]) + '!' + e.constructor.name + '(' + log.join(' ') + ')'); }
    }
    print(line.join(' '));
}
var order = []; try { logging([], order).take({ valueOf: function () { order.push('valueOf'); return NaN; } }); } catch (e) { print(e.constructor.name, order.join(' ')); }
"#;
    let expected = r#"take -1!RangeError(return) NaN!RangeError(return) x!RangeError(return) -Infinity!RangeError(return) undefined!RangeError(return) 0=(return) 1.9=1(next0 return) Infinity=1/2/3(next0 next1 next2 next3) 2=1/2(next0 next1 return)
drop -1!RangeError(return) NaN!RangeError(return) x!RangeError(return) -Infinity!RangeError(return) undefined!RangeError(return) 0=1/2/3(next0 next1 next2 next3) 1.9=2/3(next0 next1 next2 next3) Infinity=(next0 next1 next2 next3) 2=3(next0 next1 next2 next3)
RangeError valueOf return
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn the_iterator_constructor_is_abstract_and_its_to_string_tag_and_constructor_are_accessors() {
    let source = r#"
try { new Iterator(); } catch (e) { print(e.constructor.name); }
try { Iterator(); } catch (e) { print(e.constructor.name); }
class Mine extends Iterator {}
var m = new Mine(); print(m instanceof Iterator, Object.getPrototypeOf(Mine.prototype) === Iterator.prototype);
var tag = Object.getOwnPropertyDescriptor(Iterator.prototype, Symbol.toStringTag);
var ctor = Object.getOwnPropertyDescriptor(Iterator.prototype, 'constructor');
print(typeof tag.get, typeof tag.set, tag.enumerable, tag.configurable, typeof ctor.get, typeof ctor.set, ctor.configurable);
print(Iterator.prototype[Symbol.toStringTag], Iterator.prototype.constructor === Iterator, String(Iterator.prototype));
var o = Object.create(Iterator.prototype); o[Symbol.toStringTag] = 'Mine'; o.constructor = 7;
print(Object.getOwnPropertyDescriptor(o, Symbol.toStringTag).value, o.constructor, Iterator.prototype[Symbol.toStringTag]);
try { Iterator.prototype[Symbol.toStringTag] = 'x'; } catch (e) { print(e.constructor.name); }
try { tag.set.call(1, 'x'); } catch (e) { print(e.constructor.name); }
print(Iterator.length, Iterator.name, Iterator.from.length, Iterator.prototype.map.length, Iterator.prototype.reduce.length, Iterator.prototype.toArray.length);
"#;
    let expected = r#"TypeError
TypeError
true true
function function false true function function true
Iterator true [object Iterator]
Mine 7 Iterator
TypeError
TypeError
0 Iterator 1 1 1 0
"#;
    assert_eq!(printed(source), expected);
}
