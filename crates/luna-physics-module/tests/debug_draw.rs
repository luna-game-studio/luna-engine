//! `physics.debug_draw`: physics drawn into the renderer's debug overlay.

use luna_app::App;
use luna_physics_module::{PhysicsDebugDraw, PhysicsModule};
use luna_renderer::DebugDraw;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.world.insert_resource(DebugDraw::default());
    app.add_module(PhysicsModule).unwrap();
    for (shape, motion_type, y) in [
        (
            json!({"kind": "box", "half_extents": [5.0, 0.5, 5.0]}),
            "static",
            -0.5,
        ),
        (json!({"kind": "sphere", "radius": 0.5}), "dynamic", 0.6),
    ] {
        let args = json!({"shape": shape, "motion_type": motion_type, "position": [0.0, y, 0.0]});
        app.invoke("physics.create_body", args).unwrap();
    }
    app
}

fn debug_draw(app: &mut App, args: Value) -> Value {
    app.invoke("physics.debug_draw", args).unwrap()
}

/// Runs a frame and returns (lines, batch draws, live batches) the overlay got, then clears the
/// frame's items as the renderer does after drawing.
fn frame(app: &mut App) -> (usize, usize, usize) {
    app.update();
    let draw = app.world.resource_mut::<DebugDraw>().unwrap();
    let counts = (draw.lines(), draw.batch_draws(), draw.batch_count());
    draw.clear();
    counts
}

#[test]
fn nothing_is_drawn_until_debug_drawing_is_enabled() {
    let mut app = app();
    assert_eq!(debug_draw(&mut app, json!({}))["enabled"], false);
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert!(app.world.resource::<DebugDraw>().unwrap().is_empty());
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
fn turning_debug_drawing_off_releases_its_overlay_batches() {
    let mut app = app();
    debug_draw(&mut app, json!({"enabled": true}));
    assert!(frame(&mut app).2 > 0);
    debug_draw(&mut app, json!({"enabled": false}));
    assert_eq!(frame(&mut app), (0, 0, 0));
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
fn bad_settings_are_rejected_and_change_nothing() {
    let mut app = app();
    for args in [
        json!({"enabled": true, "colour": "red"}),
        json!({"enabled": true, "contacts": 1}),
        json!({"enabled": true, "shape_color": "rainbow"}),
    ] {
        assert!(
            app.invoke("physics.debug_draw", args.clone()).is_err(),
            "{args}"
        );
    }
    let settings = &app.world.resource::<PhysicsDebugDraw>().unwrap().settings;
    assert!(!settings.enabled);
    let s = debug_draw(&mut app, json!({"shape_color": "sleep"}));
    assert_eq!(s["shape_color"], "sleep");
    assert_eq!(s["soft_body_constraint_color"], "type");
}

#[test]
fn virtual_characters_are_drawn_unless_turned_off() {
    let mut app = app();
    let args = json!({"position": [3.0, 0.9, 0.0], "inner_body": false});
    app.invoke("physics.character.create", args).unwrap();
    let s = debug_draw(&mut app, json!({"enabled": true}));
    assert_eq!(s["characters"], true);
    // The floor, the ball and the character's capsule (its cylinder and two caps).
    assert_eq!(frame(&mut app).1, 2 + 3);
    debug_draw(&mut app, json!({"characters": false}));
    assert_eq!(frame(&mut app).1, 2);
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
fn without_a_consumer_clearing_the_overlay_its_items_stop_growing() {
    let mut app = app();
    debug_draw(
        &mut app,
        json!({"enabled": true, "bounding_boxes": true, "constraints": false}),
    );
    app.update();
    let draw = app.world.resource::<DebugDraw>().unwrap();
    let one_frame = (draw.lines(), draw.batch_draws());
    assert!(one_frame.0 > 0 && one_frame.1 > 0);
    // Nothing clears the overlay, as with the renderer module disabled.
    for _ in 0..10 {
        app.update();
    }
    let draw = app.world.resource::<DebugDraw>().unwrap();
    assert_eq!((draw.lines(), draw.batch_draws()), one_frame);
    // Once something clears it again, drawing resumes.
    frame(&mut app);
    assert_eq!(frame(&mut app).0, one_frame.0);
}
