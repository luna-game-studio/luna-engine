//! GJK closest point / intersection / ray cast (van den Bergen).

use crate::geometry::ConvexObject;
use crate::math::Vec3A;

/// GJK state. Reuse one instance per query; it keeps the simplex of the last run.
#[derive(Clone, Debug, Default)]
pub struct GjkClosestPoint {}

impl GjkClosestPoint {
    /// True when `a` and `b` are within `tolerance` of each other. `v` is the initial separating
    /// axis guess (zero if unknown); on a miss it holds a separating axis from A to B, on a hit zero.
    pub fn intersects<A: ConvexObject + ?Sized, B: ConvexObject + ?Sized>(
        &mut self,
        _a: &A,
        _b: &B,
        _tolerance: f32,
        _v: &mut Vec3A,
    ) -> bool {
        todo!("GJK intersects")
    }

    /// Casts `origin + lambda * direction` for lambda in `[0, *lambda)` against `a`. On a hit
    /// returns true and lowers `lambda`; a ray starting inside hits at 0.
    pub fn cast_ray<A: ConvexObject + ?Sized>(
        &mut self,
        _origin: Vec3A,
        _direction: Vec3A,
        _tolerance: f32,
        _a: &A,
        _lambda: &mut f32,
    ) -> bool {
        todo!("GJK cast ray")
    }
}
