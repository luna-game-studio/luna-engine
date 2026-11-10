use luna_app::{
    App, CapError, CapabilityDesc, Effects, InvokeResult, Module, ModuleContext, ModuleError,
    ModuleManifest, ModuleState, catalog_async, catalog_version, invoke_async, invoke_result,
};
use luna_ecs::{Component, Stage, Registry};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

thread_local! {
    // Each test runs on its own thread, with its own App.
    static ASKS: RefCell<Vec<(String, Value)>> = const { RefCell::new(Vec::new()) };
    static TICKETS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static ANSWERS: RefCell<Vec<(u64, Result<Value, CapError>)>> = const { RefCell::new(Vec::new()) };
    static LAST_RUNS: Cell<u32> = const { Cell::new(0) };
}

/// Queues the invocations in `ASKS` from an `Update` system and collects the
/// `InvokeResult` events it reads in `First`.
struct Caller;

impl Module for Caller {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.caller", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        let results = registry.channel_id(InvokeResult::NAME).unwrap();
        let mut cursor = registry.channel_cursor(results);
        ctx.add_system(Stage::First, "test.caller.read", move |w: &mut Registry| {
            let read: Vec<_> = w
                .read_events(&mut cursor)
                .unwrap()
                .map(|e| invoke_result(&e))
                .collect();
            ANSWERS.with_borrow_mut(|a| a.extend(read));
        });
        ctx.add_system(Stage::Update, "test.caller.ask", |w: &mut Registry| {
            for (id, args) in ASKS.take() {
                let ticket = if id == "catalog" {
                    catalog_async(w)
                } else {
                    invoke_async(w, &id, args)
                };
                TICKETS.with_borrow_mut(|t| t.push(ticket.unwrap()));
            }
        });
        Ok(())
    }
}

/// Counts the runs of its `Last` system; `victim.spawn` spawns an empty entity.
struct Victim;

impl Module for Victim {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.victim", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        LAST_RUNS.set(0);
        ctx.add_system(Stage::Last, "test.victim.count", |_: &mut Registry| {
            LAST_RUNS.set(LAST_RUNS.get() + 1)
        });
        ctx.capability(
            CapabilityDesc::new("victim.spawn", Effects::Mutating),
            |app, _| Ok(json!({ "entity": app.registry.spawn_empty().to_bits() })),
        )?;
        ctx.capability(
            CapabilityDesc::new("victim.get", Effects::ReadOnly),
            |_, _| Ok(json!(LAST_RUNS.get())),
        )
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(Caller).unwrap();
    app.add_module(Victim).unwrap();
    app
}

fn ask(_: &mut App, id: &str, args: Value) {
    ASKS.with_borrow_mut(|a| a.push((id.into(), args)));
}

fn answers(_: &mut App) -> Vec<(u64, Result<Value, CapError>)> {
    ANSWERS.take()
}

#[test]
fn an_invocation_queued_in_a_frame_runs_after_it_and_its_result_is_read_the_next_frame() {
    let mut app = app();
    ask(&mut app, "victim.get", json!({}));
    app.update();
    assert!(answers(&mut app).is_empty());

    app.update();
    let tickets = TICKETS.with_borrow(|t| t.clone());
    // The capability ran after `Last` of the first frame, which had counted one run.
    assert_eq!(answers(&mut app), vec![(tickets[0], Ok(json!(1)))]);
}

#[test]
fn invocations_queued_after_a_restore_that_rewound_the_queue_still_run() {
    let mut app = app();
    let saved = app.invoke("ecs.snapshot.save", json!({ "channels": true }));
    let snapshot = saved.unwrap()["snapshot"].clone();
    for _ in 0..3 {
        invoke_async(&mut app.registry, "victim.spawn", json!({})).unwrap();
    }
    app.update();
    app.invoke("ecs.snapshot.restore", json!({ "snapshot": snapshot }))
        .unwrap();
    let ticket = invoke_async(&mut app.registry, "victim.spawn", json!({})).unwrap();
    assert_eq!(results_of_next_frame(&mut app), vec![ticket]);
}

/// The tickets the invoke boundary answers in the next frame.
fn results_of_next_frame(app: &mut App) -> Vec<u64> {
    let results = app.registry.channel_id(InvokeResult::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(results);
    app.update();
    let events = app.registry.read_events(&mut cursor).unwrap();
    events.map(|e| invoke_result(&e).0).collect()
}

#[test]
fn invocations_queued_in_a_restored_snapshot_do_not_run() {
    let mut saved = app();
    invoke_async(&mut saved.registry, "victim.spawn", json!({})).unwrap();
    let snapshot = saved.invoke("ecs.snapshot.save", json!({ "channels": true }));
    let mut app = app();
    app.invoke(
        "ecs.snapshot.restore",
        json!({ "snapshot": snapshot.unwrap()["snapshot"] }),
    )
    .unwrap();
    assert_eq!(results_of_next_frame(&mut app), Vec::<u64>::new());
}

#[test]
fn invocations_run_in_queue_order_and_each_gets_its_own_ticket() {
    let mut app = app();
    ask(&mut app, "victim.spawn", json!({}));
    ask(&mut app, "victim.get", json!({}));
    app.update();
    app.update();
    let got = answers(&mut app);
    let tickets = TICKETS.with_borrow(|t| t.clone());
    assert_eq!(got.iter().map(|a| a.0).collect::<Vec<_>>(), tickets);
    assert_ne!(tickets[0], tickets[1]);
    assert!(got[0].1.as_ref().unwrap()["entity"].is_u64());
}

#[test]
fn a_failing_invocation_posts_its_error() {
    let mut app = app();
    ask(&mut app, "victim.gte", json!({}));
    ask(&mut app, "ecs.snapshot.restore", json!({}));
    app.update();
    app.update();
    let got = answers(&mut app);
    let Err(CapError::Unknown { id, suggestions }) = &got[0].1 else {
        panic!("{:?}", got[0]);
    };
    assert_eq!(id, "victim.gte");
    assert!(suggestions.contains(&"victim.get".to_string()));
    assert!(matches!(&got[1].1, Err(CapError::InvalidArgs(m)) if m.contains("snapshot")));
}

#[test]
fn disabling_a_module_from_a_capability_takes_effect_after_the_frame() {
    let mut app = app();
    ask(&mut app, "module.disable", json!({ "name": "test.victim" }));
    app.update();
    // The victim's `Last` system ran in the frame that asked.
    assert_eq!(LAST_RUNS.get(), 1);
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Disabled));

    app.update();
    assert_eq!(LAST_RUNS.get(), 1);
    let got = answers(&mut app);
    assert_eq!(
        got[0].1,
        Ok(json!({ "name": "test.victim", "state": "disabled" }))
    );
}

#[test]
fn a_catalog_request_is_answered_with_the_catalog() {
    let mut app = app();
    ask(&mut app, "catalog", Value::Null);
    app.update();
    app.update();
    assert_eq!(answers(&mut app)[0].1, Ok(app.catalog_json()));
}

#[test]
fn the_catalog_version_is_registry_data_updated_each_frame() {
    let mut app = app();
    app.update();
    assert_eq!(catalog_version(&app.registry), app.catalog_version());

    app.disable_module("test.victim").unwrap();
    app.update();
    assert_eq!(catalog_version(&app.registry), app.catalog_version());
}
