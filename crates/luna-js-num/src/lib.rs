//! JavaScript's number operations where Rust spells them differently, with JavaScript's meaning.
//! One implementation for `luna-js` and for Rust compiled from scripts.

#![forbid(unsafe_code)]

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

/// Whether `unit` is white space or a line terminator: what a number's text may start and
/// end with, and what `trim` removes.
pub fn is_white_space(unit: u16) -> bool {
    matches!(
        unit,
        0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

/// The ASCII text of `units`, when every unit is ASCII.
fn ascii(units: &[u16]) -> Option<String> {
    let bytes = units.iter().map(|unit| u8::try_from(*unit).ok());
    let bytes: Option<Vec<u8>> = bytes.collect();
    String::from_utf8(bytes?)
        .ok()
        .filter(|text| text.is_ascii())
}

/// How many of the first bytes of `text` are a decimal literal: digits with at most one
/// point, then an exponent when digits follow its `e`. Zero when there is no digit.
fn decimal_prefix(text: &[u8]) -> usize {
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let whole = digits(0);
    let mut end = whole;
    let mut fraction = 0;
    if text.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return 0;
    }
    if let Some(b'e' | b'E') = text.get(end) {
        let sign = usize::from(matches!(text.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    end
}

/// The number a string converts to (ECMA-262 StringToNumber): white space around a decimal
/// literal, `Infinity` with a sign, or a `0x`, `0o` or `0b` integer; nothing is 0 and
/// anything else NaN.
// shortcut: Rust's correctly rounded parse of a decimal literal, and an octal integer summed
// digit by digit, which rounds more than once above 2^53; the port of QuickJS's dtoa
// replaces both.
pub fn string_to_number(units: &[u16]) -> f64 {
    let Some(start) = units.iter().position(|unit| !is_white_space(*unit)) else {
        return 0.0;
    };
    let end = units
        .iter()
        .rposition(|unit| !is_white_space(*unit))
        .map_or(0, |last| last + 1);
    let Some(text) = ascii(&units[start..end]) else {
        return f64::NAN;
    };
    let radix = match text.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        let digits: Option<Vec<u32>> = text[2..].chars().map(|c| c.to_digit(radix)).collect();
        return match digits {
            Some(digits) if !digits.is_empty() => integer(&digits, radix),
            _ => f64::NAN,
        };
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(&text);
    if unsigned == "Infinity" {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    match decimal_prefix(unsigned.as_bytes()) == unsigned.len() && !unsigned.is_empty() {
        true => text.parse().unwrap_or(f64::NAN),
        false => f64::NAN,
    }
}

/// The integer `digits` spell in `radix`, rounded to the nearest double: exactly for a
/// radix that is a power of two or ten, and digit by digit for the others, where ECMA-262
/// lets an implementation approximate.
fn integer(digits: &[u32], radix: u32) -> f64 {
    if radix == 10 {
        let text: String = digits
            .iter()
            .map(|digit| char::from_digit(*digit, 10).expect("a decimal digit"))
            .collect();
        return text.parse().expect("digits are a number");
    }
    if !radix.is_power_of_two() {
        let sum = |sum: f64, digit: &u32| sum * f64::from(radix) + f64::from(*digit);
        return digits.iter().fold(0.0, sum);
    }
    // The first 54 bits, the last of them to round with, and whether any bit after them
    // is set; `dropped` counts the bits not in `mantissa`.
    let (mut mantissa, mut dropped, mut sticky) = (0_u64, 0_i32, false);
    for digit in digits {
        for bit in (0..radix.trailing_zeros()).rev() {
            let bit = u64::from(digit >> bit & 1);
            if mantissa >> 53 == 0 {
                mantissa = mantissa << 1 | bit;
            } else {
                dropped += 1;
                sticky |= bit == 1;
            }
        }
    }
    if mantissa >> 53 != 0 {
        let half = mantissa & 1 == 1;
        mantissa >>= 1;
        dropped += 1;
        // Half way rounds to the even neighbour.
        if half && (sticky || mantissa & 1 == 1) {
            mantissa += 1;
        }
    }
    mantissa as f64 * libm::scalbn(1.0, dropped)
}

/// `parseFloat` of a string: the number its longest prefix that is a decimal literal
/// spells, after leading white space; NaN when there is none.
pub fn parse_float(units: &[u16]) -> f64 {
    let start = units.iter().position(|unit| !is_white_space(*unit));
    let rest = &units[start.unwrap_or(units.len())..];
    // Only ASCII can be part of the literal.
    let ascii: Vec<u8> = rest
        .iter()
        .map_while(|unit| u8::try_from(*unit).ok().filter(u8::is_ascii))
        .collect();
    let sign = usize::from(matches!(ascii.first(), Some(b'+' | b'-')));
    let negative = ascii.first() == Some(&b'-');
    let unsigned = &ascii[sign..];
    if unsigned.starts_with(b"Infinity") {
        return if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let length = decimal_prefix(unsigned);
    if length == 0 {
        return f64::NAN;
    }
    let text = std::str::from_utf8(&ascii[..sign + length]).expect("ASCII");
    text.parse().unwrap_or(f64::NAN)
}

/// `parseInt` of a string in `radix`, which is ToInt32 of the radix argument: the integer
/// its longest prefix of digits spells, after leading white space and a sign; NaN when
/// there is no digit or the radix is not 0 or from 2 to 36.
pub fn parse_int(units: &[u16], radix: i32) -> f64 {
    let start = units.iter().position(|unit| !is_white_space(*unit));
    let mut rest = &units[start.unwrap_or(units.len())..];
    let negative = rest.first() == Some(&u16::from(b'-'));
    if matches!(rest.first(), Some(sign) if *sign == u16::from(b'+') || *sign == u16::from(b'-')) {
        rest = &rest[1..];
    }
    let mut radix = match radix {
        0 => None,
        2..=36 => Some(radix as u32),
        _ => return f64::NAN,
    };
    let is = |unit: Option<&u16>, wanted: &[u8]| {
        unit.is_some_and(|unit| wanted.iter().any(|byte| *unit == u16::from(*byte)))
    };
    if matches!(radix, None | Some(16)) && is(rest.first(), b"0") && is(rest.get(1), b"xX") {
        (rest, radix) = (&rest[2..], Some(16));
    }
    let radix = radix.unwrap_or(10);
    let digit = |unit: &u16| char::from_u32(u32::from(*unit))?.to_digit(radix);
    let digits: Vec<u32> = rest.iter().map_while(digit).collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    let value = integer(&digits, radix);
    if negative { -value } else { value }
}
