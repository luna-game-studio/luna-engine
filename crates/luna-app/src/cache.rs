//! Module caches found from the World they serve.

use std::sync::{Arc, Mutex, Weak};

use luna_ecs::World;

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
    slots: Mutex<Vec<(u64, Weak<T>)>>,
}

impl<T: ?Sized> ModuleCache<T> {
    pub const fn new() -> Self {
        ModuleCache {
            slots: Mutex::new(Vec::new()),
        }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, Vec<(u64, Weak<T>)>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes `cache` the one of `world`, replacing any other.
    pub fn set(&self, world: &World, cache: &Arc<T>) {
        let mut slots = self.slots();
        slots.retain(|(id, w)| *id != world.id() && w.strong_count() > 0);
        slots.push((world.id(), Arc::downgrade(cache)));
    }

    /// The cache of `world`, while its owner keeps it.
    pub fn get(&self, world: &World) -> Option<Arc<T>> {
        let slots = self.slots();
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
