//! A shape whose center of mass is moved without changing its geometry.

use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast,
    ShapeCastSettings, ShapeFilter, cast_shape_vs_shape_local_space, collide_shape_vs_shape,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, Vec3A, pre_translated};
use crate::shape::{
    DecoratedShape, MassProperties, Shape, ShapeRef, ShapeResult, ShapeSettings, ShapeSource,
    ShapeStats, ShapeSubType, ShapeType, SubShapeId, SubShapeIdCreator, SupportingFace,
    TriangleSink,
};

/// Settings for an [`OffsetCenterOfMassShape`].
#[derive(Clone, Debug)]
pub struct OffsetCenterOfMassShapeSettings {
    pub inner_shape: ShapeSource,
    /// Added to the inner shape's center of mass.
    pub offset: Vec3A,
    pub user_data: u64,
}

impl OffsetCenterOfMassShapeSettings {
    pub fn new(offset: Vec3A, inner_shape: impl Into<ShapeSource>) -> Self {
        Self {
            inner_shape: inner_shape.into(),
            offset,
            user_data: 0,
        }
    }
}

impl ShapeSettings for OffsetCenterOfMassShapeSettings {
    fn create(&self) -> ShapeResult {
        let mut shape = OffsetCenterOfMassShape::new(self.inner_shape.create()?, self.offset);
        shape.user_data = self.user_data;
        Ok(Arc::new(shape))
    }
}

/// Moves the center of mass of its inner shape by `offset` (e.g. to lower a vehicle's center of
/// mass); the geometry stays where it is.
#[derive(Clone, Debug)]
pub struct OffsetCenterOfMassShape {
    pub(super) inner: ShapeRef,
    pub(super) offset: Vec3A,
    pub(super) user_data: u64,
}

impl OffsetCenterOfMassShape {
    pub fn new(inner: ShapeRef, offset: Vec3A) -> Self {
        Self {
            inner,
            offset,
            user_data: 0,
        }
    }

    pub fn offset(&self) -> Vec3A {
        self.offset
    }

    /// Center of mass transform of the inner shape for this shape's `com_transform` and `scale`.
    fn inner_transform(&self, com_transform: &Affine3A, scale: Vec3A) -> Affine3A {
        pre_translated(com_transform, -scale * self.offset)
    }
}

impl DecoratedShape for OffsetCenterOfMassShape {
    fn inner_shape(&self) -> &ShapeRef {
        &self.inner
    }
}

impl Shape for OffsetCenterOfMassShape {
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        let transform = pre_translated(com_transform, -scale * self.offset);
        self.inner
            .collide_soft_body_vertices(&transform, scale, vertices, colliding_shape_index);
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::Decorated
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::OffsetCenterOfMass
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
        self.inner.center_of_mass() + self.offset
    }
    fn local_bounds(&self) -> AABox {
        let b = self.inner.local_bounds();
        AABox::new(b.min - self.offset, b.max - self.offset)
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.inner.sub_shape_id_bits_recursive()
    }
    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        self.inner
            .world_space_bounds(&self.inner_transform(com_transform, scale), scale)
    }
    fn inner_radius(&self) -> f32 {
        self.inner.inner_radius()
    }
    fn mass_properties(&self) -> MassProperties {
        // Inertia about the shifted center of mass (parallel axis theorem).
        let mut mp = self.inner.mass_properties();
        mp.translate(self.offset);
        mp
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        self.inner.leaf_shape(id)
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.inner.material(id)
    }
    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        self.inner.surface_normal(id, p + self.offset)
    }
    fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        self.inner.supporting_face(
            id,
            direction,
            scale,
            &self.inner_transform(com_transform, scale),
            out,
        );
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
        self.inner
            .cast_ray(&ray.translated(self.offset), id_creator, hit)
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
        self.inner.cast_ray_with_collector(
            &ray.translated(self.offset),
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
            .collide_point(point + self.offset, id_creator, collector, filter);
    }
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        self.inner.get_triangles(
            bounds,
            position_com - rotation * (scale * self.offset),
            rotation,
            scale,
            sink,
        );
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
                position_com - rotation * (scale * self.offset),
                rotation,
                scale,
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
            position_com - rotation * (scale * self.offset),
            rotation,
            scale,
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
        let transform = pre_translated(com_transform, -scale * self.offset);
        self.inner.submerged_volume(&transform, scale, surface)
    }

    fn volume(&self) -> f32 {
        self.inner.volume()
    }
    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        self.inner.is_valid_scale(scale)
    }
    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        self.inner.make_scale_valid(scale)
    }
    fn as_decorated(&self) -> Option<&dyn DecoratedShape> {
        Some(self)
    }
}

fn offset_com(shape: &dyn Shape) -> &OffsetCenterOfMassShape {
    shape
        .downcast_ref::<OffsetCenterOfMassShape>()
        .expect("shape must be an offset center of mass shape")
}

#[allow(clippy::too_many_arguments)]
fn collide_offset_vs_shape(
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
    let s1 = offset_com(shape1);
    collide_shape_vs_shape(
        &*s1.inner,
        shape2,
        scale1,
        scale2,
        &s1.inner_transform(transform1, scale1),
        transform2,
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn collide_shape_vs_offset(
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
    let s2 = offset_com(shape2);
    collide_shape_vs_shape(
        shape1,
        &*s2.inner,
        scale1,
        scale2,
        transform1,
        &s2.inner_transform(transform2, scale2),
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_offset_vs_shape(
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
    let s1 = offset_com(shape_cast.shape);
    let cast = ShapeCast::new(
        &*s1.inner,
        shape_cast.scale,
        s1.inner_transform(&shape_cast.center_of_mass_start, shape_cast.scale),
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
fn cast_shape_vs_offset(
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
    let s2 = offset_com(shape);
    let cast = shape_cast.post_translated(scale * s2.offset);
    cast_shape_vs_shape_local_space(
        &cast,
        settings,
        &*s2.inner,
        scale,
        filter,
        &s2.inner_transform(transform2, scale),
        id_creator1,
        id_creator2,
        collector,
    );
}

pub(crate) fn register(table: &mut DispatchTable) {
    use ShapeSubType::OffsetCenterOfMass as Ocm;
    for s in ShapeSubType::ALL {
        table.register_collide(Ocm, s, collide_offset_vs_shape);
        table.register_collide(s, Ocm, collide_shape_vs_offset);
        table.register_cast(Ocm, s, cast_offset_vs_shape);
        table.register_cast(s, Ocm, cast_shape_vs_offset);
    }
}
