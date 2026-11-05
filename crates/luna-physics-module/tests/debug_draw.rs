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
fn step_drawing_shows_what_the_step_did_and_stops_when_disabled() {
    use luna_physics_module::Physics;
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
    let world = |app: &App| {
        app.world
            .resource::<Physics>()
            .unwrap()
            .world
            .step_draw_settings()
    };
    assert!(world(&app).contact_manifolds);
    debug_draw(&mut app, json!({"enabled": false}));
    assert_eq!(frame(&mut app), (0, 0, 0));
    assert!(!world(&app).any());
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
