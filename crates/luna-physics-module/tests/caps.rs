//! The `physics.*` capabilities, invoked as an agent would.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_physics_module::PhysicsModule;
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A static ground box with its top at y = 0.
fn ground(app: &mut App) -> u64 {
    invoke(
        app,
        "physics.body.create",
        json!({
            "shape": {"kind": "box", "half_extents": [20.0, 0.5, 20.0]},
            "motion_type": "static",
            "position": [0.0, -0.5, 0.0],
        }),
    )["entity"]
        .as_u64()
        .unwrap()
}

fn ball(app: &mut App, at: [f32; 3]) -> u64 {
    invoke(
        app,
        "physics.body.create",
        json!({"shape": {"kind": "sphere", "radius": 0.5}, "position": at}),
    )["entity"]
        .as_u64()
        .unwrap()
}

fn translation(app: &App, entity: u64) -> [f32; 3] {
    let e = luna_ecs::Entity::from_bits(entity).unwrap();
    app.world.get::<Transform>(e).unwrap().translation
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

#[test]
fn physics_capabilities_pass_the_capability_check() {
    // Examples name entities (generation 1): 0 the luna.physics singleton, 1 and 3 balls (their
    // shapes 2 and 4), 5 a hinge, 6 a character, 8 a car (its wheels 10 to 13), 14 a human
    // ragdoll (parts 15 to 26, settings 27), 28 a cloth (settings 29).
    let fixture = || {
        let mut app = app();
        ball(&mut app, [0.0, 2.0, 0.0]);
        ball(&mut app, [1.5, 2.0, 0.0]);
        let id = |app: &mut App, cap: &str, args: Value| {
            invoke(app, cap, args)["entity"].as_u64().unwrap() as u32
        };
        let hinge = json!({"type": "hinge", "body2": (1u64 << 32) | 3, "settings": {"point1": [1.5, 3.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}});
        assert_eq!(id(&mut app, "physics.constraint.create", hinge), 5);
        let character = json!({"position": [-3.0, 0.0, 0.0]});
        assert_eq!(id(&mut app, "physics.character.create", character), 6);
        assert_eq!(
            id(
                &mut app,
                "physics.vehicle.create",
                json!({"kind": "car", "position": [0.0, 1.0, 6.0]})
            ),
            8
        );
        assert_eq!(
            id(
                &mut app,
                "physics.ragdoll.create",
                json!({"position": [6.0, 0.0, 0.0]})
            ),
            14
        );
        let cloth = json!({"preset": "cloth", "position": [0.0, 4.0, -4.0]});
        assert_eq!(id(&mut app, "physics.soft.create", cloth), 28);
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
fn create_body_drops_a_ball_that_lands_on_the_ground() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 4.0, 0.0]);
    let stats = invoke(&mut app, "physics.stats", json!({}));
    assert_eq!(stats["bodies"], 2, "bodies exist right after create_body");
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
fn create_body_rejects_bad_shapes_and_motion_types() {
    let mut app = app();
    for args in [
        json!({"shape": {"kind": "sphere", "radius": -1.0}}),
        json!({"shape": {"kind": "teapot"}}),
        json!({"shape": {"kind": "box", "half_extents": [1, 1]}}),
        json!({"shape": {"kind": "sphere", "radius": 1}, "motion_type": "floating"}),
        json!({"shape": {"kind": "sphere", "radius": 1}, "layer": 7}),
    ] {
        let err = app.invoke("physics.body.create", args.clone()).unwrap_err();
        assert!(
            matches!(err, luna_app::CapError::InvalidArgs(_)),
            "{args} gave {err}"
        );
    }
    let stats = invoke(&mut app, "physics.stats", json!({}));
    assert_eq!(stats["bodies"], 0);
}

#[test]
fn raycast_reports_the_entity_distance_point_and_normal_of_the_first_hit() {
    let mut app = app();
    let g = ground(&mut app);
    let hit = invoke(
        &mut app,
        "physics.ray.cast",
        json!({"origin": [1.0, 10.0, 2.0], "direction": [0.0, -1.0, 0.0]}),
    );
    assert_eq!(hit["hit"], true);
    assert_eq!(hit["entity"], g);
    assert!((hit["distance"].as_f64().unwrap() - 10.0).abs() < 1e-3);
    assert!((hit["point"][1].as_f64().unwrap()).abs() < 1e-3);
    assert!((hit["normal"][1].as_f64().unwrap() - 1.0).abs() < 1e-3);
    let miss = invoke(
        &mut app,
        "physics.ray.cast",
        json!({"origin": [0.0, 10.0, 0.0], "direction": [0.0, 1.0, 0.0]}),
    );
    assert_eq!(miss, json!({"hit": false}));
    let short = invoke(
        &mut app,
        "physics.ray.cast",
        json!({"origin": [0.0, 10.0, 0.0], "direction": [0.0, -1.0, 0.0], "max_distance": 5.0}),
    );
    assert_eq!(short["hit"], false);
}

#[test]
fn overlap_lists_the_entities_at_a_point_or_inside_a_shape() {
    let mut app = app();
    let g = ground(&mut app);
    let b = ball(&mut app, [3.0, 2.0, 0.0]);
    let at_point = invoke(
        &mut app,
        "physics.overlap.query",
        json!({"point": [3.0, 2.2, 0.0]}),
    );
    assert_eq!(at_point["entities"], json!([b]));
    let in_box = invoke(
        &mut app,
        "physics.overlap.query",
        json!({"shape": {"kind": "box", "half_extents": [4.0, 3.0, 1.0]}, "position": [0.0, 1.0, 0.0]}),
    );
    let mut expected = vec![g, b];
    expected.sort();
    assert_eq!(in_box["entities"], json!(expected));
    let empty = invoke(
        &mut app,
        "physics.overlap.query",
        json!({"point": [0.0, 5.0, 0.0]}),
    );
    assert_eq!(empty["entities"], json!([]));
}

#[test]
fn remove_body_removes_the_body_and_despawns_the_entity() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    invoke(&mut app, "physics.body.remove", json!({"entity": b}));
    assert!(!app.world.contains(luna_ecs::Entity::from_bits(b).unwrap()));
    assert_eq!(invoke(&mut app, "physics.stats", json!({}))["bodies"], 0);
    assert!(
        app.invoke("physics.body.remove", json!({"entity": b}))
            .is_err()
    );
}

#[test]
fn set_gravity_changes_how_bodies_fall() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 0.0, 0.0]);
    invoke(
        &mut app,
        "physics.gravity.set",
        json!({"gravity": [0.0, 4.0, 0.0]}),
    );
    run(&mut app, 30);
    assert!(translation(&app, b)[1] > 0.3, "falls up");
}

#[test]
fn set_settings_changes_and_reports_the_settings() {
    let mut app = app();
    let all = invoke(&mut app, "physics.settings.set", json!({}));
    assert_eq!(all["num_velocity_steps"], 10);
    assert!((all["fixed_dt"].as_f64().unwrap() - 1.0 / 60.0).abs() < 1e-6);
    let changed = invoke(
        &mut app,
        "physics.settings.set",
        json!({"num_velocity_steps": 4, "collision_steps": 2, "allow_sleeping": false}),
    );
    assert_eq!(changed["num_velocity_steps"], 4);
    assert_eq!(changed["collision_steps"], 2);
    assert_eq!(changed["allow_sleeping"], false);
    assert!(
        app.invoke("physics.settings.set", json!({"fixed_dt": 0}))
            .is_err()
    );
    assert!(
        app.invoke("physics.settings.set", json!({"warp_drive": true}))
            .is_err()
    );
}

#[test]
fn apply_impulse_and_set_velocity_push_a_body() {
    let mut app = app();
    invoke(
        &mut app,
        "physics.gravity.set",
        json!({"gravity": [0.0, 0.0, 0.0]}),
    );
    let a = ball(&mut app, [0.0, 0.0, 0.0]);
    let b = ball(&mut app, [0.0, 0.0, 5.0]);
    // A 0.5 m ball of density 1000 weighs about 523.6 kg.
    let pushed = invoke(
        &mut app,
        "physics.impulse.apply",
        json!({"entity": a, "impulse": [523.6, 0.0, 0.0]}),
    );
    assert!((pushed["linear_velocity"][0].as_f64().unwrap() - 1.0).abs() < 1e-3);
    invoke(
        &mut app,
        "physics.velocity.set",
        json!({"entity": b, "linear": [0.0, 2.0, 0.0]}),
    );
    run(&mut app, 60);
    // One second at 1 and 2 m/s, slowed by the default linear damping of 0.05 / s.
    assert!((translation(&app, a)[0] - 0.975).abs() < 0.01);
    assert!((translation(&app, b)[1] - 1.95).abs() < 0.01);
}

#[test]
fn pause_stops_time_and_step_advances_by_fixed_steps() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 0.0, 0.0]);
    invoke(&mut app, "physics.pause", json!({"paused": true}));
    run(&mut app, 10);
    assert_eq!(translation(&app, b)[1], 0.0);
    let stepped = invoke(&mut app, "physics.step", json!({"steps": 30}));
    assert_eq!(stepped["steps"], 30);
    let y = translation(&app, b)[1];
    assert!(
        (y + 0.5 * 9.81 * 0.25).abs() < 0.1,
        "half a second of falling: {y}"
    );
    invoke(&mut app, "physics.pause", json!({"paused": false}));
    run(&mut app, 1);
    assert!(translation(&app, b)[1] < y);
}

fn close(v: &Value, expected: f64, tolerance: f64) -> bool {
    (v.as_f64().unwrap() - expected).abs() < tolerance
}

#[test]
fn shape_cast_reports_where_a_swept_shape_first_touches_a_body() {
    let mut app = app();
    let g = ground(&mut app);
    let sphere = json!({"kind": "sphere", "radius": 0.5});
    let hit = invoke(
        &mut app,
        "physics.shape.cast",
        json!({"shape": sphere, "position": [1.0, 5.0, 0.0], "direction": [0.0, -10.0, 0.0]}),
    );
    assert_eq!(hit["hit"], true);
    assert_eq!(hit["entity"], g);
    assert!(close(&hit["fraction"], 0.45, 1e-3), "{hit}");
    assert!(close(&hit["distance"], 4.5, 1e-2), "{hit}");
    assert!(close(&hit["point"][1], 0.0, 1e-3), "{hit}");
    assert!(close(&hit["normal"][1], 1.0, 1e-3), "{hit}");
    let miss = invoke(
        &mut app,
        "physics.shape.cast",
        json!({"shape": sphere, "position": [1.0, 5.0, 0.0], "direction": [0.0, 10.0, 0.0]}),
    );
    assert_eq!(miss, json!({"hit": false}));
    // Starting half way into the ground.
    let inside = invoke(
        &mut app,
        "physics.shape.cast",
        json!({"shape": sphere, "position": [1.0, 0.0, 0.0], "direction": [0.0, -1.0, 0.0]}),
    );
    assert_eq!(inside["fraction"], 0.0);
    assert!(close(&inside["penetration_depth"], 0.5, 1e-3), "{inside}");
    for bad in [
        json!({"shape": sphere, "direction": [0.0, 0.0, 0.0]}),
        json!({"shape": sphere}),
        json!({"direction": [0.0, -1.0, 0.0]}),
    ] {
        assert!(
            app.invoke("physics.shape.cast", bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn get_body_reports_the_live_body_of_an_entity() {
    let mut app = app();
    let g = ground(&mut app);
    let b = invoke(
        &mut app,
        "physics.body.create",
        json!({
            "shape": {"kind": "sphere", "radius": 0.5},
            "position": [0.0, 3.0, 0.0],
            "friction": 0.7,
            "restitution": 0.3,
            "allowed_dofs": 0x23,
            "group_id": 4,
            "sub_group_id": 1,
            "num_velocity_steps_override": 15,
            "num_position_steps_override": 3,
            "allow_sleeping": false,
        }),
    )["entity"]
        .as_u64()
        .unwrap();
    let info = invoke(&mut app, "physics.body.get", json!({"entity": b}));
    assert_eq!(info["entity"], b);
    assert_eq!(info["motion_type"], "dynamic");
    assert_eq!(info["motion_quality"], "discrete");
    assert_eq!(info["layer"], 1);
    assert_eq!(info["active"], true);
    assert!(close(&info["position"][1], 3.0, 1e-6));
    // A 0.5 m sphere at 1000 kg/m³.
    assert!(close(&info["mass"], 523.6, 0.1), "{info}");
    assert!(close(&info["friction"], 0.7, 1e-6) && close(&info["restitution"], 0.3, 1e-6));
    assert_eq!(info["allowed_dofs"], 0x23);
    assert_eq!(
        (&info["group_id"], &info["sub_group_id"]),
        (&json!(4), &json!(1))
    );
    assert_eq!(info["num_velocity_steps_override"], 15);
    assert_eq!(info["num_position_steps_override"], 3);
    assert_eq!(info["allow_sleeping"], false);
    run(&mut app, 10);
    let falling = invoke(&mut app, "physics.body.get", json!({"entity": b}));
    assert!(
        falling["linear_velocity"][1].as_f64().unwrap() < -1.0,
        "{falling}"
    );

    let ground = invoke(&mut app, "physics.body.get", json!({"entity": g}));
    assert_eq!(ground["motion_type"], "static");
    assert_eq!(
        (&ground["mass"], &ground["active"]),
        (&json!(0.0), &json!(false))
    );
    assert!(close(&ground["bounds_max"][1], 0.0, 1e-3), "{ground}");

    invoke(&mut app, "physics.body.remove", json!({"entity": b}));
    assert!(
        app.invoke("physics.body.get", json!({"entity": b}))
            .is_err()
    );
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
