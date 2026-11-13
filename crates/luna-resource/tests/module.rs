//! The `luna.resource` module: settings, the RAM cache it owns, the sweep helper and the
//! `resource.stats` capability.

use luna_app::App;
use luna_resource::{
    DEFAULT_IDLE_MS, DEFAULT_RAM_BUDGET_MB, DEFAULT_VRAM_BUDGET_MB, RESOURCE, ResourceModule,
    ResourceSettings, advance_clock, now_ms, ram, ram_stats, settings, sweep,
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
    let r = cache
        .lock()
        .unwrap()
        .insert(("test", 7), vec![1, 2, 3, 4], 4, 0);
    assert_eq!(cache.lock().unwrap().get(r), Some(&vec![1, 2, 3, 4]));
    let cache = ram(&app.registry).unwrap();
    assert_eq!(cache.lock().unwrap().acquire(r, 0), Some(&vec![1, 2, 3, 4]));
    assert_eq!(ram_stats(&app.registry).pinned, 1);
}

#[test]
fn two_consumers_that_use_the_same_number_hold_two_entries() {
    let app = app();
    let cache = ram(&app.registry).unwrap();
    let mut cache = cache.lock().unwrap();
    let chain = cache.insert(("renderer.mip_chains", 7), vec![1], 1, 0);
    let frame = cache.insert(("video.frames", 7), vec![2, 2], 2, 0);
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.get(chain), Some(&vec![1]));
    assert_eq!(cache.get(frame), Some(&vec![2, 2]));
    cache.remove_key(&("video.frames", 7));
    assert_eq!(
        cache.get(chain),
        Some(&vec![1]),
        "the other consumer's entry stays"
    );
}

#[test]
fn the_sweep_helper_applies_the_policy_before_evicting() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    // An hour, so the time the test itself takes cannot pass it.
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 3_600_000;
    let cache = ram(&app.registry).unwrap();
    let now = now_ms(&app.registry);
    let r = cache
        .lock()
        .unwrap()
        .insert(("test", 1), vec![0; 10], 10, now);
    assert_eq!(sweep(&app.registry), 0, "used less than an hour ago");
    advance_clock(&app.registry, 3_600_000);
    assert_eq!(sweep(&app.registry), 10);
    assert!(cache.lock().unwrap().get(r).is_none());
    assert_eq!(ram_stats(&app.registry).evicted_idle, 1);

    // Pinned bytes survive the sweep.
    let now = now_ms(&app.registry);
    let r = cache
        .lock()
        .unwrap()
        .insert(("test", 2), vec![0; 10], 10, now);
    cache.lock().unwrap().acquire(r, now);
    advance_clock(&app.registry, 3_600_000);
    assert_eq!(sweep(&app.registry), 0);
    assert_eq!(ram_stats(&app.registry).bytes, 10);
}

#[test]
fn moving_one_registrys_clock_ahead_leaves_the_others_alone() {
    let (a, b) = (app(), app());
    let (before_a, before_b) = (now_ms(&a.registry), now_ms(&b.registry));
    advance_clock(&a.registry, 3_600_000);
    assert!(now_ms(&a.registry) >= before_a + 3_600_000);
    assert!(now_ms(&b.registry) < before_b + 3_600_000);

    // Without the module there is no clock to move: the Registry reads the process's.
    let bare = App::new();
    advance_clock(&bare.registry, 3_600_000);
    assert!(now_ms(&bare.registry) < before_b + 3_600_000);
}

#[test]
fn a_shrunken_budget_is_obeyed_by_the_next_sweep() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let cache = ram(&app.registry).unwrap();
    // Three entries that account for 600 KiB each, used at 0, 1 and 2 ms.
    const ENTRY: u64 = 600 << 10;
    for key in 1..=3 {
        cache
            .lock()
            .unwrap()
            .insert(("test", key), Vec::new(), ENTRY, key - 1);
    }
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .ram_budget_mb = 0;
    // 0 MiB turns the budget off.
    assert_eq!(sweep(&app.registry), 0);
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .ram_budget_mb = 1;
    // 1 MiB holds one of them: the two used longest ago go.
    assert_eq!(sweep(&app.registry), 2 * ENTRY);
    assert_eq!(ram_stats(&app.registry).evicted_budget, 2);
    let mut cache = cache.lock().unwrap();
    assert_eq!(
        [1, 2, 3].map(|key| cache.find(&("test", key)).is_some()),
        [false, false, true]
    );
}

#[test]
fn the_periodic_sweep_evicts_once_its_interval_has_passed_on_the_registrys_clock() {
    let mut app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    // Swept every half hour: the time the test itself takes cannot pass it.
    app.registry
        .get_mut::<ResourceSettings>(singleton)
        .unwrap()
        .idle_ms = 3_600_000;
    // The first frame sweeps an empty cache.
    app.update();
    let cache = ram(&app.registry).unwrap();
    let now = now_ms(&app.registry);
    cache
        .lock()
        .unwrap()
        .insert(("test", 1), vec![0; 10], 10, now);
    advance_clock(&app.registry, 3_600_000);
    app.update();
    assert_eq!(ram_stats(&app.registry).evicted_idle, 1);
    // Idle again at once, but the next sweep is half an hour away.
    cache
        .lock()
        .unwrap()
        .insert(("test", 2), vec![0; 10], 10, 0);
    app.update();
    assert_eq!(ram_stats(&app.registry).evicted_idle, 1);
    advance_clock(&app.registry, 1_800_000);
    app.update();
    assert_eq!(ram_stats(&app.registry).evicted_idle, 2);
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
    let r = cache
        .lock()
        .unwrap()
        .insert(("test", 1), vec![0; 12], 12, 0);
    cache.lock().unwrap().acquire(r, 0);
    sweep(&app.registry);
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
    cache.lock().unwrap().insert(("test", 1), vec![0; 4], 4, 0);
    app.disable_module(RESOURCE).unwrap();
    assert!(ram(&app.registry).is_none());
    assert_eq!(cache.lock().unwrap().bytes(), 0);
}
