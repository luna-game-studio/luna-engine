//! Ray intersection tests against primitives. Rays are `origin + fraction * direction` with
//! infinite length; results are fractions, `f32::MAX` meaning no hit.

use crate::math::{BVec3A, Vec3A};

/// Solves `a x^2 + b x + c = 0`; returns the number of roots (0..=2) and the roots.
pub fn find_root(a: f32, b: f32, c: f32) -> (u32, f32, f32) {
    if a == 0.0 {
        if b == 0.0 {
            // c == 0 has infinitely many solutions; report 0.
            return if c == 0.0 {
                (1, 0.0, 0.0)
            } else {
                (0, 0.0, 0.0)
            };
        }
        let x = -c / b;
        return (1, x, x);
    }
    // Numerically stable form, see Numerical Recipes in C, 5.6.
    let det = b * b - 4.0 * a * c;
    if det < 0.0 {
        return (0, 0.0, 0.0);
    }
    let sign_b = if b < 0.0 { -1.0 } else { 1.0 };
    let q = (b + sign_b * det.sqrt()) / -2.0;
    let x1 = q / a;
    if q == 0.0 {
        return (1, x1, x1);
    }
    (2, x1, c / q)
}

/// Precomputed reciprocal ray direction for slab tests.
#[derive(Clone, Copy, Debug)]
pub struct RayInvDirection {
    pub inv_direction: Vec3A,
    /// Components (nearly) parallel to an axis.
    pub is_parallel: BVec3A,
}

impl RayInvDirection {
    pub fn new(direction: Vec3A) -> Self {
        let is_parallel = direction.abs().cmple(Vec3A::splat(1.0e-20));
        let inv_direction = Vec3A::select(is_parallel, Vec3A::ONE, direction).recip();
        Self {
            inv_direction,
            is_parallel,
        }
    }
}

/// Slab test; returns `(t_min, t_max)` per box and whether it misses.
#[inline]
fn slabs(origin: Vec3A, inv: &RayInvDirection, min: Vec3A, max: Vec3A) -> (f32, f32, bool) {
    let t1 = (min - origin) * inv.inv_direction;
    let t2 = (max - origin) * inv.inv_direction;
    let t_min = Vec3A::select(inv.is_parallel, Vec3A::splat(-f32::MAX), t1.min(t2)).max_element();
    let t_max = Vec3A::select(inv.is_parallel, Vec3A::splat(f32::MAX), t1.max(t2)).min_element();
    let outside = origin.cmplt(min) | origin.cmpgt(max);
    let miss = t_min > t_max || t_max < 0.0 || (inv.is_parallel & outside).any();
    (t_min, t_max, miss)
}

/// Entry fraction into the box (negative when the origin is inside), or `f32::MAX` on a miss.
pub fn ray_aabox(origin: Vec3A, inv: &RayInvDirection, min: Vec3A, max: Vec3A) -> f32 {
    let (t_min, _, miss) = slabs(origin, inv, min, max);
    if miss { f32::MAX } else { t_min }
}

/// Entry and exit fractions, or `(f32::MAX, -f32::MAX)` on a miss.
pub fn ray_aabox_min_max(
    origin: Vec3A,
    inv: &RayInvDirection,
    min: Vec3A,
    max: Vec3A,
) -> (f32, f32) {
    let (t_min, t_max, miss) = slabs(origin, inv, min, max);
    if miss {
        (f32::MAX, -f32::MAX)
    } else {
        (t_min, t_max)
    }
}

/// True when the ray hits the box before fraction `closest`.
pub fn ray_aabox_hits(
    origin: Vec3A,
    inv: &RayInvDirection,
    min: Vec3A,
    max: Vec3A,
    closest: f32,
) -> bool {
    let (t_min, _, miss) = slabs(origin, inv, min, max);
    !miss && t_min <= closest
}

/// Fraction where the ray enters the sphere (0 when it starts inside).
pub fn ray_sphere(origin: Vec3A, direction: Vec3A, center: Vec3A, radius: f32) -> f32 {
    let co = origin - center;
    let a = direction.length_squared();
    let b = 2.0 * direction.dot(co);
    let c = co.length_squared() - radius * radius;
    let (n, mut f1, mut f2) = find_root(a, b, c);
    if n == 0 {
        return if c <= 0.0 { 0.0 } else { f32::MAX };
    }
    if f1 > f2 {
        std::mem::swap(&mut f1, &mut f2);
    }
    if f1 >= 0.0 {
        f1
    } else if f2 >= 0.0 {
        0.0
    } else {
        f32::MAX
    }
}

/// Number of intersections (0..=2) of the infinite line with the sphere and the entry/exit
/// fractions (may be negative). A line through an origin inside the sphere without roots counts as one hit at 0.
pub fn ray_sphere_min_max(
    origin: Vec3A,
    direction: Vec3A,
    center: Vec3A,
    radius: f32,
) -> (u32, f32, f32) {
    let co = origin - center;
    let a = direction.length_squared();
    let b = 2.0 * direction.dot(co);
    let c = co.length_squared() - radius * radius;
    match find_root(a, b, c) {
        (0, _, _) if c <= 0.0 => (1, 0.0, 0.0),
        (0, _, _) => (0, 0.0, 0.0),
        (1, f, _) => (1, f, f),
        (_, f1, f2) => (2, f1.min(f2), f1.max(f2)),
    }
}

/// Infinite cylinder of `radius` around the Y axis.
pub fn ray_infinite_cylinder(origin: Vec3A, direction: Vec3A, radius: f32) -> f32 {
    let origin_xz = Vec3A::new(origin.x, 0.0, origin.z);
    let origin_len_sq = origin_xz.length_squared();
    let r_sq = radius * radius;
    if origin_len_sq <= r_sq {
        return 0.0;
    }
    let dir_xz = Vec3A::new(direction.x, 0.0, direction.z);
    let a = dir_xz.length_squared();
    let b = 2.0 * origin_xz.dot(dir_xz);
    let c = origin_len_sq - r_sq;
    let (n, f1, f2) = find_root(a, b, c);
    if n == 0 {
        return f32::MAX;
    }
    let f = f1.min(f2);
    if f >= 0.0 { f } else { f32::MAX }
}

/// Finite cylinder around the Y axis from `-half_height` to `half_height`.
pub fn ray_cylinder(origin: Vec3A, direction: Vec3A, half_height: f32, radius: f32) -> f32 {
    let fraction = ray_infinite_cylinder(origin, direction, radius);
    if fraction == f32::MAX {
        return f32::MAX;
    }
    if (origin.y + fraction * direction.y).abs() <= half_height {
        return fraction;
    }
    // Try the cap facing the ray.
    let dy = direction.y;
    if dy != 0.0 {
        let plane_fraction = if dy < 0.0 {
            (half_height - origin.y) / dy
        } else {
            -(half_height + origin.y) / dy
        };
        if plane_fraction >= 0.0 {
            let p = origin + plane_fraction * direction;
            if p.x * p.x + p.z * p.z <= radius * radius {
                return plane_fraction;
            }
        }
    }
    f32::MAX
}

/// Capsule around the Y axis with sphere centers at `±half_height`.
pub fn ray_capsule(origin: Vec3A, direction: Vec3A, half_height: f32, radius: f32) -> f32 {
    let cylinder = ray_infinite_cylinder(origin, direction, radius);
    if cylinder == f32::MAX {
        return f32::MAX;
    }
    if (origin.y + cylinder * direction.y).abs() <= half_height {
        return cylinder;
    }
    let c = Vec3A::new(0.0, half_height, 0.0);
    ray_sphere(origin, direction, c, radius).min(ray_sphere(origin, direction, -c, radius))
}

/// Möller–Trumbore ray vs triangle (double sided).
pub fn ray_triangle(origin: Vec3A, direction: Vec3A, v0: Vec3A, v1: Vec3A, v2: Vec3A) -> f32 {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let p = direction.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1.0e-12 {
        return f32::MAX;
    }
    let s = origin - v0;
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = direction.dot(q) / det;
    let t = e2.dot(q) / det;
    if u < 0.0 || v < 0.0 || u + v > 1.0 || t < 0.0 {
        f32::MAX
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(axis: usize, v: f32) -> Vec3A {
        let mut a = Vec3A::ZERO;
        a[axis] = v;
        a
    }

    #[test]
    fn ray_vs_box_from_inside_outside_and_angled() {
        let (min, max) = (Vec3A::splat(-1.0), Vec3A::ONE);
        let f = |o: Vec3A, d: Vec3A| ray_aabox(o, &RayInvDirection::new(d), min, max);
        for a in 0..3 {
            // From the center, either way: entry is behind the origin.
            assert!((f(Vec3A::ZERO, axis(a, 1.0)) - -1.0).abs() <= 1.0e-6);
            assert!((f(Vec3A::ZERO, axis(a, -1.0)) - -1.0).abs() <= 1.0e-6);
            // From outside towards / away from the box.
            assert!((f(axis(a, 1.1), axis(a, -1.0)) - 0.1).abs() <= 1.0e-6);
            assert_eq!(f(axis(a, 1.1), axis(a, 1.0)), f32::MAX);
            assert!((f(axis(a, -1.1), axis(a, 1.0)) - 0.1).abs() <= 1.0e-6);
            assert_eq!(f(axis(a, -1.1), axis(a, -1.0)), f32::MAX);
        }

        let expected_hit = Vec3A::Y;
        let expected_fraction = 0.123;
        let direction = Vec3A::new(4.0, -4.0, 0.0);
        let origin = expected_hit - expected_fraction * direction;
        assert!((f(origin, direction) - expected_fraction).abs() <= 1.0e-6);
    }

    #[test]
    fn ray_vs_sphere_capsule_cylinder_and_triangle() {
        assert_eq!(
            ray_sphere(Vec3A::new(-3.0, 0.0, 0.0), Vec3A::X, Vec3A::ZERO, 1.0),
            2.0
        );
        assert_eq!(ray_sphere(Vec3A::ZERO, Vec3A::X, Vec3A::ZERO, 1.0), 0.0);
        assert_eq!(
            ray_sphere(Vec3A::new(-3.0, 2.0, 0.0), Vec3A::X, Vec3A::ZERO, 1.0),
            f32::MAX
        );

        assert_eq!(
            ray_capsule(Vec3A::new(0.0, 5.0, 0.0), -Vec3A::Y, 2.0, 1.0),
            2.0
        );
        assert_eq!(
            ray_capsule(Vec3A::new(-3.0, 1.0, 0.0), Vec3A::X, 2.0, 1.0),
            2.0
        );

        assert_eq!(
            ray_cylinder(Vec3A::new(0.0, 5.0, 0.0), -Vec3A::Y, 2.0, 1.0),
            3.0
        );
        assert_eq!(
            ray_cylinder(Vec3A::new(-3.0, 1.0, 0.0), Vec3A::X, 2.0, 1.0),
            2.0
        );
        assert_eq!(
            ray_cylinder(Vec3A::new(-3.0, 2.5, 0.0), Vec3A::X, 2.0, 1.0),
            f32::MAX
        );

        let (v0, v1, v2) = (Vec3A::ZERO, Vec3A::X, Vec3A::Z);
        assert_eq!(
            ray_triangle(Vec3A::new(0.2, 1.0, 0.2), -Vec3A::Y, v0, v1, v2),
            1.0
        );
        assert_eq!(
            ray_triangle(Vec3A::new(0.2, -1.0, 0.2), Vec3A::Y, v0, v1, v2),
            1.0
        );
        assert_eq!(
            ray_triangle(Vec3A::new(0.8, 1.0, 0.8), -Vec3A::Y, v0, v1, v2),
            f32::MAX
        );
    }
}
