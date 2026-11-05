//! Collision layers and groups: which bodies may collide, decided before any geometry is tested.
//!
//! Every body has an [`ObjectLayer`]. A [`BroadPhaseLayerInterface`] maps it to one
//! [`BroadPhaseLayer`] (one broadphase tree each). Pair finding then asks, in order: may this
//! object layer touch that tree ([`ObjectVsBroadPhaseLayerFilter`]), may the two object layers
//! collide ([`ObjectLayerPairFilter`]), and do the bodies' [`CollisionGroup`]s allow it.
//! Queries use the single-sided [`BroadPhaseLayerFilter`] and [`ObjectLayerFilter`].

use std::fmt::Debug;
use std::sync::Arc;

#[cfg(test)]
pub(crate) mod tests;

/// Collision layer of a body.
#[cfg(not(feature = "object-layer-u32"))]
pub type ObjectLayer = u16;
/// Collision layer of a body.
#[cfg(feature = "object-layer-u32")]
pub type ObjectLayer = u32;

/// Marks "no layer" (e.g. a body that is not in the broadphase).
pub const OBJECT_LAYER_INVALID: ObjectLayer = ObjectLayer::MAX;

/// Index of a broadphase tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BroadPhaseLayer(pub u8);

impl BroadPhaseLayer {
    pub const INVALID: Self = Self(u8::MAX);
}

/// Maps object layers to broadphase layers.
pub trait BroadPhaseLayerInterface: Send + Sync {
    fn num_broad_phase_layers(&self) -> u32;
    fn broad_phase_layer(&self, layer: ObjectLayer) -> BroadPhaseLayer;
}

/// Whether an object layer may collide with anything in a broadphase layer (pair finding).
pub trait ObjectVsBroadPhaseLayerFilter: Send + Sync {
    fn should_collide(&self, _layer1: ObjectLayer, _layer2: BroadPhaseLayer) -> bool {
        true
    }
}

/// Whether two object layers may collide (pair finding).
pub trait ObjectLayerPairFilter: Send + Sync {
    fn should_collide(&self, _layer1: ObjectLayer, _layer2: ObjectLayer) -> bool {
        true
    }
}

/// Which broadphase layers a query visits.
pub trait BroadPhaseLayerFilter {
    fn should_collide(&self, _layer: BroadPhaseLayer) -> bool {
        true
    }
}

/// Which object layers a query reports.
pub trait ObjectLayerFilter {
    fn should_collide(&self, _layer: ObjectLayer) -> bool {
        true
    }
}

/// Accepts everything; the default for every layer and body filter.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFilter;

impl ObjectVsBroadPhaseLayerFilter for NoFilter {}
impl ObjectLayerPairFilter for NoFilter {}
impl BroadPhaseLayerFilter for NoFilter {}
impl ObjectLayerFilter for NoFilter {}

/// Query filter that visits the broadphase layers `layer` may collide with.
pub struct DefaultBroadPhaseLayerFilter<'a> {
    filter: &'a dyn ObjectVsBroadPhaseLayerFilter,
    layer: ObjectLayer,
}

impl<'a> DefaultBroadPhaseLayerFilter<'a> {
    pub fn new(filter: &'a dyn ObjectVsBroadPhaseLayerFilter, layer: ObjectLayer) -> Self {
        Self { filter, layer }
    }
}

impl BroadPhaseLayerFilter for DefaultBroadPhaseLayerFilter<'_> {
    fn should_collide(&self, layer: BroadPhaseLayer) -> bool {
        self.filter.should_collide(self.layer, layer)
    }
}

/// Query filter that visits only one broadphase layer.
#[derive(Clone, Copy, Debug)]
pub struct SpecifiedBroadPhaseLayerFilter(pub BroadPhaseLayer);

impl BroadPhaseLayerFilter for SpecifiedBroadPhaseLayerFilter {
    fn should_collide(&self, layer: BroadPhaseLayer) -> bool {
        layer == self.0
    }
}

/// Query filter that reports the object layers `layer` may collide with.
pub struct DefaultObjectLayerFilter<'a> {
    filter: &'a dyn ObjectLayerPairFilter,
    layer: ObjectLayer,
}

impl<'a> DefaultObjectLayerFilter<'a> {
    pub fn new(filter: &'a dyn ObjectLayerPairFilter, layer: ObjectLayer) -> Self {
        Self { filter, layer }
    }
}

impl ObjectLayerFilter for DefaultObjectLayerFilter<'_> {
    fn should_collide(&self, layer: ObjectLayer) -> bool {
        self.filter.should_collide(self.layer, layer)
    }
}

/// Query filter that reports only one object layer.
#[derive(Clone, Copy, Debug)]
pub struct SpecifiedObjectLayerFilter(pub ObjectLayer);

impl ObjectLayerFilter for SpecifiedObjectLayerFilter {
    fn should_collide(&self, layer: ObjectLayer) -> bool {
        layer == self.0
    }
}

/// Bit set over the lower triangle (diagonal included) of a symmetric N x N table.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TriangleBits(Vec<u8>);

impl TriangleBits {
    /// `diagonal` decides whether row i holds i + 1 entries (with the diagonal) or i.
    fn new(n: usize, diagonal: bool, value: bool) -> Self {
        let bits = if diagonal {
            n * (n + 1) / 2
        } else {
            n * n.saturating_sub(1) / 2
        };
        Self(vec![if value { 0xff } else { 0 }; bits.div_ceil(8)])
    }

    fn get(&self, bit: usize) -> bool {
        self.0[bit >> 3] & (1 << (bit & 7)) != 0
    }

    fn set(&mut self, bit: usize, value: bool) {
        if value {
            self.0[bit >> 3] |= 1 << (bit & 7);
        } else {
            self.0[bit >> 3] &= !(1 << (bit & 7));
        }
    }
}

/// Symmetric bit table of colliding object layer pairs; nothing collides by default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectLayerPairFilterTable {
    num_object_layers: u32,
    table: TriangleBits,
}

impl ObjectLayerPairFilterTable {
    pub fn new(num_object_layers: u32) -> Self {
        Self {
            num_object_layers,
            table: TriangleBits::new(num_object_layers as usize, true, false),
        }
    }

    pub fn num_object_layers(&self) -> u32 {
        self.num_object_layers
    }

    fn bit(layer1: ObjectLayer, layer2: ObjectLayer) -> usize {
        let (lo, hi) = (layer1.min(layer2) as usize, layer1.max(layer2) as usize);
        hi * (hi + 1) / 2 + lo
    }

    pub fn enable_collision(&mut self, layer1: ObjectLayer, layer2: ObjectLayer) {
        self.table.set(Self::bit(layer1, layer2), true);
    }

    pub fn disable_collision(&mut self, layer1: ObjectLayer, layer2: ObjectLayer) {
        self.table.set(Self::bit(layer1, layer2), false);
    }
}

impl ObjectLayerPairFilter for ObjectLayerPairFilterTable {
    fn should_collide(&self, layer1: ObjectLayer, layer2: ObjectLayer) -> bool {
        self.table.get(Self::bit(layer1, layer2))
    }
}

/// Object layer to broadphase layer lookup table; unmapped layers go to layer 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadPhaseLayerInterfaceTable {
    num_broad_phase_layers: u32,
    object_to_broad_phase: Vec<BroadPhaseLayer>,
}

impl BroadPhaseLayerInterfaceTable {
    pub fn new(num_object_layers: u32, num_broad_phase_layers: u32) -> Self {
        Self {
            num_broad_phase_layers,
            object_to_broad_phase: vec![BroadPhaseLayer(0); num_object_layers as usize],
        }
    }

    pub fn map_object_to_broad_phase_layer(&mut self, object: ObjectLayer, bp: BroadPhaseLayer) {
        self.object_to_broad_phase[object as usize] = bp;
    }
}

impl BroadPhaseLayerInterface for BroadPhaseLayerInterfaceTable {
    fn num_broad_phase_layers(&self) -> u32 {
        self.num_broad_phase_layers
    }
    fn broad_phase_layer(&self, layer: ObjectLayer) -> BroadPhaseLayer {
        self.object_to_broad_phase[layer as usize]
    }
}

/// Bit table "object layer may collide with broadphase layer", derived from a pair filter: true
/// when any object layer in the broadphase layer collides with the object layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectVsBroadPhaseLayerFilterTable {
    num_broad_phase_layers: u32,
    table: Vec<u8>,
}

impl ObjectVsBroadPhaseLayerFilterTable {
    pub fn new(
        interface: &dyn BroadPhaseLayerInterface,
        num_broad_phase_layers: u32,
        pair_filter: &dyn ObjectLayerPairFilter,
        num_object_layers: u32,
    ) -> Self {
        let mut t = Self {
            num_broad_phase_layers,
            table: vec![0; (num_broad_phase_layers * num_object_layers).div_ceil(8) as usize],
        };
        for o1 in 0..num_object_layers as ObjectLayer {
            for o2 in 0..num_object_layers as ObjectLayer {
                if pair_filter.should_collide(o1, o2) {
                    let bit = t.bit(o1, interface.broad_phase_layer(o2));
                    t.table[bit >> 3] |= 1 << (bit & 7);
                }
            }
        }
        t
    }

    pub fn num_broad_phase_layers(&self) -> u32 {
        self.num_broad_phase_layers
    }

    fn bit(&self, layer1: ObjectLayer, layer2: BroadPhaseLayer) -> usize {
        layer1 as usize * self.num_broad_phase_layers as usize + layer2.0 as usize
    }
}

impl ObjectVsBroadPhaseLayerFilter for ObjectVsBroadPhaseLayerFilterTable {
    fn should_collide(&self, layer1: ObjectLayer, layer2: BroadPhaseLayer) -> bool {
        let bit = self.bit(layer1, layer2);
        self.table[bit >> 3] & (1 << (bit & 7)) != 0
    }
}

/// Object layers made of a group (low half) and a mask (high half): two layers collide when each
/// group intersects the other's mask.
#[derive(Clone, Copy, Debug, Default)]
pub struct ObjectLayerPairFilterMask;

impl ObjectLayerPairFilterMask {
    /// Bits in the group and in the mask.
    pub const NUM_BITS: u32 = ObjectLayer::BITS / 2;
    /// All group bits set.
    pub const MASK: u32 = ((1u64 << Self::NUM_BITS) - 1) as u32;

    /// Packs a group and a mask into an object layer.
    pub const fn object_layer(group: u32, mask: u32) -> ObjectLayer {
        ((group & Self::MASK) | ((mask & Self::MASK) << Self::NUM_BITS)) as ObjectLayer
    }

    #[allow(clippy::unnecessary_cast)] // ObjectLayer is u32 with `object-layer-u32`
    pub const fn group(layer: ObjectLayer) -> u32 {
        layer as u32 & Self::MASK
    }

    #[allow(clippy::unnecessary_cast)] // ObjectLayer is u32 with `object-layer-u32`
    pub const fn mask(layer: ObjectLayer) -> u32 {
        layer as u32 >> Self::NUM_BITS
    }
}

impl ObjectLayerPairFilter for ObjectLayerPairFilterMask {
    fn should_collide(&self, layer1: ObjectLayer, layer2: ObjectLayer) -> bool {
        Self::group(layer1) & Self::mask(layer2) != 0
            && Self::group(layer2) & Self::mask(layer1) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MaskMapping {
    include: u32,
    exclude: u32,
}

/// Puts a mask object layer in the first broadphase layer whose include groups match and whose
/// exclude groups don't; the last layer takes everything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadPhaseLayerInterfaceMask {
    mapping: Vec<MaskMapping>,
}

impl BroadPhaseLayerInterfaceMask {
    pub fn new(num_broad_phase_layers: u32) -> Self {
        Self {
            mapping: vec![
                MaskMapping {
                    include: 0,
                    exclude: u32::MAX,
                };
                num_broad_phase_layers as usize
            ],
        }
    }

    pub fn configure_layer(&mut self, layer: BroadPhaseLayer, include: u32, exclude: u32) {
        self.mapping[layer.0 as usize] = MaskMapping { include, exclude };
    }

    /// True when objects with `layer`'s mask could collide with something in `bp_layer`.
    pub fn should_collide(&self, layer: ObjectLayer, bp_layer: BroadPhaseLayer) -> bool {
        let i = bp_layer.0 as usize;
        i + 1 == self.mapping.len()
            || self.mapping[i].include & ObjectLayerPairFilterMask::mask(layer) != 0
    }
}

impl BroadPhaseLayerInterface for BroadPhaseLayerInterfaceMask {
    fn num_broad_phase_layers(&self) -> u32 {
        self.mapping.len() as u32
    }
    fn broad_phase_layer(&self, layer: ObjectLayer) -> BroadPhaseLayer {
        let group = ObjectLayerPairFilterMask::group(layer);
        let i = self
            .mapping
            .iter()
            .position(|m| group & m.include != 0 && group & m.exclude == 0)
            .unwrap_or(self.mapping.len() - 1);
        BroadPhaseLayer(i as u8)
    }
}

/// Object vs broadphase layer filter for mask layers (keeps its own copy of the layer mapping).
#[derive(Clone, Debug)]
pub struct ObjectVsBroadPhaseLayerFilterMask(BroadPhaseLayerInterfaceMask);

impl ObjectVsBroadPhaseLayerFilterMask {
    pub fn new(interface: &BroadPhaseLayerInterfaceMask) -> Self {
        Self(interface.clone())
    }
}

impl ObjectVsBroadPhaseLayerFilter for ObjectVsBroadPhaseLayerFilterMask {
    fn should_collide(&self, layer1: ObjectLayer, layer2: BroadPhaseLayer) -> bool {
        self.0.should_collide(layer1, layer2)
    }
}

/// Decides whether two collision groups collide. Called on the first group that has a filter.
pub trait GroupFilter: std::any::Any + Send + Sync + Debug {
    fn can_collide(&self, group1: &CollisionGroup, group2: &CollisionGroup) -> bool;

    /// Name the restore function is registered under (see `serialize`).
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Writes the data the registered restore function reads back. Nothing by default.
    fn save_binary_state(&self, _out: &mut dyn crate::stream::StreamOut) {}
}

/// Group, sub group and the filter that interprets them. Bodies with no filter on either side collide.
#[derive(Clone, Debug)]
pub struct CollisionGroup {
    pub group_filter: Option<Arc<dyn GroupFilter>>,
    pub group_id: u32,
    pub sub_group_id: u32,
}

impl Default for CollisionGroup {
    fn default() -> Self {
        Self {
            group_filter: None,
            group_id: Self::INVALID_GROUP,
            sub_group_id: Self::INVALID_SUB_GROUP,
        }
    }
}

impl PartialEq for CollisionGroup {
    fn eq(&self, other: &Self) -> bool {
        self.same_filter(other)
            && self.group_id == other.group_id
            && self.sub_group_id == other.sub_group_id
    }
}

impl CollisionGroup {
    pub const INVALID_GROUP: u32 = u32::MAX;
    pub const INVALID_SUB_GROUP: u32 = u32::MAX;

    pub fn new(
        group_filter: Option<Arc<dyn GroupFilter>>,
        group_id: u32,
        sub_group_id: u32,
    ) -> Self {
        Self {
            group_filter,
            group_id,
            sub_group_id,
        }
    }

    /// True when both groups use the same filter object (or both none).
    pub fn same_filter(&self, other: &Self) -> bool {
        match (&self.group_filter, &other.group_filter) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        }
    }

    pub fn can_collide(&self, other: &Self) -> bool {
        if let Some(f) = &self.group_filter {
            f.can_collide(self, other)
        } else if let Some(f) = &other.group_filter {
            f.can_collide(other, self)
        } else {
            true
        }
    }
}

/// Groups collide unless they share a group id; within a group, sub groups collide according to a
/// symmetric table (all pairs enabled initially, a sub group never collides with itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupFilterTable {
    num_sub_groups: u32,
    table: TriangleBits,
}

impl GroupFilterTable {
    pub fn new(num_sub_groups: u32) -> Self {
        Self {
            num_sub_groups,
            table: TriangleBits::new(num_sub_groups as usize, false, true),
        }
    }

    pub fn num_sub_groups(&self) -> u32 {
        self.num_sub_groups
    }

    fn bit(sub1: u32, sub2: u32) -> usize {
        let (lo, hi) = (sub1.min(sub2) as usize, sub1.max(sub2) as usize);
        debug_assert!(lo != hi, "a sub group never collides with itself");
        hi * (hi - 1) / 2 + lo
    }

    pub fn disable_collision(&mut self, sub1: u32, sub2: u32) {
        self.table.set(Self::bit(sub1, sub2), false);
    }

    pub fn enable_collision(&mut self, sub1: u32, sub2: u32) {
        self.table.set(Self::bit(sub1, sub2), true);
    }

    pub fn is_collision_enabled(&self, sub1: u32, sub2: u32) -> bool {
        self.table.get(Self::bit(sub1, sub2))
    }
}

impl GroupFilter for GroupFilterTable {
    fn can_collide(&self, group1: &CollisionGroup, group2: &CollisionGroup) -> bool {
        if group1.group_id == CollisionGroup::INVALID_GROUP || group1.group_id != group2.group_id {
            return true;
        }
        if !group1.same_filter(group2) || group1.sub_group_id == group2.sub_group_id {
            return false;
        }
        // A sub group the table does not cover (a body made for a larger table) collides.
        let n = self.num_sub_groups;
        group1.sub_group_id >= n
            || group2.sub_group_id >= n
            || self.is_collision_enabled(group1.sub_group_id, group2.sub_group_id)
    }

    fn save_binary_state(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.num_sub_groups);
        out.write(&self.table.0);
    }
}

impl GroupFilterTable {
    /// Reads what `save_binary_state` wrote.
    pub(crate) fn restore_binary_state(
        inp: &mut dyn crate::stream::StreamIn,
    ) -> Result<Arc<dyn GroupFilter>, crate::serialize::RestoreError> {
        let num_sub_groups: u32 = inp.read_value();
        let bits: Vec<u8> = inp.read_value();
        let n = num_sub_groups as u64;
        if bits.len() as u64 != (n * n.saturating_sub(1) / 2).div_ceil(8) {
            return Err(crate::serialize::RestoreError::new(
                "Group filter table size mismatch",
            ));
        }
        Ok(Arc::new(Self {
            num_sub_groups,
            table: TriangleBits(bits),
        }))
    }
}
