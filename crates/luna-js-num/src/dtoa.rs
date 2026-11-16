//! Number-to-string and string-to-number: official QuickJS's `dtoa.c` (2025, Fabrice
//! Bellard, MIT; the notice is in `LICENSE-QUICKJS`), ported. Big integers of 32-bit limbs
//! make every conversion exact or correctly rounded: the shortest digits that read back, a
//! fixed count of digits or of fraction digits rounded half up on the exact value, in any
//! radix from 2 to 36, and the reading of digits in any radix rounded to nearest even.
//!
//! One departure, in radix 10 only: where the digits nearest a Number at some length do not
//! read back as it and the other neighbour does (a power of two, whose Number below is half
//! as far as the one above), that neighbour is written, so the digits are the fewest
//! ECMA-262's Number::toString asks for. QuickJS writes one more digit there.

use std::ops::Range;

const LIMB_BITS: i32 = 32;
const RADIX_MAX: u32 = 36;
/// The limbs a number may need: about 2^(1072 + 53) × 36^100, with room for a shift.
const LIMBS: usize = 60;

type Limb = u32;
type DLimb = u64;

/// A non-negative integer, `tab[i]` times 2^(32 i) summed; `len` is at least 1.
#[derive(Clone)]
struct Mpb {
    len: usize,
    tab: [Limb; LIMBS],
    /// The limb operations done on it by multiplying, dividing and writing digits.
    ops: u64,
}

impl Mpb {
    fn new() -> Mpb {
        Mpb {
            len: 1,
            tab: [0; LIMBS],
            ops: 0,
        }
    }

    fn renorm(&mut self) {
        while self.len > 1 && self.tab[self.len - 1] == 0 {
            self.len -= 1;
        }
    }

    fn set_u64(&mut self, m: u64) {
        self.tab[0] = m as Limb;
        self.tab[1] = (m >> LIMB_BITS) as Limb;
        self.len = if self.tab[1] == 0 { 1 } else { 2 };
    }

    fn get_u64(&self) -> u64 {
        if self.len == 1 {
            u64::from(self.tab[0])
        } else {
            u64::from(self.tab[0]) | u64::from(self.tab[1]) << LIMB_BITS
        }
    }

    fn get_bit(&self, k: i32) -> Limb {
        let l = (k as u32 / LIMB_BITS as u32) as usize;
        let k = k & (LIMB_BITS - 1);
        if l >= self.len {
            0
        } else {
            (self.tab[l] >> k) & 1
        }
    }

    /// The position of the highest bit set, or −1 for zero.
    fn floor_log2(&self) -> i32 {
        let v = self.tab[self.len - 1];
        if v == 0 {
            -1
        } else {
            self.len as i32 * LIMB_BITS - 1 - v.leading_zeros() as i32
        }
    }

    fn cmp(&self, b: &Mpb) -> std::cmp::Ordering {
        self.len.cmp(&b.len).then_with(|| {
            self.tab[..self.len]
                .iter()
                .rev()
                .cmp(b.tab[..b.len].iter().rev())
        })
    }

    /// `round(self / 2^shift)`; a negative `shift` multiplies.
    fn shr_round(&mut self, shift: i32, rnd: Round) {
        if shift == 0 {
            return;
        }
        if shift < 0 {
            let shift = -shift;
            let l = (shift as u32 / LIMB_BITS as u32) as usize;
            let shift = shift & (LIMB_BITS - 1);
            if shift != 0 {
                let carry = mp_shl(&mut self.tab[..self.len], shift, 0);
                self.tab[self.len] = carry;
                self.len += 1;
                self.renorm();
            }
            if l > 0 {
                self.tab.copy_within(0..self.len, l);
                self.tab[..l].fill(0);
                self.len += l;
            }
            return;
        }
        let add_one = match rnd {
            Round::TowardZero => 0,
            Round::NearestEven | Round::NearestAway => {
                if self.get_bit(shift - 1) == 0 {
                    0
                } else {
                    let rest = match rnd {
                        Round::NearestAway => 1,
                        _ => {
                            // Every bit after the half.
                            let mut rest = 0;
                            if shift >= 2 {
                                let k = shift - 1;
                                let l = (k as u32 / LIMB_BITS as u32) as usize;
                                let k = k & (LIMB_BITS - 1);
                                for limb in &self.tab[..l.min(self.len)] {
                                    rest |= limb;
                                }
                                if l < self.len {
                                    rest |= self.tab[l] & ((1 << k) - 1);
                                }
                            }
                            rest
                        }
                    };
                    if rest != 0 { 1 } else { self.get_bit(shift) }
                }
            }
        };
        let l = (shift as u32 / LIMB_BITS as u32) as usize;
        let shift = shift & (LIMB_BITS - 1);
        if l >= self.len {
            self.len = 1;
            self.tab[0] = add_one;
            return;
        }
        if l > 0 {
            self.len -= l;
            self.tab.copy_within(l..l + self.len, 0);
        }
        if shift != 0 {
            mp_shr(&mut self.tab[..self.len], shift, 0);
            self.renorm();
        }
        if add_one != 0 && mp_add_ui(&mut self.tab[..self.len], 1) != 0 {
            self.tab[self.len] = 1;
            self.len += 1;
        }
    }

    /// `self × base + a`, where a `base` of 0 stands for 2^32.
    fn mul1_base(&mut self, base: Limb, a: Limb) {
        if self.tab[0] == 0 && self.len == 1 {
            self.tab[0] = a;
            return;
        }
        if base == 0 {
            self.tab.copy_within(0..self.len, 1);
            self.tab[0] = a;
        } else {
            let carry = mp_mul1(&mut self.tab[..self.len], base, a);
            self.tab[self.len] = carry;
        }
        self.len += 1;
        self.renorm();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Round {
    /// To nearest, ties to even.
    NearestEven,
    /// To nearest, ties away from zero.
    NearestAway,
    TowardZero,
}

fn mp_add_ui(tab: &mut [Limb], b: Limb) -> Limb {
    let mut k = b;
    for limb in tab {
        if k == 0 {
            break;
        }
        let a = limb.wrapping_add(k);
        k = Limb::from(a < k);
        *limb = a;
    }
    k
}

/// `tab = tab × b + l`; returns the carry out.
fn mp_mul1(tab: &mut [Limb], b: Limb, mut l: Limb) -> Limb {
    for limb in tab {
        let t = DLimb::from(*limb) * DLimb::from(b) + DLimb::from(l);
        *limb = t as Limb;
        l = (t >> LIMB_BITS) as Limb;
    }
    l
}

/// The inverse of `d`, which is at least 2^31.
fn udiv1norm_init(d: Limb) -> Limb {
    let a1 = d.wrapping_neg().wrapping_sub(1);
    let a0 = Limb::MAX;
    ((DLimb::from(a1) << LIMB_BITS | DLimb::from(a0)) / DLimb::from(d)) as Limb
}

/// The quotient and remainder of `a1 × 2^32 + a0` by `d`, with `a1 < d`.
fn udiv1norm(a1: Limb, a0: Limb, d: Limb, d_inv: Limb) -> (Limb, Limb) {
    let n1m = ((a0 as i32) >> (LIMB_BITS - 1)) as Limb;
    let n_adj = a0.wrapping_add(n1m & d);
    let a = DLimb::from(d_inv)
        .wrapping_mul(DLimb::from(a1.wrapping_sub(n1m)))
        .wrapping_add(DLimb::from(n_adj));
    let mut q = ((a >> LIMB_BITS) as Limb).wrapping_add(a1);
    let a = (DLimb::from(a1) << LIMB_BITS | DLimb::from(a0))
        .wrapping_sub(DLimb::from(q) * DLimb::from(d))
        .wrapping_sub(DLimb::from(d));
    let ah = (a >> LIMB_BITS) as Limb;
    q = q.wrapping_add(1).wrapping_add(ah);
    let r = (a as Limb).wrapping_add(ah & d);
    (q, r)
}

/// `tab = tab / b`, with `r` the high part above it; returns the remainder.
fn mp_div1(tab: &mut [Limb], b: Limb, mut r: Limb) -> Limb {
    for limb in tab.iter_mut().rev() {
        let a1 = DLimb::from(r) << LIMB_BITS | DLimb::from(*limb);
        *limb = (a1 / DLimb::from(b)) as Limb;
        r = (a1 % DLimb::from(b)) as Limb;
    }
    r
}

/// `tab = (tab + high × B^n) >> shift`; returns the bits shifted out. `shift` is 1 to 31.
fn mp_shr(tab: &mut [Limb], shift: i32, high: Limb) -> Limb {
    let mut l = high;
    for limb in tab.iter_mut().rev() {
        let a = *limb;
        *limb = (a >> shift) | (l << (LIMB_BITS - shift));
        l = a;
    }
    l & ((1 << shift) - 1)
}

/// `tab = (tab << shift) + low`; returns the bits shifted out. `shift` is 1 to 31.
fn mp_shl(tab: &mut [Limb], shift: i32, low: Limb) -> Limb {
    let mut l = low;
    for limb in tab {
        let a = *limb;
        *limb = (a << shift) | l;
        l = a >> (LIMB_BITS - shift);
    }
    l
}

fn mp_div1norm(tab: &mut [Limb], b: Limb, mut r: Limb, b_inv: Limb, shift: i32) -> Limb {
    if shift != 0 {
        r = (r << shift) | mp_shl(tab, shift, 0);
    }
    for limb in tab.iter_mut().rev() {
        let (q, rem) = udiv1norm(r, *limb, b, b_inv);
        *limb = q;
        r = rem;
    }
    r >> shift
}

/// `a^b`, modulo 2^64.
fn pow_ui(a: u32, b: u32) -> u64 {
    if b == 0 {
        return 1;
    }
    if b == 1 {
        return u64::from(a);
    }
    let mut r = u64::from(a);
    let n_bits = 32 - b.leading_zeros() as i32;
    for i in (0..=n_bits - 2).rev() {
        r = r.wrapping_mul(r);
        if (b >> i) & 1 != 0 {
            r = r.wrapping_mul(u64::from(a));
        }
    }
    r
}

/// `a^b` shifted to have its top bit set, its inverse and the shift.
fn pow_ui_inv(a: u32, b: u32) -> (Limb, Limb, i32) {
    let r = pow_ui(a, b) as Limb;
    let shift = r.leading_zeros() as i32;
    let r = r << shift;
    (r, udiv1norm_init(r), shift)
}

/// round(2^24 / log2(radix)), 0 for a power of two.
const MUL_LOG2_RADIX: [u32; RADIX_MAX as usize - 1] = [
    0x000000, 0xa1849d, 0x000000, 0x6e40d2, 0x6308c9, 0x5b3065, 0x000000, 0x50c24e, 0x4d104d,
    0x4a0027, 0x4768ce, 0x452e54, 0x433d00, 0x418677, 0x000000, 0x3ea16b, 0x3d645a, 0x3c43c2,
    0x3b3b9a, 0x3a4899, 0x39680b, 0x3897b3, 0x37d5af, 0x372069, 0x367686, 0x35d6df, 0x354072,
    0x34b261, 0x342bea, 0x33ac62, 0x000000, 0x32bfd9, 0x3251dd, 0x31e8d6, 0x318465,
];

/// floor(a / log2(radix)), for −2048 ≤ a ≤ 2047.
fn mul_log2_radix(a: i32, radix: u32) -> i32 {
    if radix.is_power_of_two() {
        let bits = radix.trailing_zeros() as i32;
        let a = if a < 0 { a - (bits - 1) } else { a };
        a / bits
    } else {
        let mult = i64::from(MUL_LOG2_RADIX[radix as usize - 2]);
        ((i64::from(a) * mult) >> 24) as i32
    }
}

const DIGITS_PER_LIMB: [u8; RADIX_MAX as usize - 1] = [
    32, 20, 16, 13, 12, 11, 10, 10, 9, 9, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6,
    6, 6, 6, 6, 6, 6,
];

/// radix^DIGITS_PER_LIMB, modulo 2^32.
const RADIX_BASE: [u32; RADIX_MAX as usize - 1] = [
    0x00000000, 0xcfd41b91, 0x00000000, 0x48c27395, 0x81bf1000, 0x75db9c97, 0x40000000, 0xcfd41b91,
    0x3b9aca00, 0x8c8b6d2b, 0x19a10000, 0x309f1021, 0x57f6c100, 0x98c29b81, 0x00000000, 0x18754571,
    0x247dbc80, 0x3547667b, 0x4c4b4000, 0x6b5a6e1d, 0x94ace180, 0xcaf18367, 0x0b640000, 0x0e8d4a51,
    0x1269ae40, 0x17179149, 0x1cb91000, 0x23744899, 0x2b73a840, 0x34e63b41, 0x40000000, 0x4cfa3cc1,
    0x5c13d840, 0x6d91b519, 0x81bf1000,
];

/// The digits that always read back: 1 + ceil(53 / log2(radix)).
const DTOA_MAX_DIGITS: [u8; RADIX_MAX as usize - 1] = [
    54, 35, 28, 24, 22, 20, 19, 18, 17, 17, 16, 16, 15, 15, 15, 14, 14, 14, 14, 14, 13, 13, 13, 13,
    13, 13, 13, 12, 12, 12, 12, 12, 12, 12, 12,
];

/// The significant digits read: about 128 bits, or 64 bits in a power of two.
const ATOD_MAX_DIGITS: [u8; RADIX_MAX as usize - 1] = [
    64, 80, 32, 55, 49, 45, 21, 40, 38, 37, 35, 34, 33, 32, 16, 31, 30, 30, 29, 29, 28, 28, 27, 27,
    27, 26, 26, 26, 26, 25, 12, 25, 25, 24, 24,
];

/// At radix^MAX_EXPONENT and above, a number is past the largest double.
const MAX_EXPONENT: [i16; RADIX_MAX as usize - 1] = [
    1024, 647, 512, 442, 397, 365, 342, 324, 309, 297, 286, 277, 269, 263, 256, 251, 246, 242, 237,
    234, 230, 227, 224, 221, 218, 216, 214, 211, 209, 207, 205, 203, 202, 200, 199,
];

/// At radix^MIN_EXPONENT and below, a number is below the smallest double.
const MIN_EXPONENT: [i16; RADIX_MAX as usize - 1] = [
    -1075, -679, -538, -463, -416, -383, -359, -340, -324, -311, -300, -291, -283, -276, -269,
    -263, -258, -254, -249, -245, -242, -238, -235, -232, -229, -227, -224, -222, -220, -217, -215,
    -214, -212, -210, -208,
];

fn digit_char(digit: u32) -> u8 {
    if digit < 10 {
        b'0' + digit as u8
    } else {
        b'a' + (digit - 10) as u8
    }
}

/// Writes the low `len` digits of `n` in `radix`.
fn limb_to_a(out: &mut [u8], mut n: u64, radix: u32) {
    for slot in out.iter_mut().rev() {
        *slot = digit_char((n % u64::from(radix)) as u32);
        n /= u64::from(radix);
    }
}

/// The digits of `n` in `radix`, at least one.
fn u64_to_radix(out: &mut Vec<u8>, mut n: u64, radix: u32) {
    let start = out.len();
    loop {
        out.push(digit_char((n % u64::from(radix)) as u32));
        n /= u64::from(radix);
        if n == 0 {
            break;
        }
    }
    out[start..].reverse();
}

/// Writes the `n_digits` low digits of `a` in `radix`, with a point after `dot_pos` of
/// them unless that is all of them. `a` is used up.
fn output_digits(out: &mut Vec<u8>, a: &mut Mpb, radix: u32, n_digits: usize, dot_pos: usize) {
    let start = out.len();
    out.resize(start + n_digits, 0);
    let buf = &mut out[start..];
    let radix_bits = if radix.is_power_of_two() {
        radix.trailing_zeros() as i32
    } else {
        0
    };
    let per_limb = DIGITS_PER_LIMB[radix as usize - 2] as usize;
    let mut left = n_digits;
    if radix_bits != 0 {
        loop {
            let n = left.min(per_limb);
            left -= n;
            limb_to_a(&mut buf[left..left + n], u64::from(a.tab[0]), radix);
            if left == 0 {
                break;
            }
            a.shr_round(per_limb as i32 * radix_bits, Round::TowardZero);
        }
    } else {
        while left != 0 {
            let n = left.min(per_limb);
            left -= n;
            let len = a.len;
            a.ops += len as u64;
            let r = mp_div1(&mut a.tab[..len], RADIX_BASE[radix as usize - 2], 0);
            a.renorm();
            limb_to_a(&mut buf[left..left + n], u64::from(r), radix);
        }
    }
    if dot_pos != n_digits {
        out.insert(start + dot_pos, b'.');
    }
}

/// Multiplies `a` by (radix1 × 2^radix_shift)^f, which may be a division, and returns how
/// many bits below the point the result has.
fn mul_pow(a: &mut Mpb, radix1: u32, radix_shift: i32, mut f: i32, is_int: bool, e: i32) -> i32 {
    let mut e_offset = -f * radix_shift;
    if radix1 == 1 {
        return e_offset;
    }
    let d = i32::from(DIGITS_PER_LIMB[radix1 as usize - 2]);
    if f >= 0 {
        let (mut b, mut n0) = (0, 0);
        while f != 0 {
            let n = f.min(d);
            if n != n0 {
                b = pow_ui(radix1, n as u32) as Limb;
                n0 = n;
            }
            let len = a.len;
            a.ops += len as u64;
            let h = mp_mul1(&mut a.tab[..len], b, 0);
            if h != 0 {
                a.tab[a.len] = h;
                a.len += 1;
            }
            f -= n;
        }
    } else {
        f = -f;
        let l = (f + d - 1) / d;
        e_offset += l * LIMB_BITS;
        let extra_bits = if is_int {
            (2 + e - e_offset).max(0)
        } else {
            (e - a.floor_log2()).max(0)
        };
        e_offset += extra_bits;
        a.shr_round(-(l * LIMB_BITS + extra_bits), Round::TowardZero);
        let (mut b, mut b_inv, mut shift, mut n0, mut rem) = (0, 0, 0, 0, 0);
        while f != 0 {
            let n = f.min(d);
            if n != n0 {
                (b, b_inv, shift) = pow_ui_inv(radix1, n as u32);
                n0 = n;
            }
            let len = a.len;
            a.ops += len as u64;
            rem |= mp_div1norm(&mut a.tab[..len], b, 0, b_inv, shift);
            a.renorm();
            f -= n;
        }
        // A remainder rounds as a sticky bit.
        a.tab[0] |= Limb::from(rem != 0);
    }
    e_offset
}

/// round(m × 2^e × radix^f).
fn mul_pow_round(m: u64, e: i32, radix1: u32, radix_shift: i32, f: i32, rnd: Round) -> Mpb {
    let mut a = Mpb::new();
    a.set_u64(m);
    let e_offset = mul_pow(&mut a, radix1, radix_shift, f, true, e);
    a.shr_round(-e + e_offset, rnd);
    a
}

/// `a × 2^-e_offset` rounded to a double: (m, e) with m × 2^(e − 53) the value and
/// 2^52 ≤ m < 2^53, or m = 0.
fn round_to_d(a: &mut Mpb, e_offset: i32, rnd: Round) -> (u64, i32) {
    if a.tab[0] == 0 && a.len == 1 {
        return (0, 0);
    }
    let mut e = a.floor_log2() + 1 - e_offset;
    let e_min = -1021;
    let prec = if e < e_min { 53 - (e_min - e) } else { 53 };
    a.shr_round(e + e_offset - prec, rnd);
    let mut m = a.get_u64();
    m <<= 53 - prec;
    if m >= 1 << 53 {
        m >>= 1;
        e += 1;
    }
    (m, e)
}

/// (m, e) with m × 2^(e − 53) = round(a × radix^f).
fn mul_pow_round_to_d(
    a: &mut Mpb,
    radix1: u32,
    radix_shift: i32,
    f: i32,
    rnd: Round,
) -> (u64, i32) {
    let e_offset = mul_pow(a, radix1, radix_shift, f, false, 55);
    round_to_d(a, e_offset, rnd)
}

/// How a double is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    /// The fewest digits that read back.
    Free,
    /// This many significant digits, 1 to 101.
    Fixed(u32),
    /// This many digits after the point, 0 to 101.
    Frac(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exponent {
    Auto,
    Always,
    Never,
}

/// The digits of `d` in `radix`, in `format`, and the limb operations writing them took.
fn dtoa(d: f64, radix: u32, format: Format, exponent: Exponent) -> (String, u64) {
    let mut work = 0;
    let mut q: Vec<u8> = Vec::new();
    let radix_shift = radix.trailing_zeros() as i32;
    let radix1 = radix >> radix_shift;
    let a = d.to_bits();
    let negative = a >> 63 != 0;
    let mut e = ((a >> 52) & 0x7ff) as i32;
    let mut m = a & ((1 << 52) - 1);
    let mut tmp1 = Mpb::new();
    let (mut big_e, p);
    if e == 0x7ff {
        if m != 0 {
            return ("NaN".into(), work);
        }
        return (if negative { "-Infinity" } else { "Infinity" }.into(), work);
    }
    if e == 0 && m == 0 {
        big_e = 1;
        p = match format {
            Format::Free => 1,
            Format::Frac(n) => n as i32 + 1,
            Format::Fixed(n) => n as i32,
        };
    } else {
        if e == 0 {
            // A subnormal, made normal.
            let l = m.leading_zeros() as i32 - 11;
            e -= l - 1;
            m <<= l;
        } else {
            m |= 1 << 52;
        }
        if negative {
            q.push(b'-');
        }
        e -= 1022;
        // d = 2^(e − 53) × m
        if format == Format::Free
            && (1..=53).contains(&e)
            && m & ((1 << (53 - e)) - 1) == 0
            && exponent != Exponent::Always
        {
            u64_to_radix(&mut q, m >> (53 - e), radix);
            return (String::from_utf8(q).expect("ASCII"), work);
        }
        let mut ee = 1 + mul_log2_radix(e - 1, radix);
        match format {
            Format::Free => {
                let p_max = i32::from(DTOA_MAX_DIGITS[radix as usize - 2]);
                let e0 = ee;
                let (mut e_found, mut p_found, mut mant_found) = (0, 0, 0);
                // In radix 10 the search starts at the fewest digits that read back, which
                // Rust's shortest form has: no fewer read back, and with as many or more
                // digits one of the two neighbours does.
                let mut pp = match radix {
                    10 => shortest_digits(d).min(p_max),
                    _ => p_max,
                };
                loop {
                    let mant_max = pow_ui(radix, pp as u32);
                    ee = e0;
                    let mut mant;
                    loop {
                        let digits = mul_pow_round(
                            m,
                            e - 53,
                            radix1,
                            radix_shift,
                            pp - ee,
                            Round::NearestEven,
                        );
                        work += digits.ops;
                        mant = digits.get_u64();
                        if mant < mant_max {
                            break;
                        }
                        ee += 1;
                    }
                    // Whether `mant` reads back, and the work that took.
                    let reads_back = |mant: u64, pp: i32| {
                        let mut tmp = Mpb::new();
                        tmp.set_u64(mant);
                        let read = mul_pow_round_to_d(
                            &mut tmp,
                            radix1,
                            radix_shift,
                            ee - pp,
                            Round::NearestEven,
                        );
                        (read == (m, e), tmp.ops)
                    };
                    let mut found = p_found == 0 && pp == p_max;
                    if !found {
                        let (read, ops) = reads_back(mant, pp);
                        (found, work) = (read, work + ops);
                    }
                    if !found && radix == 10 {
                        // The neighbour on the other side of the exact value.
                        let floor = mul_pow_round(
                            m,
                            e - 53,
                            radix1,
                            radix_shift,
                            pp - ee,
                            Round::TowardZero,
                        );
                        work += floor.ops;
                        let floor = floor.get_u64();
                        let other = if floor == mant { mant + 1 } else { floor };
                        if other < mant_max {
                            let (read, ops) = reads_back(other, pp);
                            work += ops;
                            if read {
                                (mant, found) = (other, true);
                            }
                        }
                    }
                    if !found && p_found == 0 {
                        // Fewer digits than read back: the search starts again at the most.
                        pp = p_max;
                        continue;
                    }
                    if !found {
                        break;
                    }
                    while mant % u64::from(radix) == 0 {
                        mant /= u64::from(radix);
                        pp -= 1;
                    }
                    (p_found, e_found, mant_found) = (pp, ee, mant);
                    if pp == 1 {
                        break;
                    }
                    pp -= 1;
                }
                p = p_found;
                ee = e_found;
                tmp1.set_u64(mant_found);
            }
            Format::Frac(n) => {
                let n = n as i32;
                let mut digits =
                    mul_pow_round(m, e - 53, radix1, radix_shift, n, Round::NearestAway);
                // One more digit on the left, dropped when it is a zero.
                let width = (ee + 1).max(1);
                let start = q.len();
                output_digits(
                    &mut q,
                    &mut digits,
                    radix,
                    (width + n) as usize,
                    width as usize,
                );
                if q[start] == b'0' && q.len() - start >= 2 && q[start + 1] != b'.' {
                    q.remove(start);
                }
                work += digits.ops;
                return (String::from_utf8(q).expect("ASCII"), work);
            }
            Format::Fixed(n) => {
                p = n as i32;
                let mut mant_max = Mpb::new();
                mant_max.tab[0] = 1;
                let shift = mul_pow(&mut mant_max, radix1, radix_shift, p, false, 0);
                mant_max.shr_round(shift, Round::TowardZero);
                work += mant_max.ops;
                loop {
                    tmp1 =
                        mul_pow_round(m, e - 53, radix1, radix_shift, p - ee, Round::NearestAway);
                    work += tmp1.ops;
                    if tmp1.cmp(&mant_max).is_lt() {
                        break;
                    }
                    ee += 1;
                }
            }
        }
        big_e = ee;
    }
    // Zero lands here too, with its digits in `tmp1`.
    let counted = tmp1.ops;
    let e_max = match format {
        Format::Fixed(n) => n as i32,
        _ => i32::from(DTOA_MAX_DIGITS[radix as usize - 2]) + 4,
    };
    if exponent == Exponent::Always
        || (exponent == Exponent::Auto && (big_e <= -6 || big_e > e_max))
    {
        output_digits(&mut q, &mut tmp1, radix, p as usize, 1);
        big_e -= 1;
        if radix == 10 {
            q.push(b'e');
        } else if radix1 == 1 && radix_shift <= 4 {
            big_e *= radix_shift;
            q.push(b'p');
        } else {
            q.push(b'@');
        }
        q.push(if big_e < 0 { b'-' } else { b'+' });
        q.extend(big_e.unsigned_abs().to_string().bytes());
    } else if big_e <= 0 {
        q.extend(b"0.");
        q.extend(std::iter::repeat_n(b'0', -big_e as usize));
        output_digits(&mut q, &mut tmp1, radix, p as usize, p as usize);
    } else {
        output_digits(&mut q, &mut tmp1, radix, p as usize, p.min(big_e) as usize);
        q.extend(std::iter::repeat_n(b'0', (big_e - p).max(0) as usize));
    }
    work += tmp1.ops - counted;
    (String::from_utf8(q).expect("ASCII"), work)
}

/// How many significant digits the shortest decimal form of `d` that reads back has.
fn shortest_digits(d: f64) -> i32 {
    let text = format!("{:e}", d.abs());
    let mantissa = text.split('e').next().expect("a mantissa");
    mantissa.bytes().filter(u8::is_ascii_digit).count() as i32
}

/// A code unit of a number's text: a Latin-1 byte or a UTF-16 unit, read where it is.
pub trait Unit: Copy {
    /// The unit as a code point.
    fn code(self) -> u16;
    /// The unit as an ASCII byte, 0 for any other: no number's text has one, and 0 ends it
    /// as the text's end does.
    fn ascii(self) -> u8 {
        u8::try_from(self.code())
            .ok()
            .filter(u8::is_ascii)
            .unwrap_or(0)
    }
}

impl Unit for u8 {
    fn code(self) -> u16 {
        u16::from(self)
    }
}

impl Unit for u16 {
    fn code(self) -> u16 {
        self
    }
}

fn to_digit(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => u32::from(c - b'0'),
        b'A'..=b'Z' => u32::from(c - b'A') + 10,
        b'a'..=b'z' => u32::from(c - b'a') + 10,
        _ => 36,
    }
}

/// The double `digits` spell in `radix`: an optional `-`, digits with a point unless
/// `int_only`, and in radix 10 an exponent. Digits past the significant ones QuickJS reads
/// are dropped in a radix that is no power of two, and round in one that is.
fn atod<T: Unit>(text: &[T], radix: u32, int_only: bool) -> f64 {
    let at = |i: usize| text.get(i).map_or(0, |unit| unit.ascii());
    let mut p = 0;
    let negative = at(0) == b'-';
    if negative {
        p += 1;
    }
    let p_start = p;
    let per_limb = DIGITS_PER_LIMB[radix as usize - 2] as u32;
    let radix_base = RADIX_BASE[radix as usize - 2];
    let max_digits = u32::from(ATOD_MAX_DIGITS[radix as usize - 2]);
    let radix_shift = radix.trailing_zeros() as i32;
    let radix1 = radix >> radix_shift;
    let radix_bits = if radix1 == 1 { radix_shift } else { 0 };
    let mut tmp0 = Mpb::new();
    let (mut cur_limb, mut limb_digits, mut digit_count) = (0u32, 0u32, 0u32);
    let (mut extra_digits, mut pos, mut dot_pos) = (0u32, 0i32, -1i32);
    let is_dot =
        |p: usize| at(p) == b'.' && (p > p_start || to_digit(at(p + 1)) < radix) && !int_only;
    // Leading zeros.
    loop {
        if is_dot(p) {
            if dot_pos >= 0 {
                break;
            }
            dot_pos = pos;
            p += 1;
        }
        if at(p) != b'0' {
            break;
        }
        p += 1;
        pos += 1;
    }
    let sig_pos = pos;
    loop {
        if is_dot(p) {
            if dot_pos >= 0 {
                break;
            }
            dot_pos = pos;
            p += 1;
        }
        let c = to_digit(at(p));
        if c >= radix {
            break;
        }
        p += 1;
        pos += 1;
        if digit_count < max_digits {
            cur_limb = cur_limb * radix + c;
            limb_digits += 1;
            if limb_digits == per_limb {
                tmp0.mul1_base(radix_base, cur_limb);
                cur_limb = 0;
                limb_digits = 0;
            }
            digit_count += 1;
        } else {
            extra_digits |= c;
        }
    }
    if limb_digits != 0 {
        tmp0.mul1_base(pow_ui(radix, limb_digits) as Limb, cur_limb);
    }
    let is_zero = digit_count == 0;
    let expn_offset = if is_zero {
        0
    } else {
        if dot_pos < 0 {
            dot_pos = pos;
        }
        sig_pos + digit_count as i32 - dot_pos
    };
    if radix_bits != 0 && extra_digits != 0 {
        tmp0.tab[0] |= 1;
    }
    let mut expn: i32 = 0;
    let mut is_bin_exp = false;
    let exponent_char = match at(p) {
        b'e' | b'E' => radix == 10,
        b'@' => radix != 10,
        b'p' | b'P' => radix != 10 && (1..=4).contains(&radix_bits),
        _ => false,
    };
    if !int_only && exponent_char && p > p_start {
        is_bin_exp = matches!(at(p), b'p' | b'P');
        p += 1;
        let exp_negative = at(p) == b'-';
        if matches!(at(p), b'+' | b'-') {
            p += 1;
        }
        let c = to_digit(at(p));
        if c >= 10 {
            return f64::NAN;
        }
        expn = c as i32;
        p += 1;
        let mut overflow = false;
        loop {
            let c = to_digit(at(p));
            if c >= 10 {
                break;
            }
            if !overflow {
                if expn > (i32::MAX - 2 - 9) / 10 {
                    overflow = true;
                } else {
                    expn = expn * 10 + c as i32;
                }
            }
            p += 1;
        }
        if exp_negative {
            expn = -expn;
        }
        if !is_zero && overflow {
            let bits = if exp_negative { 0 } else { 0x7ff << 52 };
            return f64::from_bits(bits | u64::from(negative) << 63);
        }
    }
    if p == p_start {
        return f64::NAN;
    }
    let bits: u64 = if is_zero {
        0
    } else {
        let (m, e);
        let mut over_or_under = None;
        if radix_bits != 0 {
            if !is_bin_exp {
                expn *= radix_bits;
            }
            expn -= expn_offset * radix_bits;
            let expn1 = expn + digit_count as i32 * radix_bits;
            if expn1 >= 1024 + radix_bits {
                over_or_under = Some(true);
            } else if expn1 <= -1075 {
                over_or_under = Some(false);
            }
            (m, e) = match over_or_under {
                None => round_to_d(&mut tmp0, -expn, Round::NearestEven),
                Some(_) => (0, 0),
            };
        } else {
            expn -= expn_offset;
            let expn1 = expn + digit_count as i32;
            if expn1 > i32::from(MAX_EXPONENT[radix as usize - 2]) {
                over_or_under = Some(true);
            } else if expn1 <= i32::from(MIN_EXPONENT[radix as usize - 2]) {
                over_or_under = Some(false);
            }
            (m, e) = match over_or_under {
                None => {
                    mul_pow_round_to_d(&mut tmp0, radix1, radix_shift, expn, Round::NearestEven)
                }
                Some(_) => (0, 0),
            };
        }
        match over_or_under {
            Some(true) => 0x7ff << 52,
            Some(false) => 0,
            None if m == 0 => 0,
            None if e > 1024 => 0x7ff << 52,
            None if e < -1073 => 0,
            None if e < -1021 => m >> (-e - 1021),
            None => ((e + 1022) as u64) << 52 | (m & ((1 << 52) - 1)),
        }
    };
    f64::from_bits(bits | u64::from(negative) << 63)
}

/// What a number's text may have besides decimal digits.
#[derive(Clone, Copy, Default)]
pub(crate) struct Accept {
    /// Integers only: no point and no exponent.
    pub int_only: bool,
    /// `0o` and `0b` prefixes, besides `0x`, when the radix is not given.
    pub bin_oct: bool,
    /// `0` followed by octal digits as an octal integer (sloppy code's literals).
    pub legacy_octal: bool,
    /// `_` between digits.
    pub underscores: bool,
    /// A radix prefix after a sign (`parseInt`'s `-0x1F`).
    pub prefix_after_sign: bool,
}

/// A number's text read up to where it stops being one: what it spells with its
/// separators and prefix taken out.
pub(crate) struct Scanned {
    /// Where the text stopped being a number.
    pub end: usize,
    pub negative: bool,
    /// The radix of the digits.
    pub radix: u32,
    /// Where the digits are in the text, with a point and an exponent when it has them;
    /// `None` when the text is no number, empty when it is `Infinity`.
    pub digits: Option<Range<usize>>,
    /// Whether the digits have separators to leave out.
    pub separated: bool,
    pub infinity: bool,
    /// Whether it has a point or an exponent.
    pub is_float: bool,
    /// Whether it is a legacy octal integer.
    pub legacy_octal: bool,
}

/// Reads the number at the start of `text` (official QuickJS's `js_atof` up to its
/// conversion).
pub(crate) fn scan<T: Unit>(text: &[T], mut radix: u32, accept: Accept) -> Scanned {
    let at = |i: usize| text.get(i).map_or(0, |unit| unit.ascii());
    let sep: u16 = if accept.underscores {
        u16::from(b'_')
    } else {
        256
    };
    let is_sep = |i: usize| u16::from(at(i)) == sep && i < text.len();
    let mut sep_allowed = sep;
    let mut scanned = Scanned {
        end: 0,
        negative: false,
        radix,
        digits: None,
        separated: false,
        infinity: false,
        is_float: false,
        legacy_octal: false,
    };
    let mut p = 0;
    let signed = matches!(at(0), b'+' | b'-');
    if signed {
        scanned.negative = at(0) == b'-';
        p = 1;
    }
    let mut prefix = false;
    if (!signed || accept.prefix_after_sign) && at(p) == b'0' {
        match at(p + 1) {
            b'x' | b'X' if radix == 0 || radix == 16 => {
                p += 2;
                radix = 16;
                prefix = true;
            }
            b'o' | b'O' if radix == 0 && accept.bin_oct => {
                p += 2;
                radix = 8;
                prefix = true;
            }
            b'b' | b'B' if radix == 0 && accept.bin_oct => {
                p += 2;
                radix = 2;
                prefix = true;
            }
            b'0'..=b'9' if radix == 0 && accept.legacy_octal => {
                sep_allowed = 256;
                let mut i = p + 1;
                while (b'0'..=b'7').contains(&at(i)) {
                    i += 1;
                }
                if !matches!(at(i), b'8' | b'9') {
                    p += 1;
                    radix = 8;
                    prefix = true;
                    scanned.legacy_octal = true;
                }
            }
            _ => {}
        }
        if prefix && to_digit(at(p)) >= radix {
            scanned.end = p;
            return scanned;
        }
    } else if !accept.int_only && (0..8).all(|i| at(p + i) == b"Infinity"[i]) {
        scanned.end = p + 8;
        scanned.infinity = true;
        scanned.digits = Some(p..p);
        return scanned;
    }
    if radix == 0 {
        radix = 10;
    }
    scanned.radix = radix;
    let sep_ok = sep_allowed == sep;
    let is_sep = |i: usize| sep_ok && is_sep(i);
    let p_start = p;
    while to_digit(at(p)) < radix
        || (is_sep(p)
            && (radix != 10 || p != p_start + 1 || at(p - 1) != b'0')
            && to_digit(at(p + 1)) < radix)
    {
        p += 1;
    }
    if !accept.int_only && radix == 10 {
        if at(p) == b'.' && (p > p_start || to_digit(at(p + 1)) < radix) {
            scanned.is_float = true;
            p += 1;
            if is_sep(p) {
                scanned.end = p;
                return scanned;
            }
            while to_digit(at(p)) < radix || (is_sep(p) && to_digit(at(p + 1)) < radix) {
                p += 1;
            }
        }
        if p > p_start && matches!(at(p), b'e' | b'E') {
            let mut p1 = p + 1;
            scanned.is_float = true;
            if matches!(at(p1), b'+' | b'-') {
                p1 += 1;
            }
            if at(p1).is_ascii_digit() {
                p = p1 + 1;
                while at(p).is_ascii_digit() || (is_sep(p) && at(p + 1).is_ascii_digit()) {
                    p += 1;
                }
            }
        }
    }
    scanned.end = p;
    if p == p_start {
        return scanned;
    }
    scanned.separated = sep_ok && (p_start..p).any(|i| at(i) == b'_');
    scanned.digits = Some(p_start..p);
    scanned
}

/// The double a scanned number spells; NaN when it is none.
fn scanned_value<T: Unit>(text: &[T], scanned: &Scanned) -> f64 {
    let sign = if scanned.negative { -1.0 } else { 1.0 };
    let (radix, int_only) = (scanned.radix, !scanned.is_float);
    match &scanned.digits {
        None => f64::NAN,
        Some(_) if scanned.infinity => sign * f64::INFINITY,
        // Only a literal has separators, its text no longer than the source.
        Some(digits) if scanned.separated => {
            let kept = text[digits.clone()].iter().map(|unit| unit.ascii());
            let kept: Vec<u8> = kept.filter(|c| *c != b'_').collect();
            sign * atod(&kept, radix, int_only)
        }
        Some(digits) => sign * atod(&text[digits.clone()], radix, int_only),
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

/// `units` without the white space at either end.
fn trimmed<T: Unit>(units: &[T]) -> &[T] {
    let start = units.iter().position(|unit| !is_white_space(unit.code()));
    let start = start.unwrap_or(units.len());
    let end = units.iter().rposition(|unit| !is_white_space(unit.code()));
    &units[start..end.map_or(start, |last| last + 1).max(start)]
}

/// The number a string converts to (ECMA-262 StringToNumber): white space around a decimal
/// literal, `Infinity` with a sign, or a `0x`, `0o` or `0b` integer; nothing is 0 and
/// anything else NaN.
pub fn string_to_number<T: Unit>(units: &[T]) -> f64 {
    let units = trimmed(units);
    if units.is_empty() {
        return 0.0;
    }
    let accept = Accept {
        bin_oct: true,
        ..Accept::default()
    };
    let scanned = scan(units, 0, accept);
    if scanned.end != units.len() {
        return f64::NAN;
    }
    scanned_value(units, &scanned)
}

/// `parseFloat` of a string: the number its longest prefix that is a decimal literal
/// spells, after leading white space; NaN when there is none.
pub fn parse_float<T: Unit>(units: &[T]) -> f64 {
    let start = units.iter().position(|unit| !is_white_space(unit.code()));
    let text = &units[start.unwrap_or(units.len())..];
    scanned_value(text, &scan(text, 10, Accept::default()))
}

/// `parseInt` of a string in `radix`, which is ToInt32 of the radix argument: the integer
/// its longest prefix of digits spells, after leading white space and a sign; NaN when
/// there is no digit or the radix is not 0 or from 2 to 36.
pub fn parse_int<T: Unit>(units: &[T], radix: i32) -> f64 {
    if radix != 0 && !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let start = units.iter().position(|unit| !is_white_space(unit.code()));
    let text = &units[start.unwrap_or(units.len())..];
    let accept = Accept {
        int_only: true,
        prefix_after_sign: true,
        ..Accept::default()
    };
    scanned_value(text, &scan(text, radix as u32, accept))
}

/// The number a numeric literal's source text spells: decimal with a point and an
/// exponent, `0x`, `0o` and `0b` integers, separators between digits, and sloppy code's
/// legacy octal integers (`010`) and decimals with a leading zero (`08`). The parser has
/// checked the text; a text that is no literal is NaN.
pub fn parse_literal(text: &str) -> f64 {
    let accept = Accept {
        bin_oct: true,
        legacy_octal: true,
        underscores: true,
        ..Accept::default()
    };
    let scanned = scan(text.as_bytes(), 0, accept);
    match scanned.end == text.len() {
        true => scanned_value(text.as_bytes(), &scanned),
        false => f64::NAN,
    }
}

/// How [`number_text`] writes a Number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    /// ECMA-262's Number::toString in radix 10: the fewest digits that read back, in its
    /// layout.
    Shortest,
    /// `Number.prototype.toString(radix)` for a radix from 2 to 36: radix 10 as
    /// [`Form::Shortest`]; any other with the digits official QuickJS writes, never with an
    /// exponent.
    Radix(u32),
    /// `Number.prototype.toFixed(digits)`, with `digits` from 0 to 100: a value of 10^21 or
    /// more as [`Form::Shortest`].
    Fixed(u32),
    /// `Number.prototype.toExponential(digits)`, with `digits` from 0 to 100, or as many as
    /// it takes when `None`.
    Exponential(Option<u32>),
    /// `Number.prototype.toPrecision(precision)`, with `precision` from 1 to 100.
    Precision(u32),
}

/// `x` written in `form`, and the work that took: the limb operations of the big numbers
/// it multiplied, divided and wrote out, 0 for most Numbers, about 4,000 at most.
pub fn number_text(x: f64, form: Form) -> (String, u64) {
    match form {
        Form::Shortest | Form::Radix(10) => dtoa(x, 10, Format::Free, Exponent::Auto),
        Form::Radix(radix) => {
            assert!((2..=RADIX_MAX).contains(&radix), "a radix from 2 to 36");
            dtoa(x, radix, Format::Free, Exponent::Never)
        }
        Form::Fixed(_) if x.abs() >= 1e21 || !x.is_finite() => number_text(x, Form::Shortest),
        Form::Fixed(digits) => dtoa(x, 10, Format::Frac(digits), Exponent::Auto),
        Form::Exponential(digits) => {
            let format = match digits {
                Some(digits) => Format::Fixed(digits + 1),
                None => Format::Free,
            };
            dtoa(x, 10, format, Exponent::Always)
        }
        Form::Precision(precision) => dtoa(x, 10, Format::Fixed(precision), Exponent::Auto),
    }
}

/// A Number as a string: [`Form::Shortest`].
pub fn number_to_string(x: f64) -> String {
    number_text(x, Form::Shortest).0
}

/// [`Form::Radix`].
pub fn to_radix_string(x: f64, radix: u32) -> String {
    number_text(x, Form::Radix(radix)).0
}

/// [`Form::Fixed`].
pub fn to_fixed(x: f64, digits: u32) -> String {
    number_text(x, Form::Fixed(digits)).0
}

/// [`Form::Exponential`].
pub fn to_exponential(x: f64, digits: Option<u32>) -> String {
    number_text(x, Form::Exponential(digits)).0
}

/// [`Form::Precision`].
pub fn to_precision(x: f64, precision: u32) -> String {
    number_text(x, Form::Precision(precision)).0
}

/// An integer's text, read where it is: its sign, its radix, where its digits are, and
/// whether the text ends with them.
pub struct IntegerText<'a, T> {
    pub negative: bool,
    pub radix: u32,
    pub whole: bool,
    units: &'a [T],
    separated: bool,
}

impl<T: Unit> IntegerText<'_, T> {
    /// How many digits it has after its leading zeros.
    pub fn significant(&self) -> usize {
        let digits = self.units.iter().filter(|unit| unit.ascii() != b'_');
        digits.skip_while(|unit| unit.ascii() == b'0').count()
    }

    /// Its digits as ASCII bytes, without separators.
    pub fn digits(&self) -> Vec<u8> {
        let digits = self.units.iter().map(|unit| unit.ascii());
        match self.separated {
            true => digits.filter(|c| *c != b'_').collect(),
            false => digits.collect(),
        }
    }
}

/// The digits of a BigInt's text, or of its literal: StringToBigInt's reading (white space
/// around, a `0x`, `0o` or `0b` prefix, no sign before a prefix, nothing is 0) when
/// `literal` is false, a literal's (separators between digits) when it is. `None` when the
/// text has no digits where they start; text after them is not `whole`, as official
/// QuickJS reads the digits before it looks past them.
pub fn integer_text<T: Unit>(units: &[T], literal: bool) -> Option<IntegerText<'_, T>> {
    let units = if literal { units } else { trimmed(units) };
    if units.is_empty() && !literal {
        let (negative, radix, whole, separated) = (false, 10, true, false);
        return Some(IntegerText {
            negative,
            radix,
            whole,
            units,
            separated,
        });
    }
    let accept = Accept {
        int_only: true,
        bin_oct: true,
        underscores: literal,
        ..Accept::default()
    };
    let scanned = scan(units, 0, accept);
    let whole = scanned.end == units.len() && !scanned.legacy_octal && !scanned.infinity;
    let (negative, radix, separated) = (scanned.negative, scanned.radix, scanned.separated);
    scanned.digits.map(|digits| IntegerText {
        negative,
        radix,
        whole,
        units: &units[digits],
        separated,
    })
}
