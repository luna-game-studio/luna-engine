//! Contact and trigger records in the `ContactEvent` and `TriggerEvent` channels.

mod common;

use luna_app::App;
use luna_ecs::{Entity, EventCursor};
use luna_physics_module::{
    ContactEvent, MotionType, PhysicsModule, RigidBody, ShapeDesc, TriggerEvent, Velocity,
};
use luna_scene::Transform;
use serde_json::{Value, json};

const CONTACTS: &str = "luna-physics-module::ContactEvent";
const TRIGGERS: &str = "luna-physics-module::TriggerEvent";

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

fn shape(app: &mut App, desc: ShapeDesc) -> Entity {
    desc.spawn(&mut app.world).unwrap()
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

/// Every event `channel` keeps, oldest first: the step it was sent in and its record as JSON.
fn events(app: &mut App, channel: &str) -> Vec<(u64, Value)> {
    let w = &app.world;
    let id = w.channel_id(channel).unwrap();
    let desc = &w.channel_desc(id).unwrap().record;
    let mut cursor = EventCursor {
        channel: id,
        next: 0,
    };
    loop {
        // A channel that dropped its oldest events moves the cursor to the oldest it kept.
        if let Ok(events) = w.read_events(&mut cursor) {
            break events
                .map(|e| (e.step, luna_app::reflect::read(w, desc, e.record).unwrap()))
                .collect();
        }
    }
}

/// The records of `channel`, oldest first.
fn records(app: &mut App, channel: &str) -> Vec<Value> {
    events(app, channel).into_iter().map(|(_, r)| r).collect()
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
    assert_eq!(
        (&r["entity1"], &r["entity2"]),
        (&json!(bits(ground)), &json!(bits(ball)))
    );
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

/// A static 2 x 2 x 2 sensor box around the origin.
fn sensor(app: &mut App, events: u32) -> Entity {
    let s = shape(
        app,
        ShapeDesc::Box {
            half_extents: [1.0, 1.0, 1.0],
        },
    );
    app.world.spawn((
        Transform::from_translation([0.0, 0.0, 0.0]),
        RigidBody {
            sensor: true,
            events,
            ..RigidBody::new(s, MotionType::Static)
        },
    ))
}

#[test]
fn a_ball_falling_through_a_sensor_enters_and_exits_it() {
    let mut app = app();
    let sensor = sensor(&mut app, 0);
    let ball = ball(&mut app, [0.0, 2.0, 0.0], 0);
    run(&mut app, 90);
    assert!(records(&mut app, CONTACTS).is_empty());
    let r = records(&mut app, TRIGGERS);
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[0]["kind"], TriggerEvent::ENTERED);
    assert_eq!(r[1]["kind"], TriggerEvent::EXITED);
    for r in &r {
        assert_eq!(
            (&r["sensor"], &r["other"]),
            (&json!(bits(sensor)), &json!(bits(ball)))
        );
    }
    assert!(r[0]["step"].as_u64() < r[1]["step"].as_u64());
}

#[test]
fn a_sensor_that_opts_out_sends_no_triggers() {
    let mut app = app();
    sensor(&mut app, RigidBody::NO_TRIGGERS);
    ball(&mut app, [0.0, 2.0, 0.0], 0);
    run(&mut app, 90);
    assert!(records(&mut app, TRIGGERS).is_empty());
}

#[test]
fn turning_contacts_on_for_a_live_body_starts_its_records() {
    let mut app = app();
    ground(&mut app, 0);
    let ball = ball(&mut app, [0.0, 1.0, 0.0], 0);
    app.update();
    app.world.get_mut::<RigidBody>(ball).unwrap().events = RigidBody::CONTACTS;
    run(&mut app, 30);
    assert_eq!(records(&mut app, CONTACTS).len(), 1);
}

#[test]
fn records_keep_coming_after_the_module_is_disabled_and_enabled() {
    let mut app = app();
    ground(&mut app, 0);
    ball(&mut app, [0.0, 1.0, 0.0], RigidBody::CONTACTS);
    app.update();
    app.disable_module(luna_physics_module::PHYSICS).unwrap();
    app.enable_module(luna_physics_module::PHYSICS).unwrap();
    run(&mut app, 30);
    assert_eq!(records(&mut app, CONTACTS).len(), 1);
}

#[test]
fn a_contact_rolled_back_to_touching_ends_again() {
    let mut app = app();
    ground(&mut app, 0);
    let ball = ball(&mut app, [0.0, 1.0, 0.0], RigidBody::CONTACTS);
    run(&mut app, 30);
    let saved = luna_physics_module::save_state(&app.world).unwrap();
    let lift = |app: &mut App| {
        app.world.get_mut::<Transform>(ball).unwrap().translation = [0.0, 5.0, 0.0];
        run(app, 2);
    };
    lift(&mut app);
    luna_physics_module::restore_state(&mut app.world, &saved).unwrap();
    lift(&mut app);
    let kinds: Vec<Value> = records(&mut app, CONTACTS)
        .iter()
        .map(|r| r["kind"].clone())
        .collect();
    assert_eq!(
        kinds,
        [
            ContactEvent::BEGAN,
            ContactEvent::ENDED,
            ContactEvent::ENDED
        ]
        .map(|k| json!(k))
    );
}

/// Every record a pile of balls dropped on the ground and through a sensor sends in `frames`
/// frames on a pool of `threads` threads.
fn pile_records(threads: usize, frames: u32) -> (Vec<Value>, Vec<Value>) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let mut app = app();
        ground(&mut app, 0);
        sensor(&mut app, 0);
        for i in 0..400 {
            let x = (i % 7) as f32 * 0.9 - 3.0;
            let z = (i / 7 % 7) as f32 * 0.9 - 3.0;
            let y = 2.0 + (i / 49) as f32 * 1.1;
            let events = if i % 3 == 0 { 0 } else { RigidBody::CONTACTS };
            ball(&mut app, [x, y, z], events);
        }
        run(&mut app, frames);
        (records(&mut app, CONTACTS), records(&mut app, TRIGGERS))
    })
}

#[test]
fn records_are_identical_at_one_and_eight_threads() {
    let one = pile_records(1, 120);
    let eight = pile_records(8, 120);
    assert!(one.0.len() > 400, "{} contact records", one.0.len());
    assert!(!one.1.is_empty());
    assert!(one == eight, "the records differ between 1 and 8 threads");
}

#[test]
fn records_carry_the_fixed_step_they_were_sent_in() {
    let mut app = app();
    ground(&mut app, 0);
    ball(&mut app, [0.0, 0.6, 0.0], RigidBody::CONTACTS);
    // Fixed steps go on while physics is paused, so its own step count falls behind.
    common::settings(&mut app).paused = true;
    run(&mut app, 5);
    common::settings(&mut app).paused = false;
    run(&mut app, 30);
    let (step, record) = &events(&mut app, CONTACTS)[0];
    assert_eq!(record["kind"], ContactEvent::BEGAN);
    assert_eq!(record["step"], *step);
    assert!(*step > 5, "{step}");
}
