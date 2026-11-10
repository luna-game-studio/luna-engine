use luna_app::App;
use luna_app::testing::{check_capabilities, check_module};
use luna_ecs::Component;
use luna_platform::{Cursor, CursorShape, InputEvent, Instant, KeyCode, KeyInput, Time};
use luna_platform_module::{
    Action, ActionSet, BINDINGS, INPUT_CAUSE_AGENT, INPUT_CAUSE_DEVICE, INPUT_KEY,
    INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_TEXT, InputEvent as InputRecord, PlatformFrame,
    PlatformModule, PointerCursor, action, set_actions,
};
use serde_json::json;

fn app() -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app
}

#[test]
fn platform_capabilities_pass_the_capability_check() {
    check_capabilities(app, "luna.platform").unwrap();
}

#[test]
fn the_platform_module_keeps_the_module_contract() {
    check_module(app, "luna.platform").unwrap();
}

#[test]
fn info_reports_frame_timing_and_no_window_when_headless() {
    let mut app = app();
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + std::time::Duration::from_millis(20));
    hand(&mut app, vec![], time);
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["frame"], json!(1));
    assert!((info["delta_ms"].as_f64().unwrap() - 20.0).abs() < 1e-3);
    assert_eq!(info["window"], json!(null));
}

#[test]
fn input_lists_held_keys() {
    let mut app = app();
    let w = InputEvent::Key(KeyInput {
        code: Some(KeyCode::KeyW),
        key: luna_platform::parse_key("w").unwrap(),
        text: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    });
    let moved = InputEvent::PointerMoved { x: 10.0, y: 20.0 };
    hand(&mut app, vec![w, moved], Time::new(Instant::now()));
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["keys"], json!(["KeyW"]));
    assert_eq!(state["cursor"], json!([10.0, 20.0]));
}

#[test]
fn exit_capability_stops_the_loop() {
    let mut app = app();
    app.invoke("platform.exit", json!({})).unwrap();
    assert!(luna_platform_module::exit_requested(&app.registry));
}

#[test]
fn set_title_renames_the_window_and_info_reports_it() {
    let mut app = app();
    assert_eq!(
        app.invoke("platform.get", json!({})).unwrap()["title"],
        "luna"
    );
    let set = app
        .invoke(
            "platform.title.set",
            json!({ "title": "luna demo: 58 bodies" }),
        )
        .unwrap();
    assert_eq!(set["title"], "luna demo: 58 bodies");
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["title"], "luna demo: 58 bodies");
    assert!(app.invoke("platform.title.set", json!({})).is_err());
    assert!(
        app.invoke("platform.title.set", json!({ "title": 3 }))
            .is_err()
    );
}

/// Hands the module one frame, as the runner does, and runs it.
fn hand(app: &mut App, events: Vec<InputEvent>, time: Time) {
    luna_platform_module::hand(&app.registry, PlatformFrame { events, time });
    app.update();
}

/// A frame without a window: only simulated input arrives.
fn frame(app: &mut App) {
    hand(app, vec![], Time::new(Instant::now()));
}

#[test]
fn clipboard_capabilities_set_and_get_the_clipboard_and_primary_selection() {
    let mut app = app();
    let set = json!({ "text": "hello" });
    assert_eq!(
        app.invoke("platform.clipboard.set", set).unwrap()["text"],
        "hello"
    );
    let primary = json!({ "text": "sel", "primary": true });
    app.invoke("platform.clipboard.set", primary).unwrap();
    let mut get = |args| app.invoke("platform.clipboard.get", args).unwrap()["text"].clone();
    assert_eq!(get(json!({})), "hello");
    assert_eq!(get(json!({ "primary": true })), "sel");
    assert!(app.invoke("platform.clipboard.set", json!({})).is_err());
}

#[test]
fn set_cursor_takes_a_shape_or_an_image_and_info_reports_it() {
    let mut app = app();
    app.invoke("platform.cursor.set", json!({ "shape": "ibeam" }))
        .unwrap();
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["cursor"], json!({ "shape": "ibeam" }));
    let image =
        json!({ "image": { "width": 1, "height": 1, "rgba": [1, 2, 3, 4], "hotspot": [0, 0] } });
    app.invoke("platform.cursor.set", image).unwrap();
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["cursor"]["image"]["width"], 1);
    for bad in [
        json!({ "shape": "nope" }),
        json!({}),
        json!({ "image": { "width": 2, "height": 2, "rgba": [0], "hotspot": [0, 0] } }),
    ] {
        assert!(app.invoke("platform.cursor.set", bad).is_err());
    }
}

#[test]
fn ime_capabilities_enable_move_and_disable_text_input() {
    let mut app = app();
    let get = |app: &mut App| app.invoke("platform.ime.get", json!({})).unwrap();
    assert_eq!(get(&mut app)["enabled"], false);
    let enable = json!({ "enabled": true, "purpose": "email", "area": [10, 20, 2, 16] });
    app.invoke("platform.ime.set", enable).unwrap();
    let state = get(&mut app);
    assert_eq!(state["enabled"], true);
    assert_eq!(state["purpose"], "email");
    assert_eq!(state["area"], json!([10.0, 20.0, 2.0, 16.0]));
    let moved = json!({ "enabled": true, "area": [30, 20, 2, 16] });
    app.invoke("platform.ime.set", moved).unwrap();
    assert_eq!(get(&mut app)["area"][0], 30.0);
    assert_eq!(
        get(&mut app)["purpose"],
        "email",
        "moving keeps the purpose"
    );
    app.invoke("platform.ime.set", json!({ "enabled": false }))
        .unwrap();
    assert_eq!(get(&mut app)["enabled"], false);
    let bad = json!({ "enabled": true, "purpose": "nope" });
    assert!(app.invoke("platform.ime.set", bad).is_err());
}

#[test]
fn virtual_keyboard_capability_shows_and_hides_it() {
    let mut app = app();
    let set = json!({ "visible": true, "purpose": "number" });
    app.invoke("platform.virtual_keyboard.set", set).unwrap();
    let state = app.invoke("platform.ime.get", json!({})).unwrap();
    assert_eq!(state["virtual_keyboard"], "number");
    app.invoke("platform.virtual_keyboard.set", json!({ "visible": false }))
        .unwrap();
    let state = app.invoke("platform.ime.get", json!({})).unwrap();
    assert_eq!(state["virtual_keyboard"], json!(null));
}

/// An action's bindings, deadzone and set name, as Registry data holds them.
fn described(app: &mut App, name: &str) -> Option<(Vec<String>, f32, String)> {
    let w = &mut app.registry;
    let e = action(w, name)?;
    let blob = w.blob_id(BINDINGS).unwrap();
    let text = String::from_utf8_lossy(w.blob(e, blob).unwrap_or_default()).into_owned();
    let deadzone = w.get::<Action>(e).unwrap().deadzone;
    let set = w.get::<ActionSet>(w.parent(e).unwrap()).unwrap().name;
    let set = w.symbol_name(luna_ecs::Symbol(set)).unwrap().to_string();
    Some((text.lines().map(String::from).collect(), deadzone, set))
}

#[test]
fn the_default_sets_hold_ui_and_gameplay_actions_and_set_actions_overrides_adds_removes_and_resets()
{
    let mut app = app();
    let accept = described(&mut app, "ui_accept").unwrap();
    assert_eq!(
        accept,
        (vec!["Enter".into(), "Space".into()], 0.5, "ui".into())
    );
    assert_eq!(described(&mut app, "jump").unwrap().2, "gameplay");

    let set = json!({ "actions": {
        "dash": { "bindings": ["shift+Space", "pad:east"] },
        "jump": { "bindings": ["code:KeyJ"], "deadzone": 0.4 },
        "ui_cancel": null
    } });
    set_actions(&mut app.registry, &set).unwrap();
    let dash = described(&mut app, "dash").unwrap();
    assert_eq!((dash.1, dash.2.as_str()), (0.2, "gameplay"));
    let jump = described(&mut app, "jump").unwrap();
    assert_eq!((jump.0, jump.1), (vec!["code:KeyJ".to_string()], 0.4));
    assert!(described(&mut app, "ui_cancel").is_none());
    let menu = json!({ "actions": { "pause": { "bindings": ["Escape"] } }, "set": "menu" });
    set_actions(&mut app.registry, &menu).unwrap();
    assert_eq!(described(&mut app, "pause").unwrap().2, "menu");

    set_actions(&mut app.registry, &json!({ "reset": true })).unwrap();
    assert!(described(&mut app, "dash").is_none());
    assert!(described(&mut app, "pause").is_none());
    assert!(described(&mut app, "ui_cancel").is_some());
    let jump = described(&mut app, "jump").unwrap().0;
    assert_eq!(jump, ["code:Space", "pad:south"]);

    let bad = json!({ "actions": { "x": { "bindings": ["pad:nope"] } } });
    assert!(set_actions(&mut app.registry, &bad).is_err());
}

#[test]
fn simulated_input_lands_in_the_next_frame_and_presses_actions() {
    let mut app = app();
    let events = json!({ "events": [
        { "type": "key", "code": "Enter", "key": "Enter" },
        { "type": "text", "text": "hi" },
        { "type": "pointer_moved", "x": 5, "y": 6 }
    ] });
    let queued = app.invoke("platform.input.simulate", events).unwrap();
    assert_eq!(
        queued["queued"], 4,
        "a key without `pressed` is a press and a release"
    );
    frame(&mut app);
    let accept = action(&mut app.registry, "ui_accept").unwrap();
    let accept = *app.registry.get::<Action>(accept).unwrap();
    assert_eq!((accept.just_pressed, accept.just_released), (1, 1));
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["text"], "hi");
    assert_eq!(state["cursor"], json!([5.0, 6.0]));
    assert_eq!(state["actions"], json!([]), "nothing is held after a tap");

    let hold = json!({ "events": [{ "type": "key", "code": "KeyZ", "key": "z", "pressed": true,
        "modifiers": { "ctrl": true } }] });
    app.invoke("platform.input.simulate", hold).unwrap();
    frame(&mut app);
    frame(&mut app);
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["keys"], json!(["KeyZ"]));
    assert_eq!(state["modifiers"]["ctrl"], true);
    if !luna_platform::command_is_meta() {
        let held = state["actions"].as_array().unwrap();
        assert!(held.contains(&json!("ui_undo")));
    }

    let bad = json!({ "events": [{ "type": "key", "key": "NoSuchKey" }] });
    assert!(app.invoke("platform.input.simulate", bad).is_err());
}

#[test]
fn simulated_input_reaches_the_input_event_channel() {
    let mut app = app();
    let events = json!({ "events": [
        { "type": "key", "code": "Enter", "key": "Enter" },
        { "type": "text", "text": "hi" }
    ] });
    let channel = app.registry.channel_id(InputRecord::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    app.invoke("platform.input.simulate", events).unwrap();
    frame(&mut app);
    let got: Vec<InputRecord> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| InputRecord::from_bytes(e.record))
        .collect();
    let kinds: Vec<u32> = got.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [INPUT_KEY, INPUT_KEY, INPUT_TEXT]);
    let enter = app.registry.symbol("Enter").unwrap().0;
    assert_eq!(got[0].code, enter);
}

#[test]
fn a_simulated_composition_shows_as_preedit_until_it_commits() {
    let mut app = app();
    let compose = json!({ "events": [
        { "type": "ime", "ime": "start" },
        { "type": "ime", "ime": "preedit", "text": "ni", "cursor": [2, 2] }
    ] });
    app.invoke("platform.input.simulate", compose).unwrap();
    frame(&mut app);
    let state = app.invoke("platform.ime.get", json!({})).unwrap();
    assert_eq!(state["preedit"], json!({ "text": "ni", "cursor": [2, 2] }));
    let commit = json!({ "events": [
        { "type": "ime", "ime": "end" },
        { "type": "ime", "ime": "commit", "text": "你" }
    ] });
    app.invoke("platform.input.simulate", commit).unwrap();
    frame(&mut app);
    let state = app.invoke("platform.ime.get", json!({})).unwrap();
    assert_eq!(state["preedit"], json!(null));
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["text"], "你");
}

#[test]
fn ime_set_passes_surrounding_text_and_ime_get_reports_it() {
    let mut app = app();
    let enable = json!({
        "enabled": true,
        "surrounding": { "text": "I tihnk", "cursor": 7, "anchor": 7 }
    });
    let state = app.invoke("platform.ime.set", enable).unwrap();
    assert_eq!(
        state["surrounding"],
        json!({ "text": "I tihnk", "cursor": 7, "anchor": 7 })
    );
    let moved = json!({ "enabled": true, "area": [1, 2, 3, 4] });
    let state = app.invoke("platform.ime.set", moved).unwrap();
    assert_eq!(state["surrounding"]["text"], "I tihnk", "omitted keeps it");
    let bad = json!({ "enabled": true, "surrounding": { "text": "é", "cursor": 1, "anchor": 1 } });
    assert!(app.invoke("platform.ime.set", bad).is_err());
    let off = app
        .invoke("platform.ime.set", json!({ "enabled": false }))
        .unwrap();
    assert_eq!(off["surrounding"], json!(null));
}

#[test]
fn simulated_gestures_drops_and_deletions_show_in_the_frame() {
    let mut app = app();
    let events = json!({ "events": [
        { "type": "magnify_gesture", "x": 5, "y": 6, "factor": 2.0 },
        { "type": "magnify_gesture", "x": 5, "y": 6, "factor": 1.5 },
        { "type": "pan_gesture", "x": 5, "y": 6, "dx": 3, "dy": -4 },
        { "type": "ime", "ime": "delete_surrounding", "before_bytes": 2, "after_bytes": 0 }
    ] });
    app.invoke("platform.input.simulate", events).unwrap();
    frame(&mut app);
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["magnify"], 3.0);
    assert_eq!(state["pan"], json!([3.0, -4.0]));
    let recent = app
        .invoke("platform.input.get", json!({ "recent": true }))
        .unwrap();
    assert_eq!(recent["recent"].as_array().unwrap().len(), 4);
}

#[test]
fn input_lists_recent_events_across_frames_for_agents_that_poll_late() {
    let mut app = app();
    let events = json!({ "events": [
        { "type": "pan_gesture", "x": 0, "y": 0, "dx": 1, "dy": 2 },
        { "type": "text", "text": "hi" }
    ] });
    app.invoke("platform.input.simulate", events).unwrap();
    frame(&mut app);
    for _ in 0..3 {
        frame(&mut app);
    }
    let state = app
        .invoke("platform.input.get", json!({ "recent": true }))
        .unwrap();
    assert_eq!(state["text"], "", "this frame typed nothing");
    assert_eq!(
        state["recent"],
        json!([
            { "type": "pan_gesture", "x": 0.0, "y": 0.0, "dx": 1.0, "dy": 2.0 },
            { "type": "text", "text": "hi" }
        ])
    );
    let plain = app.invoke("platform.input.get", json!({})).unwrap();
    assert!(plain.get("recent").is_none());
}

#[test]
fn drop_files_drops_named_contents_and_input_lists_them() {
    let mut app = app();
    let drop = json!({ "files": [
        { "name": "notes.txt", "text": "hello" },
        { "name": "pixel.bin", "bytes": [1, 2, 3] }
    ] });
    assert_eq!(
        app.invoke("platform.drop.simulate", drop).unwrap()["dropped"],
        json!(["notes.txt", "pixel.bin"])
    );
    frame(&mut app);
    let state = app.invoke("platform.input.get", json!({})).unwrap();
    assert_eq!(state["files_dropped"], json!(["notes.txt", "pixel.bin"]));
    let services = luna_platform_module::services(&app.registry).unwrap();
    assert_eq!(services.dropped_file("pixel.bin").unwrap(), [1, 2, 3]);
    let bad = json!({ "files": [{ "name": "x" }] });
    assert!(app.invoke("platform.drop.simulate", bad).is_err());
}

#[test]
fn clipboard_capabilities_carry_an_image() {
    let mut app = app();
    let image = json!({ "width": 1, "height": 1, "rgba": [9, 8, 7, 6] });
    app.invoke("platform.clipboard.set", json!({ "image": image }))
        .unwrap();
    let got = app
        .invoke("platform.clipboard.get", json!({ "image": true }))
        .unwrap();
    assert_eq!(got["image"], image);
    assert_eq!(got["text"], "");
    app.invoke("platform.clipboard.set", json!({ "text": "words" }))
        .unwrap();
    let got = app
        .invoke("platform.clipboard.get", json!({ "image": true }))
        .unwrap();
    assert_eq!(got["image"], json!(null));
    let bad = json!({ "image": { "width": 2, "height": 1, "rgba": [0] } });
    assert!(app.invoke("platform.clipboard.set", bad).is_err());
}

#[test]
fn a_shape_can_get_a_custom_picture_and_info_shows_what_is_shown() {
    let mut app = app();
    let image = json!({ "width": 1, "height": 1, "rgba": [1, 2, 3, 4], "hotspot": [0, 0] });
    let set = json!({ "shape": "pointing_hand", "image": image });
    app.invoke("platform.cursor_image.set", set).unwrap();
    app.invoke("platform.cursor.set", json!({ "shape": "pointing_hand" }))
        .unwrap();
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["cursor"], json!({ "shape": "pointing_hand" }));
    assert_eq!(info["shown_cursor"]["image"]["width"], 1);
    assert_eq!(info["custom_cursors"], json!(["pointing_hand"]));
    let clear = json!({ "shape": "pointing_hand", "image": null });
    app.invoke("platform.cursor_image.set", clear).unwrap();
    let info = app.invoke("platform.get", json!({})).unwrap();
    assert_eq!(info["shown_cursor"], json!({ "shape": "pointing_hand" }));
    assert!(
        app.invoke(
            "platform.cursor_image.set",
            json!({ "shape": "nope", "image": null })
        )
        .is_err()
    );
}

#[test]
fn copy_text_set_offers_the_selection_to_the_next_copy() {
    let mut app = app();
    let set = json!({ "text": "selected" });
    assert_eq!(
        app.invoke("platform.copy_text.set", set).unwrap()["copy_text"],
        "selected"
    );
    let services = luna_platform_module::services(&app.registry).unwrap();
    assert_eq!(services.copy_text().as_deref(), Some("selected"));
    app.invoke("platform.copy_text.set", json!({ "text": null }))
        .unwrap();
    assert_eq!(services.copy_text(), None);
    assert!(app.invoke("platform.copy_text.set", json!({})).is_err());
}

#[test]
fn open_uri_opens_links_and_rejects_non_uris() {
    let mut app = app();
    let opened = app
        .invoke(
            "platform.uri.open",
            json!({ "uri": "https://godotengine.org" }),
        )
        .unwrap();
    assert_eq!(opened["opened"], "https://godotengine.org");
    let services = luna_platform_module::services(&app.registry).unwrap();
    assert_eq!(services.opened_uris(), ["https://godotengine.org"]);
    assert!(
        app.invoke("platform.uri.open", json!({ "uri": "rm -rf" }))
            .is_err()
    );
}

#[test]
fn a_pointer_cursor_written_to_the_registry_shows_on_the_window() {
    let mut app = app();
    let services = luna_platform_module::services(&app.registry).unwrap();
    let platform = app.registry.find_singleton("luna.platform").unwrap();
    let forbidden = CursorShape::ALL
        .iter()
        .position(|&s| s == CursorShape::Forbidden)
        .unwrap() as u32;
    app.registry
        .insert(platform, (PointerCursor { shape: forbidden },));
    frame(&mut app);
    assert_eq!(
        services.shown_cursor(),
        Cursor::Shape(CursorShape::Forbidden)
    );
}

#[test]
fn simulated_input_is_tagged_as_agent_input_after_the_frames_device_input() {
    let mut app = app();
    let channel = app.registry.channel_id(InputRecord::NAME).unwrap();
    let mut cursor = app.registry.channel_cursor(channel);
    let held = json!({ "events": [
        { "type": "pointer_moved", "x": 5, "y": 6 },
        { "type": "mouse_button", "button": "Left", "pressed": true }
    ] });
    app.invoke("platform.input.simulate", held).unwrap();
    let real = InputEvent::PointerMoved { x: 1.0, y: 2.0 };
    hand(&mut app, vec![real], Time::new(Instant::now()));
    let got: Vec<_> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| InputRecord::from_bytes(e.record))
        .map(|r| (r.kind, r.cause, r.buttons))
        .collect();
    assert_eq!(
        got,
        [
            (INPUT_POINTER_MOVED, INPUT_CAUSE_DEVICE, 0),
            (INPUT_POINTER_MOVED, INPUT_CAUSE_AGENT, 0),
            (INPUT_MOUSE_BUTTON, INPUT_CAUSE_AGENT, 1),
        ]
    );
}

#[test]
fn the_platform_module_documents_everything_it_registers() {
    luna_app::testing::check_docs(app, "luna.platform").unwrap();
}
