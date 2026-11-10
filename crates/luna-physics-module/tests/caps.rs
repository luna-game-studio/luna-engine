//! The `physics.*` capabilities, invoked as an agent would, and making bodies from Rust.

mod common;

use common::*;
use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_physics_module::character::create_character;
use luna_physics_module::joint::create_joint;
use luna_physics_module::{MotionType, ShapeDesc, remove_body, spawn_body};
use serde_json::{Value, json};

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

#[test]
fn physics_capabilities_pass_the_capability_check() {
    // Examples name entities (generation 1): 0 and 1 the luna.scene and luna.physics singletons,
    // 2 and 4 balls (their shapes 3 and 5), 6 a hinge, 7 a character, 9 a car (its wheels 11 to
    // 14), 15 a human ragdoll (parts 16 to 27, settings 28), 29 a cloth (settings 30).
    let fixture = || {
        let mut app = app();
        ball(&mut app, [0.0, 2.0, 0.0]);
        let b = ball(&mut app, [1.5, 2.0, 0.0]);
        let hinge = json!({"point1": [1.5, 3.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]});
        let joint = create_joint(&mut app.registry, "hinge", None, b, Some(&hinge)).unwrap();
        assert_eq!(joint.to_bits() as u32, 6);
        let character = json!({"position": [-3.0, 0.0, 0.0]});
        let c = create_character(&mut app.registry, &character).unwrap();
        assert_eq!(c.to_bits() as u32, 7);
        let id = |app: &mut App, cap: &str, args: Value| {
            invoke(app, cap, args)["entity"].as_u64().unwrap() as u32
        };
        let car = json!({"kind": "car", "position": [0.0, 1.0, 6.0]});
        assert_eq!(id(&mut app, "physics.vehicle.create", car), 9);
        let ragdoll = json!({"position": [6.0, 0.0, 0.0]});
        assert_eq!(id(&mut app, "physics.ragdoll.create", ragdoll), 15);
        let cloth = json!({"preset": "cloth", "position": [0.0, 4.0, -4.0]});
        assert_eq!(id(&mut app, "physics.soft.create", cloth), 29);
        // The state the restore example rolls back to.
        invoke(
            &mut app,
            "physics.state.save",
            json!({"name": "before_throw"}),
        );
        app
    };
    check_capabilities(fixture, "luna.physics").unwrap();
}

#[test]
fn a_spawned_ball_lands_on_the_ground() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 4.0, 0.0]);
    let stats = invoke(&mut app, "physics.stats", json!({}));
    assert_eq!(stats["bodies"], 2, "bodies exist right after spawning");
    run(&mut app, 180);
    assert!((translation(&app, b)[1] - 0.5).abs() < 0.03);
}

#[test]
fn stats_count_islands_and_contacts_of_awake_bodies() {
    let mut app = app();
    ground(&mut app);
    ball(&mut app, [-3.0, 1.0, 0.0]);
    ball(&mut app, [3.0, 1.0, 0.0]);
    ball(&mut app, [3.0, 2.1, 0.0]);
    run(&mut app, 40);
    let stats = invoke(&mut app, "physics.stats", json!({}));
    assert_eq!(stats["bodies"], 4);
    assert_eq!(stats["active_bodies"], 3);
    assert_eq!(stats["islands"], 2, "the lone ball and the stack of two");
    assert_eq!(
        stats["contacts"], 3,
        "two balls on the ground, one on another"
    );
    run(&mut app, 200);
    let asleep = invoke(&mut app, "physics.stats", json!({}));
    assert_eq!(
        (
            &asleep["active_bodies"],
            &asleep["islands"],
            &asleep["contacts"]
        ),
        (&json!(0), &json!(0), &json!(0))
    );
}

#[test]
fn spawn_body_rejects_bad_shapes_and_layers_and_spawns_nothing() {
    let mut app = app();
    let bad_layer = luna_physics_module::RigidBody {
        layer: 7,
        ..dynamic()
    };
    let dynamic_on_the_static_layer = luna_physics_module::RigidBody {
        layer: 0,
        ..dynamic()
    };
    for (shape, rb) in [
        (ShapeDesc::Sphere { radius: -1.0 }, dynamic()),
        (cube([1.0, 0.0, 1.0]), dynamic()),
        (sphere(1.0), bad_layer),
        (sphere(1.0), dynamic_on_the_static_layer),
    ] {
        let made = spawn_body(
            &mut app.registry,
            shape,
            rb,
            at([0.0; 3]),
            Default::default(),
        );
        assert!(made.is_err(), "{shape:?} {rb:?}");
    }
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 0);
}

#[test]
fn remove_body_removes_the_body_and_despawns_the_entity() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    app.update();
    remove_body(&mut app.registry, b).unwrap();
    assert!(!app.registry.contains(b));
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 0);
    assert!(remove_body(&mut app.registry, b).is_err());
}

#[test]
fn a_velocity_written_to_a_body_launches_it() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.5, 0.0]);
    run(&mut app, 30);
    let v = app.registry.get_mut::<luna_physics_module::Velocity>(b);
    v.unwrap().linear = [0.0, 5.0, 0.0];
    run(&mut app, 10);
    assert!(translation(&app, b)[1] > 1.0, "{:?}", translation(&app, b));
    assert_eq!(info(&mut app, b).motion_type, MotionType::Dynamic as u32);
}

#[test]
fn save_state_and_restore_state_roll_the_simulation_back_by_name() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 5.0, 0.0]);
    run(&mut app, 5);
    let saved = invoke(&mut app, "physics.state.save", json!({"name": "before"}));
    assert_eq!(saved["name"], "before");
    assert!(saved["bytes"].as_u64().unwrap() > 0);
    let at_save = translation(&app, b);
    run(&mut app, 30);
    assert_ne!(translation(&app, b), at_save);
    let restored = invoke(&mut app, "physics.state.restore", json!({"name": "before"}));
    assert_eq!(restored["name"], "before");
    assert_eq!(translation(&app, b), at_save);
    // The default name.
    invoke(&mut app, "physics.state.save", json!({}));
    invoke(&mut app, "physics.state.restore", json!({}));
    assert!(
        app.invoke("physics.state.restore", json!({"name": "nope"}))
            .is_err()
    );
}

#[test]
fn the_physics_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, "luna.physics").unwrap();
}
