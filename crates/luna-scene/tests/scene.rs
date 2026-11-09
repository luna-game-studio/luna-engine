use luna_app::{App, CapError};
use luna_ecs::{CORE, Entity, QueryState, Stage, SystemDesc, Time, World};
use luna_scene::{
    GlobalTransform, InheritedVisibility, Interpolated, RenderTransform, SceneModule, Transform,
    Visibility,
};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app
}

fn global_translation(app: &App, e: Entity) -> [f32; 3] {
    app.world.get::<GlobalTransform>(e).unwrap().translation
}

#[test]
fn the_scene_module_keeps_the_module_contract() {
    luna_app::testing::check_module(app, luna_scene::SCENE).unwrap();
}

#[test]
fn the_scene_capabilities_are_described_and_their_examples_run() {
    let with_an_entity = || {
        let mut app = app();
        app.world.spawn((Transform::IDENTITY,));
        app
    };
    luna_app::testing::check_capabilities(with_an_entity, luna_scene::SCENE).unwrap();
}

#[test]
fn moving_a_parent_moves_its_childs_global_transform() {
    let mut app = app();
    let parent = app
        .world
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .world
        .spawn((Transform::from_translation([0.0, 2.0, 0.0]),));
    app.world.attach(child, parent, None).unwrap();
    app.update();
    assert_eq!(global_translation(&app, child), [1.0, 2.0, 0.0]);

    app.world.get_mut::<Transform>(parent).unwrap().translation = [5.0, 0.0, 0.0];
    app.update();
    assert_eq!(global_translation(&app, child), [5.0, 2.0, 0.0]);
}

#[test]
fn an_unchanged_frame_propagates_no_rows() {
    let mut app = app();
    let parent = app
        .world
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .world
        .spawn((Transform::IDENTITY, Visibility::default()));
    app.world.attach(child, parent, None).unwrap();
    app.update();
    let globals = app.world.register::<GlobalTransform>();
    let mut globals = app.world.track_changes(globals);
    let visible = app.world.register::<InheritedVisibility>();
    let mut visible = app.world.track_changes(visible);
    app.update();
    assert_eq!(app.world.read_changes(&mut globals), Some(&[][..]));
    assert_eq!(app.world.read_changes(&mut visible), Some(&[][..]));
}

#[test]
fn a_root_global_transform_equals_its_transform() {
    let mut app = app();
    let t = Transform {
        translation: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.70710677, 0.70710677],
        scale: [2.0, 2.0, 2.0],
    };
    let e = app.world.spawn((t,));
    app.update();
    let g = *app.world.get::<GlobalTransform>(e).unwrap();
    assert!(g.affine().abs_diff_eq(t.affine(), 1e-6));
}

#[test]
fn writing_an_output_component_through_ecs_set_is_denied() {
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY,));
    app.update();
    let err = app
        .invoke(
            "ecs.set",
            json!({
                "entity": e.to_bits(),
                "components": {"luna-scene::GlobalTransform": {"translation": [9.0, 9.0, 9.0]}},
            }),
        )
        .unwrap_err();
    assert!(matches!(err, CapError::Denied(_)), "{err:?}");
    assert_eq!(global_translation(&app, e), [0.0; 3]);
}

#[test]
fn hiding_a_parent_hides_its_subtree_and_showing_it_shows_it_again() {
    let mut app = app();
    let parent = app
        .world
        .spawn((Transform::IDENTITY, Visibility::default()));
    let child = app.world.spawn((Transform::IDENTITY,));
    let grandchild = app.world.spawn((Transform::IDENTITY,));
    app.world.attach(child, parent, None).unwrap();
    app.world.attach(grandchild, child, None).unwrap();
    let visible = |app: &App, e| app.world.get::<InheritedVisibility>(e).unwrap().visible;
    app.update();
    assert!(visible(&app, grandchild));

    app.world.get_mut::<Visibility>(parent).unwrap().visible = false;
    app.update();
    assert!(!visible(&app, parent) && !visible(&app, child) && !visible(&app, grandchild));

    app.world.get_mut::<Visibility>(parent).unwrap().visible = true;
    app.update();
    assert!(visible(&app, grandchild));
}

#[test]
fn a_detached_child_keeps_only_its_own_transform() {
    let mut app = app();
    let parent = app
        .world
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .world
        .spawn((Transform::from_translation([0.0, 2.0, 0.0]),));
    app.world.attach(child, parent, None).unwrap();
    app.update();
    app.world.detach(child).unwrap();
    app.update();
    assert_eq!(global_translation(&app, child), [0.0, 2.0, 0.0]);
}

#[test]
fn removing_the_transform_removes_the_global_transform() {
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY,));
    app.update();
    app.world.remove::<Transform>(e);
    app.update();
    assert!(app.world.get::<GlobalTransform>(e).is_none());
}

#[test]
fn an_interpolated_entity_is_drawn_between_its_last_two_fixed_steps() {
    let mut app = app();
    let e = app.world.spawn((Transform::IDENTITY, Interpolated {}));
    // Gameplay in the fixed step moves the entity one unit per step.
    let transform = app.world.register::<Transform>();
    let mover = SystemDesc {
        writes: vec![transform],
        ..SystemDesc::new("test.move", Stage::Fixed)
    };
    app.with_module("luna.core", |ctx| {
        ctx.system(mover, move |w: &mut World, _: &mut QueryState<()>| {
            w.get_mut::<Transform>(e).unwrap().translation[0] += 1.0;
        })
    })
    .unwrap()
    .unwrap();
    let core = app.world.singleton(CORE);
    let dt = 1.0 / 60.0;
    let render_x = |app: &mut App, delta: f64| {
        let time = Time {
            delta,
            ..Time::default()
        };
        app.world.insert(core, (time,));
        app.update();
        app.world.get::<RenderTransform>(e).unwrap().translation[0]
    };
    // 1.5 steps: one step runs (x = 1); the entity is new, so both steps are x = 1.
    assert!((render_x(&mut app, 1.5 * dt) - 1.0).abs() < 1e-4);
    // 2.0 more (2.5 accumulated): two steps run (x = 2, 3), alpha 0.5 blends them.
    assert!((render_x(&mut app, 2.0 * dt) - 2.5).abs() < 1e-4);
    // 0.25 more: no step, alpha 0.75.
    assert!((render_x(&mut app, 0.25 * dt) - 2.75).abs() < 1e-4);
    assert_eq!(global_translation(&app, e), [3.0, 0.0, 0.0]);

    app.world.remove::<Interpolated>(e);
    app.update();
    assert!(app.world.get::<RenderTransform>(e).is_none());
}

#[test]
fn the_scene_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, luna_scene::SCENE).unwrap();
}
