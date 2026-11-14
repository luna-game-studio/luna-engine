//! Runtime resource caches: references with generations, byte budgets, LRU order and idle
//! eviction, the engine's one VRAM cache, and the `luna.resource` module that owns its policy.
//!
//! An **asset** is authored data, an entity with components and blobs. A **resource**
//! is a runtime form derived from it: a GPU texture, a decoded frame. Consumers hold
//! a [`ResourceRef`], never the resource; a cache evicts entries that are not pinned, by budget
//! and by idle time, and hands them back to their owner to free.

mod cache;
pub use cache::{CacheStats, EvictReason, Evicted, ResourceCache, ResourceRef};

mod contract;
pub use contract::{
    DEFAULT_IDLE_MS, DEFAULT_VRAM_BUDGET_MB, RESOURCE, ResourceConsumer, ResourceEntry, ResourceId,
    ResourceKey, ResourceNone, ResourceSettings, ResourceUsage, VramCache, advance_clock, now_ms,
    resources_api, settings, vram,
};

#[cfg(feature = "module")]
mod module;
#[cfg(feature = "module")]
pub use module::ResourceModule;
