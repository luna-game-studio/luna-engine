//! The `luna.physics` module through the App: bodies as components, the fixed step and the
//! transform sync.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::{
    MotionType, PhysicsBody, PhysicsModule, PhysicsShapes, RigidBody, ShapeDesc, Velocity,
};
use luna_renderer::Transform;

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
fn ground(app: &mut App) -> Entity {
    let s = shape(
        app,
        ShapeDesc::Box {
            half_extents: [10.0, 0.5, 10.0],
        },
    );
    app.world.spawn((
        Transform::from_translation([0.0, -0.5, 0.0]),
        RigidBody::new(s, MotionType::Static),
    ))
}

fn ball(app: &mut App, at: [f32; 3]) -> Entity {
    let s = shape(app, ShapeDesc::Sphere { radius: 0.5 });
    app.world.spawn((
        Transform::from_translation(at),
        RigidBody::new(s, MotionType::Dynamic),
    ))
}

fn y(app: &App, e: Entity) -> f32 {
    app.world.get::<Transform>(e).unwrap().translation[1]
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

#[test]
fn a_dynamic_body_falls_onto_a_static_ground_and_comes_to_rest() {
    let mut app = app();
    ground(&mut app);
    let ball = ball(&mut app, [0.0, 3.0, 0.0]);
    run(&mut app, 10);
    assert!(y(&app, ball) < 2.9, "falling: y = {}", y(&app, ball));
    assert!(app.world.get::<Velocity>(ball).unwrap().linear[1] < -1.0);
    run(&mut app, 170);
    assert!(
        (y(&app, ball) - 0.5).abs() < 0.03,
        "resting: y = {}",
        y(&app, ball)
    );
    assert!(app.world.get::<PhysicsBody>(ball).unwrap().id != 0);
}

fn stat(app: &mut App, key: &str) -> u64 {
    app.invoke("physics.stats", serde_json::json!({})).unwrap()[key]
        .as_u64()
        .unwrap()
}

#[test]
fn despawning_an_entity_or_removing_its_rigid_body_removes_the_body() {
    let mut app = app();
    ground(&mut app);
    let a = ball(&mut app, [0.0, 3.0, 0.0]);
    let b = ball(&mut app, [3.0, 3.0, 0.0]);
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 3);
    app.world.despawn(a);
    app.world.remove::<RigidBody>(b);
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 1);
    assert!(app.world.get::<PhysicsBody>(b).is_none());
}

#[test]
fn removing_physics_body_rebuilds_the_body_from_the_changed_rigid_body() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    app.update();
    let first = app.world.get::<PhysicsBody>(b).unwrap().id;
    app.world.get_mut::<RigidBody>(b).unwrap().gravity_factor = 0.0;
    app.world.get_mut::<Velocity>(b).unwrap().linear = [0.0; 3];
    app.world.remove::<PhysicsBody>(b);
    app.update();
    let y0 = y(&app, b);
    run(&mut app, 10);
    assert_ne!(app.world.get::<PhysicsBody>(b).unwrap().id, first);
    assert_eq!(stat(&mut app, "bodies"), 1);
    assert_eq!(y(&app, b), y0, "no gravity on the rebuilt body");
}

#[test]
fn a_velocity_set_on_the_entity_is_applied_to_the_body() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 0.0, 0.0]);
    app.world.get_mut::<RigidBody>(b).unwrap().gravity_factor = 0.0;
    app.world.insert(
        b,
        (Velocity {
            linear: [2.0, 0.0, 0.0],
            angular: [0.0; 3],
        },),
    );
    run(&mut app, 30);
    let x = app.world.get::<Transform>(b).unwrap().translation[0];
    assert!((x - 1.0).abs() < 0.02, "half a second at 2 m/s: x = {x}");
    app.world.get_mut::<Velocity>(b).unwrap().linear = [0.0, 0.0, -4.0];
    run(&mut app, 15);
    let z = app.world.get::<Transform>(b).unwrap().translation[2];
    assert!((z + 1.0).abs() < 0.02, "a quarter second at 4 m/s: z = {z}");
}

#[test]
fn moving_a_transform_places_a_dynamic_body_there() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.5, 0.0]);
    app.update();
    app.world.get_mut::<Transform>(b).unwrap().translation = [4.0, 5.0, 0.0];
    app.update();
    let t = app.world.get::<Transform>(b).unwrap().translation;
    assert!(
        (t[0] - 4.0).abs() < 1e-4 && t[1] < 5.0 && t[1] > 4.9,
        "{t:?}"
    );
}

#[test]
fn a_moved_kinematic_body_reaches_the_new_pose_in_one_step_and_stops() {
    let mut app = app();
    let s = shape(
        &mut app,
        ShapeDesc::Box {
            half_extents: [1.0, 0.1, 1.0],
        },
    );
    let k = app.world.spawn((
        Transform::from_translation([0.0, 1.0, 0.0]),
        RigidBody::new(s, MotionType::Kinematic),
    ));
    app.update();
    app.world.get_mut::<Transform>(k).unwrap().translation = [0.6, 1.0, 0.0];
    app.update();
    let v = app.world.get::<Velocity>(k).unwrap().linear;
    let x = app.world.get::<Transform>(k).unwrap().translation[0];
    assert!((x - 0.6).abs() < 1e-4, "x = {x}");
    assert_eq!(v, [0.0; 3], "stopped after reaching the pose");
    run(&mut app, 5);
    assert!((app.world.get::<Transform>(k).unwrap().translation[0] - 0.6).abs() < 1e-4);
}

#[test]
fn sleeping_bodies_are_not_written_again() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.6, 0.0]);
    run(&mut app, 120);
    assert_eq!(stat(&mut app, "active_bodies"), 0, "the ball fell asleep");
    let id = app.world.component_id::<Transform>().unwrap();
    let tick = app.world.changed_tick(b, id).unwrap();
    assert_eq!(app.world.get::<Velocity>(b).unwrap().linear, [0.0; 3]);
    run(&mut app, 5);
    assert_eq!(app.world.changed_tick(b, id).unwrap(), tick);
}

#[test]
fn disabling_and_enabling_the_module_continues_the_simulation_exactly() {
    let scene = |app: &mut App| {
        ground(app);
        let mut bodies: Vec<Entity> = (0..5)
            .map(|i| ball(app, [0.3 * i as f32, 1.0 + 1.1 * i as f32, 0.0]))
            .collect();
        // Shapes whose inertia is not uniform, tumbling in.
        for (i, desc) in [
            ShapeDesc::Box {
                half_extents: [0.7, 0.2, 0.3],
            },
            ShapeDesc::Capsule {
                half_height: 0.4,
                radius: 0.2,
            },
        ]
        .into_iter()
        .enumerate()
        {
            let s = shape(app, desc);
            let mut t = Transform::from_translation([2.0 + i as f32, 2.0, 0.5]);
            t.rotation = [0.3, 0.1, 0.2, 0.927];
            bodies.push(app.world.spawn((
                t,
                RigidBody::new(s, MotionType::Dynamic),
                Velocity {
                    linear: [0.0; 3],
                    angular: [1.0, 2.0, 3.0],
                },
            )));
        }
        bodies
    };
    let mut straight = app();
    let balls = scene(&mut straight);
    run(&mut straight, 60);

    let mut paused = app();
    let same = scene(&mut paused);
    run(&mut paused, 30);
    paused.disable_module("luna.physics").unwrap();
    assert!(
        paused
            .world
            .resource::<luna_physics_module::PhysicsSnapshot>()
            .is_some()
    );
    run(&mut paused, 10);
    paused.enable_module("luna.physics").unwrap();
    run(&mut paused, 30);
    for (a, b) in balls.iter().zip(&same) {
        assert_eq!(
            straight.world.get::<Transform>(*a),
            paused.world.get::<Transform>(*b)
        );
    }
}

#[test]
fn frame_time_runs_fixed_steps_and_a_long_frame_runs_at_most_four() {
    let mut app = app();
    let mut time = luna_platform::Time::new(luna_platform::Instant::now());
    time.delta = std::time::Duration::from_millis(50);
    app.world.insert_resource(time);
    app.update();
    assert_eq!(stat(&mut app, "steps"), 3);
    app.world
        .resource_mut::<luna_platform::Time>()
        .unwrap()
        .delta = std::time::Duration::from_secs(1);
    app.update();
    assert_eq!(stat(&mut app, "steps"), 7);
}

#[test]
fn a_rigid_body_with_an_unknown_shape_gets_no_body() {
    let mut app = app();
    let e = app
        .world
        .spawn((Transform::IDENTITY, RigidBody::new(99, MotionType::Dynamic)));
    app.update();
    assert_eq!(app.world.get::<PhysicsBody>(e).unwrap().id, 0);
    assert_eq!(stat(&mut app, "bodies"), 0);
}

fn translations(app: &App, entities: &[Entity]) -> Vec<[f32; 3]> {
    entities
        .iter()
        .map(|&e| app.world.get::<Transform>(e).unwrap().translation)
        .collect()
}

#[test]
fn restoring_a_saved_state_rolls_bodies_and_entities_back_and_replays_exactly() {
    let mut app = app();
    ground(&mut app);
    let balls: Vec<Entity> = (0..4)
        .map(|i| ball(&mut app, [0.3 * i as f32, 1.0 + 1.1 * i as f32, 0.0]))
        .collect();
    run(&mut app, 20);
    let at_save = translations(&app, &balls);
    let saved = luna_physics_module::save_state(&app.world).unwrap();
    let replay = |app: &mut App| {
        (0..40)
            .map(|_| {
                app.update();
                translations(app, &balls)
            })
            .collect::<Vec<_>>()
    };
    let first = replay(&mut app);
    assert_ne!(translations(&app, &balls), at_save);

    luna_physics_module::restore_state(&mut app.world, &saved).unwrap();
    assert_eq!(translations(&app, &balls), at_save);
    assert_eq!(replay(&mut app), first);
}

#[test]
fn restoring_a_state_fails_when_its_bodies_are_gone() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    run(&mut app, 2);
    let saved = luna_physics_module::save_state(&app.world).unwrap();
    app.world.despawn(b);
    app.update();
    assert!(luna_physics_module::restore_state(&mut app.world, &saved).is_err());
    assert!(luna_physics_module::restore_state(&mut app.world, &saved[..3]).is_err());
}

#[test]
fn a_body_despawned_while_disabled_is_gone_after_enabling_and_settings_survive() {
    let mut app = app();
    ground(&mut app);
    let a = ball(&mut app, [0.0, 2.0, 0.0]);
    let b = ball(&mut app, [3.0, 2.0, 0.0]);
    run(&mut app, 5);
    app.invoke(
        "physics.set_settings",
        serde_json::json!({"num_velocity_steps": 17}),
    )
    .unwrap();
    app.invoke(
        "physics.set_gravity",
        serde_json::json!({"gravity": [0.0, -3.0, 0.0]}),
    )
    .unwrap();
    app.disable_module("luna.physics").unwrap();
    app.world.despawn(a);
    app.enable_module("luna.physics").unwrap();
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 2);
    let settings = app
        .invoke("physics.set_settings", serde_json::json!({}))
        .unwrap();
    assert_eq!(settings["num_velocity_steps"], 17);
    assert_eq!(settings["gravity"], serde_json::json!([0.0, -3.0, 0.0]));
    let y0 = y(&app, b);
    run(&mut app, 5);
    assert!(y(&app, b) < y0, "still falling");
}
