//! Settings as Registry data on the `luna.physics` singleton: gravity, pause, solver and sleep
//! settings, collision group filter tables and debug drawing.

mod common;

use common::*;
use luna_app::App;
use luna_physics_module::{
    GROUP_FILTER_PAIRS_BLOB, PHYSICS, PhysicsDebugSettings, PhysicsGroupFilter, PhysicsSettings,
    RigidBody, Velocity, physics_of,
};
use luna_renderer::{DebugBatch, LineSet};
use serde_json::json;

#[test]
fn the_singleton_holds_the_default_settings() {
    let mut app = app();
    let s = *settings(&mut app);
    assert_eq!(s, PhysicsSettings::default());
    assert_eq!(s.gravity, [0.0, -9.81, 0.0]);
    assert_eq!(
        (s.paused, s.collision_steps, s.num_velocity_steps),
        (false, 1, 10)
    );
}

#[test]
fn gravity_on_the_singleton_changes_how_bodies_fall() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    settings(&mut app).gravity = [3.0, 0.0, 0.0];
    run(&mut app, 30);
    let p = translation(&app, b);
    assert!(p[0] > 0.2 && (p[1] - 10.0).abs() < 1e-4, "{p:?}");
}

#[test]
fn pausing_through_the_singleton_stops_bodies_while_physics_step_advances_them() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    run(&mut app, 2);
    settings(&mut app).paused = true;
    let y0 = translation(&app, b)[1];
    run(&mut app, 20);
    assert_eq!(translation(&app, b)[1], y0, "paused");
    app.invoke("physics.step", json!({"steps": 30})).unwrap();
    assert!(translation(&app, b)[1] < y0, "stepped");
    assert!(settings(&mut app).paused, "still paused after stepping");
    let y1 = translation(&app, b)[1];
    run(&mut app, 5);
    assert_eq!(translation(&app, b)[1], y1);
    settings(&mut app).paused = false;
    run(&mut app, 5);
    assert!(translation(&app, b)[1] < y1);
}

#[test]
fn solver_and_sleep_settings_on_the_singleton_reach_the_simulation() {
    let mut app = app();
    {
        let s = settings(&mut app);
        s.num_velocity_steps = 4;
        s.num_position_steps = 1;
        s.allow_sleeping = false;
        s.baumgarte = 0.3;
    }
    app.update();
    let p = physics_of(&app.registry).unwrap();
    let s = p.world.settings();
    assert_eq!((s.num_velocity_steps, s.num_position_steps), (4, 1));
    assert!(!s.allow_sleeping);
    assert_eq!(s.baumgarte, 0.3);
}

#[test]
fn out_of_range_settings_are_clamped_and_the_component_keeps_what_was_written() {
    let mut app = app();
    {
        let s = settings(&mut app);
        s.num_velocity_steps = 0;
        s.num_position_steps = 1000;
        s.penetration_slop = -1.0;
        s.baumgarte = f32::NAN;
        s.gravity = [0.0, f32::INFINITY, 0.0];
    }
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    run(&mut app, 10);
    let p = physics_of(&app.registry).unwrap();
    let s = p.world.settings();
    assert_eq!((s.num_velocity_steps, s.num_position_steps), (1, 255));
    assert_eq!(s.penetration_slop, 0.0);
    assert_eq!(s.baumgarte, PhysicsSettings::default().baumgarte);
    assert_eq!(p.world.gravity().to_array(), [0.0; 3]);
    drop(p);
    assert_eq!(translation(&app, b)[1], 10.0, "no gravity");
    assert_eq!(settings(&mut app).num_velocity_steps, 0);
}

#[test]
fn settings_survive_disable_and_enable_and_a_registry_snapshot() {
    let mut app = app();
    settings(&mut app).gravity = [0.0, -3.0, 0.0];
    settings(&mut app).num_velocity_steps = 17;
    app.update();
    app.disable_module(PHYSICS).unwrap();
    app.enable_module(PHYSICS).unwrap();
    app.update();
    assert_eq!(settings(&mut app).num_velocity_steps, 17);
    let applied = physics_of(&app.registry)
        .unwrap()
        .world
        .settings()
        .num_velocity_steps;
    assert_eq!(applied, 17);
    let snapshot = app.invoke("ecs.snapshot.save", json!({})).unwrap();
    settings(&mut app).gravity = [0.0, -20.0, 0.0];
    app.update();
    app.invoke("ecs.snapshot.restore", snapshot).unwrap();
    app.update();
    let g = physics_of(&app.registry)
        .unwrap()
        .world
        .gravity()
        .to_array();
    assert_eq!(g, [0.0, -3.0, 0.0]);
}

#[test]
fn a_removed_settings_component_is_put_back_with_the_running_settings() {
    let mut app = app();
    settings(&mut app).num_velocity_steps = 6;
    app.update();
    let single = app.registry.singleton(PHYSICS);
    app.registry.remove::<PhysicsSettings>(single);
    app.update();
    assert_eq!(settings(&mut app).num_velocity_steps, 6);
}

/// A ball in group 7 of filter `handle` with `sub_group`.
fn grouped(app: &mut App, handle: u32, sub_group: u32, y: f32) -> luna_ecs::Entity {
    let mut rb = dynamic();
    (rb.group_filter, rb.group_id, rb.sub_group_id) = (handle, 7, sub_group);
    body(app, sphere(0.5), rb, [0.0, y, 0.0])
}

#[test]
fn a_group_filter_table_in_the_registry_lets_its_disabled_sub_groups_pass_through_each_other() {
    let mut app = app();
    ground(&mut app);
    let filter = app.registry.spawn((PhysicsGroupFilter {
        handle: 3,
        sub_groups: 3,
    },));
    let pairs = app.registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
    let bytes: Vec<u8> = [0u32, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    app.registry.set_blob(filter, pairs, bytes);
    let base = grouped(&mut app, 3, 0, 0.5);
    let through = grouped(&mut app, 3, 1, 3.0);
    let stacked = grouped(&mut app, 3, 2, 5.0);
    run(&mut app, 120);
    let y = |app: &App, e| translation(app, e)[1];
    assert!((y(&app, base) - 0.5).abs() < 0.05, "{}", y(&app, base));
    assert!(
        (y(&app, through) - 0.5).abs() < 0.05,
        "{}",
        y(&app, through)
    );
    assert!(y(&app, stacked) > 1.3, "{}", y(&app, stacked));
}

#[test]
fn a_changed_group_filter_table_reaches_live_bodies_naming_it() {
    let mut app = app();
    ground(&mut app);
    let h = luna_physics_module::layers::add_group_filter(&mut app.registry, 2, &[]).unwrap();
    assert_eq!(h, 0);
    let base = grouped(&mut app, h, 0, 0.5);
    let top = grouped(&mut app, h, 1, 2.0);
    run(&mut app, 60);
    assert!(
        translation(&app, top)[1] > 1.3,
        "stacked while both collide"
    );
    let table = luna_physics_module::layers::add_group_filter(&mut app.registry, 2, &[[0, 1]]);
    assert_eq!(table.unwrap(), 1);
    // Table 0 now disables the pair too.
    let pairs = app.registry.register_blob(GROUP_FILTER_PAIRS_BLOB);
    let single = app.registry.singleton(PHYSICS);
    let first = app.registry.children(single).find(|&c| {
        app.registry
            .get::<PhysicsGroupFilter>(c)
            .is_some_and(|f| f.handle == 0)
    });
    let bytes: Vec<u8> = [0u32, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    app.registry.set_blob(first.unwrap(), pairs, bytes);
    app.registry.get_mut::<Velocity>(top).unwrap().linear = [0.0, -0.1, 0.0];
    run(&mut app, 120);
    assert!(
        (translation(&app, top)[1] - 0.5).abs() < 0.05,
        "sank into the base"
    );
    assert!((translation(&app, base)[1] - 0.5).abs() < 0.05);
}

#[test]
fn a_body_naming_a_group_filter_no_table_has_gets_no_body() {
    let mut app = app();
    let first = ball(&mut app, [0.0; 3]);
    let shape = app.registry.get::<RigidBody>(first).unwrap().shape;
    let rb = RigidBody {
        shape,
        group_filter: 9,
        ..dynamic()
    };
    let b = app
        .registry
        .spawn((at([0.0, 1.0, 0.0]), Velocity::default(), rb));
    run(&mut app, 1);
    assert_eq!(
        app.registry
            .get::<luna_physics_module::PhysicsBody>(b)
            .unwrap()
            .id,
        0
    );
}

fn with_overlay() -> App {
    let mut app = App::new();
    // The renderer's overlay components, without a renderer.
    app.registry.register::<LineSet>();
    app.registry.register::<DebugBatch>();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    app
}

fn line_sets(app: &mut App) -> usize {
    let mut n = 0;
    app.registry
        .query::<&LineSet>()
        .for_each(&mut app.registry, |_| n += 1);
    n
}

#[test]
fn debug_drawing_turned_on_through_the_singleton_draws_and_off_clears() {
    let mut app = with_overlay();
    ground(&mut app);
    app.update();
    assert_eq!(line_sets(&mut app), 0);
    let single = app.registry.singleton(PHYSICS);
    let s = app
        .registry
        .get_mut::<PhysicsDebugSettings>(single)
        .unwrap();
    assert!(!s.enabled && s.wireframe && s.depth_test);
    s.enabled = true;
    app.update();
    assert!(line_sets(&mut app) > 0);
    app.registry
        .get_mut::<PhysicsDebugSettings>(single)
        .unwrap()
        .enabled = false;
    app.update();
    assert_eq!(line_sets(&mut app), 0);
}

#[test]
fn debug_settings_read_and_write_as_json_by_name() {
    let s = PhysicsDebugSettings::default();
    assert_eq!(s.to_json()["shape_color"], "motion_type");
    assert_eq!(s.to_json()["soft_body_constraint_color"], "type");
    let on = s
        .with_json(&json!({"enabled": true, "contacts": true, "shape_color": "sleep"}))
        .unwrap();
    assert!(on.enabled && on.contacts);
    assert_eq!(on.shape_color, 3);
    assert_eq!(on.to_json()["shape_color"], "sleep");
    for bad in [
        json!({"colour": "red"}),
        json!({"contacts": 1}),
        json!({"shape_color": "rainbow"}),
    ] {
        assert!(s.with_json(&bad).is_err(), "{bad}");
    }
}
