//! One buffer of the contact cache: body pairs and the manifolds found between them.
//!
//! Entries live in `Vec`s in insertion order and are looked up through hash maps with a fixed
//! hasher, so iteration (removed callbacks) is deterministic and nothing depends on a random seed.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::body::BodyId;
use crate::contact::SubShapeIdPair;
use crate::math::{Quat, Vec3A};

/// A fast multiply-rotate hash for the small integer keys of the cache (no random seed).
#[derive(Default)]
pub(crate) struct FastHasher(u64);

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type FixedState = BuildHasherDefault<FastHasher>;

/// Marks the end of a manifold list.
pub(crate) const INVALID_HANDLE: u32 = u32::MAX;

/// A contact point in the local space of each body (relative to its center of mass).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CachedContactPoint {
    pub position1: Vec3A,
    pub position2: Vec3A,
    pub non_penetration_lambda: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedManifold {
    pub key: SubShapeIdPair,
    pub next_with_same_body_pair: u32,
    /// Normal in the local space of body 2.
    pub contact_normal: Vec3A,
    pub friction_lambda: [f32; 2],
    pub angular_friction_lambda: f32,
    /// Seen again in the next step, so no removed callback.
    pub persisted: bool,
    pub num_points: u32,
    pub points: [CachedContactPoint; 4],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedBodyPair {
    /// Body 2's center of mass in body 1's space when the pair was collided.
    pub delta_position: Vec3A,
    /// Body 2's rotation relative to body 1's.
    pub delta_rotation: Quat,
    pub first_manifold: u32,
}

#[derive(Default)]
pub(crate) struct ManifoldCache {
    pub body_pairs: Vec<CachedBodyPair>,
    pub body_pair_lookup: HashMap<(BodyId, BodyId), u32, FixedState>,
    pub manifolds: Vec<CachedManifold>,
    pub manifold_lookup: HashMap<SubShapeIdPair, u32, FixedState>,
}

impl ManifoldCache {
    #[cfg(test)]
    pub fn capacities(&self) -> [usize; 3] {
        [
            self.body_pairs.capacity(),
            self.manifolds.capacity(),
            self.manifold_lookup.capacity() + self.body_pair_lookup.capacity(),
        ]
    }

    pub fn clear(&mut self) {
        self.body_pairs.clear();
        self.body_pair_lookup.clear();
        self.manifolds.clear();
        self.manifold_lookup.clear();
    }

    pub fn find_body_pair(&self, key: (BodyId, BodyId)) -> Option<u32> {
        self.body_pair_lookup.get(&key).copied()
    }

    pub fn find_manifold(&self, key: &SubShapeIdPair) -> Option<u32> {
        self.manifold_lookup.get(key).copied()
    }

    pub fn create_manifold(&mut self, manifold: CachedManifold) -> u32 {
        let handle = self.manifolds.len() as u32;
        self.manifold_lookup.insert(manifold.key, handle);
        self.manifolds.push(manifold);
        handle
    }
}
