//! One call of a built-in over a large array allocates little past the memory cap: the
//! process's peak resident memory, inside the heap and out, grows by a small multiple of
//! the cap at most. Linux only, and alone in its binary, its tests one at a time, as the
//! peak is the process's.

#![cfg(target_os = "linux")]

use luna_js::limits::Terminated;
use luna_js::testing::Host;
use std::sync::{Mutex, MutexGuard};

/// Held by each test, so that no other runs while it measures the peak.
static ALONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A field of `/proc/self/status`, in KiB.
fn status(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(field)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

unsafe extern "C" {
    /// glibc's: gives the memory freed back to the system.
    fn malloc_trim(pad: usize) -> i32;
}

/// Gives freed memory back and forgets the process's peak resident memory, so the next
/// peak is measured from now and memory freed before is not reused unseen.
fn reset_peak() {
    // SAFETY: glibc's malloc_trim takes any size and only releases free memory.
    unsafe { malloc_trim(0) };
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}

#[test]
fn one_call_over_a_large_array_stays_within_a_few_caps_of_memory() {
    let _alone = alone();
    const ROOM: u64 = 32 << 20;
    // Calls that make a key, a string, a descriptor or an entry for each element, or
    // change each element; the last two change the array.
    let works = [
        "Object.getOwnPropertyDescriptors(a);",
        "Object.getOwnPropertyNames(a);",
        "Object.keys(a);",
        "Object.values(a);",
        "Object.entries(a);",
        "Object.assign({}, a);",
        "Object.defineProperties({}, Object.getOwnPropertyDescriptors(a));",
        "Object.isFrozen(a);",
        "Object.seal(a);",
        "Object.freeze(a);",
    ];
    let mut grew = Vec::new();
    for work in works {
        let mut host = Host::new();
        host.run(
            "setup.js",
            "var a = []; for (var i = 0; i < 2e6; i++) a.push(0);",
        )
        .unwrap();
        host.rt.collect();
        host.rt.heap.set_cap(Some(host.rt.heap.accounted() + ROOM));
        reset_peak();
        let before = status("VmHWM:").max(status("VmRSS:"));
        let ended = host.run("work.js", work);
        let grown = status("VmHWM:").saturating_sub(before) << 10;
        if let Err(thrown) = ended {
            assert_eq!(thrown.terminated, Some(Terminated::Memory), "{work}");
        }
        println!("{work} grew the peak by {} MiB", grown >> 20);
        // Measured: at most 46 MiB of 32 MiB of room; 455 MiB before each key charged
        // inside the loop and the list of keys was counted.
        if grown >= 4 * ROOM {
            grew.push(format!("{work} {} MiB", grown >> 20));
        }
    }
    // Compiling text: the parse, the analysis and the code of 20 MB of statements, and of
    // 2 MB, whose text a function's constructor has room to make.
    let works = [
        ("eval(text);", 2e6),
        ("(0, eval)(text);", 2e6),
        ("Function(text);", 2e6),
        ("Function(text);", 2e5),
    ];
    for (work, repeats) in works {
        let mut host = Host::new();
        let setup = format!("var text = 'a=[1,2,3];'.repeat({repeats});");
        host.run("setup.js", &setup).unwrap();
        host.rt.collect();
        host.rt.heap.set_cap(Some(host.rt.heap.accounted() + ROOM));
        reset_peak();
        let before = status("VmHWM:").max(status("VmRSS:"));
        let ended = host.run("work.js", work);
        let grown = status("VmHWM:").saturating_sub(before) << 10;
        let thrown = ended.expect_err(work);
        assert_eq!(thrown.terminated, Some(Terminated::Memory), "{work}");
        println!(
            "{work} of {repeats} statements grew the peak by {} MiB",
            grown >> 20
        );
        // Measured: nothing; 57 MiB when the text was made before its room was taken.
        if grown >= ROOM {
            grew.push(format!("{work} {} MiB", grown >> 20));
        }
    }
    assert!(grew.is_empty(), "{grew:#?}");
}

/// An embedder that resolves every specifier to one small module.
struct OneModule;

impl luna_js::embed::Host for OneModule {
    fn load_module(
        &mut self,
        _: &str,
        _: &str,
        _: &[(String, String)],
    ) -> Result<luna_js::embed::ModuleSource, String> {
        Ok(luna_js::embed::ModuleSource {
            name: "leaf.js".to_string(),
            text: "export const x = 0;".to_string(),
        })
    }
}

#[test]
fn the_specifiers_of_imports_are_not_kept() {
    let _alone = alone();
    const ROOM: u64 = 32 << 20;
    let mut host = Host::new();
    host.rt.set_host(Box::new(OneModule));
    host.run("setup.js", "var base = './'.repeat(25000);")
        .unwrap();
    host.rt.collect();
    host.rt.heap.set_cap(Some(host.rt.heap.accounted() + ROOM));
    reset_peak();
    let before = status("VmHWM:").max(status("VmRSS:"));
    // 5,000 specifiers of 50 KB, each another one.
    let imports =
        "var p = base; for (var i = 0; i < 5000; i++) { p = './' + p; import(p + 'leaf.js'); }";
    host.run("imports.js", imports).unwrap();
    let grown = status("VmHWM:").saturating_sub(before) << 10;
    // Measured: 250 MB when a table of the requests kept each specifier.
    assert!(grown < 4 * ROOM, "{} MiB", grown >> 20);
}

#[test]
fn a_compile_the_cap_lets_through_stays_a_tenth_under_the_cap() {
    let _alone = alone();
    const ROOM: u64 = 32 << 20;
    // The text that takes the most memory a byte to compile of those measured: arrow
    // functions in an array. Each length either fits the room its arena and its code take
    // under the cap, and compiles, or does not, and ends out of memory where it got to.
    let mut compiled = Vec::new();
    let mut over = Vec::new();
    for parts in [600, 400, 330, 260, 200, 150] {
        let length = ROOM / parts;
        for work in ["Function(text);", "eval(text);"] {
            let mut host = Host::new();
            let setup = format!("var text = '[' + 'a=>a,'.repeat({}) + ']';", length / 5);
            host.run("setup.js", &setup).unwrap();
            host.rt.collect();
            host.rt.heap.set_cap(Some(host.rt.heap.accounted() + ROOM));
            reset_peak();
            let before = status("VmHWM:").max(status("VmRSS:"));
            let ended = host.run("work.js", work);
            let grown = status("VmHWM:").saturating_sub(before) << 10;
            let what = match ended {
                Ok(_) => "compiled",
                Err(thrown) => {
                    assert_eq!(thrown.terminated, Some(Terminated::Memory), "{work}");
                    "refused"
                }
            };
            if what == "compiled" {
                compiled.push(format!("{work} of {length} bytes"));
            }
            let each = grown / length;
            println!("{work} of {length} bytes {what}: the peak grew {each} bytes a byte");
            if grown >= ROOM / 10 * 9 {
                over.push(format!("{work} of {length} bytes: {} KiB", grown >> 10));
            }
        }
    }
    // Measured (Intel Core i5-14490F, debug): 296 to 344 bytes a byte for a text that
    // compiled, where the arena held 231 bytes of room a byte and the code 77; the cap let a
    // text of a 400th of it through. The shortest texts compile; none that compiles takes
    // the process within a tenth of the cap.
    let shortest = ROOM / 600;
    assert!(
        compiled.contains(&format!("eval(text); of {shortest} bytes")),
        "{compiled:?}"
    );
    assert!(
        compiled.contains(&format!("Function(text); of {shortest} bytes")),
        "{compiled:?}"
    );
    assert!(over.is_empty(), "{over:#?}");
}

/// How much the peak grows while `work` ends out of memory, after `setup`, under `room`.
fn grown_out_of_memory(setup: &str, work: &str, room: u64) -> u64 {
    let mut host = Host::new();
    host.run("setup.js", setup).unwrap();
    host.rt.collect();
    host.rt.heap.set_cap(Some(host.rt.heap.accounted() + room));
    reset_peak();
    let before = status("VmHWM:").max(status("VmRSS:"));
    let thrown = host.run("work.js", work).expect_err(work);
    let grown = status("VmHWM:").saturating_sub(before) << 10;
    assert_eq!(thrown.terminated, Some(Terminated::Memory), "{work}");
    grown
}

#[test]
fn a_functions_constructor_makes_text_of_lone_surrogates_only_with_room_for_it() {
    let _alone = alone();
    // Each lone surrogate is three bytes of the text.
    const UNITS: u64 = 4 << 20;
    let setup = format!("var text = '\\uD800'.repeat({UNITS});");
    // No room for the text: it is not made.
    let grown = grown_out_of_memory(&setup, "Function(text);", 3 * UNITS - (1 << 20));
    println!(
        "without room for the text the peak grew {} MiB",
        grown >> 20
    );
    assert!(grown < 4 << 20, "{} MiB", grown >> 20);
    // Room for the text: it is made, and its first character is a syntax error.
    let mut host = Host::new();
    host.run("setup.js", &setup).unwrap();
    host.rt.collect();
    host.rt
        .heap
        .set_cap(Some(host.rt.heap.accounted() + 3 * UNITS + (1 << 20)));
    reset_peak();
    let before = status("VmHWM:").max(status("VmRSS:"));
    let thrown = host.run("work.js", "Function(text);").unwrap_err();
    let grown = status("VmHWM:").saturating_sub(before) << 10;
    println!("with room for the text the peak grew {} MiB", grown >> 20);
    assert_eq!(thrown.terminated, None);
    assert!(host.describe(&thrown).starts_with("SyntaxError"));
    assert!(grown < 3 * UNITS + (4 << 20), "{} MiB", grown >> 20);
}
