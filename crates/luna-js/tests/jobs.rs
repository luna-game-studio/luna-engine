//! The job queue: jobs run only when the embedder drains it, in the order they were queued,
//! and what waits on a promise holds no Rust stack and is freed with its cycles.

use std::cell::RefCell;
use std::rc::Rc;
use std::thread;

use luna_js::Rejection;
use luna_js::testing::Host;

/// Runs `source` without draining the job queue; fails on an exception.
fn eval(host: &mut Host, source: &str) {
    if let Err(thrown) = host.rt.eval("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
}

#[test]
fn jobs_run_only_when_the_embedder_drains_the_queue() {
    let mut host = Host::new();
    let queued = Rc::new(RefCell::new(0));
    let counter = queued.clone();
    host.rt.on_job_queued(move || *counter.borrow_mut() += 1);
    eval(
        &mut host,
        "Promise.resolve(1).then(v => print('job', v)); print('script');",
    );
    assert_eq!(host.take_output(), "script\n");
    assert!(host.rt.has_jobs());
    assert_eq!(*queued.borrow(), 1);
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "job 1\n");
    assert!(!host.rt.has_jobs());
}

#[test]
fn an_unhandled_rejection_reaches_the_host_hook_once_and_a_late_handler_reports_it_handled() {
    let mut host = Host::new();
    let heard: Rc<RefCell<Vec<(u64, Rejection)>>> = Rc::default();
    let log = heard.clone();
    host.rt
        .on_rejection(move |promise, operation| log.borrow_mut().push((promise.bits(), operation)));
    eval(
        &mut host,
        "var p = Promise.reject(1); var q = Promise.reject(2); q.catch(() => {});",
    );
    let global = |host: &mut Host, name: &str| {
        let (object, key) = (host.rt.global(), host.rt.name(name));
        let receiver = object.clone().into();
        host.rt.get(&object, key.atom(), &receiver).unwrap().bits()
    };
    let (p, q) = (global(&mut host, "p"), global(&mut host, "q"));
    host.rt.run_jobs().unwrap();
    let expected = vec![
        (p, Rejection::Unhandled),
        (q, Rejection::Unhandled),
        (q, Rejection::Handled),
    ];
    assert_eq!(*heard.borrow(), expected);
    eval(
        &mut host,
        "p.then(null, r => print('late', r)); p.catch(() => {});",
    );
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "late 1\n");
    let mut expected = expected;
    expected.push((p, Rejection::Handled));
    assert_eq!(*heard.borrow(), expected);
}

#[test]
fn draining_runs_jobs_queued_by_jobs_in_fifo_order() {
    let mut host = Host::new();
    eval(
        &mut host,
        "Promise.resolve().then(() => { print('a1'); Promise.resolve().then(() => print('a2')); });
         Promise.resolve().then(() => print('b1')).then(() => print('b2'));
         print('script');",
    );
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "script\na1\nb1\na2\nb2\n");
}

#[test]
fn a_suspended_async_function_holds_no_rust_stack() {
    let run = || {
        let mut host = Host::new();
        let source = "
            var release, gate = new Promise(r => release = r), done = 0;
            async function waiting(n) { var got = await gate; done += got + n - n; }
            for (var n = 0; n < 100000; n++) waiting(n);
            print('suspended', done);
            release(1);";
        host.run("test.js", source).unwrap();
        host.run("after.js", "print('resumed', done);").unwrap();
        host.take_output()
    };
    let thread = thread::Builder::new().stack_size(256 * 1024).spawn(run);
    let output = thread.expect("a thread").join().expect("no overflow");
    assert_eq!(output, "suspended 0\nresumed 100000\n");
}

#[test]
fn a_promise_cycle_with_its_reactions_is_freed_by_the_cycle_pass() {
    let mut host = Host::new();
    let setup = "
        function cycles(count) {
            for (var i = 0; i < count; i++) {
                var p = new Promise(() => {});
                p.then(() => p, () => p);
                async function waits() { await p; return p; }
                waits();
            }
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
fn an_async_generator_that_cannot_be_resumed_at_the_re_entry_limit_rejects_and_keeps_its_queue_in_step()
 {
    // The getter re-enters until `next` is called at the limit: then the generator cannot
    // be resumed, and `next` returns a rejected promise instead of throwing.
    let source = "
        async function* inner() { print('body start'); yield 'a'; yield 'b'; }
        var g, depth, p1, threw, last;
        var o = { get x() {
            if (depth-- > 0) return o.x;
            try { p1 = g.next('first'); } catch (e) { threw = e; }
            return 'reached';
        } };
        for (var d = 200; d < 300; d++) {
            depth = d; g = inner(); p1 = undefined; threw = undefined;
            try { o.x; } catch (e) { break; }
            if (threw) { print('next threw', threw.constructor.name); break; }
            last = { g: g, p1: p1 };
        }
        last.p1.then(function (r) { print('p1', r.value); },
                     function (e) { print('p1 rejected', e.constructor.name); });
        last.g.next('second').then(function (r) { print('p2', r.value); });
        last.g.next('third').then(function (r) { print('p3', r.value); });";
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    let printed = host.take_output();
    assert!(printed.contains("p1 rejected RangeError"), "{printed}");
    assert!(printed.ends_with("p2 a\np3 b\n"), "{printed}");
}

#[test]
fn a_throw_queued_while_an_async_generator_runs_rejects_once_it_has_completed() {
    let mut host = Host::new();
    let source = "async function* g() { await null; }
        var it = g();
        it.next().then(r => print('next', r.done));
        it.throw('late').then(r => print('resolved', r.value), e => print('rejected', e));
        it.return('back').then(r => print('returned', r.value, r.done));";
    host.run("test.js", source).unwrap();
    assert_eq!(
        host.take_output(),
        "next true\nrejected late\nreturned back true\n"
    );
}

#[test]
fn a_pending_promise_s_reactions_count_in_the_accounted_size() {
    let mut host = Host::new();
    eval(
        &mut host,
        "var resolve, p = new Promise(r => resolve = r), kept = [];
         function f() {}",
    );
    host.rt.run_jobs().unwrap();
    // The promises `then` makes are kept alive, so only the reactions are freed below.
    eval(
        &mut host,
        "for (var i = 0; i < 1000; i++) kept.push(p.then(f));",
    );
    let waiting = host.rt.heap.accounted();
    eval(&mut host, "resolve(1);");
    host.rt.run_jobs().unwrap();
    let settled = host.rt.heap.accounted();
    assert!(waiting - settled > 100_000, "{waiting} then {settled}");
}

/// The global `name` as a number, 0 while it is `undefined`.
fn number(host: &mut Host, name: &str) -> f64 {
    let (global, key) = (host.rt.global(), host.rt.name(name));
    let value = host.rt.get(&global, key.atom(), &global.clone().into());
    value.unwrap().as_number().unwrap_or(0.0)
}

/// Five async calls of 300 arguments each, every one awaiting once: `returned` counts the
/// calls that returned to the loop, `resumed` the bodies that went on after their `await`.
fn awaiting_calls(call: &str) -> String {
    format!(
        "var a = []; for (var i = 0; i < 300; i++) a.push(i);
         var returned = 0, resumed = 0;
         async function f() {{ var x = arguments; await null; resumed++; }}
         async function* g() {{ var x = arguments; await null; resumed++; yield 1; }}
         for (var k = 0; k < 5; k++) {{ {call}; returned++; }}"
    )
}

/// Runs `source` under `limit`, then, if a limit ended it, lifts the limits and drains the
/// queue: every call that returned to the loop has gone on after its `await` by then.
fn every_suspended_call_goes_on_once_the_limit_is_lifted(
    source: &str,
    limit: impl Fn(&mut Host),
) -> bool {
    let mut host = Host::new();
    limit(&mut host);
    let ended = host.run("calls.js", source);
    let limited = matches!(&ended, Err(thrown) if thrown.terminated.is_some());
    if limited {
        host.rt.refuel(u64::MAX);
        host.rt.heap.set_cap(None);
        host.run("drain.js", "").unwrap();
    }
    assert!(!host.rt.has_jobs());
    let (returned, resumed) = (number(&mut host, "returned"), number(&mut host, "resumed"));
    // The call that suspended last may have returned with the loop stopped before it counted.
    assert!(
        resumed == returned || resumed == returned + 1.0,
        "{returned} returned, {resumed} resumed"
    );
    limited
}

#[test]
fn a_limit_that_ends_an_await_leaves_the_call_to_go_on_once_lifted() {
    for call in ["f(...a)", "g(...a).next()"] {
        let source = awaiting_calls(call);
        let mut fuel = 1;
        while every_suspended_call_goes_on_once_the_limit_is_lifted(&source, |host| {
            host.rt.refuel(fuel)
        }) {
            fuel += 1;
        }
        let mut room = 0;
        while every_suspended_call_goes_on_once_the_limit_is_lifted(&source, |host| {
            let cap = host.rt.heap.accounted() + room;
            host.rt.heap.set_cap(Some(cap));
        }) {
            room += 256;
        }
    }
}
