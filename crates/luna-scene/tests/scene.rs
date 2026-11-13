use luna_app::App;
use luna_ecs::{CORE, Entity, QueryState, Registry, Stage, SystemDesc, Time};
use luna_scene::{
    GlobalTransform, InheritedVisibility, Interpolated, RenderTransform, SceneModule, Transform,
    Visibility,
};

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app
}

fn global_translation(app: &App, e: Entity) -> [f32; 3] {
    app.registry.get::<GlobalTransform>(e).unwrap().translation
}

#[test]
fn the_scene_module_keeps_the_module_contract() {
    luna_app::testing::check_module(app, luna_scene::SCENE).unwrap();
}

#[test]
fn the_scene_capabilities_are_described_and_their_examples_run() {
    let with_an_entity = || {
        let mut app = app();
        app.registry.spawn((Transform::IDENTITY,));
        app
    };
    luna_app::testing::check_capabilities(with_an_entity, luna_scene::SCENE).unwrap();
}

#[test]
fn a_pose_looking_along_a_direction_points_its_own_minus_z_there() {
    // Straight back is the one direction with no shortest turn to it, and a length of zero has no
    // direction at all.
    for direction in [
        [0.3, -0.8, -0.5],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        [0.0, -2.0, 0.0],
    ] {
        let pose = Transform::looking_along(direction);
        let aim = pose.world_from_local().transform_vector3(glam::Vec3::NEG_Z);
        let wanted = glam::Vec3::from_array(direction).normalize();
        assert!((aim - wanted).length() < 1e-5, "{direction:?}: {aim}");
        assert_eq!((pose.translation, pose.scale), ([0.0; 3], [1.0; 3]));
    }
    assert_eq!(Transform::looking_along([0.0; 3]), Transform::IDENTITY);
}

#[test]
fn moving_a_parent_moves_its_childs_global_transform() {
    let mut app = app();
    let parent = app
        .registry
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .registry
        .spawn((Transform::from_translation([0.0, 2.0, 0.0]),));
    app.registry.attach(child, parent, None).unwrap();
    app.update();
    assert_eq!(global_translation(&app, child), [1.0, 2.0, 0.0]);

    app.registry
        .get_mut::<Transform>(parent)
        .unwrap()
        .translation = [5.0, 0.0, 0.0];
    app.update();
    assert_eq!(global_translation(&app, child), [5.0, 2.0, 0.0]);
}

#[test]
fn an_unchanged_frame_propagates_no_rows() {
    let mut app = app();
    let parent = app
        .registry
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .registry
        .spawn((Transform::IDENTITY, Visibility::default()));
    app.registry.attach(child, parent, None).unwrap();
    app.update();
    let globals = app.registry.register::<GlobalTransform>();
    let mut globals = app.registry.track_changes(globals);
    let visible = app.registry.register::<InheritedVisibility>();
    let mut visible = app.registry.track_changes(visible);
    app.update();
    assert_eq!(app.registry.read_changes(&mut globals), Some(&[][..]));
    assert_eq!(app.registry.read_changes(&mut visible), Some(&[][..]));
}

#[test]
fn a_root_global_transform_equals_its_transform() {
    let mut app = app();
    let t = Transform {
        translation: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.70710677, 0.70710677],
        scale: [2.0, 2.0, 2.0],
    };
    let e = app.registry.spawn((t,));
    app.update();
    let g = *app.registry.get::<GlobalTransform>(e).unwrap();
    assert!(g.affine().abs_diff_eq(t.affine(), 1e-6));
}

#[test]
fn hiding_a_parent_hides_its_subtree_and_showing_it_shows_it_again() {
    let mut app = app();
    let parent = app
        .registry
        .spawn((Transform::IDENTITY, Visibility::default()));
    let child = app.registry.spawn((Transform::IDENTITY,));
    let grandchild = app.registry.spawn((Transform::IDENTITY,));
    app.registry.attach(child, parent, None).unwrap();
    app.registry.attach(grandchild, child, None).unwrap();
    let visible = |app: &App, e| app.registry.get::<InheritedVisibility>(e).unwrap().visible;
    app.update();
    assert!(visible(&app, grandchild));

    app.registry.get_mut::<Visibility>(parent).unwrap().visible = false;
    app.update();
    assert!(!visible(&app, parent) && !visible(&app, child) && !visible(&app, grandchild));

    app.registry.get_mut::<Visibility>(parent).unwrap().visible = true;
    app.update();
    assert!(visible(&app, grandchild));
}

#[test]
fn a_detached_child_keeps_only_its_own_transform() {
    let mut app = app();
    let parent = app
        .registry
        .spawn((Transform::from_translation([1.0, 0.0, 0.0]),));
    let child = app
        .registry
        .spawn((Transform::from_translation([0.0, 2.0, 0.0]),));
    app.registry.attach(child, parent, None).unwrap();
    app.update();
    app.registry.detach(child).unwrap();
    app.update();
    assert_eq!(global_translation(&app, child), [0.0, 2.0, 0.0]);
}

#[test]
fn removing_the_transform_removes_the_global_transform() {
    let mut app = app();
    let e = app.registry.spawn((Transform::IDENTITY,));
    app.update();
    app.registry.remove::<Transform>(e);
    app.update();
    assert!(app.registry.get::<GlobalTransform>(e).is_none());
}

#[test]
fn an_interpolated_entity_is_drawn_between_its_last_two_fixed_steps() {
    let mut app = app();
    let e = app.registry.spawn((Transform::IDENTITY, Interpolated {}));
    // Gameplay in the fixed step moves the entity one unit per step.
    let transform = app.registry.register::<Transform>();
    let mover = SystemDesc {
        writes: vec![transform],
        ..SystemDesc::new("test.move", Stage::Fixed)
    };
    app.with_module("luna.core", |ctx| {
        ctx.system(mover, move |w: &mut Registry, _: &mut QueryState<()>| {
            w.get_mut::<Transform>(e).unwrap().translation[0] += 1.0;
        })
    })
    .unwrap()
    .unwrap();
    let core = app.registry.singleton(CORE);
    let dt = 1.0 / 60.0;
    let render_x = |app: &mut App, delta: f64| {
        let time = Time {
            delta,
            ..Time::default()
        };
        app.registry.insert(core, (time,));
        app.update();
        app.registry.get::<RenderTransform>(e).unwrap().translation[0]
    };
    // 1.5 steps: one step runs (x = 1); the entity is new, so both steps are x = 1.
    assert!((render_x(&mut app, 1.5 * dt) - 1.0).abs() < 1e-4);
    // 2.0 more (2.5 accumulated): two steps run (x = 2, 3), alpha 0.5 blends them.
    assert!((render_x(&mut app, 2.0 * dt) - 2.5).abs() < 1e-4);
    // 0.25 more: no step, alpha 0.75.
    assert!((render_x(&mut app, 0.25 * dt) - 2.75).abs() < 1e-4);
    assert_eq!(global_translation(&app, e), [3.0, 0.0, 0.0]);

    app.registry.remove::<Interpolated>(e);
    app.update();
    assert!(app.registry.get::<RenderTransform>(e).is_none());
}

#[test]
fn the_scene_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, luna_scene::SCENE).unwrap();
}
