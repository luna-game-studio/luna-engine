//! JavaScript's number operations where Rust spells them differently, with JavaScript's meaning.
//! One implementation for `luna-js` and for Rust compiled from scripts.

#![forbid(unsafe_code)]

mod dtoa;

/// The transcendental functions `Math` and compiled code call.
pub use libm;

pub use dtoa::{
    Form, IntegerText, Unit, integer_text, is_white_space, number_text, number_to_string,
    parse_float, parse_int, parse_literal, string_to_number, to_exponential, to_fixed,
    to_precision, to_radix_string,
};

/// `x` modulo 2^32 after truncation; NaN and the infinities are 0 (ECMA-262 ToUint32).
fn modulo_2_32(x: f64) -> u32 {
    if !x.is_finite() {
        return 0;
    }
    // Exact: `rem_euclid` of an integral f64 by 2^32 loses nothing.
    x.trunc().rem_euclid(4294967296.0) as u32
}

/// ToInt32 of `x`, as `x | 0`: modulo 2^32 into the signed range, where `as i32` saturates.
pub fn to_int32(x: f64) -> i32 {
    modulo_2_32(x) as i32
}

/// ToUint32 of `x`, as `x >>> 0` and a `u32` field's store.
pub fn to_uint32(x: f64) -> u32 {
    modulo_2_32(x)
}

/// `x` as a `Uint8Array` stores it: modulo 2^8 after truncation.
pub fn to_uint8(x: f64) -> u8 {
    modulo_2_32(x).to_le_bytes()[0]
}

/// `x` as an `Int8Array` stores it.
pub fn to_int8(x: f64) -> i8 {
    to_uint8(x).cast_signed()
}

/// `x` as a `Uint16Array` stores it: modulo 2^16 after truncation.
pub fn to_uint16(x: f64) -> u16 {
    let [a, b, _, _] = modulo_2_32(x).to_le_bytes();
    u16::from_le_bytes([a, b])
}

/// `x` as an `Int16Array` stores it.
pub fn to_int16(x: f64) -> i16 {
    to_uint16(x).cast_signed()
}

/// Whether `x` is truthy: neither ±0 nor NaN.
pub fn truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

/// `Math.sign(x)`: ±0 and NaN are themselves.
pub fn sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else {
        x.signum()
    }
}

/// `Number.isInteger(x)`.
pub fn is_integer(x: f64) -> bool {
    x.is_finite() && x.trunc() == x
}

/// `x ** y` and `Math.pow(x, y)` as `luna.math` computes them: `libm`'s `pow`, except that a
/// NaN exponent gives NaN, and so does ±1 to ±∞, as ECMA-262 says and C does not.
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 {
        1.0
    } else if y.is_nan() || (y.is_infinite() && x.abs() == 1.0) {
        f64::NAN
    } else {
        libm::pow(x, y)
    }
}

/// `Math.round(x)`: ties toward +∞ (`Math.round(-2.5)` is −2), and −0 for values in [−0.5, 0).
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    if (-0.5..0.0).contains(&x) {
        return -0.0;
    }
    let f = x.floor();
    // Exact below 2^52; above it `x` is an integer and the difference 0.
    if x - f >= 0.5 { f + 1.0 } else { f }
}

/// `Math.min(a, b)`: NaN if either is NaN, and −0 below +0.
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        // Equal zeros: −0 if either is.
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// `Math.max(a, b)`: NaN if either is NaN, and +0 above −0.
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { b } else { a }
    } else if a > b {
        a
    } else {
        b
    }
}

/// `Math.hypot(x, y)`. Never inlined, so `libm`'s `hypot` is compiled once, here, for any
/// arguments: copied into a crate where every call of a codegen unit passes −0 as `y`, it
/// compiled to a function that returns 0.
#[inline(never)]
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}

/// `x` rounded to the nearest IEEE 754 half-precision number, ties to even, as its bits:
/// what `Math.f16round` and a store into a `Float16Array` round to, from the double once
/// (official QuickJS's `tofp16`).
pub fn to_f16_bits(x: f64) -> u16 {
    let bits = x.to_bits();
    let sign = (bits >> 63) as u16;
    let a = bits & 0x7fff_ffff_ffff_ffff;
    let v = if a > 0x7ff0_0000_0000_0000 {
        0x7c01
    } else if a < 0x3f10_0000_0000_0000 {
        // Below 2^-14: a subnormal or zero.
        if a <= 0x3e60_0000_0000_0000 {
            0
        } else {
            let shift = 1051 - (a >> 52);
            let a = 1 << 52 | (a & ((1 << 52) - 1));
            let addend = ((a >> shift) & 1) + ((1 << (shift - 1)) - 1);
            ((a + addend) >> shift) as u16
        }
    } else {
        let a = a - 0x3f00_0000_0000_0000;
        let addend = ((a >> 42) & 1) + ((1 << 41) - 1);
        ((a + addend) >> 42).min(0x7c00) as u16
    };
    v | sign << 15
}

/// The half-precision number of `bits`, as a double.
pub fn from_f16_bits(bits: u16) -> f64 {
    let mut v = u64::from(bits & 0x7fff);
    if v >= 0x7c00 {
        // NaN or an infinity.
        v += 0x1f8000;
    }
    // Times 2^1008, the difference of the two formats' biases.
    f64::from_bits(u64::from(bits >> 15) << 63 | v << 42) * f64::from_bits((1008 + 1023) << 52)
}

/// `Math.f16round(x)`.
pub fn f16round(x: f64) -> f64 {
    from_f16_bits(to_f16_bits(x))
}
