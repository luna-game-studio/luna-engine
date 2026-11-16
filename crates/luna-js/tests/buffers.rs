//! `ArrayBuffer`, `SharedArrayBuffer` and `DataView`: resizing within a maximum, transfer and
//! detaching, growable shared buffers, every accessor in both byte orders, views over a
//! buffer that changes size, and Float16's rounding.

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

// The expected output of each program below is what Node 24 prints for it, but that a
// `DataView` out of bounds has a `byteLength` and a `byteOffset` of 0, as test262 at the pin
// and official QuickJS have it, where Node 24 throws a `TypeError`.

#[test]
fn a_resizable_buffer_grows_and_shrinks_within_its_max_byte_length() {
    let source = r#"
var b = new ArrayBuffer(4, { maxByteLength: 16 });
print(b.byteLength, b.maxByteLength, b.resizable, b.detached);
new DataView(b).setUint8(3, 7);
b.resize(12); print(b.byteLength, new DataView(b).getUint8(3), new DataView(b).getUint8(11));
b.resize(2); print(b.byteLength);
b.resize(16); print(b.byteLength, new DataView(b).getUint8(3));
var f = new ArrayBuffer(8); print(f.resizable, f.maxByteLength);
try { f.resize(4); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"4 16 true false
12 7 0
2
16 0
false 8
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn resize_past_max_byte_length_throws_range_error_and_changes_nothing() {
    let source = r#"
var b = new ArrayBuffer(4, { maxByteLength: 8 });
new DataView(b).setUint8(0, 9);
try { b.resize(9); } catch (e) { print(e.constructor.name); }
print(b.byteLength, new DataView(b).getUint8(0));
try { b.resize(-1); } catch (e) { print(e.constructor.name); }
print(b.byteLength);
try { new ArrayBuffer(9, { maxByteLength: 8 }); } catch (e) { print(e.constructor.name); }
var s = new SharedArrayBuffer(2, { maxByteLength: 4 });
try { s.grow(5); } catch (e) { print(e.constructor.name); }
print(s.byteLength);
"#;
    let expected = r#"RangeError
4 9
RangeError
4
RangeError
RangeError
2
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn transfer_detaches_the_source_and_keeps_or_drops_resizability() {
    let source = r#"
function bytes(buffer) {
  var d = new DataView(buffer), out = [];
  for (var i = 0; i < d.byteLength; i++) out.push(d.getUint8(i));
  return out.join();
}
var b = new ArrayBuffer(4, { maxByteLength: 8 });
new DataView(b).setUint32(0, 0x01020304);
var t = b.transfer();
print(b.detached, b.byteLength, t.byteLength, t.resizable, t.maxByteLength, bytes(t));
var u = t.transfer(6);
print(t.detached, u.byteLength, u.resizable, bytes(u));
var v = u.transferToFixedLength();
print(u.detached, v.byteLength, v.resizable, bytes(v));
var w = v.transfer(2);
print(w.byteLength, w.resizable, bytes(w));
try { v.transfer(); } catch (e) { print(e.constructor.name); }
var x = new ArrayBuffer(2, { maxByteLength: 4 });
try { x.transfer(5); } catch (e) { print(e.constructor.name, x.detached); }
var y = x.transferToFixedLength(5); print(y.byteLength, y.resizable);
"#;
    let expected = r#"true 0 4 true 8 1,2,3,4
true 6 true 1,2,3,4,0,0
true 6 false 1,2,3,4,0,0
2 false 1,2
TypeError
RangeError false
5 false
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_detached_buffer_reports_zero_length_and_its_views_throw_type_error_on_access() {
    let source = r#"
var b = new ArrayBuffer(8);
var d = new DataView(b, 2);
b.transfer();
print(b.byteLength, b.detached);
try { d.getInt8(0); } catch (e) { print(e.constructor.name); }
try { d.setInt8(0, 1); } catch (e) { print(e.constructor.name); }
print(d.byteLength, d.byteOffset, d.buffer === b);
try { b.slice(0); } catch (e) { print(e.constructor.name); }
try { new DataView(b); } catch (e) { print(e.constructor.name); }
try { b.resize(0); } catch (e) { print(e.constructor.name); }
var c = new ArrayBuffer(4);
var e = new DataView(c);
try { e.setInt8(0, { valueOf() { c.transfer(); return 1; } }); } catch (x) { print(x.constructor.name); }
print(c.detached);
"#;
    let expected = r#"0 true
TypeError
TypeError
0 0 true
TypeError
TypeError
TypeError
TypeError
true
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_growable_shared_buffer_only_grows() {
    let source = r#"
var s = new SharedArrayBuffer(2, { maxByteLength: 8 });
print(s.byteLength, s.maxByteLength, s.growable);
new DataView(s).setUint8(1, 5);
s.grow(6); print(s.byteLength, new DataView(s).getUint8(1));
s.grow(6); print(s.byteLength);
try { s.grow(4); } catch (e) { print(e.constructor.name); }
print(s.byteLength);
var f = new SharedArrayBuffer(4); print(f.growable, f.maxByteLength);
try { f.grow(4); } catch (e) { print(e.constructor.name); }
print(Object.prototype.toString.call(s), s.slice(1, 3).byteLength, new DataView(s.slice(1, 3)).getUint8(0));
print(ArrayBuffer.isView(new DataView(s)), ArrayBuffer.isView(s));
"#;
    let expected = r#"2 8 true
6 5
6
RangeError
6
false 4
TypeError
[object SharedArrayBuffer] 2 5
true false
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn data_view_reads_and_writes_every_type_in_both_byte_orders() {
    let source = r#"
var d = new DataView(new ArrayBuffer(16));
var cases = [
  ['Int8', -5], ['Uint8', 250], ['Int16', -1234], ['Uint16', 54321],
  ['Int32', -123456789], ['Uint32', 3000000000], ['Float16', 1.5], ['Float32', 3.25],
  ['Float64', Math.PI], ['BigInt64', -1234567890123n], ['BigUint64', 18446744073709551615n],
];
for (var [type, value] of cases) {
  for (var little of [false, true]) {
    d['set' + type](1, value, little);
    var bytes = [];
    for (var i = 1; i < 9; i++) bytes.push(d.getUint8(i));
    print(type, little, String(d['get' + type](1, little)), String(d['get' + type](1, !little)), bytes.join());
    for (var i = 0; i < 16; i++) d.setUint8(i, 0);
  }
}
d.setInt8(0, 300); print(d.getInt8(0));
d.setUint32(0, -1); print(d.getUint32(0));
try { d.getInt32(13); } catch (e) { print(e.constructor.name); }
try { d.setBigInt64(0, 1); } catch (e) { print(e.constructor.name); }
"#;
    let expected = r#"Int8 false -5 -5 251,0,0,0,0,0,0,0
Int8 true -5 -5 251,0,0,0,0,0,0,0
Uint8 false 250 250 250,0,0,0,0,0,0,0
Uint8 true 250 250 250,0,0,0,0,0,0,0
Int16 false -1234 12027 251,46,0,0,0,0,0,0
Int16 true -1234 12027 46,251,0,0,0,0,0,0
Uint16 false 54321 12756 212,49,0,0,0,0,0,0
Uint16 true 54321 12756 49,212,0,0,0,0,0,0
Int32 false -123456789 -349002504 248,164,50,235,0,0,0,0
Int32 true -123456789 -349002504 235,50,164,248,0,0,0,0
Uint32 false 3000000000 6213810 178,208,94,0,0,0,0,0
Uint32 true 3000000000 6213810 0,94,208,178,0,0,0,0
Float16 false 1.5 0.0000036954879760742188 62,0,0,0,0,0,0,0
Float16 true 1.5 0.0000036954879760742188 0,62,0,0,0,0,0,0
Float32 false 3.25 2.878827565108904e-41 64,80,0,0,0,0,0,0
Float32 true 3.25 2.878827565108904e-41 0,0,80,64,0,0,0,0
Float64 false 3.141592653589793 3.207375630676366e-192 64,9,33,251,84,68,45,24
Float64 true 3.141592653589793 3.207375630676366e-192 24,45,68,84,251,33,9,64
BigInt64 false -1234567890123 3889707714871230463 255,255,254,224,142,4,251,53
BigInt64 true -1234567890123 3889707714871230463 53,251,4,142,224,254,255,255
BigUint64 false 18446744073709551615 18446744073709551615 255,255,255,255,255,255,255,255
BigUint64 true 18446744073709551615 18446744073709551615 255,255,255,255,255,255,255,255
44
4294967295
RangeError
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn data_view_over_a_resized_buffer_tracks_its_length_or_goes_out_of_bounds() {
    let source = r#"
var b = new ArrayBuffer(8, { maxByteLength: 16 });
var tracking = new DataView(b, 2);
var fixed = new DataView(b, 2, 4);
print(tracking.byteLength, fixed.byteLength);
b.resize(12); print(tracking.byteLength, fixed.byteLength);
b.resize(5); print(tracking.byteLength, fixed.byteLength, fixed.byteOffset);
try { fixed.getInt8(0); } catch (e) { print(e.constructor.name); }
b.resize(1); print(tracking.byteLength, tracking.byteOffset);
try { tracking.getInt8(0); } catch (e) { print(e.constructor.name); }
b.resize(6); print(tracking.byteLength, fixed.byteLength, fixed.byteOffset);
"#;
    let expected = r#"6 4
10 4
3 0 0
TypeError
0 0
TypeError
4 4 2
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn float16_stores_round_ties_to_even_and_keep_nan_and_infinities() {
    let source = r#"
var d = new DataView(new ArrayBuffer(2));
var values = [1, 1.0009765625, 1.00048828125, 1.00146484375, 1 + Math.pow(2, -11) + Math.pow(2, -40), 65504, 65519.99, 65520,
  1e10, -1e10, 5.960464477539063e-8, Math.pow(2, -25), Math.pow(2, -25) * (1 + Math.pow(2, -52)), 1e-10, -0, 0,
  Infinity, -Infinity, 0.1, 6.103515625e-5, 6.097555160522461e-5, -3 * Math.pow(2, -25)];
for (var x of values) {
  d.setFloat16(0, x);
  var y = d.getFloat16(0);
  print(String(x), Object.is(y, -0) ? '-0' : String(y), d.getUint16(0).toString(16), y === Math.f16round(x));
}
d.setFloat16(0, NaN); var bits = d.getUint16(0);
print(d.getFloat16(0) !== d.getFloat16(0), (bits & 0x7c00) === 0x7c00 && (bits & 0x3ff) !== 0);
d.setUint16(0, 0x7d00); print(String(d.getFloat16(0)));
d.setUint16(0, 0x0001); print(String(d.getFloat16(0)));
"#;
    let expected = r#"1 1 3c00 true
1.0009765625 1.0009765625 3c01 true
1.00048828125 1 3c00 true
1.00146484375 1.001953125 3c02 true
1.0004882812509095 1.0009765625 3c01 true
65504 65504 7bff true
65519.99 65504 7bff true
65520 Infinity 7c00 true
10000000000 Infinity 7c00 true
-10000000000 -Infinity fc00 true
5.960464477539063e-8 5.960464477539063e-8 1 true
2.9802322387695312e-8 0 0 true
2.980232238769532e-8 5.960464477539063e-8 1 true
1e-10 0 0 true
0 -0 8000 true
0 0 0 true
Infinity Infinity 7c00 true
-Infinity -Infinity fc00 true
0.1 0.0999755859375 2e66 true
0.00006103515625 0.00006103515625 400 true
0.00006097555160522461 0.00006097555160522461 3ff true
-8.940696716308594e-8 -1.1920928955078125e-7 8002 true
true true
NaN
5.960464477539063e-8
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn a_transfer_past_the_cap_ends_out_of_memory_and_leaves_its_buffer_attached() {
    let mut host = luna_js::testing::Host::new();
    host.run(
        "setup.js",
        "var b = new ArrayBuffer(8); new Uint8Array(b)[0] = 7;",
    )
    .unwrap();
    host.rt.collect();
    let room = host.rt.heap.accounted() + (1 << 20);
    host.rt.heap.set_cap(Some(room));
    let thrown = host.run("work.js", "b.transfer(64 << 20);").unwrap_err();
    assert_eq!(thrown.terminated, Some(luna_js::limits::Terminated::Memory));
    host.rt.heap.set_cap(None);
    host.run(
        "check.js",
        "print(b.detached, b.byteLength, new Uint8Array(b)[0]);",
    )
    .unwrap();
    assert_eq!(host.take_output(), "false 8 7\n");
}
