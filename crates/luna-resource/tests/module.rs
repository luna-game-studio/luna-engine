//! The `luna.resource` module: settings, the RAM cache it owns, the sweep helper and the
//! `resource.stats` capability.

use luna_app::App;
use luna_resource::{
    DEFAULT_IDLE_MS, DEFAULT_RAM_BUDGET_MB, DEFAULT_VRAM_BUDGET_MB, RESOURCE, ResourceModule,
    ResourceSettings, ram, ram_stats, settings, sweep,
};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app
}

#[test]
fn the_singleton_holds_the_default_policy() {
    let app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let settings = app.registry.get::<ResourceSettings>(singleton).unwrap();
    assert_eq!(
        *settings,
        ResourceSettings {
            ram_budget_mb: DEFAULT_RAM_BUDGET_MB,
            vram_budget_mb: DEFAULT_VRAM_BUDGET_MB,
            idle_ms: DEFAULT_IDLE_MS,
        }
    );
    assert_eq!(
        settings.ram_budget_bytes(),
        u64::from(DEFAULT_RAM_BUDGET_MB) << 20
    );
    assert_eq!(
        settings.vram_budget_bytes(),
        u64::from(DEFAULT_VRAM_BUDGET_MB) << 20
    );
}

#[test]
fn an_app_without_the_module_reads_the_defaults() {
    let app = App::new();
    assert_eq!(settings(&app.registry), ResourceSettings::default());
    assert!(ram(&app.registry).is_none());
    assert_eq!(ram_stats(&app.registry).entries, 0);
}

#[test]
fn the_module_owns_a_ram_cache_that_stores_and_pins_bytes() {
    let app = app();
    let cache = ram(&app.registry).unwrap();
    let r = cache.lock().unwrap().insert(7, vec![1, 2, 3, 4], 4, 0);
    assert_eq!(cache.lock().unwrap().get(r), Some(&vec![1, 2, 3, 4]));
    let cache = ram(&app.registry).unwrap();
    assert_eq!(cache.lock().unwrap().acquire(r, 0), Some(&vec![1, 2, 3, 4]));
    assert_eq!(ram_stats(&app.registry).pinned, 1);
}

#[test]
fn the_sweep_helper_applies_the_policy_before_evicting() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 1_000;
    let cache = ram(&app.registry).unwrap();
    let r = cache.lock().unwrap().insert(1, vec![0; 10], 10, 0);
    assert_eq!(sweep(&app.registry, 999), 0);
    assert_eq!(sweep(&app.registry, 1_000), 10);
    assert!(cache.lock().unwrap().get(r).is_none());
    assert_eq!(ram_stats(&app.registry).evicted_idle, 1);

    // Pinned bytes survive the sweep.
    let r = cache.lock().unwrap().insert(2, vec![0; 10], 10, 1_000);
    cache.lock().unwrap().acquire(r, 1_000);
    assert_eq!(sweep(&app.registry, 10_000), 0);
    assert_eq!(ram_stats(&app.registry).bytes, 10);
}

#[test]
fn a_shrunken_budget_is_obeyed_by_the_next_sweep() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let cache = ram(&app.registry).unwrap();
    cache.lock().unwrap().insert(1, vec![0; 10], 10, 0);
    cache.lock().unwrap().insert(2, vec![0; 10], 10, 0);
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .ram_budget_mb = 0;
    // 0 MiB turns the budget off.
    assert_eq!(sweep(&app.registry, 0), 0);
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .ram_budget_mb = 1;
    // A 1 MiB budget is far above 20 bytes: still nothing to do.
    assert_eq!(sweep(&app.registry, 0), 0);
    assert_eq!(ram_stats(&app.registry).entries, 2);
}

#[test]
fn resource_stats_reports_the_policy_and_the_ram_cache() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .ram_budget_mb = 64;
    let cache = ram(&app.registry).unwrap();
    let r = cache.lock().unwrap().insert(1, vec![0; 12], 12, 0);
    cache.lock().unwrap().acquire(r, 0);
    sweep(&app.registry, 0);
    let stats = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(stats["ram_budget_bytes"], 64 << 20);
    assert_eq!(
        stats["vram_budget_bytes"],
        u64::from(DEFAULT_VRAM_BUDGET_MB) << 20
    );
    assert_eq!(stats["idle_ms"], DEFAULT_IDLE_MS);
    assert_eq!(stats["ram"]["entries"], 1);
    assert_eq!(stats["ram"]["bytes"], 12);
    assert_eq!(stats["ram"]["pinned"], 1);
}

#[test]
fn the_capability_is_read_only_and_documented() {
    let app = app();
    let desc = app.capabilities().get("resource.stats").unwrap();
    assert_eq!(desc.effects, luna_app::Effects::ReadOnly);
    assert!(desc.idempotent);
    assert!(!desc.summary.is_empty());
    assert!(app.capabilities().get("resource.stats").is_some());
}

#[test]
fn unloading_the_module_forgets_the_cache() {
    let mut app = app();
    let cache = ram(&app.registry).unwrap();
    cache.lock().unwrap().insert(1, vec![0; 4], 4, 0);
    app.disable_module(RESOURCE).unwrap();
    assert!(ram(&app.registry).is_none());
    assert_eq!(cache.lock().unwrap().bytes(), 0);
}
