/// Number of worker threads background tasks and parallel queries share.
pub fn thread_count() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    return rayon::current_num_threads();
    #[cfg(target_arch = "wasm32")]
    return 1;
}

/// Runs `f` in the background. Without threads (wasm32) it runs right away on the caller.
pub fn spawn_task(f: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    rayon::spawn(f);
    #[cfg(target_arch = "wasm32")]
    f();
}
