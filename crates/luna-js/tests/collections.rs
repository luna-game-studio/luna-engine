//! `Map`, `Set`, `WeakMap`, `WeakSet` and `groupBy`: insertion order, iterators that see
//! deletions and additions, SameValueZero keys, the set methods' reads of the other set,
//! keys that can be held weakly, and what a weak collection frees with its keys.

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
fn an_entry_added_during_iteration_is_visited() {
    let source = r#"
var m = new Map([[1, 1]]); var seen = [];
for (var [k] of m) { seen.push(k); if (k < 5) m.set(k + 1, 0); }
print(seen.join());
"#;
    let expected = r#"1,2,3,4,5
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn clear_during_iteration_ends_it() {
    let source = r#"
var s = new Set([1, 2, 3]); var got = [];
for (var v of s) { got.push(v); if (v === 1) { s.clear(); s.add(7); } }
print(got.join(), s.size);
var m2 = new Map([[1, 1], [2, 2]]); var it = m2.entries(); it.next(); m2.clear(); print(it.next().done, m2.size);
m2.set(9, 9); print(it.next().done);
var s2 = new Set([1, 2, 3]); var keys = s2.keys(); s2.delete(1); s2.add(1); print([...keys].join());
"#;
    let expected = r#"1,7 1
true 0
true
2,3,1
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn group_by_keeps_first_seen_key_order() {
    let source = r#"
var a = {}, b = {};
var items = [{ k: b, v: 1 }, { k: a, v: 2 }, { k: b, v: 3 }, { k: a, v: 4 }];
var m = Map.groupBy(items, function (x) { return x.k; });
print(m.size, [...m.keys()][0] === b, m.get(b).map(function (x) { return x.v; }).join(), m.get(a).map(function (x) { return x.v; }).join());
var o = Object.groupBy([1, 2, 3, 4, 5, 6], function (x, i) { return x % 3 === 0 ? 'fizz' : i < 2 ? 'early' : 'late'; });
print(Object.getPrototypeOf(o), Object.keys(o).join(), o.early.join(), o.fizz.join(), o.late.join());
print(JSON.stringify(Object.groupBy('abca', function (c) { return c; })), Map.groupBy([-0, 0], function (x) { return x; }).size);
var calls = []; Object.groupBy([10, 20], function (v, i) { calls.push(v + '@' + i + ':' + arguments.length); return 'x'; }); print(calls.join());
try { Object.groupBy([1], 1); } catch (e) { print(e.constructor.name); }
try { Map.groupBy(null, function () {}); } catch (e) { print(e.constructor.name); }
print(Object.keys(Object.groupBy([1], function () { return { toString: function () { return 'k'; } }; })).join());
"#;
    let expected = r#"2 true 1,3 2,4
null early,fizz,late 1,2 3,6 4,5
{"a":["a","a"],"b":["b"],"c":["c"]} 1
10@0:2,20@1:2
TypeError
TypeError
k
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn keys_compare_by_same_value_zero() {
    let source = r#"
var m = new Map(); m.set(-0, 'z'); print(m.get(0), m.has(-0), Object.is([...m.keys()][0], 0));
m.set(NaN, 'n'); m.set(Number('x'), 'n2'); print(m.size, m.get(NaN));
m.set(0, 'p'); print(m.size, m.get(-0));
var s = new Set([0, -0, NaN, NaN, '0', 0n, 1, 1.0]); print(s.size, Object.is([...s][0], 0));
print(new Set([{}, {}]).size, new Map([['a', 1], ['a', 2]]).get('a'), new Set(['ab', 'a' + 'b']).size);
print(new Map([[1n, 'a'], [BigInt(1), 'b']]).size, new Set([2 ** 31, 2147483648]).size, new Set([1.5, 3 / 2]).size);
var sym = Symbol(); print(new Map([[sym, 1]]).get(sym), new Map([[Symbol(), 1]]).get(Symbol()));
"#;
    let expected = r#"z true true
2 n2
2 p
5 true
2 2 1
1 1 1
1 undefined
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn map_and_set_iterate_in_insertion_order_and_skip_entries_deleted_during_iteration() {
    let source = r#"
var m = new Map([['b', 1], ['a', 2], [3, 3], [null, 4]]);
m.set('b', 9); m.delete(3); m.set(3, 5);
var seen = [];
for (var [k, v] of m) { seen.push(String(k) + '=' + v); if (k === 'b') { m.delete('a'); m.delete(null); } }
print(seen.join(' '), m.size);
var s = new Set([5, 1, 4, 1, 2]);
var got = []; s.forEach(function (v, w, set) { got.push(v + '/' + w); if (v === 1) s.delete(4); }); print(got.join(' '), s.size);
var it = s.values(); print(it.next().value); s.delete(1); s.delete(2); print(JSON.stringify(it.next()), JSON.stringify(it.next()));
var big = new Map(); for (var i = 0; i < 100; i++) big.set(i, i);
var walk = big.keys(); walk.next(); for (var j = 0; j < 98; j++) big.delete(j); print(walk.next().value, walk.next().value, walk.next().done, big.size);
print([...new Map([[1, 'a'], [2, 'b']]).entries()].join(';'), [...new Set('hello')].join(''), Array.from(new Map([[1, 2]]).values()).join());
"#;
    let expected = r#"b=9 3=5 2
5/5 1/1 2/2 3
5
{"done":true} {"done":true}
98 99 true 2
1,a;2,b helo 2
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn set_methods_read_the_other_set_through_size_has_and_keys_in_ecma_262_s_order() {
    let source = r#"
function setLike(values, log) {
    return {
        get size() { log.push('size'); return values.length; },
        get has() { log.push('get has'); return function (v) { log.push('has(' + v + ')'); return values.indexOf(v) >= 0; }; },
        get keys() { log.push('get keys'); return function () { log.push('keys()'); var i = 0; return { next: function () { log.push('next'); return i < values.length ? { value: values[i++], done: false } : { value: undefined, done: true }; } }; }; },
    };
}
var methods = ['union', 'intersection', 'difference', 'symmetricDifference', 'isSubsetOf', 'isSupersetOf', 'isDisjointFrom'];
for (var i = 0; i < methods.length; i++) {
    for (var small = 0; small < 2; small++) {
        var log = [];
        var mine = new Set(small ? [1, 2] : [1, 2, 3, 4, 5]);
        var result = mine[methods[i]](setLike([2, 6, 1], log));
        print(methods[i], small ? 'small' : 'large', result instanceof Set ? [...result].join() : result, log.join(' '));
    }
}
var r = [];
try { new Set().union({ size: NaN, has: function () {}, keys: function () {} }); } catch (e) { r.push(e.constructor.name); }
try { new Set().union({ size: -1, has: function () {}, keys: function () {} }); } catch (e) { r.push(e.constructor.name); }
try { new Set().union({ size: 1, has: 1, keys: function () {} }); } catch (e) { r.push(e.constructor.name); }
try { new Set().union([1]); } catch (e) { r.push(e.constructor.name); }
print(r.join(' '), [...new Set([1, 2]).union(new Map([[3, 'x']]))].join(), new Set([1]).isSubsetOf({ size: Infinity, has: function () { return true; }, keys: function () {} }));
var mut = new Set([1, 2, 3]);
print([...mut.difference({ size: 3, has: function (v) { if (v === 1) mut.delete(2); return false; }, keys: function () {} })].join());
"#;
    let expected = r#"union large 1,2,3,4,5,6 size get has get keys keys() next next next next
union small 1,2,6 size get has get keys keys() next next next next
intersection large 2,1 size get has get keys keys() next next next next
intersection small 1,2 size get has get keys has(1) has(2)
difference large 3,4,5 size get has get keys keys() next next next next
difference small  size get has get keys has(1) has(2)
symmetricDifference large 3,4,5,6 size get has get keys keys() next next next next
symmetricDifference small 6 size get has get keys keys() next next next next
isSubsetOf large false size get has get keys
isSubsetOf small true size get has get keys has(1) has(2)
isSupersetOf large false size get has get keys keys() next next
isSupersetOf small false size get has get keys
isDisjointFrom large false size get has get keys keys() next
isDisjointFrom small false size get has get keys has(1)
TypeError RangeError TypeError TypeError 1,2,3 true
1,2,3
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn weak_map_set_and_weak_set_add_reject_a_key_that_cannot_be_held_weakly() {
    let source = r#"
var r = [];
function t(f) { try { f(); r.push('ok'); } catch (e) { r.push(e.constructor.name); } }
var wm = new WeakMap(), ws = new WeakSet();
t(function () { wm.set(1, 1); });
t(function () { wm.set('a', 1); });
t(function () { wm.set(Symbol.for('reg'), 1); });
t(function () { wm.set(Symbol('mine'), 1); });
t(function () { wm.set(Symbol.iterator, 1); });
t(function () { wm.set({}, 1); });
t(function () { ws.add(null); });
t(function () { ws.add(Symbol.for('x')); });
t(function () { ws.add(Symbol()); });
t(function () { new WeakMap([[1, 2]]); });
t(function () { new WeakSet([1]); });
print(r.join(' '));
var k = {}, s = Symbol('k');
wm.set(k, 'v').set(s, 'w'); ws.add(k);
print(wm.get(k), wm.get(s), wm.has(k), wm.has({}), wm.get(1), wm.has(Symbol.for('reg')), ws.has(k), ws.has(1), wm.delete(1), ws.delete('a'));
print(wm.delete(k), wm.has(k), wm.get(k), ws.delete(k), ws.has(k), Object.prototype.toString.call(wm), String(ws));
try { WeakMap(); } catch (e) { print(e.constructor.name); }
try { WeakMap.prototype.get.call(new Map(), {}); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"TypeError TypeError TypeError ok ok ok TypeError TypeError ok TypeError TypeError
v w true false undefined false true false false false
true false undefined true false [object WeakMap] [object WeakSet]
TypeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_weak_map_frees_the_values_of_keys_that_die() {
    let mut host = luna_js::testing::Host::new();
    let setup = "var map = new WeakMap(), kept = {}, big = [];
        for (var i = 0; i < 1000; i++) big.push({ i: i });
        map.set(kept, 'kept');
        (function () { var key = {}; key.self = key; map.set(key, big); })();
        big = null;";
    host.run("setup.js", setup).unwrap();
    let before = host.rt.heap.accounted();
    host.rt.collect();
    let after = host.rt.heap.accounted();
    // A thousand objects of about 100 bytes each went with the dead key.
    assert!(before - after > 100_000, "{before} -> {after}");
    host.run("check.js", "print(map.get(kept), map.has({}));")
        .unwrap();
    assert_eq!(host.take_output(), "kept false\n");

    // A key whose last reference goes frees its value at the next charge.
    let setup = "var set = new WeakSet(), m2 = new WeakMap(), k2 = {};
        set.add(k2); m2.set(k2, new Array(10000).fill(1));";
    host.run("setup2.js", setup).unwrap();
    let before = host.rt.heap.accounted();
    host.run("drop.js", "k2 = null; for (var j = 0; j < 3; j++) {}")
        .unwrap();
    let after = host.rt.heap.accounted();
    assert!(before - after > 60_000, "{before} -> {after}");
}
