//! What compiled code needs of JavaScript's numbers beyond the conversions the engine shares:
//! float stores, `Math.hypot` and Number-to-string.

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

/// `Math.hypot(x, y)`. Compiled here, never into a module's crate: copied there, where every
/// call of a codegen unit passes -0 as `y`, libm's `hypot` compiles to a function that returns 0.
#[inline(never)]
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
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
