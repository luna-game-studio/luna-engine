//! Runtime resource caches: references with generations, RAM and VRAM byte budgets, LRU order
//! and idle eviction, and the `luna.resource` module that owns the policy and the RAM cache.
//!
//! An **asset** is authored data, an entity with components and blobs. A **resource**
//! is a runtime form derived from it: a mip chain, a GPU texture, parsed geometry. Consumers hold
//! a [`ResourceRef`], never the resource; a cache evicts entries that are not pinned, by budget
//! and by idle time, and hands them back to their owner to free.

mod cache;
pub use cache::{CacheStats, EvictReason, Evicted, ResourceCache, ResourceRef};

mod contract;
pub use contract::{
    DEFAULT_IDLE_MS, DEFAULT_RAM_BUDGET_MB, DEFAULT_VRAM_BUDGET_MB, RESOURCE, RamCache, RamKey,
    ResourceSettings, advance_clock, now_ms, ram, ram_stats, settings, sweep,
};

#[cfg(feature = "module")]
mod module;
#[cfg(feature = "module")]
pub use module::ResourceModule;
