//! Virtual and rigid characters walking, jumping and touching things.

mod common;

use common::{body, cube, fixed, info};
use luna_app::App;
use luna_physics_module::character::{
    Character, CharacterInput, CharacterState, character_info, create_character, move_character,
};
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = common::app();
    body(&mut app, cube([30.0, 0.5, 30.0]), fixed(), [0.0, -0.5, 0.0]);
    app
}

/// Steers character `c`: desired horizontal velocity and a jump speed.
fn walk(app: &mut App, c: u64, velocity: [f32; 3], jump: f32) {
    move_character(&mut app.registry, entity(c), velocity, jump).unwrap();
}

/// The first entity a ray from `origin` along `direction` hits.
fn ray(app: &mut App, origin: [f32; 3], direction: [f32; 3]) -> Option<u64> {
    luna_physics_module::sync_in(&mut app.registry);
    let p = luna_physics_module::physics_of(&app.registry).unwrap();
    let (o, d) = (origin.into(), direction.into());
    let hit = p.raycast(o, d, 1000.0, Default::default());
    hit.map(|h| h.entity.to_bits())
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
    create_character(&mut app.registry, &args)
        .unwrap()
        .to_bits()
}

fn get(app: &mut App, e: u64) -> Value {
    character_info(&app.registry, entity(e)).unwrap()
}

fn translation(app: &App, e: u64) -> [f32; 3] {
    let e = luna_ecs::Entity::from_bits(e).unwrap();
    app.registry.get::<Transform>(e).unwrap().translation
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

    walk(&mut app, c, [2.0, 0.0, 0.0], 0.0);
    run(&mut app, 60);
    let x = translation(&app, c)[0];
    assert!((x - 2.0).abs() < 0.1, "walked to {x}");
    assert!((get(&mut app, c)["velocity"][0].as_f64().unwrap() - 2.0).abs() < 0.05);

    walk(&mut app, c, [0.0; 3], 5.0);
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
    walk(&mut app, c, [0.0, 0.0, -3.0], 0.0);
    run(&mut app, 90);
    let p = translation(&app, c);
    assert!(p[2] < -2.0, "walked to {p:?}");
    let e = luna_ecs::Entity::from_bits(c).unwrap();
    let r = app.registry.get::<Transform>(e).unwrap().rotation;
    assert!((r[3].abs() - 1.0).abs() < 1.0e-4, "tipped: {r:?}");
    // It is a body: get_body sees it.
    let b = info(&mut app, e);
    assert_eq!(b.motion_type, 2, "dynamic");
}

#[test]
fn a_character_walking_into_a_wall_stops_and_reports_the_contact() {
    let mut app = app();
    let wall = body(&mut app, cube([0.5, 2.0, 5.0]), fixed(), [3.0, 2.0, 0.0]).to_bits();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    walk(&mut app, c, [3.0, 0.0, 0.0], 0.0);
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
    let hit = ray(&mut app, [-5.0, 0.8, 0.0], [1.0, 0.0, 0.0]);
    assert_eq!(hit, Some(c));
    let e = luna_ecs::Entity::from_bits(c).unwrap();
    app.registry.get_mut::<Transform>(e).unwrap().translation = [5.0, 3.0, 5.0];
    run(&mut app, 1);
    let p = translation(&app, c);
    assert!(
        (p[0] - 5.0).abs() < 1.0e-3 && p[1] < 3.0 && p[1] > 2.9,
        "{p:?}"
    );
    let bodies = invoke(&mut app, "physics.stats", json!({}))["bodies"].clone();
    app.registry.despawn(e);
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
        let e = create_character(&mut app.registry, &args).unwrap_err();
        assert!(e.contains(what), "{e}");
    }
}

fn entity(bits: u64) -> luna_ecs::Entity {
    luna_ecs::Entity::from_bits(bits).unwrap()
}

/// A capsule shape entity of half height 0.5 and radius 0.3.
fn capsule(app: &mut App) -> u64 {
    luna_physics_module::ShapeDesc::Capsule {
        half_height: 0.5,
        radius: 0.3,
    }
    .spawn(&mut app.registry)
    .unwrap()
    .to_bits()
}

fn state(app: &App, c: u64) -> CharacterState {
    *app.registry.get::<CharacterState>(entity(c)).unwrap()
}

#[test]
fn characters_spawned_from_components_land_and_walk() {
    let mut app = app();
    let shape = capsule(&mut app);
    let mut spawned = Vec::new();
    for (kind, x) in [(0, 0.0), (1, 4.0)] {
        let t = Transform {
            translation: [x, 2.0, 0.0],
            ..Transform::IDENTITY
        };
        let ch = Character {
            kind,
            shape: Some(entity(shape)),
            ..Character::default()
        };
        let c = app.registry.spawn((t, ch)).to_bits();
        spawned.push(c);
    }
    run(&mut app, 90);
    for &c in &spawned {
        let s = get(&mut app, c);
        assert_eq!(s["ground_state"], "on_ground", "{s}");
        let y = translation(&app, c)[1];
        assert!((y - 0.8).abs() < 0.05, "stands at {y}");
        assert_eq!(state(&app, c).status, CharacterState::LIVE);
        app.registry.insert(
            entity(c),
            (CharacterInput {
                velocity: [0.0, 0.0, 2.0],
                ..CharacterInput::default()
            },),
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
    walk(&mut app, c, [0.0; 3], 5.0);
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
    let input = *app.registry.get::<CharacterInput>(entity(c)).unwrap();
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
    app.registry
        .get_mut::<Character>(entity(c))
        .unwrap()
        .inner_body = false;
    run(&mut app, 1);
    assert_eq!(bodies(&mut app), with_inner - 1, "no inner body now");
    let hit = ray(&mut app, [-5.0, 0.8, 0.0], [1.0, 0.0, 0.0]);
    assert_ne!(hit, Some(c));
    run(&mut app, 10);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");

    app.registry.remove::<Character>(entity(c));
    run(&mut app, 1);
    assert!(character_info(&app.registry, entity(c)).is_err());
    assert!(app.registry.contains(entity(c)), "the entity stays");
}

#[test]
fn a_character_without_a_valid_shape_is_invalid_until_it_gets_one() {
    let mut app = app();
    let t = Transform {
        translation: [0.0, 2.0, 0.0],
        ..Transform::IDENTITY
    };
    let c = app.registry.spawn((t, Character::default())).to_bits();
    run(&mut app, 1);
    assert_eq!(state(&app, c).status, CharacterState::INVALID);
    let shape = capsule(&mut app);
    app.registry.get_mut::<Character>(entity(c)).unwrap().shape = Some(entity(shape));
    run(&mut app, 60);
    assert_eq!(state(&app, c).status, CharacterState::LIVE);
    assert_eq!(get(&mut app, c)["ground_state"], "on_ground");
}

#[test]
fn a_character_standing_still_is_not_written_again() {
    let mut app = app();
    let c = character(&mut app, json!({"position": [0.0, 0.8, 0.0]}));
    run(&mut app, 60);
    let transform = app.registry.component_id::<Transform>().unwrap();
    let state = app.registry.component_id::<CharacterState>().unwrap();
    let ticks = |app: &App| {
        (
            app.registry.changed_tick(entity(c), transform),
            app.registry.changed_tick(entity(c), state),
        )
    };
    let before = ticks(&app);
    run(&mut app, 10);
    assert_eq!(ticks(&app), before, "standing still writes nothing");
}
