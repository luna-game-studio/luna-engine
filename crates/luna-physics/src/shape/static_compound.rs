//! Compound shape whose children are fixed at creation and kept in a 4-wide bounding volume tree.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::collision::{
    CastRayCollector, CollidePointCollector, DispatchTable, RayCast, RayCastResult,
    RayCastSettings, ShapeFilter,
};
use crate::geometry::half_float::{self, HALF_FLT_MAX, Rounding};
use crate::geometry::ray::RayInvDirection;
use crate::geometry::{AABox, OrientedBox};
use crate::math::{Quat, Vec3A, highest_component_index};
use crate::shape::compound::{
    CastRayCollectorVisitor, CastRayVisitor, CollidePointVisitor, CompoundData, CompoundVisitor,
    IntersectingAABoxVisitor, IntersectingOrientedBoxVisitor, SubShape, WalkSubShapes,
    compound_shape_common, register_compound,
};
use crate::shape::{
    CompoundShape, CompoundShapeSettings, RotatedTranslatedShapeSettings, Shape, ShapeError,
    ShapeResult, ShapeSettings, ShapeStats, ShapeSubType, SubShapeId, SubShapeIdCreator,
};

/// Settings for a [`StaticCompoundShape`]. A single child becomes a rotated/translated shape
/// (or the child itself when it is not moved).
#[derive(Clone, Debug, Default)]
pub struct StaticCompoundShapeSettings(pub CompoundShapeSettings);

impl Deref for StaticCompoundShapeSettings {
    type Target = CompoundShapeSettings;
    fn deref(&self) -> &CompoundShapeSettings {
        &self.0
    }
}

impl DerefMut for StaticCompoundShapeSettings {
    fn deref_mut(&mut self) -> &mut CompoundShapeSettings {
        &mut self.0
    }
}

impl StaticCompoundShapeSettings {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ShapeSettings for StaticCompoundShapeSettings {
    fn create(&self) -> ShapeResult {
        match self.sub_shapes.as_slice() {
            [] => Err(ShapeError::new("Compound needs a sub shape!")),
            [s] if s.position == Vec3A::ZERO && s.rotation == Quat::IDENTITY => s.shape.create(),
            [s] => RotatedTranslatedShapeSettings::new(s.position, s.rotation, s.shape.clone())
                .create(),
            _ => Ok(Arc::new(StaticCompoundShape::new(self)?)),
        }
    }
}

/// Child `properties` value: a sub shape index with this bit set, otherwise a node index.
const IS_SUBSHAPE: u32 = 0x8000_0000;
/// An unused child slot.
const INVALID_NODE: u32 = 0x7fff_ffff;
/// Maximum depth of the walk stack.
const STACK_SIZE: usize = 128;

/// Tree node with 4 children. Child bounds are half floats rounded outwards, so they never
/// shrink; an unused child has `HALF_FLT_MAX` bounds and `INVALID_NODE` properties.
#[derive(Clone, Copy, Debug)]
pub(super) struct Node {
    /// Min x, y, z then max x, y, z, each for the 4 children.
    pub(super) bounds: [[u16; 4]; 6],
    pub(super) properties: [u32; 4],
}

impl Default for Node {
    fn default() -> Self {
        Self {
            bounds: [[HALF_FLT_MAX; 4]; 6],
            properties: [INVALID_NODE; 4],
        }
    }
}

impl Node {
    fn set_child_bounds(&mut self, child: usize, b: &AABox) {
        for axis in 0..3 {
            self.bounds[axis][child] = half_float::from_f32(b.min[axis], Rounding::ToNegInf);
            self.bounds[3 + axis][child] = half_float::from_f32(b.max[axis], Rounding::ToPosInf);
        }
    }

    fn child_bounds(&self, child: usize) -> AABox {
        let axis = |first: usize| {
            Vec3A::from_array([0, 1, 2].map(|a| half_float::to_f32(self.bounds[first + a][child])))
        };
        AABox::new(axis(0), axis(3))
    }
}

/// Splits `bounds` (and `idx`) spatially in two at the middle of the box centers along their
/// largest spread; returns the size of the first group.
fn partition(idx: &mut [u32], bounds: &mut [AABox]) -> usize {
    let n = idx.len();
    if n <= 4 {
        return n / 2;
    }
    let (mut center_min, mut center_max) = (Vec3A::splat(f32::MAX), Vec3A::splat(-f32::MAX));
    for b in bounds.iter() {
        center_min = center_min.min(b.center());
        center_max = center_max.max(b.center());
    }
    let dimension = highest_component_index(center_max - center_min);
    let split = 0.5 * (center_min + center_max)[dimension];

    let (mut start, mut end) = (0, n);
    while start < end {
        while start < end && bounds[start].center()[dimension] < split {
            start += 1;
        }
        while start < end && bounds[end - 1].center()[dimension] >= split {
            end -= 1;
        }
        if start < end {
            idx.swap(start, end - 1);
            bounds.swap(start, end - 1);
            start += 1;
            end -= 1;
        }
    }
    if start > 0 && start < n { start } else { n / 2 }
}

/// Splits `begin..end` into 4 groups; group `i` runs from `split[i]` to `split[i + 1]`.
fn partition4(idx: &mut [u32], bounds: &mut [AABox], begin: usize, end: usize) -> [usize; 5] {
    let mid = begin + partition(&mut idx[begin..end], &mut bounds[begin..end]);
    let low = begin + partition(&mut idx[begin..mid], &mut bounds[begin..mid]);
    let high = mid + partition(&mut idx[mid..end], &mut bounds[mid..end]);
    [begin, low, mid, high, end]
}

/// Builds the subtree for `begin..end` depth first; returns its node index and bounds.
fn build(
    nodes: &mut Vec<Node>,
    idx: &mut [u32],
    bounds: &mut [AABox],
    begin: usize,
    end: usize,
) -> (u32, AABox) {
    let node_index = nodes.len();
    nodes.push(Node::default());
    let split = partition4(idx, bounds, begin, end);
    let mut node = Node::default();
    let mut node_bounds = AABox::EMPTY;
    for child in 0..4 {
        let (low, high) = (split[child], split[child + 1]);
        let (properties, child_bounds) = match high - low {
            0 => continue,
            1 => (idx[low] | IS_SUBSHAPE, bounds[low]),
            _ => build(nodes, idx, bounds, low, high),
        };
        node.properties[child] = properties;
        node.set_child_bounds(child, &child_bounds);
        node_bounds.encapsulate_box(&child_bounds);
    }
    nodes[node_index] = node;
    (node_index as u32, node_bounds)
}

/// A compound of at least 2 children that cannot change after creation. Children are shifted
/// so the compound is centered around its center of mass.
#[derive(Clone, Debug)]
pub struct StaticCompoundShape {
    pub(super) compound: CompoundData,
    pub(super) nodes: Vec<Node>,
}

impl StaticCompoundShape {
    pub fn new(settings: &CompoundShapeSettings) -> Result<Self, ShapeError> {
        let n = settings.sub_shapes.len();
        if n < 2 {
            return Err(ShapeError::new(
                "Compound needs at least 2 sub shapes, otherwise you should use a RotatedTranslatedShape!",
            ));
        }

        let mut compound = CompoundData {
            user_data: settings.user_data,
            sub_shapes: settings
                .sub_shapes
                .iter()
                .map(SubShape::from_settings)
                .collect::<Result<_, _>>()?,
            ..Default::default()
        };
        compound.center_of_mass = compound.children_center_of_mass();
        compound.calculate_inner_radius();

        // Center around the center of mass and collect the child bounds.
        let mut bounds = Vec::with_capacity(n);
        for s in &mut compound.sub_shapes {
            s.set_position_com(s.position_com() - compound.center_of_mass);
            let b = CompoundData::child_bounds(s);
            compound.local_bounds.encapsulate_box(&b);
            bounds.push(b);
        }
        let mut idx: Vec<u32> = (0..n as u32).collect();

        let mut nodes = Vec::with_capacity(n.div_ceil(3));
        build(&mut nodes, &mut idx, &mut bounds, 0, n);
        if nodes.len() > IS_SUBSHAPE as usize {
            return Err(ShapeError::new("Compound hierarchy has too many nodes"));
        }

        let shape = Self { compound, nodes };
        if shape.sub_shape_id_bits_recursive() > SubShapeId::MAX_BITS {
            return Err(ShapeError::new(
                "Compound hierarchy is too deep and exceeds the amount of available sub shape ID bits",
            ));
        }
        Ok(shape)
    }
}

impl StaticCompoundShape {
    /// True when the nodes form a tree from node 0 that `walk` can follow: every child is a
    /// sub shape in range or a node no other node uses, and the tree is shallow enough for the
    /// walk's stack.
    pub(super) fn is_valid_tree(&self) -> bool {
        // Each level leaves at most 3 more entries on the stack.
        const MAX_DEPTH: usize = (STACK_SIZE - 4) / 3;
        if self.nodes.is_empty() {
            return false;
        }
        let mut used = vec![false; self.nodes.len()];
        used[0] = true;
        let mut stack = vec![(0usize, 0usize)];
        while let Some((index, depth)) = stack.pop() {
            if depth > MAX_DEPTH {
                return false;
            }
            for p in self.nodes[index].properties {
                if p == INVALID_NODE {
                    continue;
                }
                if p & IS_SUBSHAPE != 0 {
                    if (p ^ IS_SUBSHAPE) as usize >= self.compound.sub_shapes.len() {
                        return false;
                    }
                    continue;
                }
                let child = p as usize;
                if child >= self.nodes.len() || used[child] {
                    return false;
                }
                used[child] = true;
                stack.push((child, depth + 1));
            }
        }
        true
    }
}

impl WalkSubShapes for StaticCompoundShape {
    fn walk(&self, visitor: &mut dyn CompoundVisitor) {
        let mut node_stack = [0u32; STACK_SIZE];
        let mut distance_stack = [0.0f32; STACK_SIZE];
        let mut top: isize = 0;
        loop {
            let properties = node_stack[top as usize];
            if properties != INVALID_NODE {
                if properties & IS_SUBSHAPE == 0 {
                    let node = &self.nodes[properties as usize];
                    let mut children = [(0.0f32, 0u32); 4];
                    for (c, child) in children.iter_mut().enumerate() {
                        let p = node.properties[c];
                        let d = if p == INVALID_NODE {
                            f32::MAX
                        } else {
                            visitor.test_bounds(&node.child_bounds(c))
                        };
                        *child = (d, p);
                    }
                    // Furthest first so the closest child is on top of the stack.
                    children.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let early_out = visitor.early_out();
                    let num = children.iter().filter(|c| c.0 < early_out).count();
                    debug_assert!((top as usize) + 4 < STACK_SIZE);
                    for (k, &(d, p)) in children[4 - num..].iter().enumerate() {
                        node_stack[top as usize + k] = p;
                        distance_stack[top as usize + k] = d;
                    }
                    top += num as isize;
                } else {
                    let index = properties ^ IS_SUBSHAPE;
                    visitor.visit_shape(&self.compound.sub_shapes[index as usize], index);
                }
                if visitor.should_abort() {
                    break;
                }
            }
            // Pop until a node the visitor still wants to see.
            loop {
                top -= 1;
                if top < 0 || distance_stack[top as usize] < visitor.early_out() {
                    break;
                }
            }
            if top < 0 {
                break;
            }
        }
    }
}

impl CompoundShape for StaticCompoundShape {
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

impl Shape for StaticCompoundShape {
    compound_shape_common!(ShapeSubType::StaticCompound);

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
                + self.nodes.len() * std::mem::size_of::<Node>(),
            num_triangles: 0,
        }
    }
}

pub(crate) fn register(table: &mut DispatchTable) {
    register_compound::<StaticCompoundShape>(table, ShapeSubType::StaticCompound);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::SphereShape;
    use crate::shape::test_helpers::{check_point_inside, check_rays};

    fn spheres(positions: impl IntoIterator<Item = Vec3A>) -> StaticCompoundShape {
        let mut settings = CompoundShapeSettings::default();
        for p in positions {
            settings.add_shape(p, Quat::IDENTITY, Arc::new(SphereShape::new(0.5)), 0);
        }
        StaticCompoundShape::new(&settings).unwrap()
    }

    #[test]
    fn tree_nodes_hold_half_float_bounds_in_64_bytes() {
        assert_eq!(std::mem::size_of::<Node>(), 64);
        // 16 children make a root over 4 nodes of 4 children.
        let shape = spheres((0..16).map(|i| Vec3A::new((i % 4) as f32, (i / 4) as f32, 0.0)));
        let node_bytes = shape.stats().size_bytes
            - std::mem::size_of::<StaticCompoundShape>()
            - 16 * std::mem::size_of::<SubShape>();
        assert_eq!(node_bytes, 5 * 64);
    }

    #[test]
    fn children_are_hit_on_their_exact_surface_and_beyond_the_half_float_range() {
        let near = [0.3, 1.7, 2.9].map(|x| Vec3A::new(x, 0.1, -0.2));
        let shape = spheres(near);
        for p in near {
            check_rays(&shape, p - 0.5 * Vec3A::Y, p + 0.5 * Vec3A::Y);
            check_point_inside(&shape, p + Vec3A::new(0.0, 0.0, 0.499));
        }
        // Half floats end at 65504, so these bounds round out to the largest half and infinity.
        let far = [-100_000.0, -99_000.0, 300_000.0].map(|x| Vec3A::new(x, 0.0, 0.0));
        let shape = spheres(far);
        for p in far {
            check_rays(&shape, p - 0.5 * Vec3A::Z, p + 0.5 * Vec3A::Z);
        }
    }
}
