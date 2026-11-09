//! `luna.physics` runs in the `Fixed` stage after `fixed.gameplay`: once per fixed step, with
//! gameplay before it and transform propagation after its sync-out, so gameplay ordered after
//! `luna.physics.events` sees this step's poses.

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{CORE, Entity, FixedTime, QueryState, Stage, SystemDesc, Time};
use luna_physics_module::{MotionType, PhysicsModule, RigidBody, ShapeDesc};
use luna_scene::{SceneModule, Transform};
use serde_json::{Value, json};

thread_local! {
    /// The ball's height each time the gameplay system ran (each test runs on its own thread).
    static SEEN: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A gameplay module with one unconstrained `Fixed` system that records the ball's height.
struct Gameplay(Entity);

impl Module for Gameplay {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.watch", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let ball = self.0;
        let desc = SystemDesc {
            exclusive: true,
            ..SystemDesc::new("game.watch.ball", Stage::Fixed)
        };
        ctx.system(desc, move |w, _: &mut QueryState| {
            let y = w.get::<Transform>(ball).unwrap().translation[1];
            SEEN.with_borrow_mut(|s| s.push(y));
        })?;
        Ok(())
    }
}

/// Scene, physics and a ball 3 m up watched by gameplay.
fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    let s = ShapeDesc::Sphere { radius: 0.5 }
        .spawn(&mut app.world)
        .unwrap();
    let ball = app.world.spawn((
        Transform::from_translation([0.0, 3.0, 0.0]),
        RigidBody::new(s, MotionType::Dynamic),
    ));
    SEEN.take();
    app.add_module(Gameplay(ball)).unwrap();
    (app, ball)
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn seen(app: &mut App) -> Vec<f32> {
    let _ = app;
    SEEN.take()
}

fn fixed_step(app: &mut App) -> u64 {
    let core = app.world.singleton(CORE);
    app.world.get::<FixedTime>(core).map_or(0, |f| f.step)
}

fn set_frame_time(app: &mut App, seconds: f64) {
    let core = app.world.singleton(CORE);
    app.world.insert(
        core,
        (Time {
            delta: seconds,
            ..Time::default()
        },),
    );
}

#[test]
fn physics_runs_after_fixed_gameplay_in_label_order_and_propagation_follows_sync_out() {
    let (mut app, _) = app();
    let list = invoke(&mut app, "schedule.list", json!({}));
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
    assert_eq!(
        names,
        [
            "game.watch.ball",
            "luna.physics.sync_in",
            "luna.physics.step",
            "luna.physics.sync_out",
            "luna.scene.propagate",
            "luna.physics.events",
        ]
    );
}

#[test]
fn every_fixed_step_of_a_frame_steps_physics_once_between_gameplay_runs() {
    let (mut app, _) = app();
    app.update();
    seen(&mut app);
    set_frame_time(&mut app, 0.05);
    app.update();
    let ys = seen(&mut app);
    assert_eq!(ys.len(), 3, "50 ms holds three 1/60 s steps");
    assert!(
        ys[0] > ys[1] && ys[1] > ys[2],
        "gameplay sees the ball fall a step at a time: {ys:?}"
    );
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["steps"], 4);
}

#[test]
fn pausing_physics_stops_the_body_while_the_fixed_steps_go_on() {
    let (mut app, ball) = app();
    invoke(&mut app, "physics.pause", json!({"paused": true}));
    let step = fixed_step(&mut app);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(fixed_step(&mut app), step + 5);
    assert_eq!(seen(&mut app), [3.0; 5]);
    assert_eq!(
        app.world.get::<Transform>(ball).unwrap().translation[1],
        3.0
    );
}

#[test]
fn the_step_capability_runs_whole_fixed_steps_through_the_schedule() {
    let (mut app, ball) = app();
    invoke(&mut app, "physics.pause", json!({"paused": true}));
    let step = fixed_step(&mut app);
    let out = invoke(&mut app, "physics.step", json!({"steps": 4}));
    assert_eq!(out["steps"], 4);
    assert_eq!(fixed_step(&mut app), step + 4);
    let ys = seen(&mut app);
    assert_eq!(ys.len(), 4, "gameplay ran once per step");
    assert!(ys[3] < ys[0], "{ys:?}");
    assert!(app.world.get::<Transform>(ball).unwrap().translation[1] < ys[3]);
    // Still paused afterwards.
    let y = app.world.get::<Transform>(ball).unwrap().translation[1];
    app.update();
    assert_eq!(app.world.get::<Transform>(ball).unwrap().translation[1], y);
}

#[test]
fn set_settings_reads_and_writes_the_fixed_clock() {
    let (mut app, _) = app();
    let out = invoke(
        &mut app,
        "physics.settings.set",
        json!({"fixed_dt": 0.01, "max_steps_per_frame": 2}),
    );
    assert_eq!(out["fixed_dt"], 0.01);
    assert_eq!(out["max_steps_per_frame"], 2);
    let core = app.world.singleton(CORE);
    let ft = *app.world.get::<FixedTime>(core).unwrap();
    assert_eq!((ft.dt, ft.max_steps_per_frame), (0.01, 2));
    set_frame_time(&mut app, 0.05);
    app.update();
    assert_eq!(seen(&mut app).len(), 2, "at most two steps a frame");
}

#[test]
fn a_rigid_body_under_a_parent_gets_no_body() {
    let (mut app, ball) = app();
    let parent = app
        .world
        .spawn((Transform::from_translation([5.0, 0.0, 0.0]),));
    let s = app.world.get::<RigidBody>(ball).unwrap().shape;
    let child = app
        .world
        .spawn((Transform::IDENTITY, RigidBody::new(s, MotionType::Dynamic)));
    app.world.attach(child, parent, None).unwrap();
    app.update();
    let id = app.world.get::<luna_physics_module::PhysicsBody>(child);
    assert_eq!(id.map(|b| b.id), Some(0));
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 1);
}

#[test]
fn a_rigid_body_under_a_parent_without_a_transform_gets_a_body() {
    let (mut app, ball) = app();
    // A grouping node, as the root of a loaded scene: its children's poses are their own.
    let group = app.world.spawn_empty();
    let s = app.world.get::<RigidBody>(ball).unwrap().shape;
    let child = app.world.spawn((
        Transform::from_translation([5.0, 3.0, 0.0]),
        RigidBody::new(s, MotionType::Dynamic),
    ));
    app.world.attach(child, group, None).unwrap();
    app.update();
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 2);
    let y = app.world.get::<Transform>(child).unwrap().translation[1];
    assert!(y < 3.0, "it falls ({y})");
}
