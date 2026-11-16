//! Generators: a suspended generator keeps its frame in the heap, not on the Rust stack, and
//! is resumed, closed and freed as ECMA-262 says.

use std::thread;

use luna_js::testing::Host;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn a_suspended_generator_holds_no_rust_stack() {
    let run = || {
        let source = "
            function* counter(start) { var i = start; for (;;) { yield i++; } }
            var live = [];
            for (var n = 0; n < 100000; n++) { var g = counter(n); g.next(); live.push(g); }
            var sum = 0;
            for (var n = 0; n < live.length; n += 25000) sum += live[n].next().value;
            print(live.length, sum);";
        printed(source)
    };
    let thread = thread::Builder::new().stack_size(256 * 1024).spawn(run);
    let output = thread.expect("a thread").join().expect("no overflow");
    assert_eq!(output, "100000 150004\n");
}

#[test]
fn a_generator_resumed_while_running_throws_a_type_error() {
    let source = "
        var g;
        function* reentering() {
            try { g.next(); } catch (error) { print(error.constructor.name); }
            try { g.return(1); } catch (error) { print(error.constructor.name); }
            try { g.throw(2); } catch (error) { print(error.constructor.name); }
            yield 'after';
        }
        g = reentering();
        print(g.next().value);";
    assert_eq!(printed(source), "TypeError\nTypeError\nTypeError\nafter\n");
}

#[test]
fn a_completed_generator_returns_done_without_running_again() {
    let source = "
        var runs = 0;
        function* once() { runs++; yield 1; return 2; }
        var g = once();
        var results = [g.next(), g.next(), g.next(), g.return(3)];
        for (var r of results) print(r.value, r.done);
        try { g.throw(new RangeError('x')); } catch (error) { print(error.constructor.name); }
        var fresh = once();
        print(fresh.return(4).value, fresh.next().done, runs);";
    assert_eq!(
        printed(source),
        "1 false\n2 true\nundefined true\n3 true\nRangeError\n4 true 1\n"
    );
}

#[test]
fn a_cycle_through_a_suspended_generator_is_freed_by_the_cycle_pass() {
    let mut host = Host::new();
    let setup = "
        function* holding(box) { box.generator = arguments; yield box; }
        function cycles(count) {
            for (var i = 0; i < count; i++) { var box = {}; var g = holding(box); g.next(); box.g = g; }
        }";
    host.run("setup.js", setup).unwrap();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    host.run("cycles.js", "cycles(2000);").unwrap();
    host.rt.collect();
    let after = host.rt.heap.accounted();
    assert!(after <= before + 1024, "{before} then {after}");
}

#[test]
fn generator_methods_and_generator_expressions_have_their_own_prototype_property() {
    let source = "
        var GeneratorPrototype = Object.getPrototypeOf(function* () {}).prototype;
        var expression = function* () {};
        var object = { *method() {} };
        class C { *method() {} static *method() {} }
        for (var f of [expression, object.method, C.prototype.method, C.method]) {
            var descriptor = Object.getOwnPropertyDescriptor(f, 'prototype');
            print(
                Object.getPrototypeOf(f.prototype) === GeneratorPrototype,
                descriptor.writable, descriptor.enumerable, descriptor.configurable,
                Object.getOwnPropertyNames(f.prototype).length,
                Object.getPrototypeOf(f()) === f.prototype
            );
        }
        var replaced = function* () {};
        replaced.prototype = null;
        print(Object.getPrototypeOf(replaced()) === GeneratorPrototype);
        try { new expression(); } catch (error) { print(error.constructor.name); }";
    let line = "true true false false 0 true\n";
    assert_eq!(
        printed(source),
        format!("{}true\nTypeError\n", line.repeat(4))
    );
}

#[test]
fn a_generator_frame_keeps_its_closure_variables_across_suspensions() {
    let source = "
        function make() {
            var shared = 0;
            function* stepping() {
                let local = 10;
                var read = () => shared + local;
                while (true) { local++; shared++; yield read(); }
            }
            return { g: stepping(), bump: () => shared += 100 };
        }
        var m = make();
        print(m.g.next().value, m.g.next().value);
        m.bump();
        print(m.g.next().value);";
    assert_eq!(printed(source), "12 14\n116\n");
}

/// The fuel `steps` resumes of a generator and of an async function take, each of whose
/// frames holds `arguments` arguments.
fn fuel_of_resumes(arguments: usize, steps: usize) -> u64 {
    let mut host = Host::new();
    let setup = format!(
        "var a = []; a.length = {arguments};
         var g = (function* () {{ for (;;) yield arguments.length; }}).apply(null, a); g.next();
         var waits = 0;
         (async function () {{ for (;;) {{ await arguments.length; if (++waits === {steps}) return; }} }}).apply(null, a);"
    );
    host.run("setup.js", &setup).unwrap();
    let before = host.rt.fuel_used();
    let work = format!("for (var i = 0; i < {steps}; i++) g.next();");
    host.run("work.js", &work).unwrap();
    host.rt.fuel_used() - before
}

#[test]
fn suspending_and_resuming_a_frame_take_fuel_for_its_size() {
    // A frame of 60,000 slots moves out and in again at each step: about 1,900 units more a
    // step than a small frame, at a unit for each 64 slots moved each way.
    let (small, large) = (fuel_of_resumes(0, 100), fuel_of_resumes(60_000, 100));
    assert!(large - small > 100 * 1_500, "{small} and {large}");
}

#[test]
fn yield_star_delegates_two_hundred_deep_and_deeper_ends_in_a_range_error() {
    for stack in [luna_js::limits::NATIVE_STACK, 2 << 20] {
        let run = || {
            printed(
                "function* walk(n) { if (n > 0) yield* walk(n - 1); yield n; }
                 var count = 0; for (var v of walk(200)) count++; print(count);
                 try { for (var v of walk(100000)) ; } catch (error) { print(error.constructor.name); }
                 count = 0; for (var v of walk(200)) count++; print(count);",
            )
        };
        let thread = thread::Builder::new().stack_size(stack).spawn(run);
        let output = thread.expect("a thread").join().expect("no overflow");
        assert_eq!(output, "201\nRangeError\n201\n", "a stack of {stack} bytes");
    }
}

#[test]
fn throw_and_return_before_the_first_next_complete_the_generator_without_running_it() {
    let source = "function* g() { print('ran'); yield 1; }
        var a = g();
        try { a.throw(new Error('early')); } catch (error) { print('threw', error.message); }
        print(JSON.stringify(a.next()));
        var b = g();
        print(JSON.stringify(b.return(5)), JSON.stringify(b.next()));";
    assert_eq!(
        printed(source),
        "threw early\n{\"done\":true}\n{\"value\":5,\"done\":true} {\"done\":true}\n"
    );
}

#[test]
fn throw_at_a_yield_throws_there_and_return_runs_its_finally() {
    let source = "function* g() {
            try { yield 1; print('went on'); } catch (error) { print('caught', error); yield 2; }
        }
        var a = g(); a.next();
        print(JSON.stringify(a.throw('x')), JSON.stringify(a.next()));
        function* h() { try { yield 1; print('went on'); } finally { print('finally'); } }
        var b = h(); b.next();
        print(JSON.stringify(b.return(7)), JSON.stringify(b.next()));";
    assert_eq!(
        printed(source),
        "caught x\n{\"value\":2,\"done\":false} {\"done\":true}\n\
         finally\n{\"value\":7,\"done\":true} {\"done\":true}\n"
    );
}

#[test]
fn throw_and_return_after_completion_settle_at_once() {
    let source = "function* g() { yield 1; }
        var a = g(); a.next(); a.next();
        try { a.throw(new Error('late')); } catch (error) { print('threw', error.message); }
        print(JSON.stringify(a.return(3)), JSON.stringify(a.next()));";
    assert_eq!(
        printed(source),
        "threw late\n{\"value\":3,\"done\":true} {\"done\":true}\n"
    );
}

/// The fuel ten `next()` calls on the generator `g` take, written out without a loop.
fn fuel_of_ten_nexts(host: &mut Host) -> u64 {
    let before = host.rt.fuel_used();
    host.run("nexts.js", &"g.next();".repeat(10)).unwrap();
    host.rt.fuel_used() - before
}

#[test]
fn each_resume_takes_a_unit_of_fuel() {
    let mut host = Host::new();
    let body = "yield 0;".repeat(10);
    host.run(
        "setup.js",
        &format!("var g = (function* () {{ {body} }})();"),
    )
    .unwrap();
    let resumed = fuel_of_ten_nexts(&mut host);
    host.run("finish.js", "g.next();").unwrap();
    let completed = fuel_of_ten_nexts(&mut host);
    assert_eq!(resumed, completed + 10);
}

/// The heap's accounted size after running `source` in `host`.
fn accounted_after(host: &mut Host, source: &str) -> u64 {
    host.run("step.js", source).unwrap();
    host.rt.heap.accounted()
}

#[test]
fn a_suspended_frame_counts_in_the_accounted_size_until_the_generator_completes() {
    // A frame of 10,000 arguments: 80,000 bytes of slots.
    let mut host = Host::new();
    let before = accounted_after(
        &mut host,
        "var kept; var a = []; a.length = 10000;
         function* g() { kept = arguments; yield; }",
    );
    let suspended = accounted_after(&mut host, "var it = g.apply(null, a); it.next();");
    let completed = accounted_after(&mut host, "it.next();");
    assert!(suspended - before > 160_000, "{before} then {suspended}");
    assert!(
        suspended - completed > 80_000,
        "{suspended} then {completed}"
    );
}
