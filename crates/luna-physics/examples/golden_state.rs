//! The golden-state scene as a module that exports its per-frame state hashes, for comparing a
//! wasm32 build against a native one.

#[path = "../tests/golden/scene.rs"]
mod scene;

/// Runs `frames` frames and returns a pointer to that many `u64` state hashes (leaked).
#[unsafe(no_mangle)]
pub extern "C" fn golden_frame_hashes(frames: u32) -> *const u64 {
    scene::frame_hashes(frames).leak().as_ptr()
}
