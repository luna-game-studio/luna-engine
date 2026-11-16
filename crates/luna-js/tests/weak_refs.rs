//! `WeakRef` and `FinalizationRegistry`: a dereferenced target kept to the end of its job,
//! targets freed by their count or by the cycle pass, cleanup callbacks queued as jobs in
//! registration order, `unregister`, what can be held weakly, and the same frees and
//! callbacks at the same points in every run.

use luna_js::testing::Host;

/// Runs `source` as a script without draining the jobs, and returns what it printed; fails
/// on an exception.
fn eval(host: &mut Host, source: &str) -> String {
    if let Err(thrown) = host.rt.eval("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// Ends the job: drains the queue, and returns what the jobs printed.
fn end_job(host: &mut Host) -> String {
    if let Err(thrown) = host.rt.run_jobs() {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn deref_keeps_the_target_alive_until_the_end_of_the_job() {
    let mut host = Host::new();
    let made = "var t = { x: 1 }; t.self = t; var r = new WeakRef(t); t = null;";
    eval(&mut host, made);
    host.rt.collect();
    // Made in this job: the constructor keeps it.
    assert_eq!(eval(&mut host, "print(r.deref().x);"), "1\n");
    end_job(&mut host);
    eval(
        &mut host,
        "var t2 = { y: 2 }; t2.self = t2; var r2 = new WeakRef(t2); t2 = null;",
    );
    end_job(&mut host);
    // Dereferenced in a new job: kept again until it ends.
    host.rt.collect();
    assert_eq!(eval(&mut host, "print(typeof r.deref());"), "undefined\n");
    end_job(&mut host);
    host.rt.collect();
    assert_eq!(eval(&mut host, "print(typeof r2.deref());"), "undefined\n");
}

#[test]
fn a_target_freed_by_its_reference_count_clears_the_weak_ref_after_the_job() {
    let mut host = Host::new();
    let source = "var r = new WeakRef({ x: 1 }); print(r.deref().x);
        Promise.resolve().then(function () { print(typeof r.deref()); });";
    assert_eq!(eval(&mut host, source), "1\n");
    assert_eq!(end_job(&mut host), "undefined\n");
}

#[test]
fn a_target_in_a_cycle_is_cleared_by_the_cycle_pass() {
    let mut host = Host::new();
    eval(
        &mut host,
        "var a = {}, b = { a: a }; a.b = b; var r = new WeakRef(a); a = b = null;",
    );
    end_job(&mut host);
    assert_eq!(eval(&mut host, "print(typeof r.deref());"), "object\n");
    end_job(&mut host);
    host.rt.collect();
    assert_eq!(eval(&mut host, "print(typeof r.deref());"), "undefined\n");
}

#[test]
fn a_finalization_callback_is_queued_as_a_job_with_the_held_value_after_the_target_is_freed() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function (held) { print('cleaned', held); });
        f.register({}, 'by count');
        var c = {}; c.self = c; f.register(c, 'by the pass'); c = null;
        print('script ends');";
    assert_eq!(eval(&mut host, source), "script ends\n");
    assert_eq!(end_job(&mut host), "cleaned by count\n");
    host.rt.collect();
    assert!(host.rt.has_jobs());
    assert_eq!(end_job(&mut host), "cleaned by the pass\n");
}

#[test]
fn unregister_with_the_token_removes_every_cell_it_registered_and_returns_whether_any() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function (held) { print('cleaned', held); });
        var token = {}, other = {}, targets = [{}, {}, {}];
        f.register(targets[0], 'a', token); f.register(targets[1], 'b', other);
        f.register(targets[2], 'c', token);
        print(f.unregister(token), f.unregister(token), f.unregister({}));
        var s = Symbol('t'); f.register(targets[0], 'd', s); print(f.unregister(s));
        targets = null;";
    assert_eq!(eval(&mut host, source), "true false false\ntrue\n");
    assert_eq!(end_job(&mut host), "cleaned b\n");
}

#[test]
fn register_rejects_the_target_as_held_value_and_a_target_that_cannot_be_held_weakly() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function () {});
        var o = {};
        [function () { f.register(o, o); }, function () { f.register(1, 'x'); },
         function () { f.register(Symbol.for('registered'), 'x'); },
         function () { f.register(o, 'x', 1); }, function () { f.unregister(1); },
         function () { new WeakRef(Symbol.for('registered')); }, function () { new WeakRef(1); },
         function () { WeakRef({}); }, function () { FinalizationRegistry(function () {}); },
         function () { new FinalizationRegistry(1); }].forEach(function (g) {
            try { g(); print('no error'); } catch (e) { print(e.constructor.name); }
        });
        print(f.register(o, 'x', o), f.register(Symbol('unregistered'), o), typeof new WeakRef(Symbol()).deref());";
    let expected = "TypeError\n".repeat(10) + "undefined undefined symbol\n";
    assert_eq!(eval(&mut host, source), expected);
}

#[test]
fn a_registry_that_dies_queues_no_callbacks() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function (held) { print('cleaned', held); });
        var t = {}; t.self = t; f.register(t, 'held'); t = null; f = null;";
    eval(&mut host, source);
    end_job(&mut host);
    host.rt.collect();
    assert!(!host.rt.has_jobs());
    assert_eq!(end_job(&mut host), "");
}

#[test]
fn cleanup_callbacks_run_in_registration_order_and_a_throw_reaches_the_host() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function (held) {
            print('cleaned', held); if (held === 'b') throw new Error('from ' + held);
        });
        var ts = [{}, {}, {}];
        for (var i = 0; i < 3; i++) ts[i].all = ts;
        f.register(ts[2], 'c'); f.register(ts[0], 'a'); f.register(ts[1], 'b');
        ts = null;";
    eval(&mut host, source);
    end_job(&mut host);
    host.rt.collect();
    let thrown = host.rt.run_jobs().expect_err("the callback throws");
    assert_eq!(host.describe(&thrown), "Error: from b");
    assert_eq!(host.take_output(), "cleaned c\ncleaned a\ncleaned b\n");
}

#[test]
fn frees_and_callbacks_happen_at_the_same_points_in_every_run() {
    let source =
        "var f = new FinalizationRegistry(function (held) { print('cleaned', held, count); });
        var refs = [], count = 0;
        for (var i = 0; i < 200; i++) {
            var o = { i: i }; if (i % 3 === 0) o.self = o;
            if (i % 2 === 0) f.register(o, i); else refs.push(new WeakRef(o));
            count++;
        }
        o = null;
        Promise.resolve().then(function () {
            print(refs.filter(function (r) { return r.deref() !== undefined; }).length);
        });";
    let run = || {
        let mut host = Host::new();
        let mut printed = eval(&mut host, source);
        printed += &end_job(&mut host);
        host.rt.collect();
        printed += &end_job(&mut host);
        printed += &eval(
            &mut host,
            "print(refs.filter(function (r) { return r.deref() !== undefined; }).length);",
        );
        printed
    };
    let first = run();
    assert!(first.contains("cleaned 198"), "{first}");
    assert_eq!(first, run());
}

#[test]
fn a_cleanup_callback_that_throws_leaves_the_other_cells_to_a_cleanup_queued_again() {
    let mut host = Host::new();
    let source = "var f = new FinalizationRegistry(function (held) {
            print('cleaned', held); if (held === 'a') throw new Error('from ' + held);
        });
        var ts = [{}, {}, {}];
        for (var i = 0; i < 3; i++) ts[i].all = ts;
        f.register(ts[0], 'a'); f.register(ts[1], 'b'); f.register(ts[2], 'c');
        ts = null;";
    eval(&mut host, source);
    end_job(&mut host);
    host.rt.collect();
    let thrown = host.rt.run_jobs().expect_err("the callback throws");
    assert_eq!(host.describe(&thrown), "Error: from a");
    assert_eq!(host.take_output(), "cleaned a\n");
    assert!(host.rt.has_jobs());
    assert_eq!(end_job(&mut host), "cleaned b\ncleaned c\n");
}

/// Runs each of `parts` as a script with `$262`, the jobs after each, and returns what they
/// printed; a job that throws is part of what is tested, not a failure.
fn run_parts(parts: &[&str]) -> String {
    let mut host = Host::new();
    host.install_262();
    for part in parts {
        let _ = host.run("part.js", part);
    }
    host.take_output()
}

#[test]
fn a_cleanup_reaches_every_dead_cell_whatever_its_callbacks_register_or_unregister() {
    // A callback registers a kept object once, after 150 of 200 dead cells.
    let registers = run_parts(&[
        "var calls = 0, keep = [];
         var fr = new FinalizationRegistry(function () {
             if (++calls === 150) { var o = {}; keep.push(o); fr.register(o, 'k'); } });
         (function () { for (var i = 0; i < 200; i++) fr.register({}, 'd'); })();
         $262.gc();",
        "$262.gc();",
        "print(calls);",
    ]);
    assert_eq!(registers, "200\n");
    // The first callback unregisters 150 live cells, which leaves the registry mostly gaps.
    let unregisters = run_parts(&[
        "var calls = [], live = [], toks = [], first = true;
         var fr = new FinalizationRegistry(function (h) {
             calls.push(h);
             if (first) { first = false; for (var i = 0; i < 150; i++) fr.unregister(toks[i]); } });
         for (var i = 0; i < 150; i++) {
             var o = {}; live.push(o); var t = {}; toks.push(t); fr.register(o, 'L' + i, t); }
         (function () { for (var i = 150; i < 250; i++) fr.register({}, 'D' + i); })();
         $262.gc();",
        "$262.gc();",
        "print(calls.length, calls[0], calls[calls.length - 1]);",
    ]);
    assert_eq!(unregisters, "100 D150 D249\n");
    // The same, and the callback throws: the cells it did not reach wait for the next job.
    let throws = run_parts(&[
        "var calls = [], toks = [], keep = [];
         var fr = new FinalizationRegistry(function (h) {
             calls.push(h);
             if (h === 'D5') {
                 for (var i = 0; i < 100; i++) fr.unregister(toks[i]); throw new Error('x'); } });
         for (var i = 0; i < 100; i++) {
             var o = {}; keep.push(o); var t = {}; toks.push(t); fr.register(o, 'L' + i, t); }
         (function () { for (var i = 0; i < 100; i++) fr.register({}, 'D' + i); })();
         $262.gc();",
        "$262.gc();",
        "print(calls.length, calls.slice(-2).join());",
    ]);
    assert_eq!(throws, "100 D98,D99\n");
}
