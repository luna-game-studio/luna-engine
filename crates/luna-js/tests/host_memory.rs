//! What a script under a memory cap makes the host allocate: the cap bounds the host's
//! memory too, not only the size the heap accounts, so a built-in checks the room for a
//! list or a text before it builds it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use luna_js::limits::{Limits, Terminated};
use luna_js::testing::Host;

/// The system allocator, counting the bytes live and the most live since the last reset.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout is passed on unchanged.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the pointer and layout are the caller's, from an earlier `alloc`.
        unsafe { System.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's pointer, layout and new size are passed on unchanged.
        let moved = unsafe { System.realloc(pointer, layout, size) };
        if !moved.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// One measurement at a time: the counts are the process's.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

const CAP: u64 = 16 * 1024 * 1024;

/// Runs `setup`, then `work` under a cap of 16 MiB over what the setup left and 50 million
/// units of fuel, which a work ends long before when what it holds counts; returns how
/// the work ended and the most the host allocated during it, over what it held before.
fn peak_during(setup: &str, work: &str) -> (Result<(), Option<Terminated>>, usize) {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut host = Host::with_limits(Limits::default());
    host.run("setup.js", setup).unwrap();
    host.rt.collect();
    let cap = host.rt.heap.accounted() + CAP;
    host.rt.heap.set_cap(Some(cap));
    host.rt.refuel(50_000_000);
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let ended = host
        .run("work.js", work)
        .map(drop)
        .map_err(|thrown| thrown.terminated);
    (ended, PEAK.load(Ordering::Relaxed) - before)
}

/// Each work ends, done or out of memory, with the host holding less than twice the cap
/// more.
fn assert_bounded(setup: &str, works: &[&str]) {
    let mut failed = Vec::new();
    for work in works {
        let (ended, peak) = peak_during(setup, work);
        if !matches!(ended, Ok(()) | Err(Some(Terminated::Memory))) {
            failed.push(format!("{work}: {ended:?}"));
        } else if peak >= 2 * CAP as usize {
            failed.push(format!("{work}: the host held {} MiB more", peak >> 20));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn listing_the_keys_of_a_long_string_checks_the_room_for_them_first() {
    // Keys too many for their list, and keys whose list fits and whose strings do not.
    for setup in ["var s = 'a'.repeat(4e6);", "var s = 'a'.repeat(8e5);"] {
        assert_bounded(
            setup,
            &[
                "Object.keys(new String(s));",
                "Object.getOwnPropertyNames(s);",
                "Object.values(s);",
                "Object.entries(s);",
                "Object.assign({}, s);",
                "Object.getOwnPropertyDescriptors(s);",
                "for (var k in s) {}",
                "Object.freeze(new String(s));",
                "Object.isFrozen(Object.preventExtensions(new String(s)));",
            ],
        );
    }
}

#[test]
fn stringify_keeps_one_property_list_however_deep_it_goes() {
    // A list of 20,000 keys, 1,000 objects deep.
    let setup = "
        var list = []; for (var i = 0; i < 20000; i++) list.push('k' + i);
        var o = {}, p = o; for (var i = 0; i < 1000; i++) { p.k0 = {}; p = p.k0; }";
    assert_bounded(setup, &["JSON.stringify(o, list);"]);
}

#[test]
fn a_built_in_reading_a_long_text_checks_the_room_for_its_copies_first() {
    let setup = "var blank = ' '.repeat(1 << 24), ones = '1'.repeat(1 << 24),
        plain = 'a'.repeat(1 << 24), number = '1' + '0'.repeat(1 << 24);";
    assert_bounded(
        setup,
        &[
            "unescape(plain);",
            "decodeURI(plain);",
            "decodeURIComponent(plain);",
            "BigInt(blank);",
            "1n == ones;",
            "Number(ones);",
            "Number(blank);",
            "parseFloat(ones);",
            "parseInt(ones);",
            "JSON.parse(number);",
        ],
    );
}

#[test]
fn json_parse_counts_the_elements_of_every_open_array() {
    // 4,000 elements in each of 4,000 open arrays, none of them 4,096 long.
    assert_bounded(
        "var text = ('[' + '1,'.repeat(4000)).repeat(4000) + '1' + ']'.repeat(4000);",
        &["JSON.parse(text);"],
    );
}

#[test]
fn stringify_checks_the_room_after_each_closing_indent() {
    // The opening indents of 1,700 arrays in one another take 14 MB, under the cap, and
    // the closing ones as much again; 32 KiB of the room taken first keeps the text that
    // fits under 16 MiB, where its buffer would double.
    let setup = "var deep = []; for (var i = 0; i < 1700; i++) deep = [deep];";
    let work = "var pad = 'x'.repeat(32768); JSON.stringify(deep, null, 10);";
    let (ended, peak) = peak_during(setup, work);
    assert_eq!(ended, Err(Some(Terminated::Memory)));
    // 32 MiB while the closing indents went unchecked.
    assert!(
        peak < 3 * CAP as usize / 2,
        "the host held {} MiB more",
        peak >> 20
    );
}

#[test]
fn repeat_to_well_formed_escape_and_encode_build_their_result_once() {
    // A result of 12 MB, and of 6 MB: the host holds little more than it.
    for (work, size) in [
        ("var r = 'abcdefgh'.repeat(1.5e6);", 12_000_000),
        ("var r = 'ab\\u0101'.repeat(1e6);", 6_000_000),
        ("var r = lone.toWellFormed();", 6_000_000),
        ("var r = escape(plain);", 6_000_000),
        ("var r = encodeURI(plain);", 6_000_000),
        ("var r = encodeURIComponent(plain);", 6_000_000),
    ] {
        let setup = "var lone = '\\ud800'.repeat(3e6), plain = 'a'.repeat(6e6);";
        let (ended, peak) = peak_during(setup, work);
        assert_eq!(ended, Ok(()), "{work}");
        assert!(
            peak < size * 5 / 4,
            "{work}: the host held {} MiB more",
            peak >> 20
        );
    }
}

#[test]
fn the_counting_allocator_counts_what_is_live_and_its_peak() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // The test harness's other threads allocate and free a little meanwhile: a few KiB
    // against the MiB counted here.
    const SIZE: usize = 1 << 20;
    const SLACK: usize = 1 << 16;
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let mut bytes = vec![0u8; SIZE / 4];
    bytes.resize(SIZE, 1);
    assert!(LIVE.load(Ordering::Relaxed) + SLACK >= before + SIZE);
    drop(bytes);
    assert!(PEAK.load(Ordering::Relaxed) + SLACK >= before + SIZE);
    assert!(LIVE.load(Ordering::Relaxed) < before + SLACK);
}

#[test]
fn a_long_numeric_text_is_read_in_place() {
    // 8 Mi digits, and as many blanks before one: each reads as Node and QuickJS read it
    // without a copy of its own size.
    let setup = "var ones = '1'.repeat(1 << 23), wide = '\\u2000'.repeat(1 << 22) + '7',
        blank = ' '.repeat(1 << 23) + '1', out = [];";
    let works = [
        "out.push(Number(ones), +ones, ones * 1, Math.max(ones), Number(blank), Number(wide));",
        "out.push(JSON.parse(ones), parseFloat(ones), parseInt(ones), parseInt(blank, 16));",
        "out.push(1n == ones, 1n < ones, 1n == blank);",
        "try { BigInt(ones); } catch (e) { out.push(e.name); }",
    ];
    let mut failed = Vec::new();
    for work in works {
        let (ended, peak) = peak_during(setup, &format!("{work} print(out.join());"));
        if ended != Ok(()) || peak >= 1 << 20 {
            failed.push(format!(
                "{work}: {ended:?}, the host held {} KiB more",
                peak >> 10
            ));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_replacement_checks_the_room_as_its_template_expands() {
    // Each template expands to 64 Mi code units, four times the cap.
    let setup = "var s = 'a'.repeat(1 << 14), b = s + 'b', all = '$&'.repeat(1 << 12),
        before = '$`'.repeat(1 << 12), group = '$1'.repeat(1 << 12),
        named = '$<n>'.repeat(1 << 12);";
    assert_bounded(
        setup,
        &[
            "s.replace(/.+/, all);",
            "s.replace(s, all);",
            "s.replaceAll(s, all);",
            "b.replace(/b/, before);",
            "b.replace('b', before);",
            "s.replace(/(a+)/, group);",
            "s.replace(/(?<n>a+)/, named);",
        ],
    );
}

#[test]
fn case_conversion_and_normalization_stop_at_the_room_for_their_result() {
    // Results and the lists that make them two to six times the cap.
    let setup = "var ligature = '\\uFB03'.repeat(1 << 22), dotted = '\\u0130'.repeat(1 << 22),
        wide = '\\uFDFA'.repeat(1 << 20);";
    assert_bounded(
        setup,
        &[
            "ligature.toUpperCase();",
            "dotted.toLowerCase();",
            "ligature.toLocaleUpperCase('tr');",
            "dotted.toLocaleLowerCase('lt');",
            "wide.normalize('NFKD');",
            "wide.normalize('NFKC');",
        ],
    );
}

#[test]
fn the_source_of_a_regexp_checks_the_room_as_it_grows() {
    // A class of 12 Mi line feeds, each written as two characters: 24 MiB.
    let setup = "var re = new RegExp('[' + '\\n'.repeat(12 << 20) + ']');";
    assert_bounded(setup, &["re.source;", "String(re);"]);
}

#[cfg(feature = "intl")]
#[test]
fn a_list_format_checks_the_room_for_its_list_and_parts() {
    // Two million strings, from an array and from an iterator of four million.
    let setup = "var lf = new Intl.ListFormat('en'), list = []; for (var i = 0; i < 2000000; i++) list.push('ab');
        var n = 0, many = {}; many[Symbol.iterator] = function () { return { next: function () { n++; return n <= 4000000 ? { done: false, value: 'ab' } : { done: true }; } }; };";
    assert_bounded(
        setup,
        &[
            "lf.format(list);",
            "lf.formatToParts(list);",
            "lf.format(many);",
        ],
    );
}

#[cfg(feature = "intl")]
#[test]
fn a_locale_counts_by_its_size() {
    // A tag of 900 KB, its locale several MiB in the host.
    let setup =
        "var tag = 'en-x-' + 'a-'.repeat(450000) + 'a', one = new Intl.Locale(tag), tags = [];
        for (var i = 0; i < 40; i++) tags.push(tag + i);";
    assert_bounded(
        setup,
        &[
            "var kept = []; for (var i = 0; i < 200; i++) kept.push(new Intl.Locale(tag));",
            "var kept = []; for (var i = 0; i < 200; i++) kept.push(one.maximize());",
            "Intl.getCanonicalLocales(tags);",
        ],
    );
}

#[cfg(feature = "intl")]
#[test]
fn each_intl_object_is_accounted_at_least_what_the_host_holds_for_it() {
    let makes = [
        "new Intl.NumberFormat('en', { style: 'currency', currency: 'EUR', notation: 'compact' })",
        "new Intl.NumberFormat('en', { style: 'unit', unit: 'kilometer-per-hour', unitDisplay: 'long' })",
        "new Intl.PluralRules('en', { type: 'ordinal' })",
        "new Intl.Collator('de', { numeric: true })",
        "new Intl.DateTimeFormat('en', { dateStyle: 'full', timeStyle: 'full', timeZone: 'America/New_York' })",
        "new Intl.DateTimeFormat('ja', { year: 'numeric', month: 'long', day: 'numeric', weekday: 'long', hour: 'numeric', minute: 'numeric', second: 'numeric', fractionalSecondDigits: 3, timeZoneName: 'long', era: 'short' })",
        "new Intl.DateTimeFormat('zh-u-ca-chinese', { dateStyle: 'full', timeStyle: 'long', hourCycle: 'h11' })",
        "new Intl.DateTimeFormat('ar-u-nu-arab', { weekday: 'long', month: 'long', day: 'numeric', hour: 'numeric', dayPeriod: 'long', timeZone: 'Asia/Kolkata', timeZoneName: 'shortGeneric' })",
        "new Intl.ListFormat('en', { type: 'unit', style: 'narrow' })",
        "new Intl.RelativeTimeFormat('en', { numeric: 'auto' })",
        "new Intl.DisplayNames('en', { type: 'language' })",
        "new Intl.DurationFormat('en', { style: 'long' })",
        "new Intl.DurationFormat('fr', { style: 'digital' })",
        "new Intl.DurationFormat('ja', { years: 'long', hours: 'numeric', fractionalDigits: 9 })",
        "new Intl.Segmenter('th', { granularity: 'word' })",
        "new Intl.Locale('en-Latn-US-u-ca-gregory-nu-latn')",
    ];
    let mut failed = Vec::new();
    for make in makes {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut host = Host::with_limits(Limits::default());
        // One made first, so the data it loads once is not counted.
        host.run("setup.js", &format!("var kept = [{make}];"))
            .unwrap();
        host.rt.collect();
        let (live, accounted) = (LIVE.load(Ordering::Relaxed), host.rt.heap.accounted());
        let work = format!("for (var i = 0; i < 2000; i++) kept.push({make});");
        host.run("work.js", &work).unwrap();
        host.rt.collect();
        let held = LIVE.load(Ordering::Relaxed) - live;
        let counted = host.rt.heap.accounted() - accounted;
        println!(
            "{make}: the host holds {} B each, {} B accounted",
            held / 2000,
            counted / 2000
        );
        if held as u64 > counted {
            failed.push(format!("{make}: {held} B held, {counted} B accounted"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[cfg(feature = "intl")]
#[test]
fn a_comparison_checks_the_room_for_what_the_collator_holds() {
    // Two strings of 1 Mi code units each, of letters, marks, digits and contractions, and
    // two of 128 Ki whose comparison fits.
    let setup = "var c = new Intl.Collator('en'), n = new Intl.Collator('en', { numeric: true }), cs = new Intl.Collator('cs'), ja = new Intl.Collator('ja');
        var plain = 'a'.repeat(1 << 20), marks = 'a' + '\\u0301\\u0316'.repeat(1 << 19), tibetan = 'a' + '\\u0f73'.repeat(1 << 20), digits = '1'.repeat(1 << 20), ch = 'c'.repeat(1 << 20), long = '\\u30ab' + '\\u30fc'.repeat(1 << 20);";
    assert_bounded(
        setup,
        &[
            "c.compare(plain, plain + 'b');",
            "c.compare(marks, marks + 'b');",
            "c.compare(tibetan, tibetan + 'b');",
            "n.compare(digits, digits + '2');",
            "cs.compare(ch, ch + 'h');",
            "ja.compare(long, long + '\\u30ab');",
            "plain.localeCompare(plain + 'b');",
            "var m = marks.slice(0, 1 << 17); c.compare(m, m + 'b');",
            "var t = tibetan.slice(0, 1 << 17); ja.compare(t, t + 'b');",
        ],
    );
}

#[cfg(feature = "intl")]
#[test]
fn a_list_format_holds_no_more_for_each_element_than_it_takes_room_for() {
    // The room a list's format takes for each element of one code unit: two parts and two
    // copies of the text. The parts' objects are the heap's, held as plain objects are: a
    // script making as many is the measure of what they hold beyond what is accounted.
    const ROOM: usize = 2 * 192 + 6;
    const ELEMENTS: usize = 200_000;
    let setup = "var lf = new Intl.ListFormat('en'), list = []; for (var i = 0; i < 200000; i++) list.push('a');";
    let beyond = |work: &str| {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut host = Host::with_limits(Limits::default());
        host.run("setup.js", setup).unwrap();
        host.rt.collect();
        let (live, accounted) = (LIVE.load(Ordering::Relaxed), host.rt.heap.accounted());
        PEAK.store(live, Ordering::Relaxed);
        host.run("work.js", work).unwrap();
        let held = PEAK.load(Ordering::Relaxed) - live;
        let result = (host.rt.heap.accounted() - accounted) as usize;
        held.saturating_sub(result) / ELEMENTS
    };
    let objects = beyond(
        "var parts = []; for (var i = 0; i < 400000; i++) parts.push({ type: 'element', value: 'a' });",
    );
    let format = beyond("lf.format(list);");
    let parts = beyond("lf.formatToParts(list);");
    assert!(
        format <= ROOM && parts.saturating_sub(objects) <= ROOM,
        "format {format} B, formatToParts {parts} B, its objects {objects} B an element"
    );
}

#[test]
fn collections_and_what_holds_cells_weakly_count_what_they_hold_against_the_cap() {
    assert_bounded(
        "",
        &[
            "var m = new Map(); for (var i = 0; ; i++) m.set(i, i);",
            "var s = new Set(); for (var i = 0; ; i++) s.add('k' + i);",
            "var s = new Set([1]); s.union({ size: 1, has: function () {}, keys: function () {
                var n = 0; return { next: function () { return { value: n++, done: false }; } }; } });",
            "var n = 0; Object.groupBy({ [Symbol.iterator]: function () { return { next: function () {
                return { value: n, done: false }; } }; } }, function (v, i) { return i; });",
            "var n = 0; Map.groupBy({ [Symbol.iterator]: function () { return { next: function () {
                return { value: n, done: false }; } }; } }, function (v, i) { return i; });",
            "var keep = []; for (;;) { var k = {}; keep.push(k); new WeakMap().set(k, 1); }",
            "var keep = []; for (;;) { var k = {}; keep.push(k); new WeakRef(k); }",
            "var r = new FinalizationRegistry(function () {}), keep = [];
             for (;;) { var k = {}; keep.push(k); r.register(k, 1, k); }",
            // Weak maps whose 20,000 keys died, each left with the table it grew.
            "var maps = [];
             for (;;) {
                 var wm = new WeakMap(), keys = [];
                 for (var i = 0; i < 20000; i++) { var k = {}; keys.push(k); wm.set(k, 1); }
                 maps.push(wm); keys = null;
             }",
            // Registries whose 20,000 targets died, their cleanups never run.
            "var registries = [];
             for (;;) {
                 var r = new FinalizationRegistry(function () {}), keys = [];
                 for (var i = 0; i < 20000; i++) { var k = {}; keys.push(k); r.register(k, 1); }
                 registries.push(r); keys = null;
             }",
        ],
    );
}

#[test]
fn arrays_emptied_by_pop_splice_or_a_lower_length_hold_no_more_than_they_count() {
    let mut failed = Vec::new();
    for empty in ["while (a.length) a.pop();", "a.splice(0);", "a.length = 0;"] {
        let work = format!(
            "var keep = [];
             for (;;) {{ var a = []; for (var i = 0; i < 100000; i++) a.push(i); {empty} keep.push(a); }}"
        );
        // Out of fuel or of memory, either way with the host holding less than twice the cap.
        let (_, peak) = peak_during("", &work);
        if peak >= 2 * CAP as usize {
            failed.push(format!("{empty}: the host held {} MiB more", peak >> 20));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn each_wait_async_is_accounted_at_least_what_the_host_holds_for_it() {
    // Waits on one lane, and each on a lane of its own.
    let mut failed = Vec::new();
    for lane in ["0", "i"] {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut host = Host::with_limits(Limits::default());
        let setup =
            "var ia = new Int32Array(new SharedArrayBuffer(1 << 20)); Atomics.waitAsync(ia, 0, 0);";
        host.run("setup.js", setup).unwrap();
        host.rt.collect();
        let (live, accounted) = (LIVE.load(Ordering::Relaxed), host.rt.heap.accounted());
        let work = format!("for (var i = 1; i < 20001; i++) Atomics.waitAsync(ia, {lane}, 0);");
        host.run("work.js", &work).unwrap();
        host.rt.collect();
        let held = LIVE.load(Ordering::Relaxed) - live;
        let counted = host.rt.heap.accounted() - accounted;
        println!(
            "lane {lane}: the host holds {} B a wait, {} B accounted",
            held / 20000,
            counted / 20000
        );
        if held as u64 > counted {
            failed.push(format!("lane {lane}: {held} B held, {counted} B accounted"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn waits_without_end_stop_within_the_cap() {
    let (ended, peak) = peak_during(
        "var ia = new Int32Array(new SharedArrayBuffer(1 << 20));",
        "for (var i = 0; ; i++) Atomics.waitAsync(ia, i & 0x3ffff, 0);",
    );
    assert_eq!(ended, Err(Some(Terminated::Memory)));
    assert!(
        peak < CAP as usize + (CAP as usize >> 3),
        "{} MiB",
        peak >> 20
    );
}

#[test]
fn buffers_and_typed_arrays_check_the_room_before_they_allocate() {
    // A buffer made, resized, transferred or grown past the cap, and the lists a conversion,
    // a sort, a filter and `from` hold: each ends out of memory before the host holds more
    // than the cap.
    let works = [
        ("", "new ArrayBuffer(64 << 20);"),
        (
            "var b = new ArrayBuffer(0, { maxByteLength: 64 << 20 });",
            "b.resize(64 << 20);",
        ),
        ("var b = new ArrayBuffer(8);", "b.transfer(64 << 20);"),
        ("", "new SharedArrayBuffer(8, { maxByteLength: 64 << 20 });"),
        (
            "var u = new Uint8Array(4 << 20), f = new Float64Array(4 << 20);",
            "f.set(u);",
        ),
        ("var u = new Uint8Array(4 << 20);", "u.sort();"),
        (
            "var u = new Uint8Array(4 << 20);",
            "u.filter(Number.isInteger);",
        ),
        ("var u = new Uint8Array(4 << 20);", "Uint8Array.from(u);"),
        // A list that fits, held while the array it fills is made.
        ("var u = new Uint8Array(3 << 19);", "Float64Array.from(u);"),
    ];
    let mut failed = Vec::new();
    for (setup, work) in works {
        let (ended, peak) = peak_during(setup, work);
        // A list grows by doubling, so it may reach the cap before its room fails.
        if ended != Err(Some(Terminated::Memory)) || peak >= CAP as usize * 5 / 4 {
            failed.push(format!("{work}: {ended:?}, {} MiB", peak >> 20));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}
