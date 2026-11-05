//! Collision shapes.
//!
//! Every shape implements the object-safe [`Shape`] trait and is shared as [`ShapeRef`]
//! (`Arc<dyn Shape>`). Convex shapes additionally implement [`ConvexShape`], which exposes the
//! support function GJK/EPA run on. Shapes are built from `*Settings` values whose `create`
//! validates the input and reports the same errors as Jolt; concrete types can be recovered with
//! [`downcast_ref`](trait.Shape.html#method.downcast_ref).

mod box_shape;
mod capsule;
mod compound;
pub mod convex;
mod convex_hull;
mod cylinder;
mod empty;
mod height_field;
mod mass_properties;
mod mesh;
mod mutable_compound;
mod offset_center_of_mass;
mod plane;
mod rotated_translated;
pub mod scale_helpers;
mod scale_shape;
mod scaled;
pub(crate) mod serialize;
mod soft_body_vertices;
mod sphere;
mod static_compound;
mod sub_shape_id;
mod submerged_volume;
mod tapered_capsule;
mod tapered_cylinder;
#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod tests;
mod triangle;
pub(crate) mod triangle_queries;
mod triangles;

use std::any::Any;
use std::fmt::{self, Debug};
use std::ops::ControlFlow;
use std::sync::Arc;

pub use box_shape::{BoxShape, BoxShapeSettings};
pub use capsule::{CapsuleShape, CapsuleShapeSettings};
pub use compound::{CompoundShape, CompoundShapeSettings, SubShape, SubShapeSettings};
pub use convex::{ConvexShape, ShapeSupport, SupportFunction, SupportMode};
pub use convex_hull::{ConvexHullShape, ConvexHullShapeSettings, HullSupport};
pub use cylinder::{CylinderShape, CylinderShapeSettings};
pub use empty::{EmptyShape, EmptyShapeSettings};
pub use height_field::{
    HeightFieldShape, HeightFieldShapeSettings, MAX_BITS_PER_SAMPLE, MAX_HEIGHT_FIELD_MATERIALS,
    NO_COLLISION_VALUE,
};
pub use mass_properties::MassProperties;
pub use mesh::{
    BuildQuality, DEFAULT_ACTIVE_EDGE_COS_THRESHOLD_ANGLE, MAX_MESH_MATERIALS,
    MAX_TRIANGLES_PER_LEAF, MeshShape, MeshShapeSettings,
};
pub use mutable_compound::{MutableCompoundShape, MutableCompoundShapeSettings};
pub use offset_center_of_mass::{OffsetCenterOfMassShape, OffsetCenterOfMassShapeSettings};
pub use plane::{PlaneShape, PlaneShapeSettings};
pub use rotated_translated::{RotatedTranslatedShape, RotatedTranslatedShapeSettings};
pub use scale_shape::{TransformedLeaf, scale_shape, transform_shape};
pub use scaled::{ScaledShape, ScaledShapeSettings};
pub use serialize::{
    IdToShapeMap, RestoreShapeFn, SetMaterialsFn, ShapeSerializer, ShapeToIdMap,
    register_shape_serializer, restore_shape_from_binary_state, restore_shape_with_children,
    save_shape_with_children,
};
pub use sphere::{SphereShape, SphereShapeSettings};
pub use static_compound::{StaticCompoundShape, StaticCompoundShapeSettings};
pub use sub_shape_id::{SubShapeId, SubShapeIdCreator};
pub(crate) use submerged_volume::draws as draws_submerged_volumes;
pub use submerged_volume::{PolyhedronSubmergedVolumeCalculator, SubmergedPoint, SubmergedVolume};
pub use tapered_capsule::{TaperedCapsuleShape, TaperedCapsuleShapeSettings};
pub use tapered_cylinder::{TaperedCylinderShape, TaperedCylinderShapeSettings};
pub use triangle::{TriangleShape, TriangleShapeSettings};

use crate::body::BodyId;
use crate::collision::{
    CastRayCollector, CollidePointCollector, CollisionCollector, DispatchTable, RayCast,
    RayCastResult, RayCastSettings, ShapeFilter,
};
use crate::geometry::{AABox, Plane};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, StaticArray, Vec3A, to_rvec3};
use crate::query::TransformedShape;
use crate::soft_body::SoftBodyVertex;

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
pub trait ShapeSettings: Any + Send + Sync + Debug {
    fn create(&self) -> ShapeResult;
}

/// A child of a compound or decorated shape: an existing shape, or settings that are created
/// together with the parent.
#[derive(Clone, Debug)]
pub enum ShapeSource {
    Shape(ShapeRef),
    Settings(Arc<dyn ShapeSettings>),
}

impl ShapeSource {
    /// The shape, creating it from the settings if needed.
    pub fn create(&self) -> ShapeResult {
        match self {
            ShapeSource::Shape(shape) => Ok(shape.clone()),
            ShapeSource::Settings(settings) => settings.create(),
        }
    }
}

impl From<ShapeRef> for ShapeSource {
    fn from(shape: ShapeRef) -> Self {
        ShapeSource::Shape(shape)
    }
}

impl<T: Shape> From<Arc<T>> for ShapeSource {
    fn from(shape: Arc<T>) -> Self {
        ShapeSource::Shape(shape)
    }
}

impl From<Arc<dyn ShapeSettings>> for ShapeSource {
    fn from(settings: Arc<dyn ShapeSettings>) -> Self {
        ShapeSource::Settings(settings)
    }
}

impl<T: ShapeSettings + 'static> From<T> for ShapeSource {
    fn from(settings: T) -> Self {
        ShapeSource::Settings(Arc::new(settings))
    }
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

    /// Every sub type.
    pub const ALL: [ShapeSubType; Self::COUNT] = {
        use ShapeSubType::*;
        [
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
        ]
    };

    /// Sub types of convex shapes (built-in and user).
    pub const CONVEX: [ShapeSubType; 16] = {
        use ShapeSubType::*;
        [
            Sphere,
            Box,
            Triangle,
            Capsule,
            TaperedCapsule,
            Cylinder,
            ConvexHull,
            TaperedCylinder,
            UserConvex1,
            UserConvex2,
            UserConvex3,
            UserConvex4,
            UserConvex5,
            UserConvex6,
            UserConvex7,
            UserConvex8,
        ]
    };

    /// Sub types of compound shapes.
    pub const COMPOUND: [ShapeSubType; 2] = [Self::StaticCompound, Self::MutableCompound];

    /// Sub types of shapes that decorate a single inner shape.
    pub const DECORATOR: [ShapeSubType; 3] = [
        Self::RotatedTranslated,
        Self::Scaled,
        Self::OffsetCenterOfMass,
    ];
}

/// Fills the dispatch table with the built-in shape pairs. Later registrations override earlier
/// ones, so the order decides which function handles e.g. a decorator vs a compound.
pub(crate) fn register_collision_functions(table: &mut DispatchTable) {
    compound::register(table);
    convex::register(table);
    mutable_compound::register(table);
    static_compound::register(table);
    triangle::register(table);
    mesh::register(table);
    height_field::register(table);
    plane::register(table);
    rotated_translated::register(table);
    offset_center_of_mass::register(table);
    scaled::register(table);
    crate::soft_body::register_collision_functions(table);
    empty::register(table);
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

    /// Collides soft body vertices with the shape (scaled by `scale`, placed by `com_transform`),
    /// keeping the deepest collision plane per vertex. Compounds pass the vertices to every
    /// child; other shapes without support leave them alone.
    fn collide_soft_body_vertices(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        vertices: &mut [SoftBodyVertex],
        colliding_shape_index: i32,
    ) {
        if let Some(compound) = self.as_compound() {
            for sub in compound.sub_shapes() {
                let transform = *com_transform * sub.local_transform_no_scale(scale);
                sub.shape.collide_soft_body_vertices(
                    &transform,
                    sub.transform_scale(scale),
                    vertices,
                    colliding_shape_index,
                );
            }
        }
    }

    /// The part of the shape (scaled by `scale`, placed by `com_transform`) below `surface`,
    /// whose normal points up out of the fluid; positions are in the space of `com_transform`.
    /// Convex shapes use their bounding box unless they know better, compounds sum their
    /// children, and shapes without volume (triangle, mesh, height field, plane, empty) report 0.
    fn submerged_volume(
        &self,
        com_transform: &Affine3A,
        scale: Vec3A,
        surface: &Plane,
    ) -> SubmergedVolume {
        if self.as_convex().is_some() {
            submerged_volume::bounding_box_submerged_volume(
                &self.local_bounds(),
                com_transform,
                scale,
                surface,
            )
        } else if let Some(compound) = self.as_compound() {
            submerged_volume::compound_submerged_volume(compound, com_transform, scale, surface)
        } else {
            SubmergedVolume::default()
        }
    }

    /// Reports the leaves of this shape placed at `position_com`/`rotation` with `scale` whose
    /// bounds may overlap `bounds`, splitting compound and decorated shapes. `this` is the
    /// [`ShapeRef`] of `self`, which a leaf reports. Hits carry no body id; positions are as
    /// precise as `position_com` ([`TransformedShape::collect_transformed_shapes`] adds a world
    /// position on top).
    #[allow(clippy::too_many_arguments)]
    fn collect_transformed_shapes(
        &self,
        this: &ShapeRef,
        _bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut dyn CollisionCollector<TransformedShape>,
        filter: &dyn ShapeFilter,
    ) {
        if filter.should_collide(&**this, id_creator.id()) {
            collector.add_hit(&placed(this, position_com, rotation, scale, id_creator));
        }
    }

    /// The direct child that `id` leads to, placed at `position_com`/`rotation` with `scale`,
    /// and the rest of the id. A leaf returns itself (`this`, the [`ShapeRef`] of `self`) and an
    /// empty remainder. Body id and sub shape id creator are left empty.
    fn sub_shape_transformed_shape(
        &self,
        this: &ShapeRef,
        _id: SubShapeId,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
    ) -> (TransformedShape, SubShapeId) {
        let ts = placed(
            this,
            position_com,
            rotation,
            scale,
            SubShapeIdCreator::new(),
        );
        (ts, SubShapeId::EMPTY)
    }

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

    /// This shape as a compound shape, when it is one.
    fn as_compound(&self) -> Option<&dyn CompoundShape> {
        None
    }

    /// This shape as a decorator of another shape, when it is one.
    fn as_decorated(&self) -> Option<&dyn DecoratedShape> {
        None
    }
}

/// `shape` placed at `position_com`/`rotation` with `scale`, without a body.
pub(crate) fn placed(
    shape: &ShapeRef,
    position_com: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    id_creator: SubShapeIdCreator,
) -> TransformedShape {
    let mut ts = TransformedShape::new(
        to_rvec3(position_com),
        rotation,
        shape.clone(),
        BodyId::INVALID,
        id_creator,
    );
    ts.shape_scale = scale;
    ts
}

/// A shape that wraps one inner shape (scaled, rotated/translated, offset center of mass).
pub trait DecoratedShape: Shape {
    fn inner_shape(&self) -> &ShapeRef;
}

impl dyn Shape {
    /// The concrete shape type, if it is `T`.
    pub fn downcast_ref<T: Shape>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref::<T>()
    }
}
