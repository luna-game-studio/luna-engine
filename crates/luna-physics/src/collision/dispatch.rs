//! Narrow phase dispatch: a table of collide and cast functions per pair of shape sub types.
//!
//! Every built-in pair is registered when the table is first used; applications can register
//! functions for their own shape types (or replace built-in ones) at any time.

use std::sync::{LazyLock, RwLock};

use crate::collision::{
    CastShapeCollector, CollideShapeCollector, CollideShapeResult, CollideShapeSettings,
    CollisionCollector, ShapeCast, ShapeCastResult, ShapeCastSettings, ShapeFilter,
};
use crate::math::{Affine3A, Vec3A, inverse_rotation_translation};
use crate::shape::{Shape, ShapeSubType, SubShapeId, SubShapeIdCreator};

/// Collides two shapes and reports hits to the collector (see [`collide_shape_vs_shape`]).
pub type CollideShapeFn = fn(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    center_of_mass_transform1: &Affine3A,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
);

/// Casts a shape against another shape (see [`cast_shape_vs_shape_local_space`]).
pub type CastShapeFn = fn(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
);

const N: usize = ShapeSubType::COUNT;

/// The function tables. Shape modules fill them through `register_collide`/`register_cast`.
pub(crate) struct DispatchTable {
    collide: Box<[[CollideShapeFn; N]; N]>,
    cast: Box<[[CastShapeFn; N]; N]>,
}

#[allow(clippy::too_many_arguments)]
fn unsupported_collide(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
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
    debug_assert!(
        false,
        "Unsupported shape pair {:?} vs {:?}",
        shape1.sub_type(),
        shape2.sub_type()
    );
}

#[allow(clippy::too_many_arguments)]
fn unsupported_cast(
    shape_cast: &ShapeCast,
    _: &ShapeCastSettings,
    shape: &dyn Shape,
    _: Vec3A,
    _: &dyn ShapeFilter,
    _: &Affine3A,
    _: SubShapeIdCreator,
    _: SubShapeIdCreator,
    _: &mut CastShapeCollector,
) {
    debug_assert!(
        false,
        "Unsupported shape pair {:?} vs {:?}",
        shape_cast.shape.sub_type(),
        shape.sub_type()
    );
}

impl DispatchTable {
    fn with_builtin_shapes() -> Self {
        let mut table = Self {
            collide: Box::new([[unsupported_collide as CollideShapeFn; N]; N]),
            cast: Box::new([[unsupported_cast as CastShapeFn; N]; N]),
        };
        crate::shape::register_collision_functions(&mut table);
        table
    }

    pub(crate) fn register_collide(
        &mut self,
        t1: ShapeSubType,
        t2: ShapeSubType,
        f: CollideShapeFn,
    ) {
        self.collide[t1 as usize][t2 as usize] = f;
    }

    pub(crate) fn register_cast(&mut self, t1: ShapeSubType, t2: ShapeSubType, f: CastShapeFn) {
        self.cast[t1 as usize][t2 as usize] = f;
    }
}

static TABLE: LazyLock<RwLock<DispatchTable>> =
    LazyLock::new(|| RwLock::new(DispatchTable::with_builtin_shapes()));

fn read_table<T>(f: impl FnOnce(&DispatchTable) -> T) -> T {
    // The table only holds function pointers, so a panic while writing cannot corrupt it.
    f(&TABLE.read().unwrap_or_else(|e| e.into_inner()))
}

fn write_table(f: impl FnOnce(&mut DispatchTable)) {
    f(&mut TABLE.write().unwrap_or_else(|e| e.into_inner()));
}

/// Registers the function that collides shapes of type `t1` with shapes of type `t2`.
pub fn register_collide_shape(t1: ShapeSubType, t2: ShapeSubType, f: CollideShapeFn) {
    write_table(|t| t.register_collide(t1, t2, f));
}

/// Registers the function that casts shapes of type `t1` against shapes of type `t2`.
pub fn register_cast_shape(t1: ShapeSubType, t2: ShapeSubType, f: CastShapeFn) {
    write_table(|t| t.register_cast(t1, t2, f));
}

/// Collides `shape1` with `shape2` and reports every hit to `collector`.
///
/// Scales are local (around each center of mass), the transforms place the centers of mass in
/// world space. `filter` can reject any pair of (sub) shapes.
#[allow(clippy::too_many_arguments)]
pub fn collide_shape_vs_shape(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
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
    if !filter.should_collide_pair(
        shape1,
        sub_shape_id_creator1.id(),
        shape2,
        sub_shape_id_creator2.id(),
    ) {
        return;
    }
    let f = read_table(|t| t.collide[shape1.sub_type() as usize][shape2.sub_type() as usize]);
    f(
        shape1,
        shape2,
        scale1,
        scale2,
        center_of_mass_transform1,
        center_of_mass_transform2,
        sub_shape_id_creator1,
        sub_shape_id_creator2,
        settings,
        collector,
        filter,
    );
}

/// Casts `shape_cast` (given relative to the center of mass of `shape`) against `shape` scaled by
/// `scale`. `center_of_mass_transform2` places `shape` in world space; hits are reported in world space.
#[allow(clippy::too_many_arguments)]
pub fn cast_shape_vs_shape_local_space(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    if !filter.should_collide_pair(
        shape_cast.shape,
        sub_shape_id_creator1.id(),
        shape,
        sub_shape_id_creator2.id(),
    ) {
        return;
    }
    let f = read_table(|t| t.cast[shape_cast.shape.sub_type() as usize][shape.sub_type() as usize]);
    f(
        shape_cast,
        settings,
        shape,
        scale,
        filter,
        center_of_mass_transform2,
        sub_shape_id_creator1,
        sub_shape_id_creator2,
        collector,
    );
}

/// Like [`cast_shape_vs_shape_local_space`] for a cast given in world space.
#[allow(clippy::too_many_arguments)]
pub fn cast_shape_vs_shape_world_space(
    shape_cast_world: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let local =
        shape_cast_world.post_transformed(&inverse_rotation_translation(center_of_mass_transform2));
    cast_shape_vs_shape_local_space(
        &local,
        settings,
        shape,
        scale,
        filter,
        center_of_mass_transform2,
        sub_shape_id_creator1,
        sub_shape_id_creator2,
        collector,
    );
}

/// Shape filter with the two shapes of a pair swapped.
pub struct ReversedShapeFilter<'a>(pub &'a dyn ShapeFilter);

impl ShapeFilter for ReversedShapeFilter<'_> {
    fn should_collide(&self, shape: &dyn Shape, sub_shape_id: SubShapeId) -> bool {
        self.0.should_collide(shape, sub_shape_id)
    }

    fn should_collide_pair(
        &self,
        shape1: &dyn Shape,
        sub_shape_id1: SubShapeId,
        shape2: &dyn Shape,
        sub_shape_id2: SubShapeId,
    ) -> bool {
        self.0
            .should_collide_pair(shape2, sub_shape_id2, shape1, sub_shape_id1)
    }
}

/// Forwards reversed collide results; the early-out fraction is the wrapped collector's.
struct ReversedCollideCollector<'a, 'b>(&'a mut CollideShapeCollector<'b>);

impl CollisionCollector<CollideShapeResult> for ReversedCollideCollector<'_, '_> {
    fn add_hit(&mut self, hit: &CollideShapeResult) {
        self.0.add_hit(&hit.reversed());
    }
    fn early_out_fraction(&self) -> f32 {
        self.0.early_out_fraction()
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.0.reset_early_out_fraction(fraction);
    }
}

/// Forwards reversed cast results; the early-out fraction is the wrapped collector's.
struct ReversedCastCollector<'a, 'b> {
    inner: &'a mut CastShapeCollector<'b>,
    world_direction: Vec3A,
}

impl CollisionCollector<ShapeCastResult> for ReversedCastCollector<'_, '_> {
    fn add_hit(&mut self, hit: &ShapeCastResult) {
        self.inner.add_hit(&hit.reversed(self.world_direction));
    }
    fn early_out_fraction(&self) -> f32 {
        self.inner.early_out_fraction()
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.inner.reset_early_out_fraction(fraction);
    }
}

/// A [`CollideShapeFn`] that collides the pair the other way around and swaps the results back;
/// register it when a function only exists for the reversed pair.
#[allow(clippy::too_many_arguments)]
pub fn reversed_collide_shape(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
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
    collide_shape_vs_shape(
        shape2,
        shape1,
        scale2,
        scale1,
        center_of_mass_transform2,
        center_of_mass_transform1,
        sub_shape_id_creator2,
        sub_shape_id_creator1,
        settings,
        &mut ReversedCollideCollector(collector),
        &ReversedShapeFilter(filter),
    );
}

/// A [`CastShapeFn`] that casts the target shape against the moving one (in the opposite
/// direction) and swaps the results back.
#[allow(clippy::too_many_arguments)]
pub fn reversed_cast_shape(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    sub_shape_id_creator1: SubShapeIdCreator,
    sub_shape_id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    // The cast is local to shape 2; express shape 2 relative to the start of shape 1.
    let com_start_inv = inverse_rotation_translation(&shape_cast.center_of_mass_start);
    let local_cast = ShapeCast::new(
        shape,
        scale,
        com_start_inv,
        -com_start_inv.transform_vector3a(shape_cast.direction),
    );
    let shape1_com = *center_of_mass_transform2 * shape_cast.center_of_mass_start;
    let world_direction = -center_of_mass_transform2.transform_vector3a(shape_cast.direction);
    cast_shape_vs_shape_local_space(
        &local_cast,
        settings,
        shape_cast.shape,
        shape_cast.scale,
        &ReversedShapeFilter(filter),
        &shape1_com,
        sub_shape_id_creator2,
        sub_shape_id_creator1,
        &mut ReversedCastCollector {
            inner: collector,
            world_direction,
        },
    );
}
