//! Texture buttons: Godot's `test_texture_button.cpp` (defaults, minimum sizes, the click mask
//! under each stretch mode) and the texture each state draws.

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim,
};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::button::*;
use luna_ui::widgets::visuals::{
    STRETCH_KEEP, STRETCH_KEEP_ASPECT_COVERED, STRETCH_SCALE, STRETCH_TILE,
};
use luna_ui::*;

fn texture(registry: &mut Registry, w: u32, h: u32) -> Entity {
    draw::spawn_texture(registry, w, h, vec![255; (w * h * 4) as usize])
}

/// A texture button at (0, 0), set up by `edit`, laid out once.
fn texture_button(edit: impl FnOnce(&mut Registry, Entity)) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let b = ui.spawn("texture_button", root);
    edit(ui.registry(), b);
    ui.step();
    (ui, b)
}

fn edit(registry: &mut Registry, b: Entity) -> &mut UiTextureButton {
    registry.get_mut::<UiTextureButton>(b).unwrap()
}

#[test]
fn a_texture_button_starts_without_textures_keeping_their_size() {
    let (mut ui, b) = texture_button(|_, _| {});
    let t = ui.get::<UiTextureButton>(b);
    assert_eq!(
        (t.normal, t.pressed, t.hover, t.disabled, t.focused),
        (None, None, None, None, None)
    );
    assert_eq!(t.click_mask, None);
    assert!(!t.ignore_texture_size && !t.flip_h && !t.flip_v);
    assert_eq!(t.stretch_mode, STRETCH_KEEP);
    assert_eq!(ui.get::<UiMouse>(b).filter, MOUSE_STOP);
    assert_eq!(ui.get::<UiFocus>(b).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMeasure>(b).min, [0.0, 0.0]);
    let _ = ui.registry();
}

#[test]
fn the_minimum_is_the_first_of_normal_pressed_hover_and_the_mask() {
    let (ui, b) = texture_button(|w, b| {
        let (n, p) = (texture(w, 16, 8), texture(w, 10, 20));
        let e = edit(w, b);
        e.normal = Some(n);
        e.pressed = Some(p);
    });
    assert_eq!(ui.get::<UiMeasure>(b).min, [16.0, 8.0]);
    let (ui, b) = texture_button(|w, b| {
        let (p, h) = (texture(w, 10, 20), texture(w, 4, 4));
        let e = edit(w, b);
        e.pressed = Some(p);
        e.hover = Some(h);
    });
    assert_eq!(ui.get::<UiMeasure>(b).min, [10.0, 20.0]);
    let (ui, b) = texture_button(|w, b| {
        let h = texture(w, 4, 4);
        edit(w, b).hover = Some(h);
    });
    assert_eq!(ui.get::<UiMeasure>(b).min, [4.0, 4.0]);
    let (ui, b) = texture_button(|w, b| {
        let m = spawn_bitmap(w, [7, 5], vec![0; 35]);
        edit(w, b).click_mask = Some(m);
    });
    assert_eq!(ui.get::<UiMeasure>(b).min, [7.0, 5.0]);
}

#[test]
fn ignoring_the_texture_size_leaves_no_minimum() {
    let (ui, b) = texture_button(|w, b| {
        let n = texture(w, 32, 16);
        let e = edit(w, b);
        e.normal = Some(n);
        e.ignore_texture_size = true;
    });
    assert_eq!(ui.get::<UiMeasure>(b).min, [0.0, 0.0]);
}

/// Whether the button is the node found at `p`.
fn hit(ui: &mut UiTestApp, b: Entity, p: [f32; 2]) -> bool {
    find_control(ui.registry(), p) == Some(b)
}

fn sized(registry: &mut Registry, b: Entity, size: [f32; 2]) {
    set_size(registry, b, size, false).unwrap();
}

/// A 4 × 4 mask with only the bit at (2, 2) set.
fn one_bit(registry: &mut Registry) -> Entity {
    let mut bits = vec![0; 16];
    bits[2 * 4 + 2] = 1;
    spawn_bitmap(registry, [4, 4], bits)
}

#[test]
fn without_a_mask_the_whole_rect_is_hit() {
    let (mut ui, b) = texture_button(|w, b| sized(w, b, [20.0, 15.0]));
    assert!(hit(&mut ui, b, [10.0, 7.0]));
    assert!(!hit(&mut ui, b, [25.0, 7.0]));
}

#[test]
fn a_mask_kept_at_its_size_hits_only_its_set_bits() {
    let (mut ui, b) = texture_button(|w, b| {
        let m = one_bit(w);
        edit(w, b).click_mask = Some(m);
        sized(w, b, [4.0, 4.0]);
    });
    assert!(!hit(&mut ui, b, [0.5, 0.5]));
    assert!(hit(&mut ui, b, [2.5, 2.5]));
}

#[test]
fn a_scaled_mask_follows_the_scaled_texture() {
    let (mut ui, b) = texture_button(|w, b| {
        let (t, m) = (texture(w, 10, 10), spawn_bitmap(w, [10, 10], vec![1; 100]));
        let e = edit(w, b);
        e.normal = Some(t);
        e.click_mask = Some(m);
        e.stretch_mode = STRETCH_SCALE;
        sized(w, b, [40.0, 40.0]);
    });
    assert!(hit(&mut ui, b, [20.0, 20.0]));
}

#[test]
fn a_tiled_mask_repeats_with_the_texture() {
    let (mut ui, b) = texture_button(|w, b| {
        let (t, m) = (texture(w, 4, 4), one_bit(w));
        let e = edit(w, b);
        e.normal = Some(t);
        e.click_mask = Some(m);
        e.stretch_mode = STRETCH_TILE;
        sized(w, b, [12.0, 12.0]);
    });
    assert!(!hit(&mut ui, b, [1.0, 1.0]));
    assert!(hit(&mut ui, b, [2.5, 2.5]));
    assert!(hit(&mut ui, b, [6.5, 2.5]), "the second tile");
}

#[test]
fn a_covering_mask_follows_the_cropped_texture() {
    let (mut ui, b) = texture_button(|w, b| {
        let (t, m) = (texture(w, 10, 10), spawn_bitmap(w, [10, 10], vec![1; 100]));
        let e = edit(w, b);
        e.normal = Some(t);
        e.click_mask = Some(m);
        e.stretch_mode = STRETCH_KEEP_ASPECT_COVERED;
        sized(w, b, [20.0, 20.0]);
    });
    assert!(hit(&mut ui, b, [10.0, 10.0]));
}

#[test]
fn a_click_on_a_clear_bit_goes_to_the_node_below() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let below = ui.spawn("button", root);
    sized(ui.registry(), below, [4.0, 4.0]);
    let b = ui.spawn("texture_button", root);
    let m = one_bit(ui.registry());
    edit(ui.registry(), b).click_mask = Some(m);
    sized(ui.registry(), b, [4.0, 4.0]);
    ui.step();
    ui.events();
    ui.click([0.5, 0.5]);
    assert_eq!(ui.take(&["pressed"]), [("pressed".to_string(), below)]);
    ui.click([2.5, 2.5]);
    assert_eq!(ui.take(&["pressed"]), [("pressed".to_string(), b)]);
}

fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [64.0; 2], 1.0);
    app
}

fn prims(app: &mut App) -> Vec<UiPrim> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    ui.order.iter().map(|&i| ui.prims[i as usize]).collect()
}

#[test]
fn each_state_draws_its_texture_falling_back_to_normal() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let b = spawn(&mut app.registry, "texture_button", Some(root)).unwrap();
    let (n, d) = (
        texture(&mut app.registry, 8, 8),
        texture(&mut app.registry, 6, 6),
    );
    edit(&mut app.registry, b).normal = Some(n);
    app.update();
    let ps = prims(&mut app);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].kind_flags & 0xff, PrimKind::Image as u32);
    assert_eq!(ps[0].rect, [0.0, 0.0, 8.0, 8.0]);
    set_disabled(&mut app.registry, b, true);
    app.update();
    assert_eq!(
        prims(&mut app)[0].rect,
        [0.0, 0.0, 8.0, 8.0],
        "normal stands in"
    );
    edit(&mut app.registry, b).disabled = Some(d);
    app.update();
    assert_eq!(prims(&mut app)[0].rect, [0.0, 0.0, 6.0, 6.0]);
}
