//! A bounded cache of runtime resources: references with generations, byte budgets, LRU order
//! and idle eviction.
//!
//! The cache stores values whose owner knows how to free them: it never drops an evicted value,
//! it returns it from [`ResourceCache::sweep`] with the reason. Time is passed in by the caller
//! as milliseconds on one monotonic clock, so the cache has no clock of its own and tests are
//! deterministic.

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;

/// A handle to a cache entry: its slot and the slot's generation.
///
/// A reference stays valid across removals and insertions of other entries. Once its entry is
/// evicted or removed the slot's generation changes, and every call with the old reference
/// fails instead of touching another entry's data. The layout is POD so a reference can cross an
/// API table or sit in Registry data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct ResourceRef {
    pub index: u32,
    pub generation: u32,
}

impl Default for ResourceRef {
    fn default() -> Self {
        ResourceRef::NONE
    }
}

impl ResourceRef {
    /// The reference that names no entry.
    pub const NONE: ResourceRef = ResourceRef {
        index: u32::MAX,
        generation: 0,
    };

    pub fn is_none(self) -> bool {
        self == ResourceRef::NONE
    }
}

impl fmt::Display for ResourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.index, self.generation)
    }
}

/// Why an entry left the cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvictReason {
    /// It was not used for the cache's idle time.
    Idle,
    /// The cache was over its byte budget.
    Budget,
}

/// An entry a sweep removed from the cache, handed back to its owner to free.
pub struct Evicted<K, V> {
    pub key: K,
    pub value: V,
    pub bytes: u64,
    pub reason: EvictReason,
}

/// Counters of one cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Entries resident now.
    pub entries: u64,
    /// Bytes those entries account for.
    pub bytes: u64,
    /// Entries a user holds a reference to now.
    pub pinned: u64,
    /// Lookups that found a live entry.
    pub hits: u64,
    /// Lookups that found none, or found a stale reference.
    pub misses: u64,
    /// Entries inserted, replacements included.
    pub inserted: u64,
    /// Entries a sweep evicted, of either reason.
    pub evicted: u64,
    /// Entries a sweep evicted because they were idle.
    pub evicted_idle: u64,
    /// Entries a sweep evicted because the cache was over budget.
    pub evicted_budget: u64,
    /// Bytes those evicted entries accounted for.
    pub evicted_bytes: u64,
}

struct Entry<K, V> {
    key: K,
    value: V,
    bytes: u64,
    refs: u32,
    last_used: u64,
}

/// A map from key to resource with references, a byte budget, least-recently-used order and idle
/// eviction.
///
/// `budget_bytes` and `idle_ms` are both 0 for "no limit". A user acquires a reference while it
/// uses an entry and releases it afterwards; an entry with at least one reference is never
/// evicted. [`ResourceCache::sweep`] removes idle entries and then the least recently used ones
/// while the cache is over budget, and returns them for their owner to free.
pub struct ResourceCache<K, V> {
    slots: Vec<Option<Entry<K, V>>>,
    /// The generation of each slot; bumped when the slot is freed, so stale references fail.
    generations: Vec<u32>,
    free: Vec<u32>,
    by_key: HashMap<K, u32>,
    budget_bytes: u64,
    idle_ms: u64,
    bytes: u64,
    pinned: u64,
    /// When `sweep_when_due` last ran; `None` until it has.
    swept: Option<u64>,
    stats: CacheStats,
}

impl<K: Copy + Eq + Hash, V> ResourceCache<K, V> {
    pub fn new(budget_bytes: u64, idle_ms: u64) -> Self {
        ResourceCache {
            slots: Vec::new(),
            generations: Vec::new(),
            free: Vec::new(),
            by_key: HashMap::new(),
            budget_bytes,
            idle_ms,
            bytes: 0,
            pinned: 0,
            swept: None,
            stats: CacheStats::default(),
        }
    }

    /// The byte budget, 0 for none.
    pub fn budget_bytes(&self) -> u64 {
        self.budget_bytes
    }

    /// The idle eviction time, 0 for none.
    pub fn idle_ms(&self) -> u64 {
        self.idle_ms
    }

    /// Changes both policy values. Entries go on the next sweep.
    pub fn set_policy(&mut self, budget_bytes: u64, idle_ms: u64) {
        self.budget_bytes = budget_bytes;
        self.idle_ms = idle_ms;
    }

    /// Inserts `value` under `key`, or replaces the value of a live entry with that key, which
    /// keeps its reference and generation. `bytes` is what the entry accounts for.
    pub fn insert(&mut self, key: K, value: V, bytes: u64, now: u64) -> ResourceRef {
        self.stats.inserted += 1;
        if let Some(&index) = self.by_key.get(&key) {
            let slot = self.slots[index as usize]
                .as_mut()
                .expect("a keyed slot is full");
            self.bytes = self.bytes - slot.bytes + bytes;
            slot.value = value;
            slot.bytes = bytes;
            slot.last_used = now;
            return ResourceRef {
                index,
                generation: self.generations[index as usize],
            };
        }
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                self.slots.push(None);
                self.generations.push(0);
                self.slots.len() as u32 - 1
            }
        };
        self.slots[index as usize] = Some(Entry {
            key,
            value,
            bytes,
            refs: 0,
            last_used: now,
        });
        self.by_key.insert(key, index);
        self.bytes += bytes;
        ResourceRef {
            index,
            generation: self.generations[index as usize],
        }
    }

    /// The live entry for `key`.
    pub fn find(&mut self, key: &K) -> Option<ResourceRef> {
        let index = self.by_key.get(key).copied();
        match index {
            Some(index) => {
                self.stats.hits += 1;
                Some(ResourceRef {
                    index,
                    generation: self.generations[index as usize],
                })
            }
            None => {
                self.stats.misses += 1;
                None
            }
        }
    }

    fn entry(&self, r: ResourceRef) -> Option<&Entry<K, V>> {
        if r.index == u32::MAX {
            return None;
        }
        let index = r.index as usize;
        (self.generations.get(index).copied() == Some(r.generation))
            .then(|| self.slots.get(index).and_then(Option::as_ref))
            .flatten()
    }

    fn entry_mut(&mut self, r: ResourceRef) -> Option<&mut Entry<K, V>> {
        if r.index == u32::MAX {
            return None;
        }
        let index = r.index as usize;
        (self.generations.get(index).copied() == Some(r.generation))
            .then(|| self.slots.get_mut(index).and_then(Option::as_mut))
            .flatten()
    }

    pub fn get(&self, r: ResourceRef) -> Option<&V> {
        self.entry(r).map(|e| &e.value)
    }

    /// The key, bytes and reference count of a live entry.
    pub fn info(&self, r: ResourceRef) -> Option<(&K, u64, u32)> {
        self.entry(r).map(|e| (&e.key, e.bytes, e.refs))
    }

    /// The live entry for `r`, pinned and touched at `now`. Release it with
    /// [`ResourceCache::release`].
    pub fn acquire(&mut self, r: ResourceRef, now: u64) -> Option<&V> {
        let index = self.index_of(r)?;
        let was_pinned = self.slots[index as usize]
            .as_ref()
            .is_some_and(|e| e.refs > 0);
        {
            let entry = self.slots[index as usize]
                .as_mut()
                .expect("a checked slot is full");
            entry.refs += 1;
            entry.last_used = now;
        }
        if !was_pinned {
            self.pinned += 1;
        }
        self.slots[index as usize].as_ref().map(|e| &e.value)
    }

    /// The slot `r` names while its generation is current.
    fn index_of(&self, r: ResourceRef) -> Option<u32> {
        let index = r.index as usize;
        (r.index != u32::MAX
            && self.generations.get(index).copied() == Some(r.generation)
            && self.slots.get(index).is_some_and(Option::is_some))
        .then_some(r.index)
    }

    /// Drops one reference to `r`. Returns whether an entry was pinned. The last reference
    /// going marks the entry used at `now`: its idle time and its place in the LRU order run
    /// from the end of its use, not from the start.
    pub fn release(&mut self, r: ResourceRef, now: u64) -> bool {
        let Some(entry) = self.entry_mut(r) else {
            return false;
        };
        if entry.refs == 0 {
            return false;
        }
        entry.refs -= 1;
        if entry.refs == 0 {
            entry.last_used = now;
            self.pinned -= 1;
        }
        true
    }

    /// Marks `r` used at `now` without pinning it.
    pub fn touch(&mut self, r: ResourceRef, now: u64) -> bool {
        match self.entry_mut(r) {
            Some(entry) => {
                entry.last_used = now;
                true
            }
            None => false,
        }
    }

    /// Removes `r` and returns its key and value for the caller to free. The reference and every
    /// other reference to the slot become stale.
    pub fn remove(&mut self, r: ResourceRef) -> Option<(K, V)> {
        let index = r.index as usize;
        if self.generations.get(index).copied() != Some(r.generation) {
            return None;
        }
        let entry = self.slots.get_mut(index)?.take()?;
        Some(self.take(index as u32, entry))
    }

    /// Removes the live entry for `key`.
    pub fn remove_key(&mut self, key: &K) -> Option<(ResourceRef, V)> {
        let index = *self.by_key.get(key)?;
        let entry = self.slots[index as usize].take()?;
        let r = ResourceRef {
            index,
            generation: self.generations[index as usize],
        };
        let (_, value) = self.take(index, entry);
        Some((r, value))
    }

    /// Takes an entry out of its slot, frees the slot and bumps its generation.
    fn take(&mut self, index: u32, entry: Entry<K, V>) -> (K, V) {
        self.by_key.remove(&entry.key);
        self.bytes -= entry.bytes;
        if entry.refs > 0 {
            self.pinned -= 1;
        }
        self.generations[index as usize] = self.generations[index as usize].wrapping_add(1);
        self.free.push(index);
        (entry.key, entry.value)
    }

    /// Frees every entry and returns them for the caller to free.
    pub fn clear(&mut self) -> Vec<(K, V)> {
        let mut out = Vec::new();
        for index in 0..self.slots.len() {
            if let Some(entry) = self.slots[index].take() {
                self.by_key.remove(&entry.key);
                self.bytes -= entry.bytes;
                if entry.refs > 0 {
                    self.pinned -= 1;
                }
                self.generations[index] = self.generations[index].wrapping_add(1);
                self.free.push(index as u32);
                out.push((entry.key, entry.value));
            }
        }
        out
    }

    /// Evicts idle entries and then least recently used ones while over budget, in that order,
    /// and returns them with their reason. Pinned entries are never evicted; when pinning keeps
    /// the cache over budget, the sweep stops with the excess in place.
    pub fn sweep(&mut self, now: u64) -> Vec<Evicted<K, V>> {
        self.swept = Some(now);
        self.sweep_where(now, |_, _| false)
    }

    /// Like [`ResourceCache::sweep`], leaving the entries `keep` names alone: a consumer that
    /// owns some entries outside the cache's policy says so here instead of pinning them by
    /// hand around the sweep. Both count as the sweep [`ResourceCache::sweep_due`] measures
    /// from.
    pub fn sweep_where(
        &mut self,
        now: u64,
        keep: impl Fn(ResourceRef, &K) -> bool,
    ) -> Vec<Evicted<K, V>> {
        self.swept = Some(now);
        let mut out = Vec::new();
        if self.idle_ms > 0 {
            let mut victims = Vec::new();
            for (index, slot) in self.slots.iter().enumerate() {
                if let Some(e) = slot
                    && e.refs == 0
                    && now.saturating_sub(e.last_used) >= self.idle_ms
                    && !keep(self.reference(index as u32), &e.key)
                {
                    victims.push(index);
                }
            }
            for index in victims {
                if let Some(entry) = self.slots[index].take() {
                    out.push(self.evict(index as u32, entry, EvictReason::Idle));
                }
            }
        }
        while self.budget_bytes > 0 && self.bytes > self.budget_bytes {
            let Some(index) = self.least_recently_used_where(&keep) else {
                break;
            };
            if let Some(entry) = self.slots[index as usize].take() {
                out.push(self.evict(index, entry, EvictReason::Budget));
            }
        }
        out
    }

    /// Whether the cache's interval since the last sweep has passed, so an owner can do its own
    /// bookkeeping before sweeping, or not at all. A `now` before the last sweep is due too: that
    /// sweep was timed on another clock, and waiting for this one to catch up could take forever.
    pub fn sweep_due(&self, now: u64) -> bool {
        self.swept
            .is_none_or(|last| now < last || now - last >= self.sweep_interval())
    }

    /// Sweeps when [`ResourceCache::sweep_due`] says so. `None` says the cache was swept too
    /// recently, so an owner keeps no clock of its own.
    pub fn sweep_when_due(&mut self, now: u64) -> Option<Vec<Evicted<K, V>>> {
        self.sweep_due(now).then(|| self.sweep(now))
    }

    /// How long [`ResourceCache::sweep_when_due`] waits between sweeps.
    pub fn sweep_interval(&self) -> u64 {
        match self.idle_ms {
            0 => 1_000,
            ms => (ms / 2).max(100),
        }
    }

    /// The reference slot `index` names now.
    fn reference(&self, index: u32) -> ResourceRef {
        ResourceRef {
            index,
            generation: self.generations[index as usize],
        }
    }

    /// The oldest unpinned entry's slot.
    fn least_recently_used_where(&self, keep: &impl Fn(ResourceRef, &K) -> bool) -> Option<u32> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                slot.as_ref()
                    .filter(|e| e.refs == 0 && !keep(self.reference(index as u32), &e.key))
                    .map(|e| (index as u32, e.last_used))
            })
            .min_by_key(|&(_, last_used)| last_used)
            .map(|(index, _)| index)
    }

    fn evict(&mut self, index: u32, entry: Entry<K, V>, reason: EvictReason) -> Evicted<K, V> {
        debug_assert_eq!(entry.refs, 0);
        let (bytes, key) = (entry.bytes, entry.key);
        let value = entry.value;
        self.by_key.remove(&key);
        self.bytes -= bytes;
        self.generations[index as usize] = self.generations[index as usize].wrapping_add(1);
        self.free.push(index);
        self.stats.evicted += 1;
        self.stats.evicted_bytes += bytes;
        match reason {
            EvictReason::Idle => self.stats.evicted_idle += 1,
            EvictReason::Budget => self.stats.evicted_budget += 1,
        }
        Evicted {
            key,
            value,
            bytes,
            reason,
        }
    }

    pub fn len(&self) -> u64 {
        self.by_key.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The entries resident now, in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (ResourceRef, &K, &V, u64)> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            slot.as_ref().map(|e| {
                (
                    ResourceRef {
                        index: index as u32,
                        generation: self.generations[index],
                    },
                    &e.key,
                    &e.value,
                    e.bytes,
                )
            })
        })
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.len(),
            bytes: self.bytes,
            pinned: self.pinned,
            ..self.stats
        }
    }
}
