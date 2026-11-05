//! One 4-ary bounding box tree per broadphase layer.
//!
//! Nodes are 128 bytes, 64-byte aligned, with the 4 child boxes stored per axis so one `Vec4`
//! comparison tests all 4 children. Bounds only ever grow while bodies move, so a tree is never
//! wrong, only loose; a rebuild (`update_prepare` / `update_finalize`) restores a tight tree.
//! Builds and batch inserts are prepared from `&self` into a standalone [`PreparedTree`] (the
//! "other buffer") and attached by a cheap `&mut self` finalize, so they can run beside queries.

use crate::body::{BodyId, BodyManager, BodyPair};
use crate::broadphase::{
    AABoxCast, BroadPhaseCastResult, BroadPhaseQuery, BroadPhaseShapeCastResult,
};
use crate::collision::{CollisionCollector, RayCast};
use crate::geometry::ray::RayInvDirection;
use crate::geometry::{AABox, OrientedBox};
use crate::layers::{
    BroadPhaseLayer, BroadPhaseLayerFilter, BroadPhaseLayerInterface, OBJECT_LAYER_INVALID,
    ObjectLayer, ObjectLayerFilter, ObjectLayerPairFilter, ObjectVsBroadPhaseLayerFilter,
};
use crate::math::{LARGE_FLOAT, Vec3A, Vec4, highest_component_index};
use glam::BVec4A;

const INVALID: u32 = u32::MAX;
const IS_NODE: u32 = 1 << 31;
/// Tree levels rebuilt on every update even when unchanged (at most 4^5 = 1024 nodes), trading
/// rebuild time for tree quality.
const MAX_DEPTH_MARK_CHANGED: u32 = 5;

/// A child slot: empty, a node index (top bit set) or a body index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NodeId(u32);

impl NodeId {
    const INVALID: Self = Self(INVALID);

    fn node(index: u32) -> Self {
        debug_assert!(index & IS_NODE == 0);
        Self(index | IS_NODE)
    }

    fn body(index: u32) -> Self {
        debug_assert!(index & IS_NODE == 0);
        Self(index)
    }

    fn is_valid(self) -> bool {
        self.0 != INVALID
    }

    fn is_node(self) -> bool {
        self.is_valid() && self.0 & IS_NODE != 0
    }

    fn is_body(self) -> bool {
        self.0 & IS_NODE == 0
    }

    fn index(self) -> u32 {
        self.0 & !IS_NODE
    }
}

#[derive(Clone, Debug)]
#[repr(C, align(64))]
struct Node {
    min_x: [f32; 4],
    min_y: [f32; 4],
    min_z: [f32; 4],
    max_x: [f32; 4],
    max_y: [f32; 4],
    max_z: [f32; 4],
    children: [NodeId; 4],
    parent: u32,
    /// When false, a rebuild keeps this subtree as one unit.
    changed: bool,
}

const _: () = assert!(std::mem::size_of::<Node>() == 128);

/// Child bounds of one node, one `Vec4` per axis and side.
struct Bounds4 {
    min_x: Vec4,
    min_y: Vec4,
    min_z: Vec4,
    max_x: Vec4,
    max_y: Vec4,
    max_z: Vec4,
}

impl Node {
    fn new(changed: bool) -> Self {
        Self {
            min_x: [LARGE_FLOAT; 4],
            min_y: [LARGE_FLOAT; 4],
            min_z: [LARGE_FLOAT; 4],
            max_x: [-LARGE_FLOAT; 4],
            max_y: [-LARGE_FLOAT; 4],
            max_z: [-LARGE_FLOAT; 4],
            children: [NodeId::INVALID; 4],
            parent: INVALID,
            changed,
        }
    }

    fn child_bounds(&self, i: usize) -> AABox {
        AABox::new(
            Vec3A::new(self.min_x[i], self.min_y[i], self.min_z[i]),
            Vec3A::new(self.max_x[i], self.max_y[i], self.max_z[i]),
        )
    }

    fn set_child_bounds(&mut self, i: usize, b: &AABox) {
        debug_assert!(
            b.min.abs().max_element() <= LARGE_FLOAT && b.max.abs().max_element() <= LARGE_FLOAT
        );
        (self.min_x[i], self.min_y[i], self.min_z[i]) = (b.min.x, b.min.y, b.min.z);
        (self.max_x[i], self.max_y[i], self.max_z[i]) = (b.max.x, b.max.y, b.max.z);
    }

    fn invalidate_child_bounds(&mut self, i: usize) {
        (self.min_x[i], self.min_y[i], self.min_z[i]) = (LARGE_FLOAT, LARGE_FLOAT, LARGE_FLOAT);
        (self.max_x[i], self.max_y[i], self.max_z[i]) = (-LARGE_FLOAT, -LARGE_FLOAT, -LARGE_FLOAT);
    }

    /// Grows child `i` to include `b`; true when anything changed.
    fn encapsulate_child_bounds(&mut self, i: usize, b: &AABox) -> bool {
        let old = self.child_bounds(i);
        let mut new = old;
        new.encapsulate_box(b);
        self.set_child_bounds(i, &new);
        new != old
    }

    fn node_bounds(&self) -> AABox {
        let mut b = AABox::EMPTY;
        for i in 0..4 {
            b.encapsulate_box(&self.child_bounds(i));
        }
        b
    }

    fn bounds4(&self) -> Bounds4 {
        Bounds4 {
            min_x: Vec4::from_array(self.min_x),
            min_y: Vec4::from_array(self.min_y),
            min_z: Vec4::from_array(self.min_z),
            max_x: Vec4::from_array(self.max_x),
            max_y: Vec4::from_array(self.max_y),
            max_z: Vec4::from_array(self.max_z),
        }
    }
}

impl Bounds4 {
    /// Bit i set when child i overlaps `b`.
    fn overlaps_box(&self, b: &AABox) -> u32 {
        let s = Vec4::splat;
        let no = s(b.min.x).cmpgt(self.max_x)
            | self.min_x.cmpgt(s(b.max.x))
            | s(b.min.y).cmpgt(self.max_y)
            | self.min_y.cmpgt(s(b.max.y))
            | s(b.min.z).cmpgt(self.max_z)
            | self.min_z.cmpgt(s(b.max.z));
        !no.bitmask() & 0xf
    }

    fn contains_point(&self, p: Vec3A) -> u32 {
        let s = Vec4::splat;
        let inside = s(p.x).cmpge(self.min_x)
            & s(p.x).cmple(self.max_x)
            & s(p.y).cmpge(self.min_y)
            & s(p.y).cmple(self.max_y)
            & s(p.z).cmpge(self.min_z)
            & s(p.z).cmple(self.max_z);
        inside.bitmask()
    }

    fn overlaps_sphere(&self, center: Vec3A, radius_sq: f32) -> u32 {
        let s = Vec4::splat;
        // Empty slots clamp to a point 1e15 away, so they never pass.
        let d = |c: f32, min: Vec4, max: Vec4| s(c).max(min).min(max) - s(c);
        let (dx, dy, dz) = (
            d(center.x, self.min_x, self.max_x),
            d(center.y, self.min_y, self.max_y),
            d(center.z, self.min_z, self.max_z),
        );
        (dx * dx + dy * dy + dz * dz).cmple(s(radius_sq)).bitmask()
    }

    /// Separating axis test of the oriented box against the 4 children (Ericson 4.4.1 with the
    /// axis aligned boxes as A, so the oriented box needs no inversion).
    fn overlaps_oriented_box(&self, obox: &OrientedBox) -> u32 {
        const EPSILON: f32 = 1.0e-6;
        let s = Vec4::splat;
        let m = &obox.orientation.matrix3;
        // r(i, j): component i of axis j of the oriented box.
        let r = |i: usize, j: usize| m.col(j)[i];
        let abs_r = |i: usize, j: usize| r(i, j).abs() + EPSILON;
        let tr = obox.orientation.translation;
        let t = [
            s(tr.x) - (self.min_x + self.max_x) * 0.5,
            s(tr.y) - (self.min_y + self.max_y) * 0.5,
            s(tr.z) - (self.min_z + self.max_z) * 0.5,
        ];
        let a = [
            (self.max_x - self.min_x) * 0.5,
            (self.max_y - self.min_y) * 0.5,
            (self.max_z - self.min_z) * 0.5,
        ];
        let b = obox.half_extents;
        let mut ok = 0xf;
        let mut test = |proj: Vec4, ra: Vec4, rb: Vec4| ok &= proj.abs().cmple(ra + rb).bitmask();
        for i in 0..3 {
            let rb = b.x * abs_r(i, 0) + b.y * abs_r(i, 1) + b.z * abs_r(i, 2);
            test(t[i], a[i], s(rb));
        }
        for j in 0..3 {
            let ra = a[0] * abs_r(0, j) + a[1] * abs_r(1, j) + a[2] * abs_r(2, j);
            test(
                t[0] * r(0, j) + t[1] * r(1, j) + t[2] * r(2, j),
                ra,
                s(b[j]),
            );
        }
        // Cross products A_i x B_j.
        for i in 0..3 {
            let (i1, i2) = ((i + 1) % 3, (i + 2) % 3);
            for j in 0..3 {
                let (j1, j2) = ((j + 1) % 3, (j + 2) % 3);
                let ra = a[i1] * abs_r(i2, j) + a[i2] * abs_r(i1, j);
                let rb = b[j1] * abs_r(i, j2) + b[j2] * abs_r(i, j1);
                test(t[i2] * r(i1, j) - t[i1] * r(i2, j), ra, s(rb));
            }
        }
        ok
    }

    /// Entry fraction per child, `f32::MAX` on a miss (including empty slots).
    fn ray_fractions(&self, origin: Vec3A, inv: &RayInvDirection) -> Vec4 {
        let s = Vec4::splat;
        let axis = |min: Vec4, max: Vec4, o: f32, inv_d: f32, parallel: bool| {
            if parallel {
                // Parallel to this slab: hit only when the origin lies between the planes.
                let outside = s(o).cmplt(min) | s(o).cmpgt(max);
                (s(-f32::MAX), s(f32::MAX), outside)
            } else {
                let t1 = (min - s(o)) * s(inv_d);
                let t2 = (max - s(o)) * s(inv_d);
                (t1.min(t2), t1.max(t2), BVec4A::splat(false))
            }
        };
        let (n0, x0, o0) = axis(
            self.min_x,
            self.max_x,
            origin.x,
            inv.inv_direction.x,
            inv.is_parallel.test(0),
        );
        let (n1, x1, o1) = axis(
            self.min_y,
            self.max_y,
            origin.y,
            inv.inv_direction.y,
            inv.is_parallel.test(1),
        );
        let (n2, x2, o2) = axis(
            self.min_z,
            self.max_z,
            origin.z,
            inv.inv_direction.z,
            inv.is_parallel.test(2),
        );
        let t_min = n0.max(n1).max(n2);
        let t_max = x0.min(x1).min(x2);
        let invalid = self.min_x.cmpgt(self.max_x)
            | self.min_y.cmpgt(self.max_y)
            | self.min_z.cmpgt(self.max_z);
        let miss = t_min.cmpgt(t_max) | t_max.cmplt(s(0.0)) | invalid | o0 | o1 | o2;
        Vec4::select(miss, s(f32::MAX), t_min)
    }

    fn enlarged(&self, e: Vec3A) -> Bounds4 {
        let s = Vec4::splat;
        Bounds4 {
            min_x: self.min_x - s(e.x),
            min_y: self.min_y - s(e.y),
            min_z: self.min_z - s(e.z),
            max_x: self.max_x + s(e.x),
            max_y: self.max_y + s(e.y),
            max_z: self.max_z + s(e.z),
        }
    }
}

/// Node storage shared by all layer trees, with a free list.
#[derive(Debug, Default)]
struct NodePool {
    nodes: Vec<Node>,
    free: Vec<u32>,
}

impl NodePool {
    fn alloc(&mut self, changed: bool) -> u32 {
        match self.free.pop() {
            Some(i) => {
                self.nodes[i as usize] = Node::new(changed);
                i
            }
            None => {
                self.nodes.push(Node::new(changed));
                self.nodes.len() as u32 - 1
            }
        }
    }

    fn release(&mut self, i: u32) {
        self.free.push(i);
    }
}

/// Where a body lives: its tree, layer and node slot.
#[derive(Clone, Copy, Debug)]
struct Tracking {
    body_id: BodyId,
    broad_phase_layer: BroadPhaseLayer,
    object_layer: ObjectLayer,
    /// Node index in the low 30 bits, child slot in the top 2.
    location: u32,
}

impl Default for Tracking {
    fn default() -> Self {
        Self {
            body_id: BodyId::INVALID,
            broad_phase_layer: BroadPhaseLayer::INVALID,
            object_layer: OBJECT_LAYER_INVALID,
            location: INVALID,
        }
    }
}

impl Tracking {
    fn node_and_child(&self) -> (usize, usize) {
        debug_assert!(self.location != INVALID);
        (
            (self.location & 0x3fff_ffff) as usize,
            (self.location >> 30) as usize,
        )
    }
}

/// A child of a prepared node: something already in the pool or another prepared node.
#[derive(Clone, Copy, Debug)]
enum Child {
    Empty,
    Body(u32),
    PoolNode(u32),
    Local(u32),
}

#[derive(Clone, Debug)]
struct PreparedNode {
    bounds: [AABox; 4],
    children: [Child; 4],
    changed: bool,
}

/// A tree built off to the side, waiting to be attached.
#[derive(Clone, Debug)]
struct PreparedTree {
    nodes: Vec<PreparedNode>,
    root: Child,
    bounds: AABox,
}

struct BuildItem {
    child: Child,
    bounds: AABox,
    center: Vec3A,
}

/// Splits `items` in two at the midpoint of the longest axis of the centers' bounds; falls back
/// to halving the count when everything lands on one side.
fn partition(items: &mut [BuildItem]) -> usize {
    let n = items.len();
    if n <= 4 {
        return n / 2;
    }
    let (mut lo, mut hi) = (Vec3A::splat(LARGE_FLOAT), Vec3A::splat(-LARGE_FLOAT));
    for it in items.iter() {
        lo = lo.min(it.center);
        hi = hi.max(it.center);
    }
    let dim = highest_component_index(hi - lo);
    let split = 0.5 * (lo + hi)[dim];
    let (mut start, mut end) = (0, n);
    while start < end {
        while start < end && items[start].center[dim] < split {
            start += 1;
        }
        while start < end && items[end - 1].center[dim] >= split {
            end -= 1;
        }
        if start < end {
            items.swap(start, end - 1);
            start += 1;
            end -= 1;
        }
    }
    if start > 0 && start < n { start } else { n / 2 }
}

/// Builds a 4-ary tree over `items`. Nodes above `mark_changed_depth` are marked changed.
fn build(
    items: &mut [BuildItem],
    depth: u32,
    mark_changed_depth: u32,
    out: &mut Vec<PreparedNode>,
) -> (Child, AABox) {
    match items.len() {
        0 => (Child::Empty, AABox::EMPTY),
        1 => (items[0].child, items[0].bounds),
        n => {
            let mid = partition(items);
            let (left, right) = items.split_at_mut(mid);
            let lmid = partition(left);
            let rmid = partition(right);
            debug_assert!(lmid <= mid && mid + rmid <= n);
            let idx = out.len();
            out.push(PreparedNode {
                bounds: [AABox::EMPTY; 4],
                children: [Child::Empty; 4],
                changed: depth < mark_changed_depth,
            });
            let (l0, l1) = left.split_at_mut(lmid);
            let (r0, r1) = right.split_at_mut(rmid);
            let mut total = AABox::EMPTY;
            for (slot, group) in [l0, l1, r0, r1].into_iter().enumerate() {
                let (child, bounds) = build(group, depth + 1, mark_changed_depth, out);
                out[idx].children[slot] = child;
                out[idx].bounds[slot] = bounds;
                total.encapsulate_box(&bounds);
            }
            (Child::Local(idx as u32), total)
        }
    }
}

fn prepare(mut items: Vec<BuildItem>, mark_changed_depth: u32) -> PreparedTree {
    let mut nodes = Vec::with_capacity(items.len() / 2);
    let (root, bounds) = build(&mut items, 0, mark_changed_depth, &mut nodes);
    PreparedTree {
        nodes,
        root,
        bounds,
    }
}

/// The tree of one broadphase layer; its nodes live in the shared pool.
#[derive(Clone, Debug)]
struct LayerTree {
    /// Always a node (possibly empty).
    root: u32,
    num_bodies: u32,
    dirty: bool,
    /// Bumped on every edit so a rebuild prepared before an edit is not swapped in.
    revision: u64,
}

/// Bodies to add, sorted per layer and prebuilt into subtrees by `add_bodies_prepare`. Dropping
/// it aborts the add.
#[derive(Debug)]
pub struct AddState {
    layers: Vec<LayerBatch>,
}

#[derive(Debug)]
struct LayerBatch {
    layer: BroadPhaseLayer,
    bodies: Vec<(BodyId, ObjectLayer)>,
    tree: PreparedTree,
}

impl AddState {
    /// The bodies this state adds, grouped by layer.
    pub fn body_ids(&self) -> impl Iterator<Item = BodyId> + '_ {
        self.layers
            .iter()
            .flat_map(|b| b.bodies.iter().map(|&(id, _)| id))
    }
}

/// A rebuilt tree waiting to replace the current one (`None` layer = nothing to do).
#[derive(Debug)]
pub struct UpdateState {
    layer: Option<usize>,
    revision: u64,
    freed: Vec<u32>,
    tree: Option<PreparedTree>,
}

/// Broadphase with one quad tree per broadphase layer.
#[derive(Debug)]
pub struct BroadPhaseQuadTree {
    pool: NodePool,
    layers: Vec<LayerTree>,
    tracking: Vec<Tracking>,
    next_layer_to_update: usize,
}

impl BroadPhaseQuadTree {
    pub fn new(layer_interface: &dyn BroadPhaseLayerInterface) -> Self {
        let num_layers = layer_interface.num_broad_phase_layers();
        assert!(num_layers < BroadPhaseLayer::INVALID.0 as u32);
        let mut pool = NodePool::default();
        let layers = (0..num_layers)
            .map(|_| LayerTree {
                root: pool.alloc(false),
                num_bodies: 0,
                dirty: false,
                revision: 0,
            })
            .collect();
        Self {
            pool,
            layers,
            tracking: Vec::new(),
            next_layer_to_update: 0,
        }
    }

    /// Nodes currently allocated (in use or on the free list).
    pub fn num_allocated_nodes(&self) -> usize {
        self.pool.nodes.len() - self.pool.free.len()
    }

    /// Builds subtrees for `ids` (bodies in `bodies` that are not yet in the broadphase) without
    /// touching the broadphase.
    pub fn add_bodies_prepare(&self, bodies: &BodyManager, ids: &[BodyId]) -> AddState {
        let mut sorted: Vec<(BodyId, ObjectLayer, BroadPhaseLayer)> = ids
            .iter()
            .map(|&id| {
                let b = bodies.get(id).expect("adding an unknown body");
                debug_assert!(!self.contains(id), "body added twice");
                (id, b.object_layer(), b.broad_phase_layer())
            })
            .collect();
        sorted.sort_by_key(|&(_, _, bp)| bp);
        let layers = sorted
            .chunk_by(|a, b| a.2 == b.2)
            .map(|run| {
                let bp = run[0].2;
                assert!(
                    (bp.0 as usize) < self.layers.len(),
                    "broadphase layer out of range"
                );
                let items = run
                    .iter()
                    .map(|&(id, _, _)| {
                        let bounds = *bodies.get(id).unwrap().world_space_bounds();
                        BuildItem {
                            child: Child::Body(id.index()),
                            bounds,
                            center: bounds.center(),
                        }
                    })
                    .collect();
                let ids = run.iter().map(|&(id, ol, _)| (id, ol)).collect();
                // Batches stay together through rebuilds: nothing in them is marked changed.
                LayerBatch {
                    layer: bp,
                    bodies: ids,
                    tree: prepare(items, 0),
                }
            })
            .collect();
        AddState { layers }
    }

    /// Inserts the prepared subtrees at the roots of their trees.
    pub fn add_bodies_finalize(&mut self, state: AddState) {
        for LayerBatch {
            layer: bp,
            bodies: ids,
            tree,
        } in state.layers
        {
            for &(id, object_layer) in &ids {
                let i = id.index() as usize;
                if self.tracking.len() <= i {
                    self.tracking.resize(i + 1, Tracking::default());
                }
                debug_assert!(self.tracking[i].location == INVALID, "body added twice");
                self.tracking[i] = Tracking {
                    body_id: id,
                    broad_phase_layer: bp,
                    object_layer,
                    location: INVALID,
                };
            }
            let (leaf, bounds) = self.attach(tree);
            self.insert_at_root(bp.0 as usize, leaf, &bounds);
            let layer = &mut self.layers[bp.0 as usize];
            layer.num_bodies += ids.len() as u32;
            layer.dirty = true;
            layer.revision += 1;
        }
    }

    /// Adds bodies in one batch.
    pub fn add_bodies(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        let state = self.add_bodies_prepare(bodies, ids);
        self.add_bodies_finalize(state);
    }

    /// Copies a prepared tree into the pool, wiring up parents and body locations; returns the
    /// root (a body or node id) and its bounds.
    fn attach(&mut self, tree: PreparedTree) -> (NodeId, AABox) {
        let map: Vec<u32> = tree
            .nodes
            .iter()
            .map(|n| self.pool.alloc(n.changed))
            .collect();
        for (local, prepared) in tree.nodes.iter().enumerate() {
            let node_index = map[local];
            for slot in 0..4 {
                let child = match prepared.children[slot] {
                    Child::Empty => continue,
                    Child::Body(b) => {
                        self.tracking[b as usize].location = node_index | ((slot as u32) << 30);
                        NodeId::body(b)
                    }
                    Child::PoolNode(n) => {
                        self.pool.nodes[n as usize].parent = node_index;
                        NodeId::node(n)
                    }
                    Child::Local(l) => {
                        self.pool.nodes[map[l as usize] as usize].parent = node_index;
                        NodeId::node(map[l as usize])
                    }
                };
                let node = &mut self.pool.nodes[node_index as usize];
                node.children[slot] = child;
                node.set_child_bounds(slot, &prepared.bounds[slot]);
            }
        }
        let root = match tree.root {
            Child::Empty => NodeId::INVALID,
            Child::Body(b) => NodeId::body(b),
            Child::PoolNode(n) => NodeId::node(n),
            Child::Local(l) => NodeId::node(map[l as usize]),
        };
        if root.is_node() {
            self.pool.nodes[root.index() as usize].parent = INVALID;
        }
        (root, tree.bounds)
    }

    /// Puts `leaf` in a free slot of the root, or makes a new root holding the old root and `leaf`.
    fn insert_at_root(&mut self, layer: usize, leaf: NodeId, bounds: &AABox) {
        let root = self.layers[layer].root;
        let free_slot = self.pool.nodes[root as usize]
            .children
            .iter()
            .position(|c| !c.is_valid());
        let (parent, slot) = match free_slot {
            Some(slot) => (root, slot),
            None => {
                // Exact bounds for the old root (Jolt uses infinite ones only to stay lock free).
                let old_bounds = self.pool.nodes[root as usize].node_bounds();
                let new_root = self.pool.alloc(true);
                let n = &mut self.pool.nodes[new_root as usize];
                n.children[0] = NodeId::node(root);
                n.set_child_bounds(0, &old_bounds);
                self.pool.nodes[root as usize].parent = new_root;
                self.layers[layer].root = new_root;
                (new_root, 1)
            }
        };
        let n = &mut self.pool.nodes[parent as usize];
        n.children[slot] = leaf;
        n.set_child_bounds(slot, bounds);
        if leaf.is_node() {
            self.pool.nodes[leaf.index() as usize].parent = parent;
        } else {
            self.tracking[leaf.index() as usize].location = parent | ((slot as u32) << 30);
        }
        self.widen_and_mark_changed(parent, bounds);
    }

    fn mark_changed(&mut self, mut node: u32) {
        while node != INVALID {
            let n = &mut self.pool.nodes[node as usize];
            if n.changed {
                break;
            }
            n.changed = true;
            node = n.parent;
        }
    }

    /// Marks `node` changed and grows its ancestors' child bounds to include `bounds`, stopping
    /// where nothing grows.
    fn widen_and_mark_changed(&mut self, mut node: u32, bounds: &AABox) {
        loop {
            self.pool.nodes[node as usize].changed = true;
            let parent = self.pool.nodes[node as usize].parent;
            if parent == INVALID {
                break;
            }
            let p = &mut self.pool.nodes[parent as usize];
            let slot = p
                .children
                .iter()
                .position(|&c| c == NodeId::node(node))
                .expect("a node is always in its parent");
            if !p.encapsulate_child_bounds(slot, bounds) {
                self.mark_changed(parent);
                break;
            }
            node = parent;
        }
    }

    /// Removes bodies; their slots stay empty (with no-hit bounds) until the next rebuild.
    pub fn remove_bodies(&mut self, ids: &[BodyId]) {
        for &id in ids {
            let t = std::mem::take(&mut self.tracking[id.index() as usize]);
            debug_assert_eq!(
                t.body_id, id,
                "removing a body that is not in the broadphase"
            );
            let (node, slot) = t.node_and_child();
            let n = &mut self.pool.nodes[node];
            n.invalidate_child_bounds(slot);
            n.children[slot] = NodeId::INVALID;
            self.mark_changed(node as u32);
            let layer = &mut self.layers[t.broad_phase_layer.0 as usize];
            layer.num_bodies -= 1;
            layer.dirty = true;
            layer.revision += 1;
        }
    }

    /// Grows the tree bounds to the bodies' current bounds (never shrinks them).
    pub fn notify_bodies_aabb_changed(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        for &id in ids {
            let bounds = *bodies.get(id).expect("unknown body").world_space_bounds();
            let t = self.tracking[id.index() as usize];
            let (node, slot) = t.node_and_child();
            if self.pool.nodes[node].encapsulate_child_bounds(slot, &bounds) {
                let layer = &mut self.layers[t.broad_phase_layer.0 as usize];
                layer.dirty = true;
                layer.revision += 1;
                self.widen_and_mark_changed(node as u32, &bounds);
            }
        }
    }

    /// Picks up new object layers; bodies whose broadphase layer changed move to the other tree.
    pub fn notify_bodies_layer_changed(&mut self, bodies: &BodyManager, ids: &[BodyId]) {
        let mut moved = Vec::new();
        for &id in ids {
            let b = bodies.get(id).expect("unknown body");
            let t = &mut self.tracking[id.index() as usize];
            if t.broad_phase_layer == b.broad_phase_layer() {
                t.object_layer = b.object_layer();
            } else {
                moved.push(id);
            }
        }
        if !moved.is_empty() {
            self.remove_bodies(&moved);
            self.add_bodies(bodies, &moved);
        }
    }

    /// True when the body is tracked by this broadphase.
    pub fn contains(&self, id: BodyId) -> bool {
        self.tracking
            .get(id.index() as usize)
            .is_some_and(|t| t.body_id == id)
    }

    fn layer_items(
        &self,
        bodies: &BodyManager,
        layer: usize,
        full: bool,
        freed: &mut Vec<u32>,
    ) -> Vec<BuildItem> {
        let mut items = Vec::with_capacity(self.layers[layer].num_bodies as usize);
        let mut stack = vec![NodeId::node(self.layers[layer].root)];
        while let Some(id) = stack.pop() {
            if id.is_body() {
                let bounds = *bodies
                    .get_by_index(id.index())
                    .expect("tracked body exists")
                    .world_space_bounds();
                items.push(BuildItem {
                    child: Child::Body(id.index()),
                    bounds,
                    center: bounds.center(),
                });
            } else {
                let node = &self.pool.nodes[id.index() as usize];
                if !node.changed && !full {
                    let bounds = node.node_bounds();
                    items.push(BuildItem {
                        child: Child::PoolNode(id.index()),
                        bounds,
                        center: bounds.center(),
                    });
                } else {
                    stack.extend(node.children.iter().filter(|c| c.is_valid()));
                    freed.push(id.index());
                }
            }
        }
        items
    }

    fn prepare_layer(&self, bodies: &BodyManager, layer: usize, full: bool) -> UpdateState {
        let mut freed = Vec::new();
        let items = self.layer_items(bodies, layer, full, &mut freed);
        let mut tree = prepare(items, MAX_DEPTH_MARK_CHANGED);
        // The root must be a node: wrap a lone body (or nothing) in one.
        if matches!(tree.root, Child::Body(_) | Child::Empty) {
            let mut node = PreparedNode {
                bounds: [AABox::EMPTY; 4],
                children: [Child::Empty; 4],
                changed: false,
            };
            node.children[0] = tree.root;
            node.bounds[0] = tree.bounds;
            tree.nodes.push(node);
            tree.root = Child::Local(tree.nodes.len() as u32 - 1);
        }
        UpdateState {
            layer: Some(layer),
            revision: self.layers[layer].revision,
            freed,
            tree: Some(tree),
        }
    }

    /// Rebuilds the next dirty tree (round robin) off to the side; unchanged subtrees are reused
    /// as a whole. Queries keep using the current trees until `update_finalize`.
    pub fn update_prepare(&self, bodies: &BodyManager) -> UpdateState {
        for i in 0..self.layers.len() {
            let layer = (self.next_layer_to_update + i) % self.layers.len();
            let t = &self.layers[layer];
            if t.num_bodies > 0 && t.dirty {
                return self.prepare_layer(bodies, layer, false);
            }
        }
        UpdateState {
            layer: None,
            revision: 0,
            freed: Vec::new(),
            tree: None,
        }
    }

    /// Swaps the rebuilt tree in. Does nothing when the tree was edited after `update_prepare`
    /// (it stays dirty and is rebuilt next time).
    pub fn update_finalize(&mut self, state: UpdateState) {
        let (Some(layer), Some(tree)) = (state.layer, state.tree) else {
            return;
        };
        self.next_layer_to_update = (layer + 1) % self.layers.len();
        if self.layers[layer].revision != state.revision {
            return;
        }
        for i in state.freed {
            self.pool.release(i);
        }
        let (root, _) = self.attach(tree);
        let t = &mut self.layers[layer];
        t.root = root.index();
        t.dirty = false;
    }

    /// Rebuilds every tree from scratch (after loading many bodies).
    pub fn optimize(&mut self, bodies: &BodyManager) {
        for layer in 0..self.layers.len() {
            let t = &self.layers[layer];
            if t.num_bodies > 0 || t.dirty {
                let state = self.prepare_layer(bodies, layer, true);
                self.update_finalize(state);
            }
        }
        self.next_layer_to_update = 0;
    }

    /// Walks one tree: `visit_node` pushes the children worth visiting (with a fraction that
    /// `should_visit` checks on pop), `visit_body` gets bodies that pass the object layer filter
    /// and returns true to stop.
    fn walk(
        &self,
        layer: usize,
        object_filter: &dyn ObjectLayerFilter,
        mut visit_node: impl FnMut(&Node, &mut Vec<(NodeId, f32)>),
        should_visit: impl Fn(f32) -> bool,
        mut visit_body: impl FnMut(BodyId, f32) -> bool,
    ) {
        let mut stack = Vec::with_capacity(128);
        stack.push((NodeId::node(self.layers[layer].root), -1.0));
        while let Some((id, fraction)) = stack.pop() {
            if !should_visit(fraction) {
                continue;
            }
            if id.is_body() {
                let t = &self.tracking[id.index() as usize];
                if t.object_layer != OBJECT_LAYER_INVALID
                    && object_filter.should_collide(t.object_layer)
                    && visit_body(t.body_id, fraction)
                {
                    break;
                }
            } else if id.is_valid() {
                // Empty slots can still pass huge query boxes, so the id decides.
                visit_node(&self.pool.nodes[id.index() as usize], &mut stack);
            }
        }
    }

    /// Layers with bodies that the filter lets through.
    fn query_layers<'a>(
        &'a self,
        bp_filter: &'a dyn BroadPhaseLayerFilter,
    ) -> impl Iterator<Item = usize> + 'a {
        (0..self.layers.len()).filter(move |&l| {
            self.layers[l].num_bodies > 0 && bp_filter.should_collide(BroadPhaseLayer(l as u8))
        })
    }

    fn collide<R: Fn(&Bounds4) -> u32>(
        &self,
        overlap: R,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        for layer in self.query_layers(bp_filter) {
            self.walk(
                layer,
                object_filter,
                |node, stack| push_mask(node, overlap(&node.bounds4()), stack),
                |_| true,
                |id, _| {
                    collector.add_hit(&id);
                    collector.should_early_out()
                },
            );
            if collector.should_early_out() {
                break;
            }
        }
    }

    /// Reports each pair of an active body with any body whose bounds overlap its bounds grown
    /// by `speculative_distance`, once per pair (see `Body::find_colliding_pairs_can_collide`).
    pub fn find_colliding_pairs(
        &self,
        bodies: &BodyManager,
        active: &[BodyId],
        speculative_distance: f32,
        obj_vs_bp: &dyn ObjectVsBroadPhaseLayerFilter,
        pair_filter: &dyn ObjectLayerPairFilter,
        collector: &mut dyn CollisionCollector<BodyPair>,
    ) {
        let mut sorted: Vec<(ObjectLayer, BodyId)> = active
            .iter()
            .map(|&id| (self.tracking[id.index() as usize].object_layer, id))
            .collect();
        sorted.sort_unstable();
        let mut stack = Vec::with_capacity(128);
        for run in sorted.chunk_by(|a, b| a.0 == b.0) {
            let object_layer = run[0].0;
            for layer in 0..self.layers.len() {
                if self.layers[layer].num_bodies == 0
                    || !obj_vs_bp.should_collide(object_layer, BroadPhaseLayer(layer as u8))
                {
                    continue;
                }
                for &(_, id1) in run {
                    let body1 = bodies.get(id1).expect("active body exists");
                    debug_assert!(!body1.is_static());
                    let mut bounds1 = *body1.world_space_bounds();
                    bounds1.expand_by(Vec3A::splat(speculative_distance));
                    stack.clear();
                    stack.push(NodeId::node(self.layers[layer].root));
                    while let Some(id) = stack.pop() {
                        if id.is_body() {
                            let Some(body2) = bodies.get_by_index(id.index()) else {
                                continue;
                            };
                            // Tree bounds may be stale, so the real bounds decide.
                            if body2.id() != id1
                                && pair_filter.should_collide(object_layer, body2.object_layer())
                                && body1.find_colliding_pairs_can_collide(body2)
                                && bounds1.overlaps(body2.world_space_bounds())
                            {
                                collector.add_hit(&BodyPair {
                                    body_a: id1,
                                    body_b: body2.id(),
                                });
                            }
                        } else if id.is_valid() {
                            let node = &self.pool.nodes[id.index() as usize];
                            let mask = node.bounds4().overlaps_box(&bounds1);
                            for i in 0..4 {
                                if mask & (1 << i) != 0 {
                                    stack.push(node.children[i]);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Checks parent links, body locations and that every child box contains its subtree.
    #[cfg(test)]
    pub(crate) fn validate(&self, bodies: &BodyManager) {
        fn check(
            t: &BroadPhaseQuadTree,
            bodies: &BodyManager,
            node: u32,
            count: &mut u32,
        ) -> AABox {
            let n = &t.pool.nodes[node as usize];
            let mut total = AABox::EMPTY;
            for slot in 0..4 {
                let c = n.children[slot];
                let bounds = n.child_bounds(slot);
                if !c.is_valid() {
                    assert!(!bounds.is_valid());
                    continue;
                }
                let inner = if c.is_node() {
                    assert_eq!(t.pool.nodes[c.index() as usize].parent, node);
                    check(t, bodies, c.index(), count)
                } else {
                    *count += 1;
                    let tr = &t.tracking[c.index() as usize];
                    assert_eq!(tr.node_and_child(), (node as usize, slot));
                    *bodies.get(tr.body_id).unwrap().world_space_bounds()
                };
                if inner.is_valid() {
                    assert!(
                        bounds.contains_box(&inner),
                        "child bounds must contain the subtree"
                    );
                }
                total.encapsulate_box(&bounds);
            }
            total
        }
        for l in &self.layers {
            let mut count = 0;
            assert_eq!(self.pool.nodes[l.root as usize].parent, INVALID);
            check(self, bodies, l.root, &mut count);
            assert_eq!(count, l.num_bodies);
        }
    }
}

fn push_mask(node: &Node, mask: u32, stack: &mut Vec<(NodeId, f32)>) {
    for i in 0..4 {
        if mask & (1 << i) != 0 {
            stack.push((node.children[i], 0.0));
        }
    }
}

/// Pushes children hit before `early_out`, farthest first so the nearest is popped first.
fn push_sorted(node: &Node, fractions: Vec4, early_out: f32, stack: &mut Vec<(NodeId, f32)>) {
    let mut hits: [(f32, NodeId); 4] = [(0.0, NodeId::INVALID); 4];
    let mut n = 0;
    for (i, &f) in fractions.to_array().iter().enumerate() {
        if f < early_out {
            hits[n] = (f, node.children[i]);
            n += 1;
        }
    }
    let hits = &mut hits[..n];
    hits.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    stack.extend(hits.iter().map(|&(f, c)| (c, f)));
}

impl BroadPhaseQuery for BroadPhaseQuadTree {
    fn cast_ray(
        &self,
        ray: &RayCast,
        collector: &mut dyn CollisionCollector<BroadPhaseCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let inv = RayInvDirection::new(ray.direction);
        let collector = std::cell::RefCell::new(collector);
        for layer in self.query_layers(bp_filter) {
            self.walk(
                layer,
                object_filter,
                |node, stack| {
                    let f = node.bounds4().ray_fractions(ray.origin, &inv);
                    push_sorted(node, f, collector.borrow().early_out_fraction(), stack)
                },
                |f| f < collector.borrow().early_out_fraction(),
                |body_id, fraction| {
                    let mut c = collector.borrow_mut();
                    c.add_hit(&BroadPhaseCastResult { body_id, fraction });
                    c.should_early_out()
                },
            );
            if collector.borrow().should_early_out() {
                break;
            }
        }
    }

    fn collide_aabox(
        &self,
        aabox: &AABox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(
            |b| b.overlaps_box(aabox),
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn collide_sphere(
        &self,
        center: Vec3A,
        radius: f32,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let radius_sq = radius * radius;
        self.collide(
            |b| b.overlaps_sphere(center, radius_sq),
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn collide_point(
        &self,
        point: Vec3A,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(
            |b| b.contains_point(point),
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn collide_oriented_box(
        &self,
        obox: &OrientedBox,
        collector: &mut dyn CollisionCollector<BodyId>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        self.collide(
            |b| b.overlaps_oriented_box(obox),
            collector,
            bp_filter,
            object_filter,
        );
    }

    fn cast_aabox(
        &self,
        cast: &AABoxCast,
        collector: &mut dyn CollisionCollector<BroadPhaseShapeCastResult>,
        bp_filter: &dyn BroadPhaseLayerFilter,
        object_filter: &dyn ObjectLayerFilter,
    ) {
        let origin = cast.aabox.center();
        let extent = cast.aabox.extent();
        let inv = RayInvDirection::new(cast.direction);
        let collector = std::cell::RefCell::new(collector);
        for layer in self.query_layers(bp_filter) {
            self.walk(
                layer,
                object_filter,
                |node, stack| {
                    let f = node.bounds4().enlarged(extent).ray_fractions(origin, &inv);
                    push_sorted(
                        node,
                        f,
                        collector.borrow().positive_early_out_fraction(),
                        stack,
                    )
                },
                |f| f < collector.borrow().positive_early_out_fraction(),
                |body_id, fraction| {
                    let mut c = collector.borrow_mut();
                    c.add_hit(&BroadPhaseShapeCastResult { body_id, fraction });
                    c.should_early_out()
                },
            );
            if collector.borrow().should_early_out() {
                break;
            }
        }
    }

    fn bounds(&self) -> AABox {
        let mut b = AABox::EMPTY;
        for l in &self.layers {
            b.encapsulate_box(&self.pool.nodes[l.root as usize].node_bounds());
        }
        b
    }
}
