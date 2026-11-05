//! Quaternion helpers with the reference engine's exact branches and bit layouts, so the CPU and
//! the shaders agree.

use glam::{Quat, Vec3, Vec4};
use luna_physics::math::normalized_perpendicular;

/// Quaternion of the rotation matrix with columns `c0`, `c1`, `c2`.
pub fn quat_from_columns(c0: Vec3, c1: Vec3, c2: Vec3) -> Quat {
    let tr = c0.x + c1.y + c2.z;
    if tr >= 0.0 {
        let s = (tr + 1.0).sqrt();
        let is = 0.5 / s;
        return Quat::from_xyzw(
            (c1.z - c2.y) * is,
            (c2.x - c0.z) * is,
            (c0.y - c1.x) * is,
            0.5 * s,
        );
    }
    let mut i = 0;
    if c1.y > c0.x {
        i = 1;
    }
    if c2.z > [c0.x, c1.y][i] {
        i = 2;
    }
    match i {
        0 => {
            let s = (c0.x - (c1.y + c2.z) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                0.5 * s,
                (c1.x + c0.y) * is,
                (c0.z + c2.x) * is,
                (c1.z - c2.y) * is,
            )
        }
        1 => {
            let s = (c1.y - (c2.z + c0.x) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                (c1.x + c0.y) * is,
                0.5 * s,
                (c2.y + c1.z) * is,
                (c2.x - c0.z) * is,
            )
        }
        _ => {
            let s = (c2.z - (c0.x + c1.y) + 1.0).sqrt();
            let is = 0.5 / s;
            Quat::from_xyzw(
                (c0.z + c2.x) * is,
                (c2.y + c1.z) * is,
                0.5 * s,
                (c0.y - c1.x) * is,
            )
        }
    }
}

/// Shortest rotation taking direction `from` to direction `to`.
pub fn quat_from_to(from: Vec3, to: Vec3) -> Quat {
    let len_v1_v2 = (from.length_squared() * to.length_squared()).sqrt();
    let w = len_v1_v2 + from.dot(to);
    if w == 0.0 {
        if len_v1_v2 == 0.0 {
            return Quat::IDENTITY;
        }
        // Opposite: any 180 degree rotation
        let p = Vec3::from(normalized_perpendicular(from.into()));
        return Quat::from_xyzw(p.x, p.y, p.z, 0.0);
    }
    let v = from.cross(to);
    Quat::from_xyzw(v.x, v.y, v.z, w).normalize()
}

const ONE_OVER_SQRT2: f32 = std::f32::consts::FRAC_1_SQRT_2;
const NUM_BITS: u32 = 9;
const MASK: u32 = (1 << NUM_BITS) - 1;
// An odd number of buckets, so 0 is exact
const MAX_VALUE: u32 = MASK - 1;

/// Packs a unit 4-vector in 32 bits: sign and index of the largest component, the other three
/// quantized to 9 bits each.
pub fn compress_unit_vec4(v: Vec4) -> u32 {
    let scale = MAX_VALUE as f32 / (2.0 * ONE_OVER_SQRT2);
    let a = v.abs().to_array();
    // First index of the largest absolute component
    let max_element = (0..4).fold(0, |m, i| if a[i] > a[m] { i } else { m });
    let mut v = v;
    let mut value = 0;
    if v[max_element] < 0.0 {
        value = 0x8000_0000;
        v = -v;
    }
    value |= (max_element as u32) << 29;
    let q = ((v + Vec4::splat(ONE_OVER_SQRT2)) * scale + Vec4::splat(0.5))
        .clamp(Vec4::ZERO, Vec4::splat(MAX_VALUE as f32))
        .to_array()
        .map(|c| c as u32);
    let [x, y, z] = match max_element {
        0 => [q[1], q[2], q[3]],
        1 => [q[0], q[2], q[3]],
        2 => [q[0], q[1], q[3]],
        _ => [q[0], q[1], q[2]],
    };
    value | x | (y << NUM_BITS) | (z << (2 * NUM_BITS))
}

/// Inverse of `compress_unit_vec4` (the shaders have their own copy).
#[cfg(test)]
pub fn decompress_unit_vec4(value: u32) -> Vec4 {
    let half = (MAX_VALUE >> 1) as i32;
    let scale = 2.0 * ONE_OVER_SQRT2 / MAX_VALUE as f32;
    let c = |shift: u32| (((value >> shift) & MASK) as i32 - half) as f32 * scale;
    let v3 = Vec3::new(c(0), c(NUM_BITS), c(2 * NUM_BITS));
    let mut v = v3.extend((1.0 - v3.length_squared()).max(0.0).sqrt());
    if value & 0x8000_0000 != 0 {
        v = -v;
    }
    match (value >> 29) & 3 {
        0 => Vec4::new(v.w, v.x, v.y, v.z),
        1 => Vec4::new(v.x, v.w, v.y, v.z),
        2 => Vec4::new(v.x, v.y, v.w, v.z),
        _ => v,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_unit_quaternions_round_trip_within_quantization() {
        for q in [
            Quat::IDENTITY,
            Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 1.3),
            Quat::from_xyzw(-0.5, 0.5, -0.5, 0.5),
            Quat::from_axis_angle(Vec3::Y, -2.9),
        ] {
            let d = decompress_unit_vec4(compress_unit_vec4(Vec4::from(q)));
            // Same rotation up to sign, within 9-bit quantization
            assert!(d.dot(Vec4::from(q)).abs() > 0.9999, "{q:?} -> {d:?}");
        }
    }

    #[test]
    fn matrix_columns_give_the_rotation_back() {
        let q = Quat::from_axis_angle(Vec3::new(-1.0, 0.3, 2.0).normalize(), 2.5);
        let r = quat_from_columns(q * Vec3::X, q * Vec3::Y, q * Vec3::Z);
        assert!(r.abs_diff_eq(q, 1e-6) || r.abs_diff_eq(-q, 1e-6));
        let from = Vec3::new(1.0, 2.0, 0.5);
        let to = Vec3::new(-0.3, 0.1, 1.0);
        let ft = quat_from_to(from, to);
        assert!((ft * from.normalize()).abs_diff_eq(to.normalize(), 1e-6));
    }
}
