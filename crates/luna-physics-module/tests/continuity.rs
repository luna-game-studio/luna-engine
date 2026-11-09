//! Joints, characters, vehicles, ragdolls and soft bodies carry on exactly across disabling and
//! re-enabling the module, and across save_state / restore_state.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_scene::Transform;
use serde_json::{Value, json};

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

/// A scene with one of everything, all moving; returns the cloth and the character entities.
fn scene() -> (App, u64, Vec<Value>) {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    invoke(
        &mut app,
        "physics.body.create",
        json!({"shape": {"kind": "box", "half_extents": [30.0, 0.5, 30.0]}, "motion_type": "static", "position": [0.0, -0.5, 0.0]}),
    );
    let link = |app: &mut App, x: f32| {
        invoke(
            app,
            "physics.body.create",
            json!({"shape": {"kind": "box", "half_extents": [0.25, 0.05, 0.05]}, "position": [x, 4.0, 0.0]}),
        )["entity"]
            .clone()
    };
    let a = link(&mut app, 0.25);
    let b = link(&mut app, 0.75);
    let hinge = invoke(
        &mut app,
        "physics.constraint.create",
        json!({"type": "hinge", "body2": a, "settings": {"point1": [0.0, 4.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}}),
    )["entity"]
        .clone();
    invoke(
        &mut app,
        "physics.constraint.create",
        json!({"type": "point", "body1": a, "body2": b, "settings": {"point1": [0.5, 4.0, 0.0]}}),
    );
    invoke(
        &mut app,
        "physics.constraint_motor.set",
        json!({"entity": hinge, "state": "velocity", "target_angular_velocity": 2.0}),
    );
    let c = invoke(
        &mut app,
        "physics.character.create",
        json!({"position": [-4.0, 0.0, 0.0]}),
    )["entity"]
        .clone();
    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": c, "velocity": [1.5, 0.0, 0.0]}),
    );
    let r = invoke(
        &mut app,
        "physics.character.create",
        json!({"kind": "rigid", "position": [-4.0, 0.0, 3.0]}),
    )["entity"]
        .clone();
    invoke(
        &mut app,
        "physics.character.move",
        json!({"entity": r, "velocity": [0.0, 0.0, 1.0], "jump": 3.0}),
    );
    let car = invoke(
        &mut app,
        "physics.vehicle.create",
        json!({"kind": "car", "position": [0.0, 1.0, 8.0]}),
    )["entity"]
        .clone();
    invoke(
        &mut app,
        "physics.vehicle_input.set",
        json!({"entity": car, "forward": 1.0, "right": 0.2}),
    );
    let doll = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"position": [6.0, 0.0, 0.0]}),
    )["entity"]
        .clone();
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": doll, "mode": "motors", "turns": [{"joint": "UpperArmL", "axis": [0.0, 0.0, 1.0], "angle": 1.0}]}),
    );
    let cloth = invoke(
        &mut app,
        "physics.soft.create",
        json!({"preset": "cloth", "size_x": 8, "position": [0.0, 3.0, -4.0]}),
    )["entity"]
        .as_u64()
        .unwrap();
    run(&mut app, 5);
    // A pin changed at runtime is not part of the creation settings.
    invoke(
        &mut app,
        "physics.soft_pin.set",
        json!({"entity": cloth, "vertices": [0], "pinned": false}),
    );
    (app, cloth, vec![c, r])
}

/// Every entity's pose (in entity order), the cloth's vertices and every character's state.
fn observe(app: &mut App, cloth: u64, chars: &[Value]) -> Vec<String> {
    let mut poses = Vec::new();
    app.world
        .query::<(Entity, &Transform)>()
        .for_each(&mut app.world, |(e, t)| poses.push((e.to_bits(), *t)));
    poses.sort_by_key(|&(e, _)| e);
    let mut out: Vec<String> = poses.iter().map(|(e, t)| format!("{e} {t:?}")).collect();
    out.push(
        invoke(
            app,
            "physics.soft.get",
            json!({"entity": cloth, "vertices": true}),
        )["positions"]
            .to_string(),
    );
    for c in chars {
        out.push(invoke(app, "physics.character.get", json!({"entity": c})).to_string());
    }
    out
}

#[test]
fn every_object_carries_on_exactly_across_disabling_the_module() {
    let (mut straight, cloth, chars) = scene();
    run(&mut straight, 60);
    let (mut paused, same, _) = scene();
    run(&mut paused, 30);
    paused.disable_module("luna.physics").unwrap();
    run(&mut paused, 5);
    paused.enable_module("luna.physics").unwrap();
    run(&mut paused, 30);
    let (a, b) = (
        observe(&mut straight, cloth, &chars),
        observe(&mut paused, same, &chars),
    );
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(a, b);
    }
}

/// A ball falling far from everything else.
fn far_ball(app: &mut App) {
    use luna_physics_module::{MotionType, RigidBody, ShapeDesc, Velocity};
    let s = ShapeDesc::Sphere { radius: 0.5 }
        .spawn(&mut app.world)
        .unwrap();
    app.world.spawn((
        Transform::from_translation([100.0, 5.0, 100.0]),
        RigidBody::new(s, MotionType::Dynamic),
        Velocity::default(),
    ));
}

#[test]
fn a_body_spawned_while_disabled_leaves_the_others_exact() {
    let (mut straight, cloth, chars) = scene();
    run(&mut straight, 30);
    far_ball(&mut straight);
    run(&mut straight, 30);
    let (mut paused, _, _) = scene();
    run(&mut paused, 30);
    paused.disable_module("luna.physics").unwrap();
    far_ball(&mut paused);
    paused.enable_module("luna.physics").unwrap();
    run(&mut paused, 30);
    assert_same(
        &observe(&mut straight, cloth, &chars),
        &observe(&mut paused, cloth, &chars),
    );
}

#[test]
fn restore_state_rewinds_characters_vehicles_and_ragdolls_too() {
    let (mut app, cloth, chars) = scene();
    run(&mut app, 20);
    invoke(&mut app, "physics.state.save", json!({"name": "mid"}));
    let before = observe(&mut app, cloth, &chars);
    run(&mut app, 30);
    invoke(&mut app, "physics.state.restore", json!({"name": "mid"}));
    let after = observe(&mut app, cloth, &chars);
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a, b);
    }
}

fn assert_same(a: &[String], b: &[String]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a, b);
    }
}

fn empty_app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

#[test]
fn a_world_snapshot_taken_right_after_save_state_restores_exactly() {
    let (mut straight, cloth, chars) = scene();
    run(&mut straight, 60);
    let (mut app, _, _) = scene();
    run(&mut app, 30);
    invoke(&mut app, "physics.state.save", json!({}));
    let snapshot = app.world.snapshot(false);
    run(&mut app, 20);
    app.world.restore(&snapshot).unwrap();
    run(&mut app, 30);
    assert_same(
        &observe(&mut straight, cloth, &chars),
        &observe(&mut app, cloth, &chars),
    );
}

#[test]
fn a_world_snapshot_taken_while_disabled_restores_exactly_in_another_app() {
    let (mut straight, cloth, chars) = scene();
    run(&mut straight, 60);
    let (mut paused, _, _) = scene();
    run(&mut paused, 30);
    paused.disable_module("luna.physics").unwrap();
    let snapshot = paused.world.snapshot(false);
    let mut app = empty_app();
    app.world.restore(&snapshot).unwrap();
    run(&mut app, 30);
    assert_same(
        &observe(&mut straight, cloth, &chars),
        &observe(&mut app, cloth, &chars),
    );
}

/// The bodies `physics.stats` counts.
fn bodies(app: &mut App) -> Value {
    invoke(app, "physics.stats", json!({}))["bodies"].clone()
}

#[test]
fn a_world_snapshot_without_a_state_blob_restores_the_same_way_every_time() {
    let (mut app, cloth, chars) = scene();
    run(&mut app, 30);
    let snapshot = app.world.snapshot(false);
    let count = bodies(&mut app);
    let restored = || {
        let mut app = empty_app();
        app.world.restore(&snapshot).unwrap();
        app.update();
        let n = bodies(&mut app);
        run(&mut app, 30);
        (n, observe(&mut app, cloth, &chars))
    };
    let (n, a) = restored();
    assert_eq!(n, count, "every body is made again");
    let (_, b) = restored();
    assert_same(&a, &b);
}

#[test]
fn named_states_are_children_of_the_singleton_and_restore_after_reenabling() {
    let (mut app, cloth, chars) = scene();
    run(&mut app, 20);
    invoke(&mut app, "physics.state.save", json!({"name": "mid"}));
    let before = observe(&mut app, cloth, &chars);
    let single = app.world.find_singleton("luna.physics").unwrap();
    let blob = app.world.blob_id(luna_physics_module::STATE_BLOB).unwrap();
    let slots: Vec<Entity> = app
        .world
        .children(single)
        .filter(|&c| {
            app.world
                .get::<luna_physics_module::PhysicsSavedState>(c)
                .is_some()
        })
        .collect();
    assert_eq!(slots.len(), 1);
    assert!(app.world.blob(slots[0], blob).is_some());
    run(&mut app, 10);
    app.disable_module("luna.physics").unwrap();
    app.enable_module("luna.physics").unwrap();
    run(&mut app, 10);
    invoke(&mut app, "physics.state.restore", json!({"name": "mid"}));
    assert_same(&before, &observe(&mut app, cloth, &chars));
}
