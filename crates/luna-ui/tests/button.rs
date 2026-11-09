//! Buttons: the press and toggle state machine, its event order, groups, shortcuts, keys and
//! touch (Godot's `test_button.cpp` and the BaseButton event table).

use luna_ecs::Entity;
use luna_platform::{MouseButton, TouchPhase};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::button::*;
use luna_ui::*;

const LEFT: MouseButton = MouseButton::Left;

/// A 50 × 50 button at (10, 10) on a stepped harness with no unread events.
fn button(kind: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let b = ui.spawn(kind, root);
    set_position(ui.world(), b, [10.0, 10.0], false).unwrap();
    set_size(ui.world(), b, [50.0, 50.0], false).unwrap();
    ui.step();
    ui.events();
    (ui, b)
}

#[test]
fn a_button_starts_as_godots_base_button() {
    let (mut ui, b) = button("button");
    let p = ui.get::<UiPressable>(b);
    assert_eq!(p.action_mode, ACTION_MODE_BUTTON_RELEASE);
    assert_eq!(p.button_mask, MOUSE_MASK_LEFT);
    assert!(!p.toggle_mode && !p.pressed && !p.disabled && !p.keep_pressed_outside);
    assert!(p.shortcut_feedback);
    assert_eq!(p.group, None);
    assert_eq!(ui.get::<UiFocus>(b).mode, FOCUS_ALL);
    assert_eq!(ui.get::<UiMouse>(b).filter, MOUSE_STOP);
    assert_eq!(draw_mode(ui.world(), b), DRAW_NORMAL);
}

/// The unread button events as (kind, source, `i0`), in order; other events are dropped.
fn signals(ui: &mut UiTestApp) -> Vec<(String, Entity, i64)> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.source.unwrap(), ev.i[0]))
        .filter(|(k, _, _)| BUTTON_EVENTS.contains(&k.as_str()))
        .collect()
}

const BUTTON_EVENTS: [&str; 4] = ["button_down", "button_up", "pressed", "toggled"];

fn s(kind: &str, e: Entity) -> (String, Entity, i64) {
    (kind.to_string(), e, 0)
}

fn toggled(e: Entity, on: bool) -> (String, Entity, i64) {
    ("toggled".to_string(), e, on as i64)
}

const IN: [f32; 2] = [25.0, 25.0];
const OUT: [f32; 2] = [150.0, 150.0];

#[test]
fn a_button_is_hovered_while_the_mouse_is_over_it() {
    let (mut ui, b) = button("button");
    assert!(!ui.hovered(b).0);
    ui.mouse_motion(IN);
    assert!(ui.hovered(b).0);
    assert_eq!(draw_mode(ui.world(), b), DRAW_HOVER);
    ui.mouse_motion(OUT);
    assert!(!ui.hovered(b).0);
}

#[test]
fn a_click_emits_down_on_the_press_then_pressed_and_up_on_the_release() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(signals(&mut ui), [s("button_down", b)]);
    assert!(is_pressed(ui.world(), b), "a held button reads pressed");
    assert_eq!(draw_mode(ui.world(), b), DRAW_PRESSED);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), [s("pressed", b), s("button_up", b)]);
    assert!(!is_pressed(ui.world(), b));
}

#[test]
fn in_press_mode_the_press_acts() {
    let (mut ui, b) = button("button");
    ui.get_mut::<UiPressable>(b).action_mode = ACTION_MODE_BUTTON_PRESS;
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(signals(&mut ui), [s("button_down", b), s("pressed", b)]);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), [s("button_up", b)]);
}

#[test]
fn a_toggle_button_flips_on_the_release_and_then_ends_the_press() {
    let (mut ui, b) = button("button");
    ui.get_mut::<UiPressable>(b).toggle_mode = true;
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(signals(&mut ui), [s("button_down", b)]);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(
        signals(&mut ui),
        [toggled(b, true), s("pressed", b), s("button_up", b)]
    );
    assert!(ui.get::<UiPressable>(b).pressed);
    assert_eq!(draw_mode(ui.world(), b), DRAW_HOVER_PRESSED);
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(
        draw_mode(ui.world(), b),
        DRAW_NORMAL,
        "holding a toggled-on button previews its release"
    );
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(
        signals(&mut ui),
        [
            s("button_down", b),
            toggled(b, false),
            s("pressed", b),
            s("button_up", b)
        ]
    );
}

#[test]
fn a_toggle_button_in_press_mode_flips_on_the_press() {
    let (mut ui, b) = button("button");
    let p = ui.get_mut::<UiPressable>(b);
    p.toggle_mode = true;
    p.action_mode = ACTION_MODE_BUTTON_PRESS;
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(
        signals(&mut ui),
        [s("button_down", b), toggled(b, true), s("pressed", b)]
    );
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), [s("button_up", b)]);
}

#[test]
fn a_release_outside_the_button_does_not_act() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    ui.mouse_motion(OUT);
    assert_eq!(draw_mode(ui.world(), b), DRAW_NORMAL);
    ui.mouse_button(OUT, LEFT, false);
    assert_eq!(signals(&mut ui), [s("button_down", b), s("button_up", b)]);
}

#[test]
fn keep_pressed_outside_only_changes_how_it_shows() {
    let (mut ui, b) = button("button");
    ui.get_mut::<UiPressable>(b).keep_pressed_outside = true;
    ui.mouse_button(IN, LEFT, true);
    ui.mouse_motion(OUT);
    assert_eq!(draw_mode(ui.world(), b), DRAW_PRESSED);
    ui.mouse_button(OUT, LEFT, false);
    assert_eq!(signals(&mut ui), [s("button_down", b), s("button_up", b)]);
}

#[test]
fn buttons_outside_the_mask_do_nothing() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, MouseButton::Right, true);
    ui.mouse_button(IN, MouseButton::Right, false);
    assert_eq!(signals(&mut ui), []);
    ui.get_mut::<UiPressable>(b).button_mask = MOUSE_MASK_RIGHT;
    ui.mouse_button(IN, MouseButton::Right, true);
    ui.mouse_button(IN, MouseButton::Right, false);
    assert_eq!(
        signals(&mut ui),
        [s("button_down", b), s("pressed", b), s("button_up", b)]
    );
}

#[test]
fn a_disabled_button_ignores_input_and_shows_disabled() {
    let (mut ui, b) = button("button");
    ui.get_mut::<UiPressable>(b).disabled = true;
    ui.click(IN);
    assert_eq!(signals(&mut ui), []);
    assert_eq!(draw_mode(ui.world(), b), DRAW_DISABLED);
}
