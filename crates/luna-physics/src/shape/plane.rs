//! An infinite plane; the negative half space is solid.

use std::ops::ControlFlow;
use std::sync::Arc;

use crate::collision::{
    BackFaceMode, CastRayCollector, CastShapeCollector, CollectFacesMode, CollidePointCollector,
    CollidePointResult, CollideShapeCollector, CollideShapeResult, CollideShapeSettings,
    DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast, ShapeCastResult,
    ShapeCastSettings, ShapeFilter, reversed_cast_shape, reversed_collide_shape,
};
use crate::geometry::{AABox, ConvexObject, Plane};
use crate::material::{MaterialRef, material_or_default};
use crate::math::{Affine3A, Quat, Vec3A, inverse_rotation_translation, pre_translated};
use crate::shape::{
    ConvexShape, MassProperties, Shape, ShapeError, ShapeResult, ShapeSettings, ShapeStats,
    ShapeSubType, ShapeType, SubShapeId, SubShapeIdCreator, SupportFunction, SupportMode,
    SupportingFace, TriangleSink, scale_helpers,
};

/// Default half extent of a plane's bounding box.
pub const DEFAULT_PLANE_HALF_EXTENT: f32 = 1000.0;

/// Settings for a [`PlaneShape`].
#[derive(Clone, Debug)]
pub struct PlaneShapeSettings {
    /// The negative half space is solid. The normal must be normalized.
    pub plane: Plane,
    pub material: Option<MaterialRef>,
    /// The bounds run from `-half_extent` to `half_extent`; keep it small for the broad phase.
    pub half_extent: f32,
    pub user_data: u64,
}

impl PlaneShapeSettings {
    pub fn new(plane: Plane) -> Self {
        Self {
            plane,
            material: None,
            half_extent: DEFAULT_PLANE_HALF_EXTENT,
            user_data: 0,
        }
    }
}

impl ShapeSettings for PlaneShapeSettings {
    fn create(&self) -> ShapeResult {
        if (self.plane.normal().length_squared() - 1.0).abs() > 1.0e-6 {
            return Err(ShapeError::new("Plane normal needs to be normalized!"));
        }
        let mut shape = PlaneShape::new(self.plane, self.half_extent);
        shape.material = self.material.clone();
        shape.user_data = self.user_data;
        Ok(Arc::new(shape))
    }
}

/// A plane whose negative half space is solid. It can only be used by static or kinematic
/// bodies; collisions outside its bounds (`half_extent`) are not found.
#[derive(Clone, Debug)]
pub struct PlaneShape {
    pub(super) plane: Plane,
    pub(super) half_extent: f32,
    pub(super) local_bounds: AABox,
    pub(super) material: Option<MaterialRef>,
    pub(super) user_data: u64,
}

/// Two unit vectors perpendicular to `normal` and each other.
fn orthogonal_basis(normal: Vec3A) -> (Vec3A, Vec3A) {
    let perp1 = normal.cross(Vec3A::Y).normalize_or(Vec3A::X);
    let perp2 = perp1.cross(normal).normalize();
    (normal.cross(perp2), perp2)
}

impl PlaneShape {
    pub fn new(plane: Plane, half_extent: f32) -> Self {
        let mut shape = Self {
            plane,
            half_extent,
            local_bounds: AABox::EMPTY,
            material: None,
            user_data: 0,
        };
        for v in shape.vertices() {
            shape.local_bounds.encapsulate(v);
            shape
                .local_bounds
                .encapsulate(v - half_extent * plane.normal());
        }
        shape
    }

    pub fn plane(&self) -> &Plane {
        &self.plane
    }

    pub fn half_extent(&self) -> f32 {
        self.half_extent
    }

    /// Corners of the square of size `2 * half_extent` on the plane.
    fn vertices(&self) -> [Vec3A; 4] {
        let normal = self.plane.normal();
        let (perp1, perp2) = orthogonal_basis(normal);
        let (perp1, perp2) = (perp1 * self.half_extent, perp2 * self.half_extent);
        let point = -normal * self.plane.constant();
        [
            point + perp1 + perp2,
            point + perp1 - perp2,
            point - perp1 - perp2,
            point - perp1 + perp2,
        ]
    }

    /// Vertices in the winding that keeps the front side facing out under `scale`.
    fn oriented_vertices(&self, scale: Vec3A) -> [Vec3A; 4] {
        let mut v = self.vertices();
        if scale_helpers::is_inside_out(scale) {
            v.swap(0, 3);
            v.swap(1, 2);
        }
        v
    }
}

impl Shape for PlaneShape {
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        super::soft_body_vertices::plane(
            self,
            com_transform,
            scale,
            vertices,
            colliding_shape_index,
        );
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::Plane
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::Plane
    }
    fn user_data(&self) -> u64 {
        self.user_data
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }
    fn must_be_static(&self) -> bool {
        true
    }
    fn local_bounds(&self) -> AABox {
        self.local_bounds
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        0
    }
    fn inner_radius(&self) -> f32 {
        0.0
    }
    /// A plane is always static, so it has no mass.
    fn mass_properties(&self) -> MassProperties {
        MassProperties::default()
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, _id: SubShapeId) -> &MaterialRef {
        material_or_default(&self.material)
    }
    fn surface_normal(&self, _id: SubShapeId, _p: Vec3A) -> Vec3A {
        self.plane.normal()
    }
    fn supporting_face(
        &self,
        _id: SubShapeId,
        _direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        out.clear();
        let com = *com_transform * Affine3A::from_scale(scale.into());
        for v in self.oriented_vertices(scale) {
            out.push(com.transform_point3a(v));
        }
    }
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        // Starting inside the solid half space hits immediately.
        let distance = self.plane.signed_distance(ray.origin);
        if distance <= 0.0 {
            hit.fraction = 0.0;
            hit.sub_shape_id2 = id_creator.id();
            return true;
        }
        let dot = ray.direction.dot(self.plane.normal());
        if dot == 0.0 {
            return false;
        }
        let fraction = -distance / dot;
        if fraction >= 0.0 && fraction < hit.fraction {
            hit.fraction = fraction;
            hit.sub_shape_id2 = id_creator.id();
            return true;
        }
        false
    }
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        let distance = self.plane.signed_distance(ray.origin);
        if settings.treat_convex_as_solid && distance <= 0.0 && collector.early_out_fraction() > 0.0
        {
            collector.add_hit(&RayCastResult {
                fraction: 0.0,
                sub_shape_id2: id_creator.id(),
                ..Default::default()
            });
        }
        let dot = ray.direction.dot(self.plane.normal());
        if dot != 0.0
            && (settings.back_face_mode_convex == BackFaceMode::CollideWithBackFaces || dot < 0.0)
        {
            let fraction = -distance / dot;
            if fraction >= 0.0 && fraction < collector.early_out_fraction() {
                collector.add_hit(&RayCastResult {
                    fraction,
                    sub_shape_id2: id_creator.id(),
                    ..Default::default()
                });
            }
        }
    }
    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if filter.should_collide(self, id_creator.id()) && self.plane.signed_distance(point) < 0.0 {
            collector.add_hit(&CollidePointResult {
                sub_shape_id2: id_creator.id(),
                ..Default::default()
            });
        }
    }
    fn get_triangles(
        &self,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        let com = Affine3A::from_rotation_translation(rotation, position_com.into())
            * Affine3A::from_scale(scale.into());
        let v = self
            .oriented_vertices(scale)
            .map(|v| com.transform_point3a(v));
        let material = self.material(SubShapeId::EMPTY);
        if sink(&[v[0], v[1], v[2]], material) == ControlFlow::Continue(()) {
            let _ = sink(&[v[0], v[2], v[3]], material);
        }
    }
    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 0,
        }
    }
    fn volume(&self) -> f32 {
        0.0
    }
}

fn plane_shape(shape: &dyn Shape) -> &PlaneShape {
    shape
        .downcast_ref::<PlaneShape>()
        .expect("shape must be a plane")
}

/// A face on `plane` (in world space) around the projection of `shape_com`, large enough to
/// cover the convex shape but much smaller than the plane's own face (for precision).
fn plane_face_near(
    shape: &dyn ConvexShape,
    shape_com: Vec3A,
    plane: &Plane,
    plane_to_world: &Affine3A,
    out: &mut SupportingFace,
) {
    let world_plane = plane.transformed(plane_to_world);
    let center = world_plane.project_point_on_plane(shape_com);
    let (perp1, perp2) = orthogonal_basis(world_plane.normal());
    let size = shape.local_bounds().size().length();
    let (perp1, perp2) = (perp1 * size, perp2 * size);
    out.clear();
    out.push(center + perp1 + perp2);
    out.push(center + perp1 - perp2);
    out.push(center - perp1 - perp2);
    out.push(center - perp1 + perp2);
}

#[allow(clippy::too_many_arguments)]
fn collide_convex_vs_plane(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    _filter: &dyn ShapeFilter,
) {
    let convex = shape1.as_convex().expect("shape 1 must be convex");
    let scaled_plane = plane_shape(shape2).plane.scaled(scale2);
    let plane = scaled_plane.transformed(&(inverse_rotation_translation(transform1) * *transform2));
    let normal = plane.normal();

    let support = convex.support_function(SupportMode::Default, scale1);
    let support_point = support.support(-normal);
    let signed_distance = plane.signed_distance(support_point);
    let convex_radius = support.convex_radius();
    let penetration_depth = -signed_distance + convex_radius;
    if penetration_depth <= -settings.max_separation_distance {
        return;
    }
    let mut result = CollideShapeResult::new(
        transform1.transform_point3a(support_point - normal * convex_radius),
        transform1.transform_point3a(support_point - normal * signed_distance),
        transform1.transform_vector3a(-normal),
        penetration_depth,
        id_creator1.id(),
        id_creator2.id(),
    );
    if settings.collect_faces_mode == CollectFacesMode::CollectFaces {
        convex.supporting_face(
            SubShapeId::EMPTY,
            normal,
            scale1,
            transform1,
            &mut result.shape1_face,
        );
        if !result.shape1_face.is_empty() {
            plane_face_near(
                convex,
                transform1.translation,
                &scaled_plane,
                transform2,
                &mut result.shape2_face,
            );
        }
    }
    collector.add_hit(&result);
}

#[allow(clippy::too_many_arguments)]
fn cast_convex_vs_plane(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    _filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let convex = shape_cast
        .shape
        .as_convex()
        .expect("cast shape must be convex");
    // The cast is relative to the plane's center of mass, so only the scale applies.
    let plane = plane_shape(shape).plane.scaled(scale);
    let normal = plane.normal();

    let support = convex.support_function(SupportMode::Default, shape_cast.scale);
    let start = &shape_cast.center_of_mass_start;
    let normal_in_convex_space = start.matrix3.transpose() * normal;
    let support_point = start.transform_point3a(support.support(-normal_in_convex_space));
    let signed_distance = plane.signed_distance(support_point);
    let convex_radius = support.convex_radius() + settings.extra_convex_radius;
    let penetration_depth = -signed_distance + convex_radius;
    let dot = shape_cast.direction.dot(normal);

    let (com_hit, fraction, point1, point2);
    if penetration_depth > 0.0 {
        if settings.back_face_mode_convex == BackFaceMode::IgnoreBackFaces && dot > 0.0 {
            return;
        }
        if penetration_depth <= -collector.early_out_fraction() {
            return;
        }
        fraction = 0.0;
        com_hit = *transform2;
        point1 = transform2.transform_point3a(support_point - normal * convex_radius);
        point2 = transform2.transform_point3a(support_point - normal * signed_distance);
    } else if dot < 0.0 {
        fraction = penetration_depth / dot;
        if fraction >= collector.early_out_fraction() {
            return;
        }
        // The cast direction is in the plane's space, so it rotates with the plane.
        com_hit = pre_translated(transform2, fraction * shape_cast.direction);
        point1 = com_hit.transform_point3a(support_point - normal * convex_radius);
        point2 = point1;
    } else {
        // Moving away from the plane.
        return;
    }

    let mut result = ShapeCastResult::new(
        fraction,
        point1,
        point2,
        com_hit.transform_vector3a(-normal),
        dot > 0.0,
        id_creator1.id(),
        id_creator2.id(),
    );
    if settings.collect_faces_mode == CollectFacesMode::CollectFaces {
        let shape_to_world = com_hit * *start;
        convex.supporting_face(
            SubShapeId::EMPTY,
            normal_in_convex_space,
            shape_cast.scale,
            &shape_to_world,
            &mut result.shape1_face,
        );
        if !result.shape1_face.is_empty() {
            plane_face_near(
                convex,
                shape_to_world.translation,
                &plane,
                transform2,
                &mut result.shape2_face,
            );
        }
    }
    collector.add_hit(&result);
}

pub(crate) fn register(table: &mut DispatchTable) {
    for s in ShapeSubType::CONVEX {
        table.register_collide(s, ShapeSubType::Plane, collide_convex_vs_plane);
        table.register_cast(s, ShapeSubType::Plane, cast_convex_vs_plane);
        table.register_collide(ShapeSubType::Plane, s, reversed_collide_shape);
        table.register_cast(ShapeSubType::Plane, s, reversed_cast_shape);
    }
}
