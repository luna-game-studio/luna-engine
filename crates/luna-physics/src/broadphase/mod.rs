//! Broadphase: finds bodies whose bounds overlap a query or each other, one tree per
//! broadphase layer. [`BroadPhaseQuadTree`] is the real one; [`BroadPhaseBruteForce`] tests every
//! body and serves as the reference the tree is checked against.
//!
//! Bodies are read through a [`BodyManager`](crate::body::BodyManager) passed in by the caller.
//! The in-broadphase flag on bodies is the caller's job, so both broadphases can track the same
//! bodies side by side.

mod brute_force;
mod quad_tree;

#[cfg(test)]
mod tests;

pub use brute_force::BroadPhaseBruteForce;
pub(crate) use quad_tree::FindPairsScratch;
pub use quad_tree::{AddState, BroadPhaseQuadTree, UpdateState};

use crate::body::BodyId;
use crate::collision::{CollisionCollector, CollisionResult, RayCast};
use crate::geometry::{AABox, OrientedBox};
use crate::layers::{BroadPhaseLayerFilter, ObjectLayerFilter};
use crate::math::Vec3A;

/// A body whose bounds a ray (or swept box) enters at `fraction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BroadPhaseCastResult {
    pub body_id: BodyId,
    pub fraction: f32,
}

impl Default for BroadPhaseCastResult {
    fn default() -> Self {
        Self {
            body_id: BodyId::INVALID,
            fraction: 1.0 + f32::EPSILON,
        }
    }
}

impl CollisionResult for BroadPhaseCastResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = 1.0 + f32::EPSILON;
    const SHOULD_EARLY_OUT_FRACTION: f32 = 0.0;
    fn early_out_fraction(&self) -> f32 {
        self.fraction
    }
}

/// Like [`BroadPhaseCastResult`] but for swept boxes, whose collectors keep going below 0
/// (shape casts report initial penetration as negative fractions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BroadPhaseShapeCastResult {
    pub body_id: BodyId,
    pub fraction: f32,
}

impl CollisionResult for BroadPhaseShapeCastResult {
    const INITIAL_EARLY_OUT_FRACTION: f32 = 1.0 + f32::EPSILON;
    const SHOULD_EARLY_OUT_FRACTION: f32 = -f32::MAX;
    fn early_out_fraction(&self) -> f32 {
        self.fraction
    }
}

/// An axis aligned box swept along `direction` (fraction 1 = end of the sweep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AABoxCast {
    pub aabox: AABox,
    pub direction: Vec3A,
}

/// Bounds-only queries. Hits are bodies whose (possibly grown, see the quad tree) bounds pass.
pub trait BroadPhaseQuery {
    /// Bodies whose bounds the ray enters, nearest first per tree, at the entry fraction
    /// (negative when the ray starts inside).
    fn cast_ray(
        &self,
        ray: &RayCast,
        collector: &mut dyn CollisionCollector<BroadPhaseCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    fn collide_aabox(
        &self,
        aabox: &AABox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    fn collide_sphere(
        &self,
        center: Vec3A,
        radius: f32,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    fn collide_point(
        &self,
        point: Vec3A,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    fn collide_oriented_box(
        &self,
        obox: &OrientedBox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    fn cast_aabox(
        &self,
        cast: &AABoxCast,
        collector: &mut dyn CollisionCollector<BroadPhaseShapeCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    );

    /// Bounds of everything in the broadphase.
    fn bounds(&self) -> AABox;
}
