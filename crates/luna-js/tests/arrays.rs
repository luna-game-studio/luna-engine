//! Arrays keep dense elements out of their shape, and their `length` follows their indices.

use std::time::{Duration, Instant};

use luna_js::Runtime;
use luna_js::atom::{Atom, Name};
use luna_js::heap::Value;
use luna_js::object::{Descriptor, Flags, Object};
use luna_js::testing::oracle::{difference, program, run};

mod quickjs;

fn runtime() -> Runtime {
    let mut rt = Runtime::new();
    rt.new_realm();
    rt
}

fn ints(rt: &mut Runtime, values: &[i32]) -> Object {
    let elements = values.iter().map(|value| Value::int32(*value)).collect();
    rt.new_array(elements)
}

fn is_fast(rt: &Runtime, array: &Object) -> bool {
    rt.heap.get(array).fast_elements().is_some()
}

fn index(rt: &mut Runtime, index: f64) -> Name {
    rt.name(&format!("{index}"))
}

fn get(rt: &mut Runtime, array: &Object, at: f64) -> Option<i32> {
    let key = index(rt, at);
    let receiver = Value::from(array.clone());
    rt.get(array, key.atom(), &receiver).unwrap().as_int32()
}

fn set(rt: &mut Runtime, array: &Object, at: f64, value: i32) -> bool {
    let key = index(rt, at);
    let receiver = Value::from(array.clone());
    rt.set(array, &key, Value::int32(value), &receiver).unwrap()
}

fn set_length(rt: &mut Runtime, array: &Object, length: f64) -> bool {
    let receiver = Value::from(array.clone());
    let length = Value::number(length);
    rt.set(array, &Name::fixed(Atom::LENGTH), length, &receiver)
        .unwrap()
}

fn keys(rt: &mut Runtime, array: &Object) -> Vec<String> {
    let names = rt.own_property_keys(array).unwrap();
    names.iter().map(|name| rt.describe(name.atom())).collect()
}

#[test]
fn a_dense_array_stays_fast_and_a_hole_converts_it_to_ordinary_properties() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[10, 11, 12]);
    let shape = rt.shape(&array);
    assert!(is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "2", "length"]);

    // Writing an element, appending one and shortening the array keep it dense.
    assert!(set(&mut rt, &array, 1.0, 21));
    assert!(set(&mut rt, &array, 3.0, 13));
    assert_eq!(rt.array_length(&array), 4);
    assert!(set_length(&mut rt, &array, 2.0));
    assert_eq!(
        (get(&mut rt, &array, 1.0), get(&mut rt, &array, 2.0)),
        (Some(21), None)
    );
    assert!(is_fast(&rt, &array));
    assert!(
        luna_js::heap::Ref::ptr_eq(&rt.shape(&array), &shape),
        "the elements are not in the shape"
    );
    let zero = index(&mut rt, 0.0);
    let own = rt.get_own_property(&array, zero.atom()).unwrap().unwrap();
    assert_eq!(
        (
            own.value.unwrap().as_int32(),
            own.writable,
            own.enumerable,
            own.configurable
        ),
        (Some(10), Some(true), Some(true), Some(true))
    );

    // An element past the end leaves a hole: the elements become ordinary properties.
    assert!(set(&mut rt, &array, 5.0, 15));
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 6);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "5", "length"]);
    assert_eq!(
        (get(&mut rt, &array, 1.0), get(&mut rt, &array, 3.0)),
        (Some(21), None)
    );
    assert_eq!(get(&mut rt, &array, 5.0), Some(15));

    // So does a deleted element before the last, which leaves the length as it was.
    let array = ints(&mut rt, &[1, 2, 3]);
    let one = index(&mut rt, 1.0);
    assert!(rt.delete(&array, one.atom()).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "2", "length"]);

    // A deleted last element and a longer length leave holes past the elements, which
    // the array keeps fast; an element written at the first of them fills it.
    let array = ints(&mut rt, &[1, 2, 3]);
    let two = index(&mut rt, 2.0);
    assert!(rt.delete(&array, two.atom()).unwrap());
    assert!(is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "length"]);
    assert_eq!(get(&mut rt, &array, 2.0), None);
    let array = ints(&mut rt, &[1]);
    assert!(set_length(&mut rt, &array, 4.0));
    assert!(is_fast(&rt, &array));
    assert_eq!(keys(&mut rt, &array), ["0", "length"]);
    assert!(set(&mut rt, &array, 1.0, 7));
    assert!(is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 4);
    assert!(set(&mut rt, &array, 3.0, 9));
    assert!(!is_fast(&rt, &array));
    assert_eq!(keys(&mut rt, &array), ["0", "1", "3", "length"]);

    // An array that is no longer extensible is ordinary too, and takes no new element.
    let array = ints(&mut rt, &[1]);
    assert!(rt.prevent_extensions(&array).unwrap());
    assert!(!is_fast(&rt, &array));
    assert!(!set(&mut rt, &array, 1.0, 2));
    assert_eq!(rt.array_length(&array), 1);
}

#[test]
fn setting_length_shorter_deletes_elements_and_stops_at_a_non_configurable_one() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[0, 1, 2, 3, 4, 5]);
    let fixed = Descriptor {
        configurable: Some(false),
        ..Descriptor::default()
    };
    let two = index(&mut rt, 2.0);
    assert!(rt.define_own_property(&array, &two, &fixed).unwrap());

    assert!(!set_length(&mut rt, &array, 1.0), "element 2 cannot go");
    assert_eq!(rt.array_length(&array), 3);
    assert_eq!(keys(&mut rt, &array), ["0", "1", "2", "length"]);
    assert_eq!(get(&mut rt, &array, 2.0), Some(2));

    // A length that is not an integer below 2^32 is refused with a RangeError.
    for length in [-1.0, 1.5, 4_294_967_296.0, f64::NAN] {
        let descriptor = Descriptor {
            value: Some(Value::number(length)),
            ..Descriptor::default()
        };
        let thrown = rt.define_own_property(&array, &Name::fixed(Atom::LENGTH), &descriptor);
        let thrown = thrown.unwrap_err().value.to_ref().unwrap();
        let proto = rt.get_prototype_of(&thrown).unwrap().to_ref().unwrap();
        let name = rt.get(&proto, Atom::NAME, &thrown.clone().into()).unwrap();
        assert_eq!(
            format!(
                "{:?}",
                luna_js::string::JsString::from_value(&name).unwrap()
            ),
            "\"RangeError\""
        );
    }
    assert_eq!(rt.array_length(&array), 3);

    // A sparse array deletes what it has above the new length, however long it was.
    let sparse = ints(&mut rt, &[7]);
    assert!(set(&mut rt, &sparse, 4_000_000_000.0, 8));
    assert_eq!(rt.array_length(&sparse), 4_000_000_001);
    assert!(set_length(&mut rt, &sparse, 1.0));
    assert_eq!(keys(&mut rt, &sparse), ["0", "length"]);

    // A length made read-only while it is set shorter is both.
    let array = ints(&mut rt, &[0, 1, 2]);
    let short_and_fixed = Descriptor {
        value: Some(Value::int32(1)),
        writable: Some(false),
        ..Descriptor::default()
    };
    let length = Name::fixed(Atom::LENGTH);
    assert!(
        rt.define_own_property(&array, &length, &short_and_fixed)
            .unwrap()
    );
    assert_eq!(keys(&mut rt, &array), ["0", "length"]);
    assert!(!set_length(&mut rt, &array, 0.0));
    assert!(
        !set(&mut rt, &array, 1.0, 1),
        "no element past a read-only length"
    );
    assert!(
        set(&mut rt, &array, 0.0, 9),
        "but the ones below it are written"
    );
    assert_eq!(rt.array_length(&array), 1);
}

#[test]
fn an_accessor_or_a_non_writable_element_converts_a_fast_array() {
    let mut rt = runtime();
    let zero = index(&mut rt, 0.0);

    let array = ints(&mut rt, &[1, 2]);
    let accessor = Descriptor {
        get: Some(Value::UNDEFINED),
        ..Descriptor::default()
    };
    assert!(rt.define_own_property(&array, &zero, &accessor).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(
        (get(&mut rt, &array, 0.0), get(&mut rt, &array, 1.0)),
        (None, Some(2))
    );
    assert_eq!(rt.array_length(&array), 2);

    let array = ints(&mut rt, &[1, 2]);
    let read_only = Descriptor {
        writable: Some(false),
        ..Descriptor::default()
    };
    assert!(rt.define_own_property(&array, &zero, &read_only).unwrap());
    assert!(!is_fast(&rt, &array));
    assert!(!set(&mut rt, &array, 0.0, 5));
    assert_eq!(get(&mut rt, &array, 0.0), Some(1));

    // An element appended with other attributes than an assignment gives converts it too.
    let array = ints(&mut rt, &[1]);
    let hidden = Descriptor::data(Value::int32(2), Flags::WRITABLE.with(Flags::CONFIGURABLE));
    let one = index(&mut rt, 1.0);
    assert!(rt.define_own_property(&array, &one, &hidden).unwrap());
    assert!(!is_fast(&rt, &array));
    assert_eq!(rt.array_length(&array), 2);

    // Redefining an element as it is leaves the array fast.
    let array = ints(&mut rt, &[1]);
    let same = Descriptor::data(Value::int32(3), Flags::ALL);
    assert!(rt.define_own_property(&array, &zero, &same).unwrap());
    assert!(is_fast(&rt, &array));
    assert_eq!(get(&mut rt, &array, 0.0), Some(3));
}

#[test]
fn array_indices_are_integer_atoms_below_2_32_minus_1() {
    let mut rt = runtime();
    let array = ints(&mut rt, &[]);

    // Below 2^31 an index is its own atom; up to 2^32 - 2 it is still an index.
    assert_eq!(
        index(&mut rt, 2_147_483_647.0).atom().index(),
        Some(2_147_483_647)
    );
    assert_eq!(index(&mut rt, 2_147_483_648.0).atom().index(), None);
    assert!(set(&mut rt, &array, 2_147_483_647.0, 1));
    assert_eq!(rt.array_length(&array), 2_147_483_648);
    assert!(set(&mut rt, &array, 2_147_483_648.0, 2));
    assert_eq!(rt.array_length(&array), 2_147_483_649);
    assert!(set(&mut rt, &array, 4_294_967_294.0, 3));
    assert_eq!(rt.array_length(&array), 4_294_967_295);

    // 2^32 - 1 and what is not an integer's text are plain keys: the length stays.
    assert!(set(&mut rt, &array, 4_294_967_295.0, 4));
    let plain = [rt.name("01"), rt.name("-0"), rt.name("1.5")];
    for key in &plain {
        let receiver = Value::from(array.clone());
        assert!(rt.set(&array, key, Value::int32(5), &receiver).unwrap());
    }
    assert_eq!(rt.array_length(&array), 4_294_967_295);
    assert_eq!(
        keys(&mut rt, &array),
        [
            "2147483647",
            "2147483648",
            "4294967294",
            "length",
            "4294967295",
            "01",
            "-0",
            "1.5"
        ]
    );
    assert_eq!(get(&mut rt, &array, 4_294_967_294.0), Some(3));

    // Shortening the array takes the indices and leaves the plain keys.
    assert!(set_length(&mut rt, &array, 0.0));
    assert_eq!(
        keys(&mut rt, &array),
        ["length", "4294967295", "01", "-0", "1.5"]
    );
}

#[test]
fn setting_length_shorter_takes_time_in_proportion_to_the_elements_that_go() {
    // How long an array of `count` elements kept as ordinary properties takes to empty.
    let empty = |count: i32| {
        let mut rt = runtime();
        let array = ints(&mut rt, &(0..count).collect::<Vec<_>>());
        let hidden = Descriptor {
            enumerable: Some(false),
            ..Descriptor::default()
        };
        let first = index(&mut rt, 0.0);
        assert!(rt.define_own_property(&array, &first, &hidden).unwrap());
        assert!(!is_fast(&rt, &array));
        let started = Instant::now();
        assert!(set_length(&mut rt, &array, 0.0));
        let taken = started.elapsed();
        assert_eq!(keys(&mut rt, &array), ["length"]);
        taken
    };
    // Four times the elements take about four times as long when they go in one pass, and
    // sixteen times when each one moves all that are left.
    let elements = if cfg!(miri) { 250 } else { 12_500 };
    let (few, many) = (empty(elements), empty(4 * elements));
    let bound = 10 * few.max(Duration::from_millis(5));
    assert!(
        many < bound,
        "{elements} in {few:?}, four times as many in {many:?}"
    );

    // Above an element that cannot be deleted, the others still go, in one pass or not.
    let mut rt = runtime();
    let array = ints(&mut rt, &(0..1000).collect::<Vec<_>>());
    let fixed = Descriptor {
        configurable: Some(false),
        ..Descriptor::default()
    };
    let (kept, lower) = (index(&mut rt, 500.0), index(&mut rt, 20.0));
    assert!(rt.define_own_property(&array, &kept, &fixed).unwrap());
    assert!(rt.define_own_property(&array, &lower, &fixed).unwrap());
    assert!(!set_length(&mut rt, &array, 10.0));
    assert_eq!(rt.array_length(&array), 501);
    assert_eq!(keys(&mut rt, &array).len(), 502);
    assert_eq!(
        (get(&mut rt, &array, 500.0), get(&mut rt, &array, 499.0)),
        (Some(500), Some(499))
    );
    assert_eq!(get(&mut rt, &array, 501.0), None);
}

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
fn a_fast_array_with_a_hole_an_accessor_or_a_non_default_attribute_becomes_ordinary() {
    let source = r#"
var a = [1, 2, 3]; delete a[1];
print(1 in a, a.length, a.indexOf(undefined), a.includes(undefined), Object.keys(a).join(), a.map(function (x) { return x * 2; }).join());
var b = [1, 2, 3]; Object.defineProperty(b, 0, { writable: false }); b[0] = 9;
print(b[0], b.length, JSON.stringify(Object.getOwnPropertyDescriptor(b, 0)), b.push(4), b.join());
try { 'use strict'; (function () { 'use strict'; b[0] = 7; })(); } catch (e) { print(e.constructor.name); }
var c = [1, 2, 3]; var got = 0; Object.defineProperty(c, 2, { get: function () { got++; return 30; }, configurable: true });
print(c.slice().join(), c.indexOf(30), got, c.slice().reverse().join(), Object.getOwnPropertyDescriptor(c, 0).value);
var d = [1, 2]; d[5] = 6; print(d.length, Object.keys(d).join(), d.concat([7]).length, 3 in d.concat([]));
var e = [1, 2, 3]; Object.preventExtensions(e); try { e.push(4); } catch (x) { print(x.constructor.name, e.length); }
var f = [1, 2, 3]; Object.freeze(f); try { f.pop(); } catch (x) { print(x.constructor.name, f.length, f.join()); }
"#;
    let expected = r#"false 3 -1 true 0,2 2,,6
1 3 {"value":1,"writable":false,"enumerable":true,"configurable":true} 4 1,2,3,4
TypeError
1,2,30 2 2 30,2,1 1
6 0,1,5 7 false
TypeError 3
TypeError 3 1,2,3
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn copies_leave_the_original_unchanged() {
    let source = r#"
var o = [3, 1, , 2];
var s1 = o.toSorted(), s2 = o.toSpliced(1, 1, 'x', 'y'), s3 = o.toReversed(), s4 = o.with(-1, 9);
print(String(o), 2 in o, String(s1), String(s2), String(s3), String(s4), 3 in s1, 2 in s3, 2 in s4);
print(s1 !== o, Array.isArray(s2), Object.getPrototypeOf(s3) === Array.prototype);
try { o.with(4, 1); } catch (e) { print(e.constructor.name); }
try { o.with(-5, 1); } catch (e) { print(e.constructor.name); }
var sp = [1, 2]; sp.constructor = { [Symbol.species]: function () { throw new Error('species'); } };
print(sp.toSorted().join(), sp.toReversed().join(), sp.toSpliced(0, 1).join(), sp.with(0, 5).join());
print(o.toSpliced().join(), o.toSpliced(2).join(), o.toSpliced(-1, 0, 'z').join());
try { o.toSorted('no'); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"3,1,,2 false 1,2,3, 3,x,y,,2 2,,1,3 3,1,,9 true true true
true true true
RangeError
RangeError
1,2 2,1 2 5,2
3,1,,2 3,1 3,1,,z,2
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn flat_with_depth_infinity_flattens_nested_arrays() {
    let source = r#"
print(JSON.stringify([1, [2, [3, [4, [5, [6]]]]], [[[[[[7]]]]]]].flat(Infinity)), JSON.stringify([1, [2, [3]]].flat()), JSON.stringify([[1], [[2]]].flat(0)), JSON.stringify([[1], [[2]]].flat(-1)));
var deep = [0]; for (var i = 1; i < 300; i++) deep = [deep, i];
print(deep.flat(Infinity).length, deep.flat(Infinity)[299], JSON.stringify([1, , [2, , 3]].flat()));
print(JSON.stringify([[1, 2], 3].flat('1')), JSON.stringify([{ length: 1, 0: 'x' }].flat()), JSON.stringify([[], [[]]].flat(Infinity)));
"#;
    let expected = r#"[1,2,3,4,5,6,7] [1,2,[3]] [[1],[[2]]] [[1],[[2]]]
300 299 [1,2,3]
[1,2,3] [{"0":"x","length":1}] []
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn length_edges_at_2_pow_32_minus_1_throw_range_error_or_type_error_as_ecma_262_says() {
    let source = r#"
var r = [];
function t(f) { try { f(); r.push('ok'); } catch (e) { r.push(e.constructor.name); } }
t(function () { new Array(2 ** 32); });
t(function () { new Array(-1); });
t(function () { new Array(1.5); });
t(function () { [].length = 2 ** 32; });
t(function () { Array.prototype.push.call({ length: 2 ** 53 - 1 }, 1); });
t(function () { Array.prototype.unshift.call({ length: 2 ** 53 - 1 }, 1); });
t(function () { Array.prototype.splice.call({ length: 2 ** 53 - 1 }, 0, 0, 1); });
t(function () { [1].concat({ length: 2 ** 53 - 1, [Symbol.isConcatSpreadable]: true }); });
t(function () { Array.prototype.toSpliced.call({ length: 2 ** 53 - 1 }, 0, 0, 1); });
t(function () { Array.prototype.toReversed.call({ length: 2 ** 32 }); });
t(function () { Array.prototype.with.call({ length: 2 ** 32 }, 0, 1); });
print(r.join(' '));
var big = []; big[2 ** 32 - 2] = 1;
try { big.push(1, 2); } catch (e) { print(e.constructor.name, big.length, big[2 ** 32 - 1], big[2 ** 32]); }
print(Array.prototype.push.call({ length: 2 ** 53 - 2 }, 'x'), Array.prototype.pop.call({ length: 2 ** 53 + 5 }), Array.prototype.push.call({ length: -4 }));
print(new Array(3).length, Array(2 ** 32 - 1).length, Array.of(7).length, Array.of(1, 2).join(), new Array('3').length);
"#;
    let expected = r#"RangeError RangeError RangeError RangeError TypeError TypeError TypeError TypeError TypeError RangeError RangeError
RangeError 4294967295 1 2
9007199254740991 undefined 0
3 4294967295 1 1,2 1
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn methods_on_fast_arrays_and_array_likes_give_the_same_results() {
    let source = r#"
function show(v) {
    if (v === null || typeof v !== 'object') return typeof v === 'string' ? '"' + v + '"' : String(v);
    var len = v.length, out = [];
    if (typeof len !== 'number') return '{' + Object.keys(v).map(function (k) { return k + ':' + show(v[k]); }).join(',') + '}';
    for (var i = 0; i < len; i++) out.push(i in v ? show(v[i]) : '_');
    return (Array.isArray(v) ? '[' : 'L[') + out.join(',') + ']';
}
function receivers() {
    var dense = [3, 1, 2, 1];
    var holey = [3, , 2, 1];
    var accessor = [3, 1, 2, 1];
    Object.defineProperty(accessor, 1, { get: function () { return 1; }, set: function (v) {}, enumerable: true, configurable: true });
    var like = { length: 4, 0: 3, 1: 1, 2: 2, 3: 1 };
    return [['dense', dense], ['holey', holey], ['accessor', accessor], ['like', like]];
}
var calls = [
    ['at', function (a) { return [A.at.call(a, -1), A.at.call(a, 1), A.at.call(a, 9)]; }],
    ['concat', function (a) { return A.concat.call(a, [7], 8); }],
    ['copyWithin', function (a) { return A.copyWithin.call(a, 0, 2); }],
    ['entries', function (a) { var r = []; for (var e of A.entries.call(a)) r.push(e[0] + '=' + e[1]); return r; }],
    ['every', function (a) { return A.every.call(a, function (x) { return x > 0; }); }],
    ['fill', function (a) { return A.fill.call(a, 9, 1, 3); }],
    ['filter', function (a) { return A.filter.call(a, function (x, i) { return x !== 2; }); }],
    ['find', function (a) { return [A.find.call(a, function (x) { return x < 3; }), A.findIndex.call(a, function (x) { return x === undefined; })]; }],
    ['findLast', function (a) { return [A.findLast.call(a, function (x) { return x === 1; }), A.findLastIndex.call(a, function (x) { return x === 3; })]; }],
    ['flat', function (a) { return A.flat.call(a); }],
    ['flatMap', function (a) { return A.flatMap.call(a, function (x) { return [x, x]; }); }],
    ['forEach', function (a) { var r = []; A.forEach.call(a, function (x, i) { r.push(i + ':' + x); }); return r; }],
    ['includes', function (a) { return [A.includes.call(a, 1), A.includes.call(a, undefined), A.includes.call(a, 1, 2)]; }],
    ['indexOf', function (a) { return [A.indexOf.call(a, 1), A.indexOf.call(a, undefined), A.lastIndexOf.call(a, 1), A.lastIndexOf.call(a, 1, -2)]; }],
    ['join', function (a) { return A.join.call(a, '-'); }],
    ['keys', function (a) { return Array.from(A.keys.call(a)); }],
    ['map', function (a) { return A.map.call(a, function (x) { return x * 2; }); }],
    ['pop', function (a) { var r = A.pop.call(a); return [r, a]; }],
    ['push', function (a) { var r = A.push.call(a, 5, 6); return [r, a]; }],
    ['reduce', function (a) { return [A.reduce.call(a, function (s, x) { return s + '' + x; }), A.reduceRight.call(a, function (s, x) { return s + '' + x; }, '>')]; }],
    ['reverse', function (a) { return A.reverse.call(a); }],
    ['shift', function (a) { var r = A.shift.call(a); return [r, a]; }],
    ['slice', function (a) { return [A.slice.call(a, 1), A.slice.call(a, -3, -1)]; }],
    ['some', function (a) { return A.some.call(a, function (x) { return x === undefined; }); }],
    ['sort', function (a) { return A.sort.call(a); }],
    ['splice', function (a) { var r = A.splice.call(a, 1, 2, 'x', 'y', 'z'); return [r, a]; }],
    ['toLocaleString', function (a) { return A.toLocaleString.call(a); }],
    ['toReversed', function (a) { return A.toReversed.call(a); }],
    ['toSorted', function (a) { return A.toSorted.call(a, function (x, y) { return y - x; }); }],
    ['toSpliced', function (a) { return A.toSpliced.call(a, 0, 1, 'q'); }],
    ['toString', function (a) { return A.toString.call(a); }],
    ['unshift', function (a) { var r = A.unshift.call(a, 0); return [r, a]; }],
    ['values', function (a) { return Array.from(A.values.call(a)); }],
    ['with', function (a) { return A.with.call(a, 1, 'w'); }],
];
var A = Array.prototype;
for (var c = 0; c < calls.length; c++) {
    var line = [calls[c][0]];
    var rs = receivers();
    for (var r = 0; r < rs.length; r++) {
        try { line.push(rs[r][0] + '=' + show(calls[c][1](rs[r][1]))); }
        catch (e) { line.push(rs[r][0] + '!' + e.constructor.name); }
    }
    print(line.join(' '));
}
"#;
    let expected = r#"at dense=[1,1,undefined] holey=[1,undefined,undefined] accessor=[1,1,undefined] like=[1,1,undefined]
concat dense=[3,1,2,1,7,8] holey=[3,_,2,1,7,8] accessor=[3,1,2,1,7,8] like=[L[3,1,2,1],7,8]
copyWithin dense=[2,1,2,1] holey=[2,1,2,1] accessor=[2,1,2,1] like=L[2,1,2,1]
entries dense=["0=3","1=1","2=2","3=1"] holey=["0=3","1=undefined","2=2","3=1"] accessor=["0=3","1=1","2=2","3=1"] like=["0=3","1=1","2=2","3=1"]
every dense=true holey=true accessor=true like=true
fill dense=[3,9,9,1] holey=[3,9,9,1] accessor=[3,1,9,1] like=L[3,9,9,1]
filter dense=[3,1,1] holey=[3,1] accessor=[3,1,1] like=[3,1,1]
find dense=[1,-1] holey=[2,1] accessor=[1,-1] like=[1,-1]
findLast dense=[1,0] holey=[1,0] accessor=[1,0] like=[1,0]
flat dense=[3,1,2,1] holey=[3,2,1] accessor=[3,1,2,1] like=[3,1,2,1]
flatMap dense=[3,3,1,1,2,2,1,1] holey=[3,3,2,2,1,1] accessor=[3,3,1,1,2,2,1,1] like=[3,3,1,1,2,2,1,1]
forEach dense=["0:3","1:1","2:2","3:1"] holey=["0:3","2:2","3:1"] accessor=["0:3","1:1","2:2","3:1"] like=["0:3","1:1","2:2","3:1"]
includes dense=[true,false,true] holey=[true,true,true] accessor=[true,false,true] like=[true,false,true]
indexOf dense=[1,-1,3,1] holey=[3,-1,3,-1] accessor=[1,-1,3,1] like=[1,-1,3,1]
join dense="3-1-2-1" holey="3--2-1" accessor="3-1-2-1" like="3-1-2-1"
keys dense=[0,1,2,3] holey=[0,1,2,3] accessor=[0,1,2,3] like=[0,1,2,3]
map dense=[6,2,4,2] holey=[6,_,4,2] accessor=[6,2,4,2] like=[6,2,4,2]
pop dense=[1,[3,1,2]] holey=[1,[3,_,2]] accessor=[1,[3,1,2]] like=[1,L[3,1,2]]
push dense=[6,[3,1,2,1,5,6]] holey=[6,[3,_,2,1,5,6]] accessor=[6,[3,1,2,1,5,6]] like=[6,L[3,1,2,1,5,6]]
reduce dense=["3121",">1213"] holey=["321",">123"] accessor=["3121",">1213"] like=["3121",">1213"]
reverse dense=[1,2,1,3] holey=[1,2,_,3] accessor=[1,1,1,3] like=L[1,2,1,3]
shift dense=[3,[1,2,1]] holey=[3,[_,2,1]] accessor=[3,[1,1,1]] like=[3,L[1,2,1]]
slice dense=[[1,2,1],[1,2]] holey=[[_,2,1],[_,2]] accessor=[[1,2,1],[1,2]] like=[[1,2,1],[1,2]]
some dense=false holey=false accessor=false like=false
sort dense=[1,1,2,3] holey=[1,2,3,_] accessor=[1,1,2,3] like=L[1,1,2,3]
splice dense=[[1,2],[3,"x","y","z",1]] holey=[[_,2],[3,"x","y","z",1]] accessor=[[1,2],[3,1,"y","z",1]] like=[[1,2],L[3,"x","y","z",1]]
toLocaleString dense="3,1,2,1" holey="3,,2,1" accessor="3,1,2,1" like="3,1,2,1"
toReversed dense=[1,2,1,3] holey=[1,2,undefined,3] accessor=[1,2,1,3] like=[1,2,1,3]
toSorted dense=[3,2,1,1] holey=[3,2,1,undefined] accessor=[3,2,1,1] like=[3,2,1,1]
toSpliced dense=["q",1,2,1] holey=["q",undefined,2,1] accessor=["q",1,2,1] like=["q",1,2,1]
toString dense="3,1,2,1" holey="3,,2,1" accessor="3,1,2,1" like="[object Object]"
unshift dense=[5,[0,3,1,2,1]] holey=[5,[0,3,_,2,1]] accessor=[5,[0,1,1,2,1]] like=[5,L[0,3,1,2,1]]
values dense=[3,1,2,1] holey=[3,undefined,2,1] accessor=[3,1,2,1] like=[3,1,2,1]
with dense=[3,"w",2,1] holey=[3,"w",2,1] accessor=[3,"w",2,1] like=[3,"w",2,1]
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn sort_is_stable_and_puts_undefined_and_holes_last() {
    let source = r#"
var people = [];
for (var i = 0; i < 40; i++) people.push({ n: String.fromCharCode(65 + i), k: (i * 7) % 3 });
print(people.sort(function (x, y) { return x.k - y.k; }).map(function (p) { return p.n; }).join(''));
var h = [3, undefined, , 1, undefined, , 2]; var same = h.sort();
print(same === h, h.length, Object.keys(h).join(), String(h[3]), String(h[4]), 5 in h, 6 in h, h.slice(0, 3).join());
print([10, 9, 1, 100, 25].sort().join(), ['b', 'a', 'B', 'aa', 'é', 'é'].sort().join());
var log = []; [3, 1, 2].sort(function (a, b) { log.push(typeof a); return a - b; }); print(log.length > 0, log.indexOf('undefined'));
try { [1, 2].sort(1); } catch (e) { print(e.constructor.name); }
var like = { length: 4, 0: 'c', 2: 'a', 3: undefined }; Array.prototype.sort.call(like); print(like[0], like[1], like[2], 3 in like);
var thrown = 0; try { [3, 2, 1].sort(function () { thrown++; throw new Error('x'); }); } catch (e) { print(e.message, thrown); }
"#;
    let expected = r#"ADGJMPSVY\_behBEHKNQTWZ]`cfCFILORUX[^adg
true 7 0,1,2,3,4 undefined undefined false false 1,2,3
1,10,100,25,9 B,a,aa,b,é,é
true -1
TypeError
a c undefined false
x 1
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn species_constructors_are_used_by_map_filter_slice_splice_concat_and_flat_map() {
    let source = r#"
function Sp(n) { this.n = n; }
var sp = [1, 2, 3]; sp.constructor = {}; sp.constructor[Symbol.species] = function (n) { return new Sp(n); };
var outs = [sp.map(function (x) { return x; }), sp.filter(function () { return true; }), sp.slice(1), sp.splice(0, 1), sp.concat([4]), sp.flatMap(function (x) { return [x]; }), sp.flat()];
print(outs.map(function (x) { return (x instanceof Sp) + ':' + x.n + ':' + x[0]; }).join(' '));
var plain = [1]; plain.constructor = undefined; print(Array.isArray(plain.map(function (x) { return x; })));
var nul = [1]; nul.constructor = { [Symbol.species]: null }; print(Array.isArray(nul.map(function (x) { return x; })));
var bad = [1]; bad.constructor = { [Symbol.species]: 1 }; try { bad.map(function (x) { return x; }); } catch (e) { print(e.constructor.name); }
var prim = [1]; prim.constructor = 1; try { prim.slice(); } catch (e) { print(e.constructor.name); }
class MyArray extends Array {}
var m = MyArray.from([1, 2, 3]); print(m instanceof MyArray, m.map(function (x) { return x; }) instanceof MyArray, m.filter(Boolean) instanceof MyArray, m.length, MyArray.of(4, 5).length);
print(Array[Symbol.species] === Array, Object.getOwnPropertyDescriptor(Array, Symbol.species).get.name);
var nonArray = { length: 1, 0: 'a', constructor: { [Symbol.species]: function () { throw 1; } } };
print(Array.isArray(Array.prototype.map.call(nonArray, function (x) { return x; })));
"#;
    let expected = r#"true:3:1 true:0:1 true:2:2 true:1:1 true:0:2 true:0:2 true:0:2
true
true
TypeError
TypeError
true true true 3 2
true get [Symbol.species]
true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn symbol_unscopables_lists_the_es2025_names() {
    let source = r#"
var u = Array.prototype[Symbol.unscopables];
print(Object.getPrototypeOf(u), Object.keys(u).join());
var d = Object.getOwnPropertyDescriptor(Array.prototype, Symbol.unscopables); print(d.writable, d.enumerable, d.configurable);
var e = Object.getOwnPropertyDescriptor(u, 'flat'); print(e.value, e.writable, e.enumerable, e.configurable);
"#;
    let expected = r#"null at,copyWithin,entries,fill,find,findIndex,findLast,findLastIndex,flat,flatMap,includes,keys,toReversed,toSorted,toSpliced,values
false false true
true true true true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn sort_with_an_inconsistent_comparator_matches_official_quickjs() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/oracle/array_sort_inconsistent_comparator.js"
    );
    let program = program(&std::fs::read_to_string(file).unwrap());
    let (luna, oracle) = (run(&program).unwrap(), quickjs::quickjs(&program).unwrap());
    assert!(oracle.printed.lines().count() > 20, "{}", oracle.printed);
    assert_eq!(difference("sort", &luna, &oracle), None);
}
