//! Active edges: edges of triangle based shapes that a sliding object may bump into.
//!
//! An edge is active when it has no neighbour or when the faces meet at a convex angle that is
//! too large. Hits on inactive edges use the triangle normal, which removes ghost collisions.
//! Edge bits: bit 0 = v0..v1, bit 1 = v1..v2, bit 2 = v2..v0.

use crate::geometry::closest_point::barycentric_triangle;
use crate::math::Vec3A;

/// Whether the edge between the triangle with `normal1` (left of the edge, seen from above) and
/// the one with `normal2` is active. Concave edges never are.
pub fn is_edge_active(
    normal1: Vec3A,
    normal2: Vec3A,
    edge_direction: Vec3A,
    cos_threshold_angle: f32,
) -> bool {
    // Back to back triangles (cos 179 degrees).
    let cos_angle_normals = normal1.dot(normal2);
    if cos_angle_normals < -0.999848 {
        return true;
    }
    if normal1.cross(normal2).dot(edge_direction) < 0.0 {
        return false;
    }
    cos_angle_normals < cos_threshold_angle
}

/// Returns `normal` when the hit at `point` is on an active edge (or when `normal` hinders
/// `movement_direction` less than the triangle normal), otherwise `triangle_normal`.
/// Normals need not be normalized; `active_edges` must not be 0b111.
#[allow(clippy::too_many_arguments)]
pub fn fix_normal(
    v0: Vec3A,
    v1: Vec3A,
    v2: Vec3A,
    triangle_normal: Vec3A,
    active_edges: u8,
    point: Vec3A,
    normal: Vec3A,
    movement_direction: Vec3A,
) -> Vec3A {
    debug_assert!(active_edges != 0b111);

    // Sliding over a triangulated floor vs grazing a vertical inactive edge can't be told apart
    // from the geometry; the movement hint picks the normal that disturbs the motion least.
    let normal_length = normal.length();
    let triangle_normal_length = triangle_normal.length();
    if movement_direction.dot(normal) * triangle_normal_length
        < movement_direction.dot(triangle_normal) * normal_length
    {
        return normal;
    }

    if active_edges == 0 {
        return triangle_normal;
    }

    // Within 1 degree of the triangle normal there is nothing to fix.
    if triangle_normal.dot(normal) > 0.999848 * normal_length * triangle_normal_length {
        return normal;
    }

    const EPSILON: f32 = 1.0e-4;
    const ONE_MINUS_EPSILON: f32 = 1.0 - EPSILON;
    let (u, v, w, _) = barycentric_triangle(v0 - point, v1 - point, v2 - point);
    let colliding_edge = if u > ONE_MINUS_EPSILON {
        0b101
    } else if v > ONE_MINUS_EPSILON {
        0b011
    } else if w > ONE_MINUS_EPSILON {
        0b110
    } else if u < EPSILON {
        0b010
    } else if v < EPSILON {
        0b100
    } else if w < EPSILON {
        0b001
    } else {
        // Interior hit.
        return triangle_normal;
    };

    if active_edges & colliding_edge != 0 {
        normal
    } else {
        triangle_normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concave_edges_are_inactive_and_sharp_convex_edges_active() {
        let cos_5_degrees = 0.996_195;
        // Flat continuation.
        assert!(!is_edge_active(Vec3A::Y, Vec3A::Y, Vec3A::X, cos_5_degrees));
        // 90 degree convex ridge along X.
        assert!(is_edge_active(Vec3A::Y, Vec3A::Z, Vec3A::X, cos_5_degrees));
        // Same faces with the edge running the other way form a valley.
        assert!(!is_edge_active(
            Vec3A::Y,
            Vec3A::Z,
            Vec3A::NEG_X,
            cos_5_degrees
        ));
        // Back to back.
        assert!(is_edge_active(
            Vec3A::Y,
            Vec3A::NEG_Y,
            Vec3A::X,
            cos_5_degrees
        ));
    }

    #[test]
    fn inactive_edge_hit_gets_triangle_normal() {
        let (v0, v1, v2) = (Vec3A::ZERO, Vec3A::Z, Vec3A::X);
        let n = Vec3A::new(-1.0, -1.0, 0.0);
        // On edge v0..v1.
        let p = Vec3A::new(0.0, 0.0, 0.5);
        assert_eq!(
            fix_normal(v0, v1, v2, Vec3A::NEG_Y, 0, p, n, Vec3A::ZERO),
            Vec3A::NEG_Y
        );
        assert_eq!(
            fix_normal(v0, v1, v2, Vec3A::NEG_Y, 0b001, p, n, Vec3A::ZERO),
            n
        );
        assert_eq!(
            fix_normal(v0, v1, v2, Vec3A::NEG_Y, 0b010, p, n, Vec3A::ZERO),
            Vec3A::NEG_Y
        );
    }
}
