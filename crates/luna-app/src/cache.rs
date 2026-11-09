//! Module caches found from the World they serve.

use std::sync::{Arc, Weak};

use luna_ecs::World;
use parking_lot::lock_api::{ArcRwLockReadGuard, ArcRwLockWriteGuard};
use parking_lot::{RawRwLock, RwLock};

/// Where a module's code that holds only the World finds the module's cache for that World.
/// The module owns the cache (its instance or its systems hold the `Arc`); this keeps a weak
/// reference per World, so an App that is dropped leaves nothing alive. Declare one `static`
/// per cache type:
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use luna_app::ModuleCache;
///
/// static COUNTS: ModuleCache<Mutex<u32>> = ModuleCache::new();
/// let world = luna_ecs::World::new();
/// let cache = Arc::new(Mutex::new(0));
/// COUNTS.set(&world, &cache);
/// *COUNTS.get(&world).unwrap().lock().unwrap() += 1;
/// assert_eq!(*cache.lock().unwrap(), 1);
/// ```
pub struct ModuleCache<T: ?Sized> {
    /// Read far more often than set, from many threads at once.
    slots: std::sync::RwLock<Vec<(u64, Weak<T>)>>,
}

impl<T: ?Sized> ModuleCache<T> {
    pub const fn new() -> Self {
        ModuleCache {
            slots: std::sync::RwLock::new(Vec::new()),
        }
    }

    fn slots(&self) -> std::sync::RwLockWriteGuard<'_, Vec<(u64, Weak<T>)>> {
        self.slots.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes `cache` the one of `world`, replacing any other.
    pub fn set(&self, world: &World, cache: &Arc<T>) {
        let mut slots = self.slots();
        slots.retain(|(id, w)| *id != world.id() && w.strong_count() > 0);
        slots.push((world.id(), Arc::downgrade(cache)));
    }

    /// The cache of `world`, while its owner keeps it.
    pub fn get(&self, world: &World) -> Option<Arc<T>> {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        let (_, weak) = slots.iter().find(|(id, _)| *id == world.id())?;
        weak.upgrade()
    }

    /// Forgets `world`'s cache (the owner may still hold it).
    pub fn clear(&self, world: &World) {
        self.slots().retain(|(id, _)| *id != world.id());
    }
}

impl<T: ?Sized> Default for ModuleCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// A module cache that is empty or holds one `T`: read and written in place, or taken out and
/// put back while the code working on it needs the World too. The module keeps the
/// [`SlotOwner`] that [`Slot::own`] returns.
pub type Slot<T> = ModuleCache<RwLock<Option<T>>>;

/// Keeps a [`Slot`]'s value for one World alive; dropping it drops the value.
pub type SlotOwner<T> = Arc<RwLock<Option<T>>>;

/// Shared access to a slot's value; others may read meanwhile, nobody writes or takes it.
pub struct SlotRef<T>(ArcRwLockReadGuard<RawRwLock, Option<T>>);

/// Exclusive access to a slot's value.
pub struct SlotMut<T>(ArcRwLockWriteGuard<RawRwLock, Option<T>>);

impl<T> std::ops::Deref for SlotRef<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
            .as_ref()
            .expect("a SlotRef is made only for a full slot")
    }
}

impl<T> std::ops::Deref for SlotMut<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
            .as_ref()
            .expect("a SlotMut is made only for a full slot")
    }
}

impl<T> std::ops::DerefMut for SlotMut<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0
            .as_mut()
            .expect("a SlotMut is made only for a full slot")
    }
}

impl<T> ModuleCache<RwLock<Option<T>>> {
    /// Gives `world` a slot owned by the returned owner, holding `value`.
    pub fn own(&self, world: &World, value: Option<T>) -> SlotOwner<T> {
        let owner = Arc::new(RwLock::new(value));
        self.set(world, &owner);
        owner
    }

    /// The value, unless the slot is empty, taken, or has no owner. Like a borrow of the
    /// World, it excludes writers: reading a slot while a [`SlotMut`] of it is alive panics, as
    /// do writing, taking and putting while a [`SlotRef`] or [`SlotMut`] is alive.
    #[track_caller]
    pub fn read(&self, world: &World) -> Option<SlotRef<T>> {
        let guard = (self.get(world)?.try_read_arc()).expect(BUSY);
        guard.is_some().then(|| SlotRef(guard))
    }

    /// The value for writing, unless the slot is empty, taken, or has no owner.
    #[track_caller]
    pub fn write(&self, world: &World) -> Option<SlotMut<T>> {
        let guard = (self.get(world)?.try_write_arc()).expect(BUSY);
        guard.is_some().then(|| SlotMut(guard))
    }

    /// Takes the value out, leaving the slot empty until [`Slot::put`].
    #[track_caller]
    pub fn take(&self, world: &World) -> Option<T> {
        self.get(world)?.try_write().expect(BUSY).take()
    }

    /// Puts `value` in the slot; without an owner it is dropped and `false` returned.
    #[track_caller]
    pub fn put(&self, world: &World, value: T) -> bool {
        match self.get(world) {
            Some(slot) => {
                *slot.try_write().expect(BUSY) = Some(value);
                true
            }
            None => false,
        }
    }
}

const BUSY: &str = "a module cache is used while a guard of it that excludes this use is alive";

#[cfg(test)]
mod tests {
    #[test]
    #[should_panic(expected = "a module cache is used while")]
    fn reading_a_slot_being_written_panics() {
        static SLOT: super::Slot<u32> = super::Slot::new();
        let world = luna_ecs::World::new();
        let _owner = SLOT.own(&world, Some(1));
        let _w = SLOT.write(&world);
        SLOT.read(&world);
    }
}
