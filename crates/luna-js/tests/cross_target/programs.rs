//! Fixed programs and what running them counts: the fuel each used, the depth a recursion
//! reached, the accounted size and the cycle passes, and where memory ran out. Compiled into
//! the native test and into the wasm32 module, so the two counts can be compared.

use luna_js::Completion;
use luna_js::heap::Value;
use luna_js::limits::{Limits, Terminated};
use luna_js::object::{Call, Descriptor, Flags};
use luna_js::testing::Host;

/// Programs that loop, call, close over, build strings, objects and lists of keys, throw,
/// convert numbers, compute with BigInts, parse and print JSON, compute with dates, and
/// compile and match regular expressions, change the case of strings and normalize them, and
/// format with Intl when it is built in.
pub const PROGRAMS: [&str; 12] = [
    "var s = 0; for (var i = 0; i < 10000; i++) { for (var j = 0; j < 10; j++) s += j; }",
    "function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); } fib(18);",
    "var add = function (a) { return function (b) { return a + b; }; };
     var n = 0; for (var i = 0; i < 5000; i++) n = add(i)(n);",
    "var s = ''; for (var i = 0; i < 3000; i++) s += i + ','; var t = s + s; t.length;",
    "var o = {}; for (var i = 0; i < 3000; i++) o['k' + i] = { i: i };
     var keys = Object.keys(o); var a = []; for (var k in o) a.push(k); a.join();",
    "var lines = 0; function f(d) { if (d) return f(d - 1); try { null.x; } catch (e) { lines += e.stack.length; } }
     for (var i = 0; i < 200; i++) f(20);",
    "var n = 0; for (var i = 0; i < 3000; i++) n += parseFloat('1.5e' + (i % 300)) + +('' + i) + parseInt('ff', 16);",
    "var f = 1n; for (var i = 1n; i < 400n; i++) f *= i; var t = f.toString(7); var g = BigInt(String(f)) / (f >> 300n); t.length;",
    "var o = []; for (var i = 0; i < 500; i++) o.push({ i: i, s: 'v\\u00e9' + i, a: [i, -i / 3, true, null] });
     var t = JSON.stringify(o, null, 2); var back = JSON.parse(t, function (k, v) { return typeof v === 'number' ? v * 2 : v; });
     JSON.stringify(back, ['i', 'a']).length;",
    "var n = 0; for (var i = 0; i < 2000; i++) { var d = new Date(Date.UTC(1900 + i % 300, i % 12, i % 28 + 1, i % 24));
     n += d.getDay() + Date.parse(d.toString()) / 1e9 + d.toISOString().length; d.setMonth(d.getMonth() + 7); n += d.getTime() % 1000; }",
    "var text = 'Stra\\u00dfe \\u03a3a\\u03a3 2024-05 ab'.repeat(100), n = 0;
     for (var i = 0; i < 50; i++) { var r = new RegExp('(?<y>\\\\d{4})-(\\\\d\\\\d)|\\\\p{L}+' + i, 'gu');
     n += text.replace(r, '[$<y>|$&]').length + text.split(/(\\s)/).length + (text.match(/(a|b)*c|\\w+/g) || []).length; }
     n += text.toUpperCase().length + text.toLowerCase().normalize('NFKD').length + /(a+)+$/.test('aaaaaaaaaaaaaaab');",
    "var n = 0; if (typeof Intl === 'object') for (var i = 0; i < 100; i++) {
     n += new Intl.NumberFormat('de', { style: 'currency', currency: 'EUR' }).format(i * 1.5).length;
     n += new Intl.DateTimeFormat('zh-CN', { dateStyle: 'long', timeStyle: 'short', timeZone: 'Asia/Shanghai' }).format(i * 1e9).length;
     n += 'stra\\u00dfe'.localeCompare('strasse' + i, 'de') + 'i'.toLocaleUpperCase('tr').length;
     n += new Intl.ListFormat('en').format(['a', 'b' + i, 'c']).length + new Intl.RelativeTimeFormat('fr').format(-i, 'day').length;
     var parts = new Intl.Segmenter('en', { granularity: 'word' }).segment('one two ' + i); for (var k = 0; k < 4; k++) n += parts.containing(k).index;
     n += new Intl.DurationFormat('en').format({ hours: i, minutes: 3 }).length + new Intl.DisplayNames('en', { type: 'region' }).of('JP').length; }",
];

/// The fuel each of [`PROGRAMS`] used.
pub fn fuel_used() -> Vec<u64> {
    let used = |source: &str| {
        let mut host = Host::new();
        host.run("program.js", source).unwrap();
        host.rt.fuel_used()
    };
    PROGRAMS.into_iter().map(used).collect()
}

/// The fuel a program of every constructor used, with `blob` as Intl's data: the same blob
/// gives the same data natively and in wasm32.
#[cfg(feature = "intl")]
pub fn blob_fuel_used(blob: &[u8]) -> Vec<u64> {
    let data = std::sync::Arc::new(luna_js::intl::Data::from_blob(blob.to_vec()).unwrap());
    let source = "var n = 0, locales = ['en', 'zh-CN', 'fr-FR'];
     for (var i = 0; i < 30; i++) { var l = locales[i % 3];
     n += new Intl.DateTimeFormat(l, { dateStyle: 'full', timeStyle: 'long', timeZone: 'UTC' }).format(i * 1e9).length;
     n += new Intl.DateTimeFormat(l, { month: 'long', day: 'numeric', timeZone: 'UTC' }).formatRange(0, i * 1e9).length;
     n += new Intl.NumberFormat(l, { notation: 'compact', compactDisplay: 'long' }).format(i * 12345).length;
     n += new Intl.NumberFormat(l, { style: 'unit', unit: 'kilometer', unitDisplay: 'long' }).format(i).length;
     n += new Intl.ListFormat(l, { type: 'disjunction' }).format(['a', 'b' + i]).length;
     n += new Intl.Collator(l).compare('a' + i, 'b') + new Intl.RelativeTimeFormat(l).format(-i, 'day').length;
     n += new Intl.DisplayNames(l, { type: 'region' }).of('JP').length + new Intl.DurationFormat(l).format({ hours: i }).length;
     n += new Intl.PluralRules(l).select(i).length + Intl.DateTimeFormat.supportedLocalesOf(locales).length; }";
    let mut host = Host::new();
    host.rt.set_intl_data(data);
    host.run("program.js", source).unwrap();
    let n = global(&mut host, "n");
    vec![host.rt.fuel_used(), n]
}

/// The global `name` as an integer.
fn global(host: &mut Host, name: &str) -> u64 {
    let (global, key) = (host.rt.global(), host.rt.name(name));
    let value = host.rt.get(&global, key.atom(), &global.clone().into());
    value.unwrap().as_number().unwrap() as u64
}

/// How deep a recursion went before the stack overflowed: of calls from bytecode with the
/// default stack and with 10,000 slots, and of re-entries from native code.
pub fn recursion_depths() -> Vec<u64> {
    let calls = "var depth = 0; function down(a, b) { depth++; down(a, b); }
        try { down(); } catch (e) {}";
    let reentries = "var depth = 0; var o = { get x() { depth++; return this.x; } };
        try { o.x; } catch (e) {}";
    let mut depths = Vec::new();
    for (source, stack_slots) in [
        (calls, Limits::default().stack_slots),
        (calls, 10_000),
        (reentries, Limits::default().stack_slots),
    ] {
        let mut host = Host::with_limits(Limits {
            stack_slots,
            ..Limits::default()
        });
        host.run("program.js", source).unwrap();
        depths.push(global(&mut host, "depth"));
    }
    depths
}

/// The accounted size after a program that leaves cycles behind, the cycle passes that ran,
/// and the size once a pass is asked for.
pub fn accounted_and_passes() -> Vec<u64> {
    let mut host = Host::new();
    let source = "var kept = [];
        for (var i = 0; i < 20000; i++) {
            var a = { i: i }; var b = { a: a, s: 'x' + i }; a.b = b;
            if (i % 100 == 0) kept.push(b);
        }";
    host.run("program.js", source).unwrap();
    let (size, passes) = (host.rt.heap.accounted(), host.rt.heap.passes());
    host.rt.collect();
    vec![size, passes, host.rt.heap.accounted()]
}

/// Where a program that keeps what it makes ran out of a 1 MiB cap: the round it was in,
/// and the accounted size then.
pub fn out_of_memory() -> Vec<u64> {
    let mut host = Host::with_limits(Limits {
        memory: Some(1 << 20),
        ..Limits::default()
    });
    let source = "var kept = []; var i = 0; for (;; i++) kept.push({ i: i, s: 'item ' + i });";
    let thrown = host.run("program.js", source).unwrap_err();
    assert_eq!(thrown.terminated, Some(Terminated::Memory));
    vec![global(&mut host, "i"), host.rt.heap.accounted()]
}

/// The address of a local of this native function: where the Rust stack is.
fn stack_pointer(_: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let here = 0u8;
    Ok(Value::number(
        std::hint::black_box(&here) as *const u8 as usize as f64,
    ))
}

/// The bytes of the Rust stack a re-entry takes, over 200 re-entries through a getter.
pub fn reentry_stack() -> u64 {
    let mut host = Host::new();
    let function = host
        .rt
        .native_function("sp", 0, stack_pointer, Value::UNDEFINED);
    let (global, key) = (host.rt.global(), host.rt.name("sp"));
    let value = Descriptor::data(function.into(), Flags::ALL);
    host.rt.define_own_property(&global, &key, &value).unwrap();
    let source = "var at = [];
        var o = { get x() { at.push(sp()); if (at.length < 201) return this.x; } };
        o.x; var bytes = at[0] - at[200];";
    host.run("program.js", source).unwrap();
    global_of(&mut host, "bytes") / 200
}

fn global_of(host: &mut Host, name: &str) -> u64 {
    global(host, name)
}

/// Generators: the fuel a program of generators used, the accounted size with a thousand
/// of them suspended, and how deep resumes nested in resumes went before the stack ran out.
pub fn generators() -> Vec<u64> {
    let mut host = Host::new();
    let source = "
        function* counter(n) { for (var i = 0; i < n; i++) { var sent = yield i; if (sent) i += sent; } return n; }
        function* outer() { var r = yield* counter(50); yield r; }
        var total = 0;
        for (var round = 0; round < 200; round++) for (var v of outer()) total += v;
        var suspended = [];
        for (var k = 0; k < 1000; k++) { var g = counter(k + 1); g.next(); suspended.push(g); }
        var depth = 0;
        function* nested() { depth++; nested().next(); yield; }
        try { nested().next(); } catch (e) {}";
    host.run("program.js", source).unwrap();
    let (fuel, size) = (host.rt.fuel_used(), host.rt.heap.accounted());
    vec![fuel, size, global(&mut host, "depth")]
}

/// The job queue: the jobs queued and the fuel used by promises, async functions and an
/// async generator, and the accounted size with a thousand async functions awaiting.
pub fn jobs() -> Vec<u64> {
    let mut host = Host::new();
    let queued = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let count = queued.clone();
    host.rt.on_job_queued(move || count.set(count.get() + 1));
    let source = "
        var total = 0;
        async function add(n) { var a = await n; var b = await Promise.resolve(a + 1); return a + b; }
        async function* each(n) { for (var i = 0; i < n; i++) yield await i; }
        (async function () {
            for (var round = 0; round < 50; round++) {
                total += await add(round);
                for await (var v of each(10)) total += v;
                total += (await Promise.all([1, add(2), Promise.resolve(3)])).length;
            }
        })();
        var waiting = []; var release;
        var gate = new Promise(function (resolve) { release = resolve; });
        for (var k = 0; k < 1000; k++) waiting.push((async function () { await gate; return k; })());";
    host.run("program.js", source).unwrap();
    let size = host.rt.heap.accounted();
    host.run("release.js", "release(); total;").unwrap();
    vec![
        queued.get(),
        host.rt.fuel_used(),
        size,
        global(&mut host, "total"),
    ]
}

/// Shared memory in a runtime that asks to block: whether `Atomics.wait` threw, whether
/// `$262.agent` exists, and what `Atomics` operations and a grown shared buffer give.
pub fn shared_memory() -> Vec<u64> {
    let mut host = Host::new();
    host.rt.set_can_block(true);
    host.install_262();
    let source = "
        var a = new Int32Array(new SharedArrayBuffer(8, { maxByteLength: 16 }));
        var threw = 0; try { Atomics.wait(a, 0, 1, 0); } catch (e) { threw = e instanceof TypeError ? 1 : 2; }
        var agent = typeof $262.agent === 'undefined' ? 0 : 1;
        Atomics.add(a, 0, 5); Atomics.store(a, 1, 7); a.buffer.grow(16);
        var sum = Atomics.load(a, 0) + Atomics.exchange(a, 1, 0) * 10 + a.length * 100;";
    host.run("program.js", source).unwrap();
    vec![
        global(&mut host, "threw"),
        global(&mut host, "agent"),
        global(&mut host, "sum"),
    ]
}

/// The deepest parses: for each of the nests that take the most stack a unit, nested to the
/// bound of the tree's depth, the bytes of stack its parse took; `u64::MAX` for a parse
/// that failed.
pub fn syntax_stack() -> Vec<u64> {
    use luna_js::syntax::{
        Arena, Context, FUNCTION_UNITS, Goal, MAX_DEPTH, Source, Unbounded, parse,
    };
    // What comes before, what opens a level, what is inside the deepest, what closes a
    // level, and its units.
    let nests: [(&str, &str, &str, &str, u32); 10] = [
        ("", "(", "1", ")", 1),
        ("", "f(", "1", ")", 1),
        ("", "[", "1", "]", 1),
        ("", "`${", "1", "}`", 1),
        ("x = ", "{a:", "1", "}", 1),
        ("", "function f() {", "", "}", FUNCTION_UNITS),
        ("", "a => ", "1", "", FUNCTION_UNITS),
        ("", "{", "", "}", 1),
        ("", "", "f", "()", 1),
        ("", "", "a", "&&a", 1),
    ];
    nests
        .iter()
        .map(|(head, open, inner, close, units)| {
            let depth = (MAX_DEPTH / units) as usize - 1;
            let text = format!("{head}{}{inner}{}", open.repeat(depth), close.repeat(depth));
            let source = Source::new(&text).unwrap();
            let arena = Arena::new();
            match parse(
                &arena,
                &source,
                Goal::Script,
                &Context::default(),
                &mut Unbounded,
            ) {
                Ok(parsed) => parsed.stack_used as u64,
                Err(_) => u64::MAX,
            }
        })
        .collect()
}

/// The stack a runtime runs on: the address of a local of this function, where the stack
/// starts in wasm32, which grows down from its size; then how many re-entries from native
/// code a recursion opened, 1 when it ended in a `RangeError`, and 1 when code nested as deep
/// as the compiler takes it compiled (brackets 1,020 deep, object literals 500).
pub fn stack() -> Vec<u64> {
    let here = 0u8;
    let top = std::hint::black_box(&here) as *const u8 as u64;
    let mut host = Host::new();
    let source = "var depth = 0, range = 0, compiled = 0;
        var o = { get x() { depth++; return this.x; } };
        try { o.x; } catch (e) { range = e instanceof RangeError ? 1 : 0; }
        Function('return ' + '('.repeat(1020) + '1' + ')'.repeat(1020));
        Function('return ' + '{ a: '.repeat(500) + '1' + ' }'.repeat(500));
        compiled = 1;";
    host.run("program.js", source).unwrap();
    let mut counts = vec![top];
    counts.extend(["depth", "range", "compiled"].map(|name| global(&mut host, name)));
    counts
}
