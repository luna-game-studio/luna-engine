//! World panels: a ray from the camera through the pointer picks the panel quad and routes the
//! pointer to the panel's root at the point it hits.

use luna_ecs::Entity;
use luna_platform_module::{INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED};
use luna_renderer::Camera;
use luna_scene::{SceneModule, Transform};
use luna_ui::draw::spawn_offscreen_root;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

const FOV: f32 = 1.0;
/// The harness screen.
const W: f32 = 1920.0;
const H: f32 = 1080.0;

/// The screen pixel the camera at the origin looking down -Z sees `p` at.
fn project(p: [f32; 3]) -> [f32; 2] {
    let t = (FOV / 2.0).tan();
    let ndc = [p[0] / -p[2] / (t * W / H), p[1] / -p[2] / t];
    [(ndc[0] + 1.0) / 2.0 * W, (1.0 - ndc[1]) / 2.0 * H]
}

struct Scene {
    ui: UiTestApp,
    panel: Entity,
    button: Entity,
}

/// A 2 x 1 panel 2 units in front of the camera showing a 200 x 100 root; `button` covers
/// (100, 25)..(150, 75) of the root and logs its input.
fn scene() -> Scene {
    let mut ui = UiTestApp::new();
    ui.app.add_module(SceneModule).unwrap();
    let registry = ui.registry();
    registry.spawn((
        Transform::IDENTITY,
        Camera {
            fov_y: FOV,
            near: 0.1,
            active: 1,
            target: None,
        },
    ));
    let (root, _) = spawn_offscreen_root(registry, [200, 100], 1.0);
    let panel = registry.spawn((
        Transform::from_translation([0.0, 0.0, -2.0]),
        UiWorldPanel {
            root: Some(root),
            size: [2.0, 1.0],
        },
    ));
    let button = ui.spawn("control", root);
    set_position(ui.registry(), button, [100.0, 25.0], false).unwrap();
    set_size(ui.registry(), button, [50.0, 50.0], false).unwrap();
    ui.registry().insert(button, (UiInputLog {},));
    ui.step();
    ui.events();
    Scene { ui, panel, button }
}

/// The `input` events logged since the last call: source, `INPUT_*` kind, point in its rect.
fn inputs(ui: &mut UiTestApp) -> Vec<(Entity, i64, [f64; 2])> {
    ui.events()
        .into_iter()
        .filter(|e| ui.kind_name(e.0.kind) == "input")
        .map(|e| (e.0.source.unwrap(), e.0.i[0], [e.0.f[0], e.0.f[1]]))
        .collect()
}

#[test]
fn a_ray_click_presses_the_world_panel_node_under_it() {
    let mut s = scene();
    // The root's (125, 50) is the panel's local (0.25, 0): the button's centre.
    let at = project([0.25, 0.0, -2.0]);
    s.ui.click(at);
    let button = INPUT_MOUSE_BUTTON as i64;
    let got = inputs(&mut s.ui);
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!((got[0].0, got[0].1), (s.button, INPUT_POINTER_MOVED as i64));
    for (e, kind, [x, y]) in &got[1..] {
        assert_eq!((*e, *kind), (s.button, button));
        assert!(
            (x - 25.0).abs() < 0.01 && (y - 25.0).abs() < 0.01,
            "{x}, {y}"
        );
    }
    assert!(s.ui.get::<UiState>(s.button).flags & STATE_HOVERED_SELF != 0);

    // Off the button, and off the panel, nothing is pressed.
    s.ui.click(project([-0.5, 0.0, -2.0]));
    s.ui.click(project([1.5, 0.0, -2.0]));
    assert_eq!(inputs(&mut s.ui), []);
    assert_eq!(s.ui.get::<UiState>(s.button).flags & STATE_HOVERED, 0);
}

#[test]
fn the_screen_ui_covers_world_panels_and_a_turned_panel_maps_through_its_pose() {
    let mut s = scene();
    let at = project([0.25, 0.0, -2.0]);
    let cover = s.ui.spawn("control", s.ui.root);
    set_position(s.ui.registry(), cover, [at[0] - 5.0, at[1] - 5.0], false).unwrap();
    set_size(s.ui.registry(), cover, [10.0, 10.0], false).unwrap();
    s.ui.step();
    s.ui.click(at);
    assert_eq!(inputs(&mut s.ui), []);
    s.ui.registry().despawn(cover);

    // Turned half a turn about Y, the panel shows its root mirrored: the root's (125, 50) is
    // now at world x -0.25.
    *s.ui.get_mut::<Transform>(s.panel) = Transform {
        translation: [0.0, 0.0, -2.0],
        rotation: [0.0, 1.0, 0.0, 0.0],
        scale: [1.0; 3],
    };
    s.ui.step();
    s.ui.click(project([-0.25, 0.0, -2.0]));
    let got = inputs(&mut s.ui);
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got.iter().all(|g| g.0 == s.button));
}
