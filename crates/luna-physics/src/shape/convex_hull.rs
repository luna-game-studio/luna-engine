//! Convex hull shape (to be implemented).

use crate::geometry::ConvexObject;
use crate::math::Vec3A;

/// Support function of a convex hull.
#[derive(Clone, Copy, Debug)]
pub struct HullSupport<'a> {
    _points: &'a [Vec3A],
}

impl ConvexObject for HullSupport<'_> {
    fn support(&self, _direction: Vec3A) -> Vec3A {
        todo!("hull support")
    }
}

impl HullSupport<'_> {
    pub fn convex_radius(&self) -> f32 {
        todo!("hull convex radius")
    }
}

/// Convex hull shape.
#[derive(Debug)]
pub struct ConvexHullShape {}

/// Settings for a convex hull shape.
#[derive(Debug)]
pub struct ConvexHullShapeSettings {}
