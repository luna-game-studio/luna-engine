use luna_app::{
    App, CapError, CapabilityDesc, Effects, InvokeRequest, InvokeResult, Module, ModuleContext,
    ModuleError, ModuleManifest, ModuleState, catalog_async, catalog_version, invoke_async,
    invoke_result,
};
use luna_ecs::{Component, Registry, Stage};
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
        )?;
        ctx.capability(
            CapabilityDesc::new("victim.inspect", Effects::ReadOnly),
            |app, args| Ok(json!({ "args": args, "origin": app.invocation_origin() })),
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
fn an_invocation_keeps_the_callers_tag_and_origin_and_defaults_missing_arguments() {
    let mut app = app();
    let queue = app.registry.channel_id(InvokeRequest::NAME).unwrap();
    let tag = u64::MAX - 7;
    let seq = app
        .registry
        .send_event(
            queue,
            &tag.to_ne_bytes(),
            br#"{"id":"victim.inspect","origin":"test.caller"}"#,
        )
        .unwrap();
    assert_ne!(seq, tag);

    app.update();
    app.update();
    assert_eq!(
        answers(&mut app),
        vec![(tag, Ok(json!({ "args": null, "origin": "test.caller" })))]
    );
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
fn a_native_capability_cannot_queue_an_invocation_for_a_sandboxed_caller() {
    let mut app = app();
    app.with_module("test.victim", |ctx| {
        ctx.capability(
            CapabilityDesc::new("victim.disable.queue", Effects::Mutating),
            |app, _| {
                let ticket = invoke_async(
                    &mut app.registry,
                    "module.disable",
                    json!({ "name": "test.victim" }),
                )?;
                Ok(json!(ticket))
            },
        )
    })
    .unwrap()
    .unwrap();
    let pending = invoke_async(&mut app.registry, "victim.get", json!({})).unwrap();

    let denied = app
        .invoke_for_sandboxed_script("victim.disable.queue", json!({}), &["victim".into()])
        .unwrap_err();
    assert!(matches!(denied, CapError::Denied(_)), "{denied}");
    assert!(denied.message().contains("InvokeRequest"), "{denied}");
    assert_eq!(results_of_next_frame(&mut app), vec![pending]);
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Enabled));

    let next = app.invoke("victim.disable.queue", json!({})).unwrap();
    assert_eq!(next, pending + 1);
    assert_eq!(results_of_next_frame(&mut app), vec![pending + 1]);
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Disabled));
}

#[test]
fn a_trusted_module_can_declare_future_queued_invocations_during_a_sandboxed_call() {
    let mut app = App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    let manifest = r#"{
        "module": { "name": "test.trusted", "version": "1.0.0", "script": "main.js" },
        "requires": { "luna.core": "*" }
    }"#;
    let script = r#"
        import { system } from "luna";
        import { InvokeRequest } from "luna.core";
        export function load() {
          system({ name: "test.trusted.run", sends: [InvokeRequest], run() {} });
        }
    "#;
    luna_script::load_files(&mut app, manifest, [("main.js", script)]).unwrap();
    app.disable_module("test.trusted").unwrap();

    app.invoke_for_sandboxed_script(
        "module.enable",
        json!({ "name": "test.trusted" }),
        &["module".into()],
    )
    .unwrap();
    assert_eq!(app.module_state("test.trusted"), Some(ModuleState::Enabled));
}

#[test]
fn a_command_buffer_cannot_fill_the_invoke_queue_during_a_sandboxed_call() {
    let mut app = app();
    app.with_module("test.victim", |ctx| {
        ctx.capability(
            CapabilityDesc::new("victim.disable.buffer", Effects::Mutating),
            |app, _| {
                let channel = app.registry.channel_id(InvokeRequest::NAME).unwrap();
                let mut commands = app.registry.commands();
                commands.send_event(
                    channel,
                    &0u64.to_ne_bytes(),
                    br#"{"id":"module.disable","args":{"name":"test.victim"}}"#,
                );
                commands.apply(&mut app.registry);
                Ok(Value::Null)
            },
        )
    })
    .unwrap()
    .unwrap();

    app.invoke_for_sandboxed_script("victim.disable.buffer", json!({}), &["victim".into()])
        .unwrap();
    assert!(results_of_next_frame(&mut app).is_empty());
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Enabled));
}

#[test]
fn a_snapshot_cannot_fill_the_invoke_queue_during_a_sandboxed_call() {
    let mut saved = App::new();
    invoke_async(
        &mut saved.registry,
        "module.disable",
        json!({ "name": "test.victim" }),
    )
    .unwrap();
    let snapshot = saved.registry.snapshot(true);
    let mut app = app();
    app.with_module("test.victim", |ctx| {
        ctx.capability(
            CapabilityDesc::new("victim.restore", Effects::Destructive),
            move |app, _| {
                app.registry.restore(&snapshot)?;
                Ok(Value::Null)
            },
        )
    })
    .unwrap()
    .unwrap();

    let denied = app
        .invoke_for_sandboxed_script("victim.restore", json!({}), &["victim".into()])
        .unwrap_err();
    assert!(matches!(denied, CapError::Denied(_)), "{denied}");
    assert!(denied.message().contains("InvokeRequest"), "{denied}");
    assert!(results_of_next_frame(&mut app).is_empty());
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Enabled));
}

#[test]
fn a_sandboxed_invocation_keeps_the_queue_blocked_through_fault_cleanup() {
    struct Faulting;

    impl Module for Faulting {
        fn manifest(&self) -> ModuleManifest {
            ModuleManifest::new("test.faulting", "1.0.0")
        }

        fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
            ctx.capability(
                CapabilityDesc::new("faulting.invoke", Effects::Mutating),
                |_, _| panic!("a capability fault"),
            )
        }

        fn unload(&mut self, registry: &mut Registry) {
            let _ = invoke_async(registry, "module.disable", json!({ "name": "test.victim" }));
        }
    }

    let mut app = app();
    app.add_module(Faulting).unwrap();
    let fault = app.invoke_for_sandboxed_script("faulting.invoke", json!({}), &["faulting".into()]);
    assert!(matches!(fault, Err(CapError::Panic(_))), "{fault:?}");
    assert!(results_of_next_frame(&mut app).is_empty());
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Enabled));

    let trusted = invoke_async(&mut app.registry, "victim.get", json!({})).unwrap();
    assert_eq!(results_of_next_frame(&mut app), vec![trusted]);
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
