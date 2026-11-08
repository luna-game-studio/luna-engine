//! Contact and trigger records in the `ContactEvent` and `TriggerEvent` channels.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::{
    ContactEvent, MotionType, PhysicsModule, PhysicsShapes, RigidBody, ShapeDesc, Velocity,
};
use luna_renderer::Transform;
use serde_json::{Value, json};

const CONTACTS: &str = "luna-physics-module::ContactEvent";
const TRIGGERS: &str = "luna-physics-module::TriggerEvent";

fn app() -> App {
    let mut app = App::new();
    app.add_module(PhysicsModule).unwrap();
    app
}

fn shape(app: &mut App, desc: ShapeDesc) -> u32 {
    app.world
        .resource_mut::<PhysicsShapes>()
        .unwrap()
        .add_desc(desc)
        .unwrap()
}

/// A static 20 x 1 x 20 box whose top is at y = 0.
fn ground(app: &mut App, events: u32) -> Entity {
    let s = shape(
        app,
        ShapeDesc::Box {
            half_extents: [10.0, 0.5, 10.0],
        },
    );
    app.world.spawn((
        Transform::from_translation([0.0, -0.5, 0.0]),
        RigidBody {
            events,
            ..RigidBody::new(s, MotionType::Static)
        },
    ))
}

fn ball(app: &mut App, at: [f32; 3], events: u32) -> Entity {
    let s = shape(app, ShapeDesc::Sphere { radius: 0.5 });
    app.world.spawn((
        Transform::from_translation(at),
        RigidBody {
            events,
            ..RigidBody::new(s, MotionType::Dynamic)
        },
        Velocity::default(),
    ))
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

/// The records of `channel` as `ecs.events` reports them.
fn records(app: &mut App, channel: &str) -> Vec<Value> {
    let out = app
        .invoke("ecs.events", json!({ "channel": channel, "limit": 100000 }))
        .unwrap();
    out["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["record"].clone())
        .collect()
}

fn bits(e: Entity) -> u64 {
    e.to_bits()
}

#[test]
fn a_ball_that_reports_contacts_begins_and_ends_touching_the_ground() {
    let mut app = app();
    let ground = ground(&mut app, 0);
    let ball = ball(&mut app, [0.0, 1.0, 0.0], RigidBody::CONTACTS);
    run(&mut app, 30);
    let began = records(&mut app, CONTACTS);
    assert_eq!(began.len(), 1, "{began:?}");
    let r = &began[0];
    assert_eq!(r["kind"], ContactEvent::BEGAN);
    assert_eq!(r["entity1"], bits(ground));
    assert_eq!(r["entity2"], bits(ball));
    assert!(r["step"].as_u64().unwrap() > 0);
    // Seen from the ground: the normal moves the ball up out of it.
    assert!(r["normal"][1].as_f64().unwrap() > 0.9, "{r}");
    assert!(r["point"][1].as_f64().unwrap().abs() < 0.05, "{r}");
    assert!(r["relative_speed"].as_f64().unwrap() > 0.5, "{r}");

    app.world.despawn(ball);
    run(&mut app, 2);
    let all = records(&mut app, CONTACTS);
    assert_eq!(all.len(), 2, "{all:?}");
    let r = &all[1];
    assert_eq!(r["kind"], ContactEvent::ENDED);
    assert_eq!((&r["entity1"], &r["entity2"]), (&json!(bits(ground)), &json!(bits(ball))));
}

#[test]
fn bodies_without_the_flag_send_no_records() {
    let mut app = app();
    ground(&mut app, 0);
    ball(&mut app, [0.0, 1.0, 0.0], 0);
    run(&mut app, 60);
    assert!(records(&mut app, CONTACTS).is_empty());
    assert!(records(&mut app, TRIGGERS).is_empty());
}
