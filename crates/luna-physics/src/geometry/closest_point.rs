//! Closest points to the origin on segments, triangles and tetrahedra (Ericson, "Real-Time
//! Collision Detection", with p = 0). Feature sets use one bit per vertex: 1 = a, 2 = b, 4 = c,
//! 8 = d; an edge has 2 bits, a face 3, the tetrahedron interior 4.

use crate::math::Vec3A;

/// Barycentric coordinates `(u, v)` of the point on the infinite line through `a`, `b` closest to
/// the origin (`point = u a + v b`). The bool is false when `a` and `b` coincide; the closer point is then used.
pub fn barycentric_line(a: Vec3A, b: Vec3A) -> (f32, f32, bool) {
    let ab = b - a;
    let denominator = ab.length_squared();
    if denominator < f32::EPSILON * f32::EPSILON {
        return if a.length_squared() < b.length_squared() {
            (1.0, 0.0, false)
        } else {
            (0.0, 1.0, false)
        };
    }
    let v = -a.dot(ab) / denominator;
    (1.0 - v, v, true)
}

/// Barycentric coordinates `(u, v, w)` of the point on the plane through `a`, `b`, `c` closest to
/// the origin. The bool is false for a degenerate triangle; the longest edge is used instead.
pub fn barycentric_triangle(a: Vec3A, b: Vec3A, c: Vec3A) -> (f32, f32, f32, bool) {
    let v0 = b - a;
    let v1 = c - a;
    let v2 = c - b;

    // Always include the shortest edge to keep the products small and accurate.
    let d00 = v0.length_squared();
    let d11 = v1.length_squared();
    let d22 = v2.length_squared();
    if d00 <= d22 {
        let d01 = v0.dot(v1);
        let denominator = d00 * d11 - d01 * d01;
        // Angle below ~0.06 degrees: degenerate.
        if denominator <= 1.0e-6 * d00 * d11 {
            if d00 > d11 {
                let (u, v, _) = barycentric_line(a, b);
                (u, v, 0.0, false)
            } else {
                let (u, w, _) = barycentric_line(a, c);
                (u, 0.0, w, false)
            }
        } else {
            let a0 = a.dot(v0);
            let a1 = a.dot(v1);
            let v = (d01 * a1 - d11 * a0) / denominator;
            let w = (d01 * a0 - d00 * a1) / denominator;
            (1.0 - v - w, v, w, true)
        }
    } else {
        let d12 = v1.dot(v2);
        let denominator = d11 * d22 - d12 * d12;
        if denominator <= 1.0e-6 * d11 * d22 {
            if d11 > d22 {
                let (u, w, _) = barycentric_line(a, c);
                (u, 0.0, w, false)
            } else {
                let (v, w, _) = barycentric_line(b, c);
                (0.0, v, w, false)
            }
        } else {
            let c1 = c.dot(v1);
            let c2 = c.dot(v2);
            let u = (d22 * c1 - d12 * c2) / denominator;
            let v = (d11 * c2 - d12 * c1) / denominator;
            (u, v, 1.0 - u - v, true)
        }
    }
}

/// Closest point to the origin on segment `ab` and its feature set (1 = a, 2 = b, 3 = interior).
pub fn closest_point_on_line(a: Vec3A, b: Vec3A) -> (Vec3A, u32) {
    let (u, v, _) = barycentric_line(a, b);
    if v <= 0.0 {
        (a, 0b0001)
    } else if u <= 0.0 {
        (b, 0b0010)
    } else {
        (u * a + v * b, 0b0011)
    }
}

/// Closest point to the origin on triangle `abc` and its feature set. With `MUST_INCLUDE_C` the
/// caller guarantees `c` is part of the closest feature, which skips some work.
pub fn closest_point_on_triangle<const MUST_INCLUDE_C: bool>(
    in_a: Vec3A,
    in_b: Vec3A,
    in_c: Vec3A,
) -> (Vec3A, u32) {
    // The most accurate normal uses the two shortest edges: make ab shorter than bc by swapping a and c.
    let swap_ac = {
        let ba = in_a - in_b;
        let bc = in_c - in_b;
        bc.dot(bc) < ba.dot(ba)
    };
    let (a, c) = if swap_ac { (in_c, in_a) } else { (in_a, in_c) };

    let ab = in_b - a;
    let ac = c - a;
    let n = ab.cross(ac);
    let n_len_sq = n.length_squared();

    // Squared epsilon was too small and caused numerical problems with near parallel triangles.
    if n_len_sq < 1.0e-10 {
        // Degenerate: test vertices first (fewer bits preferred), then edges.
        let mut closest_set = 0b0100;
        let mut closest_point = in_c;
        let mut best_dist_sq = in_c.length_squared();

        if !MUST_INCLUDE_C {
            let a_len_sq = in_a.length_squared();
            if a_len_sq < best_dist_sq {
                closest_set = 0b0001;
                closest_point = in_a;
                best_dist_sq = a_len_sq;
            }
            let b_len_sq = in_b.length_squared();
            if b_len_sq < best_dist_sq {
                closest_set = 0b0010;
                closest_point = in_b;
                best_dist_sq = b_len_sq;
            }
        }

        let eps_sq = f32::EPSILON * f32::EPSILON;
        let ac_len_sq = ac.length_squared();
        if ac_len_sq > eps_sq {
            let v = (-a.dot(ac) / ac_len_sq).clamp(0.0, 1.0);
            let q = a + v * ac;
            let d = q.length_squared();
            if d < best_dist_sq {
                closest_set = 0b0101;
                closest_point = q;
                best_dist_sq = d;
            }
        }

        let bc = in_c - in_b;
        let bc_len_sq = bc.length_squared();
        if bc_len_sq > eps_sq {
            let v = (-in_b.dot(bc) / bc_len_sq).clamp(0.0, 1.0);
            let q = in_b + v * bc;
            let d = q.length_squared();
            if d < best_dist_sq {
                closest_set = 0b0110;
                closest_point = q;
                best_dist_sq = d;
            }
        }

        if !MUST_INCLUDE_C {
            let ab = in_b - in_a;
            let ab_len_sq = ab.length_squared();
            if ab_len_sq > eps_sq {
                let v = (-in_a.dot(ab) / ab_len_sq).clamp(0.0, 1.0);
                let q = in_a + v * ab;
                if q.length_squared() < best_dist_sq {
                    closest_set = 0b0011;
                    closest_point = q;
                }
            }
        }

        return (closest_point, closest_set);
    }

    // Vertex region A
    let ap = -a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, if swap_ac { 0b0100 } else { 0b0001 });
    }

    // Vertex region B
    let bp = -in_b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (in_b, 0b0010);
    }

    // Edge region AB
    if d1 * d4 <= d3 * d2 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return (a + v * ab, if swap_ac { 0b0110 } else { 0b0011 });
    }

    // Vertex region C
    let cp = -c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, if swap_ac { 0b0001 } else { 0b0100 });
    }

    // Edge region AC
    if d5 * d2 <= d1 * d6 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return (a + w * ac, 0b0101);
    }

    // Edge region BC
    let d4_d3 = d4 - d3;
    let d5_d6 = d5 - d6;
    if d3 * d6 <= d5 * d4 && d4_d3 >= 0.0 && d5_d6 >= 0.0 {
        let w = d4_d3 / (d4_d3 + d5_d6);
        return (in_b + w * (c - in_b), if swap_ac { 0b0011 } else { 0b0110 });
    }

    // Face region: project the centroid on the normal, which is more accurate than barycentric coordinates.
    (n * (a + in_b + c).dot(n) / (3.0 * n_len_sq), 0b0111)
}

/// True when the origin is on the other side of plane `abc` than `d` (with a little slop).
pub fn origin_outside_of_plane(a: Vec3A, b: Vec3A, c: Vec3A, d: Vec3A) -> bool {
    let n = (b - a).cross(c - a);
    let sign_p = a.dot(n);
    let sign_d = (d - a).dot(n);
    sign_p * sign_d > -f32::EPSILON
}

/// For faces ABC, ACD, ADB, BDC: whether the origin is outside. A degenerate tetrahedron reports outside for all.
pub fn origin_outside_of_tetrahedron_planes(a: Vec3A, b: Vec3A, c: Vec3A, d: Vec3A) -> [bool; 4] {
    let ab = b - a;
    let ac = c - a;
    let ad = d - a;
    let bd = d - b;
    let bc = c - b;

    let ab_cross_ac = ab.cross(ac);
    let ac_cross_ad = ac.cross(ad);
    let ad_cross_ab = ad.cross(ab);
    let bd_cross_bc = bd.cross(bc);

    let sign_p = [
        a.dot(ab_cross_ac),
        a.dot(ac_cross_ad),
        a.dot(ad_cross_ab),
        b.dot(bd_cross_bc),
    ];
    let sign_d = [
        ad.dot(ab_cross_ac),
        ab.dot(ac_cross_ad),
        ac.dot(ad_cross_ab),
        -ab.dot(bd_cross_bc),
    ];

    if sign_d.iter().all(|s| !s.is_sign_negative()) {
        sign_p.map(|s| s >= -f32::EPSILON)
    } else if sign_d.iter().all(|s| s.is_sign_negative()) {
        sign_p.map(|s| s <= f32::EPSILON)
    } else {
        [true; 4]
    }
}

/// Closest point to the origin on tetrahedron `abcd` and its feature set. With `MUST_INCLUDE_D`
/// the caller guarantees `d` is part of the closest feature.
pub fn closest_point_on_tetrahedron<const MUST_INCLUDE_D: bool>(
    a: Vec3A,
    b: Vec3A,
    c: Vec3A,
    d: Vec3A,
) -> (Vec3A, u32) {
    // Assume the origin is inside.
    let mut closest_set = 0b1111;
    let mut closest_point = Vec3A::ZERO;
    let mut best_dist_sq = f32::MAX;

    let outside = origin_outside_of_tetrahedron_planes(a, b, c, d);

    if outside[0] {
        if MUST_INCLUDE_D {
            // ABC can't be closest, but the interior can't be either.
            closest_set = 0b0001;
            closest_point = a;
        } else {
            (closest_point, closest_set) = closest_point_on_triangle::<false>(a, b, c);
        }
        best_dist_sq = closest_point.length_squared();
    }

    if outside[1] {
        let (q, set) = closest_point_on_triangle::<MUST_INCLUDE_D>(a, c, d);
        let dist_sq = q.length_squared();
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            closest_point = q;
            closest_set = (set & 0b0001) + ((set & 0b0110) << 1);
        }
    }

    // Keep the original vertex order so GJK sees consistent features.
    if outside[2] {
        let (q, set) = closest_point_on_triangle::<MUST_INCLUDE_D>(a, b, d);
        let dist_sq = q.length_squared();
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            closest_point = q;
            closest_set = (set & 0b0011) + ((set & 0b0100) << 1);
        }
    }

    if outside[3] {
        let (q, set) = closest_point_on_triangle::<MUST_INCLUDE_D>(b, c, d);
        if q.length_squared() < best_dist_sq {
            closest_point = q;
            closest_set = set << 1;
        }
    }

    (closest_point, closest_set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::assert_vec_approx;

    /// Checks the closest point to `point` for all 6 vertex orders of the triangle.
    fn check_triangle(
        a: Vec3A,
        b: Vec3A,
        c: Vec3A,
        point: Vec3A,
        expected: Vec3A,
        expected_set: u32,
    ) {
        let (a, b, c) = (a - point, b - point, c - point);
        let ea = expected_set & 1;
        let eb = (expected_set & 2) >> 1;
        let ec = (expected_set & 4) >> 2;
        let cases = [
            (a, b, c, expected_set),
            (a, c, b, (eb << 2) | (ec << 1) | ea),
            (b, a, c, (ec << 2) | (ea << 1) | eb),
            (b, c, a, (ea << 2) | (ec << 1) | eb),
            (c, a, b, (eb << 2) | (ea << 1) | ec),
            (c, b, a, (ea << 2) | (eb << 1) | ec),
        ];
        for (p0, p1, p2, set) in cases {
            let (q, s) = closest_point_on_triangle::<false>(p0, p1, p2);
            assert_eq!(s, set);
            assert_vec_approx(point + q, expected, 2.0e-5);
        }
    }

    #[test]
    fn long_triangle_reports_every_feature_region() {
        let a = Vec3A::new(100.0, 1.0, 0.0);
        let b = Vec3A::new(100.0, 1.0, 1.0);
        let c = Vec3A::new(-100.0, 1.0, 0.0);

        check_triangle(
            a,
            b,
            c,
            Vec3A::new(0.0, 0.0, 0.1),
            Vec3A::new(0.0, 1.0, 0.1),
            0b0111,
        );
        check_triangle(
            a,
            b,
            c,
            Vec3A::new(101.0, 0.0, 0.5),
            Vec3A::new(100.0, 1.0, 0.5),
            0b0011,
        );
        check_triangle(
            a,
            b,
            c,
            Vec3A::new(0.0, 0.0, -0.1),
            Vec3A::new(0.0, 1.0, 0.0),
            0b0101,
        );

        let point_bc = Vec3A::new(0.0, 0.0, 1.0);
        let bc = c - b;
        let closest_bc = b + ((point_bc - b).dot(bc) / bc.length_squared()) * bc;
        check_triangle(a, b, c, point_bc, closest_bc, 0b0110);

        check_triangle(a, b, c, Vec3A::new(101.0, 0.0, -1.0), a, 0b0001);
        check_triangle(a, b, c, Vec3A::new(101.0, 0.0, 2.0), b, 0b0010);
        check_triangle(a, b, c, Vec3A::new(-101.0, 0.0, 0.0), c, 0b0100);
    }

    #[test]
    fn nearly_colinear_triangle_falls_back_to_an_edge() {
        let a = Vec3A::new(99.999_985, 0.946_687_2, 99.999_985);
        let b = Vec3A::new(-100.01, 0.977_360_7, -100.01);
        let c = Vec3A::new(-100.000_14, 0.977_310_66, -100.000_14);
        let ac = c - a;
        let expected = a + (-a.dot(ac) / ac.length_squared()) * ac;
        check_triangle(a, b, c, Vec3A::ZERO, expected, 0b0101);
    }

    #[test]
    fn small_triangle_whose_plane_nearly_contains_the_origin() {
        let a = Vec3A::new(-0.132_395_34, -0.294_095_2, -0.164_812_33);
        let b = Vec3A::new(-0.126_054, -0.283_95, -0.159_065_6);
        let c = Vec3A::new(-0.154_956_54, -0.284_792_34, -0.160_523_42);
        let (u, v, w, _) = barycentric_triangle(a, b, c);
        let p = a * u + b * v + c * w;
        assert_vec_approx(p, Vec3A::ZERO, 1.0e-6);
        // The closest point lies outside the triangle.
        assert!(u < 0.0 || v > 0.0 || w < 0.0);
    }

    #[test]
    fn tetrahedron_contains_origin_or_reports_closest_face() {
        let a = Vec3A::new(-1.0, -1.0, -1.0);
        let b = Vec3A::new(3.0, -1.0, -1.0);
        let c = Vec3A::new(-1.0, 3.0, -1.0);
        let d = Vec3A::new(-1.0, -1.0, 3.0);
        assert_eq!(
            closest_point_on_tetrahedron::<false>(a, b, c, d),
            (Vec3A::ZERO, 0b1111)
        );

        let shift = Vec3A::new(0.0, 0.0, 3.0);
        let (p, set) =
            closest_point_on_tetrahedron::<false>(a + shift, b + shift, c + shift, d + shift);
        assert_eq!(set, 0b0111);
        assert_vec_approx(p, Vec3A::new(0.0, 0.0, 2.0), 1.0e-6);
    }
}
