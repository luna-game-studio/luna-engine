//! `physics.layer.*` and `physics.group_filter.create`: collision filtering changed at runtime.

use luna_app::App;
use luna_physics_module::PhysicsModule;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(PhysicsModule).unwrap();
    invoke(
        &mut app,
        "physics.create_body",
        json!({"shape": {"kind": "box", "half_extents": [20.0, 0.5, 20.0]}, "motion_type": "static", "position": [0.0, -0.5, 0.0]}),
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

fn height(app: &mut App, e: &Value) -> f64 {
    invoke(app, "physics.get_body", json!({"entity": e}))["position"][1]
        .as_f64()
        .unwrap()
}

fn ball(app: &mut App, args: Value) -> Value {
    let mut a = json!({"shape": {"kind": "sphere", "radius": 0.5}, "position": [0.0, 1.0, 0.0]});
    a.as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    invoke(app, "physics.create_body", a)["entity"].clone()
}

#[test]
fn a_new_layer_that_skips_the_ground_lets_its_balls_fall_through_while_others_rest() {
    let mut app = app();
    let resting = ball(&mut app, json!({}));
    run(&mut app, 60);
    let before = invoke(&mut app, "physics.get_body", json!({"entity": resting}));
    let set = invoke(
        &mut app,
        "physics.layer.set",
        json!({"layers": [{"broad_phase": 0, "static_only": true}, {"broad_phase": 1}, {"broad_phase": 1}], "enable": [2, 1]}),
    );
    assert_eq!(set["layers"].as_array().unwrap().len(), 3);
    // The rebuild keeps the resting ball where it was, with its id.
    let after = invoke(&mut app, "physics.get_body", json!({"entity": resting}));
    assert_eq!(before["position"], after["position"]);
    let ghost = ball(&mut app, json!({"layer": 2, "position": [3.0, 1.0, 0.0]}));
    run(&mut app, 60);
    assert!(height(&mut app, &resting) > 0.4);
    assert!(height(&mut app, &ghost) < -1.0, "layer 2 hit the ground");
    let get = invoke(&mut app, "physics.layer.get", json!({}));
    assert!(get["collide"].as_array().unwrap().contains(&json!([2, 1])));

    // Moving bodies stop hitting the ground once the pair is disabled.
    invoke(&mut app, "physics.layer.set", json!({"disable": [0, 1]}));
    run(&mut app, 60);
    assert!(height(&mut app, &resting) < -1.0);
}

#[test]
fn layers_that_would_strand_a_body_are_refused_and_change_nothing() {
    let mut app = app();
    ball(&mut app, json!({}));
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
        let err = app
            .invoke("physics.layer.set", args)
            .unwrap_err()
            .to_string();
        assert!(err.contains(what), "{err}");
    }
    let get = invoke(&mut app, "physics.layer.get", json!({}));
    assert_eq!(get["layers"].as_array().unwrap().len(), 2);
}

#[test]
fn a_group_filter_lets_one_sub_group_pair_pass_through_each_other() {
    let mut app = app();
    let h = invoke(
        &mut app,
        "physics.group_filter.create",
        json!({"sub_groups": 3, "disabled": [[0, 1]]}),
    )["group_filter"]
        .clone();
    let base = ball(
        &mut app,
        json!({"group_filter": h, "group_id": 7, "sub_group_id": 0}),
    );
    let through = ball(
        &mut app,
        json!({"group_filter": h, "group_id": 7, "sub_group_id": 1, "position": [0.0, 3.0, 0.0]}),
    );
    let stacked = ball(
        &mut app,
        json!({"group_filter": h, "group_id": 7, "sub_group_id": 2, "position": [0.0, 5.0, 0.0]}),
    );
    run(&mut app, 120);
    let b = height(&mut app, &base);
    let t = height(&mut app, &through);
    let s = height(&mut app, &stacked);
    assert!((b - 0.5).abs() < 0.05, "{b}");
    // Sub group 1 sinks into sub group 0 down to the ground; sub group 2 lands on them.
    assert!((t - 0.5).abs() < 0.05, "{t}");
    assert!(s > 1.3, "{s}");
    let err = app
        .invoke(
            "physics.group_filter.create",
            json!({"sub_groups": 2, "disabled": [[0, 2]]}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("below 2"), "{err}");
}
