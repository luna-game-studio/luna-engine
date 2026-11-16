//! What Rust compiled from a script module's TypeScript needs to mean what the TypeScript
//! means: JavaScript's number conversions where Rust's differ, faults that carry their
//! TypeScript site, and the call, chunk and values that cross to the host through the host
//! table (`luna-abi`).

mod call;
mod heap;
mod num;

pub use call::{
    Call, Chunk, Entity, Events, Fault, MAX_NESTED, Nested, Plain, Reader, SCRIPT_STACK,
    STACK_MARGIN, Throw, Writer, bytes, entity_result, finish, rust_failed, stack_left, zeroed,
};
pub use heap::{Heap, Held, JsArray, JsMap, JsValue, MAX_LEN, MapKey, Ref, Walk, index};
/// The transcendental functions compiled code calls, the ones `luna.math` ports.
pub use libm;
/// JavaScript's number conversions, the ones the engine itself calls.
pub use luna_js_num::{
    hypot, is_integer, js_round, max, min, pow, sign, to_int8, to_int16, to_int32, to_uint8,
    to_uint16, to_uint32, truthy,
};
pub use num::{num_to_string, store_f32, store_f64};
