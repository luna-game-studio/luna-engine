//! `physics.character.*`: virtual and rigid characters walking, jumping and touching things.

use luna_app::App;
use luna_physics_module::PhysicsModule;
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule).unwrap();
    invoke(
        &mut app,
        "physics.create_body",
        json!({"shape": {"kind": "box", "half_extents": [30.0, 0.5, 30.0]}, "motion_type": "static", "position": [0.0, -0.5, 0.0]}),
    );
    app
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn character(app: &mut App, args: Value) -> u64 {
    invoke(app, "physics.character.create", args)["entity"]
        .as_u64()
        .unwrap()
}

fn get(app: &mut App, e: u64) -> Value {
    invoke(app, "physics.character.get", json!({"entity": e}))
}

fn translation(app: &App, e: u64) -> [f32; 3] {
    let e = luna_ecs::Entity::from_bits(e).unwrap();
    app.world.get::<Transform>(e).unwrap().translation
}

#[test]
fn a_virtual_character_lands_walks_and_jumps() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 2.0, 0.0]}));
    run(&mut app, 90);
    let s = get(&mut app, c);
    assert_eq!(s["ground_state"], "on_ground", "{s}");
    // Capsule half height 0.5 + radius 0.3 above the floor.
    let y = translation(&app, c)[1];
    assert!((y - 0.8).abs() < 0.05, "stands at {y}");
    assert_ne!(s["ground_entity"], 0);

    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "velocity": [2.0, 0.0, 0.0]}),
    );
    run(&mut app, 60);
    let x = translation(&app, c)[0];
    assert!((x - 2.0).abs() < 0.1, "walked to {x}");
    assert!((get(&mut app, c)["velocity"][0].as_f64().unwrap() - 2.0).abs() < 0.05);

    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "jump": 5.0}),
    );
    run(&mut app, 10);
    let s = get(&mut app, c);
    assert_eq!(s["ground_state"], "in_air", "{s}");
    assert!(translation(&app, c)[1] > 1.2);
    assert_eq!(s["input"]["jump"], 0.0, "the jump is used up");
    run(&mut app, 90);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");
}

#[test]
fn a_rigid_character_lands_and_walks_without_tipping_over() {
    let mut app = app();
    let c = character(
        &mut app,
        json!({"kind": "rigid", "position": [0.0, 2.0, 0.0]}),
    );
    run(&mut app, 90);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");
    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "velocity": [0.0, 0.0, -3.0]}),
    );
    run(&mut app, 90);
    let p = translation(&app, c);
    assert!(p[2] < -2.0, "walked to {p:?}");
    let e = luna_ecs::Entity::from_bits(c).unwrap();
    let r = app.world.get::<Transform>(e).unwrap().rotation;
    assert!((r[3].abs() - 1.0).abs() < 1.0e-4, "tipped: {r:?}");
    // It is a body: get_body sees it.
    let b = invoke(&mut app, "physics.get_body", json!({"entity": c}));
    assert_eq!(b["motion_type"], "dynamic");
}

#[test]
fn a_character_walking_into_a_wall_stops_and_reports_the_contact() {
    let mut app = app();
    let wall = invoke(
        &mut app,
        "physics.create_body",
        json!({"shape": {"kind": "box", "half_extents": [0.5, 2.0, 5.0]}, "motion_type": "static", "position": [3.0, 2.0, 0.0]}),
    )["entity"]
        .as_u64()
        .unwrap();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "velocity": [3.0, 0.0, 0.0]}),
    );
    run(&mut app, 120);
    let x = translation(&app, c)[0];
    // The wall's face is at x = 2.5, the capsule radius 0.3.
    assert!(x < 2.25 && x > 2.1, "stopped at {x}");
    let s = get(&mut app, c);
    let touched: Vec<u64> = s["contacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["entity"].as_u64().unwrap())
        .collect();
    assert!(touched.contains(&wall), "{s}");
}

#[test]
fn a_ray_hits_a_virtual_character_and_moving_its_transform_teleports_it() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    run(&mut app, 2);
    let hit = invoke(
        &mut app,
        "physics.raycast",
        json!({"origin": [-5.0, 0.8, 0.0], "direction": [1.0, 0.0, 0.0]}),
    );
    assert_eq!(hit["entity"], c, "{hit}");
    let e = luna_ecs::Entity::from_bits(c).unwrap();
    app.world.get_mut::<Transform>(e).unwrap().translation = [5.0, 3.0, 5.0];
    run(&mut app, 1);
    let p = translation(&app, c);
    assert!(
        (p[0] - 5.0).abs() < 1.0e-3 && p[1] < 3.0 && p[1] > 2.9,
        "{p:?}"
    );
    let bodies = invoke(&mut app, "physics.stats", json!({}))["bodies"].clone();
    invoke(&mut app, "physics.character.remove", json!({"entity": c}));
    let after = invoke(&mut app, "physics.stats", json!({}))["bodies"].clone();
    assert_eq!(
        after.as_u64().unwrap() + 1,
        bodies.as_u64().unwrap(),
        "the inner body goes too"
    );
}

#[test]
fn bad_character_arguments_are_rejected() {
    let mut app = app();
    for (args, what) in [
        (json!({"kind": "ghost"}), "kind"),
        (json!({"layer": 0}), "layer"),
        (json!({"speed": 3}), "speed"),
        (
            json!({"shape": {"kind": "box", "half_extents": [0.0, 1.0, 1.0]}}),
            "positive",
        ),
    ] {
        let e = app
            .invoke("physics.character.create", args)
            .unwrap_err()
            .to_string();
        assert!(e.contains(what), "{e}");
    }
}
