//! A shape with a local rotation and translation.

use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast,
    ShapeCastSettings, ShapeFilter, cast_shape_vs_shape_local_space, collide_shape_vs_shape,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, Quat, Vec3A};
use crate::shape::{
    DecoratedShape, MassProperties, Shape, ShapeRef, ShapeResult, ShapeSettings, ShapeSource,
    ShapeStats, ShapeSubType, ShapeType, SubShapeId, SubShapeIdCreator, SupportingFace,
    TriangleSink, scale_helpers,
};

/// Settings for a [`RotatedTranslatedShape`].
#[derive(Clone, Debug)]
pub struct RotatedTranslatedShapeSettings {
    pub inner_shape: ShapeSource,
    pub position: Vec3A,
    pub rotation: Quat,
    pub user_data: u64,
}

impl RotatedTranslatedShapeSettings {
    pub fn new(position: Vec3A, rotation: Quat, inner_shape: impl Into<ShapeSource>) -> Self {
        Self {
            inner_shape: inner_shape.into(),
            position,
            rotation,
            user_data: 0,
        }
    }
}

impl ShapeSettings for RotatedTranslatedShapeSettings {
    fn create(&self) -> ShapeResult {
        let mut shape =
            RotatedTranslatedShape::new(self.position, self.rotation, self.inner_shape.create()?);
        shape.user_data = self.user_data;
        Ok(Arc::new(shape))
    }
}

/// Places its inner shape at `position` with `rotation`. The shape is centered around its
/// center of mass, so only the rotation is stored.
#[derive(Clone, Debug)]
pub struct RotatedTranslatedShape {
    pub(super) inner: ShapeRef,
    pub(super) center_of_mass: Vec3A,
    pub(super) rotation: Quat,
    pub(super) is_rotation_identity: bool,
    pub(super) user_data: u64,
}

impl RotatedTranslatedShape {
    pub fn new(position: Vec3A, rotation: Quat, inner: ShapeRef) -> Self {
        Self {
            center_of_mass: position + rotation * inner.center_of_mass(),
            rotation,
            is_rotation_identity: rotation.abs_diff_eq(Quat::IDENTITY, 1.0e-6),
            inner,
            user_data: 0,
        }
    }

    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    /// Position of the inner shape's authoring origin.
    pub fn position(&self) -> Vec3A {
        self.center_of_mass - self.rotation * self.inner.center_of_mass()
    }

    fn rotation_transform(&self) -> Affine3A {
        Affine3A::from_quat(self.rotation)
    }

    /// `scale` (of this shape) in the space of the inner shape.
    pub fn transform_scale(&self, scale: Vec3A) -> Vec3A {
        if self.is_rotation_identity || scale_helpers::is_uniform_scale(scale) {
            scale
        } else {
            scale_helpers::rotate_scale(self.rotation, scale)
        }
    }
}

impl DecoratedShape for RotatedTranslatedShape {
    fn inner_shape(&self) -> &ShapeRef {
        &self.inner
    }
}

impl Shape for RotatedTranslatedShape {
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [crate::soft_body::SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        // The inner shape shares our center of mass; the scale is passed on as is.
        let transform = *com_transform * Affine3A::from_quat(self.rotation);
        self.inner
            .collide_soft_body_vertices(&transform, scale, vertices, colliding_shape_index);
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::Decorated
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::RotatedTranslated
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
        self.center_of_mass
    }
    fn local_bounds(&self) -> AABox {
        self.inner
            .local_bounds()
            .transformed(&self.rotation_transform())
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        self.inner.sub_shape_id_bits_recursive()
    }
    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        self.inner.world_space_bounds(
            &(*com_transform * self.rotation_transform()),
            self.transform_scale(scale),
        )
    }
    fn inner_radius(&self) -> f32 {
        self.inner.inner_radius()
    }
    fn mass_properties(&self) -> MassProperties {
        let mut p = self.inner.mass_properties();
        p.rotate(&Mat3A::from_quat(self.rotation));
        p
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        self.inner.leaf_shape(id)
    }
    fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.inner.material(id)
    }
    fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        let normal = self.inner.surface_normal(id, self.rotation.conjugate() * p);
        self.rotation * normal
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
            self.rotation.conjugate() * direction,
            self.transform_scale(scale),
            &(*com_transform * self.rotation_transform()),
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
        let ray = ray.transformed(&Affine3A::from_quat(self.rotation.conjugate()));
        self.inner.cast_ray(&ray, id_creator, hit)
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
        let ray = ray.transformed(&Affine3A::from_quat(self.rotation.conjugate()));
        self.inner
            .cast_ray_with_collector(&ray, settings, id_creator, collector, filter);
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
        self.inner.collide_point(
            self.rotation.conjugate() * point,
            id_creator,
            collector,
            filter,
        );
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
            position_com,
            rotation * self.rotation,
            self.transform_scale(scale),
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
                position_com,
                rotation * self.rotation,
                self.transform_scale(scale),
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
            rotation * self.rotation,
            self.transform_scale(scale),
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
        // The inner shape shares our center of mass; only the rotation differs.
        let transform = *com_transform * Affine3A::from_quat(self.rotation);
        self.inner
            .submerged_volume(&transform, self.transform_scale(scale), surface)
    }

    fn volume(&self) -> f32 {
        self.inner.volume()
    }
    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        if scale_helpers::is_zero_scale(scale) {
            return false;
        }
        if self.is_rotation_identity || scale_helpers::is_uniform_scale(scale) {
            return self.inner.is_valid_scale(scale);
        }
        scale_helpers::can_scale_be_rotated(self.rotation, scale)
            && self
                .inner
                .is_valid_scale(scale_helpers::rotate_scale(self.rotation, scale))
    }
    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        if self.is_rotation_identity || scale_helpers::is_uniform_scale(scale) {
            return self.inner.make_scale_valid(scale);
        }
        if scale_helpers::can_scale_be_rotated(self.rotation, scale) {
            return scale_helpers::rotate_scale(
                self.rotation.conjugate(),
                self.inner
                    .make_scale_valid(scale_helpers::rotate_scale(self.rotation, scale)),
            );
        }
        let abs_uniform = scale_helpers::make_uniform_scale(scale.abs());
        let uniform = scale.signum() * abs_uniform;
        if scale_helpers::can_scale_be_rotated(self.rotation, uniform) {
            return uniform;
        }
        scale.x.signum() * abs_uniform
    }
    fn as_decorated(&self) -> Option<&dyn DecoratedShape> {
        Some(self)
    }
}

fn rotated_translated(shape: &dyn Shape) -> &RotatedTranslatedShape {
    shape
        .downcast_ref::<RotatedTranslatedShape>()
        .expect("shape must be a rotated translated shape")
}

#[allow(clippy::too_many_arguments)]
fn collide_rotated_translated_vs_shape(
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
    let s1 = rotated_translated(shape1);
    collide_shape_vs_shape(
        &*s1.inner,
        shape2,
        s1.transform_scale(scale1),
        scale2,
        &(*transform1 * s1.rotation_transform()),
        transform2,
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn collide_shape_vs_rotated_translated(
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
    let s2 = rotated_translated(shape2);
    collide_shape_vs_shape(
        shape1,
        &*s2.inner,
        scale1,
        s2.transform_scale(scale2),
        transform1,
        &(*transform2 * s2.rotation_transform()),
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn collide_rotated_translated_vs_rotated_translated(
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
    let (s1, s2) = (rotated_translated(shape1), rotated_translated(shape2));
    collide_shape_vs_shape(
        &*s1.inner,
        &*s2.inner,
        s1.transform_scale(scale1),
        s2.transform_scale(scale2),
        &(*transform1 * s1.rotation_transform()),
        &(*transform2 * s2.rotation_transform()),
        id_creator1,
        id_creator2,
        settings,
        collector,
        filter,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_rotated_translated_vs_shape(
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
    let s1 = rotated_translated(shape_cast.shape);
    let cast = ShapeCast::new(
        &*s1.inner,
        s1.transform_scale(shape_cast.scale),
        shape_cast.center_of_mass_start * s1.rotation_transform(),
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
fn cast_shape_vs_rotated_translated(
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
    let s2 = rotated_translated(shape);
    let local = s2.rotation_transform();
    let cast = shape_cast.post_transformed(&Affine3A::from_quat(s2.rotation.conjugate()));
    cast_shape_vs_shape_local_space(
        &cast,
        settings,
        &*s2.inner,
        s2.transform_scale(scale),
        filter,
        &(*transform2 * local),
        id_creator1,
        id_creator2,
        collector,
    );
}

#[allow(clippy::too_many_arguments)]
fn cast_rotated_translated_vs_rotated_translated(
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
    let s1 = rotated_translated(shape_cast.shape);
    let s2 = rotated_translated(shape);
    let local2 = s2.rotation_transform();
    let local2_inv = Affine3A::from_quat(s2.rotation.conjugate());
    let cast = ShapeCast::new(
        &*s1.inner,
        s1.transform_scale(shape_cast.scale),
        local2_inv * shape_cast.center_of_mass_start * s1.rotation_transform(),
        local2_inv.transform_vector3a(shape_cast.direction),
    );
    cast_shape_vs_shape_local_space(
        &cast,
        settings,
        &*s2.inner,
        s2.transform_scale(scale),
        filter,
        &(*transform2 * local2),
        id_creator1,
        id_creator2,
        collector,
    );
}

pub(crate) fn register(table: &mut DispatchTable) {
    use ShapeSubType::RotatedTranslated as Rt;
    for s in ShapeSubType::ALL {
        table.register_collide(Rt, s, collide_rotated_translated_vs_shape);
        table.register_collide(s, Rt, collide_shape_vs_rotated_translated);
        table.register_cast(Rt, s, cast_rotated_translated_vs_shape);
        table.register_cast(s, Rt, cast_shape_vs_rotated_translated);
    }
    table.register_collide(Rt, Rt, collide_rotated_translated_vs_rotated_translated);
    table.register_cast(Rt, Rt, cast_rotated_translated_vs_rotated_translated);
}
