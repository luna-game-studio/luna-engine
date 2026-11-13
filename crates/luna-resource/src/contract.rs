//! The data contract of `luna.resource`: the policy component, the shared RAM cache and the
//! functions that read and sweep it. The running module is in `module.rs`.
//!
//! Runtime resources — the RAM and GPU forms the engine derives from assets — are held in
//! [`ResourceCache`]es. This module carries the policy as Registry data ([`ResourceSettings`] on
//! its singleton), owns the shared RAM cache reachable with [`ram`], and sweeps it for idle
//! entries. The renderer owns its VRAM cache because only it can free GPU objects, and reads the
//! same settings.

use std::sync::{Arc, Mutex, OnceLock};

use luna_ecs::{Registry, component};
use luna_platform::Instant;

pub use crate::cache::CacheStats;
use crate::cache::ResourceCache;

/// Name of the resource module.
pub const RESOURCE: &str = "luna.resource";

/// Default RAM budget in MiB (256 MiB).
pub const DEFAULT_RAM_BUDGET_MB: u32 = 256;
/// Default VRAM budget in MiB (512 MiB).
pub const DEFAULT_VRAM_BUDGET_MB: u32 = 512;
/// Default idle eviction time in milliseconds (10 s).
pub const DEFAULT_IDLE_MS: u32 = 10_000;

/// The module's RAM cache: opaque bytes keyed by a number the consumer defines.
pub type RamCache = ResourceCache<u64, Vec<u8>>;

component! {
    /// Budgets and idle time of the engine's resource caches, on the `luna.resource` singleton:
    /// MiB the RAM cache may hold (0 for no limit), MiB the VRAM cache may hold (0 for no limit),
    /// and how long an unused entry stays in milliseconds (0 for no idle eviction). The renderer
    /// reads the same values for its VRAM cache.
    pub struct ResourceSettings {
        pub ram_budget_mb: u32,
        pub vram_budget_mb: u32,
        #[unit(ms)]
        pub idle_ms: u32,
    }
}

impl Default for ResourceSettings {
    fn default() -> Self {
        ResourceSettings {
            ram_budget_mb: DEFAULT_RAM_BUDGET_MB,
            vram_budget_mb: DEFAULT_VRAM_BUDGET_MB,
            idle_ms: DEFAULT_IDLE_MS,
        }
    }
}

impl ResourceSettings {
    /// `ram_budget_mb` in bytes, 0 for no limit.
    pub fn ram_budget_bytes(&self) -> u64 {
        u64::from(self.ram_budget_mb) << 20
    }

    /// `vram_budget_mb` in bytes, 0 for no limit.
    pub fn vram_budget_bytes(&self) -> u64 {
        u64::from(self.vram_budget_mb) << 20
    }
}

pub(crate) static CACHES: luna_app::ModuleCache<Mutex<RamCache>> = luna_app::ModuleCache::new();

/// The RAM cache of `registry`, while `luna.resource` is loaded there.
pub fn ram(registry: &Registry) -> Option<Arc<Mutex<RamCache>>> {
    CACHES.get(registry)
}

/// The resource policy of `registry`: its settings when `luna.resource` is loaded, the defaults
/// otherwise, so a consumer can read it without depending on the module being enabled.
pub fn settings(registry: &Registry) -> ResourceSettings {
    registry
        .find_singleton(RESOURCE)
        .and_then(|e| registry.get::<ResourceSettings>(e).copied())
        .unwrap_or_default()
}

/// Milliseconds on the clock of the engine's resource caches. Whoever stamps an entry and
/// whoever sweeps it read this one clock, so they agree on how long the entry has been idle
/// whenever each of them started.
pub fn now_ms() -> u64 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    STARTED.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// The RAM cache's statistics for `registry`, zeroed when the module is not loaded.
pub fn ram_stats(registry: &Registry) -> CacheStats {
    ram(registry)
        .map(|c| c.lock().unwrap().stats())
        .unwrap_or_default()
}

/// Evicts from the module's RAM cache by its policy, now: the caller decides when. The module's
/// own sweep system asks the cache whether its interval has passed; a consumer that wants the
/// bytes back sooner sweeps here, with `now_ms` read from [`now_ms`]. Owners of evicted bytes
/// free them; the module's entries are plain bytes, so it only reports them. Never evicts a
/// pinned entry.
pub fn sweep(registry: &Registry, now_ms: u64) -> u64 {
    let Some(cache) = ram(registry) else {
        return 0;
    };
    let settings = settings(registry);
    let mut cache = cache.lock().unwrap();
    cache.set_policy(settings.ram_budget_bytes(), u64::from(settings.idle_ms));
    let evicted = cache.sweep(now_ms);
    let bytes: u64 = evicted.iter().map(|e| e.bytes).sum();
    if !evicted.is_empty() {
        log::debug!("luna.resource: swept {} bytes from the RAM cache", bytes);
    }
    bytes
}
