//! BigInt values, as official QuickJS's 2025 design has them, "optimized for small
//! numbers": a BigInt that fits one 64-bit word is held in that word, a larger one as an
//! array of 64-bit limbs in two's complement, the least significant first, as few as hold
//! it. The arithmetic is on those arrays: schoolbook multiplication and Knuth's division,
//! as QuickJS's (ported in spirit, MIT; the notice is in `LICENSE-QUICKJS`).
//!
//! A BigInt has at most [`MAX_BITS`] bits, QuickJS's bound; an operation whose result would
//! have more fails with [`TooLarge`].

#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::heap::{Accounted, Copier, Kind, Nothing, Trace, Tracer, Value};

/// The most bits a BigInt may have, its sign bit included: 2^20, official QuickJS's bound.
pub const MAX_BITS: u64 = 1 << 20;

/// The most limbs a BigInt may have.
pub const MAX_LIMBS: usize = (MAX_BITS / 64) as usize;

/// An operation whose result would have more than [`MAX_BITS`] bits.
#[derive(Debug, PartialEq, Eq)]
pub struct TooLarge;

/// Limbs in two's complement, the least significant first, as few as hold the value.
pub type Limbs = Vec<u64>;

/// A BigInt's cell.
pub struct BigInt {
    repr: Repr,
}

enum Repr {
    /// The value, when it fits one word.
    Small(i64),
    /// The limbs, two or more.
    Big(Box<[u64]>),
}

/// The accounted size of a BigInt without its limbs.
pub(crate) const BIGINT_SIZE: u64 = 48;

impl Accounted for BigInt {
    const SIZE: u64 = BIGINT_SIZE;

    fn extra(&self) -> u64 {
        match &self.repr {
            Repr::Small(_) => 0,
            Repr::Big(limbs) => 8 * limbs.len() as u64,
        }
    }
}

impl Trace for BigInt {
    type Holds = Nothing;
    const KIND: Kind = Kind::BigInt;

    fn trace(&self, _: &mut Tracer<'_>) {}

    const COPIES: bool = true;

    fn copy(&self, _: &mut Copier<'_>) -> BigInt {
        let repr = match &self.repr {
            Repr::Small(word) => Repr::Small(*word),
            Repr::Big(limbs) => Repr::Big(limbs.clone()),
        };
        BigInt { repr }
    }
}

impl BigInt {
    /// The BigInt of `limbs`, which need not be as few as hold it.
    pub fn from_limbs(mut limbs: Limbs) -> BigInt {
        normalize(&mut limbs);
        let repr = match limbs[..] {
            [word] => Repr::Small(word as i64),
            _ => Repr::Big(limbs.into_boxed_slice()),
        };
        BigInt { repr }
    }

    /// The BigInt of `value`.
    pub fn from_i64(value: i64) -> BigInt {
        BigInt {
            repr: Repr::Small(value),
        }
    }

    /// Whether the value is held in one word, without limbs of its own.
    pub fn is_small(&self) -> bool {
        matches!(self.repr, Repr::Small(_))
    }

    /// The value, when it fits one word.
    pub fn as_i64(&self) -> Option<i64> {
        match self.repr {
            Repr::Small(value) => Some(value),
            Repr::Big(_) => None,
        }
    }

    /// The value's limbs.
    pub fn limbs(&self) -> Cow<'_, [u64]> {
        match &self.repr {
            Repr::Small(value) => Cow::Owned(vec![*value as u64]),
            Repr::Big(limbs) => Cow::Borrowed(limbs),
        }
    }

    /// How many limbs the value takes.
    pub fn limb_count(&self) -> usize {
        match &self.repr {
            Repr::Small(_) => 1,
            Repr::Big(limbs) => limbs.len(),
        }
    }

    /// Whether the value is 0.
    pub fn is_zero(&self) -> bool {
        matches!(self.repr, Repr::Small(0))
    }

    /// Whether the value is below 0.
    pub fn is_negative(&self) -> bool {
        match &self.repr {
            Repr::Small(value) => *value < 0,
            Repr::Big(limbs) => negative(limbs),
        }
    }

    /// The BigInt a value refers to, when it refers to one.
    pub fn from_value(value: &Value) -> Option<crate::heap::Ref<BigInt>> {
        value.to_ref()
    }
}

fn negative(limbs: &[u64]) -> bool {
    limbs.last().is_some_and(|top| *top >> 63 == 1)
}

/// The limb that extends `limbs` upwards: all ones below 0, else 0.
fn sign_limb(limbs: &[u64]) -> u64 {
    if negative(limbs) { u64::MAX } else { 0 }
}

/// Drops the limbs above the first that holds the value.
fn normalize(limbs: &mut Limbs) {
    if limbs.is_empty() {
        limbs.push(0);
    }
    while let [.., below, top] = limbs[..] {
        let redundant = (top == 0 && below >> 63 == 0) || (top == u64::MAX && below >> 63 == 1);
        if !redundant {
            break;
        }
        limbs.pop();
    }
}

/// `limbs` sign-extended to `len` limbs.
fn extend(limbs: &[u64], len: usize) -> Limbs {
    let mut extended = limbs.to_vec();
    extended.resize(len.max(limbs.len()), sign_limb(limbs));
    extended
}

/// Fails before an operation whose result would take `limbs` limbs, two more than the
/// most it may come down to.
fn room(limbs: usize) -> Result<(), TooLarge> {
    if limbs > MAX_LIMBS + 2 {
        return Err(TooLarge);
    }
    Ok(())
}

/// `limbs`, as few as hold the value, unless that is more than [`MAX_LIMBS`].
fn checked(mut limbs: Limbs) -> Result<Limbs, TooLarge> {
    normalize(&mut limbs);
    if limbs.len() > MAX_LIMBS {
        return Err(TooLarge);
    }
    Ok(limbs)
}

pub fn add(a: &[u64], b: &[u64]) -> Result<Limbs, TooLarge> {
    let len = a.len().max(b.len()) + 1;
    room(len)?;
    let (a, b) = (extend(a, len), extend(b, len));
    let mut carry = false;
    let sum = a
        .iter()
        .zip(&b)
        .map(|(x, y)| {
            let (s, c1) = x.overflowing_add(*y);
            let (s, c2) = s.overflowing_add(u64::from(carry));
            carry = c1 || c2;
            s
        })
        .collect();
    checked(sum)
}

pub fn neg(a: &[u64]) -> Result<Limbs, TooLarge> {
    let len = a.len() + 1;
    let inverted: Limbs = extend(a, len).iter().map(|limb| !limb).collect();
    add(&inverted, &[1])
}

pub fn sub(a: &[u64], b: &[u64]) -> Result<Limbs, TooLarge> {
    add(a, &neg(b)?)
}

/// The absolute value as unsigned limbs without leading zeros (empty for 0), and whether
/// the value is below 0.
fn magnitude(a: &[u64]) -> (bool, Vec<u64>) {
    let is_negative = negative(a);
    let mut magnitude = if is_negative {
        // The negation of a normalized value needs one limb more at most.
        let mut inverted: Limbs = extend(a, a.len() + 1).iter().map(|limb| !limb).collect();
        for limb in &mut inverted {
            let (sum, carry) = limb.overflowing_add(1);
            *limb = sum;
            if !carry {
                break;
            }
        }
        inverted
    } else {
        a.to_vec()
    };
    while magnitude.last() == Some(&0) {
        magnitude.pop();
    }
    (is_negative, magnitude)
}

/// The two's complement limbs of a sign and a magnitude.
fn signed(negative: bool, mut magnitude: Vec<u64>) -> Result<Limbs, TooLarge> {
    magnitude.push(0);
    match negative {
        true => {
            let mut limbs = magnitude;
            normalize(&mut limbs);
            let negated = neg(&limbs)?;
            checked(negated)
        }
        false => checked(magnitude),
    }
}

/// The magnitudes multiplied, schoolbook.
fn mul_magnitudes(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut product = vec![0u64; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u128;
        for (j, y) in b.iter().enumerate() {
            let t = u128::from(*x) * u128::from(*y) + u128::from(product[i + j]) + carry;
            product[i + j] = t as u64;
            carry = t >> 64;
        }
        product[i + b.len()] = carry as u64;
    }
    while product.last() == Some(&0) {
        product.pop();
    }
    product
}

pub fn mul(a: &[u64], b: &[u64]) -> Result<Limbs, TooLarge> {
    room(a.len() + b.len() - 1)?;
    let ((na, ma), (nb, mb)) = (magnitude(a), magnitude(b));
    signed(na != nb, mul_magnitudes(&ma, &mb))
}

fn cmp_magnitudes(a: &[u64], b: &[u64]) -> Ordering {
    a.len()
        .cmp(&b.len())
        .then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// The quotient and remainder of magnitudes, `v` not 0 (Knuth's algorithm D).
fn divrem_magnitudes(u: &[u64], v: &[u64]) -> (Vec<u64>, Vec<u64>) {
    if cmp_magnitudes(u, v) == Ordering::Less {
        return (Vec::new(), u.to_vec());
    }
    if let [d] = v[..] {
        let mut quotient = vec![0u64; u.len()];
        let mut rest = 0u128;
        for (i, limb) in u.iter().enumerate().rev() {
            let t = rest << 64 | u128::from(*limb);
            quotient[i] = (t / u128::from(d)) as u64;
            rest = t % u128::from(d);
        }
        while quotient.last() == Some(&0) {
            quotient.pop();
        }
        let remainder = if rest == 0 {
            Vec::new()
        } else {
            vec![rest as u64]
        };
        return (quotient, remainder);
    }
    let n = v.len();
    let m = u.len() - n;
    let shift = v[n - 1].leading_zeros();
    let shl = |x: &[u64], extra: usize| {
        let mut out = vec![0u64; x.len() + extra];
        for (i, limb) in x.iter().enumerate() {
            out[i] |= limb << shift;
            if shift != 0 {
                out[i + 1] |= limb >> (64 - shift);
            }
        }
        out
    };
    let vn = {
        let mut vn = shl(v, 1);
        vn.truncate(n);
        vn
    };
    let mut un = shl(u, 1);
    let mut quotient = vec![0u64; m + 1];
    let base = 1u128 << 64;
    for j in (0..=m).rev() {
        let num = u128::from(un[j + n]) << 64 | u128::from(un[j + n - 1]);
        let mut qhat = num / u128::from(vn[n - 1]);
        let mut rhat = num % u128::from(vn[n - 1]);
        while qhat >= base
            || qhat * u128::from(vn[n - 2]) > (rhat << 64 | u128::from(un[j + n - 2]))
        {
            qhat -= 1;
            rhat += u128::from(vn[n - 1]);
            if rhat >= base {
                break;
            }
        }
        // un[j..=j+n] -= qhat × vn
        let mut borrow = 0i128;
        let mut carry = 0u128;
        for i in 0..n {
            let p = qhat * u128::from(vn[i]) + carry;
            carry = p >> 64;
            let t = i128::from(un[i + j]) - borrow - i128::from(p as u64);
            un[i + j] = t as u64;
            borrow = i128::from(t < 0);
        }
        let t = i128::from(un[j + n]) - borrow - carry as i128;
        un[j + n] = t as u64;
        if t < 0 {
            // Added back: qhat was one too many.
            qhat -= 1;
            let mut carry = 0u128;
            for i in 0..n {
                let s = u128::from(un[i + j]) + u128::from(vn[i]) + carry;
                un[i + j] = s as u64;
                carry = s >> 64;
            }
            un[j + n] = un[j + n].wrapping_add(carry as u64);
        }
        quotient[j] = qhat as u64;
    }
    let mut remainder = vec![0u64; n];
    for i in 0..n {
        remainder[i] = un[i] >> shift;
        if shift != 0 {
            remainder[i] |= un[i + 1] << (64 - shift);
        }
    }
    for limbs in [&mut quotient, &mut remainder] {
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
    }
    (quotient, remainder)
}

/// The quotient truncated toward 0, and the remainder with the dividend's sign; `None`
/// when `b` is 0.
pub fn divrem(a: &[u64], b: &[u64]) -> Option<(Limbs, Limbs)> {
    let ((na, ma), (nb, mb)) = (magnitude(a), magnitude(b));
    if mb.is_empty() {
        return None;
    }
    let (q, r) = divrem_magnitudes(&ma, &mb);
    let quotient = signed(na != nb, q).expect("a quotient is no larger than its dividend");
    let remainder = signed(na, r).expect("a remainder is no larger than its dividend");
    Some((quotient, remainder))
}

/// How many bits the magnitude of `a` has.
pub fn bit_length(a: &[u64]) -> u64 {
    let (_, magnitude) = magnitude(a);
    match magnitude.last() {
        None => 0,
        Some(top) => 64 * magnitude.len() as u64 - u64::from(top.leading_zeros()),
    }
}

/// Whether `a` to the power `exponent` is within [`MAX_BITS`], or may be: one past it is
/// found when it is computed.
pub fn pow_fits(a: &[u64], exponent: u64) -> bool {
    let bits = bit_length(a);
    bits <= 1 || (bits - 1).saturating_mul(exponent) < MAX_BITS
}

/// `a` to the power `exponent`, by squaring.
pub fn pow(a: &[u64], exponent: u64) -> Result<Limbs, TooLarge> {
    let (is_negative, base) = magnitude(a);
    let negative_result = is_negative && exponent % 2 == 1;
    match base[..] {
        [] if exponent == 0 => return Ok(vec![1]),
        [] => return Ok(vec![0]),
        [1] => return signed(negative_result, vec![1]),
        _ => {}
    }
    // At least 2^((bits − 1) × exponent): past the bound, it is not computed.
    if !pow_fits(a, exponent) {
        return Err(TooLarge);
    }
    let mut result = vec![1u64];
    let mut square = base;
    let mut e = exponent;
    while e > 0 {
        if e & 1 == 1 {
            result = mul_magnitudes(&result, &square);
        }
        e >>= 1;
        if e > 0 {
            square = mul_magnitudes(&square, &square);
        }
    }
    signed(negative_result, result)
}

/// The cost in limb operations of `pow`: about the square of the result's limbs.
pub fn pow_cost(a: &[u64], exponent: u64) -> u64 {
    let bits = bit_length(a).saturating_mul(exponent).min(MAX_BITS);
    let limbs = bits / 64 + 1;
    limbs.saturating_mul(limbs)
}

/// `a × 2^n`, or `a ÷ 2^-n` rounded down for a negative `n`.
pub fn shift_left(a: &[u64], n: i64) -> Result<Limbs, TooLarge> {
    if n < 0 {
        return Ok(shift_right(a, n.unsigned_abs()));
    }
    let n = n as u64;
    if a == [0] {
        return Ok(vec![0]);
    }
    if n >= MAX_BITS + 64 {
        return Err(TooLarge);
    }
    let (words, bits) = ((n / 64) as usize, (n % 64) as u32);
    room(a.len() + words + 1)?;
    let source = extend(a, a.len() + 1);
    let mut out = vec![0u64; words];
    let mut previous = 0u64;
    for limb in &source {
        out.push(match bits {
            0 => *limb,
            _ => limb << bits | previous >> (64 - bits),
        });
        previous = *limb;
    }
    checked(out)
}

/// `a ÷ 2^n` rounded down: what `>>` gives.
pub fn shift_right(a: &[u64], n: u64) -> Limbs {
    let sign = sign_limb(a);
    let words = (n / 64).min(a.len() as u64) as usize;
    let bits = if words == a.len() { 0 } else { (n % 64) as u32 };
    let mut out: Limbs = a[words..].to_vec();
    if out.is_empty() {
        return vec![sign];
    }
    if bits != 0 {
        for i in 0..out.len() {
            let next = out.get(i + 1).copied().unwrap_or(sign);
            out[i] = out[i] >> bits | next << (64 - bits);
        }
    }
    normalize(&mut out);
    out
}

/// The bitwise operators, in two's complement.
#[derive(Clone, Copy)]
pub enum Bitwise {
    And,
    Or,
    Xor,
}

pub fn bitwise(op: Bitwise, a: &[u64], b: &[u64]) -> Limbs {
    let len = a.len().max(b.len());
    let (a, b) = (extend(a, len), extend(b, len));
    let mut out: Limbs = a
        .iter()
        .zip(&b)
        .map(|(x, y)| match op {
            Bitwise::And => x & y,
            Bitwise::Or => x | y,
            Bitwise::Xor => x ^ y,
        })
        .collect();
    normalize(&mut out);
    out
}

pub fn not(a: &[u64]) -> Limbs {
    let mut out: Limbs = a.iter().map(|limb| !limb).collect();
    normalize(&mut out);
    out
}

pub fn cmp(a: &[u64], b: &[u64]) -> Ordering {
    let (na, nb) = (negative(a), negative(b));
    if na != nb {
        return if na {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    // Normalized: of one sign, more limbs is further from 0.
    let by_length = a.len().cmp(&b.len());
    let by_length = if na { by_length.reverse() } else { by_length };
    by_length.then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

/// The Number nearest `a`, half way to the even one.
pub fn to_f64(a: &[u64]) -> f64 {
    let (is_negative, magnitude) = magnitude(a);
    let value = match magnitude[..] {
        [] => 0.0,
        [low] => low as f64,
        _ => {
            let leading = magnitude.last().map_or(0, |top| top.leading_zeros());
            let bits = 64 * magnitude.len() as u64 - u64::from(leading);
            // The top 64 bits, the lowest of them sticky for any bit set below: rounded
            // once to 53 bits as the 64 would be.
            let drop = bits - 64;
            let (word, rest) = ((drop / 64) as usize, (drop % 64) as u32);
            let mut top = magnitude[word] >> rest;
            if rest != 0 {
                top |= magnitude[word + 1] << (64 - rest);
            }
            let below = magnitude[..word].iter().any(|limb| *limb != 0)
                || (rest != 0 && magnitude[word] & ((1 << rest) - 1) != 0);
            let top = top | u64::from(below);
            match drop {
                1100.. => f64::INFINITY,
                _ => luna_js_num::libm::scalbn(top as f64, drop as i32),
            }
        }
    };
    if is_negative { -value } else { value }
}

/// The limbs of `x`, an integral finite Number.
pub fn from_f64(x: f64) -> Limbs {
    debug_assert!(x.is_finite() && x.trunc() == x);
    let bits = x.abs().to_bits();
    let exponent = (bits >> 52) as i64;
    if exponent == 0 {
        return vec![0];
    }
    let mantissa = bits & ((1 << 52) - 1) | 1 << 52;
    let shift = exponent - 1075;
    let magnitude = if shift >= 0 {
        shift_left(&[mantissa], shift).expect("a Number has at most 1024 bits")
    } else {
        vec![mantissa >> -shift]
    };
    if x < 0.0 {
        neg(&magnitude).expect("a Number has at most 1024 bits")
    } else {
        magnitude
    }
}

/// How `a` compares with the Number `x`; `None` when `x` is NaN.
pub fn cmp_f64(a: &[u64], x: f64) -> Option<Ordering> {
    if x.is_nan() {
        return None;
    }
    if x.is_infinite() {
        return Some(if x > 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    let floor = x.floor();
    Some(match cmp(a, &from_f64(floor)) {
        Ordering::Equal if x > floor => Ordering::Less,
        order => order,
    })
}

/// The digits a `u64` chunk holds in `radix`, and `radix` to that power.
fn chunk(radix: u32) -> (usize, u64) {
    let (mut digits, mut power) = (0, 1u64);
    while let Some(next) = power.checked_mul(u64::from(radix)) {
        power = next;
        digits += 1;
    }
    (digits, power)
}

/// `a` in `radix`, from 2 to 36, with a `-` below 0.
pub fn to_string(a: &[u64], radix: u32) -> String {
    let (is_negative, mut magnitude) = magnitude(a);
    if magnitude.is_empty() {
        return "0".into();
    }
    let (digits, power) = chunk(radix);
    let mut chunks = Vec::new();
    while !magnitude.is_empty() {
        let (quotient, remainder) = divrem_magnitudes(&magnitude, &[power]);
        chunks.push(remainder.first().copied().unwrap_or(0));
        magnitude = quotient;
    }
    let mut text = String::new();
    if is_negative {
        text.push('-');
    }
    let digit = |d: u64| char::from_digit(d as u32, radix).expect("a digit of the radix");
    for (index, mut value) in chunks.into_iter().rev().enumerate() {
        let mut part = Vec::new();
        while value > 0 {
            part.push(digit(value % u64::from(radix)));
            value /= u64::from(radix);
        }
        if index > 0 {
            part.resize(digits, '0');
        }
        text.extend(part.iter().rev());
    }
    text
}

/// The limb operations [`to_string`] of `limbs` limbs takes: a division of what is left by
/// each chunk of digits, about 63 bits each.
pub fn to_string_cost(limbs: usize) -> u64 {
    let limbs = limbs as u64;
    limbs * (limbs * 64).div_ceil(63) / 2
}

/// The leading digits of `digits` that are zeros.
fn leading_zeros(digits: &[u8]) -> usize {
    digits
        .iter()
        .position(|d| *d != b'0')
        .unwrap_or(digits.len())
}

/// Whether an integer of `significant` digits after its leading zeros in `radix` is
/// refused from the count of its digits alone, as official QuickJS refuses it: when the bits its digits may need,
/// 27/8 a decimal digit, and a bit for the sign take more than [`MAX_BITS`].
pub fn too_many_digits(radix: u32, significant: usize) -> bool {
    let significant = significant as u64;
    let bits = match radix {
        10 => (significant * 27).div_ceil(8),
        _ => significant * u64::from(32 - (radix - 1).leading_zeros()),
    };
    bits / 64 + 1 > MAX_BITS / 64
}

/// The limb operations [`from_digits`] of `significant` digits after the leading zeros
/// takes: a multiplication of what is read so far for each chunk of digits.
pub fn from_digits_cost(radix: u32, significant: usize) -> u64 {
    let significant = significant as u64;
    let (per_chunk, _) = chunk(radix);
    let limbs = (significant as f64 * f64::from(radix).log2() / 64.0).ceil() as u64;
    limbs * significant.div_ceil(per_chunk as u64) / 2
}

/// The non-negative integer `digits` (ASCII, each below `radix`) spell.
pub fn from_digits(radix: u32, digits: &[u8]) -> Result<Limbs, TooLarge> {
    let digits = &digits[leading_zeros(digits)..];
    // Each digit but the first adds at least one bit.
    if digits.len() as u64 > MAX_BITS {
        return Err(TooLarge);
    }
    let (per_chunk, power) = chunk(radix);
    let mut magnitude: Vec<u64> = Vec::new();
    let value = |text: &[u8]| {
        text.iter().fold(0u64, |value, d| {
            value * u64::from(radix) + u64::from((*d as char).to_digit(radix).expect("a digit"))
        })
    };
    let head = digits.len() % per_chunk;
    let mut parts: Vec<(&[u8], u64)> = Vec::new();
    if head != 0 {
        parts.push((&digits[..head], u64::from(radix).pow(head as u32)));
    }
    parts.extend(digits[head..].chunks(per_chunk).map(|part| (part, power)));
    for (part, scale) in parts {
        let mut carry = u128::from(value(part));
        for limb in &mut magnitude {
            let t = u128::from(*limb) * u128::from(scale) + carry;
            *limb = t as u64;
            carry = t >> 64;
        }
        if carry != 0 {
            magnitude.push(carry as u64);
        }
        if magnitude.len() > MAX_LIMBS + 1 {
            return Err(TooLarge);
        }
    }
    signed(false, magnitude)
}

/// `a` modulo 2^bits, from 0 up: `BigInt.asUintN`.
pub fn as_uint_n(a: &[u64], bits: u64) -> Result<Limbs, TooLarge> {
    if bits == 0 {
        return Ok(vec![0]);
    }
    if !negative(a) && bit_length(a) <= bits {
        return Ok(a.to_vec());
    }
    if bits > MAX_BITS {
        return Err(TooLarge);
    }
    let len = bits.div_ceil(64) as usize;
    let mut out = extend(a, len);
    out.truncate(len);
    let rest = bits % 64;
    if rest != 0 {
        out[len - 1] &= (1 << rest) - 1;
    }
    out.push(0);
    checked(out)
}

/// `a` modulo 2^bits, from −2^(bits − 1) up: `BigInt.asIntN`.
pub fn as_int_n(a: &[u64], bits: u64) -> Result<Limbs, TooLarge> {
    if bits == 0 {
        return Ok(vec![0]);
    }
    if bit_length(a) < bits {
        return Ok(a.to_vec());
    }
    let unsigned = as_uint_n(a, bits)?;
    let top = bits - 1;
    let (word, bit) = ((top / 64) as usize, top % 64);
    let set = unsigned.get(word).is_some_and(|limb| limb >> bit & 1 == 1);
    if !set {
        return Ok(unsigned);
    }
    let modulus = shift_left(&[1], bits as i64)?;
    sub(&unsigned, &modulus)
}
