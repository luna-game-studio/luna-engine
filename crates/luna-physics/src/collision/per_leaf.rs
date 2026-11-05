//! Shape vs shape collision with at most one hit per pair of leaf shapes.

use crate::collision::{
    AllHitCollector, AnyHitCollector, ClosestHitCollector, CollideShapeCollector,
    CollideShapeResult, CollideShapeSettings, CollisionCollector, CollisionResult, ShapeFilter,
    collide_shape_vs_shape,
};
use crate::math::{Affine3A, Quat, Vec3A};
use crate::query::TransformedShape;
use crate::shape::{ShapeRef, SubShapeIdCreator};

/// A collector that keeps at most one hit.
pub trait SingleHitCollector<R: CollisionResult>: CollisionCollector<R> + Default {
    fn into_hit(self) -> Option<R>;
}

impl<R: CollisionResult> SingleHitCollector<R> for AnyHitCollector<R> {
    fn into_hit(self) -> Option<R> {
        self.hit
    }
}

impl<R: CollisionResult> SingleHitCollector<R> for ClosestHitCollector<R> {
    fn into_hit(self) -> Option<R> {
        self.hit
    }
}

/// Collides two shapes and reports at most one hit per pair of overlapping leaf shapes: a
/// compound of meshes A and B against a compound of spheres C and D gives at most the hits AC,
/// AD, BC and BD, where [`collide_shape_vs_shape`] would give every triangle of A touching C and
/// so on. `L` picks the hit of a leaf pair: [`AnyHitCollector`] (cheapest) or
/// [`ClosestHitCollector`] (the deepest).
#[allow(clippy::too_many_arguments)]
pub fn collide_shape_vs_shape_per_leaf<L: SingleHitCollector<CollideShapeResult>>(
    shape1: &ShapeRef,
    shape2: &ShapeRef,
    scale1: Vec3A,
    scale2: Vec3A,
    center_of_mass_transform1: &Affine3A,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    let bounds1 = shape1.world_space_bounds(center_of_mass_transform1, scale1);
    let bounds2 = shape2.world_space_bounds(center_of_mass_transform2, scale2);

    // The leaves of each shape that overlap the bounds of the other.
    let leaves = |shape: &ShapeRef, scale, transform: &Affine3A, id_creator, other_bounds| {
        let mut leaves = AllHitCollector::<TransformedShape>::new();
        shape.collect_transformed_shapes(
            shape,
            other_bounds,
            transform.translation,
            Quat::from_mat3a(&transform.matrix3),
            scale,
            id_creator,
            &mut leaves,
            filter,
        );
        leaves
            .hits
            .into_iter()
            .map(|ts| (ts.world_space_bounds(), ts))
            .collect::<Vec<_>>()
    };
    let leaves1 = leaves(
        shape1,
        scale1,
        center_of_mass_transform1,
        sub_shape_id_creator1,
        &bounds2,
    );
    let leaves2 = leaves(
        shape2,
        scale2,
        center_of_mass_transform2,
        sub_shape_id_creator2,
        &bounds1,
    );

    for (bounds1, leaf1) in &leaves1 {
        for (bounds2, leaf2) in &leaves2 {
            if !bounds1.overlaps(bounds2) {
                continue;
            }
            let mut leaf_collector = L::default();
            collide_shape_vs_shape(
                &*leaf1.shape,
                &*leaf2.shape,
                leaf1.shape_scale,
                leaf2.shape_scale,
                &leaf1.center_of_mass_transform(),
                &leaf2.center_of_mass_transform(),
                leaf1.sub_shape_id_creator,
                leaf2.sub_shape_id_creator,
                settings,
                &mut leaf_collector,
                filter,
            );
            if let Some(hit) = leaf_collector.into_hit() {
                collector.add_hit(&hit);
            }
        }
    }
}
