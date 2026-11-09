//! The platform service functions: clipboard, cursor, IME, virtual keyboard, actions, input.

use std::ptr;

use luna_capi::*;
use serde_json::{Value, json};

struct App(*mut LunaApp);

impl App {
    fn with_platform() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        assert_eq!(unsafe { luna_platform_add_module(app) }, LUNA_OK);
        App(app)
    }

    fn invoke(&self, id: &str, args: Value) -> Value {
        let args = args.to_string();
        let mut out = LunaBuf::default();
        let status = unsafe {
            luna_capability_invoke(
                self.0,
                id.as_ptr().cast(),
                id.len(),
                args.as_ptr().cast(),
                args.len(),
                &mut out,
            )
        };
        assert_eq!(status, LUNA_OK);
        let v = serde_json::from_slice(unsafe { std::slice::from_raw_parts(out.ptr, out.len) });
        unsafe { luna_buf_free(&mut out) };
        v.unwrap()
    }

    fn action(&self, name: &str) -> LunaActionState {
        let mut state = LunaActionState::default();
        let status = unsafe {
            luna_platform_action_state(self.0, name.as_ptr().cast(), name.len(), &mut state)
        };
        assert_eq!(status, LUNA_OK);
        state
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn clipboard(app: &App, primary: u32) -> String {
    let mut out = LunaBuf::default();
    assert_eq!(
        unsafe { luna_platform_clipboard_get(app.0, primary, &mut out) },
        LUNA_OK
    );
    let text = String::from_utf8(unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec());
    unsafe { luna_buf_free(&mut out) };
    text.unwrap()
}

#[test]
fn the_clipboard_and_primary_selection_round_trip() {
    let app = App::with_platform();
    let (a, b) = ("copied", "selected");
    assert_eq!(
        unsafe { luna_platform_clipboard_set(app.0, 0, a.as_ptr().cast(), a.len()) },
        LUNA_OK
    );
    assert_eq!(
        unsafe { luna_platform_clipboard_set(app.0, 1, b.as_ptr().cast(), b.len()) },
        LUNA_OK
    );
    assert_eq!(clipboard(&app, 0), "copied");
    assert_eq!(clipboard(&app, 1), "selected");
    let old = "old name";
    assert_eq!(
        unsafe { luna_clipboard_set(app.0, 0, old.as_ptr().cast(), old.len()) },
        LUNA_OK
    );
    assert_eq!(clipboard(&app, 0), "old name");
}

#[test]
fn platform_calls_fail_until_the_module_is_added() {
    let mut app = ptr::null_mut();
    assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
    assert_eq!(
        unsafe { luna_platform_cursor_set_shape(app, LUNA_CURSOR_IBEAM) },
        LUNA_ERR_FAILED
    );
    unsafe { luna_app_destroy(app) };
}

#[test]
fn cursors_take_shapes_and_images_and_reject_bad_ones() {
    let app = App::with_platform();
    assert_eq!(
        unsafe { luna_platform_cursor_set_shape(app.0, LUNA_CURSOR_HSPLIT) },
        LUNA_OK
    );
    assert_eq!(
        app.invoke("platform.info", json!({}))["cursor"],
        json!({ "shape": "hsplit" })
    );
    assert_eq!(
        unsafe { luna_platform_cursor_set_shape(app.0, 17) },
        LUNA_ERR_INVALID
    );
    let rgba = [255u8; 16];
    assert_eq!(
        unsafe { luna_platform_cursor_set_image(app.0, rgba.as_ptr(), 2, 2, 1, 1) },
        LUNA_OK
    );
    assert_eq!(
        app.invoke("platform.info", json!({}))["cursor"]["image"]["width"],
        2
    );
    assert_eq!(
        unsafe { luna_platform_cursor_set_image(app.0, rgba.as_ptr(), 2, 2, 5, 0) },
        LUNA_ERR_INVALID
    );
}

#[test]
fn the_ime_enables_moves_and_disables() {
    let app = App::with_platform();
    let area = LunaRect {
        x: 10.0,
        y: 20.0,
        width: 2.0,
        height: 16.0,
    };
    assert_eq!(
        unsafe { luna_platform_ime_update(app.0, &area) },
        LUNA_ERR_FAILED
    );
    assert_eq!(
        unsafe { luna_platform_ime_enable(app.0, LUNA_TEXT_PURPOSE_PASSWORD, &area) },
        LUNA_OK
    );
    let moved = LunaRect { x: 40.0, ..area };
    assert_eq!(unsafe { luna_platform_ime_update(app.0, &moved) }, LUNA_OK);
    let state = app.invoke("platform.ime.get", json!({}));
    assert_eq!(state["purpose"], "password");
    assert_eq!(state["area"][0], 40.0);
    assert_eq!(unsafe { luna_platform_ime_disable(app.0) }, LUNA_OK);
    assert_eq!(app.invoke("platform.ime.get", json!({}))["enabled"], false);
    assert_eq!(
        unsafe { luna_platform_ime_enable(app.0, 99, &area) },
        LUNA_ERR_INVALID
    );
}

#[test]
fn the_virtual_keyboard_shows_and_hides() {
    let app = App::with_platform();
    assert_eq!(
        unsafe { luna_platform_virtual_keyboard_show(app.0, LUNA_TEXT_PURPOSE_URL) },
        LUNA_OK
    );
    assert_eq!(
        app.invoke("platform.ime.get", json!({}))["virtual_keyboard"],
        "url"
    );
    assert_eq!(
        unsafe { luna_platform_virtual_keyboard_hide(app.0) },
        LUNA_OK
    );
    assert_eq!(
        app.invoke("platform.ime.get", json!({}))["virtual_keyboard"],
        json!(null)
    );
}

#[test]
fn simulated_input_presses_actions_on_the_next_platform_step() {
    let app = App::with_platform();
    let events = json!({ "events": [
        { "type": "gamepad_axis", "gamepad": 0, "axis": "left_x", "value": 0.8 }
    ] })
    .to_string();
    let status =
        unsafe { luna_platform_input_simulate(app.0, events.as_ptr().cast(), events.len()) };
    assert_eq!(status, LUNA_OK);
    assert_eq!(app.action("ui_right").pressed, 0);
    assert_eq!(unsafe { luna_platform_step(app.0, 1.0 / 60.0) }, LUNA_OK);
    let right = app.action("ui_right");
    assert_eq!((right.pressed, right.just_pressed), (1, 1));
    assert!((right.strength - 0.6).abs() < 1e-6);
    assert_eq!(unsafe { luna_platform_step(app.0, 1.0 / 60.0) }, LUNA_OK);
    assert_eq!(
        app.action("ui_right").just_pressed,
        0,
        "the stick is still held"
    );
    assert_eq!(app.invoke("platform.info", json!({}))["frame"], 2);

    let bad = r#"{"events":[{"type":"nope"}]}"#;
    let status = unsafe { luna_platform_input_simulate(app.0, bad.as_ptr().cast(), bad.len()) };
    assert_eq!(status, LUNA_ERR_INVALID);
}

#[test]
fn actions_can_be_rebound() {
    let app = App::with_platform();
    let set = json!({ "actions": { "jump": { "bindings": ["Space"] } } }).to_string();
    assert_eq!(
        unsafe { luna_platform_actions_set(app.0, set.as_ptr().cast(), set.len()) },
        LUNA_OK
    );
    let events =
        json!({ "events": [{ "type": "key", "key": "Space", "pressed": true }] }).to_string();
    unsafe { luna_platform_input_simulate(app.0, events.as_ptr().cast(), events.len()) };
    unsafe { luna_platform_step(app.0, 0.016) };
    assert_eq!(app.action("jump").pressed, 1);
    assert_eq!(app.action("no_such").pressed, 0);
}

const CARET: LunaRect = LunaRect {
    x: 10.0,
    y: 20.0,
    width: 2.0,
    height: 16.0,
};

#[test]
fn surrounding_text_reaches_the_ime_while_it_is_enabled() {
    let app = App::with_platform();
    let text = "I tihnk";
    let set = |cursor, anchor| unsafe {
        luna_platform_ime_set_surrounding(app.0, text.as_ptr().cast(), text.len(), cursor, anchor)
    };
    assert_eq!(set(7, 7), LUNA_ERR_FAILED, "the IME is off");
    assert_eq!(
        unsafe { luna_platform_ime_enable(app.0, LUNA_TEXT_PURPOSE_TEXT, &CARET) },
        LUNA_OK
    );
    assert_eq!(set(7, 2), LUNA_OK);
    assert_eq!(
        app.invoke("platform.ime.get", json!({}))["surrounding"],
        json!({ "text": "I tihnk", "cursor": 7, "anchor": 2 })
    );
    assert_eq!(set(99, 0), LUNA_ERR_INVALID);
}

fn clipboard_image(app: &App) -> (u32, u32, Vec<u8>) {
    let (mut out, mut w, mut h) = (LunaBuf::default(), 7, 7);
    let status = unsafe { luna_platform_clipboard_get_image(app.0, &mut out, &mut w, &mut h) };
    assert_eq!(status, LUNA_OK);
    let rgba = if out.len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec()
    };
    unsafe { luna_buf_free(&mut out) };
    (w, h, rgba)
}

#[test]
fn clipboard_images_round_trip_and_text_replaces_them() {
    let app = App::with_platform();
    let rgba = [1u8, 2, 3, 4, 5, 6, 7, 8];
    assert_eq!(
        unsafe { luna_platform_clipboard_set_image(app.0, rgba.as_ptr(), 2, 1) },
        LUNA_OK
    );
    assert_eq!(clipboard_image(&app), (2, 1, rgba.to_vec()));
    assert_eq!(
        unsafe { luna_platform_clipboard_set_image(app.0, rgba.as_ptr(), 0, 1) },
        LUNA_ERR_INVALID
    );
    let text = "words";
    unsafe { luna_platform_clipboard_set(app.0, 0, text.as_ptr().cast(), text.len()) };
    assert_eq!(clipboard_image(&app), (0, 0, Vec::new()));
}

#[test]
fn a_cursor_shape_takes_a_picture_and_null_restores_the_system_one() {
    let app = App::with_platform();
    let rgba = [255u8; 16];
    let set = |rgba: *const u8| unsafe {
        luna_platform_cursor_set_shape_image(app.0, LUNA_CURSOR_IBEAM, rgba, 2, 2, 1, 1)
    };
    assert_eq!(set(rgba.as_ptr()), LUNA_OK);
    unsafe { luna_platform_cursor_set_shape(app.0, LUNA_CURSOR_IBEAM) };
    let info = app.invoke("platform.info", json!({}));
    assert_eq!(info["shown_cursor"]["image"]["width"], 2);
    assert_eq!(set(ptr::null()), LUNA_OK);
    let info = app.invoke("platform.info", json!({}));
    assert_eq!(info["shown_cursor"], json!({ "shape": "ibeam" }));
    let bad = unsafe { luna_platform_cursor_set_shape_image(app.0, 17, ptr::null(), 0, 0, 0, 0) };
    assert_eq!(bad, LUNA_ERR_INVALID);
}

#[test]
fn open_uri_takes_uris_and_rejects_other_text() {
    let app = App::with_platform();
    let open = |uri: &str| unsafe { luna_platform_open_uri(app.0, uri.as_ptr().cast(), uri.len()) };
    assert_eq!(open("https://example.com"), LUNA_OK);
    assert_eq!(open("not a uri"), LUNA_ERR_INVALID);
}

#[test]
fn dropped_files_are_read_back_by_name() {
    let app = App::with_platform();
    app.invoke(
        "platform.drop_files",
        json!({ "files": [{ "name": "a.txt", "text": "alpha" }] }),
    );
    let read = |name: &str| {
        let mut out = LunaBuf::default();
        let status = unsafe {
            luna_platform_dropped_file_read(app.0, name.as_ptr().cast(), name.len(), &mut out)
        };
        let bytes = (status == LUNA_OK)
            .then(|| unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec());
        unsafe { luna_buf_free(&mut out) };
        (status, bytes)
    };
    assert_eq!(read("a.txt"), (LUNA_OK, Some(b"alpha".to_vec())));
    assert_eq!(read("no/such/file").0, LUNA_ERR_NOT_FOUND);
}
