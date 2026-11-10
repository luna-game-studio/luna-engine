//! Where the Registry's mesh and texture entities sit on the GPU: slots keyed by entity, ranges in
//! the geometry pools, and the change logs the renderer follows them by.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use luna_ecs::{ChangeCursor, Entity, Registry};

/// First-fit allocator of element ranges in a pool. Freed ranges merge with their neighbours;
/// a free range at the end shrinks the pool's used length.
#[derive(Default)]
pub(crate) struct RangeAlloc {
    /// Sorted, never touching each other or `end`.
    free: Vec<Range<u32>>,
    end: u32,
}

impl RangeAlloc {
    /// Elements up to the last one in use.
    pub fn end(&self) -> u32 {
        self.end
    }

    pub fn alloc(&mut self, len: u32) -> u32 {
        if len == 0 {
            return 0;
        }
        if let Some(r) = self.free.iter_mut().find(|r| r.len() as u32 >= len) {
            let start = r.start;
            r.start += len;
            self.free.retain(|r| !r.is_empty());
            return start;
        }
        self.end += len;
        self.end - len
    }

    pub fn free(&mut self, start: u32, len: u32) {
        if len == 0 {
            return;
        }
        let mut i = self.free.partition_point(|r| r.start < start);
        self.free.insert(i, start..start + len);
        if i + 1 < self.free.len() && self.free[i].end == self.free[i + 1].start {
            self.free[i].end = self.free.remove(i + 1).end;
        }
        if i > 0 && self.free[i - 1].end == self.free[i].start {
            self.free[i - 1].end = self.free.remove(i).end;
            i -= 1;
        }
        if self.free[i].end == self.end {
            self.end = self.free.remove(i).start;
        }
    }
}

/// Slots numbered from 0, one per entity; freed slots are reused.
#[derive(Default)]
pub(crate) struct EntitySlots {
    entities: Vec<Option<Entity>>,
    by_entity: HashMap<Entity, u32>,
    free: Vec<u32>,
}

impl EntitySlots {
    pub fn get(&self, e: Entity) -> Option<u32> {
        self.by_entity.get(&e).copied()
    }

    /// Slots in use or freed.
    pub fn capacity(&self) -> u32 {
        self.entities.len() as u32
    }

    pub fn len(&self) -> u32 {
        self.by_entity.len() as u32
    }

    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter().flatten().copied()
    }

    /// The entity in `slot`, if any.
    pub fn entity(&self, slot: u32) -> Option<Entity> {
        self.entities.get(slot as usize).copied().flatten()
    }

    pub fn insert(&mut self, e: Entity) -> u32 {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.entities.push(None);
            self.entities.len() as u32 - 1
        });
        self.entities[slot as usize] = Some(e);
        self.by_entity.insert(e, slot);
        slot
    }

    pub fn remove(&mut self, e: Entity) -> Option<u32> {
        let slot = self.by_entity.remove(&e)?;
        self.entities[slot as usize] = None;
        self.free.push(slot);
        Some(slot)
    }
}

/// Cursors on the change logs of an asset kind's components and blobs.
#[derive(Default)]
pub(crate) struct Logs(Option<Vec<ChangeCursor>>);

impl Logs {
    /// The entities logged since the last call, each once; `None` on the first call and after a
    /// log dropped entries, when the caller must look at every entity of the kind. `track`
    /// starts the cursors then.
    pub fn changed(
        &mut self,
        registry: &mut Registry,
        track: impl FnOnce(&mut Registry) -> Vec<ChangeCursor>,
    ) -> Option<Vec<Entity>> {
        let logged = self.0.as_mut().and_then(|cursors| {
            let mut all = vec![];
            for c in cursors {
                all.extend_from_slice(registry.read_changes(c)?);
            }
            Some(all)
        });
        if logged.is_none() {
            self.0 = Some(track(registry));
        }
        let mut seen = HashSet::new();
        logged.map(|all| all.into_iter().filter(|e| seen.insert(*e)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freed_ranges_are_reused_first_fit_and_merge_with_their_neighbours() {
        let mut a = RangeAlloc::default();
        let (x, y, z) = (a.alloc(10), a.alloc(5), a.alloc(10));
        assert_eq!((x, y, z, a.end()), (0, 10, 15, 25));
        a.free(x, 10);
        assert_eq!(a.alloc(4), 0, "the first free range that fits");
        assert_eq!(a.alloc(8), 25, "too big for the 6 left at 4");
        a.free(y, 5);
        assert_eq!(a.alloc(11), 4, "4..10 and 10..15 merged");
        // Freeing at the end shrinks the pool.
        a.free(25, 8);
        assert_eq!(a.end(), 25);
        a.free(z, 10);
        assert_eq!(a.end(), 15);
        assert_eq!(a.alloc(0), 0);
    }
}
