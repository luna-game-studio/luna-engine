//! Quaternion and small matrix helpers the constraints need on top of glam.

use glam::Mat4;

use crate::math::{Mat3A, PI, Quat, Vec3A, Vec4, atan2};

/// Arc tangent (libm under cross-platform determinism, like the other trigonometry).
#[inline]
pub(crate) fn atan(x: f32) -> f32 {
    atan2(x, 1.0)
}

/// Wraps an angle to [-pi, pi].
pub(crate) fn center_angle_around_zero(mut v: f32) -> f32 {
    if v < -PI {
        while v < -PI {
            v += 2.0 * PI;
        }
    } else if v > PI {
        while v > PI {
            v -= 2.0 * PI;
        }
    }
    v
}

/// The quaternion with the same rotation and `w >= 0` (also flips for `w == -0.0`).
#[inline]
pub(crate) fn ensure_w_positive(q: Quat) -> Quat {
    if q.w.is_sign_negative() { -q } else { q }
}

/// Rotation angle around `axis` (the twist of the swing twist decomposition).
#[inline]
pub(crate) fn rotation_angle(q: Quat, axis: Vec3A) -> f32 {
    if q.w == 0.0 {
        PI
    } else {
        2.0 * atan(Vec3A::new(q.x, q.y, q.z).dot(axis) / q.w)
    }
}

/// Splits `q = swing * twist` where twist rotates around X and swing around an axis in the YZ
/// plane.
pub(crate) fn swing_twist(q: Quat) -> (Quat, Quat) {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let s = (w * w + x * x).sqrt();
    if s != 0.0 {
        (
            Quat::from_xyzw(0.0, (w * y - x * z) / s, (w * z + x * y) / s, s),
            Quat::from_xyzw(x / s, 0.0, 0.0, w / s),
        )
    } else {
        // A rotation of 180 degrees around an axis perpendicular to X: no twist.
        (q, Quat::IDENTITY)
    }
}

/// The twist of `q` around `axis` (normalized), identity when undefined.
pub(crate) fn twist(q: Quat, axis: Vec3A) -> Quat {
    let v = Vec3A::new(q.x, q.y, q.z).dot(axis) * axis;
    let t = Vec4::new(v.x, v.y, v.z, q.w);
    let len_sq = t.length_squared();
    if len_sq != 0.0 {
        Quat::from_vec4(t / len_sq.sqrt())
    } else {
        Quat::IDENTITY
    }
}

/// Rotation axis and angle of a unit quaternion (zero axis and angle for the identity).
#[cfg(test)]
pub(crate) fn axis_angle(q: Quat) -> (Vec3A, f32) {
    let q = ensure_w_positive(q);
    if q.w >= 1.0 {
        (Vec3A::ZERO, 0.0)
    } else {
        (
            Vec3A::new(q.x, q.y, q.z).normalize_or_zero(),
            2.0 * crate::math::acos(q.w),
        )
    }
}

/// Rotation from euler angles (X, then Y, then Z), as `Quat::sEulerAngles`.
pub(crate) fn from_euler_angles(angles: Vec3A) -> Quat {
    let h = 0.5 * angles;
    let (sx, cx) = (crate::math::sin(h.x), crate::math::cos(h.x));
    let (sy, cy) = (crate::math::sin(h.y), crate::math::cos(h.y));
    let (sz, cz) = (crate::math::sin(h.z), crate::math::cos(h.z));
    Quat::from_xyzw(
        cz * sx * cy - sz * cx * sy,
        cz * cx * sy + sz * sx * cy,
        sz * cx * cy - cz * sx * sy,
        cz * cx * cy + sz * sx * sy,
    )
}

/// Euler angles of a rotation (inverse of `from_euler_angles`).
#[cfg(test)]
pub(crate) fn euler_angles(q: Quat) -> Vec3A {
    use crate::math::asin;
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let y_sq = y * y;
    let t0 = 2.0 * (w * x + y * z);
    let t1 = 1.0 - 2.0 * (x * x + y_sq);
    let t2 = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0);
    let t3 = 2.0 * (w * z + x * y);
    let t4 = 1.0 - 2.0 * (y_sq + z * z);
    Vec3A::new(atan2(t0, t1), asin(t2), atan2(t3, t4))
}

/// Quaternion of a rotation matrix (trace first, then the largest diagonal element).
pub(crate) fn quat_from_mat(m: &Mat3A) -> Quat {
    let (c0, c1, c2) = (m.x_axis, m.y_axis, m.z_axis);
    let tr = c0.x + c1.y + c2.z;
    if tr >= 0.0 {
        let s = (tr + 1.0).sqrt();
        let is = 0.5 / s;
        Quat::from_xyzw(
            (c1.z - c2.y) * is,
            (c2.x - c0.z) * is,
            (c0.y - c1.x) * is,
            0.5 * s,
        )
    } else {
        let mut i = 0;
        if c1.y > c0.x {
            i = 1;
        }
        if c2.z > m.col(i)[i] {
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
}

/// The 3x3 part of `L(q1) * R(q2)`, where `L(q) p = q * p` and `R(q) p = p * q` on quaternions
/// as 4-vectors (x, y, z, w).
pub(crate) fn quat_left_right_multiply(q1: Quat, q2: Quat) -> Mat3A {
    let (x, y, z, w) = (q1.x, q1.y, q1.z, q1.w);
    let l = Mat4::from_cols(
        Vec4::new(w, z, -y, -x),
        Vec4::new(-z, w, x, -y),
        Vec4::new(y, -x, w, -z),
        Vec4::new(x, y, z, w),
    );
    let (x, y, z, w) = (q2.x, q2.y, q2.z, q2.w);
    let r = Mat4::from_cols(
        Vec4::new(w, -z, y, -x),
        Vec4::new(z, w, -x, -y),
        Vec4::new(-y, x, w, -z),
        Vec4::new(x, y, z, w),
    );
    Mat3A::from_mat4(l * r)
}

/// Inverse of a 3x3 matrix, `None` when the determinant is exactly zero.
pub(crate) fn inverse_3x3(m: &Mat3A) -> Option<Mat3A> {
    let det = m.determinant();
    (det != 0.0).then(|| m.inverse())
}

/// A 2x2 matrix, `m[row][col]`.
pub type Mat22 = [[f32; 2]; 2];

/// Inverse by Gauss-Jordan elimination with full pivoting; `None` when singular.
pub(crate) fn inverse_2x2(m: &Mat22) -> Option<Mat22> {
    const N: usize = 2;
    let mut a = *m;
    let mut b = [[1.0, 0.0], [0.0, 1.0]];
    let mut ipiv = [0u32; N];
    for _ in 0..N {
        let (mut pivot_row, mut pivot_col) = (0, 0);
        let mut largest = 0.0f32;
        for j in 0..N {
            if ipiv[j] != 1 {
                for k in 0..N {
                    if ipiv[k] == 0 {
                        let e = a[j][k].abs();
                        if e >= largest {
                            largest = e;
                            pivot_row = j;
                            pivot_col = k;
                        }
                    } else if ipiv[k] > 1 {
                        return None;
                    }
                }
            }
        }
        ipiv[pivot_col] += 1;
        if pivot_row != pivot_col {
            a.swap(pivot_row, pivot_col);
            b.swap(pivot_row, pivot_col);
        }
        let diagonal = a[pivot_col][pivot_col];
        if diagonal.abs() < 1.0e-16 {
            return None;
        }
        for j in 0..N {
            a[pivot_col][j] /= diagonal;
            b[pivot_col][j] /= diagonal;
        }
        a[pivot_col][pivot_col] = 1.0;
        for j in 0..N {
            if j != pivot_col {
                let e = a[j][pivot_col];
                for k in 0..N {
                    a[j][k] -= a[pivot_col][k] * e;
                    b[j][k] -= b[pivot_col][k] * e;
                }
                a[j][pivot_col] = 0.0;
            }
        }
    }
    Some(b)
}

/// `m * v` for a 2x2 matrix.
#[inline]
pub(crate) fn mul_2x2(m: &Mat22, v: [f32; 2]) -> [f32; 2] {
    [
        m[0][0] * v[0] + m[0][1] * v[1],
        m[1][0] * v[0] + m[1][1] * v[1],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{TestRandom, assert_approx};

    #[test]
    fn swing_times_twist_gives_back_the_rotation() {
        let mut r = TestRandom::new(3);
        for _ in 0..100 {
            let q = r.rotation();
            let (swing, twist) = swing_twist(q);
            assert_eq!(swing.x, 0.0);
            assert_eq!((twist.y, twist.z), (0.0, 0.0));
            let back = swing * twist;
            assert!((Vec4::from(back) - Vec4::from(q)).length() < 1.0e-5);
        }
    }

    #[test]
    fn quaternion_from_matrix_round_trips() {
        let mut r = TestRandom::new(5);
        for _ in 0..100 {
            let q = r.rotation();
            let back = quat_from_mat(&Mat3A::from_quat(q));
            assert!(Vec4::from(back).dot(Vec4::from(q)).abs() > 1.0 - 1.0e-5);
        }
    }

    #[test]
    fn left_right_multiply_matches_quaternion_products() {
        let mut r = TestRandom::new(7);
        let (a, b, p) = (r.rotation(), r.rotation(), r.rotation());
        // The xyz part of a * p * b for a pure vector p is the 3x3 block applied to p.
        let p = Quat::from_xyzw(p.x, p.y, p.z, 0.0);
        let expected = a * p * b;
        let m = quat_left_right_multiply(a, b);
        let got = m * Vec3A::new(p.x, p.y, p.z);
        assert!((got - Vec3A::new(expected.x, expected.y, expected.z)).length() < 1.0e-5);
    }

    #[test]
    fn euler_angles_round_trip() {
        let angles = Vec3A::new(0.3, -0.7, 1.2);
        let back = euler_angles(from_euler_angles(angles));
        assert!((back - angles).length() < 1.0e-5);
    }

    #[test]
    fn two_by_two_inverse() {
        let m = [[4.0, 7.0], [2.0, 6.0]];
        let inv = inverse_2x2(&m).unwrap();
        let p = mul_2x2(&m, mul_2x2(&inv, [1.0, 2.0]));
        assert_approx(p[0], 1.0, 1.0e-5);
        assert_approx(p[1], 2.0, 1.0e-5);
        assert!(inverse_2x2(&[[1.0, 2.0], [2.0, 4.0]]).is_none());
    }

    #[test]
    fn angles_wrap_to_minus_pi_pi() {
        assert_approx(center_angle_around_zero(3.0 * PI / 2.0), -PI / 2.0, 1.0e-6);
        assert_approx(center_angle_around_zero(-5.0 * PI / 2.0), -PI / 2.0, 1.0e-5);
        assert_approx(center_angle_around_zero(0.5), 0.5, 0.0);
    }
}
