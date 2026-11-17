//! What compiled code needs of JavaScript's numbers beside the conversions the engine shares:
//! float stores, and Number-to-string by the name compiled code calls.

/// `x` as a script's store into an `f64` field writes it: every NaN as the NaN literal's bits
/// (a NaN's sign and payload are whatever the last operation left, which differs between
/// engines and compilers).
pub fn store_f64(x: f64) -> f64 {
    // The literal through `black_box`: LLVM may take the NaN an operation gives `x` to be the
    // literal's and fold `if x.is_nan() { NAN } else { x }` to `x`, where the CPU's has a sign.
    if x.is_nan() {
        std::hint::black_box(f64::NAN)
    } else {
        x
    }
}

/// `x` as a script's store into an `f32` field writes it, NaN as `store_f64`'s.
pub fn store_f32(x: f32) -> f32 {
    if x.is_nan() {
        std::hint::black_box(f32::NAN)
    } else {
        x
    }
}

/// `String(x)`: Number::toString as the interpreter writes it, the fewest digits that read
/// back as `x`.
pub fn num_to_string(x: f64) -> String {
    luna_js_num::number_to_string(x)
}
