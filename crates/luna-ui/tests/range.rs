//! Value widgets: the value model (Godot's Range, through `test_spin_box.cpp`'s value cases),
//! sliders, scroll bars, progress bars and texture progress bars
//! (`test_texture_progress_bar.cpp`).

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_platform::MouseButton::Left;
use luna_renderer::{
    Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData, UiPrim,
};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::range::*;
use luna_ui::*;

/// A plain node holding a value model with Godot's defaults.
fn ranged(ui: &mut UiTestApp) -> Entity {
    let root = ui.root;
    let e = ui.spawn("control", root);
    ui.registry().insert(e, (UiRange::default(),));
    e
}

fn value(ui: &UiTestApp, e: Entity) -> f64 {
    ui.get::<UiRange>(e).value
}

/// (kind, source, f0) of the unread `value_changed` and `changed` events.
fn value_events(ui: &mut UiTestApp) -> Vec<(String, Entity, f64)> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.source.unwrap(), ev.f[0]))
        .filter(|(k, _, _)| k == "value_changed" || k == "changed")
        .collect()
}

fn ev(kind: &str, e: Entity, v: f64) -> (String, Entity, f64) {
    (kind.to_string(), e, v)
}

#[test]
fn a_value_model_starts_at_zero_of_zero_to_a_hundred_in_steps_of_one() {
    let r = UiRange::default();
    assert_eq!(r.value, 0.0);
    assert_eq!(r.min, 0.0);
    assert_eq!(r.max, 100.0);
    assert_eq!(r.step, 1.0);
    assert_eq!(r.page, 0.0);
    assert!(!r.allow_greater);
    assert!(!r.allow_lesser);
    assert!(!r.rounded);
    assert!(!r.exp_ratio);
    assert_eq!(r.share, None);
}

#[test]
fn values_clamp_to_the_range_unless_greater_or_lesser_values_are_allowed() {
    let mut ui = UiTestApp::new();
    let e = ranged(&mut ui);
    set_max(ui.registry(), e, 10.0).unwrap();
    set_value(ui.registry(), e, 20.0).unwrap();
    assert_eq!(value(&ui, e), 10.0);
    ui.get_mut::<UiRange>(e).allow_greater = true;
    set_value(ui.registry(), e, 20.0).unwrap();
    assert_eq!(value(&ui, e), 20.0);
    set_min(ui.registry(), e, 0.0).unwrap();
    ui.get_mut::<UiRange>(e).allow_lesser = false;
    set_value(ui.registry(), e, -5.0).unwrap();
    assert_eq!(value(&ui, e), 0.0);
    ui.get_mut::<UiRange>(e).allow_lesser = true;
    set_value(ui.registry(), e, -3.0).unwrap();
    assert_eq!(value(&ui, e), -3.0);
}

#[test]
fn values_snap_to_steps_from_the_minimum_in_decimal() {
    let r = UiRange {
        min: 0.1,
        step: 0.2,
        ..UiRange::default()
    };
    assert_eq!(
        r.snapped(0.36),
        0.2 + 0.1,
        "the step from the minimum, plus it"
    );
    assert_eq!(r.snapped(0.5), 0.5);
    let r = UiRange {
        step: 0.1,
        ..UiRange::default()
    };
    assert_eq!(r.snapped(0.1 + 0.2), 0.3);
    assert_eq!(r.snapped(0.25), 0.3, "half rounds up");
    let r = UiRange {
        step: 0.04,
        ..UiRange::default()
    };
    assert_eq!(r.snapped(0.5), 0.52);
    let r = UiRange {
        step: 0.0,
        ..UiRange::default()
    };
    assert_eq!(r.snapped(0.123), 0.123, "no step, no snapping");
}

#[test]
fn the_upper_clamp_leaves_room_for_the_page_after_snapping() {
    let r = UiRange {
        max: 10.0,
        step: 3.0,
        ..UiRange::default()
    };
    assert_eq!(r.clamped(10.0), 9.0, "snapped down, then inside");
    assert_eq!(
        r.clamped(11.0),
        10.0,
        "snapped to 12, clamped to the maximum"
    );
    let r = UiRange { page: 4.0, ..r };
    assert_eq!(r.clamped(10.0), 6.0);
    let r = UiRange {
        rounded: true,
        step: 0.0,
        ..UiRange::default()
    };
    assert_eq!(r.clamped(2.5), 3.0);
    assert!(r.clamped(f64::NAN).is_nan(), "NaN is kept");
}

#[test]
fn a_new_value_emits_value_changed_once_and_a_silent_one_emits_nothing() {
    let mut ui = UiTestApp::new();
    let e = ranged(&mut ui);
    ui.step();
    value_events(&mut ui);
    set_value(ui.registry(), e, 5.0).unwrap();
    set_value(ui.registry(), e, 5.0).unwrap();
    assert_eq!(value_events(&mut ui), [ev("value_changed", e, 5.0)]);
    set_value_silent(ui.registry(), e, 7.0).unwrap();
    assert_eq!(value(&ui, e), 7.0);
    assert_eq!(value_events(&mut ui), []);
}

#[test]
fn a_new_minimum_emits_value_changed_before_changed() {
    let mut ui = UiTestApp::new();
    let e = ranged(&mut ui);
    ui.step();
    value_events(&mut ui);
    set_min(ui.registry(), e, 10.0).unwrap();
    assert_eq!(
        value_events(&mut ui),
        [ev("value_changed", e, 10.0), ev("changed", e, 0.0)]
    );
    set_min(ui.registry(), e, 10.0).unwrap();
    set_step(ui.registry(), e, 1.0).unwrap();
    assert_eq!(value_events(&mut ui), [], "nothing changed");
    set_max(ui.registry(), e, 5.0).unwrap();
    let r = ui.get::<UiRange>(e);
    assert_eq!(r.max, 10.0, "the maximum is at least the minimum");
    set_page(ui.registry(), e, 50.0).unwrap();
    assert_eq!(ui.get::<UiRange>(e).page, 0.0, "the page fits the range");
    set_max(ui.registry(), e, 20.0).unwrap();
    set_page(ui.registry(), e, 4.0).unwrap();
    set_step(ui.registry(), e, 0.5).unwrap();
    assert_eq!(
        value_events(&mut ui),
        vec![ev("changed", e, 0.0); 4],
        "maximum 10, maximum 20, page and step"
    );
}

#[test]
fn the_ratio_maps_the_value_linearly_or_exponentially() {
    let r = UiRange {
        value: 25.0,
        ..UiRange::default()
    };
    assert_eq!(r.ratio(), 0.25);
    assert_eq!(r.value_at_ratio(0.333), 33.0, "whole steps");
    let flat = UiRange {
        max: 0.0,
        ..UiRange::default()
    };
    assert_eq!(flat.ratio(), 1.0, "an empty range is full");
    let exp = UiRange {
        min: 1.0,
        max: 16.0,
        value: 4.0,
        exp_ratio: true,
        ..UiRange::default()
    };
    assert_eq!(exp.ratio(), 0.5);
    assert_eq!(exp.value_at_ratio(0.75), 8.0);
}

#[test]
fn shared_ranges_hold_one_value_and_each_reports_its_change() {
    let mut ui = UiTestApp::new();
    let a = ranged(&mut ui);
    let b = ranged(&mut ui);
    let c = ranged(&mut ui);
    set_value(ui.registry(), a, 30.0).unwrap();
    ui.step();
    value_events(&mut ui);
    share(ui.registry(), b, a).unwrap();
    assert_eq!(value(&ui, b), 30.0);
    assert_eq!(
        value_events(&mut ui),
        [ev("changed", b, 0.0), ev("value_changed", b, 30.0)],
        "only the joining range reports"
    );
    share(ui.registry(), c, b).unwrap();
    assert_eq!(
        ui.get::<UiRange>(c).share,
        Some(a),
        "sharing joins the group"
    );
    value_events(&mut ui);
    set_value(ui.registry(), c, 40.0).unwrap();
    assert_eq!([value(&ui, a), value(&ui, b), value(&ui, c)], [40.0; 3]);
    let got = value_events(&mut ui);
    assert_eq!(got.len(), 3, "one event per range: {got:?}");
    assert_eq!(got[0], ev("value_changed", c, 40.0), "the setter first");
    unshare(ui.registry(), b).unwrap();
    set_value(ui.registry(), a, 50.0).unwrap();
    assert_eq!(
        [value(&ui, a), value(&ui, b), value(&ui, c)],
        [50.0, 40.0, 50.0]
    );
}

#[test]
fn rounding_belongs_to_the_range_that_sets_the_value() {
    let mut ui = UiTestApp::new();
    let a = ranged(&mut ui);
    let b = ranged(&mut ui);
    for e in [a, b] {
        ui.get_mut::<UiRange>(e).step = 0.0;
    }
    ui.get_mut::<UiRange>(b).rounded = true;
    share(ui.registry(), b, a).unwrap();
    set_value(ui.registry(), a, 2.4).unwrap();
    assert_eq!(value(&ui, b), 2.4);
    set_value(ui.registry(), b, 2.4).unwrap();
    assert_eq!(value(&ui, a), 2.0);
}

#[test]
fn raw_writes_are_clamped_and_mirrored_without_events() {
    let mut ui = UiTestApp::new();
    let a = ranged(&mut ui);
    let b = ranged(&mut ui);
    share(ui.registry(), b, a).unwrap();
    ui.step();
    value_events(&mut ui);
    ui.get_mut::<UiRange>(a).value = 250.0;
    ui.step();
    assert_eq!(value(&ui, a), 100.0);
    assert_eq!(value(&ui, b), 100.0);
    assert_eq!(value_events(&mut ui), []);
}

/// A node of `kind` at (0, 0) sized `size`, laid out, its events read.
fn widget(kind: &str, size: [f32; 2]) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn(kind, root);
    set_size(ui.registry(), e, size, false).unwrap();
    ui.step();
    ui.events();
    (ui, e)
}

/// The kinds of the unread events of `kinds` with `i0` and `f0`.
fn take(ui: &mut UiTestApp, kinds: &[&str]) -> Vec<(String, i64, f64)> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.i[0], ev.f[0]))
        .filter(|(k, _, _)| kinds.contains(&k.as_str()))
        .collect()
}

fn e3(kind: &str, i: i64, f: f64) -> (String, i64, f64) {
    (kind.to_string(), i, f)
}

#[test]
fn sliders_are_as_large_as_the_track_and_grabber_and_take_focus() {
    let (ui, h) = widget("hslider", [0.0; 2]);
    assert_eq!(ui.get::<UiMeasure>(h).min, [8.0, 16.0]);
    assert_eq!(ui.get::<UiFocus>(h).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiRange>(h).step, 1.0);
    let (ui, v) = widget("vslider", [0.0; 2]);
    assert_eq!(ui.get::<UiMeasure>(v).min, [16.0, 8.0]);
    assert!(ui.get::<UiSlider>(v).vertical);
}

#[test]
fn a_press_jumps_the_slider_under_the_pointer_and_a_drag_moves_it() {
    // 200 units of travel: the width less the 16-unit grabber.
    let (mut ui, s) = widget("hslider", [216.0, 16.0]);
    ui.mouse_button([108.0, 8.0], Left, true);
    assert_eq!(value(&ui, s), 50.0);
    ui.mouse_motion([158.0, 8.0]);
    assert_eq!(value(&ui, s), 75.0);
    ui.mouse_button([158.0, 8.0], Left, false);
    assert_eq!(
        take(&mut ui, &["drag_started", "value_changed", "drag_ended"]),
        [
            e3("drag_started", 0, 0.0),
            e3("value_changed", 0, 50.0),
            e3("value_changed", 0, 75.0),
            e3("drag_ended", 1, 0.0),
        ]
    );
    ui.mouse_button([158.0, 8.0], Left, true);
    ui.mouse_button([158.0, 8.0], Left, false);
    assert_eq!(
        take(&mut ui, &["drag_started", "value_changed", "drag_ended"]),
        [
            e3("drag_started", 0, 0.0),
            e3("value_changed", 0, 75.0),
            e3("drag_ended", 0, 0.0),
        ],
        "the press reports the value even when it stays"
    );
}

#[test]
fn right_to_left_and_vertical_sliders_grow_toward_the_start_and_the_top() {
    let (mut ui, s) = widget("hslider", [216.0, 16.0]);
    ui.place(s).layout_dir = DIR_RTL;
    ui.step();
    // Placed from the right edge under RTL.
    let x = ui.position(s)[0];
    ui.mouse_button([x + 58.0, 8.0], Left, true);
    assert_eq!(value(&ui, s), 75.0);
    let (mut ui, v) = widget("vslider", [16.0, 216.0]);
    ui.mouse_button([8.0, 58.0], Left, true);
    assert_eq!(value(&ui, v), 75.0);
}

#[test]
fn the_wheel_steps_a_scrollable_slider() {
    let (mut ui, s) = widget("hslider", [216.0, 16.0]);
    ui.wheel([100.0, 8.0], [0.0, 1.0]);
    assert_eq!(value(&ui, s), 1.0);
    ui.get_mut::<UiSlider>(s).scrollable = false;
    ui.wheel([100.0, 8.0], [0.0, 1.0]);
    assert_eq!(value(&ui, s), 1.0);
}

#[test]
fn arrows_on_a_focused_slider_step_it_instead_of_moving_the_focus() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    // Directional focus stays within one top control.
    let page = ui.spawn("control", root);
    set_size(ui.registry(), page, [600.0, 100.0], false).unwrap();
    let s = ui.spawn("hslider", page);
    let next = ui.spawn("control", page);
    for (e, x) in [(s, 0.0), (next, 300.0)] {
        set_position(ui.registry(), e, [x, 0.0], false).unwrap();
        set_size(ui.registry(), e, [216.0, 16.0], false).unwrap();
    }
    ui.get_mut::<UiFocus>(next).mode = FOCUS_ALL;
    ui.step();
    grab_focus(ui.registry(), s).unwrap();
    ui.action("ui_right");
    ui.action("ui_right");
    ui.action("ui_left");
    assert_eq!(value(&ui, s), 1.0);
    assert_eq!(
        focus_owner(ui.registry(), root),
        Some(s),
        "the slider kept the focus"
    );
    ui.action("ui_end");
    assert_eq!(value(&ui, s), 100.0);
    ui.action("ui_home");
    assert_eq!(value(&ui, s), 0.0);
    ui.get_mut::<UiSlider>(s).editable = false;
    ui.step();
    ui.action("ui_right");
    assert_eq!(value(&ui, s), 0.0);
    assert_eq!(
        focus_owner(ui.registry(), root),
        Some(next),
        "a fixed slider lets arrows navigate"
    );
}

#[test]
fn scroll_bars_page_drag_and_report_scrolling_after_the_value() {
    // 200 units of travel: the length less the grabber's minimum of 8.
    let (mut ui, b) = widget("hscroll_bar", [208.0, 8.0]);
    assert_eq!(ui.get::<UiMeasure>(b).min, [8.0, 8.0]);
    assert_eq!(ui.get::<UiFocus>(b).mode, FOCUS_ACCESSIBILITY);
    *ui.get_mut::<UiRange>(b) = UiRange {
        page: 20.0,
        value: 40.0,
        step: 0.0,
        ..UiRange::default()
    };
    ui.step();
    ui.events();
    // The grabber spans 80..128.
    ui.mouse_button([10.0, 4.0], Left, true);
    ui.mouse_button([10.0, 4.0], Left, false);
    assert_eq!(value(&ui, b), 20.0, "a page back");
    assert_eq!(
        take(&mut ui, &["value_changed", "scrolling"]),
        [e3("value_changed", 0, 20.0), e3("scrolling", 0, 0.0)]
    );
    ui.mouse_button([200.0, 4.0], Left, true);
    ui.mouse_button([200.0, 4.0], Left, false);
    assert_eq!(value(&ui, b), 40.0, "a page on");
    // The grabber spans 80..128 again: drag it 50 units.
    ui.mouse_button([100.0, 4.0], Left, true);
    ui.mouse_motion([150.0, 4.0]);
    ui.mouse_button([150.0, 4.0], Left, false);
    assert_eq!(value(&ui, b), 65.0);
    ui.events();
    ui.wheel([100.0, 4.0], [0.0, -1.0]);
    assert_eq!(value(&ui, b), 67.5, "an eighth of the page down");
    ui.wheel([100.0, 4.0], [0.0, 2.0]);
    assert_eq!(value(&ui, b), 62.5);
}

#[test]
fn smooth_scroll_bars_page_toward_the_target_over_frames() {
    let (mut ui, b) = widget("vscroll_bar", [8.0, 208.0]);
    *ui.get_mut::<UiRange>(b) = UiRange {
        page: 20.0,
        value: 40.0,
        step: 0.0,
        ..UiRange::default()
    };
    ui.get_mut::<UiScrollBar>(b).smooth_scroll = true;
    ui.step();
    ui.mouse_button([4.0, 200.0], Left, true);
    assert_eq!(ui.get::<UiScrollBar>(b).target, 60.0);
    let mut frames = 0;
    while ui.get::<UiScrollBar>(b).scrolling && frames < 1000 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ui.input(vec![]);
        frames += 1;
    }
    assert!(frames > 0, "it takes frames");
    assert_eq!(value(&ui, b), 60.0);
    assert!(!ui.get::<UiScrollBar>(b).scrolling);
}

fn percentage_label(ui: &mut UiTestApp, p: Entity) -> Entity {
    let part = ui.registry().intern(PERCENTAGE_PART).0;
    tree::children(ui.registry(), p)
        .into_iter()
        .find(|&c| {
            ui.registry()
                .get::<UiPart>(c)
                .is_some_and(|x| x.part == part)
        })
        .expect("a percentage label")
}

#[test]
fn a_progress_bar_shows_its_rounded_percentage_in_a_label_line_tall() {
    let (mut ui, p) = widget("progress_bar", [100.0, 30.0]);
    assert_eq!(ui.get::<UiRange>(p).step, 0.01);
    let l = percentage_label(&mut ui, p);
    assert_eq!(text::text(ui.registry(), l), "0%");
    let line = ui.get::<UiMeasure>(l).min[1];
    assert!(line > 10.0);
    assert_eq!(ui.get::<UiMeasure>(p).min, [4.0, 4.0 + line]);
    set_value(ui.registry(), p, 33.333).unwrap();
    ui.step();
    assert_eq!(text::text(ui.registry(), l), "33%");
    ui.get_mut::<UiRange>(p).allow_greater = true;
    set_value(ui.registry(), p, 150.0).unwrap();
    ui.step();
    assert_eq!(text::text(ui.registry(), l), "150%");
    ui.get_mut::<UiProgress>(p).show_percentage = false;
    ui.step();
    assert!(!ui.get::<UiCanvas>(l).visible);
    assert_eq!(ui.get::<UiMeasure>(p).min, [4.0, 4.0]);
}

#[test]
fn an_indeterminate_progress_bar_sweeps_and_wraps_without_text() {
    let (mut ui, p) = widget("progress_bar", [100.0, 20.0]);
    ui.get_mut::<UiProgress>(p).indeterminate = true;
    ui.step();
    let l = percentage_label(&mut ui, p);
    assert_eq!(text::text(ui.registry(), l), "");
    // The fill is 40 long: past 100 + 40 it starts again.
    ui.get_mut::<UiProgress>(p).offset = 1000.0;
    ui.step();
    assert_eq!(ui.get::<UiProgress>(p).offset, 0.0);
    std::thread::sleep(std::time::Duration::from_millis(5));
    ui.input(vec![]);
    assert!(ui.get::<UiProgress>(p).offset > 0.0, "it moves with time");
    ui.get_mut::<UiProgress>(p).indeterminate = false;
    ui.step();
    assert_eq!(ui.get::<UiProgress>(p).offset, 0.0);
}

#[test]
fn the_radial_initial_angle_wraps_into_a_turn() {
    let (mut ui, t) = widget("texture_progress_bar", [0.0; 2]);
    for (set, want) in [
        (0.0, 0.0),
        (360.0, 360.0),
        (30.5, 30.5),
        (-30.5, 360.0 - 30.5),
        (36000.0 + 30.5, 30.5),
        (-(36000.0 + 30.5), 360.0 - 30.5),
    ] {
        set_radial_initial_angle(ui.registry(), t, set).unwrap();
        let got = ui.get::<UiTextureProgress>(t).radial_initial_angle;
        assert!(
            (got - want).abs() < 1e-3,
            "{set} wraps to {got}, not {want}"
        );
    }
}

#[test]
fn a_non_finite_radial_initial_angle_is_refused() {
    let (mut ui, t) = widget("texture_progress_bar", [0.0; 2]);
    set_radial_initial_angle(ui.registry(), t, 30.5).unwrap();
    for bad in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN] {
        assert!(set_radial_initial_angle(ui.registry(), t, bad).is_err());
        assert_eq!(ui.get::<UiTextureProgress>(t).radial_initial_angle, 30.5);
    }
    set_fill_degrees(ui.registry(), t, 500.0).unwrap();
    assert_eq!(ui.get::<UiTextureProgress>(t).radial_fill_degrees, 360.0);
}

#[test]
fn a_texture_progress_bar_is_as_large_as_its_largest_texture_or_its_margins() {
    let (mut ui, t) = widget("texture_progress_bar", [0.0; 2]);
    assert_eq!(ui.get::<UiMeasure>(t).min, [1.0, 1.0]);
    assert_eq!(ui.get::<UiMouse>(t).filter, MOUSE_PASS);
    let a = draw::spawn_texture(ui.registry(), 64, 8, vec![255; 64 * 8 * 4]);
    let b = draw::spawn_texture(ui.registry(), 10, 32, vec![255; 10 * 32 * 4]);
    let tp = ui.get_mut::<UiTextureProgress>(t);
    tp.under = Some(a);
    tp.over = Some(b);
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(t).min, [64.0, 32.0]);
    let tp = ui.get_mut::<UiTextureProgress>(t);
    tp.nine_patch_stretch = true;
    tp.stretch_margins = [1, 2, 3, 4];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(t).min, [4.0, 6.0]);
}

#[test]
fn a_radial_fill_follows_the_square_from_the_top_clockwise() {
    let t = UiTextureProgress {
        fill_mode: FILL_CLOCKWISE,
        ..UiTextureProgress::default()
    };
    let (points, uvs) = radial(&t, 0.25, [64.0, 64.0], [64.0, 64.0]);
    let round = |v: Vec<[f32; 2]>| -> Vec<[f32; 2]> {
        v.into_iter()
            .map(|p| p.map(|x| (x * 1000.0).round() / 1000.0))
            .collect()
    };
    assert_eq!(
        round(points),
        [[32.0, 0.0], [64.0, 0.0], [64.0, 32.0], [32.0, 32.0]]
    );
    assert_eq!(round(uvs)[3], [0.5, 0.5], "the centre last");
    let ccw = UiTextureProgress {
        fill_mode: FILL_COUNTER_CLOCKWISE,
        ..t
    };
    let (points, _) = radial(&ccw, 0.25, [64.0, 64.0], [64.0, 64.0]);
    assert_eq!(
        round(points)[0],
        [0.0, 32.0],
        "from the left back to the top"
    );
    assert!(radial(&t, 0.0, [64.0; 2], [64.0; 2]).0.is_empty());
}

#[test]
fn modules_set_values_through_the_api_table() {
    use luna_ui::api::{RangeSet, ui_api};
    let (mut ui, s) = widget("hslider", [216.0, 16.0]);
    let api = ui.app.api(ui_api::NAME).unwrap();
    let set = RangeSet {
        node: Some(s),
        value: 42.4,
        silent: false,
    };
    ui_api::range_set(&api, &mut ui.app.registry, &set).unwrap();
    assert_eq!(value(&ui, s), 42.0);
    assert_eq!(
        take(&mut ui, &["value_changed"]),
        [e3("value_changed", 0, 42.0)]
    );
    let silent = RangeSet {
        value: 7.0,
        silent: true,
        ..set
    };
    ui_api::range_set(&api, &mut ui.app.registry, &silent).unwrap();
    assert_eq!(value(&ui, s), 7.0);
    assert_eq!(take(&mut ui, &["value_changed"]), []);
    let root = ui.root;
    let nothing = RangeSet {
        node: Some(root),
        ..set
    };
    assert!(ui_api::range_set(&api, &mut ui.app.registry, &nothing).is_err());
}

/// The primitives node `kind`, `size` large, draws on the null backend after `setup`
/// (style boxes and images only: a progress bar's text is its label's), back to front.
fn drawn(kind: &str, size: [f32; 2], setup: impl FnOnce(&mut Registry, Entity)) -> Vec<UiPrim> {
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
    set_screen_size(&mut app.registry, [512.0; 2], 1.0);
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, kind, Some(root)).unwrap();
    set_size(&mut app.registry, e, size, false).unwrap();
    setup(&mut app.registry, e);
    app.update();
    let ui = UiDrawData::read(&app.registry, root);
    let shapes = [PrimKind::StyleBox as u32, PrimKind::Image as u32];
    ui.order
        .iter()
        .map(|&i| ui.prims[i as usize])
        .filter(|p| shapes.contains(&(p.kind_flags & 0xff)))
        .collect()
}

fn rects(prims: &[UiPrim]) -> Vec<[f32; 4]> {
    prims.iter().map(|p| p.rect).collect()
}

#[test]
fn a_slider_draws_its_track_the_filled_part_and_the_grabber() {
    let p = drawn("hslider", [216.0, 16.0], |w, e| {
        set_value(w, e, 50.0).unwrap();
    });
    // Track 8 high, centred; filled to the grabber's centre; grabber 16 × 16.
    assert_eq!(
        rects(&p),
        [
            [0.0, 4.0, 216.0, 8.0],
            [0.0, 4.0, 108.0, 8.0],
            [100.0, 0.0, 16.0, 16.0]
        ]
    );
    assert_eq!(p[2].kind_flags & 0xff, PrimKind::Image as u32);
}

#[test]
fn a_scroll_bar_draws_its_track_and_a_grabber_as_long_as_the_page() {
    let p = drawn("hscroll_bar", [208.0, 8.0], |w, e| {
        *w.get_mut::<UiRange>(e).unwrap() = UiRange {
            page: 20.0,
            value: 40.0,
            step: 0.0,
            ..UiRange::default()
        };
    });
    assert_eq!(rects(&p), [[0.0, 0.0, 208.0, 8.0], [80.0, 0.0, 48.0, 8.0]]);
}

#[test]
fn a_progress_bar_fills_from_its_start_or_from_its_end() {
    // The fill's minimum width of 4 is added to the rounded share of the rest.
    let half = |w: &mut Registry, e: Entity| set_value(w, e, 50.0).unwrap();
    let p = drawn("progress_bar", [104.0, 30.0], half);
    assert_eq!(rects(&p), [[0.0, 0.0, 104.0, 30.0], [0.0, 0.0, 54.0, 30.0]]);
    let p = drawn("progress_bar", [104.0, 30.0], |w, e| {
        half(w, e);
        w.get_mut::<UiProgress>(e).unwrap().fill_mode = FILL_END_TO_BEGIN;
    });
    assert_eq!(rects(&p)[1], [50.0, 0.0, 54.0, 30.0]);
    let p = drawn("progress_bar", [104.0, 30.0], |_, _| {});
    assert_eq!(p.len(), 1, "nothing filled at 0");
}

#[test]
fn a_texture_progress_bar_shows_the_filled_share_of_its_texture() {
    let p = drawn("texture_progress_bar", [64.0, 32.0], |w, e| {
        let t = draw::spawn_texture(w, 64, 32, vec![255; 64 * 32 * 4]);
        w.get_mut::<UiTextureProgress>(e).unwrap().progress = Some(t);
        set_value(w, e, 50.0).unwrap();
    });
    assert_eq!(rects(&p), [[0.0, 0.0, 32.0, 32.0]]);
    let p = drawn("texture_progress_bar", [64.0, 32.0], |w, e| {
        let t = draw::spawn_texture(w, 64, 32, vec![255; 64 * 32 * 4]);
        let tp = w.get_mut::<UiTextureProgress>(e).unwrap();
        tp.progress = Some(t);
        tp.fill_mode = FILL_BILINEAR_LEFT_AND_RIGHT;
        set_value(w, e, 50.0).unwrap();
    });
    assert_eq!(rects(&p), [[16.0, 0.0, 32.0, 32.0]]);
    assert_eq!(
        p[0].p0,
        [16.0, 0.0, 32.0, 32.0],
        "the middle of the texture"
    );
}
