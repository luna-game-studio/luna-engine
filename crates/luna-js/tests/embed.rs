//! What the embedder lends a runtime: buffers over memory the host owns, read and written in
//! place, detached by the host, read-only when it says so, and not counted against the cap.

use luna_js::heap::{External, Value};
use luna_js::object::{Descriptor, Flags, Object};
use luna_js::testing::Host;

/// Makes `buffer` the global `ext` of `host`'s realm.
fn lend(host: &mut Host, buffer: &Object) {
    let (global, key) = (host.rt.global(), host.rt.name("ext"));
    let property = Descriptor::data(Value::from(buffer.clone()), Flags::ALL);
    host.rt
        .define_own_property(&global, &key, &property)
        .unwrap();
}

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(host: &mut Host, source: &str) -> String {
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn an_external_buffer_reads_and_writes_the_host_s_memory_in_place() {
    let mut memory = vec![1u8, 2, 3, 4];
    let start = memory.as_mut_ptr();
    let mut host = Host::new();
    // SAFETY: `memory` outlives the runtime and nothing else touches it while scripts run.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(start, memory.len(), false) });
    lend(&mut host, &buffer);
    let source = "var d = new DataView(ext); print(ext.byteLength, ext.resizable, d.getUint32(0));
                  d.setUint8(0, 9); d.setUint16(2, 0x0506);";
    assert_eq!(printed(&mut host, source), "4 false 16909060\n");
    assert_eq!(memory, [9, 2, 5, 6]);
    // SAFETY: in bounds, and no script runs; the host writes through the pointer it lent.
    unsafe { start.add(1).write(7) };
    assert_eq!(printed(&mut host, "print(d.getUint8(1));"), "7\n");
    drop(host);
}

#[test]
fn detaching_an_external_buffer_from_the_host_ends_every_view_over_it() {
    let mut memory = vec![0u8; 8];
    let mut host = Host::new();
    // SAFETY: `memory` lives until after the buffer is detached.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(memory.as_mut_ptr(), memory.len(), false) });
    lend(&mut host, &buffer);
    printed(
        &mut host,
        "var d = new DataView(ext, 2); var e = new DataView(ext);",
    );
    assert!(host.rt.detach(&buffer.clone().into()));
    drop(memory);
    let source = "print(ext.byteLength, ext.detached);
                  for (var v of [d, e]) {
                    try { v.getUint8(0); } catch (x) { print(x.constructor.name); }
                    try { v.setUint8(0, 1); } catch (x) { print(x.constructor.name); }
                    print(v.byteLength);
                  }
                  try { ext.slice(0); } catch (x) { print(x.constructor.name); }";
    let expected = "0 true\nTypeError\nTypeError\n0\nTypeError\nTypeError\n0\nTypeError\n";
    assert_eq!(printed(&mut host, source), expected);
}

#[test]
fn a_data_view_store_into_a_read_only_host_buffer_throws_a_type_error() {
    let mut memory = vec![1u8, 2, 3, 4];
    let mut host = Host::new();
    // SAFETY: `memory` outlives the runtime, which only reads it.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(memory.as_mut_ptr(), memory.len(), true) });
    lend(&mut host, &buffer);
    let source = "var d = new DataView(ext); print(d.getUint8(3));
                  try { d.setUint8(0, 9); } catch (x) { print(x.constructor.name); }
                  try { d.setFloat64(0, 1); } catch (x) { print(x.constructor.name); }
                  var copy = ext.slice(1); new DataView(copy).setUint8(0, 8);
                  print(new DataView(copy).getUint8(0), d.getUint8(1));";
    assert_eq!(printed(&mut host, source), "4\nTypeError\nTypeError\n8 2\n");
    assert_eq!(memory, [1, 2, 3, 4]);
}

#[test]
fn external_buffers_do_not_count_toward_the_accounted_size() {
    let mut memory = vec![0u8; 1 << 20];
    let mut host = Host::new();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    // SAFETY: `memory` outlives the runtime.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(memory.as_mut_ptr(), memory.len(), false) });
    let lent = host.rt.heap.accounted() - before;
    assert!(
        lent < 1024,
        "an external buffer of 1 MiB counted {lent} bytes"
    );
    lend(&mut host, &buffer);
    host.rt.collect();
    let before = host.rt.heap.accounted();
    printed(&mut host, "var owned = new ArrayBuffer(1 << 20);");
    host.rt.collect();
    let owned = host.rt.heap.accounted() - before;
    assert!(
        owned >= 1 << 20,
        "an ArrayBuffer of 1 MiB counted {owned} bytes"
    );
}

#[test]
fn a_store_into_a_read_only_host_buffer_throws_a_type_error() {
    let mut memory = vec![3u8, 1, 2, 4];
    let mut host = Host::new();
    // SAFETY: `memory` outlives the runtime, which only reads it.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(memory.as_mut_ptr(), 4, true) });
    lend(&mut host, &buffer);
    let source = "var a = new Uint8Array(ext);
                  var stores = [function () { a[0] = 9; }, function () { 'use strict'; a[1] = 9; },
                    function () { a.set([9]); }, function () { a.fill(9); }, function () { a.copyWithin(0, 1); },
                    function () { a.sort(); }, function () { a.reverse(); },
                    function () { new Uint8Array(4).set(a); a.set(new Uint8Array(1)); }];
                  for (var store of stores) {
                    try { store(); print('stored'); } catch (x) { print(x.constructor.name); }
                  }
                  print(a.join(), a[3], a.slice(1).join(), a.toSorted().join(), a.toReversed().join(), a.with(0, 5).join());";
    let expected = "TypeError\nTypeError\nTypeError\nTypeError\nTypeError\nTypeError\nTypeError\nTypeError\n3,1,2,4 4 1,2,4 1,2,3,4 4,2,1,3 5,1,2,4\n";
    assert_eq!(printed(&mut host, source), expected);
    assert_eq!(memory, [3, 1, 2, 4]);
}

#[test]
fn a_species_result_over_a_read_only_host_buffer_throws_a_type_error() {
    let mut memory = vec![3u8, 1, 2, 4];
    let mut host = Host::new();
    // SAFETY: `memory` outlives the runtime, which only reads it.
    let buffer = host
        .rt
        .external_buffer(unsafe { External::new(memory.as_mut_ptr(), 4, true) });
    lend(&mut host, &buffer);
    let source = "function over(offset) {
                    var c = {}; c[Symbol.species] = function (n) { return new Uint8Array(ext, offset, n); };
                    return c;
                  }
                  var a = new Uint8Array([9, 9, 9, 9]), r = new Uint8Array(ext);
                  var b = new ArrayBuffer(4), species = {};
                  species[Symbol.species] = function () { return ext; };
                  b.constructor = species;
                  var tries = [function () { a.constructor = over(0); a.slice(0, 2); },
                    function () { r.constructor = over(1); r.slice(0, 2); },
                    function () { a.constructor = over(0); a.map(function (x) { return x; }); },
                    function () { a.constructor = over(0); a.filter(function () { return true; }); },
                    function () { var i = new Int8Array(2); i.constructor = over(0); i.slice(0, 2); },
                    function () { Uint8Array.from.call(function (n) { return new Uint8Array(ext, 0, n); }, [1]); },
                    function () { b.slice(0, 2); }];
                  for (var t of tries) {
                    try { t(); print('stored'); } catch (x) { print(x.constructor.name); }
                  }";
    let expected = "TypeError\n".repeat(7);
    assert_eq!(printed(&mut host, source), expected);
    assert_eq!(memory, [3, 1, 2, 4]);
}
