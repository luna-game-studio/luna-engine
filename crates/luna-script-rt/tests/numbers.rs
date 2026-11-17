//! The number operations Rust spells differently from JavaScript give the interpreter's
//! (`luna-js`'s) results, bit for bit, on a table of edge values.

use luna_js::heap::Value;
use luna_script_rt::{hypot, num_to_string, store_f32, store_f64};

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

/// luna-js's functions of the JavaScript texts [`luna_js`] was given, by index.
struct Js<'r> {
    cx: luna_js::embed::Context<'r>,
    fns: Vec<Value>,
}

impl Js<'_> {
    /// Function `k` called with the numbers `args`.
    fn call(&mut self, k: usize, args: &[f64]) -> Value {
        let args: Vec<_> = args.iter().map(|&a| Value::number(a)).collect();
        let f = self.fns[k].clone();
        self.cx.call(&f, &Value::UNDEFINED, &args).unwrap()
    }

    /// Function `k`'s number for `args`.
    fn num(&mut self, k: usize, args: &[f64]) -> f64 {
        self.call(k, args).as_number().expect("a number")
    }

    /// Function `k`'s string for `args`.
    fn text(&mut self, k: usize, args: &[f64]) -> String {
        let v = self.call(k, args);
        self.cx.text(&v)
    }
}

/// Runs `f` with luna-js's function for each JavaScript text in `code`.
fn luna_js(code: &[&str], f: impl FnOnce(&mut Js)) {
    let mut rt = luna_js::Runtime::new();
    let mut cx = rt.context();
    let fns = code.iter().map(|c| cx.eval("f.js", c).unwrap()).collect();
    f(&mut Js { cx, fns });
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn num_to_string_matches_string_of_the_number() {
    luna_js(&["(x) => String(x)"], |js| {
        for x in edges() {
            let s = js.text(0, &[x]);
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
    luna_js(&["(x) => String(x)"], |js| {
        let mut x = 0x0123_4567_89ab_cdef_u64;
        for k in 0..200_000_u32 {
            let f = k as f32 * 0.001;
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            for v in [f64::from(f), f64::from(f) * 1e-9, f64::from_bits(x >> 2)] {
                let s = js.text(0, &[v]);
                assert_eq!(num_to_string(v), s, "String({v:e})");
            }
        }
    });
}

#[test]
fn num_to_string_of_a_power_of_two_has_the_fewest_digits_that_read_back() {
    // 2^149 reads back from 7.1362384635298e+44, though 7.136238463529799e+44, the 16 digits
    // nearest it, does not: the Number below a power of two is half as far as the one above.
    assert_eq!(num_to_string(2f64.powi(149)), "7.1362384635298e+44");
    luna_js(&["(x) => String(x)"], |js| {
        for e in -1074..=1023 {
            for x in [2f64.powi(e), -2f64.powi(e)] {
                let s = js.text(0, &[x]);
                assert_eq!(num_to_string(x), s, "String(2^{e})");
            }
        }
    });
}

#[test]
fn a_float_store_keeps_every_number_and_makes_every_nan_the_nan_literal() {
    // A script's float store writes `v === v ? v : NaN`: NaN's sign and payload are whatever
    // the last operation left, which differs between engines and compilers.
    luna_js(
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
                let mut call = |k: usize| js.num(k, &[x]) as u32;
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
    luna_js(&["(x, y) => Math.hypot(x, y)"], |js| {
        let special = [0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];
        for x in edges() {
            for y in special {
                for (a, b) in [(x, y), (y, x)] {
                    let want = js.num(0, &[a, b]);
                    assert!(same(hypot(a, b), want), "hypot({a}, {b}): {want}");
                }
            }
        }
    });
}
