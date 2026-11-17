//! Inline caches: a site remembers the shapes it saw and where their property is, and every
//! cached answer is the answer the lookup gives.

use luna_js::bytecode::{SlotKind, disassemble};
use luna_js::front::Goal;
use luna_js::heap::Accounted;
use luna_js::limits::{Fuel, Limits};
use luna_js::testing::{Host, IcStats, ic_stats, release_ic_table, without_caches};

/// What `source` prints, and the cache counts it added.
fn run(host: &mut Host, source: &str) -> (String, IcStats) {
    let before = ic_stats(&host.rt);
    if let Err(thrown) = host.run("ic.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    (host.take_output(), ic_stats(&host.rt) - before)
}

#[test]
fn a_property_read_over_objects_of_one_shape_hits_its_cache() {
    let mut host = Host::new();
    run(
        &mut host,
        "function read(o) { return o.x; }
         var objects = [];
         for (var i = 0; i < 100; i++) objects.push({ x: i, y: -i });",
    );
    let (printed, stats) = run(
        &mut host,
        "var sum = 0;
         for (var i = 0; i < 100; i++) sum += read(objects[i]);
         print(sum);",
    );
    assert_eq!(printed, "4950\n");
    // The site misses once, on its first object.
    assert_eq!(stats.property.misses, 1, "{stats:?}");
    assert_eq!(stats.property.hits, 99, "{stats:?}");
}

#[test]
fn a_site_that_sees_a_fifth_shape_goes_megamorphic_and_keeps_its_results() {
    let mut host = Host::new();
    let (printed, stats) = run(
        &mut host,
        "function read(o) { return o.x; }
         var shapes = [{ x: 1 }, { a: 0, x: 2 }, { b: 0, x: 3 }, { c: 0, x: 4 }, { d: 0, x: 5 },
                       { e: 0, x: 6 }];
         var out = [];
         for (var round = 0; round < 3; round++)
             for (var k = 0; k < shapes.length; k++) out.push(read(shapes[k]));
         print(out.join());",
    );
    assert_eq!(
        printed, "1,2,3,4,5,6,1,2,3,4,5,6,1,2,3,4,5,6\n",
        "{stats:?}"
    );
    // Four shapes are remembered; from the fifth the site is megamorphic.
    assert!(stats.property.megamorphic >= 10, "{stats:?}");
}

#[test]
fn adding_a_property_to_a_prototype_invalidates_the_caches_that_read_through_it() {
    let mut host = Host::new();
    run(
        &mut host,
        "function P() {}
         P.prototype.y = 1;
         var o = new P();
         function read(o) { return o.toString === Object.prototype.toString ? 'inherited' : o.toString(); }
         function readY(o) { return o.y; }
         for (var i = 0; i < 10; i++) { read(o); readY(o); }",
    );
    let (printed, stats) = run(
        &mut host,
        "print(read(o), readY(o));
         P.prototype.toString = function () { return 'own'; };
         print(read(o), readY(o));
         P.prototype.y = 2;
         print(readY(o));",
    );
    assert_eq!(printed, "inherited 1\nown 1\n2\n");
    assert!(stats.property.misses >= 1, "{stats:?}");
}

#[test]
fn setting_a_prototype_invalidates_the_holder_caches_below_it() {
    let mut host = Host::new();
    let (printed, stats) = run(
        &mut host,
        "var top = { x: 'top' }, other = { x: 'other' };
         var middle = Object.create(top);
         var bottom = Object.create(middle);
         function read(o) { return o.x; }
         for (var i = 0; i < 10; i++) read(bottom);
         var before = read(bottom);
         Object.setPrototypeOf(middle, other);
         print(before, read(bottom));
         Object.setPrototypeOf(middle, null);
         print(read(bottom));",
    );
    assert_eq!(printed, "top other\nundefined\n");
    assert!(stats.property.hits >= 9, "{stats:?}");
    assert!(stats.property.misses >= 3, "{stats:?}");
}

#[test]
fn a_cached_getter_or_setter_on_the_chain_is_still_called_each_time() {
    let mut host = Host::new();
    let (printed, stats) = run(
        &mut host,
        "var gets = 0, sets = 0;
         var proto = { get x() { gets++; return this.v; }, set x(v) { sets++; this.v = v * 2; } };
         function read(o) { return o.x; }
         function write(o, v) { o.x = v; }
         var objects = [];
         for (var i = 0; i < 5; i++) { var o = Object.create(proto); o.v = 0; objects.push(o); }
         var sum = 0;
         for (var round = 0; round < 4; round++)
             for (var i = 0; i < 5; i++) { write(objects[i], i); sum += read(objects[i]); }
         print(gets, sets, sum);",
    );
    assert_eq!(printed, "20 20 80\n");
    assert!(stats.property.hits >= 30, "{stats:?}");
}

#[test]
fn a_cached_assignment_adds_no_property_to_an_object_that_stopped_being_extensible() {
    let mut host = Host::new();
    let (printed, stats) = run(
        &mut host,
        "function C() {}
         function mark(o) { o.added = 1; return o; }
         for (var i = 0; i < 5; i++) mark(new C());
         var sealed = Object.preventExtensions(new C());
         mark(sealed);
         print('added' in sealed, Object.keys(sealed).length);
         try { (function () { 'use strict'; sealed.added = 1; })(); } catch (e) { print(e.name); }",
    );
    assert_eq!(printed, "false 0\nTypeError\n");
    assert!(stats.property.hits >= 4, "{stats:?}");
}

#[test]
fn a_megamorphic_write_site_never_writes_what_a_read_site_found() {
    // Read sites fill the runtime's megamorphic table with the slots they read, writable or
    // not; a write site past four shapes does not take them.
    let printed = run(
        &mut Host::new(),
        "'use strict';
         function set(o, v) { try { o.e = v; return 'set'; } catch (e) { return e.name; } }
         function get(o) { return o.e; }
         for (var i = 0; i < 8; i++) { var o = { e: 0 }; o['k' + i] = i; set(o, 1); get(o); }
         var frozen = Object.freeze({ e: 0 }); get(frozen); get(frozen);
         var readOnly = Object.defineProperty({ k: 1 }, 'e', { value: 0, writable: true });
         Object.defineProperty(readOnly, 'e', { writable: false }); get(readOnly);
         var array = [1, 2, 3]; function len(a) { return a.length; } len(array);
         function setLength(o, v) { o.length = v; }
         for (var i = 0; i < 8; i++) { var p = { length: 0 }; p['k' + i] = i; setLength(p, 1); }
         setLength(array, 1);
         print(set(frozen, 2), frozen.e, set(readOnly, 2), readOnly.e, array.length, array[1]);",
    )
    .0;
    assert_eq!(printed, "TypeError 0 TypeError 0 1 undefined\n");
}

#[test]
fn deleting_a_property_moves_the_object_to_its_own_shape_and_the_site_misses() {
    let mut host = Host::new();
    run(
        &mut host,
        "function read(o) { return o.z; }
         var a = { x: 1, y: 2, z: 3 }, b = { x: 1, y: 2, z: 3 };
         for (var i = 0; i < 10; i++) read(a);",
    );
    let (printed, stats) = run(
        &mut host,
        "delete a.y;
         print(read(a), read(b), a.y, Object.keys(a).join());
         a.y = 9;
         print(read(a), Object.keys(a).join());",
    );
    assert_eq!(printed, "3 3 undefined x,z\n3 x,z,y\n");
    assert!(stats.property.misses >= 1, "{stats:?}");
}

#[test]
fn a_proxy_a_typed_array_or_an_exotic_object_at_a_cached_site_takes_the_generic_path() {
    let mut host = Host::new();
    let (printed, _) = run(
        &mut host,
        "function read(o) { return o.length; }
         function readX(o) { return o.x; }
         function write(o) { o.x = 7; return o.x; }
         var plain = { length: 1, x: 1 };
         for (var i = 0; i < 10; i++) { read(plain); readX(plain); write({ x: 0 }); }
         var trapped = new Proxy({ length: 2, x: 2 }, { get(t, k) { return 'trap ' + String(k); },
                                                        set(t, k, v) { t[k] = v + 1; return true; } });
         var typed = new Float32Array(3);
         typed.x = 4;
         var string = new String('abcd');
         function args() { return arguments; }
         var list = args(1, 2, 3, 4, 5);
         print(read(trapped), read(typed), read(string), read(list), read([1, 2, 3, 4, 5, 6]));
         print(readX(trapped), readX(typed), write(trapped), write(typed), write(Object.freeze({ x: 1 })));",
    );
    assert_eq!(printed, "trap length 3 4 5 6\ntrap x 4 trap x 7 1\n");
}

#[test]
fn a_global_load_follows_a_global_that_is_redefined_or_deleted() {
    let mut host = Host::new();
    run(
        &mut host,
        "var g = 1;
         globalThis.h = 'h';
         globalThis.k = 'global k';
         function readG() { return g; }
         function readH() { try { return h; } catch (e) { return e.name; } }
         function readK() { return k; }
         function writeG(v) { g = v; }
         for (var i = 0; i < 10; i++) { readG(); readH(); readK(); }",
    );
    let (printed, stats) = run(
        &mut host,
        "print(readG(), readH(), readK());
         writeG(2);
         print(readG());
         delete globalThis.h;
         print(readH());
         Object.defineProperty(globalThis, 'h', { get() { return 'getter'; }, configurable: true });
         print(readH());",
    );
    assert_eq!(printed, "1 h global k\n2\nReferenceError\ngetter\n");
    assert!(stats.global.hits >= 3, "{stats:?}");
    assert!(stats.global.misses >= 2, "{stats:?}");
    // A lexical binding declared by a later script hides the property of the global object.
    run(&mut host, "for (var i = 0; i < 10; i++) readK();");
    let (printed, _) = run(&mut host, "let k = 'lexical k'; print(readK());");
    assert_eq!(printed, "lexical k\n");
}

#[test]
fn a_call_site_follows_a_reassigned_callee() {
    let mut host = Host::new();
    run(
        &mut host,
        "var f = function () { return 'first'; };
         var out = [];
         function call() { out[out.length] = f(); }",
    );
    // Each run has two call sites, the loop's and the one in `call`: each misses once.
    let (_, first) = run(&mut host, "for (var i = 0; i < 5; i++) call();");
    let (_, second) = run(
        &mut host,
        "f = function () { return 'second'; }; for (var i = 0; i < 5; i++) call();",
    );
    let (printed, _) = run(&mut host, "print(out.join());");
    assert_eq!(
        printed,
        "first,first,first,first,first,second,second,second,second,second\n"
    );
    for stats in [first, second] {
        assert_eq!((stats.call.misses, stats.call.hits), (2, 8), "{stats:?}");
    }
}

#[test]
fn operator_feedback_never_changes_a_result() {
    let mut host = Host::new();
    let (printed, _) = run(
        &mut host,
        "function add(a, b) { return a + b; }
         function mul(a, b) { return a * b; }
         function lt(a, b) { return a < b; }
         for (var i = 0; i < 100; i++) { add(i, 1); mul(i, 2); lt(i, 50); }
         var calls = 0;
         var tricky = { valueOf() { calls++; return 10; } };
         print(add(2147483647, 1), add(-2147483648, -1), mul(65536, 65536));
         print(1 / mul(-1, 0), 1 / mul(0, -5), 1 / add(-0, -0));
         print(add('a', 1), add(1, '2'), add(1.5, 2), lt('10', '9'), lt(1, '2'));
         print(add(tricky, 1), mul(tricky, tricky), lt(tricky, 11), calls);",
    );
    assert_eq!(
        printed,
        "2147483648 -2147483649 4294967296\n\
         -Infinity -Infinity -Infinity\n\
         a1 12 3.5 true true\n\
         11 100 true 4\n"
    );
}

/// A program that reads and writes through every kind of site, then recurses until the
/// stack is full: what it prints, the fuel it used and how deep it went.
fn fuel_and_depth() -> (String, u64) {
    let mut host = Host::with_limits(Limits {
        fuel: Fuel::Units(u64::MAX / 2),
        ..Limits::default()
    });
    let source = "
        class Base { constructor(v) { this.v = v; } get double() { return this.v * 2; } }
        class Derived extends Base { m() { return this.double + this.v; } }
        Object.defineProperty(Base.prototype, 'stored', {
            set(v) { this.v = v; }, get() { return this.v; } });
        function store(o, v) { o.stored = v; }
        function has(o) { return ('m' in o) + ('missing' in o) + ('v' in o); }
        var objects = [];
        for (var i = 0; i < 200; i++) objects.push(i % 7 ? new Derived(i) : { v: i, m() { return -1; } });
        var total = 0, g = 0;
        for (var round = 0; round < 20; round++) {
            for (var i = 0; i < objects.length; i++) {
                total += objects[i].m();
                objects[i]['w' + (i % 6)] = round;
                g = g + ('v' in objects[i] ? 1 : 0);
            }
            // Objects of one shape, which the sites keep.
            for (var i = 0; i < 20; i++) {
                var fresh = new Derived(i);
                g += has(fresh);
                store(fresh, fresh.stored + 1);
            }
            if (round === 10) Base.prototype.extra = 1;
        }
        function down(n, o) { return o.v + down(n + 1, o); }
        var depth = 0;
        function measure(n) { depth = n; return measure(n + 1) + objects[1].v; }
        try { measure(0); } catch (e) { print(e.name); }
        print(total, g, depth);";
    let printed = match host.run("fuel.js", source) {
        Ok(_) => host.take_output(),
        Err(thrown) => panic!("{}", host.describe(&thrown)),
    };
    (printed, host.rt.fuel_used())
}

#[test]
fn fuel_and_stack_counts_are_the_same_with_and_without_caches() {
    let cached = fuel_and_depth();
    let uncached = without_caches(fuel_and_depth);
    assert!(cached.0.starts_with("RangeError\n"), "{}", cached.0);
    assert_eq!(cached, uncached);
    // Without caches no site hits.
    without_caches(|| {
        let mut host = Host::new();
        let (_, stats) = run(
            &mut host,
            "function read(o) { return o.x; } for (var i = 0; i < 10; i++) read({ x: i });",
        );
        assert_eq!(stats.property.hits, 0, "{stats:?}");
    });
}

#[test]
fn a_runtime_counts_its_megamorphic_table_from_its_start() {
    let mut host = Host::new();
    // Before any site went megamorphic: the table's 1,024 entries of 16 bytes, in a cell of
    // its own (a 40-byte header).
    let before = host.rt.heap.accounted();
    release_ic_table(&mut host.rt);
    assert_eq!(before - host.rt.heap.accounted(), 16 * 1024 + 40);
}

#[test]
fn a_global_site_is_counted_at_its_size() {
    let mut host = Host::new();
    let code = host
        .rt
        .compile("globals.js", "a; b; c; d; e;", Goal::Script)
        .ok()
        .unwrap();
    assert!(
        code.feedback.iter().all(|kind| *kind == SlotKind::Global),
        "only global sites"
    );
    let globals = code.feedback.len() as u64;
    assert!(globals >= 5, "a site for each read");
    // What the code is counted as beside its feedback: its bytes and tables, and a decoded
    // instruction of 32 bytes each.
    let listing = disassemble(&host.rt, &code);
    let instructions = listing
        .lines()
        .filter(|line| line.trim_start().starts_with(|c: char| c.is_ascii_digit()))
        .count() as u64;
    let rest = (code.bytes.len()
        + 16 * code.constants.len()
        + 16 * code.handlers.len()
        + 8 * code.callees.len()
        + code.positions.len()
        + code.feedback.len()) as u64
        + 32 * instructions;
    // Each slot's index (4 bytes) and its global site (24).
    assert_eq!(code.extra() - rest, (4 + 24) * globals);
}
