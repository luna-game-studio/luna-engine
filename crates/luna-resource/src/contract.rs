//! The data contract of `luna.resource`: the policy component, the engine's one VRAM cache, the
//! clock both are read on, and the `luna.resources.v1` table's inputs and outputs. The running
//! module is in `module.rs`.
//!
//! Runtime resources — the GPU forms the engine derives from assets — are accounted in one
//! [`VramCache`] per Registry, whatever module holds them: an entry is a key that carries its
//! consumer, the bytes it holds, its pins and its last use. The consumer keeps its GPU objects
//! itself, because only it can free them; a sweep evicts the least recently used unpinned entries
//! of every consumer alike and keeps them for their consumer to take and free.

use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use luna_ecs::{Registry, Symbol, component};
use luna_platform::Instant;

use crate::cache::{Evicted, ResourceCache, ResourceRef};

/// Name of the resource module.
pub const RESOURCE: &str = "luna.resource";

// shortcut: the budget is a placeholder no measurement stands behind; set it from a scene that
// crosses it once one exists.
/// Default VRAM budget in MiB (512 MiB).
pub const DEFAULT_VRAM_BUDGET_MB: u32 = 512;
/// Default idle eviction time in milliseconds (10 s).
pub const DEFAULT_IDLE_MS: u32 = 10_000;

component! {
    /// Budget and idle time of the engine's VRAM cache, on the `luna.resource` singleton: MiB
    /// the entries of every consumer may hold together (0 for no limit), and how long an unused
    /// entry stays in milliseconds (0 for no idle eviction).
    pub struct ResourceSettings {
        pub vram_budget_mb: u32,
        #[unit(ms)]
        pub idle_ms: u32,
    }
}

impl Default for ResourceSettings {
    fn default() -> Self {
        ResourceSettings {
            vram_budget_mb: DEFAULT_VRAM_BUDGET_MB,
            idle_ms: DEFAULT_IDLE_MS,
        }
    }
}

impl ResourceSettings {
    /// `vram_budget_mb` in bytes, 0 for no limit.
    pub fn vram_budget_bytes(&self) -> u64 {
        u64::from(self.vram_budget_mb) << 20
    }
}

/// The key of a VRAM cache entry: the symbol of its consumer's name and a number that consumer
/// defines. Two consumers that use the same number hold two entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceKey {
    pub consumer: Symbol,
    pub id: u64,
}

/// The engine's VRAM cache: what every consumer holds on the GPU, as keys and bytes, under one
/// budget and one LRU order. It holds no GPU object: a sweep keeps what it evicts until the
/// entry's consumer takes it with [`VramCache::take_evicted`] and frees what it held.
///
/// Read it through [`ResourceCache`]'s shared methods; it changes only through its own, so no
/// sweep loses another consumer's evictions.
pub struct VramCache {
    cache: ResourceCache<ResourceKey, ()>,
    evicted: Vec<Evicted<ResourceKey, ()>>,
}

impl Default for VramCache {
    fn default() -> Self {
        let s = ResourceSettings::default();
        VramCache {
            cache: ResourceCache::new(s.vram_budget_bytes(), u64::from(s.idle_ms)),
            evicted: Vec::new(),
        }
    }
}

impl Deref for VramCache {
    type Target = ResourceCache<ResourceKey, ()>;
    fn deref(&self) -> &Self::Target {
        &self.cache
    }
}

impl VramCache {
    /// Accounts `bytes` for `key`, used at `now`; a live entry keeps its reference and pins.
    pub fn insert(&mut self, key: ResourceKey, bytes: u64, now: u64) -> ResourceRef {
        self.cache.insert(key, (), bytes, now)
    }

    /// The live entry for `key`.
    pub fn find(&mut self, key: &ResourceKey) -> Option<ResourceRef> {
        self.cache.find(key)
    }

    /// Pins `r` and marks it used at `now`.
    pub fn acquire(&mut self, r: ResourceRef, now: u64) -> bool {
        self.cache.acquire(r, now).is_some()
    }

    /// Drops one pin of `r`; the last marks it used at `now`.
    pub fn release(&mut self, r: ResourceRef, now: u64) -> bool {
        self.cache.release(r, now)
    }

    /// Marks `r` used at `now`.
    pub fn touch(&mut self, r: ResourceRef, now: u64) -> bool {
        self.cache.touch(r, now)
    }

    /// Removes the entry for `key`, which its consumer freed.
    pub fn remove_key(&mut self, key: &ResourceKey) -> Option<ResourceRef> {
        self.cache.remove_key(key).map(|(r, ())| r)
    }

    pub fn set_policy(&mut self, budget_bytes: u64, idle_ms: u64) {
        self.cache.set_policy(budget_bytes, idle_ms);
    }

    /// Evicts idle entries, then the least recently used unpinned ones of any consumer while
    /// over budget, and keeps them for their consumers. Returns the bytes evicted.
    pub fn sweep(&mut self, now: u64) -> u64 {
        let evicted = self.cache.sweep(now);
        let bytes = evicted.iter().map(|e| e.bytes).sum();
        self.evicted.extend(evicted);
        bytes
    }

    /// Sweeps when [`ResourceCache::sweep_due`] says so. Returns the bytes evicted.
    pub fn sweep_when_due(&mut self, now: u64) -> u64 {
        match self.cache.sweep_due(now) {
            true => self.sweep(now),
            false => 0,
        }
    }

    /// The entries of `consumer` sweeps evicted since it last took them, oldest first, for it
    /// to free what each held.
    pub fn take_evicted(&mut self, consumer: Symbol) -> Vec<Evicted<ResourceKey, ()>> {
        let (mine, others) = std::mem::take(&mut self.evicted)
            .into_iter()
            .partition(|e| e.key.consumer == consumer);
        self.evicted = others;
        mine
    }

    /// The next entry of `consumer` a sweep evicted, taken.
    pub fn take_one_evicted(&mut self, consumer: Symbol) -> Option<ResourceKey> {
        let at = self
            .evicted
            .iter()
            .position(|e| e.key.consumer == consumer)?;
        Some(self.evicted.remove(at).key)
    }

    /// The entries and bytes `consumer` holds.
    pub fn usage(&self, consumer: Symbol) -> (u64, u64) {
        (self.cache.iter())
            .filter(|(_, k, ..)| k.consumer == consumer)
            .fold((0, 0), |(n, b), (.., bytes)| (n + 1, b + bytes))
    }
}

static VRAM: luna_app::ModuleCache<Mutex<VramCache>> = luna_app::ModuleCache::new();

/// The VRAM cache of `registry`, made on the first call. Every consumer keeps the `Arc` it is
/// given for as long as it holds entries, so the renderer and the module share one cache in
/// whatever order they load, with the module's policy or without the module.
pub fn vram(registry: &Registry) -> Arc<Mutex<VramCache>> {
    if let Some(cache) = VRAM.get(registry) {
        return cache;
    }
    let cache = Arc::new(Mutex::new(VramCache::default()));
    VRAM.set(registry, &cache);
    cache
}

/// The resource policy of `registry`: its settings when `luna.resource` is loaded, the defaults
/// otherwise, so a consumer can read it without depending on the module being enabled. Without
/// the module the cache still evicts, on the defaults, and nothing can change them.
pub fn settings(registry: &Registry) -> ResourceSettings {
    registry
        .find_singleton(RESOURCE)
        .and_then(|e| registry.get::<ResourceSettings>(e).copied())
        .unwrap_or_default()
}

/// How far each Registry's clock was moved ahead, while `luna.resource` is loaded there.
pub(crate) static CLOCKS: luna_app::ModuleCache<AtomicU64> = luna_app::ModuleCache::new();

/// Milliseconds on the clock of `registry`'s resource cache. Whoever stamps an entry and
/// whoever sweeps it read this one clock, so they agree on how long the entry has been idle
/// whenever each of them started.
pub fn now_ms(registry: &Registry) -> u64 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    let ahead = CLOCKS
        .get(registry)
        .map_or(0, |ahead| ahead.load(Ordering::Relaxed));
    STARTED.get_or_init(Instant::now).elapsed().as_millis() as u64 + ahead
}

/// Moves the clock of `registry`'s resource cache `ms` ahead, so a test passes an idle time or
/// a sweep interval without waiting, and without moving any other Registry's clock. Does
/// nothing while `luna.resource` is not loaded there.
pub fn advance_clock(registry: &Registry, ms: u64) {
    if let Some(ahead) = CLOCKS.get(registry) {
        ahead.fetch_add(ms, Ordering::Relaxed);
    }
}

component! {
    /// Input of `luna.resources.v1` `register`: an entry of the consumer named by symbol
    /// `consumer`, its number `id` and the bytes it holds.
    #[derive(Default)]
    pub struct ResourceEntry { pub id: u64, pub bytes: u64, pub consumer: u32 }
}

component! {
    /// Input of `luna.resources.v1` `touch` and `remove`, output of `evicted`: entry `id` of the
    /// consumer named by symbol `consumer`.
    #[derive(Default)]
    pub struct ResourceId { pub id: u64, pub consumer: u32 }
}

component! {
    /// Input of `luna.resources.v1` `evicted` and `usage`: the symbol of a consumer's name.
    #[derive(Default)]
    pub struct ResourceConsumer { pub consumer: u32 }
}

component! {
    /// Output of `luna.resources.v1` `usage`: the VRAM budget (0 for none), the bytes every
    /// consumer's entries hold and the bytes the asking consumer's hold.
    #[derive(Default)]
    pub struct ResourceUsage { pub budget_bytes: u64, pub bytes: u64, pub consumer_bytes: u64 }
}

component! {
    /// The output of entries that return nothing.
    #[derive(Default)]
    pub struct ResourceNone {}
}

luna_app::api! {
    /// Typed calls into `luna.resources.v1`.
    pub mod resources_api = "luna.resources.v1", minor 0 {
        0 => #[since(0)] #[thread(any)] #[status(OK, INVALID)]
            fn register(ResourceEntry) -> ResourceNone;
        1 => #[since(0)] #[thread(any)] #[status(OK, NOT_FOUND, INVALID)]
            fn touch(ResourceId) -> ResourceNone;
        2 => #[since(0)] #[thread(any)] #[status(OK, NOT_FOUND, INVALID)]
            fn remove(ResourceId) -> ResourceNone;
        3 => #[since(0)] #[thread(any)] #[status(OK, NOT_FOUND, INVALID)]
            fn evicted(ResourceConsumer) -> ResourceId;
        4 => #[since(0)] #[thread(any)] #[status(OK, INVALID)]
            fn usage(ResourceConsumer) -> ResourceUsage;
    }
}
