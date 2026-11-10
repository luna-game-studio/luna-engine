//! `PhysicsDebugSettings`: physics drawn into the renderer's debug overlay as line sets.

mod common;

use common::{ball, debug_draw, debug_settings, ground};
use luna_app::App;
use luna_physics_module::PhysicsModule;
use luna_physics_module::character::create_character;
use luna_renderer::{BATCH_DRAWS_BLOB, DebugBatch, LINES_BLOB, LineSet, TRIANGLES_BLOB};
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    // The renderer's overlay components, without a renderer.
    app.registry.register::<LineSet>();
    app.registry.register::<DebugBatch>();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    ground(&mut app);
    ball(&mut app, [0.0, 0.6, 0.0]);
    app
}

/// What the line sets hold: (lines, batch draws, shadow casters, sets).
fn overlay(app: &mut App) -> (usize, usize, usize, usize) {
    let mut sets = vec![];
    app.registry
        .query::<(luna_ecs::Entity, &LineSet)>()
        .for_each(&mut app.registry, |(e, s)| sets.push((e, *s)));
    let blob = |app: &mut App, e, name: &str| {
        let id = app.registry.register_blob(name);
        app.registry.blob(e, id).map_or(0, <[u8]>::len)
    };
    let (mut lines, mut draws, mut casters) = (0, 0, 0);
    for &(e, s) in &sets {
        lines += blob(app, e, LINES_BLOB) / 32;
        let n = blob(app, e, BATCH_DRAWS_BLOB) / 80;
        draws += n;
        if s.cast_shadow {
            casters += n + blob(app, e, TRIANGLES_BLOB) / 48;
        }
    }
    (lines, draws, casters, sets.len())
}

/// Runs a frame and returns (lines, batch draws, live batches) the overlay got.
fn frame(app: &mut App) -> (usize, usize, usize) {
    app.update();
    let mut batches = 0;
    app.registry
        .query::<&DebugBatch>()
        .for_each(&mut app.registry, |_| batches += 1);
    let (lines, draws, ..) = overlay(app);
    (lines, draws, batches)
}

#[test]
fn nothing_is_drawn_until_debug_drawing_is_enabled() {
    let mut app = app();
    assert_eq!(debug_draw(&mut app, json!({}))["enabled"], false);
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert_eq!(overlay(&mut app).3, 0);
}

#[test]
fn enabled_drawing_draws_each_body_shape_as_a_batch_every_frame() {
    let mut app = app();
    let s = debug_draw(&mut app, json!({"enabled": true}));
    assert_eq!(s["enabled"], true);
    assert_eq!(s["shapes"], true);
    assert_eq!(s["wireframe"], true);
    let (_, draws, batches) = frame(&mut app);
    // The floor box and the ball, from cached standard geometry.
    assert_eq!(draws, 2);
    assert!(batches >= 2);
    assert_eq!(frame(&mut app), (0, 2, batches), "the batches are reused");
}

#[test]
fn body_shapes_cast_shadows_onto_the_scene() {
    let mut app = app();
    debug_draw(&mut app, json!({"enabled": true}));
    app.update();
    let (_, draws, casters, _) = overlay(&mut app);
    assert_eq!((draws, casters), (2, 2));
}

#[test]
fn turning_debug_drawing_off_despawns_its_line_sets_and_batches() {
    let mut app = app();
    debug_draw(&mut app, json!({"enabled": true}));
    assert!(frame(&mut app).2 > 0);
    assert!(overlay(&mut app).3 > 0);
    debug_draw(&mut app, json!({"enabled": false}));
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert_eq!(overlay(&mut app).3, 0);
}

#[test]
fn disabling_the_physics_module_takes_its_drawing_away_and_enabling_brings_it_back() {
    let mut app = app();
    debug_draw(&mut app, json!({"enabled": true}));
    let drawn = frame(&mut app);
    assert!(drawn.1 > 0);
    app.disable_module(luna_physics_module::PHYSICS).unwrap();
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert_eq!(overlay(&mut app).3, 0);
    app.enable_module(luna_physics_module::PHYSICS).unwrap();
    frame(&mut app);
    assert_eq!(frame(&mut app).1, drawn.1);
}

#[test]
fn without_the_renderers_components_nothing_is_drawn() {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    debug_draw(&mut app, json!({"enabled": true}));
    app.update();
    assert!(app.registry.component_id::<LineSet>().is_none());
}

#[test]
fn settings_add_contacts_bounds_and_broadphase_lines() {
    let mut app = app();
    debug_draw(&mut app, json!({"enabled": true}));
    for _ in 0..30 {
        frame(&mut app);
    }
    let (shapes_only, _, _) = frame(&mut app);
    assert_eq!(shapes_only, 0);
    let s = debug_draw(
        &mut app,
        json!({"contacts": true, "bounding_boxes": true, "broad_phase": true}),
    );
    assert_eq!(s["contacts"], true);
    let (lines, draws, _) = frame(&mut app);
    // Two bounding boxes of 12 lines, at least one broadphase node box, and the ball's contact.
    assert!(lines > 2 * 12 + 12, "{lines}");
    assert_eq!(draws, 2);
}

#[test]
fn step_drawing_shows_what_the_step_did_and_stops_when_disabled() {
    let mut app = app();
    let s = debug_draw(
        &mut app,
        json!({"enabled": true, "shapes": false, "step_contact_manifolds": true}),
    );
    assert_eq!(s["step_contact_manifolds"], true);
    assert_eq!(s["step_contact_points"], false);
    // The ball lands on the floor: its contact constraint is drawn while it is made.
    let lines: usize = (0..20).map(|_| frame(&mut app).0).sum();
    assert!(lines > 0);
    let registry = |app: &App| {
        luna_physics_module::physics_of(&app.registry)
            .unwrap()
            .registry
            .step_draw_settings()
    };
    assert!(registry(&app).contact_manifolds);
    debug_draw(&mut app, json!({"enabled": false}));
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert!(!registry(&app).any());
}

#[test]
fn query_drawing_and_mesh_triangle_groups_are_handed_to_the_registry_and_the_bodies() {
    let mut app = app();
    let names = [
        "mesh_triangle_groups",
        "step_internal_edge_removal",
        "step_height_field_walk",
        "step_submerged_volumes",
    ];
    let s = debug_draw(&mut app, json!({"enabled": true}));
    assert!(names.iter().all(|n| s[n] == false));
    let on: serde_json::Map<_, _> = names.iter().map(|n| (n.to_string(), json!(true))).collect();
    let s = debug_draw(&mut app, Value::Object(on));
    assert!(names.iter().all(|n| s[n] == true));
    frame(&mut app);
    let step = luna_physics_module::physics_of(&app.registry)
        .unwrap()
        .registry
        .step_draw_settings();
    assert!(step.internal_edge_removal && step.height_field_walk && step.submerged_volumes);
    assert!(debug_settings(&mut app).mesh_triangle_groups);
}

#[test]
fn bad_json_settings_are_rejected() {
    let mut app = app();
    let current = debug_settings(&mut app);
    for args in [
        json!({"enabled": true, "colour": "red"}),
        json!({"enabled": true, "contacts": 1}),
        json!({"enabled": true, "shape_color": "rainbow"}),
        json!([true]),
    ] {
        assert!(current.with_json(&args).is_err(), "{args}");
    }
    assert!(!debug_settings(&mut app).enabled);
    let s = debug_draw(&mut app, json!({"shape_color": "sleep"}));
    assert_eq!(s["shape_color"], "sleep");
    assert_eq!(s["soft_body_constraint_color"], "type");
}

#[test]
fn virtual_characters_are_drawn_unless_turned_off() {
    let mut app = app();
    let args = json!({"position": [3.0, 0.9, 0.0], "inner_body": false});
    create_character(&mut app.registry, &args).unwrap();
    let s = debug_draw(&mut app, json!({"enabled": true}));
    assert_eq!(s["characters"], true);
    // The floor, the ball and the character's capsule (its cylinder and two caps).
    assert_eq!(frame(&mut app).1, 2 + 3);
    debug_draw(&mut app, json!({"characters": false}));
    assert_eq!(frame(&mut app).1, 2);
}

#[test]
fn character_traces_draw_what_a_character_did_while_it_moved() {
    let mut app = app();
    let args = json!({"position": [3.0, 0.9, 0.0], "inner_body": false});
    create_character(&mut app.registry, &args).unwrap();
    let only_traces = json!({"enabled": true, "shapes": false, "characters": false,
        "constraints": false, "constraint_limits": false});
    debug_draw(&mut app, only_traces);
    assert_eq!(frame(&mut app).0, 0);
    let s = debug_draw(&mut app, json!({"character_supporting_volume": true}));
    assert_eq!(s["character_supporting_volume"], true);
    frame(&mut app);
    // The supporting volume's plane: a square, its diagonals and the normal arrow.
    assert!(frame(&mut app).0 >= 9);
    debug_draw(&mut app, json!({"enabled": false}));
    assert_eq!(frame(&mut app), (0, 0, 0));
}

#[test]
fn skeletons_draw_the_pose_of_every_ragdoll() {
    let mut app = app();
    app.invoke(
        "physics.ragdoll.create",
        json!({"position": [3.0, 0.0, 0.0]}),
    )
    .unwrap();
    let only_skeletons = json!({"enabled": true, "shapes": false, "wireframe": false,
        "constraints": false, "constraint_limits": false});
    let s = debug_draw(&mut app, only_skeletons);
    assert_eq!(s["skeletons"], false);
    assert_eq!(frame(&mut app).0, 0);
    debug_draw(&mut app, json!({"skeletons": true}));
    // 11 joint-to-parent lines and an arrow per axis of each of the 12 joints.
    assert!(frame(&mut app).0 >= 11 + 12 * 3);
}

#[test]
fn each_frame_replaces_the_last_frames_line_sets() {
    let mut app = app();
    debug_draw(
        &mut app,
        json!({"enabled": true, "bounding_boxes": true, "constraints": false}),
    );
    let one_frame = frame(&mut app);
    assert!(one_frame.0 > 0 && one_frame.1 > 0);
    let sets = overlay(&mut app).3;
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(frame(&mut app), one_frame);
    assert_eq!(overlay(&mut app).3, sets);
}
