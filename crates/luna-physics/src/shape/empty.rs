//! A shape without volume that collides with nothing.

use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, DispatchTable, RayCast, RayCastResult, RayCastSettings, ShapeCast,
    ShapeCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::material::{MaterialRef, default_material};
use crate::math::{Affine3A, Mat3A, Quat, Vec3A};
use crate::shape::{
    MassProperties, Shape, ShapeResult, ShapeSettings, ShapeStats, ShapeSubType, ShapeType,
    SubShapeId, SubShapeIdCreator, SupportingFace, TriangleSink,
};

/// Settings for an [`EmptyShape`].
#[derive(Clone, Debug, Default)]
pub struct EmptyShapeSettings {
    pub center_of_mass: Vec3A,
    pub user_data: u64,
}

impl ShapeSettings for EmptyShapeSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(EmptyShape {
            center_of_mass: self.center_of_mass,
            user_data: self.user_data,
        }))
    }
}

/// Placeholder shape (e.g. for a body whose shape is known later, or a kinematic constraint
/// anchor): no volume, no hits, mass 1 with unit inertia so a dynamic body stays simulatable.
#[derive(Clone, Debug, Default)]
pub struct EmptyShape {
    pub(super) center_of_mass: Vec3A,
    pub(super) user_data: u64,
}

impl EmptyShape {
    pub fn new(center_of_mass: Vec3A) -> Self {
        Self {
            center_of_mass,
            user_data: 0,
        }
    }
}

impl Shape for EmptyShape {
    fn shape_type(&self) -> ShapeType {
        ShapeType::Empty
    }
    fn sub_type(&self) -> ShapeSubType {
        ShapeSubType::Empty
    }
    fn user_data(&self) -> u64 {
        self.user_data
    }
    fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }
    fn center_of_mass(&self) -> Vec3A {
        self.center_of_mass
    }
    fn local_bounds(&self) -> AABox {
        AABox::new(Vec3A::ZERO, Vec3A::ZERO)
    }
    fn sub_shape_id_bits_recursive(&self) -> u32 {
        0
    }
    fn inner_radius(&self) -> f32 {
        0.0
    }
    fn mass_properties(&self) -> MassProperties {
        MassProperties {
            mass: 1.0,
            inertia: Mat3A::IDENTITY,
        }
    }
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        Some((self, id))
    }
    fn material(&self, _id: SubShapeId) -> &MaterialRef {
        default_material()
    }
    fn surface_normal(&self, _id: SubShapeId, _p: Vec3A) -> Vec3A {
        Vec3A::ZERO
    }
    fn supporting_face(
        &self,
        _id: SubShapeId,
        _direction: Vec3A,
        _scale: Vec3A,
        _com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        out.clear();
    }
    fn cast_ray(&self, _ray: &RayCast, _id: SubShapeIdCreator, _hit: &mut RayCastResult) -> bool {
        false
    }
    fn cast_ray_with_collector(
        &self,
        _ray: &RayCast,
        _settings: &RayCastSettings,
        _id: SubShapeIdCreator,
        _collector: &mut CastRayCollector,
        _filter: &dyn ShapeFilter,
    ) {
    }
    fn collide_point(
        &self,
        _point: Vec3A,
        _id: SubShapeIdCreator,
        _collector: &mut CollidePointCollector,
        _filter: &dyn ShapeFilter,
    ) {
    }
    fn get_triangles(
        &self,
        _bounds: &AABox,
        _position_com: Vec3A,
        _rotation: Quat,
        _scale: Vec3A,
        _sink: &mut TriangleSink,
    ) {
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
    fn is_valid_scale(&self, _scale: Vec3A) -> bool {
        true
    }
    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        scale
    }
}

#[allow(clippy::too_many_arguments)]
fn collide_empty(
    _: &dyn Shape,
    _: &dyn Shape,
    _: Vec3A,
    _: Vec3A,
    _: &Affine3A,
    _: &Affine3A,
    _: SubShapeIdCreator,
    _: SubShapeIdCreator,
    _: &CollideShapeSettings,
    _: &mut CollideShapeCollector,
    _: &dyn ShapeFilter,
) {
}

#[allow(clippy::too_many_arguments)]
fn cast_empty(
    _: &ShapeCast,
    _: &ShapeCastSettings,
    _: &dyn Shape,
    _: Vec3A,
    _: &dyn ShapeFilter,
    _: &Affine3A,
    _: SubShapeIdCreator,
    _: SubShapeIdCreator,
    _: &mut CastShapeCollector,
) {
}

pub(crate) fn register(table: &mut DispatchTable) {
    for s in ShapeSubType::ALL {
        table.register_collide(ShapeSubType::Empty, s, collide_empty);
        table.register_collide(s, ShapeSubType::Empty, collide_empty);
        table.register_cast(ShapeSubType::Empty, s, cast_empty);
        table.register_cast(s, ShapeSubType::Empty, cast_empty);
    }
}
