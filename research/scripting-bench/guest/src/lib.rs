//! The suite as a wasm guest. Exports take pointers into the guest's own memory; the one import
//! is `env.host_add`.

#![allow(clippy::missing_safety_doc)]

use bench_core::reference;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn host_add(a: i32, b: i32) -> i32;
}

#[cfg(not(target_arch = "wasm32"))]
unsafe fn host_add(a: i32, b: i32) -> i32 {
    reference::host_add(a, b)
}

static mut SCRATCH: Vec<u8> = Vec::new();
static mut GC: Option<reference::Gc> = None;

/// A buffer of `size` bytes, valid until the next call; the host copies chunk columns into it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn alloc(size: i32) -> *mut u8 {
    // SAFETY: the guest is single-threaded and the buffer is only handed to the host.
    unsafe {
        let s = &mut *std::ptr::addr_of_mut!(SCRATCH);
        if s.len() < size as usize {
            s.resize(size as usize, 0);
        }
        s.as_mut_ptr()
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn integrate(n: i32, pos: *mut f32, vel: *const f32, dt: f32) {
    let n = n as usize;
    // SAFETY: the host wrote `3n` floats at each pointer.
    let (pos, vel) = unsafe {
        (
            std::slice::from_raw_parts_mut(pos, 3 * n),
            std::slice::from_raw_parts(vel, 3 * n),
        )
    };
    reference::integrate(pos, vel, n, dt);
}

#[unsafe(no_mangle)]
pub extern "C" fn mandel(w: i32, h: i32, maxit: i32) -> i64 {
    reference::mandel(w, h, maxit)
}

#[unsafe(no_mangle)]
pub extern "C" fn host_loop(n: i32) -> i64 {
    let mut s = 0;
    for _ in 0..n {
        // SAFETY: a plain import.
        s = unsafe { host_add(s, 1) };
    }
    s as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn cb(x: i32) -> i32 {
    x + 1
}

#[unsafe(no_mangle)]
pub extern "C" fn gc_frame(frame: i32) -> f64 {
    // SAFETY: single-threaded guest.
    let gc = unsafe { &mut *std::ptr::addr_of_mut!(GC) };
    gc.get_or_insert_with(Default::default).frame(frame)
}
