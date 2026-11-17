//! What a parse takes from its budget: room for its memory before it allocates, at the
//! capacity of what it allocates, and a unit of fuel a byte of text as it reads; a budget
//! that refuses ends the parse with its reason, holding no more than it took.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use luna_js::syntax::{Arena, Budget, Context, Error, Exhausted, Goal, Source, parse};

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

/// One test at a time: the counts are the process's.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A budget with limits that records what it was asked for.
#[derive(Default)]
struct Recording {
    room: Option<usize>,
    fuel: Option<u64>,
    stop_at: Option<u64>,
    taken: usize,
    charged: u64,
    largest_charge: u64,
    /// The first refusal, and how many there were.
    refused: Option<Exhausted>,
    refusals: usize,
    asked_after_refusal: bool,
}

impl Recording {
    fn refuse(&mut self, why: Exhausted) {
        self.refused = self.refused.or(Some(why));
        self.refusals += 1;
    }
}

impl Budget for Recording {
    fn take(&mut self, bytes: usize) -> Result<(), Exhausted> {
        self.asked_after_refusal |= self.refused.is_some();
        if self.room.is_some_and(|room| self.taken + bytes > room) {
            self.refuse(Exhausted::Memory);
            return Err(Exhausted::Memory);
        }
        self.taken += bytes;
        Ok(())
    }

    fn charge(&mut self, units: u64) -> Result<(), Exhausted> {
        self.asked_after_refusal |= self.refused.is_some();
        if self.stop_at.is_some_and(|at| self.charged + units > at) {
            self.refuse(Exhausted::Stopped);
            return Err(Exhausted::Stopped);
        }
        if self.fuel.is_some_and(|fuel| self.charged + units > fuel) {
            self.refuse(Exhausted::Fuel);
            return Err(Exhausted::Fuel);
        }
        self.charged += units;
        self.largest_charge = self.largest_charge.max(units);
        Ok(())
    }
}

/// A program of every kind of node the arena and the tables hold, `copies` times over.
fn program(copies: usize) -> String {
    let mut text = String::from("'use strict';\n");
    for copy in 0..copies {
        text.push_str(&format!(
            "function f{copy}(a, {{ b, c: [d = 1, ...e] }}, ...rest) {{\n\
             \x20 const \\u0067{copy} = `x${{a + b}}y${{c}}z`, r = /a(b|c)*d/giu;\n\
             \x20 let s = 'a\\x41\\u{{1F600}}\\n', o = {{ a, [b]: c, get g() {{ return 1; }}, ...d }};\n\
             \x20 outer: for (const [k, v] of Object.entries(o)) {{ inner: while (k) {{ continue outer; }} }}\n\
             \x20 class C{copy} extends Object {{ #p = 1; static #q() {{}} m() {{ return this.#p + C{copy}.#q; }} }}\n\
             \x20 try {{ ({{ a, b }} = o); [a, b] = [b, a]; }} catch ({{ message }}) {{ /* a comment */ }}\n\
             \x20 return async (x, y = 2) => await x?.[y] ?? (y ** 2 > 1 ? y : -y);\n\
             }}\n"
        ));
    }
    text
}

/// Parses `text` as a script with `budget`: how it ended, the room the arena took, and
/// the most the process allocated during the parse over what it held before.
fn parse_counting(text: &str, budget: &mut Recording) -> (Result<(), Error>, usize, usize) {
    let source = Source::new(text).unwrap();
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let arena = Arena::new();
    let result = parse(&arena, &source, Goal::Script, &Context::default(), budget).map(|_| ());
    let peak = PEAK.load(Ordering::Relaxed) - before;
    let taken = arena.taken();
    drop(arena);
    (result, taken, peak)
}

#[test]
fn the_arena_takes_room_for_each_chunk_at_its_capacity() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // Many nodes; and many names, whose table is larger than a step of the arena.
    let names: Vec<String> = (0..100_000).map(|name| format!("a{name}")).collect();
    for text in [program(400), format!("var {};", names.join(", "))] {
        let mut budget = Recording::default();
        let (result, taken, peak) = parse_counting(&text, &mut budget);
        assert_eq!(result, Ok(()));
        // Everything the parse allocated it took room for first: the arena's chunks, at
        // the size the allocator gave them, and the tables beside it.
        assert!(
            peak <= budget.taken,
            "{peak} bytes allocated, {} taken",
            budget.taken
        );
        assert!(taken <= budget.taken);
        // And not much more: the steps of room run at most a step ahead of the chunks.
        assert!(
            budget.taken <= 2 * peak + (64 << 10),
            "{} taken for {peak}",
            budget.taken
        );
        println!(
            "{} bytes of text: {} taken, {peak} allocated",
            text.len(),
            budget.taken
        );
    }
}

#[test]
fn no_room_ends_the_parse_with_memory_and_frees_what_it_took() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let text = program(400);
    for room in [0, 1 << 10, 16 << 10, 100 << 10, 1 << 20] {
        let before = LIVE.load(Ordering::Relaxed);
        let mut budget = Recording {
            room: Some(room),
            ..Recording::default()
        };
        let (result, _, peak) = parse_counting(&text, &mut budget);
        assert_eq!(
            result,
            Err(Error::Exhausted(Exhausted::Memory)),
            "{room} bytes of room"
        );
        assert_eq!(
            (budget.refused, budget.refusals),
            (Some(Exhausted::Memory), 1)
        );
        assert!(
            !budget.asked_after_refusal,
            "the parse went on after the refusal"
        );
        // At most the room, and the error that says so; the test harness's own work on
        // other threads may move the counts by a few bytes, a chunk of the arena by 8 KiB.
        assert!(
            peak <= budget.taken + 1024,
            "{peak} allocated in {} taken",
            budget.taken
        );
        assert!(
            LIVE.load(Ordering::Relaxed).abs_diff(before) <= 1024,
            "{room}: what the parse took is freed"
        );
    }
}

#[test]
fn the_lexer_charges_a_unit_a_byte_as_it_passes_tokens() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // Texts that bind and refer to no name, whose analysis charges nothing. Reading again
    // (a directive in strict code, an arrow's cover, a regular expression or a template's
    // part read again) charges nothing twice.
    let literals =
        "[1, 'a\\x41', `t${2}u`, /r(e)g/giu, { 'k': 0x1f, 2: 3.5e1 }, (4) ** 2 >>> 1];\n";
    let texts = [
        literals.repeat(500),
        "(function () { 'a'; 'use strict'; return 10 })".to_string(),
        "(() => 1 / 2 / 3)(); [/=/g, `a${1}c${2}e`]; // the end".to_string(),
        "  /* only trivia */  \n  ".to_string(),
    ];
    for text in texts {
        let mut budget = Recording::default();
        let (result, _, _) = parse_counting(&text, &mut budget);
        assert_eq!(result, Ok(()), "{text}");
        assert_eq!(budget.charged, text.len() as u64, "{text}");
    }
    // A unit at a time, as the tokens pass: no charge is much larger than a token.
    let mut budget = Recording::default();
    parse_counting(&program(50), &mut budget).0.unwrap();
    assert!(
        budget.largest_charge <= 64,
        "a charge of {}",
        budget.largest_charge
    );
}

#[test]
fn out_of_fuel_ends_the_parse_where_it_got_to() {
    let _one = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let text = program(400);
    for fuel in [0, 1, 1000, text.len() as u64 / 2, text.len() as u64 - 1] {
        let mut budget = Recording {
            fuel: Some(fuel),
            ..Recording::default()
        };
        let (result, _, _) = parse_counting(&text, &mut budget);
        assert_eq!(
            result,
            Err(Error::Exhausted(Exhausted::Fuel)),
            "{fuel} units"
        );
        assert_eq!(
            (budget.refused, budget.refusals),
            (Some(Exhausted::Fuel), 1)
        );
        assert!(
            !budget.asked_after_refusal,
            "the parse went on after the refusal"
        );
        // Where it got to: within a token of the fuel.
        assert!(
            fuel - budget.charged <= 64,
            "{} of {fuel} charged",
            budget.charged
        );
    }
    // The embedder's stop ends the parse as a stop, not as an error of the text.
    let mut budget = Recording {
        stop_at: Some(500),
        ..Recording::default()
    };
    let (result, _, _) = parse_counting(&text, &mut budget);
    assert_eq!(result, Err(Error::Exhausted(Exhausted::Stopped)));
}
