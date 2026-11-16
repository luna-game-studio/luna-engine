//! Shared memory between agents: a `SharedArrayBuffer`'s bytes shared by runtimes on other
//! threads, `Atomics` on them, `Atomics.wait` and `notify` across threads, `waitAsync`
//! settling through the job queue and the host's timer, and the bytes' accounting.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use luna_js::embed::{Host as Embedder, SharedBytes, Timer};
use luna_js::heap::Value;
use luna_js::limits::Terminated;
use luna_js::object::{Descriptor, Flags};
use luna_js::testing::Host;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(host: &mut Host, source: &str) -> String {
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// The bytes of the shared buffer the global `name` of `host` holds.
fn bytes_of(host: &mut Host, name: &str) -> SharedBytes {
    let (global, key) = (host.rt.global(), host.rt.name(name));
    let value = host
        .rt
        .get(&global, key.atom(), &global.clone().into())
        .unwrap();
    host.rt.shared_bytes(&value).expect("a SharedArrayBuffer")
}

/// A new runtime on this thread whose global `sab` is a `SharedArrayBuffer` over `bytes`.
fn holding(bytes: &SharedBytes) -> Host {
    let mut host = Host::new();
    let buffer = host.rt.shared_array_buffer(bytes);
    let (global, key) = (host.rt.global(), host.rt.name("sab"));
    let property = Descriptor::data(Value::from(buffer), Flags::ALL);
    host.rt
        .define_own_property(&global, &key, &property)
        .unwrap();
    host
}

#[test]
fn a_shared_buffer_is_shared_between_runtimes_on_two_threads() {
    let mut host = Host::new();
    printed(
        &mut host,
        "var sab = new SharedArrayBuffer(8); new Int32Array(sab)[0] = 42;",
    );
    let bytes = bytes_of(&mut host, "sab");
    let other = thread::spawn(move || {
        let mut host = holding(&bytes);
        printed(
            &mut host,
            "var a = new Int32Array(sab); print(a[0]); a[1] = 7;",
        )
    });
    assert_eq!(other.join().unwrap(), "42\n");
    assert_eq!(printed(&mut host, "print(new Int32Array(sab)[1]);"), "7\n");
}

#[test]
fn atomics_add_on_one_lane_from_eight_threads_loses_no_update() {
    let mut host = Host::new();
    printed(&mut host, "var sab = new SharedArrayBuffer(16);");
    let bytes = bytes_of(&mut host, "sab");
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let bytes = bytes.clone();
            thread::spawn(move || {
                let mut host = holding(&bytes);
                let source = "var a = new Int32Array(sab), b = new Uint8Array(sab, 8);
                              for (var i = 0; i < 20000; i++) { Atomics.add(a, 0, 1); Atomics.sub(b, 1, 1); }";
                printed(&mut host, source);
            })
        })
        .collect();
    threads
        .into_iter()
        .for_each(|thread| thread.join().unwrap());
    let source = "print(Atomics.load(new Int32Array(sab), 0), new Uint8Array(sab)[9]);";
    // 160,000 times 255 modulo 256.
    assert_eq!(printed(&mut host, source), "160000 0\n");
}

#[test]
fn atomics_wait_wakes_on_notify_from_another_agent_and_returns_ok() {
    let mut host = Host::new();
    printed(
        &mut host,
        "var sab = new SharedArrayBuffer(8); var a = new Int32Array(sab);",
    );
    let bytes = bytes_of(&mut host, "sab");
    let waiter = thread::spawn(move || {
        let mut host = holding(&bytes);
        host.rt.set_can_block(true);
        printed(&mut host, "print(Atomics.wait(new Int32Array(sab), 0, 0));")
    });
    // Each notify wakes no one until the other thread waits.
    let source = "var woken; while ((woken = Atomics.notify(a, 0, 1)) === 0) {} print(woken);";
    assert_eq!(printed(&mut host, source), "1\n");
    assert_eq!(waiter.join().unwrap(), "ok\n");
}

#[test]
fn atomics_wait_returns_timed_out_after_its_timeout() {
    let mut host = Host::new();
    host.rt.set_can_block(true);
    let started = Instant::now();
    let source = "var a = new Int32Array(new SharedArrayBuffer(8));
                  print(Atomics.wait(a, 0, 0, 50), Atomics.wait(a, 0, 1, 50), Atomics.wait(a, 0, 0, 0));";
    assert_eq!(
        printed(&mut host, source),
        "timed-out not-equal timed-out\n"
    );
    assert!(started.elapsed() >= Duration::from_millis(50));
}

#[test]
fn atomics_wait_throws_a_type_error_in_a_runtime_that_cannot_block() {
    let mut host = Host::new();
    let source = "var a = new Int32Array(new SharedArrayBuffer(8));
                  for (var v of [0, 1]) try { Atomics.wait(a, 0, v, 0); } catch (e) { print(e.constructor.name); }
                  print(Atomics.notify(a, 0));";
    assert_eq!(printed(&mut host, source), "TypeError\nTypeError\n0\n");
}

#[test]
fn a_waiting_runtime_stops_when_its_terminator_is_called_and_burns_no_fuel() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let waiter = thread::spawn(move || {
        let mut host = Host::new();
        host.rt.set_can_block(true);
        host.rt.refuel(1_000_000);
        sender.send(host.rt.terminator()).unwrap();
        let source = "var a = new Int32Array(new SharedArrayBuffer(8)); Atomics.wait(a, 0, 0);";
        let ended = host.run("test.js", source).unwrap_err().terminated;
        (ended, host.rt.fuel_used())
    });
    let terminator = receiver.recv().unwrap();
    thread::sleep(Duration::from_millis(100));
    let stopped = Instant::now();
    terminator.stop();
    let (ended, used) = waiter.join().unwrap();
    assert_eq!(ended, Some(Terminated::Stopped));
    assert!(
        stopped.elapsed() < Duration::from_millis(50),
        "{:?}",
        stopped.elapsed()
    );
    assert!(used < 10_000, "{used} units");
}

#[test]
fn wait_async_settles_on_notify_through_the_job_queue() {
    let mut host = Host::new();
    let source = "var sab = new SharedArrayBuffer(8), a = new Int32Array(sab);
                  var r = Atomics.waitAsync(a, 0, 0); print(r.async, r.value instanceof Promise);
                  r.value.then(function (v) { print('settled', v); });
                  Promise.resolve().then(function () { print('first job'); });
                  print(Atomics.notify(a, 0)); print('script ends');
                  var n = Atomics.waitAsync(a, 0, 1); print(n.async, n.value);
                  var t = Atomics.waitAsync(a, 0, 0, 0); print(t.async, t.value);";
    let expected =
        "true true\n1\nscript ends\nfalse not-equal\nfalse timed-out\nfirst job\nsettled ok\n";
    assert_eq!(printed(&mut host, source), expected);

    // Notified from another thread: the settlement waits for the runtime to take it.
    printed(
        &mut host,
        "var r2 = Atomics.waitAsync(a, 0, 0); r2.value.then(function (v) { print('across', v); });",
    );
    assert!(host.rt.has_waits());
    let bytes = bytes_of(&mut host, "sab");
    let notified = thread::spawn(move || {
        let mut host = holding(&bytes);
        printed(&mut host, "print(Atomics.notify(new Int32Array(sab), 0));")
    });
    assert_eq!(notified.join().unwrap(), "1\n");
    assert!(host.rt.wait_for_settlement(Duration::from_secs(5)));
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "across ok\n");
    assert!(!host.rt.has_waits());
}

/// A host whose timer keeps what it is given, for the test to run.
struct Timers(Arc<Mutex<Vec<(f64, Timer)>>>);

impl Embedder for Timers {
    fn timer(&mut self, after_ms: f64, timer: Timer) {
        self.0.lock().unwrap().push((after_ms, timer));
    }
}

#[test]
fn wait_async_settles_timed_out_through_the_host_timer_and_never_without_one() {
    let source = "var a = new Int32Array(new SharedArrayBuffer(8));
                  Atomics.waitAsync(a, 0, 0, 10).value.then(function (v) { print('settled', v); });
                  Atomics.waitAsync(a, 0, 0).value.then(function (v) { print('notified', v); });";
    let mut host = Host::new();
    let timers = Arc::new(Mutex::new(Vec::new()));
    host.rt.set_host(Box::new(Timers(timers.clone())));
    assert_eq!(printed(&mut host, source), "");
    let mut given = std::mem::take(&mut *timers.lock().unwrap());
    assert_eq!(given.len(), 1);
    let (after, timer) = given.pop().unwrap();
    assert_eq!(after, 10.0);
    host.rt.run_timer(timer);
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "settled timed-out\n");
    assert_eq!(
        printed(&mut host, "print(Atomics.notify(a, 0));"),
        "1\nnotified ok\n"
    );

    // Without a timer the host never settles a finite timeout.
    let mut host = Host::new();
    assert_eq!(printed(&mut host, source), "");
    assert!(!host.rt.wait_for_settlement(Duration::from_millis(30)));
    host.rt.run_jobs().unwrap();
    assert_eq!(host.take_output(), "");
    assert!(host.rt.has_waits());
}

#[test]
fn bigint64_atomics_operate_on_whole_64_bit_lanes() {
    let mut host = Host::new();
    let source = "var b = new BigInt64Array(new SharedArrayBuffer(16)), u = new BigUint64Array(b.buffer);
                  print(Atomics.add(b, 0, 2n ** 32n + 1n), Atomics.load(b, 0));
                  print(Atomics.sub(b, 0, 2n ** 33n), Atomics.load(b, 0), Atomics.load(u, 0));
                  print(Atomics.compareExchange(b, 1, 0n, -(2n ** 63n)), Atomics.load(b, 1));
                  print(Atomics.compareExchange(b, 1, 0n, 5n), Atomics.exchange(u, 1, 2n ** 64n + 3n), Atomics.load(u, 1));
                  print(Atomics.xor(u, 0, 2n ** 63n), Atomics.and(b, 0, 2n ** 40n - 1n), Atomics.or(b, 0, 1n << 50n), Atomics.load(b, 0));
                  print(Atomics.store(b, 0, 2n ** 64n - 1n), Atomics.load(b, 0));
                  try { Atomics.add(b, 0, 1); } catch (e) { print(e.constructor.name); }";
    let expected = "0 4294967297\n\
                    4294967297 -4294967295 18446744069414584321\n\
                    0 -9223372036854775808\n\
                    -9223372036854775808 9223372036854775808 3\n\
                    18446744069414584321 9223372032559808513 1095216660481 1126995123503105\n\
                    18446744073709551615 -1\n\
                    TypeError\n";
    assert_eq!(printed(&mut host, source), expected);
}

#[test]
fn atomics_on_a_non_shared_buffer_work_and_wait_on_it_throws() {
    let mut host = Host::new();
    host.rt.set_can_block(true);
    let source = "var a = new Int32Array(4);
                  print(Atomics.add(a, 0, 5), Atomics.sub(a, 0, 2), Atomics.compareExchange(a, 0, 3, 9), Atomics.load(a, 0));
                  print(Atomics.store(a, 1, -0), Atomics.store(a, 2, 3.9), Atomics.exchange(a, 2, 1), Atomics.notify(a, 0), Atomics.isLockFree(4));
                  try { Atomics.wait(a, 0, 9, 0); } catch (e) { print(e.constructor.name); }
                  try { Atomics.waitAsync(a, 0, 9, 0); } catch (e) { print(e.constructor.name); }
                  try { Atomics.add(new Float64Array(1), 0, 1); } catch (e) { print(e.constructor.name); }
                  try { Atomics.add(new Uint8ClampedArray(1), 0, 1); } catch (e) { print(e.constructor.name); }
                  try { Atomics.wait(new Int16Array(new SharedArrayBuffer(4)), 0, 0, 0); } catch (e) { print(e.constructor.name); }
                  try { Atomics.load(a, 4); } catch (e) { print(e.constructor.name); }";
    let expected = "0 5 3 9\n0 3 3 0 true\nTypeError\nTypeError\nTypeError\nTypeError\nTypeError\nRangeError\n";
    assert_eq!(printed(&mut host, source), expected);
}

#[test]
fn a_growable_shared_buffer_grows_for_every_agent_and_never_shrinks() {
    let mut host = Host::new();
    let source =
        "var sab = new SharedArrayBuffer(4, { maxByteLength: 64 }); var t = new Int32Array(sab);";
    printed(&mut host, source);
    let bytes = bytes_of(&mut host, "sab");
    let other = thread::spawn(move || {
        let mut host = holding(&bytes);
        let source = "print(sab.byteLength, sab.growable, sab.maxByteLength); sab.grow(32);
                      try { sab.grow(8); } catch (e) { print(e.constructor.name); }
                      new Int32Array(sab)[7] = 9; print(sab.byteLength);";
        printed(&mut host, source)
    });
    assert_eq!(other.join().unwrap(), "4 true 64\nRangeError\n32\n");
    let source = "print(sab.byteLength, t.length, t[7]);";
    assert_eq!(printed(&mut host, source), "32 8 9\n");
}

#[test]
fn a_shared_buffers_bytes_are_freed_when_the_last_runtime_drops_it() {
    let mut host = Host::new();
    printed(&mut host, "var sab = new SharedArrayBuffer(8);");
    let bytes = bytes_of(&mut host, "sab");
    assert_eq!(bytes.holders(), 2);
    let other = {
        let bytes = bytes.clone();
        thread::spawn(move || {
            let mut host = holding(&bytes);
            drop(bytes);
            printed(&mut host, "new Int8Array(sab)[0] = 1;");
            drop(host);
        })
    };
    other.join().unwrap();
    assert_eq!(bytes.holders(), 2);
    printed(&mut host, "sab = null;");
    host.rt.collect();
    assert_eq!(bytes.holders(), 1);
}

#[test]
fn a_shared_buffers_bytes_are_accounted_once_in_each_runtime_that_holds_it() {
    let mut host = Host::new();
    host.rt.collect();
    let before = host.rt.heap.accounted();
    printed(&mut host, "var sab = new SharedArrayBuffer(1 << 20);");
    host.rt.collect();
    let made = host.rt.heap.accounted() - before;
    assert!((1 << 20..(1 << 20) + 4096).contains(&made), "{made}");
    // A growable one is counted at its maximum, which it is allocated at.
    let before = host.rt.heap.accounted();
    printed(
        &mut host,
        "var g = new SharedArrayBuffer(8, { maxByteLength: 1 << 20 });",
    );
    host.rt.collect();
    let growable = host.rt.heap.accounted() - before;
    assert!(
        (1 << 20..(1 << 20) + 4096).contains(&growable),
        "{growable}"
    );
    let bytes = bytes_of(&mut host, "sab");
    let accounted = host.rt.heap.accounted();
    let other = thread::spawn(move || {
        let mut host = Host::new();
        host.rt.collect();
        let before = host.rt.heap.accounted();
        let buffer = host.rt.shared_array_buffer(&bytes);
        let held = host.rt.heap.accounted() - before;
        drop(buffer);
        held
    });
    let held = other.join().unwrap();
    assert!((1 << 20..(1 << 20) + 4096).contains(&held), "{held}");
    assert_eq!(host.rt.heap.accounted(), accounted);
}

#[test]
fn an_overlapping_copy_between_two_buffers_over_one_block_reads_before_it_writes() {
    let mut host = Host::new();
    printed(&mut host, "var s1 = new SharedArrayBuffer(10000);");
    let bytes = bytes_of(&mut host, "s1");
    let s2 = host.rt.shared_array_buffer(&bytes);
    let (global, key) = (host.rt.global(), host.rt.name("s2"));
    let property = Descriptor::data(Value::from(s2), Flags::ALL);
    host.rt
        .define_own_property(&global, &key, &property)
        .unwrap();
    let source = "var a = new Uint8Array(s1), b = new Uint8Array(s2);
                  function reset() { for (var i = 0; i < 10000; i++) a[i] = i & 255; }
                  function wrong(shift) {
                    var bad = 0;
                    for (var i = shift; i < 8000 + shift; i++) if (a[i] !== ((i - shift) & 255)) bad++;
                    return bad;
                  }
                  reset(); a.set(b.subarray(0, 8000), 1); print(wrong(1));
                  var species = {}; species[Symbol.species] = function (n) { return new Uint8Array(s1, 1, n); };
                  reset(); b.constructor = species; b.slice(0, 8000);
                  var nonzero = 0; for (var i = 1; i < 8001; i++) if (a[i] !== 0) nonzero++;
                  print(nonzero);";
    // ECMA-262's slice copies a byte at a time from the first, so each byte it wrote is read
    // again: every byte it copies is the first one, 0.
    assert_eq!(printed(&mut host, source), "0\n0\n");
}

#[test]
fn stopping_a_runtime_does_not_walk_the_other_waits_of_the_process() {
    // 200,000 waits of another runtime are pending while this one is stopped: the stop finds
    // this runtime's blocked thread without walking them (3 ms with them walked).
    let mut others = Host::new();
    let source = "var ia = new Int32Array(new SharedArrayBuffer(4 << 20));
                  for (var i = 0; i < 200000; i++) Atomics.waitAsync(ia, i, 0);";
    printed(&mut others, source);
    let mut host = Host::new();
    let terminator = host.rt.terminator();
    let mut fastest = Duration::MAX;
    for _ in 0..5 {
        let stopping = Instant::now();
        terminator.stop();
        fastest = fastest.min(stopping.elapsed());
    }
    assert!(fastest < Duration::from_micros(500), "{fastest:?}");
    assert_eq!(
        host.run("test.js", "1").unwrap_err().terminated,
        Some(Terminated::Stopped)
    );
    drop(others);
}
