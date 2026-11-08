use luna_platform::{
    Action, Actions, Binding, GamepadAxis, GamepadButton, Input, InputEvent, Key, KeyCode,
    KeyInput, Modifiers, MouseButton, NamedKey,
};
use serde_json::json;

fn mods(s: &str) -> Modifiers {
    Modifiers {
        shift: s.contains('s'),
        ctrl: s.contains('c'),
        alt: s.contains('a'),
        meta: s.contains('m'),
    }
}

fn key_event(code: KeyCode, key: &str, pressed: bool, m: &str) -> InputEvent {
    InputEvent::Key(KeyInput {
        code: Some(code),
        key: luna_platform::parse_key(key).unwrap(),
        text: None,
        pressed,
        repeat: false,
        modifiers: mods(m),
    })
}

fn action(bindings: &[&str], deadzone: f32) -> Action {
    Action {
        bindings: bindings.iter().map(|b| b.parse().unwrap()).collect(),
        deadzone,
    }
}

fn frame(actions: &mut Actions, input: &mut Input, events: Vec<InputEvent>) {
    input.end_frame();
    for e in events {
        input.apply(e);
    }
    actions.update(input);
}

#[test]
fn bindings_read_and_print_a_compact_notation() {
    for text in [
        "cmd+shift+z",
        "ctrl+Space",
        "Enter",
        "`",
        "code:KeyW",
        "alt+code:ArrowLeft",
        "mouse:Left",
        "pad:south",
        "pad:dpad_left",
        "pad:left_x-",
        "pad:trigger_right+",
    ] {
        let binding: Binding = text.parse().unwrap();
        assert_eq!(binding.to_string(), text);
    }
    assert_eq!("Ctrl+Z".parse::<Binding>().unwrap().to_string(), "ctrl+z");
    assert_eq!("ctrl++".parse::<Binding>().unwrap().to_string(), "ctrl++");
    for bad in [
        "",
        "cmd+",
        "NoSuchKey",
        "code:Nope",
        "pad:nope",
        "pad:left_x",
        "mouse:Huge",
    ] {
        assert!(bad.parse::<Binding>().is_err(), "{bad} should not parse");
    }
}

#[test]
fn an_action_is_pressed_while_a_bound_key_is_held() {
    let mut actions = Actions::default();
    actions.set("jump", action(&["Space", "code:KeyW"], 0.2));
    let mut input = Input::default();
    frame(
        &mut actions,
        &mut input,
        vec![key_event(KeyCode::Space, "Space", true, "")],
    );
    assert!(actions.pressed("jump") && actions.just_pressed("jump"));
    assert_eq!(actions.strength("jump"), 1.0);
    frame(&mut actions, &mut input, vec![]);
    assert!(actions.pressed("jump") && !actions.just_pressed("jump"));
    frame(
        &mut actions,
        &mut input,
        vec![key_event(KeyCode::Space, "Space", false, "")],
    );
    assert!(!actions.pressed("jump") && actions.just_released("jump"));
    assert_eq!(actions.strength("jump"), 0.0);
    assert!(!actions.pressed("no_such_action"));
}

#[test]
fn a_tap_within_one_frame_is_just_pressed_and_just_released() {
    let mut actions = Actions::default();
    actions.set("fire", action(&["mouse:Left"], 0.2));
    let mut input = Input::default();
    frame(
        &mut actions,
        &mut input,
        vec![
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed: true,
            },
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed: false,
            },
        ],
    );
    assert!(actions.just_pressed("fire") && actions.just_released("fire"));
    assert!(!actions.pressed("fire"));
}

#[test]
fn physical_bindings_follow_the_key_position_and_logical_ones_the_layout() {
    let mut actions = Actions::default();
    actions.set("forward", action(&["code:KeyW"], 0.2));
    actions.set("w_letter", action(&["w"], 0.2));
    let mut input = Input::default();
    // The key in QWERTY's W position types `z` on AZERTY.
    frame(
        &mut actions,
        &mut input,
        vec![key_event(KeyCode::KeyW, "z", true, "")],
    );
    assert!(actions.pressed("forward"));
    assert!(!actions.pressed("w_letter"));
}

#[test]
fn the_command_modifier_is_ctrl_on_linux_and_windows_and_meta_on_apple() {
    for (apple, held, expected) in [(false, "c", true), (false, "m", false), (true, "m", true)] {
        let mut actions = Actions::ui_for(apple);
        let mut input = Input::default();
        frame(
            &mut actions,
            &mut input,
            vec![
                InputEvent::Modifiers(mods(held)),
                key_event(KeyCode::KeyZ, "z", true, held),
            ],
        );
        assert_eq!(
            actions.pressed("ui_undo"),
            expected,
            "apple {apple} held {held}"
        );
    }
}

#[test]
fn extra_modifiers_still_press_an_action_but_missing_ones_do_not() {
    let mut actions = Actions::ui_for(false);
    let mut input = Input::default();
    frame(
        &mut actions,
        &mut input,
        vec![key_event(KeyCode::KeyZ, "Z", true, "cs")],
    );
    assert!(actions.pressed("ui_undo") && actions.pressed("ui_redo"));
    let mut input = Input::default();
    frame(
        &mut actions,
        &mut input,
        vec![key_event(KeyCode::KeyZ, "z", true, "")],
    );
    assert!(!actions.pressed("ui_undo"));
}

#[test]
fn events_match_exactly_only_with_identical_modifiers() {
    let actions = Actions::ui_for(false);
    let redo = key_event(KeyCode::KeyZ, "Z", true, "cs");
    assert!(actions.matches("ui_redo", &redo, true));
    assert!(!actions.matches("ui_undo", &redo, true));
    assert!(actions.matches("ui_undo", &redo, false));
    let release = key_event(KeyCode::KeyZ, "z", false, "");
    assert!(
        actions.matches("ui_undo", &release, false),
        "releases ignore modifiers"
    );
    let enter = key_event(KeyCode::NumpadEnter, "Enter", true, "");
    assert!(actions.matches("ui_accept", &enter, true));
    assert!(!actions.matches("ui_accept", &key_event(KeyCode::KeyA, "a", true, ""), false));
}

#[test]
fn a_stick_presses_an_action_past_the_deadzone_with_scaled_strength() {
    let mut actions = Actions::default();
    actions.set("right", action(&["pad:left_x+"], 0.5));
    let mut input = Input::default();
    let axis = |value| InputEvent::GamepadAxis {
        gamepad: 0,
        axis: GamepadAxis::LeftX,
        value,
    };
    frame(&mut actions, &mut input, vec![axis(0.8)]);
    assert!(actions.pressed("right"));
    assert!((actions.strength("right") - 0.6).abs() < 1e-6);
    assert!(actions.matches("right", &axis(0.8), false));
    frame(&mut actions, &mut input, vec![axis(0.4)]);
    assert!(!actions.pressed("right") && actions.just_released("right"));
    frame(&mut actions, &mut input, vec![axis(-0.9)]);
    assert!(!actions.pressed("right"));
    assert!(!actions.matches("right", &axis(-0.9), false));
}

#[test]
fn gamepad_buttons_press_actions_on_any_gamepad() {
    let mut actions = Actions::ui_for(false);
    let mut input = Input::default();
    frame(
        &mut actions,
        &mut input,
        vec![InputEvent::GamepadButton {
            gamepad: 3,
            button: GamepadButton::DpadLeft,
            pressed: true,
        }],
    );
    assert!(actions.pressed("ui_left"));
    assert!(actions.pressed("ui_select") == false);
}

#[test]
fn actions_load_and_save_as_json() {
    let jump: Action =
        serde_json::from_value(json!({ "bindings": ["Space", "pad:south"], "deadzone": 0.25 }))
            .unwrap();
    assert_eq!(jump, action(&["Space", "pad:south"], 0.25));
    let defaulted: Action = serde_json::from_value(json!({ "bindings": ["x"] })).unwrap();
    assert_eq!(defaulted.deadzone, 0.2);
    assert_eq!(
        serde_json::to_value(&jump).unwrap(),
        json!({ "bindings": ["Space", "pad:south"], "deadzone": 0.25 })
    );
    assert!(serde_json::from_value::<Action>(json!({ "bindings": ["pad:nope"] })).is_err());
}

#[test]
fn overriding_an_action_replaces_its_bindings_and_removing_it_forgets_it() {
    let mut actions = Actions::ui_for(false);
    actions.set("ui_accept", action(&["pad:south"], 0.5));
    assert_eq!(actions.get("ui_accept").unwrap().bindings.len(), 1);
    assert!(actions.remove("ui_accept").is_some());
    assert!(actions.get("ui_accept").is_none());
}

/// Every built-in Godot 4.7 `ui_*` action, independent of how the table is written.
const GODOT_UI_ACTIONS: &[&str] = &[
    "ui_accept",
    "ui_select",
    "ui_cancel",
    "ui_close_dialog",
    "ui_focus_next",
    "ui_focus_prev",
    "ui_left",
    "ui_right",
    "ui_up",
    "ui_down",
    "ui_page_up",
    "ui_page_down",
    "ui_home",
    "ui_end",
    "ui_accessibility_drag_and_drop",
    "ui_cut",
    "ui_copy",
    "ui_focus_mode",
    "ui_paste",
    "ui_undo",
    "ui_redo",
    "ui_text_completion_query",
    "ui_text_completion_accept",
    "ui_text_completion_replace",
    "ui_text_newline",
    "ui_text_newline_blank",
    "ui_text_newline_above",
    "ui_text_indent",
    "ui_text_dedent",
    "ui_text_backspace",
    "ui_text_backspace_word",
    "ui_text_backspace_all_to_left",
    "ui_text_delete",
    "ui_text_delete_word",
    "ui_text_delete_all_to_right",
    "ui_text_caret_left",
    "ui_text_caret_word_left",
    "ui_text_caret_right",
    "ui_text_caret_word_right",
    "ui_text_caret_up",
    "ui_text_caret_down",
    "ui_text_caret_line_start",
    "ui_text_caret_line_end",
    "ui_text_caret_page_up",
    "ui_text_caret_page_down",
    "ui_text_caret_document_start",
    "ui_text_caret_document_end",
    "ui_text_caret_add_below",
    "ui_text_caret_add_above",
    "ui_text_scroll_up",
    "ui_text_scroll_down",
    "ui_text_select_all",
    "ui_text_select_word_under_caret",
    "ui_text_add_selection_for_next_occurrence",
    "ui_text_skip_selection_for_next_occurrence",
    "ui_text_clear_carets_and_selection",
    "ui_text_toggle_insert_mode",
    "ui_menu",
    "ui_text_submit",
    "ui_unicode_start",
    "ui_graph_duplicate",
    "ui_graph_delete",
    "ui_graph_follow_left",
    "ui_graph_follow_right",
    "ui_filedialog_delete",
    "ui_filedialog_up_one_level",
    "ui_filedialog_refresh",
    "ui_filedialog_show_hidden",
    "ui_filedialog_find",
    "ui_filedialog_focus_path",
    "ui_swap_input_direction",
    "ui_colorpicker_delete_preset",
];

fn bindings(actions: &Actions, name: &str) -> Vec<String> {
    actions
        .get(name)
        .unwrap()
        .bindings
        .iter()
        .map(|b| b.to_string())
        .collect()
}

#[test]
fn the_ui_set_has_every_godot_ui_action_with_a_half_deadzone() {
    for apple in [false, true] {
        let actions = Actions::ui_for(apple);
        let mut names: Vec<&str> = actions.iter().map(|(n, _)| n).collect();
        let mut expected = GODOT_UI_ACTIONS.to_vec();
        names.sort();
        expected.sort();
        assert_eq!(names, expected);
        assert!(actions.iter().all(|(_, a)| a.deadzone == 0.5));
    }
}

#[test]
fn the_ui_set_binds_godots_default_keys_and_apple_overrides() {
    let pc = Actions::ui_for(false);
    let mac = Actions::ui_for(true);
    assert_eq!(bindings(&pc, "ui_accept"), ["Enter", "Space"]);
    assert_eq!(bindings(&pc, "ui_select"), ["pad:north", "Space"]);
    assert_eq!(
        bindings(&pc, "ui_left"),
        ["ArrowLeft", "pad:dpad_left", "pad:left_x-"]
    );
    assert_eq!(bindings(&pc, "ui_redo"), ["cmd+shift+z", "cmd+y"]);
    assert_eq!(bindings(&pc, "ui_focus_mode"), ["ctrl+m"]);
    assert_eq!(bindings(&pc, "ui_text_backspace_word"), ["cmd+Backspace"]);
    assert_eq!(bindings(&mac, "ui_text_backspace_word"), ["alt+Backspace"]);
    assert!(bindings(&pc, "ui_text_backspace_all_to_left").is_empty());
    assert_eq!(
        bindings(&mac, "ui_text_backspace_all_to_left"),
        ["cmd+Backspace"]
    );
    assert_eq!(
        bindings(&mac, "ui_text_caret_line_start"),
        ["ctrl+a", "cmd+ArrowLeft", "Home"]
    );
    assert_eq!(bindings(&mac, "ui_close_dialog"), ["meta+w", "Escape"]);
    assert_eq!(
        bindings(&mac, "ui_text_select_word_under_caret"),
        ["ctrl+meta+g"]
    );
    assert_eq!(bindings(&pc, "ui_swap_input_direction"), ["cmd+`"]);
    assert_eq!(
        bindings(&pc, "ui_colorpicker_delete_preset"),
        ["pad:west", "Delete"]
    );
    assert_eq!(bindings(&pc, "ui_menu"), ["ContextMenu"]);
    assert_eq!(
        luna_platform::parse_key("ContextMenu"),
        Some(Key::Named(NamedKey::ContextMenu))
    );
}
