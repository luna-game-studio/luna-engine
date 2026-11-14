//! What Rust compiled from a script module's TypeScript needs to mean what the TypeScript
//! means: JavaScript's number conversions where Rust's differ, faults that carry their
//! TypeScript site, and the call, chunk and values that cross to the host through the host
//! table (`luna-abi`).

mod call;
mod num;

pub use call::{Call, Chunk, Entity, Fault, Reader, Throw, Writer, finish};
pub use num::{js_round, max, min, num_to_string, to_int32, to_uint32};
