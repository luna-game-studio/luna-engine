//! Number-to-string and string-to-number: ECMA-262's digits in its layouts, and the reading
//! of every form a string or a literal may spell a number in.

use luna_js_num::{
    number_to_string, parse_float, parse_int, parse_literal, string_to_number, to_exponential,
    to_fixed, to_precision, to_radix_string,
};

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The shortest digits that read back as `x`, by Rust's own formatter, laid out as
/// ECMA-262's Number::toString lays them out.
fn ecma_layout(x: f64) -> String {
    let scientific = format!("{:e}", x.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let (k, n) = (digits.len() as i32, exponent.parse::<i32>().unwrap() + 1);
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat(-n as usize))
    } else {
        let point = if k > 1 { "." } else { "" };
        let sign = if n > 0 { '+' } else { '-' };
        format!(
            "{}{point}{}e{sign}{}",
            &digits[..1],
            &digits[1..],
            (n - 1).abs()
        )
    };
    format!("{}{body}", if x < 0.0 { "-" } else { "" })
}

#[test]
fn number_to_string_prints_the_fewest_digits_for_every_power_of_two() {
    assert_eq!(number_to_string(2f64.powi(149)), "7.1362384635298e+44");
    assert_eq!(number_to_string(2f64.powi(-24)), "5.960464477539063e-8");
    assert_eq!(number_to_string(f64::from_bits(1)), "5e-324");
    for exponent in -1074..=1023 {
        let power = match exponent {
            ..-1022 => f64::from_bits(1 << (exponent + 1074)),
            _ => f64::from_bits(((exponent + 1023) as u64) << 52),
        };
        for x in [power, -power] {
            let (text, rust) = (number_to_string(x), ecma_layout(x));
            assert_eq!(text.parse::<f64>(), Ok(x), "2^{exponent} reads back");
            // As many digits as Rust's shortest; at an exact tie of the last digit, where
            // Rust writes the larger, the even one.
            assert_eq!(text.len(), rust.len(), "2^{exponent}: {text}, {rust}");
            if text != rust {
                let last = |text: &str| {
                    let mantissa = text.split('e').next().unwrap();
                    (mantissa.len(), mantissa.bytes().last().unwrap())
                };
                let ((at, ours), (_, theirs)) = (last(&text), last(&rust));
                assert!(
                    ours % 2 == 0 && theirs == ours + 1,
                    "2^{exponent}: {text}, {rust}"
                );
                assert_eq!(text[..at - 1], rust[..at - 1], "2^{exponent}");
            }
        }
    }
}

#[test]
fn number_to_string_of_a_tie_between_shortest_digits_takes_the_even_one() {
    // Math.fround(78.793): 78.792999267578125 exactly, half way between two strings of 16
    // digits that both read back.
    assert_eq!(number_to_string(f64::from(78.793f32)), "78.79299926757812");
    assert_eq!(
        number_to_string(2097152.0 + 1.0 / 2048.0),
        "2097152.0004882812"
    );
    for (x, text) in [
        (0.0, "0"),
        (-0.0, "0"),
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (1e21, "1e+21"),
        (1e20, "100000000000000000000"),
        (1e-7, "1e-7"),
        (0.000001, "0.000001"),
        (123.456, "123.456"),
        (0.1 + 0.2, "0.30000000000000004"),
        (f64::MAX, "1.7976931348623157e+308"),
        (-1.5e-9, "-1.5e-9"),
        (9007199254740993.0, "9007199254740992"),
    ] {
        assert_eq!(number_to_string(x), text, "{x:e}");
    }
}

#[test]
fn to_fixed_to_exponential_and_to_precision_round_half_up_on_the_exact_value() {
    // A tie on the exact value goes up; a value just under a written tie goes down.
    for (x, digits, text) in [
        (0.5, 0, "1"),
        (2.5, 0, "3"),
        (-2.5, 0, "-3"),
        (1.005, 2, "1.00"),
        (1.45, 1, "1.4"),
        (0.125, 2, "0.13"),
        (1.0, 3, "1.000"),
        (123.456, 10, "123.4560000000"),
        (-0.0, 2, "0.00"),
        (0.000001, 2, "0.00"),
        (1e21, 2, "1e+21"),
        (999999999999999900000.0, 0, "999999999999999868928"),
        (0.1, 20, "0.10000000000000000555"),
        (5e-324, 100, &format!("0.{}", "0".repeat(100))),
    ] {
        assert_eq!(to_fixed(x, digits), text, "({x:e}).toFixed({digits})");
    }
    for (x, digits, text) in [
        (1.25, Some(1), "1.3e+0"),
        (1.35, Some(1), "1.4e+0"),
        (12345.0, Some(2), "1.23e+4"),
        (0.00015, Some(0), "1e-4"),
        (0.0, Some(2), "0.00e+0"),
        (123456.0, None, "1.23456e+5"),
        (-5e-324, None, "-5e-324"),
        (1.0, Some(100), &format!("1.{}e+0", "0".repeat(100))),
    ] {
        assert_eq!(to_exponential(x, digits), text, "({x:e}).toExponential");
    }
    for (x, precision, text) in [
        (2.5, 1, "3"),
        (0.000001, 2, "0.0000010"),
        (0.0000001, 2, "1.0e-7"),
        (1e21, 3, "1.00e+21"),
        (123.456, 4, "123.5"),
        (123456.0, 2, "1.2e+5"),
        (99.95, 3, "100"),
        (0.0, 3, "0.00"),
        (-1.5, 1, "-2"),
    ] {
        assert_eq!(
            to_precision(x, precision),
            text,
            "({x:e}).toPrecision({precision})"
        );
    }
    for (x, radix, text) in [
        (255.0, 16, "ff"),
        (-255.0, 2, "-11111111"),
        (0.5, 2, "0.1"),
        (35.0, 36, "z"),
        (f64::NAN, 7, "NaN"),
        (-0.0, 16, "0"),
    ] {
        assert_eq!(to_radix_string(x, radix), text, "({x:e}).toString({radix})");
    }
}

#[test]
fn string_to_number_reads_every_literal_form_and_rounds_to_nearest_even() {
    let read = |text: &str| string_to_number(&units(text));
    for (text, number) in [
        ("", 0.0),
        (" \t\n\u{a0}\u{feff}\u{2028}", 0.0),
        ("12", 12.0),
        (" 12 ", 12.0),
        ("\u{3000}-12.5e1\u{2029}", -125.0),
        ("+.5", 0.5),
        ("5.", 5.0),
        ("0x1F", 31.0),
        ("0X1f", 31.0),
        ("0o17", 15.0),
        ("0b101", 5.0),
        ("Infinity", f64::INFINITY),
        ("  -Infinity ", f64::NEG_INFINITY),
        ("1e400", f64::INFINITY),
        ("1e-400", 0.0),
        ("9007199254740993", 9007199254740992.0),
        ("9007199254740995", 9007199254740996.0),
        ("0x20000000000001", 9007199254740992.0),
        ("0x20000000000003", 9007199254740996.0),
        // The 2^-1075 boundary: half the smallest subnormal goes to 0, the even one; any
        // more goes up.
        ("2.4703282292062327e-324", 0.0),
        ("2.4703282292062328e-324", 5e-324),
        ("4.9406564584124654e-324", 5e-324),
        ("2.2250738585072011e-308", 2.225073858507201e-308),
        ("1.7976931348623158e308", f64::MAX),
        ("1.7976931348623159e308", f64::INFINITY),
    ] {
        let read = read(text);
        assert!(
            read.to_bits() == number.to_bits(),
            "Number({text:?}) is {read:e}, not {number:e}"
        );
    }
    let half: String = std::iter::once("2.")
        .chain(std::iter::repeat_n("4703282292062327208828439643411068618252990130716238221279284125033775363510437593264991818081799618989828234772285886546332835517796989819938739800539093906315035659515570226392290858392449105184435931802849936536152500319370457678249219365623669863658480757001585769269903706311928279558551332927834338409351978015531246597263579574622766465272827220056374006485499977096599470454020828166226237857393450736339007967761930577506740176324673600968951340535537458516661134223766678604162159680461914467291840300530057530849048765391711386591646239524912623653881879636239373280423891018672348497668235089863388587925628302755995657524455507255189313690836254779186948667994968324049705821028513185451396213837722826145437693412532098591327667236328125e-324", 1))
        .collect();
    assert_eq!(read(&half), 0.0, "exactly 2^-1075");
    for text in [
        "1_000",
        "0x",
        "0x1g",
        "-0x10",
        "+0b1",
        "1e",
        "e5",
        ".",
        "infinity",
        "Infinity1",
        "12abc",
        "0b2",
        "0o8",
        "1n",
        "１２",
        "--1",
    ] {
        assert!(read(text).is_nan(), "Number({text:?}) is NaN");
    }

    // parseFloat takes the longest prefix, parseInt the digits of its radix.
    assert_eq!(parse_float(&units("  3.25e2xyz")), 325.0);
    assert_eq!(parse_float(&units("1e")), 1.0);
    assert_eq!(parse_float(&units("-Infinityx")), f64::NEG_INFINITY);
    assert_eq!(parse_float(&units(".5.5")), 0.5);
    assert!(parse_float(&units("0x10")) == 0.0);
    assert!(parse_float(&units("x1")).is_nan());
    assert_eq!(parse_int(&units(" -0x1F"), 0), -31.0);
    assert_eq!(parse_int(&units("0x1F"), 16), 31.0);
    assert!(parse_int(&units("0x1F"), 10) == 0.0);
    assert_eq!(parse_int(&units("0b11"), 0), 0.0);
    assert_eq!(parse_int(&units("z1"), 36), 1261.0);
    assert!(parse_int(&units("12"), 37).is_nan());
    assert!(parse_int(&units(""), 10).is_nan());

    // A literal has separators between digits, and in sloppy code a legacy octal form.
    for (text, number) in [
        ("1_000", 1000.0),
        ("1_0.5_5e1_0", 105.5e9),
        ("0x1_F", 31.0),
        ("0o1_7", 15.0),
        ("0b1_01", 5.0),
        ("010", 8.0),
        ("08", 8.0),
        ("09.5", 9.5),
        ("0.1", 0.1),
        (".5e-3", 0.0005),
        ("0", 0.0),
        ("9007199254740993", 9007199254740992.0),
    ] {
        assert_eq!(parse_literal(text), number, "{text}");
    }
}
