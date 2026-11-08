use luna_app::{
    App, CapError, CapabilityDesc, Effects, InvokeResult, Module, ModuleContext, ModuleError,
    ModuleManifest, ModuleState, catalog_async, catalog_version, invoke_async, invoke_result,
};
use luna_ecs::{Component, Stage, World};
use serde_json::{Value, json};

#[derive(Default)]
struct Asks(Vec<(String, Value)>);

#[derive(Default)]
struct Tickets(Vec<u64>);

#[derive(Default)]
struct Answers(Vec<(u64, Result<Value, CapError>)>);

/// Queues the invocations in its `Asks` resource from an `Update` system and collects the
/// `InvokeResult` events it reads in `First`.
struct Caller;

impl Module for Caller {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.caller", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.insert_resource(Asks::default());
        world.insert_resource(Tickets::default());
        world.insert_resource(Answers::default());
        let results = world.channel_id(InvokeResult::NAME).unwrap();
        let mut cursor = world.channel_cursor(results);
        ctx.add_system(Stage::First, "test.caller.read", move |w: &mut World| {
            let read: Vec<_> = w
                .read_events(&mut cursor)
                .unwrap()
                .map(|e| invoke_result(&e))
                .collect();
            w.resource_mut::<Answers>().unwrap().0.extend(read);
        });
        ctx.add_system(Stage::Update, "test.caller.ask", |w: &mut World| {
            for (id, args) in std::mem::take(&mut w.resource_mut::<Asks>().unwrap().0) {
                let ticket = if id == "catalog" {
                    catalog_async(w)
                } else {
                    invoke_async(w, &id, args)
                };
                w.resource_mut::<Tickets>().unwrap().0.push(ticket.unwrap());
            }
        });
        Ok(())
    }
}

#[derive(Default)]
struct LastRuns(u32);

/// Counts the runs of its `Last` system.
struct Victim;

impl Module for Victim {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("test.victim", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().insert_resource(LastRuns::default());
        ctx.add_system(Stage::Last, "test.victim.count", |w: &mut World| {
            w.resource_mut::<LastRuns>().unwrap().0 += 1
        });
        ctx.capability(
            CapabilityDesc::new("victim.get", Effects::ReadOnly),
            |app, _| Ok(json!(app.world.resource::<LastRuns>().unwrap().0)),
        )
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(Caller).unwrap();
    app.add_module(Victim).unwrap();
    app
}

fn ask(app: &mut App, id: &str, args: Value) {
    app.world
        .resource_mut::<Asks>()
        .unwrap()
        .0
        .push((id.into(), args));
}

fn answers(app: &mut App) -> Vec<(u64, Result<Value, CapError>)> {
    std::mem::take(&mut app.world.resource_mut::<Answers>().unwrap().0)
}

#[test]
fn an_invocation_queued_in_a_frame_runs_after_it_and_its_result_is_read_the_next_frame() {
    let mut app = app();
    ask(&mut app, "victim.get", json!({}));
    app.update();
    assert!(answers(&mut app).is_empty());

    app.update();
    let tickets = app.world.resource::<Tickets>().unwrap().0.clone();
    // The capability ran after `Last` of the first frame, which had counted one run.
    assert_eq!(answers(&mut app), vec![(tickets[0], Ok(json!(1)))]);
}

#[test]
fn invocations_run_in_queue_order_and_each_gets_its_own_ticket() {
    let mut app = app();
    ask(&mut app, "ecs.spawn", json!({ "components": {} }));
    ask(&mut app, "victim.get", json!({}));
    app.update();
    app.update();
    let got = answers(&mut app);
    let tickets = app.world.resource::<Tickets>().unwrap().0.clone();
    assert_eq!(got.iter().map(|a| a.0).collect::<Vec<_>>(), tickets);
    assert_ne!(tickets[0], tickets[1]);
    assert!(got[0].1.as_ref().unwrap()["entity"].is_u64());
}

#[test]
fn a_failing_invocation_posts_its_error() {
    let mut app = app();
    ask(&mut app, "ecs.spawm", json!({}));
    ask(&mut app, "ecs.get", json!({}));
    app.update();
    app.update();
    let got = answers(&mut app);
    let Err(CapError::Unknown { id, suggestions }) = &got[0].1 else {
        panic!("{:?}", got[0]);
    };
    assert_eq!(id, "ecs.spawm");
    assert!(suggestions.contains(&"ecs.spawn".to_string()));
    assert!(matches!(&got[1].1, Err(CapError::InvalidArgs(m)) if m.contains("entity")));
}

#[test]
fn disabling_a_module_from_a_capability_takes_effect_after_the_frame() {
    let mut app = app();
    ask(&mut app, "module.disable", json!({ "name": "test.victim" }));
    app.update();
    // The victim's `Last` system ran in the frame that asked.
    assert_eq!(app.world.resource::<LastRuns>().unwrap().0, 1);
    assert_eq!(app.module_state("test.victim"), Some(ModuleState::Disabled));

    app.update();
    assert_eq!(app.world.resource::<LastRuns>().unwrap().0, 1);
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
fn the_catalog_version_is_world_data_updated_each_frame() {
    let mut app = app();
    app.update();
    assert_eq!(catalog_version(&app.world), app.catalog_version());

    app.disable_module("test.victim").unwrap();
    app.update();
    assert_eq!(catalog_version(&app.world), app.catalog_version());
}
