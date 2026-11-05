//! Contact manifolds from the supporting faces of two colliding shapes.

use crate::debug::{Color, DebugRenderer, StepDrawSettings};
use crate::geometry::clip_poly::{clip_poly_vs_edge, clip_poly_vs_poly};
use crate::math::{Affine3A, RVec3, StaticArray, Vec3A, to_rvec3, to_vec3a};
use crate::shape::SupportingFace;

/// Where building a manifold draws what it does (the contact point, supporting faces and
/// contact point reduction drawings of [`StepDrawSettings`]).
pub struct ManifoldDraw<'a> {
    pub renderer: &'a mut dyn DebugRenderer,
    /// World position the contact points are relative to.
    pub base_offset: RVec3,
    pub settings: StepDrawSettings,
}

impl ManifoldDraw<'_> {
    fn at(&self, p: Vec3A) -> RVec3 {
        self.base_offset + to_rvec3(p)
    }

    fn polygon(&mut self, points: &[Vec3A], color: Color, arrow_size: f32) {
        let m = Affine3A::from_translation(to_vec3a(self.base_offset).into());
        self.renderer
            .draw_wire_polygon(&m, points, color, arrow_size);
    }
}

/// Contact points of a manifold (relative to a common base, e.g. the center of mass of body 1).
pub type ContactPoints = StaticArray<Vec3A, 64>;

/// Reduces more than 4 contact points to at most 4 that keep the manifold stable: the point with
/// the largest (distance to the center of mass) x (penetration), the point furthest from it, and
/// the points furthest on either side of the line between them. `penetration_axis` must be
/// normalized; points are relative to the center of mass of body 1.
pub fn prune_contact_points(
    penetration_axis: Vec3A,
    points_on1: &mut ContactPoints,
    points_on2: &mut ContactPoints,
    draw: Option<&mut ManifoldDraw>,
) {
    debug_assert!(points_on1.len() > 4);
    debug_assert_eq!(points_on1.len(), points_on2.len());

    // Neither heuristic term may become zero (1 mm).
    const MIN_DISTANCE_SQ: f32 = 1.0e-6;

    let projected: StaticArray<Vec3A, 64> = points_on1
        .iter()
        .map(|&v| v - v.dot(penetration_axis) * penetration_axis)
        .collect();
    let depth_sq: StaticArray<f32, 64> = points_on1
        .iter()
        .zip(points_on2.iter())
        .map(|(&v1, &v2)| MIN_DISTANCE_SQ.max((v2 - v1).length_squared()))
        .collect();

    let mut point1 = 0;
    let mut val = MIN_DISTANCE_SQ.max(projected[0].length_squared()) * depth_sq[0];
    for i in 0..projected.len() {
        let v = MIN_DISTANCE_SQ.max(projected[i].length_squared()) * depth_sq[i];
        if v > val {
            val = v;
            point1 = i;
        }
    }
    let point1v = projected[point1];

    let mut point2 = usize::MAX;
    let mut val = -f32::MAX;
    for i in (0..projected.len()).filter(|&i| i != point1) {
        let v = MIN_DISTANCE_SQ.max((projected[i] - point1v).length_squared()) * depth_sq[i];
        if v > val {
            val = v;
            point2 = i;
        }
    }
    let point2v = projected[point2];

    let (mut point3, mut point4) = (None, None);
    let (mut min_val, mut max_val) = (0.0f32, 0.0f32);
    let perp = (point2v - point1v).cross(penetration_axis);
    for i in (0..projected.len()).filter(|&i| i != point1 && i != point2) {
        let v = perp.dot(projected[i] - point1v);
        if v < min_val {
            min_val = v;
            point3 = Some(i);
        } else if v > max_val {
            max_val = v;
            point4 = Some(i);
        }
    }

    // Keep them in polygon order.
    let keep: StaticArray<usize, 4> = [Some(point1), point3, Some(point2), point4]
        .into_iter()
        .flatten()
        .collect();
    let keep_on1: ContactPoints = keep.iter().map(|&i| points_on1[i]).collect();
    let keep_on2: ContactPoints = keep.iter().map(|&i| points_on2[i]).collect();
    if let Some(d) = draw.filter(|d| d.settings.contact_point_reduction) {
        d.polygon(points_on1, Color::ORANGE, 0.05);
        let (from, to) = (d.at(points_on1[point1]), d.at(points_on1[point2]));
        d.renderer.draw_arrow(from, to, Color::RED, 0.05);
        for &p in keep_on1.iter() {
            let p = d.at(p);
            d.renderer.draw_marker(p, Color::GREEN, 0.1);
        }
    }
    *points_on1 = keep_on1;
    *points_on2 = keep_on2;
}

/// Contact points between the supporting faces of two shapes: face 2 is clipped against face 1
/// and every clipped point closer than `max_contact_distance` in front of face 1 becomes a
/// contact. When nothing remains, the original contact points are used. New points are
/// appended to the outputs; all points are relative to the same base.
#[allow(clippy::too_many_arguments)]
pub fn manifold_between_two_faces(
    contact_point1: Vec3A,
    contact_point2: Vec3A,
    penetration_axis: Vec3A,
    max_contact_distance: f32,
    shape1_face: &SupportingFace,
    shape2_face: &SupportingFace,
    out_points1: &mut ContactPoints,
    out_points2: &mut ContactPoints,
    mut draw: Option<&mut ManifoldDraw>,
) {
    debug_assert!(max_contact_distance > 0.0);
    if let Some(d) = draw.as_deref_mut().filter(|d| d.settings.contact_point) {
        let (cp1, cp2) = (d.at(contact_point1), d.at(contact_point2));
        d.renderer.draw_marker(cp1, Color::RED, 0.1);
        d.renderer.draw_marker(cp2, Color::GREEN, 0.1);
        let axis = cp1 + to_rvec3(penetration_axis.normalize());
        d.renderer.draw_arrow(cp1, axis, Color::RED, 0.05);
    }
    let old_size = out_points1.len();

    // Both faces need 2 points and one needs 3 for more than one contact point.
    if shape1_face.len().min(shape2_face.len()) >= 2
        && shape1_face.len().max(shape2_face.len()) >= 3
    {
        // Clip against the face with at least 3 vertices if face 2 has only 2.
        let (face1, face2, points1, points2, axis) = if shape2_face.len() >= 3 {
            let (p1, p2) = (&mut *out_points1, &mut *out_points2);
            (shape1_face, shape2_face, p1, p2, penetration_axis)
        } else {
            let (p1, p2) = (&mut *out_points2, &mut *out_points1);
            (shape2_face, shape1_face, p1, p2, -penetration_axis)
        };

        let plane_origin = face1[0];
        let first_edge = face1[1] - plane_origin;
        let mut clipped = SupportingFace::new();
        let plane_normal = if face1.len() >= 3 {
            clip_poly_vs_poly(face2, face1, axis, &mut clipped);
            first_edge.cross(face1[2] - plane_origin)
        } else {
            clip_poly_vs_edge(face2, face1[0], face1[1], axis, &mut clipped);
            first_edge.cross(axis).cross(first_edge)
        };

        // Perpendicular axis and normal: fall back to the contact points.
        let axis_dot_normal = axis.dot(plane_normal);
        if axis_dot_normal != 0.0 {
            let axis_len = axis.length();
            for &p2 in clipped.iter() {
                // Project back onto the plane of face 1 along the axis
                // (the -|axis| factor of the distance is left out).
                let distance = (p2 - plane_origin).dot(plane_normal) / axis_dot_normal;
                if distance * axis_len < max_contact_distance {
                    points1.push(p2 - distance * axis);
                    points2.push(p2);
                }
            }
        }

        if let Some(d) = draw.filter(|d| d.settings.supporting_faces) {
            d.polygon(&clipped, Color::ORANGE, 0.0);
            d.polygon(shape1_face, Color::RED, 0.05);
            d.polygon(shape2_face, Color::GREEN, 0.05);
            let plane_normal_len = plane_normal.length();
            if plane_normal_len > 0.0 {
                let origin = d.at(plane_origin);
                let to = origin + to_rvec3(plane_normal / plane_normal_len);
                d.renderer.draw_arrow(origin, to, Color::YELLOW, 0.05);
            }
            for p in old_size..out_points1.len() {
                let (p1, p2) = (d.at(out_points1[p]), d.at(out_points2[p]));
                d.renderer.draw_marker(p1, Color::YELLOW, 0.1);
                d.renderer.draw_marker(p2, Color::ORANGE, 0.1);
            }
        }
    }

    if out_points1.len() == old_size {
        out_points1.push(contact_point1);
        out_points2.push(contact_point2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::assert_vec_approx;

    fn square_face(y: f32, half: f32, ccw_from_top: bool) -> SupportingFace {
        let mut f: SupportingFace = [
            Vec3A::new(-half, y, -half),
            Vec3A::new(-half, y, half),
            Vec3A::new(half, y, half),
            Vec3A::new(half, y, -half),
        ]
        .into_iter()
        .collect();
        if !ccw_from_top {
            f.reverse();
        }
        f
    }

    #[test]
    fn box_resting_on_bigger_box_gives_four_corner_contacts() {
        // Small box (shape 1) bottom face at y = -0.01 penetrating the top face (y = 0) of a large box.
        let face1 = square_face(-0.01, 0.5, false);
        let face2 = square_face(0.0, 2.0, true);
        let (mut p1, mut p2) = (ContactPoints::new(), ContactPoints::new());
        manifold_between_two_faces(
            Vec3A::new(0.0, -0.01, 0.0),
            Vec3A::ZERO,
            Vec3A::NEG_Y,
            0.1,
            &face1,
            &face2,
            &mut p1,
            &mut p2,
            None,
        );
        assert_eq!(p1.len(), 4);
        for (&a, &b) in p1.iter().zip(p2.iter()) {
            assert!((a.x.abs() - 0.5).abs() < 1.0e-5 && (a.z.abs() - 0.5).abs() < 1.0e-5);
            assert_vec_approx(a - b, Vec3A::new(0.0, -0.01, 0.0), 1.0e-5);
        }
    }

    #[test]
    fn faces_without_area_fall_back_to_the_contact_points() {
        let (mut p1, mut p2) = (ContactPoints::new(), ContactPoints::new());
        manifold_between_two_faces(
            Vec3A::X,
            Vec3A::Y,
            Vec3A::Z,
            0.1,
            &SupportingFace::new(),
            &square_face(0.0, 1.0, true),
            &mut p1,
            &mut p2,
            None,
        );
        assert_eq!((&*p1, &*p2), (&[Vec3A::X][..], &[Vec3A::Y][..]));
    }

    #[test]
    fn pruning_keeps_the_four_extreme_points() {
        let mut p1 = ContactPoints::new();
        let mut p2 = ContactPoints::new();
        for (x, z) in [
            (-1.0, -1.0),
            (1.0, -1.0),
            (1.0, 1.0),
            (-1.0, 1.0),
            (0.1, 0.0),
            (0.0, 0.2),
        ] {
            p1.push(Vec3A::new(x, 0.0, z));
            p2.push(Vec3A::new(x, -0.1, z));
        }
        prune_contact_points(Vec3A::Y, &mut p1, &mut p2, None);
        assert_eq!(p1.len(), 4);
        assert!(p1.iter().all(|p| p.x.abs() == 1.0 && p.z.abs() == 1.0));
    }
}
