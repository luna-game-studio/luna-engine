use luna_platform::{
    Cursor, CursorImage, CursorShape, ImeArea, ImeRequest, ImeState, ImeSurrounding, InputEvent,
    Services, TextPurpose,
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
