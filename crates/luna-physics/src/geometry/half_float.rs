//! IEEE 754 half floats with directed rounding, used to store bounding boxes conservatively.

/// Largest finite half float.
pub const HALF_FLT_MAX: u16 = 0x7bff;
const HALF_FLT_INF: u16 = 0x7c00;
const HALF_FLT_NANQ: u16 = 0x7e00;

/// Direction in which a float that is not representable is rounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    ToNegInf,
    ToPosInf,
}

/// Converts to a half float, rounding towards `rounding` so a box never shrinks.
pub fn from_f32(v: f32, rounding: Rounding) -> u16 {
    let value = v.to_bits();
    let exponent = (value >> 23) & 0xff;
    let mut mantissa = value & 0x7f_ffff;
    let sign = ((value >> 16) & 0x8000) as u16;
    let rounds_up = (sign == 0) == (rounding == Rounding::ToPosInf);

    if exponent == 0xff {
        return sign
            | if mantissa == 0 {
                HALF_FLT_INF
            } else {
                HALF_FLT_NANQ
            };
    }
    let rebiased = exponent as i32 - 127 + 15;
    if rebiased >= 0x1f {
        return sign
            | if rounds_up {
                HALF_FLT_INF
            } else {
                HALF_FLT_MAX
            };
    }
    if rebiased < -10 {
        return sign | u16::from(rounds_up && value & 0x7fff_ffff != 0);
    }
    let (hf_exponent, shift) = if rebiased <= 0 {
        // Denormal: make the implicit 1 explicit.
        mantissa |= 1 << 23;
        (0u16, (23 - 10 + 1 - rebiased) as u32)
    } else {
        ((rebiased as u16) << 10, 23 - 10)
    };
    let hf = sign | hf_exponent | (mantissa >> shift) as u16;
    let remainder = mantissa & ((1 << shift) - 1);
    // Incrementing may carry into the exponent, up to infinity, which is the correct result.
    if rounds_up && remainder != 0 {
        hf + 1
    } else {
        hf
    }
}

/// Converts a half float back to a float (exact).
pub fn to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exponent = u32::from((h >> 10) & 0x1f);
    let mantissa = u32::from(h & 0x3ff);
    let bits = match exponent {
        0 if mantissa == 0 => sign,
        // Denormal: value = mantissa * 2^-24.
        0 => return sign_of(h) * mantissa as f32 * (1.0 / 16_777_216.0),
        0x1f => sign | 0x7f80_0000 | (mantissa << 13),
        _ => sign | ((exponent + 127 - 15) << 23) | (mantissa << 13),
    };
    f32::from_bits(bits)
}

fn sign_of(h: u16) -> f32 {
    if h & 0x8000 != 0 { -1.0 } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_values_round_trip() {
        for v in [0.0, 1.0, -2.5, 0.125, 65504.0, -65504.0] {
            for r in [Rounding::ToNegInf, Rounding::ToPosInf] {
                assert_eq!(to_f32(from_f32(v, r)), v);
            }
        }
        assert_eq!(from_f32(1.0, Rounding::ToNegInf), 0x3c00);
        assert_eq!(from_f32(65504.0, Rounding::ToPosInf), HALF_FLT_MAX);
    }

    #[test]
    fn inexact_values_round_in_the_requested_direction() {
        for v in [
            1.0001f32, -1.0001, 0.3, -0.3, 1000.7, 1.0e-6, -1.0e-6, 1.0e-9,
        ] {
            let lo = to_f32(from_f32(v, Rounding::ToNegInf));
            let hi = to_f32(from_f32(v, Rounding::ToPosInf));
            assert!(lo < v && v < hi, "{lo} < {v} < {hi}");
        }
        assert_eq!(to_f32(from_f32(1.0e6, Rounding::ToPosInf)), f32::INFINITY);
        assert_eq!(to_f32(from_f32(1.0e6, Rounding::ToNegInf)), 65504.0);
        assert_eq!(
            to_f32(from_f32(-1.0e6, Rounding::ToNegInf)),
            f32::NEG_INFINITY
        );
    }

    #[test]
    fn denormals_decode() {
        assert_eq!(to_f32(1), 2.0f32.powi(-24));
        assert_eq!(to_f32(0x8001), -(2.0f32.powi(-24)));
    }
}
