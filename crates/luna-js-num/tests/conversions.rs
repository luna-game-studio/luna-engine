//! The number operations Rust spells differently from JavaScript give official QuickJS's
//! results, bit for bit, on a table of edge values.

use luna_js_num::{
    is_integer, js_round, max, min, parse_float, parse_int, pow, sign, string_to_number, to_int8,
    to_int16, to_int32, to_uint8, to_uint16, to_uint32, truthy,
};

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

/// A double as JavaScript that makes it, bit for bit.
fn num(x: f64) -> String {
    let bits = x.to_bits();
    format!("x({}, {})", bits >> 32, bits as u32)
}

/// A string as JavaScript that makes it, unit for unit.
fn text(s: &str) -> String {
    let units: Vec<String> = s.encode_utf16().map(|u| u.to_string()).collect();
    format!("String.fromCharCode({})", units.join(", "))
}

/// What official QuickJS's function for each JavaScript text in `code` gives for each of
/// `args` (JavaScript of the arguments): per argument list, a number per function.
fn official(code: &[&str], args: &[String]) -> Vec<Vec<f64>> {
    let calls: String = args
        .iter()
        .flat_map(|a| (0..code.len()).map(move |k| format!("p(f[{k}]({a}));\n")))
        .collect();
    let program = format!(
        "const f = [{}];
const b = new Float64Array(1), u = new Uint32Array(b.buffer);
const x = (hi, lo) => {{ u[1] = hi; u[0] = lo; return b[0]; }};
const p = (v) => {{ b[0] = v; print(u[1], u[0]); }};
{calls}",
        code.join(", ")
    );
    let out = luna_js_oracle::run(&program).unwrap();
    assert_eq!(out.ended, luna_js_oracle::Ended::Normal, "{}", out.printed);
    let numbers: Vec<f64> = out
        .printed
        .lines()
        .map(|line| {
            let (hi, lo) = line.split_once(' ').expect("two halves");
            let half = |h: &str| h.parse::<u64>().expect("a half");
            f64::from_bits(half(hi) << 32 | half(lo))
        })
        .collect();
    assert_eq!(numbers.len(), args.len() * code.len());
    numbers.chunks(code.len()).map(<[f64]>::to_vec).collect()
}

/// [`official`] of the edge values, one argument each.
fn of_edges(code: &[&str]) -> Vec<(f64, Vec<f64>)> {
    let args: Vec<String> = edges().into_iter().map(num).collect();
    edges().into_iter().zip(official(code, &args)).collect()
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn to_int32_and_to_uint32_wrap_modulo_2_32_and_map_nan_and_infinities_to_0() {
    for (x, js) in of_edges(&["(x) => x | 0", "(x) => x >>> 0"]) {
        assert_eq!(to_int32(x) as f64, js[0], "{x} | 0");
        assert_eq!(to_uint32(x) as f64, js[1], "{x} >>> 0");
    }
}

#[test]
fn js_round_ties_toward_positive_infinity_and_keeps_negative_zero() {
    for (x, js) in of_edges(&["(x) => Math.round(x)"]) {
        let r = js[0];
        assert!(same(js_round(x), r), "Math.round({x:e}) is {r:e}");
    }
}

#[test]
fn min_and_max_propagate_nan_and_order_signed_zeros() {
    let edges = edges();
    let pairs: Vec<(f64, f64)> = edges[..12]
        .iter()
        .flat_map(|&a| edges.iter().flat_map(move |&b| [(a, b), (b, a)]))
        .collect();
    let args: Vec<String> = pairs
        .iter()
        .map(|&(a, b)| format!("{}, {}", num(a), num(b)))
        .collect();
    let js = official(
        &["(a, b) => Math.min(a, b)", "(a, b) => Math.max(a, b)"],
        &args,
    );
    for (&(a, b), js) in pairs.iter().zip(js) {
        let (lo, hi) = (js[0], js[1]);
        assert!(same(min(a, b), lo), "Math.min({a:e}, {b:e}) is {lo:e}");
        assert!(same(max(a, b), hi), "Math.max({a:e}, {b:e}) is {hi:e}");
    }
}

#[test]
fn small_typed_array_stores_truthiness_sign_and_is_integer_match_javascript() {
    let all = of_edges(&[
        "(x) => new Uint8Array([x])[0]",
        "(x) => new Int8Array([x])[0]",
        "(x) => new Uint16Array([x])[0]",
        "(x) => new Int16Array([x])[0]",
        "(x) => (x ? 1 : 0)",
        "(x) => Math.sign(x)",
        "(x) => (Number.isInteger(x) ? 1 : 0)",
    ]);
    for (x, call) in all {
        assert_eq!(f64::from(to_uint8(x)), call[0], "Uint8Array of {x:e}");
        assert_eq!(f64::from(to_int8(x)), call[1], "Int8Array of {x:e}");
        assert_eq!(f64::from(to_uint16(x)), call[2], "Uint16Array of {x:e}");
        assert_eq!(f64::from(to_int16(x)), call[3], "Int16Array of {x:e}");
        assert_eq!(f64::from(u8::from(truthy(x))), call[4], "{x:e} ? 1 : 0");
        assert!(same(sign(x), call[5]), "Math.sign({x:e})");
        assert_eq!(
            f64::from(u8::from(is_integer(x))),
            call[6],
            "Number.isInteger({x:e})"
        );
    }
}

#[test]
fn pow_follows_ecma_262_where_c_differs() {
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
    let pairs: Vec<(f64, f64)> = special
        .iter()
        .flat_map(|&x| special.iter().map(move |&y| (x, y)))
        .collect();
    let args: Vec<String> = pairs
        .iter()
        .map(|&(x, y)| format!("{}, {}", num(x), num(y)))
        .collect();
    for (&(x, y), js) in pairs.iter().zip(official(&["(x, y) => x ** y"], &args)) {
        let r = js[0];
        assert!(same(pow(x, y), r), "{x:e} ** {y:e} is {r:e}");
    }
}

#[test]
fn strings_convert_to_numbers_as_number_parse_float_and_parse_int_convert_them() {
    let texts = [
        "",
        " ",
        "0",
        "-0",
        "+0",
        "42",
        "  42  ",
        "\u{a0}\u{feff}\n7\t",
        "42px",
        "3.14",
        ".5",
        "5.",
        ".",
        "+.5",
        "-.5e-2",
        "1e3",
        "1e",
        "1e+",
        "1e3x",
        "1E-7",
        "e5",
        "Infinity",
        "-Infinity",
        "+Infinity",
        "Infinityx",
        "infinity",
        "NaN",
        "0x1F",
        "0X1f",
        "-0x1F",
        "0x",
        "0xg",
        "0b101",
        "0B2",
        "0o17",
        "0o8",
        "0b",
        "1_000",
        "1.5.5",
        "--1",
        "+-1",
        "9007199254740993",
        "9007199254740992.5",
        "123456789012345678901234567890",
        "0.1",
        "1e400",
        "-1e400",
        "1e-400",
        "4.9e-324",
        "2.4e-324",
        "0x1fffffffffffff8",
        "0x20000000000001",
        "0b100000000000000000000000000000000000000000000000000001",
        "00012",
        "12abc34",
        "z",
        "Zz",
        "１２",
    ];
    let radixes = [0, 2, 8, 10, 16, 32, 36, 1, 37, -1];
    let cases: Vec<(&str, i32)> = texts
        .iter()
        .flat_map(|&t| radixes.map(|radix| (t, radix)))
        .collect();
    let args: Vec<String> = cases
        .iter()
        .map(|&(t, radix)| format!("{}, {radix}", text(t)))
        .collect();
    let code = [
        "(s) => Number(s)",
        "(s) => parseFloat(s)",
        "(s, radix) => parseInt(s, radix)",
    ];
    for (&(text, radix), js) in cases.iter().zip(official(&code, &args)) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let (number, float, int) = (js[0], js[1], js[2]);
        assert!(
            same(string_to_number(&units), number),
            "Number({text:?}) is {number:e}"
        );
        assert!(
            same(parse_float(&units), float),
            "parseFloat({text:?}) is {float:e}"
        );
        // Above 2^53 a radix that is no power of two or ten may be approximated.
        let exact = [0, 2, 8, 10, 16, 32].contains(&radix) || units.len() < 10;
        assert!(
            !exact || same(parse_int(&units, radix), int),
            "parseInt({text:?}, {radix}) is {int:e}"
        );
    }
}

/// Compiles only when both arguments are the same function: every function has a type of its
/// own, and one function's type does not coerce to another's.
fn same_function<F>(_: F, _: F) {}

#[test]
fn luna_script_rt_reexports_the_same_functions() {
    use luna_script_rt as rt;
    same_function(rt::to_int32, to_int32);
    same_function(rt::to_uint32, to_uint32);
    same_function(rt::to_int8, to_int8);
    same_function(rt::to_uint8, to_uint8);
    same_function(rt::to_int16, to_int16);
    same_function(rt::to_uint16, to_uint16);
    same_function(rt::truthy, truthy);
    same_function(rt::sign, sign);
    same_function(rt::is_integer, is_integer);
    same_function(rt::js_round, js_round);
    same_function(rt::min, min);
    same_function(rt::max, max);
    same_function(rt::pow, pow);
    same_function(rt::hypot, luna_js_num::hypot);
    // And what compiled code calls gives what the engine's own call gives.
    for x in edges() {
        assert_eq!(rt::to_int32(x), to_int32(x), "{x:e}");
        assert!(same(rt::js_round(x), js_round(x)), "{x:e}");
        assert!(same(rt::pow(x, 0.5), pow(x, 0.5)), "{x:e}");
    }
}

#[test]
fn parse_int_rounds_an_integer_of_any_radix_to_the_nearest_double() {
    // The doubles nearest the exact integers; half way goes to the even one.
    let cases: [(&str, i32, f64); 10] = [
        ("9007199254740992", 12, 1.3872695462997952e17),
        ("zzzzzzzzzzzzzzzzzzzzzz", 36, 1.7324272922341479e34),
        ("88888888888888888888888888888888", 9, 3.4336838202925124e30),
        ("1121202011211211122211100012101120", 3, 9007199254740992.0),
        ("1121202011211211122211100012101122", 3, 9007199254740996.0),
        ("5350140446150306060", 7, 9007199254740996.0),
        ("34132411211412413323101404", 5, 1.152921504606847e18),
        ("34132411211412413323101410", 5, 1.1529215046068472e18),
        ("-000zz", 36, -1295.0),
        ("123456789012345678901234567890", 10, 1.2345678901234568e29),
    ];
    for (text, radix, number) in cases {
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(
            luna_js_num::parse_int(&units, radix),
            number,
            "{text} in {radix}"
        );
    }
    // Past the largest double, however many digits follow.
    let long: Vec<u16> = "z".repeat(100_000).encode_utf16().collect();
    assert_eq!(luna_js_num::parse_int(&long, 36), f64::INFINITY);
    // Around the largest double, 2^1024 - 2^970: below half way to 2^1024, and half way.
    let hex = |start: &str, rest: &str| {
        let text = format!("{start}{}", rest.repeat(256 - start.len()));
        luna_js_num::parse_int(&text.encode_utf16().collect::<Vec<u16>>(), 16)
    };
    assert_eq!(hex("fffffffffffff8", "0"), f64::MAX);
    assert_eq!(hex("fffffffffffffb", "f"), f64::MAX);
    assert_eq!(hex("fffffffffffffc", "0"), f64::INFINITY);
}
