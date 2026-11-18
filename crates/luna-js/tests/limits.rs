//! A runtime's limits: fuel charged by loops, calls and long built-ins, a cap on the
//! accounted size, and a stack counted in slots and in native re-entries.

use luna_js::Completion;
use luna_js::heap::Value;
use luna_js::limits::{
    BATCH, CHARGES, Fuel, FuelPool, Limits, MAX_REENTRIES, NATIVE_STACK, REENTRY_SLOTS,
    STACK_FRAMES, STACK_NAME_LENGTH, STACK_SLOTS, Terminated,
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
    // back-edge that had its unit ran too. A few units go to lookups that probed far in the
    // tables of atoms and shapes, which depend on what else the realm holds.
    let most = (10_000 - source.len() + 1) as f64;
    assert!(
        (most - 8.0..=most).contains(&counts[0]),
        "{} rounds, not just below {most}",
        counts[0]
    );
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
fn a_runtime_on_a_pool_holds_at_most_a_batch_after_a_regexp_draws_its_fuel() {
    let budget = 1_000_000;
    let pool = FuelPool::new(budget);
    let mut host = Host::with_limits(Limits {
        fuel: Fuel::Pool(pool.clone()),
        ..Limits::default()
    });
    host.run(
        "test.js",
        "/a*b/.test('a'.repeat(100)); 'ab'.replace(/b/, 'c');",
    )
    .unwrap();
    let held = budget - pool.remaining() - host.rt.fuel_used();
    assert!(held <= BATCH, "{held} units held");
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

/// The room the parse of `text` takes in all, and the most it takes at once.
fn room_of_parse(text: &str) -> (u64, u64) {
    use luna_js::syntax::{Arena, Budget, Context, Exhausted, Goal, Source, parse};
    #[derive(Default)]
    struct Counted(u64, u64);
    impl Budget for Counted {
        fn take(&mut self, bytes: usize) -> Result<(), Exhausted> {
            self.0 += bytes as u64;
            self.1 = self.1.max(bytes as u64);
            Ok(())
        }
        fn charge(&mut self, _: u64) -> Result<(), Exhausted> {
            Ok(())
        }
    }
    let source = Source::new(text).unwrap();
    let arena = Arena::new();
    let mut counted = Counted::default();
    parse(
        &arena,
        &source,
        Goal::Script,
        &Context::default(),
        &mut counted,
    )
    .unwrap();
    (counted.0, counted.1)
}

#[test]
fn a_compile_holds_only_the_room_its_arena_took() {
    let text = format!("var a = [{}];", "x => x + 1, ".repeat(50_000));
    let (taken, chunk) = room_of_parse(&text);
    // What the compile keeps: the code made, and the text it was made from.
    let mut host = Host::new();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    let code = host
        .rt
        .compile("test.js", &text, luna_js::front::Goal::Script)
        .unwrap();
    let kept = host.rt.heap.accounted() - before;
    drop(code);
    for (room, fits) in [(kept + taken + chunk, true), (kept + taken / 2, false)] {
        let mut host = Host::new();
        host.rt.collect();
        host.rt.heap.set_cap(Some(host.rt.heap.accounted() + room));
        match host
            .rt
            .compile("test.js", &text, luna_js::front::Goal::Script)
        {
            Ok(_) => assert!(fits, "compiled in {room} bytes of room, {taken} taken"),
            Err(thrown) => {
                assert!(
                    !fits,
                    "refused in {room} bytes, {taken} taken: {}",
                    host.describe(&thrown)
                );
                assert_eq!(thrown.terminated, Some(Terminated::Memory));
            }
        }
    }
}

#[test]
fn a_parse_out_of_fuel_ends_where_it_got_to() {
    // The text is charged as it is read: the fuel runs out in the middle, before the
    // syntax error at the end is reached, and all of it is spent.
    let text = format!("{} @", "x; ".repeat(10_000));
    for budget in [1_000, 20_000] {
        let mut host = with_fuel(budget);
        let compiled = host
            .rt
            .compile("test.js", &text, luna_js::front::Goal::Script);
        let Err(thrown) = compiled else {
            panic!("compiled with {budget} units")
        };
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{budget}");
        assert_eq!(host.rt.fuel_used(), budget);
    }
    // A syntax error before the fuel runs out is the error.
    let mut host = with_fuel(1_000);
    let thrown = host.rt.compile(
        "test.js",
        &format!("@ {text}"),
        luna_js::front::Goal::Script,
    );
    let Err(thrown) = thrown else {
        panic!("compiled")
    };
    assert_eq!(thrown.terminated, None);
    assert!(host.describe(&thrown).starts_with("SyntaxError"));
    assert!(host.rt.fuel_used() < 10);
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
fn names_and_symbols_that_nothing_keeps_never_run_out_of_memory() {
    let before = baseline();
    let works = [
        "var o = {}; for (var i = 0; i < 2e5; i++) o['k' + i];",
        "var o = {}; for (var i = 0; i < 2e5; i++) ('k' + i) in o;",
        "for (var i = 0; i < 2e5; i++) Symbol();",
    ];
    for work in works {
        let mut host = with_memory(before + 1024 * 1024);
        host.run("test.js", work).unwrap();
        host.rt.collect();
        assert!(host.rt.heap.accounted() < before + 16 * 1024, "{work}");
    }
}

#[test]
fn a_cap_passed_and_left_again_between_calls_leaves_the_next_call_to_run() {
    let mut host = Host::new();
    host.rt.collect();
    // Room for the compile of the next call: its arena's first step.
    let cap = host.rt.heap.accounted() + (16 << 10);
    host.rt.heap.set_cap(Some(cap));
    // The embedder makes objects past the cap, and lets go of them.
    let mut made = Vec::new();
    while !host.rt.heap.over_cap() {
        made.push(host.rt.new_object());
    }
    drop(made);
    host.run("next.js", "1;").unwrap();
}

#[test]
fn a_call_ends_out_of_memory_at_the_instruction_that_passes_the_cap() {
    let mut host = Host::new();
    host.run("setup.js", "var a;").unwrap();
    host.rt.collect();
    let cap = host.rt.heap.accounted() + 2048;
    host.rt.heap.set_cap(Some(cap));
    // One literal, which charges nothing while it is made.
    let nested = vec!["[[[[]]]]"; 5000].join(",");
    let thrown = host
        .run("work.js", &format!("a = [{nested}]; print('kept');"))
        .unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    assert_eq!(host.take_output(), "");
    assert!(host.rt.heap.accounted() <= cap);
}

/// How long a unit of fuel takes for a loop making cyclic garbage beside what `setup`
/// keeps, with `room` bytes under the cap or no cap; the least of three runs.
fn time_per_unit(setup: &str, room: Option<u64>) -> f64 {
    let work = "var t = 'q';
        for (var i = 0; i < 2000; i++) { var a = {}; var b = { a: a }; a.b = b; o[t]; }";
    (0..1)
        .map(|_| {
            let mut host = with_fuel(1 << 40);
            host.run("setup.js", setup).unwrap();
            host.rt.collect();
            // The pass's walk is owed until the next charge: paid here, not by the work.
            host.run("settle.js", "0;").unwrap();
            let cap = room.map(|room| host.rt.heap.accounted() + room);
            host.rt.heap.set_cap(cap);
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            host.run("work.js", work).unwrap();
            let units = host.rt.fuel_used() - before;
            start.elapsed().as_secs_f64() / units as f64
        })
        .fold(f64::INFINITY, f64::min)
}

/// The time a unit of fuel takes for `source`, the least of three runs.
fn time_per_unit_of_program(source: &str) -> f64 {
    (0..3)
        .map(|_| {
            let mut host = with_fuel(1 << 40);
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            host.run("work.js", source).unwrap();
            start.elapsed().as_secs_f64() / (host.rt.fuel_used() - before) as f64
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn adding_a_new_key_to_each_of_many_objects_of_one_shape_takes_a_bounded_time_a_unit() {
    // Every object leaves the empty shape by a key of its own: the shapes made from one shape
    // grow with the program, and finding one among them must not.
    let work = |n: u32| {
        format!(
            "var keep = []; for (var i = 0; i < {n}; i++) {{ var o = {{}}; o['k' + i] = 1; keep.push(o); }}"
        )
    };
    let (small, large) = (
        time_per_unit_of_program(&work(2_000)),
        time_per_unit_of_program(&work(16_000)),
    );
    println!(
        "{:.2} times as long a unit with 8 times the shapes",
        large / small
    );
    assert!(large < 2.0 * small, "{small:e} s a unit, then {large:e} s");
}

#[test]
fn deleting_from_an_object_of_many_properties_is_charged_for_them() {
    // Each deletion rebuilds the object's own list of keys: 100 deletions over 2,000 keys
    // cost a unit for each 4 keys moved, which the same loop over 20 keys does not.
    let fuel = |keys: u32| {
        let mut host = with_fuel(1 << 40);
        let setup = format!("var o = {{}}; for (var i = 0; i < {keys}; i++) o['k' + i] = i;");
        host.run("setup.js", &setup).unwrap();
        let before = host.rt.fuel_used();
        host.run(
            "work.js",
            "for (var i = 0; i < 100; i++) { delete o.k0; o.k0 = 1; }",
        )
        .unwrap();
        host.rt.fuel_used() - before
    };
    let (few, many) = (fuel(20), fuel(2_000));
    assert!(many - few >= 100 * 1_980 / 4, "{few} units, then {many}");
}

#[test]
fn near_the_cap_a_unit_of_fuel_takes_about_as_long_as_far_from_it() {
    // What a cycle pass walks, and the names a sweep after it visits: many objects, many
    // references from one array, many names.
    let kept = [
        "var o = {}; var keep = []; for (var i = 0; i < 100000; i++) keep.push({});",
        "var o = {}; var keep = []; for (var i = 0; i < 100000; i++) keep.push('k' + i);",
        "var o = {}; var keep = [];
         for (var i = 0; i < 100000; i++) { var s = 'k' + i; keep.push(s); o[s]; }",
    ];
    for setup in kept {
        // Room for the compile of the work, its arena's first step, then about 150 objects
        // of room: each cycle pass frees what a few dozen times round the loop made.
        // Near and far in turn, the least of seven each: the other tests of this file run
        // beside it, and a load changes them alike.
        let (mut near, mut far) = (f64::INFINITY, f64::INFINITY);
        for _ in 0..7 {
            near = near.min(time_per_unit(setup, Some(16 << 10)));
            far = far.min(time_per_unit(setup, None));
        }
        // Measured on an Intel Core i5-14490F (load 3.3): 0.18 to 0.20, 0.40 to 0.43 and 0.42
        // to 0.44 times as long, debug and release alike; 190 times for the array of strings
        // before passes paid for the references they trace.
        let shown = setup.lines().last().unwrap_or_default().trim();
        println!("{shown}: {:.2} times as long near the cap", near / far);
        assert!(
            near < 2.0 * far,
            "{shown}: {near:e} s a unit near the cap, {far:e} s far from it"
        );
    }
}

/// Built-ins that hold a list the script made while they call back into it, re-entered
/// until the stack is full: 256 lists at once.
const NESTED_LISTS: [&str; 12] = [
    "var props = {}; for (var i = 0; i < 200000; i++) props['k' + i] = {};
     Object.defineProperty(props, 'k0', { enumerable: true, get: function () {
         depth++; Object.defineProperties({}, props); return {}; } });
     Object.defineProperties({}, props);",
    "var src = {}; for (var i = 0; i < 200000; i++) src['k' + i] = i;
     Object.defineProperty(src, 'k0', { enumerable: true, get: function () {
         depth++; Object.assign({}, src); return 1; } });
     Object.assign({}, src);",
    "var src = {}; for (var i = 0; i < 200000; i++) src['k' + i] = i;
     Object.defineProperty(src, 'k0', { enumerable: true, get: function () {
         depth++; JSON.stringify(src); return 1; } });
     JSON.stringify(src);",
    "var list = []; for (var i = 0; i < 200000; i++) list.push('k' + i);
     var o = { get k0() { depth++; JSON.stringify(o, list); return 1; } };
     JSON.stringify(o, list);",
    "var big = []; for (var i = 0; i < 65535; i++) big.push(i);
     function f() { depth++; return f.apply(null, big); }
     f();",
    "var args = [null]; for (var i = 0; i < 65534; i++) args.push(i);
     function f() { depth++; return g(); }
     var g = Function.prototype.bind.apply(f, args);
     g();",
    "var s = 'a'.repeat(1 << 20);
     function f() { depth++; s.replaceAll('', f); return ''; }
     s.replaceAll('', f);",
    "var fake = { exec: function () { return fake.done ? null : (fake.done = true, { length: 1e7, index: 0, 0: 'a' }); } };
     function f() { depth++; fake.done = false; RegExp.prototype[Symbol.replace].call(fake, 'a', f); return ''; }
     f();",
    "var big = 'x'.repeat(1 << 16), s = 'a'.repeat(48);
     function f(m, at) { if (at === 47) { depth++; s.replace(/a/g, f); } return big; }
     s.replace(/a/g, f);",
    "var big = 'x'.repeat(1 << 16), s = 'a'.repeat(48);
     function f(m, at) { if (at === 47) { depth++; s.replaceAll('a', f); } return big; }
     s.replaceAll('a', f);",
    "var named = {}; for (var i = 0; i < 200000; i++) named['k' + i] = i;
     var keys = Object.keys(named);
     var target = new Proxy({}, { isExtensible: function () {
         depth++; Reflect.ownKeys(p); return true; } });
     var p = new Proxy(target, { ownKeys: function () { return keys; } });
     Reflect.ownKeys(p);",
    "var big = []; for (var i = 0; i < 200000; i++) big.push(i);
     function f(a, b) { depth++; big.sort(f); return 0; }
     big.sort(f);",
];

#[test]
fn the_lists_a_built_in_holds_while_it_calls_back_count_against_the_cap() {
    for script in NESTED_LISTS {
        let mut host = with_memory(baseline() + 64 * 1024 * 1024);
        let source = format!("var depth = 0; try {{ {script} }} catch (e) {{ print(e.message); }}");
        let thrown = host.run("test.js", &source).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Memory), "{script}");
        // Before they counted, the lists of all 256 fit, whatever their size.
        assert!(global_number(&mut host, "depth") < 200.0, "{script}");
    }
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
fn an_error_keeps_the_innermost_frames_of_its_stack_with_their_names_cut_short() {
    // Names of 16 Ki units, 2,000 frames deep, under a cap of 16 MiB.
    let mut host = with_memory(baseline() + 16 * 1024 * 1024);
    let name = "f".repeat(16 * 1024);
    let source = format!(
        "function {name}(depth) {{ return depth ? {name}(depth - 1) : new Error('m'); }}
         print({name}(2000).stack);"
    );
    host.run("test.js", &source).unwrap();
    let output = host.take_output();
    let lines: Vec<&str> = output.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines.len(), STACK_FRAMES);
    let cut = format!("    at {}... (test.js:", "f".repeat(STACK_NAME_LENGTH));
    assert!(
        lines[0].starts_with(&cut),
        "{}",
        &lines[0][..lines[0].len().min(300)]
    );
    assert!(lines.iter().all(|line| line.len() < STACK_NAME_LENGTH + 40));
}

#[test]
fn an_error_whose_stack_finds_no_room_ends_the_call_out_of_memory() {
    let name = "f".repeat(300);
    let setup =
        format!("function {name}(depth) {{ return depth ? {name}(depth - 1) : new Error('m'); }}");
    let mut host = Host::new();
    host.run("setup.js", &setup).unwrap();
    host.rt.collect();
    // Room for the frames, not for a stack of 64 lines of 300 characters.
    let cap = host.rt.heap.accounted() + 8 * 1024;
    host.rt.heap.set_cap(Some(cap));
    let thrown = host
        .run("work.js", &format!("{name}(100); print('after');"))
        .unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    assert_eq!(host.take_output(), "");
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

/// Scripts in which native code calls native code without end, and what each prints.
const NATIVE_RECURSIONS: [(&str, &str); 7] = [
    (
        "var o = {}; o.toString = Object.prototype.toLocaleString; o.toLocaleString();",
        "RangeError",
    ),
    (
        "var a = []; a.join = Array.prototype.toString; a.toString();",
        "RangeError",
    ),
    ("var a = [1]; a[0] = a; String(a);", "RangeError"),
    (
        "var e = new Error('m'); e.name = e; String(e);",
        "RangeError",
    ),
    (
        "var a = []; for (var i = 0; i < 1e5; i++) a = [a]; String(a);",
        "RangeError",
    ),
    (
        "var f = function () {};
         for (var i = 0; i < 1e5; i++) f = Function.prototype.call.bind(f);
         f();",
        "RangeError",
    ),
    // A chain of bound functions is walked in a loop: no stack is needed. (Each `bind`
    // makes a name longer than its target's, so the chain is kept shorter.)
    (
        "var B = function () {}; for (var i = 0; i < 1e4; i++) B = B.bind();
         print(({}) instanceof B);",
        "false",
    ),
];

#[test]
fn native_code_calling_native_code_ends_in_a_range_error_on_a_small_rust_stack() {
    for stack in [NATIVE_STACK, 2 << 20] {
        for (script, printed) in NATIVE_RECURSIONS {
            let thread = std::thread::Builder::new().stack_size(stack);
            let output = thread
                .spawn(move || {
                    let mut host = Host::new();
                    let source = format!(
                        "try {{ {script} }} catch (e) {{ print(e.constructor.name, e.message); }}"
                    );
                    host.run("test.js", &source).unwrap();
                    host.take_output()
                })
                .unwrap()
                .join()
                .unwrap();
            let expected = match printed {
                "RangeError" => "RangeError Maximum call stack size exceeded\n".to_string(),
                _ => format!("{printed}\n"),
            };
            assert_eq!(output, expected, "{script}");
        }
    }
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
            "a step of an iterator",
            "var a = []; a.length = 100000;",
            "[...a];",
        ),
        (
            "CopyDataProperties",
            "var o = {}; for (var i = 0; i < 100000; i++) o['k' + i] = i;",
            "({ ...o });",
        ),
        (
            "Promise.all, allSettled, any and race",
            "var a = []; a.length = 100000;",
            "Promise.all(a);",
        ),
        // The walk's units are owed, and the call after it pays them.
        (
            "a walk along a prototype chain",
            "var o = {}; for (var i = 0; i < 20000; i++) o = Object.create(o);",
            "o.missing; Object();",
        ),
        // A name that is no string keeps `bind` from making longer and longer ones.
        (
            "a walk along a chain of bound functions",
            "var f = function () {};
             for (var i = 0; i < 20000; i++) {
                 f = f.bind();
                 Object.defineProperty(f, 'name', { value: 0 });
             }",
            "f();",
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
        (
            "a regular expression's compile",
            "var pattern = '[a-z]'.repeat(1 << 16);",
            "new RegExp(pattern, 'i');",
        ),
        (
            "a regular expression's match",
            "var input = 'a'.repeat(40) + 'b';",
            "/(a+)+$/.exec(input);",
        ),
        (
            "String.prototype.replace and RegExp.prototype[Symbol.replace]",
            "var text = 'a'.repeat(1 << 16), template = '$&'.repeat(1 << 14);",
            "text.replace(text, template);",
        ),
        (
            "String.prototype.split and RegExp.prototype[Symbol.split]",
            "var text = 'ab'.repeat(1 << 16);",
            "text.split(/(?:)/);",
        ),
        (
            "case conversion and normalization",
            "var text = '\\u1E9B\\u0323'.repeat(1 << 18);",
            "text.normalize('NFKD');",
        ),
        (
            "Intl and the locale methods of String, Number and BigInt",
            "",
            "s.localeCompare(s + 'b');",
        ),
        (
            "Array's methods",
            "var big = []; for (var i = 0; i < 1000000; i++) big.push(i);",
            "big.indexOf(-1);",
        ),
        (
            "the methods of Map and Set, and groupBy",
            "var big = new Set(); for (var i = 0; i < 1000000; i++) big.add(i);",
            "big.union(new Set([1]));",
        ),
        (
            "a proxy's traps",
            "var keys = []; for (var i = 0; i < 1000000; i++) keys.push('k' + i);
             var p = new Proxy({}, { ownKeys: function () { return keys; } });",
            "Reflect.ownKeys(p);",
        ),
        (
            "ArrayBuffer, SharedArrayBuffer and DataView",
            "var b = new ArrayBuffer(4 << 20, { maxByteLength: 8 << 20 });",
            "b.resize(8 << 20);",
        ),
        (
            "typed arrays' methods",
            "var big = new Float64Array(1 << 20);",
            "big.map(function (x) { return x; }).indexOf(1);",
        ),
        (
            "Atomics.notify",
            "var lane = new Int32Array(new SharedArrayBuffer(4));
             for (var i = 0; i < 20000; i++) Atomics.waitAsync(lane, 0, 0);",
            "Atomics.notify(lane, 0);",
        ),
    ];
    cases
        .into_iter()
        .map(|(name, setup, work)| {
            let (setup, work) = match name {
                "a concatenation" | "Intl and the locale methods of String, Number and BigInt" => {
                    (double("s", "a"), work.to_string())
                }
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

/// The fuel `work` takes after `setup` makes a chain of `length`, compiling it aside. What
/// a call owes when it ends is charged by the next, an empty one here.
fn fuel_of(setup: &str, work: &str, length: u32) -> u64 {
    let mut host = with_fuel(1 << 40);
    let setup = setup.replace("LENGTH", &length.to_string());
    host.run("setup.js", &setup).unwrap();
    host.run("empty.js", "").unwrap();
    let before = host.rt.fuel_used();
    host.run("work.js", work).unwrap();
    host.run("empty.js", "").unwrap();
    host.rt.fuel_used() - before - work.len() as u64
}

#[test]
fn a_walk_along_a_chain_of_prototypes_or_of_bound_functions_takes_a_unit_a_step() {
    // A chain of proxies and bound functions GetFunctionRealm walks: the `prototype` the
    // outermost gives is no object.
    let proxies = "var p = function () {};
        for (var i = 0; i < LENGTH; i++) p = new Proxy(p.bind(), {});
        var top = new Proxy(p.bind(), { get: function () {} });";
    let prototypes = "var o = {}; for (var i = 0; i < LENGTH; i++) o = Object.create(o);
        var F = function () {};";
    let bound = "var f = function () {}; for (var i = 0; i < LENGTH; i++) f = f.bind();
        var o = {};";
    let cases = [
        (prototypes, "for (var k in o) {}"),
        (prototypes, "o.missing;"),
        (prototypes, "'missing' in o;"),
        (prototypes, "o.x = 1;"),
        (prototypes, "({}).isPrototypeOf(o);"),
        (prototypes, "o instanceof F;"),
        (prototypes, "Object.setPrototypeOf({}, o);"),
        (bound, "f();"),
        (bound, "new f();"),
        (bound, "o instanceof f;"),
        (proxies, "Reflect.construct(Object, [], top);"),
        (proxies, "var a = []; a.constructor = top; a.map(Math.abs);"),
    ];
    for (setup, work) in cases {
        let (short, long) = (fuel_of(setup, work, 1000), fuel_of(setup, work, 2000));
        assert!(long - short >= 1000, "{work}: {short} then {long}");
    }
}

/// Works on a chain of 200,000 prototypes, each in one call that charges nothing else
/// along the way: a function of 2,000 statements, or one call of a built-in.
fn works_on_a_long_chain() -> Vec<String> {
    let repeated = |statement: &dyn Fn(usize) -> String| {
        let body: String = (0..2000).map(statement).collect();
        format!("(function () {{ {body} }})();")
    };
    vec![
        repeated(&|_| "o.m;".to_string()),
        repeated(&|_| "'m' in o;".to_string()),
        repeated(&|n| format!("o.a{n} = 1;")),
        repeated(&|_| "typeof zz;".to_string()),
        "Object.defineProperties({}, props);".to_string(),
        "Object.assign(Object.create(o), src);".to_string(),
        "var a = []; Object.setPrototypeOf(a, o); Array.prototype.push.apply(a, big);".to_string(),
    ]
}

#[test]
fn a_run_with_little_fuel_left_ends_in_about_the_time_that_fuel_buys() {
    let setup = "
        var o = {}; for (var i = 0; i < 200000; i++) o = Object.create(o);
        var big = []; for (var i = 0; i < 2000; i++) big.push(i);
        var src = {}; for (var i = 0; i < 2000; i++) src['k' + i] = i;
        var props = {}; for (var i = 0; i < 300; i++) props['p' + i] = o;
        Object.setPrototypeOf(globalThis, o);";
    let mut host = Host::new();
    host.run("setup.js", setup).unwrap();
    for work in works_on_a_long_chain() {
        host.rt.refuel(30_000 + work.len() as u64);
        let started = std::time::Instant::now();
        let thrown = host.run("work.js", &work).unwrap_err();
        let took = started.elapsed();
        let shown = &work[..work.len().min(60)];
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{shown}");
        // 30,000 units take about 3 ms here (Intel Core i5-14490F), and took 4 to 66 s
        // before each step of a walk was charged when it was taken.
        assert!(took.as_secs_f64() < 0.5, "{shown}: {took:?}");
    }
}

#[test]
fn names_that_differ_in_their_last_character_are_found_in_a_few_probes() {
    // 8,000 globals named by consecutive code points, as test262's identifier tests have.
    let source: String = (0..8000)
        .map(|n| format!("var {};\n", char::from_u32(0x4E00 + n).unwrap()))
        .collect();
    let mut host = with_fuel(1 << 40);
    host.run("names.js", &source).unwrap();
    host.run("empty.js", "").unwrap();
    // A few units a name: 445,627 were charged before the table mixed the bits of a hash,
    // and 37,905,796 for test262's names of Unicode 10.
    let used = host.rt.fuel_used() - source.len() as u64;
    assert!(used < 8000 * 20, "{used}");
}

/// How long a unit of fuel takes for `work` after `setup`, with `P` a string of `length`
/// code units; the least of three runs.
fn time_per_unit_with(setup: &str, work: &str, length: u32) -> f64 {
    let setup = format!("var P = 'x'; while (P.length < {length}) P = P + P;\n{setup}");
    (0..3)
        .map(|_| {
            let mut host = with_fuel(1 << 40);
            host.run("setup.js", &setup).unwrap();
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            host.run("work.js", work).unwrap();
            host.run("empty.js", "").unwrap();
            let units = host.rt.fuel_used() - before;
            start.elapsed().as_secs_f64() / units as f64
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_long_string_costs_a_unit_for_each_64_code_units_it_compares() {
    // Pairs of code units whose hashes are equal: names made of them collide on all 32
    // bits of the table's hash.
    let colliding = "var A = 'a\\u0200', B = 'b\\u00f9';
        var names = [P + A + A + A, P + A + A + B, P + A + B + A, P + A + B + B, P + B + A + A];
        var o = {}; for (var i = 0; i < names.length; i++) o[names[i]] = i;
        var last = names[4], other = P + B + A + A, same = P + 'y', also = P + 'y';";
    let works = [
        // The lookup of a name past four that collide with it, and of one equal to a
        // name of the table but not the same string.
        "for (var i = 0; i < 200; i++) o[last];",
        "for (var i = 0; i < 200; i++) o[other];",
        // Comparisons of equal strings that are not the same string.
        "for (var i = 0; i < 200; i++) same === also;",
        "for (var i = 0; i < 200; i++) same < also;",
        "for (var i = 0; i < 200; i++) switch (same) { case also: break; }",
    ];
    let mut slower = Vec::new();
    for work in works {
        let short = time_per_unit_with(colliding, work, 1);
        let long = time_per_unit_with(colliding, work, 1 << 21);
        println!("{work}: {:.2} times as long a unit", long / short);
        // A unit buys about as much time for names of 2 Mi code units as for names of 4.
        if long >= 4.0 * short {
            slower.push(format!("{work}: {long:e} s a unit against {short:e} s"));
        }
    }
    assert!(slower.is_empty(), "{slower:#?}");
}

#[test]
fn a_bound_function_passes_at_most_65535_arguments_in_all() {
    let mut host = Host::new();
    let source = "
        var args = [null]; for (var i = 0; i < 40000; i++) args.push(i);
        var f = function () { return arguments.length; };
        var g = Function.prototype.bind.apply(f, args);
        args.length = 25536;
        print(Function.prototype.bind.apply(g, args)());
        args.push(0);
        var h = Function.prototype.bind.apply(g, args);
        try { h(); } catch (e) { print(e.constructor.name, e.message); }
        try { new h(); } catch (e) { print(e.constructor.name, e.message); }";
    host.run("test.js", source).unwrap();
    let too_many = "RangeError too many arguments in a function call";
    assert_eq!(
        host.take_output(),
        format!("65535\n{too_many}\n{too_many}\n")
    );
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

/// Walks whose steps no other charge pays: the keys an `ownKeys` trap gives before one it
/// gave already (20,000 names that exist, whose lookups cost about a tenth of a unit each),
/// the holes of a table before its first entry, a chain of proxies, the cells of a token,
/// the cells of a cleanup whose callback throws, a key compared or grouped by its content, the positions a clear empties
/// while a walk keeps them.
const UNPAID_STEPS: &[(&str, &str)] = &[
    (
        "var named = {}; for (var i = 0; i < 20000; i++) named['k' + i] = i;
         var keys = Object.keys(named); keys.push('k0');
         var p = new Proxy({}, { ownKeys: function () { return keys; } });",
        "try { Reflect.ownKeys(p); } catch (e) {}",
    ),
    (
        "var m = new Map(); for (var i = 0; i < 200000; i++) m.set(i, i);
         for (var i = 0; i < 100000; i++) m.delete(i);",
        "try { m.forEach(function () { throw 0; }); } catch (e) {}",
    ),
    (
        "var m = new Map(); for (var i = 0; i < 200000; i++) m.set(i, i);
         for (var i = 0; i < 100000; i++) m.delete(i);",
        "m.keys().next();",
    ),
    (
        "var s = new Set(); for (var i = 0; i < 200000; i++) s.add(i);
         for (var i = 0; i < 100000; i++) s.delete(i);",
        "try { s.isSubsetOf({ size: Infinity, has: function () { throw 0; }, keys: function () {} }); }
         catch (e) {}",
    ),
    (
        "var p = []; for (var i = 0; i < 100000; i++) p = new Proxy(p, {});",
        "Array.isArray(p);",
    ),
    (
        "var r = new FinalizationRegistry(function () {}), t = {}, keep = [];
         for (var i = 0; i < 200000; i++) { var o = {}; keep.push(o); r.register(o, 0, t); }",
        "r.unregister(t);",
    ),
    (
        "var r = new FinalizationRegistry(function () { throw 0; }), keep = [];
         for (var i = 0; i < 200000; i++) { var o = {}; keep.push(o); r.register(o, 0); }",
        "keep = null;",
    ),
    (
        "var a = 'x'.repeat(1 << 22), b = 'x'.repeat(1 << 22), m = new Map([[a, 1]]);",
        "m.get(b);",
    ),
    (
        "var big = 'x'.repeat(1 << 22), list = []; for (var i = 0; i < 100; i++) list.push(i);",
        "try { Map.groupBy(list, function (v, i) { if (i === 99) throw 0; return big; }); }
         catch (e) {}",
    ),
    (
        "var m = new Map(); for (var i = 0; i < 100000; i++) m.set(i, i);",
        "try { m.forEach(function () { for (var j = 0; j < 1000; j++) m.clear(); throw 0; }); }
         catch (e) {}",
    ),
    // Each walk of buffers and typed arrays alone: their bytes filled, reversed, copied,
    // allocated or copied a byte at a time, and their elements converted, sorted (by the
    // default order, and by a native comparator, whose calls cost nothing more), searched,
    // copied into a new array, read from an array-like or walked with a native callback.
    // (A callback's or comparator's call is charged as a call besides.)
    ("var u = new Uint8Array(1 << 20);", "u.fill(1);"),
    ("var u = new Uint8Array(1 << 20);", "u.reverse();"),
    ("var u = new Uint8Array(1 << 20), v = new Uint8Array(1 << 20);", "v.set(u);"),
    ("", "new ArrayBuffer(1 << 20);"),
    ("var u = new Uint8Array(1 << 18), f = new Float32Array(1 << 18);", "f.set(u);"),
    ("var u = new Uint8Array(2048);", "u.sort();"),
    ("var u = new Uint8Array(2048);", "u.sort(Math.min);"),
    ("var u = new Uint8Array(1 << 18);", "u.indexOf(1);"),
    ("var u = new Uint8Array(1 << 18);", "u.includes(1);"),
    ("var u = new Uint8Array(1 << 18);", "u.lastIndexOf(1);"),
    ("var u = new Uint8Array(1 << 18);", "u.with(0, 1);"),
    ("var u = new Uint8Array(1 << 18);", "u.toReversed();"),
    // An array-like whose elements are its own, so reading one walks no prototype.
    ("var like = { length: 1 << 18 }; for (var i = 0; i < 1 << 18; i++) like[i] = 0;", "new Uint8Array(like);"),
    (
        "var u = new Uint8Array(1 << 18), like = { length: 1 << 18 };
         for (var i = 0; i < 1 << 18; i++) like[i] = 0;",
        "u.set(like);",
    ),
    ("var like = { length: 1 << 18 }; for (var i = 0; i < 1 << 18; i++) like[i] = 0;", "Uint8Array.from(like);"),
    ("var u = new Uint8Array(1 << 18);", "u.forEach(Math.abs);"),
    ("var u = new Uint8Array(1 << 18);", "u.reduce(Math.max);"),
    (
        "var s = new Uint8Array(1 << 20), c = {};
         c[Symbol.species] = function (n) { return new Uint8Array(s.buffer, 1, n); };
         s.constructor = c;",
        "s.slice(0, (1 << 20) - 1);",
    ),
];

#[test]
fn every_step_no_other_charge_pays_stops_on_a_small_budget() {
    for (setup, work) in UNPAID_STEPS {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}

#[test]
fn a_sort_charges_each_comparison() {
    // A sorted array of 65,536 Numbers: about n log n = 1 million comparisons, each a unit,
    // where reading and writing the elements back take two units an element.
    let mut host = with_fuel(1 << 40);
    host.run(
        "setup.js",
        "var big = []; for (var i = 0; i < 65536; i++) big.push(i);",
    )
    .unwrap();
    let before = host.rt.fuel_used();
    host.run("work.js", "big.sort();").unwrap();
    let used = host.rt.fuel_used() - before;
    assert!(used > 16 * 65536 / 2, "{used}");
}

#[test]
fn what_churns_through_a_table_its_iterators_a_holder_list_or_a_registry_stays_small() {
    // Each runs out of its 4 million units of fuel under a cap of 4 MiB: what it leaves
    // behind is taken out as it goes.
    for script in [
        "var m = new Map(); for (var i = 0; ; i++) { m.set(i, i); m.delete(i); }",
        "var m = new Map([[1, 1]]); for (;;) m.keys();",
        "var k = {}; for (;;) new WeakRef(k);",
        "var r = new FinalizationRegistry(function () {}), k = {}, t = {};
         for (;;) { r.register(k, 0, t); r.unregister(t); }",
        "var wm = new WeakMap(); for (;;) wm.set({}, [1, 2, 3, 4, 5, 6, 7, 8]);",
        "var wm = new WeakMap(), k = {}; for (;;) { wm.set(k, 1); wm.delete(k); }",
    ] {
        let mut host = Host::with_limits(Limits {
            fuel: Fuel::Units(4_000_000),
            memory: Some(baseline() + 4 * 1024 * 1024),
            ..Limits::default()
        });
        let thrown = host.run("test.js", script).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{script}");
    }
}

#[test]
fn what_a_job_keeps_and_the_arrays_flat_is_inside_count_against_the_cap() {
    // 100,000 objects kept by `deref`, four values' room each, and arrays 300,000 deep,
    // four values' room a level: each passes a cap of 2 MiB over what the setup left.
    for (setup, work) in [
        (
            "var objects = [], refs = [];
             for (var i = 0; i < 100000; i++) { var o = {}; objects.push(o); refs.push(new WeakRef(o)); }",
            "for (var i = 0; i < refs.length; i++) refs[i].deref();",
        ),
        (
            "var deep = []; for (var i = 0; i < 300000; i++) deep = [deep];",
            "deep.flat(Infinity);",
        ),
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.collect();
        let cap = host.rt.heap.accounted() + 2 * 1024 * 1024;
        host.rt.heap.set_cap(Some(cap));
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Memory), "{work}");
    }
}

#[test]
fn the_values_a_rest_element_collects_while_its_iterator_runs_count_against_the_cap() {
    // Each iterator, at its 20,000th value, is the source of another rest element: 256
    // lists at once until the stack is full, unless they count.
    let script = "
        function make() {
            var n = 0;
            return { [Symbol.iterator]: function () { return this; },
                     next: function () {
                         if (++n === 20000) { depth++; var [...rest] = make(); }
                         return { value: n, done: n > 20000 };
                     } };
        }
        var [...rest] = make();";
    let mut host = with_memory(baseline() + 2 * 1024 * 1024);
    let source = format!("var depth = 0; try {{ {script} }} catch (e) {{ print(e.message); }}");
    let thrown = host.run("test.js", &source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    assert!(global_number(&mut host, "depth") < 200.0);
}

#[test]
fn a_large_bigint_s_power_and_its_text_stop_on_a_small_budget() {
    for (setup, work) in [
        ("", "2n ** 1000000n;"),
        ("var big = 7n ** 100000n;", "big.toString();"),
        ("var big = 7n ** 100000n;", "big.toString(3);"),
        ("var text = String(7n ** 100000n);", "BigInt(text);"),
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}

#[test]
fn array_methods_on_long_arrays_stop_on_a_small_budget() {
    // A dense array, an array with holes and an array-like of a million elements; a sort of
    // ten thousand, which compares about 130,000 times.
    let setup = "var big = []; for (var i = 0; i < 1000000; i++) big.push(i);
        var holey = big.slice(); holey[2000000] = 1; var like = { length: 1000000 };
        var some = big.slice(0, 10000).reverse(); var nested = [big, [big]];
        function id(x) { return x; }";
    for work in [
        "big.indexOf(-1);",
        "big.lastIndexOf(-1);",
        "big.includes(-1);",
        "Array.prototype.indexOf.call(like, -1);",
        "holey.indexOf(-1);",
        "big.slice();",
        "big.concat(big);",
        "big.splice(0, 1);",
        "big.reverse();",
        "big.fill(0);",
        "big.copyWithin(0, 1);",
        "big.toReversed();",
        "big.toSpliced(0, 1);",
        "big.with(0, 1);",
        "big.toSorted();",
        "big.shift();",
        "big.unshift(0);",
        "big.flat();",
        "nested.flat(Infinity);",
        "Array.from(big);",
        "Array.from(like);",
        "Array.of.apply(null, big.slice(0, 60000));",
        "Array.prototype.fill.call(like, 0);",
        "Array.prototype.reverse.call(like);",
        "Array.prototype.lastIndexOf.call(like, 1);",
        "some.sort();",
        "some.sort(function (a, b) { return a - b; });",
        "like.length = 1e9; Array.prototype.includes.call(like, 1);",
        "new Array(4294967295).join();",
        "holey.length = 0;",
    ] {
        let mut host = Host::new();
        host.run("setup.js", setup).unwrap();
        host.rt.refuel(10_000);
        let thrown = host.run("work.js", work).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Fuel), "{work}");
    }
}

#[test]
fn iterator_helpers_over_endless_iterators_stop_on_a_small_budget() {
    // An endless iterator of native steps: no call of a script's function charges for it.
    let setup = "var endless = [0].values(); endless.next = function () { return { value: 1, done: false }; };
        var native = Iterator.from({ next: Array.prototype.at.bind([{ value: 1, done: false }], 0) });
        function no() { return false; }";
    for work in [
        "native.toArray();",
        "native.reduce(Math.max);",
        "native.forEach(Math.abs);",
        "native.some(Number.isNaN);",
        "native.every(Boolean);",
        "native.find(Number.isNaN);",
        "native.drop(Infinity).next();",
        "native.filter(Number.isNaN).next();",
        "native.flatMap(Array.of.bind(null)).toArray();",
        "endless.map(no).toArray();",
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

#[test]
fn a_long_property_list_finds_its_repeated_keys_in_time_linear_in_its_length() {
    let mut host = Host::new();
    let setup = "var list = []; for (var i = 0; i < 200000; i++) list.push('k' + i);";
    host.run("setup.js", setup).unwrap();
    // The cycle passes the keys' strings bring on walk the list: a unit a cell.
    host.rt.refuel(4_000_000);
    let started = std::time::Instant::now();
    host.run("work.js", "JSON.stringify({}, list);").unwrap();
    let took = started.elapsed();
    // The 200,000 keys take 30 to 90 ms in a debug build here (Intel Core i5-14490F, load
    // 8 to 15), and took 5.9 s while each key was compared with every key before it.
    assert!(took.as_secs_f64() < 0.5, "{took:?}");
}

#[test]
fn an_error_message_names_a_long_bigint_or_string_without_writing_it_out() {
    let mut host = Host::new();
    let setup = "var big = (1n << 1048000n) - 1n, long = 'a'.repeat(1 << 26);";
    host.run("setup.js", setup).unwrap();
    for work in ["null[big];", "null[long];", "undefined[big] = 1;"] {
        host.rt.refuel(10_000);
        let started = std::time::Instant::now();
        let source = format!("try {{ {work} }} catch (e) {{ print(e.message.length); }}");
        host.run("work.js", &source).unwrap();
        let took = started.elapsed();
        let length: usize = host.take_output().trim().parse().unwrap();
        assert!(length < 200, "{work}: a message of {length}");
        // Writing out the BigInt took 0.7 s on 213 units in a debug build here (Intel Core
        // i5-14490F), and the string held four times its size again in the host's memory.
        assert!(took.as_secs_f64() < 0.1, "{work}: {took:?}");
    }
}

#[test]
fn an_error_message_shows_a_symbol_by_its_description_and_a_long_key_cut_short() {
    let mut host = Host::new();
    let source = r#"
        var long = 'k'.repeat(100), pair = 'a' + '\ud83d\ude00'.repeat(100);
        function message(f) { try { f(); } catch (e) { return e.message; } }
        print(message(function () { BigInt(Symbol('d')); }));
        print(message(function () { null[Symbol('d')]; }));
        print(message(function () { null[Symbol()]; }));
        print(message(function () { null[Symbol(long)]; }));
        print(message(function () { var o; o[long]; }));
        print(message(function () { var o; o.LONG; }));
        print(message(function () { var o; o.LONG = 1; }));
        print(message(function () { undefined[pair]; }).length);
    "#;
    host.run("test.js", &source.replace("LONG", &"k".repeat(100)))
        .unwrap();
    let cut = format!("{}...", "k".repeat(64));
    let expected = format!(
        "cannot convert Symbol(d) to a BigInt
cannot read property Symbol(d) of null
cannot read property Symbol() of null
cannot read property Symbol({cut}) of null
cannot read property \"{}\"... of undefined
cannot read property '{cut}' of undefined
cannot set property '{cut}' of undefined
",
        "k".repeat(64)
    );
    let output = host.take_output();
    let (lines, last) = output.trim_end().rsplit_once('\n').unwrap();
    assert_eq!(format!("{lines}\n"), expected);
    // A pair of surrogates is kept whole or left out: 'a' and 31 pairs.
    let length: usize = last.parse().unwrap();
    assert!(length < 120, "{length}");
}

/// The time a unit of fuel takes for `work` done 2,000 times in a loop; the least of three
/// runs.
fn time_per_unit_of(work: &str) -> f64 {
    time_per_unit_after("", work)
}

/// [`time_per_unit_of`] after `setup` ran.
fn time_per_unit_after(setup: &str, work: &str) -> f64 {
    let source = format!("var x; for (var i = 0; i < 2000; i++) x = {work};");
    (0..3)
        .map(|_| {
            let mut host = with_fuel(1 << 40);
            host.run("setup.js", setup).unwrap();
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            host.run("work.js", &source).unwrap();
            let units = host.rt.fuel_used() - before;
            start.elapsed().as_secs_f64() / units as f64
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_unit_of_fuel_spent_writing_a_number_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    for work in [
        "String(5e-324)",
        "String(1.5e-323)",
        "String(1.7976931348623157e308)",
        "'' + 2.2250738585072014e-308",
        "(1.5e-323).toString(3)",
        "(5e-324).toString(7)",
        "(1.7976931348623157e308).toString(36)",
        "(1.5e-323).toExponential()",
        "(1.5e-323).toPrecision(100)",
        "(1.7976931348623157e308).toPrecision(100)",
        "(1e20 + 1).toFixed(100)",
        "JSON.stringify(5e-324)",
        "({})[5e-324]",
    ] {
        let unit = time_per_unit_of(work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        // Measured in a debug build on an Intel Core i5-14490F (load 10 to 12): 0.24 to 1.2
        // times as long; 22 times for the text of 5e-324 before the work was charged.
        assert!(
            unit < 4.0 * plain,
            "{work}: {unit:e} s a unit, {plain:e} s for a loop's"
        );
    }
}

#[test]
fn a_unit_of_fuel_spent_on_case_or_normalization_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    // Sigmas between case-ignorable letters look up two properties for each character.
    let setup = "var greek = ('A\\u03A3\\u0345\\u00AD.\\u03A3').repeat(400), wide = '\\uFDFA\\u1E9B\\u0323\\uAC01'.repeat(400), arabic = '\\uFDFA'.repeat(400);";
    for work in [
        "greek.toLowerCase()",
        "greek.toUpperCase()",
        "wide.toLowerCase()",
        "greek.toLocaleUpperCase('el')",
        "wide.toLocaleLowerCase('tr')",
        "wide.normalize('NFC')",
        "wide.normalize('NFD')",
        "wide.normalize('NFKC')",
        "wide.normalize('NFKD')",
        "arabic.normalize('NFKC')",
        "arabic.normalize('NFKD')",
    ] {
        let unit = time_per_unit_after(setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        assert!(
            unit < 4.0 * plain,
            "{work}: {unit:e} s a unit, {plain:e} s for a loop's"
        );
    }
}

#[test]
fn a_unit_of_fuel_spent_on_regular_expressions_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    let setup = "var text = 'ab'.repeat(50), wide = '\\u20ac'.repeat(100), pattern = '[a-z\\u0100-\\u017f]'.repeat(20), template = '$&$1$<n>$$'.repeat(4), emoji = /\\p{RGI_Emoji}/v, all = '$&'.repeat(64);";
    for work in [
        "new RegExp(pattern, 'i')",
        "new RegExp('\\\\p{RGI_Emoji}', 'v')",
        "new RegExp('\\\\p{RGI_Emoji}', 'vi')",
        "emoji.exec(text)",
        "/(a|b)*c/.exec(text)",
        "/b(?=a)|x/g[Symbol.match](text)",
        "text.replace(/(?<n>a)/g, template)",
        "text.replace(/.+/, all)",
        "text.replace(/a/g, function (m) { return m; })",
        "text.replaceAll('a', template)",
        "text.split(/(?:)/)",
        "text.split(/(b)/)",
        "wide.split('')",
        "text.search(/c/)",
        "RegExp.escape(wide)",
    ] {
        let unit = time_per_unit_after(setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        assert!(
            unit < 4.0 * plain,
            "{work}: {unit:e} s a unit, {plain:e} s for a loop's"
        );
    }
}

#[test]
fn a_search_for_a_property_of_strings_costs_about_what_one_for_a_property_does() {
    let cost = |host: &mut Host, work: &str| {
        let before = host.rt.fuel_used();
        let done = host
            .run("work.js", work)
            .map(drop)
            .map_err(|thrown| thrown.terminated);
        (done, host.rt.fuel_used() - before)
    };
    let mut host = Host::new();
    let setup = "var s = 'x'.repeat(40000) + '\\u{1F468}\\u200D\\u{1F469}',
        emoji = /\\p{RGI_Emoji}/v, plain = /\\p{Emoji}/u;";
    host.run("setup.js", setup).unwrap();
    let (done, plain) = cost(&mut host, "plain.test(s);");
    assert_eq!(done, Ok(()));
    // Within a few times as much, or the search stops.
    host.rt.refuel(4 * plain);
    let (done, emoji) = cost(&mut host, "emoji.test(s);");
    println!("{emoji} units where a property takes {plain}");
    assert_eq!(done, Ok(()), "{emoji} units where a property takes {plain}");
}

#[test]
fn a_unit_of_fuel_spent_on_a_large_bigint_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    // `b` is `a` in a cell of its own: comparing them reads every limb.
    let setup = "var a = (1n << 1048000n) + 1n, b = (1n << 1048000n) + 1n, c = -a;
        var m = (1n << 16000n) + 1n, text = String(7n ** 5000n);";
    let mut slow = Vec::new();
    for work in [
        "a ** 0n",
        "c ** 1n",
        "a === b",
        "a == b",
        "a !== b",
        "Object.is(a, b)",
        "Number(a)",
        "Number(c)",
        "a < b",
        "a < 1.5",
        "a == 1.5",
        "m * m",
        "m ** 3n",
        "a / 3n",
        "a % b",
        "a + b",
        "a << 1n",
        "-a",
        "BigInt.asUintN(1048000, c)",
        "String(m)",
        "m.toString(3)",
        "BigInt(text)",
        "m == text",
    ] {
        let unit = time_per_unit_after(setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        // Measured in a debug build on an Intel Core i5-14490F (load 10 to 12): 0.03 to 1.9
        // times as long; 8.9 times for a ** 0n, 5.6 for Number(c) and 4.7 for a === b
        // before their limbs were charged.
        if unit >= 4.0 * plain {
            slow.push(format!("{work}: {:.1} times", unit / plain));
        }
    }
    assert!(slow.is_empty(), "{slow:#?}");
}

#[test]
fn a_long_bigint_literal_as_a_property_key_is_paid_for_by_the_program() {
    let digits = "9".repeat(300_000);
    for source in [format!("({{ {digits}n: 1 }});"), format!("{digits}n;")] {
        // Room for the text, not for reading its digits and writing them out again.
        let mut host = with_fuel(1_000_000);
        let thrown = host.run("work.js", &source).unwrap_err();
        assert_eq!(
            thrown.terminated,
            Some(Terminated::Fuel),
            "{}",
            &source[..20]
        );
    }
}

#[test]
fn a_unit_of_fuel_spent_parsing_json_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    let setup = "var objects = '[' + '{},'.repeat(200) + '{}]',
        arrays = '[' + '[],'.repeat(200) + '[]]',
        repeated = '{' + '\"a\":0,'.repeat(200) + '\"a\":0}',
        numbers = '[' + '0,'.repeat(200) + '0]';";
    let mut slow = Vec::new();
    for work in [
        "JSON.parse(objects)",
        "JSON.parse(arrays)",
        "JSON.parse(repeated)",
        "JSON.parse(numbers)",
    ] {
        let unit = time_per_unit_after(setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        // Measured in a debug build on an Intel Core i5-14490F (load 10 to 12): 0.13 to
        // 0.28 times as long; 3 to 4.1 times before each value and member was charged.
        if unit >= 4.0 * plain {
            slow.push(format!("{work}: {:.1} times", unit / plain));
        }
    }
    assert!(slow.is_empty(), "{slow:#?}");
}

#[test]
fn reading_a_number_from_a_long_text_is_charged_per_64_code_units() {
    // 6 Mi digits are 98,304 units of 64: they fit a budget of 200,000.
    let mut host = Host::new();
    host.run("setup.js", "var s = '1'.repeat(6 << 20);")
        .unwrap();
    for work in [
        "(1).toString(s);",
        "Number(s);",
        "parseInt(s);",
        "parseFloat(s);",
    ] {
        host.rt.refuel(200_000);
        let ended = host.run("work.js", work);
        let thrown = ended.err().map(|thrown| thrown.terminated);
        // toString's radix of 1.1e6291455 is a RangeError.
        assert!(matches!(thrown, None | Some(None)), "{work}: {thrown:?}");
    }
}

#[test]
fn a_compile_that_owes_more_than_the_fuel_left_stops_out_of_fuel() {
    // Three keys of 262,140 hex digits: reading and writing each costs about 2.1 million
    // units, past what is left after the source's own.
    let key = format!("0x{}n", "f".repeat(262_140));
    let source =
        format!("function f() {{ return [{{ {key}: 1 }}, {{ {key}: 2 }}, {{ {key}: 3 }}]; }}");
    let mut host = with_fuel(source.len() as u64 + 100_000);
    let started = std::time::Instant::now();
    let thrown = host.run("keys.js", &source).unwrap_err();
    let took = started.elapsed();
    assert_eq!(thrown.terminated, Some(Terminated::Fuel));
    // Stopped before the first key is read; all three were read and written, 2.4 s in a
    // debug build here (Intel Core i5-14490F), before the fuel was checked.
    assert!(took.as_secs_f64() < 0.5, "{took:?}");
}

#[test]
fn a_spread_call_takes_at_most_as_many_arguments_as_apply() {
    let mut host = Host::new();
    let source = "var at = []; at.length = 65535; var over = []; over.length = 65536;
        function count() { return arguments.length; }
        print(Object.is(...at), count(...at), new Array(...at).length);
        for (var call of [() => Object.is(...over), () => count(...over), () => new Array(...over),
                          () => Math.max.apply(null, over)]) {
            try { call(); print('called'); } catch (error) { print(error.constructor.name); }
        }";
    host.run("test.js", source).unwrap();
    assert_eq!(
        host.take_output(),
        "true 65535 65535\nRangeError\nRangeError\nRangeError\nRangeError\n"
    );
}

#[test]
fn a_spread_call_s_list_of_arguments_takes_room_under_the_cap() {
    // The compiler's array of 65,535 arguments is 512 KiB, and so is the list copied from it.
    for (room, ended) in [(768, Some(Terminated::Memory)), (2048, None)] {
        let mut host = Host::new();
        host.run("setup.js", "var at = []; at.length = 65535;")
            .unwrap();
        host.rt.collect();
        let cap = host.rt.heap.accounted() + room * 1024;
        host.rt.heap.set_cap(Some(cap));
        let result = host.run("work.js", "Object.is(...at);");
        assert_eq!(
            result.err().and_then(|thrown| thrown.terminated),
            ended,
            "{room} KiB"
        );
    }
}

#[test]
fn a_realm_keeps_a_tagged_template_s_object_only_while_its_script_lives() {
    let mut host = Host::new();
    host.run("setup.js", "function tag(strings) { return strings; }")
        .unwrap();
    let mut accounted = Vec::new();
    for round in 0..2 {
        for script in 0..1000 {
            let source = format!("tag`round {round} script {script} ${{1}}`;");
            host.run("tagged.js", &source).unwrap();
        }
        host.rt.collect();
        accounted.push(host.rt.heap.accounted());
    }
    // A script, its code and its template object are more than 400 bytes.
    assert!(accounted[1] < accounted[0] + 100_000, "{accounted:?}");
    // While its function lives, a site gives the same object each time it runs.
    let source = "function site() { return tag`kept`; } var first = site();
        for (var i = 0; i < 2000; i++) tag`gone ${i}`;
        print(first === site());";
    host.run("site.js", source).unwrap();
    assert_eq!(host.take_output(), "true\n");
}

#[test]
fn a_long_array_shrinks_and_is_copied_as_a_fast_array_under_a_cap_it_fits() {
    // 1,500,000 elements are 12 MB as a fast array and 72 MB as ordinary properties.
    let setup = "var a = []; for (var i = 0; i < 1500000; i++) a.push(i);";
    let mut failed = Vec::new();
    for work in [
        "a.pop();",
        "a.shift();",
        "a.splice(0, 1);",
        "a.splice(1499990, 10);",
        "a.length = 10;",
        "a.length = 2000000; a[1500000] = 1;",
        "a.slice(1);",
        "a.map(function (v) { return v; });",
        "a.filter(function (v) { return true; });",
        "a.toReversed();",
        "a.with(0, 1);",
        "a.toSpliced(0, 1);",
        "a.concat([1]);",
        "Array.from({ length: 1500000 });",
        "Array.of.apply(null, a.slice(0, 60000));",
        "new Array(1500000).fill(0);",
    ] {
        let mut host = with_memory(baseline() + 64 * 1024 * 1024);
        host.run("setup.js", setup).unwrap();
        if let Err(thrown) = host.run("work.js", work) {
            failed.push(format!("{work}: {:?}", thrown.terminated));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn popping_an_array_empty_takes_fuel_linear_in_its_length() {
    let setup = "var a = []; for (var i = 0; i < LENGTH; i++) a.push(i);";
    for work in ["while (a.length) a.pop();", "while (a.length) a.length--;"] {
        let (short, long) = (fuel_of(setup, work, 10_000), fuel_of(setup, work, 40_000));
        assert!(long < 5 * short, "{work}: {short} and {long}");
    }
}

/// Setups and works of the collections, weak references and registries whose cost could
/// grow with what a script built before, each a unit of fuel's worth of time or less.
const COLLECTION_WORKS: &[(&str, &str)] = &[
    // A registry of 100,000 live cells, a target of it dying in each of 2,000 jobs, each
    // job's cleanup before the next: 370 times before the cleanup found its cells.
    (
        "var r = new FinalizationRegistry(function () {}), keep = [], n = 0;
         for (var i = 0; i < 100000; i++) { var o = {}; keep.push(o); r.register(o, i); }
         function step() { if (n++ < 2000) { r.register({}, 0); Promise.resolve().then(step); } }",
        "i === 0 ? step() : 0",
    ),
    // 16,384 keys whose hashes, official QuickJS's, are all equal: 119 times for 32,768
    // before the table hashed what a key holds with a key of its own.
    (
        "var A = 'a\\u0200', B = 'b\\u00f9', ks = [''];
         for (var d = 0; d < 14; d++) { var n = []; for (var j = 0; j < ks.length; j++) { n.push(ks[j] + A); n.push(ks[j] + B); } ks = n; }
         var s = new Set(ks);",
        "s.has(ks[i])",
    ),
    // A key of 4 Mi code units found through an equal string that is not the same: 55
    // times before comparing it was charged.
    (
        "var a = 'x'.repeat(1 << 22), b = 'x'.repeat(1 << 22), m = new Map([[a, 1]]);",
        "m.get(b)",
    ),
    // A BigInt of 1,048,000 bits: 18 times before its limbs were read in place.
    (
        "var b = (1n << 1048000n) + 7n, s = new Set([b]);",
        "s.has(b)",
    ),
    // A map with 100,000 open iterators: 123 times for a new one and 63 times for a set
    // and a delete before the list of them was pruned only as it doubled.
    (
        "var m = new Map([[1, 1]]), its = []; for (var i = 0; i < 100000; i++) its.push(m.keys());",
        "m.keys()",
    ),
    (
        "var m = new Map([[1, 1]]), its = []; for (var i = 0; i < 100000; i++) its.push(m.keys());",
        "(m.set(i + 10, 1), m.delete(i + 10))",
    ),
    // 30,000 weak references to one object: 27 times for one more before the list of
    // them was pruned only as it doubled.
    (
        "var k = {}, ws = []; for (var i = 0; i < 30000; i++) ws.push(new WeakRef(k));",
        "new WeakRef(k)",
    ),
];

#[test]
fn a_unit_of_fuel_spent_on_collections_and_weak_references_takes_about_as_long_as_a_loop_s() {
    let plain = time_per_unit_of("i + 1");
    let mut slower = Vec::new();
    for (setup, work) in COLLECTION_WORKS {
        let unit = time_per_unit_after(setup, work);
        println!("{work}: {:.2} times a loop's", unit / plain);
        // Measured on the build machine, an AMD Ryzen 9 9950X: see each case.
        if unit >= 4.0 * plain {
            slower.push(format!("{work}: {:.1} times a loop's unit", unit / plain));
        }
    }
    assert!(slower.is_empty(), "{slower:#?}");
}

#[test]
fn an_own_keys_trap_s_declared_length_takes_no_room_before_its_keys_are_read() {
    let mut host = with_memory(baseline() + 16 * 1024 * 1024);
    let source =
        "var p = new Proxy({}, { ownKeys: function () { return { length: 2 ** 32 - 1 }; } });
        try { Reflect.ownKeys(p); } catch (e) { print(e.name); }";
    host.run("test.js", source).unwrap();
    assert_eq!(host.take_output(), "TypeError\n");
}

#[test]
fn the_same_script_counts_the_same_sizes_and_collects_at_the_same_points_in_every_run() {
    // Tables that grow and shrink, weak ones and a registry; the first cycle pass is seen
    // through weak references to objects in cycles.
    let script = "
        var refs = [];
        (function () { for (var i = 0; i < 20000; i++) {
            var a = {}, b = { a: a }; a.b = b; refs.push(new WeakRef(a)); } })();
        var m = new Map(), s = new Set(), w = new WeakMap(), keys = [], keep = [], at = -1, j = 0;
        var r = new FinalizationRegistry(function () {});
        for (var i = 0; i < 100000 && at < 0; i++) {
            m.set('k' + i, i); s.add(i); if (i >= 3000) { m.delete('k' + (i - 3000)); s.delete(i - 3000); }
            var k = {}; keys.push(k); w.set(k, i); r.register(k, i, k);
            if (i >= 1000) { w.delete(keys[i - 1000]); r.unregister(keys[i - 1000]); keys[i - 1000] = null; }
            keep.push({});
            if (i % 20 === 0 && refs[j++].deref() === undefined) at = i;
        }
        print(at);";
    let run = || {
        let mut host = with_fuel(1 << 40);
        host.run("test.js", script).unwrap();
        (
            host.take_output(),
            host.rt.fuel_used(),
            host.rt.heap.accounted(),
            host.rt.heap.passes(),
        )
    };
    let first = run();
    for _ in 0..19 {
        assert_eq!(run(), first);
    }
}

#[test]
fn a_built_in_that_iterates_closes_no_iterator_when_the_call_ends_out_of_memory() {
    for call in ["Object.fromEntries(it);", "new AggregateError(it);"] {
        let mut host = with_memory(4 << 20);
        let source = format!(
            "var closed = 0;
             var it = {{
                 [Symbol.iterator]() {{ return this; }},
                 next() {{
                     var grow = {{ toString() {{ var a = []; for (;;) a.push([1, 2, 3]); }} }};
                     return {{ done: false, value: [grow, 1] }};
                 }},
                 return() {{ closed++; return {{}}; }},
             }};
             {call}"
        );
        let thrown = host.run("close.js", &source).unwrap_err();
        assert_eq!(thrown.terminated, Some(Terminated::Memory), "{call}");
        assert_eq!(global_number(&mut host, "closed"), 0.0, "{call}");
    }
}

/// How long a unit of fuel takes to compile `text` as `goal`, or with `run` to compile and
/// run it as a script; the least of three runs.
fn compile_time_per_unit(text: &str, goal: luna_js::front::Goal, run: bool) -> f64 {
    (0..3)
        .map(|_| {
            let mut host = with_fuel(1 << 40);
            let (before, start) = (host.rt.fuel_used(), std::time::Instant::now());
            match run {
                true => drop(host.run("work.js", text).unwrap()),
                false => drop(host.rt.compile("work.js", text, goal).unwrap()),
            }
            let units = host.rt.fuel_used() - before;
            start.elapsed().as_secs_f64() / units as f64
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_compile_of_many_names_takes_about_the_time_its_fuel_buys() {
    use luna_js::front::Goal;
    type Work = (fn(usize) -> String, usize, Goal, bool);
    let works: [Work; 6] = [
        // Functions declared at a script's top level.
        (
            |count| {
                (0..count)
                    .map(|n| format!("function f{n}() {{}}\n"))
                    .collect()
            },
            20_000,
            Goal::Script,
            false,
        ),
        // Functions declared by an eval's code.
        (
            |count| {
                let declared: String = (0..count)
                    .map(|n| format!("function f{n}() {{}} "))
                    .collect();
                format!("eval('{declared}');")
            },
            20_000,
            Goal::Script,
            true,
        ),
        // A function reading each variable of the function around it.
        (
            |count| {
                let declared: String = (0..count).map(|n| format!("let v{n} = {n};\n")).collect();
                let read: String = (0..count).map(|n| format!("v{n}; ")).collect();
                format!("function outer() {{\n{declared}return () => {{ {read} }};\n}}")
            },
            10_000,
            Goal::Script,
            false,
        ),
        // Private names, each declared and read.
        (
            |count| {
                let declared: String = (0..count).map(|n| format!("#p{n}; ")).collect();
                let read: String = (0..count).map(|n| format!("this.#p{n}; ")).collect();
                format!("class C {{ {declared} m() {{ {read} }} }}")
            },
            10_000,
            Goal::Script,
            false,
        ),
        // Imports, each from a module of its own.
        (
            |count| {
                (0..count)
                    .map(|n| format!("import {{ a{n} }} from 'm{n}';\n"))
                    .collect()
            },
            10_000,
            Goal::Module,
            false,
        ),
        // Imports exported again.
        (
            |count| {
                (0..count)
                    .map(|n| format!("import {{ a{n} }} from 'm';\nexport {{ a{n} }};\n"))
                    .collect()
            },
            25_000,
            Goal::Module,
            false,
        ),
    ];
    for (text, count, goal, run) in works {
        let small = compile_time_per_unit(&text(count), goal, run);
        let large = compile_time_per_unit(&text(4 * count), goal, run);
        // A unit takes about as long in a source four times as large; where each name was
        // looked for in a list, the large source took 2.3 to 3.3 times as long a unit.
        let growth = large / small;
        assert!(
            growth < 2.0,
            "{:?}: {growth:.2} times as long a unit",
            text(1)
        );
    }
}
