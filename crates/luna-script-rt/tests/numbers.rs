//! The number operations Rust spells differently from JavaScript give QuickJS-NG's results, bit
//! for bit, on a table of edge values.

use luna_script_rt::{
    hypot, is_integer, js_round, max, min, num_to_string, pow, sign, store_f32, store_f64, to_int8,
    to_int16, to_int32, to_uint8, to_uint16, to_uint32, truthy,
};
use rquickjs::{Context, Function, Runtime};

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
    v.extend((0..40).map(|k| 1.7f64.powi(k) - 13.0));
    v
}

/// Runs `f` with QuickJS-NG's function for each JavaScript text in `code`.
fn quickjs(code: &[&str], f: impl FnOnce(&[Function])) {
    let rt = Runtime::new().unwrap();
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        let fns: Vec<Function> = code.iter().map(|c| ctx.eval(*c).unwrap()).collect();
        f(&fns);
    });
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn to_int32_and_to_uint32_wrap_modulo_2_32_and_map_nan_and_infinities_to_0() {
    quickjs(&["(x) => x | 0", "(x) => x >>> 0"], |js| {
        for x in edges() {
            let i: f64 = js[0].call((x,)).unwrap();
            let u: f64 = js[1].call((x,)).unwrap();
            assert_eq!(to_int32(x) as f64, i, "{x} | 0");
            assert_eq!(to_uint32(x) as f64, u, "{x} >>> 0");
        }
    });
}

#[test]
fn js_round_ties_toward_positive_infinity_and_keeps_negative_zero() {
    quickjs(&["(x) => Math.round(x)"], |js| {
        for x in edges() {
            let r: f64 = js[0].call((x,)).unwrap();
            assert!(same(js_round(x), r), "Math.round({x:e}) is {r:e}");
        }
    });
}

#[test]
fn min_and_max_propagate_nan_and_order_signed_zeros() {
    quickjs(
        &["(a, b) => Math.min(a, b)", "(a, b) => Math.max(a, b)"],
        |js| {
            let edges = edges();
            for &a in &edges[..12] {
                for &b in &edges {
                    let lo: f64 = js[0].call((a, b)).unwrap();
                    let hi: f64 = js[1].call((a, b)).unwrap();
                    assert!(same(min(a, b), lo), "Math.min({a:e}, {b:e}) is {lo:e}");
                    assert!(same(max(a, b), hi), "Math.max({a:e}, {b:e}) is {hi:e}");
                    let (lo, hi): (f64, f64) =
                        (js[0].call((b, a)).unwrap(), js[1].call((b, a)).unwrap());
                    assert!(same(min(b, a), lo), "Math.min({b:e}, {a:e}) is {lo:e}");
                    assert!(same(max(b, a), hi), "Math.max({b:e}, {a:e}) is {hi:e}");
                }
            }
        },
    );
}

#[test]
fn num_to_string_matches_string_of_the_number() {
    quickjs(&["(x) => String(x)"], |js| {
        for x in edges() {
            let s: String = js[0].call((x,)).unwrap();
            assert_eq!(num_to_string(x), s, "String({x:e})");
        }
    });
}

#[test]
fn num_to_string_of_a_tie_between_shortest_digits_takes_the_even_one() {
    // 78.792999267578125 (`Math.fround(78.793)`) lies halfway between 78.79299926757812 and
    // 78.79299926757813, both shortest; JavaScript takes the even one. Floats widened from
    // `f32` end in such ties often, and so can any number.
    assert_eq!(num_to_string(f64::from(78.793_f32)), "78.79299926757812");
    quickjs(&["(x) => String(x)"], |js| {
        let mut x = 0x0123_4567_89ab_cdef_u64;
        for k in 0..200_000_u32 {
            let f = k as f32 * 0.001;
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            for v in [f64::from(f), f64::from(f) * 1e-9, f64::from_bits(x >> 2)] {
                let s: String = js[0].call((v,)).unwrap();
                assert_eq!(num_to_string(v), s, "String({v:e})");
            }
        }
    });
}

#[test]
fn num_to_string_of_a_power_of_two_has_as_many_digits_as_the_interpreter_gives() {
    // 2^149 reads back from 7.1362384635298e+44, but QuickJS-NG rounds to 17, 16, … digits and
    // stops at the first that does not read back, 16 here (7.136238463529799e+44, below 2^149),
    // and writes 17.
    assert_eq!(num_to_string(2f64.powi(149)), "7.1362384635297994e+44");
    quickjs(&["(x) => String(x)"], |js| {
        for e in -1074..=1023 {
            for x in [2f64.powi(e), -2f64.powi(e)] {
                let s: String = js[0].call((x,)).unwrap();
                assert_eq!(num_to_string(x), s, "String(2^{e})");
            }
        }
    });
}

#[test]
fn small_typed_array_stores_truthiness_sign_and_is_integer_match_javascript() {
    quickjs(
        &[
            "(x) => new Uint8Array([x])[0]",
            "(x) => new Int8Array([x])[0]",
            "(x) => new Uint16Array([x])[0]",
            "(x) => new Int16Array([x])[0]",
            "(x) => (x ? 1 : 0)",
            "(x) => Math.sign(x)",
            "(x) => (Number.isInteger(x) ? 1 : 0)",
        ],
        |js| {
            for x in edges() {
                let call = |k: usize| -> f64 { js[k].call((x,)).unwrap() };
                assert_eq!(f64::from(to_uint8(x)), call(0), "Uint8Array of {x:e}");
                assert_eq!(f64::from(to_int8(x)), call(1), "Int8Array of {x:e}");
                assert_eq!(f64::from(to_uint16(x)), call(2), "Uint16Array of {x:e}");
                assert_eq!(f64::from(to_int16(x)), call(3), "Int16Array of {x:e}");
                assert_eq!(f64::from(u8::from(truthy(x))), call(4), "{x:e} ? 1 : 0");
                assert!(same(sign(x), call(5)), "Math.sign({x:e})");
                assert_eq!(
                    f64::from(u8::from(is_integer(x))),
                    call(6),
                    "Number.isInteger({x:e})"
                );
            }
        },
    );
}

#[test]
fn pow_follows_ecma_262_where_c_differs() {
    quickjs(&["(x, y) => x ** y"], |js| {
        let special = [
            f64::NAN,
            0.0,
            -0.0,
            1.0,
            -1.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            2.0,
            0.5,
        ];
        for &x in &special {
            for &y in &special {
                let r: f64 = js[0].call((x, y)).unwrap();
                assert!(same(pow(x, y), r), "{x:e} ** {y:e} is {r:e}");
            }
        }
    });
}

#[test]
fn a_float_store_keeps_every_number_and_makes_every_nan_the_nan_literal() {
    // A script's float store writes `v === v ? v : NaN`: NaN's sign and payload are whatever
    // the last operation left, which differs between engines and compilers.
    quickjs(
        &[
            "(x) => new Uint32Array(new Float64Array([x === x ? x : NaN]).buffer)[1]",
            "(x) => new Uint32Array(new Float64Array([x === x ? x : NaN]).buffer)[0]",
            "(x) => new Uint32Array(new Float32Array([x === x ? x : NaN]).buffer)[0]",
        ],
        |js| {
            let nans = [
                0xfff8_0000_0000_0000_u64,
                0x7ff0_0000_0000_0001,
                0x7ff8_dead_beef_0000,
            ];
            let xs = edges().into_iter().chain(nans.map(f64::from_bits));
            for x in xs {
                let call = |k: usize| -> u32 { js[k].call((x,)).unwrap() };
                let bits = u64::from(call(0)) << 32 | u64::from(call(1));
                assert_eq!(
                    store_f64(x).to_bits(),
                    bits,
                    "Float64Array of {:#x}",
                    x.to_bits()
                );
                assert_eq!(
                    store_f32(x as f32).to_bits(),
                    call(2),
                    "Float32Array of {x:e}"
                );
            }
            // An f32 NaN of any payload too.
            for b in [0x7f80_0001_u32, 0xffc0_0000, 0x7fc0_1234] {
                assert_eq!(store_f32(f32::from_bits(b)).to_bits(), 0x7fc0_0000);
            }
        },
    );
}

#[test]
fn hypot_of_a_zero_an_infinity_or_nan_follows_ecma_262() {
    // An infinity wins over NaN; a zero leaves the other's magnitude.
    quickjs(&["(x, y) => Math.hypot(x, y)"], |js| {
        let special = [0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
        for x in edges() {
            for y in special {
                for (a, b) in [(x, y), (y, x)] {
                    let want: f64 = js[0].call((a, b)).unwrap();
                    assert!(same(hypot(a, b), want), "hypot({a}, {b}): {want}");
                }
            }
        }
    });
}
