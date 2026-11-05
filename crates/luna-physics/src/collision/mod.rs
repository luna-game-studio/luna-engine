//! Query types shared by shapes and the narrow phase: rays, results, collectors, filters, and the
//! shape vs shape dispatch (collide and cast) with its convex/triangle algorithms.

pub mod active_edges;
mod collector;
mod collide_shape;
mod dispatch;
mod internal_edge;
mod manifold;
mod per_leaf;
mod shape_cast;
mod soft_body_vertex;
#[cfg(test)]
pub(crate) mod tests;
mod triangles;

pub use collector::{
    AllHitCollector, AnyHitCollector, ClosestHitCollector, ClosestHitPerBodyCollector,
    CollisionCollector, CollisionResult,
};
pub use collide_shape::{
    ActiveEdgeMode, CollectFacesMode, CollideShapeCollector, CollideShapeResult,
    CollideShapeSettings,
};
pub(crate) use dispatch::DispatchTable;
pub use dispatch::{
    CastShapeFn, CollideShapeFn, ReversedShapeFilter, cast_shape_vs_shape_local_space,
    cast_shape_vs_shape_world_space, collide_shape_vs_shape, register_cast_shape,
    register_collide_shape, reversed_cast_shape, reversed_collide_shape,
};
pub use internal_edge::{
    InternalEdgeRemovingCollector, collide_shape_vs_shape_with_internal_edge_removal,
};
pub use manifold::{ContactPoints, manifold_between_two_faces, prune_contact_points};
pub use per_leaf::{SingleHitCollector, collide_shape_vs_shape_per_leaf};
pub use shape_cast::{CastShapeCollector, ShapeCast, ShapeCastResult, ShapeCastSettings};
pub(crate) use soft_body_vertex::CollideSoftBodyVerticesVsTriangles;
pub use soft_body_vertex::{CollideSoftBodyVertex, SOFT_BODY_TRIANGLE_THICKNESS};
pub use triangles::{
    CastConvexVsTriangles, CastSphereVsTriangles, CollideConvexVsTriangles,
    CollideSphereVsTriangles,
};

use crate::body::BodyId;
use crate::math::{Affine3A, Vec3A};
use crate::shape::{Shape, SubShapeId};

/// A ray from `origin` to `origin + direction`; hits beyond the end are not reported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayCast {
    pub origin: Vec3A,
    pub direction: Vec3A,
}

impl RayCast {
    pub fn new(origin: Vec3A, direction: Vec3A) -> Self {
        Self { origin, direction }
    }

    /// The ray in another space (the transform may contain scale).
    pub fn transformed(&self, m: &Affine3A) -> RayCast {
        let origin = m.transform_point3a(self.origin);
        let end = m.transform_point3a(self.origin + self.direction);
        RayCast::new(origin, end - origin)
    }

    pub fn translated(&self, t: Vec3A) -> RayCast {
        RayCast::new(self.origin + t, self.direction)
    }

    /// Point at `fraction` (0 = origin, 1 = end).
    pub fn point_on_ray(&self, fraction: f32) -> Vec3A {
        self.origin + fraction * self.direction
    }
}

/// How back facing surfaces are treated by queries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackFaceMode {
    #[default]
    IgnoreBackFaces,
    CollideWithBackFaces,
}

/// Options for the multi-hit ray cast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayCastSettings {
    /// Report back facing hits on triangle based shapes (mesh, height field).
    pub back_face_mode_triangles: BackFaceMode,
    /// Report the exit hit of convex shapes.
    pub back_face_mode_convex: BackFaceMode,
    /// A ray starting inside a convex shape hits at fraction 0.
    pub treat_convex_as_solid: bool,
}

impl Default for RayCastSettings {
    fn default() -> Self {
        Self {
            back_face_mode_triangles: BackFaceMode::IgnoreBackFaces,
            back_face_mode_convex: BackFaceMode::IgnoreBackFaces,
            treat_convex_as_solid: true,
        }
    }
}

impl RayCastSettings {
    /// Sets the back face mode for triangles and convex shapes.
    pub fn set_back_face_mode(&mut self, mode: BackFaceMode) {
        self.back_face_mode_triangles = mode;
        self.back_face_mode_convex = mode;
    }
}

/// A ray hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayCastResult {
    /// Body that was hit (invalid for shape-level queries).
    pub body_id: BodyId,
    /// Hit point = origin + fraction * direction. Starts at 1 + epsilon, i.e. "no hit yet".
    pub fraction: f32,
    /// Sub shape that was hit.
    pub sub_shape_id2: SubShapeId,
}

impl Default for RayCastResult {
    fn default() -> Self {
        Self {
            body_id: BodyId::INVALID,
            fraction: 1.0 + f32::EPSILON,
            sub_shape_id2: SubShapeId::EMPTY,
        }
    }
}

impl CollisionResult for RayCastResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = 1.0 + f32::EPSILON;
    const SHOULD_EARLY_OUT_FRACTION: f32 = 0.0;
    fn early_out_fraction(&self) -> f32 {
        self.fraction
    }
}

/// A point that lies inside a shape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollidePointResult {
    /// Body that was hit (invalid for shape-level queries).
    pub body_id: BodyId,
    /// Sub shape that contains the point.
    pub sub_shape_id2: SubShapeId,
}

impl CollisionResult for CollidePointResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = f32::MAX;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    fn early_out_fraction(&self) -> f32 {
        0.0
    }
}

/// Collector for multi-hit ray casts.
pub type CastRayCollector<'a> = dyn CollisionCollector<RayCastResult> + 'a;
/// Collector for point queries.
pub type CollidePointCollector<'a> = dyn CollisionCollector<CollidePointResult> + 'a;

/// Filters which (sub) shapes a query considers.
pub trait ShapeFilter {
    /// Single-shape queries (ray cast, collide point). `sub_shape_id` leads from the root to `shape`.
    fn should_collide(&self, _shape: &dyn Shape, _sub_shape_id: SubShapeId) -> bool {
        true
    }

    /// Shape-vs-shape queries, called at every level of both hierarchies.
    fn should_collide_pair(
        &self,
        _shape1: &dyn Shape,
        _sub_shape_id1: SubShapeId,
        _shape2: &dyn Shape,
        _sub_shape_id2: SubShapeId,
    ) -> bool {
        true
    }
}

/// Accepts everything.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultShapeFilter;

impl ShapeFilter for DefaultShapeFilter {}
