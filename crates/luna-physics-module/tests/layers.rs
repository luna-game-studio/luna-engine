//! Collision layers changed at runtime: the `PhysicsLayerTable` on the `luna.physics` singleton.

mod common;

use common::*;
use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::layers::{get_layers_json, set_layers_json};
use luna_physics_module::{PHYSICS, PhysicsLayerTable, RigidBody};
use serde_json::json;

fn with_ground() -> App {
    let mut app = app();
    ground(&mut app);
    app
}

fn height(app: &mut App, e: Entity) -> f32 {
    info(app, e).position[1]
}

fn ball_on(app: &mut App, layer: u32, x: f32) -> Entity {
    let rb = RigidBody { layer, ..dynamic() };
    body(app, sphere(0.5), rb, [x, 1.0, 0.0])
}

fn table(app: &mut App) -> PhysicsLayerTable {
    let single = app.registry.singleton(PHYSICS);
    *app.registry.get::<PhysicsLayerTable>(single).unwrap()
}

fn table_mut(app: &mut App) -> &mut PhysicsLayerTable {
    let single = app.registry.singleton(PHYSICS);
    app.registry.get_mut::<PhysicsLayerTable>(single).unwrap()
}

#[test]
fn a_new_layer_that_skips_the_ground_lets_its_balls_fall_through_while_others_rest() {
    let mut app = with_ground();
    let resting = ball_on(&mut app, 1, 0.0);
    run(&mut app, 60);
    let before = info(&mut app, resting);
    let set = set_layers_json(
        &mut app.registry,
        &json!({"layers": [{"broad_phase": 0, "static_only": true}, {"broad_phase": 1}, {"broad_phase": 1}], "enable": [2, 1]}),
    )
    .unwrap();
    assert_eq!(set["layers"].as_array().unwrap().len(), 3);
    // The rebuild keeps the resting ball where it was, with its id.
    let after = info(&mut app, resting);
    assert_eq!((before.body, before.position), (after.body, after.position));
    let ghost = ball_on(&mut app, 2, 3.0);
    run(&mut app, 60);
    assert!(height(&mut app, resting) > 0.4);
    assert!(height(&mut app, ghost) < -1.0, "layer 2 hit the ground");
    let get = get_layers_json(&mut app.registry).unwrap();
    assert!(get["collide"].as_array().unwrap().contains(&json!([2, 1])));

    // Moving bodies stop hitting the ground once the pair is disabled.
    set_layers_json(&mut app.registry, &json!({"disable": [0, 1]})).unwrap();
    run(&mut app, 60);
    assert!(height(&mut app, resting) < -1.0);
}

#[test]
fn layers_that_would_strand_a_body_are_refused_and_change_nothing() {
    let mut app = with_ground();
    ball_on(&mut app, 1, 0.0);
    run(&mut app, 1);
    for (args, what) in [
        (
            json!({"layers": [{"broad_phase": 0, "static_only": true}], "collide": []}),
            "layer 1",
        ),
        (
            json!({"layers": [{"broad_phase": 0}, {"broad_phase": 1, "static_only": true}]}),
            "layer 1",
        ),
        (json!({"collide": [[0, 7]]}), "does not exist"),
        (json!({"enable": [1]}), "enable"),
    ] {
        let err = set_layers_json(&mut app.registry, &args).unwrap_err();
        assert!(err.contains(what), "{err}");
    }
    assert_eq!(table(&mut app).count, 2);
}

#[test]
fn the_layer_table_is_registry_data_on_the_physics_singleton() {
    let mut app = with_ground();
    let t = table(&mut app);
    assert_eq!(t.count, 2);
    // Layer 0 takes only static bodies; layer 1 collides with 0 and 1.
    assert_eq!(t.static_only, 0b01);
    assert_eq!(t.collides[0], 0b10);
    assert_eq!(t.collides[1], 0b11);
    assert_eq!(t.broad_phase[..2], [0, 1]);
    set_layers_json(&mut app.registry, &json!({"disable": [1, 1]})).unwrap();
    assert_eq!(table(&mut app).collides[1], 0b01);
}

#[test]
fn writing_the_layer_table_changes_what_collides() {
    let mut app = with_ground();
    let resting = ball_on(&mut app, 1, 0.0);
    run(&mut app, 60);
    assert!(height(&mut app, resting) > 0.4);
    let t = table_mut(&mut app);
    t.collides[0] = 0;
    t.collides[1] = 0b10;
    run(&mut app, 60);
    assert!(height(&mut app, resting) < -1.0, "still on the ground");
    let get = get_layers_json(&mut app.registry).unwrap();
    assert_eq!(get["collide"], json!([[1, 1]]));
}

#[test]
fn a_written_layer_table_that_strands_a_body_is_put_back() {
    let mut app = with_ground();
    let resting = ball_on(&mut app, 1, 0.0);
    run(&mut app, 30);
    let before = table(&mut app);
    // Layer 1 static only: the moving ball would have no layer.
    table_mut(&mut app).static_only = 0b11;
    run(&mut app, 60);
    assert_eq!(table(&mut app), before);
    assert!(height(&mut app, resting) > 0.4);
}

#[test]
fn the_layer_table_holds_across_disable_and_enable() {
    let mut app = with_ground();
    set_layers_json(&mut app.registry, &json!({"disable": [0, 1]})).unwrap();
    app.disable_module(PHYSICS).unwrap();
    app.enable_module(PHYSICS).unwrap();
    let b = ball_on(&mut app, 1, 0.0);
    run(&mut app, 60);
    assert!(height(&mut app, b) < -1.0, "hit the ground");
    assert_eq!(table(&mut app).collides[1], 0b10);
}
