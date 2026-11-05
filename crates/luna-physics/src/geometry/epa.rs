//! Expanding Polytope Algorithm for penetration depth (van den Bergen, "Proximity Queries and
//! Penetration Depth Computation on 3D Game Objects"). Instead of splitting triangles at edges it
//! rebuilds the hull around each new support point, which avoids long slivers.

use crate::debug::{Color, StateDrawer};
use crate::geometry::epa_convex_hull_builder::{
    EpaConvexHullBuilder, EpaDraw, MAX_POINTS, NewTriangles, Points, TriangleId,
};
use crate::geometry::{AddConvexRadius, ConvexObject, GjkClosestPoint, TransformedConvexObject};
use crate::math::{Affine3A, Quat, Vec3A, is_near_zero, normalized_perpendicular};

/// Give up including the origin in the hull after this many points.
const MAX_POINTS_TO_INCLUDE_ORIGIN_IN_HULL: usize = 32;

/// Outcome of the GJK step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpaStatus {
    /// The objects are apart; the points are invalid.
    NotColliding,
    /// The objects overlap within their convex radii; the points are valid.
    Colliding,
    /// The cores overlap: run the EPA step for the penetration depth.
    Indeterminate,
}

/// Support points of A - B with the points on A and B that produced them.
struct SupportPoints {
    y: Points,
    p: [Vec3A; MAX_POINTS],
    q: [Vec3A; MAX_POINTS],
}

impl SupportPoints {
    fn add<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        a: &A,
        b: &B,
        direction: Vec3A,
    ) -> (Vec3A, usize) {
        let p = a.support(direction);
        let q = b.support(-direction);
        let w = p - q;
        let index = self.y.len();
        self.y.push(w);
        self.p[index] = p;
        self.q[index] = q;
        (w, index)
    }
}

/// Penetration depth between convex objects (GJK on the shrunk shapes, EPA when the cores overlap).
#[derive(Clone, Debug, Default)]
pub struct EpaPenetrationDepth {
    gjk: GjkClosestPoint,
    gjk_tolerance: f32,
}

impl EpaPenetrationDepth {
    /// GJK step on the objects without convex radius.
    ///
    /// `v`: pass the previous result or (1, 0, 0) (never zero); on return the direction to move B
    /// out of collision (magnitude meaningless). `|point_b - point_a|` is the penetration.
    #[allow(clippy::too_many_arguments)]
    pub fn penetration_depth_step_gjk<AE: ConvexObject + ?Sized, BE: ConvexObject + ?Sized>(
        &mut self,
        a_excluding_radius: &AE,
        convex_radius_a: f32,
        b_excluding_radius: &BE,
        convex_radius_b: f32,
        tolerance: f32,
        v: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
    ) -> EpaStatus {
        self.gjk_tolerance = tolerance;
        // A zero v would yield points inside the Minkowski sum. Often caused by degenerate mesh triangles.
        debug_assert!(!is_near_zero(*v, 1.0e-12));

        let combined_radius = convex_radius_a + convex_radius_b;
        let combined_radius_sq = combined_radius * combined_radius;
        let dist_sq = self.gjk.closest_points(
            a_excluding_radius,
            b_excluding_radius,
            tolerance,
            combined_radius_sq,
            v,
            point_a,
            point_b,
        );
        if dist_sq > combined_radius_sq {
            return EpaStatus::NotColliding;
        }
        if dist_sq > 0.0 {
            // Touching within the radii: move the points out by the radii (|v|^2 == dist_sq here).
            let v_len = dist_sq.sqrt();
            *point_a += *v * (convex_radius_a / v_len);
            *point_b -= *v * (convex_radius_b / v_len);
            return EpaStatus::Colliding;
        }
        EpaStatus::Indeterminate
    }

    /// EPA step on the objects including convex radius, continuing from the simplex of the last
    /// GJK step. `tolerance` (>= f32::EPSILON) stops iterating when the squared distance changes
    /// by less than `tolerance * depth^2`. Returns false when no penetration could be found.
    pub fn penetration_depth_step_epa<AI: ConvexObject + ?Sized, BI: ConvexObject + ?Sized>(
        &mut self,
        a: &AI,
        b: &BI,
        tolerance: f32,
        v_out: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
    ) -> bool {
        self.penetration_depth_step_epa_impl(a, b, tolerance, v_out, point_a, point_b, None)
    }

    /// [`penetration_depth_step_epa`](Self::penetration_depth_step_epa) that also draws the
    /// hull it builds, step by step, at 10 times the drawer's offset: the triangles colored by
    /// the step that made them, the horizon of every point added (yellow), the Minkowski
    /// difference (yellow), the support points added while growing the hull around the origin
    /// (red) and after (purple), labels for the stages and the closest triangle (white).
    #[allow(clippy::too_many_arguments)]
    pub fn penetration_depth_step_epa_drawn<
        AI: ConvexObject + ?Sized,
        BI: ConvexObject + ?Sized,
    >(
        &mut self,
        a: &AI,
        b: &BI,
        tolerance: f32,
        v_out: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        draw: &mut StateDrawer,
    ) -> bool {
        let mut draw = EpaDraw {
            drawer: draw,
            iteration: 0,
        };
        self.penetration_depth_step_epa_impl(
            a,
            b,
            tolerance,
            v_out,
            point_a,
            point_b,
            Some(&mut draw),
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn penetration_depth_step_epa_impl<AI: ConvexObject + ?Sized, BI: ConvexObject + ?Sized>(
        &mut self,
        a: &AI,
        b: &BI,
        tolerance: f32,
        v_out: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        mut draw: Option<&mut EpaDraw>,
    ) -> bool {
        debug_assert!(tolerance >= f32::EPSILON);

        let mut sp = SupportPoints {
            y: Points::new(),
            p: [Vec3A::ZERO; MAX_POINTS],
            q: [Vec3A::ZERO; MAX_POINTS],
        };
        {
            let (y, p, q) = self.gjk.closest_points_simplex();
            for i in 0..y.len() {
                sp.y.push(y[i]);
                sp.p[i] = p[i];
                sp.q[i] = q[i];
            }
        }

        // Make sure there are enough points for a hull with volume.
        match sp.y.len() {
            1 => {
                // A single point at the origin is useless: span a tetrahedron around the origin.
                debug_assert!(is_near_zero(
                    sp.y[0],
                    self.gjk_tolerance * self.gjk_tolerance
                ));
                sp.y.pop();
                sp.add(a, b, Vec3A::new(0.0, 1.0, 0.0));
                sp.add(a, b, Vec3A::new(-1.0, -1.0, -1.0));
                sp.add(a, b, Vec3A::new(1.0, -1.0, -1.0));
                sp.add(a, b, Vec3A::new(0.0, -1.0, 1.0));
            }
            2 => {
                // Three directions perpendicular to the segment, 120 degrees apart.
                let axis = (sp.y[1] - sp.y[0]).normalize();
                let rotation = Quat::from_axis_angle(axis.into(), 120.0f32.to_radians());
                let dir1 = normalized_perpendicular(axis);
                let dir2 = rotation * dir1;
                let dir3 = rotation * dir2;
                sp.add(a, b, dir1);
                sp.add(a, b, dir2);
                sp.add(a, b, dir3);
            }
            _ => {}
        }

        // Shapes with non-finite positions or extents leave no simplex to grow a hull from.
        if sp.y.len() < 3 {
            return false;
        }
        let mut hull = EpaConvexHullBuilder::default();
        hull.initialize(0, 1, 2, &sp.y, draw.as_deref_mut());
        for i in 3..sp.y.len() {
            let (t, _) = hull.find_facing_triangle(sp.y[i]);
            if let Some(t) = t {
                let mut new_triangles = NewTriangles::new();
                // Old triangles are already unlinked, so a failure can't be undone. The shapes
                // touch in a point or plane: no penetration.
                if !hull.add_point(
                    t,
                    i,
                    f32::MAX,
                    &sp.y,
                    &mut new_triangles,
                    draw.as_deref_mut(),
                ) {
                    return false;
                }
            }
        }
        if let Some(d) = draw.as_deref_mut() {
            d.label("Complete hull");
            let geometry = d
                .drawer
                .renderer
                .create_triangle_geometry_for_convex(&|dir| a.support(dir) - b.support(-dir));
            d.geometry(&geometry, Color::YELLOW);
            d.label("Ensure origin in hull");
        }

        // Grow the hull until it contains the origin.
        loop {
            let t = hull.peek_closest_triangle_in_queue();

            // Removed triangles stay in the heap until popped.
            if hull.triangle(t).removed {
                hull.pop_closest_triangle_from_queue();
                // Could not include the origin: very little penetration, report none.
                if !hull.has_next_triangle() {
                    return false;
                }
                hull.free_triangle(t);
                continue;
            }

            if hull.triangle(t).closest_len_sq >= 0.0 {
                break;
            }

            if let Some(d) = draw.as_deref_mut() {
                d.label("Next iteration");
            }
            // Pop first: adding points may put a new closest triangle at the front.
            hull.pop_closest_triangle_from_queue();

            let normal = hull.triangle(t).normal;
            let (w, new_index) = sp.add(a, b, normal);
            if let Some(d) = draw.as_deref_mut() {
                d.marker(w, Color::RED, 1.0);
                hull.draw_wire_triangle(d, t, &sp.y, Color::RED);
                hull.draw_state(d, &sp.y);
            }
            let mut new_triangles = NewTriangles::new();
            if !hull.triangle(t).is_facing(w)
                || !hull.add_point(
                    t,
                    new_index,
                    f32::MAX,
                    &sp.y,
                    &mut new_triangles,
                    draw.as_deref_mut(),
                )
            {
                return false;
            }

            debug_assert!(hull.triangle(t).removed);
            hull.free_triangle(t);

            if !hull.has_next_triangle() || sp.y.len() >= MAX_POINTS_TO_INCLUDE_ORIGIN_IN_HULL {
                return false;
            }
        }

        if let Some(d) = draw.as_deref_mut() {
            d.label("Main algorithm");
        }
        let mut closest_dist_sq = f32::MAX;
        let mut last: Option<TriangleId> = None;
        let mut flip_v_sign = false;

        loop {
            let t = hull.pop_closest_triangle_from_queue();

            if hull.triangle(t).removed {
                hull.free_triangle(t);
            } else {
                let tri = *hull.triangle(t);

                // The next triangle is further than the best point found: done.
                if tri.closest_len_sq >= closest_dist_sq {
                    break;
                }

                if let Some(l) = last {
                    hull.free_triangle(l);
                }
                last = Some(t);
                if let Some(d) = draw.as_deref_mut() {
                    d.label("Next iteration");
                }

                // Probing along the normal has the same direction as the closest point but loses less precision.
                let (w, new_index) = sp.add(a, b, tri.normal);
                let dot = tri.normal.dot(w);

                // A separating axis: shrinking and re-inflating by the convex radius made the shape bigger.
                if dot < 0.0 {
                    return false;
                }

                let dist_sq = dot * dot / tri.normal.length_squared();
                if let Some(d) = draw.as_deref_mut() {
                    d.marker(w, Color::PURPLE, 1.0);
                    hull.draw_wire_triangle(d, t, &sp.y, Color::PURPLE);
                    hull.draw_state(d, &sp.y);
                }
                if dist_sq - tri.closest_len_sq < tri.closest_len_sq * tolerance {
                    break;
                }

                closest_dist_sq = closest_dist_sq.min(dist_sq);

                // Numerical precision reached.
                if !tri.is_facing(w) {
                    break;
                }

                let mut new_triangles = NewTriangles::new();
                if !hull.add_point(
                    t,
                    new_index,
                    closest_dist_sq,
                    &sp.y,
                    &mut new_triangles,
                    draw.as_deref_mut(),
                ) {
                    break;
                }

                // Defects in the hull mean we reached numerical precision.
                if new_triangles
                    .iter()
                    .any(|&nt| hull.triangle(nt).is_facing_origin())
                {
                    // The origin may be on the wrong side: flip if the opposite direction penetrates less.
                    let w2 = a.support(-tri.normal) - b.support(tri.normal);
                    let dot2 = -tri.normal.dot(w2);
                    if dot2 < dot {
                        flip_v_sign = true;
                    }
                    break;
                }
            }

            if !(hull.has_next_triangle() && sp.y.len() < MAX_POINTS) {
                break;
            }
        }

        // No triangle means the hull was flat: no penetration.
        let Some(last) = last else {
            return false;
        };
        if let Some(d) = draw {
            d.label("Closest found");
            hull.draw_wire_triangle(d, last, &sp.y, Color::WHITE);
            let t = hull.triangle(last);
            d.arrow(
                t.centroid,
                t.centroid + t.normal.normalize_or_zero(),
                Color::WHITE,
                0.1,
            );
            hull.draw_state(d, &sp.y);
        }
        let last = *hull.triangle(last);

        let mut v = (last.centroid.dot(last.normal) / last.normal.length_squared()) * last.normal;
        // Can't determine a good normal for near zero penetration.
        if is_near_zero(v, 1.0e-12) {
            return false;
        }
        if flip_v_sign {
            v = -v;
        }
        *v_out = v;

        let i = last.edges.map(|e| e.start_idx as usize);
        let (p0, p1, p2) = (sp.p[i[0]], sp.p[i[1]], sp.p[i[2]]);
        let (q0, q1, q2) = (sp.q[i[0]], sp.q[i[1]], sp.q[i[2]]);
        let [l0, l1] = last.lambda;
        if last.lambda_relative_to_0 {
            *point_a = p0 + l0 * (p1 - p0) + l1 * (p2 - p0);
            *point_b = q0 + l0 * (q1 - q0) + l1 * (q2 - q0);
        } else {
            *point_a = p1 + l0 * (p0 - p1) + l1 * (p2 - p1);
            *point_b = q1 + l0 * (q0 - q1) + l1 * (q2 - q1);
        }
        true
    }

    /// GJK step followed by EPA when needed. Initialize `v` as for the GJK step.
    #[allow(clippy::too_many_arguments)]
    pub fn penetration_depth<
        AE: ConvexObject + ?Sized,
        AI: ConvexObject + ?Sized,
        BE: ConvexObject + ?Sized,
        BI: ConvexObject + ?Sized,
    >(
        &mut self,
        a_excluding_radius: &AE,
        a_including_radius: &AI,
        convex_radius_a: f32,
        b_excluding_radius: &BE,
        b_including_radius: &BI,
        convex_radius_b: f32,
        collision_tolerance: f32,
        penetration_tolerance: f32,
        v: &mut Vec3A,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
    ) -> bool {
        match self.penetration_depth_step_gjk(
            a_excluding_radius,
            convex_radius_a,
            b_excluding_radius,
            convex_radius_b,
            collision_tolerance,
            v,
            point_a,
            point_b,
        ) {
            EpaStatus::Colliding => true,
            EpaStatus::NotColliding => false,
            EpaStatus::Indeterminate => self.penetration_depth_step_epa(
                a_including_radius,
                b_including_radius,
                penetration_tolerance,
                v,
                point_a,
                point_b,
            ),
        }
    }

    /// Sweeps `a` (placed at `start`) along `direction` for lambda in `[0, *lambda)` against `b`.
    /// On a hit lowers `lambda` and writes the contact points and `contact_normal` (from A to B,
    /// not normalized; the penetration axis when overlapping at the start). With
    /// `return_deepest_point`, an initial overlap runs EPA to find the deepest point. Outputs are
    /// untouched on a miss.
    #[allow(clippy::too_many_arguments)]
    pub fn cast_shape<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        start: &Affine3A,
        direction: Vec3A,
        collision_tolerance: f32,
        penetration_tolerance: f32,
        a: &A,
        b: &B,
        convex_radius_a: f32,
        convex_radius_b: f32,
        return_deepest_point: bool,
        lambda: &mut f32,
        point_a: &mut Vec3A,
        point_b: &mut Vec3A,
        contact_normal: &mut Vec3A,
    ) -> bool {
        self.gjk_tolerance = collision_tolerance;

        let mut l = *lambda;
        let (mut pa, mut pb, mut normal) = (Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO);
        if !self.gjk.cast_shape_with_radius(
            start,
            direction,
            collision_tolerance,
            a,
            b,
            convex_radius_a,
            convex_radius_b,
            &mut l,
            &mut pa,
            &mut pb,
            &mut normal,
        ) {
            return false;
        }

        let contact_normal_invalid =
            is_near_zero(normal, collision_tolerance * collision_tolerance);
        // Only at lambda 0 can the objects overlap; without convex radius those contact points can't be trusted.
        if return_deepest_point
            && l == 0.0
            && (convex_radius_a + convex_radius_b == 0.0 || contact_normal_invalid)
        {
            let add_a = AddConvexRadius::new(a, convex_radius_a);
            let add_b = AddConvexRadius::new(b, convex_radius_b);
            let transformed_a = TransformedConvexObject::new(*start, &add_a);
            if !self.penetration_depth_step_epa(
                &transformed_a,
                &add_b,
                penetration_tolerance,
                &mut normal,
                &mut pa,
                &mut pb,
            ) {
                // Keep the GJK points and use the cast direction as normal.
                normal = direction;
            }
        } else if contact_normal_invalid {
            normal = direction;
        }

        *lambda = l;
        *point_a = pa;
        *point_b = pb;
        *contact_normal = normal;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{AABox, Sphere};
    use crate::math::acos;
    use crate::test_util::{TestRandom, assert_approx, assert_vec_approx};

    fn angle_between_degrees(v1: Vec3A, v2: Vec3A) -> f32 {
        acos(v1.dot(v2) / (v1.length() * v2.length())).to_degrees()
    }

    /// Box vs sphere through EPA compared with the analytic answer; returns whether EPA found a collision.
    fn collide_box_sphere(m: &Affine3A, b: &AABox, s: &Sphere) -> bool {
        let tb = TransformedConvexObject::new(*m, b);
        let ts = TransformedConvexObject::new(*m, s);

        // No convex radius so EPA is not skipped because the cores don't touch.
        let mut epa = EpaPenetrationDepth::default();
        let (mut v1, mut pa1, mut pb1) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
        let intersect1 = epa.penetration_depth(
            &tb,
            &tb,
            0.0,
            &ts,
            &ts,
            0.0,
            1.0e-2,
            f32::EPSILON,
            &mut v1,
            &mut pa1,
            &mut pb1,
        );

        let pa2 = b.closest_point(s.center);
        let v2 = s.center - pa2;
        let intersect2 = v2.length_squared() <= s.radius * s.radius;

        assert_eq!(intersect1, intersect2);
        if intersect1 {
            let pb2 = s.center - s.radius * v2.normalize_or(Vec3A::ZERO);
            let v2 = m.transform_vector3a(v2);
            let pa2 = m.transform_point3a(pa2);
            let pb2 = m.transform_point3a(pb2);

            assert!(angle_between_degrees(v1, v2) < 0.1);
            assert!((pa2 - pa1).length() < 9.0e-4);
            assert!((pb2 - pb1).length() < 9.0e-4);
        }
        intersect1
    }

    fn collide_boxes_with_spheres(m: &Affine3A) {
        let v = Vec3A::new;
        // Just missing / touching / deep on a face.
        let b = AABox::new(v(-2.0, -3.0, -4.0), v(2.0, 3.0, 4.0));
        assert!(!collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 0.0, 0.0), 1.99)
        ));
        assert!(collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 0.0, 0.0), 2.01)
        ));
        assert!(collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(3.0, 0.0, 0.0), 2.0)
        ));

        // Just missing / penetrating on an edge.
        let b = AABox::new(v(1.0, 1.0, -2.0), v(2.0, 2.0, 2.0));
        assert!(!collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 4.0, 0.0), 8.0f32.sqrt() - 0.01)
        ));
        assert!(collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 4.0, 0.0), 8.0f32.sqrt() + 0.01)
        ));

        // Just missing / penetrating on a vertex.
        let b = AABox::new(v(1.0, 1.0, 1.0), v(2.0, 2.0, 2.0));
        assert!(!collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 4.0, 4.0), 12.0f32.sqrt() - 0.01)
        ));
        assert!(collide_box_sphere(
            m,
            &b,
            &Sphere::new(v(4.0, 4.0, 4.0), 12.0f32.sqrt() + 0.01)
        ));
    }

    #[test]
    fn sphere_vs_box_matches_analytic_penetration() {
        collide_boxes_with_spheres(&Affine3A::IDENTITY);

        let mut random = TestRandom::new(5489);
        for _ in 0..10 {
            let rotation = random.rotation();
            let translation = random.unit_vector();
            collide_boxes_with_spheres(&Affine3A::from_rotation_translation(
                rotation,
                translation.into(),
            ));
        }
    }

    #[test]
    fn exactly_overlapping_spheres_give_approximate_penetration() {
        // Worst case: the Minkowski difference is a sphere, EPA runs out of triangles.
        let sphere = Sphere::new(Vec3A::new(1.0, 2.0, 3.0), 2.0);
        let mut epa = EpaPenetrationDepth::default();
        let (mut v, mut pa, mut pb) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
        assert!(epa.penetration_depth(
            &sphere,
            &sphere,
            0.0,
            &sphere,
            &sphere,
            0.0,
            1.0e-4,
            f32::EPSILON,
            &mut v,
            &mut pa,
            &mut pb
        ));
        assert!(((pa - sphere.center).length() - sphere.radius).abs() < 0.07);
        assert!(((pb - sphere.center).length() - sphere.radius).abs() < 0.07);
        assert!(((pa - pb).length() - 2.0 * sphere.radius).abs() < 0.14);
        assert!(angle_between_degrees(v, pa - pb) < 0.02);
    }

    #[test]
    fn nearly_overlapping_spheres_give_accurate_penetration() {
        let s1 = Sphere::new(Vec3A::new(1.0, 2.0, 3.0), 2.0);
        let s2 = Sphere::new(Vec3A::new(1.1, 2.0, 3.0), 1.8);
        let mut epa = EpaPenetrationDepth::default();
        let (mut v, mut pa, mut pb) = (Vec3A::X, Vec3A::ZERO, Vec3A::ZERO);
        assert!(epa.penetration_depth(
            &s1,
            &s1,
            0.0,
            &s2,
            &s2,
            0.0,
            1.0e-4,
            f32::EPSILON,
            &mut v,
            &mut pa,
            &mut pb
        ));
        assert!(((pa - s1.center).length() - s1.radius).abs() < 0.05);
        assert!(((pb - s2.center).length() - s2.radius).abs() < 0.05);
        let expected = s1.radius + s2.radius - (s1.center - s2.center).length();
        assert!(((pa - pb).length() - expected).abs() < 0.06);
        assert!(angle_between_degrees(v, pa - pb) < 0.02);
    }

    fn cast_sphere(start: Vec3A, direction: Vec3A) -> (bool, f32, Vec3A, Vec3A, Vec3A) {
        let sphere = Sphere::new(Vec3A::ZERO, 1.0);
        let mut epa = EpaPenetrationDepth::default();
        let mut lambda = 1.0 + f32::EPSILON;
        let invalid = Vec3A::splat(-999.0);
        let (mut pa, mut pb, mut normal) = (invalid, invalid, invalid);
        let hit = epa.cast_shape(
            &Affine3A::from_translation(start.into()),
            direction,
            1.0e-4,
            1.0e-4,
            &sphere,
            &sphere,
            0.0,
            0.0,
            true,
            &mut lambda,
            &mut pa,
            &mut pb,
            &mut normal,
        );
        (hit, lambda, pa, pb, normal)
    }

    #[test]
    fn sphere_cast_that_misses_leaves_outputs_untouched() {
        let (hit, lambda, pa, pb, normal) =
            cast_sphere(Vec3A::new(-10.0, 2.1, 0.0), Vec3A::new(20.0, 0.0, 0.0));
        assert!(!hit);
        assert_eq!(lambda, 1.0 + f32::EPSILON);
        let invalid = Vec3A::splat(-999.0);
        assert_eq!((pa, pb, normal), (invalid, invalid, invalid));
    }

    #[test]
    fn sphere_cast_starting_in_overlap_reports_deepest_point() {
        let (hit, lambda, pa, pb, normal) =
            cast_sphere(Vec3A::new(-1.0, 0.0, 0.0), Vec3A::new(10.0, 0.0, 0.0));
        assert!(hit);
        assert_eq!(lambda, 0.0);
        assert_vec_approx(pa, Vec3A::ZERO, 5.0e-3);
        assert_vec_approx(pb, Vec3A::new(-1.0, 0.0, 0.0), 5.0e-3);
        assert_vec_approx(normal.normalize_or(Vec3A::ZERO), Vec3A::X, 1.0e-2);
    }

    #[test]
    fn sphere_cast_hits_at_touching_fraction() {
        let (hit, lambda, pa, pb, normal) =
            cast_sphere(Vec3A::new(-10.0, 0.0, 0.0), Vec3A::new(20.0, 0.0, 0.0));
        assert!(hit);
        assert_approx(lambda, 8.0 / 20.0, 1.0e-6);
        assert_vec_approx(pa, Vec3A::new(-1.0, 0.0, 0.0), 1.0e-6);
        assert_vec_approx(pb, Vec3A::new(-1.0, 0.0, 0.0), 1.0e-6);
        assert_vec_approx(normal.normalize_or(Vec3A::ZERO), Vec3A::X, 1.0e-6);
    }
}
