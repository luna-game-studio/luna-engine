//! What the embedder uses: contexts with native functions over its data, buffers over memory
//! the host owns (read and written in place, detached by the host, read-only when it says so,
//! and not counted against the cap), errors and terminations as values, the job queue, the
//! host's clock and zone, runtimes that move between threads, and the context template.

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

// The embedding API: contexts, native functions with host data, errors and terminations as
// values, the job queue, the host's clock and zone, threads and the context template.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use luna_js::embed::{Context, Error, Sendable, Template, TimeZone};
use luna_js::limits::{Fuel, Limits, Terminated};
use luna_js::object::Call;
use luna_js::{Completion, Runtime};

/// What `source` gives, as text; fails on an error.
fn shown(cx: &mut Context<'_>, source: &str) -> String {
    let value = match cx.eval("test.js", source) {
        Ok(value) => value,
        Err(error) => panic!("{error:?}"),
    };
    cx.text(&value)
}

/// The error `source` ends with.
fn failure(cx: &mut Context<'_>, source: &str) -> Error {
    match cx.eval("test.js", source) {
        Ok(_) => panic!("`{source}` ran to its end"),
        Err(error) => error,
    }
}

struct Greeting(&'static str);

fn greet(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let greeting = call.host::<Greeting>().expect("the context's host data");
    let who = call.rt.to_string(&args[0])?;
    let tag = call.rt.get_v(&this, luna_js::atom::Atom::NAME)?;
    let tag = call.rt.to_string(&tag)?;
    let text = format!(
        "{} {} from {} with {} arguments",
        greeting.0,
        luna_js::testing::text(&who),
        luna_js::testing::text(&tag),
        args.len()
    );
    Ok(call.rt.string(&text).into())
}

#[test]
fn a_native_function_receives_its_host_data_this_and_arguments() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    cx.set_host_data(Arc::new(Greeting("hello")));
    let f = cx.function("greet", 1, greet);
    cx.set_global("greet", f);
    let text = shown(&mut cx, "greet.call({ name: 'a caller' }, 'world', 2)");
    assert_eq!(text, "hello world from a caller with 2 arguments");
}

fn refuse(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("the host refuses"))
}

#[test]
fn a_native_function_s_error_is_a_catchable_exception_with_its_message() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let f = cx.function("refuse", 0, refuse);
    cx.set_global("refuse", f);
    let caught = "try { refuse(); 'ran' } catch (e) { (e instanceof TypeError) + ' ' + e.message }";
    assert_eq!(shown(&mut cx, caught), "true the host refuses");
    match failure(&mut cx, "refuse()") {
        Error::Thrown(thrown) => {
            assert_eq!(
                (thrown.name.as_str(), thrown.message.as_str()),
                ("TypeError", "the host refuses")
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_native_function_has_the_length_and_name_it_was_given() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let f = cx.function("pick", 3, refuse);
    cx.set_global("pick", f);
    assert_eq!(
        shown(&mut cx, "[pick.length, pick.name, typeof pick].join()"),
        "3,pick,function"
    );
}

#[test]
fn an_external_buffer_is_read_and_written_in_place_through_a_typed_array() {
    let mut memory = vec![1u8, 2, 3, 4];
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    // SAFETY: `memory` outlives the runtime and nothing else touches it while scripts run.
    let buffer = cx.external_buffer(unsafe { External::new(memory.as_mut_ptr(), 4, false) });
    cx.set_global("ext", buffer);
    let source = "var a = new Uint8Array(ext); var before = a.join(); a[0] = 9; a[3] += 10; before";
    assert_eq!(shown(&mut cx, source), "1,2,3,4");
    drop(cx);
    drop(rt);
    assert_eq!(memory, [9, 2, 3, 14]);
}

#[test]
fn a_store_into_a_read_only_external_buffer_throws_a_type_error() {
    let mut memory = vec![1u8, 2, 3, 4];
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    // SAFETY: `memory` outlives the runtime, which only reads it.
    let buffer = cx.external_buffer(unsafe { External::new(memory.as_mut_ptr(), 4, true) });
    cx.set_global("ext", buffer);
    let source = "var out = [];
                  for (var store of [() => { new Uint8Array(ext)[0] = 9; }, () => new DataView(ext).setUint8(1, 9)]) {
                    try { store(); out.push('stored'); } catch (e) { out.push(e.name + ': ' + e.message); }
                  }
                  out.push(new Uint8Array(ext).join()); out.join('; ')";
    let text = shown(&mut cx, source);
    let errors: Vec<&str> = text.split("; ").collect();
    assert_eq!(errors.len(), 3, "{text}");
    for error in &errors[..2] {
        assert!(
            error.starts_with("TypeError: ") && error.contains("read-only"),
            "{text}"
        );
    }
    assert_eq!(errors[2], "1,2,3,4");
    drop(cx);
    assert_eq!(memory, [1, 2, 3, 4]);
}

#[test]
fn a_detached_external_buffer_reads_as_length_zero_and_its_typed_arrays_as_out_of_bounds() {
    let mut memory = vec![5u8; 8];
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    // SAFETY: `memory` lives until after the buffer is detached.
    let buffer = cx.external_buffer(unsafe { External::new(memory.as_mut_ptr(), 8, false) });
    cx.set_global("ext", buffer.clone());
    assert_eq!(
        shown(&mut cx, "var a = new Uint8Array(ext, 2); a.length"),
        "6"
    );
    assert!(cx.detach(&buffer));
    drop(memory);
    let source =
        "[ext.byteLength, ext.detached, a.length, a.byteLength, a.byteOffset, a[0], 0 in a].join()";
    assert_eq!(shown(&mut cx, source), "0,true,0,0,0,,false");
}

#[test]
fn an_uncaught_exception_carries_its_name_message_stack_and_position() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let source = "function inner() {\n  throw new RangeError('too far');\n}\nfunction outer() { inner(); }\nouter();";
    let Error::Thrown(thrown) = cx.eval("boom.js", source).unwrap_err() else {
        panic!("a thrown error");
    };
    assert_eq!(thrown.name, "RangeError");
    assert_eq!(thrown.message, "too far");
    let lines: Vec<&str> = thrown.stack.lines().collect();
    assert_eq!(lines.len(), 3, "{}", thrown.stack);
    assert!(
        lines[0].starts_with("    at inner (boom.js:2:"),
        "{}",
        thrown.stack
    );
    assert!(
        lines[1].starts_with("    at outer (boom.js:4:"),
        "{}",
        thrown.stack
    );
    assert!(
        lines[2].starts_with("    at <script> (boom.js:5:"),
        "{}",
        thrown.stack
    );
    let position = thrown.position.expect("where it was thrown");
    assert_eq!((position.source.as_str(), position.line), ("boom.js", 2));
    // A value that is no error: its text, and no name.
    let Error::Thrown(thrown) = failure(&mut cx, "throw 42") else {
        panic!("a thrown value");
    };
    assert_eq!((thrown.name.as_str(), thrown.message.as_str()), ("", "42"));
    assert_eq!(cx.text(&thrown.value), "42");
}

#[test]
fn termination_comes_back_as_terminated_with_its_cause() {
    let limits = Limits {
        fuel: Fuel::Units(10_000),
        memory: Some(4 << 20),
        ..Limits::default()
    };
    let mut rt = Runtime::with_limits(limits);
    let mut cx = rt.context();
    let caught = "try { for (;;) {} } catch (e) { 'caught' }";
    assert!(matches!(
        failure(&mut cx, caught),
        Error::Terminated(Terminated::Fuel)
    ));
    cx.refuel(u64::MAX);
    let grow = "(function () { var a = []; try { for (;;) a.push({}); } finally { globalThis.ran = 1; } })()";
    assert!(matches!(
        failure(&mut cx, grow),
        Error::Terminated(Terminated::Memory)
    ));
    assert_eq!(shown(&mut cx, "typeof ran"), "undefined");
    cx.terminator().stop();
    assert!(matches!(
        failure(&mut cx, "1"),
        Error::Terminated(Terminated::Stopped)
    ));
    assert_eq!(shown(&mut cx, "1 + 1"), "2");
}

#[test]
fn reading_what_was_thrown_ends_terminated_when_a_getter_runs_out() {
    let limits = Limits {
        fuel: Fuel::Units(100_000),
        memory: Some(4 << 20),
        ..Limits::default()
    };
    let mut rt = Runtime::with_limits(limits);
    let mut cx = rt.context();
    let loops = "throw { name: 'X', get message() { for (;;) {} } }";
    assert!(matches!(
        failure(&mut cx, loops),
        Error::Terminated(Terminated::Fuel)
    ));
    cx.refuel(u64::MAX);
    let grows = "throw { get stack() { const a = []; for (;;) a.push({}); } }";
    assert!(matches!(
        failure(&mut cx, grows),
        Error::Terminated(Terminated::Memory)
    ));
    // A getter that throws leaves its field empty.
    let throws = "throw { name: 'X', get message() { throw 1; } }";
    let Error::Thrown(thrown) = failure(&mut cx, throws) else {
        panic!("a thrown value");
    };
    assert_eq!((thrown.name.as_str(), thrown.message.as_str()), ("X", ""));
}

#[test]
fn a_stack_overflow_is_the_engine_s_own_error_not_one_a_script_makes() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let Error::Thrown(made) = failure(
        &mut cx,
        "throw new RangeError('Maximum call stack size exceeded')",
    ) else {
        panic!("a thrown value");
    };
    assert!(!cx.is_stack_overflow(&made.value));
    let Error::Thrown(real) = failure(&mut cx, "const deep = (n) => deep(n + 1) + 1; deep(0)")
    else {
        panic!("a thrown value");
    };
    assert!(cx.is_stack_overflow(&real.value));
}

#[test]
fn run_jobs_drains_promise_jobs_then_cleanup_jobs_in_order() {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let source = "var log = [];
                  var registry = new FinalizationRegistry((held) => log.push('cleanup ' + held));
                  var kept = [{}, {}];
                  registry.register(kept[0], 'a'); registry.register(kept[1], 'b');
                  Promise.resolve().then(() => log.push('p1')).then(() => log.push('p2'));
                  Promise.resolve().then(() => log.push('p3'));
                  kept = null;";
    shown(&mut cx, source);
    cx.collect();
    cx.run_jobs().unwrap();
    // The cleanups were queued after `p1` and `p3`, and before `p2`, which `p1` queued.
    assert_eq!(shown(&mut cx, "log.join()"), "p1,p3,cleanup a,cleanup b,p2");
}

/// A host that records the rejections nothing handled.
#[derive(Default)]
struct Rejections(Arc<std::sync::Mutex<Vec<String>>>);

impl luna_js::embed::Host for Rejections {
    fn unhandled_rejection(&mut self, rt: &mut Runtime, _: &Value, reason: &Value) {
        let text = rt.to_string(reason).map(|s| luna_js::testing::text(&s));
        self.0.lock().unwrap().push(text.unwrap_or_default());
    }
}

#[test]
fn an_unhandled_rejection_reaches_the_host_once() {
    let host = Rejections::default();
    let seen = host.0.clone();
    let mut rt = Runtime::new();
    rt.set_host(Box::new(host));
    let mut cx = rt.context();
    let source = "Promise.reject(new Error('nobody'));
                  var late = Promise.reject(new Error('late'));
                  Promise.resolve().then(() => late.catch(() => {}));
                  Promise.reject(new Error('handled')).catch(() => {});";
    shown(&mut cx, source);
    cx.run_jobs().unwrap();
    cx.run_jobs().unwrap();
    assert_eq!(*seen.lock().unwrap(), ["Error: nobody"]);
}

/// How long `n` promises take to be rejected and then each handled, in one script.
fn reject_then_handle(n: u32) -> std::time::Duration {
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    let source = format!(
        "var all = []; for (let i = 0; i < {n}; i++) all.push(Promise.reject(i));
         for (const p of all) p.catch(() => {{}}); 'done'"
    );
    let t = std::time::Instant::now();
    assert_eq!(shown(&mut cx, &source), "done");
    t.elapsed()
}

#[test]
fn handling_rejected_promises_takes_time_linear_in_their_number() {
    reject_then_handle(1_000);
    let (few, many) = (reject_then_handle(10_000), reject_then_handle(80_000));
    // Eight times the promises: about eight times the time, where a list searched at each
    // handler would take about 64.
    let ratio = many.as_secs_f64() / few.as_secs_f64();
    assert!(
        ratio < 24.0,
        "{few:?} for 10k, {many:?} for 80k: {ratio:.1}x"
    );
}

/// A host that says the thread has `.0` bytes of native stack left.
struct Short(usize);

impl luna_js::embed::Host for Short {
    fn stack_left(&mut self) -> Option<usize> {
        Some(self.0)
    }
}

#[test]
fn a_compile_deeper_than_the_stack_the_host_says_is_left_throws_the_overflow() {
    let mut rt = Runtime::new();
    rt.set_host(Box::new(Short(256 << 10)));
    let mut cx = rt.context();
    assert_eq!(shown(&mut cx, "eval('[[[1]]]').flat(2)[0]"), "1");
    let deep = format!("eval('{}1{}')", "[".repeat(1000), "]".repeat(1000));
    let Error::Thrown(thrown) = failure(&mut cx, &deep) else {
        panic!("a thrown value");
    };
    assert!(cx.is_stack_overflow(&thrown.value), "{}", thrown.message);
    let deep = format!(
        "new Function('return {}1{}')",
        "[".repeat(1000),
        "]".repeat(1000)
    );
    let Error::Thrown(thrown) = failure(&mut cx, &deep) else {
        panic!("a thrown value");
    };
    assert!(cx.is_stack_overflow(&thrown.value), "{}", thrown.message);
}

struct Clock(Option<f64>, TimeZone);

impl luna_js::embed::Host for Clock {
    fn now_ms(&mut self) -> Option<f64> {
        self.0
    }

    fn time_zone(&mut self) -> TimeZone {
        self.1.clone()
    }
}

#[test]
fn date_now_reads_the_host_clock_and_throws_when_the_host_gives_none() {
    let mut rt = Runtime::new();
    rt.set_host(Box::new(Clock(Some(1_234_567.0), TimeZone::Fixed(0.0))));
    let mut cx = rt.context();
    assert_eq!(
        shown(&mut cx, "[Date.now(), new Date().getTime()].join()"),
        "1234567,1234567"
    );
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    for source in ["Date.now()", "new Date()"] {
        let Error::Thrown(thrown) = failure(&mut cx, source) else {
            panic!("a TypeError");
        };
        assert_eq!(thrown.name, "TypeError");
        assert!(thrown.message.contains("no clock"), "{}", thrown.message);
    }
}

#[test]
fn local_time_follows_the_host_time_zone_and_defaults_to_utc() {
    let source =
        "var d = new Date(Date.UTC(2020, 0, 1, 12)); [d.getHours(), d.getTimezoneOffset()].join()";
    let mut rt = Runtime::new();
    let mut cx = rt.context();
    assert_eq!(shown(&mut cx, source), "12,0");
    let mut rt = Runtime::new();
    rt.set_host(Box::new(Clock(None, TimeZone::Fixed(-5.0 * 3_600_000.0))));
    let mut cx = rt.context();
    assert_eq!(shown(&mut cx, source), "7,300");
}

#[test]
fn a_runtime_moves_between_threads_and_runs_on_one_at_a_time() {
    fn sendable<T: Send>() {}
    sendable::<Sendable>();
    let mut rt = Runtime::new();
    rt.context().eval("a.js", "var count = 1;").unwrap();
    // SAFETY: nothing of the runtime is kept outside it while it moves.
    let moving = unsafe { Sendable::new(rt) };
    let moving = std::thread::spawn(move || {
        let mut rt = moving.into_inner();
        rt.eval("b.js", "count += 1;").unwrap();
        // SAFETY: as above.
        unsafe { Sendable::new(rt) }
    })
    .join()
    .unwrap();
    let mut rt = moving.into_inner();
    let realm = rt.realm();
    let mut cx = rt.context_of(&realm);
    assert_eq!(shown(&mut cx, "count"), "2");
}

/// How often a template's prelude ran: the host data of the context it runs in.
struct Runs(AtomicUsize);

fn count_run(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    if let Some(runs) = call.host::<Runs>() {
        runs.0.fetch_add(1, Ordering::SeqCst);
    }
    Ok(Value::UNDEFINED)
}

fn tag(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let greeting = call.host::<Greeting>().map_or("none", |g| g.0);
    Ok(call.rt.string(greeting).into())
}

/// A template whose prelude binds `counted` and `tag`, defines globals and a module, and
/// counts its runs in `runs`.
fn template(runs: Arc<Runs>) -> Arc<Template> {
    let built = Template::build(Limits::default(), |cx| {
        cx.set_host_data(runs);
        let counted = cx.function("counted", 0, count_run);
        cx.set_global("counted", counted);
        let f = cx.function("tag", 0, tag);
        cx.set_global("tag", f);
        cx.eval(
            "prelude.js",
            "counted(); var shared = [1]; function helper(x) { return x * 2; }",
        )?;
        cx.run_module("prelude.mjs", "globalThis.fromModule = 'module ran';")?;
        cx.run_jobs()
    });
    Arc::new(built.expect("the prelude makes a template"))
}

#[test]
fn a_context_from_the_template_has_the_prelude_s_globals_without_evaluating_it_again() {
    let runs = Arc::new(Runs(AtomicUsize::new(0)));
    let template = template(runs.clone());
    assert_eq!(runs.0.load(Ordering::SeqCst), 1);
    for greeting in ["first", "second"] {
        let mut rt = Runtime::new();
        rt.set_template(template.clone());
        let mut cx = rt.context();
        cx.set_host_data(Arc::new(Greeting(greeting)));
        let text = shown(
            &mut cx,
            "[typeof counted, shared.join(), helper(21), fromModule, tag()].join()",
        );
        assert_eq!(text, format!("function,1,42,module ran,{greeting}"));
    }
    assert_eq!(runs.0.load(Ordering::SeqCst), 1);
}

#[test]
fn contexts_from_one_template_share_nothing_mutable() {
    let template = template(Arc::new(Runs(AtomicUsize::new(0))));
    let mut first = Runtime::new();
    first.set_template(template.clone());
    let mut cx = first.context();
    let change = "Object.prototype.leak = 1; shared.push(2); helper.x = 3; Array.prototype.push = null; 'changed'";
    assert_eq!(shown(&mut cx, change), "changed");
    let mut second = Runtime::new();
    second.set_template(template.clone());
    let mut cx = second.context();
    let read = "[({}).leak, shared.join(), helper.x, typeof [].push].join()";
    assert_eq!(shown(&mut cx, read), ",1,,function");
}

#[test]
fn a_function_the_template_evaluated_from_code_units_keeps_its_lone_surrogate_in_a_copy() {
    // The eval's text holds the code unit 0xD800 itself, in a comment.
    let prelude = r#"globalThis.g = eval("(function () { /*\uD800*/ })");"#;
    let read = "[...String(g)].map((c) => c.charCodeAt(0).toString(16)).join()";
    let built = Template::build(Limits::default(), |cx| {
        cx.eval("prelude.js", prelude).map(drop)
    });
    let template = Arc::new(built.expect("the prelude makes a template"));
    let mut fresh = Runtime::new();
    let mut cx = fresh.context();
    cx.eval("prelude.js", prelude).unwrap();
    let want = shown(&mut cx, read);
    assert!(want.contains(",d800,"), "{want}");
    let mut copied = Runtime::new();
    copied.set_template(template);
    let mut cx = copied.context();
    assert_eq!(shown(&mut cx, read), want);
}

/// What a test keeps for a native function, which a template has no way to copy.
struct Kept;

impl luna_js::heap::Accounted for Kept {
    const SIZE: u64 = 32;
}

impl luna_js::heap::Trace for Kept {
    type Holds = luna_js::heap::Nothing;
    const KIND: luna_js::heap::Kind = luna_js::heap::Kind::Internal;

    fn trace(&self, _: &mut luna_js::heap::Tracer<'_>) {}
}

#[test]
fn a_template_holds_no_external_buffer_and_no_native_function_without_host_data_to_copy() {
    let mut memory = vec![0u8; 4];
    let start = memory.as_mut_ptr();
    let refused = Template::build(Limits::default(), |cx| {
        // SAFETY: `memory` outlives the build.
        let buffer = cx.external_buffer(unsafe { External::new(start, 4, false) });
        cx.set_global("lent", buffer);
        Ok(())
    });
    let why = refused.err().expect("an external buffer is refused");
    assert!(why.contains("external buffer"), "{why}");
    let refused = Template::build(Limits::default(), |cx| {
        let kept = cx.heap.alloc(Kept);
        let f = cx.native_function("keeper", 0, refuse, kept.into());
        cx.set_global("keeper", f.into());
        Ok(())
    });
    let why = refused
        .err()
        .expect("a native function with data of its own is refused");
    assert!(why.contains("keeper"), "{why}");
    drop(memory);
}
