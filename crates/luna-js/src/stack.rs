/// The Rust stack a thread needs to run a runtime at its default limits: its deepest
/// compile (1.0 MiB measured on x86-64) and `MAX_REENTRIES` re-entries (2 KiB each at
/// most), with room to spare. It fits the 2 MiB of Rust's spawned threads and of rayon's; a
/// web module that runs `luna-js` links with a stack this large and its own use on top. Kept
/// in a file of its own, which build scripts include.
pub const NATIVE_STACK: usize = 1792 << 10;
