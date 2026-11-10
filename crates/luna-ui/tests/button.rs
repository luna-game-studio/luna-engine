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
    set_position(ui.registry(), b, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), b, [50.0, 50.0], false).unwrap();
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
    assert_eq!(draw_mode(ui.registry(), b), DRAW_NORMAL);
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
    assert_eq!(draw_mode(ui.registry(), b), DRAW_HOVER);
    ui.mouse_motion(OUT);
    assert!(!ui.hovered(b).0);
}

#[test]
fn a_click_emits_down_on_the_press_then_pressed_and_up_on_the_release() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(signals(&mut ui), [s("button_down", b)]);
    assert!(is_pressed(ui.registry(), b), "a held button reads pressed");
    assert_eq!(draw_mode(ui.registry(), b), DRAW_PRESSED);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), [s("pressed", b), s("button_up", b)]);
    assert!(!is_pressed(ui.registry(), b));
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
    assert_eq!(draw_mode(ui.registry(), b), DRAW_HOVER_PRESSED);
    ui.mouse_button(IN, LEFT, true);
    assert_eq!(
        draw_mode(ui.registry(), b),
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
    assert_eq!(draw_mode(ui.registry(), b), DRAW_NORMAL);
    ui.mouse_button(OUT, LEFT, false);
    assert_eq!(signals(&mut ui), [s("button_down", b), s("button_up", b)]);
}

#[test]
fn keep_pressed_outside_only_changes_how_it_shows() {
    let (mut ui, b) = button("button");
    ui.get_mut::<UiPressable>(b).keep_pressed_outside = true;
    ui.mouse_button(IN, LEFT, true);
    ui.mouse_motion(OUT);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_PRESSED);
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
    assert_eq!(draw_mode(ui.registry(), b), DRAW_DISABLED);
}

/// Three toggle buttons of one group, 50 wide side by side from (0, 0), and the group.
fn group() -> (UiTestApp, [Entity; 3], Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let g = ui.registry().spawn((UiButtonGroup::default(),));
    let bs = [0.0, 50.0, 100.0].map(|x| {
        let b = ui.spawn("button", root);
        set_position(ui.registry(), b, [x, 0.0], false).unwrap();
        set_size(ui.registry(), b, [50.0, 50.0], false).unwrap();
        let p = ui.get_mut::<UiPressable>(b);
        p.toggle_mode = true;
        p.group = Some(g);
        b
    });
    ui.step();
    ui.events();
    (ui, bs, g)
}

fn at(i: usize) -> [f32; 2] {
    [25.0 + 50.0 * i as f32, 25.0]
}

#[test]
fn a_group_keeps_one_button_on_and_reports_it_before_its_toggled() {
    let (mut ui, [a, b, c], g) = group();
    ui.click(at(0));
    assert_eq!(
        signals(&mut ui),
        [
            s("button_down", a),
            s("pressed", g),
            toggled(a, true),
            s("pressed", a),
            s("button_up", a)
        ]
    );
    ui.click(at(1));
    assert_eq!(
        signals(&mut ui),
        [
            s("button_down", b),
            toggled(a, false),
            s("pressed", g),
            toggled(b, true),
            s("pressed", b),
            s("button_up", b)
        ]
    );
    assert_eq!(group_pressed_button(ui.registry(), g), Some(b));
    assert_eq!(group_buttons(ui.registry(), g), [a, b, c]);
    let ev = ui.events();
    assert!(ev.is_empty());
}

#[test]
fn the_group_event_names_the_button_as_its_item() {
    let (mut ui, [a, _, _], g) = group();
    ui.click(at(0));
    let ev = ui.events();
    let group = ev.iter().find(|(e, _)| e.source == Some(g)).unwrap();
    assert_eq!(group.0.item, Some(a));
}

#[test]
fn clicking_the_button_on_keeps_it_on_unless_the_group_allows_unpress() {
    let (mut ui, [a, _, _], g) = group();
    ui.click(at(0));
    ui.events();
    ui.click(at(0));
    assert_eq!(
        signals(&mut ui),
        [
            s("button_down", a),
            s("pressed", g),
            toggled(a, true),
            s("pressed", a),
            s("button_up", a)
        ]
    );
    ui.registry()
        .get_mut::<UiButtonGroup>(g)
        .unwrap()
        .allow_unpress = true;
    ui.click(at(0));
    assert_eq!(
        signals(&mut ui),
        [
            s("button_down", a),
            s("pressed", g),
            toggled(a, false),
            s("pressed", a),
            s("button_up", a)
        ]
    );
    assert_eq!(group_pressed_button(ui.registry(), g), None);
}

#[test]
fn set_pressed_emits_the_group_and_toggled_only_when_it_changes() {
    let (mut ui, [a, b, _], g) = group();
    set_pressed(ui.registry(), a, true);
    assert_eq!(signals(&mut ui), [s("pressed", g), toggled(a, true)]);
    set_pressed(ui.registry(), a, true);
    assert_eq!(signals(&mut ui), []);
    set_pressed(ui.registry(), b, true);
    assert_eq!(
        signals(&mut ui),
        [toggled(a, false), s("pressed", g), toggled(b, true)]
    );
    set_pressed(ui.registry(), b, false);
    assert_eq!(signals(&mut ui), [toggled(b, false)]);
}

#[test]
fn set_pressed_silent_emits_nothing_and_leaves_the_group_alone() {
    let (mut ui, [a, b, _], _) = group();
    set_pressed(ui.registry(), a, true);
    ui.events();
    set_pressed_silent(ui.registry(), b, true);
    assert_eq!(signals(&mut ui), []);
    assert!(ui.get::<UiPressable>(a).pressed && ui.get::<UiPressable>(b).pressed);
}

#[test]
fn set_pressed_does_nothing_outside_toggle_mode() {
    let (mut ui, b) = button("button");
    set_pressed(ui.registry(), b, true);
    assert_eq!(signals(&mut ui), []);
    assert!(!ui.get::<UiPressable>(b).pressed);
}

#[test]
fn leaving_toggle_mode_turns_the_button_off_with_toggled() {
    let (mut ui, b) = button("button");
    set_toggle_mode(ui.registry(), b, true);
    set_pressed(ui.registry(), b, true);
    ui.events();
    set_toggle_mode(ui.registry(), b, false);
    assert_eq!(signals(&mut ui), [toggled(b, false)]);
    assert!(!ui.get::<UiPressable>(b).toggle_mode);
}

#[test]
fn disabling_a_held_button_ends_the_press_with_button_up() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    ui.events();
    set_disabled(ui.registry(), b, true);
    assert_eq!(signals(&mut ui), [s("button_up", b)]);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), []);
}

#[test]
fn losing_the_focus_while_held_ends_the_press_with_button_up() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    ui.events();
    release_focus(ui.registry(), b);
    let order: Vec<String> = ui
        .take(&["focus_exited", "button_up"])
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(order, ["focus_exited", "button_up"]);
    ui.mouse_button(IN, LEFT, false);
    assert_eq!(signals(&mut ui), [], "the release does not act");
}

#[test]
fn hiding_a_held_button_ends_the_press_with_button_up() {
    let (mut ui, b) = button("button");
    ui.mouse_button(IN, LEFT, true);
    ui.events();
    ui.get_mut::<UiCanvas>(b).visible = false;
    ui.step();
    assert_eq!(signals(&mut ui), [s("button_up", b)]);
    assert!(!is_pressed(ui.registry(), b));
}

#[test]
fn ui_accept_presses_the_focused_button_like_a_click() {
    let (mut ui, b) = button("button");
    ui.key("Enter", true);
    assert_eq!(signals(&mut ui), [], "only the focus owner gets keys");
    grab_focus(ui.registry(), b).unwrap();
    ui.key("Enter", true);
    assert_eq!(signals(&mut ui), [s("button_down", b)]);
    ui.key("Enter", false);
    assert_eq!(signals(&mut ui), [s("pressed", b), s("button_up", b)]);
    ui.key("shift+Enter", true);
    assert_eq!(signals(&mut ui), [], "ui_accept matches exactly");
}

/// Button `b` with a toggle-free `ctrl+s` shortcut.
fn with_shortcut(ui: &mut UiTestApp, b: Entity) -> Entity {
    let w = ui.registry();
    let sc = w.spawn((UiShortcutDef {},));
    let blob = w.register_blob(SHORTCUT_EVENTS);
    w.set_blob(sc, blob, b"ctrl+s".to_vec());
    w.insert(b, (UiShortcut { shortcut: Some(sc) },));
    sc
}

#[test]
fn a_shortcut_presses_without_down_and_up_and_shows_pressed_for_a_moment() {
    let (mut ui, b) = button("button");
    with_shortcut(&mut ui, b);
    ui.key("ctrl+s", true);
    assert_eq!(signals(&mut ui), [s("pressed", b)]);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_HOVER_PRESSED);
    ui.key("ctrl+s", false);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_HOVER_PRESSED);
    std::thread::sleep(std::time::Duration::from_millis(250));
    ui.input(vec![]);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_NORMAL);
}

#[test]
fn a_shortcut_flips_a_toggle_button() {
    let (mut ui, b) = button("button");
    let p = ui.get_mut::<UiPressable>(b);
    p.toggle_mode = true;
    p.shortcut_feedback = false;
    with_shortcut(&mut ui, b);
    ui.key("ctrl+s", true);
    assert_eq!(signals(&mut ui), [toggled(b, true), s("pressed", b)]);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_PRESSED, "no feedback");
}

#[test]
fn a_disabled_button_takes_no_shortcut() {
    let (mut ui, b) = button("button");
    with_shortcut(&mut ui, b);
    set_disabled(ui.registry(), b, true);
    ui.key("ctrl+s", true);
    assert_eq!(signals(&mut ui), []);
    assert_eq!(ui.take(&["shortcut"]), []);
}

#[test]
fn a_tap_presses_a_button() {
    for emulate in [false, true] {
        let (mut ui, b) = button("button");
        let s_e = settings_entity(ui.registry()).unwrap();
        ui.registry()
            .get_mut::<UiSettings>(s_e)
            .unwrap()
            .emulate_mouse_from_touch = emulate;
        ui.touch(0, TouchPhase::Started, IN);
        assert_eq!(signals(&mut ui), [s("button_down", b)], "emulate {emulate}");
        ui.touch(0, TouchPhase::Ended, IN);
        assert_eq!(
            signals(&mut ui),
            [s("pressed", b), s("button_up", b)],
            "emulate {emulate}"
        );
    }
}

#[test]
fn a_finger_leaving_the_button_does_not_act() {
    let (mut ui, b) = button("button");
    let s_e = settings_entity(ui.registry()).unwrap();
    ui.registry()
        .get_mut::<UiSettings>(s_e)
        .unwrap()
        .emulate_mouse_from_touch = false;
    ui.touch(3, TouchPhase::Started, IN);
    ui.touch(3, TouchPhase::Moved, OUT);
    assert_eq!(draw_mode(ui.registry(), b), DRAW_NORMAL);
    ui.touch(3, TouchPhase::Ended, OUT);
    assert_eq!(signals(&mut ui), [s("button_down", b), s("button_up", b)]);
}

#[test]
fn press_acts_like_an_accessibility_click() {
    let (mut ui, [a, b, _], g) = group();
    press(ui.registry(), a).unwrap();
    assert_eq!(
        signals(&mut ui),
        [s("pressed", g), toggled(a, true), s("pressed", a)]
    );
    press(ui.registry(), b).unwrap();
    assert_eq!(
        signals(&mut ui),
        [
            toggled(a, false),
            s("pressed", g),
            toggled(b, true),
            s("pressed", b)
        ]
    );
    let (mut ui, c) = button("button");
    press(ui.registry(), c).unwrap();
    assert_eq!(signals(&mut ui), [s("pressed", c)]);
}

#[test]
fn the_api_table_presses_and_sets_buttons() {
    use luna_ui::api::*;
    let (mut ui, [a, b, _], g) = group();
    let api = ui.app.api(ui_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    ui_api::button_press(&api, &mut *w, &ButtonPress { node: Some(a) }).unwrap();
    let set = ButtonSetPressed {
        node: Some(b),
        pressed: 1,
        silent: 0,
    };
    ui_api::button_set_pressed(&api, &mut *w, &set).unwrap();
    assert_eq!(
        signals(&mut ui),
        [
            s("pressed", g),
            toggled(a, true),
            s("pressed", a),
            toggled(a, false),
            s("pressed", g),
            toggled(b, true)
        ]
    );
    let w = &mut ui.app.registry;
    let quiet = ButtonSetPressed {
        node: Some(a),
        pressed: 1,
        silent: 1,
    };
    ui_api::button_set_pressed(&api, &mut *w, &quiet).unwrap();
    assert!(w.get::<UiPressable>(a).unwrap().pressed);
    let stray = w.spawn_empty();
    let missing = ui_api::button_press(&api, &mut *w, &ButtonPress { node: Some(stray) });
    assert_eq!(missing.err(), Some(luna_abi::status::NOT_FOUND));
    set_disabled(w, a, true);
    let off = ui_api::button_press(&api, &mut *w, &ButtonPress { node: Some(a) });
    assert_eq!(off.err(), Some(luna_abi::status::FAILED));
    assert_eq!(signals(&mut ui), []);
}

#[test]
fn a_drag_starting_from_a_held_button_ends_its_press_without_acting() {
    let (mut ui, b) = button("button");
    let kind = ui.registry().intern("card").0;
    ui.registry().insert(
        b,
        (UiDragSource {
            preview: None,
            kind,
        },),
    );
    ui.mouse_button(IN, LEFT, true);
    ui.mouse_motion([IN[0] + 20.0, IN[1]]);
    assert!(dragging(ui.registry()));
    ui.mouse_button([IN[0] + 20.0, IN[1]], LEFT, false);
    ui.step();
    assert_eq!(signals(&mut ui), [s("button_down", b), s("button_up", b)]);
    assert!(!is_pressed(ui.registry(), b));
}
