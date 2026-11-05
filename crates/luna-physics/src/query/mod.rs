//! Body-level queries: the broadphase narrows down bodies, then each body's
//! [`TransformedShape`] is tested exactly.
//!
//! Shape-vs-world queries (collide shape, cast shape) are built the same way on
//! [`NarrowPhaseQuery::collect_transformed_shapes`] plus the shape-vs-shape narrow phase.

mod transformed_shape;

#[cfg(test)]
mod tests;

pub use transformed_shape::TransformedShape;

use std::cell::RefCell;

use crate::body::{BodyFilter, BodyId, BodyManager};
use crate::broadphase::{BroadPhaseCastResult, BroadPhaseQuery};
use crate::collision::{
    CastRayCollector, CollidePointCollector, CollisionCollector, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::AABox;
use crate::layers::{BroadPhaseLayerFilter, ObjectLayerFilter};
use crate::math::{RVec3, Vec3A, to_rvec3, to_vec3a};

/// A ray in world space: from `origin` to `origin + direction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RRayCast {
    pub origin: RVec3,
    pub direction: Vec3A,
}

impl RRayCast {
    pub fn new(origin: RVec3, direction: Vec3A) -> Self {
        Self { origin, direction }
    }

    /// Point at `fraction` (0 = origin, 1 = end).
    pub fn point_on_ray(&self, fraction: f32) -> RVec3 {
        self.origin + to_rvec3(fraction * self.direction)
    }

    /// The ray in single precision (for the broadphase).
    pub fn to_ray_cast(&self) -> RayCast {
        RayCast::new(to_vec3a(self.origin), self.direction)
    }
}

/// Exact queries against the bodies in a world.
pub struct NarrowPhaseQuery<'a> {
    bodies: &'a BodyManager,
    broad_phase: &'a dyn BroadPhaseQuery,
}

/// Turns broadphase candidates into bodies that pass the body filter and are in the broadphase.
struct Candidates<'a> {
    bodies: &'a BodyManager,
    body_filter: &'a dyn BodyFilter,
}

impl<'a> Candidates<'a> {
    fn get(&self, id: BodyId) -> Option<&'a crate::body::Body> {
        if !self.body_filter.should_collide(id) {
            return None;
        }
        self.bodies
            .get(id)
            .filter(|b| b.is_in_broad_phase() && self.body_filter.should_collide_locked(b))
    }
}

/// Broadphase collector that runs a narrow phase test per candidate and mirrors the narrow
/// phase collector's early out.
struct Forward<F> {
    /// Runs the narrow phase for one candidate and returns the new early-out fraction.
    on_hit: F,
    early_out: f32,
}

impl<R: crate::collision::CollisionResult, F: FnMut(&R) -> f32> CollisionCollector<R>
    for Forward<F>
{
    fn add_hit(&mut self, hit: &R) {
        self.early_out = (self.on_hit)(hit);
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

impl<'a> NarrowPhaseQuery<'a> {
    pub fn new(bodies: &'a BodyManager, broad_phase: &'a dyn BroadPhaseQuery) -> Self {
        Self {
            bodies,
            broad_phase,
        }
    }

    /// Closest hit nearer than `hit.fraction` (convex shapes are solid). Returns true and fills
    /// `hit` when found.
    pub fn cast_ray(
        &self,
        ray: &RRayCast,
        hit: &mut RayCastResult,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
        body_filter: &dyn BodyFilter,
    ) -> bool {
        let candidates = Candidates {
            bodies: self.bodies,
            body_filter,
        };
        let initial = hit.fraction;
        let mut found = false;
        let mut collector = Forward {
            on_hit: |c: &BroadPhaseCastResult| {
                if let Some(body) = candidates.get(c.body_id) {
                    found |= body.transformed_shape().cast_ray(ray, hit);
                }
                hit.fraction
            },
            early_out: initial,
        };
        self.broad_phase
            .cast_ray(&ray.to_ray_cast(), &mut collector, bp_filter, object_filter);
        found
    }

    /// Every hit allowed by `settings`, reported to `collector`.
    #[allow(clippy::too_many_arguments)]
    pub fn cast_ray_with_collector(
        &self,
        ray: &RRayCast,
        settings: &RayCastSettings,
        collector: &mut CastRayCollector,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
        body_filter: &dyn BodyFilter,
        shape_filter: &dyn ShapeFilter,
    ) {
        let candidates = Candidates {
            bodies: self.bodies,
            body_filter,
        };
        let initial = collector.early_out_fraction();
        let collector = RefCell::new(collector);
        let mut forward = Forward {
            on_hit: |c: &BroadPhaseCastResult| {
                let mut collector = collector.borrow_mut();
                if let Some(body) = candidates.get(c.body_id) {
                    body.transformed_shape().cast_ray_with_collector(
                        ray,
                        settings,
                        *collector,
                        shape_filter,
                    );
                }
                collector.early_out_fraction()
            },
            early_out: initial,
        };
        self.broad_phase
            .cast_ray(&ray.to_ray_cast(), &mut forward, bp_filter, object_filter);
    }

    /// Reports every (sub) shape that contains `point`.
    pub fn collide_point(
        &self,
        point: RVec3,
        collector: &mut CollidePointCollector,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
        body_filter: &dyn BodyFilter,
        shape_filter: &dyn ShapeFilter,
    ) {
        let candidates = Candidates {
            bodies: self.bodies,
            body_filter,
        };
        let initial = collector.early_out_fraction();
        let collector = RefCell::new(collector);
        let mut forward = Forward {
            on_hit: |id: &BodyId| {
                let mut collector = collector.borrow_mut();
                if let Some(body) = candidates.get(*id) {
                    body.transformed_shape()
                        .collide_point(point, *collector, shape_filter);
                }
                collector.early_out_fraction()
            },
            early_out: initial,
        };
        self.broad_phase
            .collide_point(to_vec3a(point), &mut forward, bp_filter, object_filter);
    }

    /// The transformed shape of every body whose bounds overlap `bounds`.
    // shortcut: reports one shape per body; compound and decorated shapes are split into their leaves once `Shape` can collect transformed shapes.
    pub fn collect_transformed_shapes(
        &self,
        bounds: &AABox,
        collector: &mut dyn CollisionCollector<TransformedShape>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
        body_filter: &dyn BodyFilter,
    ) {
        let candidates = Candidates {
            bodies: self.bodies,
            body_filter,
        };
        let initial = collector.early_out_fraction();
        let collector = RefCell::new(collector);
        let mut forward = Forward {
            on_hit: |id: &BodyId| {
                let mut collector = collector.borrow_mut();
                if let Some(body) = candidates.get(*id) {
                    let ts = body.transformed_shape();
                    if ts.world_space_bounds().overlaps(bounds) {
                        collector.add_hit(&ts);
                    }
                }
                collector.early_out_fraction()
            },
            early_out: initial,
        };
        self.broad_phase
            .collide_aabox(bounds, &mut forward, bp_filter, object_filter);
    }
}
