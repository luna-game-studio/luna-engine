//! The interpreter's fast paths: superinstructions, typed-array elements, int32 and double
//! arithmetic, literals of a known shape and strings built in loops. Each gives what the
//! general path gives, and charges the same fuel.

use luna_js::limits::{Fuel, Limits};
use luna_js::testing::{Host, without_fast_paths};

/// What `source` printed and the fuel it used, and the same without fast paths.
fn both(source: &str) -> ((String, u64), (String, u64)) {
    let once = || {
        let mut host = Host::with_limits(Limits {
            fuel: Fuel::Units(u64::MAX / 2),
            ..Limits::default()
        });
        let printed = match host.run("fast.js", source) {
            Ok(_) => host.take_output(),
            Err(thrown) => format!("{}threw {}\n", host.take_output(), host.describe(&thrown)),
        };
        (printed, host.rt.fuel_used())
    };
    (once(), without_fast_paths(once))
}

/// What `source` prints, checked to be what it prints without fast paths, for the same fuel.
fn same(source: &str) -> String {
    let (fast, general) = both(source);
    assert_eq!(fast, general, "with and without fast paths");
    fast.0
}

#[test]
fn each_superinstruction_gives_the_results_of_its_parts() {
    // A comparison and the branch on it, a load and a call, an increment and a back-edge:
    // on numbers, on what the fused form leaves to the general path, and when the first part
    // throws.
    let printed = same(
        "var out = [];
         function loop(n) { var s = 0; for (var i = 0; i < n; i++) { if (i > 2) s += i; else s -= 1; } return s; }
         out.push(loop(10), loop(0), loop(2.5), loop('4'), loop(NaN));
         var calls = 0, o = { m() { calls++; return this === o; } };
         function call(x) { return x.m() && x.m(); }
         out.push(call(o), calls);
         var cmp = { valueOf() { out.push('valueOf'); return 3; } };
         function lt(a, b) { if (a < b) return 'less'; return 'not'; }
         out.push(lt(1, 2), lt(2, 1), lt(cmp, 4), lt('a', 'b'), lt(1n, 2));
         function inc(n) { var k = 0; while (k < n) k++; return k; }
         out.push(inc(5), inc(2147483647.5 - 2147483645));
         function thrower(x) { try { if (x.missing.deeper < 1) return 'no'; } catch (e) { return e.name; } }
         out.push(thrower({}));
         function compare(a, b) { return +(a < b) + '' + +(a <= b) + +(a > b) + +(a >= b) + +(a === b) + +(a !== b); }
         out.push(compare(NaN, 1), compare(1, NaN), compare(-0, 0), compare(1.5, 1.5), compare(2, 1.5), compare(-1, 3));
         print(out.join());",
    );
    assert_eq!(
        printed,
        "39,0,-3,0,0,true,2,valueOf,less,not,less,less,less,5,3,TypeError,\
         000001,000001,010110,010110,001101,110001\n"
    );
    // A fused back-edge charges its unit: a loop runs out of fuel on the same unit.
    for budget in [1_000, 1_001, 1_002] {
        let run = || {
            let mut host = Host::with_limits(Limits {
                fuel: Fuel::Units(budget),
                ..Limits::default()
            });
            let ended = host.run("loop.js", "var i = 0; for (;;) { if (i < 1e9) i++; }");
            (ended.is_err(), host.rt.fuel_used())
        };
        assert_eq!(run(), without_fast_paths(run));
    }
}

#[test]
fn a_typed_array_element_read_or_write_keeps_its_conversions_and_out_of_range_results() {
    let printed = same(
        "var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array,
                      Int32Array, Uint32Array, Float16Array, Float32Array, Float64Array];
         var values = [0, -0, 1, -1, 1.5, -1.5, 127, 128, 255, 256, 300.7, -129, 65535, 65536,
                       2147483647, 2147483648, -2147483649, 4294967296, 1e40, -1e40, NaN,
                       Infinity, -Infinity, 1/3];
         function roundTrip(array, i, v) { array[i] = v; return array[i]; }
         function read(array, i) { return array[i]; }
         for (var k = 0; k < kinds.length; k++) {
             var array = new kinds[k](4), seen = [];
             for (var j = 0; j < values.length; j++) {
                 var r = roundTrip(array, 1, values[j]);
                 seen.push(Object.is(r, -0) ? '-0' : String(r));
             }
             seen.push([read(array, 4), read(array, -1), roundTrip(array, 9, 5), read(array, 9)].map(String).join(' '));
             print(kinds[k].name, seen.join(' '));
         }
         var big = new BigInt64Array(2); big[0] = 5n; print(read(big, 0), read(big, 2));
         var buffer = new ArrayBuffer(16), view = new Float64Array(buffer);
         view[1] = 2.5; print(read(view, 1));
         buffer.transfer();
         print(read(view, 1), roundTrip(view, 1, 3), view.length);
         var growing = new ArrayBuffer(16, { maxByteLength: 32 }), tracking = new Int32Array(growing);
         tracking[3] = 7; print(read(tracking, 3));
         growing.resize(8); print(read(tracking, 3), roundTrip(tracking, 3, 9), tracking.length);
         growing.resize(32); print(read(tracking, 3), read(tracking, 7));
         var keyed = new Uint8Array(4); keyed[1] = 9;
         print(keyed[1.5], keyed['1'], keyed[-0], keyed[0.0], roundTrip(keyed, 1.5, 3), keyed[1.5]);
         var conversions = 0, tricky = { valueOf() { conversions++; return 42; } };
         print(roundTrip(new Int16Array(2), 0, tricky), roundTrip(new Int16Array(2), 5, tricky), conversions);",
    );
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(
        lines[0],
        "Int8Array 0 0 1 -1 1 -1 127 -128 -1 0 44 127 -1 0 -1 0 -1 0 0 0 0 0 0 0 \
         undefined undefined undefined undefined"
    );
    assert_eq!(
        lines[8],
        "Float32Array 0 -0 1 -1 1.5 -1.5 127 128 255 256 300.70001220703125 -129 65535 \
         65536 2147483648 2147483648 -2147483648 4294967296 Infinity -Infinity NaN Infinity \
         -Infinity 0.3333333432674408 undefined undefined undefined undefined"
    );
    assert_eq!(
        &lines[10..],
        [
            "5 undefined",
            "2.5",
            "undefined undefined 0",
            "7",
            "undefined undefined 2",
            "0 0",
            "undefined 9 0 0 undefined undefined",
            "42 undefined 2",
        ]
    );
}

#[test]
fn int32_arithmetic_that_overflows_gives_the_double_it_would_have_given() {
    let printed = same(
        "function add(a, b) { return a + b; } function sub(a, b) { return a - b; }
         function mul(a, b) { return a * b; } function mod(a, b) { return a % b; }
         function div(a, b) { return a / b; } function neg(a) { return -a; }
         function inc(a) { return ++a; } function dec(a) { return --a; }
         var max = 2147483647, min = -2147483648, out = [];
         out.push(add(max, 1), add(min, -1), sub(min, 1), sub(max, -1), mul(max, 2),
                  mul(min, -1), mul(-1, 0), mul(0, -1), mul(46341, 46341), mod(-7, 2),
                  mod(7, -2), mod(-8, 4), mod(5, 0), div(1, 0), div(-1, 0), div(0, -1),
                  div(6, 3), neg(0), neg(min), inc(max), dec(min), add(0.1, 0.2));
         print(out.map(function (x) { return Object.is(x, -0) ? '-0' : String(x); }).join());",
    );
    assert_eq!(
        printed,
        "2147483648,-2147483649,-2147483649,2147483648,4294967294,2147483648,-0,-0,\
         2147488281,-1,1,-0,NaN,Infinity,-Infinity,-0,2,-0,2147483648,2147483648,\
         -2147483649,0.30000000000000004\n"
    );
}

#[test]
fn stepping_an_array_iterator_charges_what_calling_its_next_charges() {
    // Another realm's array iterator steps through a call of its `next`, which makes a result
    // object; this realm's steps without one, for the same fuel: in a loop and inside a
    // built-in that iterates.
    let fuel = |realm: &str| {
        let mut host = Host::with_limits(Limits {
            fuel: Fuel::Units(u64::MAX / 2),
            ..Limits::default()
        });
        host.install_262();
        let source = format!(
            "var here = globalThis, away = $262.createRealm().global;
             var a = []; for (var i = 0; i < 300; i++) a.push(i);
             function iterable() {{ var it = {realm}.Array.prototype.values.call(a); return {{ [Symbol.iterator]() {{ return it; }} }}; }}
             var s = 0; for (var x of iterable()) s += x;
             var [first, second, ...rest] = iterable();
             print(s, Array.from(iterable()).length, new Set(iterable()).size, first, second, rest.length);"
        );
        host.run("steps.js", &source).unwrap();
        (host.take_output(), host.rt.fuel_used())
    };
    let (printed, mine) = fuel("here");
    assert_eq!(printed, "44850 300 300 0 1 298\n");
    assert_eq!((printed, mine), fuel("away"));
}

#[test]
fn an_object_literal_allocated_on_the_fast_path_has_the_shape_and_order_of_the_slow_path() {
    // A literal site that saw its shape adds each property without looking for it: the
    // same keys in the same order, a duplicate key kept once at its first place, an index
    // key among the elements, and a literal whose earlier object was changed under it.
    let source = "function make(a, b) { return { b, a, z: a + b, 1: 'one', a: 'again', [a]: b }; }
         var out = [], made = [];
         for (var i = 0; i < 6; i++) made.push(make(i, 'k' + i));
         made[2].extra = 1; delete made[3].b; Object.freeze(made[4]);
         for (var o of made) out.push(Object.keys(o).join(':') + '=' + Object.values(o).join(':'));
         var p = make('x', 'y'); out.push(JSON.stringify(p), Object.isFrozen(made[4]));
         print(out.join(' '));";
    assert_eq!(
        same(source),
        "0:1:b:a:z=k0:one:k0:again:0k0 1:b:a:z=k1:k1:again:1k1 \
         1:2:b:a:z:extra=one:k2:k2:again:2k2:1 1:3:a:z=one:k3:again:3k3 \
         1:4:b:a:z=one:k4:k4:again:4k4 1:5:b:a:z=one:k5:k5:again:5k5 \
         {\"1\":\"one\",\"b\":\"y\",\"a\":\"again\",\"z\":\"xy\",\"x\":\"y\"} true\n"
    );
    let mut host = Host::new();
    let warm =
        "function make(i) { return { x: i, y: i, z: i }; } for (var i = 0; i < 100; i++) make(i);";
    host.run("warm.js", warm).unwrap();
    let before = luna_js::testing::ic_stats(&host.rt);
    host.run("again.js", "for (var i = 0; i < 100; i++) make(i);")
        .unwrap();
    let after = luna_js::testing::ic_stats(&host.rt) - before;
    assert_eq!(
        after.property.hits, 300,
        "every property of a warm literal site hits"
    );
}

#[test]
fn a_string_built_in_a_loop_is_the_same_string_and_charges_the_same_fuel() {
    let printed = same(
        "function build(n, piece) { var s = ''; for (var i = 0; i < n; i++) s += piece + i; return s; }
         var narrow = build(300, 'ab'), wide = build(50, '\\u20ac'), mixed = build(3, 'x') + build(2, '\\ud83d');
         var g = ''; for (var i = 0; i < 100; i++) { g += i; if (i === 50) var half = g; }
         print(narrow.length, narrow.slice(-8), wide.length, wide.charCodeAt(0), mixed.length,
               mixed.charCodeAt(5), half.length, g.length, g.slice(0, 12));",
    );
    assert_eq!(
        printed,
        "1390 298ab299 140 8364 10 50 92 190 012345678910\n"
    );
}

/// luna's three shapes at a small size, and the oracle corpus.
fn programs() -> Vec<(String, String)> {
    let shapes = [
        ("kernel", include_str!("shapes/kernel.js"), 500),
        ("combat", include_str!("shapes/combat.js"), 40),
        ("agents", include_str!("shapes/agents.js"), 200),
    ];
    let mut programs: Vec<(String, String)> = shapes
        .iter()
        .map(|(name, shape, size)| {
            let text = format!(
                "{shape}\nsetup({size});\nfor (let k = 0; k < 20; k++) frame();\nprint(checksum());"
            );
            (name.to_string(), text)
        })
        .collect();
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle");
    let mut files: Vec<_> = std::fs::read_dir(corpus)
        .unwrap()
        .map(|file| file.unwrap().path())
        .collect();
    files.sort();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        let text = format!("function out(...v) {{ print(...v.map(String)); }}\n{source}");
        programs.push((file.display().to_string(), text));
    }
    programs
}

#[test]
fn fuel_used_and_depth_reached_are_unchanged_by_the_fast_paths() {
    for (name, text) in programs() {
        let (fast, general) = both(&text);
        assert_eq!(fast, general, "{name}");
    }
    let depth = "var depth = 0;
         function down(n, o) { depth = n; return o.v + down(n + 1, o) + 1; }
         try { down(0, { v: 1 }); } catch (e) { print(e.name, depth); }";
    let printed = same(depth);
    assert!(printed.starts_with("RangeError "), "{printed}");
}

#[test]
fn a_sloppy_method_called_on_a_primitive_sees_it_as_an_object() {
    // Twice, so that the second calls are the call sites' second.
    let printed = same(
        "String.prototype.t = function () { return typeof this; };
         Number.prototype.t = function () { return typeof this; };
         Boolean.prototype.t = function () { return typeof this; };
         String.prototype.s = function () { 'use strict'; return typeof this; };
         for (var i = 0; i < 2; i++) print('a'.t(), (1).t(), (1.5).t(), true.t(), 'a'.s());",
    );
    assert_eq!(printed, "object object object object string\n".repeat(2));
}
