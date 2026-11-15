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

/// Runs `setup`, then `work` under a cap of 16 MiB over what the setup left; returns how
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
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let ended = host
        .run("work.js", work)
        .map(drop)
        .map_err(|thrown| thrown.terminated);
    (ended, PEAK.load(Ordering::Relaxed) - before)
}

/// Each work ends, done or out of memory, with the host holding at most twice the cap more.
fn assert_bounded(setup: &str, works: &[&str]) {
    for work in works {
        let (ended, peak) = peak_during(setup, work);
        assert!(
            matches!(ended, Ok(()) | Err(Some(Terminated::Memory))),
            "{work}: {ended:?}"
        );
        assert!(
            peak < 2 * CAP as usize,
            "{work}: the host held {} MiB more",
            peak >> 20
        );
    }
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
