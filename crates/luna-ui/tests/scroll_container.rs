//! Godot's `test_scroll_container.cpp`: scroll modes, the scroll position and its setters,
//! revealing descendants and following the focus; then the wheel, fingers, hints, the focus
//! ring and drawing.

use luna_app::App;
use luna_ecs::Entity;
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::UiRange;
use luna_ui::*;

/// A scroll container of `size` under the screen root holding a control of minimum `content`.
fn scroller(ui: &mut UiTestApp, size: [f32; 2], content: [f32; 2]) -> (Entity, Entity) {
    let sc = ui.spawn("scroll_container", ui.root);
    let child = ui.spawn("control", sc);
    ui.place(child).min_size = content;
    set_size(ui.registry(), sc, size, false).unwrap();
    ui.step();
    (sc, child)
}

fn bars_shown(ui: &mut UiTestApp, sc: Entity) -> [bool; 2] {
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    [ui.get::<UiCanvas>(h).visible, ui.get::<UiCanvas>(v).visible]
}

fn set_modes(ui: &mut UiTestApp, sc: Entity, mode: u8) {
    let s = ui.get_mut::<UiScroll>(sc);
    s.horizontal_mode = mode;
    s.vertical_mode = mode;
}

fn resize(ui: &mut UiTestApp, sc: Entity, size: [f32; 2]) {
    set_size(ui.registry(), sc, size, false).unwrap();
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
    assert_eq!(scroll_offset(ui.registry(), sc).unwrap(), [0, 0]);
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    assert_ne!(h, v);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
}

#[test]
fn each_scroll_mode_shows_its_bars_and_disabled_axes_never_scroll() {
    let mut ui = UiTestApp::new();
    let (sc, content) = scroller(&mut ui, [50.0, 50.0], [100.0, 100.0]);
    let target = ui.spawn("control", content);
    ui.place(target).min_size = [20.0, 20.0];
    set_position(ui.registry(), target, [80.0, 80.0], false).unwrap();
    ui.step();
    assert_eq!(bars_shown(&mut ui, sc), [true, true]);
    resize(&mut ui, sc, [150.0, 150.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);

    set_modes(&mut ui, sc, SCROLL_MODE_DISABLED);
    resize(&mut ui, sc, [50.0, 50.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
    set_scroll(ui.registry(), sc, 0, 0).unwrap();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    ensure_control_visible(ui.registry(), sc, target).unwrap();
    ui.step();
    assert_eq!(scroll_offset(ui.registry(), sc).unwrap(), [0, 0]);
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
    set_scroll(ui.registry(), sc, 0, 0).unwrap();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    ensure_control_visible(ui.registry(), sc, target).unwrap();
    ui.step();
    let [x, y] = scroll_offset(ui.registry(), sc).unwrap();
    assert!(x > 0 && y > 0, "{x} {y}");
    set_scroll(ui.registry(), sc, 0, 0).unwrap();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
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
    set_scroll(ui.registry(), sc, 0, 25).unwrap();
    set_scroll(ui.registry(), sc, 1, 35).unwrap();
    assert_eq!(scroll_offset(ui.registry(), sc).unwrap(), [25, 35]);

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
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    assert_eq!(ui.get::<widgets::range::UiScrollBar>(h).custom_step, 7.0);
    assert_eq!(ui.get::<widgets::range::UiScrollBar>(v).custom_step, 9.0);
}

/// The visible part of the content (left, top, right, bottom) in content coordinates, as
/// Godot's test computes it.
fn view(ui: &mut UiTestApp, sc: Entity) -> [f32; 4] {
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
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
    let [x, y] = scroll_offset(ui.registry(), sc).unwrap().map(|v| v as f32);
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
    set_position(ui.registry(), target, [260.0, 250.0], false).unwrap();
    set_scroll(ui.registry(), sc, 0, 0).unwrap();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    ui.step();
    assert_eq!(scroll_offset(ui.registry(), sc).unwrap(), [0, 0]);

    ensure_control_visible(ui.registry(), sc, target).unwrap();
    ui.step();
    let [l, t, r, b] = view(&mut ui, sc);
    assert!(l > 0.0 && t > 0.0);
    assert!(260.0 >= l && 280.0 <= r, "{l} {r}");
    assert!(250.0 >= t && 270.0 <= b, "{t} {b}");
    // The content moved by the scroll position.
    assert_eq!(ui.position(content), [-l, -t]);

    set_scroll(ui.registry(), sc, 0, 0).unwrap();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    ui.get_mut::<UiScroll>(sc).follow_focus = true;
    ui.step();
    grab_focus(ui.registry(), target).unwrap();
    ui.step();
    let [l, t, r, b] = view(&mut ui, sc);
    assert!(l > 0.0 && t > 0.0);
    assert!(260.0 >= l && 280.0 <= r, "{l} {r}");
    assert!(250.0 >= t && 270.0 <= b, "{t} {b}");

    // Only descendants can be revealed.
    let root = ui.root;
    assert!(ensure_control_visible(ui.registry(), sc, root).is_err());
}

fn bar_min(ui: &mut UiTestApp, sc: Entity) -> [[f32; 2]; 2] {
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    [ui.get::<UiMeasure>(h).min, ui.get::<UiMeasure>(v).min]
}

fn range(ui: &mut UiTestApp, bar: Entity) -> UiRange {
    ui.get::<UiRange>(bar)
}

#[test]
fn the_bars_run_along_the_bottom_and_the_end_and_their_page_is_the_view() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    let [hm, vm] = bar_min(&mut ui, sc);
    assert!(hm[1] > 0.0 && vm[0] > 0.0);
    assert_eq!(ui.position(h), [0.0, 100.0 - hm[1]]);
    assert_eq!(ui.size(h), [100.0 - vm[0], hm[1]]);
    assert_eq!(ui.position(v), [100.0 - vm[0], 0.0]);
    assert_eq!(ui.size(v), [vm[0], 100.0 - hm[1]]);
    let (hr, vr) = (range(&mut ui, h), range(&mut ui, v));
    assert_eq!(
        (hr.min, hr.max, hr.page),
        (0.0, 300.0, 100.0 - vm[0] as f64)
    );
    assert_eq!(
        (vr.min, vr.max, vr.page),
        (0.0, 300.0, 100.0 - hm[1] as f64)
    );

    // The scroll position clamps to the end of the range.
    set_scroll(ui.registry(), sc, 1, 1000).unwrap();
    ui.step();
    assert_eq!(
        scroll_offset(ui.registry(), sc).unwrap()[1],
        (300.0 - vr.page) as i32
    );
    // A larger view pulls the position back.
    resize(&mut ui, sc, [100.0, 250.0]);
    let vr = range(&mut ui, v);
    assert_eq!(vr.value, vr.max - vr.page);
}

#[test]
fn expanding_content_fills_the_view_beside_the_bars() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [20.0, 20.0]);
    ui.place(child).size_flags = [SIZE_FILL | SIZE_EXPAND; 2];
    ui.step();
    assert_eq!(ui.size(child), [100.0, 100.0]);
    // Wider than the view: the horizontal bar takes room below.
    ui.place(child).min_size = [300.0, 20.0];
    ui.step();
    let [hm, _] = bar_min(&mut ui, sc);
    assert_eq!(ui.size(child), [300.0, 100.0 - hm[1]]);
}

#[test]
fn reserve_keeps_room_for_a_hidden_bar() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [20.0, 20.0]);
    ui.place(child).size_flags = [SIZE_FILL | SIZE_EXPAND; 2];
    ui.get_mut::<UiScroll>(sc).vertical_mode = SCROLL_MODE_RESERVE;
    ui.step();
    let [_, vm] = bar_min(&mut ui, sc);
    assert_eq!(bars_shown(&mut ui, sc), [false, false]);
    assert_eq!(ui.size(child), [100.0 - vm[0], 100.0]);
}

#[test]
fn under_rtl_the_vertical_bar_and_the_room_it_takes_are_on_the_left() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [20.0, 300.0]);
    ui.place(sc).layout_dir = DIR_RTL;
    ui.step();
    let [_, v] = scroll_bars(ui.registry(), sc).unwrap();
    let [_, vm] = bar_min(&mut ui, sc);
    assert_eq!(ui.position(v), [0.0, 0.0]);
    assert_eq!(ui.position(child)[0], vm[0]);
}

#[test]
fn disabled_and_maximize_first_axes_hold_the_content_in_the_minimum() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let [_, vm] = bar_min(&mut ui, sc);
    ui.get_mut::<UiScroll>(sc).horizontal_mode = SCROLL_MODE_DISABLED;
    ui.step();
    // The vertical bar shows, so the minimum width holds it too.
    assert_eq!(ui.get::<UiMeasure>(sc).min, [300.0 + vm[0], 0.0]);
    assert_eq!(bars_shown(&mut ui, sc), [false, true]);

    ui.get_mut::<UiScroll>(sc).horizontal_mode = SCROLL_MODE_MAXIMIZE_FIRST;
    ui.place(sc).max_size = [200.0, -1.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(sc).min[0], 200.0 + vm[0]);
}

#[test]
fn the_wheel_scrolls_an_eighth_of_the_page_per_line_and_reports_the_bar_scrolling() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    let page = range(&mut ui, v).page;
    ui.events();
    ui.wheel([50.0, 50.0], [0.0, -2.0]);
    assert_eq!(range(&mut ui, v).value, page / 8.0 * 2.0);
    assert_events!(ui, [("value_changed", v), ("scrolling", v)]);
    ui.step();
    assert_eq!(ui.position(child)[1], -((page / 4.0) as i32 as f32));
    // Up goes back; sideways scrolls the horizontal bar.
    ui.wheel([50.0, 50.0], [0.0, 2.0]);
    assert_eq!(range(&mut ui, v).value, 0.0);
    let hpage = range(&mut ui, h).page;
    ui.wheel([50.0, 50.0], [1.0, 0.0]);
    assert_eq!(range(&mut ui, h).value, hpage / 8.0);
    // Horizontal by default swaps the wheel's axes.
    ui.get_mut::<UiScroll>(sc).horizontal_by_default = true;
    ui.wheel([50.0, 50.0], [0.0, -1.0]);
    assert_eq!(range(&mut ui, h).value, hpage / 4.0);
    assert_eq!(range(&mut ui, v).value, 0.0);
}

#[test]
fn the_wheel_over_a_button_scrolls_the_container_and_over_a_slider_moves_both() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let b = ui.spawn("button", child);
    set_size(ui.registry(), b, [80.0, 20.0], false).unwrap();
    let s = ui.spawn("hslider", child);
    set_position(ui.registry(), s, [0.0, 40.0], false).unwrap();
    set_size(ui.registry(), s, [80.0, 16.0], false).unwrap();
    luna_ui::widgets::range::set_value(ui.registry(), s, 50.0).unwrap();
    ui.step();
    let [_, v] = scroll_bars(ui.registry(), sc).unwrap();
    ui.wheel([40.0, 10.0], [0.0, -1.0]);
    let step = range(&mut ui, v).value;
    assert!(step > 0.0);
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    ui.step();
    // The slider takes the wheel without accepting it, so the container scrolls too.
    ui.wheel([40.0, 48.0], [0.0, -1.0]);
    assert_eq!(range(&mut ui, s).value, 49.0);
    assert_eq!(range(&mut ui, v).value, step);
}

#[test]
fn without_a_vertical_bar_the_wheel_scrolls_sideways() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 20.0]);
    let [h, _] = scroll_bars(ui.registry(), sc).unwrap();
    let page = range(&mut ui, h).page;
    ui.wheel([50.0, 50.0], [0.0, -1.0]);
    assert_eq!(range(&mut ui, h).value, page / 8.0);
}

#[test]
fn a_container_at_its_end_lets_the_wheel_go_on_to_the_one_around_it() {
    let mut ui = UiTestApp::new();
    let outer = ui.spawn("scroll_container", ui.root);
    set_size(ui.registry(), outer, [200.0, 200.0], false).unwrap();
    let column = ui.spawn("vbox", outer);
    ui.place(column).min_size = [100.0, 600.0];
    let inner = ui.spawn("scroll_container", column);
    ui.place(inner).min_size = [100.0, 100.0];
    let deep = ui.spawn("control", inner);
    ui.place(deep).min_size = [20.0, 300.0];
    ui.step();
    let [_, ov] = scroll_bars(ui.registry(), outer).unwrap();
    let [_, iv] = scroll_bars(ui.registry(), inner).unwrap();
    ui.wheel([50.0, 50.0], [0.0, -1.0]);
    assert!(range(&mut ui, iv).value > 0.0);
    assert_eq!(range(&mut ui, ov).value, 0.0);
    // At its end the inner container lets the wheel through.
    set_scroll(ui.registry(), inner, 1, 1000).unwrap();
    ui.step();
    ui.wheel([50.0, 50.0], [0.0, -1.0]);
    assert!(range(&mut ui, ov).value > 0.0);
}

#[test]
fn pan_gestures_scroll_by_their_share_of_the_page() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let [h, v] = scroll_bars(ui.registry(), sc).unwrap();
    let (hp, vp) = (range(&mut ui, h).page, range(&mut ui, v).page);
    ui.input(vec![luna_platform::InputEvent::PanGesture {
        x: 50.0,
        y: 50.0,
        dx: 2.0,
        dy: 4.0,
    }]);
    assert_eq!(range(&mut ui, h).value, hp * 2.0 / 8.0);
    assert_eq!(range(&mut ui, v).value, vp * 4.0 / 8.0);
}

fn finger(ui: &mut UiTestApp, phase: luna_platform::TouchPhase, at: [f32; 2]) {
    ui.touch(1, phase, at);
}

/// A container 100 square holding a pass-through column 300 tall.
fn touch_scroller(ui: &mut UiTestApp) -> (Entity, Entity, Entity) {
    let (sc, child) = scroller(ui, [100.0, 100.0], [20.0, 300.0]);
    ui.get_mut::<UiMouse>(child).filter = MOUSE_PASS;
    let [_, v] = scroll_bars(ui.registry(), sc).unwrap();
    ui.events();
    (sc, child, v)
}

#[test]
fn a_finger_drags_the_content_and_a_fling_glides_on() {
    use luna_platform::TouchPhase::*;
    let mut ui = UiTestApp::new();
    let (sc, _, v) = touch_scroller(&mut ui);
    finger(&mut ui, Started, [10.0, 80.0]);
    finger(&mut ui, Moved, [10.0, 60.0]);
    assert_eq!(range(&mut ui, v).value, 20.0);
    assert_events!(ui, "scroll_started", [sc]);
    finger(&mut ui, Moved, [10.0, 40.0]);
    assert_eq!(range(&mut ui, v).value, 40.0);
    finger(&mut ui, Ended, [10.0, 40.0]);
    assert!(range(&mut ui, v).value > 40.0);
    assert_events!(ui, "scroll_ended", []);
    let end = range(&mut ui, v).max - range(&mut ui, v).page;
    let mut ended = false;
    for _ in 0..500 {
        ui.step();
        if !ui.take(&["scroll_ended"]).is_empty() {
            ended = true;
            break;
        }
    }
    assert!(ended);
    assert!(!ui.get::<UiScroll>(sc).touching);
    let at = range(&mut ui, v).value;
    assert!(at > 40.0 && at <= end, "{at}");
}

#[test]
fn a_fling_is_the_same_however_long_the_machine_took_between_the_events() {
    use luna_platform::TouchPhase::*;
    let mut ui = UiTestApp::new();
    let (_, _, v) = touch_scroller(&mut ui);
    finger(&mut ui, Started, [10.0, 80.0]);
    finger(&mut ui, Moved, [10.0, 60.0]);
    finger(&mut ui, Moved, [10.0, 40.0]);
    // A machine under load: on its clock the lift comes long after the last move. On the
    // harness's clock it is one frame after it, so the content glides one more move's worth.
    std::thread::sleep(std::time::Duration::from_millis(50));
    finger(&mut ui, Ended, [10.0, 40.0]);
    assert_eq!(range(&mut ui, v).value, 60.0);
    assert_events!(ui, "scroll_ended", []);
}

#[test]
fn a_finger_inside_the_dead_zone_does_not_scroll() {
    use luna_platform::TouchPhase::*;
    let mut ui = UiTestApp::new();
    let (sc, _, v) = touch_scroller(&mut ui);
    ui.get_mut::<UiScroll>(sc).deadzone = 30;
    finger(&mut ui, Started, [10.0, 80.0]);
    finger(&mut ui, Moved, [10.0, 60.0]);
    assert_eq!(range(&mut ui, v).value, 0.0);
    finger(&mut ui, Moved, [10.0, 40.0]);
    // Past the dead zone it scrolls from this move on.
    assert_eq!(range(&mut ui, v).value, 20.0);
    assert_events!(ui, "scroll_started", [sc]);
}

#[test]
fn drag_scrolling_ends_the_press_of_a_button_under_the_finger() {
    use luna_platform::TouchPhase::*;
    let mut ui = UiTestApp::new();
    let (sc, child, _) = touch_scroller(&mut ui);
    let b = ui.spawn("button", child);
    ui.place(b).min_size = [40.0, 40.0];
    ui.get_mut::<UiMouse>(b).filter = MOUSE_PASS;
    ui.step();
    ui.events();
    finger(&mut ui, Started, [10.0, 20.0]);
    assert_events!(ui, "button_down", [b]);
    finger(&mut ui, Moved, [10.0, 5.0]);
    assert_events!(ui, [("button_up", b), ("scroll_started", sc)]);
    finger(&mut ui, Ended, [10.0, 5.0]);
    assert_events!(ui, "pressed", []);
}

#[test]
fn setting_the_scroll_position_ends_a_drag() {
    use luna_platform::TouchPhase::*;
    let mut ui = UiTestApp::new();
    let (sc, _, _) = touch_scroller(&mut ui);
    finger(&mut ui, Started, [10.0, 80.0]);
    finger(&mut ui, Moved, [10.0, 60.0]);
    ui.events();
    set_scroll(ui.registry(), sc, 1, 0).unwrap();
    assert_events!(ui, "scroll_ended", [sc]);
    assert!(!ui.get::<UiScroll>(sc).touching);
}

/// The part of `sc` named `name`.
fn part(ui: &mut UiTestApp, sc: Entity, name: &str) -> Entity {
    let sym = ui.registry().intern(name).0;
    let kids = tree::children(ui.registry(), sc);
    *kids
        .iter()
        .find(|&&k| {
            ui.registry()
                .get::<UiPart>(k)
                .is_some_and(|p| p.part == sym)
        })
        .unwrap()
}

fn hints_shown(ui: &mut UiTestApp, sc: Entity) -> [bool; 2] {
    [HINT_TOP_LEFT_PART, HINT_BOTTOM_RIGHT_PART].map(|name| {
        let p = part(ui, sc, name);
        ui.get::<UiCanvas>(p).visible
    })
}

#[test]
fn hints_show_at_the_edges_with_more_content_and_none_while_both_axes_scroll() {
    let mut ui = UiTestApp::new();
    let (sc, _) = scroller(&mut ui, [100.0, 100.0], [20.0, 300.0]);
    assert_eq!(hints_shown(&mut ui, sc), [false, false]);
    ui.get_mut::<UiScroll>(sc).hint_mode = SCROLL_HINT_MODE_ALL;
    ui.step();
    assert_eq!(hints_shown(&mut ui, sc), [false, true]);
    // The bottom hint is the vertical texture turned upside down along the bottom edge.
    let br = part(&mut ui, sc, HINT_BOTTOM_RIGHT_PART);
    let t = ui.get::<widgets::visuals::UiTextureRect>(br);
    assert!(t.texture.is_some() && t.flip_v && !t.flip_h);
    assert_eq!(ui.position(br)[1] + ui.size(br)[1], 100.0);
    assert_eq!(ui.size(br)[0], 100.0);
    set_scroll(ui.registry(), sc, 1, 50).unwrap();
    ui.step();
    assert_eq!(hints_shown(&mut ui, sc), [true, true]);
    set_scroll(ui.registry(), sc, 1, 1000).unwrap();
    ui.step();
    assert_eq!(hints_shown(&mut ui, sc), [true, false]);
    ui.get_mut::<UiScroll>(sc).hint_mode = SCROLL_HINT_MODE_BOTTOM_AND_RIGHT;
    ui.step();
    assert_eq!(hints_shown(&mut ui, sc), [false, false]);
    ui.get_mut::<UiScroll>(sc).tile_hint = true;
    ui.step();
    assert_eq!(
        ui.get::<widgets::visuals::UiTextureRect>(br).stretch_mode,
        widgets::visuals::STRETCH_TILE
    );

    let (both, _) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    ui.get_mut::<UiScroll>(both).hint_mode = SCROLL_HINT_MODE_ALL;
    ui.step();
    assert_eq!(hints_shown(&mut ui, both), [false, false]);
}

#[test]
fn the_focus_border_insets_the_content_and_shows_while_a_descendant_has_the_focus() {
    let mut ui = UiTestApp::new();
    let (sc, child) = scroller(&mut ui, [100.0, 100.0], [20.0, 20.0]);
    ui.get_mut::<UiFocus>(child).mode = FOCUS_ALL;
    ui.get_mut::<UiScroll>(sc).draw_focus_border = true;
    ui.step();
    // The default focus box has 4 px content margins.
    assert_eq!(ui.position(child), [4.0, 4.0]);
    let ring = part(&mut ui, sc, FOCUS_PART);
    assert!(!ui.get::<UiCanvas>(ring).visible);
    grab_focus(ui.registry(), child).unwrap();
    ui.step();
    assert!(ui.get::<UiCanvas>(ring).visible);
    release_focus(ui.registry(), child);
    ui.step();
    assert!(!ui.get::<UiCanvas>(ring).visible);
}

#[test]
fn the_api_table_scrolls_and_reveals() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    let mut ui = UiTestApp::new();
    let (sc, content) = scroller(&mut ui, [100.0, 100.0], [300.0, 300.0]);
    let target = ui.spawn("control", content);
    ui.place(target).min_size = [20.0, 20.0];
    set_position(ui.registry(), target, [260.0, 250.0], false).unwrap();
    ui.step();
    let api = ui.app.api(scroll_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let set = |node, value, vertical| widgets::scroll::ScrollSet {
        node: Some(node),
        value,
        vertical,
    };
    scroll_api::set_scroll(&api, &mut *w, &set(sc, 30, 1)).unwrap();
    assert_eq!(scroll_offset(w, sc).unwrap(), [0, 30]);
    let ensure = |control| widgets::scroll::ScrollEnsure {
        node: Some(sc),
        control: Some(control),
    };
    scroll_api::ensure_visible(&api, &mut *w, &ensure(target)).unwrap();
    let [x, y] = scroll_offset(w, sc).unwrap();
    assert!(x > 0 && y > 30);
    let root = ui.root;
    let w = &mut ui.app.registry;
    let bad = scroll_api::ensure_visible(&api, &mut *w, &ensure(root));
    assert_eq!(bad.err(), Some(INVALID));
    let missing = scroll_api::set_scroll(&api, &mut *w, &set(root, 0, 0));
    assert_eq!(missing.err(), Some(NOT_FOUND));
}

/// The renderer on the null backend and the UI module, 200² logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 200,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0; 2], 1.0);
    app
}

/// The rects of the drawn style boxes, back to front.
fn boxes(app: &mut App) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let prims = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let boxes = prims.filter(|p| p.kind_flags & 0xff == PrimKind::StyleBox as u32);
    boxes.map(|p| p.rect).collect()
}

#[test]
fn the_bars_and_the_focus_ring_are_drawn_over_the_content() {
    let mut app = drawing_app();
    let w = &mut app.registry;
    let root = screen_root(w).unwrap();
    let sc = spawn(w, "scroll_container", Some(root)).unwrap();
    set_size(w, sc, [100.0, 100.0], false).unwrap();
    let content = spawn(w, "panel", Some(sc)).unwrap();
    w.get_mut::<UiPlace>(content).unwrap().min_size = [300.0, 300.0];
    w.get_mut::<UiFocus>(content).unwrap().mode = FOCUS_ALL;
    w.get_mut::<UiScroll>(sc).unwrap().draw_focus_border = true;
    app.update();
    let drawn = boxes(&mut app);
    // The content's panel first (in its own space), then each bar's track and grabber.
    assert_eq!(drawn[0], [0.0, 0.0, 300.0, 300.0]);
    assert_eq!(drawn.len(), 5, "{drawn:?}");
    grab_focus(&mut app.registry, content).unwrap();
    app.update();
    let drawn = boxes(&mut app);
    assert_eq!(drawn.len(), 6, "{drawn:?}");
    assert_eq!(drawn[5], [0.0, 0.0, 100.0, 100.0]);
}
