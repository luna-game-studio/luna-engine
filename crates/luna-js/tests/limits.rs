//! A runtime's limits: fuel charged by loops, calls and long built-ins, a cap on the
//! accounted size, and a stack counted in slots and in native re-entries.

use luna_js::Completion;
use luna_js::heap::Value;
use luna_js::limits::{
    CHARGES, Fuel, FuelPool, Limits, MAX_REENTRIES, NATIVE_STACK, REENTRY_SLOTS, STACK_SLOTS,
    Terminated,
};
use luna_js::object::{Descriptor, Flags};
use luna_js::testing::Host;

fn with_fuel(units: u64) -> Host {
    let fuel = Fuel::Units(units);
    Host::with_limits(Limits {
        fuel,
        ..Limits::default()
    })
}

/// The global `name` as a number.
fn global_number(host: &mut Host, name: &str) -> f64 {
    let (global, key) = (host.rt.global(), host.rt.name(name));
    let value = host
        .rt
        .get(&global, key.atom(), &global.clone().into())
        .unwrap();
    value.as_number().unwrap()
}

#[test]
fn out_of_fuel_skips_catch_and_finally_and_returns_terminated_fuel() {
    let mut host = with_fuel(10_000);
    let source = "
        function spin() { for (;;) {} }
        try {
            try { spin(); } finally { print('inner finally'); }
        } catch (e) {
            print('caught');
        } finally {
            print('finally');
        }";
    let thrown = host.run("test.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Fuel));
    assert_eq!(host.take_output(), "");

    // Also from inside a getter that native code runs, two frames of the Rust stack deep.
    let mut host = with_fuel(10_000);
    let source = "
        var o = { get x() { for (;;) {} } };
        try { o.x; } catch (e) { print('caught'); }";
    let thrown = host.run("test.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Fuel));
    assert_eq!(host.take_output(), "");
}

#[test]
fn a_loop_without_calls_runs_out_of_fuel_at_its_back_edges() {
    let source = "var i = 0; for (;;) i++;";
    let mut counts = Vec::new();
    for budget in [10_000, 10_100] {
        let mut host = with_fuel(budget);
        let thrown = host.run("test.js", source).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel));
        assert_eq!(host.rt.fuel_used(), budget);
        counts.push(global_number(&mut host, "i"));
    }
    // A unit per time round the loop.
    assert_eq!(counts[1] - counts[0], 100.0);
    // Compiling charged a unit per byte of the source first; the increment after the last
    // back-edge that had its unit ran too.
    assert_eq!(counts[0], (10_000 - source.len() + 1) as f64);
}

#[test]
fn a_terminated_runtime_runs_its_next_call_after_refuel() {
    let mut host = with_fuel(10_000);
    let thrown = host.run("test.js", "for (;;) {}").unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Fuel));
    let thrown = host.run("test.js", "print('ran')").unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Fuel));
    assert_eq!(host.take_output(), "");

    host.rt.refuel(1_000);
    host.run("test.js", "print('ran')").unwrap();
    assert_eq!(host.take_output(), "ran\n");
}

#[test]
fn runtimes_sharing_a_fuel_pool_stop_within_one_batch_each_of_its_budget() {
    let budget = 1_000_000;
    let pool = FuelPool::new(budget);
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let fuel = Fuel::Pool(pool.clone());
            std::thread::spawn(move || {
                let mut host = Host::with_limits(Limits {
                    fuel,
                    ..Limits::default()
                });
                let thrown = host.run("test.js", "for (;;) {}").unwrap_err();
                assert_eq!(thrown.terminated, Some(Terminated::Fuel));
                host.rt.fuel_used()
            })
        })
        .collect();
    let used: u64 = threads.into_iter().map(|t| t.join().unwrap()).sum();
    // Each stops with less than a batch of what it drew unused, which its last charge
    // then uses up: together they used the pool.
    assert_eq!(pool.remaining(), 0);
    assert_eq!(used, budget);

    // One runtime alone uses the pool exactly.
    pool.refill(25_000);
    let mut host = Host::with_limits(Limits {
        fuel: Fuel::Pool(pool.clone()),
        ..Limits::default()
    });
    host.run("test.js", "for (;;) {}").unwrap_err();
    assert_eq!(host.rt.fuel_used(), 25_000);
}

#[test]
fn a_terminator_stops_a_loop_from_another_thread() {
    let (send, terminator) = std::sync::mpsc::channel();
    let runner = std::thread::spawn(move || {
        let mut host = Host::new();
        send.send(host.rt.terminator()).unwrap();
        let thrown = host
            .run("test.js", "for (;;) {} print('after')")
            .unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Stopped));
        // The stop ended that call; the next one runs.
        host.run("test.js", "print('next')").unwrap();
        host.take_output()
    });
    let terminator = terminator.recv().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    terminator.stop();
    assert_eq!(runner.join().unwrap(), "next\n");
}

/// What a new runtime and realm account for before any script runs.
fn baseline() -> u64 {
    let mut host = Host::new();
    host.rt.collect();
    host.rt.heap.accounted()
}

fn with_memory(memory: u64) -> Host {
    Host::with_limits(Limits {
        memory: Some(memory),
        ..Limits::default()
    })
}

#[test]
fn the_memory_cap_runs_a_cycle_pass_before_it_terminates() {
    // Below the size at which the first pass would run anyway.
    let cap = baseline() + 64 * 1024;
    let mut host = with_memory(cap);
    let source = "
        for (var i = 0; i < 20000; i++) { var a = {}; var b = { a: a }; a.b = b; }
        print('done');";
    host.run("test.js", source).unwrap();
    assert_eq!(host.take_output(), "done\n");
    assert!(host.rt.heap.passes() > 0);
    assert!(host.rt.heap.accounted() <= cap);
}

#[test]
fn out_of_memory_returns_terminated_memory_and_frees_what_the_call_allocated() {
    let before = baseline();
    let mut host = with_memory(before + 1024 * 1024);
    let source = "
        try {
            (function () { var kept = []; for (;;) kept.push({ next: kept }); })();
        } catch (e) { print('caught'); } finally { print('finally'); }";
    let thrown = host.run("test.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    assert_eq!(host.take_output(), "");
    // What stays is what any script leaves: its code and the names it used.
    assert!(
        host.rt.heap.accounted() < before + 16 * 1024,
        "{}",
        host.rt.heap.accounted()
    );
    // The runtime goes on.
    host.run("test.js", "print('next')").unwrap();
    assert_eq!(host.take_output(), "next\n");
}

#[test]
fn a_string_that_would_pass_the_cap_is_refused_before_it_is_made() {
    let mut host = with_memory(baseline() + 64 * 1024 * 1024);
    let source = "var s = 'a'; for (var i = 0; i < 33; i++) s += s;";
    let thrown = host.run("test.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    // The last string made is the longest that fits.
    assert_eq!(global_number(&mut host, "i"), 25.0);
}

#[test]
fn a_string_of_two_to_the_thirty_code_units_or_more_is_a_range_error() {
    let mut host = Host::new();
    let source = "
        var s = 'a'; for (var i = 0; i < 29; i++) s += s;
        try { s += s; } catch (e) { print(e instanceof RangeError, s.length); }";
    host.run("test.js", source).unwrap();
    assert_eq!(host.take_output(), "true 536870912\n");
}

#[test]
fn a_stack_overflow_is_a_catchable_range_error() {
    let source = "
        var depth = 0;
        function down() { depth++; down(); }
        try { down(); } catch (e) { print(e instanceof RangeError, e.message); }
        print(depth);";
    let mut depths = Vec::new();
    for stack_slots in [10_000, 20_000, STACK_SLOTS] {
        let mut host = Host::with_limits(Limits {
            stack_slots,
            ..Limits::default()
        });
        host.run("test.js", source).unwrap();
        let output = host.take_output();
        let mut lines = output.lines();
        assert_eq!(lines.next(), Some("true Maximum call stack size exceeded"));
        depths.push(lines.next().unwrap().parse::<u32>().unwrap());
    }
    // A frame of `down` is the same number of slots on every target.
    let per_frame = (depths[1] - depths[0]) as f64 / 10_000.0;
    assert!(per_frame > 0.0 && per_frame <= 1.0, "{depths:?}");
    assert!(depths[2] > depths[1]);
}

/// A getter that reads itself through native code: each read is a re-entry.
const REENTERING: &str = "
    var depth = 0;
    var o = { get x() { depth++; return this.x; } };
    try { o.x; } catch (e) { print(e instanceof RangeError, e.message, depth); }";

#[test]
fn a_stack_overflow_from_native_re_entries_is_a_range_error_at_256() {
    let mut host = Host::new();
    host.run("test.js", REENTERING).unwrap();
    assert_eq!(
        host.take_output(),
        format!("true Maximum call stack size exceeded {MAX_REENTRIES}\n")
    );
    assert_eq!(MAX_REENTRIES, 256);

    // Each re-entry takes its slots from the stack too.
    let stack_slots = 100 * REENTRY_SLOTS;
    let mut host = Host::with_limits(Limits {
        stack_slots,
        ..Limits::default()
    });
    host.run("test.js", REENTERING).unwrap();
    let output = host.take_output();
    let depth: u32 = output.trim().rsplit(' ').next().unwrap().parse().unwrap();
    assert!((90..100).contains(&depth), "{output}");
}

#[test]
fn two_hundred_fifty_six_re_entries_fit_the_published_native_stack() {
    let thread = std::thread::Builder::new().stack_size(NATIVE_STACK);
    let output = thread
        .spawn(|| {
            let mut host = Host::new();
            host.run("test.js", REENTERING).unwrap();
            host.take_output()
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(output, "true Maximum call stack size exceeded 256\n");
}

/// The address of a local of this native function: where the Rust stack is.
fn stack_pointer(_: &mut luna_js::object::Call<'_>, _: Value, _: &[Value]) -> Completion {
    let here = 0u8;
    Ok(Value::number(
        std::hint::black_box(&here) as *const u8 as usize as f64,
    ))
}

#[test]
#[ignore = "prints the Rust stack a re-entry takes"]
fn the_rust_stack_of_a_re_entry() {
    // Each way native code calls back into JavaScript, 200 deep.
    let ways = [
        (
            "a getter",
            "var o = { get x() { return step() && this.x; } }; o.x;",
        ),
        (
            "valueOf",
            "var o = { valueOf() { return step() && 1 + o; } }; 1 + o;",
        ),
        (
            "join",
            "var a = [{ toString() { return step() && a.join(); } }]; a.join();",
        ),
        (
            "call",
            "function f() { return step() && f.call(); } f.call();",
        ),
        (
            "apply",
            "function f() { return step() && f.apply(); } f.apply();",
        ),
        (
            "a bound function",
            "var g = function () { return step() && b(); }.bind(); var b = g; b();",
        ),
        (
            "a setter",
            "var o = { set x(v) { if (step()) this.x = v; } }; o.x = 1;",
        ),
    ];
    let mut widest: f64 = 0.0;
    for (way, program) in ways {
        let mut host = Host::new();
        let function = host
            .rt
            .native_function("sp", 0, stack_pointer, Value::UNDEFINED);
        let (global, key) = (host.rt.global(), host.rt.name("sp"));
        let value = Descriptor::data(function.into(), Flags::ALL);
        host.rt.define_own_property(&global, &key, &value).unwrap();
        let source = format!(
            "var at = []; function step() {{ at.push(sp()); return at.length < 201; }}\n\
             {program}\nprint(at[0] - at[200]);"
        );
        host.run("test.js", &source).unwrap();
        let bytes = host.take_output().trim().parse::<f64>().unwrap() / 200.0;
        println!("a re-entry through {way} takes {bytes} bytes of the Rust stack");
        widest = widest.max(bytes);
    }
    println!("the widest takes {widest} bytes");
}

/// For each work in the table of charges, a script that makes a large input with no bound
/// on fuel, and one that does the work on it: under 10,000 units without the charge.
fn long_work() -> Vec<(&'static str, String, String)> {
    let double = |name: &str, unit: &str| {
        format!("var {name} = '{unit}'; for (var i = 0; i < 22; i++) {name} += {name};")
    };
    // 4,096 names of 24 code units with one hash: each block is one of two pairs of code
    // units that hash alike.
    let colliding = "var names = [];
        for (var n = 0; n < 4096; n++) {
            var name = '';
            for (var b = 0; b < 12; b++) name += (n >> b) & 1 ? '\\u0001\\u0200' : '\\u0002\\u00f9';
            names.push(name);
        }
        var o = {};
        for (var n = 0; n < 4096; n++) o[names[n]] = n;";
    let cases = [
        ("a loop's back-edge", "", "for (;;) {}"),
        (
            "a call",
            "function f(n) { return n ? f(n - 1) : 0; }",
            "f(20000);",
        ),
        ("compiling", "", ""),
        ("a concatenation", "", "s + s;"),
        (
            "Array.prototype.join",
            "var a = []; a.length = 1e9;",
            "a.join();",
        ),
        (
            "CreateListFromArrayLike",
            "function f() {} var b = { length: 65535 };",
            "f.apply(null, b);",
        ),
        (
            "a bound function's call",
            "function f() {} var g = f.bind.apply(f, { length: 65535 });",
            "g();",
        ),
        (
            "a list of own keys",
            "var o = {}; for (var i = 0; i < 100000; i++) o['k' + i] = i;",
            "Object.keys(o);",
        ),
        ("ToNumber of a string", "", "+s;"),
        ("parseInt and parseFloat", "", "parseFloat(s);"),
        (
            "an error's stack",
            "function down(depth) { return depth ? down(depth - 1) : new Error(); }",
            "down(5000);",
        ),
        (
            "Function.prototype.toString",
            "",
            "Function.prototype.toString.call(g);",
        ),
        (
            "a property key's lookup",
            colliding,
            "for (var n = 0; n < 4096; n++) o[names[n]];",
        ),
        (
            "a Number's digits",
            "var x = -5e-324;",
            "for (var i = 0; i < 3000; i++) x.toString(2);",
        ),
        ("BigInt arithmetic and conversions", "", "2n ** 1000000n;"),
        (
            "String's methods, the URI functions, escape and unescape",
            "",
            "'ab'.repeat(2 ** 25);",
        ),
        (
            "JSON.parse and JSON.stringify",
            "var text = '[' + '1,'.repeat(1 << 20) + '1]';",
            "JSON.parse(text);",
        ),
    ];
    cases
        .into_iter()
        .map(|(name, setup, work)| {
            let (setup, work) = match name {
                "a concatenation" => (double("s", "a"), work.to_string()),
                "ToNumber of a string" | "parseInt and parseFloat" => {
                    (double("s", " ") + " s += '1';", work.to_string())
                }
                "Function.prototype.toString" => (
                    format!("var g = function () {{ /*{}*/ }};", " ".repeat(2 << 20)),
                    work.to_string(),
                ),
                "compiling" => (String::new(), " ".repeat(20_000)),
                _ => (setup.to_string(), work.to_string()),
            };
            (name, setup, work)
        })
        .collect()
}

#[test]
fn every_long_built_in_stops_on_a_small_budget() {
    let cases = long_work();
    let names: Vec<&str> = CHARGES.iter().map(|charge| charge.work).collect();
    let covered: Vec<&str> = cases.iter().map(|(name, ..)| *name).collect();
    assert_eq!(
        names, covered,
        "a case for each charge in the table, in its order"
    );
    for (name, setup, work) in cases {
        let mut host = Host::new();
        host.run("setup.js", &setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", &work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{name}");
    }
}

#[test]
fn a_large_bigint_s_power_and_its_text_stop_on_a_small_budget() {
    for (setup, work) in [
        ("", "2n ** 1000000n;"),
        ("var big = 7n ** 20000n;", "big.toString();"),
        ("var big = 7n ** 20000n;", "big.toString(3);"),
        ("var text = String(7n ** 20000n);", "BigInt(text);"),
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}

#[test]
fn string_methods_on_long_strings_stop_on_a_small_budget() {
    let setup = "var long = 'a'.repeat(1 << 22), wide = long + '€';";
    for work in [
        "long.indexOf('b');",
        "long.lastIndexOf('b');",
        "long.includes('b');",
        "long.indexOf('a'.repeat(4096) + 'b');",
        "wide.indexOf('€x');",
        "long.concat(long);",
        "'x'.padStart(1 << 22);",
        "'x'.padEnd(1 << 22, 'yz');",
        "long.slice(1);",
        "encodeURIComponent(long);",
        "decodeURI(long);",
        "escape(long);",
        "unescape(long);",
        "String.raw({ raw: { length: 1e6 } });",
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}

#[test]
fn json_on_long_texts_and_wide_values_stops_on_a_small_budget() {
    let setup = "var text = '[' + '\"abc\",'.repeat(1 << 18) + '0]', long = 'x'.repeat(1 << 22);
        var many = []; for (var i = 0; i < 100000; i++) many.push(i);
        var keys = []; for (var k = 0; k < 2000; k++) keys.push('k' + k);
        var objects = []; for (var o = 0; o < 2000; o++) objects.push({});";
    for work in [
        "JSON.parse(text);",
        "JSON.stringify(long);",
        "JSON.stringify(many);",
        "JSON.stringify(many, null, 10);",
        "JSON.stringify(objects, keys);",
        "JSON.parse('[1,[2,[3]]]', function (k, v) { return v; }); JSON.parse(text, function (k, v) { return v; });",
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}
