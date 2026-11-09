use luna_platform::{
    Cursor, CursorImage, CursorShape, FileDialogRequest, ImeArea, ImeRequest, ImeState,
    ImeSurrounding, InputEvent, RgbaImage, Services, TextPurpose,
};
use serde_json::json;

const AREA: ImeArea = ImeArea {
    x: 10.0,
    y: 20.0,
    width: 2.0,
    height: 16.0,
};

#[test]
fn the_mock_clipboard_returns_what_was_set_and_keeps_primary_separate() {
    let services = Services::default();
    assert_eq!(services.clipboard(), "");
    services.set_clipboard("copied");
    services.set_primary("selected");
    assert_eq!(services.clipboard(), "copied");
    assert_eq!(services.primary(), "selected");
}

#[test]
fn clones_share_one_set_of_services() {
    let services = Services::default();
    services.clone().set_clipboard("shared");
    assert_eq!(services.clipboard(), "shared");
}

#[test]
fn the_cursor_starts_as_the_arrow_and_takes_shapes_and_images() {
    let services = Services::default();
    assert_eq!(services.cursor(), Cursor::Shape(CursorShape::Arrow));
    services
        .set_cursor(Cursor::Shape(CursorShape::Ibeam))
        .unwrap();
    assert_eq!(services.cursor(), Cursor::Shape(CursorShape::Ibeam));
    let image = CursorImage {
        width: 2,
        height: 1,
        rgba: vec![255; 8],
        hotspot: (1, 0),
    };
    services.set_cursor(Cursor::Image(image.clone())).unwrap();
    assert_eq!(services.cursor(), Cursor::Image(image));
}

#[test]
fn a_cursor_image_whose_pixels_do_not_fit_its_size_is_rejected() {
    let services = Services::default();
    for (w, h, len, hotspot) in [(2, 2, 15, (0, 0)), (0, 1, 0, (0, 0)), (2, 2, 16, (2, 0))] {
        let image = CursorImage {
            width: w,
            height: h,
            rgba: vec![0; len],
            hotspot,
        };
        assert!(services.set_cursor(Cursor::Image(image)).is_err());
    }
    assert_eq!(services.cursor(), Cursor::Shape(CursorShape::Arrow));
}

#[test]
fn cursor_shapes_cover_godots_and_map_to_css_names() {
    let names: Vec<_> = CursorShape::ALL
        .iter()
        .map(|s| serde_json::to_value(s).unwrap())
        .collect();
    assert_eq!(
        names,
        json!([
            "arrow",
            "ibeam",
            "pointing_hand",
            "cross",
            "wait",
            "busy",
            "drag",
            "can_drop",
            "forbidden",
            "vsize",
            "hsize",
            "bdiagsize",
            "fdiagsize",
            "move",
            "vsplit",
            "hsplit",
            "help"
        ])
        .as_array()
        .unwrap()
        .clone()
    );
    let css: Vec<_> = CursorShape::ALL.iter().map(|s| s.css_name()).collect();
    assert_eq!(
        css,
        [
            "default",
            "text",
            "pointer",
            "crosshair",
            "wait",
            "progress",
            "grab",
            "grabbing",
            "no-drop",
            "ns-resize",
            "ew-resize",
            "nesw-resize",
            "nwse-resize",
            "move",
            "row-resize",
            "col-resize",
            "help"
        ]
    );
}

#[test]
fn ime_requests_enable_move_and_disable_text_input() {
    let services = Services::default();
    assert_eq!(services.ime(), None);
    assert!(!services.request_ime(ImeRequest::Update { area: AREA }));
    assert!(services.request_ime(ImeRequest::Enable {
        purpose: TextPurpose::Email,
        area: AREA,
    }));
    let moved = ImeArea { x: 50.0, ..AREA };
    assert!(services.request_ime(ImeRequest::Update { area: moved }));
    assert_eq!(
        services.ime(),
        Some(ImeState {
            purpose: TextPurpose::Email,
            area: moved
        })
    );
    assert!(services.request_ime(ImeRequest::Disable));
    assert_eq!(services.ime(), None);
}

#[test]
fn the_virtual_keyboard_shows_with_a_purpose_and_hides() {
    let services = Services::default();
    assert_eq!(services.virtual_keyboard(), None);
    services.show_virtual_keyboard(TextPurpose::Number);
    assert_eq!(services.virtual_keyboard(), Some(TextPurpose::Number));
    services.hide_virtual_keyboard();
    assert_eq!(services.virtual_keyboard(), None);
}

#[test]
fn text_purposes_name_the_browser_input_mode() {
    let modes: Vec<_> = TextPurpose::ALL.iter().map(|p| p.input_mode()).collect();
    assert_eq!(
        modes,
        [
            "text", "text", "numeric", "decimal", "tel", "email", "text", "url"
        ]
    );
}

#[test]
fn queued_input_is_taken_once_in_order() {
    let services = Services::default();
    services.queue_input(InputEvent::PointerLeft);
    services.queue_input(InputEvent::Text { text: "a".into() });
    assert_eq!(
        services.take_input(),
        [
            InputEvent::PointerLeft,
            InputEvent::Text { text: "a".into() }
        ]
    );
    assert!(services.take_input().is_empty());
}

#[test]
fn input_events_read_from_json() {
    let events: Vec<InputEvent> = serde_json::from_value(json!([
        { "type": "key", "code": "KeyA", "key": "a", "text": "a", "pressed": true },
        { "type": "key", "key": "Enter", "pressed": false, "modifiers": { "ctrl": true } },
        { "type": "text", "text": "hi" },
        { "type": "ime", "ime": "start" },
        { "type": "ime", "ime": "preedit", "text": "ni", "cursor": [2, 2] },
        { "type": "ime", "ime": "commit", "text": "你" },
        { "type": "pointer_moved", "x": 4.0, "y": 5.0 },
        { "type": "mouse_button", "button": "Left", "pressed": true },
        { "type": "wheel", "x": 0.0, "y": -1.0 },
        { "type": "touch", "id": 1, "phase": "Started", "x": 1.0, "y": 2.0 },
        { "type": "gamepad_button", "gamepad": 0, "button": "south", "pressed": true },
        { "type": "gamepad_axis", "gamepad": 0, "axis": "left_x", "value": 0.5 }
    ]))
    .unwrap();
    assert_eq!(events.len(), 12);
    assert!(matches!(&events[1], InputEvent::Key(k) if k.modifiers.ctrl && k.code.is_none()));
    assert!(serde_json::from_value::<InputEvent>(json!({ "type": "key", "key": "Nope" })).is_err());
}

fn surrounding(text: &str, cursor: usize, anchor: usize) -> ImeSurrounding {
    ImeSurrounding {
        text: text.into(),
        cursor,
        anchor,
    }
}

#[test]
fn surrounding_text_is_kept_while_the_ime_is_enabled() {
    let services = Services::default();
    let around = surrounding("héllo", 3, 1);
    assert!(services.set_ime_surrounding(around.clone()).is_err());
    services.request_ime(ImeRequest::Enable {
        purpose: TextPurpose::Text,
        area: AREA,
    });
    assert_eq!(services.ime_surrounding(), None);
    services.set_ime_surrounding(around.clone()).unwrap();
    assert_eq!(services.ime_surrounding(), Some(around.clone()));
    services.request_ime(ImeRequest::Update { area: AREA });
    assert_eq!(services.ime_surrounding(), Some(around));
    services.request_ime(ImeRequest::Disable);
    assert_eq!(services.ime_surrounding(), None);
}

#[test]
fn surrounding_text_with_a_caret_off_a_character_boundary_or_too_long_is_rejected() {
    let services = Services::default();
    services.request_ime(ImeRequest::Enable {
        purpose: TextPurpose::Text,
        area: AREA,
    });
    let long = "a".repeat(ImeSurrounding::MAX_TEXT_BYTES + 1);
    for bad in [
        surrounding("héllo", 2, 2),
        surrounding("héllo", 1, 9),
        surrounding(&long, 0, 0),
    ] {
        assert!(services.set_ime_surrounding(bad).is_err());
    }
    assert_eq!(services.ime_surrounding(), None);
}

fn picture(width: u16, height: u16) -> CursorImage {
    CursorImage {
        width,
        height,
        rgba: vec![9; width as usize * height as usize * 4],
        hotspot: (0, 0),
    }
}

#[test]
fn a_custom_picture_replaces_its_shape_until_cleared() {
    let services = Services::default();
    services
        .set_cursor_image(CursorShape::Ibeam, Some(picture(2, 2)))
        .unwrap();
    assert_eq!(
        services.cursor_image(CursorShape::Ibeam),
        Some(picture(2, 2))
    );
    assert_eq!(services.cursor_image(CursorShape::Arrow), None);
    services
        .set_cursor(Cursor::Shape(CursorShape::Ibeam))
        .unwrap();
    assert_eq!(services.cursor(), Cursor::Shape(CursorShape::Ibeam));
    assert_eq!(
        services.shown_cursor(),
        Cursor::Image(picture(2, 2)),
        "the window shows the shape's picture"
    );
    services.set_cursor_image(CursorShape::Ibeam, None).unwrap();
    assert_eq!(services.shown_cursor(), Cursor::Shape(CursorShape::Ibeam));
    let mut bad = picture(2, 2);
    bad.rgba.pop();
    assert!(
        services
            .set_cursor_image(CursorShape::Ibeam, Some(bad))
            .is_err()
    );
}

#[test]
fn the_mock_clipboard_holds_text_or_an_image() {
    let services = Services::default();
    assert_eq!(services.clipboard_image(), None);
    let image = RgbaImage {
        width: 1,
        height: 2,
        rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
    };
    services.set_clipboard("text");
    services.set_clipboard_image(image.clone()).unwrap();
    assert_eq!(services.clipboard_image(), Some(image));
    assert_eq!(services.clipboard(), "", "an image replaces the text");
    services.set_clipboard("text");
    assert_eq!(services.clipboard_image(), None, "text replaces the image");
    let bad = RgbaImage {
        width: 2,
        height: 2,
        rgba: vec![0; 15],
    };
    assert!(services.set_clipboard_image(bad).is_err());
}

#[test]
fn opening_a_uri_needs_a_scheme_and_the_mock_records_it() {
    let services = Services::default();
    services.open_uri("https://example.com/a?b=c&d").unwrap();
    services.open_uri("mailto:someone@example.com").unwrap();
    for bad in [
        "",
        "example.com",
        "-a:b",
        "https://x\nrm",
        "1http://x",
        ":x",
    ] {
        assert!(services.open_uri(bad).is_err(), "{bad:?} must be rejected");
    }
    assert_eq!(
        services.opened_uris(),
        ["https://example.com/a?b=c&d", "mailto:someone@example.com"]
    );
}

#[test]
fn dropping_files_keeps_their_bytes_and_queues_one_event() {
    let services = Services::default();
    services.drop_files(vec![
        ("a.txt".into(), b"alpha".to_vec()),
        ("b.bin".into(), vec![0, 1]),
    ]);
    assert_eq!(
        services.take_input(),
        [InputEvent::FilesDropped {
            paths: vec!["a.txt".into(), "b.bin".into()]
        }]
    );
    assert_eq!(services.dropped_file("a.txt").unwrap(), b"alpha");
    services.drop_files(vec![("c.txt".into(), b"gamma".to_vec())]);
    assert_eq!(
        services.dropped_file("a.txt"),
        None,
        "a new drop replaces the last"
    );
    assert_eq!(services.dropped_file("c.txt").unwrap(), b"gamma");
}

#[test]
fn a_dropped_path_on_disk_is_read_from_disk() {
    let path = std::env::temp_dir().join(format!("luna-drop-{}.txt", std::process::id()));
    std::fs::write(&path, "on disk").unwrap();
    let services = Services::default();
    let read = services.dropped_file(path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(read.unwrap(), b"on disk");
}

#[test]
fn the_text_a_copy_would_take_is_kept_for_the_browser_copy_event() {
    let services = Services::default();
    assert_eq!(services.copy_text(), None);
    services.set_copy_text(Some("selected words".into()));
    assert_eq!(services.copy_text().as_deref(), Some("selected words"));
    services.set_copy_text(None);
    assert_eq!(services.copy_text(), None);
}

fn empty_tree() -> luna_platform::accesskit::TreeUpdate {
    use luna_platform::accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
    TreeUpdate {
        nodes: vec![(NodeId(1), Node::new(Role::Window))],
        tree: Some(TreeInfo::new(NodeId(1))),
        tree_id: TreeId::ROOT,
        focus: NodeId(1),
    }
}

#[test]
fn the_accessibility_tree_travels_only_while_a_reader_is_attached() {
    let services = Services::default();
    assert!(!services.a11y_active());
    services.update_a11y(0, empty_tree());
    assert!(
        services.take_a11y_updates().is_empty(),
        "no reader, no tree"
    );
    services.activate_a11y();
    assert!(services.a11y_active());
    assert_eq!(services.a11y_requests(), 1);
    services.update_a11y(1, empty_tree());
    assert_eq!(services.take_a11y_updates().len(), 1);
    assert!(services.take_a11y_updates().is_empty());
    services.activate_a11y();
    assert_eq!(
        services.a11y_requests(),
        2,
        "each request asks for a whole tree"
    );
    services.update_a11y(1, empty_tree());
    assert!(
        services.take_a11y_updates().is_empty(),
        "an update for an older request is dropped"
    );
    services.update_a11y(2, empty_tree());
    services.deactivate_a11y();
    assert!(!services.a11y_active());
    assert!(
        services.take_a11y_updates().is_empty(),
        "deactivation drops the queue"
    );
}

#[test]
fn each_native_window_has_a_screen_reader_of_its_own() {
    let services = Services::default();
    let asked = [(7, luna_platform::WindowRequest::default())].into();
    services.set_native_windows(asked);
    services.activate_a11y_in(7);
    assert!(services.a11y_active_in(7));
    assert_eq!(services.a11y_requests_in(7), 1);
    assert!(!services.a11y_active(), "the main window's reader is apart");
    services.update_a11y_in(7, 1, empty_tree());
    services.update_a11y(1, empty_tree());
    assert!(services.take_a11y_updates().is_empty());
    assert_eq!(services.take_a11y_updates_in(7).len(), 1);
    services.update_a11y_in(7, 1, empty_tree());
    services.set_native_windows(Default::default());
    assert!(
        !services.a11y_active_in(7),
        "a closed window's reader is gone"
    );
    assert_eq!(services.a11y_requests_in(7), 0);
    assert!(services.take_a11y_updates_in(7).is_empty());
}

#[test]
fn announcements_queue_for_the_live_region_and_keep_the_newest() {
    let services = Services::default();
    services.announce("Saved", false);
    services.announce("Error", true);
    assert_eq!(
        services.take_announcements(),
        [("Saved".to_string(), false), ("Error".to_string(), true)]
    );
    assert!(services.take_announcements().is_empty());
    for i in 0..100 {
        services.announce(&i.to_string(), false);
    }
    let kept = services.take_announcements();
    assert_eq!(kept.len(), 64);
    assert_eq!(kept.last().unwrap().0, "99");
}

#[test]
fn accessibility_actions_parse_from_json() {
    use luna_platform::A11yData;
    let e: InputEvent = serde_json::from_value(json!({
        "type": "accessibility", "node": 7, "action": "set_value",
        "data": { "kind": "value", "value": "42" }
    }))
    .unwrap();
    assert_eq!(
        e,
        InputEvent::Accessibility {
            node: 7,
            action: "set_value".into(),
            data: A11yData::Value { value: "42".into() },
        }
    );
    let click: InputEvent =
        serde_json::from_value(json!({ "type": "accessibility", "node": 3, "action": "click" }))
            .unwrap();
    assert!(matches!(
        click,
        InputEvent::Accessibility {
            data: A11yData::None,
            ..
        }
    ));
}

#[test]
fn accesskit_action_requests_become_input_events() {
    use luna_platform::accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};
    let request = ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: NodeId(9),
        data: Some(ActionData::NumericValue(2.5)),
    };
    assert_eq!(
        luna_platform::a11y_event(request),
        InputEvent::Accessibility {
            node: 9,
            action: "set_value".into(),
            data: luna_platform::A11yData::Value {
                value: "2.5".into()
            },
        }
    );
    let request = ActionRequest {
        action: Action::ScrollIntoView,
        target_tree: TreeId::ROOT,
        target_node: NodeId(1),
        data: None,
    };
    let InputEvent::Accessibility { action, .. } = luna_platform::a11y_event(request) else {
        panic!("an accessibility event")
    };
    assert_eq!(action, "scroll_into_view");
}

#[test]
fn a_native_file_dialog_waits_for_its_answer_and_is_answered_once() {
    let services = Services::default();
    assert_eq!(services.file_dialog(), None);
    let request = FileDialogRequest {
        title: "Open a File".into(),
        dir: "/tmp".into(),
        mode: 0,
        filters: vec![("Images".into(), vec!["png".into()])],
        ..FileDialogRequest::default()
    };
    assert!(services.show_file_dialog(request.clone()));
    assert_eq!(services.file_dialog(), Some(request));
    assert_eq!(services.take_file_dialog_answer(), None, "no answer yet");
    services.answer_file_dialog(Some(vec!["/tmp/a.png".into()]));
    assert_eq!(services.file_dialog(), None, "answered dialogs close");
    assert_eq!(
        services.take_file_dialog_answer(),
        Some(Some(vec!["/tmp/a.png".to_string()]))
    );
    assert_eq!(services.take_file_dialog_answer(), None);
    services.show_file_dialog(FileDialogRequest::default());
    services.answer_file_dialog(None);
    assert_eq!(services.take_file_dialog_answer(), Some(None), "canceled");
}
