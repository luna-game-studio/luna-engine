//! Hostile headers: a frame over the size cap fails before anything is allocated for it, and
//! reading a file allocates nothing that grows with the frame it declares.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use luna_video::Media;

mod common;
use common::declaring;

/// Counts the bytes each thread allocates.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED.with(|a| a.set(a.get() + layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What `f` returns and the bytes it allocated on this thread.
fn allocated_by<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.with(Cell::get);
    let out = f();
    (out, ALLOCATED.with(Cell::get) - before)
}

#[test]
fn frames_over_8k_fail_without_allocating_for_them() {
    for (w, h) in [
        (16384, 16384),
        (8192, 8192),
        (8192 + 16, 16),
        (16, 8192 + 16),
    ] {
        let file = declaring(w, h);
        let (media, bytes) = allocated_by(|| Media::parse(&file));
        assert!(media.is_err(), "{w} x {h}");
        assert!(bytes < 1 << 20, "{w} x {h}: {bytes} bytes allocated");
    }
}

#[test]
fn reading_a_tiny_file_declaring_8k_allocates_no_frame_buffers() {
    let file = declaring(7680, 4320);
    let (media, bytes) = allocated_by(|| Media::parse(&file));
    let video = media.unwrap().video.unwrap();
    assert_eq!((video.info.pic_width, video.info.pic_height), (7680, 4320));
    // One 8K plane alone would be 33 MB.
    assert!(bytes < 1 << 20, "{bytes} bytes allocated");
}
