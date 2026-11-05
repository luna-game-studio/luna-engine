//! Soft body vertices against the built-in shapes: every shape finds, per vertex, the closest
//! feature of its surface as a plane, and a vertex keeps the deepest plane of all shapes.
//!
//! All positions are in the space of the soft body; `com_transform` places the shape (without
//! scale) there. Vertices with zero inverse mass are skipped.

use super::{
    BoxShape, CapsuleShape, ConvexHullShape, CylinderShape, PlaneShape, SphereShape,
    TaperedCapsuleShape, TaperedCylinderShape, TriangleShape, scale_helpers,
};
use crate::collision::CollideSoftBodyVerticesVsTriangles;
use crate::geometry::Plane;
use crate::geometry::closest_point::closest_point_on_line;
use crate::math::{Affine3A, Vec3A, inverse_rotation_translation, lowest_component_index};
use crate::soft_body::SoftBodyVertex;

/// -1 for negative values, 1 otherwise (also for -0).
fn sign(x: f32) -> f32 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

fn movable(vertices: &mut [SoftBodyVertex]) -> impl Iterator<Item = &mut SoftBodyVertex> {
    vertices.iter_mut().filter(|v| v.inv_mass > 0.0)
}

pub(super) fn sphere(
    shape: &SphereShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let center = com_transform.translation;
    let radius = scale.x.abs() * shape.radius;
    for v in movable(vertices) {
        let delta = v.position - center;
        let distance = delta.length();
        if v.update_penetration(radius - distance) {
            let normal = if distance > 0.0 {
                delta / distance
            } else {
                Vec3A::Y
            };
            let point = center + radius * normal;
            v.set_collision(
                Plane::from_point_and_normal(point, normal),
                colliding_shape_index,
            );
        }
    }
}

pub(super) fn box_shape(
    shape: &BoxShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let half_extent = scale.abs() * shape.half_extent;
    for v in movable(vertices) {
        let local = inverse.transform_point3a(v.position);
        let clamped = local.min(half_extent).max(-half_extent);
        if clamped == local {
            // Inside: the closest face.
            let delta = half_extent - local.abs();
            let index = lowest_component_index(delta);
            if v.update_penetration(delta[index]) {
                let normal = local.signum() * [Vec3A::X, Vec3A::Y, Vec3A::Z][index];
                let point = normal * half_extent;
                v.set_collision(
                    Plane::from_point_and_normal(point, normal).transformed(com_transform),
                    colliding_shape_index,
                );
            }
        } else {
            let normal = local - clamped;
            let normal_length = normal.length();
            if v.update_penetration(-normal_length) {
                v.set_collision(
                    Plane::from_point_and_normal(clamped, normal / normal_length)
                        .transformed(com_transform),
                    colliding_shape_index,
                );
            }
        }
    }
}

pub(super) fn capsule(
    shape: &CapsuleShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let s = scale.x.abs();
    let half_height_of_cylinder = s * shape.half_height_of_cylinder;
    let radius = s * shape.radius;
    for v in movable(vertices) {
        let local = inverse.transform_point3a(v.position);
        if local.y.abs() <= half_height_of_cylinder {
            // Near the cylinder.
            let normal = Vec3A::new(local.x, 0.0, local.z);
            let normal_length = normal.length();
            if v.update_penetration(radius - normal_length) {
                let normal = if normal_length > 0.0 {
                    normal / normal_length
                } else {
                    Vec3A::X
                };
                v.set_collision(
                    Plane::from_point_and_normal(radius * normal, normal)
                        .transformed(com_transform),
                    colliding_shape_index,
                );
            }
        } else {
            // Near a cap.
            let center = Vec3A::new(0.0, sign(local.y) * half_height_of_cylinder, 0.0);
            let delta = local - center;
            let distance = delta.length();
            if v.update_penetration(radius - distance) {
                let normal = delta / distance;
                v.set_collision(
                    Plane::from_point_and_normal(center + radius * normal, normal)
                        .transformed(com_transform),
                    colliding_shape_index,
                );
            }
        }
    }
}

pub(super) fn tapered_capsule(
    shape: &TaperedCapsuleShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let abs_scale = scale.abs();
    let (scale_y, scale_xz) = (abs_scale.y, abs_scale.x);
    let scale_y_flip = Vec3A::new(1.0, sign(scale.y), 1.0);
    let top_center = Vec3A::new(0.0, scale_y * shape.top_center, 0.0);
    let bottom_center = Vec3A::new(0.0, scale_y * shape.bottom_center, 0.0);
    let top_radius = scale_xz * shape.top_radius;
    let bottom_radius = scale_xz * shape.bottom_radius;
    for v in movable(vertices) {
        let local = scale_y_flip * inverse.transform_point3a(v.position);
        // Inside the cone around +Y at the top center (half angle PI/2 - alpha): the top
        // sphere is closest; outside the same cone at the bottom: the bottom sphere.
        let top_to_local = local - top_center;
        let top_to_local_len = top_to_local.length();
        let (position, normal) = if top_to_local.y >= shape.sin_alpha * top_to_local_len {
            let normal = if top_to_local_len != 0.0 {
                top_to_local / top_to_local_len
            } else {
                Vec3A::Y
            };
            (top_center + top_radius * normal, normal)
        } else {
            let bottom_to_local = local - bottom_center;
            let bottom_to_local_len = bottom_to_local.length();
            let normal = if bottom_to_local.y <= shape.sin_alpha * bottom_to_local_len {
                if bottom_to_local_len != 0.0 {
                    bottom_to_local / bottom_to_local_len
                } else {
                    -Vec3A::Y
                }
            } else {
                // The tapered side.
                let mut n = Vec3A::new(local.x, 0.0, local.z).normalize_or(Vec3A::X);
                n.y = shape.tan_alpha;
                n.normalize_or(Vec3A::X)
            };
            (bottom_center + bottom_radius * normal, normal)
        };
        let mut plane = Plane::from_point_and_normal(position, normal);
        if v.update_penetration(-plane.signed_distance(local)) {
            // A flipped capsule mirrors point and normal around Y.
            plane.set_normal(scale_y_flip * plane.normal());
            v.set_collision(plane.transformed(com_transform), colliding_shape_index);
        }
    }
}

pub(super) fn cylinder(
    shape: &CylinderShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let abs_scale = scale.abs();
    let half_height = abs_scale.y * shape.half_height;
    let radius = abs_scale.x * shape.radius;
    for v in movable(vertices) {
        let local = inverse.transform_point3a(v.position);
        let side_normal = Vec3A::new(local.x, 0.0, local.z);
        let side_normal_length = side_normal.length();
        let side_penetration = radius - side_normal_length;
        let top_penetration = half_height - local.y.abs();
        let (point, normal) = if side_penetration < 0.0 && top_penetration < 0.0 {
            // Outside both the height and the radius: the rim.
            let point = side_normal * (radius / side_normal_length)
                + Vec3A::new(0.0, half_height * sign(local.y), 0.0);
            (point, (local - point).normalize_or(Vec3A::Y))
        } else if side_penetration < top_penetration {
            let normal = if side_normal_length > 0.0 {
                side_normal / side_normal_length
            } else {
                Vec3A::X
            };
            (radius * normal, normal)
        } else {
            let normal = Vec3A::new(0.0, sign(local.y), 0.0);
            (half_height * normal, normal)
        };
        let plane = Plane::from_point_and_normal(point, normal);
        if v.update_penetration(-plane.signed_distance(local)) {
            v.set_collision(plane.transformed(com_transform), colliding_shape_index);
        }
    }
}

pub(super) fn tapered_cylinder(
    shape: &TaperedCylinderShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let s = shape.scaled(scale);
    let (top, bottom, top_radius, bottom_radius) = (s.top, s.bottom, s.top_radius, s.bottom_radius);
    let top_3d = Vec3A::new(0.0, top, 0.0);
    let bottom_3d = Vec3A::new(0.0, bottom, 0.0);
    let tan_alpha = (bottom_radius - top_radius) / (top - bottom);
    for v in movable(vertices) {
        let local = inverse.transform_point3a(v.position);
        let normal_xz = Vec3A::new(local.x, 0.0, local.z).normalize_or(Vec3A::X);
        let side_normal = Vec3A::new(normal_xz.x, tan_alpha, normal_xz.z).normalize();
        let side_support_top = normal_xz * top_radius + top_3d;
        let side_penetration = (side_support_top - local).dot(side_normal);
        let top_penetration = top - local.y;
        let bottom_penetration = local.y - bottom;
        let min_top_bottom_penetration = top_penetration.min(bottom_penetration);
        let (point, normal) = if side_penetration < 0.0 || min_top_bottom_penetration < 0.0 {
            // Outside. Side view, t/b the top/bottom support points on the slanted side:
            //   B above t outside the top radius, A above the top cap, C beside the side,
            //   D below b outside the bottom radius, E below the bottom cap.
            let side_support_bottom = normal_xz * bottom_radius + bottom_3d;
            let bottom_to_top = side_support_top - side_support_bottom;
            let fraction = (local - side_support_bottom).dot(bottom_to_top);
            let distance_to_axis = normal_xz.dot(local);
            let inside_top_radius = distance_to_axis <= top_radius;
            let inside_bottom_radius = distance_to_axis <= bottom_radius;
            if fraction >= bottom_to_top.length_squared() && !inside_top_radius {
                (
                    side_support_top,
                    (local - side_support_top).normalize_or(Vec3A::Y),
                )
            } else if fraction < 0.0 && !inside_bottom_radius {
                (
                    side_support_bottom,
                    (local - side_support_bottom).normalize_or(Vec3A::Y),
                )
            } else if top_penetration < 0.0 && inside_top_radius {
                (top_3d, Vec3A::Y)
            } else if bottom_penetration < 0.0 && inside_bottom_radius {
                (bottom_3d, -Vec3A::Y)
            } else {
                (side_support_top, side_normal)
            }
        } else if side_penetration < min_top_bottom_penetration {
            (side_support_top, side_normal)
        } else if top_penetration < bottom_penetration {
            (top_3d, Vec3A::Y)
        } else {
            (bottom_3d, -Vec3A::Y)
        };
        let plane = Plane::from_point_and_normal(point, normal);
        if v.update_penetration(-plane.signed_distance(local)) {
            v.set_collision(plane.transformed(com_transform), colliding_shape_index);
        }
    }
}

pub(super) fn convex_hull(
    shape: &ConvexHullShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let inverse = inverse_rotation_translation(com_transform);
    let inv_scale = scale.recip();
    let is_not_scaled = scale_helpers::is_not_scaled(scale);
    let scale_flip = if scale_helpers::is_inside_out(scale) {
        -1.0
    } else {
        1.0
    };
    for v in movable(vertices) {
        let local = inverse.transform_point3a(v.position);

        // The face plane the vertex is furthest in front of.
        let mut max_distance = -f32::MAX;
        let mut max_plane_normal = Vec3A::ZERO;
        let mut max_plane_index = 0;
        for (i, p) in shape.planes.iter().enumerate() {
            let (normal, distance) = if is_not_scaled {
                (p.normal(), p.signed_distance(local))
            } else {
                let normal = (inv_scale * p.normal()).normalize();
                let face = &shape.faces[i];
                let point = scale
                    * shape.points[shape.vertex_idx[face.first_vertex as usize] as usize].position;
                (normal, normal.dot(local - point))
            };
            if distance > max_distance {
                max_distance = distance;
                max_plane_normal = normal;
                max_plane_index = i;
            }
        }

        // Relative to the vertex.
        let mut closest_point = -max_distance * max_plane_normal;
        // Outside, an edge of that face may be closer; inside, the face is the closest surface.
        let is_outside = max_distance > 0.0;
        if is_outside {
            let mut closest_point_dist_sq = f32::MAX;
            let face = &shape.faces[max_plane_index];
            let first = face.first_vertex as usize;
            let indices = &shape.vertex_idx[first..first + face.num_vertices as usize];
            for (k, &i1) in indices.iter().enumerate() {
                let i2 = indices[(k + 1) % indices.len()];
                let p1 = scale * shape.points[i1 as usize].position;
                let p2 = scale * shape.points[i2 as usize].position;
                // Only an edge the vertex is outside of can be closer than the face.
                let edge_normal = (p2 - p1).cross(max_plane_normal);
                if scale_flip * edge_normal.dot(local - p1) > 0.0 {
                    let (closest, _) = closest_point_on_line(p1 - local, p2 - local);
                    let distance_sq = closest.length_squared();
                    if distance_sq < closest_point_dist_sq {
                        closest_point_dist_sq = distance_sq;
                        closest_point = closest;
                    }
                }
            }
        }

        let mut normal = -closest_point;
        let normal_length = normal.length();
        let penetration = if is_outside {
            -normal_length
        } else {
            normal = -normal;
            normal_length
        };
        if v.update_penetration(penetration) {
            let normal = if normal_length > 1.0e-12 {
                normal / normal_length
            } else {
                max_plane_normal
            };
            let plane = Plane::from_point_and_normal(local + closest_point, normal);
            v.set_collision(plane.transformed(com_transform), colliding_shape_index);
        }
    }
}

pub(super) fn triangle(
    shape: &TriangleShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let mut collider = CollideSoftBodyVerticesVsTriangles::new(com_transform, scale);
    for v in movable(vertices) {
        collider.start_vertex(v);
        collider.process_triangle(shape.v1, shape.v2, shape.v3);
        collider.finish_vertex(v, colliding_shape_index);
    }
}

pub(super) fn plane(
    shape: &PlaneShape,
    com_transform: &Affine3A,
    scale: Vec3A,
    vertices: &mut [SoftBodyVertex],
    colliding_shape_index: i32,
) {
    let plane = shape.plane.scaled(scale).transformed(com_transform);
    for v in movable(vertices) {
        if v.update_penetration(-plane.signed_distance(v.position)) {
            v.set_collision(plane, colliding_shape_index);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::geometry::Plane;
    use crate::math::{Affine3A, PI, Quat, Vec3A};
    use crate::shape::*;
    use crate::soft_body::SoftBodyVertex;
    use crate::test_util::{assert_approx, assert_vec_approx};

    const INDEX: i32 = 7;

    /// The collision one vertex at `p` finds against `shape` placed by `transform`.
    fn collide(shape: &dyn Shape, transform: Affine3A, scale: Vec3A, p: Vec3A) -> SoftBodyVertex {
        let mut v = [SoftBodyVertex::new(p, 1.0)];
        shape.collide_soft_body_vertices(&transform, scale, &mut v, INDEX);
        v[0]
    }

    /// Checks penetration and plane normal, and that the plane passes `penetration` behind `p`.
    fn check(v: &SoftBodyVertex, penetration: f32, normal: Vec3A) {
        assert_eq!(v.colliding_shape_index(), INDEX);
        assert_approx(v.largest_penetration(), penetration, 1.0e-5);
        assert_vec_approx(v.collision_plane().normal(), normal, 1.0e-5);
        assert_approx(
            v.collision_plane().signed_distance(v.position),
            -penetration,
            1.0e-5,
        );
    }

    fn at(p: Vec3A) -> Affine3A {
        Affine3A::from_translation(p.into())
    }

    #[test]
    fn every_convex_shape_reports_the_closest_surface_as_a_plane() {
        let id = Affine3A::IDENTITY;
        let one = Vec3A::ONE;
        let sqrt_half = (0.5f32).sqrt();

        let sphere = SphereShape::new(1.0);
        check(
            &collide(&sphere, at(Vec3A::X), one, Vec3A::new(1.0, 2.0, 0.0)),
            -1.0,
            Vec3A::Y,
        );
        check(
            &collide(&sphere, id, one, Vec3A::new(0.5, 0.0, 0.0)),
            0.5,
            Vec3A::X,
        );
        check(
            &collide(&sphere, id, Vec3A::splat(2.0), Vec3A::new(0.0, 3.0, 0.0)),
            -1.0,
            Vec3A::Y,
        );

        let cube = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0);
        check(
            &collide(&cube, id, one, Vec3A::new(0.0, 2.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );
        check(
            &collide(&cube, id, one, Vec3A::new(-0.9, 0.0, 0.0)),
            0.1,
            -Vec3A::X,
        );
        let corner = collide(&cube, id, one, Vec3A::new(2.0, 3.0, 0.0));
        check(
            &corner,
            -(2.0f32).sqrt(),
            Vec3A::new(sqrt_half, sqrt_half, 0.0),
        );
        // Rotated a quarter turn around Z, the box is 2 wide in Y.
        let rotated = Affine3A::from_quat(Quat::from_rotation_z(0.5 * PI));
        check(
            &collide(&cube, rotated, one, Vec3A::new(0.0, 1.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );

        let capsule = CapsuleShape::new(1.0, 0.5);
        check(
            &collide(&capsule, id, one, Vec3A::new(0.0, 3.0, 0.0)),
            -1.5,
            Vec3A::Y,
        );
        check(
            &collide(&capsule, id, one, Vec3A::new(0.2, 0.5, 0.0)),
            0.3,
            Vec3A::X,
        );

        let cylinder = CylinderShape::new(1.0, 1.0, 0.0);
        check(
            &collide(&cylinder, id, one, Vec3A::new(0.0, 1.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );
        check(
            &collide(&cylinder, id, one, Vec3A::new(0.0, 0.0, -0.9)),
            0.1,
            -Vec3A::Z,
        );
        let rim = collide(&cylinder, id, one, Vec3A::new(2.0, -2.0, 0.0));
        check(
            &rim,
            -(2.0f32).sqrt(),
            Vec3A::new(sqrt_half, -sqrt_half, 0.0),
        );

        // A cone like tapered cylinder: radius 1 at the bottom, 0.5 at the top, 2 high.
        let tapered = TaperedCylinderShapeSettings {
            convex_radius: 0.0,
            ..TaperedCylinderShapeSettings::new(1.0, 0.5, 1.0)
        }
        .create()
        .unwrap();
        let com = tapered.center_of_mass();
        let top = 1.0 - com.y;
        check(
            &collide(&*tapered, id, one, Vec3A::new(0.0, top + 0.25, 0.0)),
            -0.25,
            Vec3A::Y,
        );
        let side = Vec3A::new(1.0, 0.25, 0.0).normalize();
        let on_side = Vec3A::new(0.75, -com.y, 0.0);
        check(
            &collide(&*tapered, id, one, on_side + 0.1 * side),
            -0.1,
            side,
        );

        let tapered_capsule = TaperedCapsuleShapeSettings::new(1.0, 0.5, 0.5)
            .create()
            .unwrap();
        let com = tapered_capsule.center_of_mass();
        let p = Vec3A::new(0.0, 2.0 - com.y, 0.0);
        check(&collide(&*tapered_capsule, id, one, p), -0.5, Vec3A::Y);
        let p = Vec3A::new(0.0, -2.0 - com.y, 0.0);
        check(&collide(&*tapered_capsule, id, one, p), -0.5, -Vec3A::Y);
    }

    #[test]
    fn a_convex_hull_box_matches_the_box_also_when_scaled_or_inside_out() {
        let id = Affine3A::IDENTITY;
        let points = (0..8)
            .map(|i| {
                Vec3A::new(
                    if i & 1 != 0 { 1.0 } else { -1.0 },
                    if i & 2 != 0 { 2.0 } else { -2.0 },
                    if i & 4 != 0 { 3.0 } else { -3.0 },
                )
            })
            .collect();
        let hull = ConvexHullShapeSettings::with_convex_radius(points, 0.0)
            .create()
            .unwrap();
        let cube = BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0);
        for p in [
            Vec3A::new(0.0, 2.5, 0.0),
            Vec3A::new(-0.9, 0.3, 0.1),
            Vec3A::new(2.0, 3.0, 0.0),
            Vec3A::new(1.5, -2.5, 3.5),
        ] {
            for scale in [
                Vec3A::ONE,
                Vec3A::new(2.0, 1.0, 1.0),
                Vec3A::new(-2.0, 1.0, 1.0),
            ] {
                let expected = collide(&cube, id, scale, p);
                let v = collide(&*hull, id, scale, p);
                check(
                    &v,
                    expected.largest_penetration(),
                    expected.collision_plane().normal(),
                );
            }
        }
    }

    #[test]
    fn flat_shapes_and_decorators_and_compounds_report_their_surface() {
        let id = Affine3A::IDENTITY;
        let one = Vec3A::ONE;
        let plane = PlaneShape::new(Plane::new(Vec3A::Y, 0.0), 10.0);
        check(
            &collide(&plane, at(Vec3A::Y), one, Vec3A::new(3.0, 1.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );

        let triangle = TriangleShape::new(
            Vec3A::new(-5.0, 0.0, -5.0),
            Vec3A::new(0.0, 0.0, 5.0),
            Vec3A::new(5.0, 0.0, -5.0),
            0.0,
        );
        check(
            &collide(&triangle, id, one, Vec3A::new(0.0, 0.25, 0.0)),
            -0.25,
            Vec3A::Y,
        );

        let cube: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.0));
        let scaled = ScaledShape::new(cube.clone(), Vec3A::splat(2.0));
        check(
            &collide(&scaled, id, one, Vec3A::new(0.0, 4.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );
        let turned = RotatedTranslatedShapeSettings::new(
            Vec3A::new(5.0, 0.0, 0.0),
            Quat::from_rotation_z(0.5 * PI),
            cube.clone(),
        )
        .create()
        .unwrap();
        check(
            &collide(&*turned, id, one, Vec3A::new(0.0, 1.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );
        let offset = OffsetCenterOfMassShape::new(cube.clone(), Vec3A::new(0.0, 1.0, 0.0));
        check(
            &collide(&offset, id, one, Vec3A::new(0.0, 1.5, 0.0)),
            -0.5,
            Vec3A::Y,
        );

        let mut settings = StaticCompoundShapeSettings::new();
        for x in [-2.0, 2.0] {
            settings.add_shape(
                Vec3A::new(x, 0.0, 0.0),
                Quat::IDENTITY,
                SphereShapeSettings::new(1.0),
                0,
            );
        }
        let compound = settings.create().unwrap();
        let com = compound.center_of_mass();
        check(
            &collide(&*compound, id, one, Vec3A::new(2.0, 1.5, 0.0) - com),
            -0.5,
            Vec3A::Y,
        );
        check(
            &collide(&*compound, id, one, Vec3A::new(-3.25, 0.0, 0.0) - com),
            -0.25,
            -Vec3A::X,
        );
    }

    #[test]
    fn the_deepest_shape_wins_and_kinematic_vertices_are_skipped() {
        let mut v = [
            SoftBodyVertex::new(Vec3A::new(0.0, 0.5, 0.0), 1.0),
            SoftBodyVertex::new(Vec3A::new(0.0, 0.5, 0.0), 0.0),
        ];
        let id = Affine3A::IDENTITY;
        // 0.5 inside the sphere, 0.5 above the floor.
        SphereShape::new(1.0).collide_soft_body_vertices(&id, Vec3A::ONE, &mut v, 1);
        PlaneShape::new(Plane::new(Vec3A::Y, 0.0), 10.0).collide_soft_body_vertices(
            &id,
            Vec3A::ONE,
            &mut v,
            2,
        );
        assert_eq!(v[0].colliding_shape_index(), 1);
        assert_approx(v[0].largest_penetration(), 0.5, 1.0e-6);
        assert_eq!(v[1].colliding_shape_index(), -1);
    }
}
