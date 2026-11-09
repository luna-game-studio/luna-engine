//! Hot modules: the example counter module built as a native library and as wasm, loaded,
//! updated, unloaded and reloaded against the same World.

mod common;
use common::{Target, install, workspace};

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{ComponentDesc, ComponentFlags, ComponentId, Entity, Stage};
use serde_json::json;

fn counter_id(app: &App) -> ComponentId {
    app.world.component_id_by_name("counter::Counter").unwrap()
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = counter_id(app);
    app.world.spawn_raw(&[(id, &value.to_ne_bytes())]).unwrap()
}

fn counter(app: &App, e: Entity) -> u32 {
    let p = app.world.get_raw(e, counter_id(app)).unwrap();
    // SAFETY: `counter::Counter` is a single u32.
    unsafe { (p as *const u32).read_unaligned() }
}

/// load → update → invoke → unload (data stays, system stops) → reload new code → continues.
fn lifecycle(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    assert_eq!(app.invoke("counter.spawn", json!({})).unwrap(), json!({}));
    let found = app
        .invoke("ecs.query", json!({ "components": ["counter::Counter"] }))
        .unwrap();
    let a = Entity::from_bits(found["entities"][0].as_u64().unwrap()).unwrap();
    let b = spawn_counter(&mut app, 10);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));
    assert_eq!(
        app.invoke("counter.total.get", json!({})).unwrap(),
        json!({ "total": 16 })
    );

    app.unload_module("counter").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Disabled));
    assert!(app.invoke("counter.total.get", json!({})).is_err());
    app.update();
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));

    install(test, target, "v2");
    app.reload_module("counter").unwrap();
    app.update();
    assert_eq!((counter(&app, a), counter(&app, b)), (5, 15));
    assert_eq!(
        app.invoke("counter.total.get", json!({})).unwrap(),
        json!({ "total": 20 })
    );
}

#[test]
fn a_native_hot_module_loads_unloads_and_reloads_new_code_keeping_world_data() {
    lifecycle("native_lifecycle", Target::Native);
}

#[test]
fn a_wasm_hot_module_loads_unloads_and_reloads_new_code_keeping_world_data() {
    lifecycle("wasm_lifecycle", Target::Wasm);
}

struct Ticks(u32);

/// A static module counting updates, to show other modules keep running.
struct Ticker;

impl Module for Ticker {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ticker", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().insert_resource(Ticks(0));
        ctx.add_system(Stage::Update, "tick", |w| {
            w.resource_mut::<Ticks>().unwrap().0 += 1
        });
        Ok(())
    }
}

/// A counter at `u32::MAX` makes the module's system panic on overflow.
fn panic_in_run_chunk(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, u32::MAX);
    app.update();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
    assert!(app.invoke("counter.total.get", json!({})).is_err());
    app.update();
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 2);
    assert_eq!(counter(&app, e), u32::MAX);
}

#[test]
fn a_native_hot_module_that_panics_in_run_chunk_is_faulted_and_the_engine_keeps_running() {
    panic_in_run_chunk("native_panic", Target::Native);
}

#[test]
fn a_wasm_hot_module_that_traps_in_run_chunk_is_faulted_and_the_engine_keeps_running() {
    panic_in_run_chunk("wasm_panic", Target::Wasm);
}

#[test]
fn reloading_with_a_changed_component_layout_migrates_the_counters_by_field_name() {
    let path = install("layout_change", Target::Native, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 7);

    install("layout_change", Target::Native, "wide");
    app.reload_module("counter").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    let desc = app.world.component_desc(counter_id(&app)).unwrap();
    assert_eq!(desc.size, 8, "the counter is a u64 now");
    app.update();
    let p = app.world.get_raw(e, counter_id(&app)).unwrap();
    // SAFETY: `counter::Counter` is a single u64 after the reload.
    assert_eq!(unsafe { (p as *const u64).read_unaligned() }, 8);
}

#[test]
fn a_module_cannot_change_the_layout_of_a_component_it_does_not_own() {
    let path = install("layout_owner", Target::Native, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 7);

    let wide = std::fs::read(install("layout_intruder", Target::Wasm, "wide")).unwrap();
    let err = app
        .load_hot_module_wasm(ModuleManifest::new("intruder", "0.1.0"), wide)
        .unwrap_err()
        .to_string();
    assert!(err.contains("different layout"), "{err}");
    assert_eq!(counter(&app, e), 7);
}

#[test]
fn the_counter_module_describes_its_capabilities_for_agents() {
    let path = install("capabilities", Target::Wasm, "");
    let make_app = || {
        let bytes = std::fs::read(&path).unwrap();
        let mut app = App::new();
        let manifest = ModuleManifest::from_toml(&common::manifest_text("")).unwrap();
        app.load_hot_module_wasm(manifest, bytes).unwrap();
        app
    };
    luna_app::testing::check_capabilities(make_app, "counter").unwrap();
}

#[test]
fn a_file_that_is_not_a_hot_module_fails_to_load_and_is_not_registered() {
    let dir = workspace().join("target/hot-modules/tests/not_a_module");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("junk.wasm");
    std::fs::write(&path, b"not wasm").unwrap();
    let mut app = App::new();
    assert!(app.load_hot_module(&path).is_err());
    assert_eq!(app.module_state("junk"), None);
}

/// A wasm module built for ABI 1: it imports `luna_host_v1.log` and its `luna_module_abi`
/// returns 1.
const ABI_1_WASM: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic, version
    0x01, 0x0b, 0x02, 0x60, 0x03, 0x7f, 0x7f, 0x7f, 0x00, 0x60, 0x00, 0x01, 0x7f, // types
    0x02, 0x14, 0x01, 0x0c, b'l', b'u', b'n', b'a', b'_', b'h', b'o', b's', b't', b'_', b'v', b'1',
    0x03, b'l', b'o', b'g', 0x00, 0x00, // import luna_host_v1.log
    0x03, 0x02, 0x01, 0x01, // one function of type 1
    0x07, 0x13, 0x01, 0x0f, b'l', b'u', b'n', b'a', b'_', b'm', b'o', b'd', b'u', b'l', b'e', b'_',
    b'a', b'b', b'i', 0x00, 0x01, // export luna_module_abi
    0x0a, 0x06, 0x01, 0x04, 0x00, 0x41, 0x01, 0x0b, // returns 1
];

#[test]
fn a_wasm_module_built_for_abi_1_is_rejected_with_a_message_naming_its_version() {
    let mut app = App::new();
    let err = app
        .load_hot_module_wasm(ModuleManifest::new("old", "0.1.0"), ABI_1_WASM.to_vec())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("built for hot module ABI 1, the engine speaks 2"),
        "{err}"
    );
    assert_eq!(app.module_state("old"), None);
}

#[test]
fn a_native_hot_module_registers_a_system_that_runs_on_update() {
    let path = install("native_update", Target::Native, "");
    let mut app = App::new();
    assert_eq!(app.load_hot_module(&path).unwrap(), "counter");
    let a = spawn_counter(&mut app, 0);
    let b = spawn_counter(&mut app, 10);
    for _ in 0..3 {
        app.update();
    }
    assert_eq!((counter(&app, a), counter(&app, b)), (3, 13));
}

/// The counter system sends one `counter::Stepped` event per counter it steps; the module reads
/// them back, plus `counter::label` blobs, through its capabilities.
fn events_and_blobs(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({ "components": { "counter::Counter": { "value": 0 } },
                    "blobs": { "counter::label": "first" } }),
        )
        .unwrap();
    let a = spawned["entity"].as_u64().unwrap();
    let b = spawn_counter(&mut app, 10).to_bits();
    app.update();
    app.update();
    let ch = app.world.channel_id("counter::Stepped").unwrap();
    let record = [b.to_ne_bytes(), 99u64.to_ne_bytes()].concat();
    app.world.send_event(ch, &record, b"note").unwrap();

    let ev = |seq: u64, counter: u64, value: u32, payload: &str| json!({ "seq": seq, "counter": counter, "value": value, "payload": payload });
    assert_eq!(
        app.invoke("counter.event.read", json!({ "since": 0 }))
            .unwrap(),
        json!({ "events": [ev(0, a, 1, ""), ev(1, b, 11, ""), ev(2, a, 2, ""), ev(3, b, 12, ""),
                           ev(4, b, 99, "note")],
                "next": 5 })
    );
    assert_eq!(
        app.invoke("counter.event.read", json!({ "since": 4 }))
            .unwrap(),
        json!({ "events": [ev(4, b, 99, "note")], "next": 5 })
    );

    assert_eq!(
        app.invoke("counter.label.set", json!({ "entity": a }))
            .unwrap(),
        json!({ "label": "first" })
    );
    assert_eq!(
        app.invoke("counter.label.set", json!({ "entity": b }))
            .unwrap(),
        json!({ "label": null })
    );
    app.invoke(
        "counter.label.set",
        json!({ "entity": b, "label": "second" }),
    )
    .unwrap();
    let label = app.world.blob_id("counter::label").unwrap();
    let b = Entity::from_bits(b).unwrap();
    assert_eq!(app.world.blob(b, label), Some(&b"second"[..]));
}

#[test]
fn a_native_hot_module_sends_and_reads_events_and_reads_and_sets_blobs() {
    events_and_blobs("native_events", Target::Native);
}

#[test]
fn a_wasm_hot_module_sends_and_reads_events_and_reads_and_sets_blobs() {
    events_and_blobs("wasm_events", Target::Wasm);
}

/// The module reads a `counter::Counter` off a singleton found by name, and interns a symbol
/// and reads its name back.
fn singletons_and_symbols(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let rules = app.world.singleton("game.rules");
    app.world
        .insert_raw(rules, &[(counter_id(&app), &42u32.to_ne_bytes())])
        .unwrap();
    assert_eq!(
        app.invoke("counter.singleton.get", json!({ "name": "game.rules" }))
            .unwrap(),
        json!({ "entity": rules.to_bits(), "value": 42 })
    );
    let made = app
        .invoke("counter.singleton.get", json!({ "name": "counter" }))
        .unwrap();
    let made_entity = app.world.find_singleton("counter").unwrap();
    assert_eq!(
        made,
        json!({ "entity": made_entity.to_bits(), "value": null })
    );

    let jump = app.world.intern("jump");
    let got = app
        .invoke("counter.symbol.get", json!({ "name": "status.burning" }))
        .unwrap();
    let burning = app.world.symbol("status.burning").unwrap();
    assert!(burning > jump);
    assert_eq!(got, json!({ "id": burning.0, "name": "status.burning" }));
    assert_eq!(
        app.invoke("counter.symbol.get", json!({ "name": "jump" }))
            .unwrap(),
        json!({ "id": jump.0, "name": "jump" })
    );

    let symbols = app.invoke("ecs.symbol.list", json!({})).unwrap();
    app.reload_module("counter").unwrap();
    assert_eq!(app.invoke("ecs.symbol.list", json!({})).unwrap(), symbols);
    assert_eq!(
        app.invoke("counter.symbol.get", json!({ "name": "status.burning" }))
            .unwrap(),
        json!({ "id": burning.0, "name": "status.burning" })
    );
    assert_eq!(app.world.find_singleton("counter"), Some(made_entity));
}

/// The module attaches and detaches counters through deferred host calls.
fn hierarchy(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let [root, a, b] = [0; 3].map(|v| spawn_counter(&mut app, v));
    let bits = |e: Entity| e.to_bits();
    app.invoke(
        "counter.attach",
        json!({ "entity": bits(b), "parent": bits(root) }),
    )
    .unwrap();
    app.invoke(
        "counter.attach",
        json!({ "entity": bits(a), "parent": bits(root), "before": bits(b) }),
    )
    .unwrap();
    assert_eq!(app.world.children(root).collect::<Vec<_>>(), [a, b]);

    let cycle = app.invoke(
        "counter.attach",
        json!({ "entity": bits(root), "parent": bits(a) }),
    );
    assert!(cycle.is_err());
    assert_eq!(app.world.parent(root), None);

    app.invoke("counter.detach", json!({ "entity": bits(a) }))
        .unwrap();
    assert_eq!(app.world.children(root).collect::<Vec<_>>(), [b]);
    assert_eq!(app.world.parent(a), None);
}

#[test]
fn a_native_hot_module_attaches_and_detaches_entities() {
    hierarchy("native_hierarchy", Target::Native);
}

#[test]
fn a_wasm_hot_module_attaches_and_detaches_entities() {
    hierarchy("wasm_hierarchy", Target::Wasm);
}

#[test]
fn a_native_hot_module_reads_a_singleton_by_name_and_interns_symbols() {
    singletons_and_symbols("native_singletons", Target::Native);
}

#[test]
fn a_wasm_hot_module_reads_a_singleton_by_name_and_interns_symbols() {
    singletons_and_symbols("wasm_singletons", Target::Wasm);
}

#[test]
fn events_from_a_parallel_native_system_are_logged_in_row_order() {
    let path = install("native_event_order", Target::Native, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    // Above the row threshold, so the chunks run on the pool.
    let counters: Vec<Entity> = (0..40_000).map(|_| spawn_counter(&mut app, 0)).collect();
    let ch = app.world.channel_id("counter::Stepped").unwrap();
    let mut cursor = app.world.channel_cursor(ch);
    app.update();
    let logged: Vec<Entity> = app
        .world
        .read_events(&mut cursor)
        .unwrap()
        .map(|ev| {
            Entity::from_bits(u64::from_ne_bytes(ev.record[..8].try_into().unwrap())).unwrap()
        })
        .collect();
    assert_eq!(logged, counters);
}

/// `counter::Mirror` as the module lays it out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Mirror {
    source: u64,
    cursor: u64,
    step: u64,
    value: u32,
    changes: u32,
}

fn mirror_of(source: Entity) -> Mirror {
    Mirror {
        source: source.to_bits(),
        cursor: 0,
        step: 0,
        value: 0,
        changes: 0,
    }
}

fn spawn_mirror(app: &mut App, m: Mirror) -> Entity {
    let id = app.world.component_id_by_name("counter::Mirror").unwrap();
    // SAFETY: `Mirror` has no padding.
    let bytes = unsafe {
        std::slice::from_raw_parts(&m as *const Mirror as *const u8, size_of::<Mirror>())
    };
    app.world.spawn_raw(&[(id, bytes)]).unwrap()
}

fn mirror(app: &App, e: Entity) -> Mirror {
    let id = app.world.component_id_by_name("counter::Mirror").unwrap();
    let p = app.world.get_raw(e, id).unwrap();
    // SAFETY: the component is laid out as `Mirror`.
    unsafe { (p as *const Mirror).read_unaligned() }
}

fn set_gain(app: &mut App, factor: u32) {
    let input = app.world.singleton("counter.input");
    let id = app.world.component_id_by_name("counter::Gain").unwrap();
    app.world
        .insert_raw(input, &[(id, &factor.to_ne_bytes())])
        .unwrap();
}

/// The mirror system (fixed stage) reads the `counter.input` singleton's gain and another
/// entity's counter, `Stepped` events with their step, and the source's label, inside its
/// chunks, and marks a row only when its value changes; the changes system counts the marked
/// rows through a `changed` filter.
fn chunk_reads(test: &str, target: Target) {
    let path = install(test, target, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    set_gain(&mut app, 3);
    let source = spawn_counter(&mut app, 5);
    let label = app.world.blob_id("counter::label").unwrap();
    app.world.set_blob(source, label, &b"src"[..]);
    let followed = spawn_mirror(&mut app, mirror_of(source));
    let input = app.world.singleton("counter.input");
    let lonely = spawn_mirror(&mut app, mirror_of(input));
    for _ in 0..3 {
        app.update();
    }
    let f = mirror(&app, followed);
    assert_eq!((f.value, f.changes, f.step), (21, 3, 2));
    assert_eq!(app.world.blob(followed, label), Some(&b"src"[..]));
    let l = mirror(&app, lonely);
    assert_eq!((l.value, l.changes, l.step), (0, 1, 0));

    set_gain(&mut app, 0);
    app.update();
    app.update();
    let f = mirror(&app, followed);
    assert_eq!(
        (f.value, f.changes),
        (0, 4),
        "only the change to 0 is marked"
    );

    let list = app.invoke("schedule.list", json!({})).unwrap();
    let fixed = list["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "fixed")
        .unwrap();
    let names: Vec<&str> = fixed["systems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["counter.mirror", "counter.changes"]);
    let m = &fixed["systems"][0];
    assert_eq!(m["exclusive"], false);
    assert_eq!(
        m["access"]["reads"],
        json!(["counter::Counter", "counter::Gain"])
    );
    assert_eq!(m["access"]["reads_events"], json!(["counter::Stepped"]));
    assert_eq!(
        m["access"]["terms"][1],
        json!({ "component": "counter::Mirror", "access": "write_marked" })
    );
    assert_eq!(
        fixed["systems"][1]["access"]["changed"],
        json!(["counter::Mirror"])
    );
}

#[test]
fn a_native_system_reads_declared_singletons_entities_events_and_blobs_in_its_chunks() {
    chunk_reads("native_chunk_reads", Target::Native);
}

#[test]
fn a_wasm_system_reads_declared_singletons_entities_events_and_blobs_in_its_chunks() {
    chunk_reads("wasm_chunk_reads", Target::Wasm);
}

/// 40,000 mirrors, above the row threshold, so the native mirror system runs its chunks on the
/// pool: every other mirror follows a counter, the rest follow the singleton, which has none.
#[test]
fn a_parallel_native_system_above_the_row_threshold_reads_and_marks_like_a_serial_one() {
    let path = install("native_parallel_mirror", Target::Native, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    set_gain(&mut app, 2);
    let source = spawn_counter(&mut app, 1);
    let input = app.world.singleton("counter.input");
    let mirrors: Vec<Entity> = (0..40_000)
        .map(|i| spawn_mirror(&mut app, mirror_of(if i % 2 == 0 { source } else { input })))
        .collect();
    app.update();
    app.update();
    let id = app.world.component_id_by_name("counter::Mirror").unwrap();
    let mut log = app.world.track_changes(id);
    app.update();
    for (i, &m) in mirrors.iter().enumerate() {
        let m = mirror(&app, m);
        let expected = if i % 2 == 0 { (6, 3, 2) } else { (0, 1, 0) };
        assert_eq!((m.value, m.changes, m.step), expected, "mirror {i}");
    }
    let followers: Vec<Entity> = mirrors.iter().copied().step_by(2).collect();
    let logged = app.world.read_changes(&mut log).unwrap();
    assert_eq!(logged, [followers.clone(), followers].concat());
}

#[test]
fn a_hot_system_declaring_a_write_to_an_output_or_managed_component_it_does_not_own_is_denied() {
    let path = install("protected_writes", Target::Native, "");
    let mut owner = App::new();
    owner.load_hot_module(&path).unwrap();
    let id = owner.world.component_id_by_name("counter::Mirror").unwrap();
    let desc = owner.world.component_desc(id).unwrap().clone();
    for flags in [ComponentFlags::OUTPUT, ComponentFlags::MANAGED] {
        let mut app = App::new();
        app.world
            .register_dynamic(ComponentDesc {
                flags,
                ..desc.clone()
            })
            .unwrap();
        let err = app.load_hot_module(&path).unwrap_err().to_string();
        assert!(
            err.contains("system `counter.mirror` writes `counter::Mirror`"),
            "{err}"
        );
        assert_eq!(app.module_state("counter"), None);
    }
    owner.reload_module("counter").unwrap();
    assert_eq!(owner.module_state("counter"), Some(ModuleState::Enabled));
}

#[test]
fn a_hot_system_reading_a_component_it_did_not_declare_is_faulted() {
    let path = install("undeclared_read", Target::Wasm, "undeclared");
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    app.load_hot_module(&path).unwrap();
    set_gain(&mut app, 3);
    let source = spawn_counter(&mut app, 5);
    let m = spawn_mirror(&mut app, mirror_of(source));
    app.update();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
    assert_eq!(mirror(&app, m).value, 0);
    app.update();
    assert_eq!(app.world.resource::<Ticks>().unwrap().0, 2);
}

#[test]
fn a_hot_module_s_docs_load_from_beside_its_manifest_and_go_with_its_unload() {
    let path = install("docs", Target::Wasm, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let got = app
        .invoke("docs.get", json!({ "id": "counter::Counter" }))
        .unwrap();
    assert_eq!(got["module"], "counter");

    app.unload_module("counter").unwrap();
    let gone = app.invoke("docs.get", json!({ "id": "counter::Counter" }));
    assert!(gone.is_err(), "{gone:?}");
    let found = app.invoke(
        "docs.search",
        json!({ "query": "counter", "module": "counter" }),
    );
    assert_eq!(found.unwrap()["total"], 0);

    app.reload_module("counter").unwrap();
    assert!(
        app.invoke("docs.get", json!({ "id": "counter::Counter" }))
            .is_ok()
    );
}

#[test]
fn the_counter_module_documents_everything_it_registers() {
    let path = install("docs_check", Target::Wasm, "");
    let make_app = || {
        let mut app = App::new();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make_app, "counter").unwrap();
}
