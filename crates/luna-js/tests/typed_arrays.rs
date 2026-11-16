//! Typed arrays: each kind's conversion of what it stores, views that track a resizable
//! buffer or fall out of its bounds, integer-indexed keys, copies between views of one
//! buffer, and the numeric sort.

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
fn every_kind_stores_with_its_conversion() {
    let source = r#"
var edges = [NaN, 0, -0, Infinity, -Infinity, 1.5, 2.5, -1.5, 255.5, 254.5, 256, -129, 2147483648, 4294967296, 4294967297, 9007199254740992, 65520, 1e-10, 0.1];
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float16Array, Float32Array, Float64Array];
function show(x) { return Object.is(x, -0) ? '-0' : String(x); }
for (var K of kinds) {
  var a = new K(edges.length);
  for (var i = 0; i < edges.length; i++) a[i] = edges[i];
  print(K.name, K.BYTES_PER_ELEMENT, Array.prototype.map.call(a, show).join(' '));
}
var bigs = [0n, 1n, -1n, 2n ** 63n, 2n ** 64n, 2n ** 64n + 5n, -(2n ** 63n) - 1n, 2n ** 128n - 1n];
for (var K of [BigInt64Array, BigUint64Array]) {
  var a = new K(bigs.length);
  for (var i = 0; i < bigs.length; i++) a[i] = bigs[i];
  print(K.name, Array.prototype.map.call(a, String).join(' '));
}
try { new BigInt64Array(1)[0] = 1; } catch (e) { print(e.constructor.name); }
try { new Int8Array(1)[0] = 1n; } catch (e) { print(e.constructor.name); }
var f = new Float64Array([1, 2]); var g = new Float32Array(f); print(g.join(), new Int8Array([257, -129, '3', true]).join());
"#;
    let expected = r#"Int8Array 1 0 0 0 0 0 1 2 -1 -1 -2 0 127 0 0 1 0 -16 0 0
Uint8Array 1 0 0 0 0 0 1 2 255 255 254 0 127 0 0 1 0 240 0 0
Uint8ClampedArray 1 0 0 0 255 0 2 2 0 255 254 255 0 255 255 255 255 255 0 0
Int16Array 2 0 0 0 0 0 1 2 -1 255 254 256 -129 0 0 1 0 -16 0 0
Uint16Array 2 0 0 0 0 0 1 2 65535 255 254 256 65407 0 0 1 0 65520 0 0
Int32Array 4 0 0 0 0 0 1 2 -1 255 254 256 -129 -2147483648 0 1 0 65520 0 0
Uint32Array 4 0 0 0 0 0 1 2 4294967295 255 254 256 4294967167 2147483648 0 1 0 65520 0 0
Float16Array 2 NaN 0 -0 Infinity -Infinity 1.5 2.5 -1.5 255.5 254.5 256 -129 Infinity Infinity Infinity Infinity Infinity 0 0.0999755859375
Float32Array 4 NaN 0 -0 Infinity -Infinity 1.5 2.5 -1.5 255.5 254.5 256 -129 2147483648 4294967296 4294967296 9007199254740992 65520 1.000000013351432e-10 0.10000000149011612
Float64Array 8 NaN 0 -0 Infinity -Infinity 1.5 2.5 -1.5 255.5 254.5 256 -129 2147483648 4294967296 4294967297 9007199254740992 65520 1e-10 0.1
BigInt64Array 0 1 -1 -9223372036854775808 0 5 9223372036854775807 -1
BigUint64Array 0 1 18446744073709551615 9223372036854775808 0 5 9223372036854775807 18446744073709551615
TypeError
TypeError
1,2 1,127,3,1
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_length_tracking_view_follows_its_resizable_buffer() {
    let source = r#"
var b = new ArrayBuffer(8, { maxByteLength: 32 });
var t = new Uint16Array(b);
var u = new Uint16Array(b, 4);
var fixed = new Uint16Array(b, 2, 2);
print(t.length, u.length, fixed.length, t.byteLength, u.byteOffset);
b.resize(16); t[7] = 7; print(t.length, u.length, fixed.length, t[7], u[5]);
b.resize(5); print(t.length, u.length, fixed.length, fixed.byteLength, fixed.byteOffset);
b.resize(3); print(t.length, u.length, u.byteOffset, fixed.length);
b.resize(20); print(t.length, u.length, fixed.length, t[7]);
var s = new SharedArrayBuffer(4, { maxByteLength: 16 }); var v = new Int32Array(s); s.grow(12); print(v.length, Object.isExtensible(v), Object.preventExtensions(new Int8Array(4)) !== null);
try { Object.preventExtensions(t); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"4 2 2 8 4
8 6 2 7 7
2 0 0 0 0
1 0 0 0
10 8 2 0
3 true true
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_view_out_of_bounds_after_a_shrink_reads_undefined_and_ignores_writes() {
    let source = r#"
var b = new ArrayBuffer(8, { maxByteLength: 16 });
var a = new Int8Array(b, 0, 8);
a[1] = 5;
b.resize(4);
print(a.length, a[1], a[6], 6 in a, Object.keys(a).length, a.byteLength);
a[6] = 9; print(a[6], b.byteLength);
try { a.fill(0); } catch (e) { print(e.constructor.name); }
try { a.join(); } catch (e) { print(e.constructor.name); }
print(Reflect.set(a, 6, 1), Reflect.defineProperty(a, 6, { value: 1 }), delete a[6], Reflect.has(a, 1));
b.resize(8); print(a.length, a[1], a[6]);
var c = new ArrayBuffer(4); var d = new Uint8Array(c); c.transfer();
print(d.length, d[0], d.byteOffset, Object.getOwnPropertyDescriptor(d, 0));
d[0] = 1; print(d[0]);
"#;
    let expected = r#"0 undefined undefined false 0 0
undefined 4
TypeError
TypeError
true false true false
8 5 0
0 undefined 0 undefined
undefined
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn integer_indexed_keys_never_reach_the_prototype() {
    let source = r#"
var a = new Int8Array(4);
Int8Array.prototype['-0'] = 'proto'; Int8Array.prototype['1.5'] = 'proto'; Int8Array.prototype[7] = 'proto'; Int8Array.prototype.x = 'inherited';
print(a['-0'], a['1.5'], a[7], a['7'], a[-1], a['+1'], a['01'], a['1e3'], a.x, a['Infinity'], a['NaN']);
a['-0'] = 1; a['1.5'] = 1; a[7] = 1; a['+1'] = 2; a['01'] = 3;
print(Object.keys(a).join(), '-0' in a, '1.5' in a, 7 in a, '+1' in a);
print(Reflect.defineProperty(a, '-0', { value: 1 }), Reflect.defineProperty(a, 0, { value: 3, writable: false }), Reflect.defineProperty(a, 0, { get() {} }), Reflect.defineProperty(a, 0, { value: 3, enumerable: true, writable: true, configurable: true }), a[0]);
print(JSON.stringify(Object.getOwnPropertyDescriptor(a, 0)), Object.getOwnPropertyDescriptor(a, '1.5'));
var o = Object.create(a); o[1] = 9; o[10] = 9; print(a[1], Object.keys(o).join(), o[10]);
var s = Symbol('s'); a[s] = 1; print(Reflect.ownKeys(a).length);
for (var k in new Uint8Array(3)) print('key', k);
"#;
    let expected = r#"undefined undefined undefined undefined undefined undefined undefined undefined inherited undefined undefined
0,1,2,3,+1,01 false false false true
false false false true 3
{"value":3,"writable":true,"enumerable":true,"configurable":true} undefined
0 1 undefined
7
key 0
key 1
key 2
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn set_and_subarray_and_slice_copy_between_overlapping_views_of_one_buffer() {
    let source = r#"
var b = new ArrayBuffer(16);
var bytes = new Uint8Array(b);
for (var i = 0; i < 16; i++) bytes[i] = i;
var a = new Uint8Array(b, 2, 8);
bytes.set(a, 4); print(bytes.join());
for (var i = 0; i < 16; i++) bytes[i] = i;
bytes.set(new Uint8Array(b, 4, 8), 2); print(bytes.join());
for (var i = 0; i < 16; i++) bytes[i] = i;
var wide = new Uint16Array(b, 0, 4); bytes.set(wide, 1); print(bytes.join());
for (var i = 0; i < 16; i++) bytes[i] = i;
var narrow = new Uint8Array(b, 0, 4); new Uint16Array(b).set(narrow, 1); print(bytes.join());
for (var i = 0; i < 16; i++) bytes[i] = i;
var sub = bytes.subarray(2, 6); sub[0] = 99; print(bytes[2], sub.length, sub.byteOffset, sub.buffer === b);
var sl = bytes.slice(2, 6); sl[0] = 77; print(bytes[2], sl.length, sl.buffer === b, sl.join());
bytes.copyWithin(1, 0, 8); print(bytes.join());
bytes.copyWithin(0, 4); print(bytes.join());
var f = new Float32Array([1.5, -2, 3]); var i8 = new Int8Array(b, 0, 3); i8.set(f); print(i8.join(), new Float64Array(new Int16Array([-1, 2])).join());
try { bytes.set([1, 2], 15); } catch (e) { print(e.constructor.name); }
try { bytes.set(new BigInt64Array(1)); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"0,1,2,3,2,3,4,5,6,7,8,9,12,13,14,15
0,1,4,5,6,7,8,9,10,11,10,11,12,13,14,15
0,0,2,4,6,5,6,7,8,9,10,11,12,13,14,15
0,1,0,0,1,0,2,0,3,0,10,11,12,13,14,15
99 4 2 true
99 4 false 77,3,4,5
0,0,1,99,3,4,5,6,7,9,10,11,12,13,14,15
3,4,5,6,7,9,10,11,12,13,14,15,12,13,14,15
1,-2,3 -1,2
RangeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn sort_of_a_typed_array_orders_negative_zero_before_zero_and_nan_last() {
    let source = r#"
var f = new Float64Array([3, NaN, -0, 0, -Infinity, 1, -0, NaN, Infinity, 0, -1]);
f.sort(); print(Array.prototype.map.call(f, function (x) { return Object.is(x, -0) ? '-0' : String(x); }).join());
var g = new Float32Array([0, -0, 0, -0]); g.sort(); print(Array.prototype.map.call(g, function (x) { return Object.is(x, -0) ? '-0' : String(x); }).join());
var h = new Float16Array([NaN, 2, -0, 0, 1]); print(Array.prototype.map.call(h.toSorted(), function (x) { return Object.is(x, -0) ? '-0' : String(x); }).join(), h[0]);
print(new Int32Array([5, -3, 10, -100, 7]).sort().join(), new Uint32Array([4294967295, 1, 0]).sort().join());
print(new BigInt64Array([5n, -3n, 0n]).sort().join(), new BigUint64Array([2n ** 64n - 1n, 1n]).sort().join());
print(new Int8Array([1, 2, 3, 4]).sort(function (a, b) { return b - a; }).join());
var s = new Int8Array([3, 1, 2]); var r = s.sort(function (a, b) { return a - b; }); print(r === s, s.join());
try { s.sort(1); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"-Infinity,-1,-0,-0,0,0,1,3,Infinity,NaN,NaN
-0,-0,0,0
-0,0,1,2,NaN NaN
-100,-3,5,7,10 0,1,4294967295
-3,0,5 1,18446744073709551615
4,3,2,1
true 1,2,3
TypeError
"#;
    assert_eq!(printed(source), expected);
}
