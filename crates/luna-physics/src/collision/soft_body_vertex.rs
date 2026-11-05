//! Soft body vertices colliding with shapes: each shape offers its closest collision plane and a
//! vertex keeps the deepest one.

use crate::geometry::Plane;
use crate::geometry::closest_point::closest_point_on_triangle;
use crate::math::{Affine3A, Vec3A, inverse_rotation_translation};
use crate::shape::scale_helpers;
use crate::soft_body::SoftBodyVertex;

/// Triangles are this thick (behind their front face) for soft body vertices, so a back facing
/// triangle far away does not report a huge penetration.
pub const SOFT_BODY_TRIANGLE_THICKNESS: f32 = 0.1;

/// Finds the triangle closest to one vertex at a time and turns it into a collision plane.
pub(crate) struct CollideSoftBodyVerticesVsTriangles {
    transform: Affine3A,
    inv_transform: Affine3A,
    scale: Vec3A,
    normal_sign: f32,
    pub local_position: Vec3A,
    pub closest_distance_sq: f32,
    closest: Option<([Vec3A; 3], Vec3A, u32)>,
}

impl CollideSoftBodyVerticesVsTriangles {
    pub fn new(com_transform: &Affine3A, scale: Vec3A) -> Self {
        Self {
            transform: *com_transform,
            inv_transform: inverse_rotation_translation(com_transform),
            scale,
            normal_sign: if scale_helpers::is_inside_out(scale) {
                -1.0
            } else {
                1.0
            },
            local_position: Vec3A::ZERO,
            closest_distance_sq: f32::MAX,
            closest: None,
        }
    }

    pub fn scale(&self) -> Vec3A {
        self.scale
    }

    pub fn start_vertex(&mut self, vertex: &SoftBodyVertex) {
        self.local_position = self.inv_transform.transform_point3a(vertex.position);
        self.closest_distance_sq = f32::MAX;
        self.closest = None;
    }

    /// Considers an unscaled triangle of the shape.
    pub fn process_triangle(&mut self, v0: Vec3A, v1: Vec3A, v2: Vec3A) {
        let v = [v0 * self.scale, v1 * self.scale, v2 * self.scale];
        let p = self.local_position;
        let (closest, set) = closest_point_on_triangle::<false>(v[0] - p, v[1] - p, v[2] - p);
        let dist_sq = closest.length_squared();
        if dist_sq < self.closest_distance_sq {
            self.closest_distance_sq = dist_sq;
            self.closest = Some((v, closest, set));
        }
    }

    pub fn finish_vertex(&self, vertex: &mut SoftBodyVertex, colliding_shape_index: i32) {
        let Some((v, closest, set)) = self.closest else {
            return;
        };
        let [v0, v1, v2] = v.map(|p| self.transform.transform_point3a(p));
        let triangle_normal = self.normal_sign * (v1 - v0).cross(v2 - v0).normalize_or(Vec3A::Y);
        if set == 0b111 {
            // Interior: the triangle plane, limited to the triangle thickness so a back facing
            // triangle far away is not a deep penetration.
            let penetration = triangle_normal.dot(v0 - vertex.position);
            if penetration < SOFT_BODY_TRIANGLE_THICKNESS && vertex.update_penetration(penetration)
            {
                vertex.set_collision(
                    Plane::from_point_and_normal(v0, triangle_normal),
                    colliding_shape_index,
                );
            }
        } else {
            // Edge or vertex: a plane through the closest point facing the vertex.
            let closest_point = self
                .transform
                .transform_point3a(self.local_position + closest);
            let normal = vertex.position - closest_point;
            if normal.dot(triangle_normal) > 0.0 {
                let normal_length = normal.length();
                if vertex.update_penetration(-normal_length) {
                    let n = if normal_length > 0.0 {
                        normal / normal_length
                    } else {
                        triangle_normal
                    };
                    vertex.set_collision(
                        Plane::from_point_and_normal(closest_point, n),
                        colliding_shape_index,
                    );
                }
            }
        }
    }
}
