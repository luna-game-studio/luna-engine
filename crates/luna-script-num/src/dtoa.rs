//! Decimal formatting and numeric literals, adapted from QuickJS's `dtoa.c` (Fabrice
//! Bellard, MIT). Big integers of 32-bit limbs keep the rounding exact.
//!
//! One departure, in radix 10 only: where the digits nearest a Number at some length do not
//! read back as it and the other neighbour does (a power of two, whose Number below is half
//! as far as the one above), that neighbour is written, so the digits are the fewest
//! ECMA-262's Number::toString asks for. QuickJS writes one more digit there.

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
}

impl Mpb {
    fn new() -> Mpb {
        Mpb {
            len: 1,
            tab: [0; LIMBS],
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
            Round::NearestEven => {
                if self.get_bit(shift - 1) == 0 {
                    0
                } else {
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

/// Writes the low decimal digits of `a`, using it up.
fn output_digits(out: &mut Vec<u8>, a: &mut Mpb, digits: usize, dot: usize) {
    let start = out.len();
    out.resize(start + digits, 0);
    let buf = &mut out[start..];
    let mut left = digits;
    while left != 0 {
        let n = left.min(DIGITS_PER_LIMB[10 - 2] as usize);
        left -= n;
        let r = mp_div1(&mut a.tab[..a.len], RADIX_BASE[10 - 2], 0);
        a.renorm();
        limb_to_a(&mut buf[left..left + n], u64::from(r), 10);
    }
    if dot != digits {
        out.insert(start + dot, b'.');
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

/// A Number as an ECMA-262 decimal string, with the fewest digits that read back.
pub fn number_to_string(d: f64) -> String {
    let a = d.to_bits();
    let negative = a >> 63 != 0;
    let mut e = ((a >> 52) & 0x7ff) as i32;
    let mut m = a & ((1 << 52) - 1);
    if e == 0x7ff {
        if m != 0 {
            return "NaN".into();
        }
        return if negative { "-Infinity" } else { "Infinity" }.into();
    }
    if e == 0 && m == 0 {
        return "0".into();
    }
    if e == 0 {
        // Normalise a subnormal.
        let l = m.leading_zeros() as i32 - 11;
        e -= l - 1;
        m <<= l;
    } else {
        m |= 1 << 52;
    }
    e -= 1022;
    // d = 2^(e − 53) × m
    let mut q = Vec::new();
    if negative {
        q.push(b'-');
    }
    if (1..=53).contains(&e) && m & ((1 << (53 - e)) - 1) == 0 {
        u64_to_radix(&mut q, m >> (53 - e), 10);
        return String::from_utf8(q).expect("ASCII");
    }

    let e0 = 1 + mul_log2_radix(e - 1, 10);
    let p_max = i32::from(DTOA_MAX_DIGITS[10 - 2]);
    let mut digits = shortest_digits(d).min(p_max);
    let (mut found_digits, mut found_exponent, mut found_mantissa) = (0, 0, 0);
    loop {
        let mant_max = pow_ui(10, digits as u32);
        let mut exponent = e0;
        let mut mantissa;
        loop {
            mantissa =
                mul_pow_round(m, e - 53, 5, 1, digits - exponent, Round::NearestEven).get_u64();
            if mantissa < mant_max {
                break;
            }
            exponent += 1;
        }
        let reads_back = |value| {
            let mut tmp = Mpb::new();
            tmp.set_u64(value);
            mul_pow_round_to_d(&mut tmp, 5, 1, exponent - digits, Round::NearestEven) == (m, e)
        };
        let mut found = (found_digits == 0 && digits == p_max) || reads_back(mantissa);
        if !found {
            // The other neighbour can read back when the nearest one does not.
            let floor =
                mul_pow_round(m, e - 53, 5, 1, digits - exponent, Round::TowardZero).get_u64();
            let other = if floor == mantissa {
                mantissa + 1
            } else {
                floor
            };
            if other < mant_max && reads_back(other) {
                (mantissa, found) = (other, true);
            }
        }
        if !found && found_digits == 0 {
            digits = p_max;
            continue;
        }
        if !found {
            break;
        }
        while mantissa % 10 == 0 {
            mantissa /= 10;
            digits -= 1;
        }
        (found_digits, found_exponent, found_mantissa) = (digits, exponent, mantissa);
        if digits == 1 {
            break;
        }
        digits -= 1;
    }

    let mut value = Mpb::new();
    value.set_u64(found_mantissa);
    let digits = found_digits as usize;
    if !(-5..=21).contains(&found_exponent) {
        output_digits(&mut q, &mut value, digits, 1);
        let exponent = found_exponent - 1;
        q.push(b'e');
        q.push(if exponent < 0 { b'-' } else { b'+' });
        q.extend(exponent.unsigned_abs().to_string().bytes());
    } else if found_exponent <= 0 {
        q.extend(b"0.");
        q.extend(std::iter::repeat_n(b'0', -found_exponent as usize));
        output_digits(&mut q, &mut value, digits, digits);
    } else {
        let exponent = found_exponent as usize;
        output_digits(&mut q, &mut value, digits, digits.min(exponent));
        q.extend(std::iter::repeat_n(b'0', exponent.saturating_sub(digits)));
    }
    String::from_utf8(q).expect("ASCII")
}

/// How many significant digits the shortest decimal form of `d` that reads back has.
fn shortest_digits(d: f64) -> i32 {
    let text = format!("{:e}", d.abs());
    let mantissa = text.split('e').next().expect("a mantissa");
    mantissa.bytes().filter(u8::is_ascii_digit).count() as i32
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
fn atod(text: &[u8], radix: u32, int_only: bool) -> f64 {
    let at = |i| text.get(i).copied().unwrap_or(0);
    let mut p = 0;
    let per_limb = DIGITS_PER_LIMB[radix as usize - 2] as u32;
    let radix_base = RADIX_BASE[radix as usize - 2];
    let max_digits = u32::from(ATOD_MAX_DIGITS[radix as usize - 2]);
    let radix_shift = radix.trailing_zeros() as i32;
    let radix1 = radix >> radix_shift;
    let radix_bits = if radix1 == 1 { radix_shift } else { 0 };
    let mut tmp0 = Mpb::new();
    let (mut cur_limb, mut limb_digits, mut digit_count) = (0u32, 0u32, 0u32);
    let (mut extra_digits, mut pos, mut dot_pos) = (0u32, 0i32, -1i32);
    let is_dot = |p: usize| at(p) == b'.' && !int_only;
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
    // The scanner has already validated the digits. Once the leading zeros are gone,
    // a sufficiently long integer overflows even if every remaining digit is zero.
    if int_only && text.len().saturating_sub(p + 1) >= 1024usize.div_ceil(radix.ilog2() as usize) {
        return f64::INFINITY;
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
    if !int_only && matches!(at(p), b'e' | b'E') {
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
            return if exp_negative { 0.0 } else { f64::INFINITY };
        }
    }
    let bits: u64 = if is_zero {
        0
    } else {
        let (m, e);
        let mut over_or_under = None;
        if radix_bits != 0 {
            expn *= radix_bits;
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
    f64::from_bits(bits)
}

/// Converts the digits of a numeric literal the lexer has already checked.
pub fn parse_literal(digits: &[u8], radix: u32) -> f64 {
    let int_only = radix != 10 || !digits.iter().any(|c| matches!(c, b'.' | b'e' | b'E'));
    if digits.contains(&b'_') {
        let kept: Vec<_> = digits.iter().copied().filter(|&c| c != b'_').collect();
        atod(&kept, radix, int_only)
    } else {
        atod(digits, radix, int_only)
    }
}
