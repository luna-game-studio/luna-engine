//! What static and mutable compound shapes share: sub shapes, their settings, mass and bounds
//! bookkeeping, and the visitors that queries run over the sub shapes.

use crate::collision::{
    CastRayCollector, CastShapeCollector, CollidePointCollector, CollideShapeCollector,
    CollideShapeSettings, CollisionCollector, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeCast, ShapeCastSettings, ShapeFilter, cast_shape_vs_shape_local_space,
    collide_shape_vs_shape,
};
use crate::geometry::ray::{RayInvDirection, ray_aabox};
use crate::geometry::{AABox, OrientedBox};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, Quat, Vec3A, inverse_rotation_translation};
use crate::query::TransformedShape;
use crate::shape::{
    MassProperties, Shape, ShapeError, ShapeRef, ShapeSource, ShapeSubType, SubShapeId,
    SubShapeIdCreator, SupportingFace, TriangleSink, placed, scale_helpers,
};

/// One child of a compound shape as authored.
#[derive(Clone, Debug)]
pub struct SubShapeSettings {
    pub shape: ShapeSource,
    pub position: Vec3A,
    pub rotation: Quat,
    /// Per child user data, read with `CompoundShape::compound_user_data`.
    pub user_data: u32,
}

/// Children of a compound shape.
#[derive(Clone, Debug, Default)]
pub struct CompoundShapeSettings {
    pub sub_shapes: Vec<SubShapeSettings>,
    pub user_data: u64,
}

impl CompoundShapeSettings {
    /// Adds a child placed at `position` with `rotation`.
    pub fn add_shape(
        &mut self,
        position: Vec3A,
        rotation: Quat,
        shape: impl Into<ShapeSource>,
        user_data: u32,
    ) {
        self.sub_shapes.push(SubShapeSettings {
            shape: shape.into(),
            position,
            rotation,
            user_data,
        });
    }
}

/// A child of a compound shape, placed relative to the compound's center of mass.
#[derive(Clone, Debug)]
pub struct SubShape {
    pub shape: ShapeRef,
    pub user_data: u32,
    pub(super) position_com: Vec3A,
    pub(super) rotation: Quat,
    pub(super) is_rotation_identity: bool,
}

impl SubShape {
    pub(crate) fn from_settings(settings: &SubShapeSettings) -> Result<Self, ShapeError> {
        let mut s = Self::new(settings.shape.create()?, settings.user_data);
        // The center of mass of the compound is not known yet.
        s.set_transform(settings.position, settings.rotation, Vec3A::ZERO);
        Ok(s)
    }

    pub(crate) fn new(shape: ShapeRef, user_data: u32) -> Self {
        Self {
            shape,
            user_data,
            position_com: Vec3A::ZERO,
            rotation: Quat::IDENTITY,
            is_rotation_identity: true,
        }
    }

    /// Places the child at `position`/`rotation` (authoring space of a compound whose center of
    /// mass is `center_of_mass`).
    pub(crate) fn set_transform(&mut self, position: Vec3A, rotation: Quat, center_of_mass: Vec3A) {
        self.position_com = position - center_of_mass + rotation * self.shape.center_of_mass();
        self.is_rotation_identity = rotation.abs_diff_eq(Quat::IDENTITY, 1.0e-6)
            || rotation.abs_diff_eq(-Quat::IDENTITY, 1.0e-6);
        self.rotation = if self.is_rotation_identity {
            Quat::IDENTITY
        } else {
            rotation
        };
    }

    pub(crate) fn set_position_com(&mut self, position_com: Vec3A) {
        self.position_com = position_com;
    }

    /// Center of mass of the child relative to the compound's center of mass.
    pub fn position_com(&self) -> Vec3A {
        self.position_com
    }

    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    /// Child center of mass transform within the compound scaled by `scale` (scale excluded).
    pub fn local_transform_no_scale(&self, scale: Vec3A) -> Affine3A {
        debug_assert!(self.is_valid_scale(scale));
        Affine3A::from_rotation_translation(self.rotation, (scale * self.position_com).into())
    }

    /// Whether `scale` of the compound can be applied to this child without shear.
    pub fn is_valid_scale(&self, scale: Vec3A) -> bool {
        self.is_rotation_identity
            || scale_helpers::is_uniform_scale(scale)
            || scale_helpers::can_scale_be_rotated(self.rotation, scale)
    }

    /// `scale` of the compound expressed in the space of this child.
    pub fn transform_scale(&self, scale: Vec3A) -> Vec3A {
        if self.is_rotation_identity || scale_helpers::is_uniform_scale(scale) {
            scale
        } else {
            scale_helpers::rotate_scale(self.rotation, scale)
        }
    }
}

/// Bits needed to address `n` children.
pub(crate) fn sub_shape_id_bits(n: usize) -> u32 {
    32 - (n as u32).wrapping_sub(1).leading_zeros()
}

/// A shape made of rotated and translated child shapes, centered around its center of mass.
pub trait CompoundShape: Shape {
    fn sub_shapes(&self) -> &[SubShape];

    /// Indices of the children whose bounds overlap `bounds` (compound space).
    fn intersecting_sub_shapes(&self, bounds: &AABox) -> Vec<u32>;

    /// Indices of the children whose bounds overlap the oriented box (compound space).
    fn intersecting_sub_shapes_oriented(&self, bounds: &OrientedBox) -> Vec<u32>;

    fn num_sub_shapes(&self) -> usize {
        self.sub_shapes().len()
    }

    fn sub_shape(&self, index: usize) -> &SubShape {
        &self.sub_shapes()[index]
    }

    /// User data of child `index`.
    fn compound_user_data(&self, index: usize) -> u32 {
        self.sub_shapes()[index].user_data
    }

    /// Bits this compound adds to a sub shape id.
    fn sub_shape_id_bits(&self) -> u32 {
        sub_shape_id_bits(self.sub_shapes().len())
    }

    /// Whether `id` addresses an existing child.
    fn is_sub_shape_id_valid(&self, id: SubShapeId) -> bool {
        (id.pop_id(self.sub_shape_id_bits()).0 as usize) < self.sub_shapes().len()
    }

    /// The child index in `id` and the rest of the id.
    fn sub_shape_index_from_id(&self, id: SubShapeId) -> (u32, SubShapeId) {
        let (index, remainder) = id.pop_id(self.sub_shape_id_bits());
        debug_assert!(
            (index as usize) < self.sub_shapes().len(),
            "Invalid SubShapeID"
        );
        (index, remainder)
    }

    /// Appends child `index` to the id being built in `parent`.
    fn sub_shape_id_from_index(&self, index: u32, parent: SubShapeIdCreator) -> SubShapeIdCreator {
        parent.push_id(index, self.sub_shape_id_bits())
    }
}

/// State and behaviour shared by both compound shapes.
#[derive(Clone, Debug)]
pub(crate) struct CompoundData {
    pub center_of_mass: Vec3A,
    pub local_bounds: AABox,
    pub sub_shapes: Vec<SubShape>,
    pub inner_radius: f32,
    pub user_data: u64,
}

impl Default for CompoundData {
    fn default() -> Self {
        Self {
            center_of_mass: Vec3A::ZERO,
            local_bounds: AABox::new(Vec3A::ZERO, Vec3A::ZERO),
            sub_shapes: Vec::new(),
            inner_radius: f32::MAX,
            user_data: 0,
        }
    }
}

impl CompoundData {
    pub fn bits(&self) -> u32 {
        sub_shape_id_bits(self.sub_shapes.len())
    }

    pub fn calculate_inner_radius(&mut self) {
        self.inner_radius = self
            .sub_shapes
            .iter()
            .map(|s| s.shape.inner_radius())
            .fold(f32::MAX, f32::min);
    }

    /// Mass weighted center of the children.
    pub fn children_center_of_mass(&self) -> Vec3A {
        let mut mass = 0.0;
        let mut com = Vec3A::ZERO;
        for s in &self.sub_shapes {
            let m = s.shape.mass_properties().mass;
            mass += m;
            com += s.position_com * m;
        }
        if mass > 0.0 { com / mass } else { com }
    }

    /// Bounds of child `s` in compound space.
    pub fn child_bounds(s: &SubShape) -> AABox {
        let transform = Affine3A::from_rotation_translation(s.rotation, s.position_com.into());
        s.shape.world_space_bounds(&transform, Vec3A::ONE)
    }

    fn decode(&self, id: SubShapeId) -> (u32, SubShapeId) {
        id.pop_id(self.bits())
    }

    pub fn must_be_static(&self) -> bool {
        self.sub_shapes.iter().any(|s| s.shape.must_be_static())
    }

    pub fn sub_shape_id_bits_recursive(&self) -> u32 {
        let child_bits = self
            .sub_shapes
            .iter()
            .map(|s| s.shape.sub_shape_id_bits_recursive())
            .max()
            .unwrap_or(0);
        child_bits + self.bits()
    }

    pub fn world_space_bounds(&self, com_transform: &Affine3A, scale: Vec3A) -> AABox {
        if self.sub_shapes.is_empty() {
            // A point, so the broad phase never sees an inside-out box.
            let t = com_transform.translation;
            AABox::new(t, t)
        } else if self.sub_shapes.len() <= 10 {
            let mut bounds = AABox::EMPTY;
            for s in &self.sub_shapes {
                let transform = *com_transform * s.local_transform_no_scale(scale);
                bounds.encapsulate_box(
                    &s.shape
                        .world_space_bounds(&transform, s.transform_scale(scale)),
                );
            }
            bounds
        } else {
            // Many children: the transformed local bounds are cheaper (slightly larger).
            self.local_bounds.scaled(scale).transformed(com_transform)
        }
    }

    pub fn mass_properties(&self) -> MassProperties {
        let mut p = MassProperties::default();
        for s in &self.sub_shapes {
            let mut child = s.shape.mass_properties();
            child.rotate(&Mat3A::from_quat(s.rotation));
            child.translate(s.position_com);
            p.mass += child.mass;
            p.inertia += child.inertia;
        }
        p
    }

    pub fn material(&self, id: SubShapeId) -> &MaterialRef {
        let (index, remainder) = self.decode(id);
        self.sub_shapes[index as usize].shape.material(remainder)
    }

    pub fn leaf_shape(&self, id: SubShapeId) -> Option<(&dyn Shape, SubShapeId)> {
        let (index, remainder) = self.decode(id);
        self.sub_shapes
            .get(index as usize)?
            .shape
            .leaf_shape(remainder)
    }

    pub fn sub_shape_user_data(&self, id: SubShapeId) -> u64 {
        let (index, remainder) = self.decode(id);
        self.sub_shapes
            .get(index as usize)
            .map_or(0, |s| s.shape.sub_shape_user_data(remainder))
    }

    pub fn surface_normal(&self, id: SubShapeId, p: Vec3A) -> Vec3A {
        let (index, remainder) = self.decode(id);
        let s = &self.sub_shapes[index as usize];
        let to_child = inverse_rotation_translation(&Affine3A::from_rotation_translation(
            s.rotation,
            s.position_com.into(),
        ));
        let normal = s
            .shape
            .surface_normal(remainder, to_child.transform_point3a(p));
        s.rotation * normal
    }

    pub fn supporting_face(
        &self,
        id: SubShapeId,
        direction: Vec3A,
        scale: Vec3A,
        com_transform: &Affine3A,
        out: &mut SupportingFace,
    ) {
        let (index, remainder) = self.decode(id);
        let s = &self.sub_shapes[index as usize];
        let transform = s.local_transform_no_scale(scale);
        s.shape.supporting_face(
            remainder,
            transform.matrix3.transpose().mul_vec3a(direction),
            s.transform_scale(scale),
            &(*com_transform * transform),
            out,
        );
    }

    pub fn get_triangles(
        &self,
        bounds: &AABox,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
        sink: &mut TriangleSink,
    ) {
        for s in &self.sub_shapes {
            let mut stop = false;
            s.shape.get_triangles(
                bounds,
                position_com + rotation * (scale * s.position_com),
                rotation * s.rotation,
                s.transform_scale(scale),
                &mut |t, m| {
                    let flow = sink(t, m);
                    stop = flow.is_break();
                    flow
                },
            );
            if stop {
                return;
            }
        }
    }

    pub fn volume(&self) -> f32 {
        self.sub_shapes.iter().map(|s| s.shape.volume()).sum()
    }

    pub fn sub_shape_transformed_shape(
        &self,
        id: SubShapeId,
        position_com: Vec3A,
        rotation: Quat,
        scale: Vec3A,
    ) -> (TransformedShape, SubShapeId) {
        let (index, remainder) = self.decode(id);
        let s = &self.sub_shapes[index as usize];
        let ts = placed(
            &s.shape,
            position_com + rotation * (scale * s.position_com),
            rotation * s.rotation,
            s.transform_scale(scale),
            SubShapeIdCreator::new(),
        );
        (ts, remainder)
    }

    pub fn is_valid_scale(&self, scale: Vec3A) -> bool {
        !scale_helpers::is_zero_scale(scale)
            && self.sub_shapes.iter().all(|s| {
                s.is_valid_scale(scale) && s.shape.is_valid_scale(s.transform_scale(scale))
            })
    }

    pub fn make_scale_valid(&self, scale: Vec3A) -> Vec3A {
        let scale = scale_helpers::make_non_zero_scale(scale);
        if self.is_valid_scale(scale) {
            return scale;
        }
        let abs_uniform = scale_helpers::make_uniform_scale(scale.abs());
        let uniform = scale.signum() * abs_uniform;
        if self.is_valid_scale(uniform) {
            return uniform;
        }
        scale.x.signum() * abs_uniform
    }
}

/// Implements the `Shape` methods that are identical for both compound shapes (stored in a
/// `compound: CompoundData` field).
macro_rules! compound_shape_common {
    ($sub_type:expr) => {
        fn shape_type(&self) -> $crate::shape::ShapeType {
            $crate::shape::ShapeType::Compound
        }
        fn sub_type(&self) -> $crate::shape::ShapeSubType {
            $sub_type
        }
        fn user_data(&self) -> u64 {
            self.compound.user_data
        }
        fn set_user_data(&mut self, user_data: u64) {
            self.compound.user_data = user_data;
        }
        fn must_be_static(&self) -> bool {
            self.compound.must_be_static()
        }
        fn center_of_mass(&self) -> $crate::math::Vec3A {
            self.compound.center_of_mass
        }
        fn local_bounds(&self) -> $crate::geometry::AABox {
            self.compound.local_bounds
        }
        fn sub_shape_id_bits_recursive(&self) -> u32 {
            self.compound.sub_shape_id_bits_recursive()
        }
        fn world_space_bounds(
            &self,
            com_transform: &$crate::math::Affine3A,
            scale: $crate::math::Vec3A,
        ) -> $crate::geometry::AABox {
            self.compound.world_space_bounds(com_transform, scale)
        }
        fn inner_radius(&self) -> f32 {
            self.compound.inner_radius
        }
        fn mass_properties(&self) -> $crate::shape::MassProperties {
            self.compound.mass_properties()
        }
        fn leaf_shape(
            &self,
            id: $crate::shape::SubShapeId,
        ) -> Option<(&dyn $crate::shape::Shape, $crate::shape::SubShapeId)> {
            self.compound.leaf_shape(id)
        }
        fn material(&self, id: $crate::shape::SubShapeId) -> &$crate::material::MaterialRef {
            self.compound.material(id)
        }
        fn surface_normal(
            &self,
            id: $crate::shape::SubShapeId,
            p: $crate::math::Vec3A,
        ) -> $crate::math::Vec3A {
            self.compound.surface_normal(id, p)
        }
        fn supporting_face(
            &self,
            id: $crate::shape::SubShapeId,
            direction: $crate::math::Vec3A,
            scale: $crate::math::Vec3A,
            com_transform: &$crate::math::Affine3A,
            out: &mut $crate::shape::SupportingFace,
        ) {
            self.compound
                .supporting_face(id, direction, scale, com_transform, out)
        }
        fn sub_shape_user_data(&self, id: $crate::shape::SubShapeId) -> u64 {
            self.compound.sub_shape_user_data(id)
        }
        fn get_triangles(
            &self,
            bounds: &$crate::geometry::AABox,
            position_com: $crate::math::Vec3A,
            rotation: $crate::math::Quat,
            scale: $crate::math::Vec3A,
            sink: &mut $crate::shape::TriangleSink,
        ) {
            self.compound
                .get_triangles(bounds, position_com, rotation, scale, sink)
        }
        fn volume(&self) -> f32 {
            self.compound.volume()
        }
        fn is_valid_scale(&self, scale: $crate::math::Vec3A) -> bool {
            self.compound.is_valid_scale(scale)
        }
        fn make_scale_valid(&self, scale: $crate::math::Vec3A) -> $crate::math::Vec3A {
            self.compound.make_scale_valid(scale)
        }
        fn as_compound(&self) -> Option<&dyn $crate::shape::CompoundShape> {
            Some(self)
        }
        fn collect_transformed_shapes(
            &self,
            _this: &$crate::shape::ShapeRef,
            bounds: &$crate::geometry::AABox,
            position_com: $crate::math::Vec3A,
            rotation: $crate::math::Quat,
            scale: $crate::math::Vec3A,
            id_creator: $crate::shape::SubShapeIdCreator,
            collector: &mut dyn $crate::collision::CollisionCollector<$crate::query::TransformedShape>,
            filter: &dyn $crate::collision::ShapeFilter,
        ) {
            $crate::shape::compound::collect_transformed_shapes(
                self,
                bounds,
                position_com,
                rotation,
                scale,
                id_creator,
                collector,
                filter,
            )
        }
        fn sub_shape_transformed_shape(
            &self,
            _this: &$crate::shape::ShapeRef,
            id: $crate::shape::SubShapeId,
            position_com: $crate::math::Vec3A,
            rotation: $crate::math::Quat,
            scale: $crate::math::Vec3A,
        ) -> ($crate::query::TransformedShape, $crate::shape::SubShapeId) {
            self.compound
                .sub_shape_transformed_shape(id, position_com, rotation, scale)
        }
    };
}
pub(crate) use compound_shape_common;

/// A query walking the children of a compound. Ray-like visitors return entry distances and
/// visit closer children first; overlap visitors return 0 (overlap) or `f32::MAX` (miss).
pub(crate) trait CompoundVisitor {
    /// Entry distance of the query into `bounds` (a child's bounds in unscaled compound space).
    fn test_bounds(&self, bounds: &AABox) -> f32;
    /// Children with an entry distance below this are visited.
    fn early_out(&self) -> f32 {
        f32::MAX
    }
    fn visit_shape(&mut self, sub_shape: &SubShape, index: u32);
    /// True when no better hit can be found anymore.
    fn should_abort(&self) -> bool;
}

/// How a compound enumerates its children for a visitor (tree walk or flat list).
pub(crate) trait WalkSubShapes {
    fn walk(&self, visitor: &mut dyn CompoundVisitor);
}

fn overlap_distance(overlaps: bool) -> f32 {
    if overlaps { 0.0 } else { f32::MAX }
}

/// Reports the leaves of the children of `compound` whose scaled bounds overlap `bounds` (the
/// space `position_com`/`rotation` are in).
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_transformed_shapes<S: CompoundShape + WalkSubShapes>(
    compound: &S,
    bounds: &AABox,
    position_com: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    id_creator: SubShapeIdCreator,
    collector: &mut dyn CollisionCollector<TransformedShape>,
    filter: &dyn ShapeFilter,
) {
    if !filter.should_collide(compound, id_creator.id()) {
        return;
    }
    let to_local = inverse_rotation_translation(&Affine3A::from_rotation_translation(
        rotation,
        position_com.into(),
    ));
    compound.walk(&mut CollectTransformedShapesVisitor {
        bounds,
        local_bounds: OrientedBox::from_aabox(&to_local, bounds),
        position_com,
        rotation,
        scale,
        id_creator,
        bits: compound.sub_shape_id_bits(),
        collector,
        filter,
    });
}

struct CollectTransformedShapesVisitor<'a> {
    bounds: &'a AABox,
    /// `bounds` in compound space.
    local_bounds: OrientedBox,
    position_com: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    id_creator: SubShapeIdCreator,
    bits: u32,
    collector: &'a mut dyn CollisionCollector<TransformedShape>,
    filter: &'a dyn ShapeFilter,
}

impl CompoundVisitor for CollectTransformedShapesVisitor<'_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(
            self.local_bounds
                .overlaps_aabox(&b.scaled(self.scale), 1.0e-6),
        )
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        debug_assert!(s.is_valid_scale(self.scale));
        s.shape.collect_transformed_shapes(
            &s.shape,
            self.bounds,
            self.position_com + self.rotation * (self.scale * s.position_com),
            self.rotation * s.rotation,
            s.transform_scale(self.scale),
            self.id_creator.push_id(index, self.bits),
            self.collector,
            self.filter,
        );
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

pub(crate) struct CastRayVisitor<'a> {
    pub ray: RayCast,
    pub inv_direction: RayInvDirection,
    pub hit: &'a mut RayCastResult,
    pub id_creator: SubShapeIdCreator,
    pub bits: u32,
    pub return_value: bool,
}

impl CompoundVisitor for CastRayVisitor<'_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        ray_aabox(self.ray.origin, &self.inv_direction, b.min, b.max)
    }
    fn early_out(&self) -> f32 {
        self.hit.fraction
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        let id = self.id_creator.push_id(index, self.bits);
        let ray = self.ray.transformed(&to_child(s));
        if s.shape.cast_ray(&ray, id, self.hit) {
            self.return_value = true;
        }
    }
    fn should_abort(&self) -> bool {
        self.hit.fraction <= 0.0
    }
}

pub(crate) struct CastRayCollectorVisitor<'a, 'c> {
    pub ray: RayCast,
    pub inv_direction: RayInvDirection,
    pub settings: &'a RayCastSettings,
    pub collector: &'a mut CastRayCollector<'c>,
    pub filter: &'a dyn ShapeFilter,
    pub id_creator: SubShapeIdCreator,
    pub bits: u32,
}

impl CompoundVisitor for CastRayCollectorVisitor<'_, '_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        ray_aabox(self.ray.origin, &self.inv_direction, b.min, b.max)
    }
    fn early_out(&self) -> f32 {
        self.collector.early_out_fraction()
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        let id = self.id_creator.push_id(index, self.bits);
        let ray = self.ray.transformed(&to_child(s));
        s.shape
            .cast_ray_with_collector(&ray, self.settings, id, self.collector, self.filter);
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

pub(crate) struct CollidePointVisitor<'a, 'c> {
    pub point: Vec3A,
    pub collector: &'a mut CollidePointCollector<'c>,
    pub filter: &'a dyn ShapeFilter,
    pub id_creator: SubShapeIdCreator,
    pub bits: u32,
}

impl CompoundVisitor for CollidePointVisitor<'_, '_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(b.contains(self.point))
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        let id = self.id_creator.push_id(index, self.bits);
        s.shape.collide_point(
            to_child(s).transform_point3a(self.point),
            id,
            self.collector,
            self.filter,
        );
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

/// Transform from compound space to the space of child `s`.
fn to_child(s: &SubShape) -> Affine3A {
    inverse_rotation_translation(&Affine3A::from_rotation_translation(
        s.rotation,
        s.position_com.into(),
    ))
}

/// Intersecting children of an axis aligned box.
pub(crate) struct IntersectingAABoxVisitor<'a> {
    pub bounds: AABox,
    pub out: &'a mut Vec<u32>,
}

impl CompoundVisitor for IntersectingAABoxVisitor<'_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(self.bounds.overlaps(b))
    }
    fn visit_shape(&mut self, _: &SubShape, index: u32) {
        self.out.push(index);
    }
    fn should_abort(&self) -> bool {
        false
    }
}

/// Intersecting children of an oriented box.
pub(crate) struct IntersectingOrientedBoxVisitor<'a> {
    pub bounds: OrientedBox,
    pub out: &'a mut Vec<u32>,
}

impl CompoundVisitor for IntersectingOrientedBoxVisitor<'_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(self.bounds.overlaps_aabox(b, 1.0e-6))
    }
    fn visit_shape(&mut self, _: &SubShape, index: u32) {
        self.out.push(index);
    }
    fn should_abort(&self) -> bool {
        false
    }
}

struct CastShapeVisitor<'a, 'c> {
    inv_direction: RayInvDirection,
    box_center: Vec3A,
    box_extent: Vec3A,
    scale: Vec3A,
    shape_cast: &'a ShapeCast<'a>,
    settings: &'a ShapeCastSettings,
    filter: &'a dyn ShapeFilter,
    collector: &'a mut CastShapeCollector<'c>,
    center_of_mass_transform2: Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    bits: u32,
}

impl CompoundVisitor for CastShapeVisitor<'_, '_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        // Sweep the center of the cast shape's bounds against the child bounds grown by its extent.
        let b = b.scaled(self.scale);
        ray_aabox(
            self.box_center,
            &self.inv_direction,
            b.min - self.box_extent,
            b.max + self.box_extent,
        )
    }
    fn early_out(&self) -> f32 {
        self.collector.positive_early_out_fraction()
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        debug_assert!(s.is_valid_scale(self.scale));
        let id2 = self.id_creator2.push_id(index, self.bits);
        let local_transform =
            Affine3A::from_rotation_translation(s.rotation, (self.scale * s.position_com).into());
        let com2 = self.center_of_mass_transform2 * local_transform;
        let cast = self
            .shape_cast
            .post_transformed(&inverse_rotation_translation(&local_transform));
        cast_shape_vs_shape_local_space(
            &cast,
            self.settings,
            &*s.shape,
            s.transform_scale(self.scale),
            self.filter,
            &com2,
            self.id_creator1,
            id2,
            self.collector,
        );
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

struct CollideCompoundVsShapeVisitor<'a, 'c> {
    settings: &'a CollideShapeSettings,
    collector: &'a mut CollideShapeCollector<'c>,
    shape2: &'a dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: Affine3A,
    transform2: Affine3A,
    bounds_of2_in_space_of1: AABox,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    bits: u32,
    filter: &'a dyn ShapeFilter,
}

impl CompoundVisitor for CollideCompoundVsShapeVisitor<'_, '_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(
            b.scaled(self.scale1)
                .overlaps(&self.bounds_of2_in_space_of1),
        )
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        let transform1 = self.transform1 * s.local_transform_no_scale(self.scale1);
        let id1 = self.id_creator1.push_id(index, self.bits);
        collide_shape_vs_shape(
            &*s.shape,
            self.shape2,
            s.transform_scale(self.scale1),
            self.scale2,
            &transform1,
            &self.transform2,
            id1,
            self.id_creator2,
            self.settings,
            self.collector,
            self.filter,
        );
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

struct CollideShapeVsCompoundVisitor<'a, 'c> {
    settings: &'a CollideShapeSettings,
    collector: &'a mut CollideShapeCollector<'c>,
    shape1: &'a dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: Affine3A,
    transform2: Affine3A,
    bounds_of1_in_space_of2: AABox,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    bits: u32,
    filter: &'a dyn ShapeFilter,
}

impl CompoundVisitor for CollideShapeVsCompoundVisitor<'_, '_> {
    fn test_bounds(&self, b: &AABox) -> f32 {
        overlap_distance(
            b.scaled(self.scale2)
                .overlaps(&self.bounds_of1_in_space_of2),
        )
    }
    fn visit_shape(&mut self, s: &SubShape, index: u32) {
        let id2 = self.id_creator2.push_id(index, self.bits);
        let transform2 = self.transform2 * s.local_transform_no_scale(self.scale2);
        collide_shape_vs_shape(
            self.shape1,
            &*s.shape,
            self.scale1,
            s.transform_scale(self.scale2),
            &self.transform1,
            &transform2,
            self.id_creator1,
            id2,
            self.settings,
            self.collector,
            self.filter,
        );
    }
    fn should_abort(&self) -> bool {
        self.collector.should_early_out()
    }
}

fn downcast<T: Shape>(shape: &dyn Shape) -> &T {
    shape
        .downcast_ref::<T>()
        .expect("dispatch table entry registered for another shape type")
}

/// Collides the children of compound shape 1 (of type `T`) with shape 2.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collide_compound_vs_shape<T: CompoundShape + WalkSubShapes>(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    let compound = downcast::<T>(shape1);
    let transform2_to_1 = inverse_rotation_translation(transform1) * *transform2;
    let mut bounds_of2_in_space_of1 = shape2
        .local_bounds()
        .scaled(scale2)
        .transformed(&transform2_to_1);
    bounds_of2_in_space_of1.expand_by(Vec3A::splat(settings.max_separation_distance));
    compound.walk(&mut CollideCompoundVsShapeVisitor {
        settings,
        collector,
        shape2,
        scale1,
        scale2,
        transform1: *transform1,
        transform2: *transform2,
        bounds_of2_in_space_of1,
        id_creator1,
        id_creator2,
        bits: compound.sub_shape_id_bits(),
        filter,
    });
}

/// Collides shape 1 with the children of compound shape 2 (of type `T`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn collide_shape_vs_compound<T: CompoundShape + WalkSubShapes>(
    shape1: &dyn Shape,
    shape2: &dyn Shape,
    scale1: Vec3A,
    scale2: Vec3A,
    transform1: &Affine3A,
    transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    settings: &CollideShapeSettings,
    collector: &mut CollideShapeCollector,
    filter: &dyn ShapeFilter,
) {
    let compound = downcast::<T>(shape2);
    let transform1_to_2 = inverse_rotation_translation(transform2) * *transform1;
    let mut bounds_of1_in_space_of2 = shape1
        .local_bounds()
        .scaled(scale1)
        .transformed(&transform1_to_2);
    bounds_of1_in_space_of2.expand_by(Vec3A::splat(settings.max_separation_distance));
    compound.walk(&mut CollideShapeVsCompoundVisitor {
        settings,
        collector,
        shape1,
        scale1,
        scale2,
        transform1: *transform1,
        transform2: *transform2,
        bounds_of1_in_space_of2,
        id_creator1,
        id_creator2,
        bits: compound.sub_shape_id_bits(),
        filter,
    });
}

/// Casts a shape against the children of compound shape `T`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cast_shape_vs_compound<T: CompoundShape + WalkSubShapes>(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let compound = downcast::<T>(shape);
    compound.walk(&mut CastShapeVisitor {
        inv_direction: RayInvDirection::new(shape_cast.direction),
        box_center: shape_cast.shape_world_bounds.center(),
        box_extent: shape_cast.shape_world_bounds.extent()
            + Vec3A::splat(settings.extra_convex_radius),
        scale,
        shape_cast,
        settings,
        filter,
        collector,
        center_of_mass_transform2: *center_of_mass_transform2,
        id_creator1,
        id_creator2,
        bits: compound.sub_shape_id_bits(),
    });
}

/// Casts every child of a compound cast shape against the target shape.
#[allow(clippy::too_many_arguments)]
fn cast_compound_vs_shape(
    shape_cast: &ShapeCast,
    settings: &ShapeCastSettings,
    shape: &dyn Shape,
    scale: Vec3A,
    filter: &dyn ShapeFilter,
    center_of_mass_transform2: &Affine3A,
    id_creator1: SubShapeIdCreator,
    id_creator2: SubShapeIdCreator,
    collector: &mut CastShapeCollector,
) {
    let compound = shape_cast
        .shape
        .as_compound()
        .expect("cast shape must be a compound");
    let bits = compound.sub_shape_id_bits();
    for (i, s) in compound.sub_shapes().iter().enumerate() {
        let id1 = id_creator1.push_id(i as u32, bits);
        let transform =
            shape_cast.center_of_mass_start * s.local_transform_no_scale(shape_cast.scale);
        let cast = ShapeCast::new(
            &*s.shape,
            s.transform_scale(shape_cast.scale),
            transform,
            shape_cast.direction,
        );
        cast_shape_vs_shape_local_space(
            &cast,
            settings,
            shape,
            scale,
            filter,
            center_of_mass_transform2,
            id1,
            id_creator2,
            collector,
        );
        if collector.should_early_out() {
            break;
        }
    }
}

/// Compound cast shapes are split into their children against any target.
pub(crate) fn register(table: &mut DispatchTable) {
    for s1 in ShapeSubType::COMPOUND {
        for s2 in ShapeSubType::ALL {
            table.register_cast(s1, s2, cast_compound_vs_shape);
        }
    }
}

/// Registers collide and cast functions for compound type `T` with sub type `sub_type`.
pub(crate) fn register_compound<T: CompoundShape + WalkSubShapes>(
    table: &mut DispatchTable,
    sub_type: ShapeSubType,
) {
    for s in ShapeSubType::ALL {
        table.register_collide(sub_type, s, collide_compound_vs_shape::<T>);
        table.register_collide(s, sub_type, collide_shape_vs_compound::<T>);
        table.register_cast(s, sub_type, cast_shape_vs_compound::<T>);
    }
}
