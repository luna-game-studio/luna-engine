//! Convex shapes (and the faster sphere special case) collided with or cast against triangles.
//! Triangle based shapes (the triangle shape, meshes, height fields) feed their triangles in
//! one at a time together with their active edge flags.

use crate::collision::active_edges::fix_normal;
use crate::collision::{
    ActiveEdgeMode, BackFaceMode, CastShapeCollector, CollectFacesMode, CollideShapeCollector,
    CollideShapeResult, CollideShapeSettings, ShapeCast, ShapeCastResult, ShapeCastSettings,
};
use crate::geometry::closest_point::{barycentric_triangle, closest_point_on_triangle};
use crate::geometry::ray::ray_sphere;
use crate::geometry::{
    AABox, AddConvexRadius, EpaPenetrationDepth, EpaStatus, TriangleConvexSupport,
};
use crate::math::{Affine3A, Vec3A, inverse_rotation_translation, is_near_zero, square};
use crate::shape::{
    ConvexShape, ShapeSupport, SphereShape, SubShapeId, SubShapeIdCreator, SupportFunction,
    SupportMode, scale_helpers,
};

/// Treats a triangle normal as degenerate below this squared length.
const DEGENERATE_NORMAL_SQ: f32 = 1.0e-12;

fn inside_out_sign(scale: Vec3A) -> f32 {
    if scale_helpers::is_inside_out(scale) {
        -1.0
    } else {
        1.0
    }
}

/// Collides a convex shape with triangles using GJK (EPA when deeply penetrating).
pub struct CollideConvexVsTriangles<'a, 'c> {
    settings: &'a CollideShapeSettings,
    collector: &'a mut CollideShapeCollector<'c>,
    shape1: &'a dyn ConvexShape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: Affine3A,
    transform2_to_1: Affine3A,
    bounds_of1: AABox,
    bounds_of1_in_space_of2: AABox,
    sub_shape_id1: SubShapeId,
    scale_sign2: f32,
    support_excluding_radius: Option<ShapeSupport<'a>>,
    support_including_radius: Option<ShapeSupport<'a>>,
}

impl<'a, 'c> CollideConvexVsTriangles<'a, 'c> {
    /// `shape1` (scaled by `scale1`, placed by `transform1`) against triangles scaled by `scale2`
    /// and placed by `transform2`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shape1: &'a dyn ConvexShape,
        scale1: Vec3A,
        scale2: Vec3A,
        transform1: &Affine3A,
        transform2: &Affine3A,
        sub_shape_id1: SubShapeId,
        settings: &'a CollideShapeSettings,
        collector: &'a mut CollideShapeCollector<'c>,
    ) -> Self {
        let transform1_to_2 = inverse_rotation_translation(transform2) * *transform1;
        let mut bounds_of1 = shape1.local_bounds().scaled(scale1);
        bounds_of1.expand_by(Vec3A::splat(settings.max_separation_distance));
        Self {
            settings,
            collector,
            shape1,
            scale1,
            scale2,
            transform1: *transform1,
            transform2_to_1: inverse_rotation_translation(&transform1_to_2),
            bounds_of1,
            bounds_of1_in_space_of2: bounds_of1.transformed(&transform1_to_2),
            sub_shape_id1,
            scale_sign2: inside_out_sign(scale2),
            support_excluding_radius: None,
            support_including_radius: None,
        }
    }

    /// Bounds of the convex shape (plus max separation) in the space of the triangles.
    pub fn bounds_of1_in_space_of2(&self) -> AABox {
        self.bounds_of1_in_space_of2
    }

    pub(crate) fn collector(&self) -> &CollideShapeCollector<'c> {
        self.collector
    }

    /// Collides with one counter clockwise triangle. `active_edges`: bit 0 = v0..v1,
    /// bit 1 = v1..v2, bit 2 = v2..v0.
    pub fn collide(
        &mut self,
        v0: Vec3A,
        v1: Vec3A,
        v2: Vec3A,
        active_edges: u8,
        sub_shape_id2: SubShapeId,
    ) {
        // Scale the triangle and move it to the space of shape 1.
        let v0 = self.transform2_to_1.transform_point3a(self.scale2 * v0);
        let v1 = self.transform2_to_1.transform_point3a(self.scale2 * v1);
        let v2 = self.transform2_to_1.transform_point3a(self.scale2 * v2);

        let triangle_normal = self.scale_sign2 * (v1 - v0).cross(v2 - v0);
        let back_facing = triangle_normal.dot(v0) > 0.0;
        if self.settings.back_face_mode == BackFaceMode::IgnoreBackFaces && back_facing {
            return;
        }

        let mut triangle_bounds = AABox::from_two_points(v0, v1);
        triangle_bounds.encapsulate(v2);
        if !triangle_bounds.overlaps(&self.bounds_of1) {
            return;
        }

        let triangle = TriangleConvexSupport::new(v0, v1, v2);

        // Shape 1 most likely lies in front of the triangle, so start along the inverse normal.
        let triangle_degenerate = is_near_zero(triangle_normal, DEGENERATE_NORMAL_SQ);
        let mut penetration_axis = if triangle_degenerate {
            Vec3A::Y
        } else {
            -triangle_normal
        };
        let (mut point1, mut point2) = (Vec3A::ZERO, Vec3A::ZERO);
        let mut pen_depth = EpaPenetrationDepth::default();

        let (shape1, scale1) = (self.shape1, self.scale1);
        let support_ex = self.support_excluding_radius.get_or_insert_with(|| {
            shape1.support_function(SupportMode::ExcludeConvexRadius, scale1)
        });
        let mut max_separation_distance = self.settings.max_separation_distance;
        let status = pen_depth.penetration_depth_step_gjk(
            support_ex,
            support_ex.convex_radius() + max_separation_distance,
            &triangle,
            0.0,
            self.settings.collision_tolerance,
            &mut penetration_axis,
            &mut point1,
            &mut point2,
        );
        match status {
            EpaStatus::NotColliding => return,
            EpaStatus::Colliding => {}
            EpaStatus::Indeterminate => {
                // GJK can report overlap where EPA finds none; a small inflation (at most 1)
                // keeps EPA from missing it without inflating the shape excessively.
                max_separation_distance = max_separation_distance.min(1.0);
                let support_inc = self.support_including_radius.get_or_insert_with(|| {
                    shape1.support_function(SupportMode::IncludeConvexRadius, scale1)
                });
                let inflated = AddConvexRadius::new(&*support_inc, max_separation_distance);
                if !pen_depth.penetration_depth_step_epa(
                    &inflated,
                    &triangle,
                    self.settings.penetration_tolerance,
                    &mut penetration_axis,
                    &mut point1,
                    &mut point2,
                ) {
                    return;
                }
            }
        }

        let penetration_depth = (point2 - point1).length() - max_separation_distance;
        if -penetration_depth >= self.collector.early_out_fraction() {
            return;
        }

        // Remove the added separation distance from point 1.
        let axis_len = penetration_axis.length();
        if axis_len > 0.0 {
            point1 -= penetration_axis * (max_separation_distance / axis_len);
        }

        if self.settings.active_edge_mode == ActiveEdgeMode::CollideOnlyWithActive
            && active_edges != 0b111
            && !triangle_degenerate
        {
            let movement = self
                .transform1
                .matrix3
                .transpose()
                .mul_vec3a(self.settings.active_edge_movement_direction);
            // The penetration axis points towards the triangle, so flip the triangle normal.
            let normal = if back_facing {
                triangle_normal
            } else {
                -triangle_normal
            };
            penetration_axis = fix_normal(
                v0,
                v1,
                v2,
                normal,
                active_edges,
                point2,
                penetration_axis,
                movement,
            );
        }

        let t1 = &self.transform1;
        let mut result = CollideShapeResult::new(
            t1.transform_point3a(point1),
            t1.transform_point3a(point2),
            t1.transform_vector3a(penetration_axis),
            penetration_depth,
            self.sub_shape_id1,
            sub_shape_id2,
        );
        if self.settings.collect_faces_mode == CollectFacesMode::CollectFaces {
            self.shape1.supporting_face(
                SubShapeId::EMPTY,
                -penetration_axis,
                self.scale1,
                t1,
                &mut result.shape1_face,
            );
            triangle_face(&mut result, t1, [v0, v1, v2], self.scale_sign2);
        }
        self.collector.add_hit(&result);
    }
}

/// Stores the triangle (in the space of `transform`) as face 2, keeping counter clockwise winding.
fn triangle_face(result: &mut CollideShapeResult, transform: &Affine3A, v: [Vec3A; 3], sign: f32) {
    let face = &mut result.shape2_face;
    face.clear();
    for p in v {
        face.push(transform.transform_point3a(p));
    }
    if sign < 0.0 {
        face.swap(1, 2);
    }
}

/// Closest feature bits (vertex 1..3) to the edges that touch it.
const CLOSEST_FEATURE_TO_ACTIVE_EDGES_MASK: [u8; 7] = [
    0b000, // invalid
    0b101, // vertex 1 -> edge 1 or 3
    0b011, // vertex 2 -> edge 1 or 2
    0b001, // vertices 1 and 2 -> edge 1
    0b110, // vertex 3 -> edge 2 or 3
    0b100, // vertices 1 and 3 -> edge 3
    0b010, // vertices 2 and 3 -> edge 2
];

/// Collides a sphere with triangles analytically.
pub struct CollideSphereVsTriangles<'a, 'c> {
    settings: &'a CollideShapeSettings,
    collector: &'a mut CollideShapeCollector<'c>,
    scale2: Vec3A,
    transform2: Affine3A,
    sphere_center_in2: Vec3A,
    sub_shape_id1: SubShapeId,
    scale_sign2: f32,
    radius: f32,
    radius_plus_max_separation_sq: f32,
}

impl<'a, 'c> CollideSphereVsTriangles<'a, 'c> {
    /// See [`CollideConvexVsTriangles::new`]; the sphere must be uniformly scaled.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shape1: &SphereShape,
        scale1: Vec3A,
        scale2: Vec3A,
        transform1: &Affine3A,
        transform2: &Affine3A,
        sub_shape_id1: SubShapeId,
        settings: &'a CollideShapeSettings,
        collector: &'a mut CollideShapeCollector<'c>,
    ) -> Self {
        debug_assert!(scale_helpers::is_uniform_scale(scale1.abs()));
        let radius = scale1.x.abs() * shape1.radius();
        Self {
            settings,
            collector,
            scale2,
            transform2: *transform2,
            sphere_center_in2: transform2
                .matrix3
                .transpose()
                .mul_vec3a(transform1.translation - transform2.translation),
            sub_shape_id1,
            scale_sign2: inside_out_sign(scale2),
            radius,
            radius_plus_max_separation_sq: square(radius + settings.max_separation_distance),
        }
    }

    pub(crate) fn collector(&self) -> &CollideShapeCollector<'c> {
        self.collector
    }

    /// Sphere center in the (unscaled) space of the triangles and the squared distance within
    /// which they are reported.
    pub(crate) fn sphere_in_space_of2(&self) -> (Vec3A, f32) {
        (self.sphere_center_in2, self.radius_plus_max_separation_sq)
    }

    /// See [`CollideConvexVsTriangles::collide`].
    pub fn collide(
        &mut self,
        v0: Vec3A,
        v1: Vec3A,
        v2: Vec3A,
        active_edges: u8,
        sub_shape_id2: SubShapeId,
    ) {
        // Scale the triangle and make it relative to the sphere center.
        let c = self.sphere_center_in2;
        let v0 = self.scale2 * v0 - c;
        let v1 = self.scale2 * v1 - c;
        let v2 = self.scale2 * v2 - c;

        let triangle_normal = self.scale_sign2 * (v1 - v0).cross(v2 - v0);
        let back_facing = triangle_normal.dot(v0) > 0.0;
        if self.settings.back_face_mode == BackFaceMode::IgnoreBackFaces && back_facing {
            return;
        }

        let (point2, closest_feature) = closest_point_on_triangle::<false>(v0, v1, v2);
        let point2_len_sq = point2.length_squared();
        if point2_len_sq > self.radius_plus_max_separation_sq {
            return;
        }

        let penetration_depth = self.radius - point2_len_sq.sqrt();
        if -penetration_depth >= self.collector.early_out_fraction() {
            return;
        }

        // Push shape 2 away from the sphere center.
        let mut penetration_axis = point2.normalize_or(Vec3A::Y);
        let point1 = self.radius * penetration_axis;

        debug_assert!(closest_feature != 0);
        if self.settings.active_edge_mode == ActiveEdgeMode::CollideOnlyWithActive
            && closest_feature != 0b111
            && active_edges & CLOSEST_FEATURE_TO_ACTIVE_EDGES_MASK[closest_feature as usize] == 0
            && !is_near_zero(triangle_normal, DEGENERATE_NORMAL_SQ)
        {
            // Keep the computed axis if it hinders the movement less than the triangle normal.
            let movement = self
                .transform2
                .matrix3
                .transpose()
                .mul_vec3a(self.settings.active_edge_movement_direction);
            let new_axis = if back_facing {
                triangle_normal
            } else {
                -triangle_normal
            };
            if movement.dot(penetration_axis) * new_axis.length() >= movement.dot(new_axis) {
                penetration_axis = new_axis;
            }
        }

        let t2 = &self.transform2;
        let mut result = CollideShapeResult::new(
            t2.transform_point3a(c + point1),
            t2.transform_point3a(c + point2),
            t2.transform_vector3a(penetration_axis),
            penetration_depth,
            self.sub_shape_id1,
            sub_shape_id2,
        );
        if self.settings.collect_faces_mode == CollectFacesMode::CollectFaces {
            // A sphere has no supporting face.
            triangle_face(&mut result, t2, [c + v0, c + v1, c + v2], self.scale_sign2);
        }
        self.collector.add_hit(&result);
    }
}

/// Casts a convex shape against triangles.
pub struct CastConvexVsTriangles<'a, 'c> {
    shape_cast: &'a ShapeCast<'a>,
    shape1: &'a dyn ConvexShape,
    settings: &'a ShapeCastSettings,
    center_of_mass_transform2: Affine3A,
    scale: Vec3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    collector: &'a mut CastShapeCollector<'c>,
    support: Option<ShapeSupport<'a>>,
    scale_sign: f32,
}

impl<'a, 'c> CastConvexVsTriangles<'a, 'c> {
    /// `shape_cast` is relative to the triangles (scaled by `scale`), which
    /// `center_of_mass_transform2` places in world space. The cast shape must be convex.
    pub fn new(
        shape_cast: &'a ShapeCast<'a>,
        settings: &'a ShapeCastSettings,
        scale: Vec3A,
        center_of_mass_transform2: &Affine3A,
        sub_shape_id_creator1: SubShapeIdCreator,
        collector: &'a mut CastShapeCollector<'c>,
    ) -> Self {
        Self {
            shape_cast,
            shape1: shape_cast
                .shape
                .as_convex()
                .expect("only convex shapes can be cast against triangles"),
            settings,
            center_of_mass_transform2: *center_of_mass_transform2,
            scale,
            sub_shape_id_creator1,
            collector,
            support: None,
            scale_sign: inside_out_sign(scale),
        }
    }

    pub(crate) fn collector(&self) -> &CastShapeCollector<'c> {
        self.collector
    }

    /// Casts against one counter clockwise triangle (see [`CollideConvexVsTriangles::collide`]).
    pub fn cast(
        &mut self,
        v0: Vec3A,
        v1: Vec3A,
        v2: Vec3A,
        active_edges: u8,
        sub_shape_id2: SubShapeId,
    ) {
        let (v0, v1, v2) = (self.scale * v0, self.scale * v1, self.scale * v2);
        let triangle_normal = self.scale_sign * (v1 - v0).cross(v2 - v0);
        let back_facing = triangle_normal.dot(self.shape_cast.direction) > 0.0;
        if self.settings.back_face_mode_triangles == BackFaceMode::IgnoreBackFaces && back_facing {
            return;
        }

        let triangle = TriangleConvexSupport::new(v0, v1, v2);
        let (shape1, cast_scale) = (self.shape1, self.shape_cast.scale);
        let mode = if self.settings.use_shrunken_shape_and_convex_radius {
            SupportMode::ExcludeConvexRadius
        } else {
            SupportMode::Default
        };
        let support = self
            .support
            .get_or_insert_with(|| shape1.support_function(mode, cast_scale));

        let mut epa = EpaPenetrationDepth::default();
        let mut fraction = self.collector.early_out_fraction();
        let (mut point_a, mut point_b, mut contact_normal) =
            (Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO);
        if !epa.cast_shape(
            &self.shape_cast.center_of_mass_start,
            self.shape_cast.direction,
            self.settings.collision_tolerance,
            self.settings.penetration_tolerance,
            &*support,
            &triangle,
            support.convex_radius() + self.settings.extra_convex_radius,
            0.0,
            self.settings.return_deepest_point,
            &mut fraction,
            &mut point_a,
            &mut point_b,
            &mut contact_normal,
        ) {
            return;
        }

        if self.settings.active_edge_mode == ActiveEdgeMode::CollideOnlyWithActive
            && active_edges != 0b111
            && !is_near_zero(triangle_normal, DEGENERATE_NORMAL_SQ)
        {
            let movement = self
                .center_of_mass_transform2
                .matrix3
                .transpose()
                .mul_vec3a(self.settings.active_edge_movement_direction);
            let normal = if back_facing {
                triangle_normal
            } else {
                -triangle_normal
            };
            contact_normal = fix_normal(
                v0,
                v1,
                v2,
                normal,
                active_edges,
                point_b,
                contact_normal,
                movement,
            );
        }

        let t2 = self.center_of_mass_transform2;
        let mut result = ShapeCastResult::new(
            fraction,
            t2.transform_point3a(point_a),
            t2.transform_point3a(point_b),
            t2.transform_vector3a(contact_normal),
            back_facing,
            self.sub_shape_id_creator1.id(),
            sub_shape_id2,
        );
        if fraction == 0.0 && -result.penetration_depth >= self.collector.early_out_fraction() {
            return;
        }

        if self.settings.collect_faces_mode == CollectFacesMode::CollectFaces {
            let mut transform_1_to_2 = self.shape_cast.center_of_mass_start;
            transform_1_to_2.translation += fraction * self.shape_cast.direction;
            self.shape1.supporting_face(
                SubShapeId::EMPTY,
                transform_1_to_2
                    .matrix3
                    .transpose()
                    .mul_vec3a(-contact_normal),
                self.shape_cast.scale,
                &(t2 * transform_1_to_2),
                &mut result.shape1_face,
            );
            let face = &mut result.shape2_face;
            face.clear();
            for p in [v0, v1, v2] {
                face.push(t2.transform_point3a(p));
            }
            if self.scale_sign < 0.0 {
                face.swap(1, 2);
            }
        }
        self.collector.add_hit(&result);
    }
}

/// Casts a sphere against triangles analytically.
pub struct CastSphereVsTriangles<'a, 'c> {
    start: Vec3A,
    direction: Vec3A,
    radius: f32,
    settings: &'a ShapeCastSettings,
    center_of_mass_transform2: Affine3A,
    scale: Vec3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    collector: &'a mut CastShapeCollector<'c>,
    scale_sign: f32,
}

impl<'a, 'c> CastSphereVsTriangles<'a, 'c> {
    /// See [`CastConvexVsTriangles::new`]; the cast shape must be a sphere.
    pub fn new(
        shape_cast: &ShapeCast,
        settings: &'a ShapeCastSettings,
        scale: Vec3A,
        center_of_mass_transform2: &Affine3A,
        sub_shape_id_creator1: SubShapeIdCreator,
        collector: &'a mut CastShapeCollector<'c>,
    ) -> Self {
        let sphere = shape_cast
            .shape
            .downcast_ref::<SphereShape>()
            .expect("cast shape must be a sphere");
        Self {
            start: shape_cast.center_of_mass_start.translation,
            direction: shape_cast.direction,
            radius: sphere.radius() * shape_cast.scale.x.abs() + settings.extra_convex_radius,
            settings,
            center_of_mass_transform2: *center_of_mass_transform2,
            scale,
            sub_shape_id_creator1,
            collector,
            scale_sign: inside_out_sign(scale),
        }
    }

    pub(crate) fn collector(&self) -> &CastShapeCollector<'c> {
        self.collector
    }

    /// Start of the sweep and radius of the sphere (including extra convex radius).
    pub(crate) fn sphere(&self) -> (Vec3A, f32) {
        (self.start, self.radius)
    }

    fn add_hit(
        &mut self,
        back_facing: bool,
        sub_shape_id2: SubShapeId,
        fraction: f32,
        contact_point_a: Vec3A,
        contact_point_b: Vec3A,
        contact_normal: Vec3A,
    ) {
        let t2 = &self.center_of_mass_transform2;
        // A sphere touches in a single point, so no faces are collected.
        let result = ShapeCastResult::new(
            fraction,
            t2.transform_point3a(self.start + contact_point_a),
            t2.transform_point3a(self.start + contact_point_b),
            t2.transform_vector3a(contact_normal),
            back_facing,
            self.sub_shape_id_creator1.id(),
            sub_shape_id2,
        );
        self.collector.add_hit(&result);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_hit_with_active_edge_detection(
        &mut self,
        v: [Vec3A; 3],
        back_facing: bool,
        triangle_normal: Vec3A,
        active_edges: u8,
        sub_shape_id2: SubShapeId,
        fraction: f32,
        contact_point_a: Vec3A,
        contact_point_b: Vec3A,
        contact_normal: Vec3A,
    ) {
        let mut normal = contact_normal;
        if self.settings.active_edge_mode == ActiveEdgeMode::CollideOnlyWithActive
            && active_edges != 0b111
            && !is_near_zero(triangle_normal, DEGENERATE_NORMAL_SQ)
        {
            let movement = self
                .center_of_mass_transform2
                .matrix3
                .transpose()
                .mul_vec3a(self.settings.active_edge_movement_direction);
            let n = if back_facing {
                triangle_normal
            } else {
                -triangle_normal
            };
            normal = fix_normal(
                v[0],
                v[1],
                v[2],
                n,
                active_edges,
                contact_point_b,
                contact_normal,
                movement,
            );
        }
        self.add_hit(
            back_facing,
            sub_shape_id2,
            fraction,
            contact_point_a,
            contact_point_b,
            normal,
        );
    }

    /// Ray (from the origin) vs the side of the cylinder `a`-`b`, caps excluded. `f32::MAX` on a miss.
    fn ray_cylinder(direction: Vec3A, a: Vec3A, b: Vec3A, radius: f32) -> f32 {
        let axis = b - a;
        let start = -a;
        let start_dot_axis = start.dot(axis);
        let direction_dot_axis = direction.dot(axis);
        let end_dot_axis = start_dot_axis + direction_dot_axis;
        if start_dot_axis < 0.0 && end_dot_axis < 0.0 {
            return f32::MAX;
        }
        let axis_len_sq = axis.length_squared();
        if start_dot_axis > axis_len_sq && end_dot_axis > axis_len_sq {
            return f32::MAX;
        }
        // |x - (x . axis) axis / |axis|^2| = radius for x = start + t * direction, with the
        // factors 2 of b and the quadratic formula cancelled out.
        let qa = axis_len_sq * direction.length_squared() - square(direction_dot_axis);
        if qa.abs() < 1.0e-6 {
            // Parallel to the axis: either a hit at 0 or on a vertex.
            return f32::MAX;
        }
        let qb = axis_len_sq * start.dot(direction) - direction_dot_axis * start_dot_axis;
        let qc = axis_len_sq * (start.length_squared() - square(radius)) - square(start_dot_axis);
        let det = qb * qb - qa * qc;
        if det < 0.0 {
            return f32::MAX;
        }
        let t = -(qb + det.sqrt()) / qa;
        if !(0.0..=1.0).contains(&t) {
            return f32::MAX;
        }
        let along = start_dot_axis + t * direction_dot_axis;
        if along < 0.0 || along > axis_len_sq {
            return f32::MAX;
        }
        t
    }

    /// Casts against one counter clockwise triangle (see [`CollideConvexVsTriangles::collide`]).
    pub fn cast(
        &mut self,
        v0: Vec3A,
        v1: Vec3A,
        v2: Vec3A,
        active_edges: u8,
        sub_shape_id2: SubShapeId,
    ) {
        // Scale the triangle and make it relative to the start of the cast.
        let v0 = self.scale * v0 - self.start;
        let v1 = self.scale * v1 - self.start;
        let v2 = self.scale * v2 - self.start;
        let v = [v0, v1, v2];

        let mut triangle_normal = self.scale_sign * (v1 - v0).cross(v2 - v0);
        let triangle_normal_len = triangle_normal.length();
        let triangle_degenerate = triangle_normal_len < 1.0e-6;
        if !triangle_degenerate {
            triangle_normal /= triangle_normal_len;
        }

        let normal_dot_direction = triangle_normal.dot(self.direction);
        let back_facing = normal_dot_direction > 0.0;
        if self.settings.back_face_mode_triangles == BackFaceMode::IgnoreBackFaces && back_facing {
            return;
        }

        // A degenerate triangle has no plane, so only test for an initial overlap.
        if v0.dot(triangle_normal).abs() <= self.radius || triangle_degenerate {
            let (q, _) = closest_point_on_triangle::<false>(v0, v1, v2);
            let q_len_sq = q.length_squared();
            if q_len_sq <= square(self.radius) {
                let q_len = q_len_sq.sqrt();
                let penetration_depth = self.radius - q_len;
                if -penetration_depth >= self.collector.early_out_fraction() {
                    return;
                }
                let contact_normal = if q_len > 0.0 { q / q_len } else { Vec3A::Y };
                let contact_point_a = q + contact_normal * penetration_depth;
                self.add_hit_with_active_edge_detection(
                    v,
                    back_facing,
                    triangle_normal,
                    active_edges,
                    sub_shape_id2,
                    0.0,
                    contact_point_a,
                    q,
                    contact_normal,
                );
                return;
            }
        } else {
            let abs_normal_dot_direction = normal_dot_direction.abs();
            if abs_normal_dot_direction > 1.0e-6 {
                // The point of the sphere that reaches the triangle's plane first.
                let d = normal_dot_direction.signum() * self.radius * triangle_normal;
                let plane_intersection = (v0 - d).dot(triangle_normal) / normal_dot_direction;

                // The plane is reached before the sweep starts or after it ends.
                if plane_intersection * abs_normal_dot_direction < -self.radius
                    || plane_intersection >= self.collector.early_out_fraction()
                {
                    return;
                }

                // Interior hits are only possible while sweeping.
                if plane_intersection >= 0.0 {
                    let p = d + plane_intersection * self.direction;
                    let (u, bv, w, ok) = barycentric_triangle(v0 - p, v1 - p, v2 - p);
                    if ok && u >= 0.0 && bv >= 0.0 && w >= 0.0 {
                        let normal = if back_facing {
                            triangle_normal
                        } else {
                            -triangle_normal
                        };
                        self.add_hit(back_facing, sub_shape_id2, plane_intersection, p, p, normal);
                        return;
                    }
                }
            }
        }

        // Edges and vertices.
        let dir = self.direction;
        let r = self.radius;
        let fraction = Self::ray_cylinder(dir, v0, v1, r)
            .min(Self::ray_cylinder(dir, v1, v2, r))
            .min(Self::ray_cylinder(dir, v2, v0, r))
            .min(ray_sphere(Vec3A::ZERO, dir, v0, r))
            .min(ray_sphere(Vec3A::ZERO, dir, v1, r))
            .min(ray_sphere(Vec3A::ZERO, dir, v2, r));
        debug_assert!(fraction >= 0.0);
        if fraction < self.collector.early_out_fraction() {
            let p = fraction * dir;
            let (q, _) = closest_point_on_triangle::<false>(v0 - p, v1 - p, v2 - p);
            // For long casts p can end up on the plane with q zero; fall back to the triangle
            // normal, or the cast direction when the triangle has none.
            let fallback = if triangle_degenerate {
                dir
            } else if back_facing {
                triangle_normal
            } else {
                -triangle_normal
            };
            let contact_normal = q.normalize_or(fallback);
            let contact_point = p + q;
            self.add_hit_with_active_edge_detection(
                v,
                back_facing,
                triangle_normal,
                active_edges,
                sub_shape_id2,
                fraction,
                contact_point,
                contact_point,
                contact_normal,
            );
        }
    }
}
