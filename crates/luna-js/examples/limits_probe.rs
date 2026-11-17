//! The programs whose limits are counted, as a module that exports what each count is, for
//! comparing a wasm32 build with a native one.

#[path = "../tests/cross_target/programs.rs"]
mod programs;

/// The counts, as a pointer to their number followed by the counts (leaked).
fn export(counts: Vec<u64>) -> *const u64 {
    let mut all = vec![counts.len() as u64];
    all.extend(counts);
    all.leak().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn fuel_used() -> *const u64 {
    export(programs::fuel_used())
}

#[unsafe(no_mangle)]
pub extern "C" fn recursion_depths() -> *const u64 {
    export(programs::recursion_depths())
}

#[unsafe(no_mangle)]
pub extern "C" fn accounted_and_passes() -> *const u64 {
    export(programs::accounted_and_passes())
}

#[unsafe(no_mangle)]
pub extern "C" fn out_of_memory() -> *const u64 {
    export(programs::out_of_memory())
}

#[unsafe(no_mangle)]
pub extern "C" fn reentry_stack() -> *const u64 {
    export(vec![programs::reentry_stack()])
}

#[unsafe(no_mangle)]
pub extern "C" fn generators() -> *const u64 {
    export(programs::generators())
}

#[unsafe(no_mangle)]
pub extern "C" fn jobs() -> *const u64 {
    export(programs::jobs())
}

#[unsafe(no_mangle)]
pub extern "C" fn shared_memory() -> *const u64 {
    export(programs::shared_memory())
}

#[unsafe(no_mangle)]
pub extern "C" fn syntax_stack() -> *const u64 {
    export(programs::syntax_stack())
}

#[unsafe(no_mangle)]
pub extern "C" fn stack() -> *const u64 {
    export(programs::stack())
}

/// Room for `len` bytes the caller fills (leaked).
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    vec![0u8; len].leak().as_mut_ptr()
}

/// The counts of a program of every Intl constructor with the blob at `ptr` as its data.
///
/// # Safety
///
/// `ptr` is `len` bytes from [`alloc`], which the caller filled.
#[cfg(feature = "intl")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn blob_fuel_used(ptr: *const u8, len: usize) -> *const u64 {
    // SAFETY: the caller's promise.
    let blob = unsafe { std::slice::from_raw_parts(ptr, len) };
    export(programs::blob_fuel_used(blob))
}
