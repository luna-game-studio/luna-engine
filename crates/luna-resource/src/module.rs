//! The running `luna.resource` module: its settings registration, the sweep of the VRAM cache,
//! the `luna.resources.v1` table and the `resource.stats` capability.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::{Registry, Stage, Symbol};
use serde_json::json;

use crate::contract::{
    CLOCKS, RESOURCE, ResourceConsumer, ResourceEntry, ResourceId, ResourceKey, ResourceNone,
    ResourceSettings, ResourceUsage, VramCache, now_ms, resources_api, settings, vram,
};

/// Sets the VRAM cache's policy from `registry`'s settings and sweeps it when its interval or
/// its budget says a sweep is due.
fn sweep_vram(registry: &Registry, cache: &Mutex<VramCache>) {
    let settings = settings(registry);
    let now = now_ms(registry);
    let mut cache = cache.lock().unwrap();
    // Set first: the idle time decides how often the cache is swept.
    cache.set_policy(settings.vram_budget_bytes(), u64::from(settings.idle_ms));
    let bytes = cache.sweep_when_due(now);
    if bytes > 0 {
        log::debug!("luna.resource: swept {bytes} bytes from the VRAM cache");
    }
}

fn stats(app: &App) -> Result<serde_json::Value, CapError> {
    let settings = settings(&app.registry);
    let cache = vram(&app.registry);
    let cache = cache.lock().unwrap();
    let s = cache.stats();
    let mut consumers = serde_json::Map::new();
    for (_, key, ..) in cache.iter() {
        let name = app.registry.symbol_name(key.consumer).unwrap_or("?");
        if !consumers.contains_key(name) {
            let (entries, bytes) = cache.usage(key.consumer);
            consumers.insert(name.into(), json!({ "entries": entries, "bytes": bytes }));
        }
    }
    Ok(json!({
        "vram_budget_bytes": settings.vram_budget_bytes(),
        "idle_ms": settings.idle_ms,
        "vram": {
            "entries": s.entries,
            "bytes": s.bytes,
            "pinned": s.pinned,
            "inserted": s.inserted,
            "evicted": s.evicted,
            "evicted_idle": s.evicted_idle,
            "evicted_budget": s.evicted_budget,
            "evicted_bytes": s.evicted_bytes,
            "consumers": consumers,
        },
    }))
}

/// What the module remembers across a Registry: how far its clock was moved ahead. Its sweep
/// and its table hold the Registry's VRAM cache while it is loaded.
#[derive(Default)]
pub struct ResourceModule {
    clock: Arc<AtomicU64>,
}

/// Serves `luna.resources.v1` from the VRAM cache of the calling Registry.
fn resources_entry(cache: &Mutex<VramCache>, call: &mut ApiCall) -> i32 {
    let registry = call.registry.read();
    let now = now_ms(registry);
    let key = |id, consumer| ResourceKey {
        consumer: Symbol(consumer),
        id,
    };
    match call.entry {
        0 => {
            let Ok(e) = call.input::<ResourceEntry>() else {
                return status::INVALID;
            };
            let policy = settings(registry);
            let mut cache = cache.lock().unwrap();
            cache.set_policy(policy.vram_budget_bytes(), u64::from(policy.idle_ms));
            cache.insert(key(e.id, e.consumer), e.bytes, now);
            // An entry that crosses the budget evicts the least recently used ones now.
            cache.sweep_when_due(now);
            drop(cache);
            call.output(&ResourceNone {})
        }
        1 | 2 => {
            let Ok(e) = call.input::<ResourceId>() else {
                return status::INVALID;
            };
            let mut cache = cache.lock().unwrap();
            let k = key(e.id, e.consumer);
            let found = match call.entry {
                1 => cache.find(&k).is_some_and(|r| cache.touch(r, now)),
                _ => cache.remove_key(&k).is_some(),
            };
            drop(cache);
            match found {
                true => call.output(&ResourceNone {}),
                false => status::NOT_FOUND,
            }
        }
        3 => {
            let Ok(c) = call.input::<ResourceConsumer>() else {
                return status::INVALID;
            };
            let taken = cache.lock().unwrap().take_one_evicted(Symbol(c.consumer));
            match taken {
                Some(k) => call.output(&ResourceId {
                    id: k.id,
                    consumer: c.consumer,
                }),
                None => status::NOT_FOUND,
            }
        }
        4 => {
            let Ok(c) = call.input::<ResourceConsumer>() else {
                return status::INVALID;
            };
            let budget_bytes = settings(registry).vram_budget_bytes();
            let cache = cache.lock().unwrap();
            let usage = ResourceUsage {
                budget_bytes,
                bytes: cache.bytes(),
                consumer_bytes: cache.usage(Symbol(c.consumer)).1,
            };
            drop(cache);
            call.output(&usage)
        }
        _ => status::NOT_FOUND,
    }
}

impl Module for ResourceModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RESOURCE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-resource/docs")
            .contract_components(&["ResourceSettings"])
            .provides_api(resources_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-resource/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let singleton = ctx.singleton();
        let registry = ctx.registry();
        registry.register::<ResourceSettings>();
        if registry.get::<ResourceSettings>(singleton).is_none() {
            registry.insert(singleton, (ResourceSettings::default(),));
        }
        let cache = vram(registry);
        CLOCKS.set(registry, &self.clock);
        let swept = cache.clone();
        ctx.add_system(Stage::Last, "luna.resource.sweep", move |registry| {
            sweep_vram(registry, &swept);
        });
        ctx.provide_api(include_str!("../api/luna.resources.v1.luna"), move |call| {
            resources_entry(&cache, call)
        })?;
        ctx.capability(
            CapabilityDesc {
                idempotent: true,
                examples: vec![Example::new(
                    json!({}),
                    "The policy and the VRAM cache's counters",
                )],
                keywords: vec![
                    "resource".into(),
                    "cache".into(),
                    "memory".into(),
                    "vram".into(),
                    "eviction".into(),
                ],
                title: "Resource cache statistics".into(),
                summary: "The resource policy and the VRAM cache's entries, bytes, pins and \
                    evictions, of all consumers and of each."
                    .into(),
                description: "The VRAM cache accounts what every consumer holds on the GPU \
                    under one budget: the renderer's material textures \
                    (`luna-renderer.textures`) and grading tables \
                    (`luna-renderer.grading_luts`), the UI's textures (`luna-ui.textures`) and \
                    whatever scripts and native modules register through \
                    `luna.resources.v1`. `vram.consumers` gives each consumer's entries and \
                    bytes. The renderer's uploads, reloads and its own evictions are in \
                    `render.stats`. The policy is `luna-resource::ResourceSettings` on the \
                    `luna.resource` singleton; change it with `luna.registry.set` in \
                    `script.eval`. A budget of 0 and an idle time of 0 each disable that limit. \
                    Returns `vram_budget_bytes` and `idle_ms` from \
                    `luna-resource::ResourceSettings`, and `vram` with the cache's `entries`, \
                    `bytes`, `pinned`, `inserted`, `evicted`, `evicted_idle`, `evicted_budget` \
                    and `evicted_bytes`, and `consumers`: each consumer's name with its \
                    `entries` and `bytes`. Never waits for the GPU and never sweeps."
                    .into(),
                ..CapabilityDesc::new("resource.stats", Effects::ReadOnly)
            },
            |app, _| stats(app),
        )?;
        Ok(())
    }

    fn unload(&mut self, registry: &mut Registry) {
        // The VRAM cache stays with the consumers that hold entries in it.
        CLOCKS.clear(registry);
    }
}
