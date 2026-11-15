//! A runtime's limits: fuel charged by loops, calls and long built-ins, a cap on the
//! accounted size, and a stack counted in slots and in native re-entries.

use luna_js::limits::{BATCH, Fuel, FuelPool, Limits, Terminated};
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
    let value = host.rt.get(&global, key.atom(), &global.clone().into()).unwrap();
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
        assert_eq!(host.rt.fuel_used(), budget + 1);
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
                // The unit that ran out was charged without being drawn.
                host.rt.fuel_used() - 1
            })
        })
        .collect();
    let used: u64 = threads.into_iter().map(|t| t.join().unwrap()).sum();
    assert_eq!(pool.remaining(), 0);
    assert!(used <= budget, "{used}");
    assert!(used > budget - 4 * BATCH, "{used}");

    // One runtime alone uses the pool exactly.
    pool.refill(25_000);
    let mut host = Host::with_limits(Limits {
        fuel: Fuel::Pool(pool.clone()),
        ..Limits::default()
    });
    host.run("test.js", "for (;;) {}").unwrap_err();
    assert_eq!(host.rt.fuel_used() - 1, 25_000);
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
    assert!(host.rt.heap.accounted() < before + 16 * 1024, "{}", host.rt.heap.accounted());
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
