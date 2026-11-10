//! The running `luna.resource` module: its settings registration, the shared RAM cache, its
//! sweep system and the `resource.stats` capability.

use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::{Registry, Stage};
use luna_platform::Instant;
use serde_json::json;

use crate::contract::{CACHES, RESOURCE, RamCache, ResourceSettings, ram_stats, settings};

fn stats(app: &App) -> Result<serde_json::Value, CapError> {
    let settings = settings(&app.registry);
    let stats = ram_stats(&app.registry);
    Ok(json!({
        "ram_budget_bytes": settings.ram_budget_bytes(),
        "vram_budget_bytes": settings.vram_budget_bytes(),
        "idle_ms": settings.idle_ms,
        "ram": {
            "entries": stats.entries,
            "bytes": stats.bytes,
            "pinned": stats.pinned,
            "hits": stats.hits,
            "misses": stats.misses,
            "inserted": stats.inserted,
            "evicted": stats.evicted,
            "evicted_idle": stats.evicted_idle,
            "evicted_budget": stats.evicted_budget,
            "evicted_bytes": stats.evicted_bytes,
        },
    }))
}

/// What the module remembers across a Registry: its RAM cache, the clock its sweep measures
/// from, and when it last swept.
pub struct ResourceModule {
    cache: Arc<Mutex<RamCache>>,
    started: Instant,
    swept: Arc<Mutex<u64>>,
}

impl Default for ResourceModule {
    fn default() -> Self {
        let settings = ResourceSettings::default();
        ResourceModule {
            cache: Arc::new(Mutex::new(RamCache::new(
                settings.ram_budget_bytes(),
                u64::from(settings.idle_ms),
            ))),
            started: Instant::now(),
            swept: Arc::new(Mutex::new(0)),
        }
    }
}

impl ResourceModule {
    /// The module's RAM cache, reachable by the module's system and by [`ram`] for the Registry
    /// it is loaded in.
    pub fn cache(&self) -> Arc<Mutex<RamCache>> {
        self.cache.clone()
    }
}

impl Module for ResourceModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RESOURCE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-resource/docs")
            .contract_components(&["ResourceSettings"])
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-resource/docs/resources.luna",
            include_str!("../docs/resources.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let singleton = ctx.singleton();
        let registry = ctx.registry();
        registry.register::<ResourceSettings>();
        if registry.get::<ResourceSettings>(singleton).is_none() {
            registry.insert(singleton, (ResourceSettings::default(),));
        }
        let policy = *registry
            .get::<ResourceSettings>(singleton)
            .expect("the settings were just set");
        {
            let mut cache = self.cache.lock().unwrap();
            cache.set_policy(policy.ram_budget_bytes(), u64::from(policy.idle_ms));
            // A Registry that loads the module again starts with an empty cache rather than with
            // bytes another Registry's consumers left behind.
            for (_, bytes) in cache.clear() {
                drop(bytes);
            }
        }
        CACHES.set(registry, &self.cache);
        let cache = self.cache.clone();
        let started = self.started;
        let swept = self.swept.clone();
        ctx.add_system(Stage::Last, "luna.resource.sweep", move |registry| {
            let settings = settings(registry);
            // Budget pressure is checked every pass so a shrunken budget is obeyed at once;
            // idle eviction only once per half idle time.
            let interval = if settings.idle_ms > 0 {
                (u64::from(settings.idle_ms) / 2).max(100)
            } else {
                1_000
            };
            let now = started.elapsed().as_millis() as u64;
            let over = settings.ram_budget_bytes() > 0
                && cache.lock().unwrap().bytes() > settings.ram_budget_bytes();
            let mut swept = swept.lock().unwrap();
            if !over && now.saturating_sub(*swept) < interval {
                return;
            }
            *swept = now;
            drop(swept);
            let mut cache = cache.lock().unwrap();
            cache.set_policy(settings.ram_budget_bytes(), u64::from(settings.idle_ms));
            let evicted = cache.sweep(now);
            if !evicted.is_empty() {
                let bytes: u64 = evicted.iter().map(|e| e.bytes).sum();
                log::debug!("luna.resource: swept {bytes} bytes from the RAM cache");
            }
        });
        ctx.capability(
            CapabilityDesc {
                idempotent: true,
                examples: vec![Example::new(
                    json!({}),
                    "The policy and the RAM cache's counters",
                )],
                keywords: vec![
                    "resource".into(),
                    "cache".into(),
                    "memory".into(),
                    "vram".into(),
                    "ram".into(),
                    "eviction".into(),
                    "资源".into(),
                ],
                title: "Resource cache statistics".into(),
                summary:
                    "The resource policy and the RAM cache's entries, bytes, pins and evictions."
                        .into(),
                description: "The renderer's VRAM texture residency and eviction counters are in \
                    `render.stats` (texture_bytes, texture_uploads, texture_evicted, \
                    texture_over_budget) because only the renderer can free GPU objects; this \
                    reports the policy and the RAM cache `luna.resource` owns. The policy is \
                    `luna-resource::ResourceSettings` on the `luna.resource` singleton; change it \
                    with `luna.registry.set` in `script.eval`. A budget of 0 and an idle time of 0 \
                    each disable that limit."
                    .into(),
                ..CapabilityDesc::new("resource.stats", Effects::ReadOnly)
            },
            |app, _| stats(app),
        )?;
        Ok(())
    }

    fn unload(&mut self, registry: &mut Registry) {
        CACHES.clear(registry);
        // The module's bytes are its own; a Registry that disables it does not keep them.
        self.cache.lock().unwrap().clear();
    }
}
