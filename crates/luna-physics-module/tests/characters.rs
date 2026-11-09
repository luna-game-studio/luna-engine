//! `physics.character.*`: virtual and rigid characters walking, jumping and touching things.

use luna_app::App;
use luna_physics_module::PhysicsModule;
use luna_physics_module::character::{Character, CharacterInput, CharacterState};
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    invoke(
        &mut app,
        "physics.body.create",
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
    let b = invoke(&mut app, "physics.body.get", json!({"entity": c}));
    assert_eq!(b["motion_type"], "dynamic");
}

#[test]
fn a_character_walking_into_a_wall_stops_and_reports_the_contact() {
    let mut app = app();
    let wall = invoke(
        &mut app,
        "physics.body.create",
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
        "physics.ray.cast",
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

const CHARACTER: &str = "luna-physics-module::Character";
const INPUT: &str = "luna-physics-module::CharacterInput";

fn entity(bits: u64) -> luna_ecs::Entity {
    luna_ecs::Entity::from_bits(bits).unwrap()
}

/// A capsule shape entity of half height 0.5 and radius 0.3.
fn capsule(app: &mut App) -> u64 {
    luna_physics_module::ShapeDesc::Capsule {
        half_height: 0.5,
        radius: 0.3,
    }
    .spawn(&mut app.world)
    .unwrap()
    .to_bits()
}

fn state(app: &App, c: u64) -> CharacterState {
    *app.world.get::<CharacterState>(entity(c)).unwrap()
}

#[test]
fn characters_spawned_through_ecs_spawn_land_and_walk() {
    let mut app = app();
    let shape = capsule(&mut app);
    let mut spawned = Vec::new();
    for (kind, x) in [(0, 0.0), (1, 4.0)] {
        let c = invoke(
            &mut app,
            "ecs.spawn",
            json!({"components": {
                "luna-scene::Transform": {"translation": [x, 2.0, 0.0]},
                CHARACTER: {"kind": kind, "shape": shape},
            }}),
        )["entity"]
            .as_u64()
            .unwrap();
        spawned.push(c);
    }
    run(&mut app, 90);
    for &c in &spawned {
        let s = get(&mut app, c);
        assert_eq!(s["ground_state"], "on_ground", "{s}");
        let y = translation(&app, c)[1];
        assert!((y - 0.8).abs() < 0.05, "stands at {y}");
        assert_eq!(state(&app, c).status, CharacterState::LIVE);
        invoke(
            &mut app,
            "ecs.set",
            json!({"entity": c, "components": {INPUT: {"velocity": [0.0, 0.0, 2.0]}}}),
        );
    }
    run(&mut app, 60);
    for &c in &spawned {
        let z = translation(&app, c)[2];
        assert!(z > 1.5, "walked to {z}");
    }
}

#[test]
fn a_jump_is_used_once_per_input_write_and_the_input_is_left_alone() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    run(&mut app, 30);
    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "jump": 5.0}),
    );
    let (mut highest, mut landings, mut was_in_air) = (0.0f32, 0, false);
    for _ in 0..240 {
        run(&mut app, 1);
        highest = highest.max(translation(&app, c)[1]);
        let in_air = state(&app, c).ground_state == 3;
        landings += (was_in_air && !in_air) as u32;
        was_in_air = in_air;
    }
    assert!(highest > 1.5, "jumped to {highest}");
    assert_eq!(landings, 1, "one jump, then it stays on the ground");
    let input = *app.world.get::<CharacterInput>(entity(c)).unwrap();
    assert_eq!(input.jump, 5.0, "the module does not write inputs");
}

#[test]
fn editing_the_character_component_remakes_it_and_removing_it_frees_the_inner_body() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    run(&mut app, 30);
    let bodies = |app: &mut App| {
        invoke(app, "physics.stats", json!({}))["bodies"]
            .as_u64()
            .unwrap()
    };
    let with_inner = bodies(&mut app);
    invoke(
        &mut app,
        "ecs.set",
        json!({"entity": c, "components": {CHARACTER: {"inner_body": false}}}),
    );
    run(&mut app, 1);
    assert_eq!(bodies(&mut app), with_inner - 1, "no inner body now");
    let hit = invoke(
        &mut app,
        "physics.ray.cast",
        json!({"origin": [-5.0, 0.8, 0.0], "direction": [1.0, 0.0, 0.0]}),
    );
    assert_ne!(hit["entity"], c, "{hit}");
    run(&mut app, 10);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");

    app.world.remove::<Character>(entity(c));
    run(&mut app, 1);
    assert!(
        app.invoke("physics.character.get", json!({"entity": c}))
            .is_err()
    );
    assert!(app.world.contains(entity(c)), "the entity stays");
}

#[test]
fn a_character_without_a_valid_shape_is_invalid_until_it_gets_one() {
    let mut app = app();
    let c = invoke(
        &mut app,
        "ecs.spawn",
        json!({"components": {
            "luna-scene::Transform": {"translation": [0.0, 2.0, 0.0]},
            CHARACTER: {},
        }}),
    )["entity"]
        .as_u64()
        .unwrap();
    run(&mut app, 1);
    assert_eq!(state(&app, c).status, CharacterState::INVALID);
    let shape = capsule(&mut app);
    invoke(
        &mut app,
        "ecs.set",
        json!({"entity": c, "components": {CHARACTER: {"shape": shape}}}),
    );
    run(&mut app, 60);
    assert_eq!(state(&app, c).status, CharacterState::LIVE);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");
}

#[test]
fn a_character_standing_still_is_not_written_again() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    run(&mut app, 60);
    let transform = app.world.component_id::<Transform>().unwrap();
    let state = app.world.component_id::<CharacterState>().unwrap();
    let ticks = |app: &App| {
        (
            app.world.changed_tick(entity(c), transform),
            app.world.changed_tick(entity(c), state),
        )
    };
    let before = ticks(&app);
    run(&mut app, 10);
    assert_eq!(ticks(&app), before, "standing still writes nothing");
}
