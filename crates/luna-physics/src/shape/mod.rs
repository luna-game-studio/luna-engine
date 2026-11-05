//! Collision shapes.
//!
//! Every shape implements the object-safe [`Shape`] trait and is shared as [`ShapeRef`]
//! (`Arc<dyn Shape>`). Convex shapes additionally implement [`ConvexShape`], which exposes the
//! support function GJK/EPA run on. Shapes are built from `*Settings` values whose `create`
//! validates the input and reports the same errors as Jolt; concrete types can be recovered with
//! [`downcast_ref`](trait.Shape.html#method.downcast_ref).

mod box_shape;
mod capsule;
pub mod convex;
mod convex_hull;
mod cylinder;
mod mass_properties;
pub mod scale_helpers;
mod sphere;
mod sub_shape_id;
mod tapered_capsule;
mod tapered_cylinder;
#[cfg(test)]
mod test_helpers;
mod triangle;
mod triangles;

use std::any::Any;
use std::fmt::{self, Debug};
use std::ops::ControlFlow;
use std::sync::Arc;

pub use box_shape::{BoxShape, BoxShapeSettings};
pub use capsule::{CapsuleShape, CapsuleShapeSettings};
pub use convex::{ConvexShape, ShapeSupport, SupportFunction, SupportMode};
pub use convex_hull::{ConvexHullShape, ConvexHullShapeSettings, HullSupport};
pub use cylinder::{CylinderShape, CylinderShapeSettings};
pub use mass_properties::MassProperties;
pub use sphere::{SphereShape, SphereShapeSettings};
pub use sub_shape_id::{SubShapeId, SubShapeIdCreator};
pub use tapered_capsule::{TaperedCapsuleShape, TaperedCapsuleShapeSettings};
pub use tapered_cylinder::{TaperedCylinderShape, TaperedCylinderShapeSettings};
pub use triangle::{TriangleShape, TriangleShapeSettings};

use crate::collision::{
    CastRayCollector, CollidePointCollector, RayCast, RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, StaticArray, Vec3A};

/// Shared, immutable shape handle. Shapes can be shared between bodies and worlds.
pub type ShapeRef = Arc<dyn Shape>;

/// Outcome of building a shape from settings.
pub type ShapeResult = Result<ShapeRef, ShapeError>;

/// Why a shape could not be created (message text matches Jolt's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeError(pub String);

impl ShapeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShapeError {}

/// Authoring description of a shape; `create` validates it and builds the runtime shape.
/// Compound shapes take children as `Arc<dyn ShapeSettings>` or as already built shapes.
pub trait ShapeSettings: Send + Sync + Debug {
    fn create(&self) -> ShapeResult;
}

/// Shape family, used to pick collision algorithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeType {
    Convex,
    Compound,
    Decorated,
    Mesh,
    HeightField,
    SoftBody,
    User1,
    User2,
    User3,
    User4,
    Plane,
    Empty,
}

/// Concrete shape kind; the narrow phase dispatch table is indexed by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ShapeSubType {
    Sphere,
    Box,
    Triangle,
    Capsule,
    TaperedCapsule,
    Cylinder,
    ConvexHull,
    StaticCompound,
    MutableCompound,
    RotatedTranslated,
    Scaled,
    OffsetCenterOfMass,
    Mesh,
    HeightField,
    SoftBody,
    User1,
    User2,
    User3,
    User4,
    User5,
    User6,
    User7,
    User8,
    UserConvex1,
    UserConvex2,
    UserConvex3,
    UserConvex4,
    UserConvex5,
    UserConvex6,
    UserConvex7,
    UserConvex8,
    Plane,
    TaperedCylinder,
    Empty,
}

impl ShapeSubType {
    /// Number of sub types (size of a dispatch table axis).
    pub const COUNT: usize = ShapeSubType::Empty as usize + 1;
}

/// Face of a shape facing a direction, at most 32 vertices, in world space.
pub type SupportingFace = StaticArray<Vec3A, 32>;

/// Memory and triangle counts for logging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeStats {
    pub size_bytes: usize,
    pub num_triangles: u32,
}

/// Receives the triangles of a shape (counter clockwise seen from outside) with their material.
/// Return `ControlFlow::Break` to stop early.
pub type TriangleSink<'a> = dyn FnMut(&[Vec3A; 3], &MaterialRef) -> ControlFlow<()> + 'a;

/// Interface every shape implements. All positions and directions are relative to the shape's
/// center of mass unless stated otherwise. New capabilities are added as provided methods so
/// existing shapes keep compiling.
pub trait Shape: Any + Send + Sync + Debug {
    fn shape_type(&self) -> ShapeType;

    fn sub_type(&self) -> ShapeSubType;

    /// Application data, copied from the settings.
    fn user_data(&self) -> u64;

    fn set_user_data(&mut self, user_data: u64);

    /// True for shapes that only static bodies may use (mesh, height field, plane).
    fn must_be_static(&self) -> bool {
        false
    }

    /// Offset from the space the shape was authored in to its center of mass.
    fn center_of_mass(&self) -> Vec3A {
        Vec3A::ZERO
    }

    /// Bounds including convex radius, centered around the center of mass.
    fn local_bounds(&self) -> AABox;

    /// Bits needed to address any leaf of this shape (must stay <= `SubShapeId::MAX_BITS`).
    fn sub_shape_id_bits_recursive(&self) -> u32;

    /// World bounds of the shape scaled by `scale` (local space, around the center of mass) and placed by `com_transform`.
    fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        self.local_bounds().scaled(scale).transformed(com_transform)
    }

    /// Radius of the largest sphere that fits inside (smallest over all parts).
    fn inner_radius(&self) -> f32;

    fn mass_properties(&self) -> MassProperties;

    /// The leaf shape addressed by `id` and the rest of the id (e.g. a triangle index), or `None` for an invalid id.
    fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)>;

    fn material(&self, id: SubShapeId) -> &MaterialRef;

    /// Outward face normal at a surface point of sub shape `id`.
    fn surface_normal(&self, id: SubShapeId, local_surface_position: Vec3A) -> Vec3A;

    /// The face most aligned with `direction` (local space), including convex radius, transformed
    /// by `com_transform`. Empty for shapes without flat faces (sphere).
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

    /// User data of the leaf addressed by `id`.
    fn sub_shape_user_data(&self, _id: SubShapeId) -> u64 {
        self.user_data()
    }

    /// Closest hit nearer than `hit.fraction`; updates `hit` and returns true when found.
    /// Convex shapes are solid (a ray starting inside hits at 0).
    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool;

    /// All hits allowed by `settings`, reported to `collector`.
    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    );

    /// Reports a hit for every (sub) shape that contains `point`; shapes are treated as solid.
    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    );

    /// Triangulates the shape placed at `position_com`/`rotation` with `scale` and sends the
    /// triangles touching `bounds` (coarse culling only) to `sink`.
    fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    );

    fn stats(&self) -> ShapeStats;

    /// Volume in m^3 (compounds ignore overlap between children).
    fn volume(&self) -> f32;

    /// Whether `scale` can be applied without shearing/changing the shape kind; never true for zero scale.
    fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale)
    }

    /// The closest scale that `is_valid_scale` accepts.
    fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        scale_helpers::make_non_zero_scale(scale)
    }

    /// This shape as a convex shape, when it is one.
    fn as_convex(&self) -> Option<&dyn ConvexShape> {
        None
    }
}

impl dyn Shape {
    /// The concrete shape type, if it is `T`.
    pub fn downcast_ref<T: Shape>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }
}
