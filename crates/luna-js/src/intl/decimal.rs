//! ECMA-402's Intl mathematical values: what `NumberFormat` and `PluralRules` round and
//! format, exact for every Number, BigInt and numeric string, as `fixed_decimal`'s decimals.

use fixed_decimal::{Decimal, Sign};

use crate::heap::Value;
use crate::interp::Hint;
use crate::limits::BYTES_PER_UNIT;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::JsString;

/// An Intl mathematical value: a decimal (negative zero included), or one of the values
/// that are not finite.
#[derive(Clone, Debug, PartialEq)]
pub enum Mv {
    Nan,
    Infinity { negative: bool },
    Finite(Decimal),
}

impl Mv {
    /// Whether the value is below zero, negative zero and negative infinity included.
    pub fn is_negative(&self) -> bool {
        match self {
            Mv::Nan => false,
            Mv::Infinity { negative } => *negative,
            Mv::Finite(decimal) => decimal.sign == Sign::Negative,
        }
    }
}

/// The digits of the most significant decimal place `exponent` can shift past without
/// leaving `fixed_decimal`'s range.
const MAX_MAGNITUDE: i32 = 30_000;

/// The exact value of the finite Number `x`, as a decimal: every digit of its binary
/// fraction, negative zero kept.
pub fn exact(x: f64) -> Decimal {
    let negative = x.is_sign_negative();
    let bits = x.abs().to_bits();
    let (exponent, fraction) = ((bits >> 52) as i32, bits & ((1 << 52) - 1));
    let (mantissa, power) = match exponent {
        0 => (fraction, -1074),
        _ => (fraction | (1 << 52), exponent - 1075),
    };
    let mut text = if mantissa == 0 {
        "0".to_string()
    } else if power >= 0 {
        // mantissa × 2^power, an integer.
        let mut limbs = vec![
            mantissa % BASE,
            mantissa / BASE % BASE,
            mantissa / BASE / BASE,
        ];
        let mut left = power;
        while left > 0 {
            let step = left.min(29);
            multiply(&mut limbs, 1 << step);
            left -= step;
        }
        digits(&limbs)
    } else {
        // mantissa × 5^-power / 10^-power.
        let mut limbs = vec![
            mantissa % BASE,
            mantissa / BASE % BASE,
            mantissa / BASE / BASE,
        ];
        let mut left = -power;
        while left > 0 {
            let step = left.min(13);
            multiply(&mut limbs, 5u64.pow(step as u32));
            left -= step;
        }
        let digits = digits(&limbs);
        let places = (-power) as usize;
        let digits = format!(
            "{}{digits}",
            "0".repeat((places + 1).saturating_sub(digits.len()))
        );
        let (integer, fraction) = digits.split_at(digits.len() - places);
        format!("{integer}.{fraction}")
    };
    if negative {
        text.insert(0, '-');
    }
    let mut decimal = Decimal::try_from_str(&text).expect("a Number's digits parse");
    decimal.absolute.trim_end();
    decimal
}

/// The base of the limbs [`exact`] multiplies in.
const BASE: u64 = 1_000_000_000;

/// `limbs × factor`, the limbs in base 10^9, least significant first.
fn multiply(limbs: &mut Vec<u64>, factor: u64) {
    let mut carry = 0;
    for limb in limbs.iter_mut() {
        let product = *limb * factor + carry;
        *limb = product % BASE;
        carry = product / BASE;
    }
    while carry > 0 {
        limbs.push(carry % BASE);
        carry /= BASE;
    }
}

/// The decimal digits of `limbs`, without leading zeros.
fn digits(limbs: &[u64]) -> String {
    let mut text = String::new();
    for (index, limb) in limbs.iter().rev().enumerate() {
        match index {
            0 => text.push_str(&limb.to_string()),
            _ => text.push_str(&format!("{limb:09}")),
        }
    }
    let trimmed = text.trim_start_matches('0');
    match trimmed.is_empty() {
        true => "0".to_string(),
        false => trimmed.to_string(),
    }
}

/// `text` without the white space a StringNumericLiteral may have around it.
fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| {
        c.is_whitespace()
            || c == '\u{feff}'
            || (c as u32) < 0x10000 && crate::interp::is_white_space(c as u16)
    })
}

/// The digits and radix of a StringNumericLiteral written in hexadecimal, octal or binary.
fn radix_literal(text: &str) -> Option<(&str, u32)> {
    let text = trimmed(text);
    let (prefix, digits) = (text.get(..2)?, &text[2..]);
    let radix = match prefix {
        "0x" | "0X" => 16,
        "0o" | "0O" => 8,
        "0b" | "0B" => 2,
        _ => return None,
    };
    Some((digits, radix))
}

/// The value of a StringNumericLiteral, exact: `None` when `text` is not one (NaN). Digits
/// past those any format reads are rounded to one that keeps whether they were zeros.
pub fn parse(text: &str) -> Option<Mv> {
    if let Some((digits, radix)) = radix_literal(text) {
        return radix_integer(digits, radix);
    }
    let text = trimmed(text);
    if text.is_empty() {
        return Some(Mv::Finite(Decimal::from(0)));
    }
    let (negative, unsigned) = match text.as_bytes()[0] {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    if unsigned == "Infinity" {
        return Some(Mv::Infinity { negative });
    }
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => {
            let exponent = &unsigned[at + 1..];
            let digits = exponent.trim_start_matches(['+', '-']);
            if digits.is_empty()
                || exponent.len() - digits.len() > 1
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let value: i64 = digits.parse().unwrap_or(i64::MAX);
            let value = if exponent.starts_with('-') {
                -value
            } else {
                value
            };
            (&unsigned[..at], value)
        }
        None => (unsigned, 0),
    };
    let (integer, fraction) = match mantissa.split_once('.') {
        Some((integer, fraction)) => (integer, fraction),
        None => (mantissa, ""),
    };
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if (integer.is_empty() && fraction.is_empty()) || !all_digits(integer) || !all_digits(fraction)
    {
        return None;
    }
    let zero = || {
        let mut zero = Decimal::from(0);
        if negative {
            zero.sign = Sign::Negative;
        }
        Some(Mv::Finite(zero))
    };
    // The value is digits × 10^(exponent - the fraction's length).
    let digits = format!("{integer}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return zero();
    }
    let shift = exponent.saturating_sub(fraction.len() as i64);
    let magnitude = shift.saturating_add(digits.len() as i64);
    if magnitude > i64::from(MAX_MAGNITUDE) {
        return Some(Mv::Infinity { negative });
    }
    if magnitude < -i64::from(MAX_MAGNITUDE) {
        return zero();
    }
    // A format reads 101 significant digits at most (scientific notation's 100 fraction
    // digits), or 100 fraction digits; a digit past both only decides a rounding, which a
    // single 1 in its place decides alike.
    let kept = (magnitude + KEPT_PAST_FRACTION).max(KEPT_SIGNIFICANT) as usize;
    let rounded;
    let (digits, shift) = match digits.get(kept..) {
        Some(past) if !past.is_empty() => {
            let sticky = if past.bytes().all(|b| b == b'0') {
                ""
            } else {
                "1"
            };
            rounded = format!("{}{sticky}", &digits[..kept]);
            let dropped = (digits.len() - rounded.len()) as i64;
            (rounded.as_str(), shift + dropped)
        }
        _ => (digits, shift),
    };
    let mut decimal = Decimal::try_from_str(digits).ok()?;
    decimal.absolute.multiply_pow10(shift as i16);
    decimal.absolute.trim_end();
    if negative {
        decimal.sign = Sign::Negative;
    }
    Some(Mv::Finite(decimal))
}

/// The digits a string's value keeps past its most significant: more than a format reads as
/// significant digits, scientific notation's 100 fraction digits among them.
const KEPT_SIGNIFICANT: i64 = 110;

/// The digits a string's value keeps past its decimal point: more than a format reads as
/// fraction digits.
const KEPT_PAST_FRACTION: i64 = 110;

/// Whether the integer `digits` writes in `radix` (2, 8 or 16) has more decimal digits than
/// a decimal keeps; with the limb operations its conversion takes otherwise.
fn radix_cost(digits: &str, radix: u32) -> (bool, u64) {
    let significant = digits.trim_start_matches('0');
    let Some(first) = significant.chars().next().and_then(|c| c.to_digit(radix)) else {
        return (false, 0);
    };
    let bits = (significant.len() as u64 - 1) * u64::from(radix.trailing_zeros())
        + u64::from(32 - first.leading_zeros());
    if (bits - 1) as f64 * core::f64::consts::LOG10_2 >= f64::from(MAX_MAGNITUDE) {
        return (true, 0);
    }
    let limbs = bits.div_ceil(64) as usize;
    let cost = crate::bigint::from_digits_cost(radix, significant.len())
        + crate::bigint::to_string_cost(limbs);
    (false, cost)
}

/// The integer `digits` writes in `radix` (2, 8 or 16), exactly, or infinity past the
/// magnitudes a decimal keeps.
fn radix_integer(digits: &str, radix: u32) -> Option<Mv> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if radix_cost(digits, radix).0 {
        return Some(Mv::Infinity { negative: false });
    }
    let limbs = crate::bigint::from_digits(radix, digits.as_bytes()).ok()?;
    let text = crate::bigint::to_string(&limbs, 10);
    Decimal::try_from_str(&text).ok().map(Mv::Finite)
}

impl Runtime {
    /// ToIntlMathematicalValue: `value` as a decimal, exact for a BigInt and for a string
    /// of decimal digits however long. Reading a string is charged a unit per 64 code
    /// units, and its digits count against the memory cap while they are read.
    pub(crate) fn to_intl_mv(&mut self, value: &Value) -> Result<Mv, Exception> {
        let primitive = self.to_primitive(value, Hint::Number)?;
        if primitive.is::<crate::bigint::BigInt>() {
            let text = self.to_string(&primitive)?;
            let text = self.ascii(&text)?.unwrap_or_default();
            return Ok(parse(&text).unwrap_or(Mv::Nan));
        }
        if let Some(string) = JsString::from_value(&primitive) {
            let length = string.len() as u64;
            self.charge(length / BYTES_PER_UNIT)?;
            let _room = self.room(length.saturating_mul(Room::VALUE))?;
            let text: String = String::from_utf16_lossy(&string.units().collect::<Vec<_>>());
            if let Some((digits, radix)) = radix_literal(&text) {
                let (_, cost) = radix_cost(digits, radix);
                self.charge_limb_ops(cost)?;
            }
            return Ok(parse(&text).unwrap_or(Mv::Nan));
        }
        let x = self.to_number(&primitive)?;
        Ok(number(x))
    }
}

/// The Intl mathematical value of the Number `x`.
pub fn number(x: f64) -> Mv {
    match x {
        x if x.is_nan() => Mv::Nan,
        x if x.is_infinite() => Mv::Infinity { negative: x < 0.0 },
        x => Mv::Finite(exact(x)),
    }
}
