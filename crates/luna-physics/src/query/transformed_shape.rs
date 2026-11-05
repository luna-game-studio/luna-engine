use crate::body::BodyId;
use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollidePointResult,
    CollideShapeCollector, CollideShapeResult, CollideShapeSettings, CollisionCollector,
    CollisionResult, RayCastResult, RayCastSettings, ShapeCast, ShapeCastResult, ShapeCastSettings,
    ShapeFilter, cast_shape_vs_shape_world_space, collide_shape_vs_shape,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::query::RRayCast;
use crate::shape::Shape;
use crate::shape::{ShapeRef, SubShapeId, SubShapeIdCreator};

/// A shape placed in the world: center of mass position, rotation and scale, plus the body it
/// belongs to. A snapshot, so queries can run on it without touching the body.
#[derive(Clone, Debug)]
pub struct TransformedShape {
    pub shape_position_com: RVec3,
    pub shape_rotation: Quat,
    pub shape: ShapeRef,
    pub shape_scale: Vec3A,
    pub body_id: BodyId,
    /// Sub shape id path from the body's root shape down to `shape`.
    pub sub_shape_id_creator: SubShapeIdCreator,
}

impl CollisionResult for TransformedShape {
    const INITIAL_EARLY_OUT_FRACTION: f32 = f32::MAX;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    fn early_out_fraction(&self) -> f32 {
        0.0
    }
}

/// Results that carry the id of the body that was hit.
trait WithBodyId: CollisionResult {
    fn set_body_id(&mut self, id: BodyId);
}

impl WithBodyId for RayCastResult {
    fn set_body_id(&mut self, id: BodyId) {
        self.body_id = id;
    }
}

impl WithBodyId for CollidePointResult {
    fn set_body_id(&mut self, id: BodyId) {
        self.body_id = id;
    }
}

impl WithBodyId for CollideShapeResult {
    fn set_body_id(&mut self, id: BodyId) {
        self.body_id2 = id;
    }
}

impl WithBodyId for ShapeCastResult {
    fn set_body_id(&mut self, id: BodyId) {
        self.body_id2 = id;
    }
}

/// Stamps the body id on hits coming out of a shape and forwards them (shapes don't know their body).
struct StampBodyId<'a, R> {
    inner: &'a mut dyn CollisionCollector<R>,
    body_id: BodyId,
}

impl<R: WithBodyId> CollisionCollector<R> for StampBodyId<'_, R> {
    fn add_hit(&mut self, hit: &R) {
        let mut hit = hit.clone();
        hit.set_body_id(self.body_id);
        self.inner.add_hit(&hit);
    }
    fn early_out_fraction(&self) -> f32 {
        self.inner.early_out_fraction()
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.inner.reset_early_out_fraction(fraction);
    }
}

impl TransformedShape {
    pub fn new(
        position_com: RVec3,
        rotation: Quat,
        shape: ShapeRef,
        body_id: BodyId,
        sub_shape_id_creator: SubShapeIdCreator,
    ) -> Self {
        Self {
            shape_position_com: position_com,
            shape_rotation: rotation,
            shape,
            shape_scale: Vec3A::ONE,
            body_id,
            sub_shape_id_creator,
        }
    }

    /// Center of mass transform (translation in single precision).
    pub fn center_of_mass_transform(&self) -> Affine3A {
        Affine3A::from_rotation_translation(
            self.shape_rotation,
            to_vec3a(self.shape_position_com).into(),
        )
    }

    /// A world point in shape space (before scale).
    fn to_local(&self, p: RVec3) -> Vec3A {
        self.shape_rotation.inverse() * to_vec3a(p - self.shape_position_com)
    }

    /// Transform of the shape's own origin, scale included (translation in single precision).
    pub fn world_transform(&self) -> Affine3A {
        let scale = self.shape_scale;
        let translation = self.shape_position_com
            - to_rvec3(self.shape_rotation * (scale * self.shape.center_of_mass()));
        Affine3A::from_scale_rotation_translation(
            scale.into(),
            self.shape_rotation,
            to_vec3a(translation).into(),
        )
    }

    /// Places the shape's origin at `position` with `rotation` and `scale`.
    pub fn set_world_transform(&mut self, position: RVec3, rotation: Quat, scale: Vec3A) {
        self.shape_position_com =
            position + to_rvec3(rotation * (scale * self.shape.center_of_mass()));
        self.shape_rotation = rotation;
        self.shape_scale = scale;
    }

    /// Same, from a matrix holding rotation, scale (possibly negative) and translation.
    pub fn set_world_transform_matrix(&mut self, m: &Affine3A) {
        let (scale, rotation, translation) = m.to_scale_rotation_translation();
        self.set_world_transform(to_rvec3(translation.into()), rotation, scale.into());
    }

    pub fn world_space_bounds(&self) -> AABox {
        self.shape
            .world_space_bounds(&self.center_of_mass_transform(), self.shape_scale)
    }

    /// Reports the leaf shapes (compounds and decorators split) whose bounds may overlap the
    /// world box `bounds`, placed in the world and carrying this shape's body id.
    pub fn collect_transformed_shapes(
        &self,
        bounds: &AABox,
        collector: &mut dyn CollisionCollector<TransformedShape>,
        filter: &dyn ShapeFilter,
    ) {
        /// Moves the leaves from shape space into the world (in `RVec3`, so far from the origin
        /// they keep their precision) and stamps the body id.
        struct ToWorld<'a> {
            inner: &'a mut dyn CollisionCollector<TransformedShape>,
            position_com: RVec3,
            body_id: BodyId,
        }
        impl CollisionCollector<TransformedShape> for ToWorld<'_> {
            fn add_hit(&mut self, hit: &TransformedShape) {
                let mut hit = hit.clone();
                hit.shape_position_com += self.position_com;
                hit.body_id = self.body_id;
                self.inner.add_hit(&hit);
            }
            fn early_out_fraction(&self) -> f32 {
                self.inner.early_out_fraction()
            }
            fn reset_early_out_fraction(&mut self, fraction: f32) {
                self.inner.reset_early_out_fraction(fraction);
            }
        }
        let mut local_bounds = *bounds;
        local_bounds.translate(-to_vec3a(self.shape_position_com));
        self.shape.collect_transformed_shapes(
            &self.shape,
            &local_bounds,
            Vec3A::ZERO,
            self.shape_rotation,
            self.shape_scale,
            self.sub_shape_id_creator,
            &mut ToWorld {
                inner: collector,
                position_com: self.shape_position_com,
                body_id: self.body_id,
            },
            filter,
        );
    }

    /// The direct child of this shape that `id` (relative to this shape) leads to, placed in the
    /// world, and the rest of the id. A leaf gives itself and an empty remainder. The result has
    /// no body id and an empty sub shape id creator.
    pub fn sub_shape_transformed_shape(&self, id: SubShapeId) -> (TransformedShape, SubShapeId) {
        let (mut ts, remainder) = self.shape.sub_shape_transformed_shape(
            &self.shape,
            id,
            Vec3A::ZERO,
            self.shape_rotation,
            self.shape_scale,
        );
        ts.shape_position_com += self.shape_position_com;
        (ts, remainder)
    }

    /// The part of `id` below this shape (drops the bits that lead from the body root to here).
    pub fn make_sub_shape_id_relative_to_shape(&self, id: SubShapeId) -> SubShapeId {
        let bits = self.sub_shape_id_creator.num_bits_written();
        if bits == 0 {
            return id;
        }
        let (root, rest) = id.pop_id(bits);
        debug_assert_eq!(
            root,
            self.sub_shape_id_creator.id().value() & ((1u64 << bits) - 1) as u32
        );
        rest
    }

    /// Outward surface normal of sub shape `id` at world position `position`.
    pub fn world_space_surface_normal(&self, id: SubShapeId, position: RVec3) -> Vec3A {
        let scale = self.shape_scale;
        let local = self.to_local(position) / scale;
        let n = self
            .shape
            .surface_normal(self.make_sub_shape_id_relative_to_shape(id), local);
        (self.shape_rotation * (n / scale)).normalize()
    }

    pub fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.shape
            .material(self.make_sub_shape_id_relative_to_shape(id))
    }

    pub fn sub_shape_user_data(&self, id: SubShapeId) -> u64 {
        self.shape
            .sub_shape_user_data(self.make_sub_shape_id_relative_to_shape(id))
    }

    /// The ray in shape space, scale divided out.
    fn local_ray(&self, ray: &RRayCast) -> crate::collision::RayCast {
        let inv_scale = self.shape_scale.recip();
        crate::collision::RayCast::new(
            self.to_local(ray.origin) * inv_scale,
            (self.shape_rotation.inverse() * ray.direction) * inv_scale,
        )
    }

    /// Closest hit nearer than `hit.fraction`; fills in `hit` (with the body id) and returns true.
    pub fn cast_ray(&self, ray: &RRayCast, hit: &mut RayCastResult) -> bool {
        if self
            .shape
            .cast_ray(&self.local_ray(ray), self.sub_shape_id_creator, hit)
        {
            hit.body_id = self.body_id;
            true
        } else {
            false
        }
    }

    /// Every hit allowed by `settings`, with the body id filled in.
    pub fn cast_ray_with_collector(
        &self,
        ray: &RRayCast,
        settings: &RayCastSettings,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        let mut stamp = StampBodyId {
            inner: collector,
            body_id: self.body_id,
        };
        self.shape.cast_ray_with_collector(
            &self.local_ray(ray),
            settings,
            self.sub_shape_id_creator,
            &mut stamp,
            filter,
        );
    }

    /// Reports the (sub) shapes that contain `point`.
    pub fn collide_point(
        &self,
        point: RVec3,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        let mut stamp = StampBodyId {
            inner: collector,
            body_id: self.body_id,
        };
        let local = self.to_local(point) / self.shape_scale;
        self.shape
            .collide_point(local, self.sub_shape_id_creator, &mut stamp, filter);
    }

    /// Center of mass transform relative to `base_offset` (keeps precision far from the origin).
    fn center_of_mass_transform_relative(&self, base_offset: RVec3) -> Affine3A {
        Affine3A::from_rotation_translation(
            self.shape_rotation,
            to_vec3a(self.shape_position_com - base_offset).into(),
        )
    }

    /// Collides `shape` (scaled by `scale`, center of mass placed by `transform` relative to
    /// `base_offset`) with this shape; hits are relative to `base_offset`.
    #[allow(clippy::too_many_arguments)]
    pub fn collide_shape(
        &self,
        shape: &dyn Shape,
        scale: Vec3A,
        transform: &Affine3A,
        settings: &CollideShapeSettings,
        base_offset: RVec3,
        collector: &mut CollideShapeCollector,
        filter: &dyn ShapeFilter,
    ) {
        let mut stamp = StampBodyId {
            inner: collector,
            body_id: self.body_id,
        };
        collide_shape_vs_shape(
            shape,
            &*self.shape,
            scale,
            self.shape_scale,
            transform,
            &self.center_of_mass_transform_relative(base_offset),
            SubShapeIdCreator::new(),
            self.sub_shape_id_creator,
            settings,
            &mut stamp,
            filter,
        );
    }

    /// Casts `shape_cast` (relative to `base_offset`) against this shape; hits are relative to
    /// `base_offset`.
    pub fn cast_shape(
        &self,
        shape_cast: &ShapeCast,
        settings: &ShapeCastSettings,
        base_offset: RVec3,
        collector: &mut CastShapeCollector,
        filter: &dyn ShapeFilter,
    ) {
        let mut stamp = StampBodyId {
            inner: collector,
            body_id: self.body_id,
        };
        cast_shape_vs_shape_world_space(
            shape_cast,
            settings,
            &*self.shape,
            self.shape_scale,
            filter,
            &self.center_of_mass_transform_relative(base_offset),
            SubShapeIdCreator::new(),
            self.sub_shape_id_creator,
            &mut stamp,
        );
    }
}
