//! Hot modules: the example counter module built as a native library, loaded, updated,
//! unloaded and reloaded against the same Registry.

mod common;
use common::{Form, add_counter, install, serial, workspace};

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{ComponentDesc, ComponentFlags, ComponentId, Entity, Stage};
use serde_json::json;

fn counter_id(app: &App) -> ComponentId {
    app.registry
        .component_id_by_name("counter::Counter")
        .unwrap()
}

fn spawn_counter(app: &mut App, value: u32) -> Entity {
    let id = counter_id(app);
    app.registry
        .spawn_raw(&[(id, &value.to_ne_bytes())])
        .unwrap()
}

fn counter(app: &App, e: Entity) -> u32 {
    let p = app.registry.get_raw(e, counter_id(app)).unwrap();
    // SAFETY: `counter::Counter` is a single u32.
    unsafe { (p as *const u32).read_unaligned() }
}

/// load → update → invoke → unload (data stays, system stops) → reload new code → continues.
fn lifecycle(test: &str) {
    let path = install(test, "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    assert_eq!(app.invoke("counter.spawn", json!({})).unwrap(), json!({}));
    let with = vec![counter_id(&app)];
    let desc = luna_ecs::QueryDesc {
        with,
        ..Default::default()
    };
    let mut q = app.registry.query_dynamic(desc).unwrap();
    let mut found = Vec::new();
    q.for_each_chunk_raw(&mut app.registry, |c| found.extend_from_slice(c.entities));
    let a = found[0];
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

    install(test, "v2");
    app.reload_module("counter").unwrap();
    app.update();
    assert_eq!((counter(&app, a), counter(&app, b)), (5, 15));
    assert_eq!(
        app.invoke("counter.total.get", json!({})).unwrap(),
        json!({ "total": 20 })
    );
}

#[test]
fn a_native_hot_module_loads_unloads_and_reloads_new_code_keeping_registry_data() {
    lifecycle("native_lifecycle");
}

thread_local! {
    static TICKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A static module counting updates, to show other modules keep running.
struct Ticker;

impl Module for Ticker {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("ticker", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        TICKS.set(0);
        ctx.add_system(Stage::Update, "tick", |_| TICKS.set(TICKS.get() + 1));
        Ok(())
    }
}

/// A static module requiring the counter module.
struct Dependent;

impl Module for Dependent {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("counter.dependent", "0.1.0").requires("counter", "*")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

/// A counter at `u32::MAX` makes the module's system panic on overflow.
fn panic_in_run_chunk(form: Form) {
    let mut app = App::new();
    app.add_module(Ticker).unwrap();
    add_counter(&mut app, form).unwrap();
    app.add_module(Dependent).unwrap();
    let e = spawn_counter(&mut app, u32::MAX);
    app.update();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Faulted));
    assert_eq!(
        app.module_state("counter.dependent"),
        Some(ModuleState::Suspended)
    );
    assert!(app.invoke("counter.total.get", json!({})).is_err());
    app.update();
    assert_eq!(TICKS.get(), 2);
    assert_eq!(counter(&app, e), u32::MAX);
}

#[test]
fn a_native_hot_module_that_panics_in_run_chunk_is_faulted_and_the_engine_keeps_running() {
    panic_in_run_chunk(Form::Loaded("native_panic"));
}

#[test]
fn reloading_with_a_changed_component_layout_migrates_the_counters_by_field_name() {
    let path = install("layout_change", "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 7);

    install("layout_change", "wide");
    app.reload_module("counter").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    let desc = app.registry.component_desc(counter_id(&app)).unwrap();
    assert_eq!(desc.size, 8, "the counter is a u64 now");
    app.update();
    let p = app.registry.get_raw(e, counter_id(&app)).unwrap();
    // SAFETY: `counter::Counter` is a single u64 after the reload.
    assert_eq!(unsafe { (p as *const u64).read_unaligned() }, 8);
}

#[test]
fn a_module_cannot_change_the_layout_of_a_component_it_does_not_own() {
    let path = install("layout_owner", "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let e = spawn_counter(&mut app, 7);

    let wide = install("layout_intruder", "wide");
    common::write_manifest(
        &wide,
        "[module]\nname = \"intruder\"\nversion = \"0.1.0\"\n",
    );
    let err = app.load_hot_module(&wide).unwrap_err().to_string();
    assert!(err.contains("different layout"), "{err}");
    assert_eq!(counter(&app, e), 7);
}

#[test]
fn a_hot_library_reads_module_toml_from_its_directory_and_without_one_is_named_by_its_stem() {
    let path = install("module_toml", "");
    let (prefix, ext) = (
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_EXTENSION,
    );
    let renamed = path.with_file_name(format!("{prefix}counter_build.{ext}"));
    std::fs::rename(&path, &renamed).unwrap();
    // The manifest beside it names the module, whatever the library's file is called.
    let mut app = App::new();
    assert_eq!(app.load_hot_module(&renamed).unwrap(), "counter");
    let m = app.module("counter").unwrap().manifest;
    assert_eq!(m.library.as_deref(), Some("counter"));
    assert_eq!(m.provides.apis["counter.v1"], 0);

    // Without one it is named by the library's stem and provides nothing, so the counter's
    // `counter.v1` is refused.
    std::fs::remove_file(renamed.with_file_name("luna.module")).unwrap();
    let mut app = App::new();
    let err = app.load_hot_module(&renamed).unwrap_err().to_string();
    assert!(
        err.contains("`counter_build`") && err.contains("counter.v1"),
        "{err}"
    );
}

#[test]
fn a_linked_module_reads_the_json_manifest_its_build_script_wrote() {
    let linked = luna_example_hot_counter::linked();
    let manifest: serde_json::Value = serde_json::from_str(linked.manifest).unwrap();
    assert_eq!(manifest["module"]["name"], "counter");
    assert_eq!(manifest["module"]["provides"]["apis"]["counter.v1"], 0);
    // Where it is linked, no TOML is read.
    let toml = luna_app::LinkedModule {
        manifest: "[module]\nname = \"counter\"\nversion = \"0.1.0\"\n",
        ..linked
    };
    let err = App::new().add_linked_module(toml).unwrap_err().to_string();
    assert!(err.starts_with("a linked module's manifest: "), "{err}");
}

#[test]
fn the_counter_module_describes_its_capabilities_for_agents() {
    let path = install("capabilities", "");
    let make_app = || {
        let mut app = App::new();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_capabilities(make_app, "counter").unwrap();
}

#[test]
fn a_library_built_for_another_abi_is_refused_with_a_message_naming_its_version() {
    let path = install("old_abi", "old_abi");
    let mut app = App::new();
    let err = app.load_hot_module(&path).unwrap_err().to_string();
    assert!(
        err.contains("built for hot module ABI 1, the engine speaks 2"),
        "{err}"
    );
    assert_eq!(app.module_state("counter"), None);
}

#[test]
fn a_file_that_is_not_a_hot_module_fails_to_load_and_is_not_registered() {
    let dir = workspace().join("target/hot-modules/tests/not_a_module");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("junk.{}", std::env::consts::DLL_EXTENSION));
    std::fs::write(&path, b"not a library").unwrap();
    let mut app = App::new();
    assert!(app.load_hot_module(&path).is_err());
    assert_eq!(app.module_state("junk"), None);
}

#[test]
fn a_linked_module_registers_like_its_shared_library() {
    let _serial = serial();
    // `build` and `docs` say where the code and the docs come from; the rest is the same.
    let listed = |form| {
        let mut app = App::new();
        assert_eq!(add_counter(&mut app, form).unwrap(), "counter");
        let list = app.invoke("module.list", json!({})).unwrap();
        let modules = list["modules"].as_array().unwrap();
        let mut m = modules
            .iter()
            .find(|m| m["name"] == "counter")
            .unwrap()
            .clone();
        m["docs"].take();
        (m["build"].take(), m)
    };
    let (native, loaded) = listed(Form::Loaded("registers_like"));
    let (linked, entry) = listed(Form::Linked);
    assert_eq!((native, linked), (json!("native"), json!("linked")));
    assert_eq!(entry, loaded);
}

#[test]
fn a_native_hot_module_registers_a_system_that_runs_on_update() {
    let path = install("native_update", "");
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
fn events_and_blobs(form: Form) {
    let mut app = App::new();
    add_counter(&mut app, form).unwrap();
    let a = spawn_counter(&mut app, 0);
    let label = app.registry.blob_id("counter::label").unwrap();
    app.registry.set_blob(a, label, b"first".to_vec());
    let a = a.to_bits();
    let b = spawn_counter(&mut app, 10).to_bits();
    app.update();
    app.update();
    let ch = app.registry.channel_id("counter::Stepped").unwrap();
    let record = [b.to_ne_bytes(), 99u64.to_ne_bytes()].concat();
    app.registry.send_event(ch, &record, b"note").unwrap();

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
    let label = app.registry.blob_id("counter::label").unwrap();
    let b = Entity::from_bits(b).unwrap();
    assert_eq!(app.registry.blob(b, label), Some(&b"second"[..]));
}

#[test]
fn a_native_hot_module_sends_and_reads_events_and_reads_and_sets_blobs() {
    events_and_blobs(Form::Loaded("native_events"));
}

/// The module reads a `counter::Counter` off a singleton found by name, and interns a symbol
/// and reads its name back.
fn singletons_and_symbols(form: Form) {
    let mut app = App::new();
    add_counter(&mut app, form).unwrap();
    let rules = app.registry.singleton("game.rules");
    app.registry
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
    let made_entity = app.registry.find_singleton("counter").unwrap();
    assert_eq!(
        made,
        json!({ "entity": made_entity.to_bits(), "value": null })
    );

    let jump = app.registry.intern("jump");
    let got = app
        .invoke("counter.symbol.get", json!({ "name": "status.burning" }))
        .unwrap();
    let burning = app.registry.symbol("status.burning").unwrap();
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
    assert_eq!(app.registry.find_singleton("counter"), Some(made_entity));
}

/// The module attaches and detaches counters through deferred host calls.
fn hierarchy(form: Form) {
    let mut app = App::new();
    add_counter(&mut app, form).unwrap();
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
    assert_eq!(app.registry.children(root).collect::<Vec<_>>(), [a, b]);

    let cycle = app.invoke(
        "counter.attach",
        json!({ "entity": bits(root), "parent": bits(a) }),
    );
    assert!(cycle.is_err());
    assert_eq!(app.registry.parent(root), None);

    app.invoke("counter.detach", json!({ "entity": bits(a) }))
        .unwrap();
    assert_eq!(app.registry.children(root).collect::<Vec<_>>(), [b]);
    assert_eq!(app.registry.parent(a), None);
}

#[test]
fn a_native_hot_module_attaches_and_detaches_entities() {
    hierarchy(Form::Loaded("native_hierarchy"));
}

#[test]
fn a_native_hot_module_reads_a_singleton_by_name_and_interns_symbols() {
    singletons_and_symbols(Form::Loaded("native_singletons"));
}

#[test]
fn events_from_a_parallel_native_system_are_logged_in_row_order() {
    let path = install("native_event_order", "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    // Above the row threshold, so the chunks run on the pool.
    let counters: Vec<Entity> = (0..40_000).map(|_| spawn_counter(&mut app, 0)).collect();
    let ch = app.registry.channel_id("counter::Stepped").unwrap();
    let mut cursor = app.registry.channel_cursor(ch);
    app.update();
    let logged: Vec<Entity> = app
        .registry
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
    let id = app
        .registry
        .component_id_by_name("counter::Mirror")
        .unwrap();
    // SAFETY: `Mirror` has no padding.
    let bytes = unsafe {
        std::slice::from_raw_parts(&m as *const Mirror as *const u8, size_of::<Mirror>())
    };
    app.registry.spawn_raw(&[(id, bytes)]).unwrap()
}

fn mirror(app: &App, e: Entity) -> Mirror {
    let id = app
        .registry
        .component_id_by_name("counter::Mirror")
        .unwrap();
    let p = app.registry.get_raw(e, id).unwrap();
    // SAFETY: the component is laid out as `Mirror`.
    unsafe { (p as *const Mirror).read_unaligned() }
}

fn set_gain(app: &mut App, factor: u32) {
    let input = app.registry.singleton("counter.input");
    let id = app.registry.component_id_by_name("counter::Gain").unwrap();
    app.registry
        .insert_raw(input, &[(id, &factor.to_ne_bytes())])
        .unwrap();
}

/// The mirror system (fixed stage) reads the `counter.input` singleton's gain and another
/// entity's counter, `Stepped` events with their step, and the source's label, inside its
/// chunks, and marks a row only when its value changes; the changes system counts the marked
/// rows through a `changed` filter.
fn chunk_reads(form: Form) {
    let mut app = App::new();
    add_counter(&mut app, form).unwrap();
    set_gain(&mut app, 3);
    let source = spawn_counter(&mut app, 5);
    let label = app.registry.blob_id("counter::label").unwrap();
    app.registry.set_blob(source, label, &b"src"[..]);
    let followed = spawn_mirror(&mut app, mirror_of(source));
    let input = app.registry.singleton("counter.input");
    let lonely = spawn_mirror(&mut app, mirror_of(input));
    for _ in 0..3 {
        app.update();
    }
    let f = mirror(&app, followed);
    assert_eq!((f.value, f.changes, f.step), (21, 3, 2));
    assert_eq!(app.registry.blob(followed, label), Some(&b"src"[..]));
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
    chunk_reads(Form::Loaded("native_chunk_reads"));
}

/// 40,000 mirrors, above the row threshold, so the native mirror system runs its chunks on the
/// pool: every other mirror follows a counter, the rest follow the singleton, which has none.
#[test]
fn a_parallel_native_system_above_the_row_threshold_reads_and_marks_like_a_serial_one() {
    let path = install("native_parallel_mirror", "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    set_gain(&mut app, 2);
    let source = spawn_counter(&mut app, 1);
    let input = app.registry.singleton("counter.input");
    let mirrors: Vec<Entity> = (0..40_000)
        .map(|i| spawn_mirror(&mut app, mirror_of(if i % 2 == 0 { source } else { input })))
        .collect();
    app.update();
    app.update();
    let id = app
        .registry
        .component_id_by_name("counter::Mirror")
        .unwrap();
    let mut log = app.registry.track_changes(id);
    app.update();
    for (i, &m) in mirrors.iter().enumerate() {
        let m = mirror(&app, m);
        let expected = if i % 2 == 0 { (6, 3, 2) } else { (0, 1, 0) };
        assert_eq!((m.value, m.changes, m.step), expected, "mirror {i}");
    }
    let followers: Vec<Entity> = mirrors.iter().copied().step_by(2).collect();
    let logged = app.registry.read_changes(&mut log).unwrap();
    assert_eq!(logged, [followers.clone(), followers].concat());
}

#[test]
fn a_hot_system_declaring_a_write_to_an_output_or_managed_component_it_does_not_own_is_denied() {
    let path = install("protected_writes", "");
    let mut owner = App::new();
    owner.load_hot_module(&path).unwrap();
    let id = owner
        .registry
        .component_id_by_name("counter::Mirror")
        .unwrap();
    let desc = owner.registry.component_desc(id).unwrap().clone();
    for flags in [ComponentFlags::OUTPUT, ComponentFlags::MANAGED] {
        let mut app = App::new();
        app.registry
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
    let path = install("undeclared_read", "undeclared");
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
    assert_eq!(TICKS.get(), 2);
}

#[test]
fn a_hot_module_s_docs_load_from_beside_its_manifest_and_stay_with_enabled_false_after_its_unload()
{
    let path = install("docs", "");
    let mut app = App::new();
    app.load_hot_module(&path).unwrap();
    let got = app
        .invoke("docs.get", json!({ "id": "counter::Counter" }))
        .unwrap();
    assert_eq!(got["module"], "counter");

    app.unload_module("counter").unwrap();
    let kept = app.invoke("docs.get", json!({ "id": "counter::Counter" }));
    assert_eq!(kept.unwrap()["enabled"], false);
    let found = app.invoke(
        "docs.search",
        json!({ "query": "counter", "module": "counter" }),
    );
    let found = found.unwrap();
    let hits = found["hits"].as_array().unwrap();
    assert!(!hits.is_empty() && hits.iter().all(|h| h["enabled"] == false));

    app.reload_module("counter").unwrap();
    let got = app.invoke("docs.get", json!({ "id": "counter::Counter" }));
    assert_eq!(got.unwrap()["enabled"], true);
}

#[test]
fn the_counter_module_documents_everything_it_registers() {
    let path = install("docs_check", "");
    let make_app = || {
        let mut app = App::new();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make_app, "counter").unwrap();
}

/// The counter's Registry data left in another layout: `counter::Counter` as a u64, as a build
/// with the `wide` feature registers it. The module, in either form, migrates it to its u32
/// layout by field name when it loads.
fn migrates_from_wide(form: Form) {
    // Each caller builds the wide form in its own directory: tests run in parallel, and one
    // test's copy must not replace a library another test is loading.
    let wide_dir = match form {
        Form::Loaded(test) => format!("{test}_wide"),
        Form::Linked => "migrate_linked_wide".to_string(),
    };
    let mut wide = App::new();
    wide.load_hot_module(install(&wide_dir, "wide")).unwrap();
    let desc = wide
        .registry
        .component_desc(counter_id(&wide))
        .unwrap()
        .clone();
    let mut app = App::new();
    let id = app.registry.register_dynamic(desc).unwrap();
    let e = app
        .registry
        .spawn_raw(&[(id, &7u64.to_ne_bytes())])
        .unwrap();
    add_counter(&mut app, form).unwrap();
    let desc = app.registry.component_desc(counter_id(&app)).unwrap();
    assert_eq!(desc.size, 4);
    app.update();
    assert_eq!(counter(&app, e), 8);
}

#[test]
fn a_counter_left_in_another_layout_migrates_when_the_module_loads() {
    migrates_from_wide(Form::Loaded("migrate_loaded"));
}

#[test]
fn a_tooling_counter_keeps_existing_component_rows_in_both_module_forms() {
    let _serial = serial();
    let mut wide = App::new();
    wide.load_hot_module(install("tooling_prior_layout", "wide"))
        .unwrap();
    let prior = wide.registry.component_desc(counter_id(&wide)).unwrap();
    let path = install("tooling_load", "");
    let manifest = common::manifest_text("").replacen("[module]", "[module]\ntooling = true", 1);
    common::write_manifest(&path, &manifest);
    let linked = luna_app::LinkedModule {
        manifest: common::json(&manifest).leak(),
        ..luna_example_hot_counter::linked()
    };

    for form in [Form::Loaded("tooling_load"), Form::Linked] {
        let mut app = App::new();
        let id = app.registry.register_dynamic(prior.clone()).unwrap();
        let row = app
            .registry
            .spawn_raw(&[(id, &7u64.to_ne_bytes())])
            .unwrap();
        let original = app.registry.snapshot_tree(row).unwrap();
        let loaded = match form {
            Form::Loaded(_) => app.load_hot_module(&path),
            Form::Linked => app.add_linked_module(linked),
        };
        assert_eq!(
            app.registry.snapshot_tree(row).unwrap(),
            original,
            "{form:?}"
        );
        assert!(loaded.is_err(), "{form:?}");
    }
}

/// The linked counter runs the behaviour the tests above check on the loaded one.
#[test]
fn the_hot_counter_behaves_the_same_linked_and_loaded() {
    let _serial = serial();
    events_and_blobs(Form::Linked);
    singletons_and_symbols(Form::Linked);
    hierarchy(Form::Linked);
    chunk_reads(Form::Linked);
    migrates_from_wide(Form::Linked);
    let make_app = || {
        let mut app = App::new();
        add_counter(&mut app, Form::Linked).unwrap();
        app
    };
    luna_app::testing::check_capabilities(make_app, "counter").unwrap();
    luna_app::testing::check_docs(make_app, "counter").unwrap();
}

#[test]
fn a_panicking_linked_module_faults_and_suspends_its_dependents() {
    let _serial = serial();
    panic_in_run_chunk(Form::Linked);
}

#[test]
fn a_linked_module_disables_enables_and_reloads_live_keeping_registry_data() {
    let _serial = serial();
    let mut app = App::new();
    add_counter(&mut app, Form::Linked).unwrap();
    let e = spawn_counter(&mut app, 0);
    app.update();
    app.disable_module("counter").unwrap();
    assert!(app.invoke("counter.total.get", json!({})).is_err());
    app.update();
    assert_eq!(counter(&app, e), 1);
    app.enable_module("counter").unwrap();
    app.update();
    assert_eq!(counter(&app, e), 2);
    app.reload_module("counter").unwrap();
    assert_eq!(app.module_state("counter"), Some(ModuleState::Enabled));
    app.update();
    assert_eq!(counter(&app, e), 3);
    let docs = app.invoke("docs.get", json!({ "id": "counter::Counter" }));
    assert_eq!(docs.unwrap()["module"], "counter");
}

#[test]
fn one_host_table_serves_a_hot_module_and_a_script_library_in_one_binary() {
    let _serial = serial();
    let mut app = App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    add_counter(&mut app, Form::Linked).unwrap();
    let library = luna_test_counter_library::linked();
    let module = "example.counter_js";
    luna_script::add_library(&mut app, module, luna_script::Library::Linked(library));
    let dir = workspace().join("crates/luna-script/tests/library/counter");
    luna_script::load(&mut app, dir.join("luna.module")).unwrap();
    let hot = spawn_counter(&mut app, 0);
    let spawned = app
        .invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    let script = Entity::from_bits(spawned["entities"][0].as_u64().unwrap()).unwrap();
    // The compiled handler inserts the gain and calls back into the interpreter.
    app.invoke("counter_js.gain.set", json!({ "gain": 2 }))
        .unwrap();
    let before = luna_script::testing::compiled_calls();
    for _ in 0..3 {
        app.update();
    }
    assert!(luna_script::testing::compiled_calls() > before);
    assert_eq!(app.module_state(module), Some(ModuleState::Enabled));
    let id = app
        .registry
        .component_id_by_name("example.counter_js::Scaled")
        .unwrap();
    let p = app.registry.get_raw(script, id).unwrap();
    // SAFETY: `Scaled` is a single u32; scaled before the frame's step: (3 - 1) * 2.
    let scaled = unsafe { (p as *const u32).read_unaligned() };
    assert_eq!((counter(&app, hot), scaled), (3, 4));
}
