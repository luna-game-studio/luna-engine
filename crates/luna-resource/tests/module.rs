//! The `luna.resource` module: settings, the VRAM cache every consumer shares, its sweep, the
//! `luna.resources.v1` table and the `resource.stats` capability.

use luna_abi::status::NOT_FOUND;
use luna_app::App;
use luna_resource::{
    DEFAULT_IDLE_MS, DEFAULT_VRAM_BUDGET_MB, RESOURCE, ResourceConsumer, ResourceEntry, ResourceId,
    ResourceKey, ResourceModule, ResourceSettings, advance_clock, now_ms, resources_api, settings,
    vram,
};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app
}

fn policy(app: &mut App) -> &mut ResourceSettings {
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    app.registry.get_mut::<ResourceSettings>(singleton).unwrap()
}

#[test]
fn the_singleton_holds_the_default_policy() {
    let app = app();
    let singleton = app.registry.find_singleton(RESOURCE).unwrap();
    let settings = app.registry.get::<ResourceSettings>(singleton).unwrap();
    assert_eq!(
        *settings,
        ResourceSettings {
            vram_budget_mb: DEFAULT_VRAM_BUDGET_MB,
            idle_ms: DEFAULT_IDLE_MS,
        }
    );
    assert_eq!(
        settings.vram_budget_bytes(),
        u64::from(DEFAULT_VRAM_BUDGET_MB) << 20
    );
}

#[test]
fn an_app_without_the_module_reads_the_defaults_and_still_has_one_cache() {
    let app = App::new();
    assert_eq!(settings(&app.registry), ResourceSettings::default());
    let cache = vram(&app.registry);
    assert!(std::sync::Arc::ptr_eq(&cache, &vram(&app.registry)));
}

#[test]
fn the_module_shares_the_cache_a_consumer_made_before_it_loaded() {
    let mut app = App::new();
    let consumer = app.registry.intern("test.early");
    let cache = vram(&app.registry);
    cache
        .lock()
        .unwrap()
        .insert(ResourceKey { consumer, id: 1 }, 8, 0);
    app.add_module(ResourceModule::default()).unwrap();
    let stats = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(stats["vram"]["bytes"], 8);
    assert_eq!(stats["vram"]["consumers"]["test.early"]["bytes"], 8);
    app.disable_module(RESOURCE).unwrap();
    assert_eq!(
        cache.lock().unwrap().bytes(),
        8,
        "the consumer's entry stays"
    );
}

#[test]
fn two_consumers_count_against_one_budget_and_pressure_evicts_the_least_recently_used_of_either() {
    let mut app = app();
    // An hour of idle time, which the test itself cannot pass: only the budget evicts.
    policy(&mut app).idle_ms = 3_600_000;
    policy(&mut app).vram_budget_mb = 1;
    let api = app.api(resources_api::NAME).unwrap();
    let (ui, video) = (
        app.registry.intern("test.ui"),
        app.registry.intern("test.video"),
    );
    let register = |app: &mut App, consumer: luna_ecs::Symbol, id: u64| {
        let entry = ResourceEntry {
            id,
            bytes: 400 << 10,
            consumer: consumer.0,
        };
        resources_api::register(&api, &mut app.registry, &entry).unwrap();
        advance_clock(&app.registry, 1);
    };
    let usage = |app: &mut App, consumer: luna_ecs::Symbol| {
        let c = ResourceConsumer {
            consumer: consumer.0,
        };
        resources_api::usage(&api, &mut app.registry, &c).unwrap()
    };
    let evicted = |app: &mut App, consumer: luna_ecs::Symbol| {
        let c = ResourceConsumer {
            consumer: consumer.0,
        };
        let mut out = vec![];
        while let Ok(id) = resources_api::evicted(&api, &mut app.registry, &c) {
            assert_eq!(id.consumer, consumer.0);
            out.push(id.id);
        }
        out
    };

    register(&mut app, ui, 1);
    register(&mut app, video, 1);
    let u = usage(&mut app, ui);
    assert_eq!(
        (u.budget_bytes, u.bytes, u.consumer_bytes),
        (1 << 20, 800 << 10, 400 << 10),
        "both consumers' entries count against the one budget"
    );
    // The UI uses its entry again, so the video's is the least recently used.
    let touch = ResourceId {
        id: 1,
        consumer: ui.0,
    };
    resources_api::touch(&api, &mut app.registry, &touch).unwrap();
    advance_clock(&app.registry, 1);
    register(&mut app, ui, 2);
    assert_eq!(evicted(&mut app, video), vec![1]);
    assert_eq!(evicted(&mut app, ui), Vec::<u64>::new());
    assert_eq!(usage(&mut app, video).consumer_bytes, 0);
    let gone = ResourceId {
        id: 1,
        consumer: video.0,
    };
    assert_eq!(
        resources_api::touch(&api, &mut app.registry, &gone),
        Err(NOT_FOUND),
        "an evicted entry is gone for its consumer"
    );

    // Now the UI's first entry is the oldest: the video's next one takes its place.
    register(&mut app, video, 2);
    assert_eq!(evicted(&mut app, ui), vec![1]);
    assert_eq!(usage(&mut app, ui).bytes, 800 << 10);
}

#[test]
fn a_pinned_entry_of_one_consumer_is_never_evicted_for_another() {
    let mut app = app();
    policy(&mut app).idle_ms = 0;
    policy(&mut app).vram_budget_mb = 1;
    let renderer = app.registry.intern("test.renderer");
    let cache = vram(&app.registry);
    let now = now_ms(&app.registry);
    let r = cache.lock().unwrap().insert(
        ResourceKey {
            consumer: renderer,
            id: 7,
        },
        600 << 10,
        now,
    );
    assert!(cache.lock().unwrap().acquire(r, now));
    let api = app.api(resources_api::NAME).unwrap();
    let script = app.registry.intern("test.script");
    let entry = ResourceEntry {
        id: 1,
        bytes: 600 << 10,
        consumer: script.0,
    };
    resources_api::register(&api, &mut app.registry, &entry).unwrap();
    let mut cache = cache.lock().unwrap();
    assert!(cache.get(r).is_some(), "the pinned entry stays");
    assert!(cache.take_evicted(renderer).is_empty());
    let taken: Vec<u64> = cache
        .take_evicted(script)
        .iter()
        .map(|e| e.key.id)
        .collect();
    assert_eq!(
        taken,
        vec![1],
        "the unpinned entry goes, though it is newer"
    );
}

#[test]
fn removing_an_entry_frees_its_bytes_and_a_second_removal_finds_nothing() {
    let mut app = app();
    let api = app.api(resources_api::NAME).unwrap();
    let c = app.registry.intern("test.c");
    let entry = ResourceEntry {
        id: 3,
        bytes: 10,
        consumer: c.0,
    };
    resources_api::register(&api, &mut app.registry, &entry).unwrap();
    let id = ResourceId {
        id: 3,
        consumer: c.0,
    };
    resources_api::remove(&api, &mut app.registry, &id).unwrap();
    assert_eq!(vram(&app.registry).lock().unwrap().bytes(), 0);
    assert_eq!(
        resources_api::remove(&api, &mut app.registry, &id),
        Err(NOT_FOUND)
    );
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
fn a_shrunken_budget_is_obeyed_by_the_next_frame() {
    let mut app = app();
    policy(&mut app).idle_ms = 0;
    let c = app.registry.intern("test.c");
    let cache = vram(&app.registry);
    // Three entries that account for 600 KiB each, used at 0, 1 and 2 ms.
    const ENTRY: u64 = 600 << 10;
    for id in 1..=3 {
        cache
            .lock()
            .unwrap()
            .insert(ResourceKey { consumer: c, id }, ENTRY, id - 1);
    }
    policy(&mut app).vram_budget_mb = 0;
    // 0 MiB turns the budget off.
    app.update();
    assert_eq!(cache.lock().unwrap().len(), 3);
    policy(&mut app).vram_budget_mb = 1;
    // 1 MiB holds one of them: the two used longest ago go.
    app.update();
    let mut cache = cache.lock().unwrap();
    assert_eq!(cache.stats().evicted_budget, 2);
    let taken: Vec<u64> = cache.take_evicted(c).iter().map(|e| e.key.id).collect();
    assert_eq!(taken, vec![1, 2]);
}

#[test]
fn the_periodic_sweep_evicts_once_its_interval_has_passed_on_the_registrys_clock() {
    let mut app = app();
    // Swept every half hour: the time the test itself takes cannot pass it.
    policy(&mut app).idle_ms = 3_600_000;
    // The first frame sweeps an empty cache.
    app.update();
    let c = app.registry.intern("test.c");
    let cache = vram(&app.registry);
    let now = now_ms(&app.registry);
    let key = |id| ResourceKey { consumer: c, id };
    cache.lock().unwrap().insert(key(1), 10, now);
    advance_clock(&app.registry, 3_600_000);
    app.update();
    assert_eq!(cache.lock().unwrap().stats().evicted_idle, 1);
    // Idle again at once, but the next sweep is half an hour away.
    cache.lock().unwrap().insert(key(2), 10, 0);
    app.update();
    assert_eq!(cache.lock().unwrap().stats().evicted_idle, 1);
    advance_clock(&app.registry, 1_800_000);
    app.update();
    assert_eq!(cache.lock().unwrap().stats().evicted_idle, 2);
}

#[test]
fn resource_stats_reports_the_policy_and_each_consumers_bytes() {
    let mut app = app();
    policy(&mut app).vram_budget_mb = 64;
    let (a, b) = (app.registry.intern("test.a"), app.registry.intern("test.b"));
    let cache = vram(&app.registry);
    let r = {
        let mut cache = cache.lock().unwrap();
        cache.insert(ResourceKey { consumer: a, id: 1 }, 12, 0);
        cache.insert(ResourceKey { consumer: b, id: 1 }, 30, 0)
    };
    cache.lock().unwrap().acquire(r, 0);
    let stats = app.invoke("resource.stats", json!({})).unwrap();
    assert_eq!(stats["vram_budget_bytes"], 64 << 20);
    assert_eq!(stats["idle_ms"], DEFAULT_IDLE_MS);
    assert_eq!(stats["vram"]["entries"], 2);
    assert_eq!(stats["vram"]["bytes"], 42);
    assert_eq!(stats["vram"]["pinned"], 1);
    assert_eq!(
        stats["vram"]["consumers"],
        json!({"test.a": {"entries": 1, "bytes": 12}, "test.b": {"entries": 1, "bytes": 30}})
    );
}

#[test]
fn the_capability_is_read_only_and_documented() {
    let app = app();
    let desc = app.capabilities().get("resource.stats").unwrap();
    assert_eq!(desc.effects, luna_app::Effects::ReadOnly);
    assert!(desc.idempotent);
    assert!(!desc.summary.is_empty());
}
