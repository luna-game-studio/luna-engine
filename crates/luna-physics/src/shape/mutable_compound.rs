//! Compound shape optimized for adding, removing and moving children (a flat list of children).

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CollidePointCollector, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::ray::RayInvDirection;
use crate::geometry::{AABox, OrientedBox};
use crate::math::{Quat, Vec3A};
use crate::shape::compound::{
    CastRayCollectorVisitor, CastRayVisitor, CollidePointVisitor, CompoundData, CompoundVisitor,
    IntersectingAABoxVisitor, IntersectingOrientedBoxVisitor, SubShape, WalkSubShapes,
    compound_shape_common, register_compound,
};
use crate::shape::{
    CompoundShape, CompoundShapeSettings, Shape, ShapeError, ShapeRef, ShapeResult, ShapeSettings,
    ShapeStats, ShapeSubType, SubShapeId, SubShapeIdCreator,
};

/// Settings for a [`MutableCompoundShape`] (may be empty).
#[derive(Clone, Debug, Default)]
pub struct MutableCompoundShapeSettings(pub CompoundShapeSettings);

impl Deref for MutableCompoundShapeSettings {
    type Target = CompoundShapeSettings;
    fn deref(&self) -> &CompoundShapeSettings {
        &self.0
    }
}

impl DerefMut for MutableCompoundShapeSettings {
    fn deref_mut(&mut self) -> &mut CompoundShapeSettings {
        &mut self.0
    }
}

impl MutableCompoundShapeSettings {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ShapeSettings for MutableCompoundShapeSettings {
    fn create(&self) -> ShapeResult {
        Ok(Arc::new(MutableCompoundShape::from_settings(self)?))
    }
}

/// A compound whose children can be added, removed and moved. Queries test every child's
/// bounds. Edits take `&mut self`, so a shape shared through an `Arc` must be cloned (or
/// uniquely owned) to change; sub shape ids of other children may change with an edit.
#[derive(Clone, Debug, Default)]
pub struct MutableCompoundShape {
    pub(super) compound: CompoundData,
    /// Bounds of every child in compound space.
    pub(super) sub_shape_bounds: Vec<AABox>,
}

impl MutableCompoundShape {
    /// An empty compound.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_settings(settings: &CompoundShapeSettings) -> Result<Self, ShapeError> {
        let mut shape = Self {
            compound: CompoundData {
                user_data: settings.user_data,
                sub_shapes: settings
                    .sub_shapes
                    .iter()
                    .map(SubShape::from_settings)
                    .collect::<Result<_, _>>()?,
                ..Default::default()
            },
            sub_shape_bounds: Vec::new(),
        };
        shape.adjust_center_of_mass();
        shape.calculate_sub_shape_bounds(0, shape.compound.sub_shapes.len());
        if shape.sub_shape_id_bits_recursive() > SubShapeId::MAX_BITS {
            return Err(ShapeError::new(
                "Compound hierarchy is too deep and exceeds the amount of available sub shape ID bits",
            ));
        }
        Ok(shape)
    }

    fn calculate_local_bounds(&mut self) {
        self.compound.local_bounds = if self.sub_shape_bounds.is_empty() {
            AABox::new(Vec3A::ZERO, Vec3A::ZERO)
        } else {
            self.sub_shape_bounds
                .iter()
                .fold(AABox::EMPTY, |mut acc, b| {
                    acc.encapsulate_box(b);
                    acc
                })
        };
        self.compound.calculate_inner_radius();
    }

    fn calculate_sub_shape_bounds(&mut self, start: usize, count: usize) {
        let subs = &self.compound.sub_shapes;
        self.sub_shape_bounds.resize(subs.len(), AABox::EMPTY);
        for (bounds, s) in self.sub_shape_bounds[start..start + count]
            .iter_mut()
            .zip(&subs[start..])
        {
            *bounds = CompoundData::child_bounds(s);
        }
        self.calculate_local_bounds();
    }

    /// Adds a child at `index` (`None` = at the end) and returns its index. `position` and
    /// `rotation` are in the space the compound was authored in.
    pub fn add_shape(
        &mut self,
        position: Vec3A,
        rotation: Quat,
        shape: ShapeRef,
        user_data: u32,
        index: Option<usize>,
    ) -> usize {
        let mut sub_shape = SubShape::new(shape, user_data);
        sub_shape.set_transform(position, rotation, self.compound.center_of_mass);
        let len = self.compound.sub_shapes.len();
        match index {
            Some(i) if i < len => {
                self.compound.sub_shapes.insert(i, sub_shape);
                self.calculate_sub_shape_bounds(i, len + 1 - i);
                i
            }
            _ => {
                self.compound.sub_shapes.push(sub_shape);
                self.calculate_sub_shape_bounds(len, 1);
                len
            }
        }
    }

    pub fn remove_shape(&mut self, index: usize) {
        self.compound.sub_shapes.remove(index);
        self.sub_shape_bounds.remove(index);
        self.calculate_local_bounds();
    }

    /// Moves child `index`.
    pub fn modify_shape(&mut self, index: usize, position: Vec3A, rotation: Quat) {
        let com = self.compound.center_of_mass;
        self.compound.sub_shapes[index].set_transform(position, rotation, com);
        self.calculate_sub_shape_bounds(index, 1);
    }

    /// Moves child `index` and replaces its shape.
    pub fn modify_shape_and_replace(
        &mut self,
        index: usize,
        position: Vec3A,
        rotation: Quat,
        shape: ShapeRef,
    ) {
        let com = self.compound.center_of_mass;
        let s = &mut self.compound.sub_shapes[index];
        s.shape = shape;
        s.set_transform(position, rotation, com);
        self.calculate_sub_shape_bounds(index, 1);
    }

    /// Moves the children from `start` on in one go (bounds are updated once).
    pub fn modify_shapes(&mut self, start: usize, positions: &[Vec3A], rotations: &[Quat]) {
        debug_assert_eq!(positions.len(), rotations.len());
        let com = self.compound.center_of_mass;
        for (s, (&p, &r)) in self.compound.sub_shapes[start..]
            .iter_mut()
            .zip(positions.iter().zip(rotations))
        {
            s.set_transform(p, r, com);
        }
        self.calculate_sub_shape_bounds(start, positions.len());
    }

    /// Recomputes the center of mass from the children and recenters them around it. Bodies
    /// using the shape must be told about the changed center of mass.
    pub fn adjust_center_of_mass(&mut self) {
        let com = self.compound.children_center_of_mass();
        for s in &mut self.compound.sub_shapes {
            s.set_position_com(s.position_com() - com);
        }
        for b in &mut self.sub_shape_bounds {
            b.translate(-com);
        }
        self.compound.local_bounds.translate(-com);
        self.compound.center_of_mass += com;
    }
}

impl WalkSubShapes for MutableCompoundShape {
    fn walk(&self, visitor: &mut dyn CompoundVisitor) {
        for (i, b) in self.sub_shape_bounds.iter().enumerate() {
            // The early-out value changes with every hit, so test against the current one.
            if visitor.test_bounds(b) < visitor.early_out() {
                visitor.visit_shape(&self.compound.sub_shapes[i], i as u32);
                if visitor.should_abort() {
                    break;
                }
            }
        }
    }
}

impl CompoundShape for MutableCompoundShape {
    fn sub_shapes(&self) -> &[SubShape] {
        &self.compound.sub_shapes
    }

    fn intersecting_sub_shapes(&self, bounds: &AABox) -> Vec<u32> {
        let mut out = Vec::new();
        self.walk(&mut IntersectingAABoxVisitor {
            bounds: *bounds,
            out: &mut out,
        });
        out
    }

    fn intersecting_sub_shapes_oriented(&self, bounds: &OrientedBox) -> Vec<u32> {
        let mut out = Vec::new();
        self.walk(&mut IntersectingOrientedBoxVisitor {
            bounds: *bounds,
            out: &mut out,
        });
        out
    }
}

impl Shape for MutableCompoundShape {
    compound_shape_common!(ShapeSubType::MutableCompound);

    fn cast_ray(
        &self,
        ray: &RayCast,
        id_creator: SubShapeIdCreator,
        hit: &mut RayCastResult,
    ) -> bool {
        let mut visitor = CastRayVisitor {
            ray: *ray,
            inv_direction: RayInvDirection::new(ray.direction),
            hit,
            id_creator,
            bits: self.sub_shape_id_bits(),
            return_value: false,
        };
        self.walk(&mut visitor);
        visitor.return_value
    }

    fn cast_ray_with_collector(
        &self,
        ray: &RayCast,
        settings: &RayCastSettings,
        id_creator: SubShapeIdCreator,
        collector: &mut CastRayCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        self.walk(&mut CastRayCollectorVisitor {
            ray: *ray,
            inv_direction: RayInvDirection::new(ray.direction),
            settings,
            collector,
            filter,
            id_creator,
            bits: self.sub_shape_id_bits(),
        });
    }

    fn collide_point(
        &self,
        point: Vec3A,
        id_creator: SubShapeIdCreator,
        collector: &mut CollidePointCollector,
        filter: &dyn ShapeFilter,
    ) {
        if !filter.should_collide(self, id_creator.id()) {
            return;
        }
        self.walk(&mut CollidePointVisitor {
            point,
            collector,
            filter,
            id_creator,
            bits: self.sub_shape_id_bits(),
        });
    }

    fn stats(&self) -> ShapeStats {
        ShapeStats {
            size_bytes: std::mem::size_of::<Self>()
                + self.compound.sub_shapes.len() * std::mem::size_of::<SubShape>()
                + self.sub_shape_bounds.len() * std::mem::size_of::<AABox>(),
            num_triangles: 0,
        }
    }
}

pub(crate) fn register(table: &mut DispatchTable) {
    register_compound::<MutableCompoundShape>(table, ShapeSubType::MutableCompound);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{
        AllHitCollector, CollidePointResult, CollideShapeResult, CollideShapeSettings,
        DefaultShapeFilter, collide_shape_vs_shape,
    };
    use crate::math::Affine3A;
    use crate::settings::DEFAULT_CONVEX_RADIUS;
    use crate::shape::{BoxShape, SphereShape};

    fn sphere(radius: f32) -> ShapeRef {
        Arc::new(SphereShape::new(radius))
    }

    fn v(x: f32, y: f32, z: f32) -> Vec3A {
        Vec3A::new(x, y, z)
    }

    fn point_hits(shape: &MutableCompoundShape, point: Vec3A) -> Vec<CollidePointResult> {
        let mut collector = AllHitCollector::new();
        shape.collide_point(
            point - shape.center_of_mass(),
            SubShapeIdCreator::new(),
            &mut collector,
            &DefaultShapeFilter,
        );
        collector.hits
    }

    /// The child containing `point`, if any.
    fn child_hit(shape: &MutableCompoundShape, point: Vec3A) -> Option<ShapeRef> {
        let hits = point_hits(shape, point);
        assert!(hits.len() <= 1);
        hits.first().map(|h| {
            let (index, _) = shape.sub_shape_index_from_id(h.sub_shape_id2);
            shape.sub_shapes()[index as usize].shape.clone()
        })
    }

    #[track_caller]
    fn check_children(shape: &MutableCompoundShape, expected: &[&ShapeRef]) {
        assert_eq!(shape.sub_shapes().len(), expected.len());
        for (s, e) in shape.sub_shapes().iter().zip(expected) {
            assert!(Arc::ptr_eq(&s.shape, e));
        }
    }

    #[track_caller]
    fn check_hits(shape: &MutableCompoundShape, expected: &[(Vec3A, Option<&ShapeRef>)]) {
        for &(p, e) in expected {
            match (child_hit(shape, p), e) {
                (None, None) => {}
                (Some(h), Some(e)) => assert!(Arc::ptr_eq(&h, e), "wrong child at {p}"),
                (h, e) => panic!("at {p}: hit {h:?}, expected {e:?}"),
            }
        }
    }

    #[test]
    fn children_can_be_inserted_and_removed_anywhere() {
        let sphere1 = sphere(1.0);
        let mut settings = MutableCompoundShapeSettings::new();
        settings.add_shape(Vec3A::ZERO, Quat::IDENTITY, sphere1.clone(), 0);
        let mut shape = MutableCompoundShape::from_settings(&settings).unwrap();
        let (p0, p10, p15, p20) = (
            Vec3A::ZERO,
            v(10.0, 0.0, 0.0),
            v(15.0, 0.0, 0.0),
            v(20.0, 0.0, 0.0),
        );
        let bounds = |min: Vec3A, max: Vec3A| AABox::new(min, max);

        check_children(&shape, &[&sphere1]);
        assert_eq!(shape.local_bounds(), bounds(Vec3A::splat(-1.0), Vec3A::ONE));
        check_hits(&shape, &[(p0, Some(&sphere1))]);

        let sphere2 = sphere(2.0);
        assert_eq!(
            shape.add_shape(p10, Quat::IDENTITY, sphere2.clone(), 0, Some(0)),
            0
        );
        check_children(&shape, &[&sphere2, &sphere1]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(-1.0, -2.0, -2.0), v(12.0, 2.0, 2.0))
        );
        check_hits(&shape, &[(p0, Some(&sphere1)), (p10, Some(&sphere2))]);

        let sphere3 = sphere(3.0);
        assert_eq!(
            shape.add_shape(p20, Quat::IDENTITY, sphere3.clone(), 0, Some(2)),
            2
        );
        check_children(&shape, &[&sphere2, &sphere1, &sphere3]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(-1.0, -3.0, -3.0), v(23.0, 3.0, 3.0))
        );
        check_hits(
            &shape,
            &[
                (p0, Some(&sphere1)),
                (p10, Some(&sphere2)),
                (p20, Some(&sphere3)),
            ],
        );

        shape.remove_shape(1);
        check_children(&shape, &[&sphere2, &sphere3]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(8.0, -3.0, -3.0), v(23.0, 3.0, 3.0))
        );
        check_hits(
            &shape,
            &[(p0, None), (p10, Some(&sphere2)), (p20, Some(&sphere3))],
        );

        let sphere4 = sphere(4.0);
        assert_eq!(
            shape.add_shape(p0, Quat::IDENTITY, sphere4.clone(), 0, None),
            2
        );
        check_children(&shape, &[&sphere2, &sphere3, &sphere4]);
        assert_eq!(
            shape.local_bounds(),
            bounds(Vec3A::splat(-4.0), v(23.0, 4.0, 4.0))
        );
        check_hits(
            &shape,
            &[
                (p0, Some(&sphere4)),
                (p10, Some(&sphere2)),
                (p20, Some(&sphere3)),
            ],
        );

        let sphere5 = sphere(1.0);
        assert_eq!(
            shape.add_shape(p15, Quat::IDENTITY, sphere5.clone(), 0, Some(1)),
            1
        );
        check_children(&shape, &[&sphere2, &sphere5, &sphere3, &sphere4]);
        assert_eq!(
            shape.local_bounds(),
            bounds(Vec3A::splat(-4.0), v(23.0, 4.0, 4.0))
        );
        check_hits(
            &shape,
            &[
                (p0, Some(&sphere4)),
                (p10, Some(&sphere2)),
                (p15, Some(&sphere5)),
                (p20, Some(&sphere3)),
            ],
        );

        shape.remove_shape(3);
        check_children(&shape, &[&sphere2, &sphere5, &sphere3]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(8.0, -3.0, -3.0), v(23.0, 3.0, 3.0))
        );
        check_hits(
            &shape,
            &[
                (p0, None),
                (p10, Some(&sphere2)),
                (p15, Some(&sphere5)),
                (p20, Some(&sphere3)),
            ],
        );

        shape.remove_shape(1);
        check_children(&shape, &[&sphere2, &sphere3]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(8.0, -3.0, -3.0), v(23.0, 3.0, 3.0))
        );
        check_hits(
            &shape,
            &[
                (p0, None),
                (p10, Some(&sphere2)),
                (p15, None),
                (p20, Some(&sphere3)),
            ],
        );

        shape.remove_shape(1);
        check_children(&shape, &[&sphere2]);
        assert_eq!(
            shape.local_bounds(),
            bounds(v(8.0, -2.0, -2.0), v(12.0, 2.0, 2.0))
        );
        check_hits(
            &shape,
            &[(p0, None), (p10, Some(&sphere2)), (p15, None), (p20, None)],
        );

        shape.remove_shape(0);
        check_children(&shape, &[]);
        assert_eq!(shape.local_bounds(), bounds(Vec3A::ZERO, Vec3A::ZERO));
        check_hits(&shape, &[(p0, None), (p10, None), (p15, None), (p20, None)]);
    }

    fn unit_box(user_data: u64) -> ShapeRef {
        let mut b = BoxShape::new(Vec3A::ONE, DEFAULT_CONVEX_RADIUS);
        b.set_user_data(user_data);
        Arc::new(b)
    }

    #[track_caller]
    fn check_user_data_at(shape: &MutableCompoundShape, point: Vec3A, user_data: u64) {
        let hits = point_hits(shape, point);
        assert_eq!(hits.len(), 1);
        assert_eq!(shape.sub_shape_user_data(hits[0].sub_shape_id2), user_data);
    }

    #[test]
    fn adjusting_center_of_mass_recenters_children() {
        let mut settings = MutableCompoundShapeSettings::new();
        settings.add_shape(v(-1.0, 0.0, 0.0), Quat::IDENTITY, unit_box(1), 0);
        let mut shape = MutableCompoundShape::from_settings(&settings).unwrap();
        assert_eq!(shape.center_of_mass(), v(-1.0, 0.0, 0.0));
        assert_eq!(
            shape.local_bounds(),
            AABox::new(Vec3A::splat(-1.0), Vec3A::ONE)
        );
        check_user_data_at(&shape, v(-0.5, 0.0, 0.0), 1);

        shape.add_shape(v(1.0, 0.0, 0.0), Quat::IDENTITY, unit_box(2), 0, None);
        assert_eq!(shape.center_of_mass(), v(-1.0, 0.0, 0.0));
        assert_eq!(
            shape.local_bounds(),
            AABox::new(Vec3A::splat(-1.0), v(3.0, 1.0, 1.0))
        );
        check_user_data_at(&shape, v(-0.5, 0.0, 0.0), 1);
        check_user_data_at(&shape, v(0.5, 0.0, 0.0), 2);

        shape.adjust_center_of_mass();
        assert_eq!(shape.center_of_mass(), Vec3A::ZERO);
        assert_eq!(
            shape.local_bounds(),
            AABox::new(v(-2.0, -1.0, -1.0), v(2.0, 1.0, 1.0))
        );
        check_user_data_at(&shape, v(-0.5, 0.0, 0.0), 1);
        check_user_data_at(&shape, v(0.5, 0.0, 0.0), 2);
    }

    #[test]
    fn empty_compound_collides_with_nothing_until_a_child_is_added() {
        let mut shape = MutableCompoundShape::new();
        let big_box = BoxShape::new(Vec3A::splat(10000.0), DEFAULT_CONVEX_RADIUS);
        let hits = |shape: &MutableCompoundShape| {
            let mut collector = AllHitCollector::<CollideShapeResult>::new();
            collide_shape_vs_shape(
                &big_box,
                shape,
                Vec3A::ONE,
                Vec3A::ONE,
                &Affine3A::IDENTITY,
                &Affine3A::IDENTITY,
                SubShapeIdCreator::new(),
                SubShapeIdCreator::new(),
                &CollideShapeSettings::default(),
                &mut collector,
                &DefaultShapeFilter,
            );
            collector.hits.len()
        };
        assert_eq!(hits(&shape), 0);

        shape.add_shape(Vec3A::ZERO, Quat::IDENTITY, unit_box(0), 0, None);
        assert_eq!(hits(&shape), 1);
    }

    #[test]
    fn clone_is_independent_of_the_original() {
        let mut shape = MutableCompoundShape::new();
        shape.add_shape(Vec3A::ZERO, Quat::IDENTITY, sphere(1.0), 0, None);
        let copy = shape.clone();
        shape.modify_shape(0, v(5.0, 0.0, 0.0), Quat::IDENTITY);
        assert_eq!(
            copy.local_bounds(),
            AABox::new(Vec3A::splat(-1.0), Vec3A::ONE)
        );
        assert_eq!(
            shape.local_bounds(),
            AABox::new(v(4.0, -1.0, -1.0), v(6.0, 1.0, 1.0))
        );
    }
}
