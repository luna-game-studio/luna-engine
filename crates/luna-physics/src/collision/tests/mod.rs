//! Narrow phase scenarios: shape vs shape collision and casts through the dispatch table.

// Coordinates are kept digit for digit from recorded problem cases.
#![allow(clippy::excessive_precision)]

pub(crate) mod active_edges;
mod cast_shape;
mod collide_shape;
mod convex_vs_triangles;

use crate::collision::{
    AllHitCollector, ClosestHitCollector, CollideShapeResult, CollideShapeSettings,
    DefaultShapeFilter, collide_shape_vs_shape,
};
use crate::math::{Affine3A, Vec3A};
use crate::shape::{Shape, SubShapeIdCreator};

fn v(x: f32, y: f32, z: f32) -> Vec3A {
    Vec3A::new(x, y, z)
}

fn translation(t: Vec3A) -> Affine3A {
    Affine3A::from_translation(t.into())
}

/// All hits of `shape1` (unscaled, at `t1`) against `shape2` (at `t2`).
fn collide_all(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    t1: &Affine3A,
    t2: &Affine3A,
    settings: &CollideShapeSettings,
) -> Vec<CollideShapeResult> {
    let mut collector = AllHitCollector::new();
    collide_shape_vs_shape(
        shape1,
        shape2,
        Vec3A::ONE,
        Vec3A::ONE,
        t1,
        t2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        &mut collector,
        &DefaultShapeFilter,
    );
    collector.hits
}

/// Deepest hit of `shape1` (unscaled, at `t1`) against `shape2` (at `t2`).
fn collide_closest(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    t1: &Affine3A,
    t2: &Affine3A,
    settings: &CollideShapeSettings,
) -> Option<CollideShapeResult> {
    let mut collector = ClosestHitCollector::new();
    collide_shape_vs_shape(
        shape1,
        shape2,
        Vec3A::ONE,
        Vec3A::ONE,
        t1,
        t2,
        SubShapeIdCreator::new(),
        SubShapeIdCreator::new(),
        settings,
        &mut collector,
        &DefaultShapeFilter,
    );
    collector.hit
}
