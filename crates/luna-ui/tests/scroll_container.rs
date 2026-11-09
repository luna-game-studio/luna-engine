//! Godot's `test_scroll_container.cpp`: scroll modes, the scroll position and its setters,
//! revealing descendants and following the focus; then the wheel, fingers, hints, the focus
//! ring and drawing.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A scroll container of `size` under the screen root holding a control of minimum `content`.
fn scroller(ui: &mut UiTestApp, size: [f32; 2], content: [f32; 2]) -> (Entity, Entity) {
    let sc = ui.spawn("scroll_container", ui.root);
    let child = ui.spawn("control", sc);
    ui.place(child).min_size = content;
    set_size(ui.world(), sc, size, false).unwrap();
    ui.step();
    (sc, child)
}

fn bars_shown(ui: &mut UiTestApp, sc: Entity) -> [bool; 2] {
    let [h, v] = scroll_bars(ui.world(), sc).unwrap();
    [ui.get::<UiCanvas>(h).visible, ui.get::<UiCanvas>(v).visible]
}

fn set_modes(ui: &mut UiTestApp, sc: Entity, mode: u8) {
    let s = ui.get_mut::<UiScroll>(sc);
    s.horizontal_mode = mode;
    s.vertical_mode = mode;
}

fn resize(ui: &mut UiTestApp, sc: Entity, size: [f32; 2]) {
    set_size(ui.world(), sc, size, false).unwrap();
    ui.step();
}

#[test]
fn a_scroll_container_starts_with_auto_modes_clipping_and_hidden_bars_for_small_content() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [20.0, 20.0]);
    let s = ui.get::<UiScroll>(sc);
    assert_eq!(s.horizontal_mode, SCROLL_MODE_AUTO);
    assert_eq!(s.vertical_mode, SCROLL_MODE_AUTO);
    assert_eq!(s.hint_mode, SCROLL_HINT_MODE_DISABLED);
    assert!(!s.tile_hint);
    assert!(!s.follow_focus);
    assert!(!s.horizontal_by_default);
    assert!(!s.draw_focus_border);
    assert!(ui.get::<UiCanvas>(sc).clip_contents);
    assert_eq!(scroll_offset(ui.world(), sc).unwrap(), [0, 0]);
    let [h, v] = scroll_bars(ui.world(), sc).unwrap();
    assert_ne!(h, v);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
}

#[test]
fn each_scroll_mode_shows_its_bars_and_disabled_axes_never_scroll() {
    let mut ui = UiTestApp::new();
    let (sc, content) = scroller(&mut ui, [50.0, 50.0], [100.0, 100.0]);
    let target = ui.spawn("control", content);
    ui.place(target).min_size = [20.0, 20.0];
    set_position(ui.world(), target, [80.0, 80.0], false).unwrap();
    ui.step();
    assert_eq!(bars_shown(&mut ui, sc), [true, true]);
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);

    set_modes(&mut ui, sc, SCROLL_MODE_DISABLED);
    resize(&mut ui, sc, [50.0, 50.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
    set_scroll(ui.world(), sc, 0, 0).unwrap();
    set_scroll(ui.world(), sc, 1, 0).unwrap();
    ensure_control_visible(ui.world(), sc, target).unwrap();
    ui.step();
    assert_eq!(scroll_offset(ui.world(), sc).unwrap(), [0, 0]);
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);

    set_modes(&mut ui, sc, SCROLL_MODE_SHOW_ALWAYS);
    resize(&mut ui, sc, [50.0, 50.0]);
    assert_eq!(bars_shown(&mut ui, sc), [true, true]);
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [true, true]);

    set_modes(&mut ui, sc, SCROLL_MODE_SHOW_NEVER);
    resize(&mut ui, sc, [50.0, 50.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
    set_scroll(ui.world(), sc, 0, 0).unwrap();
    set_scroll(ui.world(), sc, 1, 0).unwrap();
    ensure_control_visible(ui.world(), sc, target).unwrap();
    ui.step();
    let [x, y] = scroll_offset(ui.world(), sc).unwrap();
    assert!(x > 0 && y > 0, "{x} {y}");
    set_scroll(ui.world(), sc, 0, 0).unwrap();
    set_scroll(ui.world(), sc, 1, 0).unwrap();
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);

    set_modes(&mut ui, sc, SCROLL_MODE_RESERVE);
    resize(&mut ui, sc, [50.0, 50.0]);
    assert_eq!(bars_shown(&mut ui, sc), [true, true]);
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
}

#[test]
fn the_scroll_position_and_the_settings_round_trip() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    set_scroll(ui.world(), sc, 0, 25).unwrap();
    set_scroll(ui.world(), sc, 1, 35).unwrap();
    assert_eq!(scroll_offset(ui.world(), sc).unwrap(), [25, 35]);

    let s = ui.get_mut::<UiScroll>(sc);
    s.custom_step = [7.0, 9.0];
    s.deadzone = 13;
    s.horizontal_by_default = true;
    s.follow_focus = true;
    s.hint_mode = SCROLL_HINT_MODE_ALL;
    s.tile_hint = true;
    s.draw_focus_border = true;
    ui.step();
    let s = ui.get::<UiScroll>(sc);
    assert_eq!(s.custom_step, [7.0, 9.0]);
    assert_eq!(s.deadzone, 13);
    assert!(s.horizontal_by_default && s.follow_focus && s.tile_hint && s.draw_focus_border);
    assert_eq!(s.hint_mode, SCROLL_HINT_MODE_ALL);
    // The bars take the custom steps.
    let [h, v] = scroll_bars(ui.world(), sc).unwrap();
    assert_eq!(ui.get::<widgets::range::UiScrollBar>(h).custom_step, 7.0);
    assert_eq!(ui.get::<widgets::range::UiScrollBar>(v).custom_step, 9.0);
}

/// The visible part of the content (left, top, right, bottom) in content coordinates, as
/// Godot's test computes it.
fn view(ui: &mut UiTestApp, sc: Entity) -> [f32; 4] {
    let [h, v] = scroll_bars(ui.world(), sc).unwrap();
    let side = if ui.get::<UiCanvas>(v).visible {
        ui.size(v)[0]
    } else {
        0.0
    };
    let bottom = if ui.get::<UiCanvas>(h).visible {
        ui.size(h)[1]
    } else {
        0.0
    };
    let [x, y] = scroll_offset(ui.world(), sc).unwrap().map(|v| v as f32);
    let size = ui.size(sc);
    [x, y, x + size[0] - side, y + size[1] - bottom]
}

#[test]
fn ensure_control_visible_and_follow_focus_reveal_the_target_whole() {
    let mut ui = UiTestApp::new();
    let (sc, content) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let target = ui.spawn("control", content);
    ui.get_mut::<UiFocus>(target).mode = FOCUS_ALL;
    ui.place(target).min_size = [20.0, 20.0];
    set_position(ui.world(), target, [260.0, 250.0], false).unwrap();
    set_scroll(ui.world(), sc, 0, 0).unwrap();
    set_scroll(ui.world(), sc, 1, 0).unwrap();
    ui.step();
    assert_eq!(scroll_offset(ui.world(), sc).unwrap(), [0, 0]);

    ensure_control_visible(ui.world(), sc, target).unwrap();
    ui.step();
    let [l, t, r, b] = view(&mut ui, sc);
    assert!(l > 0.0 && t > 0.0);
    assert!(260.0 >= l && 280.0 <= r, "{l} {r}");
    assert!(250.0 >= t && 270.0 <= b, "{t} {b}");
    // The content moved by the scroll position.
    assert_eq!(ui.position(content), [-l, -t]);

    set_scroll(ui.world(), sc, 0, 0).unwrap();
    set_scroll(ui.world(), sc, 1, 0).unwrap();
    ui.get_mut::<UiScroll>(sc).follow_focus = true;
    ui.step();
    grab_focus(ui.world(), target).unwrap();
    ui.step();
    let [l, t, r, b] = view(&mut ui, sc);
    assert!(l > 0.0 && t > 0.0);
    assert!(260.0 >= l && 280.0 <= r, "{l} {r}");
    assert!(250.0 >= t && 270.0 <= b, "{t} {b}");

    // Only descendants can be revealed.
    let root = ui.root;
    assert!(ensure_control_visible(ui.world(), sc, root).is_err());
}
