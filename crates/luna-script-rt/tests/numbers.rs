//! Compares the compiled runtime's number operations with JavaScript on V8.

#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::Js;
use luna_script_rt::{hypot, num_to_string, store_f32, store_f64};

#[test]
fn the_compiled_runtime_uses_the_shared_number_functions() {
    use luna_script_num as num;
    use luna_script_rt as rt;

    // Each function has its own item type, even when its signature matches another's.
    fn same_function<F>(_: F, _: F) {}

    same_function(rt::to_int32, num::to_int32);
    same_function(rt::to_uint32, num::to_uint32);
    same_function(rt::to_int8, num::to_int8);
    same_function(rt::to_uint8, num::to_uint8);
    same_function(rt::to_int16, num::to_int16);
    same_function(rt::to_uint16, num::to_uint16);
    same_function(rt::truthy, num::truthy);
    same_function(rt::sign, num::sign);
    same_function(rt::is_integer, num::is_integer);
    same_function(rt::js_round, num::js_round);
    same_function(rt::min, num::min);
    same_function(rt::max, num::max);
    same_function(rt::pow, num::pow);
    same_function(rt::hypot, num::hypot);
    same_function(rt::store_f64, num::store_f64);
    same_function(rt::store_f32, num::store_f32);
    same_function(rt::num_to_string, num::number_to_string);
}

const P31: f64 = 2147483648.0;
const P32: f64 = 4294967296.0;
const P53: f64 = 9007199254740992.0;

/// NaN, signed zeros and infinities, halves, the 2^31, 2^32 and 2^53 boundaries, the extremes
/// of f64 and f32, and numbers whose text changes layout (1e-7, 1e21).
fn edges() -> Vec<f64> {
    let mut v = vec![
        f64::NAN,
        0.0,
        -0.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        0.5,
        -0.5,
        1.5,
        -1.5,
        2.5,
        -2.5,
        0.49999999999999994,
        -0.49999999999999994,
        4503599627370495.5,
        4503599627370497.0,
        -4503599627370497.0,
        P31 - 1.0,
        P31,
        P31 + 0.5,
        -P31,
        -P31 - 1.0,
        P32 - 1.0,
        P32 - 0.5,
        P32,
        P32 + 1.0,
        -P32,
        -P32 - 1.0,
        3e9,
        -3e9,
        P53 - 1.0,
        P53,
        P53 + 2.0,
        -P53,
        1e21,
        1e20,
        123456789012345680000.0,
        1e-7,
        1e-6,
        1.5e-7,
        0.000001234,
        123.456,
        -123.456,
        0.1 + 0.2,
        1.0 / 3.0,
        5e-324,
        f64::MIN_POSITIVE,
        f64::MAX,
        -f64::MAX,
        f32::MAX as f64,
        f32::MIN_POSITIVE as f64,
        1.401298464324817e-45,
        3.4028235677973366e38,
        100.0,
        1e300,
        -7.0,
    ];
    for boundary in [128.0, 256.0, 32768.0, 65536.0] {
        for v0 in [boundary - 1.0, boundary - 0.5, boundary, boundary + 1.0] {
            v.extend([v0, -v0]);
        }
    }
    v.extend((0..40).map(|k| 1.7f64.powi(k) - 13.0));
    v
}

/// The result of `function` for each JavaScript argument list. Numbers are encoded by bits.
fn javascript(function: &str, args: &[String]) -> Vec<String> {
    let mut js = Js::new();
    let mut results = Vec::with_capacity(args.len());
    for batch in args.chunks(4096) {
        let calls: String = batch.iter().map(|a| format!("p(f({a}));\n")).collect();
        let code = format!(
            "const f = {function};
const b = new Float64Array(1), u = new Uint32Array(b.buffer), out = [];
const x = (hi, lo) => {{ u[1] = hi; u[0] = lo; return b[0]; }};
const p = (v) => {{
    if (typeof v === 'number') {{ b[0] = v; out.push(u[1] + ' ' + u[0]); }}
    else out.push(v);
}};
{calls} out.join('\\n')"
        );
        let text = js.eval(&code);
        assert_eq!(text.lines().count(), batch.len());
        results.extend(text.lines().map(str::to_string));
    }
    results
}

/// A double as JavaScript that makes it, bit for bit.
fn num(x: f64) -> String {
    let bits = x.to_bits();
    format!("x({}, {})", bits >> 32, bits as u32)
}

/// A number [`javascript`] returned.
fn number(line: &str) -> f64 {
    let (hi, lo) = line.split_once(' ').expect("two words");
    let word = |w: &str| w.parse::<u64>().expect("a word");
    f64::from_bits(word(hi) << 32 | word(lo))
}

/// `String(x)` in JavaScript for each of `xs`.
fn strings(xs: &[f64]) -> Vec<String> {
    let args: Vec<String> = xs.iter().map(|&x| num(x)).collect();
    javascript("(x) => String(x)", &args)
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn runtime_conversions_match_v8_over_number_edges() {
    use luna_script_rt as rt;

    let xs = edges();
    let args: Vec<_> = xs.iter().map(|&x| num(x)).collect();
    type Conversion = fn(f64) -> f64;
    let conversions: [(&str, Conversion); 10] = [
        ("x => x | 0", |x| f64::from(rt::to_int32(x))),
        ("x => x >>> 0", |x| f64::from(rt::to_uint32(x))),
        ("x => new Int8Array([x])[0]", |x| f64::from(rt::to_int8(x))),
        ("x => new Uint8Array([x])[0]", |x| {
            f64::from(rt::to_uint8(x))
        }),
        ("x => new Int16Array([x])[0]", |x| {
            f64::from(rt::to_int16(x))
        }),
        ("x => new Uint16Array([x])[0]", |x| {
            f64::from(rt::to_uint16(x))
        }),
        ("x => Number(Boolean(x))", |x| {
            f64::from(u8::from(rt::truthy(x)))
        }),
        ("x => Number(Number.isInteger(x))", |x| {
            f64::from(u8::from(rt::is_integer(x)))
        }),
        ("Math.sign", rt::sign),
        ("Math.round", rt::js_round),
    ];
    for (js, rust) in conversions {
        for (&x, line) in xs.iter().zip(javascript(js, &args)) {
            let expected = number(&line);
            assert!(same(rust(x), expected), "{js} for {x:?}: {expected:?}");
        }
    }
}

#[test]
fn num_to_string_matches_string_of_the_number() {
    let xs = edges();
    for (x, s) in xs.iter().zip(strings(&xs)) {
        assert_eq!(num_to_string(*x), s, "String({x:e})");
    }
}

#[test]
fn num_to_string_of_a_tie_between_shortest_digits_takes_the_even_one() {
    // 78.792999267578125 (`Math.fround(78.793)`) lies halfway between 78.79299926757812 and
    // 78.79299926757813, both shortest; JavaScript takes the even one. Floats widened from
    // `f32` end in such ties often, and so can any number.
    assert_eq!(num_to_string(f64::from(78.793_f32)), "78.79299926757812");
    let mut xs = Vec::new();
    let mut x = 0x0123_4567_89ab_cdef_u64;
    for k in 0..200_000_u32 {
        let f = k as f32 * 0.001;
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        xs.extend([f64::from(f), f64::from(f) * 1e-9, f64::from_bits(x >> 2)]);
    }
    for (v, s) in xs.iter().zip(strings(&xs)) {
        assert_eq!(num_to_string(*v), s, "String({v:e})");
    }
}

#[test]
fn num_to_string_of_a_power_of_two_has_the_fewest_digits_ecma_262_allows() {
    // 2^149 reads back from 7.1362384635298e+44, though 7.136238463529799e+44, the 16 digits
    // nearest it, does not: the Number below a power of two is half as far as the one above.
    assert_eq!(num_to_string(2f64.powi(149)), "7.1362384635298e+44");
    // 2^e from its bits: subnormal below 2^-1022.
    let power = |e: i64| match e < -1022 {
        true => f64::from_bits(1 << (e + 1074)),
        false => f64::from_bits(((e + 1023) as u64) << 52),
    };
    let xs: Vec<f64> = (-1074..=1023).map(power).collect();
    for (x, text) in xs.iter().zip(strings(&xs)) {
        assert_eq!(num_to_string(*x), text);
        assert_eq!(num_to_string(-x), format!("-{text}"));
    }
}

#[test]
fn a_float_store_keeps_every_number_and_makes_every_nan_the_nan_literal() {
    // A script's float store writes `v === v ? v : NaN`: NaN's sign and payload are whatever
    // the last operation left, which differs between engines and compilers.
    let nans = [
        0xfff8_0000_0000_0000_u64,
        0x7ff0_0000_0000_0001,
        0x7ff8_dead_beef_0000,
    ];
    let xs: Vec<_> = edges()
        .into_iter()
        .chain(nans.map(f64::from_bits))
        .collect();
    let args: Vec<_> = xs.iter().map(|&x| num(x)).collect();
    let results = javascript(
        "(v) => {
            const x = v === v ? v : NaN;
            const a = new Uint32Array(new Float64Array([x]).buffer);
            const b = new Uint32Array(new Float32Array([x]).buffer);
            return a[1] + ' ' + a[0] + ' ' + b[0];
        }",
        &args,
    );
    for (x, result) in xs.into_iter().zip(results) {
        let (bits, f32_bits) = result.rsplit_once(' ').expect("three words");
        assert_eq!(store_f64(x).to_bits(), number(bits).to_bits(), "{x:?}");
        assert_eq!(
            store_f32(x as f32).to_bits(),
            f32_bits.parse::<u32>().unwrap(),
            "{x:?}"
        );
    }
    for b in [0x7f80_0001_u32, 0xffc0_0000, 0x7fc0_1234] {
        assert_eq!(store_f32(f32::from_bits(b)).to_bits(), 0x7fc0_0000);
    }
}

#[test]
fn hypot_of_a_zero_an_infinity_or_nan_follows_ecma_262() {
    // An infinity wins over NaN; a zero leaves the other's magnitude.
    let special = [0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
    let pairs: Vec<(f64, f64)> = edges()
        .into_iter()
        .flat_map(|x| special.iter().flat_map(move |&y| [(x, y), (y, x)]))
        .collect();
    let args: Vec<String> = pairs
        .iter()
        .map(|&(a, b)| format!("{}, {}", num(a), num(b)))
        .collect();
    let lines = javascript("(x, y) => Math.hypot(x, y)", &args);
    for (&(a, b), line) in pairs.iter().zip(lines) {
        let want = number(&line);
        assert!(same(hypot(a, b), want), "hypot({a}, {b}): {want}");
    }
}
