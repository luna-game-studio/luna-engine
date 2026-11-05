//! One buffer of the contact cache: body pairs and the manifolds found between them.
//!
//! Entries live in `Vec`s in insertion order, so iteration (removed callbacks) is deterministic.
//! They are looked up through lock-free hash indices with a fixed hasher, which the narrow phase
//! batches fill from all threads at once.

use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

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
    /// The two bodies, lower id first.
    pub key: (BodyId, BodyId),
    /// Body 2's center of mass in body 1's space when the pair was collided.
    pub delta_position: Vec3A,
    /// Body 2's rotation relative to body 1's.
    pub delta_rotation: Quat,
    pub first_manifold: u32,
}

/// Key to handle index over a `Vec` of entries: a power of two number of bucket heads plus one
/// chain link per handle. Indexing a handle swaps it into its bucket head, so any number of
/// threads can index at once. The chain order then depends on the threads, so a lookup returns
/// the highest matching handle: a repeated key finds its last entry, whichever thread won.
#[derive(Default)]
pub(crate) struct HandleIndex {
    buckets: Vec<AtomicU32>,
    next: Vec<AtomicU32>,
    /// Handles below this were reserved, and so indexed, since the last clear.
    reserved: usize,
}

impl HandleIndex {
    /// Makes room for handles below `len`, which the caller then indexes. Returns the handles
    /// that were indexed before and must be indexed again because the buckets were reallocated.
    fn reserve(&mut self, len: usize) -> std::ops::Range<usize> {
        if self.next.len() < len {
            self.next
                .resize_with(len, || AtomicU32::new(INVALID_HANDLE));
        }
        let indexed = 0..std::mem::replace(&mut self.reserved, len);
        // At most one entry per two buckets keeps the chains short.
        let buckets = (2 * len).next_power_of_two().max(64);
        if self.buckets.len() >= buckets {
            return 0..0;
        }
        self.buckets = (0..buckets)
            .map(|_| AtomicU32::new(INVALID_HANDLE))
            .collect();
        indexed
    }

    fn bucket(&self, hash: u64) -> &AtomicU32 {
        // The high bits of the multiplicative hash mix all key bits.
        &self.buckets[(hash >> (64 - self.buckets.len().trailing_zeros())) as usize]
    }

    fn insert(&self, hash: u64, handle: u32) {
        let previous = self.bucket(hash).swap(handle, Relaxed);
        self.next[handle as usize].store(previous, Relaxed);
    }

    fn find(&self, hash: u64, is_key: impl Fn(u32) -> bool) -> Option<u32> {
        if self.buckets.is_empty() {
            return None;
        }
        let mut found = None;
        let mut h = self.bucket(hash).load(Relaxed);
        while h != INVALID_HANDLE {
            if is_key(h) && found.is_none_or(|f| h > f) {
                found = Some(h);
            }
            h = self.next[h as usize].load(Relaxed);
        }
        found
    }

    fn clear(&mut self) {
        for b in &mut self.buckets {
            *b.get_mut() = INVALID_HANDLE;
        }
        self.reserved = 0;
    }

    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.buckets.capacity() + self.next.capacity()
    }
}

fn hash<K: Hash>(key: &K) -> u64 {
    FixedState::default().hash_one(key)
}

#[derive(Default)]
pub(crate) struct ManifoldCache {
    pub body_pairs: Vec<CachedBodyPair>,
    body_pair_lookup: HandleIndex,
    pub manifolds: Vec<CachedManifold>,
    manifold_lookup: HandleIndex,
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

    /// Sizes the lookups for every entry in the `Vec`s, before they are indexed (possibly in
    /// parallel). Entries indexed before keep being found.
    pub fn reserve_lookups(&mut self) {
        for h in self.body_pair_lookup.reserve(self.body_pairs.len()) {
            self.index_body_pair(h as u32);
        }
        for h in self.manifold_lookup.reserve(self.manifolds.len()) {
            self.index_manifold(h as u32);
        }
    }

    /// Makes body pair `handle` findable by its key. Each handle is indexed once per step.
    pub fn index_body_pair(&self, handle: u32) {
        let key = &self.body_pairs[handle as usize].key;
        self.body_pair_lookup.insert(hash(key), handle);
    }

    /// Makes manifold `handle` findable by its key. Each handle is indexed once per step.
    pub fn index_manifold(&self, handle: u32) {
        let key = &self.manifolds[handle as usize].key;
        self.manifold_lookup.insert(hash(key), handle);
    }

    pub fn find_body_pair(&self, key: (BodyId, BodyId)) -> Option<u32> {
        self.body_pair_lookup
            .find(hash(&key), |h| self.body_pairs[h as usize].key == key)
    }

    pub fn find_manifold(&self, key: &SubShapeIdPair) -> Option<u32> {
        self.manifold_lookup
            .find(hash(key), |h| self.manifolds[h as usize].key == *key)
    }

    pub fn create_manifold(&mut self, manifold: CachedManifold) -> u32 {
        let handle = self.manifolds.len() as u32;
        self.manifolds.push(manifold);
        self.reserve_lookups();
        self.index_manifold(handle);
        handle
    }
}

#[cfg(test)]
mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::shape::SubShapeId;

    fn manifold(body: u32, sub_shape: u32) -> CachedManifold {
        CachedManifold {
            key: SubShapeIdPair {
                body1: BodyId::new(body, 1),
                sub_shape_id1: SubShapeId::EMPTY,
                body2: BodyId::new(body + 1, 1),
                sub_shape_id2: SubShapeId::from_value(sub_shape),
            },
            next_with_same_body_pair: INVALID_HANDLE,
            contact_normal: Vec3A::ZERO,
            friction_lambda: [0.0; 2],
            angular_friction_lambda: 0.0,
            persisted: false,
            num_points: 0,
            points: Default::default(),
        }
    }

    #[test]
    fn lookups_filled_from_many_threads_find_every_entry_and_the_last_of_a_repeated_key() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(8)
            .build()
            .unwrap();
        let mut cache = ManifoldCache::default();
        // Two rounds, so the second one grows the lookups over entries indexed by the first.
        for round in 0..2u32 {
            let first = cache.manifolds.len();
            for i in 0..5000 {
                // Every 100th entry repeats the key of the entry 10 before it.
                let n = if i % 100 == 99 { i - 10 } else { i };
                cache
                    .manifolds
                    .push(manifold(round * 10_000 + n / 7, n % 7));
                cache.body_pairs.push(CachedBodyPair {
                    key: (BodyId::new(round * 10_000 + n, 1), BodyId::new(1 << 20, 1)),
                    delta_position: Vec3A::ZERO,
                    delta_rotation: Quat::IDENTITY,
                    first_manifold: INVALID_HANDLE,
                });
            }
            cache.reserve_lookups();
            pool.install(|| {
                (first..cache.manifolds.len())
                    .into_par_iter()
                    .for_each(|h| {
                        cache.index_manifold(h as u32);
                        cache.index_body_pair(h as u32);
                    })
            });
        }
        for h in 0..cache.manifolds.len() {
            let repeated = h % 5000 % 100 == 89;
            let expected = if repeated { h + 10 } else { h } as u32;
            assert_eq!(cache.find_manifold(&cache.manifolds[h].key), Some(expected));
            assert_eq!(
                cache.find_body_pair(cache.body_pairs[h].key),
                Some(expected)
            );
        }
        assert_eq!(cache.find_manifold(&manifold(99_999, 0).key), None);
        cache.clear();
        let first_key = (BodyId::new(0, 1), BodyId::new(1 << 20, 1));
        assert_eq!(cache.find_body_pair(first_key), None);
    }
}
