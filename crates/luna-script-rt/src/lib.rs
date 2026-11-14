//! What Rust compiled from a script module's TypeScript needs to mean what the TypeScript
//! means.

mod num;

pub use num::{js_round, max, min, num_to_string, to_int32, to_uint32};
