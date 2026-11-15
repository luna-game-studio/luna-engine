//! Number operations Rust spells differently from JavaScript, with JavaScript's meaning.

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

/// `Math.hypot(x, y)`. Compiled here, never into a module's crate: copied there, where every
/// call of a codegen unit passes -0 as `y`, libm's `hypot` compiles to a function that returns 0.
#[inline(never)]
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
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

/// `String(x)`: Number::toString as the interpreter writes it, laid out as ECMA-262 lays it out
/// (`1e+21`, `1e-7`, `0.000001`), where Rust's `Display` writes every digit. The digits are `x`
/// rounded (ties to even) to 17, 16, … digits, the last before the first that does not read back
/// as `x`: the fewest, except for some powers of two, where QuickJS-NG stops a digit early
/// (2^149 is `7.1362384635297994e+44`, though `7.1362384635298e+44` reads back).
pub fn num_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x < 0.0 {
        return format!("-{}", num_to_string(-x));
    }
    if x.is_infinite() {
        return "Infinity".into();
    }
    // `{:.16e}` (17 digits) always reads back.
    let mut sci = format!("{x:.16e}");
    for p in (0..16).rev() {
        let fewer = format!("{x:.p$e}");
        if fewer.parse::<f64>() != Ok(x) {
            break;
        }
        sci = fewer;
    }
    let (mantissa, exp) = sci.split_once('e').expect("`{:e}` writes an exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0').to_string();
    let k = digits.len() as i32;
    // x = digits × 10^(n − k)
    let n = exp.parse::<i32>().expect("an integer exponent") + 1;
    if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let sign = if n - 1 < 0 { '-' } else { '+' };
        let e = (n - 1).abs();
        match digits.split_at(1) {
            (d, "") => format!("{d}e{sign}{e}"),
            (d, rest) => format!("{d}.{rest}e{sign}{e}"),
        }
    }
}
