//! GJK closest point / intersection / ray cast (van den Bergen, "A Fast and Robust GJK
//! Implementation for Collision Detection of Convex Objects" and "Ray Casting against General
//! Convex Objects with Application to Continuous Collision Detection").

use crate::debug::{CastShadow, Color, CullMode, DrawMode, GeometryRef, StateDrawer};
use crate::geometry::closest_point::{
    barycentric_line, barycentric_triangle, closest_point_on_line, closest_point_on_tetrahedron,
    closest_point_on_triangle,
};
use crate::geometry::{ConvexObject, MinkowskiDifference, TransformedConvexObject};
use crate::math::{Affine3A, RVec3, Real, Vec3A, to_rvec3, to_vec3a};

/// GJK state. Reuse one instance per query; it keeps the simplex of the last run.
#[derive(Clone, Debug, Default)]
pub struct GjkClosestPoint {
    /// Support points on A - B.
    y: [Vec3A; 4],
    /// Support points on A.
    p: [Vec3A; 4],
    /// Support points on B.
    q: [Vec3A; 4],
    num_points: usize,
}

impl GjkClosestPoint {
    /// Closest point of the simplex `y` to the origin, if it is closer than `prev_v_len_sq`.
    /// Returns `(v, |v|^2, set)` where bit i of `set` keeps `y[i]`. With `LAST_POINT_IN_FEATURE`
    /// the last added point is assumed to be part of the closest feature.
    fn get_closest<const LAST_POINT_IN_FEATURE: bool>(
        &self,
        prev_v_len_sq: f32,
    ) -> Option<(Vec3A, f32, u32)> {
        let y = &self.y;
        let (v, set) = match self.num_points {
            1 => (y[0], 0b0001),
            2 => closest_point_on_line(y[0], y[1]),
            3 => closest_point_on_triangle::<LAST_POINT_IN_FEATURE>(y[0], y[1], y[2]),
            4 => closest_point_on_tetrahedron::<LAST_POINT_IN_FEATURE>(y[0], y[1], y[2], y[3]),
            _ => unreachable!("simplex has 1 to 4 points"),
        };
        let v_len_sq = v.length_squared();
        // A NaN length fails this comparison, which is what we want.
        (v_len_sq < prev_v_len_sq).then_some((v, v_len_sq, set))
    }

    fn max_y_length_sq(&self) -> f32 {
        self.y[..self.num_points]
            .iter()
            .map(|y| y.length_squared())
            .fold(f32::MIN, f32::max)
    }

    /// Keeps only the points in `set` for the selected arrays.
    fn update_point_set(&mut self, set: u32, y: bool, p: bool, q: bool) {
        let mut n = 0;
        for i in 0..self.num_points {
            if set & (1 << i) != 0 {
                if y {
                    self.y[n] = self.y[i];
                }
                if p {
                    self.p[n] = self.p[i];
                }
                if q {
                    self.q[n] = self.q[i];
                }
                n += 1;
            }
        }
        self.num_points = n;
    }

    fn calculate_point_a_and_b(&self) -> (Vec3A, Vec3A) {
        let (y, p, q) = (&self.y, &self.p, &self.q);
        match self.num_points {
            1 => (p[0], q[0]),
            2 => {
                let (u, v, _) = barycentric_line(y[0], y[1]);
                (u * p[0] + v * p[1], u * q[0] + v * q[1])
            }
            3 => {
                let (u, v, w, _) = barycentric_triangle(y[0], y[1], y[2]);
                (
                    u * p[0] + v * p[1] + w * p[2],
                    u * q[0] + v * q[1] + w * q[2],
                )
            }
            // The origin is inside the tetrahedron: the points are meaningless.
            _ => (Vec3A::ZERO, Vec3A::ZERO),
        }
    }

    /// True when `a` and `b` are within `tolerance` of each other. `v` is the initial separating
    /// axis guess (zero if unknown); on a miss it holds a separating axis from A to B, on a hit zero.
    pub fn intersects<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        a: &A,
        b: &B,
        tolerance: f32,
        v: &mut Vec3A,
    ) -> bool {
        let tolerance_sq = tolerance * tolerance;
        self.num_points = 0;
        let mut prev_v_len_sq = f32::MAX;

        loop {
            let w = a.support(*v) - b.support(-*v);

            // Support point behind v: v separates A and B.
            if v.dot(w) < 0.0 {
                return false;
            }

            self.y[self.num_points] = w;
            self.num_points += 1;

            let Some((new_v, v_len_sq, set)) = self.get_closest::<true>(prev_v_len_sq) else {
                return false;
            };
            *v = new_v;

            // Origin inside the tetrahedron, at zero distance, or below machine precision: collision.
            if set == 0xf
                || v_len_sq <= tolerance_sq
                || v_len_sq <= f32::EPSILON * self.max_y_length_sq()
            {
                *v = Vec3A::ZERO;
                return true;
            }

            // Next axis is -v; must happen before the convergence exit since that axis separates.
            *v = -*v;

            debug_assert!(prev_v_len_sq >= v_len_sq);
            if prev_v_len_sq - v_len_sq <= f32::EPSILON * prev_v_len_sq {
                return false;
            }
            prev_v_len_sq = v_len_sq;

            self.update_point_set(set, true, false, false);
        }
    }

    /// Squared distance between `a` and `b`, or `f32::MAX` when further apart than `sqrt(max_dist_sq)`.
    ///
    /// `v` is the initial separating axis guess (any non-zero vector). On return it is zero for
    /// overlapping objects, otherwise the separating axis from A to B (its squared length is the
    /// distance unless the result is `f32::MAX`). `point_a`/`point_b` receive the closest points
    /// when the result is finite and non-zero.
    #[allow(clippy::too_many_arguments)]
    pub fn closest_points<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        a: &A,
        b: &B,
        tolerance: f32,
        max_dist_sq: f32,
        v: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
    ) -> f32 {
        self.closest_points_impl(a, b, tolerance, max_dist_sq, v, point_a, point_b, None)
    }

    /// [`closest_points`](Self::closest_points) that also draws its states: per iteration at
    /// `draw.offset` the Minkowski difference (yellow), the simplex (red), the closest point of
    /// the previous simplex (orange), the direction probed next (cyan) and the support point
    /// found (green); at the end the closest points on A (green) and B (purple). Each state
    /// moves `draw.offset` right past it.
    #[allow(clippy::too_many_arguments)]
    pub fn closest_points_drawn<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        a: &A,
        b: &B,
        tolerance: f32,
        max_dist_sq: f32,
        v: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        draw: &mut StateDrawer,
    ) -> f32 {
        self.closest_points_impl(
            a,
            b,
            tolerance,
            max_dist_sq,
            v,
            point_a,
            point_b,
            Some(draw),
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn closest_points_impl<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        a: &A,
        b: &B,
        tolerance: f32,
        max_dist_sq: f32,
        v: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        mut draw: Option<&mut StateDrawer>,
    ) -> f32 {
        let tolerance_sq = tolerance * tolerance;
        self.num_points = 0;
        let mut v_len_sq = v.length_squared();
        let mut prev_v_len_sq = f32::MAX;
        let geometry = draw.as_deref_mut().map(|d| {
            *self = Self::default();
            d.renderer
                .create_triangle_geometry_for_convex(&|dir| a.support(dir) - b.support(-dir))
        });

        loop {
            let p = a.support(*v);
            let q = b.support(-*v);
            let w = p - q;
            let dot = v.dot(w);
            if let (Some(d), Some(g)) = (draw.as_deref_mut(), &geometry) {
                let o = d.offset;
                d.renderer
                    .draw_arrow(o, o - to_rvec3(*v), Color::ORANGE, 0.05);
                d.renderer
                    .draw_arrow(o, o + to_rvec3(*v), Color::CYAN, 0.05);
                d.renderer
                    .draw_arrow(o, o + to_rvec3(w), Color::GREEN, 0.05);
                d.renderer.draw_marker(o + to_rvec3(w), Color::GREEN, 1.0);
                self.draw_state(d, g);
            }

            // Separated by more than the max distance.
            if dot < 0.0 && dot * dot > v_len_sq * max_dist_sq {
                return f32::MAX;
            }

            let n = self.num_points;
            self.y[n] = w;
            self.p[n] = p;
            self.q[n] = q;
            self.num_points += 1;

            let Some((new_v, new_len_sq, set)) = self.get_closest::<true>(prev_v_len_sq) else {
                // Undo adding the last point.
                self.num_points -= 1;
                break;
            };
            *v = new_v;
            v_len_sq = new_len_sq;

            if set == 0xf {
                *v = Vec3A::ZERO;
                v_len_sq = 0.0;
                break;
            }

            self.update_point_set(set, true, true, true);

            if v_len_sq <= tolerance_sq || v_len_sq <= f32::EPSILON * self.max_y_length_sq() {
                *v = Vec3A::ZERO;
                v_len_sq = 0.0;
                break;
            }

            *v = -*v;

            debug_assert!(prev_v_len_sq >= v_len_sq);
            if prev_v_len_sq - v_len_sq <= f32::EPSILON * prev_v_len_sq {
                break;
            }
            prev_v_len_sq = v_len_sq;
        }

        (*point_a, *point_b) = self.calculate_point_a_and_b();
        if let (Some(d), Some(g)) = (draw, &geometry) {
            let o = d.offset;
            d.renderer
                .draw_arrow(o, o - to_rvec3(*v), Color::ORANGE, 0.05);
            d.renderer
                .draw_marker(o + to_rvec3(*point_a), Color::GREEN, 1.0);
            d.renderer
                .draw_marker(o + to_rvec3(*point_b), Color::PURPLE, 1.0);
            self.draw_state(d, g);
        }
        v_len_sq
    }

    /// The axes at the offset, the Minkowski difference and the simplex, then moves on.
    fn draw_state(&self, d: &mut StateDrawer, geometry: &GeometryRef) {
        let origin = Affine3A::from_translation(to_vec3a(d.offset).into());
        d.renderer.draw_coordinate_system(&origin, 1.0);
        d.renderer.draw_geometry_placed(
            &origin,
            Color::YELLOW,
            geometry,
            CullMode::CullBackFace,
            CastShadow::On,
            DrawMode::Solid,
        );
        let y: Vec<RVec3> = self.y[..self.num_points]
            .iter()
            .map(|&y| d.offset + to_rvec3(y))
            .collect();
        for i in 0..y.len() {
            d.renderer.draw_marker(y[i], Color::RED, 1.0);
            for j in i + 1..y.len() {
                d.renderer.draw_line(y[i], y[j], Color::RED);
                for k in j + 1..y.len() {
                    // Facing the origin.
                    let center = (y[i] + y[j] + y[k]) / 3.0;
                    let normal = (y[j] - y[i]).cross(y[k] - y[i]);
                    let (b, c) = if normal.dot(center) < 0.0 {
                        (y[j], y[k])
                    } else {
                        (y[k], y[j])
                    };
                    d.renderer
                        .draw_triangle(y[i], b, c, Color::LIGHT_GREY, CastShadow::Off);
                }
            }
        }
        let size = geometry.bounds.max.x - geometry.bounds.min.x;
        d.offset.x += (size + 2.0) as Real;
    }

    /// The simplex `(y, p, q)` left by the last `closest_points` run; contains the origin when it returned 0.
    pub fn closest_points_simplex(&self) -> (&[Vec3A], &[Vec3A], &[Vec3A]) {
        let n = self.num_points;
        (&self.y[..n], &self.p[..n], &self.q[..n])
    }

    /// Casts `origin + lambda * direction` for lambda in `[0, *lambda)` against `a`. On a hit
    /// returns true and lowers `lambda`; a ray starting inside hits at 0.
    pub fn cast_ray<A: ConvexObject + ?Sized>(
        &mut self,
        origin: Vec3A,
        direction: Vec3A,
        tolerance: f32,
        a: &A,
        lambda_io: &mut f32,
    ) -> bool {
        let tolerance_sq = tolerance * tolerance;
        self.num_points = 0;

        let mut lambda = 0.0f32;
        let mut x = origin;
        let mut v = x - a.support(Vec3A::ZERO);
        let mut v_len_sq = f32::MAX;
        let mut allow_restart = false;

        loop {
            let p = a.support(v);
            let w = x - p;

            let v_dot_w = v.dot(w);
            if v_dot_w > 0.0 {
                // Ray and normal point the same way: we passed A.
                let v_dot_r = v.dot(direction);
                // Epsilon instead of 0 keeps the division below finite.
                if v_dot_r >= -1.0e-18 {
                    return false;
                }

                let old_lambda = lambda;
                lambda -= v_dot_w / v_dot_r;

                // No progress possible: assume a hit.
                if old_lambda == lambda {
                    break;
                }
                if lambda >= *lambda_io {
                    return false;
                }

                x = origin + lambda * direction;
                v_len_sq = f32::MAX;
                // The simplex was built for the old x; allow one rebuild to shed round off.
                allow_restart = true;
            }

            self.p[self.num_points] = p;
            self.num_points += 1;
            for i in 0..self.num_points {
                self.y[i] = x - self.p[i];
            }

            match self.get_closest::<false>(v_len_sq) {
                None => {
                    // After one restart we are close enough to call it a hit.
                    if !allow_restart {
                        break;
                    }
                    allow_restart = false;
                    self.p[0] = p;
                    self.num_points = 1;
                    v = x - p;
                    v_len_sq = f32::MAX;
                    continue;
                }
                Some((new_v, new_len_sq, set)) => {
                    v = new_v;
                    v_len_sq = new_len_sq;
                    if set == 0xf {
                        debug_assert!(v_len_sq == 0.0);
                        break;
                    }
                    // y is recomputed from x each iteration, only p is kept.
                    self.update_point_set(set, false, true, false);
                    if v_len_sq <= tolerance_sq {
                        break;
                    }
                }
            }
        }

        *lambda_io = lambda;
        true
    }

    /// Sweeps `a` placed at `start` along `direction` (lambda in `[0, *lambda)`) against `b`.
    pub fn cast_shape<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        start: &Affine3A,
        direction: Vec3A,
        tolerance: f32,
        a: &A,
        b: &B,
        lambda: &mut f32,
    ) -> bool {
        let transformed_a = TransformedConvexObject::new(*start, a);
        // A moves, so cast against B - A.
        let difference = MinkowskiDifference::new(b, &transformed_a);
        self.cast_ray(Vec3A::ZERO, direction, tolerance, &difference, lambda)
    }

    /// Sweeps `a` (shrunk, with `convex_radius_a`) placed at `start` along `direction` against `b`
    /// (shrunk, with `convex_radius_b`). On a hit lowers `lambda` and writes the contact points and
    /// a separating axis from A to B (its length is the separation without convex radii; near
    /// zero means the direction may be inaccurate because they overlap at lambda 0).
    #[allow(clippy::too_many_arguments)]
    pub fn cast_shape_with_radius<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        start: &Affine3A,
        direction: Vec3A,
        tolerance: f32,
        a: &A,
        b: &B,
        convex_radius_a: f32,
        convex_radius_b: f32,
        lambda_io: &mut f32,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        separating_axis: &mut Vec3A,
    ) -> bool {
        let mut tolerance_sq = tolerance * tolerance;
        let sum_convex_radius = convex_radius_a + convex_radius_b;
        let transformed_a = TransformedConvexObject::new(*start, a);

        self.num_points = 0;
        let mut lambda = 0.0f32;
        // A is already placed, so the cast starts at zero.
        let mut x = Vec3A::ZERO;
        let mut v = -b.support(Vec3A::ZERO) + transformed_a.support(Vec3A::ZERO);
        let mut v_len_sq = f32::MAX;
        let mut allow_restart = false;
        // Not known to be separating yet.
        let mut prev_v = Vec3A::ZERO;

        loop {
            // Keep A and B support points apart so contact points can be computed at the end.
            let p = transformed_a.support(-v);
            let q = b.support(v);
            let w = x - (q - p);

            // The radii are left out of p and q to get a good separating axis; account for them here.
            let v_dot_w = v.dot(w) - sum_convex_radius * v.length();
            if v_dot_w > 0.0 {
                let v_dot_r = v.dot(direction);
                if v_dot_r >= -1.0e-18 {
                    return false;
                }

                let old_lambda = lambda;
                lambda -= v_dot_w / v_dot_r;
                if old_lambda == lambda {
                    break;
                }
                if lambda >= *lambda_io {
                    return false;
                }

                x = lambda * direction;
                v_len_sq = f32::MAX;
                // We moved, so A and B don't overlap at 0: stop as soon as they are the radii apart.
                tolerance_sq = (tolerance + sum_convex_radius).powi(2);
                allow_restart = true;
            }

            let n = self.num_points;
            self.p[n] = p;
            self.q[n] = q;
            self.num_points += 1;
            for i in 0..self.num_points {
                self.y[i] = x - (self.q[i] - self.p[i]);
            }

            match self.get_closest::<false>(v_len_sq) {
                None => {
                    if !allow_restart {
                        // The last point did not improve the simplex; compute contacts from the previous one.
                        self.num_points -= 1;
                        break;
                    }
                    allow_restart = false;
                    self.p[0] = p;
                    self.q[0] = q;
                    self.num_points = 1;
                    v = x - q;
                    v_len_sq = f32::MAX;
                    continue;
                }
                Some((new_v, new_len_sq, set)) => {
                    v = new_v;
                    v_len_sq = new_len_sq;
                    if set == 0xf {
                        debug_assert!(v_len_sq == 0.0);
                        break;
                    }
                    self.update_point_set(set, false, true, true);
                    if v_len_sq <= tolerance_sq {
                        break;
                    }
                    prev_v = v;
                }
            }
        }

        for i in 0..self.num_points {
            self.y[i] = x - (self.q[i] - self.p[i]);
        }

        let normalized_v = v.normalize_or(Vec3A::ZERO);
        let radius_a = convex_radius_a * normalized_v;
        let radius_b = convex_radius_b * normalized_v;

        // A and B coincide when lambda > 0; then only B is computed as it has fewer terms.
        let (y, p, q) = (&self.y, &self.p, &self.q);
        match self.num_points {
            1 => {
                *point_b = q[0] + radius_b;
                *point_a = if lambda > 0.0 {
                    *point_b
                } else {
                    p[0] - radius_a
                };
            }
            2 => {
                let (bu, bv, _) = barycentric_line(y[0], y[1]);
                *point_b = bu * q[0] + bv * q[1] + radius_b;
                *point_a = if lambda > 0.0 {
                    *point_b
                } else {
                    bu * p[0] + bv * p[1] - radius_a
                };
            }
            _ => {
                // With a full simplex the contact point is taken from the first 3 points.
                let (bu, bv, bw, _) = barycentric_triangle(y[0], y[1], y[2]);
                *point_b = bu * q[0] + bv * q[1] + bw * q[2] + radius_b;
                *point_a = if lambda > 0.0 {
                    *point_b
                } else {
                    bu * p[0] + bv * p[1] + bw * p[2] - radius_a
                };
            }
        }

        // Without convex radius v is tiny, so the previous v is the better approximation.
        *separating_axis = if sum_convex_radius > 0.0 { -v } else { -prev_v };

        *lambda_io = lambda;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::ray::{
        RayInvDirection, ray_aabox, ray_capsule, ray_cylinder, ray_sphere, ray_triangle,
    };
    use crate::geometry::{AABox, Sphere, TriangleConvexSupport};
    use crate::math::LARGE_FLOAT;
    use crate::shape::ShapeSupport;
    use crate::test_util::{TestRandom, assert_approx, assert_vec_approx};

    #[test]
    fn spheres_intersect_and_report_closest_points() {
        let mut gjk = GjkClosestPoint::default();
        let s1 = Sphere::new(Vec3A::ZERO, 1.0);
        let c2 = Vec3A::splat(10.0);
        let s2 = Sphere::new(c2, 1.0);
        // Exactly 2 away from s1: touching.
        let l = 2.0 / 3.0f32.sqrt();
        let s3 = Sphere::new(Vec3A::splat(l), 1.0);

        let mut v = Vec3A::ZERO;
        assert!(!gjk.intersects(&s1, &s2, 1.0e-4, &mut v));
        let mut v = Vec3A::ZERO;
        assert!(gjk.intersects(&s1, &s3, 1.0e-4, &mut v));

        let (mut pa, mut pb, mut v) = (Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO);
        let d = gjk
            .closest_points(&s1, &s2, 1.0e-4, LARGE_FLOAT, &mut v, &mut pa, &mut pb)
            .sqrt();
        assert_approx(c2.length() - 2.0, d, 1.0e-4);
        assert_vec_approx(c2.normalize(), pa, 1.0e-4);
        assert_vec_approx(c2 - c2.normalize(), pb, 1.0e-4);

        let (mut pa, mut pb, mut v) = (Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO);
        let d = gjk
            .closest_points(&s1, &s3, 1.0e-4, LARGE_FLOAT, &mut v, &mut pa, &mut pb)
            .sqrt();
        assert_approx(0.0, d, 1.0e-4);
        assert_vec_approx(c2.normalize(), pa, 1.0e-4);
        assert_vec_approx(c2.normalize(), pb, 1.0e-4);
    }

    /// Runs GJK on 10000 random pairs, checks each result against `reference` and that the hit rate is representative.
    fn check_random_intersections<A: ConvexObject, B: ConvexObject>(
        create_a: impl Fn(&mut TestRandom) -> A,
        create_b: impl Fn(&mut TestRandom) -> B,
        reference: impl Fn(&A, &B, bool, f32) -> bool,
    ) {
        let mut random = TestRandom::new(12345);
        let mut gjk = GjkClosestPoint::default();
        let count = 10000;
        let mut hits = 0;
        for _ in 0..count {
            let a = create_a(&mut random);
            let b = create_b(&mut random);
            let mut v = Vec3A::ZERO;
            let tolerance = 1.0e-4;
            let result = gjk.intersects(&a, &b, tolerance, &mut v);
            // Allow a bit more tolerance for floating point imprecision.
            assert!(reference(&a, &b, result, 2.0 * tolerance));
            if result {
                hits += 1;
            }
        }
        let hit_rate = 100.0 * hits as f32 / count as f32;
        assert!(hit_rate > 30.0 && hit_rate < 70.0, "hit rate {hit_rate}");
    }

    fn random_point(r: &mut TestRandom) -> Vec3A {
        Vec3A::new(r.range(-2.0, 2.0), r.range(-2.0, 2.0), r.range(-2.0, 2.0))
    }

    fn random_sphere(r: &mut TestRandom) -> Sphere {
        let c = random_point(r);
        Sphere::new(c, r.range(0.5, 2.0))
    }

    #[test]
    fn sphere_vs_sphere_intersection_matches_analytic_overlap() {
        check_random_intersections(random_sphere, random_sphere, |a, b, hit, tolerance| {
            a.overlaps(b) == hit || Sphere::new(a.center, a.radius + tolerance).overlaps(b) == hit
        });
    }

    #[test]
    fn sphere_vs_box_intersection_matches_analytic_overlap() {
        let random_box = |r: &mut TestRandom| {
            let p1 = random_point(r);
            let p2 = random_point(r);
            AABox::from_two_points(p1, p2)
        };
        check_random_intersections(random_sphere, random_box, |a, b, hit, tolerance| {
            a.overlaps_box(b) == hit
                || Sphere::new(a.center, a.radius + tolerance).overlaps_box(b) == hit
        });
    }

    /// Casts 1000 random rays with GJK and compares with an analytic (infinite) ray test.
    fn check_rays<A: ConvexObject + ?Sized>(a: &A, reference: impl Fn(Vec3A, Vec3A) -> f32) {
        let mut random = TestRandom::new(12345);
        for _ in 0..1000 {
            let from = random_point(&mut random);
            let to = random_point(&mut random);
            let direction = to - from;

            let mut fraction1 = 1.0 + f32::EPSILON;
            let mut gjk = GjkClosestPoint::default();
            if !gjk.cast_ray(from, direction, 1.0e-4, a, &mut fraction1) {
                fraction1 = f32::MAX;
            }

            // The reference uses infinite rays: beyond 1 is a miss.
            let mut fraction2 = reference(from, direction);
            if fraction2 > 1.0 {
                fraction2 = f32::MAX;
            }
            assert_approx(fraction1, fraction2, 0.01);
        }
    }

    #[test]
    fn ray_cast_matches_analytic_sphere() {
        let sphere = Sphere::new(Vec3A::new(0.1, 0.2, 0.3), 1.1);
        check_rays(&sphere, |o, d| {
            ray_sphere(o, d, sphere.center, sphere.radius)
        });
    }

    #[test]
    fn ray_cast_matches_analytic_sphere_shape_support() {
        let support = ShapeSupport::Sphere { radius: 1.1 };
        check_rays(&support, |o, d| ray_sphere(o, d, Vec3A::ZERO, 1.1));
    }

    #[test]
    fn ray_cast_matches_analytic_box() {
        let b = AABox::new(Vec3A::new(-0.9, -1.0, -1.1), Vec3A::new(0.8, 0.9, 1.0));
        check_rays(&b, |o, d| {
            ray_aabox(o, &RayInvDirection::new(d), b.min, b.max).max(0.0)
        });
    }

    #[test]
    fn ray_cast_matches_analytic_box_shape_support() {
        let half_extent = Vec3A::new(0.9, 1.0, 1.1);
        let support = ShapeSupport::Box {
            half_extent,
            convex_radius: 0.0,
        };
        check_rays(&support, |o, d| {
            ray_aabox(o, &RayInvDirection::new(d), -half_extent, half_extent).max(0.0)
        });
    }

    #[test]
    fn ray_cast_matches_analytic_capsule_shape_support() {
        let support = ShapeSupport::Capsule {
            half_height: 1.1,
            radius: 0.6,
        };
        check_rays(&support, |o, d| ray_capsule(o, d, 1.1, 0.6));
    }

    #[test]
    fn ray_cast_matches_analytic_cylinder_shape_support() {
        let support = ShapeSupport::Cylinder {
            half_height: 1.5,
            radius: 0.6,
            convex_radius: 0.0,
        };
        check_rays(&support, |o, d| ray_cylinder(o, d, 1.5, 0.6));
    }

    #[test]
    fn ray_cast_matches_analytic_triangle() {
        let t = TriangleConvexSupport::new(
            Vec3A::new(0.1, 0.9, 0.3),
            Vec3A::new(-0.9, -0.5, 0.2),
            Vec3A::new(0.7, -0.3, -0.1),
        );
        check_rays(&t, |o, d| ray_triangle(o, d, t.v1, t.v2, t.v3));
    }
}
