//! View panner: the scheme table, modifier rules, drag pan and drag zoom, gestures, the
//! hold-to-pan key and what it consumes; then the same rules routed to a host node.

use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

const AT: [f32; 2] = [10.0, 20.0];

fn mods(ctrl: bool, shift: bool, alt: bool) -> PanContext {
    PanContext {
        ctrl,
        shift,
        alt,
        ..PanContext::default()
    }
}

const NONE: PanContext = PanContext {
    ctrl: false,
    shift: false,
    alt: false,
    left_held: false,
    touch_emulates_mouse: true,
};

fn wheel(p: &mut UiViewPanner, lines: [f32; 2], m: PanContext) -> (Option<PanOut>, bool) {
    p.input(PanInput::Wheel { lines, at: AT }, m)
}

fn zoom(factor: f32) -> Option<PanOut> {
    Some(PanOut::Zoom { factor, origin: AT })
}

#[test]
fn the_wheel_zooms_by_the_zoom_factor_and_pans_with_ctrl_by_default() {
    let mut p = UiViewPanner::default();
    let ctrl = mods(true, false, false);
    let shift = mods(false, true, false);
    // A wheel line up (`y` +1) is Godot's wheel up.
    assert_eq!(wheel(&mut p, [0.0, 1.0], NONE), (zoom(1.1), true));
    assert_eq!(
        wheel(&mut p, [0.0, -3.0], NONE),
        (zoom(1.0 / 1.1), true),
        "one step"
    );
    let pan = |x, y| Some(PanOut::Pan([x, y]));
    assert_eq!(wheel(&mut p, [0.0, -1.0], ctrl), (pan(0.0, -32.0), true));
    assert_eq!(wheel(&mut p, [-1.0, 0.0], ctrl), (pan(-32.0, 0.0), true));
    assert_eq!(
        wheel(&mut p, [0.0, 1.0], shift),
        (None, false),
        "shift alone"
    );
    assert_eq!(wheel(&mut p, [1.0, 0.0], NONE), (None, false), "sideways");
    let ctrl_shift = mods(true, true, false);
    assert_eq!(
        wheel(&mut p, [0.0, -1.0], ctrl_shift),
        (pan(-32.0, 0.0), true)
    );
}

#[test]
fn the_scroll_pans_scheme_pans_with_the_wheel_and_zooms_with_ctrl() {
    let mut p = UiViewPanner {
        scheme: SCROLL_PANS,
        scroll_speed: 10,
        ..UiViewPanner::default()
    };
    let ctrl = mods(true, false, false);
    let pan = |x, y| Some(PanOut::Pan([x, y]));
    assert_eq!(wheel(&mut p, [0.0, -2.0], NONE), (pan(0.0, -20.0), true));
    assert_eq!(
        wheel(&mut p, [0.0, -1.0], mods(false, true, false)),
        (pan(-10.0, 0.0), true)
    );
    assert_eq!(wheel(&mut p, [0.0, -1.0], ctrl), (zoom(1.0 / 1.1), true));
    assert_eq!(
        wheel(&mut p, [1.0, 0.0], ctrl),
        (None, false),
        "ctrl sideways"
    );
    p.pan_axis = PAN_AXIS_HORIZONTAL;
    assert_eq!(wheel(&mut p, [0.0, -1.0], NONE), (pan(-10.0, 0.0), true));
    p.pan_axis = PAN_AXIS_VERTICAL;
    assert_eq!(wheel(&mut p, [1.0, 0.0], NONE), (pan(0.0, 10.0), true));
}

fn button(p: &mut UiViewPanner, b: MouseButton, pressed: bool, m: PanContext) -> bool {
    let (out, used) = p.input(
        PanInput::Button {
            button: b,
            pressed,
            at: AT,
        },
        m,
    );
    assert_eq!(out, None);
    used
}

fn motion(p: &mut UiViewPanner, at: [f32; 2]) -> (Option<PanOut>, bool) {
    p.input(PanInput::Motion { at }, NONE)
}

#[test]
fn the_middle_button_drags_the_view_and_ctrl_middle_drags_a_zoom() {
    let mut p = UiViewPanner::default();
    assert_eq!(motion(&mut p, [0.0, 0.0]), (None, false), "no drag");
    assert!(button(&mut p, MouseButton::Middle, true, NONE));
    assert!(p.is_panning());
    assert_eq!(
        motion(&mut p, [15.0, 18.0]),
        (Some(PanOut::Pan([5.0, -2.0])), true)
    );
    assert!(button(&mut p, MouseButton::Middle, false, NONE));
    assert!(!p.is_panning());

    assert!(button(
        &mut p,
        MouseButton::Middle,
        true,
        mods(true, false, false)
    ));
    let (out, used) = motion(&mut p, [15.0, 30.0]);
    assert!(used);
    let Some(PanOut::Zoom { factor, origin }) = out else {
        panic!("{out:?}")
    };
    assert_eq!(origin, AT, "at the press");
    assert!(
        (factor - (1.0 - 10.0 * 1.1 * 0.01)).abs() < 1e-6,
        "down zooms out"
    );
    p.zoom_style = ZOOM_HORIZONTAL;
    let Some(PanOut::Zoom { factor, .. }) = motion(&mut p, [25.0, 30.0]).0 else {
        panic!()
    };
    assert!((factor - (1.0 + 10.0 * 1.1 * 0.01)).abs() < 1e-6);
    assert!(button(
        &mut p,
        MouseButton::Middle,
        false,
        mods(true, false, false)
    ));
    assert_eq!(motion(&mut p, [0.0, 0.0]), (None, false));
}

#[test]
fn other_buttons_drag_only_when_enabled_and_alt_ignores_buttons() {
    let mut p = UiViewPanner::default();
    assert!(!button(&mut p, MouseButton::Right, true, NONE));
    assert!(!button(&mut p, MouseButton::Left, true, NONE));
    p.enable_rmb = true;
    assert!(button(&mut p, MouseButton::Right, true, NONE));
    assert!(button(&mut p, MouseButton::Right, false, NONE));
    p.force_drag = true;
    assert!(button(&mut p, MouseButton::Left, true, NONE));
    assert!(p.is_panning());
    assert!(
        !button(&mut p, MouseButton::Left, false, NONE),
        "a left release goes on"
    );
    assert!(!button(
        &mut p,
        MouseButton::Middle,
        true,
        mods(false, false, true)
    ));
    assert!(!p.is_panning());
}

fn key(p: &mut UiViewPanner, pressed: bool, m: PanContext) -> bool {
    p.input(PanInput::PanKey { pressed }, m).1
}

#[test]
fn the_pan_key_pans_with_the_left_button_or_alone_with_simple_panning() {
    let mut p = UiViewPanner::default();
    assert!(key(&mut p, true, NONE));
    assert!(p.is_panning(), "the key held counts as panning");
    assert_eq!(
        motion(&mut p, [20.0, 20.0]),
        (None, false),
        "but needs the button"
    );
    assert!(button(&mut p, MouseButton::Left, true, NONE));
    assert_eq!(
        motion(&mut p, [25.0, 20.0]),
        (Some(PanOut::Pan([15.0, 0.0])), true)
    );
    assert!(!button(&mut p, MouseButton::Left, false, NONE));
    assert!(key(&mut p, false, NONE));
    assert!(!p.is_panning());

    let left = PanContext {
        left_held: true,
        ..NONE
    };
    assert!(key(&mut p, true, left), "pressed while the button is held");
    assert_eq!(
        motion(&mut p, [30.0, 20.0]),
        (Some(PanOut::Pan([20.0, 0.0])), true)
    );
    assert!(key(&mut p, false, left));
    assert_eq!(motion(&mut p, [35.0, 20.0]), (None, false));

    p.simple_panning = true;
    assert!(key(&mut p, true, NONE));
    assert_eq!(
        motion(&mut p, [40.0, 20.0]),
        (Some(PanOut::Pan([5.0, 0.0])), true)
    );
    assert!(
        !button(&mut p, MouseButton::Left, true, NONE),
        "the button is free"
    );
    p.input(PanInput::PanKey { pressed: true }, NONE);
    p.release_pan_key();
    assert!(!p.is_panning());
}

#[test]
fn gestures_zoom_and_pan() {
    let mut p = UiViewPanner::default();
    let magnify = PanInput::Magnify {
        factor: 1.5,
        at: AT,
    };
    assert_eq!(p.input(magnify, NONE), (zoom(1.5), true));
    let pan = |delta| PanInput::PanGesture { delta, at: AT };
    assert_eq!(
        p.input(pan([3.0, -4.0]), NONE),
        (Some(PanOut::Pan([3.0, -4.0])), false),
        "the fingers' move, and the host sees it too"
    );
    let ctrl = mods(true, false, false);
    assert_eq!(p.input(pan([3.0, -4.0]), ctrl), (zoom(1.02), true));
    assert_eq!(p.input(pan([-3.0, 4.0]), ctrl), (zoom(1.0 / 1.02), true));
    assert_eq!(p.input(pan([2.0, 2.0]), ctrl), (None, true));
}

#[test]
fn a_finger_drags_the_view_unless_touch_drives_the_mouse() {
    let mut p = UiViewPanner::default();
    let own = PanContext {
        touch_emulates_mouse: false,
        ..NONE
    };
    let touch = |id, phase, at| PanInput::Touch { id, phase, at };
    use luna_platform::TouchPhase::{Ended, Moved, Started};
    assert_eq!(p.input(touch(4, Started, [0.0, 0.0]), own), (None, false));
    assert_eq!(p.input(touch(5, Started, [9.0, 9.0]), own), (None, false));
    assert_eq!(
        p.input(touch(4, Moved, [2.0, 3.0]), own),
        (Some(PanOut::Pan([2.0, 3.0])), false)
    );
    assert_eq!(
        p.input(touch(5, Moved, [0.0, 0.0]), own),
        (None, false),
        "one finger"
    );
    assert_eq!(p.input(touch(4, Ended, [2.0, 3.0]), own), (None, false));
    assert_eq!(p.input(touch(5, Moved, [1.0, 0.0]), own), (None, false));
    assert_eq!(p.input(touch(6, Started, [0.0, 0.0]), NONE), (None, false));
    assert_eq!(p.input(touch(6, Moved, [5.0, 0.0]), NONE), (None, false));
}

/// A focusable 400 × 300 host with a view panner at (100, 100).
fn host() -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let h = ui.spawn("control", root);
    set_position(ui.registry(), h, [100.0, 100.0], false).unwrap();
    set_size(ui.registry(), h, [400.0, 300.0], false).unwrap();
    ui.get_mut::<UiFocus>(h).mode = FOCUS_ALL;
    ui.registry().insert(h, (UiViewPanner::default(),));
    ui.step();
    (ui, h)
}

/// The panner events since the last call: kind, source, `f0..f2`.
fn outputs(ui: &mut UiTestApp) -> Vec<(String, Entity, [f64; 3])> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| {
            let f = [ev.f[0], ev.f[1], ev.f[2]];
            (ui.kind_name(ev.kind), ev.source.unwrap(), f)
        })
        .filter(|(k, ..)| k == "panned" || k == "zoomed")
        .collect()
}

#[test]
fn a_host_node_emits_zoomed_for_the_wheel_and_consumes_it() {
    let (mut ui, h) = host();
    ui.wheel([150.0, 160.0], [0.0, 1.0]);
    let want = vec![("zoomed".to_string(), h, [1.1f32 as f64, 50.0, 60.0])];
    assert_eq!(outputs(&mut ui), want);
    ui.input(vec![
        InputEvent::Modifiers(Modifiers {
            shift: true,
            ..Modifiers::default()
        }),
        InputEvent::Wheel { x: 0.0, y: 1.0 },
    ]);
    assert!(outputs(&mut ui).is_empty(), "shift alone falls through");
}

#[test]
fn a_host_node_emits_panned_while_the_middle_button_drags() {
    let (mut ui, h) = host();
    ui.mouse_button([150.0, 160.0], MouseButton::Middle, true);
    ui.mouse_motion([170.0, 150.0]);
    ui.mouse_motion([600.0, 150.0]);
    ui.mouse_button([600.0, 150.0], MouseButton::Middle, false);
    ui.mouse_motion([650.0, 150.0]);
    let want = vec![
        ("panned".to_string(), h, [20.0, -10.0, 0.0]),
        ("panned".to_string(), h, [430.0, 0.0, 0.0]),
    ];
    assert_eq!(outputs(&mut ui), want, "outside the host while captured");
}

#[test]
fn the_pan_key_reaches_a_focused_host_and_losing_the_focus_releases_it() {
    let (mut ui, h) = host();
    grab_focus(ui.registry(), h).unwrap();
    ui.key("Space", true);
    assert!(ui.get::<UiViewPanner>(h).pan_key);
    ui.mouse_button([150.0, 160.0], MouseButton::Left, true);
    ui.mouse_motion([160.0, 160.0]);
    let want = vec![("panned".to_string(), h, [10.0, 0.0, 0.0])];
    assert_eq!(outputs(&mut ui), want);
    ui.mouse_button([160.0, 160.0], MouseButton::Left, false);
    release_focus(ui.registry(), h);
    ui.mouse_button([160.0, 160.0], MouseButton::Left, true);
    ui.mouse_motion([170.0, 160.0]);
    assert!(outputs(&mut ui).is_empty());
    assert!(!ui.get::<UiViewPanner>(h).pan_key);
}
