//! A shape scaled by a (possibly non-uniform or negative) scale.

use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast,
    ShapeCastSettings, ShapeFilter, cast_shape_vs_shape_local_space, collide_shape_vs_shape,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A};
use crate::shape::{
    DecoratedShape, MassProperties, Shape, ShapeError, ShapeRef, ShapeResult, ShapeSettings,
    ShapeSource, ShapeStats, ShapeSubType, ShapeType, SubShapeId, SubShapeIdCreator,
    SupportingFace, TriangleSink, scale_helpers,
};

/// Settings for a [`ScaledShape`].
#[derive(Clone, Debug)]
pub struct ScaledShapeSettings {
    pub inner_shape: ShapeSource,
    pub scale: Vec3A,
    pub user_data: u64,
}

impl ScaledShapeSettings {
    pub fn new(inner_shape: impl Into<ShapeSource>, scale: Vec3A) -> Self {
        Self {
            inner_shape: inner_shape.into(),
            scale,
            user_data: 0,
        }
    }
}

impl ShapeSettings for ScaledShapeSettings {
    fn create(&self) -> ShapeResult {
        let inner = self.inner_shape.create()?;
        if scale_helpers::is_zero_scale(self.scale) {
            return Err(ShapeError::new("Can't use zero scale!"));
        }
        if !inner.is_valid_scale(self.scale) {
            return Err(ShapeError::new("Invalid scale"));
        }
        let mut shape = ScaledShape::new(inner, self.scale);
        shape.user_data = self.user_data;
        Ok(Arc::new(shape))
    }
}

/// Scales its inner shape: a point `p` of the inner shape (authoring space) ends up at
/// `scale * p`. Negative scale mirrors the shape.
#[derive(Clone, Debug)]
pub struct ScaledShape {
    pub(super) inner: ShapeRef,
    pub(super) scale: Vec3A,
    pub(super) user_data: u64,
}

impl ScaledShape {
    /// Scaled shape without validation; `scale` must not be zero.
    pub fn new(inner: ShapeRef, scale: Vec3A) -> Self {
        Self {
            inner,
            scale,
            user_data: 0,
        }
    }

    pub fn scale(&self) -> Vec3A {
        self.scale
    }
}

impl DecoratedShape for ScaledShape {
    fn inner_shape(&self) -> &ShapeRef {
        &self.inner
    }
}

impl Shape for ScaledShape {
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        self.inner.collide_soft_body_vertices(
            com_transform,
            scale * self.scale,
            vertices,
            colliding_shape_index,
        );
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::Decorated
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::Scaled
    }
    fn user_data(&self) -> u64 {
        self.user_data
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }
    fn must_be_static(&self) -> bool {
        self.inner.must_be_static()
    }
    fn center_of_mass(&self) -> Vec3A {
        self.scale * self.inner.center_of_mass()
    }
    fn local_bounds(&self) -> AABox {
        self.inner.local_bounds().scaled(self.scale)
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.inner.sub_shape_id_bits_recursive()
    }
    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        self.inner
            .world_space_bounds(com_transform, scale * self.scale)
    }
    fn inner_radius(&self) -> f32 {
        self.scale.min_element() * self.inner.inner_radius()
    }
    fn mass_properties(&self) -> MassProperties {
        let mut p = self.inner.mass_properties();
        p.scale(self.scale);
        p
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        self.inner.leaf_shape(id)
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.inner.material(id)
    }
    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        // Normals transform with the inverse transpose of the scale.
        let normal = self.inner.surface_normal(id, p / self.scale);
        (normal / self.scale).normalize()
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        self.inner
            .supporting_face(id, direction, scale * self.scale, com_transform, out);
    }
    fn sub_shape_user_data(&self, id: SubShapeId) -> u64 {
        self.inner.sub_shape_user_data(id)
    }
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let inv = self.scale.recip();
        self.inner.cast_ray(
            &RayCast::new(inv * ray.origin, inv * ray.direction),
            id_creator,
            hit,
        )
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
        let inv = self.scale.recip();
        self.inner.cast_ray_with_collector(
            &RayCast::new(inv * ray.origin, inv * ray.direction),
            settings,
            id_creator,
            collector,
            filter,
        );
    }
    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        self.inner
            .collide_point(point / self.scale, id_creator, collector, filter);
    }
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        self.inner
            .get_triangles(bounds, position_com, rotation, scale * self.scale, sink);
    }
    fn collect_transformed_shapes(
        &self,
        _this: &ShapeRef,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut dyn crate::collision::CollisionCollector<crate::query::TransformedShape>,
        filter: &dyn ShapeFilter,
    ) {
        if filter.should_collide(self, id_creator.id()) {
            self.inner.collect_transformed_shapes(
                &self.inner,
                bounds,
                position_com,
                rotation,
                scale * self.scale,
                id_creator,
                collector,
                filter,
            );
        }
    }
    fn sub_shape_transformed_shape(
        &self,
        _this: &ShapeRef,
        id: SubShapeId,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
    ) -> (crate::query::TransformedShape, SubShapeId) {
        let ts = crate::shape::placed(
            &self.inner,
            position_com,
            rotation,
            scale * self.scale,
            SubShapeIdCreator::new(),
        );
        (ts, id)
    }
    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>(),
            num_triangles: 0,
        }
    }
    fn submerged_volume(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        surface: &crate::geometry::Plane,
    ) -> crate::shape::SubmergedVolume {
        self.inner
            .submerged_volume(com_transform, scale * self.scale, surface)
    }

    fn volume(&self) -> f32 {
        (self.scale.x * self.scale.y * self.scale.z).abs() * self.inner.volume()
    }
    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        self.inner.is_valid_scale(scale * self.scale)
    }
    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        self.inner.make_scale_valid(self.scale * scale) / self.scale
    }
    fn as_decorated(&self) -> Option<&dyn DecoratedShape> {
        Some(self)
    }
}

fn scaled(shape: &dyn Shape) -> &ScaledShape {
    shape
        .downcast_ref::<ScaledShape>()
        .expect("shape must be a scaled shape")
}

#[allow(clippy::too_many_arguments)]
fn collide_scaled_vs_shape(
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
    filter: &dyn ShapeFilter,
) {
    let s1 = scaled(shape1);
    collide_shape_vs_shape(
        &*s1.inner,
        shape2,
        scale1 * s1.scale,
        scale2,
        transform1,
        transform2,
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn collide_shape_vs_scaled(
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
    filter: &dyn ShapeFilter,
) {
    let s2 = scaled(shape2);
    collide_shape_vs_shape(
        shape1,
        &*s2.inner,
        scale1,
        scale2 * s2.scale,
        transform1,
        transform2,
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_scaled_vs_shape(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let s1 = scaled(shape_cast.shape);
    let cast = ShapeCast::new(
        &*s1.inner,
        shape_cast.scale * s1.scale,
        shape_cast.center_of_mass_start,
        shape_cast.direction,
    );
    cast_shape_vs_shape_local_space(
        &cast,
        settings,
        shape,
        scale,
        filter,
        transform2,
        id_creator1,
        id_creator2,
        collector,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_shape_vs_scaled(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let s2 = scaled(shape);
    cast_shape_vs_shape_local_space(
        shape_cast,
        settings,
        &*s2.inner,
        scale * s2.scale,
        filter,
        transform2,
        id_creator1,
        id_creator2,
        collector,
    );
}

pub(crate) fn register(table: &mut DispatchTable) {
    for s in ShapeSubType::ALL {
        table.register_collide(ShapeSubType::Scaled, s, collide_scaled_vs_shape);
        table.register_collide(s, ShapeSubType::Scaled, collide_shape_vs_scaled);
        table.register_cast(ShapeSubType::Scaled, s, cast_scaled_vs_shape);
        table.register_cast(s, ShapeSubType::Scaled, cast_shape_vs_scaled);
    }
}
